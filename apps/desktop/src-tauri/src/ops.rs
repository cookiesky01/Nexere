//! 运维增强命令。
//!
//! 这一层只做"编排"：把多个主机的操作串起来、把一段 shell 采集脚本的
//! 输出解析成结构化数据、把转发句柄和取消标志托管起来。真正的连接、
//! 传输、转发仍然全部走 `nexere-core`，CLI 与桌面端共享同一份实现。
//!
//! 四个能力：
//! 1. **批量执行**：一次给 N 台主机跑同一条命令，带并发上限与随时取消。
//! 2. **系统指标**：一条脚本采集 CPU/内存/磁盘/网络/进程，解析成结构体。
//! 3. **隧道管理**：本地端口转发的增删查，句柄统一托管，支持开机自建。
//! 4. **密钥与配置**：生成 ed25519、免密推公钥、配置加密备份与恢复。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{Mutex, Semaphore};
use tokio::task::JoinSet;

use nexere_core::forward::{self, ForwardHandle, ForwardSpec};
use nexere_vault::Vault;

use crate::{ensure_client, ensure_sftp, ext::shell_quote, host_of, to_msg, AppState};

// ------------------------------------------------------------------ 托管状态

/// 运维类命令的运行时状态。
///
/// 和 `AppState` 分开，是因为这些状态的生命周期跟"连接"无关：
/// 锁不锁库都要能查隧道、要能取消批量任务。
#[derive(Default)]
pub struct OpsState {
    /// 运行中的批量任务：job_id -> 取消标志
    batches: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// 活跃的本地转发：转发 ID -> 句柄 + 展示用信息
    tunnels: Mutex<HashMap<String, Tunnel>>,
    /// 每台主机上一次的网络采样，用来算速率（字节数, 时刻）
    net_samples: Mutex<HashMap<String, (u64, u64, Instant)>>,
}

struct Tunnel {
    info: TunnelInfo,
    handle: ForwardHandle,
}

impl OpsState {
    /// 停止本地转发并摘除记录；行锁不跨 `await`。
    ///
    /// `host_id` 为 `None` 时停止全部（锁库/导入凭据库用），
    /// 指定主机时只清理该主机的转发（修改/删除主机用）。
    pub async fn stop_tunnels(&self, host_id: Option<&str>) {
        let handles: Vec<ForwardHandle> = {
            let mut map = self.tunnels.lock().await;
            match host_id {
                Some(hid) => {
                    let ids: Vec<String> = map
                        .iter()
                        .filter(|(_, t)| t.info.host_id == hid)
                        .map(|(id, _)| id.clone())
                        .collect();
                    ids.into_iter()
                        .filter_map(|id| map.remove(&id).map(|t| t.handle))
                        .collect()
                }
                None => map.drain().map(|(_, t)| t.handle).collect(),
            }
        };
        for h in handles {
            h.stop().await;
        }
    }
}

/// 单条转发的展示信息（前端列表直接用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelInfo {
    pub id: String,
    pub host_id: String,
    pub host_name: String,
    /// 本地监听地址，例如 `127.0.0.1:13389`
    pub bind: String,
    /// 远端目标（服务器视角），例如 `127.0.0.1:3306`
    pub target: String,
    /// 建立时刻（unix 秒），前端自己格式化成"3 分钟前"
    pub created_at: u64,
    /// 是否在解锁后自动重建
    pub auto: bool,
}

