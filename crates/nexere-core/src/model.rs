//! 核心数据模型。
//!
//! 这些类型会被 serde 序列化进加密 vault，也会被 Tauri 层转换成 JSON
//! 发给前端，所以字段名一旦发布就要保持稳定。

use serde::{Deserialize, Serialize};

/// 支持的协议。
///
/// SSH 与 SFTP 共用同一条 SSH 连接；FTP / FTPS 完全独立（不走 SSH）；
/// VNC 是独立的 RFB 连接；RDP 走 `nexere-rdp`（IronRDP 会话线程）；
/// Telnet 与 Serial 复用终端视图，只是字节来源不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// 默认协议：SSH（SFTP 也跑在它上面）
    #[default]
    Ssh,
    Sftp,
    Rdp,
    Vnc,
    Ftp,
    /// 显式 TLS 的 FTP（AUTH TLS，端口一般仍是 21）
    Ftps,
    Telnet,
    /// 本机串口（COM / ttyUSB），用于交换机 console、单片机、工控设备
    Serial,
}

/// 认证方式。
///
/// 注意：这里的密码/口令在内存中是明文的，只在两个地方存在：
///   1. 从 vault 解密后的内存副本（用后即弃）
///   2. 建立连接的那一瞬间
///
/// 不会进日志，也不会被序列化到 vault 之外的任何地方。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuthMethod {
    /// 密码登录
    Password { password: String },
    /// 私钥登录；passphrase 为空表示私钥本身没有口令
    Key {
        path: String,
        #[serde(default)]
        passphrase: Option<String>,
    },
}

impl Default for AuthMethod {
    fn default() -> Self {
        AuthMethod::Password {
            password: String::new(),
        }
    }
}

/// 一台被管理的主机。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Host {
    /// 稳定 ID（UUID 或用户自定），用于删除和同步
    pub id: String,
    /// 显示名称
    pub name: String,
    /// 分组名，空字符串表示「未分组」
    #[serde(default)]
    pub group: String,
    /// 地址：域名或 IP，支持 IPv6 字面量
    pub hostname: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub auth: AuthMethod,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub note: String,
    /// 默认协议，决定双击时打开终端还是远程桌面
    #[serde(default)]
    pub protocol: Protocol,
    /// 跳板机（ProxyJump）。
    ///
    /// 语义与 `ssh -J` 一致：先连跳板，再从跳板上开一条
    /// `direct-tcpip` 通道指向本主机，SSH 握手跑在这条通道里。
    /// 用 `Box` 是为了支持链式跳板（A → B → C），同时避免结构体自引用爆栈。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump: Option<Box<Host>>,
    /// 是否向远端申请 SSH Agent 转发（等同 `ssh -A`）。
    ///
    /// 打开后远端可借用本机的密钥完成 git push、跳板到第三台机器等操作，
    /// 私钥不出本机，出去的是"签名请求"。
    #[serde(default)]
    pub agent_forward: bool,
    /// 串口参数（仅 `protocol == Serial` 时有意义）；设备名与波特率分别是
    /// `hostname` 与 `port`，这里只放 8N1 之外的格式细节。
    #[serde(default)]
    pub serial: crate::serial::SerialParams,
}

fn default_port() -> u16 {
    22
}

impl Host {
    /// 生成一个用于指纹库、日志的 `user@host:port` 标识。
    pub fn endpoint(&self) -> String {
        format!("{}@{}:{}", self.username, self.hostname, self.port)
    }

    /// known_hosts 的键。用 host:port 而不是 user@host:port，
    /// 因为主机密钥校验的是服务器本身，和登录用户无关。
    pub fn host_key(&self) -> String {
        format!("{}:{}", self.hostname, self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_key_is_user_agnostic() {
        let h = Host {
            id: "1".into(),
            name: "a".into(),
            group: String::new(),
            hostname: "example.com".into(),
            port: 2222,
            username: "root".into(),
            auth: AuthMethod::default(),
            tags: vec![],
            note: String::new(),
            protocol: Protocol::Ssh,
            jump: None,
            agent_forward: false,
            serial: Default::default(),
        };
        assert_eq!(h.host_key(), "example.com:2222");
        assert_eq!(h.endpoint(), "root@example.com:2222");
    }
}
