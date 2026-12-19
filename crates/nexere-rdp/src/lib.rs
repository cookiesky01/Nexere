//! Nexere 原生 RDP 客户端。
//!
//! 设计要点：
//! - 基于 IronRDP（纯 Rust 实现，不依赖 FreeRDP 动态库，也不需要外部 exe）；
//! - 阻塞式 TCP/TLS 读写放在独立线程，主线程只通过 channel 投递输入、接收画面；
//! - 画面不做全帧推送：把下发的 GraphicsUpdate 矩形合并成脏区域，节流到约 25fps 后只发矩形，
//!   前端用 `putImageData` 贴到 canvas，避免 1600×900 RGBA 每帧 5.7MB 的流量；
//! - 输入走 FastPath：浏览器的 `keyCode`（Windows 虚拟键码）先经 `vk_to_scancode`
//!   转成 PC 扫描码，鼠标用标准五键；
//! - 证书采用 TOFU：首次连接记录 SHA-256 指纹，之后在发送 NLA/CredSSP 凭据前比对，
//!   指纹变化直接拒绝并由上层弹窗确认。

use std::io::Write as _;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context as _};
use ironrdp::connector::connection_activation::{
    ConnectionActivationFactory, ConnectionActivationState,
};
use ironrdp::connector::{self, ConnectionResult, Credentials, Sequence as _};
use ironrdp::displaycontrol::client::DisplayControlClient;
use ironrdp::displaycontrol::pdu::{
    DisplayControlMonitorLayout, DisplayControlPdu, MonitorLayoutEntry, MonitorOrientation,
};
use ironrdp::dvc::DrdynvcClient;
use ironrdp::input::{
    Database as InputDb, MouseButton, MousePosition, Operation, Scancode, WheelRotations,
};
use ironrdp::pdu::gcc::KeyboardType;
use ironrdp::pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp::svc::ChannelFlags;
use ironrdp::svc::SvcProcessorMessages;
use ironrdp_cliprdr::{Client as CliprdrClient, Cliprdr};
use sha2::Digest as _;
use sspi::network_client::reqwest_network_client::ReqwestNetworkClient;

pub mod audio;
pub mod clipboard;
pub mod known_hosts;

/// 供上层直接构造输入操作。
pub use ironrdp::input;

/// 连接到一台 RDP 主机所需的参数。
#[derive(Debug, Clone)]
pub struct RdpOptions {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub domain: Option<String>,
    /// 期望的桌面尺寸（服务端可以改成别的，实际尺寸以 `RdpEvent::Ready` 为准）。
    pub width: u16,
    pub height: u16,
    /// 是否接受自签名证书。Windows 默认就是自签，因此默认 true，指纹会单独抛给上层。
    pub accept_unknown_cert: bool,
    /// 已记录（或用户已确认）的服务器证书指纹；为 `Some` 时必须在发送
    /// 凭据之前匹配，否则以 [`CertMismatch`] 拒绝连接。`None` 表示首次连接，
    /// 由上层在连接成功后记录（TOFU）。
    pub known_fingerprint: Option<String>,
    /// 是否启用剪贴板双向同步（CLIPRDR 通道）。关掉则完全不上报该通道。
    pub clipboard: bool,
    /// 是否播放远端音频（rdpsnd 通道）。没有输出设备时会降级为静音。
    pub audio: bool,
}

impl RdpOptions {
    pub fn new(
        host: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port: 3389,
            username: username.into(),
            password: password.into(),
            domain: None,
            width: 1600,
            height: 900,
            accept_unknown_cert: true,
            known_fingerprint: None,
            clipboard: true,
            audio: true,
        }
    }
}

/// 服务器证书指纹与本地记录不一致。
///
/// 这个错误在 CredSSP/NLA 之前产生，因此不会把密码发给中间人。上层应把它
/// 展示成确认弹窗（显示旧/新指纹），而不是一句普通连接失败。
#[derive(Debug, Clone)]
pub struct CertMismatch {
    pub expected: String,
    pub actual: String,
}

impl std::fmt::Display for CertMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "服务器证书指纹已变化（记录 {}，当前 {}），已拒绝发送凭据",
            self.expected, self.actual
        )
    }
}

impl std::error::Error for CertMismatch {}

/// 会话线程向上层推送的事件。
#[derive(Debug, Clone)]
pub enum RdpEvent {
    /// 握手完成，可以建画布。
    Ready { width: u16, height: u16 },
    /// 一块脏矩形，`rgba` 按行紧密排列，长度 `w * h * 4`。
    Frame {
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        rgba: Vec<u8>,
    },
    /// 服务端证书指纹（SHA-256，冒号分隔大写十六进制），用于 TOFU 记录。
    Fingerprint(String),
    /// 服务端证书指纹与本地记录不一致，连接已在发送凭据前中止。
    CertMismatch { expected: String, actual: String },
    /// 远端剪贴板内容已写入本机，参数为字符数（不携带明文）。
    Clipboard(usize),
    /// 非致命的提示（例如动态分辨率切换被拒、音频设备不可用），前端可显示为一行提示。
    Notice(String),
    /// 服务端主动结束或网络断开，附带原因。
    Closed(String),
}

/// 一个要上报给远端的显示器布局（像素）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct RdpMonitor {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub primary: bool,
}

/// 上层下发给会话线程的指令。
#[derive(Debug)]
pub enum RdpCommand {
    /// 一批输入操作，按顺序生效。
    Input(Vec<Operation>),
    /// 松开全部按键（失焦时调用，避免"粘键"）。
    ReleaseAll,
    /// 请求远端把桌面改成这个尺寸（Display Control 通道）。
    Resize { width: u32, height: u32 },
    /// 请求远端切换到多显示器布局（Display Control 通道）。
    Layout { monitors: Vec<RdpMonitor> },
    /// 主动断开。
    Close,
}

/// 一个正在运行的 RDP 会话。
pub struct RdpHandle {
    tx: Sender<RdpCommand>,
    join: Option<JoinHandle<()>>,
    width: u16,
    height: u16,
}

impl RdpHandle {
    /// 在后台线程里建立连接并开始接收画面。
    ///
    /// `on_event` 在会话线程上被调用，调用方自己保证线程安全（Tauri 里就是直接 emit）。
    pub fn spawn<F>(opts: RdpOptions, on_event: F) -> Self
    where
        F: Fn(RdpEvent) + Send + 'static,
    {
        let (tx, rx) = channel();
        let width = opts.width;
        let height = opts.height;
        let join = std::thread::Builder::new()
            .name("nexere-rdp".into())
            .spawn(move || {
                if let Err(e) = run_session(opts, rx, &on_event) {
                    // 证书不一致要单独上报：界面需要弹确认框，而不是普通错误条。
                    if let Some(m) = e.downcast_ref::<CertMismatch>() {
                        on_event(RdpEvent::CertMismatch {
                            expected: m.expected.clone(),
                            actual: m.actual.clone(),
                        });
                    } else {
                        on_event(RdpEvent::Closed(format!("{e:#}")));
                    }
                }
            })
            .expect("spawn rdp thread");

        Self {
            tx,
            join: Some(join),
            width,
            height,
        }
    }

