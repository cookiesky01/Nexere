//! 系统剪贴板命令（终端 / 远程桌面的“复制 / 粘贴”走这里）。
//!
//! 为什么不让前端用 `navigator.clipboard`：Tauri 2 的 WebView 在自定义协议
//! （`tauri://`、`http://tauri.localhost`）或非焦点状态下经常没有剪贴板权限，
//! 不同平台行为也不一致。这里用 `arboard` 直接读写系统剪贴板，和远程桌面模块
//! 用的是同一套实现。
//!
//! 错误语义很重要：读取时“剪贴板里没有文本”和真正的失败必须分开——前端会把前者
//! 映射成“剪贴板为空”，把后者展示出来；如果都返回空串，用户会以为复制成功。

/// 把读取剪贴板时的 arboard 错误转成给用户看的文案。
fn read_error_text(e: arboard::Error) -> String {
    match e {
        arboard::Error::ContentNotAvailable => "剪贴板里没有文本".to_string(),
        other => format!("读取剪贴板失败：{other}"),
    }
}

/// 把写入剪贴板时的 arboard 错误转成给用户看的文案。
fn write_error_text(e: arboard::Error) -> String {
    match e {
        arboard::Error::ClipboardOccupied => "剪贴板正被其它程序占用，请稍后重试".to_string(),
        other => format!("写入剪贴板失败：{other}"),
    }
}

/// 读取系统剪贴板里的文本。空/非文本返回 `Err("剪贴板里没有文本")`。
#[tauri::command]
pub async fn clipboard_read() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let _guard = nexere_remote::clipboard_lock();
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| format!("打开系统剪贴板失败：{e}"))?;
        clipboard.get_text().map_err(read_error_text)
    })
    .await
    .map_err(|e| format!("读取剪贴板失败：{e}"))?
}

/// 写入文本到系统剪贴板。空串允许（等价于清空文本剪贴板）。
#[tauri::command]
pub async fn clipboard_write(text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = nexere_remote::clipboard_lock();
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| format!("打开系统剪贴板失败：{e}"))?;
        clipboard.set_text(text).map_err(write_error_text)
    })
    .await
    .map_err(|e| format!("写入剪贴板失败：{e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_clipboard_is_distinct_from_real_failure() {
        let msg = read_error_text(arboard::Error::ContentNotAvailable);
        assert_eq!(msg, "剪贴板里没有文本");
        // 其它错误必须保留原因，不能被前端当成“空”
        let msg = read_error_text(arboard::Error::ClipboardNotSupported);
        assert!(msg.starts_with("读取剪贴板失败："), "{msg}");
        assert_ne!(msg, "剪贴板里没有文本");
    }

    #[test]
    fn write_failure_messages_are_readable() {
        let msg = write_error_text(arboard::Error::ClipboardOccupied);
        assert!(msg.contains("占用"), "{msg}");
        let msg = write_error_text(arboard::Error::ClipboardNotSupported);
        assert!(msg.starts_with("写入剪贴板失败："), "{msg}");
    }
}
