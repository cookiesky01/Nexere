//! Nexere 桌面端（Tauri 2）。
//!
//! 这一层只做一件事：把 `nexere-core` / `nexere-vault` 的异步 API
//! 翻译成前端能 `invoke` 的命令，以及能 `listen` 的事件。
//!
//! 刻意遵守的两条纪律：
//! 1. **业务逻辑不在这里**。这里不判断"该不该连""文件怎么传"，
//!    那些都在 core 里，CLI 和桌面端共用同一份实现。
//! 2. **错误一律转成人话**。`nexere_core::Error` 的 `Display`
//!    已经是给终端用户看的文案，直接透传给前端即可。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::Mutex;

use nexere_core::transfer::{download_file, upload_file, Progress};
use nexere_core::{
    ChannelMsg, ConflictPolicy, ConnectOptions, Host, RemoteEntry, SftpClient, ShellWriter,
    SshClient, TreeProgress,
};
use nexere_vault::Vault;

mod clipboard;
mod commands_extra;
mod ext;
mod market;
mod ops;
mod pro;
mod rdp;
mod local_shell;
mod remote;
mod serial;
mod single_instance;
mod telnet;
mod zmodem_shell;
use commands_extra::*;

// ------------------------------------------------------------------ 运行时状态

/// 一条 VNC 会话及其归属主机。修改/删除主机时要能按 host_id 精确关掉，
/// 不能只按 session_id 存，否则旧主机删了 VNC 还能继续看。
pub struct VncEntry {
    pub host_id: String,
    pub session: Arc<Mutex<nexere_core::VncSession>>,
}

/// 全局状态，由 Tauri 托管（`app.manage(AppState::default())`）。
///
/// 三张表都是 `HashMap`，用 `tokio::sync::Mutex` 而不是 `std` 的，
/// 因为命令是 async 的，std 的 guard 不能跨 await 持有。
#[derive(Default)]
pub struct AppState {
    /// 已解锁的凭据库；`None` 表示锁着
    vault: Mutex<Option<Vault>>,
    /// host_id -> 已建立的 SSH 连接（exec / sftp / shell 共用）
    clients: Mutex<HashMap<String, Arc<SshClient>>>,
    /// session_id -> 交互式 shell 的写半边
    shells: Mutex<HashMap<String, ShellWriter>>,
    /// session_id -> 本地 PowerShell 伪终端（conpty）
    local_shells: Mutex<HashMap<String, local_shell::LocalShell>>,
    /// host_id -> 已打开的 SFTP 会话
    sftps: Mutex<HashMap<String, SftpClient>>,
    /// vnc_session_id -> 远程桌面会话（每帧都要拿这把锁，粒度必须小）
    vncs: Mutex<HashMap<String, VncEntry>>,
    /// host_id -> 已登录的 FTP/FTPS 连接
    ftps: Mutex<HashMap<String, Arc<nexere_core::FtpClient>>>,
    /// 还没被前端订阅走的那段输出：session_id -> 文本（只留尾部 32KB）
    ///
    /// 竞态就在这儿：`ssh_connect` 返回 session_id 之后前端才能 `listen`，
    /// 而登录 banner 和 shell 提示符往往在这个返回之前就已经推来了。
    /// 先攒着，前端订阅完成后调 `shell_backlog` 取一次；
    /// 取走后这张表里不再有该 key，后续输出只走事件，不会重复。
    backlog: Mutex<HashMap<String, String>>,
    /// 正在进行的本机屏幕共享（远程协助被控端）
    remote_share: Mutex<Option<nexere_remote::ShareHandle>>,
    /// 正在进行的远程画面连接（远程协助控制端）
    remote_controller: Mutex<Option<nexere_remote::Controller>>,
    /// 串行化远程连接的建立与断开，避免并发 connect/disconnect 互相覆盖
    remote_connect_lock: Mutex<()>,
}

