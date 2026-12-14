//! 带进度回调的文件传输。
//!
//! 设计约束：
//! - 不把整个文件读进内存，固定 64KB 缓冲流式处理
//! - 每写完一块就走一次进度回调，前端据此画进度条
//! - 回调是同步的 `Fn`，调用方想发事件就自己塞 channel 进去

use crate::sftp::SftpClient;
use crate::Result;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// 一次进度快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub transferred: u64,
    pub total: u64,
}

impl Progress {
    /// 0.0 ~ 1.0；total 为 0 时返回 1.0（空文件直接算完成）
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            1.0
        } else {
            (self.transferred as f64 / self.total as f64) as f32
        }
    }
}

/// 进度回调。用一个 trait object 是为了让 CLI 和 GUI 都能注入自己的实现。
pub type ProgressFn = Arc<dyn Fn(Progress) + Send + Sync>;

const CHUNK: usize = 64 * 1024;

/// 全局限速（字节/秒），0 表示不限速。
///
/// 放在静态变量里而不是挂在 SftpClient 上，是因为限速是"用户对这台机器
/// 出口带宽的偏好"，跨会话、跨协议（SFTP/FTP）都该一致。
pub static RATE_LIMIT_BPS: AtomicU64 = AtomicU64::new(0);

pub fn set_rate_limit(bps: u64) {
    RATE_LIMIT_BPS.store(bps, Ordering::Relaxed);
}

pub fn rate_limit() -> u64 {
    RATE_LIMIT_BPS.load(Ordering::Relaxed)
}

/// 把"跑太快"的部分睡回来。
///
/// 算法是累计式而不是每块固定 sleep：按"已传字节 / 限速"算出本该用掉的
/// 时间，落后就睡差额。这样网络本身慢的时候不会雪上加霜，
/// 网络快的时候才会被真正压到目标速率。
async fn throttle(start: Instant, sent: u64) {
    let bps = rate_limit();
    if bps == 0 || sent == 0 {
        return;
    }
    let should = Duration::from_secs_f64(sent as f64 / bps as f64);
    let actual = start.elapsed();
    if should > actual {
        tokio::time::sleep(should - actual).await;
    }
}

/// 断点续传用的临时文件名。
///
/// 关键设计：**只续自己的半成品**。
/// 传输先写 `<目标>.nexere-part`，全部写完后才 `rename` 成正式文件名。
/// 这样"续传"永远只发生在自己上次没传完的那份临时文件上，
/// 绝不会把用户已有的同名文件当成半成品接着写，从而把文件写坏。
fn part_path(target: &Path) -> PathBuf {
    let mut s = target.as_os_str().to_os_string();
    s.push(".nexere-part");
    PathBuf::from(s)
}

fn part_remote(remote: &str) -> String {
    format!("{remote}.nexere-part")
}

/// 上传本地文件到远端；如果上次留了 `.nexere-part`，自动从断点继续。
///
/// 返回本次会话实际传输的字节数（不含上次已传的部分）。
pub async fn upload_file(
    sftp: &SftpClient,
    local: impl AsRef<Path>,
    remote: &str,
    on_progress: Option<ProgressFn>,
) -> Result<u64> {
    let local = local.as_ref();
    let total = tokio::fs::metadata(local).await?.len();
    let tmp = part_remote(remote);

    // 远端半成品的长度：拿不到就当 0（比如第一次传、或服务端不支持 stat）
    let already = sftp
        .inner()
        .metadata(tmp.clone())
        .await
        .map(|m| m.len())
        .unwrap_or(0);

    // 半成品比源文件还大 → 说明不是同一份文件（源文件改过了），丢掉重传
    let already = if already > total {
        let _ = sftp.remove_file(&tmp).await;
        0
    } else {
        already
    };

    let mut src = tokio::fs::File::open(local).await?;
    if already > 0 {
        src.seek(std::io::SeekFrom::Start(already)).await?;
    }

    // APPEND 保证即使并发或重试也不会把已传部分覆盖掉
    let mut dst = sftp
        .inner()
        .open_with_flags(
            tmp.clone(),
            russh_sftp::protocol::OpenFlags::WRITE
                | russh_sftp::protocol::OpenFlags::CREATE
                | russh_sftp::protocol::OpenFlags::APPEND,
        )
        .await?;

    let mut buf = vec![0u8; CHUNK];
    let mut done = already;
    let t0 = Instant::now();

    if let Some(cb) = &on_progress {
        cb(Progress {
            transferred: done,
            total,
        });
    }

    loop {
        let n = src.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).await?;
        done += n as u64;
        if let Some(cb) = &on_progress {
            cb(Progress {
                transferred: done,
                total,
            });
        }
        throttle(t0, done - already).await;
    }

    dst.flush().await?;
    dst.shutdown().await?;

    // 收尾：把临时文件换成正式名字。
    // 先直接 rename（OpenSSH 的 SFTP 走 POSIX rename，会原子替换）；
    // 只有在服务端不认"覆盖式 rename"时才退回到"先删再改名"。
    // 顺序不能反：先删的话，rename 一旦失败，原文件就没了。
    if sftp.rename(&tmp, remote).await.is_err() {
        let _ = sftp.remove_file(remote).await;
        sftp.rename(&tmp, remote).await?;
    }

    Ok(done - already)
}

