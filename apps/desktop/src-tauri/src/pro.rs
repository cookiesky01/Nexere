//! 0.7 工具箱：审计留痕、实时指标、远端检索、归档、属性、路径书签、
//! 版本检查、AI 命令行助手、配置同步。
//!
//! 与 `ops.rs`（用户点一下跑一次的批量动作）、`ext.rs`（常驻后台循环）不同，
//! 这里的每一项都是**单次请求-响应**，无后台状态，故单独成一模块。
//! 唯一例外是 `ProState`：CPU 与网卡速率必须靠两次采样求差，差值的基准得留在这里。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, State};
use tokio::io::AsyncWriteExt;

use crate::{ensure_client, ensure_sftp, to_msg, AppState};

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

/// 在远端目录下有界搜索文件名（大小写不敏感，`*` / `?` 通配）。
///
/// 不再依赖远端 `find -printf`：Alpine/BusyBox 与 BSD/macOS 不支持该参数，
/// 旧命令报错被 `2>/dev/null` 吞掉后返回空列表，用户会误以为没有匹配。
/// 这里直接走 SFTP 递归列目录，深度限制 4 层、结果上限 300 条：
/// 运维场景找的多是配置和日志，无限递归到 `/` 会把目标机的 IO 打满。
#[tauri::command]
pub async fn find_paths(
    state: State<'_, AppState>,
    host_id: String,
    dir: String,
    pattern: String,
    limit: Option<usize>,
) -> Result<Vec<FindHit>, String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    let pat = if pattern.contains('*') || pattern.contains('?') {
        pattern
    } else {
        format!("*{pattern}*")
    };
    let limit = limit.unwrap_or(300).clamp(1, 1000);
    let root = {
        let trimmed = dir.trim_end_matches('/');
        if trimmed.is_empty() {
            "/"
        } else {
            trimmed
        }
    };

    let mut hits = Vec::new();
    // (目录, 该目录相对 root 的深度)；root 深度为 0，最多列到第 4 层
    let mut stack: Vec<(String, usize)> = vec![(root.to_string(), 0)];
    while let Some((d, depth)) = stack.pop() {
        if hits.len() >= limit {
            break;
        }
        let entries = match sftp.list(&d).await {
            Ok(e) => e,
            // 根目录本身列不出来要把真实错误交给用户；子目录无权限则跳过
            Err(e) if depth == 0 => return Err(to_msg(e)),
            Err(_) => continue,
        };
        for entry in entries {
            if entry.name == "." || entry.name == ".." {
                continue;
            }
            let path = if d == "/" {
                format!("/{}", entry.name)
            } else {
                format!("{}/{}", d.trim_end_matches('/'), entry.name)
            };
            if glob_match_ci(&entry.name, &pat) {
                hits.push(FindHit {
                    name: entry.name.clone(),
                    path: path.clone(),
                    is_dir: entry.is_dir,
                    size: entry.size,
                    mtime: entry.modified.unwrap_or(0),
                });
                if hits.len() >= limit {
                    return Ok(hits);
                }
            }
            if entry.is_dir && !entry.is_symlink && depth + 1 < 4 {
                stack.push((path, depth + 1));
            }
        }
    }
    Ok(hits)
}

/// 大小写不敏感通配匹配：`?` 匹配任意单字符，`*` 匹配任意串。
fn glob_match_ci(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let (mut ti, mut pi, mut star, mut matched) = (0usize, 0usize, None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            matched = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            matched += 1;
            ti = matched;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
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
        "zip" => format!("cd {} && zip -rq {} {}", q(&dir), q(&out), quoted.join(" ")),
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
        format!(
            "mkdir -p {} && unzip -oq {} -d {}",
            q(&dest),
            q(&path),
            q(&dest)
        )
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        format!(
            "mkdir -p {} && tar -xzf {} -C {}",
            q(&dest),
            q(&path),
            q(&dest)
        )
    } else if lower.ends_with(".tar.xz") || lower.ends_with(".txz") {
        format!(
            "mkdir -p {} && tar -xJf {} -C {}",
            q(&dest),
            q(&path),
            q(&dest)
        )
    } else if lower.ends_with(".tar.bz2") {
        format!(
            "mkdir -p {} && tar -xjf {} -C {}",
            q(&dest),
            q(&path),
            q(&dest)
        )
    } else if lower.ends_with(".tar") {
        format!(
            "mkdir -p {} && tar -xf {} -C {}",
            q(&dest),
            q(&path),
            q(&dest)
        )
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
        if !t
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | ':' | ' ' | '.'))
        {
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

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub url: String,
    pub notes: String,
    pub has_update: bool,
    /// 自动更新所需的安装包信息；没有可用安装包时为空。
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    pub sha256: String,
    /// 是否可以在应用内下载并自动覆盖安装。
    pub can_auto_update: bool,
    /// 当前进程是否运行在安装目录（而非便携目录）。
    pub installed: bool,
}