    /// 会话协商出的真实桌面尺寸（`Ready` 之前是请求值）。
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    pub fn send(&self, cmd: RdpCommand) -> bool {
        self.tx.send(cmd).is_ok()
    }

    /// 请求远端切换桌面分辨率（需要 Display Control 通道协商成功）。
    pub fn resize(&self, width: u32, height: u32) -> bool {
        self.send(RdpCommand::Resize { width, height })
    }

    /// 请求远端应用多显示器布局（至少一个 primary，摆放位置由调用方给出）。
    pub fn layout(&self, monitors: Vec<RdpMonitor>) -> bool {
        self.send(RdpCommand::Layout { monitors })
    }

    pub fn input(&self, ops: Vec<Operation>) -> bool {
        if ops.is_empty() {
            true
        } else {
            self.send(RdpCommand::Input(ops))
        }
    }

    pub fn close(&mut self) {
        let _ = self.tx.send(RdpCommand::Close);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for RdpHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(RdpCommand::Close);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

// ---------------------------------------------------------------------------
// 会话主循环
// ---------------------------------------------------------------------------

/// 把上层给的显示器布局转换为协议 PDU 定义；尺寸自动夹取为协议允许的偶数宽。
fn build_monitor_layout(monitors: &[RdpMonitor]) -> anyhow::Result<DisplayControlMonitorLayout> {
    if monitors.is_empty() {
        return Err(anyhow!("至少需要一个显示器"));
    }
    let primaries = monitors.iter().filter(|m| m.primary).count();
    if primaries != 1 {
        return Err(anyhow!("必须有且只有一个主显示器"));
    }
    let mut entries = Vec::with_capacity(monitors.len());
    for m in monitors {
        let (w, h) = MonitorLayoutEntry::adjust_display_size(m.width, m.height);
        let entry = if m.primary {
            MonitorLayoutEntry::new_primary(w, h)?
        } else {
            MonitorLayoutEntry::new_secondary(w, h)?
        };
        let (left, top) = if m.primary { (0, 0) } else { (m.left, m.top) };
        let orientation = if w > h {
            MonitorOrientation::Landscape
        } else {
            MonitorOrientation::Portrait
        };
        entries.push(
            entry
                .with_position(left, top)?
                .with_orientation(orientation),
        );
    }
    DisplayControlMonitorLayout::new(&entries).map_err(|e| anyhow!(e))
}

/// 通过 Display Control 动态虚拟通道发送多显示器布局。
fn send_monitor_layout<F>(
    stage: &mut ActiveStage,
    framed: &mut UpgradedFramed,
    layout: DisplayControlMonitorLayout,
    emit: &F,
) -> anyhow::Result<()>
where
    F: Fn(RdpEvent),
{
    let channel_id = stage
        .get_dvc::<DisplayControlClient>()
        .and_then(|dvc| dvc.channel_id());
    let Some(channel_id) = channel_id else {
        emit(RdpEvent::Notice("远端不支持多显示器布局切换".to_string()));
        return Ok(());
    };
    let pdu = DisplayControlPdu::MonitorLayout(layout);
    let msgs = match ironrdp::dvc::encode_dvc_messages(
        channel_id,
        vec![Box::new(pdu)],
        ChannelFlags::empty(),
    ) {
        Ok(msgs) => msgs,
        Err(e) => {
            emit(RdpEvent::Notice(format!("多显示器布局编码失败：{e}")));
            return Ok(());
        }
    };
    match stage.encode_dvc_messages(msgs) {
        Ok(frame) => framed.write_all(&frame).context("发送多显示器布局失败")?,
        Err(e) => emit(RdpEvent::Notice(format!("多显示器布局发送失败：{e}"))),
    }
    Ok(())
}

fn run_session<F>(opts: RdpOptions, rx: Receiver<RdpCommand>, emit: &F) -> anyhow::Result<()>
where
    F: Fn(RdpEvent),
{
    // 剪贴板桥必须在 connect 之前建好：CLIPRDR 是静态虚拟通道，要在能力协商阶段
    // 就随 GCC 一起声明给服务端，等服务端分配 channel id，事后补不进去。
    let bridge = if opts.clipboard {
        Some(clipboard::Bridge::new())
    } else {
        None
    };

    // 音频：没有输出设备时只提示一次，会话照常建立。
    let (audio_client, audio_error) = if opts.audio {
        match audio::start() {
            Ok(out) => (
                Some(ironrdp::rdpsnd::client::Rdpsnd::new(Box::new(
                    audio::AudioBackend::new(out),
                ))),
                None,
            ),
            Err(e) => (None, Some(e)),
        }
    } else {
        (None, None)
    };

    let display_control_ready = Arc::new(AtomicBool::new(false));
    let (connection_result, mut framed, fingerprint) = connect(
        &opts,
        bridge.as_ref().map(|b| b.processor()),
        audio_client,
        Arc::clone(&display_control_ready),
    )?;

    if let Some(err) = audio_error {
        emit(RdpEvent::Notice(format!("远端音频已禁用：{err}")));
    }

    if let Some(fp) = fingerprint {
        emit(RdpEvent::Fingerprint(fp));
    }

    // 服务端发起 Deactivation-Reactivation（例如远端改了分辨率）时，要用工厂
    // 重新跑一遍能力交换/连接收尾，才能拿到新的桌面尺寸与 share_id。
    let activation_factory = connection_result.activation_factory.clone();
    let size = connection_result.desktop_size;
    let mut width = size.width;
    let mut height = size.height;
    emit(RdpEvent::Ready { width, height });

    let mut image = DecodedImage::new(
        ironrdp::graphics::image_processing::PixelFormat::RgbA32,
        width,
        height,
    );

    let mut stage = build_stage(connection_result);
    let mut input_db = InputDb::new();

    let mut stride = usize::from(width) * 4;
    let mut dirty: Option<(u16, u16, u16, u16)> = None;
    let mut last_emit = Instant::now();
    let emit_interval = Duration::from_millis(40); // ≈25fps，人眼够用，流量可控
    let mut running = true;
    let mut pending_layout: Option<DisplayControlMonitorLayout> = None;

    while running {
        // 1) 先处理上层指令，避免输入延迟被读超时拖住
        loop {
            match rx.try_recv() {
                Ok(RdpCommand::Input(ops)) => {
                    for op in &ops {
                        if let Operation::MouseMove(p) = op {
                            stage.update_mouse_pos(p.x, p.y);
                        }
                    }
                    let events = input_db.apply(ops);
                    if !events.is_empty() {
                        if let Ok(outputs) = stage.process_fastpath_input(&mut image, &events) {
                            for out in outputs {
                                if let ActiveStageOutput::ResponseFrame(frame) = out {
                                    framed.write_all(&frame).context("发送输入失败")?;
                                }
                            }
                        }
                    }
                }
                Ok(RdpCommand::Resize { width, height }) => {
                    // Display Control 只在协商成功后可用，宽度必须为偶数（MS-RDPEDISP 2.2.2.2.1）。
                    let w = width.clamp(200, 8192) & !1;
                    let h = height.clamp(200, 8192);
                    match stage.encode_resize(w, h, Some(100), None) {
                        Some(Ok(frame)) => {
                            framed.write_all(&frame).context("发送分辨率变更失败")?
                        }
                        Some(Err(e)) => emit(RdpEvent::Notice(format!("分辨率切换失败：{e}"))),
                        // Display Control 未协商 / 服务端不支持时 encode_resize 返回 None。
                        // 之前这里什么都不做：前端选了分辨率、远端尺寸不变，也没有任何提示，
                        // 用户只会觉得"点了没反应"。必须明确告知。
                        None => emit(RdpEvent::Notice("远端不支持动态分辨率切换".to_string())),
                    }
                }
                Ok(RdpCommand::Layout { monitors }) => match build_monitor_layout(&monitors) {
                    Ok(layout) => {
                        if display_control_ready.load(Ordering::Relaxed) {
                            send_monitor_layout(&mut stage, &mut framed, layout, emit)?;
                        } else {
                            // Display Control 的 capabilities 还没到：先记住最新布局，
                            // 主循环检测到通道就绪后再补发，避免客户端在 caps 前发 PDU 被丢弃。
                            pending_layout = Some(layout);
                        }
                    }
                    Err(e) => emit(RdpEvent::Notice(format!("显示器布局无效：{e}"))),
                },
                Ok(RdpCommand::ReleaseAll) => {
                    let events = input_db.release_all();
                    if !events.is_empty() {
                        if let Ok(outputs) = stage.process_fastpath_input(&mut image, &events) {
                            for out in outputs {
                                if let ActiveStageOutput::ResponseFrame(frame) = out {
                                    framed.write_all(&frame).context("释放按键失败")?;
                                }
                            }
                        }
                    }
                }
                Ok(RdpCommand::Close) => {
                    if let Ok(outputs) = stage.graceful_shutdown() {
                        for out in outputs {
                            if let ActiveStageOutput::ResponseFrame(frame) = out {
                                let _ = framed.write_all(&frame);
                            }
                        }
                    }
                    running = false;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => running = false,
            }
        }
        if !running {
            break;
        }
        if pending_layout.is_some() && display_control_ready.load(Ordering::Relaxed) {
            if let Some(layout) = pending_layout.take() {
                send_monitor_layout(&mut stage, &mut framed, layout, emit)?;
            }
        }

        // 1.5) 剪贴板：远端写下来的内容在桥内部已落到本机，这里只上报规模；
        //      本机的新内容则编码成 CLIPRDR 报文回推给远端。
        if let Some(b) = bridge.as_ref() {
            while let Ok(chars) = b.notice_rx.try_recv() {
                emit(RdpEvent::Clipboard(chars));
            }
            while let Ok(msg) = b.rx.try_recv() {
                if let Some(frame) = pump_clipboard(&mut stage, msg) {
                    framed.write_all(&frame).context("发送剪贴板数据失败")?;
                }
            }
        }

        // 2) 读一帧。20ms 超时让我们能及时回到上面的指令处理。
        let (action, payload) = match framed.read_pdu() {
            Ok(v) => v,
            Err(e) if is_timeout(&e) => {
                maybe_emit(
                    &mut dirty,
                    &image,
                    stride,
                    &mut last_emit,
                    emit_interval,
                    emit,
                );
                continue;
            }
            Err(e) => {
                emit(RdpEvent::Closed(format!("连接中断：{e}")));
                return Ok(());
            }
        };

        let outputs = stage.process(&mut image, action, &payload)?;
        for out in outputs {
            match out {
                ActiveStageOutput::ResponseFrame(frame) => {
                    framed.write_all(&frame).context("写响应失败")?;
                }
                ActiveStageOutput::GraphicsUpdate(rect) => {
                    dirty = Some(match dirty {
                        None => (rect.left, rect.top, rect.right, rect.bottom),
                        Some((l, t, r, b)) => (
                            l.min(rect.left),
                            t.min(rect.top),
                            r.max(rect.right),
                            b.max(rect.bottom),
                        ),
                    });
                }
                ActiveStageOutput::Terminate(reason) => {
                    emit(RdpEvent::Closed(format!("服务端结束会话：{reason:?}")));
                    return Ok(());
                }
                ActiveStageOutput::DeactivateAll => {
                    // 服务端要求重新激活（MS-RDPBCGR 1.3.1.3）：必须自己新建激活序列并
                    // 驱动到 Finalized，才能拿到新的桌面尺寸与 share_id。旧实现只把旧尺寸
                    // 的整屏标脏，既没重跑激活，也没重建 image，远程改分辨率后会错位/越界。
                    match reactivate(&mut framed, &activation_factory, &mut stage) {
                        Ok((w, h)) => {
                            width = w;
                            height = h;
                            stride = usize::from(width) * 4;
                            image = DecodedImage::new(
                                ironrdp::graphics::image_processing::PixelFormat::RgbA32,
                                width,
                                height,
                            );
                            // 先让前端把 canvas 调到新尺寸，再标整屏脏；前端 ready 处理是
                            // 同步的，随后的 dirty 取帧时 canvas 已就绪。
                            emit(RdpEvent::Ready { width, height });
                            dirty = Some((0, 0, width.saturating_sub(1), height.saturating_sub(1)));
                        }
                        Err(e) => {
                            emit(RdpEvent::Closed(format!("会话重新激活失败：{e:#}")));
                            return Ok(());
                        }
                    }
                }
                _ => {}
            }
        }

        maybe_emit(
            &mut dirty,
            &image,
            stride,
            &mut last_emit,
            emit_interval,
            emit,
        );
    }

    emit(RdpEvent::Closed("会话已关闭".to_owned()));
    Ok(())
}

/// 驱动一次 Deactivation-Reactivation（MS-RDPBCGR 1.3.1.3）。
///
/// 服务端发 Server Deactivate All 后不会自动恢复画面：客户端要新建
/// `ConnectionActivationSequence`（能力交换 → 连接收尾），把新桌面尺寸和 share_id
/// 从 `Finalized` 状态里取出来。返回 `(width, height)`；share_id 直接写回 stage。
///
/// 读循环用 `read_by_hint`，与主循环一样会吃 20ms 读超时；超时说明对端还没发下一帧，
/// 重试即可（`Framed` 会把半包留在缓冲里，不会丢字节）。整体 10 秒上限避免对端
/// 半死不活时让会话线程永久卡在重新激活里。
fn reactivate(
    framed: &mut UpgradedFramed,
    activation_factory: &ConnectionActivationFactory,
    stage: &mut ActiveStage,
) -> anyhow::Result<(u16, u16)> {
    use ironrdp::core::WriteBuf;

    let mut activation = activation_factory.create();
    let mut buf = WriteBuf::new();
    let deadline = Instant::now() + Duration::from_secs(10);

    loop {
        if let ConnectionActivationState::Finalized {
            desktop_size,
            share_id,
            ..
        } = activation.connection_activation_state()
        {
            stage.set_share_id(share_id);
            return Ok((desktop_size.width, desktop_size.height));
        }
        if matches!(
            activation.connection_activation_state(),
            ConnectionActivationState::Consumed
        ) {
            return Err(anyhow!("重新激活序列已结束但没有拿到新的桌面尺寸"));
        }
        if Instant::now() > deadline {
            return Err(anyhow!("重新激活超时（10 秒内没有完成）"));
        }

        buf.clear();
        let written = if let Some(hint) = activation.next_pdu_hint() {
            match framed.read_by_hint(hint) {
                Ok(pdu) => activation
                    .step(&pdu, &mut buf)
                    .map_err(|e| anyhow!("处理重新激活 PDU 失败：{e}"))?,
                Err(e) if is_timeout(&e) => continue,
                Err(e) => return Err(e).context("读取重新激活 PDU 失败"),
            }
        } else {
            activation
                .step_no_input(&mut buf)
                .map_err(|e| anyhow!("生成重新激活 PDU 失败：{e}"))?
        };
        if let Some(len) = written.size() {
            framed
                .write_all(&buf[..len])
                .context("发送重新激活响应失败")?;
        }
    }
}

/// 把剪贴板桥产出的 CLIPRDR 消息交给通道处理器，并编码成可直接写 socket 的完整帧。
///
/// 返回 `None` 表示这条消息不需要发（通道未协商成功、或该消息类型本模块不处理）。
fn pump_clipboard(
    stage: &mut ActiveStage,
    msg: ironrdp_cliprdr::backend::ClipboardMessage,
) -> Option<Vec<u8>> {
    use ironrdp_cliprdr::backend::ClipboardMessage;

    // 借用分两段：先拿 &mut 处理器产出报文，再释放借用去编码 ——
    // 两个方法都要 &mut/& 同一份静态通道集合，不能同时持有。
    let messages: SvcProcessorMessages<Cliprdr<CliprdrClient>> = {
        let processor = stage.get_svc_processor_mut::<Cliprdr<CliprdrClient>>()?;
        match msg {
            ClipboardMessage::SendInitiateCopy(formats) => {
                processor.initiate_copy(&formats).ok()?
            }
            ClipboardMessage::SendFormatData(data) => processor.submit_format_data(data).ok()?,
            ClipboardMessage::SendInitiatePaste(id) => processor.initiate_paste(id).ok()?,
            ClipboardMessage::SendInitiateFileCopy(files) => {
                processor.initiate_file_copy(files).ok()?
            }
            ClipboardMessage::SendFileContentsRequest(request) => {
                processor.request_file_contents(request).ok()?
            }
            ClipboardMessage::SendFileContentsResponse(response) => {
                processor.submit_file_contents(response).ok()?
            }
            _ => return None,
        }
    };

    stage.process_svc_processor_messages(messages).ok()
}

/// 到点就把脏矩形打包发出去。
fn maybe_emit<F>(
    dirty: &mut Option<(u16, u16, u16, u16)>,
    image: &DecodedImage,
    stride: usize,
    last_emit: &mut Instant,
    interval: Duration,
    emit: &F,
) where
    F: Fn(RdpEvent),
{
    if dirty.is_none() || last_emit.elapsed() < interval {
        return;
    }
    if let Some((l, t, r, b)) = dirty.take() {
        let w = r.saturating_sub(l).saturating_add(1);
        let h = b.saturating_sub(t).saturating_add(1);
        if w == 0 || h == 0 {
            return;
        }
        if let Some(rgba) = crop_rgba(image.data(), stride, l, t, w, h, image.height()) {
            emit(RdpEvent::Frame {
                x: l,
                y: t,
                width: w,
                height: h,
                rgba,
            });
        }
    }
    *last_emit = Instant::now();
}

/// 从整幅 RGBA 缓冲里裁一块出来（逐行拷贝，避免带出行 padding）。
fn crop_rgba(
    data: &[u8],
    stride: usize,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    img_height: u16,
) -> Option<Vec<u8>> {
    let (x, y, w, h) = (
        usize::from(x),
        usize::from(y),
        usize::from(w),
        usize::from(h),
    );
    if y + h > usize::from(img_height) {
        return None;
    }
    // 横向也要挡：只判断 `end <= data.len()` 会把下一行的像素读进来（真实踩过的坑）
    let row_px = stride / 4;
    if x + w > row_px {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for row in y..y + h {
        let start = row * stride + x * 4;
        let end = start + w * 4;
        if end > data.len() {
            return None;
        }
        out.extend_from_slice(&data[start..end]);
    }
    Some(out)
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
    )
}

fn build_stage(result: ConnectionResult) -> ActiveStage {
    ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build()
}

// ---------------------------------------------------------------------------
// 连接：TCP → TLS → CredSSP/NLA 协商
// ---------------------------------------------------------------------------

type UpgradedFramed =
    ironrdp_blocking::Framed<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>;
/// TLS 升级后的三样东西：可读写的流、服务端公钥（CredSSP 要）、证书指纹（给人看的）。
type TlsUpgrade = (
    rustls::StreamOwned<rustls::ClientConnection, TcpStream>,
    Vec<u8>,
    Option<String>,
);

/// 握手阶段（TCP 已连上后等 X.224 / TLS / CredSSP 响应）的读超时。
///
/// 不能沿用主循环的 20ms：服务端证书与 CredSSP 往返在真实网络里动辄几十到
/// 几百毫秒，20ms 会让绝大多数非本机连接在握手阶段就失败，并被错误地报成
/// "NLA/CredSSP 认证失败（检查账号密码或域）"。这里给足 10 秒，既容忍慢链路，
/// 又不会让对端静默挂死时线程永远卡在 read 上。
const HANDSHAKE_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// 会话主循环轮询超时：等不到服务端数据时用它醒来处理输入/控制命令。
const POLL_READ_TIMEOUT: Duration = Duration::from_millis(20);

/// 把底层 TCP 读超时切到握手用的长超时。
///
/// 单独成函数是为了让 `connect` 的时序可读、可测：握手开始前设长超时，
/// `connect_finalize` 成功后再切回 `POLL_READ_TIMEOUT`。
fn set_handshake_timeout(stream: &TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(HANDSHAKE_READ_TIMEOUT))
}

/// 把底层 TCP 读超时切回主循环轮询用的 20ms。
fn set_poll_timeout(stream: &TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(POLL_READ_TIMEOUT))
}

fn connect(
    opts: &RdpOptions,
    clip: Option<Cliprdr<CliprdrClient>>,
    audio: Option<ironrdp::rdpsnd::client::Rdpsnd>,
    display_control_ready: Arc<AtomicBool>,
) -> anyhow::Result<(ConnectionResult, UpgradedFramed, Option<String>)> {
    let config = connector_config(opts);
    let addrs = resolve(&opts.host, opts.port)?;

    // 逐个地址尝试：Windows 上 localhost 常同时解析出 ::1 和 127.0.0.1，只试第一个
    // 可能连到没监听的那个地址而误报连接失败。
    let (tcp, _addr) = connect_any(&addrs, Duration::from_secs(10))
        .with_context(|| format!("连接 {}:{} 失败", opts.host, opts.port))?;
    tcp.set_nodelay(true).ok();
    // 握手阶段用 10s 读超时（不能用 20ms 轮询超时，见 HANDSHAKE_READ_TIMEOUT 注释）。
    // 主循环的 20ms 轮询超时在 connect_finalize 成功后由 set_poll_timeout 切回。
    let _ = set_handshake_timeout(&tcp);
    let client_addr = tcp.local_addr().context("读取本地地址失败")?;

    let mut framed = ironrdp_blocking::Framed::new(tcp);
    let mut connector = connector::ClientConnector::new(config, client_addr);

    // 剪贴板通道在这里挂进去：GCC 的 Client Network Data 会列出 CLIPRDR，
    // 服务端回 Server Network Data 时再分配 channel id。
    if let Some(processor) = clip {
        connector.static_channels.insert(processor);
    }

    // 显示控制走动态虚拟通道（DRDYNVC），必须在协商阶段挂上，
    // 服务端回 capabilities 之后 encode_resize 才有意义。
    if let Some(processor) = audio {
        connector.static_channels.insert(processor);
    }

    let display_control = DisplayControlClient::new(move |_caps| {
        display_control_ready.store(true, Ordering::Relaxed);
        Ok(Vec::new())
    });
    connector
        .static_channels
        .insert(DrdynvcClient::new().with_dynamic_channel(display_control));
    let should_upgrade =
        ironrdp_blocking::connect_begin(&mut framed, &mut connector).context("RDP 握手失败")?;

    let initial = framed.into_inner_no_leftover();
    let (tls_stream, server_key, fingerprint) =
        tls_upgrade(initial, opts.host.clone(), opts.accept_unknown_cert)
            .context("TLS 握手失败")?;

    // TLS 升级后的 CredSSP/NLA 协商同样是"握手阶段"，读超时必须保持长超时
    // （tls_upgrade 里已设过一次；这里再显式确保，之后切回 20ms 才安全）。
    let _ = set_handshake_timeout(&tls_stream.sock);

    // TOFU：在 connect_finalize（NLA/CredSSP，会发送密码/凭据）之前比对指纹。
    // 不匹配就直接中止，绝不让凭据落到一个换了证书的服务端手里。
    if let Some(expected) = opts.known_fingerprint.as_deref() {
        let actual = fingerprint.as_deref().unwrap_or_default();
        if !known_hosts::fingerprint_matches(expected, actual) {
            return Err(CertMismatch {
                expected: expected.to_string(),
                actual: actual.to_string(),
            }
            .into());
        }
    }

    let upgraded = ironrdp_blocking::mark_as_upgraded(should_upgrade, &mut connector);
    let mut framed = ironrdp_blocking::Framed::new(tls_stream);
    let mut net = ReqwestNetworkClient;

    let result = ironrdp_blocking::connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut net,
        opts.host.clone().into(),
        server_key,
        None,
    )
    .context("NLA/CredSSP 认证失败（检查账号密码或域）")?;

