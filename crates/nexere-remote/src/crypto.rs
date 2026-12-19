//! 加密传输：X25519 临时密钥协商 + HKDF-SHA256 + AES-256-GCM 分方向计数 nonce。

use crate::error::{Error, Result};
use crate::protocol::{MAGIC, MAX_MESSAGE};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};
use x25519_dalek::{EphemeralSecret, PublicKey};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const MESSAGE_READ_TIMEOUT: Duration = Duration::from_millis(200);
const DIR_CLIENT_TO_SERVER: u8 = 1;
const DIR_SERVER_TO_CLIENT: u8 = 2;
const TAG_LEN: usize = 16;
const KEY_INFO: &[u8] = b"nexere-remote-v1";

fn random_16() -> [u8; 16] {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes
}

fn derive_key(
    shared: &[u8; 32],
    client_nonce: &[u8; 16],
    server_nonce: &[u8; 16],
) -> Result<[u8; 32]> {
    let mut salt = [0u8; 32];
    salt[..16].copy_from_slice(client_nonce);
    salt[16..].copy_from_slice(server_nonce);
    let hkdf = Hkdf::<Sha256>::new(Some(&salt), shared);
    let mut key = [0u8; 32];
    hkdf.expand(KEY_INFO, &mut key)
        .map_err(|_| Error::Crypto("派生会话密钥失败".into()))?;
    Ok(key)
}

fn nonce_for(direction: u8, seq: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[0] = direction;
    nonce[4..].copy_from_slice(&seq.to_be_bytes());
    nonce
}

fn read_exact_retry(
    stream: &mut TcpStream,
    buf: &mut [u8],
    deadline: Option<Instant>,
) -> Result<()> {
    let mut offset = 0;
    while offset < buf.len() {
        // 即使对端持续滴流发送，也必须在截止时间到达时停止，不能只在超时分支检查。
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "等待对端超时",
            )));
        }
        match stream.read(&mut buf[offset..]) {
            Ok(0) => {
                return Err(Error::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "对端已关闭连接",
                )))
            }
            Ok(n) => offset += n,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    return Err(Error::Io(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "等待对端超时",
                    )));
                }
                continue;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// 已完成加密协商的连接。读写共享一个方向状态，发送/接收需顺序进行。
pub struct SecureConn {
    stream: TcpStream,
    key: [u8; 32],
    send_dir: u8,
    recv_dir: u8,
    send_seq: u64,
    recv_seq: u64,
}

impl SecureConn {
    pub(crate) fn from_stream(stream: TcpStream, key: [u8; 32], is_server: bool) -> Result<Self> {
        stream.set_nodelay(true).ok();
        stream.set_read_timeout(Some(MESSAGE_READ_TIMEOUT))?;
        stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
        let (send_dir, recv_dir) = if is_server {
            (DIR_SERVER_TO_CLIENT, DIR_CLIENT_TO_SERVER)
        } else {
            (DIR_CLIENT_TO_SERVER, DIR_SERVER_TO_CLIENT)
        };
        Ok(Self {
            stream,
            key,
            send_dir,
            recv_dir,
            send_seq: 0,
            recv_seq: 0,
        })
    }

