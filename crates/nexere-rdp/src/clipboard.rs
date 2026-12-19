//! CLIPRDR 静态虚拟通道：本机系统剪贴板与远端剪贴板的文本 / 图片双向同步。
//!
//! 分层：
//! - `ironrdp-cliprdr` 只实现 MS-RDPECLIP 的报文编解码与状态机，真正的剪贴板本体
//!   （读什么、写哪里）必须由客户端实现 [`CliprdrBackend`]；
//! - 本机侧的读写：Windows 走 `clipboard-win`（文本 + CF_DIB/CF_DIBV5 图片）；
//!   其他平台仍由 `arboard` 处理文本（X11 协议，不链接 GTK 之类的系统库），图片同步暂仅 Windows；
//! - 远端内容写进本机之后必须记住这份内容，否则轮询线程会把它当成"用户刚复制的内容"
//!   再推回远端，形成 A→B→A 的无限回环。`last` 就是这道闸。
//!
//! 平台注意：Linux 下 X11 剪贴板的所有权跟着进程走，写入用的那个 `Clipboard` 实例一旦
//! 析构，内容立刻失效。所以写入不能就地 `new` 一个实例了事，而是排队交给常驻的轮询线程，
//! 由它持有的那个实例执行写入。
//!
//! 范围：文本（CF_UNICODETEXT / CF_TEXT）、静态图片（CF_DIB / CF_DIBV5，32/24 位
//! BI_RGB 与标准 RGBA 掩码的 BI_BITFIELDS）与文件剪贴板（CF_HDROP / CLIPRDR 文件流，
//! 仅 Windows 本机侧）。文件按列表登记与拉取，写入 `%TEMP%\NexereRdpFiles-*` 后把真实路径
//! 写入本机剪贴板，由资源管理器完成粘贴。

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ironrdp_cliprdr::backend::{ClipboardMessage, CliprdrBackend};
use ironrdp_cliprdr::pdu::{
    ClipboardFileAttributes, ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags,
    FileContentsFlags, FileContentsRequest, FileContentsResponse, FileDescriptor,
    FormatDataRequest, FormatDataResponse, LockDataId, OwnedFormatDataResponse,
};
use ironrdp_cliprdr::{Client, Cliprdr};
use ironrdp_core::impl_as_any;

/// Windows 的 `CF_TEXT`（ANSI）。
const CF_TEXT: u32 = 1;
/// Windows 的 `CF_DIB`（BITMAPINFOHEADER + 像素数据，不含文件头）。
const CF_DIB: u32 = 8;
/// Windows 的 `CF_UNICODETEXT`（UTF-16LE）。
const CF_UNICODETEXT: u32 = 13;
/// Windows 的 `CF_DIBV5`（BITMAPV5HEADER + 像素数据，可带 alpha 与色彩空间）。
const CF_DIBV5: u32 = 17;
/// 单次同步的文本上限。剪贴板里塞几十兆日志的场景极少，超过就放弃，避免占用内存。
const MAX_TEXT: usize = 4 * 1024 * 1024;
/// 单张图片的像素上限（约 4000×4000），防止异常数据把内存撑爆。
const MAX_IMAGE_PIXELS: usize = 16_000_000;
/// 单张图片编码后的字节上限。原生 BGRA 4K 图约 33 MB。
const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
/// 轮询本地剪贴板的间隔。350ms 是"复制完切到远端按 Ctrl+V"的体感临界点。
const POLL_INTERVAL: Duration = Duration::from_millis(350);
/// 图片体量大，轮询比文本慢一些（每 3 拍约 1 秒读一次）。
const IMAGE_POLL_EVERY: u32 = 3;
/// CLIPRDR 文件列表格式名（MS-RDPECLIP 固定名称，ID 由对端动态分配）。
const FILE_LIST_FORMAT_NAME: &str = "FileGroupDescriptorW";
/// 单次文件列表最多登记的文件数。
const MAX_FILES: usize = 512;
/// 单个文件大小上限（1 GiB）；流式传输，不整块进内存。
const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
/// 一次剪贴板文件传输的总字节上限（2 GiB）。
const MAX_TOTAL_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// 每次 FILE_CONTENTS_REQUEST 读取的块大小（64 KiB）。
const FILE_CHUNK: u32 = 64 * 1024;
/// 远端文件写入本机后给前端的事件值：`usize::MAX` 表示文件列表，避免与文本字符数/图片 0 冲突。
const FILE_NOTICE: usize = usize::MAX;

/// 最近一次"已知"的剪贴板内容，用来抑制回环。
#[derive(Default)]
struct LastClip {
    text: String,
    /// 图片指纹；0 表示没有已知图片。
    image: u64,
    /// 文件列表指纹；0 表示没有已知文件列表。
    files: u64,
}

/// 排队交给轮询线程执行的写入任务。
enum ClipWrite {
    Text(String),
    Image {
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    },
    Files(Vec<PathBuf>),
}

/// 一个可用的剪贴板桥。会话线程持有它，负责把 backend 的消息搬运到通道上。
pub struct Bridge {
    /// CLIPRDR 侧要发往远端的消息（由会话主循环 drain）。
    pub rx: Receiver<ClipboardMessage>,
    /// 远端内容落到本机后的通知：文本为字符数，图片为 0（由会话主循环转成事件抛给上层）。
    pub notice_rx: Receiver<usize>,
    tx: Sender<ClipboardMessage>,
    /// 交给轮询线程执行的写入任务。
    write_tx: Sender<ClipWrite>,
    stop: Arc<AtomicBool>,
    dir: String,
    /// 本机当前文件列表（供拉取时定位源文件）；轮询线程与 backend 共享。
    local_files: Arc<Mutex<Vec<LocalFileEntry>>>,
    /// 对端是否协商了文件剪贴板能力。
    file_clip: Arc<AtomicBool>,
}

impl Default for Bridge {
    fn default() -> Self {
        Self::new()
    }
}