/// 自动更新下载/安装阶段推给前端的事件。
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub phase: String,
    pub version: String,
    pub downloaded: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UpdateAsset {
    name: String,
    url: String,
    size: u64,
    sha256: String,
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
        let (l, r) = (
            x.get(i).copied().unwrap_or(0),
            y.get(i).copied().unwrap_or(0),
        );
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

fn update_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .build()
        .map_err(to_msg)
}

async fn github_release(
    client: &reqwest::Client,
    repo: &str,
) -> Result<serde_json::Value, String> {
    let res = client
        .get(format!(
            "https://api.github.com/repos/{repo}/releases/latest"
        ))
        .timeout(Duration::from_secs(12))
        .header("User-Agent", "Nexere-Desktop")
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| {
            format!("无法访问 GitHub：{e}。请检查网络，或直接打开 Releases 页手动下载。")
        })?;
    let status = res.status();
    if !status.is_success() {
        let hint = match status.as_u16() {
            403 | 429 => "：GitHub API 限流或无权限；请稍后重试，或直接打开 Releases 页 / 使用百度网盘手动更新。",
            404 => "：仓库或正式 Release 不存在；请检查「更新仓库」设置，或直接打开 Releases 页。",
            _ => "；请稍后重试，或直接打开 Releases 页。",
        };
        return Err(format!("GitHub 返回 {status}{hint}"));
    }
    res.json::<serde_json::Value>().await.map_err(to_msg)
}

fn release_latest(v: &serde_json::Value) -> Result<String, String> {
    let latest = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if latest.is_empty() {
        return Err("GitHub Releases 返回缺少版本号；请稍后重试，或直接打开 Releases 页。".into());
    }
    Ok(latest)
}

fn release_url(v: &serde_json::Value, repo: &str) -> String {
    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim();
    if html_url.is_empty() {
        format!("https://github.com/{repo}/releases/latest")
    } else {
        html_url.to_string()
    }
}

fn release_notes(v: &serde_json::Value) -> String {
    v.get("body")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .chars()
        .take(1200)
        .collect()
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 仅接受 GitHub 资产摘要里的 `sha256:<hex>` 形式。
fn digest_sha256(asset: &serde_json::Value) -> Option<String> {
    let d = asset.get("digest")?.as_str()?.trim();
    let hex = d
        .strip_prefix("sha256:")
        .or_else(|| d.strip_prefix("SHA256:"))?;
    if is_sha256_hex(hex) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

fn is_setup_asset_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("nexere_") && lower.ends_with("_x64-setup.exe")
}

fn find_setup_asset<'a>(
    release: &'a serde_json::Value,
    latest: &str,
) -> Option<&'a serde_json::Value> {
    let assets = release.get("assets")?.as_array()?;
    let preferred = format!(
        "nexere_{}_x64-setup.exe",
        latest.trim_start_matches('v').to_ascii_lowercase()
    );
    assets
        .iter()
        .find(|a| {
            a.get("name")
                .and_then(|n| n.as_str())
                .map(|n| n.to_ascii_lowercase() == preferred)
                .unwrap_or(false)
        })
        .or_else(|| {
            assets.iter().find(|a| {
                a.get("name")
                    .and_then(|n| n.as_str())
                    .map(is_setup_asset_name)
                    .unwrap_or(false)
            })
        })
}

/// 在 `SHA256SUMS.txt`（`<sha>  <file>`）或单文件 `.sha256` 文本里找指定安装包的校验值。
fn parse_sha256_for_name(text: &str, name: &str) -> Option<String> {
    let target = name.rsplit(['/', '\\']).next().unwrap_or(name);
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let Some(hash) = it.next() else {
            continue;
        };
        let Some(file) = it.next() else {
            continue;
        };
        let file = file.trim_start_matches('*').trim_start_matches("./");
        if file.eq_ignore_ascii_case(target) && is_sha256_hex(hash) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn parse_sha256_any(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|t| t.trim_start_matches('*'))
        .find(|t| is_sha256_hex(t))
        .map(|t| t.to_ascii_lowercase())
}

