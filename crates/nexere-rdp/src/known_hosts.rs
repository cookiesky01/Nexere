//! RDP 服务器证书指纹库（TOFU，首次信任）。
//!
//! Windows 的远程桌面默认使用自签名证书，没有公共 CA 可校验。这里采用
//! SSH 同样的信任模型：首次连接时记录证书的 SHA-256 指纹，之后每次连接
//! 都在发送凭据（NLA/CredSSP）之前比对；指纹变化直接拒绝连接，由界面让
//! 用户确认后再更新记录。
//!
//! 文件位置由调用方显式传入，桌面端使用 `~/.nexere/rdp_known_hosts.json`。
//! 指纹统一存成 `AA:BB:...` 的大写十六进制形式，便于人眼比对。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context as _, Result};
use serde::{Deserialize, Serialize};

fn default_version() -> u32 {
    1
}

#[derive(Debug, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    hosts: BTreeMap<String, String>,
}

impl Default for StoreFile {
    fn default() -> Self {
        Self {
            version: default_version(),
            hosts: BTreeMap::new(),
        }
    }
}

/// 把 `host` + `port` 规范化成指纹库里的键。
///
/// 主机名大小写不敏感、去掉末尾的点；IPv6 字面量加方括号，避免冒号歧义。
pub fn host_key(host: &str, port: u16) -> String {
    let mut h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if h.starts_with('[') && h.ends_with(']') {
        h = h[1..h.len() - 1].to_string();
    }
    if h.contains(':') {
        format!("[{h}]:{port}")
    } else {
        format!("{h}:{port}")
    }
}

/// 把用户/文件里的指纹规范成 `AA:BB:...` 形式。
///
/// 接受带冒号、空格或连字符的 SHA-256 十六进制串；不是 32 字节（64 个
/// 十六进制字符）时返回 `None`，避免把半截/错误值写进信任库。
pub fn normalize_fingerprint(input: &str) -> Option<String> {
    let compact: String = input
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | ' ' | '\t' | '\n' | '\r'))
        .collect();
    if compact.len() != 64 || !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let upper = compact.to_ascii_uppercase();
    Some(
        upper
            .as_bytes()
            .chunks(2)
            .map(|pair| std::str::from_utf8(pair).unwrap_or(""))
            .collect::<Vec<_>>()
            .join(":"),
    )
}

/// 比较两个指纹是否表示同一张证书（忽略大小写、冒号与空白）。
pub fn fingerprint_matches(expected: &str, actual: &str) -> bool {
    match (
        normalize_fingerprint(expected),
        normalize_fingerprint(actual),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// 一台主机的证书指纹记录。
#[derive(Debug, Clone)]
pub struct RdpKnownHosts {
    path: PathBuf,
    hosts: BTreeMap<String, String>,
}

/// 损坏文件备份路径：`rdp_known_hosts.json` -> `rdp_known_hosts.json.corrupt-<秒级时间戳>`。
fn corrupt_backup_path(path: &Path) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".corrupt-{stamp}"));
    PathBuf::from(name)
}