    // 凭据认证完成，会话即将进入主循环：此刻才把读超时切回 20ms 轮询。
    // 用 get_inner_mut 只改底层 socket 的超时，不消耗 Framed 里可能已经
    // 预读到的服务端数据（initial update 等），避免丢帧。
    {
        let (tls, _leftover) = framed.get_inner_mut();
        let _ = set_poll_timeout(&tls.sock);
    }

    Ok((result, framed, fingerprint))
}

fn connector_config(opts: &RdpOptions) -> connector::Config {
    connector::Config {
        credentials: Credentials::UsernamePassword {
            username: opts.username.clone(),
            password: opts.password.clone(),
        },
        domain: opts.domain.clone(),
        // 与官方示例一致：握手阶段本身走的这层 TLS 就是 CredSSP 需要的通道。
        enable_tls: false,
        enable_credssp: true,
        keyboard_type: KeyboardType::IbmEnhanced,
        keyboard_subtype: 0,
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: connector::DesktopSize {
            width: opts.width,
            height: opts.height,
        },
        bitmap: None,
        client_build: 0,
        client_name: "Nexere".to_owned(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_owned(),
        platform: platform(),
        // 关掉位图光标，让远端直接把光标画进画面，缩放后不会错位。
        enable_server_pointer: false,
        request_data: None,
        autologon: false,
        enable_audio_playback: false,
        compression_type: None,
        pointer_software_rendering: true,
        multitransport_flags: None,
        performance_flags: Default::default(),
        desktop_scale_factor: 0,
        hardware_id: None,
        license_cache: None,
        timezone_info: Default::default(),
        alternate_shell: String::new(),
        work_dir: String::new(),
    }
}

fn platform() -> MajorPlatformType {
    #[cfg(windows)]
    {
        MajorPlatformType::WINDOWS
    }
    #[cfg(target_os = "macos")]
    {
        MajorPlatformType::MACINTOSH
    }
    #[cfg(target_os = "linux")]
    {
        MajorPlatformType::UNIX
    }
    #[cfg(target_os = "android")]
    {
        MajorPlatformType::ANDROID
    }
    #[cfg(not(any(
        windows,
        target_os = "macos",
        target_os = "linux",
        target_os = "android"
    )))]
    {
        MajorPlatformType::UNIX
    }
}

