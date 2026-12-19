//! 双向文本剪贴板同步。
//!
//! 只在建立会话后同步；会话开始时以本机当前剪贴板为基线，避免把连接前就存在的
//! 敏感内容自动发给对端。轮询与接收共用同一份 "last" 状态来抑制回环。

use crate::protocol::{encode_clipboard_message, MAX_CLIPBOARD_BYTES};
use crate::transfer::{send_shared, SharedSender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// 进程内所有剪贴板读写都要串行化：Windows 剪贴板一次只能被一个打开者持有，
/// 同进程多个会话各自轮询时并发创建 Clipboard 实例并不安全。
static CLIPBOARD_LOCK: Mutex<()> = Mutex::new(());

/// 获取进程内剪贴板互斥锁（测试或 UI 侧直接访问剪贴板时也可借用）。
pub fn clipboard_lock() -> std::sync::MutexGuard<'static, ()> {
    CLIPBOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn normalize(mut text: Option<String>) -> Option<String> {
    let text = text.take()?;
    if text.is_empty() || text.len() > MAX_CLIPBOARD_BYTES {
        None
    } else {
        Some(text)
    }
}

fn read_clipboard() -> Option<String> {
    let _guard = clipboard_lock();
    let mut clipboard = arboard::Clipboard::new().ok()?;
    clipboard.get_text().ok()
}

fn write_clipboard(text: &str) -> bool {
    let _guard = clipboard_lock();
    match arboard::Clipboard::new() {
        Ok(mut clipboard) => clipboard.set_text(text.to_owned()).is_ok(),
        Err(_) => false,
    }
}

/// 剪贴板同步状态（每个会话一个）。
pub struct ClipboardState {
    last: Mutex<Option<String>>,
}

impl Default for ClipboardState {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardState {
    /// 以本机当前剪贴板为基线。
    pub fn new() -> Self {
        Self {
            last: Mutex::new(normalize(read_clipboard())),
        }
    }

    #[cfg(test)]
    fn with_last(last: Option<String>) -> Self {
        Self {
            last: Mutex::new(last),
        }
    }

    /// 收到对端剪贴板文本：仅在内容变化时写入本机剪贴板。
    /// 返回是否实际写入（写入失败或内容被拒绝时返回 false）。
    pub fn handle_remote(&self, text: &str) -> bool {
        if text.is_empty() || text.len() > MAX_CLIPBOARD_BYTES {
            return false;
        }
        let mut last = match self.last.lock() {
            Ok(guard) => guard,
            Err(_) => return false,
        };
        if last.as_deref() == Some(text) {
            return false;
        }
        if !write_clipboard(text) {
            return false;
        }
        *last = Some(text.to_owned());
        true
    }

    /// 检查本机剪贴板是否有新内容，有则发给对端。返回是否发送。
    pub fn poll_and_send(&self, sender: &SharedSender) -> crate::Result<bool> {
        let Some(text) = normalize(read_clipboard()) else {
            return Ok(false);
        };
        let mut last = self
            .last
            .lock()
            .map_err(|_| crate::Error::Protocol("剪贴板状态已损坏".into()))?;
        if last.as_deref() == Some(text.as_str()) {
            return Ok(false);
        }
        let message = encode_clipboard_message(&text);
        send_shared(sender, &message)?;
        *last = Some(text);
        Ok(true)
    }

    /// 启动后台轮询线程；会话停止时自动退出。发送失败（连接断开）时也退出。
    pub fn spawn_poll(
        self: &Arc<Self>,
        sender: SharedSender,
        stop: Arc<AtomicBool>,
    ) -> std::io::Result<JoinHandle<()>> {
        let state = self.clone();
        thread::Builder::new()
            .name("nexere-remote-clip".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let mut waited = 0u64;
                    while waited < 250 && !stop.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(50));
                        waited += 50;
                    }
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    match state.poll_and_send(&sender) {
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rejects_empty_and_oversized() {
        assert!(normalize(Some(String::new())).is_none());
        assert!(normalize(Some("a".repeat(MAX_CLIPBOARD_BYTES + 1))).is_none());
        assert!(normalize(Some("ok".into())).is_some());
        assert!(normalize(None).is_none());
    }

    #[test]
    fn same_text_is_not_resent() {
        let state = ClipboardState::with_last(Some("abc".into()));
        assert!(!state.handle_remote("abc"));
        assert!(!state.handle_remote(""));
        assert!(!state.handle_remote(&"a".repeat(MAX_CLIPBOARD_BYTES + 1)));
    }
}
