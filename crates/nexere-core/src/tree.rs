//! 目录树传输。
//!
//! 「拖一个文件夹过去」在协议层并不存在——SFTP 没有 copy-tree 这种原语。
//! 所有客户端（FileZilla / WinSCP / MobaXterm）做的都是同一件事：
//!
//! 1. 先**枚举**整棵树，算出文件数和总字节数（这一步只读元数据，很快）
//! 2. 把每个文件展开成一个任务，逐个传
//! 3. 进度按"已完成字节 / 总字节"聚合，所以目录能显示准确百分比
//! 4. 冲突按策略处理，默认不覆盖（覆盖是能出事故的操作）
//!
//! 这个模块就是上面 1-4 的实现，CLI 和 GUI 共用。

use crate::sftp::SftpClient;
use crate::transfer::upload_file;
use crate::Result;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 同名冲突时怎么办。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    /// 覆盖
    Overwrite,
    /// 跳过已存在的
    Skip,
    /// 自动改名，`a.txt` -> `a (1).txt`
    Rename,
}

impl ConflictPolicy {
    /// 从字符串解析，方便 CLI / 前端直接用 `--on-conflict overwrite`。
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "overwrite" | "覆盖" => Some(Self::Overwrite),
            "skip" | "跳过" => Some(Self::Skip),
            "rename" | "改名" => Some(Self::Rename),
            _ => None,
        }
    }
}

/// 枚举出来的单个文件。
#[derive(Debug, Clone)]
pub struct TreeFile {
    /// 相对于根的路径，永远用 `/` 分隔（跨平台一致）
    pub rel: String,
    /// 本地绝对路径（上传时用）
    pub abs: PathBuf,
    pub size: u64,
}

/// 聚合进度。前端拿这个画"目录级"进度条。
#[derive(Debug, Clone, Copy)]
pub struct TreeProgress {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

impl TreeProgress {
    pub fn fraction(&self) -> f32 {
        if self.bytes_total == 0 {
            if self.files_total == 0 {
                return 1.0;
            }
            return (self.files_done as f64 / self.files_total as f64) as f32;
        }
        (self.bytes_done as f64 / self.bytes_total as f64) as f32
    }
}

pub type TreeProgressFn = Arc<dyn Fn(TreeProgress) + Send + Sync>;

/// 传输结果。失败项不中断整个传输，最后一起汇报。
#[derive(Debug, Default)]
pub struct TreeOutcome {
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    /// (相对路径, 错误信息)
    pub failed: Vec<(String, String)>,
}

/// 递归枚举本地目录。
///
/// - 跳过符号链接（避免环）
/// - 跳过隐藏文件里的 `.git` 之类的巨型目录？不跳，用户拖什么就传什么
/// - 空目录也会被记录：`dirs` 单独返回，否则远端会缺目录
pub fn walk(root: &Path) -> Result<(Vec<TreeFile>, Vec<String>)> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    walk_inner(root, root, &mut files, &mut dirs)?;
    Ok((files, dirs))
}

fn walk_inner(
    root: &Path,
    dir: &Path,
    files: &mut Vec<TreeFile>,
    dirs: &mut Vec<String>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let ft = entry.file_type()?;

        // 相对路径统一转成 `/`，远端只认这个
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        if ft.is_symlink() {
            // 符号链接本身不传（目标可能在别处、可能是环）
            continue;
        }
        if ft.is_dir() {
            dirs.push(rel);
            walk_inner(root, &path, files, dirs)?;
        } else {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            files.push(TreeFile {
                rel,
                abs: path,
                size,
            });
        }
    }
    Ok(())
}