impl RdpKnownHosts {
    /// 从文件加载。文件不存在视为空库；文件损坏返回错误（安全功能宁可
    /// 明确报错，也不能悄悄当成"没有记录"而绕过指纹校验）。
    ///
    /// 解析失败时额外复制一份 `<path>.corrupt-<ts>` 留证；原文件保持不动，
    /// 这样用户重试连接时依旧失败关闭，不会因为一次损坏就退化成首次 TOFU。
    pub fn load(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let hosts = match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<StoreFile>(&text) {
                Ok(file) => file.hosts,
                Err(e) => {
                    let backup = corrupt_backup_path(&path);
                    let note = match fs::copy(&path, &backup) {
                        Ok(_) => format!("损坏的文件已备份到 {}", backup.display()),
                        Err(be) => format!("备份损坏文件失败：{be}"),
                    };
                    return Err(anyhow!(
                        "RDP 指纹库格式错误：{}（{e}）；{note}。请修复该文件，或确认后手动删除它再重连",
                        path.display()
                    ));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => {
                return Err(e).with_context(|| format!("读取 RDP 指纹库失败：{}", path.display()))
            }
        };
        Ok(Self { path, hosts })
    }

    /// 已记录的主机指纹。
    pub fn get(&self, host: &str, port: u16) -> Option<&str> {
        self.hosts.get(&host_key(host, port)).map(String::as_str)
    }

    /// 写入/更新一台主机的指纹，并立即落盘；返回规范化后的指纹。
    pub fn set(&mut self, host: &str, port: u16, fingerprint: &str) -> Result<String> {
        let canonical = normalize_fingerprint(fingerprint)
            .ok_or_else(|| anyhow!("证书指纹格式不正确（应为 64 位 SHA-256 十六进制）"))?;
        self.hosts.insert(host_key(host, port), canonical.clone());
        self.save()?;
        Ok(canonical)
    }

    /// 删除一台主机的记录；不存在时返回 false。
    pub fn remove(&mut self, host: &str, port: u16) -> Result<bool> {
        let removed = self.hosts.remove(&host_key(host, port)).is_some();
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// 当前文件路径。
    /// 全部已信任条目，按 key 排序，供桌面端设置页管理。
    pub fn entries(&self) -> Vec<(String, String)> {
        self.hosts
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建 RDP 指纹库目录失败：{}", parent.display()))?;
        }
        let file = StoreFile {
            version: default_version(),
            hosts: self.hosts.clone(),
        };
        let text = serde_json::to_string_pretty(&file)?;
        // 先写临时文件再改名，避免写到一半掉电留下半个 JSON 让所有 RDP 都连不上。
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, text).with_context(|| format!("写入 RDP 指纹库失败：{}", tmp.display()))?;
        if let Err(e) = fs::rename(&tmp, &self.path) {
            let _ = fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("更新 RDP 指纹库失败：{}", self.path.display()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nexere-rdp-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.join("rdp_known_hosts.json")
    }

    #[test]
    fn host_key_normalizes_and_brackets_ipv6() {
        assert_eq!(host_key("Example.COM.", 3389), "example.com:3389");
        assert_eq!(host_key(" 10.0.0.5 ", 3389), "10.0.0.5:3389");
        assert_eq!(host_key("fe80::1", 3389), "[fe80::1]:3389");
        assert_eq!(host_key("[fe80::1]", 3389), "[fe80::1]:3389");
    }

    #[test]
    fn fingerprint_normalization_accepts_common_spellings() {
        let fp = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";
        let compact = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        assert_eq!(normalize_fingerprint(fp).unwrap(), fp);
        assert_eq!(normalize_fingerprint(compact).unwrap(), fp);
        assert_eq!(normalize_fingerprint(&fp.to_ascii_lowercase()).unwrap(), fp);
        assert!(normalize_fingerprint("AB:CD").is_none());
        assert!(normalize_fingerprint(&"G".repeat(64)).is_none());
    }

    #[test]
    fn fingerprint_comparison_ignores_case_and_separators() {
        let fp = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";
        let compact = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        assert!(fingerprint_matches(fp, compact));
        assert!(!fingerprint_matches(fp, &compact.replace('a', "b")));
        assert!(!fingerprint_matches("", fp));
    }

    #[test]
    fn store_roundtrip_and_remove() {
        let path = temp_path("roundtrip");
        let fp = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";

        let mut store = RdpKnownHosts::load(&path).unwrap();
        assert!(store.get("10.0.0.5", 3389).is_none());
        assert_eq!(store.set("10.0.0.5", 3389, fp).unwrap(), fp);
        assert!(store.get("10.0.0.5", 3389).is_some());

        // 重新加载确认已落盘
        let mut reloaded = RdpKnownHosts::load(&path).unwrap();
        assert_eq!(reloaded.get("10.0.0.5", 3389), Some(fp));
        assert!(reloaded.remove("10.0.0.5", 3389).unwrap());
        assert!(!reloaded.remove("10.0.0.5", 3389).unwrap());
        let empty = RdpKnownHosts::load(&path).unwrap();
        assert!(empty.get("10.0.0.5", 3389).is_none());
    }

    #[test]
    fn store_rejects_malformed_fingerprint_without_writing() {
        let path = temp_path("bad");
        let mut store = RdpKnownHosts::load(&path).unwrap();
        assert!(store.set("10.0.0.5", 3389, "not-a-fingerprint").is_err());
        assert!(!path.exists());
    }

    #[test]
    fn corrupt_store_is_an_error_not_empty() {
        let path = temp_path("corrupt");
        let original = "{ not json";
        fs::write(&path, original).unwrap();
        assert!(RdpKnownHosts::load(&path).is_err());

        // 损坏文件必须保留证据：原文件不动（重试仍失败关闭）+ 一份 .corrupt-<ts> 备份
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let dir = path.parent().unwrap();
        let backups: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().contains(".corrupt-"))
                    .unwrap_or(false)
            })
            .collect();
        assert_eq!(backups.len(), 1, "应保留一份 .corrupt-<ts> 备份");
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), original);
    }

    #[test]
    fn entries_lists_sorted_pairs() {
        let dir = std::env::temp_dir().join(format!("nexere-kh-entries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rdp_known_hosts.json");
        let mut store = RdpKnownHosts::load(&path).unwrap();
        store.set("b.example.com", 3389, &"ab".repeat(32)).unwrap();
        store.set("a.example.com", 3389, &"cd".repeat(32)).unwrap();
        let entries = store.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, "a.example.com:3389");
        assert_eq!(entries[1].0, "b.example.com:3389");
        store.remove("a.example.com", 3389).unwrap();
        assert_eq!(store.entries().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
