//! CLIPRDR 静态虚拟通道：本机系统剪贴板与远端剪贴板的纯文本双向同步。
//!
//! 分层：
//! - `ironrdp-cliprdr` 只实现 MS-RDPECLIP 的报文编解码与状态机，真正的剪贴板本体
//!   （读什么、写哪里）必须由客户端实现 [`CliprdrBackend`]；
//! - 本机侧的读写交给 `arboard`：纯 Rust，Linux 走 X11 协议、Windows 走 Win32，
//!   不链接 GTK 之类的系统库；
//! - 远端内容写进本机之后必须记住这份文本，否则轮询线程会把它当成"用户刚复制的内容"
//!   再推回远端，形成 A→B→A 的无限回环。`last` 就是这道闸。
//!
//! 平台注意：Linux 下 X11 剪贴板的所有权跟着进程走，写入用的那个 `Clipboard` 实例一旦
//! 析构，内容立刻失效。所以写入不能就地 `new` 一个实例了事，而是排队交给常驻的轮询线程，
//! 由它持有的那个实例执行 `set_text`。
//!
//! 范围：只同步文本（CF_UNICODETEXT / CF_TEXT）。图片与"文件剪贴板"（复制文件到远端
//! 资源管理器）不在本模块处理，`on_file_contents_*` 一律空实现。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ironrdp_cliprdr::backend::{ClipboardMessage, CliprdrBackend};
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    OwnedFormatDataResponse,
};
use ironrdp_cliprdr::{Client, Cliprdr};
use ironrdp_core::impl_as_any;

/// Windows 的 `CF_TEXT`（ANSI）。
const CF_TEXT: u32 = 1;
/// Windows 的 `CF_UNICODETEXT`（UTF-16LE）。
const CF_UNICODETEXT: u32 = 13;
/// 单次同步的文本上限。剪贴板里塞几十兆日志的场景极少，超过就放弃，避免占用内存。
const MAX_TEXT: usize = 4 * 1024 * 1024;
/// 轮询本地剪贴板的间隔。350ms 是"复制完切到远端按 Ctrl+V"的体感临界点。
const POLL_INTERVAL: Duration = Duration::from_millis(350);

/// 一个可用的剪贴板桥。会话线程持有它，负责把 backend 的消息搬运到通道上。
pub struct Bridge {
    /// CLIPRDR 侧要发往远端的消息（由会话主循环 drain）。
    pub rx: Receiver<ClipboardMessage>,
    /// 远端内容落到本机后的通知（字符数），由会话主循环转成事件抛给上层。
    pub notice_rx: Receiver<usize>,
    tx: Sender<ClipboardMessage>,
    /// 最近一次"已知"的剪贴板内容，用来抑制回环。
    last: Arc<Mutex<String>>,
    /// 交给轮询线程执行的写入任务。
    write_tx: Sender<String>,
    stop: Arc<AtomicBool>,
    dir: String,
}

impl Default for Bridge {
    fn default() -> Self {
        Self::new()
    }
}

