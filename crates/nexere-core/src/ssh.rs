//! SSH 连接：握手、主机指纹校验、认证、执行命令、开交互式 shell。
//!
//! 这里刻意把「主机密钥校验」放在**认证之前**：如果指纹不对，我们根本不会
//! 把密码或私钥发出去，避免密码被中间人截获。

use crate::known_hosts::{fingerprint_of, KnownHosts};
use crate::model::{AuthMethod, Host};
use crate::{Error, Result};
use russh::client;
use russh::keys::{load_secret_key, PrivateKeyWithHashAlg};
use russh::ChannelMsg;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 是否启用 X11 转发，以及本机 X 服务器地址（如 `127.0.0.1:0` / `:0`）。
/// 设为 `None` 表示关闭；由桌面端的服务端偏好同步过来。
static X11_DISPLAY: Mutex<Option<String>> = Mutex::new(None);
static X11_COOKIE_SEQ: AtomicU64 = AtomicU64::new(1);

/// 设置本机 X11 显示地址；空字符串/None 关闭 X11 转发。
pub fn set_x11_display(display: Option<String>) {
    let value = display
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Ok(mut slot) = X11_DISPLAY.lock() {
        *slot = value;
    }
}

/// 当前 X11 显示地址。
pub fn x11_display() -> Option<String> {
    X11_DISPLAY.lock().ok().and_then(|g| g.clone())
}

/// 解析 `[host]:display[.screen]`；返回本机要连的 `(host, 6000+display)`。
pub(crate) fn parse_x11_display(display: &str) -> Option<(String, u16)> {
    let (host, rest) = display.trim().rsplit_once(':')?;
    let number = rest.split('.').next()?.parse::<u32>().ok()?;
    let port = 6000u32.checked_add(number)?;
    let port = u16::try_from(port).ok()?;
    let host = if host.is_empty() || host == "unix" {
        "127.0.0.1"
    } else {
        host
    };
    Some((host.to_string(), port))
}

fn x11_cookie() -> String {
    use sha2::{Digest, Sha256};
    let seq = X11_COOKIE_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut h = Sha256::new();
    if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.update(d.as_nanos().to_le_bytes());
    }
    h.update(std::process::id().to_le_bytes());
    h.update(seq.to_le_bytes());
    let out = h.finalize();
    hex::encode(&out[..16])
}

/// 连接参数。
#[derive(Debug, Clone)]
pub struct ConnectOptions {
    /// 握手 + 认证的整体超时，默认 15 秒
    pub timeout: Duration,
    /// known_hosts 文件路径；`None` 表示使用 `~/.nexere/known_hosts.json`
    pub known_hosts_path: Option<std::path::PathBuf>,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
            known_hosts_path: None,
        }
    }
}

/// russh 的回调对象。
///
/// 它的职责只有一个：在握手阶段把服务器公钥的指纹记下来，交给外面的
/// `connect()` 去和本地记录比对。这里不做判断，也不向外抛错。
struct SshHandler {
    seen: Arc<Mutex<Option<String>>>,
    /// 允许远端借用本机 agent 时，指向本机 agent socket。
    agent: Option<std::path::PathBuf>,
}

/// 本机 SSH Agent 的 socket 路径。
///
/// OpenSSH 在 Windows 上走命名管道，这里只覆盖 unix；Windows 下返回 `None`，
/// 意味着开关打开也不会真的转发（会话照常可用）。
#[cfg(unix)]
fn agent_socket() -> Option<std::path::PathBuf> {
    std::env::var_os("SSH_AUTH_SOCK").map(std::path::PathBuf::from)
}

#[cfg(not(unix))]
fn agent_socket() -> Option<std::path::PathBuf> {
    None
}

