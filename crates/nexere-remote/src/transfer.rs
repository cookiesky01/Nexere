//! 双向文件传输：分块发送、进度回调、回执确认与不完整文件清理。

use crate::crypto::SecureSender;
use crate::error::{Error, Result};
use crate::files::{
    allocate_incoming_path, collect_files, create_incoming_file, partial_path, SendEntry,
};
use crate::protocol::{
    decode_file_ack_message, decode_file_chunk_message, decode_file_offer_message,
    encode_file_ack_message, encode_file_chunk_message, encode_file_offer_message, is_file_message,
    FileAck, FileOffer, FILE_CHUNK_SIZE, MAX_FILE_SIZE, MSG_FILE_ACK, MSG_FILE_CHUNK,
    MSG_FILE_OFFER,
};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// 多线程共享的发送端（输入、画面、剪贴板、文件、回执共用，锁内保证加密序号顺序）。
pub type SharedSender = Arc<Mutex<SecureSender>>;
/// 文件传输进度回调。
pub type TransferCallback = Arc<dyn Fn(TransferUpdate) + Send + Sync>;

/// 文件传输方向（相对本机）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    Send,
    Receive,
}

impl TransferDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            TransferDirection::Send => "send",
            TransferDirection::Receive => "receive",
        }
    }
}

/// 文件传输进度/结果。
#[derive(Debug, Clone)]
pub struct TransferUpdate {
    pub id: u32,
    pub name: String,
    pub direction: TransferDirection,
    pub transferred: u64,
    pub total: u64,
    /// 接收完成后的本机路径。
    pub path: Option<String>,
    pub done: bool,
    pub error: Option<String>,
}

/// 在锁内发送一条消息，保持加密序号顺序。
pub fn send_shared(sender: &SharedSender, data: &[u8]) -> Result<()> {
    let mut guard = sender
        .lock()
        .map_err(|_| Error::Protocol("发送通道已损坏".into()))?;
    guard.send(data)
}

static NEXT_FILE_ID: AtomicU32 = AtomicU32::new(1);

fn next_file_id() -> u32 {
    loop {
        let id = NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}

/// 根据文件名、大小与修改时间生成稳定的续传标识；文件被改动后会得到新标识。
fn send_resume_key(entry: &SendEntry) -> String {
    let modified = fs::metadata(&entry.path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(entry.name.as_bytes());
    feed(&entry.size.to_le_bytes());
    feed(&modified.to_le_bytes());
    format!("{hash:016x}")
}

fn send_ack(sender: &SharedSender, ack: &FileAck) {
    if let Ok(message) = encode_file_ack_message(ack) {
        let _ = send_shared(sender, &message);
    }
}

struct IncomingFile {
    name: String,
    /// 发送端提供的原始相对名称（用于续传完成后选择最终落点）。
    offer_name: String,
    path: PathBuf,
    file: File,
    size: u64,
    transferred: u64,
    last_emit: Instant,
    /// 是否为可续传的半成品：会话中断时保留临时文件，成功后重命名。
    keep_partial: bool,
}

struct IncomingState {
    root: PathBuf,
    files: HashMap<u32, IncomingFile>,
}

impl IncomingState {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            files: HashMap::new(),
        }
    }

    fn remove_partial(&mut self, id: u32) {
        if let Some(file) = self.files.remove(&id) {
            drop(file.file);
            if !file.keep_partial {
                let _ = fs::remove_file(&file.path);
            }
        }
    }

    fn cleanup_all(&mut self) {
        let ids: Vec<u32> = self.files.keys().copied().collect();
        for id in ids {
            self.remove_partial(id);
        }
    }
}

impl Drop for IncomingState {
    fn drop(&mut self) {
        self.cleanup_all();
    }
}

/// 单次会话共享的文件传输状态。
pub struct TransferShared {
    sender: SharedSender,
    stop: Arc<AtomicBool>,
    callback: TransferCallback,
    acks: Mutex<HashMap<u32, mpsc::Sender<FileAck>>>,
    incoming: Mutex<IncomingState>,
}