/// 线程安全的会话 ID 生成器（时间无关，进程内单调递增）。
pub(crate) fn next_session_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    format!(
        "s{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

impl AppState {
    /// 关闭 VNC 会话：`host_id` 为 `None` 时全部关闭，否则只关闭该主机。
    pub(crate) async fn close_vncs(&self, host_id: Option<&str>) {
        let sessions: Vec<Arc<Mutex<nexere_core::VncSession>>> = {
            let mut map = self.vncs.lock().await;
            match host_id {
                Some(hid) => {
                    let ids: Vec<String> = map
                        .iter()
                        .filter(|(_, e)| e.host_id == hid)
                        .map(|(id, _)| id.clone())
                        .collect();
                    ids.into_iter()
                        .filter_map(|id| map.remove(&id))
                        .map(|e| e.session)
                        .collect()
                }
                None => map.drain().map(|(_, e)| e.session).collect(),
            }
        };
        for s in sessions {
            if let Ok(mut g) = s.try_lock() {
                g.shutdown().await;
            }
        }
    }

    /// 关闭 FTP 连接：阻塞客户端 `quit` 扔进阻塞线程池执行。
    pub(crate) async fn close_ftps(&self, host_id: Option<&str>) {
        let clients: Vec<Arc<nexere_core::FtpClient>> = {
            let mut map = self.ftps.lock().await;
            match host_id {
                Some(hid) => map.remove(hid).into_iter().collect(),
                None => map.drain().map(|(_, c)| c).collect(),
            }
        };
        for c in clients {
            let _ = tokio::task::spawn_blocking(move || c.quit()).await;
        }
    }
}

/// 修改/删除主机后清掉这台主机的所有运行时资源，
/// 避免旧密码/旧端口建立的会话在配置失效后继续可用。
pub(crate) async fn purge_host_runtime(
    state: &AppState,
    rdp: &rdp::RdpState,
    ops: &ops::OpsState,
    market: &market::MarketState,
    host_id: &str,
) {
    // 先停转发/隧道，再断开 SSH client，否则监听任务可能挂在已断开的 client 上。
    ops.stop_tunnels(Some(host_id)).await;
    market.stop_forwards(Some(host_id)).await;
    rdp::close_host(rdp, host_id);
    state.close_vncs(Some(host_id)).await;
    state.close_ftps(Some(host_id)).await;
    if let Some(s) = state.sftps.lock().await.remove(host_id) {
        let _ = s.close().await;
    }
    if let Some(c) = state.clients.lock().await.remove(host_id) {
        c.disconnect().await;
    }
}

/// 把任何可 Display 的错误变成前端能直接展示的字符串。
pub(crate) fn to_msg<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

// ------------------------------------------------------------------ 小工具

/// 取一台主机的配置副本（克隆出来，锁在 await 之前释放）。
pub(crate) async fn host_of(state: &AppState, host_id: &str) -> Result<Host, String> {
    let guard = state.vault.lock().await;
    let vault = guard.as_ref().ok_or("凭据库还没解锁")?;
    vault
        .find(host_id)
        .cloned()
        .ok_or_else(|| format!("找不到主机：{host_id}"))
}

/// 拿到（或建立）某个 host 的 SSH 连接。
///
/// 这里刻意允许"并发建连时重复建一次"——代价是多握手一次，
/// 换来的是不用在整个 await 期间持有锁（那会直接卡死整个应用）。
pub(crate) async fn ensure_client(
    state: &AppState,
    host_id: &str,
) -> Result<Arc<SshClient>, String> {
    if let Some(c) = state.clients.lock().await.get(host_id).cloned() {
        return Ok(c);
    }

    let host = host_of(state, host_id).await?;
    let client = Arc::new(
        SshClient::connect(&host, ConnectOptions::default())
            .await
            .map_err(to_msg)?,
    );

    state
        .clients
        .lock()
        .await
        .insert(host_id.to_string(), client.clone());
    Ok(client)
}

/// 拿到（或打开）某个 host 的 SFTP 会话。
pub(crate) async fn ensure_sftp(state: &AppState, host_id: &str) -> Result<SftpClient, String> {
    if let Some(s) = state.sftps.lock().await.get(host_id).cloned() {
        return Ok(s);
    }

    let client = ensure_client(state, host_id).await?;
    let sftp = SftpClient::open(&client).await.map_err(to_msg)?;
    state
        .sftps
        .lock()
        .await
        .insert(host_id.to_string(), sftp.clone());
    Ok(sftp)
}

// ------------------------------------------------------------------ 凭据库

#[tauri::command]
async fn has_vault() -> Result<bool, String> {
    Ok(Vault::exists(Vault::default_path()))
}

/// 首次使用：创建凭据库并解锁。
#[tauri::command]
async fn create_vault(state: State<'_, AppState>, password: String) -> Result<(), String> {
    let vault = Vault::create(Vault::default_path(), &password).map_err(to_msg)?;
    *state.vault.lock().await = Some(vault);
    Ok(())
}

#[tauri::command]
async fn unlock_vault(state: State<'_, AppState>, password: String) -> Result<(), String> {
    let vault = Vault::open(Vault::default_path(), &password).map_err(to_msg)?;
    *state.vault.lock().await = Some(vault);
    Ok(())
}

/// 断开所有由当前凭据库建立的会话，并丢掉内存里的主密钥。
///
/// 锁库与导入备份共用这一套：任何会替换或清空凭据库的操作都必须走这里。
/// 少清一样，旧库的密码/主机配置就会继续留在内存里被后续命令使用，甚至把
/// 旧库内容写回去覆盖刚导入的新库。
///
/// "所有连接"包括 SSH、SFTP、VNC、RDP、FTP、串口、Telnet —— 只要它背后是
/// 某台用凭据库里的密码连出去的主机，锁上以后就不该再留一条能用的通道。
pub(crate) async fn teardown(
    state: &AppState,
    rdp: &rdp::RdpState,
    serial: &serial::SerialState,
    telnet: &telnet::TelnetState,
    ops: &ops::OpsState,
    market: &market::MarketState,
    inspect: &ext::InspectState,
) {
    // 锁库/导入后，后台巡检和本地转发都必须停：巡检会每 15 秒继续重试失败，
    // 转发句柄不 stop 的话即使 SSH client 断了本地端口也还占着。
    inspect.cancel_all();
    ops.stop_tunnels(None).await;
    market.stop_forwards(None).await;
    // 锁库后不应继续共享本机屏幕，也不应继续看/操作另一台电脑。
    remote::stop_all(state).await;

    // 先把要关闭的东西收集出来、放掉锁，再逐个 await 关闭。
    // 直接边持锁边 await 会因为锁竞争把新连接卡住。
    let shells: Vec<(String, ShellWriter)> = state.shells.lock().await.drain().collect();
    for (_, w) in shells {
        let _ = w.close().await;
    }
    for (_, sh) in state.local_shells.lock().await.drain() {
        sh.close();
    }

    state.sftps.lock().await.clear();

    // VNC / FTP 走统一清理（VNC 用 try_lock，FTP 的 quit 扔阻塞线程池）
    state.close_vncs(None).await;
    state.close_ftps(None).await;

    // RDP / 串口 / Telnet 的会话表在各自的托管状态里，关的时候只置标志、不等线程
    rdp::close_all(rdp);
    serial::close_all(serial);
    telnet::close_all(telnet).await;

    let clients: Vec<Arc<SshClient>> = state.clients.lock().await.drain().map(|(_, c)| c).collect();
    for c in clients {
        c.disconnect().await;
    }
    *state.vault.lock().await = None;
}

/// 锁库：丢掉内存里的主密钥，同时断掉所有连接。
#[tauri::command]
async fn lock_vault(
    state: State<'_, AppState>,
    rdp: State<'_, rdp::RdpState>,
    serial: State<'_, serial::SerialState>,
    telnet: State<'_, telnet::TelnetState>,
    ops: State<'_, ops::OpsState>,
    market: State<'_, market::MarketState>,
    inspect: State<'_, Arc<ext::InspectState>>,
) -> Result<(), String> {
    teardown(
        &state,
        &rdp,
        &serial,
        &telnet,
        &ops,
        &market,
        inspect.inner().as_ref(),
    )
    .await;
    Ok(())
}

// ------------------------------------------------------------------ 主机条目

/// 去掉主机条目里的密钥材料；`list_hosts` 只把这份"脱敏副本"交给 WebView。
///
/// 前端只负责展示和编辑连接信息，绝不持有明文密码/私钥口令；否则一旦界面层
/// 出现注入点，整库凭据都能被 `list_hosts` 的结果带走。跳板机是递归的 Host，
/// 也要逐层脱敏。
fn redact_host_secrets(host: &mut Host) {
    match &mut host.auth {
        nexere_core::AuthMethod::Password { password } => password.clear(),
        nexere_core::AuthMethod::Key { passphrase, .. } => *passphrase = None,
    }
    if let Some(jump) = host.jump.as_deref_mut() {
        redact_host_secrets(jump);
    }
}

/// 只补空密钥：表单里密码/口令留空表示"沿用原值"，不覆盖库里已有凭据。
fn merge_auth_secrets(dst: &mut Host, src: &Host) {
    match (&mut dst.auth, &src.auth) {
        (
            nexere_core::AuthMethod::Password { password },
            nexere_core::AuthMethod::Password { password: old },
        ) if password.is_empty() => *password = old.clone(),
        (
            nexere_core::AuthMethod::Key { passphrase, .. },
            nexere_core::AuthMethod::Key {
                passphrase: old, ..
            },
        ) if passphrase.as_deref().unwrap_or("").is_empty() => *passphrase = old.clone(),
        _ => {}
    }
}

/// 表单来自脱敏后的 `list_hosts`，保存/测试前用库里的真实凭据按 id 补回空密钥；
/// 跳板机递归处理（可能还有链式跳板）。
fn merge_host_secrets(host: &mut Host, source: Option<&Host>, vault_hosts: &[Host]) {
    if let Some(src) = source {
        merge_auth_secrets(host, src);
    }
    if let Some(jump) = host.jump.as_deref_mut() {
        if let Some(src) = vault_hosts.iter().find(|h| h.id == jump.id) {
            merge_host_secrets(jump, Some(src), vault_hosts);
        }
    }
}

#[tauri::command]
async fn list_hosts(state: State<'_, AppState>) -> Result<Vec<Host>, String> {
    let guard = state.vault.lock().await;
    let vault = guard.as_ref().ok_or("凭据库还没解锁")?;
    let mut hosts = vault.hosts().to_vec();
    for h in &mut hosts {
        redact_host_secrets(h);
    }
    Ok(hosts)
}

#[tauri::command]
async fn add_host(state: State<'_, AppState>, host: Host) -> Result<(), String> {
    let mut guard = state.vault.lock().await;
    let vault = guard.as_mut().ok_or("凭据库还没解锁")?;
    let snapshot: Vec<Host> = vault.hosts().to_vec();
    let mut host = host;
    merge_host_secrets(&mut host, None, &snapshot);
    vault.add_host(host).map_err(to_msg)
}

/// 修改一台已有主机（按 id 覆盖）。
#[tauri::command]
async fn update_host(
    state: State<'_, AppState>,
    host: Host,
    rdp: State<'_, rdp::RdpState>,
    ops: State<'_, ops::OpsState>,
    market: State<'_, market::MarketState>,
) -> Result<(), String> {
    // 凭据库锁只包住读写本身：后面的关闭操作可能等网络超时，不能占着库锁。
    let host_id = host.id.clone();
    {
        let mut guard = state.vault.lock().await;
        let vault = guard.as_mut().ok_or("凭据库还没解锁")?;
        let snapshot: Vec<Host> = vault.hosts().to_vec();
        let existing = vault.find(&host.id).cloned();
        let mut host = host;
        merge_host_secrets(&mut host, existing.as_ref(), &snapshot);
        vault.update_host(host).map_err(to_msg)?;
    }

    // 配置变了，缓存连接、隧道、转发、VNC/RDP 会话全部作废，
    // 否则改了密码/删了主机以后旧会话还能继续用。
    purge_host_runtime(&state, &rdp, &ops, &market, &host_id).await;
    Ok(())
}

#[tauri::command]
async fn remove_host(
    state: State<'_, AppState>,
    id: String,
    rdp: State<'_, rdp::RdpState>,
    ops: State<'_, ops::OpsState>,
    market: State<'_, market::MarketState>,
) -> Result<bool, String> {
    let removed = {
        let mut guard = state.vault.lock().await;
        let vault = guard.as_mut().ok_or("凭据库还没解锁")?;
        vault.remove_host(&id).map_err(to_msg)?
    };
    if removed {
        // 顺手清掉这张主机的全部缓存会话，否则改了密码还得重启应用
        purge_host_runtime(&state, &rdp, &ops, &market, &id).await;
    }
    Ok(removed)
}

// ------------------------------------------------------------------ 终端会话

/// 把刚推给前端的输出追加到 backlog（仅当这条会话还没被取走时）。
///
/// 只保留尾部 32KB：连接慢的时候 `motd` 可能有几十 KB，前端的
/// scrollback 本来就是 10000 行，截掉开头的旧内容不影响观感。
pub(crate) async fn stash_backlog<R: tauri::Runtime>(app: &AppHandle<R>, sid: &str, text: &str) {
    const KEEP: usize = 32 * 1024;
    if let Some(st) = app.try_state::<AppState>() {
        let mut bl = st.backlog.lock().await;
        if let Some(buf) = bl.get_mut(sid) {
            buf.push_str(text);
            if buf.len() > KEEP {
                // 按字符边界裁，别把多字节汉字切一半
                let mut cut = buf.len() - KEEP;
                while cut < buf.len() && !buf.is_char_boundary(cut) {
                    cut += 1;
                }
                buf.drain(..cut);
            }
        }
    }
}

/// 前端订阅完事件后调一次，把"订阅之前"的输出补上。
#[tauri::command]
async fn shell_backlog(state: State<'_, AppState>, session_id: String) -> Result<String, String> {
    Ok(state
        .backlog
        .lock()
        .await
        .remove(&session_id)
        .unwrap_or_default())
}


/// 选择本地文件并通过当前 SSH 会话的 ZMODEM `rz` 上传（单文件，最大 100 MB）。
#[tauri::command]
async fn zmodem_upload_pick(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    let app_dialog = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app_dialog.dialog().file().blocking_pick_file()
    })
    .await
    .map_err(|e| format!("打开文件选择框失败：{e}"))?;
    let Some(file_path) = picked else {
        return Ok(());
    };
    let path = file_path
        .into_path()
        .map_err(|e| format!("无法读取所选文件：{e}"))?;
    let data = std::fs::read(&path).map_err(|e| format!("无法读取文件：{e}"))?;
    if data.len() > 100 * 1024 * 1024 {
        return Err("ZMODEM 上传暂只支持 100 MB 以内的文件".into());
    }
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "upload.bin".to_string());
    let replies = zmodem_shell::start_upload(&app, &session_id, name, data)?;
    let writer = { state.shells.lock().await.get(&session_id).cloned() };
    let Some(writer) = writer else {
        return Err("终端会话已关闭".into());
    };
    for reply in replies {
        writer
            .write_bytes(&reply)
            .await
            .map_err(|e| format!("发送 ZMODEM 首帧失败：{e}"))?;
    }
    Ok(())
}

