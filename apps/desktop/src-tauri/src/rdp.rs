//! 原生 RDP 的命令层：把 `nexere-rdp` 的会话挂到 Tauri 上。
//!
//! 为什么要"事件 + 拉取"而不是直接把画面 emit 出去：
//! Tauri 的 emit 走 JSON，`Vec<u8>` 会变成 `[12,34,...]` 这样的数组，
//! 一帧 1600×900 的 RGBA 序列化后接近 30MB，必然卡死。
//! 所以事件里只带"有新画面"的通知，真正的字节用 `rdp_take_frame` 命令以
//! `tauri::ipc::Response`（原始 ArrayBuffer）返回。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, State};

use nexere_rdp::input::Operation;
use nexere_rdp::known_hosts::RdpKnownHosts;
use nexere_rdp::{
    key_operation, mouse_button, mouse_move, mouse_wheel, RdpCommand, RdpEvent, RdpHandle,
    RdpMonitor, RdpOptions,
};

/// 指纹库文件的读改写串行化。多个 RDP 会话同时首次连接不同主机时，
/// 若各自"读出旧表→改一行→写回"会互相覆盖，所以所有访问都先拿这把锁。
static STORE_LOCK: Mutex<()> = Mutex::new(());

fn known_hosts_path() -> std::path::PathBuf {
    nexere_core::config_dir().join("rdp_known_hosts.json")
}

fn load_known_hosts() -> Result<RdpKnownHosts, String> {
    RdpKnownHosts::load(known_hosts_path()).map_err(|e| format!("{e:#}"))
}

/// 把首次连接看到的证书指纹写入信任库；返回规范化后的指纹。
fn remember_fingerprint(hostname: &str, port: u16, fingerprint: &str) -> Result<String, String> {
    let _guard = STORE_LOCK.lock().map_err(|e| e.to_string())?;
    let mut store = load_known_hosts()?;
    store
        .set(hostname, port, fingerprint)
        .map_err(|e| format!("{e:#}"))
}

/// 记录（或用户确认后更新）某台主机的 RDP 证书指纹。
///
/// 只在两种情况下调用：首次连接成功后自动记录；指纹变化时用户在弹窗里
/// 明确点"信任新指纹并重连"。普通连接不会调用它。
#[tauri::command]
pub async fn rdp_trust_fingerprint(
    state: State<'_, crate::AppState>,
    host_id: String,
    fingerprint: String,
) -> Result<String, String> {
    let host = crate::host_of(&state, &host_id).await?;
    let port = if host.port == 0 || host.port == 22 {
        3389
    } else {
        host.port
    };
    remember_fingerprint(&host.hostname, port, &fingerprint)
}

/// 一帧脏矩形。只保留"最新一帧"，来不及取就被覆盖——远端画面以最新为准。
pub struct PendingFrame {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub data: Vec<u8>,
}

pub struct Session {
    host_id: String,
    handle: RdpHandle,
    pending: Arc<Mutex<Option<PendingFrame>>>,
}

#[derive(Default)]
pub struct RdpState {
    pub(crate) sessions: Arc<Mutex<HashMap<u32, Session>>>,
    pub(crate) next_id: AtomicU32,
}

/// 前端下发的输入。用带 tag 的枚举，避免在 JS 侧拼 `Operation` 的复杂结构。
#[derive(Debug, Deserialize)]
#[serde(tag = "t")]
pub enum InputOp {
    #[serde(rename = "move")]
    Move { x: u16, y: u16 },
    #[serde(rename = "btn")]
    Button { b: u8, down: bool },
    #[serde(rename = "key")]
    Key { code: u16, down: bool },
    #[serde(rename = "wheel")]
    Wheel { d: f32 },
    #[serde(rename = "release")]
    ReleaseAll,
    /// Ctrl+Alt+Del（远端锁屏/任务管理器用）
    #[serde(rename = "cad")]
    CtrlAltDel,
}