fn resolve(host: &str, port: u16) -> anyhow::Result<Vec<SocketAddr>> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .with_context(|| format!("解析主机 {host} 失败"))?
        .collect();
    if addrs.is_empty() {
        return Err(anyhow!("主机 {host} 没有可用的 A/AAAA 记录"));
    }
    Ok(addrs)
}

/// 按顺序尝试解析出来的每个地址，返回第一个连上的流及其地址。
///
/// 某个地址拒绝连接/超时不会直接失败：继续试下一个，全部失败才把最后一个错误抛出。
fn connect_any(
    addrs: &[SocketAddr],
    timeout: Duration,
) -> std::io::Result<(TcpStream, SocketAddr)> {
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(addr, timeout) {
            Ok(stream) => return Ok((stream, *addr)),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "没有可用的目标地址")
    }))
}

// rustls 0.23 把 `ClientConfig::builder()` 标了 deprecated，推荐显式传 crypto provider。
// 这里没有自己指定 provider（依赖 rustls 的默认特性），所以先沿用旧写法。
#[allow(deprecated)]
fn tls_upgrade(
    stream: TcpStream,
    server_name: String,
    accept_unknown: bool,
) -> anyhow::Result<TlsUpgrade> {
    let mut config = if accept_unknown {
        // 自签名在 Windows 上是常态：接受，但把指纹抛给上层做 TOFU 记录。
        rustls::client::ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoCertVerify))
            .with_no_client_auth()
    } else {
        let mut roots = rustls::RootCertStore::empty();
        for cert in rustls_native_certs::load_native_certs().certs {
            roots.add(cert).ok();
        }
        rustls::client::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth()
    };
    // CredSSP 明确不支持 TLS 会话复用。
    config.resumption = rustls::client::Resumption::disabled();

    // TLS 握手（读对端证书/ServerHello 等）属于握手阶段，用长超时；
    // 20ms 的轮询超时只能在 connect_finalize 成功、进入主循环后启用。
    let _ = set_handshake_timeout(&stream);
    let name = server_name.clone().try_into().context("非法的服务器名称")?;
    let client = rustls::ClientConnection::new(Arc::new(config), name)?;
    let mut tls = rustls::StreamOwned::new(client, stream);
    // 不 flush 的话对端证书可能还没到达。
    tls.flush()?;

    let cert = tls
        .conn
        .peer_certificates()
        .and_then(|c| c.first())
        .context("对端没有提供证书")?;

    let fingerprint = Some(sha256_fingerprint(cert.as_ref()));
    let key = extract_public_key(cert.as_ref())?;
    Ok((tls, key, fingerprint))
}