impl Bridge {
    /// 起一个剪贴板桥。远端内容真正写进本机后，会通过 `notice_rx` 报告字符数
    /// （只上报规模，不把内容抛给上层，避免日志或前端持有明文）。
    pub fn new() -> Self {
        let (tx, rx) = channel();
        let (write_tx, write_rx) = channel::<String>();
        let (notice_tx, notice_rx) = channel::<usize>();
        let last = Arc::new(Mutex::new(String::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let dir = std::env::temp_dir().to_string_lossy().into_owned();

        let thread_last = last.clone();
        let thread_stop = stop.clone();
        let thread_tx = tx.clone();
        std::thread::Builder::new()
            .name("nexere-clip".into())
            .spawn(move || {
                // 延迟建连：Tauri 启动时可能还没有图形会话，拿不到剪贴板不算错误。
                let mut clip: Option<arboard::Clipboard> = arboard::Clipboard::new().ok();
                let mut ticks: u32 = 0;

                while !thread_stop.load(Ordering::Relaxed) {
                    // 先看有没有远端写下来的内容，这段等待同时充当轮询节拍。
                    match write_rx.recv_timeout(POLL_INTERVAL) {
                        Ok(text) => {
                            if clip.is_none() {
                                clip = arboard::Clipboard::new().ok();
                            }
                            // 只有真的写进本机剪贴板才更新"已知内容"并通知前端：
                            // 旧实现不管 set_text 成功与否都更新 last 并发 notice，写失败时
                            // 前端会收到"已复制到本机剪贴板"的假提示，且旧本机内容会在下一轮
                            // 被当成新内容回推给远端。写失败时不改 last，避免这两个副作用。
                            let written = match clip.as_mut() {
                                Some(c) => c.set_text(text.clone()).is_ok(),
                                None => false,
                            };
                            if written {
                                if let Ok(mut l) = thread_last.lock() {
                                    *l = text.clone();
                                }
                                let _ = notice_tx.send(text.chars().count());
                            }
                            continue;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    }

                    ticks = ticks.wrapping_add(1);
                    if clip.is_none() {
                        // 大约每 10 秒重试一次，避免无图形会话时空转。
                        // 这里不用 `is_multiple_of`：它要 Rust 1.87+，而本项目的
                        // MSRV 是 1.80，不能为了一个 lint 抬门槛。
                        #[allow(clippy::manual_is_multiple_of)]
                        let retry = ticks % 28 == 0;
                        if retry {
                            clip = arboard::Clipboard::new().ok();
                        }
                        continue;
                    }

                    let Some(c) = clip.as_mut() else { continue };
                    let Ok(text) = c.get_text() else { continue };
                    if text.is_empty() || text.len() > MAX_TEXT {
                        continue;
                    }

                    // 与"已知内容"比对：相同说明是远端刚写下来的，不能再推回去。
                    let changed = match thread_last.lock() {
                        Ok(mut l) => {
                            if *l == text {
                                false
                            } else {
                                *l = text.clone();
                                true
                            }
                        }
                        Err(_) => false,
                    };

                    if changed {
                        let formats = vec![ClipboardFormat::new(ClipboardFormatId(CF_UNICODETEXT))];
                        if thread_tx
                            .send(ClipboardMessage::SendInitiateCopy(formats))
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            })
            .ok();

        Self {
            rx,
            notice_rx,
            tx,
            last,
            write_tx,
            stop,
            dir,
        }
    }

    /// 构造挂到静态通道集合上的处理器。`Cliprdr` 会拥有 backend，回调里的消息统一走 `tx`。
    pub fn processor(&self) -> Cliprdr<Client> {
        Cliprdr::new(Box::new(LocalBackend {
            tx: self.tx.clone(),
            write_tx: self.write_tx.clone(),
            last: self.last.clone(),
            dir: self.dir.clone(),
        }))
    }

    /// 会话结束时收尾，轮询线程下一拍就会退出。
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Bridge {
    /// 会话因为任何原因结束（正常断开、握手失败、上层 panic）都要停掉轮询线程，
    /// 否则它会在后台一直读剪贴板。
    fn drop(&mut self) {
        self.stop();
    }
}

/// 本机剪贴板后端。
struct LocalBackend {
    tx: Sender<ClipboardMessage>,
    write_tx: Sender<String>,
    last: Arc<Mutex<String>>,
    dir: String,
}

impl_as_any!(LocalBackend);

impl std::fmt::Debug for LocalBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalBackend")
            .field("dir", &self.dir)
            .finish()
    }
}

/// 从远端上报的格式清单里挑一个我们能接的：优先 Unicode，其次 ANSI。
///
/// 单独成函数是为了能测：`on_remote_copy` 命中哪个格式，全靠这十几行。
fn pick_format(formats: &[ClipboardFormat]) -> Option<ClipboardFormatId> {
    formats
        .iter()
        .find(|f| f.id().0 == CF_UNICODETEXT)
        .or_else(|| formats.iter().find(|f| f.id().0 == CF_TEXT))
        .map(|f| f.id())
}

impl LocalBackend {
    /// 读一次本机剪贴板文本。这里临时建实例没问题：读取不影响所有权。
    fn read_local() -> Option<String> {
        arboard::Clipboard::new().ok()?.get_text().ok()
    }

    /// 把本机当前的剪贴板内容登记为"可被远端粘贴"。
    fn announce(&self) {
        let formats = vec![ClipboardFormat::new(ClipboardFormatId(CF_UNICODETEXT))];
        let _ = self.tx.send(ClipboardMessage::SendInitiateCopy(formats));
    }
}

impl CliprdrBackend for LocalBackend {
    fn temporary_directory(&self) -> &str {
        &self.dir
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        // 只做延迟渲染的文本，不宣称长格式名、图片、文件列表能力。
        ClipboardGeneralCapabilityFlags::empty()
    }

    fn on_ready(&mut self) {
        // 通道初始化完成：先把本机已有的内容告诉远端，否则第一次粘贴会拿到空。
        self.announce();
    }

    fn on_request_format_list(&mut self) {
        // 服务端要求我们上报本地格式，语义与"用户刚复制"一致。
        self.announce();
    }

    fn on_process_negotiated_capabilities(
        &mut self,
        _capabilities: ClipboardGeneralCapabilityFlags,
    ) {
    }

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        // 远端复制了东西：挑一个我们能接的格式回要。
        if let Some(format) = pick_format(available_formats) {
            let _ = self.tx.send(ClipboardMessage::SendInitiatePaste(format));
        }
    }

    fn on_format_data_request(&mut self, _request: FormatDataRequest) {
        // 远端按了 Ctrl+V，要我们提供数据。现读现给，保证拿到的是最新内容。
        if let Some(text) = Self::read_local() {
            if !text.is_empty() && text.len() <= MAX_TEXT {
                let _ = self.tx.send(ClipboardMessage::SendFormatData(
                    OwnedFormatDataResponse::new_unicode_string(&text),
                ));
            }
        }
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let text = response
            .to_unicode_string()
            .or_else(|_| response.to_string())
            .unwrap_or_default();

        if text.is_empty() || text.len() > MAX_TEXT {
            return;
        }

        // 交给轮询线程执行真正的写入：X11 上剪贴板内容绑在实例上，必须由常驻实例持有。
        let _ = self.write_tx.send(text.clone());
        if let Ok(mut l) = self.last.lock() {
            *l = text;
        }
    }

    fn on_file_contents_request(&mut self, _request: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _response: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _data_id: LockDataId) {}

    fn on_unlock(&mut self, _data_id: LockDataId) {}
}
#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(id: u32) -> ClipboardFormat {
        ClipboardFormat::new(ClipboardFormatId(id))
    }

    #[test]
    fn 优先选_unicode() {
        let formats = vec![fmt(CF_TEXT), fmt(CF_UNICODETEXT), fmt(8)];
        assert_eq!(pick_format(&formats).map(|f| f.0), Some(CF_UNICODETEXT));
    }

    #[test]
    fn 没有_unicode_时退到_ansi() {
        let formats = vec![fmt(8), fmt(CF_TEXT)];
        assert_eq!(pick_format(&formats).map(|f| f.0), Some(CF_TEXT));
    }

    #[test]
    fn 只有图片等不可接格式时返回_none() {
        // 17 = CF_DIBV5，18 = CF_HDROP（文件剪贴板），都不处理
        let formats = vec![fmt(17), fmt(18)];
        assert!(pick_format(&formats).is_none());
    }

    #[test]
    fn 空清单返回_none() {
        assert!(pick_format(&[]).is_none());
    }
}
