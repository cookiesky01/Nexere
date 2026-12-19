//! 远程协助：把 `nexere-remote` 的屏幕共享/连接能力接到 Tauri 命令与事件上。
//!
//! 安全约束：
//! - 共享默认不允许对方输入，必须由本机用户显式打开；
//! - 锁库/导入凭据库会同时停止共享与连接（`stop_all`），避免锁屏后屏幕还被看着；
//! - 连接码只在本机界面展示，日志与报错不打印连接码。

use base64::Engine;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use nexere_remote::{
    connect_with_options, start_share, ConnectOptions, Controller, InputEvent, RelayConfig,
    RemoteEvent, ShareConfig, ShareEvent, ShareInfo,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::AppState;

const SHARE_EVENT: &str = "remote://share-event";
const CLIENT_EVENT: &str = "remote://client-event";

/// 给前端的共享信息（camelCase，避免前端两套命名）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareInfoView {
    pub host: String,
    pub port: u16,
    pub auth_code: String,
    pub code_string: String,
    pub allow_input: bool,
    pub allow_clipboard: bool,
    pub max_fps: u32,
    pub relay: bool,
    pub relay_host: Option<String>,
    pub relay_port: Option<u16>,
}

impl From<ShareInfo> for ShareInfoView {
    fn from(i: ShareInfo) -> Self {
        Self {
            host: i.host,
            port: i.port,
            auth_code: i.auth_code,
            code_string: i.code_string,
            allow_input: i.allow_input,
            allow_clipboard: i.allow_clipboard,
            max_fps: i.max_fps,
            relay: i.relay,
            relay_host: i.relay_host,
            relay_port: i.relay_port,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SharePayload {
    Connected {
        peer: String,
    },
    Disconnected {
        reason: String,
    },
    CodeChanged {
        info: ShareInfoView,
    },
    Error {
        message: String,
    },
    File {
        id: u32,
        name: String,
        direction: String,
        transferred: u64,
        total: u64,
        path: Option<String>,
        done: bool,
        error: Option<String>,
    },
    ApprovalRequest {
        peer: String,
    },
}

impl From<ShareEvent> for SharePayload {
    fn from(ev: ShareEvent) -> Self {
        match ev {
            ShareEvent::Connected { peer } => SharePayload::Connected { peer },
            ShareEvent::ApprovalRequest { peer } => SharePayload::ApprovalRequest { peer },
            ShareEvent::Disconnected { reason } => SharePayload::Disconnected { reason },
            ShareEvent::CodeChanged { info } => SharePayload::CodeChanged { info: info.into() },
            ShareEvent::Error { message } => SharePayload::Error { message },
            ShareEvent::File {
                id,
                name,
                direction,
                transferred,
                total,
                path,
                done,
                error,
            } => SharePayload::File {
                id,
                name,
                direction,
                transferred,
                total,
                path,
                done,
                error,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ClientPayload {
    /// PNG 以 base64 传输，前端直接拼 `data:image/png;base64,`。
    Frame {
        width: u32,
        height: u32,
        png: String,
    },
    Disconnected {
        reason: String,
    },
    Error {
        message: String,
    },
    File {
        id: u32,
        name: String,
        direction: String,
        transferred: u64,
        total: u64,
        path: Option<String>,
        done: bool,
        error: Option<String>,
    },
}

impl From<RemoteEvent> for ClientPayload {
    fn from(ev: RemoteEvent) -> Self {
        match ev {
            RemoteEvent::Frame { width, height, png } => ClientPayload::Frame {
                width,
                height,
                png: base64::engine::general_purpose::STANDARD.encode(png),
            },
            RemoteEvent::Disconnected { reason } => ClientPayload::Disconnected { reason },
            RemoteEvent::Error { message } => ClientPayload::Error { message },
            RemoteEvent::File {
                id,
                name,
                direction,
                transferred,
                total,
                path,
                done,
                error,
            } => ClientPayload::File {
                id,
                name,
                direction,
                transferred,
                total,
                path,
                done,
                error,
            },
        }
    }
}

/// 停止当前共享与控制端连接（锁库/导入时也要调用）。
pub(crate) async fn stop_all(state: &AppState) {
    let _guard = state.remote_connect_lock.lock().await;
    let share = state.remote_share.lock().await.take();
    if let Some(mut share) = share {
        let _ = tokio::task::spawn_blocking(move || share.shutdown()).await;
    }
    let controller = state.remote_controller.lock().await.take();
    if let Some(mut controller) = controller {
        let _ = tokio::task::spawn_blocking(move || controller.stop()).await;
    }
}

async fn stop_share(state: &State<'_, AppState>) {
    let share = state.remote_share.lock().await.take();
    if let Some(mut share) = share {
        let _ = tokio::task::spawn_blocking(move || share.shutdown()).await;
    }
}

async fn stop_controller(state: &State<'_, AppState>) {
    let controller = state.remote_controller.lock().await.take();
    if let Some(mut controller) = controller {
        let _ = tokio::task::spawn_blocking(move || controller.stop()).await;
    }
}

/// 开始共享本机屏幕。`allow_input=false` 时对方只能看，不能操作鼠标键盘。
/// 参数与前端 invoke 的字段一一对应，拆分结构体会破坏调用约定。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn remote_share_start<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    allow_input: bool,
    allow_clipboard: bool,
    max_fps: u32,
    relay_addr: String,
    scale_percent: u32,
    require_approval: bool,
    max_kbps: u32,
    allow_audio: Option<bool>,
) -> Result<ShareInfoView, String> {
    let relay = parse_relay_addr(&relay_addr)?;
    stop_share(&state).await;
    let app_cb = app.clone();
    let config = ShareConfig {
        bind: "0.0.0.0:0".into(),
        advertise_host: None,
        allow_input,
        allow_clipboard,
        max_fps,
        scale_percent: scale_percent.clamp(25, 100),
        require_approval,
        max_kbps,
        allow_audio: allow_audio.unwrap_or(false),
        receive_dir: None,
        relay,
    };
    let handle = tokio::task::spawn_blocking(move || {
        start_share(config, move |ev| {
            let _ = app_cb.emit(SHARE_EVENT, SharePayload::from(ev));
        })
    })
    .await
    .map_err(|e| format!("启动共享任务失败：{e}"))?
    .map_err(|e| e.to_string())?;
    let info = ShareInfoView::from(handle.info.clone());
    *state.remote_share.lock().await = Some(handle);
    Ok(info)
}

/// 解析界面填写的自建中继地址（可留空表示直连；支持 host:port 与 [IPv6]:port）。
fn parse_relay_addr(input: &str) -> Result<Option<RelayConfig>, String> {
    let text = input.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (host, port_text) = text
        .rsplit_once(':')
        .ok_or_else(|| "中继地址格式应为 host:port，例如 relay.example.com:7443".to_string())?;
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return Err("中继地址缺少主机名".into());
    }
    let port: u16 = port_text
        .trim()
        .parse()
        .map_err(|_| "中继端口必须是 1-65535 的数字".to_string())?;
    if port == 0 {
        return Err("中继端口必须是 1-65535 的数字".into());
    }
    Ok(Some(RelayConfig {
        host: host.to_string(),
        port,
    }))
}

/// 允许或拒绝正在等待本机确认的连接请求。
#[tauri::command]
pub async fn remote_share_approval(
    state: State<'_, AppState>,
    approve: bool,
) -> Result<(), String> {
    let guard = state.remote_share.lock().await;
    match guard.as_ref() {
        Some(handle) if handle.respond_approval(approve) => Ok(()),
        _ => Err("当前没有等待确认的连接请求".into()),
    }
}

/// 停止共享本机屏幕。
#[tauri::command]
pub async fn remote_share_stop(state: State<'_, AppState>) -> Result<(), String> {
    stop_share(&state).await;
    Ok(())
}

/// 用连接码连接另一台电脑。握手最多 10 秒，放到阻塞线程池避免卡住运行时。
#[tauri::command]
pub async fn remote_connect<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    code: String,
    clipboard_sync: bool,
    play_audio: Option<bool>,
) -> Result<(), String> {
    let _guard = state.remote_connect_lock.lock().await;
    stop_controller(&state).await;
    let app_cb = app.clone();
    let controller: Controller = tokio::task::spawn_blocking(move || {
        connect_with_options(
            &code,
            ConnectOptions {
                play_audio: play_audio.unwrap_or(false),
                clipboard_sync,
                receive_dir: None,
            },
            move |ev| {
                let _ = app_cb.emit(CLIENT_EVENT, ClientPayload::from(ev));
            },
        )
    })
    .await
    .map_err(|e| format!("连接任务失败：{e}"))?
    .map_err(|e| e.to_string())?;
    *state.remote_controller.lock().await = Some(controller);
    Ok(())
}

/// 断开当前远程画面连接（不影响本机共享）。
#[tauri::command]
pub async fn remote_disconnect(state: State<'_, AppState>) -> Result<(), String> {
    let _guard = state.remote_connect_lock.lock().await;
    stop_controller(&state).await;
    Ok(())
}

/// 把鼠标/键盘事件发给被控端。
#[tauri::command]
pub async fn remote_send_input(
    state: State<'_, AppState>,
    event: InputEvent,
) -> Result<(), String> {
    let controller = state.remote_controller.lock().await;
    let Some(controller) = controller.as_ref() else {
        return Err("尚未连接远程桌面".into());
    };
    controller.send_input(&event).map_err(|e| e.to_string())
}

/// 把本机文件/文件夹发给被控端（控制端方向）。
#[tauri::command]
pub async fn remote_send_files(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<(), String> {
    let controller = state.remote_controller.lock().await;
    let Some(controller) = controller.as_ref() else {
        return Err("尚未连接远程桌面".into());
    };
    controller.send_files(paths).map_err(|e| e.to_string())
}

/// 把被控端本机文件/文件夹发给已连接的控制端。
#[tauri::command]
pub async fn remote_share_send_files(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<(), String> {
    let share = state.remote_share.lock().await;
    let Some(share) = share.as_ref() else {
        return Err("尚未开启屏幕共享".into());
    };
    share.send_files(paths).map_err(|e| e.to_string())
}

/// 打开系统文件/文件夹选择器，返回要发送的本地路径（仅选择，不读取文件内容）。
#[tauri::command]
pub async fn remote_pick_files<R: tauri::Runtime>(
    app: AppHandle<R>,
    folders: bool,
    title: String,
) -> Result<Vec<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tokio::task::spawn_blocking(move || -> Result<Vec<String>, String> {
        let dialog = app.dialog().file().set_title(title);
        let picked = if folders {
            dialog.blocking_pick_folders()
        } else {
            dialog.blocking_pick_files()
        };
        Ok(picked
            .unwrap_or_default()
            .into_iter()
            .filter_map(|path| path.into_path().ok())
            .map(|path| path.to_string_lossy().into_owned())
            .collect())
    })
    .await
    .map_err(|e| format!("打开文件选择器失败：{e}"))?
}

/// 当前是否有共享或连接（用于界面重新打开时恢复状态；目前界面离开即停止）。
fn save_capture_bytes(dir: &Path, bytes: &[u8], ext: &str) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("没有可保存的内容".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("创建保存目录失败：{e}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for n in 0..1000u32 {
        let name = if n == 0 {
            format!("远程协助-{stamp}.{ext}")
        } else {
            format!("远程协助-{stamp}-{n}.{ext}")
        };
        let path = dir.join(name);
        if path.exists() {
            continue;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("写入失败：{e}"))?;
        return Ok(path.to_string_lossy().to_string());
    }
    Err("无法生成唯一的保存文件名".into())
}

/// 保存远程会话截图（PNG）或录制文件（WebM）到下载目录的 NexereRemote 子目录。
#[tauri::command]
pub async fn remote_save_capture(data: String, kind: String) -> Result<String, String> {
    let ext = match kind.as_str() {
        "screenshot" => "png",
        "recording" => "webm",
        _ => return Err("不支持的保存类型".into()),
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| "保存数据格式不正确".to_string())?;
    let base = tauri::async_runtime::spawn_blocking(nexere_core::local::downloads_dir)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let dir = PathBuf::from(base).join("NexereRemote");
    tauri::async_runtime::spawn_blocking(move || save_capture_bytes(&dir, &bytes, ext))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn remote_status(
    state: State<'_, AppState>,
) -> Result<(Option<ShareInfoView>, bool), String> {
    let share = state.remote_share.lock().await;
    let info = share
        .as_ref()
        .map(|h| ShareInfoView::from(h.current_info()));
    let connected = state.remote_controller.lock().await.is_some();
    Ok((info, connected))
}

#[cfg(test)]
mod tests {
    #[test]
    fn save_capture_writes_unique_files() {
        let dir = std::env::temp_dir().join(format!(
            "nexere-capture-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let a = super::save_capture_bytes(&dir, b"one", "png").expect("first");
        let b = super::save_capture_bytes(&dir, b"two", "png").expect("second");
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        assert_eq!(std::fs::read(&b).unwrap(), b"two");
        let empty = super::save_capture_bytes(&dir, b"", "png");
        assert!(empty.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn share_payload_is_camel_case_and_tagged() {
        let payload = SharePayload::CodeChanged {
            info: ShareInfoView {
                host: "192.168.1.20".into(),
                port: 53210,
                auth_code: "ABCD-EFGH".into(),
                code_string: "NXR1-app".into(),
                allow_input: true,
                allow_clipboard: true,
                max_fps: 8,
                relay: true,
                relay_host: Some("relay.example.com".into()),
                relay_port: Some(7443),
            },
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["kind"], "code_changed");
        assert_eq!(json["info"]["codeString"], "NXR1-app");
        assert_eq!(json["info"]["allowInput"], true);
        assert!(json["info"].get("code_string").is_none());
    }

    #[test]
    fn parses_relay_address_and_rejects_bad_values() {
        assert!(parse_relay_addr("").unwrap().is_none());
        let relay = parse_relay_addr(" relay.example.com:7443 ").unwrap().unwrap();
        assert_eq!(relay.host, "relay.example.com");
        assert_eq!(relay.port, 7443);
        let relay = parse_relay_addr("[2001:db8::1]:7443").unwrap().unwrap();
        assert_eq!(relay.host, "2001:db8::1");
        assert!(parse_relay_addr("relay.example.com").is_err());
        assert!(parse_relay_addr("relay.example.com:0").is_err());
        assert!(parse_relay_addr("relay.example.com:abc").is_err());
    }

    #[test]
    fn client_frame_payload_encodes_png_as_base64() {
        let payload = ClientPayload::from(RemoteEvent::Frame {
            width: 2,
            height: 3,
            png: b"\x89PNG".to_vec(),
        });
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["kind"], "frame");
        assert_eq!(json["width"], 2);
        assert_eq!(json["height"], 3);
        assert_eq!(json["png"], "iVBORw==");
    }

    /// 通过真实的 Tauri 命令层完成一次「本机共享 -> 连接 -> 收到真实屏幕帧 -> 发送输入 -> 断开」。
    ///
    /// 用 MockRuntime 是为了在没有可用 GUI 会话时也能验证命令名、参数反序列化与事件负载；
    /// 屏幕采集与输入注入仍然是真实实现（与 `crates/nexere-remote` 的 E2E 一致）。
    #[test]
    fn remote_commands_round_trip_with_real_capture() {
        use std::time::{Duration, Instant};
        use tauri::ipc::{CallbackFn, InvokeBody};
        use tauri::test::{get_ipc_response, mock_builder, MockRuntime};
        use tauri::Listener;

        fn invoke(
            webview: &tauri::WebviewWindow<MockRuntime>,
            cmd: &str,
            body: serde_json::Value,
        ) -> Result<serde_json::Value, serde_json::Value> {
            get_ipc_response(
                webview,
                tauri::webview::InvokeRequest {
                    cmd: cmd.into(),
                    callback: CallbackFn(0),
                    error: CallbackFn(1),
                    url: "http://tauri.localhost".parse().unwrap(),
                    body: InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_string(),
                },
            )
            .map(|body| body.deserialize::<serde_json::Value>().unwrap())
        }

        let app = mock_builder()
            .manage(AppState::default())
            .invoke_handler(tauri::generate_handler![
                remote_share_start,
                remote_share_approval,
                remote_share_stop,
                remote_connect,
                remote_disconnect,
                remote_send_input,
                remote_send_files,
                remote_share_send_files,
                remote_pick_files,
                remote_save_capture,
                remote_status
            ])
            .build(tauri::generate_context!())
            .expect("mock app");
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("mock webview");

        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let share_tx = tx.clone();
        app.listen("remote://share-event", move |e| {
            let _ = share_tx.send(e.payload().to_string());
        });
        let client_tx = tx.clone();
        app.listen("remote://client-event", move |e| {
            let _ = client_tx.send(e.payload().to_string());
        });

        let info = invoke(
            &webview,
            "remote_share_start",
            serde_json::json!({ "allowInput": false, "allowClipboard": false, "maxFps": 4, "relayAddr": "", "scalePercent": 75, "requireApproval": false, "maxKbps": 0 }),
        )
        .expect("share start");
        assert_eq!(info["allowInput"], false);
        assert_eq!(info["allowClipboard"], false);
        let code = info["codeString"].as_str().expect("code").to_string();
        assert!(code.starts_with("NXR1-"));

        let status = invoke(&webview, "remote_status", serde_json::json!({})).expect("status");
        assert!(status[0].is_object());
        assert_eq!(status[1], false);

        invoke(
            &webview,
            "remote_connect",
            serde_json::json!({ "code": code, "clipboardSync": false }),
        )
        .expect("connect");

        let status = invoke(&webview, "remote_status", serde_json::json!({})).expect("status");
        assert_eq!(status[1], true);

        let mut saw_connected = false;
        let mut saw_frame = false;
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline && !(saw_connected && saw_frame) {
            if let Ok(raw) = rx.recv_timeout(Duration::from_millis(200)) {
                let v: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
                match v["kind"].as_str() {
                    Some("connected") => saw_connected = true,
                    Some("frame") => {
                        assert!(v["width"].as_u64().unwrap_or(0) > 0);
                        assert!(v["height"].as_u64().unwrap_or(0) > 0);
                        assert!(!v["png"].as_str().unwrap_or_default().is_empty());
                        saw_frame = true;
                    }
                    _ => {}
                }
            }
        }
        assert!(saw_connected, "本机共享应收到对方已连接事件");
        assert!(saw_frame, "控制端应收到真实屏幕帧");

        // 连接码格式与前端 InputEvent 序列化保持一致；只移动 1 个像素附近，避免影响桌面操作。
        invoke(
            &webview,
            "remote_send_input",
            serde_json::json!({ "event": { "type": "mouse_move", "x": 32768, "y": 32768 } }),
        )
        .expect("send input");

        invoke(&webview, "remote_disconnect", serde_json::json!({})).expect("disconnect");
        invoke(&webview, "remote_share_stop", serde_json::json!({})).expect("share stop");

        let status = invoke(&webview, "remote_status", serde_json::json!({})).expect("status");
        assert!(status[0].is_null());
        assert_eq!(status[1], false);
    }
}