fn extract_public_key(cert: &[u8]) -> anyhow::Result<Vec<u8>> {
    use x509_cert::der::Decode as _;
    let parsed = x509_cert::Certificate::from_der(cert)?;
    let bits = parsed
        .tbs_certificate
        .subject_public_key_info
        .subject_public_key;
    Ok(bits
        .as_bytes()
        .context("证书公钥不是对齐的 BIT STRING")?
        .to_owned())
}

/// 证书 DER 的 SHA-256，冒号分隔大写十六进制（与 `openssl x509 -fingerprint -sha256` 一致）。
pub fn sha256_fingerprint(der: &[u8]) -> String {
    let digest = sha2::Sha256::digest(der);
    digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

#[derive(Debug)]
struct NoCertVerify;

impl rustls::client::danger::ServerCertVerifier for NoCertVerify {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        vec![
            rustls::SignatureScheme::RSA_PKCS1_SHA1,
            rustls::SignatureScheme::ECDSA_SHA1_Legacy,
            rustls::SignatureScheme::RSA_PKCS1_SHA256,
            rustls::SignatureScheme::ECDSA_NISTP256_SHA256,
            rustls::SignatureScheme::RSA_PKCS1_SHA384,
            rustls::SignatureScheme::ECDSA_NISTP384_SHA384,
            rustls::SignatureScheme::RSA_PKCS1_SHA512,
            rustls::SignatureScheme::ECDSA_NISTP521_SHA512,
            rustls::SignatureScheme::RSA_PSS_SHA256,
            rustls::SignatureScheme::RSA_PSS_SHA384,
            rustls::SignatureScheme::RSA_PSS_SHA512,
            rustls::SignatureScheme::ED25519,
            rustls::SignatureScheme::ED448,
        ]
    }
}

