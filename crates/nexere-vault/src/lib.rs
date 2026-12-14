//! # nexere-vault
//!
//! 本地加密凭据库。
//!
//! ## 为什么不用系统钥匙串
//!
//! Keychain / Credential Manager 在三个平台上 API 完全不同，而且
//! Linux 下经常没有可用的 secret service。为了「一套代码三端跑」，
//! 这里自己做一个加密文件，代价是要用户记住一个主密码。
//!
//! ## 文件格式
//!
//! ```text
//! offset  size  content
//! 0       4     magic "NXRE"
//! 4       1     version (1)
//! 5       4     m_cost (u32 LE)   argon2 内存开销 KiB
//! 9       4     t_cost (u32 LE)   迭代次数
//! 13      4     p_cost (u32 LE)   并行度
//! 17      16    salt
//! 33      12    nonce
//! 45      ..    AES-256-GCM 密文（含 16 字节 tag）
//! ```
//!
//! 把 KDF 参数写进文件头是刻意的：以后调高默认参数时，老文件仍然能解开。
//!
//! 0.8 改名时 magic 从旧值换成了 `NXRE`。为了不让老库作废，`open` 依然接受旧
//! magic，只是下次 `save` 时会写成新的——用户不需要做任何转换动作。

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use nexere_core::{Error, Host, Result};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"NXRE";
/// 改名之前的文件头，有两代：`KSTR`（原 Kestrel）和 `GSHK`（过渡期 Goshawk）。
/// 只为了能直接打开老库：读到旧 magic 就照常解密，下一次保存写成新 magic，
/// 不需要用户手动转换。
const LEGACY_MAGICS: [&[u8; 4]; 2] = [b"GSHK", b"KSTR"];

/// 文件头是不是本程序认的（新 magic 或任一代旧 magic）。
fn is_known_magic(head: &[u8]) -> bool {
    head == MAGIC || LEGACY_MAGICS.iter().any(|m| &m[..] == head)
}
const VERSION: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const HEADER_LEN: usize = 4 + 1 + 4 + 4 + 4 + SALT_LEN + NONCE_LEN;
const KEY_LEN: usize = 32;

/// Argon2id 参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfParams {
    /// OWASP 推荐的 Argon2id 下限：19 MiB 内存、2 次迭代、1 并行度。
    fn default() -> Self {
        Self {
            m_cost: 19_456,
            t_cost: 2,
            p_cost: 1,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct VaultData {
    version: u32,
    hosts: Vec<Host>,
}

/// 一个已解锁的凭据库。
///
/// 解锁后明文只在内存里，`key` 在 Drop 时被 zeroize。
pub struct Vault {
    path: PathBuf,
    /// 派生好的密钥，保存时直接复用（不能换，换了就解不开）
    key: Zeroizing<Vec<u8>>,
    /// 建库时的 salt，必须随文件一起持久化
    salt: [u8; SALT_LEN],
    params: KdfParams,
    data: VaultData,
}

/// 手写 Debug 而不用 derive：避免密钥被无意打进日志。
impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("hosts", &self.data.hosts.len())
            .finish_non_exhaustive()
    }
}

impl Vault {
    /// 默认路径 `~/.nexere/vault.nxr`
    pub fn default_path() -> PathBuf {
        nexere_core::config_dir().join("vault.nxr")
    }

    /// 库文件是否已存在
    pub fn exists(path: impl AsRef<Path>) -> bool {
        path.as_ref().exists()
    }

    /// 新建一个空库并立即落盘。
    pub fn create(path: impl AsRef<Path>, password: &str) -> Result<Self> {
        Self::create_with_params(path, password, KdfParams::default())
    }

    /// 用指定 KDF 参数建库（测试用，或给低配机器降强度用）。
    pub fn create_with_params(
        path: impl AsRef<Path>,
        password: &str,
        params: KdfParams,
    ) -> Result<Self> {
        // 空密码必须挡在门口：界面上一次误回车就会建出一个"看起来加密、
        // 实际上一按回车就能进去"的库，凭据全部明文等同。
        if password.trim().is_empty() {
            return Err(Error::Other(
                "主密码不能为空：凭据库的全部凭据都由它派生密钥加密".into(),
            ));
        }
        let path = path.as_ref().to_path_buf();
        let mut salt = [0u8; SALT_LEN];
        rand::thread_rng().fill_bytes(&mut salt);
        let key = derive_key(password, &salt, params)?;

        let vault = Self {
            path,
            key: Zeroizing::new(key.to_vec()),
            salt,
            params,
            data: VaultData {
                version: VERSION as u32,
                hosts: Vec::new(),
            },
        };
        vault.save()?;
        Ok(vault)
    }