/// 进程内单调递增的任务号；跟时间无关，方便日志比对。
fn next_id(prefix: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    format!(
        "{prefix}{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 单条输出最多回传 64KB，再多就是刷屏而不是看结果了。
const MAX_OUTPUT: usize = 64 * 1024;

fn clip(s: String) -> String {
    if s.len() <= MAX_OUTPUT {
        return s;
    }
    // 按字符边界截断，避免把 UTF-8 撕成半个汉字
    let mut end = MAX_OUTPUT;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…（输出过长，已截断到 {} KB）", &s[..end], end / 1024)
}

// ------------------------------------------------------------------ 批量执行

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchItem {
    pub job_id: String,
    pub host_id: String,
    pub name: String,
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub ms: u64,
    /// 连接/超时这类"压根没跑起来"的错误
    pub error: Option<String>,
}

/// 给多台主机跑同一条命令。
///
/// 立刻返回 `jobId`，结果边走边通过 `batch://progress` 推给前端，
/// 全部结束再发一条 `batch://done`。这样即使某台主机卡在握手，
/// 也不影响其它主机的结果先回来。
#[tauri::command]
pub async fn batch_exec(
    app: AppHandle,
    host_ids: Vec<String>,
    command: String,
    concurrency: Option<usize>,
) -> Result<String, String> {
    if host_ids.is_empty() {
        return Err("至少选一台主机".into());
    }
    if command.trim().is_empty() {
        return Err("命令不能为空".into());
    }

    let job_id = next_id("b");
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let ops = app.state::<OpsState>();
        ops.batches
            .lock()
            .await
            .insert(job_id.clone(), cancel.clone());
    }

    let total = host_ids.len();
    let limit = concurrency.unwrap_or(6).clamp(1, 32);
    let done = Arc::new(AtomicUsize::new(0));
    let ok = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicUsize::new(0));

    let job_for_task = job_id.clone();
    tauri::async_runtime::spawn(async move {
        let sem = Arc::new(Semaphore::new(limit));
        let mut set: JoinSet<()> = JoinSet::new();

        for hid in host_ids {
            if cancel.load(Ordering::Relaxed) {
                break;
            }

            // 先把显示名取出来：失败时前端也需要知道是哪台机器挂了
            let name = {
                let st = app.state::<AppState>();
                match host_of(&st, &hid).await {
                    Ok(h) => h.name,
                    Err(e) => {
                        fail.fetch_add(1, Ordering::Relaxed);
                        done.fetch_add(1, Ordering::Relaxed);
                        let _ = app.emit(
                            "batch://progress",
                            BatchItem {
                                job_id: job_for_task.clone(),
                                host_id: hid.clone(),
                                name: hid.clone(),
                                ok: false,
                                exit_code: None,
                                stdout: String::new(),
                                stderr: String::new(),
                                ms: 0,
                                error: Some(e),
                            },
                        );
                        continue;
                    }
                }
            };

            let permit = match sem.clone().acquire_owned().await {
                Ok(p) => p,
                Err(_) => break,
            };

            let app2 = app.clone();
            let job2 = job_for_task.clone();
            let cmd = command.clone();
            let done2 = done.clone();
            let ok2 = ok.clone();
            let fail2 = fail.clone();
            set.spawn(async move {
                let _permit = permit;
                let started = Instant::now();
                let res = async {
                    let st = app2.state::<AppState>();
                    let client = ensure_client(&st, &hid).await?;
                    let out = client
                        .exec_timeout(&cmd, std::time::Duration::from_secs(300))
                        .await
                        .map_err(to_msg)?;
                    Ok::<(String, String, Option<i32>, bool), String>((
                        out.stdout_lossy(),
                        out.stderr_lossy(),
                        out.exit_code.map(|c| c as i32),
                        out.success(),
                    ))
                }
                .await;

                let ms = started.elapsed().as_millis() as u64;
                let item = match res {
                    Ok((w, e, code, success)) => {
                        if success {
                            ok2.fetch_add(1, Ordering::Relaxed);
                        } else {
                            fail2.fetch_add(1, Ordering::Relaxed);
                        }
                        BatchItem {
                            job_id: job2,
                            host_id: hid,
                            name,
                            ok: success,
                            exit_code: code,
                            stdout: clip(w),
                            stderr: clip(e),
                            ms,
                            error: None,
                        }
                    }
                    Err(err) => {
                        fail2.fetch_add(1, Ordering::Relaxed);
                        BatchItem {
                            job_id: job2,
                            host_id: hid,
                            name,
                            ok: false,
                            exit_code: None,
                            stdout: String::new(),
                            stderr: String::new(),
                            ms,
                            error: Some(err),
                        }
                    }
                };
                done2.fetch_add(1, Ordering::Relaxed);
                let _ = app2.emit("batch://progress", item);
            });
        }

        // 等所有在途任务收尾，再宣布结束
        while set.join_next().await.is_some() {}

        let _ = app.emit(
            "batch://done",
            serde_json::json!({
                "jobId": job_for_task,
                "ok": ok.load(Ordering::Relaxed),
                "fail": fail.load(Ordering::Relaxed),
                "total": total,
                "cancelled": cancel.load(Ordering::Relaxed),
            }),
        );

        let ops = app.state::<OpsState>();
        ops.batches.lock().await.remove(&job_for_task);
    });

    Ok(job_id)
}

/// 取消批量任务：只停"还没派发"的，已经在跑的会让它自然结束。
#[tauri::command]
pub async fn batch_cancel(app: AppHandle, job_id: String) -> Result<(), String> {
    let ops = app.state::<OpsState>();
    let map = ops.batches.lock().await;
    let flag = map.get(&job_id).ok_or("任务不存在或已经结束")?;
    flag.store(true, Ordering::Relaxed);
    Ok(())
}