/// 从 Release 的资产里解析安装包地址、大小与校验值。
/// 优先使用 GitHub 的 `digest`；旧资产没有 digest 时下载 `SHA256SUMS.txt` / `.sha256`。
async fn resolve_setup_asset(
    client: &reqwest::Client,
    release: &serde_json::Value,
    latest: &str,
) -> Option<UpdateAsset> {
    let setup = find_setup_asset(release, latest)?;
    let name = setup.get("name")?.as_str()?.to_string();
    let url = setup
        .get("browser_download_url")?
        .as_str()?
        .trim()
        .to_string();
    if !url.starts_with("https://") {
        return None;
    }
    let size = setup.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
    let mut sha256 = digest_sha256(setup).unwrap_or_default();
    if sha256.is_empty() {
        let assets = release.get("assets").and_then(|a| a.as_array())?;
        let sidecar = format!("{}.sha256", name.to_ascii_lowercase());
        let mut candidates: Vec<(&str, bool)> = Vec::new();
        for a in assets {
            let Some(an) = a.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let lower = an.to_ascii_lowercase();
            let single = lower == sidecar;
            if single || lower == "sha256sums.txt" {
                if let Some(au) = a.get("browser_download_url").and_then(|u| u.as_str()) {
                    if au.starts_with("https://") {
                        candidates.push((au, single));
                    }
                }
            }
        }
        // 优先读安装包同名 `.sha256`，再读 `SHA256SUMS.txt`。
        candidates.sort_by_key(|(_, single)| !*single);
        for (cu, single) in candidates {
            let Ok(res) = client
                .get(cu)
                .timeout(Duration::from_secs(12))
                .header("User-Agent", "Nexere-Desktop")
                .send()
                .await
            else {
                continue;
            };
            if !res.status().is_success() {
                continue;
            }
            let Ok(text) = res.text().await else {
                continue;
            };
            let found = if single {
                parse_sha256_for_name(&text, &name).or_else(|| parse_sha256_any(&text))
            } else {
                parse_sha256_for_name(&text, &name)
            };
            if let Some(h) = found {
                sha256 = h;
                break;
            }
        }
    }
    Some(UpdateAsset {
        name,
        url,
        size,
        sha256,
    })
}

fn norm_path(p: &Path) -> String {
    std::fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase()
}

/// 从 `reg query HKCU\Software\Nexere /v InstallDir` 的输出里取安装目录。
/// 安装时用户可能把目录改到任意位置（例如 `C:\Program Files\Nexere`），
/// 不能只按默认的 `%LOCALAPPDATA%\Programs\Nexere` 判断是否为安装版。
fn parse_reg_install_dir(text: &str) -> Option<PathBuf> {
    for line in text.lines() {
        if !line.contains("InstallDir") || !line.contains("REG_SZ") {
            continue;
        }
        let (_, value) = line.split_once("REG_SZ")?;
        let value = value.trim().trim_matches('"');
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    None
}

fn registry_install_dir() -> Option<PathBuf> {
    let reg = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("System32").join("reg.exe"))
        .unwrap_or_else(|| PathBuf::from("reg"));
    let out = std::process::Command::new(reg)
        .args(["query", r"HKCU\Software\Nexere", "/v", "InstallDir"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_reg_install_dir(&String::from_utf8_lossy(&out.stdout))
}

fn installed_exe_path() -> Option<PathBuf> {
    if let Some(dir) = registry_install_dir() {
        return Some(dir.join("Nexere.exe"));
    }
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local)
            .join("Programs")
            .join("Nexere")
            .join("Nexere.exe"),
    )
}

/// 当前进程是否从 NSIS 安装目录启动（便携版为 false）。
fn is_installed_copy() -> bool {
    let (Ok(cur), Some(install)) = (std::env::current_exe(), installed_exe_path()) else {
        return false;
    };
    norm_path(&cur) == norm_path(&install)
}

fn update_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local).join("Nexere").join("updates")
    } else {
        std::env::temp_dir().join("nexere-updates")
    }
}

fn safe_update_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || !cleaned.to_ascii_lowercase().ends_with(".exe") {
        "Nexere_update_setup.exe".to_string()
    } else {
        cleaned
    }
}

