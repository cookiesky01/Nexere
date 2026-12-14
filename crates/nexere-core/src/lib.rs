//! # nexere-core
//!
//! Nexere 的核心库：SSH 会话、SFTP 传输、端口转发、主机配置模型。
//!
//! 这个 crate **不依赖任何 UI 框架**（不依赖 tauri、不依赖任何 GUI），
//! 因此它可以被 CLI、桌面端、移动端同时复用，也可以在没有界面的情况下
//! 单独跑单元测试和集成测试。
//!
//! ## 分层
//!
//! ```text
//! model       —— 纯数据结构（Host / AuthMethod），可序列化
//! serial      —— 本机串口枚举、参数校验与 UTF-8 流式解码
//! known_hosts —— TOFU 主机指纹库
//! ssh         —— 连接、认证、执行命令、开交互式 shell
//! sftp        —— 目录浏览与文件读写
//! transfer    —— 带进度回调的上传/下载
//! forward     —— 本地端口转发（-L）
//! ```
//!
//! ## 最小示例
//!
//! ```no_run
//! use nexere_core::{Host, AuthMethod, SshClient, ConnectOptions};
//!
//! # async fn demo() -> nexere_core::Result<()> {
//! let host = Host {
//!     id: "demo".into(),
//!     name: "demo".into(),
//!     group: String::new(),
//!     hostname: "127.0.0.1".into(),
//!     port: 22,
//!     username: "root".into(),
//!     auth: AuthMethod::Password { password: "secret".into() },
//!     tags: vec![],
//!     note: String::new(),
//!     protocol: Default::default(),
//!     // 跳板机：填 Some(Box::new(jump_host)) 就是 ssh -J
//!     jump: None,
//!     agent_forward: false,
//!     serial: Default::default(),
//! };
//!
//! let client = SshClient::connect(&host, ConnectOptions::default()).await?;
//! let out = client.exec("uname -a").await?;
//! println!("{}", out.stdout_lossy());
//! # Ok(())
//! # }
//! ```

pub mod error;
pub mod forward;
pub mod ftp;
pub mod known_hosts;
pub mod local;
pub mod model;
pub mod serial;
pub mod sftp;
pub mod ssh;
pub mod sshconfig;
/// Telnet 协议的最小实现（协商 + 数据转义）
pub mod telnet;
pub mod transfer;
pub mod tree;
pub mod vnc;
pub mod zmodem;

pub use error::{Error, Result};
pub use forward::{ForwardHandle, ForwardSpec};
pub use ftp::FtpClient;
pub use known_hosts::KnownHosts;
pub use model::{AuthMethod, Host, Protocol};
/// 把 russh 的通道消息类型再导出，避免上层为了一个类型而依赖 russh。
pub use russh::ChannelMsg;
pub use serial::{SerialParams, SerialPortInfo, SerialSpec, Utf8Stream};
pub use sftp::{RemoteEntry, SftpClient};
pub use ssh::{ConnectOptions, ExecOutput, ShellWriter, SshClient, SshReader, SshSession};
pub use sshconfig::{parse as parse_ssh_config, SshConfigHost, SshConfigParse};
pub use transfer::{download_file, upload_file, Progress, ProgressFn};
pub use tree::{
    download_tree, upload_tree, walk, ConflictPolicy, TreeOutcome, TreeProgress, TreeProgressFn,
};
pub use vnc::{DirtyRect, VncSession};

use std::path::PathBuf;

/// Nexere 的配置目录，默认是 `~/.nexere`。
///
/// 所有本地文件都放在这里：vault、known_hosts。
pub fn config_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".nexere")
}

/// 老版本（改名之前）用过的配置目录，只在迁移时读。
///
/// 按新到旧排列：先看过渡期的 `.goshawk`，再看最初的 `.kestrel`。
fn legacy_config_dirs() -> Vec<PathBuf> {
    match dirs::home_dir() {
        Some(h) => vec![h.join(".goshawk"), h.join(".kestrel")],
        None => Vec::new(),
    }
}

/// 当前用户的家目录。
///
/// 单独暴露出来，是因为上层（CLI、桌面端）也需要用它展开 `~/.ssh/config`
/// 里的路径，而它们不一定直接依赖 `dirs`。
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

/// 把老配置目录整体搬到新目录下，只搬一次。
///
/// 改名换目录本身没什么，但用户的凭据库、known_hosts 都在里面，
/// 不搬就等于"主机全没了"。这里只在**新目录还不存在**时动手，
/// 搬完老目录就没了，重复调用不会再有任何副作用。
///
/// 搬失败（比如老目录被别的进程占着）就静默放弃：宁可让用户手动拷一次，
/// 也不能因为一次迁移失败把启动流程打断。
pub fn migrate_legacy_config() {
    let new = config_dir();
    if new.exists() {
        return;
    }
    // 有几代旧目录就试几代，第一个成功的算数
    for old in legacy_config_dirs() {
        if !old.is_dir() {
            continue;
        }
        if std::fs::rename(&old, &new).is_ok() {
            return;
        }
    }
}

/// 确保配置目录存在，并返回路径。
pub fn ensure_config_dir() -> std::io::Result<PathBuf> {
    migrate_legacy_config();
    let dir = config_dir();
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