#[tauri::command]
async fn ssh_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
) -> Result<String, String> {
    let client = ensure_client(&state, &host_id).await?;

    // 初始尺寸给个保守值，前端挂载后立刻会用 fit 出来的真实尺寸覆盖
    let session = client
        .open_shell("xterm-256color", 120, 32)
        .await
        .map_err(to_msg)?;

    let (mut reader, writer) = session.split();
    let session_id = next_session_id();
    state.shells.lock().await.insert(session_id.clone(), writer);
    state
        .backlog
        .lock()
        .await
        .insert(session_id.clone(), String::new());

    // 读循环：把远端输出逐块推给前端
    let app_handle = app.clone();
    let sid = session_id.clone();
    tauri::async_runtime::spawn(async move {
        let mut exit_reason = String::new();
        while let Some(msg) = reader.next().await {
            match msg {
                ChannelMsg::Data { data } => {
                    // ZMODEM 的二进制帧不能进终端，先在桥接层截走
                    let (text, replies) = zmodem_shell::handle(&app_handle, &sid, &data);
                    if !replies.is_empty() {
                        if let Some(st) = app_handle.try_state::<AppState>() {
                            let w = { st.shells.lock().await.get(&sid).cloned() };
                            if let Some(w) = w {
                                for r in replies {
                                    let _ = w.write_bytes(&r).await;
                                }
                            }
                        }
                    }
                    if !text.is_empty() {
                        let _ = app_handle.emit(&format!("ssh://data/{sid}"), &text);
                        stash_backlog(&app_handle, &sid, &text).await;
                    }
                }
                // 远端把 stderr 也塞进同一条通道时走这里
                ChannelMsg::ExtendedData { data, .. } => {
                    let (text, replies) = zmodem_shell::handle(&app_handle, &sid, &data);
                    if !replies.is_empty() {
                        if let Some(st) = app_handle.try_state::<AppState>() {
                            let w = { st.shells.lock().await.get(&sid).cloned() };
                            if let Some(w) = w {
                                for r in replies {
                                    let _ = w.write_bytes(&r).await;
                                }
                            }
                        }
                    }
                    if !text.is_empty() {
                        let _ = app_handle.emit(&format!("ssh://data/{sid}"), &text);
                        stash_backlog(&app_handle, &sid, &text).await;
                    }
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    exit_reason = format!("远端进程已退出（状态 {exit_status}）");
                    break;
                }
                ChannelMsg::Eof | ChannelMsg::Close => {
                    exit_reason = "远端已关闭连接".into();
                    break;
                }
                _ => {}
            }
        }

        // 会话结束：清理并通知前端
        zmodem_shell::forget(&app_handle, &sid);
        if let Some(st) = app_handle.try_state::<AppState>() {
            st.shells.lock().await.remove(&sid);
        }
        if exit_reason.is_empty() {
            exit_reason = "连接已断开".into();
        }
        let _ = app_handle.emit(&format!("ssh://exit/{sid}"), &exit_reason);
    });

    Ok(session_id)
}