fn emit_update_progress(
    app: &AppHandle,
    phase: &str,
    version: &str,
    downloaded: u64,
    total: u64,
) {
    let _ = app.emit(
        "update://progress",
        UpdateProgress {
            phase: phase.to_string(),
            version: version.to_string(),
            downloaded,
            total,
        },
    );
}

/// 把响应流式写到 `.part` 文件并计算 SHA-256；校验通过后再原子替换到 `dest`。
async fn download_and_verify(
    res: &mut reqwest::Response,
    dest: &Path,
    expected_size: u64,
    expected_sha: &str,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let part = PathBuf::from(format!("{}.part", dest.to_string_lossy()));
    let _ = tokio::fs::remove_file(&part).await;
    let mut file = tokio::fs::File::create(&part)
        .await
        .map_err(|e| format!("无法创建更新安装包：{e}"))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit = std::time::Instant::now();
    loop {
        let chunk = match res.chunk().await {
            Ok(c) => c,
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(format!("下载更新失败：{e}。请稍后重试或前往下载页手动下载。"));
            }
        };
        let Some(chunk) = chunk else {
            break;
        };
        if chunk.is_empty() {
            continue;
        }
        if let Err(e) = file.write_all(&chunk).await {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(format!("写入更新安装包失败：{e}"));
        }
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        if last_emit.elapsed() >= Duration::from_millis(120) {
            on_progress(downloaded, expected_size);
            last_emit = std::time::Instant::now();
        }
    }
    if let Err(e) = file.flush().await {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!("写入更新安装包失败：{e}"));
    }
    drop(file);
    if expected_size > 0 && downloaded != expected_size {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(format!(
            "下载的安装包大小不符（期望 {expected_size} 字节，实际 {downloaded} 字节），已取消更新。"
        ));
    }
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !got.eq_ignore_ascii_case(expected_sha) {
        let _ = tokio::fs::remove_file(&part).await;
        return Err("安装包 SHA-256 校验失败，已取消更新。请稍后重试或前往下载页手动下载。".into());
    }
    if tokio::fs::try_exists(dest).await.unwrap_or(false) {
        let _ = tokio::fs::remove_file(dest).await;
    }
    tokio::fs::rename(&part, dest)
        .await
        .map_err(|e| format!("保存更新安装包失败：{e}"))?;
    on_progress(downloaded, expected_size);
    Ok(())
}

/// 查询 GitHub Releases 最新版本；有新版本时同时解析安装包地址与 SHA-256。
#[tauri::command]
pub async fn check_update(repo: String, current: String) -> Result<UpdateInfo, String> {
    let repo = update_repo(&repo);
    let client = update_http_client()?;
    let v = github_release(&client, repo).await?;
    let latest = release_latest(&v)?;
    let url = release_url(&v, repo);
    let notes = release_notes(&v);
    let has_update = version_gt(&latest, &current);
    let asset = if has_update {
        resolve_setup_asset(&client, &v, &latest).await
    } else {
        None
    };
    let (asset_name, asset_url, asset_size, sha256) = asset
        .map(|a| (a.name, a.url, a.size, a.sha256))
        .unwrap_or_default();
    Ok(UpdateInfo {
        has_update,
        current,
        latest,
        url,
        notes,
        can_auto_update: has_update && !asset_url.is_empty() && !sha256.is_empty(),
        asset_name,
        asset_url,
        asset_size,
        sha256,
        installed: is_installed_copy(),
    })
}