    /// 打开并解密已有库。
    pub fn open(path: impl AsRef<Path>, password: &str) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let bytes = std::fs::read(&path)
            .map_err(|e| Error::Other(format!("无法读取凭据库 {}：{e}", path.display())))?;

        if bytes.len() < HEADER_LEN || !is_known_magic(&bytes[0..4]) {
            return Err(Error::Other(
                "不是有效的 Nexere 凭据库文件（文件头不匹配）".into(),
            ));
        }

        let version = bytes[4];
        if version != VERSION {
            return Err(Error::Other(format!(
                "凭据库版本 {version} 不受支持（当前支持 {VERSION}）"
            )));
        }

        let m_cost = u32::from_le_bytes(bytes[5..9].try_into().unwrap());
        let t_cost = u32::from_le_bytes(bytes[9..13].try_into().unwrap());
        let p_cost = u32::from_le_bytes(bytes[13..17].try_into().unwrap());
        let params = KdfParams {
            m_cost,
            t_cost,
            p_cost,
        };

        let mut salt = [0u8; SALT_LEN];
        salt.copy_from_slice(&bytes[17..17 + SALT_LEN]);
        let nonce = &bytes[17 + SALT_LEN..HEADER_LEN];
        let ciphertext = &bytes[HEADER_LEN..];

        let key = derive_key(password, &salt, params)?;
        let cipher = Aes256Gcm::new_from_slice(&key)
            .map_err(|e| Error::Other(format!("初始化加密器失败：{e}")))?;
        let plaintext = cipher
            .decrypt(Nonce::from_slice(nonce), ciphertext)
            .map_err(|_| Error::Other("主密码错误，或凭据库文件已损坏".into()))?;

        let data: VaultData = serde_json::from_slice(&plaintext)
            .map_err(|e| Error::Other(format!("凭据库内容无法解析：{e}")))?;

        Ok(Self {
            path,
            key: Zeroizing::new(key.to_vec()),
            salt,
            params,
            data,
        })
    }

    /// 所有主机（只读）
    pub fn hosts(&self) -> &[Host] {
        &self.data.hosts
    }

    /// 主机数量
    pub fn len(&self) -> usize {
        self.data.hosts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.hosts.is_empty()
    }

    /// 按 ID 或名称查找
    pub fn find(&self, key: &str) -> Option<&Host> {
        self.data
            .hosts
            .iter()
            .find(|h| h.id == key || h.name == key)
    }

    /// 新增主机；ID 重复时报错，避免静默覆盖。
    pub fn add_host(&mut self, host: Host) -> Result<()> {
        if self.data.hosts.iter().any(|h| h.id == host.id) {
            return Err(Error::Other(format!("主机 ID 重复：{}", host.id)));
        }
        self.data.hosts.push(host);
        self.save()
    }

    /// 更新主机（按 ID 匹配）。
    pub fn update_host(&mut self, host: Host) -> Result<()> {
        match self.data.hosts.iter_mut().find(|h| h.id == host.id) {
            Some(slot) => {
                *slot = host;
                self.save()
            }
            None => Err(Error::Other(format!("找不到主机：{}", host.id))),
        }
    }

    /// 删除主机，返回是否真的删掉了。
    pub fn remove_host(&mut self, id: &str) -> Result<bool> {
        let before = self.data.hosts.len();
        self.data.hosts.retain(|h| h.id != id && h.name != id);
        let removed = self.data.hosts.len() != before;
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// 加密并原子写回磁盘。
    ///
    /// 每次保存用**新的 nonce**（GCM 的硬性要求），但**复用同一个 salt**，
    /// 因为 salt 变了 key 就变了，下次打不开。
    pub fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut nonce = [0u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut nonce);

        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| Error::Other(format!("初始化加密器失败：{e}")))?;
        let plaintext = serde_json::to_vec(&self.data).map_err(|e| Error::Other(e.to_string()))?;
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce), plaintext.as_slice())
            .map_err(|_| Error::Other("加密失败".into()))?;

        let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        out.extend_from_slice(&self.params.m_cost.to_le_bytes());
        out.extend_from_slice(&self.params.t_cost.to_le_bytes());
        out.extend_from_slice(&self.params.p_cost.to_le_bytes());
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ciphertext);

        // 先写临时文件再原子替换，避免写一半崩溃把库写坏
        let tmp = self.path.with_extension("nxr.tmp");
        std::fs::write(&tmp, &out)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