#[tauri::command]
async fn ssh_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    let writer = {
        let shells = state.shells.lock().await;
        shells.get(&session_id).cloned()
    };
    if let Some(writer) = writer {
        return writer.write_bytes(data.as_bytes()).await.map_err(to_msg);
    }
    let local = {
        let map = state.local_shells.lock().await;
        map.get(&session_id).cloned()
    };
    if let Some(sh) = local {
        return sh.write(data.as_bytes());
    }
    Err("会话已经结束".into())
}

#[tauri::command]
async fn ssh_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    let writer = {
        let shells = state.shells.lock().await;
        shells.get(&session_id).cloned()
    };
    if let Some(writer) = writer {
        return writer.resize(cols, rows).await.map_err(to_msg);
    }
    let local = {
        let map = state.local_shells.lock().await;
        map.get(&session_id).cloned()
    };
    if let Some(sh) = local {
        sh.resize(cols, rows);
        return Ok(());
    }
    Err("会话已经结束".into())
}

#[tauri::command]
async fn ssh_close(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    state.backlog.lock().await.remove(&session_id);
    let writer = state.shells.lock().await.remove(&session_id);
    if let Some(w) = writer {
        w.close().await.map_err(to_msg)?;
    }
    if let Some(sh) = state.local_shells.lock().await.remove(&session_id) {
        sh.close();
    }
    Ok(())
}

/// 新开一个本机 PowerShell 标签（ConPTY）。事件名与 SSH 共用 `ssh://data/{sid}`。
#[tauri::command]
async fn local_shell_open(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let sid = next_session_id();
    // 先建 backlog，避免 PowerShell 在读取线程启动后、前端监听前的首批输出丢失
    state
        .backlog
        .lock()
        .await
        .insert(sid.clone(), String::new());
    match local_shell::open(&app, &sid, 120, 32) {
        Ok(shell) => {
            state.local_shells.lock().await.insert(sid.clone(), shell);
            Ok(sid)
        }
        Err(e) => {
            state.backlog.lock().await.remove(&sid);
            Err(e)
        }
    }
}

// ------------------------------------------------------------------ 远程命令