    /// 加密并发送一条消息。
    pub fn send(&mut self, plain: &[u8]) -> Result<()> {
        if plain.len() + TAG_LEN > MAX_MESSAGE {
            return Err(Error::Protocol("消息过大".into()));
        }
        let seq = self.send_seq;
        self.send_seq = self
            .send_seq
            .checked_add(1)
            .ok_or_else(|| Error::Crypto("发送序号溢出".into()))?;
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|_| Error::Crypto("会话密钥无效".into()))?;
        let nonce = nonce_for(self.send_dir, seq);
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce), plain)
            .map_err(|_| Error::Crypto("加密失败".into()))?;
        let len =
            u32::try_from(ciphertext.len()).map_err(|_| Error::Protocol("消息过大".into()))?;
        let mut frame = Vec::with_capacity(4 + ciphertext.len());
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&ciphertext);
        self.stream.write_all(&frame)?;
        self.stream.flush()?;
        Ok(())
    }

    /// 接收并解密一条消息。
    #[allow(dead_code)]
    pub fn recv(&mut self) -> Result<Vec<u8>> {
        self.recv_inner(None)
    }

    /// 接收并解密一条消息，超过 deadline 仍收不到完整消息则返回超时错误。
    pub fn recv_until(&mut self, deadline: Instant) -> Result<Vec<u8>> {
        self.recv_inner(Some(deadline))
    }

    fn recv_inner(&mut self, deadline: Option<Instant>) -> Result<Vec<u8>> {
        let mut len_buf = [0u8; 4];
        read_exact_retry(&mut self.stream, &mut len_buf, deadline)?;
        let len = u32::from_be_bytes(len_buf) as usize;
        if !(TAG_LEN..=MAX_MESSAGE).contains(&len) {
            return Err(Error::Protocol("消息长度无效".into()));
        }
        let mut ciphertext = vec![0u8; len];
        read_exact_retry(&mut self.stream, &mut ciphertext, deadline)?;
        let seq = self.recv_seq;
        self.recv_seq = self
            .recv_seq
            .checked_add(1)
            .ok_or_else(|| Error::Crypto("接收序号溢出".into()))?;
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|_| Error::Crypto("会话密钥无效".into()))?;
        let nonce = nonce_for(self.recv_dir, seq);
        cipher
            .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
            .map_err(|_| Error::Crypto("消息认证失败".into()))
    }

    /// 关闭底层连接，唤醒阻塞中的读写线程。
    #[allow(dead_code)]
    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// 拆分为独立的发送端与接收端（各自克隆一份 socket 句柄）。
    pub fn split(self) -> Result<(SecureSender, SecureReceiver)> {
        let sender_stream = self.stream.try_clone()?;
        let sender = SecureSender {
            stream: sender_stream,
            key: self.key,
            dir: self.send_dir,
            seq: self.send_seq,
        };
        let receiver = SecureReceiver {
            stream: self.stream,
            key: self.key,
            dir: self.recv_dir,
            seq: self.recv_seq,
        };
        Ok((sender, receiver))
    }
}

/// 只发送方向的安全连接。
pub struct SecureSender {
    stream: TcpStream,
    key: [u8; 32],
    dir: u8,
    seq: u64,
}

impl SecureSender {
    /// 加密并发送。
    pub fn send(&mut self, plain: &[u8]) -> Result<()> {
        if plain.len() + TAG_LEN > MAX_MESSAGE {
            return Err(Error::Protocol("消息过大".into()));
        }
        let seq = self.seq;
        self.seq = self
            .seq
            .checked_add(1)
            .ok_or_else(|| Error::Crypto("发送序号溢出".into()))?;
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|_| Error::Crypto("会话密钥无效".into()))?;
        let nonce = nonce_for(self.dir, seq);
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce), plain)
            .map_err(|_| Error::Crypto("加密失败".into()))?;
        let len =
            u32::try_from(ciphertext.len()).map_err(|_| Error::Protocol("消息过大".into()))?;
        let mut frame = Vec::with_capacity(4 + ciphertext.len());
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&ciphertext);
        self.stream.write_all(&frame)?;
        self.stream.flush()?;
        Ok(())
    }

    /// 关闭底层连接。
    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// 只接收方向的安全连接。
pub struct SecureReceiver {
    stream: TcpStream,
    key: [u8; 32],
    dir: u8,
    seq: u64,
}

impl SecureReceiver {
    /// 接收并解密。
    pub fn recv(&mut self) -> Result<Vec<u8>> {
        self.recv_inner(None)
    }

    /// 接收并解密，超过 deadline 仍收不到完整消息则返回超时错误。
    pub fn recv_until(&mut self, deadline: Instant) -> Result<Vec<u8>> {
        self.recv_inner(Some(deadline))
    }

    fn recv_inner(&mut self, deadline: Option<Instant>) -> Result<Vec<u8>> {
        let mut len_buf = [0u8; 4];
        read_exact_retry(&mut self.stream, &mut len_buf, deadline)?;
        let len = u32::from_be_bytes(len_buf) as usize;
        if !(TAG_LEN..=MAX_MESSAGE).contains(&len) {
            return Err(Error::Protocol("消息长度无效".into()));
        }
        let mut ciphertext = vec![0u8; len];
        read_exact_retry(&mut self.stream, &mut ciphertext, deadline)?;
        let seq = self.seq;
        self.seq = self
            .seq
            .checked_add(1)
            .ok_or_else(|| Error::Crypto("接收序号溢出".into()))?;
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|_| Error::Crypto("会话密钥无效".into()))?;
        let nonce = nonce_for(self.dir, seq);
        cipher
            .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
            .map_err(|_| Error::Crypto("消息认证失败".into()))
    }

    /// 关闭底层连接。
    #[allow(dead_code)]
    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

fn handshake_timeouts(stream: &TcpStream) -> Result<()> {
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
    Ok(())
}

