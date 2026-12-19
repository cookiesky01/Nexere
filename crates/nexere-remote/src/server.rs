//! 被控端：监听直连连接，验证授权码后推送屏幕帧、剪贴板、文件并注入远端输入。

use crate::capture::{capture_screen, encode_png, resize_frame};
use crate::clipboard::ClipboardState;
use crate::code::{
    encode_code, encode_relay_code, generate_auth_code, generate_relay_token, normalize_auth_code,
};
use crate::crypto::server_handshake;
use crate::error::{Error, Result};
use crate::input::inject_input;
use crate::protocol::{
    decode_clipboard_message, encode_frame_message, InputEvent, AUTH_DENIED_PREFIX,
    AUTH_ERR_PREFIX, AUTH_OK, AUTH_PENDING, MSG_CLIPBOARD, MSG_FILE_ACK, MSG_FILE_CHUNK,
    MSG_FILE_OFFER,
};
use crate::relay::{self, RelayConfig};
use crate::transfer::{send_shared, TransferCallback, TransferShared, TransferUpdate};
use serde::{Deserialize, Serialize};
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

type ShareCallback = Arc<dyn Fn(ShareEvent) + Send + Sync>;
type SessionSlot = Arc<Mutex<Option<Arc<TransferShared>>>>;

/// 共享配置。
#[derive(Debug, Clone)]
pub struct ShareConfig {
    /// 监听地址，默认 `0.0.0.0:0`（随机端口）。
    pub bind: String,
    /// 写入连接码的主机地址；为空时自动探测本机局域网 IPv4。
    pub advertise_host: Option<String>,
    /// 是否允许控制端注入鼠标键盘。
    pub allow_input: bool,
    /// 是否允许双向同步文本剪贴板。
    pub allow_clipboard: bool,
    /// 最大发送帧率（1-60）。
    pub max_fps: u32,
    /// 画质缩放百分比（25-100，100 为原始分辨率）。
    pub scale_percent: u32,
    /// 发送带宽上限（kbps，0 表示不限）。超过上限时跳过本秒剩余画面帧。
    pub max_kbps: u32,
    /// 是否采集并发送被控端系统声音（目前仅 Windows 支持）。
    pub allow_audio: bool,
    /// 新连接是否需要本机用户点击允许后才建立。
    pub require_approval: bool,
    /// 接收文件的根目录；为空时使用 `下载/NexereRemote`。
    pub receive_dir: Option<PathBuf>,
    /// 自建中继服务器；为空时使用局域网/公网直连。
    pub relay: Option<RelayConfig>,
}

impl Default for ShareConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:0".into(),
            advertise_host: None,
            allow_input: true,
            allow_clipboard: false,
            max_fps: 30,
            scale_percent: 100,
            max_kbps: 0,
            allow_audio: false,
            require_approval: false,
            receive_dir: None,
            relay: None,
        }
    }
}

/// 分享会话信息（可序列化给界面展示）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareInfo {
    pub host: String,
    pub port: u16,
    pub auth_code: String,
    pub code_string: String,
    pub allow_input: bool,
    pub allow_clipboard: bool,
    pub max_fps: u32,
    /// 是否经由自建中继共享。
    #[serde(default)]
    pub relay: bool,
    /// 中继服务器地址；直连时为空。
    #[serde(default)]
    pub relay_host: Option<String>,
    /// 中继服务器端口；直连时为空。
    #[serde(default)]
    pub relay_port: Option<u16>,
    /// 当前中继令牌（不序列化给界面，只用于生成/轮换连接码）。
    #[serde(skip)]
    pub relay_token: Option<String>,
}

impl ShareInfo {
    fn new(
        host: String,
        port: u16,
        auth_code: String,
        relay: Option<RelayConfig>,
        relay_token: Option<String>,
        config: &ShareConfig,
    ) -> Result<Self> {
        let (code_string, relay_host, relay_port) = match (&relay, &relay_token) {
            (Some(relay), Some(token)) => (
                encode_relay_code(&relay.host, relay.port, token, &auth_code)?,
                Some(relay.host.clone()),
                Some(relay.port),
            ),
            _ => (encode_code(&host, port, &auth_code)?, None, None),
        };
        Ok(Self {
            host,
            port,
            auth_code,
            code_string,
            allow_input: config.allow_input,
            allow_clipboard: config.allow_clipboard,
            max_fps: config.max_fps.clamp(1, 60),
            relay: relay.is_some(),
            relay_host,
            relay_port,
            relay_token,
        })
    }

