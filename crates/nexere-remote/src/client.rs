//! 控制端：解析连接码、建立加密连接、接收屏幕帧/剪贴板/文件并发送输入与文件。

use crate::clipboard::ClipboardState;
use crate::code::{decode_code, normalize_auth_code};
use crate::crypto::client_handshake;
use crate::error::{Error, Result};
use crate::protocol::{
    decode_audio_message, decode_clipboard_message, decode_frame_message, is_file_message,
    InputEvent, AUTH_DENIED_PREFIX, AUTH_ERR_PREFIX, AUTH_OK, AUTH_PENDING, AUTH_PREFIX, MSG_AUDIO,
    MSG_CLIPBOARD, MSG_FRAME,
};
use crate::transfer::{
    send_shared, SharedSender, TransferCallback, TransferShared, TransferUpdate,
};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// 控制端连接选项。
#[derive(Debug, Clone, Default)]
pub struct ConnectOptions {
    /// 是否与本机剪贴板双向同步文本（默认关闭）。
    pub clipboard_sync: bool,
    /// 接收文件的根目录；为空时使用 `下载/NexereRemote`。
    pub receive_dir: Option<PathBuf>,
    /// 是否播放对方发来的系统声音（默认关闭）。
    pub play_audio: bool,
}

/// 控制端事件。
#[derive(Debug, Clone)]
pub enum RemoteEvent {
    /// 一帧屏幕画面（PNG 字节）。
    Frame {
        width: u32,
        height: u32,
        png: Vec<u8>,
    },
    /// 连接断开（非主动停止时也会回调）。
    Disconnected { reason: String },
    /// 非致命错误（例如收到无法解析的消息）。
    Error { message: String },
    /// 文件传输进度/结果（方向相对本机：`send` 为本机发给对方，`receive` 为接收）。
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

/// 已连接的控制端会话。
pub struct Controller {
    stop: Arc<AtomicBool>,
    sender: SharedSender,
    transfer: Arc<TransferShared>,
    control: TcpStream,
    thread: Option<JoinHandle<()>>,
    clipboard_thread: Option<JoinHandle<()>>,
}

impl Controller {
    /// 主动停止并等待接收线程退出。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.control.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Some(thread) = self.clipboard_thread.take() {
            let _ = thread.join();
        }
    }

    /// 发送一条输入事件。
    pub fn send_input(&self, event: &InputEvent) -> Result<()> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(Error::Stopped);
        }
        let payload = serde_json::to_vec(event)
            .map_err(|e| Error::Protocol(format!("输入事件序列化失败：{e}")))?;
        send_shared(&self.sender, &payload)
    }

    /// 异步发送一批文件/文件夹到被控端。
    pub fn send_files(&self, paths: Vec<String>) -> Result<()> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(Error::Stopped);
        }
        self.transfer.send_files(paths)
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 使用连接码（`NXR1-...`）连接被控端（剪贴板同步默认关闭）。
pub fn connect<F>(code: &str, on_event: F) -> Result<Controller>
where
    F: Fn(RemoteEvent) + Send + Sync + 'static,
{
    connect_with_options(code, ConnectOptions::default(), on_event)
}

/// 使用连接码连接被控端，并指定连接选项。
pub fn connect_with_options<F>(
    code: &str,
    options: ConnectOptions,
    on_event: F,
) -> Result<Controller>
where
    F: Fn(RemoteEvent) + Send + Sync + 'static,
{
    let parsed = decode_code(code)?;
    if parsed.relay {
        let stream = crate::relay::join(&parsed.host, parsed.port, &parsed.token)?;
        let address = format!("中继 {}:{}", parsed.host, parsed.port);
        return connect_stream_with_options(stream, &address, &parsed.auth_code, options, on_event);
    }
    connect_host_with_options(
        &parsed.host,
        parsed.port,
        &parsed.auth_code,
        options,
        on_event,
    )
}

/// 直接使用主机、端口和授权码连接（剪贴板同步默认关闭）。
pub fn connect_host<F>(host: &str, port: u16, auth_code: &str, on_event: F) -> Result<Controller>
where
    F: Fn(RemoteEvent) + Send + Sync + 'static,
{
    connect_host_with_options(host, port, auth_code, ConnectOptions::default(), on_event)
}

/// 直接使用主机、端口和授权码连接，并指定连接选项。
pub fn connect_host_with_options<F>(
    host: &str,
    port: u16,
    auth_code: &str,
    options: ConnectOptions,
    on_event: F,
) -> Result<Controller>
where
    F: Fn(RemoteEvent) + Send + Sync + 'static,
{
    let address = format!("{host}:{port}");
    let resolved = (host, port)
        .to_socket_addrs()
        .map_err(|e| Error::Connect(format!("无法解析地址 {address}：{e}")))?
        .next()
        .ok_or_else(|| Error::Connect(format!("地址 {address} 没有可用结果")))?;
    let stream = TcpStream::connect_timeout(&resolved, Duration::from_secs(10))
        .map_err(|e| Error::Connect(format!("无法连接 {address}：{e}")))?;
    connect_stream_with_options(stream, &address, auth_code, options, on_event)
}