// ------------------------------------------------------------------ 系统指标

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskStat {
    pub mount: String,
    pub device: String,
    pub total: u64,
    pub used: u64,
    pub avail: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcStat {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub mem: f32,
    pub rss_kb: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub os: String,
    pub kernel: String,
    pub hostname: String,
    pub uptime_secs: u64,
    pub cores: u32,
    pub load1: f32,
    pub load5: f32,
    pub load15: f32,
    pub cpu_percent: f32,
    /// `/proc/stat` 里各档的占比，画堆叠条用
    pub cpu_user: f32,
    pub cpu_sys: f32,
    pub cpu_idle: f32,
    pub mem_total_kb: u64,
    pub mem_used_kb: u64,
    pub mem_avail_kb: u64,
    pub swap_total_kb: u64,
    pub swap_used_kb: u64,
    pub disks: Vec<DiskStat>,
    pub net_rx_bps: u64,
    pub net_tx_bps: u64,
    pub net_rx_total: u64,
    pub net_tx_total: u64,
    pub procs: Vec<ProcStat>,
    /// 采集失败时的原始输出，方便排查（正常为空）
    pub raw: String,
}

/// 采集脚本。
///
/// 刻意不依赖 `top` / `free` / `ss` 这些"发行版差异大"的工具，
/// 全部读 `/proc` 与 `df`，输出用 `__K_xxx__` 分段标记，
/// 由 Rust 侧解析——远端不需要 python/jq，也不需要装任何东西。
const METRICS_SCRIPT: &str = r#"
set +e
echo "__K_OS__"; uname -s 2>/dev/null || echo unknown
echo "__K_KERNEL__"; uname -r 2>/dev/null
echo "__K_HOST__"; hostname 2>/dev/null
echo "__K_UPTIME__"; cut -d' ' -f1 /proc/uptime 2>/dev/null || echo 0
echo "__K_CORES__"; nproc 2>/dev/null || grep -c '^processor' /proc/cpuinfo 2>/dev/null || echo 1
echo "__K_LOAD__"; cut -d' ' -f1-3 /proc/loadavg 2>/dev/null
A=$(awk '/^cpu /{print $2+$3+$4+$5+$6+$7+$8" "$5+$6" "$2" "$3" "$4" "$7+$8}' /proc/stat 2>/dev/null)
sleep 0.4
B=$(awk '/^cpu /{print $2+$3+$4+$5+$6+$7+$8" "$5+$6" "$2" "$3" "$4" "$7+$8}' /proc/stat 2>/dev/null)
echo "__K_CPUSAMPLE__"; echo "$A|$B"
echo "__K_MEM__"; awk '/^(MemTotal|MemAvailable|MemFree|Buffers|Cached|SwapTotal|SwapFree):/{print $1" "$2}' /proc/meminfo 2>/dev/null
echo "__K_DISK__"; df -kP 2>/dev/null | awk 'NR>1 && $2+0>0 {print $6"|"$2"|"$3"|"$4"|"$1}'
echo "__K_NET__"; awk 'NR>2{line=$0; sub(/^[ \t]+/,"",line); split(line,a,":"); iface=a[1]; rest=a[2]; sub(/^[ \t]+/,"",rest); n=split(rest,b,/[ \t]+/); if(n>=9 && iface!="lo"){rx+=b[1]; tx+=b[9]}} END{print rx+0"|"tx+0}' /proc/net/dev 2>/dev/null
echo "__K_PROC__"; ps -eo pid=,comm=,pcpu=,pmem=,rss= --sort=-pcpu 2>/dev/null | head -8
echo "__K_END__"
"#;

fn f32_of(s: &str) -> f32 {
    s.trim().parse::<f32>().unwrap_or(0.0)
}

fn u64_of(s: &str) -> u64 {
    s.trim().parse::<u64>().unwrap_or(0)
}

/// 解析采集脚本的输出。
///
/// 独立成函数是为了能单测：脚本输出是纯文本契约，
/// 只要喂进去一段样本，就能验证解析结果，不需要真的连服务器。
fn parse_metrics(raw: &str) -> Metrics {
    let mut m = Metrics::default();
    let mut section = "";

    for line in raw.lines() {
        let line = line.trim_end();
        if let Some(name) = line.strip_prefix("__K_").and_then(|s| s.strip_suffix("__")) {
            section = name;
            continue;
        }
        if line.is_empty() {
            continue;
        }
        match section {
            "OS" => m.os = line.to_string(),
            "KERNEL" => m.kernel = line.to_string(),
            "HOST" => m.hostname = line.to_string(),
            "UPTIME" => m.uptime_secs = f32_of(line) as u64,
            "CORES" => m.cores = u64_of(line).max(1) as u32,
            "LOAD" => {
                let p: Vec<&str> = line.split_whitespace().collect();
                m.load1 = p.first().map(|s| f32_of(s)).unwrap_or(0.0);
                m.load5 = p.get(1).map(|s| f32_of(s)).unwrap_or(0.0);
                m.load15 = p.get(2).map(|s| f32_of(s)).unwrap_or(0.0);
            }
            "CPUSAMPLE" => {
                // 形如 "total idle user nice sys irq|total idle user nice sys irq"
                let mut it = line.split('|');
                let a: Vec<f32> = it
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .map(f32_of)
                    .collect();
                let b: Vec<f32> = it
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .map(f32_of)
                    .collect();
                if a.len() >= 6 && b.len() >= 6 {
                    let dt = b[0] - a[0];
                    if dt > 0.0 {
                        let didle = b[1] - a[1];
                        let duser = b[2] - a[2];
                        let dsys = b[4] - a[4] + (b[3] - a[3]);
                        m.cpu_idle = (didle / dt * 100.0).clamp(0.0, 100.0);
                        m.cpu_user = (duser / dt * 100.0).clamp(0.0, 100.0);
                        m.cpu_sys = (dsys / dt * 100.0).clamp(0.0, 100.0);
                        m.cpu_percent = (100.0 - m.cpu_idle).clamp(0.0, 100.0);
                    }
                }
            }
            "MEM" => {
                let p: Vec<&str> = line.split_whitespace().collect();
                if p.len() >= 2 {
                    let kb = u64_of(p[1]);
                    match p[0] {
                        "MemTotal:" => m.mem_total_kb = kb,
                        "MemAvailable:" => m.mem_avail_kb = kb,
                        "MemFree:" => {
                            if m.mem_avail_kb == 0 {
                                m.mem_avail_kb = kb;
                            }
                        }
                        "SwapTotal:" => m.swap_total_kb = kb,
                        "SwapFree:" => m.swap_used_kb = m.swap_total_kb.saturating_sub(kb),
                        _ => {}
                    }
                }
            }
            "DISK" => {
                let p: Vec<&str> = line.split('|').collect();
                if p.len() >= 5 {
                    m.disks.push(DiskStat {
                        mount: p[0].to_string(),
                        total: u64_of(p[1]),
                        used: u64_of(p[2]),
                        avail: u64_of(p[3]),
                        device: p[4].to_string(),
                    });
                }
            }
            "NET" => {
                let p: Vec<&str> = line.split('|').collect();
                if p.len() >= 2 {
                    m.net_rx_total = u64_of(p[0]);
                    m.net_tx_total = u64_of(p[1]);
                }
            }
            "PROC" => {
                let mut it = line.split_whitespace();
                let pid = it.next().map(u64_of).unwrap_or(0) as u32;
                let name = it.next().unwrap_or("?").to_string();
                let cpu = it.next().map(f32_of).unwrap_or(0.0);
                let mem = it.next().map(f32_of).unwrap_or(0.0);
                let rss = it.next().map(u64_of).unwrap_or(0);
                if pid > 0 {
                    m.procs.push(ProcStat {
                        pid,
                        name,
                        cpu,
                        mem,
                        rss_kb: rss,
                    });
                }
            }
            _ => {}
        }
    }

    // 可用内存可能取不到，用"总量 - 已用"兜底
    if m.mem_avail_kb == 0 && m.mem_total_kb > 0 {
        m.mem_avail_kb = m.mem_total_kb.saturating_sub(m.mem_used_kb);
    }
    m.mem_used_kb = m.mem_total_kb.saturating_sub(m.mem_avail_kb);
    m
}

/// 采一次系统指标。
///
/// 网络速率需要两次采样，所以第一次调用返回 0，之后每次返回
/// 相对上一次的瞬时速率——这也是 `ops.net_samples` 的用途。
#[tauri::command]
pub async fn sys_metrics(app: AppHandle, host_id: String) -> Result<Metrics, String> {
    let client = {
        let st = app.state::<AppState>();
        ensure_client(&st, &host_id).await?
    };
    let out = client.exec(METRICS_SCRIPT).await.map_err(to_msg)?;
    let raw = out.stdout_lossy();

    let mut m = parse_metrics(&raw);
    if m.os.is_empty() || m.os == "unknown" {
        m.raw = clip(out.stderr_lossy());
        return Ok(m);
    }
    if m.os != "Linux" {
        // macOS / BSD / Windows 的 /proc 不存在，脚本采不到东西
        m.raw = format!("{} 上暂不支持结构化采集，仅显示基础信息。", m.os);
        return Ok(m);
    }

    // 速率：跟本主机上一次采样比
    {
        let ops = app.state::<OpsState>();
        let mut map = ops.net_samples.lock().await;
        let prev = map.insert(
            host_id.clone(),
            (m.net_rx_total, m.net_tx_total, Instant::now()),
        );
        if let Some((rx0, tx0, t0)) = prev {
            let dt = t0.elapsed().as_secs_f64();
            if dt > 0.2 {
                m.net_rx_bps = (m.net_rx_total.saturating_sub(rx0) as f64 / dt) as u64;
                m.net_tx_bps = (m.net_tx_total.saturating_sub(tx0) as f64 / dt) as u64;
            }
        }
    }

    Ok(m)
}

// ------------------------------------------------------------------ 隧道管理

/// 建一条本地转发：本地 `127.0.0.1:bindPort` → 远端 `target`。
#[tauri::command]
pub async fn tunnel_start(
    app: AppHandle,
    host_id: String,
    bind_port: u16,
    target_host: String,
    target_port: u16,
    auto: Option<bool>,
) -> Result<TunnelInfo, String> {
    if bind_port < 1024 && bind_port != 0 {
        // 1024 以下要 root，普通用户绑不上，提前说清楚
        return Err(format!(
            "端口 {bind_port} 需要管理员权限，换一个 1024 以上的端口"
        ));
    }
    if bind_port == 0 {
        return Err("请指定本地端口（1024–65535）".into());
    }
    let target_host = target_host.trim().to_string();
    if target_host.is_empty() {
        return Err("请填写远端地址".into());
    }
    if target_host.chars().any(|c| c.is_whitespace()) {
        return Err("远端地址不能包含空格".into());
    }
    if target_port == 0 {
        return Err("请指定远端端口（1–65535）".into());
    }

    let (client, host_name) = {
        let st = app.state::<AppState>();
        let h = host_of(&st, &host_id).await?;
        (ensure_client(&st, &host_id).await?, h.name)
    };

    let spec = ForwardSpec {
        bind: format!("127.0.0.1:{bind_port}").parse().map_err(to_msg)?,
        target_host,
        target_port,
    };
    let display = format!("{}:{}", spec.target_host, spec.target_port);
    let handle = forward::start_on(client, spec).await.map_err(to_msg)?;

    let info = TunnelInfo {
        id: next_id("t"),
        host_id,
        host_name,
        bind: format!("127.0.0.1:{bind_port}"),
        target: display,
        created_at: now_secs(),
        auto: auto.unwrap_or(false),
    };

    let ops = app.state::<OpsState>();
    ops.tunnels.lock().await.insert(
        info.id.clone(),
        Tunnel {
            info: info.clone(),
            handle,
        },
    );

    Ok(info)
}

#[tauri::command]
pub async fn tunnel_list(app: AppHandle) -> Result<Vec<TunnelInfo>, String> {
    let ops = app.state::<OpsState>();
    let map = ops.tunnels.lock().await;
    let mut v: Vec<TunnelInfo> = map.values().map(|t| t.info.clone()).collect();
    v.sort_by_key(|t| t.created_at);
    Ok(v)
}

#[tauri::command]
pub async fn tunnel_stop(app: AppHandle, id: String) -> Result<(), String> {
    let ops = app.state::<OpsState>();
    let t = ops.tunnels.lock().await.remove(&id);
    if let Some(t) = t {
        t.handle.stop().await;
    }
    Ok(())
}

// ------------------------------------------------------------------ 密钥

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    pub private_path: String,
    pub public_path: String,
    pub public_key: String,
    pub fingerprint: String,
}