/// 上传整棵树。
///
/// 逐文件串行：SFTP 单通道并发写反而更慢（协议层是请求-应答），
/// 真要并发得开多个 channel，那是后续版本的事。
pub async fn upload_tree(
    sftp: &SftpClient,
    local_root: &Path,
    remote_root: &str,
    policy: ConflictPolicy,
    on_progress: Option<TreeProgressFn>,
) -> Result<TreeOutcome> {
    let (files, dirs) = walk(local_root)?;
    let bytes_total: u64 = files.iter().map(|f| f.size).sum();
    let files_total = files.len() as u64;

    let mut outcome = TreeOutcome::default();
    let mut bytes_done = 0u64;
    let mut files_done = 0u64;

    // 先把目录建出来（按层级顺序，父目录自然排在前面）
    let remote_root = remote_root.trim_end_matches('/');
    for d in &dirs {
        let target = format!("{remote_root}/{d}");
        let _ = sftp.mkdir(&target).await; // 已存在会报错，忽略
    }

    for f in &files {
        let mut remote = format!("{remote_root}/{}", f.rel);

        // 冲突处理
        if sftp.stat(&remote).await.is_ok() {
            match policy {
                ConflictPolicy::Skip => {
                    outcome.skipped += 1;
                    files_done += 1;
                    bytes_done += f.size;
                    if let Some(cb) = &on_progress {
                        cb(TreeProgress {
                            files_done,
                            files_total,
                            bytes_done,
                            bytes_total,
                        });
                    }
                    continue;
                }
                ConflictPolicy::Rename => {
                    remote = unique_remote_name(sftp, &remote).await;
                }
                ConflictPolicy::Overwrite => {}
            }
        }

        let base = bytes_done;
        let cb_progress = on_progress.clone();
        // 显式标成 dyn：`Option<Arc<闭包>>` 不会自动 coerce 成 `Option<Arc<dyn Fn>>`
        let hook: Option<crate::transfer::ProgressFn> = cb_progress.map(|outer| {
            let f: crate::transfer::ProgressFn = Arc::new(move |p: crate::transfer::Progress| {
                outer(TreeProgress {
                    files_done,
                    files_total,
                    bytes_done: base + p.transferred,
                    bytes_total,
                });
            });
            f
        });

        match upload_file(sftp, &f.abs, &remote, hook).await {
            Ok(_) => {
                outcome.files += 1;
                outcome.bytes += f.size;
            }
            Err(e) => outcome.failed.push((f.rel.clone(), e.to_string())),
        }

        files_done += 1;
        bytes_done += f.size;
        if let Some(cb) = &on_progress {
            cb(TreeProgress {
                files_done,
                files_total,
                bytes_done,
                bytes_total,
            });
        }
    }

    Ok(outcome)
}

/// 下载整棵树。
///
/// 远端目录得靠 `list` 递归，因为 SFTP 没有 walk 原语。
pub async fn download_tree(
    sftp: &SftpClient,
    remote_root: &str,
    local_root: &Path,
    policy: ConflictPolicy,
    on_progress: Option<TreeProgressFn>,
) -> Result<TreeOutcome> {
    // 先枚举远端
    let (files, dirs) = collect_remote(sftp, remote_root).await?;

    let bytes_total: u64 = files.iter().map(|(_, s)| *s).sum();
    let files_total = files.len() as u64;

    std::fs::create_dir_all(local_root)?;
    for d in &dirs {
        let _ = std::fs::create_dir_all(local_root.join(d));
    }

    let mut outcome = TreeOutcome::default();
    let mut bytes_done = 0u64;
    let mut files_done = 0u64;

    for (rel, size) in &files {
        let mut local = local_root.join(rel);
        if local.exists() {
            match policy {
                ConflictPolicy::Skip => {
                    outcome.skipped += 1;
                    files_done += 1;
                    bytes_done += size;
                    continue;
                }
                ConflictPolicy::Rename => {
                    local = unique_local_name(&local);
                }
                ConflictPolicy::Overwrite => {}
            }
        }

        if let Some(parent) = local.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let remote = format!("{}/{}", remote_root.trim_end_matches('/'), rel);
        let base = bytes_done;
        let cb_progress = on_progress.clone();
        // 显式标成 dyn：`Option<Arc<闭包>>` 不会自动 coerce 成 `Option<Arc<dyn Fn>>`
        let hook: Option<crate::transfer::ProgressFn> = cb_progress.map(|outer| {
            let f: crate::transfer::ProgressFn = Arc::new(move |p: crate::transfer::Progress| {
                outer(TreeProgress {
                    files_done,
                    files_total,
                    bytes_done: base + p.transferred,
                    bytes_total,
                });
            });
            f
        });

        match crate::transfer::download_file(sftp, &remote, &local, hook).await {
            Ok(_) => {
                outcome.files += 1;
                outcome.bytes += size;
            }
            Err(e) => outcome.failed.push((rel.clone(), e.to_string())),
        }

        files_done += 1;
        bytes_done += size;
        if let Some(cb) = &on_progress {
            cb(TreeProgress {
                files_done,
                files_total,
                bytes_done,
                bytes_total,
            });
        }
    }

    Ok(outcome)
}