/// 在已建立连接的字节流（直连或中继）上完成端到端握手、授权校验与接收线程启动。
fn connect_stream_with_options<F>(
    mut stream: TcpStream,
    address: &str,
    auth_code: &str,
    options: ConnectOptions,
    on_event: F,
) -> Result<Controller>
where
    F: Fn(RemoteEvent) + Send + Sync + 'static,
{
    let mut conn = client_handshake(&mut stream)
        .map_err(|e| Error::Connect(format!("与 {address} 握手失败：{e}")))?;
    let auth = format!("{}{}", AUTH_PREFIX, normalize_auth_code(auth_code));
    conn.send(auth.as_bytes())?;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let reply = conn.recv_until(deadline)?;
        if reply.as_slice() == AUTH_OK {
            break;
        }
        if reply.as_slice() == AUTH_PENDING {
            // 被控端正在等待本机用户点击允许，继续等待最终结果。
            continue;
        }
        let text = String::from_utf8_lossy(&reply);
        if let Some(message) = text.strip_prefix(AUTH_DENIED_PREFIX) {
            return Err(Error::Connect(message.trim().to_string()));
        }
        if let Some(message) = text.strip_prefix(AUTH_ERR_PREFIX) {
            if message.contains("连接码") {
                return Err(Error::Auth);
            }
            return Err(Error::Connect(message.trim().to_string()));
        }
        return Err(Error::Connect(format!("被控端拒绝连接：{}", text.trim())));
    }
    let (sender, mut receiver) = conn.split()?;
    let control = stream.try_clone()?;
    let recv_control = control.try_clone()?;

    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let callback: Arc<dyn Fn(RemoteEvent) + Send + Sync> = Arc::new(on_event);
    let callback_thread = callback.clone();
    let sender: SharedSender = Arc::new(Mutex::new(sender));
    let transfer_callback: TransferCallback = {
        let callback = callback.clone();
        Arc::new(move |update: TransferUpdate| {
            callback(RemoteEvent::File {
                id: update.id,
                name: update.name,
                direction: update.direction.as_str().to_string(),
                transferred: update.transferred,
                total: update.total,
                path: update.path,
                done: update.done,
                error: update.error,
            });
        })
    };
    let transfer = TransferShared::new(
        sender.clone(),
        stop.clone(),
        transfer_callback,
        options.receive_dir.clone(),
    );
    let clipboard_state = if options.clipboard_sync {
        Some(Arc::new(ClipboardState::new()))
    } else {
        None
    };
    let clipboard_thread = match &clipboard_state {
        Some(state) => Some(state.spawn_poll(sender.clone(), stop.clone())?),
        None => None,
    };
    let recv_transfer = transfer.clone();
    let recv_clipboard = clipboard_state.clone();
    let clipboard_sync = options.clipboard_sync;
    let audio_player = if options.play_audio {
        match crate::audio::AudioPlayer::start() {
            Ok(player) => Some(player),
            Err(error) => {
                callback_thread(RemoteEvent::Error {
                    message: format!("无法播放远端声音：{error}"),
                });
                None
            }
        }
    } else {
        None
    };
    let thread = thread::Builder::new()
        .name("nexere-remote-recv".into())
        .spawn(move || {
            let disconnect_reason;
            loop {
                match receiver.recv() {
                    Ok(message) => match message.first().copied() {
                        Some(MSG_FRAME) => match decode_frame_message(&message) {
                            Ok(frame) => callback_thread(RemoteEvent::Frame {
                                width: frame.width,
                                height: frame.height,
                                png: frame.png,
                            }),
                            Err(error) => {
                                callback_thread(RemoteEvent::Error {
                                    message: error.to_string(),
                                });
                                disconnect_reason = error.to_string();
                                break;
                            }
                        },
                        Some(MSG_AUDIO) => {
                            if let Some(player) = audio_player.as_ref() {
                                match decode_audio_message(&message) {
                                    Ok(pcm) => player.push(pcm),
                                    Err(error) => callback_thread(RemoteEvent::Error {
                                        message: error.to_string(),
                                    }),
                                }
                            }
                        }
                        Some(MSG_CLIPBOARD) => {
                            if clipboard_sync {
                                match decode_clipboard_message(&message) {
                                    Ok(text) => {
                                        if let Some(state) = recv_clipboard.as_ref() {
                                            state.handle_remote(&text);
                                        }
                                    }
                                    Err(error) => callback_thread(RemoteEvent::Error {
                                        message: error.to_string(),
                                    }),
                                }
                            }
                        }
                        _ if is_file_message(&message) => {
                            if let Err(error) = recv_transfer.handle_message(&message) {
                                callback_thread(RemoteEvent::Error {
                                    message: error.to_string(),
                                });
                                disconnect_reason = error.to_string();
                                break;
                            }
                        }
                        _ => {
                            callback_thread(RemoteEvent::Error {
                                message: "收到无法识别的远程消息".into(),
                            });
                            disconnect_reason = "收到无法识别的远程消息".into();
                            break;
                        }
                    },
                    Err(error) => {
                        disconnect_reason = error.to_string();
                        break;
                    }
                }
            }
            let stopped_by_user = stop_thread.load(Ordering::SeqCst);
            stop_thread.store(true, Ordering::SeqCst);
            let _ = recv_control.shutdown(Shutdown::Both);
            if !stopped_by_user {
                callback_thread(RemoteEvent::Disconnected {
                    reason: disconnect_reason,
                });
            }
        })?;

    Ok(Controller {
        stop,
        sender,
        transfer,
        control,
        thread: Some(thread),
        clipboard_thread,
    })
}