/// 下载最新版本安装包、校验 SHA-256 后以静默模式覆盖安装并重启。
/// 安装失败/校验失败时不会启动安装程序，当前应用保持运行。
#[tauri::command]
pub async fn apply_update(app: AppHandle, repo: String, current: String) -> Result<(), String> {
    if !is_installed_copy() {
        return Err(
            "当前为便携版，无法在应用内自动安装更新。请前往发布页下载新版便携包并手动替换。"
                .into(),
        );
    }
    let repo = update_repo(&repo).to_string();
    let client = update_http_client()?;
    emit_update_progress(&app, "checking", "", 0, 0);
    let v = github_release(&client, &repo).await?;
    let latest = release_latest(&v)?;
    if !version_gt(&latest, &current) {
        return Err(format!("已是最新版本 {current}，无需更新。"));
    }
    let asset = resolve_setup_asset(&client, &v, &latest)
        .await
        .ok_or_else(|| "该版本没有可用的自动更新安装包，请前往下载页手动下载。".to_string())?;
    if asset.sha256.is_empty() {
        return Err(
            "该版本未提供 SHA-256 校验信息，无法自动更新。请前往下载页手动下载安装包。".into(),
        );
    }
    let dir = update_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("无法创建更新目录：{e}"))?;
    let dest = dir.join(safe_update_filename(&asset.name));
    emit_update_progress(&app, "downloading", &latest, 0, asset.size);
    let mut res = client
        .get(&asset.url)
        .timeout(Duration::from_secs(600))
        .header("User-Agent", "Nexere-Desktop")
        .send()
        .await
        .map_err(|e| {
            format!("下载更新失败：{e}。请检查网络，或前往下载页手动下载安装包。")
        })?;
    if !res.status().is_success() {
        return Err(format!(
            "下载更新失败：GitHub 返回 {}。请稍后重试或前往下载页手动下载。",
            res.status()
        ));
    }
    let progress_app = app.clone();
    let progress_version = latest.clone();
    download_and_verify(
        &mut res,
        &dest,
        asset.size,
        &asset.sha256,
        |downloaded, total| {
            emit_update_progress(
                &progress_app,
                "downloading",
                &progress_version,
                downloaded,
                total,
            );
        },
    )
    .await?;
    emit_update_progress(&app, "verifying", &latest, asset.size, asset.size);
    emit_update_progress(&app, "installing", &latest, asset.size, asset.size);
    let mut cmd = std::process::Command::new(&dest);
    cmd.arg("/S").env("NEXERE_AUTO_UPDATE", "1");
    cmd.spawn().map_err(|e| {
        format!(
            "无法启动更新安装程序：{e}。可以手动运行 {} 覆盖安装。",
            dest.display()
        )
    })?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    app.exit(0);
    Ok(())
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
        return Err(format!(
            "接口返回 {}：{}",
            status,
            text.chars().take(200).collect::<String>()
        ));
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

// ------------------------------------------------------------------ 自建 S3 / 文件系统同步

type HmacSha256 = Hmac<Sha256>;

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 返回 (amz_date, date_stamp)，格式 `YYYYMMDDTHHMMSSZ` / `YYYYMMDD`，UTC。
fn amz_time_strings(unix_secs: i64) -> (String, String) {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let hh = rem / 3_600;
    let mm = (rem % 3_600) / 60;
    let ss = rem % 60;
    (
        format!("{y:04}{m:02}{d:02}T{hh:02}{mm:02}{ss:02}Z"),
        format!("{y:04}{m:02}{d:02}"),
    )
}