#[tauri::command]
pub async fn rdp_open(
    app: AppHandle,
    state: State<'_, crate::AppState>,
    rdp_state: State<'_, RdpState>,
    host_id: String,
    width: u16,
    height: u16,
) -> Result<u32, String> {
    // 凭据不出后端：前端只说"连哪台主机"，密码在这里解密后直接交给会话线程。
    let host = crate::host_of(&state, &host_id).await?;
    let password = match &host.auth {
        nexere_core::AuthMethod::Password { password } => password.clone(),
        nexere_core::AuthMethod::Key { .. } => {
            return Err("RDP 只支持密码认证，请把这台主机改成密码登录".into())
        }
    };

    let port = if host.port == 0 || host.port == 22 {
        3389
    } else {
        host.port
    };

    let id = rdp_state.next_id.fetch_add(1, Ordering::Relaxed) + 1;
    let pending: Arc<Mutex<Option<PendingFrame>>> = Arc::new(Mutex::new(None));

    let mut opts = RdpOptions::new(host.hostname.clone(), host.username.clone(), password);
    opts.port = port;
    // 支持 `DOMAIN\\user` 写法（Windows 上最常见），拆开交给 CredSSP。
    let (domain, user) = match host.username.split_once('\\') {
        Some((d, u)) => (Some(d.to_string()), u.to_string()),
        None => (None, host.username.clone()),
    };
    opts.domain = domain;
    opts.username = user;
    opts.width = width.clamp(640, 3840);
    opts.height = height.clamp(480, 2160);
    // 剪贴板同步跟着设置走：关掉时连通道都不声明，服务端不会分配 channel id。
    let ui = crate::ext::load_ui_settings();
    opts.clipboard = ui.rdp_clipboard;
    // 音频同理：关掉就不声明 rdpsnd，服务端不会推声音包。
    opts.audio = ui.rdp_audio;
    // TOFU：有记录就把指纹交给会话线程，在发送凭据前比对；没有记录则首次信任。
    opts.known_fingerprint = {
        let _guard = STORE_LOCK.lock().map_err(|e| e.to_string())?;
        load_known_hosts()?
            .get(&host.hostname, port)
            .map(str::to_owned)
    };
    let hostname = host.hostname.clone();

    let p = pending.clone();
    let app2 = app.clone();
    let sessions = rdp_state.sessions.clone();
    let closed_early = Arc::new(AtomicBool::new(false));
    let closed_early2 = closed_early.clone();
    let handle = RdpHandle::spawn(opts, move |ev| match ev {
        RdpEvent::Ready { width, height } => {
            let _ = app2.emit(
                "rdp://ready",
                serde_json::json!({ "id": id, "width": width, "height": height }),
            );
        }
        RdpEvent::Frame {
            x,
            y,
            width,
            height,
            rgba,
        } => {
            if let Ok(mut slot) = p.lock() {
                *slot = Some(PendingFrame {
                    x,
                    y,
                    w: width,
                    h: height,
                    data: rgba,
                });
            }
            let _ = app2.emit("rdp://dirty", serde_json::json!({ "id": id }));
        }
        RdpEvent::Fingerprint(fp) => {
            // 连接成功后记录首次信任的指纹。写盘失败不中止已有会话（凭据此时已
            // 发给用户本来要连的主机），但必须明确告知，避免用户误以为已固定。
            if let Err(e) = remember_fingerprint(&hostname, port, &fp) {
                let _ = app2.emit(
                    "rdp://notice",
                    serde_json::json!({ "id": id, "text": format!("已连接，但指纹未能保存：{e}") }),
                );
            }
            let _ = app2.emit(
                "rdp://fingerprint",
                serde_json::json!({ "id": id, "fingerprint": fp }),
            );
        }
        RdpEvent::CertMismatch { expected, actual } => {
            let _ = app2.emit(
                "rdp://cert-mismatch",
                serde_json::json!({ "id": id, "expected": expected, "actual": actual }),
            );
        }
        RdpEvent::Notice(text) => {
            let _ = app2.emit(
                "rdp://notice",
                serde_json::json!({ "id": id, "text": text }),
            );
        }
        RdpEvent::Clipboard(chars) => {
            // 只告诉前端"同步了多大一块"，不回传内容本体。
            // 负数（-1）是文件列表哨兵：文件路径不进入事件通道，前端只提示可粘贴。
            let chars = if chars == usize::MAX {
                -1i64
            } else {
                chars as i64
            };
            let _ = app2.emit(
                "rdp://clipboard",
                serde_json::json!({ "id": id, "chars": chars }),
            );
        }
        RdpEvent::Closed(reason) => {
            // 异常断开/远端关机也要回收会话和整帧缓存，不能等用户关标签。
            // 注意不能在会话线程里直接 drop RdpHandle（Drop 会 join 当前线程），
            // 交给独立线程等待会话线程退出。
            let removed = match sessions.lock() {
                Ok(mut g) => {
                    let s = g.remove(&id);
                    if s.is_none() {
                        // 会话线程在 rdp_open 插入前就结束了，让主线程别再插入死会话
                        closed_early2.store(true, Ordering::Release);
                    }
                    s
                }
                Err(_) => None,
            };
            if let Ok(mut slot) = p.lock() {
                *slot = None;
            }
            if let Some(sess) = removed {
                std::thread::spawn(move || drop(sess));
            }
            let _ = app2.emit(
                "rdp://closed",
                serde_json::json!({ "id": id, "reason": reason }),
            );
        }
    });

    {
        let mut guard = rdp_state.sessions.lock().map_err(|e| e.to_string())?;
        if closed_early.load(Ordering::Acquire) {
            // 已经 Closed 且事件已发出：不插入死会话，避免会话与帧缓存滞留。
            if let Ok(mut slot) = pending.lock() {
                *slot = None;
            }
        } else {
            guard.insert(
                id,
                Session {
                    host_id,
                    handle,
                    pending,
                },
            );
        }
    }

    Ok(id)
}

