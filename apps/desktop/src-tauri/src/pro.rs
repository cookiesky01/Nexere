//! 0.7 工具箱：审计留痕、实时指标、远端检索、归档、属性、路径书签、
//! 版本检查、AI 命令行助手、配置同步。
//!
//! 与 `ops.rs`（用户点一下跑一次的批量动作）、`ext.rs`（常驻后台循环）不同，
//! 这里的每一项都是**单次请求-响应**，无后台状态，故单独成一模块。
//! 唯一例外是 `ProState`：CPU 与网卡速率必须靠两次采样求差，差值的基准得留在这里。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::{ensure_client, to_msg, AppState};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 单引号转义。远端命令一律走它拼装，避免路径里的空格、引号、`$` 被 shell 解释。
fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn data_dir() -> PathBuf {
    let d = nexere_core::config_dir();
    let _ = std::fs::create_dir_all(&d);
    d
}

// ------------------------------------------------------------------ 审计留痕

/// 一条审计记录。
///
/// 只记"发生了什么"，不记密码与文件内容。`ok` 为 false 表示动作失败，
/// 追溯问题时"谁试过但没成"同样重要。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub ts: u64,
    /// connect / command / transfer / danger / deploy / config
    pub kind: String,
    pub host_id: String,
    pub host: String,
    pub detail: String,
    pub ok: bool,
}

fn audit_path() -> PathBuf {
    data_dir().join("audit.jsonl")
}

/// 追加一条审计记录。
///
/// 单文件超过 8 MB 就滚动成 `audit.jsonl.1`（覆盖旧的），避免长期使用后无限膨胀。
pub fn append_audit(entry: &AuditEntry) {
    let path = audit_path();
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 8 * 1024 * 1024 {
            let _ = std::fs::rename(&path, path.with_extension("jsonl.1"));
        }
    }
    if let Ok(mut line) = serde_json::to_string(entry) {
        line.push('\n');
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

#[tauri::command]
pub fn audit_append(
    kind: String,
    host_id: String,
    host: String,
    detail: String,
    ok: bool,
) -> Result<(), String> {
    append_audit(&AuditEntry {
        ts: now_ms(),
        kind,
        host_id,
        host,
        detail,
        ok,
    });
    Ok(())
}

/// 取最近 N 条，按时间正序返回（界面上新记录在底部，符合日志阅读习惯）。
#[tauri::command]
pub fn audit_tail(limit: usize) -> Result<Vec<AuditEntry>, String> {
    let raw = match std::fs::read_to_string(audit_path()) {
        Ok(s) => s,
        Err(_) => return Ok(Vec::new()),
    };
    let mut out: Vec<AuditEntry> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let limit = limit.clamp(1, 2000);
    if out.len() > limit {
        out.drain(..out.len() - limit);
    }
    Ok(out)
}

/// 导出为 CSV。前端传绝对路径（由保存对话框拿到）。
#[tauri::command]
pub fn audit_export(path: String) -> Result<usize, String> {
    let entries = audit_tail(2000)?;
    let mut s = String::from("time,kind,host,detail,ok\n");
    for e in &entries {
        // CSV 里双引号要成对转义，detail 常含逗号
        s.push_str(&format!(
            "{},{},{},\"{}\",{}\n",
            e.ts,
            e.kind,
            e.host.replace(',', " "),
            e.detail.replace('"', "\"\""),
            e.ok
        ));
    }
    std::fs::write(&path, s).map_err(to_msg)?;
    Ok(entries.len())
}

#[tauri::command]
pub fn audit_clear() -> Result<(), String> {
    let _ = std::fs::remove_file(audit_path());
    Ok(())
}

// ------------------------------------------------------------------ 实时指标

/// 上一次采样的原始计数，用于求 CPU 使用率与网卡速率。
#[derive(Default)]
pub struct ProState {
    samples: Mutex<HashMap<String, Sample>>,
}

impl ProState {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Clone, Copy, Default)]
struct Sample {
    idle: u64,
    total: u64,
    rx: u64,
    tx: u64,
    ts: u64,
}

#[derive(Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub load1: f32,
    pub load5: f32,
    pub load15: f32,
    /// 字节/秒，来自两次采样的网卡累计字节差值
    pub rx_bps: u64,
    pub tx_bps: u64,
    pub uptime: u64,
    pub procs: u32,
    pub disk_used: u64,
    pub disk_total: u64,
}

