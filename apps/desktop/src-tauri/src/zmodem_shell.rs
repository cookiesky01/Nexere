//! ZMODEM 与终端数据流的桥接。
//!
//! SSH 通道里传的是字节流，`sz` 一启动就会混进二进制帧；如果把这段原样丢给
//! xterm，屏幕上会出现一段乱码，文件也拿不到。这里的职责就是：
//! 认出 `**\x18B`（hex 头）或 `*\x18A`（二进制头）起始标记 → 切进协议模式 →
//! 把帧喂给 `nexere_core::zmodem` → 数据落盘 → 用事件告诉前端"正在接收 / 收完了"。

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use nexere_core::zmodem::{Action, Receiver};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// 单个会话的接收现场。
struct Session {
    rx: Receiver,
    file: Option<File>,
    path: PathBuf,
    got: u64,
}

#[derive(Default)]
pub struct ZmodemState {
    sessions: Mutex<HashMap<String, Session>>,
}

impl ZmodemState {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ZEvent {
    kind: String,
    name: String,
    path: String,
    bytes: u64,
    message: String,
}

/// 下载落点：优先 `~/Downloads`，没有就退回 `~/.nexere/downloads`。
fn download_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let dl = PathBuf::from(&home).join("Downloads");
    let dir = if dl.is_dir() {
        dl
    } else {
        PathBuf::from(&home).join(".nexere").join("downloads")
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// 同名文件加 `(1)` 后缀，绝不覆盖用户已有文件。
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | '\0') { '_' } else { c })
        .collect();
    let base = if safe.trim().is_empty() { "download.bin".to_string() } else { safe };
    let p = dir.join(&base);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (base.clone(), String::new()),
    };
    for i in 1..1000 {
        let cand = dir.join(format!("{stem}({i}){ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{stem}-{}{ext}", std::process::id()))
}

fn emit(app: &AppHandle, sid: &str, ev: ZEvent) {
    let _ = app.emit(&format!("zmodem://event/{sid}"), ev);
}

/// 处理一段来自远端的字节。
///
/// 返回 `(可以照常显示给终端的文本, 需要回写给远端通道的应答帧)`。
/// 一旦进入协议模式，终端文本就是空串——那些字节属于文件，不属于屏幕。
pub fn handle(app: &AppHandle, sid: &str, data: &[u8]) -> (String, Vec<Vec<u8>>) {
    let state = match app.try_state::<ZmodemState>() {
        Some(s) => s,
        None => return (String::from_utf8_lossy(data).to_string(), Vec::new()),
    };

    let mut sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());

    // 未进入协议模式时先找起始标记；标记之前的字节照常交给终端。
    // 十六进制头是 `**\x18B`，二进制头是 `*\x18A`；取两者中更早出现的位置。
    let (head, payload): (String, &[u8]) = if sessions.contains_key(sid) {
        (String::new(), data)
    } else {
        if !Receiver::looks_like_start(data) {
            return (String::from_utf8_lossy(data).to_string(), Vec::new());
        }
        let hex = data.windows(4).position(|w| w == [b'*', b'*', 0x18, b'B']);
        let bin = data.windows(3).position(|w| w == [b'*', 0x18, b'A']);
        let idx = match (hex, bin) {
            (Some(h), Some(b)) => h.min(b),
            (Some(h), None) => h,
            (None, Some(b)) => b,
            (None, None) => 0,
        };
        let head = String::from_utf8_lossy(&data[..idx]).to_string();
        sessions.insert(
            sid.to_string(),
            Session {
                rx: Receiver::new(),
                file: None,
                path: PathBuf::new(),
                got: 0,
            },
        );
        emit(
            app,
            sid,
            ZEvent {
                kind: "begin".into(),
                name: String::new(),
                path: String::new(),
                bytes: 0,
                message: String::new(),
            },
        );
        (head, &data[idx..])
    };

    // 会话内与"刚进入会话的首块"走同一套处理：首块里也可能直接出现
    // FileEnd / Done / Abort（小文件一次读完或对端立刻取消），不能丢事件。
    let mut replies = Vec::new();
    let mut done = false;
    if let Some(sess) = sessions.get_mut(sid) {
        for act in sess.rx.feed(payload) {
            match act {
                Action::Write(b) => replies.push(b),
                Action::FileStart { name, size, .. } => {
                    let path = unique_path(&download_dir(), &name);
                    match File::create(&path) {
                        Ok(f) => {
                            sess.file = Some(f);
                            sess.got = 0;
                            emit(
                                app,
                                sid,
                                ZEvent {
                                    kind: "start".into(),
                                    name: name.clone(),
                                    path: path.display().to_string(),
                                    bytes: size,
                                    message: String::new(),
                                },
                            );
                        }
                        Err(e) => {
                            emit(
                                app,
                                sid,
                                ZEvent {
                                    kind: "error".into(),
                                    name,
                                    path: String::new(),
                                    bytes: 0,
                                    message: format!("无法写入本地文件：{e}"),
                                },
                            );
                        }
                    }
                    sess.path = path;
                }
                Action::Chunk(c) => {
                    if let Some(f) = sess.file.as_mut() {
                        // 写盘失败不中断会话：sz 那边会继续发，宁可丢这一块也要收完
                        let _ = f.write_all(&c);
                        sess.got += c.len() as u64;
                    }
                }
                Action::FileEnd => {
                    if let Some(mut f) = sess.file.take() {
                        let _ = f.flush();
                    }
                    let bytes = sess.got;
                    let path = sess.path.display().to_string();
                    let name = sess
                        .path
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    emit(
                        app,
                        sid,
                        ZEvent {
                            kind: "done".into(),
                            name,
                            path,
                            bytes,
                            message: String::new(),
                        },
                    );
                }
                Action::Done => done = true,
                Action::Abort(msg) => {
                    if let Some(mut f) = sess.file.take() {
                        let _ = f.flush();
                    }
                    emit(
                        app,
                        sid,
                        ZEvent {
                            kind: "error".into(),
                            name: String::new(),
                            path: String::new(),
                            bytes: 0,
                            message: msg,
                        },
                    );
                    done = true;
                }
                Action::WantSend => {}
            }
        }
    }
    if done {
        sessions.remove(sid);
    }
    (head, replies)
}

/// 会话关闭时清理，避免 ZMODEM 状态泄漏到下一个连接。
pub fn forget(app: &AppHandle, sid: &str) {
    if let Some(state) = app.try_state::<ZmodemState>() {
        let mut g = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut s) = g.remove(sid) {
            if let Some(mut f) = s.file.take() {
                let _ = f.flush();
            }
        }
    }
}