/// 从远端下载文件到本地；本地留了 `.nexere-part` 时自动续传。
///
/// 返回本次会话实际传输的字节数。
pub async fn download_file(
    sftp: &SftpClient,
    remote: &str,
    local: impl AsRef<Path>,
    on_progress: Option<ProgressFn>,
) -> Result<u64> {
    let local = local.as_ref();

    if let Some(parent) = local.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    let total = sftp
        .inner()
        .metadata(remote.to_string())
        .await
        .map(|m| m.len())
        .unwrap_or(0);

    let part = part_path(local);

    // 半成品是否还能续：不能比远端文件大
    let mut already = tokio::fs::metadata(&part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if already > total {
        let _ = tokio::fs::remove_file(&part).await;
        already = 0;
    }

    let mut src = sftp.inner().open(remote.to_string()).await?;
    if already > 0 {
        src.seek(std::io::SeekFrom::Start(already)).await?;
    }

    let mut dst = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&part)
        .await?;

    let mut buf = vec![0u8; CHUNK];
    let mut done = already;
    let t0 = Instant::now();

    if let Some(cb) = &on_progress {
        cb(Progress {
            transferred: done,
            total,
        });
    }

    loop {
        let n = src.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).await?;
        done += n as u64;
        if let Some(cb) = &on_progress {
            cb(Progress {
                transferred: done,
                total,
            });
        }
        throttle(t0, done - already).await;
    }

    dst.flush().await?;
    dst.sync_all().await.ok();
    drop(dst);

    // 收尾：临时文件 → 正式文件
    if tokio::fs::try_exists(local).await.unwrap_or(false) {
        let _ = tokio::fs::remove_file(local).await;
    }
    tokio::fs::rename(&part, local).await?;

    Ok(done - already)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_roundtrip() {
        // 全局静态变量，测试里改完要还原，否则会影响同进程的其他用例
        set_rate_limit(1024 * 1024);
        assert_eq!(rate_limit(), 1024 * 1024);
        set_rate_limit(0);
        assert_eq!(rate_limit(), 0);
    }

    #[tokio::test]
    async fn throttle_is_noop_when_unlimited() {
        set_rate_limit(0);
        let t = Instant::now();
        throttle(t, 100 * 1024 * 1024).await;
        // 不限速时不该真的睡 100MB 的时长
        assert!(t.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn part_name_keeps_original_extension() {
        // 半成品必须叫 `xxx.txt.nexere-part`，而不是把 .txt 换成 .nexere-part，
        // 否则同目录下两个不同格式的文件会撞名。
        assert_eq!(
            part_path(Path::new("/tmp/report.txt")),
            PathBuf::from("/tmp/report.txt.nexere-part")
        );
        assert_eq!(
            part_remote("/srv/app.tar.gz"),
            "/srv/app.tar.gz.nexere-part"
        );
    }

    #[test]
    fn fraction_handles_empty_file() {
        let p = Progress {
            transferred: 0,
            total: 0,
        };
        assert_eq!(p.fraction(), 1.0);
    }

    #[test]
    fn fraction_is_monotonic() {
        let p = Progress {
            transferred: 50,
            total: 100,
        };
        assert!((p.fraction() - 0.5).abs() < f32::EPSILON);
    }
}