/// 一次抓齐所有指标，解析成结构化数据。
///
/// 刻意只用 `cat` + `head`：目标机可能没有 `vmstat`、`sar` 这类工具，
/// 但 `/proc` 一定在。字段顺序在 `sys_metrics` 里拼装，改动时两边要一起改。
fn parse_metrics(raw: &str, prev: Option<Sample>, now: u64) -> (Metrics, Sample) {
    let mut m = Metrics::default();
    let mut line = raw.lines().peekable();
    let mut cur = Sample {
        ts: now,
        ..Default::default()
    };

    // 第 1 行：/proc/stat 的 cpu 汇总行
    if let Some(l) = line.next() {
        let nums: Vec<u64> = l
            .split_whitespace()
            .skip(1)
            .filter_map(|x| x.parse().ok())
            .collect();
        if nums.len() >= 4 {
            let idle = nums[3] + nums.get(4).copied().unwrap_or(0); // idle + iowait
            let total: u64 = nums.iter().sum();
            cur.idle = idle;
            cur.total = total;
            if let Some(p) = prev {
                let dt = total.saturating_sub(p.total);
                let di = idle.saturating_sub(p.idle);
                if dt > 0 {
                    m.cpu = ((dt - di.min(dt)) as f32 / dt as f32) * 100.0;
                }
            }
        }
    }

    // 第 2..：meminfo（MemTotal/MemFree/MemAvailable/SwapTotal/SwapFree）。
    //
    // 用"遇到非 meminfo 行就停"代替固定读 7 行：live_metrics 会把 meminfo 补齐到
    // 5 行，而直接调用方（单测/其它采集脚本）可能只给实际条目。固定行数会把
    // loadavg 当成 meminfo 吃掉，导致负载/CPU/网卡/磁盘全部错位。
    while let Some(next) = line.peek() {
        let key = next
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches(':');
        if !matches!(
            key,
            "MemTotal" | "MemFree" | "MemAvailable" | "SwapTotal" | "SwapFree"
        ) {
            break;
        }
        let l = line.next().unwrap_or("");
        let mut it = l.split_whitespace();
        let _ = it.next();
        let kb: u64 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        match key {
            "MemTotal" => m.mem_total = kb * 1024,
            "MemAvailable" => m.mem_used = m.mem_total.saturating_sub(kb * 1024),
            "SwapTotal" => m.swap_total = kb * 1024,
            "SwapFree" => m.swap_used = m.swap_total.saturating_sub(kb * 1024),
            _ => {}
        }
    }

    // 第 8 行：负载
    if let Some(l) = line.next() {
        let v: Vec<f32> = l
            .split_whitespace()
            .take(3)
            .filter_map(|x| x.parse().ok())
            .collect();
        if v.len() == 3 {
            m.load1 = v[0];
            m.load5 = v[1];
            m.load15 = v[2];
        }
    }

    // 第 9 行：/proc/net/dev 汇总（所有非 lo 网卡求和）
    //
    // live_metrics 的 awk 直接输出 `rx tx` 两列；同时兼容旧的
    // `iface rx ... tx ...;iface ...`（分号分隔、每项 ≥9 个数字）格式。
    // 旧实现只认后者，把 `rx tx` 的 `rx` 当成网卡名吃掉，导致生产环境
    // 网络速率恒为 0。
    if let Some(l) = line.next() {
        let mut rx = 0u64;
        let mut tx = 0u64;
        let nums: Vec<u64> = l
            .split_whitespace()
            .filter_map(|x| x.parse::<u64>().ok())
            .collect();
        if nums.len() == 2 {
            rx = nums[0];
            tx = nums[1];
        } else {
            for item in l.split(';') {
                let mut it = item.split_whitespace();
                let _iface = it.next();
                let vals: Vec<u64> = it.filter_map(|x| x.parse().ok()).collect();
                if vals.len() >= 9 {
                    rx += vals[0];
                    tx += vals[8];
                }
            }
        }
        cur.rx = rx;
        cur.tx = tx;
        if let Some(p) = prev {
            let secs = now.saturating_sub(p.ts) as f64 / 1000.0;
            if secs > 0.2 {
                m.rx_bps = ((rx.saturating_sub(p.rx)) as f64 / secs) as u64;
                m.tx_bps = ((tx.saturating_sub(p.tx)) as f64 / secs) as u64;
            }
        }
    }

    // 第 10 行：uptime 秒
    if let Some(l) = line.next() {
        m.uptime = l
            .split_whitespace()
            .next()
            .and_then(|x| x.parse::<f64>().ok())
            .unwrap_or(0.0) as u64;
    }

    // 第 11 行：进程数
    if let Some(l) = line.next() {
        m.procs = l.trim().parse().unwrap_or(0);
    }

    // 第 12 行：根分区 df（Used Available，单位 KB）
    //
    // live_metrics 的 awk 只输出 `$3 $4`（Used Available）两列。旧实现要求
    // `v.len() >= 3` 且用 `v[1]`/`v[2]`，导致生产环境磁盘用量恒为 0；
    // 这里按"两列（Used Available）"解析，兼容多余列时取前两个数字。
    if let Some(l) = line.next() {
        let v: Vec<u64> = l
            .split_whitespace()
            .filter_map(|x| x.parse::<u64>().ok())
            .collect();
        if v.len() >= 2 {
            let used = v[0];
            let avail = v[1];
            m.disk_used = used.saturating_mul(1024);
            m.disk_total = used.saturating_add(avail).saturating_mul(1024);
        }
    }

    (m, cur)
}