fn home_dir() -> Result<std::path::PathBuf, String> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "找不到用户主目录".to_string())
}

/// 生成一对 ed25519 密钥。
///
/// 刻意调用系统的 `ssh-keygen`，而不是在 Rust 里自己生成：
/// 1. 不引入额外加密依赖，包体不变大；
/// 2. 生成的文件权限、注释格式与用户平时手动 `ssh-keygen` 完全一致，
///    不会出现"Nexere 生成的私钥别的工具不认"。
#[tauri::command]
pub async fn ssh_keygen(name: String, comment: String) -> Result<KeyInfo, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("请给密钥起个名字，例如 nexere_ed25519".into());
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err("名字里不能带路径分隔符".into());
    }

    let dir = home_dir()?.join(".ssh");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建 ~/.ssh 失败：{e}"))?;
    let private = dir.join(name);
    let public = dir.join(format!("{name}.pub"));
    if private.exists() {
        return Err(format!("{} 已存在，换个名字或先删掉它", private.display()));
    }

    let out = std::process::Command::new("ssh-keygen")
        .args([
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            if comment.trim().is_empty() {
                "nexere"
            } else {
                comment.trim()
            },
            "-f",
        ])
        .arg(&private)
        .output()
        .map_err(|e| {
            format!("调不起 ssh-keygen（{e}）。Windows 可在「设置 → 可选功能」里装 OpenSSH 客户端")
        })?;
    if !out.status.success() {
        return Err(format!(
            "ssh-keygen 失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    let public_key = std::fs::read_to_string(&public)
        .map_err(|e| format!("读取公钥失败：{e}"))?
        .trim()
        .to_string();
    // 指纹用 ssh-keygen 自己算，避免自己实现 base64/SHA256 出错
    let fp = std::process::Command::new("ssh-keygen")
        .args(["-lf"])
        .arg(&public)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();

    Ok(KeyInfo {
        private_path: private.to_string_lossy().to_string(),
        public_path: public.to_string_lossy().to_string(),
        public_key,
        fingerprint: fp,
    })
}

/// 从一行 `authorized_keys` 里提取"密钥 blob"（类型 token 后面那段 base64）。
///
/// 一行可以是 `ssh-ed25519 AAAA... comment`，也可以带 `command="..."` 等选项
/// 前缀（`from="10.0.0.1" ssh-ed25519 AAAA...`）。判重只认 blob：注释或选项
/// 改了不该被当成"没装过"而重复追加；注释行（`#` 开头）与普通文本返回 `None`。
fn key_blob(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut tokens = line.split_whitespace();
    while let Some(tok) = tokens.next() {
        if tok.starts_with("ssh-") || tok.starts_with("ecdsa-") || tok.starts_with("sk-") {
            return tokens.next();
        }
    }
    None
}

/// `authorized_keys` 现有内容里是否已经有同一个密钥 blob。
fn authorized_keys_has(text: &str, new_blob: &str) -> bool {
    text.lines().any(|l| key_blob(l) == Some(new_blob))
}

/// 把本地公钥装到远端，实现免密登录。
///
/// 走 SFTP 而不是 `ssh-copy-id`，是因为后者是本地脚本、依赖一堆外部工具，
/// 而我们已经握着一条 SFTP 会话。写回后补一次 `chmod`，避免权限过宽
/// 被 sshd 拒绝（这是新手最常踩的坑）。
///
/// 安全要点：
/// - 只有"文件不存在"（NoSuchFile）才当成空文件；权限不足/断连等错误必须
///   中止，否则会把读失败当成空内容，写回去把原有公钥全部冲掉。
/// - 先写临时文件再 rename 覆盖：rename 失败时原 `authorized_keys` 保持不动。
/// - 判重按密钥 blob，而不是整行字符串（注释/选项差异不应导致重复追加）。
/// - `chmod` 参数逐个 shell 转义，且失败要报错，不能静默当成功。
#[tauri::command]
pub async fn ssh_push_key(
    app: AppHandle,
    host_id: String,
    public_key: String,
) -> Result<String, String> {
    let key = public_key.trim();
    let new_blob = key_blob(key)
        .ok_or_else(|| "这不是一个公钥（应以 ssh-ed25519 / ssh-rsa 开头）".to_string())?;

    let (sftp, home) = {
        let st = app.state::<AppState>();
        let sftp = ensure_sftp(&st, &host_id).await?;
        let client = ensure_client(&st, &host_id).await?;
        let out = client.exec("printf %s \"$HOME\"").await.map_err(to_msg)?;
        let home = out.stdout_lossy().trim().to_string();
        if home.is_empty() {
            return Err("拿不到远端主目录".into());
        }
        (sftp, home)
    };

    let dir = format!("{home}/.ssh");
    let auth = format!("{dir}/authorized_keys");

    // 目录可能不存在；已存在会报错，忽略即可（写临时文件失败时会有明确报错）
    let _ = sftp.mkdir(&dir).await;

    // 只有"文件不存在"才能当空文件；其它读取错误一律中止，避免覆盖原公钥。
    let existing = match sftp.read_file(&auth).await {
        Ok(v) => v,
        Err(e) if e.is_not_found() => Vec::new(),
        Err(e) => return Err(format!("读取 {auth} 失败，已中止以免覆盖原有公钥：{e}")),
    };
    let text = String::from_utf8(existing)
        .map_err(|_| format!("{auth} 不是合法的 UTF-8 文本，已中止以免破坏原有内容"))?;

    if authorized_keys_has(&text, new_blob) {
        return Ok(format!("该公钥已经在 {auth} 里了，无需重复添加"));
    }

    let mut merged = text;
    if !merged.is_empty() && !merged.ends_with('\n') {
        merged.push('\n');
    }
    merged.push_str(key);
    merged.push('\n');

    // 先写临时文件，再 rename 覆盖：任何一步失败都不会破坏原 authorized_keys。
    let tmp = format!("{auth}.nexere-tmp");
    if let Err(e) = sftp.write_file(&tmp, merged.as_bytes()).await {
        let _ = sftp.remove_file(&tmp).await;
        return Err(format!("写入 {auth} 失败，原文件未改动：{e}"));
    }
    if let Err(e) = sftp.rename(&tmp, &auth).await {
        let _ = sftp.remove_file(&tmp).await;
        return Err(format!(
            "替换 {auth} 失败（临时文件已清理，原文件保持不变）：{e}"
        ));
    }

    // 权限不对 sshd 会静默忽略整个文件；参数逐个转义，失败要明确告诉用户。
    let client = {
        let st = app.state::<AppState>();
        ensure_client(&st, &host_id).await?
    };
    let cmd = format!(
        "chmod 700 {} && chmod 600 {}",
        shell_quote(&dir),
        shell_quote(&auth)
    );
    match client.exec(&cmd).await {
        Ok(out) if out.success() => {}
        Ok(out) => {
            return Err(format!(
                "公钥已写入 {auth}，但设置权限失败（退出码 {:?}）：{}；请手动执行 chmod 700 {} && chmod 600 {}",
                out.exit_code,
                out.stderr_lossy().trim(),
                dir,
                auth
            ));
        }
        Err(e) => {
            return Err(format!(
                "公钥已写入 {auth}，但设置权限失败：{e}；请手动执行 chmod 700 {} && chmod 600 {}",
                dir, auth
            ));
        }
    }

    Ok(format!("已写入 {auth}，下次连接可直接用密钥登录"))
}

// ------------------------------------------------------------------ 配置备份

/// 把界面里填的本地路径展开成真实路径：支持 `~`/`~/`/`~\`，其余原样。
///
/// `std::fs::copy` 不经过 shell，`~/nexere-backup.nxr` 会被当成字面量目录；
/// 这里统一展开，并对空路径/目录给出可读提示。
fn expand_local_path(p: &str) -> Result<std::path::PathBuf, String> {
    let p = p.trim();
    if p.is_empty() {
        return Err("请填写文件路径".into());
    }
    if p == "~" || p.starts_with("~/") || p.starts_with("~\\") {
        let home = nexere_core::home_dir()
            .or_else(|| home_dir().ok())
            .ok_or_else(|| "找不到用户主目录".to_string())?;
        return Ok(if p == "~" { home } else { home.join(&p[2..]) });
    }
    Ok(std::path::PathBuf::from(p))
}

/// 导出凭据库文件（本身就是 Argon2id + AES-256-GCM 加密的，不需要再包一层）。
#[tauri::command]
pub async fn vault_export(dest: String) -> Result<u64, String> {
    let src = Vault::default_path();
    if !src.exists() {
        return Err("还没有凭据库文件可导出".into());
    }
    let dest = expand_local_path(&dest)?;
    if dest.is_dir() {
        return Err("导出路径是一个目录，请填写完整的文件名".into());
    }
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
        }
    }
    let n = std::fs::copy(&src, &dest).map_err(|e| format!("导出失败：{e}"))?;
    Ok(n)
}