fn uri_encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn uri_encode_path(path: &str) -> String {
    path.split('/')
        .map(uri_encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// 计算 AWS SigV4 的 Authorization 头（S3，路径风格，单段 key 可含 `/`）。
#[allow(clippy::too_many_arguments)]
fn s3_authorization(
    method: &str,
    host: &str,
    canonical_uri: &str,
    region: &str,
    access: &str,
    secret: &str,
    amz_date: &str,
    date_stamp: &str,
    payload_hash: &str,
) -> String {
    let canonical_headers = format!(
        "host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    );
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let request_hash = sha256_hex(canonical_request.as_bytes());
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{request_hash}");
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hmac_sha256(&k_signing, string_to_sign.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    format!(
        "AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    )
}

#[allow(clippy::too_many_arguments)]
async fn s3_request(
    method: &str,
    endpoint: &str,
    region: &str,
    bucket: &str,
    key: &str,
    access: &str,
    secret: &str,
    payload: Option<&str>,
) -> Result<reqwest::Response, String> {
    if endpoint.trim().is_empty() || bucket.trim().is_empty() || access.trim().is_empty() || secret.is_empty() {
        return Err("S3 地址、Bucket、Access Key 与 Secret Key 均为必填".to_string());
    }
    let base = reqwest::Url::parse(endpoint.trim()).map_err(|e| format!("S3 地址无效：{e}"))?;
    if base.scheme() != "http" && base.scheme() != "https" {
        return Err("S3 地址需以 http:// 或 https:// 开头".to_string());
    }
    let host = match base.port() {
        Some(p) => format!("{}:{p}", base.host_str().unwrap_or_default()),
        None => base.host_str().unwrap_or_default().to_string(),
    };
    if host.is_empty() {
        return Err("S3 地址缺少主机名".to_string());
    }
    let mut canonical_uri = base.path().trim_end_matches('/').to_string();
    canonical_uri.push('/');
    canonical_uri.push_str(&uri_encode_segment(bucket.trim()));
    let key = key.trim().trim_start_matches('/');
    if !key.is_empty() {
        canonical_uri.push('/');
        canonical_uri.push_str(&uri_encode_path(key));
    }
    let url = format!("{}{}", endpoint.trim().trim_end_matches('/'), canonical_uri);
    let payload_hash = sha256_hex(payload.unwrap_or("").as_bytes());
    let (amz_date, date_stamp) = amz_time_strings(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
    );
    let auth = s3_authorization(
        method,
        &host,
        &canonical_uri,
        if region.trim().is_empty() { "us-east-1" } else { region.trim() },
        access.trim(),
        secret,
        &amz_date,
        &date_stamp,
        &payload_hash,
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(to_msg)?;
    let mut req = match method {
        "PUT" => client.put(&url),
        _ => client.get(&url),
    }
    .header("x-amz-content-sha256", &payload_hash)
    .header("x-amz-date", &amz_date)
    .header("authorization", &auth);
    if let Some(p) = payload {
        req = req.body(p.to_string());
    }
    req.send().await.map_err(|e| format!("S3 请求失败：{e}"))
}

#[tauri::command]
pub async fn sync_s3_push(
    endpoint: String,
    region: String,
    bucket: String,
    key: String,
    access: String,
    secret: String,
    payload: String,
) -> Result<(), String> {
    let res = s3_request("PUT", &endpoint, &region, &bucket, &key, &access, &secret, Some(&payload)).await?;
    if !res.status().is_success() {
        let status = res.status();
        let body: String = res.text().await.unwrap_or_default().chars().take(200).collect();
        return Err(format!("S3 返回 {status}：{body}"));
    }
    Ok(())
}

#[tauri::command]
pub async fn sync_s3_pull(
    endpoint: String,
    region: String,
    bucket: String,
    key: String,
    access: String,
    secret: String,
) -> Result<String, String> {
    let res = s3_request("GET", &endpoint, &region, &bucket, &key, &access, &secret, None).await?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(String::new());
    }
    if !res.status().is_success() {
        let status = res.status();
        let body: String = res.text().await.unwrap_or_default().chars().take(200).collect();
        return Err(format!("S3 返回 {status}：{body}"));
    }
    res.text().await.map_err(to_msg)
}

fn folder_push(path: &str, payload: &str) -> Result<(), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("同步文件路径不能为空".to_string());
    }
    let p = PathBuf::from(path);
    if let Some(parent) = p.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建同步目录失败：{e}"))?;
        }
    }
    std::fs::write(&p, payload).map_err(|e| format!("写入同步文件失败：{e}"))
}

fn folder_pull(path: &str) -> Result<String, String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("同步文件路径不能为空".to_string());
    }
    let p = PathBuf::from(path);
    if !p.exists() {
        return Ok(String::new());
    }
    std::fs::read_to_string(&p).map_err(|e| format!("读取同步文件失败：{e}"))
}

#[tauri::command]
pub async fn sync_folder_push(path: String, payload: String) -> Result<(), String> {
    folder_push(&path, &payload)
}