// ---------------------------------------------------------------------------
// 前端辅助：把浏览器的 keyCode / button 翻译成 IronRDP 操作
// ---------------------------------------------------------------------------

/// 浏览器的 `keyCode`（Windows 虚拟键码）→ PC 扫描码集合 1。
///
/// RDP 只认扫描码，浏览器给的是虚拟键码，两者**不是**一个东西：
/// 比如 'A' 的 VK 是 0x41，扫描码却是 0x1E。早先直接拿 VK 当扫描码发，
/// 结果远端收到的是一串乱七八糟的键。这里按标准布局做一张表。
///
/// 扩展键（方向键、小键盘除号、Win 键等）用 ironrdp 的约定编码：
/// 最高两位是 `0xE000`。
fn vk_to_scancode(vk: u16) -> Option<u16> {
    const EXT: u16 = 0xE000;

    // A-Z 按 VK 顺序排列的扫描码
    const LETTERS: [u8; 26] = [
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
    ];
    // 主键盘 1-9,0（扫描码按物理位置排，不是按数值）
    const DIGITS: [u8; 10] = [0x0B, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A];
    // 小键盘 0-9
    const NUMPAD: [u8; 10] = [0x52, 0x4F, 0x50, 0x51, 0x4B, 0x4C, 0x4D, 0x47, 0x48, 0x49];
    // F1-F12
    const FUNC: [u8; 12] = [
        0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x57, 0x58,
    ];

    let sc = match vk {
        0x41..=0x5A => u16::from(LETTERS[usize::from(vk - 0x41)]),
        0x30..=0x39 => u16::from(DIGITS[usize::from(vk - 0x30)]),
        0x60..=0x69 => u16::from(NUMPAD[usize::from(vk - 0x60)]),
        0x70..=0x7B => u16::from(FUNC[usize::from(vk - 0x70)]),

        // 编辑键与空白/退格
        0x08 => 0x0E, // Backspace
        0x09 => 0x0F, // Tab
        0x0D => 0x1C, // Enter
        0x1B => 0x01, // Esc
        0x20 => 0x39, // Space

        // 修饰键
        0x10 => 0x2A, // Shift
        0x11 => 0x1D, // Ctrl
        0x12 => 0x38, // Alt
        0x14 => 0x3A, // CapsLock
        0x90 => 0x45, // NumLock
        0x91 => 0x46, // ScrollLock

        // 扩展键
        0x21 => EXT | 0x49, // PageUp
        0x22 => EXT | 0x51, // PageDown
        0x23 => EXT | 0x4F, // End
        0x24 => EXT | 0x47, // Home
        0x25 => EXT | 0x4B, // ←
        0x26 => EXT | 0x48, // ↑
        0x27 => EXT | 0x4D, // →
        0x28 => EXT | 0x50, // ↓
        0x2D => EXT | 0x52, // Insert
        0x2E => EXT | 0x53, // Delete
        0x5B => EXT | 0x5B, // 左 Win
        0x5C => EXT | 0x5C, // 右 Win
        0x5D => EXT | 0x5D, // 菜单键
        0x6F => EXT | 0x35, // 小键盘 /

        // 小键盘运算键
        0x6A => 0x37, // *
        0x6B => 0x4E, // +
        0x6D => 0x4A, // -
        0x6E => 0x53, // .

        // OEM 符号键（美式布局的物理位置）
        0xBA => 0x27, // ; :
        0xBB => 0x0D, // = +
        0xBC => 0x33, // , <
        0xBD => 0x0C, // - _
        0xBE => 0x34, // . >
        0xBF => 0x35, // / ?
        0xC0 => 0x29, // ` ~
        0xDB => 0x1A, // [ {
        0xDC => 0x2B, // \ |
        0xDD => 0x1B, // ] }
        0xDE => 0x28, // ' "

        _ => return None,
    };
    Some(sc)
}