/// 导入备份：先把现有库改名成 `.bak`，再放新文件进来。
///
/// 不覆盖式覆盖是刻意的——用户手滑选错文件时，原来的库还能找回来。
///
/// 导入成功后必须和"锁库"一样把内存里的旧库、SSH/SFTP/VNC/RDP/FTP/串口/Telnet
/// 会话全部清掉：否则界面仍停留在旧库的主机列表上，后续命令会继续用旧库里的
/// 密码/主机配置（甚至把旧库内容写回去），把刚导入的新库覆盖或混用。
#[tauri::command]
pub async fn vault_import(
    app: AppHandle,
    rdp: State<'_, crate::rdp::RdpState>,
    serial: State<'_, crate::serial::SerialState>,
    telnet: State<'_, crate::telnet::TelnetState>,
    src: String,
) -> Result<String, String> {
    let dst = Vault::default_path();
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let src = expand_local_path(&src)?;
    if src.is_dir() {
        return Err("请选择备份文件，而不是目录".into());
    }
    if !src.is_file() {
        return Err("备份文件不存在，请检查路径".into());
    }
    if let (Ok(a), Ok(b)) = (src.canonicalize(), dst.canonicalize()) {
        if a == b {
            return Err("不能导入当前正在使用的凭据库".into());
        }
    }
    let mut backup = String::new();
    if dst.exists() {
        let bak = dst.with_extension("nxr.bak");
        std::fs::copy(&dst, &bak).map_err(|e| format!("备份旧库失败：{e}"))?;
        backup = bak.to_string_lossy().to_string();
    }
    std::fs::copy(&src, &dst).map_err(|e| format!("写入失败：{e}"))?;

    // 与 lock_vault 共用同一套 teardown：清空内存凭据库并断开所有用旧库建立的会话。
    // 这样导入后必须重新解锁，界面上的旧主机/会话也不会残留。
    let ops = app.state::<crate::ops::OpsState>();
    let market = app.state::<crate::market::MarketState>();
    let inspect = app.state::<std::sync::Arc<crate::ext::InspectState>>();
    crate::teardown(
        &app.state::<AppState>(),
        &rdp,
        &serial,
        &telnet,
        &ops,
        &market,
        inspect.inner().as_ref(),
    )
    .await;

    if backup.is_empty() {
        Ok("导入完成，已锁定当前会话，请重新解锁凭据库".into())
    } else {
        Ok(format!(
            "导入完成，旧库已备份到 {backup}，已锁定当前会话，请重新解锁"
        ))
    }
}