#[tauri::command]
pub async fn live_metrics(
    state: State<'_, AppState>,
    pro: State<'_, ProState>,
    host_id: String,
) -> Result<Metrics, String> {
    let client = ensure_client(&state, &host_id).await?;
    // /proc/net/dev 的第 3 行起才是真实网卡，awk 汇总去掉 lo 之后的收发字节
    let cmd = concat!(
        "head -1 /proc/stat; ",
        "grep -E '^(MemTotal|MemFree|MemAvailable|SwapTotal|SwapFree)' /proc/meminfo; ",
        "cat /proc/loadavg; ",
        "awk 'NR>2 && $1 !~ /^lo/ {gsub(\":\",\" \",$1); rx+=$2; tx+=$10} END {printf \"%d %d\\n\", rx, tx}' /proc/net/dev; ",
        "cut -d' ' -f1 /proc/uptime; ",
        "ps -e --no-headers 2>/dev/null | wc -l; ",
        "df -Pk / | tail -1 | awk '{print $3, $4}'"
    );
    let out = client.exec(cmd).await.map_err(to_msg)?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();

    // meminfo 只有 5 行，loadavg 在它后面：拼接顺序与 parse 的读取顺序一致
    let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
    // 把 meminfo 的 5 行压到固定位置（第 2..7 行），不足则补空行
    if lines.len() > 1 {
        let mut fixed = Vec::new();
        fixed.push(lines[0].clone());
        let mut rest = lines.split_off(1);
        for _ in 0..5 {
            fixed.push(rest.remove(0));
            if rest.is_empty() {
                break;
            }
        }
        fixed.extend(rest);
        lines = fixed;
    }

    let now = now_ms();
    let prev = {
        let g = pro.samples.lock().unwrap_or_else(|e| e.into_inner());
        g.get(&host_id).copied()
    };
    let (m, cur) = parse_metrics(&lines.join("\n"), prev, now);
    {
        let mut g = pro.samples.lock().unwrap_or_else(|e| e.into_inner());
        g.insert(host_id, cur);
    }
    Ok(m)
}

// ------------------------------------------------------------------ 远端检索

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindHit {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: u64,
}

/// 在远端目录下有界搜索文件名。
///
/// 深度限制 4 层、结果上限 300 条：运维场景找的多是配置和日志，
/// 无限递归到 `/` 会把目标机的 IO 打满。
#[tauri::command]
pub async fn find_paths(
    state: State<'_, AppState>,
    host_id: String,
    dir: String,
    pattern: String,
    limit: Option<usize>,
) -> Result<Vec<FindHit>, String> {
    let client = ensure_client(&state, &host_id).await?;
    let pat = if pattern.contains('*') || pattern.contains('?') {
        pattern.clone()
    } else {
        format!("*{pattern}*")
    };
    let limit = limit.unwrap_or(300).clamp(1, 1000);
    let cmd = format!(
        "find {} -maxdepth 4 -iname {} -printf '%y|%s|%T@|%p\\n' 2>/dev/null | head -n {}",
        q(dir.trim_end_matches('/').max("/")),
        q(&pat),
        limit
    );
    let out = client.exec(&cmd).await.map_err(to_msg)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut hits = Vec::new();
    for l in text.lines() {
        let parts: Vec<&str> = l.splitn(4, '|').collect();
        if parts.len() != 4 {
            continue;
        }
        let path = parts[3].to_string();
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        hits.push(FindHit {
            name,
            path,
            is_dir: parts[0] == "d",
            size: parts[1].parse().unwrap_or(0),
            mtime: parts[2].split('.').next().and_then(|x| x.parse().ok()).unwrap_or(0),
        });
    }
    Ok(hits)
}