    fn rotate(&mut self) -> Result<()> {
        self.auth_code = generate_auth_code();
        if self.relay {
            let host = self.relay_host.clone().unwrap_or_default();
            let port = self.relay_port.unwrap_or(0);
            let token = generate_relay_token();
            self.code_string = encode_relay_code(&host, port, &token, &self.auth_code)?;
            self.relay_token = Some(token);
        } else {
            self.code_string = encode_code(&self.host, self.port, &self.auth_code)?;
        }
        Ok(())
    }
}

/// 待确认连接请求的应答通道。
#[derive(Default)]
pub struct ApprovalState {
    inner: Mutex<Option<std::sync::mpsc::Sender<bool>>>,
}

impl ApprovalState {
    fn begin(&self) -> std::sync::mpsc::Receiver<bool> {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut guard = match self.inner.lock() {
            Ok(guard) => guard,
            Err(error) => error.into_inner(),
        };
        *guard = Some(tx);
        rx
    }

    fn clear(&self) {
        let mut guard = match self.inner.lock() {
            Ok(guard) => guard,
            Err(error) => error.into_inner(),
        };
        *guard = None;
    }

    fn respond(&self, approve: bool) -> bool {
        let mut guard = match self.inner.lock() {
            Ok(guard) => guard,
            Err(error) => error.into_inner(),
        };
        guard
            .take()
            .map(|tx| tx.send(approve).is_ok())
            .unwrap_or(false)
    }
}

/// 被控端事件。
#[derive(Debug, Clone)]
pub enum ShareEvent {
    /// 有控制端通过连接码校验，等待本机用户允许或拒绝。
    ApprovalRequest {
        peer: String,
    },
    Connected {
        peer: String,
    },
    Disconnected {
        reason: String,
    },
    CodeChanged {
        info: ShareInfo,
    },
    Error {
        message: String,
    },
    /// 文件传输进度/结果（方向相对本机：`send` 为本机发给控制端，`receive` 为接收）。
    File {
        id: u32,
        name: String,
        direction: String,
        transferred: u64,
        total: u64,
        path: Option<String>,
        done: bool,
        error: Option<String>,
    },
}