/// 连接器端握手：发送客户端临时公钥，读取服务端临时公钥并派生会话密钥。
pub fn client_handshake(stream: &mut TcpStream) -> Result<SecureConn> {
    handshake_timeouts(stream)?;
    let secret = EphemeralSecret::random();
    let public = PublicKey::from(&secret);
    let client_nonce = random_16();
    let mut hello = Vec::with_capacity(4 + 32 + 16);
    hello.extend_from_slice(MAGIC);
    hello.extend_from_slice(public.as_bytes());
    hello.extend_from_slice(&client_nonce);
    stream.write_all(&hello)?;
    stream.flush()?;

    let mut response = [0u8; 4 + 32 + 16];
    stream.read_exact(&mut response)?;
    if &response[..4] != MAGIC {
        return Err(Error::Protocol("对端不是 Nexere 远程协助服务".into()));
    }
    let mut server_public = [0u8; 32];
    server_public.copy_from_slice(&response[4..36]);
    let mut server_nonce = [0u8; 16];
    server_nonce.copy_from_slice(&response[36..52]);
    let shared = secret
        .diffie_hellman(&PublicKey::from(server_public))
        .to_bytes();
    let key = derive_key(&shared, &client_nonce, &server_nonce)?;
    let conn_stream = stream.try_clone()?;
    SecureConn::from_stream(conn_stream, key, false)
}

/// 被控端握手：读取客户端临时公钥，回复服务端临时公钥并派生会话密钥。
pub fn server_handshake(stream: &mut TcpStream) -> Result<SecureConn> {
    handshake_timeouts(stream)?;
    let mut hello = [0u8; 4 + 32 + 16];
    stream.read_exact(&mut hello)?;
    if &hello[..4] != MAGIC {
        return Err(Error::Protocol("客户端协议标识无效".into()));
    }
    let mut client_public = [0u8; 32];
    client_public.copy_from_slice(&hello[4..36]);
    let mut client_nonce = [0u8; 16];
    client_nonce.copy_from_slice(&hello[36..52]);

    let secret = EphemeralSecret::random();
    let public = PublicKey::from(&secret);
    let server_nonce = random_16();
    let mut response = Vec::with_capacity(4 + 32 + 16);
    response.extend_from_slice(MAGIC);
    response.extend_from_slice(public.as_bytes());
    response.extend_from_slice(&server_nonce);
    stream.write_all(&response)?;
    stream.flush()?;

    let shared = secret
        .diffie_hellman(&PublicKey::from(client_public))
        .to_bytes();
    let key = derive_key(&shared, &client_nonce, &server_nonce)?;
    let conn_stream = stream.try_clone()?;
    SecureConn::from_stream(conn_stream, key, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    #[test]
    fn nonces_are_distinct_per_direction_and_sequence() {
        assert_ne!(
            nonce_for(DIR_CLIENT_TO_SERVER, 0),
            nonce_for(DIR_SERVER_TO_CLIENT, 0)
        );
        assert_ne!(
            nonce_for(DIR_CLIENT_TO_SERVER, 1),
            nonce_for(DIR_CLIENT_TO_SERVER, 2)
        );
    }

    #[test]
    fn encrypted_roundtrip_between_client_and_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut conn = server_handshake(&mut stream).unwrap();
            assert_eq!(conn.recv().unwrap(), b"hello");
            conn.send(b"world").unwrap();
            let (mut sender, mut receiver) = conn.split().unwrap();
            sender.send(b"bye").unwrap();
            // 客户端关闭后接收端应读到 EOF/错误并退出。
            assert!(receiver.recv().is_err());
        });
        let mut stream = TcpStream::connect(addr).unwrap();
        let mut key_conn = client_handshake(&mut stream).unwrap();
        key_conn.send(b"hello").unwrap();
        assert_eq!(key_conn.recv().unwrap(), b"world");
        let (sender, mut receiver) = key_conn.split().unwrap();
        assert_eq!(receiver.recv().unwrap(), b"bye");
        sender.shutdown();
        let _ = stream.shutdown(Shutdown::Both);
        server.join().unwrap();
    }

    #[test]
    fn tampered_ciphertext_is_rejected() {
        let key = [7u8; 32];
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut conn = SecureConn::from_stream(stream.try_clone().unwrap(), key, true).unwrap();
            assert!(conn.recv().is_err());
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut conn = SecureConn::from_stream(stream, key, false).unwrap();
        // 手工发送错误方向的密文，服务端应解密失败。
        let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
        let nonce = nonce_for(DIR_SERVER_TO_CLIENT, 0);
        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce), b"oops".as_ref())
            .unwrap();
        conn.stream
            .write_all(&(ct.len() as u32).to_be_bytes())
            .unwrap();
        conn.stream.write_all(&ct).unwrap();
        conn.stream.flush().unwrap();
        server.join().unwrap();
    }
}