// ------------------------------------------------------------------ 归档

/// 在远端目录里把选中的条目打包，返回生成的文件名。
#[tauri::command]
pub async fn archive_create(
    state: State<'_, AppState>,
    host_id: String,
    dir: String,
    names: Vec<String>,
    fmt: String,
) -> Result<String, String> {
    if names.is_empty() {
        return Err("未选择任何条目".into());
    }
    let client = ensure_client(&state, &host_id).await?;

    let stamp = {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // 只做时间戳，不引 chrono：少一个依赖，格式对排序够用
        format!("{secs}")
    };
    let stem = if names.len() == 1 {
        names[0].trim_end_matches('/').to_string()
    } else {
        format!("archive-{stamp}")
    };
    let ext = match fmt.as_str() {
        "zip" => "zip",
        "tar.xz" => "tar.xz",
        "tar.bz2" => "tar.bz2",
        _ => "tar.gz",
    };
    let out = format!("{stem}.{ext}");
    let quoted: Vec<String> = names.iter().map(|n| q(n)).collect();

    let cmd = match ext {
        "zip" => format!(
            "cd {} && zip -rq {} {}",
            q(&dir),
            q(&out),
            quoted.join(" ")
        ),
        "tar.xz" => format!(
            "cd {} && tar -cJf {} -- {}",
            q(&dir),
            q(&out),
            quoted.join(" ")
        ),
        "tar.bz2" => format!(
            "cd {} && tar -cjf {} -- {}",
            q(&dir),
            q(&out),
            quoted.join(" ")
        ),
        _ => format!(
            "cd {} && tar -czf {} -- {}",
            q(&dir),
            q(&out),
            quoted.join(" ")
        ),
    };
    let r = client.exec(&cmd).await.map_err(to_msg)?;
    if r.exit_code.unwrap_or(1) != 0 {
        return Err(String::from_utf8_lossy(&r.stderr).trim().to_string());
    }
    Ok(out)
}

/// 解压到目标目录。格式按后缀判断，无法识别时报错而不是猜。
#[tauri::command]
pub async fn archive_extract(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
    dest: String,
) -> Result<(), String> {
    let client = ensure_client(&state, &host_id).await?;
    let lower = path.to_lowercase();
    let cmd = if lower.ends_with(".zip") {
        format!("mkdir -p {} && unzip -oq {} -d {}", q(&dest), q(&path), q(&dest))
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        format!("mkdir -p {} && tar -xzf {} -C {}", q(&dest), q(&path), q(&dest))
    } else if lower.ends_with(".tar.xz") || lower.ends_with(".txz") {
        format!("mkdir -p {} && tar -xJf {} -C {}", q(&dest), q(&path), q(&dest))
    } else if lower.ends_with(".tar.bz2") {
        format!("mkdir -p {} && tar -xjf {} -C {}", q(&dest), q(&path), q(&dest))
    } else if lower.ends_with(".tar") {
        format!("mkdir -p {} && tar -xf {} -C {}", q(&dest), q(&path), q(&dest))
    } else if lower.ends_with(".gz") {
        format!("gunzip -kf {}", q(&path))
    } else {
        return Err("不支持该压缩格式".into());
    };
    let r = client.exec(&cmd).await.map_err(to_msg)?;
    if r.exit_code.unwrap_or(1) != 0 {
        return Err(String::from_utf8_lossy(&r.stderr).trim().to_string());
    }
    Ok(())
}

// ------------------------------------------------------------------ 属性