// ------------------------------------------------------------------ 单元测试

#[cfg(test)]
mod tests {
    use super::*;

    /// 一段真实的 Linux 采集输出（数值取自容器）
    const SAMPLE: &str = r#"
__K_OS__
Linux
__K_KERNEL__
5.15.0-91-generic
__K_HOST__
web-prod-01
__K_UPTIME__
93784.12
__K_CORES__
8
__K_LOAD__
0.42 0.55 0.61
__K_CPUSAMPLE__
10000 8000 1200 100 500 50|10200 8060 1240 100 520 55
__K_MEM__
MemTotal: 16384000 kB
MemAvailable: 9216000 kB
SwapTotal: 2097152 kB
SwapFree: 2097152 kB
__K_DISK__
/|102400000|40960000|61440000|/dev/sda1
/data|204800000|10240000|194560000|/dev/sdb1
__K_NET__
1234567|7654321
__K_PROC__
  991 nginx          3.2        0.8     20480
 1201 postgres       1.1        2.4    102400
"#;

    #[test]
    fn 解析采集输出() {
        let m = parse_metrics(SAMPLE);
        assert_eq!(m.os, "Linux");
        assert_eq!(m.hostname, "web-prod-01");
        assert_eq!(m.cores, 8);
        assert!((m.load1 - 0.42).abs() < 0.001);
        assert_eq!(m.mem_total_kb, 16_384_000);
        assert_eq!(m.mem_used_kb, 16_384_000 - 9_216_000);
        assert_eq!(m.swap_used_kb, 0);
        assert_eq!(m.disks.len(), 2);
        assert_eq!(m.disks[1].mount, "/data");
        assert_eq!(m.net_rx_total, 1_234_567);
        assert_eq!(m.procs.len(), 2);
        assert_eq!(m.procs[0].name, "nginx");
        assert_eq!(m.procs[1].rss_kb, 102_400);
    }

