//! SFTP：目录浏览、文件读写、权限与重命名。
//!
//! SFTP 走的是 SSH 之上的一个 subsystem，所以它复用已经建立的连接，
//! 不需要第二套认证。

use crate::ssh::SshClient;
use crate::Result;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::FileType;
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::io::AsyncReadExt;

/// 远端目录里的一条记录，结构对齐前端表格的列。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteEntry {
    pub name: String,
    /// 完整路径（前端做「进入下一级」时直接用）
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    /// 字节数；目录为 0
    pub size: u64,
    /// 权限的八进制字符串，例如 "644"
    pub mode: String,
    /// Unix 时间戳（秒），拿不到时为 None
    pub modified: Option<u64>,
}

/// SFTP 客户端。
///
/// 内部持有一个 `SftpSession`，它自身是 `Clone` 的（内部用 Arc），
/// 所以可以放心地丢进 `tokio::spawn` 做后台传输。
/// 内部用 `Arc` 持有，所以 `SftpClient` 可以随意 clone 进后台任务。
#[derive(Clone)]
pub struct SftpClient {
    session: std::sync::Arc<SftpSession>,
}

impl SftpClient {
    /// 从一条已认证的 SSH 连接上开 SFTP 子系统。
    pub async fn open(client: &SshClient) -> Result<Self> {
        let channel = client.channel_open_session().await?;
        // 必须先声明要 SFTP 子系统，否则服务端不知道这条通道要干什么，
        // 客户端会一直等 INIT 包直到超时。
        channel.request_subsystem(true, "sftp").await?;
        let stream = channel.into_stream();
        let session = SftpSession::new(stream).await?;
        Ok(Self {
            session: std::sync::Arc::new(session),
        })
    }

    /// 列出目录内容。
    ///
    /// 返回值固定按「目录优先、再按名字」排序，方便前端直接渲染，
    /// 不用再排一次。
    pub async fn list(&self, path: &str) -> Result<Vec<RemoteEntry>> {
        let mut out = Vec::new();
        let rd = self.session.read_dir(path.to_string()).await?;

        for entry in rd {
            let meta = entry.metadata();
            let ft = meta.file_type();
            let is_dir = matches!(ft, FileType::Dir);
            let is_symlink = matches!(ft, FileType::Symlink);

            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs());

            out.push(RemoteEntry {
                name: entry.file_name(),
                path: entry.path(),
                is_dir: is_dir || is_symlink, // 符号链接默认当目录处理，点进去再判断
                is_symlink,
                size: if is_dir { 0 } else { meta.len() },
                mode: format!("{:03o}", mode_to_octal(&meta)),
                modified,
            });
        }

        out.sort_by(|a, b| match (a.is_dir, b.is_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });

        Ok(out)
    }

    /// 取单个文件/目录的属性。
    pub async fn stat(&self, path: &str) -> Result<RemoteEntry> {
        let meta = self.session.metadata(path.to_string()).await?;
        let ft = meta.file_type();
        Ok(RemoteEntry {
            name: Path::new(path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string()),
            path: path.to_string(),
            is_dir: matches!(ft, FileType::Dir),
            is_symlink: matches!(ft, FileType::Symlink),
            size: meta.len(),
            mode: format!("{:03o}", mode_to_octal(&meta)),
            modified: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs()),
        })
    }

    /// 新建目录。
    pub async fn mkdir(&self, path: &str) -> Result<()> {
        self.session.create_dir(path.to_string()).await?;
        Ok(())
    }

    /// 删除文件。
    pub async fn remove_file(&self, path: &str) -> Result<()> {
        self.session.remove_file(path.to_string()).await?;
        Ok(())
    }

    /// 删除空目录。
    pub async fn remove_dir(&self, path: &str) -> Result<()> {
        self.session.remove_dir(path.to_string()).await?;
        Ok(())
    }

    /// 重命名 / 移动。
    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.session
            .rename(from.to_string(), to.to_string())
            .await?;
        Ok(())
    }

    /// 一次性读取小文件（配置文件场景，不要拿它读大文件）。
    pub async fn read_file(&self, path: &str) -> Result<Vec<u8>> {
        Ok(self.session.read(path.to_string()).await?)
    }

    /// 一次性写入小文件。
    pub async fn write_file(&self, path: &str, data: &[u8]) -> Result<()> {
        self.session.write(path.to_string(), data).await?;
        Ok(())
    }

    /// 只读文件开头的一段字节。
    ///
    /// 预览面板要判断"这是文本还是二进制"，没必要为了看前 4000 字节
    /// 把 2GB 的日志整个拉下来。`limit` 之外的内容直接丢弃。
    pub async fn read_head(&self, path: &str, limit: usize) -> Result<(Vec<u8>, u64)> {
        use tokio::io::AsyncReadExt;
        let mut file = self.session.open(path.to_string()).await?;
        let total = self
            .session
            .metadata(path.to_string())
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let mut buf = vec![0u8; limit.min(total as usize)];
        let mut filled = 0usize;
        // read 可能短读，循环到填满或 EOF
        while filled < buf.len() {
            let n = file.read(&mut buf[filled..]).await?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        buf.truncate(filled);
        Ok((buf, total))
    }

    /// 把远端文件按块读进内存（带 64KB 缓冲）。
    /// 大文件请走 [`crate::transfer::download_file`]。
    pub async fn read_stream(&self, path: &str) -> Result<(Vec<u8>, u64)> {
        let mut file = self.session.open(path.to_string()).await?;
        let total = self
            .session
            .metadata(path.to_string())
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let mut buf = Vec::with_capacity(total as usize);
        file.read_to_end(&mut buf).await?;
        Ok((buf, total))
    }

    /// 暴露内部 session，给 transfer 模块复用。
    pub(crate) fn inner(&self) -> &SftpSession {
        &self.session
    }

    /// 关闭 SFTP 子系统。
    /// 复制文件或整个目录（SFTP 协议没有 copy 原语，这里自己流式搬运）。
    ///
    /// - 文件：64KB 分块读写，不占内存
    /// - 目录：先建目标目录，再递归复制每个子项
    ///
    /// 目标已存在时覆盖，语义和文件管理器一致。
    pub async fn copy_path(&self, from: &str, to: &str) -> Result<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let meta = self.stat(from).await?;
        if !meta.is_dir {
            if let Some(parent) = parent_dir(to) {
                let _ = self.mkdir(parent).await; // 已存在会报错，忽略即可
            }
            let mut src = self.session.open(from.to_string()).await?;
            let mut dst = self.session.create(to.to_string()).await?;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = src.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                dst.write_all(&buf[..n]).await?;
            }
            let _ = dst.flush().await;
            let _ = dst.shutdown().await;
            return Ok(());
        }

        // 目录
        let _ = self.mkdir(to).await;
        for child in self.list(from).await? {
            let target = format!("{}/{}", to.trim_end_matches('/'), child.name);
            Box::pin(self.copy_path(&child.path, &target)).await?;
        }
        Ok(())
    }

    pub async fn close(&self) -> Result<()> {
        let _ = self.session.close().await;
        Ok(())
    }
}

/// 从 russh-sftp 的 FileAttributes 里抠出权限位。
///
/// 拿不到时的兜底是 0，前端会显示成 `---`，不影响功能。
fn mode_to_octal(meta: &russh_sftp::protocol::FileAttributes) -> u32 {
    use russh_sftp::protocol::FileType;

    let p = meta.permissions();
    let mut base = 0u32;
    if p.owner_read {
        base |= 0o400;
    }
    if p.owner_write {
        base |= 0o200;
    }
    if p.owner_exec {
        base |= 0o100;
    }
    if p.group_read {
        base |= 0o040;
    }
    if p.group_write {
        base |= 0o020;
    }
    if p.group_exec {
        base |= 0o010;
    }
    if p.other_read {
        base |= 0o004;
    }
    if p.other_write {
        base |= 0o002;
    }
    if p.other_exec {
        base |= 0o001;
    }

    // 只返回权限位（如 0o755），文件类型由 is_dir / is_symlink 单独表达，
    // 避免前端拿到 40755 这种难看的 st_mode。
    let _ = FileType::Dir;
    base
}

/// 取远端路径的父目录（POSIX 语义，根目录的父目录还是根）。
fn parent_dir(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => Some("/"),
        Some(i) => Some(&trimmed[..i]),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_entry_serializes() {
        let e = RemoteEntry {
            name: "a.txt".into(),
            path: "/a.txt".into(),
            is_dir: false,
            is_symlink: false,
            size: 12,
            mode: "644".into(),
            modified: Some(1700000000),
        };
        let s = serde_json::to_string(&e).unwrap();
        assert!(s.contains("\"is_dir\":false"));
    }
}