/// 从密码 + salt 派生 32 字节密钥。
fn derive_key(password: &str, salt: &[u8], params: KdfParams) -> Result<[u8; KEY_LEN]> {
    let p = Params::new(params.m_cost, params.t_cost, params.p_cost, Some(KEY_LEN))
        .map_err(|e| Error::Other(format!("KDF 参数非法：{e}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, p);
    let mut out = [0u8; KEY_LEN];
    argon
        .hash_password_into(password.as_bytes(), salt, &mut out)
        .map_err(|e| Error::Other(format!("派生密钥失败：{e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexere_core::{AuthMethod, Protocol};

    fn cheap_params() -> KdfParams {
        KdfParams {
            m_cost: 8 * 1024,
            t_cost: 1,
            p_cost: 1,
        }
    }

    fn temp_path(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "nexere-test-{}-{}-{}.nxr",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p
    }

    fn demo_host(id: &str) -> Host {
        Host {
            id: id.into(),
            name: format!("host-{id}"),
            group: "test".into(),
            hostname: "127.0.0.1".into(),
            port: 22,
            username: "root".into(),
            auth: AuthMethod::Password {
                password: "p@ss".into(),
            },
            tags: vec![],
            note: String::new(),
            jump: None,
            agent_forward: false,
            protocol: Protocol::Ssh,
            serial: Default::default(),
        }
    }

    #[test]
    fn roundtrip_save_and_open() {
        let path = temp_path("roundtrip");
        let mut v = Vault::create_with_params(&path, "master", cheap_params()).unwrap();
        v.add_host(demo_host("a")).unwrap();
        drop(v);

        let v2 = Vault::open(&path, "master").unwrap();
        assert_eq!(v2.len(), 1);
        assert_eq!(v2.find("a").unwrap().username, "root");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn wrong_password_fails() {
        let path = temp_path("wrongpw");
        Vault::create_with_params(&path, "right", cheap_params()).unwrap();
        let err = Vault::open(&path, "wrong").unwrap_err();
        assert!(err.to_string().contains("主密码错误"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn duplicate_id_rejected() {
        let path = temp_path("dup");
        let mut v = Vault::create_with_params(&path, "p", cheap_params()).unwrap();
        v.add_host(demo_host("x")).unwrap();
        assert!(v.add_host(demo_host("x")).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn remove_works_by_id_or_name() {
        let path = temp_path("rm");
        let mut v = Vault::create_with_params(&path, "p", cheap_params()).unwrap();
        v.add_host(demo_host("id1")).unwrap();
        assert!(v.remove_host("host-id1").unwrap());
        assert!(v.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn empty_password_rejected() {
        let path = temp_path("empty-pw");
        let err = Vault::create_with_params(&path, "", cheap_params()).unwrap_err();
        assert!(format!("{err}").contains("主密码不能为空"));
        // 纯空白也算空
        assert!(Vault::create_with_params(&path, "   ", cheap_params()).is_err());
        // 失败时不应该留下半成品库文件
        assert!(!path.exists());
    }

    #[test]
    fn file_is_not_plaintext() {
        let path = temp_path("plain");
        let v = Vault::create_with_params(&path, "p", cheap_params()).unwrap();
        v.save().unwrap();
        let raw = std::fs::read(&path).unwrap();
        // 密文里不应该出现 "hosts" 这种明文字段
        assert!(!raw.windows(5).any(|w| w == b"hosts"));
        let _ = std::fs::remove_file(&path);
    }

    /// 改名之前建的库（magic 还是旧值）要能直接打开，并在下次保存时换成新 magic。
    /// 两代旧 magic 都要认：`KSTR`（Kestrel）与 `GSHK`（过渡期的 Goshawk）。
    #[test]
    fn legacy_magic_still_opens() {
        for old in LEGACY_MAGICS {
            let path = temp_path("legacy");
            let mut v = Vault::create_with_params(&path, "master", cheap_params()).unwrap();
            v.add_host(demo_host("old")).unwrap();
            drop(v);

            // 把文件头改回旧 magic，模拟老版本落盘的库
            let mut raw = std::fs::read(&path).unwrap();
            raw[0..4].copy_from_slice(old);
            std::fs::write(&path, &raw).unwrap();

            let v2 = Vault::open(&path, "master").unwrap();
            assert_eq!(v2.len(), 1, "旧 magic {old:?} 打不开");

            // 再存一次就应该被升级成新 magic
            v2.save().unwrap();
            let raw = std::fs::read(&path).unwrap();
            assert_eq!(&raw[0..4], MAGIC);
            let _ = std::fs::remove_file(&path);
        }
    }
}