/// 收集远端目录下的所有文件。
///
/// 用显式栈而不是递归：递归 async fn 在 Rust 里要手写 `Box::pin`，
/// 一不小心就是生命周期地狱；栈循环既简单又不会爆栈。
async fn collect_remote(
    sftp: &SftpClient,
    root: &str,
) -> Result<(Vec<(String, u64)>, Vec<String>)> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let root = root.trim_end_matches('/');

    let mut stack: Vec<String> = vec![String::new()];
    while let Some(prefix) = stack.pop() {
        let path = if prefix.is_empty() {
            root.to_string()
        } else {
            format!("{root}/{prefix}")
        };
        for entry in sftp.list(&path).await? {
            let rel = if prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{prefix}/{}", entry.name)
            };
            if entry.is_dir {
                dirs.push(rel.clone());
                stack.push(rel);
            } else {
                files.push((rel, entry.size));
            }
        }
    }
    Ok((files, dirs))
}

/// 远端已存在同名文件时，生成 `a (1).txt` 这种名字。
async fn unique_remote_name(sftp: &SftpClient, path: &str) -> String {
    let (stem, ext) = split_ext(path);
    for n in 1..1000 {
        let candidate = format!("{stem} ({n}){ext}");
        if sftp.stat(&candidate).await.is_err() {
            return candidate;
        }
    }
    path.to_string()
}

fn unique_local_name(path: &Path) -> PathBuf {
    let (stem, ext) = split_ext(&path.to_string_lossy());
    for n in 1..1000 {
        let candidate = PathBuf::from(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

/// 拆出「主名」和「扩展名（含点）」。`a.txt` -> (`a`, `.txt`)。
fn split_ext(path: &str) -> (String, String) {
    // 只看最后一段，避免把 /a.b/c 里的点当成扩展名
    let base = path.rfind('/').map(|i| i + 1).unwrap_or(0);
    match path[base..].rfind('.') {
        // rel == 0 说明是 `.bashrc` 这种点开头的隐藏文件，整体当主名
        Some(rel) if rel > 0 => {
            let i = base + rel;
            (path[..i].to_string(), path[i..].to_string())
        }
        _ => (path.to_string(), String::new()),
    }
}

/// 目录大小，用于前端在拖拽时即时显示"3 个文件 / 12.4 MB"。
pub fn tree_summary(root: &Path) -> Result<(u64, u64)> {
    let (files, _) = walk(root)?;
    Ok((files.len() as u64, files.iter().map(|f| f.size).sum()))
}

/// 给上层一个统一入口，避免桌面壳里堆 if/else。
pub fn is_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("nexere-tree-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn walk_collects_files_and_dirs() {
        let root = tmp("walk");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/x.txt"), b"12345").unwrap();
        std::fs::write(root.join("a/b/y.txt"), b"123").unwrap();
        std::fs::write(root.join("top.md"), b"1").unwrap();

        let (files, dirs) = walk(&root).unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(dirs.len(), 2, "a 和 a/b 两个目录");
        let total: u64 = files.iter().map(|f| f.size).sum();
        assert_eq!(total, 9);
        assert!(files.iter().any(|f| f.rel == "a/b/y.txt"));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn policy_parse() {
        assert_eq!(
            ConflictPolicy::parse("overwrite"),
            Some(ConflictPolicy::Overwrite)
        );
        assert_eq!(ConflictPolicy::parse("SKIP"), Some(ConflictPolicy::Skip));
        assert_eq!(ConflictPolicy::parse("跳过"), Some(ConflictPolicy::Skip));
        assert_eq!(ConflictPolicy::parse("wat"), None);
    }

    #[test]
    fn split_ext_handles_dotfiles_and_paths() {
        assert_eq!(split_ext("/a/b.txt"), ("/a/b".into(), ".txt".into()));
        assert_eq!(split_ext("/a/.bashrc"), ("/a/.bashrc".into(), "".into()));
        assert_eq!(split_ext("noext"), ("noext".into(), "".into()));
    }

    #[test]
    fn progress_fraction() {
        let p = TreeProgress {
            files_done: 1,
            files_total: 4,
            bytes_done: 50,
            bytes_total: 200,
        };
        assert!((p.fraction() - 0.25).abs() < 0.001);

        // 全是空文件时按数量算，不能显示 0%
        let empty = TreeProgress {
            files_done: 1,
            files_total: 2,
            bytes_done: 0,
            bytes_total: 0,
        };
        assert!((empty.fraction() - 0.5).abs() < 0.001);
    }
}
