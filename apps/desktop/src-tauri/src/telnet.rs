//! Telnet 会话的 IO 层。
//!
//! 协议细节全在 `nexere_core::telnet`（纯函数、有单测），这里只负责：
//! 建 TCP、主动声明能力、把收到的字节喂给解析器、把用户输入转义后写回。
//!
//! 事件名复用 `ssh://data/<sid>` 与 `ssh://exit/<sid>`：
//! 前端终端组件不用关心底下是 SSH 还是 Telnet，都只是"一段字节流"。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::TcpStream;
use tokio::sync::Mutex;

use nexere_core::telnet::{self, TelnetCodec, TelnetEvent};

use crate::{host_of, next_session_id, stash_backlog, to_msg, AppState};

/// 一条 Telnet 连接的写半边 + 当前窗口尺寸。
struct Conn {
    w: Arc<Mutex<OwnedWriteHalf>>,
    /// (cols, rows)：服务器问尺寸时现取，用户 resize 时更新
    size: Arc<Mutex<(u16, u16)>>,
    /// 读循环任务：对端不发 FIN 时只 shutdown 写端，读任务会永远挂在 read 上。
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}

#[derive(Default)]
pub struct TelnetState {
    conns: Mutex<HashMap<String, Conn>>,
}

/// 建立连接并返回 session_id。
///
/// 连上之后先主动说"我会报终端类型、我会报窗口尺寸、我走字符模式"，
/// 这样绝大多数 telnetd（Linux 的 in.telnetd、交换机的 CLI）会直接进一个可用的 shell，
/// 而不是先弹一串 "Escape character is '^]'." 之后还要手动敲 mode。
#[tauri::command]
pub async fn telnet_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
) -> Result<String, String> {
    let host = host_of(&state, &host_id).await?;
    // 端口留空时按 telnet 默认值补上，别真去连 0 端口
    let port = if host.port == 0 { 23 } else { host.port };
    let addr = format!("{}:{}", host.hostname, port);

    let stream = tokio::time::timeout(Duration::from_secs(12), TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("连接 {addr} 超时"))?
        .map_err(|e| format!("连接 {addr} 失败：{e}"))?;
    // 交互式终端最忌讳 Nagle 攒包，打字会一顿一顿的
    stream.set_nodelay(true).ok();

    let (mut rd, wr) = stream.into_split();
    let wr = Arc::new(Mutex::new(wr));
    let size = Arc::new(Mutex::new((120u16, 32u16)));
    let sid = next_session_id();

    {
        let ts = app.state::<TelnetState>();
        ts.conns.lock().await.insert(
            sid.clone(),
            Conn {
                w: wr.clone(),
                size: size.clone(),
                task: None,
            },
        );
    }
    // 前端订阅之前先把 backlog 建好，避免开头那句 banner 丢掉
    if let Some(st) = app.try_state::<AppState>() {
        st.backlog.lock().await.insert(sid.clone(), String::new());
    }

    {
        let mut w = wr.lock().await;
        let mut hello = Vec::new();
        hello.extend_from_slice(&telnet::cmd(telnet::WILL, telnet::OPT_TTYPE));
        hello.extend_from_slice(&telnet::cmd(telnet::WILL, telnet::OPT_NAWS));
        hello.extend_from_slice(&telnet::cmd(telnet::WILL, telnet::OPT_SGA));
        // 让服务器负责回显：本地不回显才不会出现双字符
        hello.extend_from_slice(&telnet::cmd(telnet::DO, telnet::OPT_ECHO));
        let _ = w.write_all(&hello).await;
    }

    let app2 = app.clone();
    let sid2 = sid.clone();
    let wr2 = wr.clone();
    let size2 = size.clone();
    let task = tauri::async_runtime::spawn(async move {
        let mut codec = TelnetCodec::new();
        let mut buf = vec![0u8; 8192];
        let mut exit_reason = "远端已关闭连接".to_string();

        loop {
            let n = match rd.read(&mut buf).await {
                Ok(0) => {
                    break;
                }
                Ok(n) => n,
                Err(e) => {
                    exit_reason = format!("连接读取失败：{e}");
                    break;
                }
            };

            let mut text = String::new();
            let mut replies: Vec<u8> = Vec::new();
            let (cols, rows) = *size2.lock().await;

            let mut handle = |ev: TelnetEvent| match ev {
                TelnetEvent::Data(d) => text.push_str(&String::from_utf8_lossy(&d)),
                TelnetEvent::Subnegotiation { .. } => {
                    // 目前没有需要从服务器子协商里取的信息
                }
                TelnetEvent::Command { verb, option } => match (verb, option) {
                    // 对方愿意回显、走字符模式：接受
                    (telnet::WILL, telnet::OPT_ECHO) | (telnet::WILL, telnet::OPT_SGA) => {
                        replies.extend_from_slice(&telnet::cmd(telnet::DO, option));
                    }
                    // 对方要终端类型 / 窗口尺寸：确认并立刻给出
                    (telnet::DO, telnet::OPT_TTYPE) => {
                        replies.extend_from_slice(&telnet::cmd(telnet::WILL, telnet::OPT_TTYPE));
                        replies.extend_from_slice(&telnet::terminal_type("xterm-256color"));
                    }
                    (telnet::DO, telnet::OPT_NAWS) => {
                        replies.extend_from_slice(&telnet::cmd(telnet::WILL, telnet::OPT_NAWS));
                        replies.extend_from_slice(&telnet::naws(cols, rows));
                    }
                    // 其余一律拒绝：少一点"你以为协商成功其实没实现"的坑
                    (telnet::WILL, _) => {
                        replies.extend_from_slice(&telnet::cmd(telnet::DONT, option));
                    }
                    (telnet::DO, _) => {
                        replies.extend_from_slice(&telnet::cmd(telnet::WONT, option));
                    }
                    _ => {}
                },
            };

            codec.feed(&buf[..n], &mut handle);
            codec.flush(&mut handle);

            if !text.is_empty() {
                let _ = app2.emit(&format!("ssh://data/{sid2}"), &text);
                stash_backlog(&app2, &sid2, &text).await;
            }
            if !replies.is_empty() {
                let mut w = wr2.lock().await;
                let _ = w.write_all(&replies).await;
            }
        }

        // 连接结束：清表 + 通知前端收掉这个标签页
        if let Some(ts) = app2.try_state::<TelnetState>() {
            ts.conns.lock().await.remove(&sid2);
        }
        if exit_reason.is_empty() {
            exit_reason = "连接已断开".into();
        }
        let _ = app2.emit(&format!("ssh://exit/{sid2}"), &exit_reason);
    });

    // 读循环可能已经结束并摘除了连接，此时 get_mut 为 None，句柄自然分离即可。
    {
        let ts = app.state::<TelnetState>();
        if let Some(c) = ts.conns.lock().await.get_mut(&sid) {
            c.task = Some(task);
        };
    }

    Ok(sid)
}

