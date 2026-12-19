//! 自建中继：一个轻量 TCP 配对/转发服务端，以及供被控端/控制端使用的连接函数。
//!
//! 中继只负责按随机令牌把两端配对并透明转发字节流；端到端加密握手与授权码校验
//! 仍然发生在两端之间，中继看不到桌面画面、输入或剪贴板内容。

use crate::error::{Error, Result};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const RELAY_PROTOCOL: &str = "NXRELAY1";
const RELAY_OK: &str = "NXRELAY_OK";
const RELAY_ERR_PREFIX: &str = "NXRELAY_ERR ";

/// 被控端通过哪个中继服务器共享桌面。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayConfig {
    pub host: String,
    pub port: u16,
}

/// 正在运行的自建中继服务句柄。
pub struct RelayServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl RelayServer {
    /// 实际监听地址（绑定端口 0 时可用于测试）。
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// 停止接受新连接并等待监听线程退出。已配对的现有会话会继续运行到任一端关闭。
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RelayServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 启动自建中继服务（阻塞直到 bind 成功并开始监听）。
pub fn start_relay(bind: &str) -> Result<RelayServer> {
    let listener = TcpListener::bind(bind)?;
    let addr = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let thread = thread::Builder::new()
        .name("nexere-remote-relay".into())
        .spawn(move || relay_loop(listener, stop_thread))?;
    Ok(RelayServer {
        addr,
        stop,
        thread: Some(thread),
    })
}

fn relay_loop(listener: TcpListener, stop: Arc<AtomicBool>) {
    let waiting: Arc<Mutex<HashMap<String, TcpStream>>> = Arc::new(Mutex::new(HashMap::new()));
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                stream.set_nonblocking(false).ok();
                let _ = stream.set_nodelay(true);
                let waiting = waiting.clone();
                let _ = thread::Builder::new()
                    .name("nexere-remote-relay-conn".into())
                    .spawn(move || handle_peer(stream, waiting));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn handle_peer(mut stream: TcpStream, waiting: Arc<Mutex<HashMap<String, TcpStream>>>) {
    let line = match read_line(&mut stream, Duration::from_secs(10), None) {
        Ok(line) => line,
        Err(_) => return,
    };
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() != 3 || parts[0] != RELAY_PROTOCOL {
        let _ = write_line(&mut stream, &format!("{RELAY_ERR_PREFIX}bad_request"));
        return;
    }
    let token = parts[2];
    if !valid_token(token) {
        let _ = write_line(&mut stream, &format!("{RELAY_ERR_PREFIX}bad_token"));
        return;
    }
    match parts[1] {
        "REG" => {
            // 被控端注册后等待控制端；旧连接用同一令牌注册时直接替换并关闭旧等待者。
            let mut map = match waiting.lock() {
                Ok(map) => map,
                Err(_) => return,
            };
            if let Some(old) = map.insert(token.to_string(), stream) {
                let _ = old.shutdown(Shutdown::Both);
            }
        }
        "JOIN" => {
            let registered = match waiting.lock() {
                Ok(mut map) => map.remove(token),
                Err(_) => None,
            };
            let mut registered = match registered {
                Some(stream) => stream,
                None => {
                    let _ = write_line(&mut stream, &format!("{RELAY_ERR_PREFIX}no_such_token"));
                    return;
                }
            };
            if write_line(&mut registered, RELAY_OK).is_err() {
                let _ = registered.shutdown(Shutdown::Both);
                let _ = write_line(&mut stream, &format!("{RELAY_ERR_PREFIX}peer_gone"));
                return;
            }
            if write_line(&mut stream, RELAY_OK).is_err() {
                let _ = registered.shutdown(Shutdown::Both);
                return;
            }
            let _ = registered.set_read_timeout(None);
            let _ = registered.set_write_timeout(None);
            let _ = stream.set_read_timeout(None);
            let _ = stream.set_write_timeout(None);
            pipe_pair(registered, stream);
        }
        _ => {
            let _ = write_line(&mut stream, &format!("{RELAY_ERR_PREFIX}bad_request"));
        }
    }
}

fn pipe_pair(registered: TcpStream, joining: TcpStream) {
    let mut registered_writer = match registered.try_clone() {
        Ok(stream) => stream,
        Err(_) => {
            let _ = registered.shutdown(Shutdown::Both);
            let _ = joining.shutdown(Shutdown::Both);
            return;
        }
    };
    let mut joining_writer = match joining.try_clone() {
        Ok(stream) => stream,
        Err(_) => {
            let _ = registered.shutdown(Shutdown::Both);
            let _ = joining.shutdown(Shutdown::Both);
            return;
        }
    };
    let mut registered_reader = registered;
    let mut joining_reader = joining;
    let forward = thread::spawn(move || {
        let _ = std::io::copy(&mut registered_reader, &mut joining_writer);
        let _ = joining_writer.shutdown(Shutdown::Both);
    });
    let _ = std::io::copy(&mut joining_reader, &mut registered_writer);
    let _ = registered_writer.shutdown(Shutdown::Both);
    let _ = forward.join();
}

fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 64
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn connect_relay(host: &str, port: u16) -> Result<TcpStream> {
    let address = format!("{host}:{port}");
    let resolved = (host, port)
        .to_socket_addrs()
        .map_err(|e| Error::Connect(format!("无法解析中继地址 {address}：{e}")))?
        .next()
        .ok_or_else(|| Error::Connect(format!("中继地址 {address} 没有可用结果")))?;
    let stream = TcpStream::connect_timeout(&resolved, Duration::from_secs(10))
        .map_err(|e| Error::Connect(format!("无法连接中继 {address}：{e}")))?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

fn write_line(stream: &mut TcpStream, line: &str) -> std::io::Result<()> {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

fn read_line(
    stream: &mut TcpStream,
    timeout: Duration,
    stop: Option<&AtomicBool>,
) -> Result<String> {
    let deadline = Instant::now() + timeout;
    let mut bytes = Vec::new();
    let mut buf = [0u8; 1];
    loop {
        if stop.map(|s| s.load(Ordering::SeqCst)).unwrap_or(false) {
            return Err(Error::Stopped);
        }
        if Instant::now() >= deadline {
            return Err(Error::Connect("等待中继响应超时".into()));
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        match stream.read(&mut buf) {
            Ok(0) => return Err(Error::Connect("中继连接已关闭".into())),
            Ok(_) => {
                if buf[0] == b'\n' {
                    break;
                }
                bytes.push(buf[0]);
                if bytes.len() > 512 {
                    return Err(Error::Protocol("中继响应过长".into()));
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::Interrupted =>
            {
                if let Some(stop) = stop {
                    if stop.load(Ordering::SeqCst) {
                        return Err(Error::Stopped);
                    }
                }
                continue;
            }
            Err(e) => return Err(Error::Connect(format!("读取中继响应失败：{e}"))),
        }
    }
    String::from_utf8(bytes).map_err(|_| Error::Protocol("中继响应不是有效文本".into()))
}

/// 被控端：以随机令牌注册到中继并等待控制端加入；配对成功后返回已连接的字节流。
/// 在等待期间可通过 `stop` 取消。
pub fn register(
    relay_host: &str,
    relay_port: u16,
    token: &str,
    stop: &AtomicBool,
) -> Result<TcpStream> {
    if !valid_token(token) {
        return Err(Error::Code("中继令牌格式无效".into()));
    }
    let mut stream = connect_relay(relay_host, relay_port)?;
    write_line(&mut stream, &format!("{RELAY_PROTOCOL} REG {token}"))
        .map_err(|e| Error::Connect(format!("发送中继注册请求失败：{e}")))?;
    let deadline = Instant::now() + Duration::from_secs(24 * 60 * 60);
    let line = read_line(
        &mut stream,
        deadline.saturating_duration_since(Instant::now()),
        Some(stop),
    )?;
    check_relay_reply(&line)?;
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(None);
    Ok(stream)
}

/// 控制端：用连接码里的令牌加入中继，配对成功后返回已连接的字节流。
pub fn join(relay_host: &str, relay_port: u16, token: &str) -> Result<TcpStream> {
    if !valid_token(token) {
        return Err(Error::Code("中继令牌格式无效".into()));
    }
    let mut stream = connect_relay(relay_host, relay_port)?;
    write_line(&mut stream, &format!("{RELAY_PROTOCOL} JOIN {token}"))
        .map_err(|e| Error::Connect(format!("发送中继加入请求失败：{e}")))?;
    let line = read_line(&mut stream, Duration::from_secs(15), None)?;
    check_relay_reply(&line)?;
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(None);
    Ok(stream)
}

fn check_relay_reply(line: &str) -> Result<()> {
    if line == RELAY_OK {
        return Ok(());
    }
    if let Some(message) = line.strip_prefix(RELAY_ERR_PREFIX) {
        return Err(Error::Connect(format!(
            "中继服务器拒绝连接：{}",
            message.trim()
        )));
    }
    Err(Error::Protocol(format!("中继服务器返回未知响应：{line}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::generate_relay_token;

    #[test]
    fn relay_pairs_two_peers_and_pipes_bytes() {
        let relay = start_relay("127.0.0.1:0").unwrap();
        let port = relay.local_addr().port();
        let token = generate_relay_token();
        let token_reg = token.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_reg = stop.clone();
        let registered = thread::spawn(move || register("127.0.0.1", port, &token_reg, &stop_reg));
        thread::sleep(Duration::from_millis(80));
        let mut joining = join("127.0.0.1", port, &token).unwrap();
        let mut registered = registered.join().unwrap().unwrap();
        joining.write_all(b"ping").unwrap();
        let mut buf = [0u8; 4];
        registered.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping");
        registered.write_all(b"pong").unwrap();
        let mut buf = [0u8; 4];
        joining.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"pong");
        let _ = joining.shutdown(Shutdown::Both);
        let _ = registered.shutdown(Shutdown::Both);
    }

    #[test]
    fn relay_rejects_unknown_token() {
        let relay = start_relay("127.0.0.1:0").unwrap();
        let port = relay.local_addr().port();
        let token = generate_relay_token();
        let err = join("127.0.0.1", port, &token).unwrap_err();
        assert!(err.to_string().contains("中继服务器拒绝连接"));
    }
}