/// 浏览器键盘事件 → FastPath 操作。
///
/// 入参是 `KeyboardEvent.keyCode`（Windows 虚拟键码），内部换成扫描码再发，
/// 没收录的键返回 `None`，由调用方直接忽略。
pub fn key_operation(key_code: u16, pressed: bool) -> Option<Operation> {
    if key_code == 0 {
        return None;
    }
    let sc = Scancode::from(vk_to_scancode(key_code)?);
    Some(if pressed {
        Operation::KeyPressed(sc)
    } else {
        Operation::KeyReleased(sc)
    })
}

/// Ctrl+Alt+Del 组合键（远端锁屏/任务管理器）。
///
/// 不能把它当 VK 0x1D 去查 `vk_to_scancode`：0x1D 是扫描码不是虚拟键码，旧实现会
/// 在 `.unwrap()` 上 panic；而 0x38 会被当成 VK '8' 映射成错误的扫描码。这里直接按
/// 扫描码构造：Ctrl 0x1D、Alt 0x38、Delete 为扩展键 EXT|0x53。
pub fn ctrl_alt_del() -> Vec<Operation> {
    let ctrl = Scancode::from((false, 0x1D));
    let alt = Scancode::from((false, 0x38));
    let del = Scancode::from((true, 0x53));
    vec![
        Operation::KeyPressed(ctrl),
        Operation::KeyPressed(alt),
        Operation::KeyPressed(del),
        Operation::KeyReleased(del),
        Operation::KeyReleased(alt),
        Operation::KeyReleased(ctrl),
    ]
}

pub fn mouse_move(x: u16, y: u16) -> Operation {
    Operation::MouseMove(MousePosition { x, y })
}

/// `button`：0 左、1 中、2 右（浏览器 `MouseEvent.button`）。
pub fn mouse_button(button: u8, pressed: bool) -> Option<Operation> {
    let b = match button {
        0 => MouseButton::Left,
        1 => MouseButton::Middle,
        2 => MouseButton::Right,
        3 => MouseButton::X1,
        4 => MouseButton::X2,
        _ => return None,
    };
    Some(if pressed {
        Operation::MouseButtonPressed(b)
    } else {
        Operation::MouseButtonReleased(b)
    })
}