/// 取走最新一帧。返回的前 8 字节是 `x,y,w,h` 的小端 u16，其后是 RGBA。
#[tauri::command]
pub fn rdp_take_frame(rdp_state: State<'_, RdpState>, id: u32) -> Result<Response, String> {
    let guard = rdp_state.sessions.lock().map_err(|e| e.to_string())?;
    let session = guard.get(&id).ok_or_else(|| "会话不存在".to_string())?;
    let mut slot = session.pending.lock().map_err(|e| e.to_string())?;

    let Some(frame) = slot.take() else {
        return Ok(Response::new(Vec::new()));
    };

    let mut out = Vec::with_capacity(8 + frame.data.len());
    out.extend_from_slice(&frame.x.to_le_bytes());
    out.extend_from_slice(&frame.y.to_le_bytes());
    out.extend_from_slice(&frame.w.to_le_bytes());
    out.extend_from_slice(&frame.h.to_le_bytes());
    out.extend_from_slice(&frame.data);
    Ok(Response::new(out))
}

#[tauri::command]
pub fn rdp_input(rdp_state: State<'_, RdpState>, id: u32, ops: Vec<InputOp>) -> Result<(), String> {
    // 先把纯输入的翻译做完，再拿会话表锁：翻译阶段即使 panic 也不会毒化整张
    // RDP 会话表（之前 Ctrl+Alt+Del 分支在持锁状态下 unwrap 失败，直接把表锁毒死）。
    let release_all = ops.iter().any(|o| matches!(o, InputOp::ReleaseAll));
    let mut list: Vec<Operation> = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            InputOp::Move { x, y } => list.push(mouse_move(x, y)),
            InputOp::Button { b, down } => {
                if let Some(o) = mouse_button(b, down) {
                    list.push(o);
                }
            }
            InputOp::Key { code, down } => {
                if let Some(o) = key_operation(code, down) {
                    list.push(o);
                }
            }
            InputOp::Wheel { d } => {
                if let Some(o) = mouse_wheel(d) {
                    list.push(o);
                }
            }
            InputOp::CtrlAltDel => {
                // 按扫描码构造 Ctrl(0x1D)+Alt(0x38)+Delete(扩展 0x53)。
                // 旧实现把 0x1D 当 VK 查表 + unwrap：0x1D 不是 VK，必然 panic；0x38 又被
                // 当成 VK '8' 映射成错误扫描码（0x09），所以 Ctrl+Alt+Del 实际从未发对过。
                list.extend(nexere_rdp::ctrl_alt_del());
            }
            InputOp::ReleaseAll => {}
        }
    }

    let guard = rdp_state.sessions.lock().map_err(|e| e.to_string())?;
    let session = guard.get(&id).ok_or_else(|| "会话不存在".to_string())?;

    // release 单独走一条指令，因为它在 IronRDP 里不是"操作"而是状态清理。
    if release_all {
        session.handle.send(RdpCommand::ReleaseAll);
    }
    session.handle.input(list);
    Ok(())
}