/// 正在运行的共享句柄。
pub struct ShareHandle {
    pub info: ShareInfo,
    current: Arc<Mutex<ShareInfo>>,
    session: SessionSlot,
    approval: Arc<ApprovalState>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ShareHandle {
    /// 当前会话信息（授权码在每次会话后轮换，这里取最新值）。
    pub fn current_info(&self) -> ShareInfo {
        self.current
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    /// 向当前已连接的控制端发送文件或文件夹。
    pub fn send_files(&self, paths: Vec<String>) -> Result<()> {
        let shared = match self.session.lock() {
            Ok(guard) => guard.clone(),
            Err(_) => return Err(Error::Protocol("共享会话状态已损坏".into())),
        };
        match shared {
            Some(shared) => shared.send_files(paths),
            None => Err(Error::Connect("当前没有已连接的控制端".into())),
        }
    }

    /// 允许或拒绝当前等待确认的连接请求；没有待确认请求时返回 false。
    pub fn respond_approval(&self, approve: bool) -> bool {
        self.approval.respond(approve)
    }

    /// 请求停止（不阻塞等待线程退出）。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// 请求停止并等待后台线程退出。
    pub fn shutdown(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ShareHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 自动探测本机用于局域网直连的 IPv4 地址，失败时回退到 127.0.0.1。
pub fn detect_lan_ip() -> String {
    let probe = || -> Option<String> {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect("8.8.8.8:80").ok()?;
        let ip = socket.local_addr().ok()?.ip();
        match ip {
            std::net::IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() => {
                Some(v4.to_string())
            }
            _ => None,
        }
    };
    probe().unwrap_or_else(|| "127.0.0.1".into())
}

/// 启动被控端，返回连接信息与停止句柄。
pub fn start_share<F>(config: ShareConfig, on_event: F) -> Result<ShareHandle>
where
    F: Fn(ShareEvent) + Send + Sync + 'static,
{
    let auth_code = generate_auth_code();
    let callback: ShareCallback = Arc::new(on_event);
    let stop = Arc::new(AtomicBool::new(false));
    let session: SessionSlot = Arc::new(Mutex::new(None));
    let approval = Arc::new(ApprovalState::default());

    if let Some(relay) = config.relay.clone() {
        let token = generate_relay_token();
        let info = ShareInfo::new(
            relay.host.clone(),
            relay.port,
            auth_code,
            Some(relay),
            Some(token),
            &config,
        )?;
        let current = Arc::new(Mutex::new(info.clone()));
        let thread_info = info.clone();
        let current_thread = current.clone();
        let session_thread = session.clone();
        let stop_thread = stop.clone();
        let config_thread = config.clone();
        let approval_thread = approval.clone();
        let thread = thread::Builder::new()
            .name("nexere-remote-share-relay".into())
            .spawn(move || {
                share_loop_relay(
                    thread_info,
                    config_thread,
                    callback,
                    stop_thread,
                    session_thread,
                    current_thread,
                    approval_thread,
                )
            })?;
        return Ok(ShareHandle {
            info,
            current,
            session,
            approval,
            stop,
            thread: Some(thread),
        });
    }

    let listener = TcpListener::bind(&config.bind)?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let host = config
        .advertise_host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(detect_lan_ip);
    let info = ShareInfo::new(host, port, auth_code, None, None, &config)?;
    let current = Arc::new(Mutex::new(info.clone()));
    let thread_info = info.clone();
    let current_thread = current.clone();
    let session_thread = session.clone();
    let stop_thread = stop.clone();
    let approval_thread = approval.clone();
    let thread = thread::Builder::new()
        .name("nexere-remote-share".into())
        .spawn(move || {
            share_loop(
                listener,
                thread_info,
                config,
                callback,
                stop_thread,
                session_thread,
                current_thread,
                approval_thread,
            )
        })?;
    Ok(ShareHandle {
        info,
        current,
        session,
        approval,
        stop,
        thread: Some(thread),
    })
}

#[allow(clippy::too_many_arguments)]
fn share_loop(
    listener: TcpListener,
    mut info: ShareInfo,
    config: ShareConfig,
    on_event: ShareCallback,
    stop: Arc<AtomicBool>,
    session: SessionSlot,
    current: Arc<Mutex<ShareInfo>>,
    approval: Arc<ApprovalState>,
) {
    let mut auth_code = normalize_auth_code(&info.auth_code);
    let rotate_code = |info: &mut ShareInfo, auth_code: &mut String, on_event: &ShareCallback| {
        if info.rotate().is_ok() {
            *auth_code = normalize_auth_code(&info.auth_code);
            if let Ok(mut guard) = current.lock() {
                *guard = info.clone();
            }
            on_event(ShareEvent::CodeChanged { info: info.clone() });
        }
    };
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                stream.set_nonblocking(false).ok();
                let peer_text = peer.to_string();
                let _ = stream.set_nodelay(true);
                let outcome = run_session(
                    stream, &peer_text, &auth_code, &config, &on_event, &stop, &session, &approval,
                );
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                match outcome {
                    SessionEnd::Ignore => {}
                    SessionEnd::AuthFailed => {
                        rotate_code(&mut info, &mut auth_code, &on_event);
                    }
                    SessionEnd::Finished { error } => {
                        if let Some(message) = error {
                            on_event(ShareEvent::Error { message });
                        }
                        rotate_code(&mut info, &mut auth_code, &on_event);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(40));
            }
            Err(e) => {
                if !stop.load(Ordering::SeqCst) {
                    on_event(ShareEvent::Error {
                        message: format!("监听连接失败：{e}"),
                    });
                }
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
    if let Ok(mut guard) = session.lock() {
        *guard = None;
    }
}

fn share_loop_relay(
    mut info: ShareInfo,
    config: ShareConfig,
    on_event: ShareCallback,
    stop: Arc<AtomicBool>,
    session: SessionSlot,
    current: Arc<Mutex<ShareInfo>>,
    approval: Arc<ApprovalState>,
) {
    let mut auth_code = normalize_auth_code(&info.auth_code);
    let mut token = info.relay_token.clone().unwrap_or_default();
    let relay = config.relay.clone().unwrap_or(RelayConfig {
        host: info.host.clone(),
        port: info.port,
    });
    while !stop.load(Ordering::SeqCst) {
        let stream = match relay::register(&relay.host, relay.port, &token, &stop) {
            Ok(stream) => stream,
            Err(Error::Stopped) => break,
            Err(error) => {
                if !stop.load(Ordering::SeqCst) {
                    on_event(ShareEvent::Error {
                        message: format!("连接中继失败：{error}"),
                    });
                }
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let peer_text = format!("{}:{}", relay.host, relay.port);
        let outcome = run_session(
            stream, &peer_text, &auth_code, &config, &on_event, &stop, &session, &approval,
        );
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let should_rotate = match outcome {
            SessionEnd::Ignore => false,
            SessionEnd::AuthFailed => true,
            SessionEnd::Finished { error } => {
                if let Some(message) = error {
                    on_event(ShareEvent::Error { message });
                }
                true
            }
        };
        if should_rotate && info.rotate().is_ok() {
            auth_code = normalize_auth_code(&info.auth_code);
            token = info.relay_token.clone().unwrap_or_default();
            if let Ok(mut guard) = current.lock() {
                *guard = info.clone();
            }
            on_event(ShareEvent::CodeChanged { info: info.clone() });
        }
    }
    if let Ok(mut guard) = session.lock() {
        *guard = None;
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 一次连接的结局：决定是否轮换授权码、是否向界面报错。
enum SessionEnd {
    /// 认证之前就失败的扫描/握手错误：静默忽略，不轮换连接码。
    Ignore,
    /// 连接码校验失败：轮换连接码，但不把扫描噪声显示成用户错误。
    AuthFailed,
    /// 完成了一次已认证的会话。
    Finished { error: Option<String> },
}

#[allow(clippy::too_many_arguments)]
fn run_session(
    mut stream: TcpStream,
    peer: &str,
    auth_code: &str,
    config: &ShareConfig,
    on_event: &ShareCallback,
    share_stop: &AtomicBool,
    session_slot: &SessionSlot,
    approval: &ApprovalState,
) -> SessionEnd {
    let control = match stream.try_clone() {
        Ok(control) => control,
        Err(_) => {
            let _ = stream.shutdown(Shutdown::Both);
            return SessionEnd::Ignore;
        }
    };
    let conn = match server_handshake(&mut stream) {
        Ok(conn) => conn,
        Err(_) => {
            let _ = control.shutdown(Shutdown::Both);
            return SessionEnd::Ignore;
        }
    };
    let (sender, mut receiver) = match conn.split() {
        Ok(parts) => parts,
        Err(_) => {
            let _ = control.shutdown(Shutdown::Both);
            return SessionEnd::Ignore;
        }
    };
    let mut sender = sender;

    // 认证消息必须在 10 秒内到达，避免半开连接长期占用共享线程。
    let auth_message = match receiver.recv_until(Instant::now() + Duration::from_secs(10)) {
        Ok(message) => message,
        Err(_) => {
            let _ = control.shutdown(Shutdown::Both);
            return SessionEnd::Ignore;
        }
    };
    let expected = format!("AUTH {}", auth_code);
    let provided = String::from_utf8_lossy(&auth_message);
    if !constant_time_eq(provided.trim().as_bytes(), expected.as_bytes()) {
        let _ = sender.send(format!("{AUTH_ERR_PREFIX}连接码无效或已过期").as_bytes());
        let _ = control.shutdown(Shutdown::Both);
        return SessionEnd::AuthFailed;
    }

    if config.require_approval {
        let rx = approval.begin();
        if sender.send(AUTH_PENDING).is_err() {
            approval.clear();
            let _ = control.shutdown(Shutdown::Both);
            return SessionEnd::Ignore;
        }
        on_event(ShareEvent::ApprovalRequest {
            peer: peer.to_string(),
        });
        let approved = matches!(rx.recv_timeout(Duration::from_secs(60)), Ok(true));
        approval.clear();
        if !approved {
            let _ = sender.send(format!("{AUTH_DENIED_PREFIX}对方拒绝或等待确认超时").as_bytes());
            let _ = control.shutdown(Shutdown::Both);
            return SessionEnd::Ignore;
        }
    }

    // 先验证能否采集屏幕，失败时把原因告诉控制端而不是让对端黑屏等待。
    let mut frame = match capture_screen().map(|f| resize_frame(f, config.scale_percent)) {
        Ok(frame) => frame,
        Err(error) => {
            let _ = sender.send(format!("{AUTH_ERR_PREFIX}{error}").as_bytes());
            let _ = control.shutdown(Shutdown::Both);
            return SessionEnd::Finished {
                error: Some(error.to_string()),
            };
        }
    };
    if sender.send(AUTH_OK).is_err() {
        let _ = control.shutdown(Shutdown::Both);
        return SessionEnd::Ignore;
    }
    on_event(ShareEvent::Connected {
        peer: peer.to_string(),
    });

    let sender = Arc::new(Mutex::new(sender));
    let session_stop = Arc::new(AtomicBool::new(false));
    if config.allow_audio {
        let audio_stop = session_stop.clone();
        let audio_sender = sender.clone();
        if let Err(error) = crate::audio::start_capture(audio_stop, move |pcm| {
            if let Ok(message) = crate::protocol::encode_audio_message(&pcm) {
                let _ = send_shared(&audio_sender, &message);
            }
        }) {
            on_event(ShareEvent::Error {
                message: format!("系统声音采集不可用：{error}"),
            });
        }
    }
    let callback = on_event.clone();
    let transfer_callback: TransferCallback = Arc::new(move |update: TransferUpdate| {
        callback(ShareEvent::File {
            id: update.id,
            name: update.name,
            direction: update.direction.as_str().to_string(),
            transferred: update.transferred,
            total: update.total,
            path: update.path,
            done: update.done,
            error: update.error,
        });
    });
    let transfer = TransferShared::new(
        sender.clone(),
        session_stop.clone(),
        transfer_callback,
        config.receive_dir.clone(),
    );
    if let Ok(mut guard) = session_slot.lock() {
        *guard = Some(transfer.clone());
    }

    let clipboard_state = if config.allow_clipboard {
        Some(Arc::new(ClipboardState::new()))
    } else {
        None
    };

    // 接收线程始终运行：输入、剪贴板、文件与回执都要读取；不再出现 allow_input=false 时丢弃接收端的问题。
    let recv_control = match control.try_clone() {
        Ok(c) => c,
        Err(error) => {
            let _ = control.shutdown(Shutdown::Both);
            return SessionEnd::Finished {
                error: Some(format!("无法建立接收连接：{error}")),
            };
        }
    };
    let recv_transfer = transfer.clone();
    let recv_callback = on_event.clone();
    let recv_stop = session_stop.clone();
    let recv_clipboard = clipboard_state.clone();
    let allow_input = config.allow_input;
    let allow_clipboard = config.allow_clipboard;
    let recv_thread = thread::Builder::new()
        .name("nexere-remote-recv".into())
        .spawn(move || {
            while let Ok(message) = receiver.recv() {
                match message.first().copied() {
                    Some(MSG_CLIPBOARD) => {
                        if allow_clipboard {
                            match decode_clipboard_message(&message) {
                                Ok(text) => {
                                    if let Some(state) = recv_clipboard.as_ref() {
                                        state.handle_remote(&text);
                                    }
                                }
                                Err(error) => recv_callback(ShareEvent::Error {
                                    message: error.to_string(),
                                }),
                            }
                        }
                    }
                    Some(MSG_FILE_OFFER) | Some(MSG_FILE_CHUNK) | Some(MSG_FILE_ACK) => {
                        if let Err(error) = recv_transfer.handle_message(&message) {
                            recv_callback(ShareEvent::Error {
                                message: error.to_string(),
                            });
                            break;
                        }
                    }
                    _ => {
                        if allow_input {
                            match serde_json::from_slice::<InputEvent>(&message) {
                                Ok(event) => {
                                    if let Err(error) = inject_input(&event) {
                                        recv_callback(ShareEvent::Error {
                                            message: error.to_string(),
                                        });
                                    }
                                }
                                Err(_) => recv_callback(ShareEvent::Error {
                                    message: "收到无法解析的控制消息".into(),
                                }),
                            }
                        }
                    }
                }
            }
            recv_stop.store(true, Ordering::SeqCst);
            let _ = recv_control.shutdown(Shutdown::Both);
        });
    let mut recv_thread = match recv_thread {
        Ok(thread) => Some(thread),
        Err(error) => {
            on_event(ShareEvent::Error {
                message: format!("启动消息接收线程失败：{error}"),
            });
            None
        }
    };

    // 剪贴板轮询线程（仅在允许时启动）。
    let clipboard_thread = clipboard_state
        .as_ref()
        .and_then(|state| state.spawn_poll(sender.clone(), session_stop.clone()).ok());

    let fps = config.max_fps.clamp(1, 60);
    let tick = Duration::from_millis(1000 / fps as u64);
    let mut last_raw: Option<Vec<u8>> = None;
    let mut window_start = Instant::now();
    let mut window_bytes: u64 = 0;
    let max_kbps = config.max_kbps;
    let mut last_width = frame.width;
    let mut last_height = frame.height;
    let mut end_reason = "对端已断开连接".to_string();

    while !share_stop.load(Ordering::SeqCst) && !session_stop.load(Ordering::SeqCst) {
        let started = Instant::now();
        if window_start.elapsed() >= Duration::from_secs(1) {
            window_start = Instant::now();
            window_bytes = 0;
        }
        let changed = last_width != frame.width
            || last_height != frame.height
            || last_raw.as_deref() != Some(frame.bgra.as_slice());
        let budget_bytes = (max_kbps as u64) * 1000 / 8;
        let over_budget = max_kbps > 0 && window_bytes >= budget_bytes;
        if changed && !over_budget {
            let png = match encode_png(&frame) {
                Ok(png) => png,
                Err(error) => {
                    end_reason = error.to_string();
                    break;
                }
            };
            let message = encode_frame_message(frame.width, frame.height, &png);
            if let Err(error) = send_shared(&sender, &message) {
                end_reason = format!("发送画面失败：{error}");
                break;
            }
            window_bytes = window_bytes.saturating_add(message.len() as u64);
            last_width = frame.width;
            last_height = frame.height;
            last_raw = Some(std::mem::take(&mut frame.bgra));
        }

        let mut remaining = tick.saturating_sub(started.elapsed());
        while remaining > Duration::ZERO
            && !share_stop.load(Ordering::SeqCst)
            && !session_stop.load(Ordering::SeqCst)
        {
            let step = remaining.min(Duration::from_millis(40));
            thread::sleep(step);
            remaining = remaining.saturating_sub(step);
        }
        if share_stop.load(Ordering::SeqCst) || session_stop.load(Ordering::SeqCst) {
            break;
        }
        frame = match capture_screen().map(|f| resize_frame(f, config.scale_percent)) {
            Ok(frame) => frame,
            Err(error) => {
                end_reason = error.to_string();
                break;
            }
        };
    }

    // 结束会话：先通知所有线程停止，再关闭连接唤醒接收线程并回收句柄。
    session_stop.store(true, Ordering::SeqCst);
    let _ = control.shutdown(Shutdown::Both);
    if let Some(thread) = recv_thread.take() {
        let _ = thread.join();
    }
    if let Some(thread) = clipboard_thread {
        let _ = thread.join();
    }
    if let Ok(mut guard) = session_slot.lock() {
        *guard = None;
    }
    if !share_stop.load(Ordering::SeqCst) {
        on_event(ShareEvent::Disconnected { reason: end_reason });
    }
    SessionEnd::Finished { error: None }
}