pub fn mouse_wheel(delta: f32) -> Option<Operation> {
    if delta == 0.0 {
        return None;
    }
    // 浏览器一格滚轮 ≈ 100px，Windows 一格 = 120 单位（WHEEL_DELTA）。
    let notches = (delta / 100.0).round().clamp(-10.0, 10.0) as i16;
    if notches == 0 {
        return None;
    }
    Some(Operation::WheelRotations(WheelRotations {
        rotation_units: notches.saturating_mul(120),
        is_vertical: true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4×3 的假缓冲，每个像素填 (x, y, 0, 255)，方便断言裁出来的块对不对。
    fn fake_image(w: usize, h: usize) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                v[i] = x as u8;
                v[i + 1] = y as u8;
                v[i + 2] = 0;
                v[i + 3] = 255;
            }
        }
        v
    }

    #[test]
    fn crop_takes_requested_rect() {
        let data = fake_image(4, 3);
        let out = crop_rgba(&data, 4 * 4, 1, 1, 2, 2, 3).expect("合法矩形应裁成功");
        assert_eq!(out.len(), 2 * 2 * 4);
        // 左上角应是 (1,1)
        assert_eq!(&out[0..4], &[1, 1, 0, 255]);
        // 右上角应是 (2,1)
        assert_eq!(&out[4..8], &[2, 1, 0, 255]);
        // 左下角应是 (1,2)
        assert_eq!(&out[8..12], &[1, 2, 0, 255]);
    }

    #[test]
    fn crop_rejects_out_of_bounds() {
        let data = fake_image(4, 3);
        // 右下超出高度
        assert!(crop_rgba(&data, 16, 0, 2, 4, 2, 3).is_none());
        // 右侧超出宽度
        assert!(crop_rgba(&data, 16, 3, 0, 2, 1, 3).is_none());
    }

    #[test]
    fn empty_rect_is_ignored() {
        let data = fake_image(4, 3);
        // 宽度为 0 的矩形不该被当成一帧
        let out = crop_rgba(&data, 16, 0, 0, 0, 1, 3);
        assert_eq!(out.map(|v| v.len()), Some(0));
    }

    #[test]
    fn fingerprint_is_colon_separated_uppercase() {
        let fp = sha256_fingerprint(b"nexere");
        // 32 字节 → 95 个字符（64 个十六进制 + 31 个冒号）
        assert_eq!(fp.len(), 95);
        assert!(fp.split(':').count() == 32);
        assert!(fp.chars().all(|c| c.is_ascii_hexdigit() || c == ':'));
        assert!(fp.chars().all(|c| !c.is_ascii_lowercase()));
    }

    #[test]
    fn key_operation_maps_vk_to_scancode() {
        // VK 65 = 'A'，必须能产出按下/抬起两种操作
        assert!(matches!(
            key_operation(65, true),
            Some(Operation::KeyPressed(_))
        ));
        assert!(matches!(
            key_operation(65, false),
            Some(Operation::KeyReleased(_))
        ));
        // 0 是无效键码，不该发出去
        assert!(key_operation(0, true).is_none());

        // 'A' 的扫描码是 0x1E，不是 VK 的 0x41
        match key_operation(65, true) {
            Some(Operation::KeyPressed(sc)) => assert_eq!(sc.as_u8(), (false, 0x1E)),
            other => panic!("期望 'A' 的按下操作，实际 {other:?}"),
        }

        // 方向键是扩展键：扫描码 0x4B 且 extended 置位
        match key_operation(0x25, true) {
            Some(Operation::KeyPressed(sc)) => assert_eq!(sc.as_u8(), (true, 0x4B)),
            other => panic!("期望左方向键操作，实际 {other:?}"),
        }

        // 表里没有的键直接丢弃，别发瞎码
        assert!(key_operation(0xFF, true).is_none());
    }

    #[test]
    fn wheel_delta_converts_to_notches() {
        // 一格滚轮 100px → 120 单位（WHEEL_DELTA）
        match mouse_wheel(100.0) {
            Some(Operation::WheelRotations(r)) => assert_eq!(r.rotation_units, 120),
            other => panic!("期望滚轮操作，实际 {other:?}"),
        }
        assert!(mouse_wheel(0.0).is_none());
    }

    /// 回归：握手阶段不能用 20ms 轮询超时。
    ///
    /// 真实网络里等 X.224 / TLS / CredSSP 响应动辄几十到几百毫秒，20ms 会让
    /// 绝大多数非本机连接在握手阶段就失败并被误报成"NLA/CredSSP 认证失败"。
    /// 这里起一个 150ms 后才回一个字节的 loopback 服务端，验证：
    /// - 握手超时被设成 10s，远大于轮询超时；
    /// - 握手超时下 read 能等到 150ms 后的数据（若是 20ms 会提前超时失败）；
    /// - `set_poll_timeout` 能把超时切回 20ms，主循环轮询不受影响。
    #[test]
    fn handshake_read_timeout_is_long_and_switches_back_to_poll() {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accept = std::thread::spawn(move || {
            let mut s = listener.accept().unwrap().0;
            // 模拟慢对端：超过 20ms 轮询超时、但远小于 10s 握手超时才响应
            std::thread::sleep(Duration::from_millis(150));
            let _ = s.write_all(b"x");
            s
        });
        let mut client = TcpStream::connect(addr).unwrap();

        set_handshake_timeout(&client).unwrap();
        assert_eq!(
            client.read_timeout().unwrap(),
            Some(HANDSHAKE_READ_TIMEOUT),
            "握手阶段读超时应为长超时"
        );
        assert!(HANDSHAKE_READ_TIMEOUT > POLL_READ_TIMEOUT * 10);

        let t0 = std::time::Instant::now();
        let mut buf = [0u8; 1];
        client.read_exact(&mut buf).expect("长超时下应能等到慢响应");
        let waited = t0.elapsed();
        assert_eq!(buf[0], b'x');
        assert!(
            waited >= Duration::from_millis(100),
            "握手读在 {waited:?} 就返回了，说明服务端并未延迟或超时被提前触发"
        );
        // 保留服务端 socket：若现在关掉，对端 EOF 会让下一次 read 返回 Ok(0)，
        // 测不到 20ms 轮询超时。
        let _server = accept.join().unwrap();

        // 握手成功后主循环要能切回 20ms 轮询：空等时应快速超时返回
        set_poll_timeout(&client).unwrap();
        assert_eq!(
            client.read_timeout().unwrap(),
            Some(POLL_READ_TIMEOUT),
            "主循环轮询超时应为 20ms"
        );
        let t1 = std::time::Instant::now();
        let err = client.read(&mut buf).unwrap_err();
        let poll_waited = t1.elapsed();
        assert!(
            matches!(
                err.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
            "轮询读应快速超时：{err:?}"
        );
        assert!(
            poll_waited < Duration::from_secs(2),
            "20ms 轮询超时没有生效，等了 {poll_waited:?}"
        );
    }

    /// 回归：旧实现把扫描码 0x1D 当虚拟键码查表得到 None 后 unwrap，点
    /// "Ctrl+Alt+Del" 按钮会 panic（且当时持有 RDP 会话表互斥锁，会把整张表毒化）。
    #[test]
    fn ctrl_alt_del_uses_ctrl_alt_delete_scancodes() {
        let ops = ctrl_alt_del();
        let keys: Vec<(bool, u8)> = ops
            .iter()
            .map(|op| match op {
                Operation::KeyPressed(sc) | Operation::KeyReleased(sc) => sc.as_u8(),
                other => panic!("Ctrl+Alt+Del 不应包含非按键操作：{other:?}"),
            })
            .collect();
        assert_eq!(
            keys,
            vec![
                (false, 0x1D), // Ctrl 按下
                (false, 0x38), // Alt 按下
                (true, 0x53),  // Delete 按下（扩展键）
                (true, 0x53),
                (false, 0x38),
                (false, 0x1D),
            ]
        );
        // 每个键都成对按下/抬起，避免远端卡键
        assert!(matches!(ops[0], Operation::KeyPressed(_)));
        assert!(matches!(ops[1], Operation::KeyPressed(_)));
        assert!(matches!(ops[2], Operation::KeyPressed(_)));
        assert!(matches!(ops[3], Operation::KeyReleased(_)));
        assert!(matches!(ops[4], Operation::KeyReleased(_)));
        assert!(matches!(ops[5], Operation::KeyReleased(_)));
    }

    /// 回归：旧实现只尝试 `to_socket_addrs()` 的第一个地址；Windows 上 localhost
    /// 同时解析出 ::1 与 127.0.0.1 时，可能连到未监听的地址而误报连接失败。
    #[test]
    fn connect_any_falls_back_to_next_resolved_address() {
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live_addr = live.local_addr().unwrap();
        let accept = std::thread::spawn(move || {
            let _ = live.accept();
        });

        let (_stream, addr) = connect_any(&[dead_addr, live_addr], Duration::from_millis(500))
            .expect("应回落到第二个可达地址");
        assert_eq!(addr, live_addr);
        accept.join().unwrap();
    }

    #[test]
    fn monitor_layout_builds_positions_and_validates() {
        let monitors = [
            RdpMonitor {
                width: 1600,
                height: 900,
                left: 0,
                top: 0,
                primary: true,
            },
            RdpMonitor {
                width: 1601, // 奇数宽会被自动对齐为偶数
                height: 900,
                left: 1600,
                top: 0,
                primary: false,
            },
            RdpMonitor {
                width: 1280,
                height: 720,
                left: 0,
                top: 900,
                primary: false,
            },
        ];
        let layout = build_monitor_layout(&monitors).expect("合法布局应可构建");
        assert_eq!(layout.monitors().len(), 3);
        assert!(layout.monitors()[0].is_primary());
        assert_eq!(layout.monitors()[0].position(), Some((0, 0)));
        assert_eq!(layout.monitors()[0].dimensions(), (1600, 900));
        assert!(!layout.monitors()[1].is_primary());
        assert_eq!(layout.monitors()[1].position(), Some((1600, 0)));
        assert_eq!(layout.monitors()[1].dimensions(), (1600, 900));
        assert_eq!(layout.monitors()[2].position(), Some((0, 900)));

        let no_primary = [RdpMonitor {
            width: 800,
            height: 600,
            left: 0,
            top: 0,
            primary: false,
        }];
        assert!(build_monitor_layout(&no_primary).is_err());

        let two_primaries = [
            RdpMonitor {
                width: 800,
                height: 600,
                left: 0,
                top: 0,
                primary: true,
            },
            RdpMonitor {
                width: 800,
                height: 600,
                left: 800,
                top: 0,
                primary: true,
            },
        ];
        assert!(build_monitor_layout(&two_primaries).is_err());
        assert!(build_monitor_layout(&[]).is_err());
    }

    #[test]
    fn resolve_keeps_all_candidate_addresses() {
        let addrs = resolve("127.0.0.1", 3389).unwrap();
        assert_eq!(addrs, vec![SocketAddr::from(([127, 0, 0, 1], 3389))]);
        assert!(!resolve("localhost", 3389).unwrap().is_empty());
        assert!(resolve("127.0.0.1", 0).is_ok());
    }
}