/// 把远端打开的 agent 通道和本机 socket 对接，双向搬运字节。
///
/// 只搬字节，不解析 SSH agent 协议：签名请求由本机 ssh-agent 处理，
/// 私钥始终不出本机是这套机制的前提。
#[cfg(unix)]
async fn pump_agent(channel: russh::Channel<russh::client::Msg>, sock: std::path::PathBuf) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let Ok(local) = tokio::net::UnixStream::connect(&sock).await else {
        return;
    };
    let (mut read_half, write_half) = channel.split();
    let (mut local_read, mut local_write) = local.into_split();

    // 远端 → 本机
    let to_local = async move {
        while let Some(msg) = read_half.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    if local_write.write_all(&data).await.is_err() {
                        break;
                    }
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        let _ = local_write.shutdown().await;
    };

    // 本机 → 远端
    let to_remote = async move {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match local_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if write_half.data(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = write_half.eof().await;
    };

    tokio::join!(to_local, to_remote);
}

impl client::Handler for SshHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &russh::keys::PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        let blob = key.to_bytes().unwrap_or_default();
        if let Ok(mut slot) = self.seen.lock() {
            *slot = Some(fingerprint_of(&blob));
        }
        // 先接受握手（此时尚未发送任何凭据），真正的比对在 connect() 里做，
        // 这样能给出可读的错误信息，而不是一句 "key rejected"。
        Ok(true)
    }

    /// 远端要借本机 agent 时打开一条通道，我们把它接到本机 socket 上。
    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        _session: &mut russh::client::Session,
    ) -> std::result::Result<(), russh::Error> {
        let Some(sock) = self.agent.clone() else {
            // 没开这个功能就当没收到，通道留给库自己拒绝。
            return Ok(());
        };

        #[cfg(unix)]
        tokio::spawn(pump_agent(channel, sock));

        #[cfg(not(unix))]
        {
            let _ = (channel, sock);
        }

        Ok(())
    }

    /// 远端把 X11 连接转发回来时，接到本机 X 服务器（VcXsrv/Xming 或 Linux 的 Unix socket）。
    async fn server_channel_open_x11(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        _originator_address: &str,
        _originator_port: u32,
        _session: &mut russh::client::Session,
    ) -> std::result::Result<(), russh::Error> {
        if let Some(display) = x11_display() {
            tokio::spawn(pump_x11(channel, display));
        }
        Ok(())
    }
}

/// 一条已认证的 SSH 连接。
///
/// 注意：`Handle` 不是 `Clone` 的，所以一个 `SshClient` 只能被一个任务驱动。
/// 需要并发（比如一边跑 shell 一边传文件）时，从同一条连接上开多个 channel 即可，
/// 不需要新建连接。
pub struct SshClient {
    handle: client::Handle<SshHandler>,
    /// 本次连接观测到的服务器指纹
    pub fingerprint: String,
    /// 跳板机会话。必须持有：一旦 drop，隧道断开，本连接也跟着废。
    jump: Option<Box<SshClient>>,
    /// 本机 agent socket（连接时按主机开关决定是否解析出来）。
    agent: Option<std::path::PathBuf>,
}

impl SshClient {
    /// 建立连接并完成认证。
    ///
    /// 如果这台主机配了跳板机，会先把跳板链建好，再在跳板上开一条
    /// `direct-tcpip` 通道，让 SSH 握手跑在这条通道里 —— 这正是
    /// `ssh -J` 做的事。目标主机看到的是"跳板机发起的连接"，
    /// 所以只要跳板机在它的 allow 列表里就能连上。
    pub async fn connect(host: &Host, opts: ConnectOptions) -> Result<Self> {
        // 跳板链：递归建立，父会话必须一直活着，否则隧道会被拆掉
        let parent = match &host.jump {
            None => None,
            Some(jump) => {
                let s = Box::pin(Self::connect(jump, opts.clone())).await?;
                Some(Box::new(s))
            }
        };

        let mut session = match &parent {
            None => {
                // 连不上就分两种说法：超时 vs 被拒。用户看到的提示不一样
                let tcp = match tokio::time::timeout(
                    opts.timeout,
                    tokio::net::TcpStream::connect((host.hostname.as_str(), host.port)),
                )
                .await
                {
                    Err(_) => {
                        return Err(Error::Timeout {
                            host: host.hostname.clone(),
                            port: host.port,
                        })
                    }
                    Ok(Err(e)) => {
                        return Err(Error::Tcp {
                            host: host.hostname.clone(),
                            port: host.port,
                            source: e,
                        })
                    }
                    Ok(Ok(s)) => s,
                };
                let _ = tcp.set_nodelay(true);
                Self::handshake(host, opts, tcp).await?
            }
            Some(jump) => {
                let channel = jump
                    .handle
                    .channel_open_direct_tcpip(&host.hostname, host.port as u32, "127.0.0.1", 0)
                    .await?;
                Self::handshake(host, opts, channel.into_stream()).await?
            }
        };

        session.jump = parent;
        Ok(session)
    }

