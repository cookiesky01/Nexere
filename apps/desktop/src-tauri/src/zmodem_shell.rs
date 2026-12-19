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

use nexere_core::zmodem::{Action, Receiver, Sender};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// 单个会话的接收现场。
struct Session {
    rx: Receiver,
    file: Option<File>,
    path: PathBuf,
    got: u64,
    sender: Option<Sender>,
    upload_name: String,
    upload_size: u64,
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

/// 下载落点：和文件传输保持一致，使用系统下载目录。
///
/// 不要自己读 `HOME`：Windows GUI 进程通常没有这个变量，旧实现会回退到
/// 进程当前目录（可能是安装目录或 System32），下载直接失败或落到意外位置。
fn download_dir() -> PathBuf {
    let dir = match nexere_core::local::downloads_dir() {
        Ok(d) => PathBuf::from(d),
        Err(_) => {
            // 连主目录都拿不到时也别写当前目录，退到系统临时目录。
            let fallback = std::env::temp_dir().join("nexere").join("downloads");
            let _ = std::fs::create_dir_all(&fallback);
            fallback
        }
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// 同名文件加 `(1)` 后缀，绝不覆盖用户已有文件。
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | '\0') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let base = if safe.trim().is_empty() {
        "download.bin".to_string()
    } else {
        safe
    };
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
                sender: None,
                upload_name: String::new(),
                upload_size: 0,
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
        let upload_name = sess.upload_name.clone();
        let upload_size = sess.upload_size;
        if let Some(tx) = sess.sender.as_mut() {
            for act in tx.feed(payload) {
                match act {
                    Action::Write(b) => replies.push(b),
                    Action::Done => {
                        emit(
                            app,
                            sid,
                            ZEvent {
                                kind: "sent".into(),
                                name: upload_name.clone(),
                                path: String::new(),
                                bytes: upload_size,
                                message: String::new(),
                            },
                        );
                        done = true;
                    }
                    Action::Abort(msg) => {
                        emit(
                            app,
                            sid,
                            ZEvent {
                                kind: "error".into(),
                                name: upload_name.clone(),
                                path: String::new(),
                                bytes: 0,
                                message: msg,
                            },
                        );
                        done = true;
                    }
                    _ => {}
                }
            }
            if done {
                sess.sender = None;
            }
        } else {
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
                Action::WantSend => {
                    emit(
                        app,
                        sid,
                        ZEvent {
                            kind: "upload".into(),
                            name: String::new(),
                            path: String::new(),
                            bytes: 0,
                            message: String::new(),
                        },
                    );
                }
            }
        }
        }
    }
    if done {
        sessions.remove(sid);
    }
    (head, replies)
}

/// 对端启动 `rz` 后，把用户选择的本地文件交给发送状态机。
///
/// 返回值是需要立即写回 SSH 通道的首帧（ZRQINIT）；后续应答由 `handle` 驱动。
pub fn start_upload(
    app: &AppHandle,
    sid: &str,
    name: String,
    data: Vec<u8>,
) -> Result<Vec<Vec<u8>>, String> {
    let state = app
        .try_state::<ZmodemState>()
        .ok_or_else(|| "ZMODEM 状态不可用".to_string())?;
    let mut sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
    let sess = sessions
        .get_mut(sid)
        .ok_or_else(|| "当前没有等待发送的 ZMODEM 会话".to_string())?;
    if sess.sender.is_some() {
        return Err("已经有一个 ZMODEM 上传正在进行".into());
    }
    let size = data.len() as u64;
    let mut tx = Sender::new(name.clone(), data);
    let replies: Vec<Vec<u8>> = tx
        .start()
        .into_iter()
        .filter_map(|act| match act {
            Action::Write(b) => Some(b),
            _ => None,
        })
        .collect();
    sess.sender = Some(tx);
    sess.upload_name = name.clone();
    sess.upload_size = size;
    drop(sessions);
    emit(
        app,
        sid,
        ZEvent {
            kind: "sending".into(),
            name,
            path: String::new(),
            bytes: size,
            message: String::new(),
        },
    );
    Ok(replies)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_dir_is_absolute_and_exists() {
        let dir = download_dir();
        assert!(
            dir.is_absolute(),
            "下载目录必须是绝对路径：{}",
            dir.display()
        );
        assert!(dir.is_dir(), "下载目录应当已创建：{}", dir.display());
    }
}
