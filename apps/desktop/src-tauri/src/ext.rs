//! 0.6 补齐的运维能力：定时巡检、多机日志聚合、服务端偏好。
//!
//! 和 `ops.rs` 分开的理由：那里面是"用户点一下、跑一次"的动作，
//! 这里的巡检是**常驻**的后台循环，状态生命周期不一样，
//! 混在一起会让 `OpsState` 变得越来越难说清。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::{ensure_client, host_of, to_msg, AppState};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------- 服务端偏好

/// 需要后端知道的那几个开关。
///
/// 为什么不全放 localStorage：限速要作用在 Rust 的传输循环里，
/// 托盘/自启要调操作系统的接口，这些前端存了也用不上。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiSettings {
    /// 传输限速，单位 KB/s；0 表示不限
    pub rate_limit_kbps: u64,
    /// 点关闭按钮时收进托盘而不是退出
    pub close_to_tray: bool,
    /// 复制后多少秒自动清空剪贴板；0 表示不清空
    pub clipboard_clear_secs: u64,
    /// RDP 会话是否同步剪贴板（CLIPRDR 通道）
    pub rdp_clipboard: bool,
    /// RDP 会话是否播放远端音频（rdpsnd 通道）
    pub rdp_audio: bool,
    /// SSH 终端是否请求 X11 转发（需要本机运行 X 服务器）
    pub x11_forward: bool,
    /// 本机 X 服务器显示地址，如 `127.0.0.1:0`（TCP 6000）或 `:0`
    pub x11_display: String,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            rate_limit_kbps: 0,
            close_to_tray: true,
            clipboard_clear_secs: 0,
            rdp_clipboard: true,
            rdp_audio: true,
            x11_forward: false,
            x11_display: "127.0.0.1:0".into(),
        }
    }
}

fn settings_path() -> PathBuf {
    nexere_core::config_dir().join("ui-settings.json")
}

/// 读偏好。文件坏了就当默认值，绝不因为配置读不出来拖垮启动。
pub fn load_ui_settings() -> UiSettings {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_ui_settings(s: &UiSettings) -> Result<(), String> {
    let p = settings_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&p, text).map_err(|e| format!("写入 {} 失败：{e}", p.display()))
}

fn apply_server_settings(s: &UiSettings) {
    nexere_core::transfer::set_rate_limit(s.rate_limit_kbps * 1024);
    nexere_core::ssh::set_x11_display(if s.x11_forward {
        Some(s.x11_display.clone())
    } else {
        None
    });
}

#[tauri::command]
pub fn settings_get() -> UiSettings {
    let s = load_ui_settings();
    // 进程刚起来时限速还没落到静态变量上，这里顺手同步一次
    apply_server_settings(&s);
    s
}

#[tauri::command]
pub fn settings_set(settings: UiSettings) -> Result<(), String> {
    save_ui_settings(&settings)?;
    apply_server_settings(&settings);
    Ok(())
}

// ---------------------------------------------------------------- 开机自启