    /// 在任意字节流上完成 SSH 握手 + 指纹校验 + 认证。
    ///
    /// 抽出来是因为直连和跳板用的是同一套流程，区别只在底下那条流是什么。
    async fn handshake<R>(host: &Host, opts: ConnectOptions, stream: R) -> Result<Self>
    where
        R: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let config = Arc::new(client::Config {
            inactivity_timeout: Some(Duration::from_secs(600)),
            nodelay: true,
            ..Default::default()
        });

        let seen = Arc::new(Mutex::new(None));
        let agent = if host.agent_forward {
            agent_socket()
        } else {
            None
        };
        let handler = SshHandler {
            seen: seen.clone(),
            agent: agent.clone(),
        };

        let mut handle = match tokio::time::timeout(
            opts.timeout,
            client::connect_stream(config, stream, handler),
        )
        .await
        {
            Err(_) => {
                return Err(Error::Timeout {
                    host: host.hostname.clone(),
                    port: host.port,
                })
            }
            Ok(r) => r?,
        };

        // ---- 主机指纹校验（在发送任何凭据之前）----
        let fingerprint = seen
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| Error::Other("服务器未提供主机公钥".into()))?;

        let kh_path = opts
            .known_hosts_path
            .unwrap_or_else(KnownHosts::default_path);
        let mut known = KnownHosts::load(&kh_path);
        let host_key = host.host_key();
        known.verify(&host_key, &fingerprint)?;

        // ---- 认证 ----
        let auth_result = match &host.auth {
            AuthMethod::Password { password } => {
                handle
                    .authenticate_password(&host.username, password)
                    .await?
            }
            AuthMethod::Key { path, passphrase } => {
                let key = load_secret_key(path, passphrase.as_deref())
                    .map_err(|e| Error::Key(format!("{}: {e}", path)))?;
                let key = PrivateKeyWithHashAlg::new(Arc::new(key), None);
                handle.authenticate_publickey(&host.username, key).await?
            }
        };

        if !matches!(auth_result, client::AuthResult::Success) {
            return Err(Error::AuthFailed {
                user: host.username.clone(),
                host: host.hostname.clone(),
            });
        }

        // 认证成功后才落盘，避免一次失败的连接把指纹库写脏
        known.insert(host_key, fingerprint.clone());
        known.save()?;

        Ok(Self {
            handle,
            agent,
            fingerprint,
            jump: None,
        })
    }

    /// 打开一个新 channel（shell / sftp / 转发都从这上面走）。
    pub async fn channel_open_session(&self) -> Result<russh::Channel<russh::client::Msg>> {
        Ok(self.handle.channel_open_session().await?)
    }

    /// 执行一条命令并等待结束，收集 stdout / stderr / 退出码。
    ///
    /// 适合 `nexere exec`、脚本化运维；交互式场景请用 [`SshClient::open_shell`]。
    pub async fn exec(&self, command: &str) -> Result<ExecOutput> {
        let mut channel = self.channel_open_session().await?;
        channel.exec(true, command.as_bytes().to_vec()).await?;

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code = None;

        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, ext: 1 } => stderr.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }

        let _ = channel.close().await;
        Ok(ExecOutput {
            stdout,
            stderr,
            exit_code,
        })
    }

    /// 带整体超时的 [`SshClient::exec`]。超时后丢弃通道并返回可读错误，
    /// 避免远端进程挂住导致桌面端命令/界面永久等待。
    pub async fn exec_timeout(&self, command: &str, timeout: Duration) -> Result<ExecOutput> {
        match tokio::time::timeout(timeout, self.exec(command)).await {
            Ok(r) => r,
            Err(_) => Err(Error::Other(format!(
                "命令执行超时（{} 秒内未返回）",
                timeout.as_secs()
            ))),
        }
    }

    /// 开一个交互式 shell（带 PTY）。
    pub async fn open_shell(&self, term: &str, cols: u32, rows: u32) -> Result<SshSession> {
        let channel = self.channel_open_session().await?;
        channel
            .request_pty(true, term, cols, rows, 0, 0, &[])
            .await?;

        // 先声明"接受 agent 转发通道"，再起 shell：这条请求必须挂在会话通道上，
        // 顺序反了远端不会为后续命令建立 agent 通道。
        if self.agent.is_some() {
            let _ = channel.agent_forward(false).await;
        }
        // X11 转发：必须也在 shell 通道上请求，且顺序在 shell 之前。
        if x11_display().is_some() {
            let cookie = x11_cookie();
            let _ = channel
                .request_x11(false, false, "MIT-MAGIC-COOKIE-1", cookie, 0)
                .await;
        }

        channel.request_shell(true).await?;
        let (read, write) = channel.split();
        Ok(SshSession { read, write })
    }

    /// 打开一条 direct-tcpip 通道（端口转发用）。
    ///
    /// `target_host` / `target_port` 是**从服务器视角**看的目标地址，
    /// 也就是说 "localhost:3389" 指的是服务器本机的 3389。
    pub async fn handle_direct_tcpip(
        &self,
        target_host: &str,
        target_port: u16,
    ) -> Result<russh::Channel<russh::client::Msg>> {
        Ok(self
            .handle
            .channel_open_direct_tcpip(target_host, target_port as u32, "127.0.0.1", 0)
            .await?)
    }

    /// 优雅断开。
    pub async fn disconnect(&self) {
        let _ = self
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "")
            .await;
    }
}