#[derive(Debug, Serialize, Deserialize)]
struct ExecResult {
    stdout: String,
    stderr: String,
    exit_code: Option<i32>,
    /// 是否成功（有些服务器不发 exit-status，此时按"没报错"算）
    success: bool,
}

/// 跑一条一次性命令（前端做"系统信息""磁盘占用"这类小探针用）。
#[tauri::command]
async fn ssh_exec(
    state: State<'_, AppState>,
    host_id: String,
    command: String,
) -> Result<ExecResult, String> {
    let client = ensure_client(&state, &host_id).await?;
    let out = client.exec(&command).await.map_err(to_msg)?;
    Ok(ExecResult {
        stdout: out.stdout_lossy(),
        stderr: out.stderr_lossy(),
        exit_code: out.exit_code.map(|c| c as i32),
        success: out.success(),
    })
}

// ------------------------------------------------------------------ 文件管理

#[tauri::command]
async fn sftp_list(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
) -> Result<Vec<RemoteEntry>, String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    sftp.list(&path).await.map_err(to_msg)
}

#[tauri::command]
async fn sftp_mkdir(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
) -> Result<(), String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    sftp.mkdir(&path).await.map_err(to_msg)
}

#[tauri::command]
async fn sftp_remove(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
    is_dir: bool,
) -> Result<(), String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    if is_dir {
        sftp.remove_dir(&path).await.map_err(to_msg)
    } else {
        sftp.remove_file(&path).await.map_err(to_msg)
    }
}

#[tauri::command]
async fn sftp_rename(
    state: State<'_, AppState>,
    host_id: String,
    from: String,
    to: String,
) -> Result<(), String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    sftp.rename(&from, &to).await.map_err(to_msg)
}

/// 构造一个把进度推给前端的回调。
///
/// 前端监听 `transfer://progress`，payload 里带 hostId 和方向，
/// 多个传输同时进行时靠这两个字段区分。
fn progress_hook(
    app: AppHandle,
    host_id: String,
    direction: &'static str,
) -> nexere_core::ProgressFn {
    Arc::new(move |p: Progress| {
        let _ = app.emit(
            "transfer://progress",
            serde_json::json!({
                "hostId": host_id,
                "direction": direction,
                "transferred": p.transferred,
                "total": p.total,
            }),
        );
    })
}

#[tauri::command]
async fn sftp_upload(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    local: String,
    remote: String,
) -> Result<u64, String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    let hook = progress_hook(app, host_id, "upload");
    upload_file(&sftp, &local, &remote, Some(hook))
        .await
        .map_err(to_msg)
}

#[tauri::command]
async fn sftp_download(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    remote: String,
    local: String,
) -> Result<u64, String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    let hook = progress_hook(app, host_id, "download");
    download_file(&sftp, &remote, &local, Some(hook))
        .await
        .map_err(to_msg)
}

/// 目录传输的进度回调。
///
/// 和单文件不同，这里额外带上 `filesDone/filesTotal`，
/// 前端才能显示 "12/37 个文件 · 45%"。
fn tree_hook(
    app: AppHandle,
    host_id: String,
    direction: &'static str,
    transfer_id: String,
) -> nexere_core::TreeProgressFn {
    Arc::new(move |p: TreeProgress| {
        let _ = app.emit(
            "transfer://tree",
            serde_json::json!({
                "hostId": host_id,
                "transferId": transfer_id,
                "direction": direction,
                "filesDone": p.files_done,
                "filesTotal": p.files_total,
                "bytesDone": p.bytes_done,
                "bytesTotal": p.bytes_total,
            }),
        );
    })
}

/// 上传整个目录。
///
/// 语义与 FileZilla 一致：先把目录结构建好，再逐个文件传；
/// 单个文件失败不中断整体，最后把失败清单一起返回。
#[tauri::command]
async fn sftp_upload_tree(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    local_root: String,
    remote_root: String,
    policy: String,
    transfer_id: String,
) -> Result<serde_json::Value, String> {
    let policy = ConflictPolicy::parse(&policy).ok_or("未知的冲突策略")?;
    let sftp = ensure_sftp(&state, &host_id).await?;
    // 先把目标根目录建出来：upload_tree 只负责它下面的子目录
    let _ = sftp.mkdir(&remote_root).await;
    let hook = tree_hook(app, host_id, "upload", transfer_id);
    let outcome = nexere_core::upload_tree(
        &sftp,
        std::path::Path::new(&local_root),
        &remote_root,
        policy,
        Some(hook),
    )
    .await
    .map_err(to_msg)?;

    Ok(serde_json::json!({
        "files": outcome.files,
        "bytes": outcome.bytes,
        "skipped": outcome.skipped,
        "failed": outcome.failed,
    }))
}

#[tauri::command]
async fn sftp_download_tree(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    remote_root: String,
    local_root: String,
    policy: String,
    transfer_id: String,
) -> Result<serde_json::Value, String> {
    let policy = ConflictPolicy::parse(&policy).ok_or("未知的冲突策略")?;
    let sftp = ensure_sftp(&state, &host_id).await?;
    let hook = tree_hook(app, host_id, "download", transfer_id);
    let outcome = nexere_core::download_tree(
        &sftp,
        &remote_root,
        std::path::Path::new(&local_root),
        policy,
        Some(hook),
    )
    .await
    .map_err(to_msg)?;

    Ok(serde_json::json!({
        "files": outcome.files,
        "bytes": outcome.bytes,
        "skipped": outcome.skipped,
        "failed": outcome.failed,
    }))
}

// ------------------------------------------------------------------ 连接测试

/// 表单里的「测试连接」按钮：新建一条一次性连接，跑 `echo` 后立刻断开。
///
/// 不复用缓存连接，也不写 known_hosts 之外的状态——它只回答"能不能连上"。
#[derive(Debug, Serialize)]
struct TestResult {
    ok: bool,
    ms: u64,
    message: String,
}

fn test_result(started: std::time::Instant, ok: bool, message: impl Into<String>) -> TestResult {
    TestResult {
        ok,
        ms: started.elapsed().as_millis() as u64,
        message: message.into(),
    }
}

