//! 本地端口转发（等价于 `ssh -L`）。
//!
//! 典型用途：把远端只监听在 127.0.0.1 的服务（比如 RDP 的 3389、
//! 数据库的 3306）拉到本地，然后用本机客户端去连。
//!
//! v0.1 的简化：每条转发单独建立一条 SSH 连接。
//! 好处是实现简单、互不影响；代价是多一次认证。
//! 后续版本会改成复用同一个 `SshClient` 的 channel。

use crate::model::Host;
use crate::ssh::{ConnectOptions, SshClient};
use crate::Result;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;

/// 一条转发的描述。
#[derive(Debug, Clone)]
pub struct ForwardSpec {
    /// 本地监听地址，例如 `127.0.0.1:13389`
    pub bind: SocketAddr,
    /// 远端目标主机（从**服务器视角**看的主机名）
    pub target_host: String,
    /// 远端目标端口
    pub target_port: u16,
}

/// 转发任务的句柄，drop 或调用 `stop()` 即可结束监听。
pub struct ForwardHandle {
    pub spec: ForwardSpec,
    stop_tx: watch::Sender<bool>,
    /// 用 Option 是为了能在 `stop()` 里取走 JoinHandle
    task: Option<tokio::task::JoinHandle<()>>,
}

impl ForwardHandle {
    /// 主动停止转发，并等待监听任务真正退出。
    pub async fn stop(mut self) {
        let _ = self.stop_tx.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }

    /// 只发停止信号，不等待任务退出（用于 Drop 场景）。
    pub fn signal_stop(&self) {
        let _ = self.stop_tx.send(true);
    }
}

impl Drop for ForwardHandle {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
    }
}

/// 启动一条本地端口转发。
///
/// 会立刻尝试连接远端：连不上就直接返回错误，而不是让用户
/// 以为转发成功了却一直连不通。
pub async fn start(host: &Host, spec: ForwardSpec) -> Result<ForwardHandle> {
    // 先验证 SSH 可达 + 认证通过
    let client = Arc::new(SshClient::connect(host, ConnectOptions::default()).await?);
    start_on(client, spec).await
}

/// 用**已有**的 SSH 连接起一条转发。
///
/// 应用市场这类场景必须先复用当前会话：再认证一次要多等 1~2 秒，
/// 而且服务器的 MaxSessions / MaxStartups 可能直接拒掉第二条连接。
pub async fn start_on(client: Arc<SshClient>, spec: ForwardSpec) -> Result<ForwardHandle> {
    let listener = TcpListener::bind(spec.bind).await?;
    let (stop_tx, mut stop_rx) = watch::channel(false);
    let spec_cl = spec.clone();

    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = stop_rx.changed() => {
                    if *stop_rx.borrow() { break; }
                }
                accepted = listener.accept() => {
                    let Ok((sock, peer)) = accepted else { break };
                    let client = client.clone();
                    let target = (spec_cl.target_host.clone(), spec_cl.target_port);
                    tokio::spawn(async move {
                        if let Err(e) = pump(client, target, sock).await {
                            tracing::debug!("forward {peer} ended: {e}");
                        }
                    });
                }
            }
        }
    });

    Ok(ForwardHandle {
        spec,
        stop_tx,
        task: Some(task),
    })
}

/// 一条连接的搬运：本地 socket <-> 远端 direct-tcpip channel。
async fn pump(
    client: Arc<SshClient>,
    target: (String, u16),
    sock: tokio::net::TcpStream,
) -> Result<()> {
    let channel = client.handle_direct_tcpip(&target.0, target.1).await?;

    let (mut ch_read, ch_write) = channel.split();
    let (mut tcp_read, mut tcp_write) = sock.into_split();

    // 上行：本地 -> 远端
    let up = tokio::spawn(async move {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match tcp_read.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if ch_write.data(&buf[..n]).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = ch_write.eof().await;
    });

    // 下行：远端 -> 本地
    let down = tokio::spawn(async move {
        while let Some(msg) = ch_read.wait().await {
            match msg {
                russh::ChannelMsg::Data { data } => {
                    if tcp_write.write_all(&data).await.is_err() {
                        break;
                    }
                }
                russh::ChannelMsg::Eof | russh::ChannelMsg::Close => break,
                _ => {}
            }
        }
        let _ = tcp_write.flush().await;
    });

    let _ = up.await;
    let _ = down.await;
    Ok(())
}
