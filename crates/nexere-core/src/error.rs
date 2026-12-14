//! 统一错误类型。
//!
//! 设计原则：错误信息面向**终端用户**而不是开发者，因为桌面端会直接把
//! `Display` 的内容展示在界面上。所以每条错误都要说清楚「哪里出了问题」。

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("SSH 协议错误：{0}")]
    Ssh(#[from] russh::Error),

    #[error("SFTP 错误：{0}")]
    Sftp(#[from] russh_sftp::client::error::Error),

    #[error("文件读写失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("密钥格式无法识别：{0}")]
    Key(String),

    /// 主机指纹和本地记录不一致——这是中间人攻击的典型信号，
    /// 必须让用户看到，绝对不能静默放行。
    #[error("主机指纹不匹配：{host}\n已记录：{expected}\n本次收到：{actual}\n如果确认这台机器被重装过，请手动删除 ~/.nexere/known_hosts.json 中的对应条目。")]
    HostKeyMismatch {
        host: String,
        expected: String,
        actual: String,
    },

    #[error("认证失败：{user}@{host}，请检查用户名、密码或密钥权限")]
    AuthFailed { user: String, host: String },

    #[error("连接被拒绝：{host}:{port} — {source}\n检查地址/端口是否正确，以及目标是否在监听")]
    Tcp {
        host: String,
        port: u16,
        #[source]
        source: std::io::Error,
    },

    #[error("连接超时：{host}:{port} 无响应，通常是防火墙、安全组或端口未开放")]
    Timeout { host: String, port: u16 },

    #[error("{0}")]
    Other(String),
}

impl Error {
    /// 是否是"远端路径不存在"这一种精确的 SFTP 错误。
    ///
    /// 只有它才能被上层当成"文件/目录为空"处理；权限不足、连接断开、协议
    /// 错误等必须上抛。否则调用方会把"读失败"误当成"没有内容"，进而覆盖
    /// 远端已有文件（典型：`ssh_push_key` 把读 `authorized_keys` 失败当成空
    /// 文件，写回去就把原来的公钥全冲掉）。
    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            Error::Sftp(russh_sftp::client::error::Error::Status(status))
                if status.status_code == russh_sftp::protocol::StatusCode::NoSuchFile
        )
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;
    use russh_sftp::protocol::{Status, StatusCode};

    fn status(code: StatusCode) -> Error {
        Error::Sftp(russh_sftp::client::error::Error::Status(Status {
            id: 0,
            status_code: code,
            error_message: String::new(),
            language_tag: String::new(),
        }))
    }

    #[test]
    fn only_no_such_file_counts_as_not_found() {
        assert!(status(StatusCode::NoSuchFile).is_not_found());
        assert!(!status(StatusCode::PermissionDenied).is_not_found());
        assert!(!status(StatusCode::Failure).is_not_found());
        assert!(!status(StatusCode::NoConnection).is_not_found());
        // 本地 IO 的 NotFound 也不该被当成远端"文件不存在"
        assert!(
            !Error::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "local")).is_not_found()
        );
        assert!(!Error::Other("x".into()).is_not_found());
    }
}
