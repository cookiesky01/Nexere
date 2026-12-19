//! 远程协助错误类型。

/// 远程协助错误。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("网络错误：{0}")]
    Io(#[from] std::io::Error),
    #[error("协议错误：{0}")]
    Protocol(String),
    #[error("加密握手失败：{0}")]
    Crypto(String),
    #[error("连接码无效或已过期")]
    Auth,
    #[error("连接码格式无效：{0}")]
    Code(String),
    #[error("连接失败：{0}")]
    Connect(String),
    #[error("屏幕采集失败：{0}")]
    Capture(String),
    #[error("输入注入失败：{0}")]
    Input(String),
    #[error("当前平台不支持：{0}")]
    Unsupported(String),
    #[error("连接已停止")]
    Stopped,
}

/// 远程协助结果类型。
pub type Result<T> = std::result::Result<T, Error>;