impl Bridge {
    /// 起一个剪贴板桥。远端内容真正写进本机后，会通过 `notice_rx` 报告规模：
    /// 文本为字符数，图片为 0（只上报规模，不把内容抛给上层，避免日志或前端持有明文）。
    pub fn new() -> Self {
        let (tx, rx) = channel();
        let (write_tx, write_rx) = channel::<ClipWrite>();
        let (notice_tx, notice_rx) = channel::<usize>();
        let last = Arc::new(Mutex::new(LastClip::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let local_files = Arc::new(Mutex::new(Vec::new()));
        let file_clip = Arc::new(AtomicBool::new(false));

        let dir = std::env::temp_dir().to_string_lossy().into_owned();

        let thread_last = last.clone();
        let thread_stop = stop.clone();
        let thread_tx = tx.clone();
        let thread_files = local_files.clone();
        let thread_file_clip = file_clip.clone();
        std::thread::Builder::new()
            .name("nexere-clip".into())
            .spawn(move || {
                // 延迟建连：Tauri 启动时可能还没有图形会话，拿不到剪贴板不算错误。
                let mut clip = LocalClipboard::new();
                let mut ticks: u32 = 0;

                while !thread_stop.load(Ordering::Relaxed) {
                    // 先看有没有远端写下来的内容，这段等待同时充当轮询节拍。
                    match write_rx.recv_timeout(POLL_INTERVAL) {
                        Ok(write) => {
                            if clip.is_none() {
                                clip = LocalClipboard::new();
                            }
                            match write {
                                ClipWrite::Text(text) => {
                                    // 只有真的写进本机剪贴板才更新"已知内容"并通知前端：
                                    // 旧实现不管 set_text 成功与否都更新 last 并发 notice，写失败时
                                    // 前端会收到"已复制到本机剪贴板"的假提示，且旧本机内容会在下一轮
                                    // 被当成新内容回推给远端。写失败时不改 last，避免这两个副作用。
                                    let written =
                                        clip.as_mut().map(|c| c.set_text(&text)).unwrap_or(false);
                                    if written {
                                        if let Ok(mut l) = thread_last.lock() {
                                            l.text = text.clone();
                                            l.image = 0;
                                            l.files = 0;
                                        }
                                        let _ = notice_tx.send(text.chars().count());
                                    }
                                }
                                ClipWrite::Image {
                                    width,
                                    height,
                                    rgba,
                                } => {
                                    let written = clip
                                        .as_mut()
                                        .map(|c| c.set_image(width, height, &rgba))
                                        .unwrap_or(false);
                                    if written {
                                        let fingerprint = image_fingerprint(width, height, &rgba);
                                        if let Ok(mut l) = thread_last.lock() {
                                            l.text.clear();
                                            l.image = fingerprint;
                                            l.files = 0;
                                        }
                                        // 0 作为图片通知的约定值；图片内容本身不经通道外发。
                                        let _ = notice_tx.send(0);
                                    }
                                }
                                ClipWrite::Files(paths) => {
                                    let written =
                                        clip.as_mut().map(|c| c.set_files(&paths)).unwrap_or(false);
                                    if written {
                                        let entries = collect_local_files(&paths);
                                        let fingerprint = files_fingerprint(&entries);
                                        if let Ok(mut f) = thread_files.lock() {
                                            *f = entries.entries;
                                        }
                                        if let Ok(mut l) = thread_last.lock() {
                                            l.text.clear();
                                            l.image = 0;
                                            l.files = fingerprint;
                                        }
                                        let _ = notice_tx.send(FILE_NOTICE);
                                    }
                                }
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
                            clip = LocalClipboard::new();
                        }
                        continue;
                    }

                    let Some(c) = clip.as_mut() else { continue };

                    if let Some(text) = c.get_text() {
                        if !text.is_empty() && text.len() <= MAX_TEXT {
                            // 与"已知内容"比对：相同说明是远端刚写下来的，不能再推回去。
                            let changed = match thread_last.lock() {
                                Ok(mut l) => {
                                    if l.text == text {
                                        false
                                    } else {
                                        l.text = text.clone();
                                        l.image = 0;
                                        l.files = 0;
                                        true
                                    }
                                }
                                Err(_) => false,
                            };
                            if changed {
                                let formats =
                                    vec![ClipboardFormat::new(ClipboardFormatId(CF_UNICODETEXT))];
                                if thread_tx
                                    .send(ClipboardMessage::SendInitiateCopy(formats))
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            continue;
                        }
                    }

                    // 文本不可用时再看图片/文件列表，且降低轮询频率；文本探测不受影响。
                    #[allow(clippy::manual_is_multiple_of)]
                    if ticks % IMAGE_POLL_EVERY != 0 {
                        continue;
                    }
                    if let Some((w, h, rgba)) = c.get_image() {
                        let fingerprint = image_fingerprint(w, h, &rgba);
                        let changed = match thread_last.lock() {
                            Ok(mut l) => {
                                if l.image == fingerprint {
                                    false
                                } else {
                                    l.text.clear();
                                    l.image = fingerprint;
                                    l.files = 0;
                                    true
                                }
                            }
                            Err(_) => false,
                        };
                        if changed {
                            let formats = vec![
                                ClipboardFormat::new(ClipboardFormatId(CF_DIB)),
                                ClipboardFormat::new(ClipboardFormatId(CF_DIBV5)),
                            ];
                            if thread_tx
                                .send(ClipboardMessage::SendInitiateCopy(formats))
                                .is_err()
                            {
                                break;
                            }
                        }
                        continue;
                    }
                    // 图片不可用时检查文件列表（仅当对端协商了文件剪贴板能力）。
                    if !thread_file_clip.load(Ordering::Relaxed) {
                        continue;
                    }
                    if let Some(files) = read_local_files() {
                        let fingerprint = files_fingerprint(&files);
                        let changed = match thread_last.lock() {
                            Ok(mut l) => {
                                if l.files == fingerprint {
                                    false
                                } else {
                                    l.text.clear();
                                    l.image = 0;
                                    l.files = fingerprint;
                                    true
                                }
                            }
                            Err(_) => false,
                        };
                        if changed {
                            if let Ok(mut f) = thread_files.lock() {
                                *f = files.entries;
                            }
                            if thread_tx
                                .send(ClipboardMessage::SendInitiateFileCopy(files.descriptors))
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            })
            .ok();

        Self {
            rx,
            notice_rx,
            tx,
            write_tx,
            stop,
            dir,
            local_files,
            file_clip,
        }
    }

    /// 构造挂到静态通道集合上的处理器。`Cliprdr` 会拥有 backend，回调里的消息统一走 `tx`。
    pub fn processor(&self) -> Cliprdr<Client> {
        Cliprdr::new(Box::new(LocalBackend {
            tx: self.tx.clone(),
            write_tx: self.write_tx.clone(),
            requested: None,
            dir: self.dir.clone(),
            local_files: self.local_files.clone(),
            file_clip: self.file_clip.clone(),
            download: None,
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
    write_tx: Sender<ClipWrite>,
    /// 最近一次向远端请求的格式；收到 FORMAT_DATA_RESPONSE 时据此判断是文本还是图片。
    requested: Option<u32>,
    dir: String,
    /// 本机当前文件列表（与轮询线程共享，供远端拉取文件内容时定位源文件）。
    local_files: Arc<Mutex<Vec<LocalFileEntry>>>,
    /// 对端是否协商了文件剪贴板能力。
    file_clip: Arc<AtomicBool>,
    /// 当前正在接收的远端文件列表。
    download: Option<DownloadState>,
}

fn next_stream_id(next: &mut u32) -> u32 {
    let id = if *next == 0 { 1 } else { *next };
    *next = id.wrapping_add(1);
    if *next == 0 {
        *next = 1;
    }
    id
}

impl_as_any!(LocalBackend);

impl std::fmt::Debug for LocalBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalBackend")
            .field("dir", &self.dir)
            .finish()
    }
}

/// 从远端上报的格式清单里挑一个我们能接的：优先文本，其次 DIBV5（带 alpha）、DIB。
///
/// 单独成函数是为了能测：`on_remote_copy` 命中哪个格式，全靠这十几行。
fn pick_format(formats: &[ClipboardFormat]) -> Option<ClipboardFormatId> {
    let find = |id: u32| formats.iter().find(|f| f.id().0 == id).map(|f| f.id());
    find(CF_UNICODETEXT)
        .or_else(|| find(CF_TEXT))
        .or_else(|| find(CF_DIBV5))
        .or_else(|| find(CF_DIB))
}

/// 轮询线程持有的系统剪贴板句柄。
///
/// Windows 上每次读写都会重新打开剪贴板，这里不保留 Win32 句柄；其他平台需要常驻
/// `arboard::Clipboard` 才能维持 X11 剪贴板所有权。
struct LocalClipboard {
    #[cfg(not(windows))]
    inner: Option<arboard::Clipboard>,
}

impl LocalClipboard {
    fn new() -> Option<Self> {
        #[cfg(windows)]
        {
            Some(Self {})
        }
        #[cfg(not(windows))]
        {
            arboard::Clipboard::new()
                .ok()
                .map(|inner| Self { inner: Some(inner) })
        }
    }

    fn set_text(&mut self, text: &str) -> bool {
        #[cfg(windows)]
        {
            clipboard_win::set_clipboard_string(text).is_ok()
        }
        #[cfg(not(windows))]
        {
            self.inner
                .as_mut()
                .map(|c| c.set_text(text.to_owned()).is_ok())
                .unwrap_or(false)
        }
    }

    fn get_text(&mut self) -> Option<String> {
        #[cfg(windows)]
        {
            clipboard_win::get_clipboard_string().ok()
        }
        #[cfg(not(windows))]
        {
            self.inner.as_mut()?.get_text().ok()
        }
    }

    fn get_image(&mut self) -> Option<(usize, usize, Vec<u8>)> {
        read_local_image()
    }

    fn set_image(&mut self, width: usize, height: usize, rgba: &[u8]) -> bool {
        #[cfg(windows)]
        {
            set_windows_image(width, height, rgba)
        }
        #[cfg(not(windows))]
        {
            let _ = (width, height, rgba);
            false
        }
    }

    /// 把远端传来的文件列表写入本机剪贴板（CF_HDROP），资源管理器可直接粘贴。
    fn set_files(&mut self, paths: &[PathBuf]) -> bool {
        #[cfg(windows)]
        {
            use clipboard_win::{formats, Clipboard, Setter as _};
            if paths.is_empty() {
                return false;
            }
            let list: Vec<String> = paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let Ok(_clip) = Clipboard::new_attempts(10) else {
                return false;
            };
            if clipboard_win::raw::empty().is_err() {
                return false;
            }
            formats::FileList.write_clipboard(&list).is_ok()
        }
        #[cfg(not(windows))]
        {
            let _ = paths;
            false
        }
    }
}

/// 本机文件剪贴板里的一个文件：磁盘路径 + 给远端的描述符。
#[derive(Clone)]
struct LocalFileEntry {
    path: PathBuf,
    descriptor: FileDescriptor,
}

/// 本机当前文件列表（用于上报与响应远端的文件内容请求）。
#[derive(Default)]
struct LocalFiles {
    entries: Vec<LocalFileEntry>,
    descriptors: Vec<FileDescriptor>,
}

/// 一次远端文件复制（远端复制文件到本机剪贴板）的下载状态。
struct DownloadState {
    dir: PathBuf,
    entries: Vec<DownloadEntry>,
    index: usize,
    next_stream: u32,
    pending: Option<PendingRequest>,
    declared_total: u64,
}

struct DownloadEntry {
    target: PathBuf,
    size: Option<u64>,
    received: u64,
    file: Option<File>,
}

#[derive(Clone, Copy)]
struct PendingRequest {
    stream_id: u32,
    index: usize,
    kind: PendingKind,
}

#[derive(Clone, Copy)]
enum PendingKind {
    Size,
    Range { position: u64, len: u32 },
}

/// 下载目录序号，避免同名覆盖。
static DOWNLOAD_SEQ: AtomicU64 = AtomicU64::new(0);

/// 校验单个路径片段：拒绝分隔符、控制字符、Windows 设备名与尾随点/空格。
fn safe_file_component(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return false;
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// 把远端文件描述符的 `relative_path` + `name` 变成安全的相对路径；不安全返回 None。
fn safe_relative_path(relative: Option<&str>, name: &str) -> Option<PathBuf> {
    if !safe_file_component(name) {
        return None;
    }
    let mut out = PathBuf::new();
    if let Some(rel) = relative {
        if rel.is_empty() || rel.len() > 260 {
            return None;
        }
        let parts: Vec<&str> = rel.split('\\').collect();
        if parts.len() > 16 || parts.iter().any(|p| !safe_file_component(p)) {
            return None;
        }
        for part in parts {
            out.push(part);
        }
    }
    out.push(name);
    Some(out)
}

/// 递归收集待提供文件（目录展开为相对路径），跳过符号链接、设备名与超限文件。
fn collect_local_files(paths: &[PathBuf]) -> LocalFiles {
    let mut out = LocalFiles::default();
    let mut total = 0u64;
    for path in paths {
        if out.entries.len() >= MAX_FILES {
            break;
        }
        collect_one(path, None, &mut out, &mut total);
    }
    out
}

fn collect_one(path: &Path, relative: Option<&str>, out: &mut LocalFiles, total: &mut u64) {
    if out.entries.len() >= MAX_FILES {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    if !safe_file_component(name) {
        return;
    }
    if meta.is_dir() {
        if relative.is_some() && relative.unwrap_or("").len() > 200 {
            return;
        }
        if relative.is_none() && out.descriptors.len() >= MAX_FILES {
            return;
        }
        let next = match relative {
            Some(prefix) => format!("{prefix}\\{name}"),
            None => name.to_string(),
        };
        let Ok(rd) = std::fs::read_dir(path) else {
            return;
        };
        for child in rd.flatten() {
            collect_one(&child.path(), Some(&next), out, total);
            if out.entries.len() >= MAX_FILES {
                return;
            }
        }
        return;
    }
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return;
    }
    if total.saturating_add(meta.len()) > MAX_TOTAL_FILE_BYTES {
        return;
    }
    *total += meta.len();
    let mut descriptor = FileDescriptor::new(name)
        .with_file_size(meta.len())
        .with_attributes(ClipboardFileAttributes::ARCHIVE);
    if let Some(rel) = relative {
        descriptor = descriptor.with_relative_path(rel.to_string());
    }
    out.descriptors.push(descriptor.clone());
    out.entries.push(LocalFileEntry {
        path: path.to_path_buf(),
        descriptor,
    });
}

/// 文件列表指纹：路径、大小与修改时间都参与，便于轮询线程发现变化。
fn files_fingerprint(files: &LocalFiles) -> u64 {
    if files.entries.is_empty() {
        return 0;
    }
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for entry in &files.entries {
        for b in entry.path.to_string_lossy().bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= entry.descriptor.file_size.unwrap_or(0);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        if let Ok(meta) = std::fs::metadata(&entry.path) {
            if let Ok(modified) = meta.modified() {
                if let Ok(d) = modified.duration_since(std::time::UNIX_EPOCH) {
                    h ^= d.as_nanos() as u64;
                    h = h.wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
        }
    }
    if h == 0 {
        1
    } else {
        h
    }
}

/// 读取本机剪贴板文件列表（CF_HDROP）。
fn read_local_files() -> Option<LocalFiles> {
    #[cfg(windows)]
    {
        let paths =
            clipboard_win::get_clipboard::<Vec<String>, _>(clipboard_win::formats::FileList)
                .ok()?;
        if paths.is_empty() {
            return None;
        }
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let files = collect_local_files(&paths);
        if files.entries.is_empty() {
            None
        } else {
            Some(files)
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 从格式清单里挑文件列表格式名（`FileGroupDescriptorW`）。
fn pick_file_format(formats: &[ClipboardFormat]) -> Option<ClipboardFormatId> {
    formats
        .iter()
        .find(|f| {
            f.name()
                .map(|n| n.value() == FILE_LIST_FORMAT_NAME)
                .unwrap_or(false)
        })
        .map(|f| f.id())
}

/// 校验图片尺寸并返回 RGBA；尺寸/字节超限时放弃。
#[cfg(any(windows, test))]
fn validate_image(width: usize, height: usize, rgba: Vec<u8>) -> Option<(usize, usize, Vec<u8>)> {
    if width == 0 || height == 0 || width.saturating_mul(height) > MAX_IMAGE_PIXELS {
        return None;
    }
    let expected = width.checked_mul(height)?.checked_mul(4)?;
    if rgba.len() != expected || expected > MAX_IMAGE_BYTES {
        return None;
    }
    Some((width, height, rgba))
}

/// 读取本机剪贴板文本。这里临时建实例没问题：读取不影响所有权。
fn read_local_text() -> Option<String> {
    #[cfg(windows)]
    let text = clipboard_win::get_clipboard_string().ok()?;
    #[cfg(not(windows))]
    let text = {
        let mut clip = arboard::Clipboard::new().ok()?;
        clip.get_text().ok()?
    };
    if text.is_empty() || text.len() > MAX_TEXT {
        return None;
    }
    Some(text)
}

/// 读取本机剪贴板图片（RGBA），超出像素/字节上限时放弃。
///
/// Windows 依次尝试 CF_DIBV5（保留 alpha）和 CF_DIB；其他平台暂不支持图片剪贴板。
fn read_local_image() -> Option<(usize, usize, Vec<u8>)> {
    #[cfg(windows)]
    {
        for format in [CF_DIBV5, CF_DIB] {
            let Ok(data) =
                clipboard_win::get_clipboard::<Vec<u8>, _>(clipboard_win::formats::RawData(format))
            else {
                continue;
            };
            if let Some((w, h, rgba)) =
                decode_dib(&data).and_then(|(w, h, rgba)| validate_image(w, h, rgba))
            {
                return Some((w, h, rgba));
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 把 RGBA 写入 Windows 剪贴板：同时提供 CF_DIBV5（带 alpha）与 CF_DIB（兼容旧程序）。
#[cfg(windows)]
fn set_windows_image(width: usize, height: usize, rgba: &[u8]) -> bool {
    let (Some(v5), Some(legacy)) = (
        encode_dib(width, height, rgba, true),
        encode_dib(width, height, rgba, false),
    ) else {
        return false;
    };
    let ok = std::cell::Cell::new(false);
    let opened = clipboard_win::with_clipboard(|| {
        // raw::set 会先清空剪贴板，后续格式用 set_without_clear 追加。
        let first = clipboard_win::raw::set(CF_DIBV5, &v5).is_ok();
        let second = first && clipboard_win::raw::set_without_clear(CF_DIB, &legacy).is_ok();
        ok.set(second);
    });
    opened.is_ok() && ok.get()
}

/// 轮询线程与测试共用的图片指纹（FNV-1a 64）。
fn image_fingerprint(width: usize, height: usize, rgba: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(&(width as u64).to_le_bytes());
    feed(&(height as u64).to_le_bytes());
    feed(rgba);
    hash
}

/// 把 RGBA（顶行在前）编码成 Windows DIB（不含 BITMAPFILEHEADER）。
///
/// `v5` 为真时使用 124 字节 BITMAPV5HEADER + BI_BITFIELDS（保留 alpha）；
/// 否则使用 40 字节 BITMAPINFOHEADER + 32 位 BI_RGB（alpha 固定为不透明）。
fn encode_dib(width: usize, height: usize, rgba: &[u8], v5: bool) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > i32::MAX as usize || height > i32::MAX as usize {
        return None;
    }
    let pixels = width.checked_mul(height)?;
    if pixels > MAX_IMAGE_PIXELS {
        return None;
    }
    let pixel_bytes = pixels.checked_mul(4)?;
    if pixel_bytes > MAX_IMAGE_BYTES || rgba.len() != pixel_bytes {
        return None;
    }
    let header_size = if v5 { 124usize } else { 40usize };
    let mut out = Vec::with_capacity(header_size + pixel_bytes);

    out.extend_from_slice(&(header_size as u32).to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    let compression: u32 = if v5 { 3 } else { 0 }; // BI_BITFIELDS / BI_RGB
    out.extend_from_slice(&compression.to_le_bytes());
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // biXPelsPerMeter / biYPelsPerMeter / biClrUsed / biClrImportant
    if v5 {
        out.extend_from_slice(&0x00FF_0000u32.to_le_bytes()); // red mask
        out.extend_from_slice(&0x0000_FF00u32.to_le_bytes()); // green mask
        out.extend_from_slice(&0x0000_00FFu32.to_le_bytes()); // blue mask
        out.extend_from_slice(&0xFF00_0000u32.to_le_bytes()); // alpha mask
        out.extend_from_slice(&0x7352_4742u32.to_le_bytes()); // bV5CSType = LCS_sRGB
        out.extend_from_slice(&[0u8; 64]); // endpoints + gammas + intent + profile
    }
    debug_assert_eq!(out.len(), header_size);

    // DIB 默认底行在前；每像素 BGRA。
    for y in (0..height).rev() {
        let row = &rgba[y * width * 4..(y + 1) * width * 4];
        for x in 0..width {
            let px = &row[x * 4..x * 4 + 4];
            out.push(px[2]);
            out.push(px[1]);
            out.push(px[0]);
            out.push(if v5 { px[3] } else { 255 });
        }
    }
    Some(out)
}

fn read_u32_le(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn read_u16_le(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset + 2)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

/// 把 Windows DIB 解码成 RGBA（顶行在前）。
///
/// 支持 24/32 位 BI_RGB，以及 32 位标准掩码（BGRA 字节序）的 BI_BITFIELDS；
/// 调色板、RLE、非标准掩码返回 `None`，由上层静默忽略。
fn decode_dib(data: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let header_size = read_u32_le(data, 0)? as usize;
    if header_size < 40 || data.len() < header_size {
        return None;
    }
    let width = read_u32_le(data, 4)? as i32;
    let height_raw = read_u32_le(data, 8)? as i32;
    if width <= 0 || height_raw == 0 {
        return None;
    }
    let width = width as usize;
    let height = height_raw.unsigned_abs() as usize;
    let pixels = width.checked_mul(height)?;
    if pixels == 0 || pixels > MAX_IMAGE_PIXELS {
        return None;
    }
    let bit_count = read_u16_le(data, 14)? as usize;
    let compression = read_u32_le(data, 16)?;
    let bpp = match bit_count {
        24 => 3usize,
        32 => 4usize,
        _ => return None,
    };
    let pixel_offset = match compression {
        0 => header_size,
        3 => {
            if bit_count != 32 {
                return None;
            }
            if header_size >= 108 {
                let red = read_u32_le(data, 40)?;
                let green = read_u32_le(data, 44)?;
                let blue = read_u32_le(data, 48)?;
                let alpha = read_u32_le(data, 52)?;
                let standard = red == 0x00FF_0000
                    && green == 0x0000_FF00
                    && blue == 0x0000_00FF
                    && (alpha == 0xFF00_0000 || alpha == 0);
                if !standard {
                    return None;
                }
                header_size
            } else {
                let red = read_u32_le(data, header_size)?;
                let green = read_u32_le(data, header_size + 4)?;
                let blue = read_u32_le(data, header_size + 8)?;
                if red != 0x00FF_0000 || green != 0x0000_FF00 || blue != 0x0000_00FF {
                    return None;
                }
                header_size + 12
            }
        }
        _ => return None,
    };
    let stride = (width.checked_mul(bpp)?.checked_add(3)? / 4) * 4;
    let needed = pixel_offset.checked_add(stride.checked_mul(height)?)?;
    if data.len() < needed {
        return None;
    }
    let mut rgba = vec![0u8; pixels * 4];
    let bottom_up = height_raw > 0;
    for y in 0..height {
        let src_y = if bottom_up { height - 1 - y } else { y };
        let row = &data[pixel_offset + src_y * stride
            ..pixel_offset + src_y * stride + width.checked_mul(bpp)?];
        let dst = &mut rgba[y * width * 4..(y + 1) * width * 4];
        for x in 0..width {
            let src = &row[x * bpp..x * bpp + bpp];
            let out = &mut dst[x * 4..x * 4 + 4];
            out[0] = src[2];
            out[1] = src[1];
            out[2] = src[0];
            out[3] = if bpp == 4 { src[3] } else { 255 };
        }
    }
    // 很多 BI_RGB 32 位 DIB 的 alpha 字节恒为 0，含义是"忽略 alpha"而不是全透明。
    if bpp == 4 && !rgba.iter().skip(3).step_by(4).any(|&alpha| alpha != 0) {
        for x in 0..pixels {
            rgba[x * 4 + 3] = 255;
        }
    }
    Some((width, height, rgba))
}

impl LocalBackend {
    /// 把本机当前的剪贴板内容登记为"可被远端粘贴"。
    fn announce(&mut self) {
        if self.file_clip.load(Ordering::Relaxed) {
            if let Some(files) = read_local_files() {
                if let Ok(mut l) = self.local_files.lock() {
                    *l = files.entries;
                }
                let _ = self
                    .tx
                    .send(ClipboardMessage::SendInitiateFileCopy(files.descriptors));
                return;
            }
            if let Ok(mut l) = self.local_files.lock() {
                l.clear();
            }
        }
        let formats = if read_local_text().is_some() {
            vec![ClipboardFormat::new(ClipboardFormatId(CF_UNICODETEXT))]
        } else if read_local_image().is_some() {
            vec![
                ClipboardFormat::new(ClipboardFormatId(CF_DIB)),
                ClipboardFormat::new(ClipboardFormatId(CF_DIBV5)),
            ]
        } else {
            // 空剪贴板保持旧行为：仍声明文本格式，远端粘贴时得到空数据。
            vec![ClipboardFormat::new(ClipboardFormatId(CF_UNICODETEXT))]
        };
        let _ = self.tx.send(ClipboardMessage::SendInitiateCopy(formats));
    }

    fn send_error(&self) {
        let _ = self.tx.send(ClipboardMessage::SendFormatData(
            OwnedFormatDataResponse::new_error(),
        ));
    }

    fn abort_download(&mut self) {
        if let Some(dl) = self.download.take() {
            let dir = dl.dir.clone();
            drop(dl);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// 开始接收远端复制过来的文件列表：建临时目录、登记描述符并申请第一个文件的大小。
    fn start_file_download(&mut self, files: &[FileDescriptor]) {
        self.abort_download();
        if files.is_empty() {
            return;
        }
        let seq = DOWNLOAD_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            Path::new(&self.dir).join(format!("NexereRdpFiles-{}-{}", std::process::id(), seq));
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let mut entries = Vec::new();
        let mut declared_total = 0u64;
        for fd in files {
            if entries.len() >= MAX_FILES {
                break;
            }
            if fd
                .attributes
                .map(|a| a.contains(ClipboardFileAttributes::DIRECTORY))
                .unwrap_or(false)
            {
                continue;
            }
            let Some(rel) = safe_relative_path(fd.relative_path.as_deref(), &fd.name) else {
                continue;
            };
            if let Some(size) = fd.file_size {
                if size > MAX_FILE_BYTES
                    || declared_total.saturating_add(size) > MAX_TOTAL_FILE_BYTES
                {
                    continue;
                }
                declared_total += size;
            }
            entries.push(DownloadEntry {
                target: dir.join(rel),
                size: fd.file_size,
                received: 0,
                file: None,
            });
        }
        if entries.is_empty() {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        self.download = Some(DownloadState {
            dir,
            entries,
            index: 0,
            next_stream: 1,
            pending: None,
            declared_total,
        });
        self.pump_download();
    }

    /// 推进当前下载：未知大小先请求 SIZE，已知大小按块请求 RANGE，全部完成则写系统剪贴板。
    fn pump_download(&mut self) {
        enum Step {
            Request(FileContentsRequest),
            Advanced,
            Gone,
        }
        loop {
            if self
                .download
                .as_ref()
                .map(|d| d.index >= d.entries.len())
                .unwrap_or(false)
            {
                let Some(dl) = self.download.take() else {
                    return;
                };
                let paths: Vec<PathBuf> = dl.entries.into_iter().map(|e| e.target).collect();
                let _ = self.write_tx.send(ClipWrite::Files(paths));
                return;
            }
            let step = {
                let Some(dl) = self.download.as_mut() else {
                    return;
                };
                let index = dl.index;
                let (size, received) = {
                    let entry = &dl.entries[index];
                    (entry.size, entry.received)
                };
                match size {
                    None => {
                        let stream = next_stream_id(&mut dl.next_stream);
                        dl.pending = Some(PendingRequest {
                            stream_id: stream,
                            index,
                            kind: PendingKind::Size,
                        });
                        Step::Request(FileContentsRequest {
                            stream_id: stream,
                            index: index as i32,
                            flags: FileContentsFlags::SIZE,
                            position: 0,
                            requested_size: 8,
                            data_id: None,
                        })
                    }
                    Some(size) if received >= size => {
                        let target = dl.entries[index].target.clone();
                        let parent_ok = match target.parent() {
                            Some(parent) => std::fs::create_dir_all(parent).is_ok(),
                            None => true,
                        };
                        let file_ok = parent_ok
                            && OpenOptions::new()
                                .create(true)
                                .write(true)
                                .truncate(false)
                                .open(&target)
                                .is_ok();
                        if !file_ok {
                            Step::Gone
                        } else {
                            dl.entries[index].file = None;
                            dl.entries[index].received = size;
                            dl.index += 1;
                            dl.pending = None;
                            Step::Advanced
                        }
                    }
                    Some(size) => {
                        let remaining = size.saturating_sub(received);
                        let len = remaining.min(u64::from(FILE_CHUNK)) as u32;
                        let stream = next_stream_id(&mut dl.next_stream);
                        dl.pending = Some(PendingRequest {
                            stream_id: stream,
                            index,
                            kind: PendingKind::Range {
                                position: received,
                                len,
                            },
                        });
                        Step::Request(FileContentsRequest {
                            stream_id: stream,
                            index: index as i32,
                            flags: FileContentsFlags::RANGE,
                            position: received,
                            requested_size: len,
                            data_id: None,
                        })
                    }
                }
            };
            match step {
                Step::Request(request) => {
                    let _ = self
                        .tx
                        .send(ClipboardMessage::SendFileContentsRequest(request));
                    return;
                }
                Step::Advanced => {}
                Step::Gone => {
                    self.abort_download();
                    return;
                }
            }
        }
    }
}

impl CliprdrBackend for LocalBackend {
    fn temporary_directory(&self) -> &str {
        &self.dir
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        // Windows 上额外声明文件流剪贴板能力；其他平台只有文本/图片。
        #[cfg(windows)]
        {
            ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
        }
        #[cfg(not(windows))]
        {
            ClipboardGeneralCapabilityFlags::empty()
        }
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
        capabilities: ClipboardGeneralCapabilityFlags,
    ) {
        self.file_clip.store(
            capabilities.contains(ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED),
            Ordering::Relaxed,
        );
    }

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        // 远端复制了东西：文字/图片优先，其次文件列表。
        if let Some(format) = pick_format(available_formats) {
            self.requested = Some(format.0);
            let _ = self.tx.send(ClipboardMessage::SendInitiatePaste(format));
        } else if let Some(format) = pick_file_format(available_formats) {
            self.requested = None;
            let _ = self.tx.send(ClipboardMessage::SendInitiatePaste(format));
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        // 远端按了 Ctrl+V，要我们提供数据。现读现给，保证拿到的是最新内容。
        let id = request.format.0;
        if id == CF_UNICODETEXT || id == CF_TEXT {
            let Some(text) = read_local_text() else {
                self.send_error();
                return;
            };
            let response = if id == CF_TEXT {
                OwnedFormatDataResponse::new_string(&text)
            } else {
                OwnedFormatDataResponse::new_unicode_string(&text)
            };
            let _ = self.tx.send(ClipboardMessage::SendFormatData(response));
        } else if id == CF_DIB || id == CF_DIBV5 {
            let Some((width, height, rgba)) = read_local_image() else {
                self.send_error();
                return;
            };
            let Some(dib) = encode_dib(width, height, &rgba, id == CF_DIBV5) else {
                self.send_error();
                return;
            };
            let _ = self.tx.send(ClipboardMessage::SendFormatData(
                OwnedFormatDataResponse::new_data(dib),
            ));
        } else {
            self.send_error();
        }
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() {
            return;
        }
        let requested = self.requested.take();
        if matches!(requested, Some(CF_DIB) | Some(CF_DIBV5)) {
            let Some((width, height, rgba)) = decode_dib(response.data()) else {
                return;
            };
            // 交给轮询线程执行真正的写入：X11 上剪贴板内容绑在实例上，必须由常驻实例持有。
            let _ = self.write_tx.send(ClipWrite::Image {
                width,
                height,
                rgba,
            });
            return;
        }

        let text = response
            .to_unicode_string()
            .or_else(|_| response.to_string())
            .unwrap_or_default();
        if text.is_empty() || text.len() > MAX_TEXT {
            return;
        }
        let _ = self.write_tx.send(ClipWrite::Text(text));
    }

    fn on_remote_file_list(&mut self, files: &[FileDescriptor], _clip_data_id: Option<u32>) {
        self.start_file_download(files);
    }

    fn on_file_contents_request(&mut self, request: FileContentsRequest) {
        let entries: Vec<PathBuf> = match self.local_files.lock() {
            Ok(l) => l.iter().map(|e| e.path.clone()).collect(),
            Err(_) => Vec::new(),
        };
        let index = match usize::try_from(request.index) {
            Ok(i) => i,
            Err(_) => {
                self.send_file_error(request.stream_id);
                return;
            }
        };
        let Some(path) = entries.get(index) else {
            self.send_file_error(request.stream_id);
            return;
        };
        if request.flags.contains(FileContentsFlags::SIZE) {
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let _ = self.tx.send(ClipboardMessage::SendFileContentsResponse(
                FileContentsResponse::new_size_response(request.stream_id, size),
            ));
            return;
        }
        if !request.flags.contains(FileContentsFlags::RANGE)
            || request.requested_size == 0
            || request.requested_size > 16 * 1024 * 1024
        {
            self.send_file_error(request.stream_id);
            return;
        }
        let Ok(mut file) = File::open(path) else {
            self.send_file_error(request.stream_id);
            return;
        };
        if file.seek(SeekFrom::Start(request.position)).is_err() {
            self.send_file_error(request.stream_id);
            return;
        }
        let mut buf = vec![0u8; request.requested_size as usize];
        let mut got = 0usize;
        while got < buf.len() {
            match file.read(&mut buf[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(_) => {
                    self.send_file_error(request.stream_id);
                    return;
                }
            }
        }
        buf.truncate(got);
        let _ = self.tx.send(ClipboardMessage::SendFileContentsResponse(
            FileContentsResponse::new_data_response(request.stream_id, buf),
        ));
    }

    fn on_file_contents_response(&mut self, response: FileContentsResponse<'_>) {
        let Some((same_stream, index, kind)) = self.download.as_ref().and_then(|d| {
            d.pending
                .as_ref()
                .map(|p| (p.stream_id == response.stream_id(), p.index, p.kind))
        }) else {
            return;
        };
        if !same_stream {
            return;
        }
        if response.is_error() {
            self.abort_download();
            return;
        }
        match kind {
            PendingKind::Size => {
                let Ok(size) = response.data_as_size() else {
                    self.abort_download();
                    return;
                };
                let mut ok = true;
                if let Some(dl) = self.download.as_mut() {
                    if size > MAX_FILE_BYTES
                        || dl.declared_total.saturating_add(size) > MAX_TOTAL_FILE_BYTES
                    {
                        ok = false;
                    } else if let Some(entry) = dl.entries.get_mut(index) {
                        dl.declared_total = dl.declared_total.saturating_add(size);
                        entry.size = Some(size);
                        dl.pending = None;
                    } else {
                        ok = false;
                    }
                } else {
                    return;
                }
                if !ok {
                    self.abort_download();
                    return;
                }
                self.pump_download();
            }
            PendingKind::Range { position, len } => {
                let data = response.data();
                let ok = if data.is_empty() || data.len() > len as usize {
                    false
                } else if let Some(dl) = self.download.as_mut() {
                    if let Some(entry) = dl.entries.get_mut(index) {
                        if entry
                            .size
                            .map(|s| position.saturating_add(data.len() as u64) > s)
                            .unwrap_or(false)
                        {
                            false
                        } else {
                            let open_ok = if entry.file.is_some() {
                                true
                            } else if let Some(parent) = entry.target.parent() {
                                if std::fs::create_dir_all(parent).is_err() {
                                    false
                                } else {
                                    match OpenOptions::new()
                                        .create(true)
                                        .write(true)
                                        .truncate(false)
                                        .open(&entry.target)
                                    {
                                        Ok(f) => {
                                            entry.file = Some(f);
                                            true
                                        }
                                        Err(_) => false,
                                    }
                                }
                            } else {
                                false
                            };
                            if !open_ok {
                                false
                            } else if let Some(f) = entry.file.as_mut() {
                                if f.seek(SeekFrom::Start(position)).is_err()
                                    || f.write_all(data).is_err()
                                {
                                    false
                                } else {
                                    entry.received = position + data.len() as u64;
                                    dl.pending = None;
                                    true
                                }
                            } else {
                                false
                            }
                        }
                    } else {
                        false
                    }
                } else {
                    return;
                };
                if !ok {
                    self.abort_download();
                    return;
                }
                self.pump_download();
            }
        }
    }

    fn on_lock(&mut self, _data_id: LockDataId) {}

    fn on_unlock(&mut self, _data_id: LockDataId) {}
}

impl LocalBackend {
    fn send_file_error(&self, stream_id: u32) {
        let _ = self.tx.send(ClipboardMessage::SendFileContentsResponse(
            FileContentsResponse::new_error(stream_id),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(id: u32) -> ClipboardFormat {
        ClipboardFormat::new(ClipboardFormatId(id))
    }

    #[test]
    fn 优先选_unicode() {
        let formats = vec![
            fmt(CF_TEXT),
            fmt(CF_UNICODETEXT),
            fmt(CF_DIB),
            fmt(CF_DIBV5),
        ];
        assert_eq!(pick_format(&formats).map(|f| f.0), Some(CF_UNICODETEXT));
    }

    #[test]
    fn 没有_unicode_时退到_ansi() {
        let formats = vec![fmt(CF_DIB), fmt(CF_TEXT)];
        assert_eq!(pick_format(&formats).map(|f| f.0), Some(CF_TEXT));
    }

    #[test]
    fn 只有图片时选_dibv5_优先() {
        let formats = vec![fmt(CF_DIB), fmt(CF_DIBV5)];
        assert_eq!(pick_format(&formats).map(|f| f.0), Some(CF_DIBV5));
        let formats = vec![fmt(CF_DIB), fmt(15)];
        assert_eq!(pick_format(&formats).map(|f| f.0), Some(CF_DIB));
    }

    #[test]
    fn 文件剪贴板等不可接格式时返回_none() {
        // 15 = CF_HDROP（文件剪贴板），18 为未识别的私有格式
        let formats = vec![fmt(15), fmt(18)];
        assert!(pick_format(&formats).is_none());
    }

    #[test]
    fn 空清单返回_none() {
        assert!(pick_format(&[]).is_none());
    }

    #[test]
    fn dib_编解码往返() {
        let rgba = vec![
            255, 0, 0, 255, // 红
            0, 255, 0, 255, // 绿
            0, 0, 255, 255, // 蓝
            10, 20, 30, 255,
        ];
        let dib = encode_dib(2, 2, &rgba, false).expect("encode");
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 2);
        // 高度为正，表示底行在前
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        let (w, h, decoded) = decode_dib(&dib).expect("decode");
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }

    #[test]
    fn dibv5_保留_alpha() {
        let rgba = vec![200, 100, 50, 128, 1, 2, 3, 0, 9, 8, 7, 255, 4, 5, 6, 64];
        let dib = encode_dib(2, 2, &rgba, true).expect("encode v5");
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 124);
        assert_eq!(u32::from_le_bytes(dib[16..20].try_into().unwrap()), 3);
        let (w, h, decoded) = decode_dib(&dib).expect("decode v5");
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }

    #[test]
    fn 解码_24_位_bgr_与顶行在前() {
        // 2×1，顶行在前（高度 -1），像素：蓝、白，行尾 2 字节填充
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&(-1i32).to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        // 蓝(0,0,255) 的 BGR 是 255,0,0；白是 255,255,255
        dib.extend_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);
        let (w, h, rgba) = decode_dib(&dib).expect("decode 24");
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgba, vec![0, 0, 255, 255, 255, 255, 255, 255]);
    }

    #[test]
    fn 解码_32_位全零_alpha_按不透明处理() {
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        dib.extend_from_slice(&[10, 20, 30, 0]);
        let (_, _, rgba) = decode_dib(&dib).expect("decode 32");
        assert_eq!(rgba, vec![30, 20, 10, 255]);
    }

    #[test]
    fn 非法或超限图片返回_none() {
        assert!(encode_dib(0, 1, &[], false).is_none());
        assert!(encode_dib(2, 2, &[0; 4], false).is_none());
        assert!(encode_dib(5000, 5000, &[], false).is_none());
        assert!(decode_dib(&[]).is_none());
        assert!(decode_dib(&[40, 0, 0, 0]).is_none());
        // 宽度 1、高度 1、但像素数据被截断
        let mut dib = encode_dib(1, 1, &[1, 2, 3, 255], false).unwrap();
        dib.truncate(43);
        assert!(decode_dib(&dib).is_none());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "会临时占用系统剪贴板，需手动运行"]
    fn windows_剪贴板图片往返() {
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 10, 20, 30, 128,
        ];
        assert!(set_windows_image(2, 2, &rgba));
        let (w, h, decoded) = read_local_image().expect("read image");
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }

    #[test]
    fn 指纹区分尺寸与内容() {
        let a = image_fingerprint(2, 1, &[0; 8]);
        let b = image_fingerprint(2, 1, &[1, 0, 0, 0, 0, 0, 0, 0]);
        let c = image_fingerprint(1, 2, &[0; 8]);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(a, image_fingerprint(2, 1, &[0; 8]));
    }

    #[test]
    fn 文件格式名识别与优先文本() {
        let named = ClipboardFormat::new(ClipboardFormatId(49161))
            .with_name(ironrdp_cliprdr::pdu::ClipboardFormatName::FILE_LIST);
        let formats = vec![fmt(CF_DIB), named.clone()];
        // 文本/图片选择逻辑不受命名格式影响
        assert_eq!(pick_format(&formats), Some(ClipboardFormatId(CF_DIB)));
        assert_eq!(pick_file_format(&formats), Some(ClipboardFormatId(49161)));
        let named2 = ClipboardFormat::new(ClipboardFormatId(49162)).with_name(
            ironrdp_cliprdr::pdu::ClipboardFormatName::new("CustomFormat"),
        );
        assert!(pick_file_format(&[named2]).is_none());
    }

    #[test]
    fn 安全相对路径拒绝穿越与设备名() {
        assert!(safe_relative_path(None, "a.txt").is_some());
        let p = safe_relative_path(Some("sub\\dir"), "a.txt").expect("relative");
        assert_eq!(p, PathBuf::from("sub").join("dir").join("a.txt"));
        assert!(safe_relative_path(Some("..\\evil"), "a.txt").is_none());
        assert!(safe_relative_path(Some("/abs"), "a.txt").is_none());
        assert!(safe_relative_path(None, "..").is_none());
        assert!(safe_relative_path(None, "CON.txt").is_none());
        assert!(safe_relative_path(None, "a/b.txt").is_none());
        assert!(safe_relative_path(None, "trail.").is_none());
        assert!(safe_relative_path(Some("sub\\.."), "a.txt").is_none());
    }

    #[test]
    fn 收集本地文件并生成描述符() {
        let base = std::env::temp_dir().join(format!(
            "nexere-clip-test-{}-{}",
            std::process::id(),
            DOWNLOAD_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let sub = base.join("folder");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(base.join("a.txt"), b"hello").unwrap();
        std::fs::write(sub.join("b.bin"), b"123456").unwrap();
        let roots = vec![base.join("a.txt"), base.join("folder")];
        let files = collect_local_files(&roots);
        assert_eq!(files.entries.len(), 2);
        assert_eq!(files.descriptors.len(), 2);
        let mut names: Vec<String> = files
            .descriptors
            .iter()
            .map(|d| match d.relative_path.as_deref() {
                Some(rel) => format!("{rel}/{}", d.name),
                None => d.name.clone(),
            })
            .collect();
        names.sort();
        assert_eq!(names, vec!["a.txt", "folder/b.bin"]);
        assert_ne!(files_fingerprint(&files), 0);
        std::fs::write(base.join("a.txt"), b"changed!").unwrap();
        let after = collect_local_files(&roots);
        assert_ne!(files_fingerprint(&files), files_fingerprint(&after));
        let empty = collect_local_files(&[base.join("missing.txt")]);
        assert!(empty.entries.is_empty());
        assert_eq!(files_fingerprint(&empty), 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn 通知值与格式选择边界() {
        assert_ne!(FILE_NOTICE, 0);
        assert_ne!(FILE_NOTICE, usize::MAX - 1);
        assert_eq!(pick_file_format(&[]), None);
        assert!(pick_format(&[fmt(CF_UNICODETEXT)]).is_some());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "会临时占用系统剪贴板，需手动运行"]
    fn windows_剪贴板文件列表往返() {
        let base = std::env::temp_dir().join(format!(
            "nexere-clip-file-test-{}-{}",
            std::process::id(),
            DOWNLOAD_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("paste-me.txt");
        std::fs::write(&file, b"hello clipboard").unwrap();
        let mut clip = LocalClipboard::new().expect("clipboard");
        assert!(clip.set_files(std::slice::from_ref(&file)));
        let got = read_local_files().expect("read files");
        assert!(got.entries.iter().any(|e| e.path.ends_with("paste-me.txt")));
        let _ = std::fs::remove_dir_all(&base);
    }
}