/// 命令执行结果。
#[derive(Debug, Clone, Default)]
pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// 有些服务器不发 exit-status，此时为 `None`
    pub exit_code: Option<u32>,
}

impl ExecOutput {
    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).to_string()
    }
    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).to_string()
    }
    pub fn success(&self) -> bool {
        matches!(self.exit_code, Some(0))
    }
}

/// 一条交互式 shell 会话，已拆成读写两半，可以并发驱动。
pub struct SshSession {
    pub read: russh::ChannelReadHalf,
    pub write: russh::ChannelWriteHalf<russh::client::Msg>,
}

impl SshSession {
    /// 向远端写数据（键盘输入）。
    pub async fn write_bytes(&self, data: &[u8]) -> Result<()> {
        self.write.data(data).await?;
        Ok(())
    }

    /// 窗口大小变化时通知远端，触发远端重排（vim / htop 依赖这个）。
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        self.write.window_change(cols, rows, 0, 0).await?;
        Ok(())
    }

    /// 读下一条通道消息。返回 `None` 表示连接已关闭。
    pub async fn next(&mut self) -> Option<ChannelMsg> {
        self.read.wait().await
    }

    /// 关闭会话。
    pub async fn close(&self) -> Result<()> {
        let _ = self.write.eof().await;
        let _ = self.write.close().await;
        Ok(())
    }
}
/// 交互式 shell 的“写半边”。
///
/// 内部是 `Arc`，因此可以随便 clone 进多个任务（键盘输入、窗口 resize、
/// 后台心跳都各拿一份）。真正的并发安全由 russh 的通道保证。
#[derive(Clone)]
pub struct ShellWriter {
    write: Arc<russh::ChannelWriteHalf<russh::client::Msg>>,
}