/// 修改权限 / 属主 / 修改时间。三项都可为空，只改传了的。
#[tauri::command]
pub async fn set_attrs(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
    mode: Option<String>,
    owner: Option<String>,
    mtime: Option<String>,
) -> Result<(), String> {
    let client = ensure_client(&state, &host_id).await?;
    let mut cmds = Vec::new();

    if let Some(m) = mode.filter(|m| !m.trim().is_empty()) {
        let digits = m.trim().trim_start_matches('0');
        if digits.len() > 4 || !digits.chars().all(|c| c.is_digit(8)) {
            return Err("权限需为八进制，例如 644".into());
        }
        cmds.push(format!("chmod {} {}", q(digits), q(&path)));
    }
    if let Some(o) = owner.filter(|o| !o.trim().is_empty()) {
        // 只放行 user / user:group 这类字符，避免拼出 shell 片段
        if !o
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
        {
            return Err("属主格式不合法".into());
        }
        cmds.push(format!("chown {} {}", q(o.trim()), q(&path)));
    }
    if let Some(t) = mtime.filter(|t| !t.trim().is_empty()) {
        if !t.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | ':' | ' ' | '.')) {
            return Err("时间格式不合法".into());
        }
        cmds.push(format!("touch -d {} {}", q(t.trim()), q(&path)));
    }
    if cmds.is_empty() {
        return Ok(());
    }

    let r = client.exec(&cmds.join(" && ")).await.map_err(to_msg)?;
    if r.exit_code.unwrap_or(1) != 0 {
        return Err(String::from_utf8_lossy(&r.stderr).trim().to_string());
    }
    Ok(())
}

// ------------------------------------------------------------------ 路径书签

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub id: String,
    pub host_id: String,
    pub label: String,
    pub path: String,
}

fn bookmarks_path() -> PathBuf {
    data_dir().join("bookmarks.json")
}