/// 表单里的「测试连接」。按主机协议走对应的真实校验：
/// SSH 完整握手+认证+执行 echo；VNC 走完整的 RFB 握手/认证并取 ServerInit；
/// FTP/FTPS 真正登录并取当前目录；Telnet/RDP 探测 TCP 可达；串口检查设备是否存在。
///
/// 直接吃表单里的 `Host`，不需要先存库——新建主机时也能先测通再保存。
#[tauri::command]
async fn host_test(state: State<'_, AppState>, host: Host) -> Result<TestResult, String> {
    // 编辑已有主机时表单里的密码/口令是空的：从库里补回，测试才能真连上；
    // 新建主机没填密码时保持为空，由各协议正常报"缺凭据"。
    let mut host = host;
    {
        let guard = state.vault.lock().await;
        let snapshot: Vec<Host> = guard
            .as_ref()
            .map(|v| v.hosts().to_vec())
            .unwrap_or_default();
        let source = snapshot.iter().find(|h| h.id == host.id);
        merge_host_secrets(&mut host, source, &snapshot);
    }
    let started = std::time::Instant::now();
    match host.protocol {
        nexere_core::Protocol::Ssh | nexere_core::Protocol::Sftp => {
            match SshClient::connect(&host, ConnectOptions::default()).await {
                Ok(client) => {
                    let out = client.exec("echo nexere-ok").await;
                    client.disconnect().await;
                    match out {
                        Ok(o) if o.success() => Ok(test_result(
                            started,
                            true,
                            format!("SSH 连接成功（{} ms）", started.elapsed().as_millis()),
                        )),
                        Ok(o) => Ok(test_result(
                            started,
                            true,
                            format!("SSH 已连接，但命令返回异常：{}", o.stderr_lossy()),
                        )),
                        Err(e) => Ok(test_result(
                            started,
                            true,
                            format!("SSH 已连接（执行命令失败：{e}）"),
                        )),
                    }
                }
                Err(e) => Ok(test_result(started, false, e.to_string())),
            }
        }

        nexere_core::Protocol::Vnc => {
            let password = match &host.auth {
                nexere_core::AuthMethod::Password { password } => password.clone(),
                nexere_core::AuthMethod::Key { .. } => {
                    return Ok(test_result(
                        started,
                        false,
                        "VNC 只支持密码认证，请把这台主机改成密码登录",
                    ))
                }
            };
            // 与 vnc_connect 保持一致：小于 100 的端口是显示号（1 → 5901）
            let port = if host.port < 100 {
                5900 + host.port
            } else {
                host.port
            };
            let fut = nexere_core::VncSession::connect(&host.hostname, port, &password, true);
            match tokio::time::timeout(std::time::Duration::from_secs(20), fut).await {
                Err(_) => Ok(test_result(started, false, "VNC 连接超时（20 秒）")),
                Ok(Err(e)) => Ok(test_result(started, false, format!("VNC 连接失败：{e}"))),
                Ok(Ok(session)) => {
                    let msg = format!(
                        "VNC 连接成功：{}（{} × {}，{} ms）",
                        session.name,
                        session.width,
                        session.height,
                        started.elapsed().as_millis()
                    );
                    session.close().await;
                    Ok(test_result(started, true, msg))
                }
            }
        }

        nexere_core::Protocol::Ftp | nexere_core::Protocol::Ftps => {
            let password = match &host.auth {
                nexere_core::AuthMethod::Password { password } => password.clone(),
                nexere_core::AuthMethod::Key { .. } => {
                    return Ok(test_result(started, false, "FTP 只支持用户名密码认证"))
                }
            };
            let tls = matches!(host.protocol, nexere_core::Protocol::Ftps);
            let port = if host.port == 0 { 21 } else { host.port };
            let hostname = host.hostname.clone();
            let user = host.username.clone();
            let fut = tokio::task::spawn_blocking(move || {
                let client =
                    nexere_core::FtpClient::connect(&hostname, port, &user, &password, tls)?;
                let pwd = client.pwd();
                client.quit();
                pwd
            });
            match tokio::time::timeout(std::time::Duration::from_secs(20), fut).await {
                Err(_) => Ok(test_result(started, false, "FTP 连接超时（20 秒）")),
                Ok(Err(e)) => Ok(test_result(
                    started,
                    false,
                    format!("FTP 连接任务失败：{e}"),
                )),
                Ok(Ok(Err(e))) => Ok(test_result(started, false, format!("FTP 连接失败：{e}"))),
                Ok(Ok(Ok(pwd))) => Ok(test_result(
                    started,
                    true,
                    format!(
                        "{} 登录成功，当前目录 {pwd}（{} ms）",
                        if tls { "FTPS" } else { "FTP" },
                        started.elapsed().as_millis()
                    ),
                )),
            }
        }

        nexere_core::Protocol::Telnet => {
            let port = if host.port == 0 { 23 } else { host.port };
            let addr = format!("{}:{}", host.hostname, port);
            match tokio::time::timeout(
                std::time::Duration::from_secs(8),
                tokio::net::TcpStream::connect(&addr),
            )
            .await
            {
                Err(_) => Ok(test_result(started, false, format!("连接 {addr} 超时"))),
                Ok(Err(e)) => Ok(test_result(
                    started,
                    false,
                    format!("连接 {addr} 失败：{e}"),
                )),
                Ok(Ok(_)) => Ok(test_result(
                    started,
                    true,
                    format!(
                        "Telnet 端口可达：{addr}（{} ms，登录后进入交互终端）",
                        started.elapsed().as_millis()
                    ),
                )),
            }
        }

        nexere_core::Protocol::Rdp => {
            // RDP 的完整握手需要 NLA/CredSSP 与证书确认，打开会话才算真正验证；
            // 这里至少确认端口可达，避免把 RDP 主机误当 SSH 去连 22。
            let port = if host.port == 0 || host.port == 22 {
                3389
            } else {
                host.port
            };
            let addr = format!("{}:{}", host.hostname, port);
            match tokio::time::timeout(
                std::time::Duration::from_secs(8),
                tokio::net::TcpStream::connect(&addr),
            )
            .await
            {
                Err(_) => Ok(test_result(started, false, format!("连接 {addr} 超时"))),
                Ok(Err(e)) => Ok(test_result(
                    started,
                    false,
                    format!("连接 {addr} 失败：{e}"),
                )),
                Ok(Ok(_)) => Ok(test_result(
                    started,
                    true,
                    format!(
                        "RDP 端口可达：{addr}（{} ms，完整登录请打开远程桌面）",
                        started.elapsed().as_millis()
                    ),
                )),
            }
        }

        nexere_core::Protocol::Serial => {
            let baud = if host.port == 0 {
                115_200
            } else {
                host.port as u32
            };
            let spec =
                nexere_core::serial::SerialSpec::for_host(&host.hostname, baud, &host.serial);
            if let Err(e) = spec.validate() {
                return Ok(test_result(started, false, e));
            }
            // 只检查设备是否存在，不打开：打开串口会拉 DTR，很多工控板/单片机
            // 会因此复位，测试连接不该把现场设备重启一遍。
            let ports = nexere_core::serial::list_ports();
            let found = ports
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(&spec.port));
            match found {
                Some(p) => Ok(test_result(
                    started,
                    true,
                    format!("串口设备存在：{}（{}）", spec.summary(), p.detail),
                )),
                None => {
                    let names: Vec<&str> = ports.iter().map(|p| p.name.as_str()).collect();
                    Ok(test_result(
                        started,
                        false,
                        if names.is_empty() {
                            format!("未找到串口 {}（本机没有可用串口）", spec.port)
                        } else {
                            format!("未找到串口 {}（本机可用：{}）", spec.port, names.join("、"))
                        },
                    ))
                }
            }
        }
    }
}