impl ShellWriter {
    /// 写入一段字节（键盘输入、粘贴）。
    pub async fn write_bytes(&self, data: &[u8]) -> Result<()> {
        self.write.data(data).await?;
        Ok(())
    }

    /// 通知远端新的窗口尺寸。vim / htop 依赖这个。
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        self.write.window_change(cols, rows, 0, 0).await?;
        Ok(())
    }

    /// 结束通道（先 EOF 再 close，让远端有机会收尾）。
    pub async fn close(&self) -> Result<()> {
        let _ = self.write.eof().await;
        let _ = self.write.close().await;
        Ok(())
    }
}

/// 交互式 shell 的“读半边”。
///
/// `next()` 需要 `&mut self`：同一时刻只应该有一个任务在读，
/// 这正好和“一个会话一个读循环”的模型对上。
pub struct SshReader {
    read: russh::ChannelReadHalf,
}

impl SshReader {
    /// 读下一条通道消息，返回 `None` 表示连接已关闭。
    pub async fn next(&mut self) -> Option<ChannelMsg> {
        self.read.wait().await
    }
}

impl SshSession {
    /// 拆成读、写两半，方便并发使用。
    pub fn split(self) -> (SshReader, ShellWriter) {
        (
            SshReader { read: self.read },
            ShellWriter {
                write: Arc::new(self.write),
            },
        )
    }
}

/// 把一条 SSH X11 通道接到本机 X 服务器，双向搬运字节。
async fn pump_x11(channel: russh::Channel<russh::client::Msg>, disp: String) {
    let Some((host, port)) = parse_x11_display(&disp) else {
        tracing::debug!("x11: 无效的显示地址 {}", disp);
        return;
    };
    #[cfg(unix)]
    if host == "127.0.0.1" {
        let number = disp.rsplit(':').next().and_then(|r| r.split('.').next());
        if let Some(number) = number {
            let path = format!("/tmp/.X11-unix/X{number}");
            if let Ok(stream) = tokio::net::UnixStream::connect(&path).await {
                pump_x11_stream(channel, stream).await;
                return;
            }
        }
    }
    match tokio::net::TcpStream::connect((host.as_str(), port)).await {
        Ok(stream) => {
            let _ = stream.set_nodelay(true);
            pump_x11_stream(channel, stream).await;
        }
        Err(e) => tracing::debug!("x11: 连接本机 X 服务器 {host}:{port} 失败: {e}"),
    }
}

/// 任意本机字节流与 SSH X11 通道对拷（TCP/Unix 都复用）。
async fn pump_x11_stream<S>(channel: russh::Channel<russh::client::Msg>, stream: S)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let (mut ch_read, ch_write) = channel.split();
    let (mut local_read, mut local_write) = tokio::io::split(stream);

    let to_local = async move {
        while let Some(msg) = ch_read.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    if local_write.write_all(&data).await.is_err() {
                        break;
                    }
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        let _ = local_write.shutdown().await;
    };
    let to_remote = async move {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match local_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if ch_write.data(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = ch_write.eof().await;
    };
    tokio::join!(to_local, to_remote);
}

#[cfg(test)]
mod x11_tests {
    use super::*;

    #[test]
    fn parses_x11_display() {
        assert_eq!(parse_x11_display(":0"), Some(("127.0.0.1".into(), 6000)));
        assert_eq!(
            parse_x11_display("localhost:1.0"),
            Some(("localhost".into(), 6001))
        );
        assert_eq!(
            parse_x11_display("192.168.1.5:2"),
            Some(("192.168.1.5".into(), 6002))
        );
        assert_eq!(parse_x11_display(":0.1"), Some(("127.0.0.1".into(), 6000)));
        assert!(parse_x11_display("bad").is_none());
        assert!(parse_x11_display(":70000").is_none());
    }

    #[test]
    fn x11_cookie_is_stable_length_hex() {
        let a = x11_cookie();
        let b = x11_cookie();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