impl TransferShared {
    pub fn new(
        sender: SharedSender,
        stop: Arc<AtomicBool>,
        callback: TransferCallback,
        receive_dir: Option<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            sender,
            stop,
            callback,
            acks: Mutex::new(HashMap::new()),
            incoming: Mutex::new(IncomingState::new(
                receive_dir.unwrap_or_else(crate::files::receive_dir),
            )),
        })
    }

    fn emit(&self, update: TransferUpdate) {
        (self.callback)(update);
    }

    /// 异步发送一批文件/文件夹（每个调用一个发送线程；批次内逐个文件发送）。
    pub fn send_files(self: &Arc<Self>, paths: Vec<String>) -> Result<()> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(Error::Stopped);
        }
        let entries = collect_files(&paths)?;
        let shared = self.clone();
        thread::Builder::new()
            .name("nexere-remote-sendfile".into())
            .spawn(move || shared.send_worker(entries))
            .map_err(|e| Error::Protocol(format!("启动文件发送线程失败：{e}")))?;
        Ok(())
    }

    fn send_worker(&self, entries: Vec<SendEntry>) {
        for entry in entries {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            self.send_one(&entry);
        }
    }

    fn send_one(&self, entry: &SendEntry) {
        let id = next_file_id();
        let (tx, rx) = mpsc::channel();
        let inserted = match self.acks.lock() {
            Ok(mut map) => {
                map.insert(id, tx);
                true
            }
            Err(_) => false,
        };
        if !inserted {
            self.emit_file_error(id, &entry.name, entry.size, "文件发送状态已损坏");
            return;
        }
        let result = self.send_one_inner(id, entry, &rx);
        if let Ok(mut map) = self.acks.lock() {
            map.remove(&id);
        }
        if let Err(error) = result {
            if !self.stop.load(Ordering::SeqCst) {
                self.emit_file_error(id, &entry.name, entry.size, &error);
            }
        }
    }

    fn emit_file_error(&self, id: u32, name: &str, total: u64, message: &str) {
        self.emit(TransferUpdate {
            id,
            name: name.to_string(),
            direction: TransferDirection::Send,
            transferred: 0,
            total,
            path: None,
            done: true,
            error: Some(message.to_string()),
        });
    }

    fn send_one_inner(
        &self,
        id: u32,
        entry: &SendEntry,
        rx: &mpsc::Receiver<FileAck>,
    ) -> std::result::Result<(), String> {
        let offer = FileOffer {
            id,
            name: entry.name.clone(),
            size: entry.size,
            resume_key: Some(send_resume_key(entry)),
        };
        let message = encode_file_offer_message(&offer).map_err(|e| e.to_string())?;
        send_shared(&self.sender, &message).map_err(|e| e.to_string())?;
        self.emit(TransferUpdate {
            id,
            name: entry.name.clone(),
            direction: TransferDirection::Send,
            transferred: 0,
            total: entry.size,
            path: None,
            done: false,
            error: None,
        });
        // 先等接收端 1 秒内的续传协商；旧版接收端不会回这条 ready 回执，直接从头发送。
        let mut offset = 0u64;
        let early_deadline = Instant::now() + Duration::from_millis(1000);
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err("连接已停止".into());
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(ack) => {
                    if ack.ready {
                        if !ack.ok {
                            return Err(ack.error.unwrap_or_else(|| "断点续传协商失败".into()));
                        }
                        offset = ack.offset.unwrap_or(0);
                        if offset > entry.size {
                            return Err("对方的续传位置超出文件大小".into());
                        }
                        break;
                    }
                    // 新版接收端在零字节或半成品刚好完整时会直接给最终回执（带 offset）；
                    // 旧版接收端收到 offer 后也会立刻回执但 offset 为空，不能当成完成。
                    if ack.ok {
                        if let Some(confirmed) = ack.offset {
                            if confirmed != entry.size {
                                return Err("对方的续传位置与文件大小不一致".into());
                            }
                            self.emit(TransferUpdate {
                                id,
                                name: ack.name.unwrap_or_else(|| entry.name.clone()),
                                direction: TransferDirection::Send,
                                transferred: entry.size,
                                total: entry.size,
                                path: ack.path,
                                done: true,
                                error: None,
                            });
                            return Ok(());
                        }
                        if entry.size == 0 {
                            self.emit(TransferUpdate {
                                id,
                                name: ack.name.unwrap_or_else(|| entry.name.clone()),
                                direction: TransferDirection::Send,
                                transferred: 0,
                                total: 0,
                                path: ack.path,
                                done: true,
                                error: None,
                            });
                            return Ok(());
                        }
                        // 旧版接收端在 offer 后立即确认：从头发送，等待最后一条完成回执。
                        break;
                    }
                    return Err(ack.error.unwrap_or_else(|| "对方未能保存文件".into()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if Instant::now() >= early_deadline {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("连接已断开".into());
                }
            }
        }
        let mut file = File::open(&entry.path).map_err(|e| format!("无法打开文件：{e}"))?;
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))
                .map_err(|e| format!("定位续传位置失败：{e}"))?;
            self.emit(TransferUpdate {
                id,
                name: entry.name.clone(),
                direction: TransferDirection::Send,
                transferred: offset,
                total: entry.size,
                path: None,
                done: false,
                error: None,
            });
        }
        let mut buf = vec![0u8; FILE_CHUNK_SIZE];
        let mut transferred = offset;
        let mut last_emit = Instant::now();
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err("连接已停止".into());
            }
            let n = file
                .read(&mut buf)
                .map_err(|e| format!("读取文件失败：{e}"))?;
            if n == 0 {
                break;
            }
            if transferred + n as u64 > entry.size {
                return Err("文件在发送过程中变大了".into());
            }
            let chunk = encode_file_chunk_message(id, &buf[..n]).map_err(|e| e.to_string())?;
            send_shared(&self.sender, &chunk).map_err(|e| e.to_string())?;
            transferred += n as u64;
            if transferred == entry.size || last_emit.elapsed() >= Duration::from_millis(120) {
                self.emit(TransferUpdate {
                    id,
                    name: entry.name.clone(),
                    direction: TransferDirection::Send,
                    transferred,
                    total: entry.size,
                    path: None,
                    done: false,
                    error: None,
                });
                last_emit = Instant::now();
            }
        }
        if transferred != entry.size {
            return Err("文件在发送过程中变小了".into());
        }
        // 等待接收端最终回执（最多 28 秒；期间响应停止信号）。
        let deadline = Instant::now() + Duration::from_secs(28);
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err("连接已停止".into());
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(ack) => {
                    if ack.ready {
                        continue;
                    }
                    if ack.ok {
                        self.emit(TransferUpdate {
                            id,
                            name: ack.name.unwrap_or_else(|| entry.name.clone()),
                            direction: TransferDirection::Send,
                            transferred,
                            total: entry.size,
                            path: ack.path,
                            done: true,
                            error: None,
                        });
                        return Ok(());
                    }
                    return Err(ack.error.unwrap_or_else(|| "对方未能保存文件".into()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if Instant::now() >= deadline {
                        return Err("等待对方确认超时".into());
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("连接已断开".into());
                }
            }
        }
    }

    /// 处理一条文件消息；非文件消息返回 `Ok(false)`。协议错误会终止会话并返回 `Err`。
    pub fn handle_message(&self, data: &[u8]) -> Result<bool> {
        if !is_file_message(data) {
            return Ok(false);
        }
        match data[0] {
            MSG_FILE_ACK => {
                let ack = decode_file_ack_message(data)?;
                if let Ok(map) = self.acks.lock() {
                    if let Some(tx) = map.get(&ack.id) {
                        let _ = tx.send(ack);
                    }
                }
                Ok(true)
            }
            MSG_FILE_OFFER => {
                let offer = decode_file_offer_message(data)?;
                let mut incoming = self
                    .incoming
                    .lock()
                    .map_err(|_| Error::Protocol("文件接收状态已损坏".into()))?;
                self.handle_offer(&mut incoming, offer);
                Ok(true)
            }
            MSG_FILE_CHUNK => {
                let (id, chunk) = {
                    let (id, slice) = decode_file_chunk_message(data)?;
                    (id, slice.to_vec())
                };
                let mut incoming = self
                    .incoming
                    .lock()
                    .map_err(|_| Error::Protocol("文件接收状态已损坏".into()))?;
                self.handle_chunk(&mut incoming, id, &chunk);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn handle_offer(&self, incoming: &mut IncomingState, offer: FileOffer) {
        if offer.size > MAX_FILE_SIZE {
            send_ack(
                &self.sender,
                &FileAck {
                    id: offer.id,
                    ok: false,
                    error: Some("文件超过 4 GiB 上限".into()),
                    name: None,
                    path: None,
                    offset: None,
                    ready: false,
                },
            );
            return;
        }
        if incoming.files.contains_key(&offer.id) {
            send_ack(
                &self.sender,
                &FileAck {
                    id: offer.id,
                    ok: false,
                    error: Some("文件编号冲突".into()),
                    name: None,
                    path: None,
                    offset: None,
                    ready: false,
                },
            );
            return;
        }
        if offer.size > 0 {
            if let Some(key) = offer.resume_key.as_deref() {
                if let Ok(partial) = partial_path(&incoming.root, key) {
                    self.handle_resumable_offer(incoming, offer, partial);
                    return;
                }
            }
        }
        match create_incoming_file(&incoming.root, &offer.name) {
            Ok((path, rel_name, file)) => {
                let path_text = path.to_string_lossy().into_owned();
                if offer.size == 0 {
                    drop(file);
                    send_ack(
                        &self.sender,
                        &FileAck {
                            id: offer.id,
                            ok: true,
                            error: None,
                            name: Some(rel_name.clone()),
                            path: Some(path_text.clone()),
                            offset: Some(0),
                            ready: false,
                        },
                    );
                    self.emit(TransferUpdate {
                        id: offer.id,
                        name: rel_name,
                        direction: TransferDirection::Receive,
                        transferred: 0,
                        total: 0,
                        path: Some(path_text),
                        done: true,
                        error: None,
                    });
                    return;
                }
                self.emit(TransferUpdate {
                    id: offer.id,
                    name: rel_name.clone(),
                    direction: TransferDirection::Receive,
                    transferred: 0,
                    total: offer.size,
                    path: None,
                    done: false,
                    error: None,
                });
                incoming.files.insert(
                    offer.id,
                    IncomingFile {
                        name: rel_name,
                        offer_name: offer.name,
                        path,
                        file,
                        size: offer.size,
                        transferred: 0,
                        last_emit: Instant::now(),
                        keep_partial: false,
                    },
                );
            }
            Err(error) => {
                send_ack(
                    &self.sender,
                    &FileAck {
                        id: offer.id,
                        ok: false,
                        error: Some(format!("无法创建接收文件：{error}")),
                        name: None,
                        path: None,
                        offset: None,
                        ready: false,
                    },
                );
            }
        }
    }

    /// 处理带续传标识的文件请求：保留 `<接收目录>/.nexere-<key>.part`，已有半成品则从断点继续。
    fn handle_resumable_offer(
        &self,
        incoming: &mut IncomingState,
        offer: FileOffer,
        partial: PathBuf,
    ) {
        let name = match crate::files::sanitize_relative(&offer.name) {
            Some(name) => name,
            None => {
                send_ack(
                    &self.sender,
                    &FileAck {
                        id: offer.id,
                        ok: false,
                        error: Some("接收文件名无效或包含非法路径".into()),
                        name: None,
                        path: None,
                        offset: None,
                        ready: false,
                    },
                );
                return;
            }
        };
        let mut file = match OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&partial)
        {
            Ok(file) => file,
            Err(error) => {
                send_ack(
                    &self.sender,
                    &FileAck {
                        id: offer.id,
                        ok: false,
                        error: Some(format!("无法创建续传文件：{error}")),
                        name: None,
                        path: None,
                        offset: None,
                        ready: false,
                    },
                );
                return;
            }
        };
        let existing_len = match file.metadata() {
            Ok(meta) => meta.len(),
            Err(error) => {
                send_ack(
                    &self.sender,
                    &FileAck {
                        id: offer.id,
                        ok: false,
                        error: Some(format!("无法读取续传文件：{error}")),
                        name: None,
                        path: None,
                        offset: None,
                        ready: false,
                    },
                );
                return;
            }
        };
        let offset = if existing_len <= offer.size {
            existing_len
        } else {
            let _ = file.set_len(0);
            let _ = file.seek(SeekFrom::Start(0));
            0
        };
        if offset == offer.size {
            drop(file);
            match allocate_incoming_path(&incoming.root, &offer.name) {
                Ok((target, rel)) => {
                    if let Some(parent) = target.parent() {
                        if let Err(error) = fs::create_dir_all(parent) {
                            send_ack(
                                &self.sender,
                                &FileAck {
                                    id: offer.id,
                                    ok: false,
                                    error: Some(format!("无法创建接收目录：{error}")),
                                    name: None,
                                    path: None,
                                    offset: None,
                                    ready: false,
                                },
                            );
                            return;
                        }
                    }
                    if let Err(error) = fs::rename(&partial, &target) {
                        send_ack(
                            &self.sender,
                            &FileAck {
                                id: offer.id,
                                ok: false,
                                error: Some(format!("无法完成续传文件：{error}")),
                                name: None,
                                path: None,
                                offset: None,
                                ready: false,
                            },
                        );
                        return;
                    }
                    let path_text = target.to_string_lossy().into_owned();
                    send_ack(
                        &self.sender,
                        &FileAck {
                            id: offer.id,
                            ok: true,
                            error: None,
                            name: Some(rel.clone()),
                            path: Some(path_text.clone()),
                            offset: Some(offer.size),
                            ready: false,
                        },
                    );
                    self.emit(TransferUpdate {
                        id: offer.id,
                        name: rel,
                        direction: TransferDirection::Receive,
                        transferred: offer.size,
                        total: offer.size,
                        path: Some(path_text),
                        done: true,
                        error: None,
                    });
                }
                Err(error) => {
                    send_ack(
                        &self.sender,
                        &FileAck {
                            id: offer.id,
                            ok: false,
                            error: Some(format!("无法选择接收路径：{error}")),
                            name: None,
                            path: None,
                            offset: None,
                            ready: false,
                        },
                    );
                }
            }
            return;
        }
        if let Err(error) = file.seek(SeekFrom::Start(offset)) {
            send_ack(
                &self.sender,
                &FileAck {
                    id: offer.id,
                    ok: false,
                    error: Some(format!("无法定位续传位置：{error}")),
                    name: None,
                    path: None,
                    offset: None,
                    ready: false,
                },
            );
            return;
        }
        send_ack(
            &self.sender,
            &FileAck {
                id: offer.id,
                ok: true,
                error: None,
                name: Some(name.clone()),
                path: None,
                offset: Some(offset),
                ready: true,
            },
        );
        self.emit(TransferUpdate {
            id: offer.id,
            name: name.clone(),
            direction: TransferDirection::Receive,
            transferred: offset,
            total: offer.size,
            path: None,
            done: false,
            error: None,
        });
        incoming.files.insert(
            offer.id,
            IncomingFile {
                name,
                offer_name: offer.name,
                path: partial,
                file,
                size: offer.size,
                transferred: offset,
                last_emit: Instant::now(),
                keep_partial: true,
            },
        );
    }

    fn handle_chunk(&self, incoming: &mut IncomingState, id: u32, chunk: &[u8]) {
        let Some(entry) = incoming.files.get_mut(&id) else {
            // 未知/已取消的文件块直接忽略，避免被对端用任意 id 打乱状态。
            return;
        };
        if entry.transferred.saturating_add(chunk.len() as u64) > entry.size {
            let name = entry.name.clone();
            let path = entry.path.clone();
            let total = entry.size;
            incoming.files.remove(&id);
            let _ = fs::remove_file(&path);
            send_ack(
                &self.sender,
                &FileAck {
                    id,
                    ok: false,
                    error: Some("收到的文件数据超出声明大小".into()),
                    name: None,
                    path: None,
                    offset: None,
                    ready: false,
                },
            );
            self.emit(TransferUpdate {
                id,
                name,
                direction: TransferDirection::Receive,
                transferred: total,
                total,
                path: None,
                done: true,
                error: Some("收到的文件数据超出声明大小".into()),
            });
            return;
        }
        if let Err(error) = entry.file.write_all(chunk) {
            let name = entry.name.clone();
            let path = entry.path.clone();
            let total = entry.size;
            let transferred = entry.transferred;
            incoming.files.remove(&id);
            let _ = fs::remove_file(&path);
            send_ack(
                &self.sender,
                &FileAck {
                    id,
                    ok: false,
                    error: Some(format!("写入接收文件失败：{error}")),
                    name: None,
                    path: None,
                    offset: None,
                    ready: false,
                },
            );
            self.emit(TransferUpdate {
                id,
                name,
                direction: TransferDirection::Receive,
                transferred,
                total,
                path: None,
                done: true,
                error: Some(format!("写入接收文件失败：{error}")),
            });
            return;
        }
        entry.transferred += chunk.len() as u64;
        let completed = entry.transferred == entry.size;
        let should_emit = completed || entry.last_emit.elapsed() >= Duration::from_millis(120);
        if !should_emit {
            return;
        }
        let name = entry.name.clone();
        let size = entry.size;
        let transferred = entry.transferred;
        entry.last_emit = Instant::now();
        if !completed {
            self.emit(TransferUpdate {
                id,
                name,
                direction: TransferDirection::Receive,
                transferred,
                total: size,
                path: None,
                done: false,
                error: None,
            });
            return;
        }
        let Some(mut entry) = incoming.files.remove(&id) else {
            return;
        };
        if let Err(error) = entry.file.flush() {
            let _ = fs::remove_file(&entry.path);
            send_ack(
                &self.sender,
                &FileAck {
                    id,
                    ok: false,
                    error: Some(format!("保存接收文件失败：{error}")),
                    name: None,
                    path: None,
                    offset: None,
                    ready: false,
                },
            );
            self.emit(TransferUpdate {
                id,
                name: entry.name,
                direction: TransferDirection::Receive,
                transferred,
                total: size,
                path: None,
                done: true,
                error: Some(format!("保存接收文件失败：{error}")),
            });
            return;
        }
        drop(entry.file);
        let (final_name, final_path) = if entry.keep_partial {
            match allocate_incoming_path(&incoming.root, &entry.offer_name) {
                Ok((target, rel)) => {
                    if let Some(parent) = target.parent() {
                        if let Err(error) = fs::create_dir_all(parent) {
                            send_ack(
                                &self.sender,
                                &FileAck {
                                    id,
                                    ok: false,
                                    error: Some(format!("无法创建接收目录：{error}")),
                                    name: None,
                                    path: None,
                                    offset: None,
                                    ready: false,
                                },
                            );
                            self.emit(TransferUpdate {
                                id,
                                name: entry.name,
                                direction: TransferDirection::Receive,
                                transferred,
                                total: size,
                                path: None,
                                done: true,
                                error: Some(format!("无法创建接收目录：{error}")),
                            });
                            return;
                        }
                    }
                    if let Err(error) = fs::rename(&entry.path, &target) {
                        send_ack(
                            &self.sender,
                            &FileAck {
                                id,
                                ok: false,
                                error: Some(format!("无法完成续传文件：{error}")),
                                name: None,
                                path: None,
                                offset: None,
                                ready: false,
                            },
                        );
                        self.emit(TransferUpdate {
                            id,
                            name: entry.name,
                            direction: TransferDirection::Receive,
                            transferred,
                            total: size,
                            path: None,
                            done: true,
                            error: Some(format!("无法完成续传文件：{error}")),
                        });
                        return;
                    }
                    (rel, target.to_string_lossy().into_owned())
                }
                Err(error) => {
                    send_ack(
                        &self.sender,
                        &FileAck {
                            id,
                            ok: false,
                            error: Some(format!("无法选择接收路径：{error}")),
                            name: None,
                            path: None,
                            offset: None,
                            ready: false,
                        },
                    );
                    self.emit(TransferUpdate {
                        id,
                        name: entry.name,
                        direction: TransferDirection::Receive,
                        transferred,
                        total: size,
                        path: None,
                        done: true,
                        error: Some(format!("无法选择接收路径：{error}")),
                    });
                    return;
                }
            }
        } else {
            (
                entry.name.clone(),
                entry.path.to_string_lossy().into_owned(),
            )
        };
        send_ack(
            &self.sender,
            &FileAck {
                id,
                ok: true,
                error: None,
                name: Some(final_name.clone()),
                path: Some(final_path.clone()),
                offset: None,
                ready: false,
            },
        );
        self.emit(TransferUpdate {
            id,
            name: final_name,
            direction: TransferDirection::Receive,
            transferred,
            total: size,
            path: Some(final_path),
            done: true,
            error: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::FileOffer;

    #[test]
    fn direction_strings_are_stable() {
        assert_eq!(TransferDirection::Send.as_str(), "send");
        assert_eq!(TransferDirection::Receive.as_str(), "receive");
    }

    #[test]
    fn unknown_file_chunk_is_ignored() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let key = [3u8; 32];
            let conn = crate::crypto::SecureConn::from_stream(stream, key, true).unwrap();
            let (sender, _receiver) = conn.split().unwrap();
            sender
        });
        let stream = std::net::TcpStream::connect(addr).unwrap();
        let conn = crate::crypto::SecureConn::from_stream(stream, [3u8; 32], false).unwrap();
        let (sender, _receiver) = conn.split().unwrap();
        let _ = server.join().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let root = std::env::temp_dir().join(format!("nexere-xfer-{}", std::process::id()));
        let shared = TransferShared::new(
            Arc::new(Mutex::new(sender)),
            stop,
            Arc::new(|_| {}),
            Some(root.clone()),
        );
        let msg = encode_file_chunk_message(99, b"abc").unwrap();
        assert!(shared.handle_message(&msg).unwrap());
        assert!(!shared
            .handle_message(b"{\"type\":\"wheel\",\"delta\":1}")
            .unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn offer_zero_byte_creates_file_and_acks() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut conn = crate::crypto::server_handshake(&mut stream).unwrap();
            let msg = conn.recv().unwrap();
            decode_file_ack_message(&msg).unwrap()
        });
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        let conn = crate::crypto::client_handshake(&mut stream).unwrap();
        let (sender, _receiver) = conn.split().unwrap();
        let root = std::env::temp_dir().join(format!(
            "nexere-zero-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let shared = TransferShared::new(
            Arc::new(Mutex::new(sender)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(|_| {}),
            Some(root.clone()),
        );
        let offer = FileOffer {
            id: 4,
            name: "empty.txt".into(),
            size: 0,
            resume_key: None,
        };
        let msg = encode_file_offer_message(&offer).unwrap();
        shared.handle_message(&msg).unwrap();
        let ack = server.join().unwrap();
        assert!(ack.ok);
        assert_eq!(ack.name.as_deref(), Some("empty.txt"));
        assert!(root.join("empty.txt").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn malicious_offer_name_is_rejected_and_acked_error() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut conn = crate::crypto::server_handshake(&mut stream).unwrap();
            let msg = conn.recv().unwrap();
            decode_file_ack_message(&msg).unwrap()
        });
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        let conn = crate::crypto::client_handshake(&mut stream).unwrap();
        let (sender, _receiver) = conn.split().unwrap();
        let root = std::env::temp_dir().join(format!(
            "nexere-bad-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let shared = TransferShared::new(
            Arc::new(Mutex::new(sender)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(|_| {}),
            Some(root.clone()),
        );
        let offer = FileOffer {
            id: 5,
            name: "../../evil.txt".into(),
            size: 1,
            resume_key: None,
        };
        shared
            .handle_message(&encode_file_offer_message(&offer).unwrap())
            .unwrap();
        let ack = server.join().unwrap();
        assert!(!ack.ok);
        assert!(!root.join("evil.txt").exists());
        let _ = fs::remove_dir_all(root);
    }
    fn unique_root(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "nexere-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn resumable_offer_continues_partial_and_finishes() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut conn = crate::crypto::server_handshake(&mut stream).unwrap();
            let first = decode_file_ack_message(&conn.recv().unwrap()).unwrap();
            let second = decode_file_ack_message(&conn.recv().unwrap()).unwrap();
            (first, second)
        });
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        let conn = crate::crypto::client_handshake(&mut stream).unwrap();
        let (sender, _receiver) = conn.split().unwrap();
        let root = unique_root("resume");
        fs::create_dir_all(&root).unwrap();
        let partial = crate::files::partial_path(&root, "abcd1234").unwrap();
        fs::write(&partial, b"abc").unwrap();
        let shared = TransferShared::new(
            Arc::new(Mutex::new(sender)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(|_| {}),
            Some(root.clone()),
        );
        let offer = FileOffer {
            id: 11,
            name: "resume.bin".into(),
            size: 6,
            resume_key: Some("abcd1234".into()),
        };
        shared
            .handle_message(&encode_file_offer_message(&offer).unwrap())
            .unwrap();
        {
            let mut incoming = shared.incoming.lock().unwrap();
            shared.handle_chunk(&mut incoming, 11, b"def");
        }
        let (first, second) = server.join().unwrap();
        assert!(first.ok && first.ready);
        assert_eq!(first.offset, Some(3));
        assert!(second.ok && !second.ready);
        assert_eq!(second.offset, None);
        assert_eq!(second.name.as_deref(), Some("resume.bin"));
        assert!(second.path.as_deref().unwrap().ends_with("resume.bin"));
        assert_eq!(fs::read(root.join("resume.bin")).unwrap(), b"abcdef");
        assert!(!partial.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn resumable_offer_finishes_an_already_complete_partial() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut conn = crate::crypto::server_handshake(&mut stream).unwrap();
            decode_file_ack_message(&conn.recv().unwrap()).unwrap()
        });
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        let conn = crate::crypto::client_handshake(&mut stream).unwrap();
        let (sender, _receiver) = conn.split().unwrap();
        let root = unique_root("resume-done");
        fs::create_dir_all(&root).unwrap();
        let partial = crate::files::partial_path(&root, "abcd1234").unwrap();
        fs::write(&partial, b"abcdef").unwrap();
        let shared = TransferShared::new(
            Arc::new(Mutex::new(sender)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(|_| {}),
            Some(root.clone()),
        );
        let offer = FileOffer {
            id: 12,
            name: "done.bin".into(),
            size: 6,
            resume_key: Some("abcd1234".into()),
        };
        shared
            .handle_message(&encode_file_offer_message(&offer).unwrap())
            .unwrap();
        let ack = server.join().unwrap();
        assert!(ack.ok && !ack.ready);
        assert_eq!(ack.offset, Some(6));
        assert_eq!(fs::read(root.join("done.bin")).unwrap(), b"abcdef");
        assert!(!partial.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn resumable_offer_starts_from_zero_without_partial() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut conn = crate::crypto::server_handshake(&mut stream).unwrap();
            decode_file_ack_message(&conn.recv().unwrap()).unwrap()
        });
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        let conn = crate::crypto::client_handshake(&mut stream).unwrap();
        let (sender, _receiver) = conn.split().unwrap();
        let root = unique_root("resume-new");
        let shared = TransferShared::new(
            Arc::new(Mutex::new(sender)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(|_| {}),
            Some(root.clone()),
        );
        let offer = FileOffer {
            id: 13,
            name: "fresh.bin".into(),
            size: 6,
            resume_key: Some("abcd1234".into()),
        };
        shared
            .handle_message(&encode_file_offer_message(&offer).unwrap())
            .unwrap();
        let ack = server.join().unwrap();
        assert!(ack.ok && ack.ready);
        assert_eq!(ack.offset, Some(0));
        let partial = crate::files::partial_path(&root, "abcd1234").unwrap();
        assert!(partial.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn sender_respects_legacy_receiver_ack_and_still_sends_chunks() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let expected = payload.clone();
        let total = payload.len() as u64;
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut conn = crate::crypto::server_handshake(&mut stream).unwrap();
            let offer = decode_file_offer_message(&conn.recv().unwrap()).unwrap();
            let legacy_ack = FileAck {
                id: offer.id,
                ok: true,
                error: None,
                name: Some(offer.name.clone()),
                path: Some("legacy".into()),
                offset: None,
                ready: false,
            };
            conn.send(&encode_file_ack_message(&legacy_ack).unwrap())
                .unwrap();
            let mut received = Vec::new();
            while (received.len() as u64) < offer.size {
                let msg = conn.recv().unwrap();
                let (id, chunk) = decode_file_chunk_message(&msg).unwrap();
                assert_eq!(id, offer.id);
                received.extend_from_slice(chunk);
            }
            assert_eq!(received, expected);
            let final_ack = FileAck {
                id: offer.id,
                ok: true,
                error: None,
                name: Some(offer.name),
                path: Some("legacy-final".into()),
                offset: None,
                ready: false,
            };
            conn.send(&encode_file_ack_message(&final_ack).unwrap())
                .unwrap();
        });
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        let conn = crate::crypto::client_handshake(&mut stream).unwrap();
        let (sender, mut receiver) = conn.split().unwrap();
        let root = unique_root("legacy-send");
        let (done_tx, done_rx) = mpsc::channel::<TransferUpdate>();
        let shared = TransferShared::new(
            Arc::new(Mutex::new(sender)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(move |update| {
                if update.done {
                    let _ = done_tx.send(update);
                }
            }),
            Some(root.clone()),
        );
        let handler = shared.clone();
        thread::spawn(move || {
            while let Ok(message) = receiver.recv() {
                let _ = handler.handle_message(&message);
            }
        });
        let src = unique_root("legacy-src").with_extension("bin");
        fs::write(&src, &payload).unwrap();
        shared
            .send_files(vec![src.to_string_lossy().into_owned()])
            .unwrap();
        let done = done_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("发送未完成");
        assert!(done.error.is_none(), "{:?}", done.error);
        assert_eq!(done.transferred, total);
        server.join().unwrap();
        let _ = fs::remove_file(src);
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn sender_seeks_to_negotiated_resume_offset() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload: Vec<u8> = (0..6000u32).map(|i| (i % 251) as u8).collect();
        let expected = payload[1000..].to_vec();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut conn = crate::crypto::server_handshake(&mut stream).unwrap();
            let offer = decode_file_offer_message(&conn.recv().unwrap()).unwrap();
            let ready_ack = FileAck {
                id: offer.id,
                ok: true,
                error: None,
                name: Some(offer.name.clone()),
                path: None,
                offset: Some(1000),
                ready: true,
            };
            conn.send(&encode_file_ack_message(&ready_ack).unwrap())
                .unwrap();
            let mut received = Vec::new();
            while (received.len() as u64 + 1000) < offer.size {
                let msg = conn.recv().unwrap();
                let (id, chunk) = decode_file_chunk_message(&msg).unwrap();
                assert_eq!(id, offer.id);
                received.extend_from_slice(chunk);
            }
            let final_ack = FileAck {
                id: offer.id,
                ok: true,
                error: None,
                name: Some(offer.name),
                path: Some("resumed-final".into()),
                offset: None,
                ready: false,
            };
            conn.send(&encode_file_ack_message(&final_ack).unwrap())
                .unwrap();
            received
        });
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        let conn = crate::crypto::client_handshake(&mut stream).unwrap();
        let (sender, mut receiver) = conn.split().unwrap();
        let root = unique_root("resume-send");
        let (done_tx, done_rx) = mpsc::channel::<TransferUpdate>();
        let shared = TransferShared::new(
            Arc::new(Mutex::new(sender)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(move |update| {
                if update.done {
                    let _ = done_tx.send(update);
                }
            }),
            Some(root.clone()),
        );
        let handler = shared.clone();
        thread::spawn(move || {
            while let Ok(message) = receiver.recv() {
                let _ = handler.handle_message(&message);
            }
        });
        let src = unique_root("resume-src").with_extension("bin");
        fs::write(&src, &payload).unwrap();
        shared
            .send_files(vec![src.to_string_lossy().into_owned()])
            .unwrap();
        let done = done_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("续传发送未完成");
        assert!(done.error.is_none(), "{:?}", done.error);
        assert_eq!(done.transferred, payload.len() as u64);
        let received = server.join().unwrap();
        assert_eq!(received, expected);
        let _ = fs::remove_file(src);
        let _ = fs::remove_dir_all(root);
    }
}