/// 当前是否已加入开机自启。
#[tauri::command]
pub fn autostart_get(app: AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
pub fn autostart_set(app: AppHandle, enabled: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let al = app.autolaunch();
    if enabled {
        al.enable().map_err(|e| format!("开启自启失败：{e}"))
    } else {
        al.disable().map_err(|e| format!("关闭自启失败：{e}"))
    }
}

// ---------------------------------------------------------------- 定时巡检

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectHost {
    pub host_id: String,
    pub name: String,
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub ms: u64,
    pub error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectRun {
    pub id: String,
    pub at: u64,
    pub command: String,
    pub items: Vec<InspectHost>,
}

/// 取巡检状态。
///
/// 托管成 `Arc<InspectState>` 而不是裸结构体：`State<'_, T>` 借用 `AppHandle`，
/// 在 async 命令里跨 await 用时生命周期很难过借用检查，先 clone 一个 Arc 出去最省事。
fn inspect_state(app: &AppHandle) -> Arc<InspectState> {
    app.state::<Arc<InspectState>>().inner().clone()
}

/// 巡检的运行时状态：跑着的任务 + 最近若干轮结果。
#[derive(Default)]
pub struct InspectState {
    /// job_id -> 取消标志。
    /// 用标准库 Mutex 而不是 tokio 的：临界区只有哈希表的一次增删，
    /// 而且这些方法里有几个要在不跨 await 的上下文里调用。
    jobs: std::sync::Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// 最近 30 轮，新的在前。用标准库 Mutex：锁里只做 push/truncate，不跨 await
    runs: std::sync::Mutex<Vec<InspectRun>>,
}

impl InspectState {
    /// 取消全部巡检任务（锁库/导入凭据库时调用）。
    ///
    /// 只置标志不摘表：任务自己在退出时摘除，和 `inspect_stop` 语义一致。
    /// 否则锁库后后台仍按 every_secs 持续重试失败轮次，甚至继续发事件。
    pub fn cancel_all(&self) {
        let jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        for flag in jobs.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// 起一个巡检任务：每隔 `every_secs` 秒把所有主机跑一遍同一命令。
///
/// 结果通过 `inspect://run` 事件推送，同时留在历史里，
/// 前端刷新页面也能把之前的轮次捞回来。
#[tauri::command]
pub async fn inspect_start(
    app: AppHandle,
    host_ids: Vec<String>,
    command: String,
    every_secs: u64,
) -> Result<String, String> {
    if host_ids.is_empty() {
        return Err("至少选一台主机".into());
    }
    if command.trim().is_empty() {
        return Err("命令不能为空".into());
    }
    // 最小 15 秒：再短就不是"巡检"而是压测了
    let every = every_secs.clamp(15, 86_400);
    let id = format!("i{}", now_ms());
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let st = inspect_state(&app);
        let mut jobs = st.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.insert(id.clone(), cancel.clone());
        drop(jobs);
    }

    let id_for_task = id.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            if cancel.load(Ordering::Relaxed) {
                break;
            }

            let mut items = Vec::with_capacity(host_ids.len());
            for hid in &host_ids {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let started = std::time::Instant::now();
                // 主机名单独取：连接失败时前端也要知道是哪台机器
                let name = {
                    let st = app.state::<AppState>();
                    host_of(&st, hid)
                        .await
                        .map(|h| h.name)
                        .unwrap_or_else(|_| hid.clone())
                };
                let res = async {
                    let st = app.state::<AppState>();
                    let client = ensure_client(&st, hid).await?;
                    let out = client
                        .exec_timeout(&command, Duration::from_secs(60))
                        .await
                        .map_err(to_msg)?;
                    Ok::<_, String>((
                        out.stdout_lossy(),
                        out.stderr_lossy(),
                        out.exit_code.map(|c| c as i32),
                        out.success(),
                    ))
                }
                .await;

                let ms = started.elapsed().as_millis() as u64;
                items.push(match res {
                    Ok((o, e, code, ok)) => InspectHost {
                        host_id: hid.clone(),
                        name,
                        ok,
                        exit_code: code,
                        stdout: o,
                        stderr: e,
                        ms,
                        error: None,
                    },
                    Err(e) => InspectHost {
                        host_id: hid.clone(),
                        name,
                        ok: false,
                        exit_code: None,
                        stdout: String::new(),
                        stderr: String::new(),
                        ms,
                        error: Some(e),
                    },
                });
            }
            // 停止后不再发布在途这一轮的结果，避免前端新任务收到旧数据
            if cancel.load(Ordering::Relaxed) {
                break;
            }

            let run = InspectRun {
                id: format!("{id_for_task}-{}", now_ms()),
                at: now_ms(),
                command: command.clone(),
                items,
            };
            {
                let st = inspect_state(&app);
                let mut hist = st.runs.lock().unwrap_or_else(|e| e.into_inner());
                hist.insert(0, run.clone());
                hist.truncate(30);
                drop(hist);
            }
            let _ = app.emit("inspect://run", &run);

            // 分段睡，保证点"停止"能立刻生效而不是等满一轮
            let deadline = tokio::time::Instant::now() + Duration::from_secs(every);
            while tokio::time::Instant::now() < deadline {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            if cancel.load(Ordering::Relaxed) {
                break;
            }
        }

        // 任务退出时自己摘掉句柄，避免 jobs 表越积越大
        let st = inspect_state(&app);
        let mut jobs = st.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.remove(&id_for_task);
        drop(jobs);
    });

    Ok(id)
}

#[tauri::command]
pub fn inspect_stop(app: AppHandle, job_id: String) -> Result<(), String> {
    let st = inspect_state(&app);
    let jobs = st.jobs.lock().unwrap_or_else(|e| e.into_inner());
    // 只置取消标志，等任务自己在出入口摘除句柄：前端据此等到旧轮真正结束，
    // 不会在新任务启动后收到旧任务迟到的巡检结果。
    if let Some(flag) = jobs.get(&job_id) {
        flag.store(true, Ordering::Relaxed);
    }
    drop(jobs);
    Ok(())
}

/// 当前在跑的巡检任务 id 列表，前端重连后据此恢复"运行中"状态。
#[tauri::command]
pub fn inspect_jobs(app: AppHandle) -> Vec<String> {
    let st = inspect_state(&app);
    let jobs = st.jobs.lock().unwrap_or_else(|e| e.into_inner());
    let ids = jobs.keys().cloned().collect();
    drop(jobs);
    ids
}

#[tauri::command]
pub fn inspect_history(app: AppHandle) -> Vec<InspectRun> {
    let st = inspect_state(&app);
    let runs = st.runs.lock().unwrap_or_else(|e| e.into_inner());
    let out = runs.clone();
    drop(runs);
    out
}

// ---------------------------------------------------------------- 日志聚合

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogChunk {
    pub host_id: String,
    pub name: String,
    pub ok: bool,
    /// 拼好的文本；失败时是错误信息
    pub text: String,
}

/// 路径里可能带空格、引号、`$`，一律单引号包起来。
///
/// 单引号内除了单引号本身都是字面量，所以只需把 `'` 拆成 `'\''`。
pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 一次把多台机器上同一个日志文件的末尾抓回来。
///
/// 并发跑而不是排队：看日志的场景基本都是"出事了赶紧对一下"，
/// 排队十台机器会让人以为软件卡死。
#[tauri::command]
pub async fn log_aggregate(
    app: AppHandle,
    host_ids: Vec<String>,
    path: String,
    lines: u32,
) -> Result<Vec<LogChunk>, String> {
    if host_ids.is_empty() {
        return Err("至少选一台主机".into());
    }
    if path.trim().is_empty() {
        return Err("日志路径不能为空".into());
    }
    let n = lines.clamp(1, 5000);
    let cmd = format!("tail -n {n} -- {}", shell_quote(path.trim()));

    let mut set = tokio::task::JoinSet::new();
    for hid in host_ids {
        let app2 = app.clone();
        let cmd2 = cmd.clone();
        set.spawn(async move {
            let name = {
                let st = app2.state::<AppState>();
                host_of(&st, &hid)
                    .await
                    .map(|h| h.name)
                    .unwrap_or_else(|_| hid.clone())
            };
            let res = async {
                let st = app2.state::<AppState>();
                let client = ensure_client(&st, &hid).await?;
                let out = client
                    .exec_timeout(&cmd2, Duration::from_secs(20))
                    .await
                    .map_err(to_msg)?;
                if !out.success() {
                    let err = out.stderr_lossy();
                    return Err(if err.trim().is_empty() {
                        format!("退出码 {:?}", out.exit_code)
                    } else {
                        err
                    });
                }
                Ok(out.stdout_lossy())
            }
            .await;

            LogChunk {
                host_id: hid,
                name,
                ok: res.is_ok(),
                text: match res {
                    Ok(t) => t,
                    Err(e) => e,
                },
            }
        });
    }

    let mut out = Vec::new();
    while let Some(r) = set.join_next().await {
        match r {
            Ok(chunk) => out.push(chunk),
            Err(e) => out.push(LogChunk {
                host_id: String::new(),
                name: "?".into(),
                ok: false,
                text: format!("日志读取任务异常中止：{e}"),
            }),
        }
    }
    // 按主机名排序，前端展示顺序稳定，不会每刷一次换一个样
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

// ---------------------------------------------------------------- 自定义应用市场

/// 自定义应用清单的目录：`~/.nexere/market/*.json`
pub fn custom_market_dir() -> PathBuf {
    nexere_core::config_dir().join("market")
}

/// 一条自定义应用的原始定义。
///
/// 除 `id / name / tagline / install` 外全部可选，少写点也能用。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomAppFile {
    id: String,
    name: String,
    #[serde(default)]
    name_en: Option<String>,
    #[serde(default)]
    tagline: String,
    #[serde(default)]
    tagline_en: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    docs: Option<String>,
    #[serde(default)]
    needs_root: Option<bool>,
    #[serde(default)]
    size_hint: Option<String>,
    #[serde(default)]
    size_hint_en: Option<String>,
    #[serde(default)]
    probe: Option<String>,
    install: String,
    #[serde(default)]
    launch: Option<String>,
    /// 可选的停止脚本；缺省表示该应用不可停止（比如纯运行时）
    #[serde(default)]
    stop: Option<String>,
}

/// 把用户 JSON 变成和内置应用同构的结构。
///
/// `MarketApp` 全字段是 `&'static str`，改成 `String` 要动 140 多处字面量。
/// 旧实现每次调用都重新读目录并 `Box::leak` 全部字符串，注释却说"只读一次"，
/// 托盘常驻时每次打开应用市场都会再漏一份。这里用 `OnceLock` 真正只解析
/// 一次：`Box::leak` 的总量上限就是自定义应用数量，而不是调用次数。
fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

static CUSTOM_APPS: std::sync::OnceLock<Vec<crate::market::MarketApp>> = std::sync::OnceLock::new();

pub fn custom_apps() -> Vec<crate::market::MarketApp> {
    CUSTOM_APPS.get_or_init(load_custom_apps).clone()
}

fn load_custom_apps() -> Vec<crate::market::MarketApp> {
    let dir = custom_market_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in rd.flatten() {
        let p = item.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let def: CustomAppFile = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                // 单条坏掉不该让整个市场空白，打日志继续
                eprintln!("[market] {} 解析失败：{e}", p.display());
                continue;
            }
        };
        if def.id.trim().is_empty() || def.install.trim().is_empty() {
            eprintln!("[market] {} 缺少 id 或 install，已跳过", p.display());
            continue;
        }

        out.push(crate::market::MarketApp {
            id: leak(def.id),
            name: leak(def.name),
            name_en: leak(def.name_en.unwrap_or_default()),
            tagline: leak(def.tagline),
            tagline_en: leak(def.tagline_en.unwrap_or_default()),
            category: leak(def.category.unwrap_or_else(|| "custom".into())),
            icon: leak(def.icon.unwrap_or_else(|| "box".into())),
            color: leak(def.color.unwrap_or_else(|| "#8b5cf6".into())),
            port: def.port,
            path: leak(def.path.unwrap_or_else(|| "/".into())),
            docs: leak(def.docs.unwrap_or_default()),
            needs_root: def.needs_root.unwrap_or(false),
            size_hint: leak(def.size_hint.unwrap_or_default()),
            size_hint_en: leak(def.size_hint_en.unwrap_or_default()),
            probe: leak(def.probe.unwrap_or_default()),
            install: leak(def.install),
            launch: leak(def.launch.unwrap_or_default()),
            stop: leak(def.stop.unwrap_or_default()),
        });
    }
    out.sort_by(|a, b| a.name.cmp(b.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_escapes_single_quote() {
        assert_eq!(shell_quote("/var/log/app.log"), "'/var/log/app.log'");
        // 经典的 `'\''` 闭合-转义-重开
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        // 空格、`$`、`;` 都在单引号里，原样通过
        assert_eq!(shell_quote("/tmp/a b$c;d"), "'/tmp/a b$c;d'");
    }

    #[test]
    fn ui_settings_default_is_unlimited() {
        let s = UiSettings::default();
        assert_eq!(s.rate_limit_kbps, 0);
        assert_eq!(s.clipboard_clear_secs, 0);
    }

    #[test]
    fn cancel_all_flips_every_inspection_flag() {
        let st = InspectState::default();
        let a = Arc::new(AtomicBool::new(false));
        let b = Arc::new(AtomicBool::new(false));
        {
            let mut jobs = st.jobs.lock().unwrap();
            jobs.insert("a".into(), a.clone());
            jobs.insert("b".into(), b.clone());
        }
        st.cancel_all();
        assert!(a.load(Ordering::Relaxed));
        assert!(b.load(Ordering::Relaxed));
    }

    #[test]
    fn custom_app_stop_is_optional() {
        // 老的自定义应用 JSON 没有 stop 字段，必须仍能解析（缺省 = 不可停止）
        let def: CustomAppFile =
            serde_json::from_str(r#"{"id":"x","name":"X","install":"echo hi"}"#).unwrap();
        assert!(def.stop.is_none());
        let def: CustomAppFile =
            serde_json::from_str(r#"{"id":"x","name":"X","install":"echo hi","stop":"pkill x"}"#)
                .unwrap();
        assert_eq!(def.stop.as_deref(), Some("pkill x"));
    }
}