#[tauri::command]
pub async fn telnet_write(
    state: State<'_, TelnetState>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    let w = {
        let conns = state.conns.lock().await;
        conns.get(&session_id).map(|c| c.w.clone())
    };
    let w = w.ok_or("会话已经结束")?;
    // 用户敲进去的 0xFF 必须转义，否则服务器会当成命令
    let bytes = telnet::escape_iac(data.as_bytes());
    let mut w = w.lock().await;
    w.write_all(&bytes).await.map_err(to_msg)
}

#[tauri::command]
pub async fn telnet_resize(
    state: State<'_, TelnetState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let (w, size) = {
        let conns = state.conns.lock().await;
        match conns.get(&session_id) {
            Some(c) => (c.w.clone(), c.size.clone()),
            None => return Err("会话已经结束".into()),
        }
    };
    *size.lock().await = (cols, rows);
    let mut w = w.lock().await;
    w.write_all(&telnet::naws(cols, rows)).await.map_err(to_msg)
}

/// 主动关：先 shutdown 写端，让对端读到 EOF 后自己断，读循环就能退出。
#[tauri::command]
pub async fn telnet_close(state: State<'_, TelnetState>, session_id: String) -> Result<(), String> {
    let conn = {
        let mut conns = state.conns.lock().await;
        conns.remove(&session_id)
    };
    if let Some(c) = conn {
        // 对端可能永远不发 FIN，必须主动终止读任务，否则任务和 TCP 连接一直挂着
        if let Some(task) = c.task {
            task.abort();
        }
        let mut w = c.w.lock().await;
        let _ = w.shutdown().await;
    }
    Ok(())
}

/// 一次性关掉所有 Telnet 会话（锁库时用）。
pub async fn close_all(state: &TelnetState) {
    let drained: Vec<Conn> = {
        let mut conns = state.conns.lock().await;
        conns.drain().map(|(_, c)| c).collect()
    };
    for c in drained {
        if let Some(task) = c.task {
            task.abort();
        }
        let mut w = c.w.lock().await;
        let _ = w.shutdown().await;
    }
}
