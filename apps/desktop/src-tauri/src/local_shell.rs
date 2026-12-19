//! 本地终端（ConPTY）的跨平台入口。
//!
//! Windows 上通过 `local_shell_windows.rs` 提供真实 PowerShell 伪终端；其他平台
//! 只保留最小占位类型，保证桌面端在 Linux/macOS 上仍可编译并提示用户本机终端
//! 仅支持 Windows。

#[cfg(windows)]
#[path = "local_shell_windows.rs"]
mod imp;

#[cfg(windows)]
pub use imp::{open, LocalShell};

#[cfg(not(windows))]
#[derive(Clone, Default)]
pub struct LocalShell;

#[cfg(not(windows))]
impl LocalShell {
    pub fn write(&self, _data: &[u8]) -> Result<(), String> {
        Err("本地终端仅支持 Windows".into())
    }

    pub fn resize(&self, _cols: u32, _rows: u32) {}

    pub fn close(&self) {}
}

#[cfg(not(windows))]
pub fn open<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _sid: &str,
    _cols: u16,
    _rows: u16,
) -> Result<LocalShell, String> {
    Err("本地终端仅支持 Windows".into())
}