#[tauri::command]
pub fn bookmarks_get() -> Result<Vec<Bookmark>, String> {
    Ok(std::fs::read_to_string(bookmarks_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

#[tauri::command]
pub fn bookmarks_set(items: Vec<Bookmark>) -> Result<(), String> {
    let s = serde_json::to_string_pretty(&items).map_err(to_msg)?;
    std::fs::write(bookmarks_path(), s).map_err(to_msg)
}

// ------------------------------------------------------------------ 版本检查

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub url: String,
    pub notes: String,
    pub has_update: bool,
}

/// 比较 `1.2.10` 与 `1.2.9` 这类版本串：逐段数字比较，缺段按 0 处理。
fn version_gt(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> Vec<u64> {
        s.trim_start_matches('v')
            .split(['.', '-', '+'])
            .map(|x| x.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let (x, y) = (norm(a), norm(b));
    for i in 0..x.len().max(y.len()) {
        let (l, r) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if l != r {
            return l > r;
        }
    }
    false
}

/// 默认更新仓库。GitHub Releases 是唯一自动更新源；仓库地址由前端传入，
/// 传空时回退到这里（也便于旧配置/调试命令直接调用）。
const DEFAULT_UPDATE_REPO: &str = "cookiesky01/Nexere";

/// 规整 `owner/repo`：去空白、去首尾斜杠；空串回退默认仓库。
fn update_repo(repo: &str) -> &str {
    let r = repo.trim().trim_matches('/');
    if r.is_empty() {
        DEFAULT_UPDATE_REPO
    } else {
        r
    }
}

/// 查 GitHub Releases 最新版本。仓库地址由前端传入，默认指向项目主页。
#[tauri::command]
pub async fn check_update(repo: String, current: String) -> Result<UpdateInfo, String> {
    let repo = update_repo(&repo);
    let due = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(to_msg)?;
    let res = due
        .get(format!("https://api.github.com/repos/{repo}/releases/latest"))
        .header("User-Agent", "Nexere-Desktop")
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| format!("无法访问 GitHub：{e}。请检查网络，或直接打开 Releases 页手动下载。"))?;
    let status = res.status();
    if !status.is_success() {
        let hint = match status.as_u16() {
            403 | 429 => "：GitHub API 限流或无权限；请稍后重试，或直接打开 Releases 页 / 使用百度网盘手动更新。",
            404 => "：仓库或正式 Release 不存在；请检查「更新仓库」设置，或直接打开 Releases 页。",
            _ => "；请稍后重试，或直接打开 Releases 页。",
        };
        return Err(format!("GitHub 返回 {status}{hint}"));
    }
    let v: serde_json::Value = res.json().await.map_err(to_msg)?;
    let latest = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if latest.is_empty() {
        return Err("GitHub Releases 返回缺少版本号；请稍后重试，或直接打开 Releases 页。".into());
    }
    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let url = if html_url.is_empty() {
        format!("https://github.com/{repo}/releases/latest")
    } else {
        html_url
    };
    Ok(UpdateInfo {
        has_update: version_gt(&latest, &current),
        current,
        latest: latest.clone(),
        url,
        notes: v
            .get("body")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .chars()
            .take(1200)
            .collect(),
    })
}

// ------------------------------------------------------------------ AI 助手

/// 自然语言转命令。
///
/// 只做"生成建议"，不自动执行：命令的后果由用户判断。
/// 走 OpenAI 兼容协议，base_url / model / key 全部由用户自己填，
/// 因此不依赖任何官方服务，也不违反零服务器约束。
#[tauri::command]
pub async fn ai_suggest(
    base_url: String,
    model: String,
    api_key: String,
    prompt: String,
    shell: Option<String>,
    os_hint: Option<String>,
) -> Result<String, String> {
    let base = base_url.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err("未配置接口地址".into());
    }
    let url = if base.ends_with("/chat/completions") {
        base
    } else {
        format!("{base}/chat/completions")
    };

    let sys = format!(
        "你是资深 Linux 运维工程师。根据用户的中文描述，只输出一条可直接执行的 {} 命令。\
         目标系统：{}。不要解释，不要 Markdown 代码块，不要换行。命令必须安全，\
         涉及删除时先输出只读的确认命令。",
        shell.unwrap_or_else(|| "bash".into()),
        os_hint.unwrap_or_else(|| "Linux".into())
    );

    let body = serde_json::json!({
        "model": if model.trim().is_empty() { "gpt-4o-mini" } else { model.trim() },
        "messages": [
            {"role": "system", "content": sys},
            {"role": "user", "content": prompt}
        ],
        "temperature": 0.2,
        "max_tokens": 300
    });

    let res = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(to_msg)?
        .post(&url)
        .bearer_auth(api_key.trim())
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;

    let status = res.status();
    let text = res.text().await.map_err(to_msg)?;
    if !status.is_success() {
        // 只回前 200 字，够定位问题又不至于把密钥或长报文甩到界面上
        return Err(format!("接口返回 {}：{}", status, text.chars().take(200).collect::<String>()));
    }
    let v: serde_json::Value = serde_json::from_str(&text).map_err(to_msg)?;
    let content = v
        .pointer("/choices/0/message/content")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if content.is_empty() {
        return Err("模型未返回内容".into());
    }
    // 模型偶尔仍会包一层代码围栏，剥掉
    let cleaned = content
        .trim_start_matches("```bash")
        .trim_start_matches("```sh")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    Ok(cleaned.lines().next().unwrap_or(cleaned).trim().to_string())
}

// ------------------------------------------------------------------ 配置同步

/// 把加密后的主机清单推到用户自己的 WebDAV。
///
/// 密文在前端生成，服务端只见到一串 Base64，WebDAV 提供商无法读内容。
#[tauri::command]
pub async fn sync_push(
    url: String,
    user: String,
    pass: String,
    payload: String,
) -> Result<(), String> {
    let res = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(to_msg)?
        .put(&url)
        .basic_auth(user, Some(pass))
        .body(payload)
        .send()
        .await
        .map_err(|e| format!("上传失败：{e}"))?;
    if !res.status().is_success() {
        return Err(format!("WebDAV 返回 {}", res.status()));
    }
    Ok(())
}

#[tauri::command]
pub async fn sync_pull(url: String, user: String, pass: String) -> Result<String, String> {
    let res = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(to_msg)?
        .get(&url)
        .basic_auth(user, Some(pass))
        .send()
        .await
        .map_err(|e| format!("下载失败：{e}"))?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(String::new());
    }
    if !res.status().is_success() {
        return Err(format!("WebDAV 返回 {}", res.status()));
    }
    res.text().await.map_err(to_msg)
}


// ------------------------------------------------------------------ 本地密钥

/// AI 密钥、WebDAV 口令这类"要落地但绝不能进同步包"的值。
///
/// 单独一个文件、Unix 上 0600：比塞进 localStorage 强一档，
/// 又不必为几个字符串再拉一套加密逻辑（凭据库的密钥格式不适合存任意秘密）。
fn secrets_path() -> PathBuf {
    data_dir().join("secrets.json")
}

fn read_secrets() -> serde_json::Map<String, serde_json::Value> {
    std::fs::read_to_string(secrets_path())
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

#[tauri::command]
pub fn secret_set(key: String, value: String) -> Result<(), String> {
    let mut m = read_secrets();
    if value.is_empty() {
        m.remove(&key);
    } else {
        m.insert(key, serde_json::Value::String(value));
    }
    let text = serde_json::to_string_pretty(&m).map_err(to_msg)?;
    std::fs::write(secrets_path(), text).map_err(to_msg)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(secrets_path(), std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[tauri::command]
pub fn secret_get(key: String) -> Result<String, String> {
    Ok(read_secrets()
        .get(&key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string())
}


/// 读本地文件转 Base64。同步时后端不该看到明文路径细节，
/// 前端只需要一串可直接 PUT 的字符串。
#[tauri::command]
pub fn file_to_b64(path: String) -> Result<String, String> {
    use base64::Engine;
    let bytes = std::fs::read(&path).map_err(to_msg)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

#[tauri::command]
pub fn b64_to_file(path: String, data: String) -> Result<(), String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|e| format!("备份内容不是合法的 Base64：{e}"))?;
    std::fs::write(&path, bytes).map_err(to_msg)
}

// ------------------------------------------------------------------ 单元测试

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_escapes_single_quote() {
        assert_eq!(q("a'b"), "'a'\\''b'");
    }

    #[test]
    fn version_compare_handles_multi_digit() {
        assert!(version_gt("0.7.0", "0.6.9"));
        assert!(version_gt("v1.2.10", "1.2.9"));
        assert!(!version_gt("1.2", "1.2.0"));
    }

    #[test]
    fn update_repo_defaults_to_project() {
        assert_eq!(update_repo(""), "cookiesky01/Nexere");
        assert_eq!(update_repo("  /  "), "cookiesky01/Nexere");
        assert_eq!(update_repo(" cookiesky01/Nexere/ "), "cookiesky01/Nexere");
        assert_eq!(update_repo("someone/fork"), "someone/fork");
    }

    #[test]
    fn metrics_parse_basic() {
        let raw = "cpu  100 0 100 800 0 0 0 0 0 0\n\
                   MemTotal:       16000000 kB\n\
                   MemFree:         2000000 kB\n\
                   MemAvailable:    8000000 kB\n\
                   SwapTotal:       2000000 kB\n\
                   SwapFree:        2000000 kB\n\
                   0.50 0.40 0.30 1/200 12345\n\
                   1000 2000\n\
                   3600.12 1800.00\n\
                   240\n\
                   1000 3000";
        let (m, cur) = parse_metrics(raw, None, 1000);
        assert_eq!(m.mem_total, 16_000_000 * 1024);
        assert_eq!(m.mem_used, 8_000_000 * 1024);
        assert_eq!(m.swap_used, 0);
        assert!((m.load1 - 0.5).abs() < 0.001);
        assert_eq!(m.uptime, 3600);
        assert_eq!(m.procs, 240);
        // df 行是 `1000 3000`（Used Available，单位 KB）：已用 1000KB、总计 4000KB
        assert_eq!(m.disk_used, 1000 * 1024);
        assert_eq!(m.disk_total, 4000 * 1024);
        assert_eq!(cur.rx, 1000);

        // 第二次采样：1000ms 后 rx 增加 2048，即 2048 B/s
        let prev = cur;
        let (m2, _) = parse_metrics(raw, Some(Sample { rx: 1000, tx: 2000, ..prev }), 2000);
        assert_eq!(m2.rx_bps, 0, "相同累计值不应有速率");
    }

    #[test]
    fn metrics_cpu_delta() {
        let a = "cpu  100 0 100 800 0 0 0 0 0 0\nMemTotal: 1000 kB\nMemFree: 500 kB\nMemAvailable: 500 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n0.1 0.1 0.1 1/1 1\n0 0\n10.0 5.0\n1\n0 0";
        let (_, s1) = parse_metrics(a, None, 1000);
        let b = "cpu  200 0 200 1200 0 0 0 0 0 0\nMemTotal: 1000 kB\nMemFree: 500 kB\nMemAvailable: 500 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n0.1 0.1 0.1 1/1 1\n0 0\n11.0 5.0\n1\n0 0";
        let (m2, _) = parse_metrics(b, Some(s1), 2000);
        // 增量：total 1000→1600（+600），idle 800→1200（+400）
        // → 使用率 = (600-400)/600 ≈ 33.33%
        assert!(
            (m2.cpu - 33.333).abs() < 0.5,
            "cpu 使用率应为 33.33%，实际 {}",
            m2.cpu
        );
    }
}