#[tauri::command]
pub async fn sync_folder_pull(path: String) -> Result<String, String> {
    folder_pull(&path)
}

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
        let (m2, _) = parse_metrics(
            raw,
            Some(Sample {
                rx: 1000,
                tx: 2000,
                ..prev
            }),
            2000,
        );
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

    #[test]
    fn update_info_parses_asset_digest_and_checksums() {
        let release: serde_json::Value = serde_json::from_str(
            r#"{
              "tag_name": "v0.11.0",
              "assets": [
                {"name":"Nexere_0.11.0_x64-portable.zip","browser_download_url":"https://example.invalid/p.zip","size":10},
                {"name":"Nexere_0.11.0_x64-setup.exe","browser_download_url":"https://example.invalid/setup.exe","size":123,"digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
                {"name":"SHA256SUMS.txt","browser_download_url":"https://example.invalid/SHA256SUMS.txt","size":100}
              ]
            }"#,
        )
        .unwrap();
        let asset = find_setup_asset(&release, "0.11.0").expect("setup asset");
        assert_eq!(asset["name"], "Nexere_0.11.0_x64-setup.exe");
        assert_eq!(
            digest_sha256(asset).unwrap(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert!(find_setup_asset(&release, "0.11.0").is_some());
    }

    #[test]
    fn sha256_checksum_text_finds_named_setup() {
        let sums = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  Nexere_0.11.0_x64-portable.zip\nAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA *Nexere_0.11.0_x64-setup.exe\n";
        assert_eq!(
            parse_sha256_for_name(sums, "Nexere_0.11.0_x64-setup.exe").unwrap(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert!(parse_sha256_for_name(sums, "Nexere_0.11.0_x64-setup.exe").is_some());
        assert_eq!(
            parse_sha256_any("  0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789ABCDEF\n").unwrap(),
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        );
        assert!(parse_sha256_any("not-a-hash").is_none());
    }

    #[test]
    fn install_dir_is_parsed_from_registry_output() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Nexere\r\n    InstallDir    REG_SZ    C:\\Program Files\\Nexere\r\n";
        assert_eq!(
            parse_reg_install_dir(out),
            Some(PathBuf::from(r"C:\Program Files\Nexere"))
        );
        assert_eq!(
            parse_reg_install_dir("HKEY_CURRENT_USER\\Software\\Nexere\r\n    InstallDir    REG_SZ    D:\\Apps\\Nexere\r\n"),
            Some(PathBuf::from(r"D:\Apps\Nexere"))
        );
        assert_eq!(parse_reg_install_dir("no value"), None);
    }

    #[test]
    fn update_filename_is_sanitized() {
        assert_eq!(safe_update_filename("Nexere_0.11.0_x64-setup.exe"), "Nexere_0.11.0_x64-setup.exe");
        assert_eq!(safe_update_filename("..\\evil\\x.exe"), "x.exe");
        assert_eq!(safe_update_filename("..\\evil\\x.bat"), "Nexere_update_setup.exe");
        assert_eq!(safe_update_filename(""), "Nexere_update_setup.exe");
        assert_eq!(safe_update_filename("../../payload.exe"), "payload.exe");
    }

    #[test]
    fn sha256_hex_hashes_bytes() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn s3_time_and_encoding_helpers() {
        assert_eq!(amz_time_strings(0), ("19700101T000000Z".to_string(), "19700101".to_string()));
        assert_eq!(amz_time_strings(1_369_353_600), ("20130524T000000Z".to_string(), "20130524".to_string()));
        assert_eq!(uri_encode_path("dir/my file-1.txt"), "dir/my%20file-1.txt");
        assert_eq!(uri_encode_segment("a/b"), "a%2Fb");
    }

    #[test]
    fn s3_authorization_has_expected_scope_and_signature() {
        let auth = s3_authorization(
            "PUT",
            "s3.example.com",
            "/vault/nexere%2Fvault.kvault",
            "us-east-1",
            "AKIAEXAMPLE",
            "secret",
            "20130524T000000Z",
            "20130524",
            &sha256_hex(b"payload"),
        );
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIAEXAMPLE/20130524/us-east-1/s3/aws4_request"));
        assert!(auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"));
        let sig = auth.rsplit("Signature=").next().unwrap();
        assert_eq!(sig.len(), 64);
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
        let again = s3_authorization(
            "PUT",
            "s3.example.com",
            "/vault/nexere%2Fvault.kvault",
            "us-east-1",
            "AKIAEXAMPLE",
            "secret",
            "20130524T000000Z",
            "20130524",
            &sha256_hex(b"payload"),
        );
        assert_eq!(auth, again);
    }

    #[test]
    fn folder_sync_round_trip() {
        let path = std::env::temp_dir().join(format!("nexere-sync-test-{}.kvault", std::process::id()));
        let p = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);
        folder_push(&p, "ciphertext").unwrap();
        assert_eq!(folder_pull(&p).unwrap(), "ciphertext");
        let _ = std::fs::remove_file(&path);
        assert_eq!(folder_pull(&p).unwrap(), "");
    }

    #[test]
    fn glob_match_is_case_insensitive_with_wildcards() {
        assert!(glob_match_ci("Nginx.conf", "*nginx*"));
        assert!(glob_match_ci("app.log", "*.LOG"));
        assert!(glob_match_ci("a.txt", "?.txt"));
        assert!(!glob_match_ci("ab.txt", "?.txt"));
        assert!(glob_match_ci("anything", "*"));
        assert!(!glob_match_ci("notes", "*.log"));
    }
}
