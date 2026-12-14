//! 主机指纹库（TOFU：Trust On First Use）。
//!
//! 第一次连接某台主机时记录它的公钥指纹；之后每次连接都对比。
//! 指纹变化通常意味着：服务器重装了，或者——有人在中间人攻击。
//! 两种情况都必须让用户自己确认，所以这里只负责「发现」，不负责「放过」。

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct KnownHosts {
    /// `host:port` -> `SHA256:xxxx` 形式的指纹
    entries: HashMap<String, String>,
    /// 内部使用，序列化时忽略
    #[serde(skip)]
    path: Option<PathBuf>,
    /// 加载失败时保留原因（文件损坏/读不了）。非 `None` 时 `verify` 与 `save`
    /// 都会拒绝：安全功能宁可明确报错，也不能把"库读坏了"当成"首次运行"，
    /// 否则任何主机密钥都会被自动信任并覆盖掉原有记录。
    #[serde(skip)]
    load_error: Option<String>,
}

/// 损坏文件备份路径：`known_hosts.json` -> `known_hosts.json.corrupt-<秒级时间戳>`。
fn corrupt_backup_path(path: &Path) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".corrupt-{stamp}"));
    PathBuf::from(name)
}

impl KnownHosts {
    /// 默认路径 `~/.nexere/known_hosts.json`
    pub fn default_path() -> PathBuf {
        crate::config_dir().join("known_hosts.json")
    }

    /// 从磁盘加载。
    ///
    /// - 文件不存在：空库（首次运行，允许 TOFU）
    /// - 解析失败：**不是**首次运行。复制一份到 `<path>.corrupt-<ts>` 留证，
    ///   原文件保持不动（下次启动依旧失败关闭），并记录 `load_error`；
    ///   之后的 `verify` / `save` 都返回错误，绝不自动 TOFU 或覆盖原库。
    /// - 其它读取错误（权限、磁盘等）：同样记录 `load_error` 并拒绝自动 TOFU。
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let (entries, load_error) = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<HashMap<String, String>>(&text) {
                Ok(entries) => (entries, None),
                Err(e) => {
                    let backup = corrupt_backup_path(&path);
                    let note = match std::fs::copy(&path, &backup) {
                        Ok(_) => format!("损坏的文件已备份到 {}", backup.display()),
                        Err(be) => format!("备份损坏文件失败：{be}"),
                    };
                    let msg = format!(
                        "主机指纹库 {} 已损坏（{e}），已拒绝连接并停止自动记录新指纹；{note}。请修复该文件，或确认后手动删除它再重连。",
                        path.display()
                    );
                    (HashMap::new(), Some(msg))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (HashMap::new(), None),
            Err(e) => {
                let msg = format!(
                    "读取主机指纹库 {} 失败（{e}），已拒绝连接并停止自动记录新指纹；请检查文件权限后重试。",
                    path.display()
                );
                (HashMap::new(), Some(msg))
            }
        };
        Self {
            entries,
            path: Some(path),
            load_error,
        }
    }

    /// 从默认路径加载
    pub fn load_default() -> Self {
        Self::load(Self::default_path())
    }

    /// 加载阶段是否出错（文件损坏 / 读不了）。供上层提前提示或直接拒绝连接。
    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// 查询已记录的指纹
    pub fn get(&self, host_key: &str) -> Option<&str> {
        self.entries.get(host_key).map(|s| s.as_str())
    }

    /// 记录/覆盖指纹
    pub fn insert(&mut self, host_key: impl Into<String>, fingerprint: impl Into<String>) {
        self.entries.insert(host_key.into(), fingerprint.into());
    }

    /// 删除一条记录（用户明确接受指纹变更后调用）
    pub fn remove(&mut self, host_key: &str) -> Option<String> {
        self.entries.remove(host_key)
    }