    #[test]
    fn cpu_占用按两次采样差算() {
        let m = parse_metrics(SAMPLE);
        // 总增量 200，空闲增量 60 → 空闲 30%，占用 70%
        assert!((m.cpu_idle - 30.0).abs() < 0.01, "idle={}", m.cpu_idle);
        assert!((m.cpu_percent - 70.0).abs() < 0.01);
    }

    #[test]
    fn 空输出不会崩溃() {
        let m = parse_metrics("");
        assert_eq!(m.cores, 0);
        assert!(m.disks.is_empty());
    }

    #[test]
    fn 超长输出按字符边界截断() {
        let s = "中".repeat(100);
        // 33 个汉字刚好 99 字节，第 34 个会越界
        let base = s.repeat(1000);
        let cut = clip(base);
        assert!(cut.len() <= MAX_OUTPUT + 64);
        // 截断后的前缀必须仍是合法 UTF-8（能转 String 就说明合法）
        assert!(cut.starts_with("中中中"));
    }

    #[test]
    fn key_blob_识别普通行选项行与注释() {
        let blob = "AAAAC3NzaC1lZDI1NTE5AAAAIabc";
        assert_eq!(
            key_blob(&format!("ssh-ed25519 {blob} user@host")),
            Some(blob)
        );
        assert_eq!(key_blob(&format!("ssh-ed25519 {blob}")), Some(blob));
        assert_eq!(
            key_blob(&format!("from=\"10.0.0.1\",no-pty ssh-rsa {blob} comment")),
            Some(blob)
        );
        assert_eq!(key_blob(&format!("ecdsa-sha2-nistp256 {blob}")), Some(blob));
        assert_eq!(
            key_blob(&format!("sk-ssh-ed25519@openssh.com {blob}")),
            Some(blob)
        );
        // 注释行、空行、普通文本、缺 blob 的残行都不是公钥
        assert_eq!(key_blob("# ssh-ed25519 is a key type"), None);
        assert_eq!(key_blob(""), None);
        assert_eq!(key_blob("not a key at all"), None);
        assert_eq!(key_blob("ssh-ed25519"), None);
    }