/// 请求远端切换桌面分辨率（Display Control 通道）。
#[tauri::command]
pub fn rdp_resize(
    rdp_state: State<'_, RdpState>,
    id: u32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let guard = rdp_state.sessions.lock().map_err(|e| e.to_string())?;
    let session = guard.get(&id).ok_or_else(|| "会话不存在".to_string())?;
    session.handle.resize(width, height);
    Ok(())
}

/// 请求远端切换多显示器布局（Display Control 动态通道）。
#[tauri::command]
pub fn rdp_layout(
    rdp_state: State<'_, RdpState>,
    id: u32,
    monitors: Vec<RdpMonitor>,
) -> Result<(), String> {
    let guard = rdp_state.sessions.lock().map_err(|e| e.to_string())?;
    let session = guard.get(&id).ok_or_else(|| "会话不存在".to_string())?;
    if !session.handle.layout(monitors) {
        return Err("会话已结束，无法切换显示器布局".to_string());
    }
    Ok(())
}

#[tauri::command]
pub fn rdp_close(rdp_state: State<'_, RdpState>, id: u32) -> Result<(), String> {
    let mut guard = rdp_state.sessions.lock().map_err(|e| e.to_string())?;
    if let Some(mut session) = guard.remove(&id) {
        // close 会 join 会话线程（最多等一个读超时），放到独立线程避免卡住 UI。
        std::thread::spawn(move || session.handle.close());
    }
    Ok(())
}

/// 一次性断掉所有 RDP 会话（锁库时用）。
///
/// 每个会话的 `close` 都要等一次读超时，所以逐条丢给独立线程，别在这里排队。
pub fn close_all(state: &RdpState) {
    close_matching(state, |_| true);
}

/// 断掉某台主机的 RDP 会话（修改/删除主机时用）。
pub fn close_host(state: &RdpState, host_id: &str) {
    close_matching(state, |s| s.host_id == host_id);
}

fn close_matching<F: Fn(&Session) -> bool>(state: &RdpState, keep_out: F) {
    let drained: Vec<Session> = match state.sessions.lock() {
        Ok(mut map) => {
            let ids: Vec<u32> = map
                .iter()
                .filter(|(_, s)| keep_out(s))
                .map(|(id, _)| *id)
                .collect();
            ids.into_iter().filter_map(|id| map.remove(&id)).collect()
        }
        Err(_) => return,
    };
    for mut s in drained {
        std::thread::spawn(move || s.handle.close());
    }
}


/// 桌面端设置页展示的一条已信任 RDP 证书指纹。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RdpKnownHost {
    pub key: String,
    pub fingerprint: String,
}

/// 列出 `~/.nexere/rdp_known_hosts.json` 中已信任的 RDP 服务器证书。
#[tauri::command]
pub async fn rdp_known_hosts() -> Result<Vec<RdpKnownHost>, String> {
    let _guard = STORE_LOCK.lock().map_err(|e| e.to_string())?;
    let store = load_known_hosts()?;
    Ok(store
        .entries()
        .into_iter()
        .map(|(key, fingerprint)| RdpKnownHost { key, fingerprint })
        .collect())
}

/// 删除一条已信任的 RDP 证书；下次连接会重新按首次信任（TOFU）处理。
#[tauri::command]
pub async fn rdp_forget_host(host: String, port: u16) -> Result<bool, String> {
    let _guard = STORE_LOCK.lock().map_err(|e| e.to_string())?;
    let mut store = load_known_hosts()?;
    store.remove(host.trim(), port).map_err(|e| format!("{e:#}"))
}