    /// 写回磁盘。目录不存在时自动创建。
    ///
    /// 加载阶段出过错时拒绝写入：原文件还留在磁盘上（或本来就读不了），
    /// 这时写回只会把损坏/未知的旧记录覆盖掉，等于绕过失败关闭。
    pub fn save(&self) -> Result<()> {
        if let Some(err) = &self.load_error {
            return Err(Error::Other(err.clone()));
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json =
            serde_json::to_string_pretty(&self.entries).map_err(|e| Error::Other(e.to_string()))?;
        // 先写临时文件再原子替换，避免写一半断电把指纹库写坏
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// 校验一次连接：返回 Ok(true) 表示可以继续。
    ///
    /// - 指纹库加载失败：直接报错（不自动 TOFU，也不放行）
    /// - 没有记录：TOFU，记录后放行
    /// - 记录一致：放行
    /// - 记录不一致：返回 `HostKeyMismatch`，绝不自动放行
    pub fn verify(&mut self, host_key: &str, fingerprint: &str) -> Result<bool> {
        if let Some(err) = &self.load_error {
            return Err(Error::Other(err.clone()));
        }
        match self.entries.get(host_key) {
            None => {
                self.insert(host_key.to_string(), fingerprint.to_string());
                Ok(true)
            }
            Some(known) if known == fingerprint => Ok(true),
            Some(known) => Err(Error::HostKeyMismatch {
                host: host_key.to_string(),
                expected: known.clone(),
                actual: fingerprint.to_string(),
            }),
        }
    }
}

/// 由公钥字节算出一个可读的指纹：`SHA256:<hex>`
pub fn fingerprint_of(public_key_blob: &[u8]) -> String {
    let digest = Sha256::digest(public_key_blob);
    format!("SHA256:{}", hex::encode(digest))
}

/// 判断路径是否存在（小工具，避免调用方再 import std::path）
pub fn path_exists(path: &Path) -> bool {
    path.exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tofu_records_first_time() {
        let mut kh = KnownHosts::default();
        assert!(kh.verify("example.com:22", "SHA256:aaa").unwrap());
        assert_eq!(kh.get("example.com:22"), Some("SHA256:aaa"));
    }

    #[test]
    fn same_key_passes() {
        let mut kh = KnownHosts::default();
        kh.insert("h:22", "SHA256:aaa");
        assert!(kh.verify("h:22", "SHA256:aaa").unwrap());
    }

    #[test]
    fn changed_key_is_rejected() {
        let mut kh = KnownHosts::default();
        kh.insert("h:22", "SHA256:aaa");
        let err = kh.verify("h:22", "SHA256:bbb").unwrap_err();
        assert!(matches!(err, Error::HostKeyMismatch { .. }));
    }

    #[test]
    fn fingerprint_is_stable() {
        assert_eq!(fingerprint_of(b"abc"), fingerprint_of(b"abc"));
        assert!(fingerprint_of(b"abc").starts_with("SHA256:"));
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nexere-kh-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn temp_path(name: &str) -> PathBuf {
        temp_dir(name).join("known_hosts.json")
    }

    fn corrupt_backups(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().contains(".corrupt-"))
                    .unwrap_or(false)
            })
            .collect()
    }

    #[test]
    fn corrupt_file_refuses_tofu_and_keeps_backup() {
        // 关键安全回归：损坏的指纹库绝不能被当成"空库/首次运行"，
        // 否则任何主机密钥都会被自动信任并覆盖掉原有记录。
        let path = temp_path("corrupt");
        let original = "{ this is not json";
        std::fs::write(&path, original).unwrap();

        let mut kh = KnownHosts::load(&path);
        assert!(kh.load_error().is_some());
        let err = kh.verify("evil.example:22", "SHA256:attacker").unwrap_err();
        assert!(matches!(err, Error::Other(_)), "应返回加载错误而不是放行");
        // 再试一次也不能把攻击者指纹记进去
        assert!(kh.verify("evil.example:22", "SHA256:attacker").is_err());
        // 拒绝写回，避免覆盖掉原库
        assert!(kh.save().is_err());

        // 原文件保持不动（下次启动仍失败关闭），另有一份 .corrupt-<ts> 备份
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let backups = corrupt_backups(path.parent().unwrap());
        assert_eq!(backups.len(), 1, "应保留一份 .corrupt-<ts> 备份");
        assert_eq!(std::fs::read_to_string(&backups[0]).unwrap(), original);
    }

    #[test]
    fn missing_file_is_first_run_and_allows_tofu() {
        let path = temp_path("missing");
        assert!(!path.exists());

        let mut kh = KnownHosts::load(&path);
        assert!(kh.load_error().is_none(), "文件不存在才是首次运行");
        assert!(kh.verify("h:22", "SHA256:aaa").unwrap());
        kh.save().unwrap();

        let reloaded = KnownHosts::load(&path);
        assert_eq!(reloaded.get("h:22"), Some("SHA256:aaa"));
    }

    #[test]
    fn unreadable_path_is_not_treated_as_first_run() {
        // 路径指向目录：read_to_string 会失败且不是 NotFound，同样必须失败关闭
        let dir = temp_dir("as-dir");
        let mut kh = KnownHosts::load(&dir);
        assert!(
            kh.load_error().is_some(),
            "读取失败（非 NotFound）不能当成首次运行"
        );
        assert!(kh.verify("h:22", "SHA256:aaa").is_err());
        assert!(kh.save().is_err());
    }
}