// ------------------------------------------------------------------ 本机文件

/// 本机文件列表。和 SFTP 返回同一个结构，前端一个表格组件通吃。
#[tauri::command]
async fn local_list(path: String) -> Result<Vec<RemoteEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || nexere_core::local::list(&path))
        .await
        .map_err(to_msg)?
        .map_err(to_msg)
}

#[tauri::command]
async fn local_home() -> Result<String, String> {
    Ok(nexere_core::local::home_dir())
}

#[tauri::command]
async fn local_mkdir(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || nexere_core::local::mkdir(&path))
        .await
        .map_err(to_msg)?
        .map_err(to_msg)
}

#[tauri::command]
async fn local_remove(path: String, is_dir: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || nexere_core::local::remove(&path, is_dir))
        .await
        .map_err(to_msg)?
        .map_err(to_msg)
}

#[tauri::command]
async fn local_rename(from: String, to: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || nexere_core::local::rename(&from, &to))
        .await
        .map_err(to_msg)?
        .map_err(to_msg)
}

#[tauri::command]
async fn local_copy(from: String, to: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || nexere_core::local::copy(&from, &to))
        .await
        .map_err(to_msg)?
        .map_err(to_msg)
}

/// 本机路径拼接 / 父目录，交给后端算，避免前端同时处理 Windows 与 POSIX 分隔符。
#[tauri::command]
fn local_join(base: String, name: String) -> String {
    nexere_core::local::join(&base, &name)
}

#[tauri::command]
fn local_parent(path: String) -> String {
    nexere_core::local::parent(&path)
}

/// 本机下载目录：`~/Downloads`，不存在则创建；创建失败退回主目录。
///
/// 传输完成后的“落点 + 打开文件夹”用它；不要在前端拼 `~/Downloads`，
/// 主目录可能被 OneDrive 重定向（Windows）或自定义。
#[tauri::command]
async fn local_downloads() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(nexere_core::local::downloads_dir)
        .await
        .map_err(to_msg)?
        .map_err(to_msg)
}

/// 在系统文件管理器里显示本机路径：文件 → 打开所在文件夹并选中它；目录 → 直接打开。
///
/// 为什么目录不直接调 `reveal_item_in_dir`：它在 Windows 上只会打开父目录并把该目录
/// “选中”，不会进入；用户点“打开文件夹”期待的是进入 Downloads 本身。所以目录走
/// `open_path`，文件才用 reveal（资源管理器选中该文件）。
fn reveal_local(path: &str) -> Result<(), String> {
    let p = commands_extra::expand_local_path(path);
    if !p.exists() {
        return Err(format!("路径不存在：{}", p.display()));
    }
    if p.is_dir() {
        tauri_plugin_opener::open_path(&p, None::<&str>).map_err(|e| format!("无法打开文件夹：{e}"))
    } else {
        tauri_plugin_opener::reveal_item_in_dir(&p).map_err(|e| format!("无法打开所在文件夹：{e}"))
    }
}

/// 打开本机文件/文件夹。路径不存在或打开失败都返回中文可读错误。
#[tauri::command]
async fn local_reveal(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || reveal_local(&path))
        .await
        .map_err(to_msg)?
}

#[cfg(test)]
mod local_file_tests {
    use super::*;

    #[test]
    fn reveal_missing_path_reports_chinese_error_with_path() {
        let p = std::env::temp_dir().join(format!("nexere-missing-{}", std::process::id()));
        let err = reveal_local(p.to_string_lossy().as_ref()).unwrap_err();
        assert!(err.starts_with("路径不存在："), "{err}");
        assert!(err.contains("nexere-missing-"), "错误里要带路径：{err}");
    }

    #[test]
    fn reveal_expands_tilde_before_checking_existence() {
        let p = format!("~/nexere-definitely-missing-{}", std::process::id());
        let err = reveal_local(&p).unwrap_err();
        assert!(err.starts_with("路径不存在："), "{err}");
        assert!(!err.contains('~'), "波浪号应已展开成主目录：{err}");
    }
}

// ------------------------------------------------------------------ 远端复制

#[tauri::command]
async fn sftp_copy(
    state: State<'_, AppState>,
    host_id: String,
    from: String,
    to: String,
) -> Result<(), String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    sftp.copy_path(&from, &to).await.map_err(to_msg)
}

// ------------------------------------------------------------------ 入口