    #[test]
    fn authorized_keys_按_blob_判重_不看注释与选项() {
        let text = "# my keys\nfrom=\"10.0.0.1\" ssh-ed25519 AAAABLOB one@host\nssh-rsa AAAACBLOB two@host\n";
        // 同一个 blob：换了注释、换了选项都算已存在
        assert!(authorized_keys_has(text, "AAAABLOB"));
        assert!(authorized_keys_has(text, "AAAACBLOB"));
        // 新 blob 才需要追加
        assert!(!authorized_keys_has(text, "AAAADBLOB"));
        // 注释里的类型 token 不能被误当成密钥
        let only_comment = "# ssh-ed25519 AAAAFAKE not-a-key\n";
        assert!(!authorized_keys_has(only_comment, "AAAAFAKE"));
    }

    #[test]
    fn expand_local_path_expands_tilde_and_rejects_empty() {
        assert!(expand_local_path("   ").is_err());
        let home = expand_local_path("~").expect("home should resolve");
        assert!(home.is_absolute(), "~ 应展开为绝对路径");
        let nested = expand_local_path("~/nexere-backup.nxr").expect("nested tilde should resolve");
        assert_eq!(nested, home.join("nexere-backup.nxr"));
        let win_style =
            expand_local_path("~\\nexere-backup.nxr").expect("windows tilde should resolve");
        assert_eq!(win_style, home.join("nexere-backup.nxr"));
        let custom = expand_local_path(" C:\\backup\\nexere.nxr ").expect("plain path");
        assert_eq!(custom, std::path::PathBuf::from("C:\\backup\\nexere.nxr"));
    }
}