/// 把主窗口捞回来：显示 → 去最小化 → 抢焦点。
///
/// 三步都要做。只 show 的话，窗口在最小化状态下仍然是"不可见"；
/// 不 set_focus 的话，Linux 上窗口会出现在底下。
fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 只允许一个实例：第二次启动只负责把已有窗口叫回前台，然后退出。
    if !single_instance::acquire() {
        return;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(AppState::default())
        .manage(market::MarketState::default())
        .manage(ops::OpsState::default())
        .manage(rdp::RdpState::default())
        .manage(serial::SerialState::default())
        .manage(telnet::TelnetState::default())
        .manage(pro::ProState::new())
        .manage(zmodem_shell::ZmodemState::new())
        .manage(std::sync::Arc::new(ext::InspectState::default()))
        .setup(|app| {
            // 监听后续启动的实例发来的“显示主窗口”通知。
            let handle = app.handle().clone();
            single_instance::watch(move || show_main(&handle));

            // 限速是全局静态量，进程一起来就得按上次的设置生效
            let s = ext::load_ui_settings();
            nexere_core::transfer::set_rate_limit(s.rate_limit_kbps * 1024);
            nexere_core::ssh::set_x11_display(if s.x11_forward {
                Some(s.x11_display.clone())
            } else {
                None
            });

            // 托盘：常驻的运维工具关掉窗口就退出很难用，
            // 所以默认"关闭 = 收进托盘"，需要真退出走托盘菜单。
            let show_item = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出 Nexere", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &quit_item])?;
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("Nexere")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "quit" => app.exit(0),
                    "show" => show_main(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = ev
                    {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            // 托盘建不起来不能拖垮启动：某些 Linux 桌面缺 appindicator 时会失败，
            // 这时退化成"关闭即退出"才是可用的（否则窗口一隐藏就再也叫不回来）。
            let tray_ok = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            match tray.build(app) {
                Ok(_) => tray_ok.store(true, std::sync::atomic::Ordering::Relaxed),
                Err(e) => eprintln!("[tray] 托盘创建失败，关闭窗口将直接退出：{e}"),
            }

            if let Some(win) = app.get_webview_window("main") {
                let w = win.clone();
                let ok = tray_ok.clone();
                win.on_window_event(move |e| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                        // 每次现读配置：用户可能刚在设置里把这个开关关了。
                        // 托盘没建起来时不隐藏——隐藏了就真找不回来了。
                        if ext::load_ui_settings().close_to_tray
                            && ok.load(std::sync::atomic::Ordering::Relaxed)
                        {
                            api.prevent_close();
                            let _ = w.hide();
                        }
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            pro::audit_append,
            pro::audit_tail,
            pro::audit_export,
            pro::audit_clear,
            pro::live_metrics,
            pro::find_paths,
            pro::archive_create,
            pro::archive_extract,
            pro::set_attrs,
            pro::bookmarks_get,
            pro::bookmarks_set,
            pro::check_update,
            pro::apply_update,
            pro::ai_suggest,
            pro::sync_push,
            pro::sync_pull,
            pro::sync_s3_push,
            pro::sync_s3_pull,
            pro::sync_folder_push,
            pro::sync_folder_pull,
            pro::secret_get,
            pro::secret_set,
            pro::file_to_b64,
            pro::b64_to_file,
            rdp::rdp_open,
            rdp::rdp_take_frame,
            rdp::rdp_input,
            rdp::rdp_close,
            rdp::rdp_layout,
            rdp::rdp_resize,
            rdp::rdp_trust_fingerprint,
            rdp::rdp_known_hosts,
            rdp::rdp_forget_host,
            remote::remote_share_start,
            remote::remote_share_approval,
            remote::remote_share_stop,
            remote::remote_connect,
            remote::remote_disconnect,
            remote::remote_send_input,
            remote::remote_send_files,
            remote::remote_share_send_files,
            remote::remote_pick_files,
            zmodem_upload_pick,
            remote::remote_save_capture,
            remote::remote_status,
            has_vault,
            create_vault,
            unlock_vault,
            lock_vault,
            list_hosts,
            add_host,
            update_host,
            remove_host,
            ssh_connect,
            local_shell_open,
            shell_backlog,
            ssh_write,
            ssh_resize,
            ssh_close,
            ssh_exec,
            sftp_list,
            sftp_mkdir,
            sftp_remove,
            sftp_rename,
            sftp_upload,
            sftp_download,
            sftp_copy,
            sftp_upload_tree,
            sftp_download_tree,
            host_test,
            local_list,
            local_home,
            local_mkdir,
            local_remove,
            local_rename,
            local_copy,
            local_join,
            local_parent,
            local_downloads,
            local_reveal,
            clipboard::clipboard_read,
            clipboard::clipboard_write,
            vnc_connect,
            vnc_poll,
            vnc_key,
            vnc_pointer,
            vnc_cut_text,
            vnc_request_clipboard,
            vnc_close,
            ftp_connect,
            ftp_list,
            ftp_mkdir,
            ftp_remove,
            ftp_rename,
            ftp_upload,
            ftp_download,
            ftp_close,
            import_ssh_config,
            local_preview,
            local_save_text,
            remote_preview,
            remote_save_text,
            market::market_apps,
            market::market_probe,
            market::market_install,
            market::market_job_ctl,
            market::market_bind_pid,
            market::market_launch,
            market::market_close,
            market::market_stop,
            ops::batch_exec,
            ops::batch_cancel,
            ops::sys_metrics,
            ops::tunnel_start,
            ops::tunnel_list,
            ops::tunnel_stop,
            ops::ssh_keygen,
            ops::ssh_push_key,
            ops::vault_export,
            ops::vault_import,
            ext::settings_get,
            ext::settings_set,
            ext::inspect_start,
            ext::inspect_stop,
            ext::inspect_jobs,
            ext::inspect_history,
            ext::log_aggregate,
            ext::autostart_get,
            ext::autostart_set,
            serial::serial_list,
            serial::serial_open,
            serial::serial_write,
            serial::serial_config,
            serial::serial_close,
            serial::serial_info,
            telnet::telnet_connect,
            telnet::telnet_write,
            telnet::telnet_resize,
            telnet::telnet_close,
        ])
        .run(tauri::generate_context!())
        .expect("启动 Nexere 失败");
}
