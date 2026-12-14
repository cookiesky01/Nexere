//! 本机文件系统操作。
//!
//! 为什么放在 core 而不是直接写在前端：
//! - 桌面端和将来的移动端要共用同一套路径规则（POSIX / Windows 分隔符）
//! - 前端拿不到权限位，`RemoteEntry` 的 `mode` 字段需要后端算
//! - 目录遍历、递归复制这类逻辑，Rust 写起来比 JS 稳
//!
//! 返回值和 SFTP 共用 `RemoteEntry`，这样前端一个表格组件能吃两边的数据，
//! 双栏拖拽时也不用做字段映射。

use crate::Result;
use std::path::{Path, PathBuf};

pub use crate::sftp::RemoteEntry;

/// 把 `std::fs::Metadata` 转成前端需要的结构。
fn to_entry(path: &Path, name: String) -> Result<RemoteEntry> {
    let meta = std::fs::symlink_metadata(path)?;
    let is_symlink = meta.file_type().is_symlink();
    // 软链接要跟到目标上，才知道它指向文件还是目录
    let real = if is_symlink {
        std::fs::metadata(path).unwrap_or_else(|_| meta.clone())
    } else {
        meta.clone()
    };
    let is_dir = real.is_dir();

    Ok(RemoteEntry {
        name,
        path: path.to_string_lossy().to_string(),
        is_dir,
        is_symlink,
        size: if is_dir { 0 } else { real.len() },
        mode: mode_of(&real),
        modified: real
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs()),
    })
}

/// 取权限位。
///
/// Unix 上直接读 st_mode；Windows 没有 POSIX 权限，用"只读与否"
/// 映射成 644 / 444，让前端表格不会出现空列。
#[cfg(unix)]
fn mode_of(meta: &std::fs::Metadata) -> String {
    use std::os::unix::fs::PermissionsExt;
    format!("{:03o}", meta.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode_of(meta: &std::fs::Metadata) -> String {
    if meta.permissions().readonly() {
        "444".to_string()
    } else {
        "644".to_string()
    }
}

/// 用户主目录。拿不到时退回当前目录，避免前端空白。
pub fn home_dir() -> String {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .to_string_lossy()
        .to_string()
}

/// 列目录。排序规则与 SFTP 那边保持一致：目录优先，再按名字（不区分大小写）。
///
/// 打开目录失败时给出可读的中文原因：不存在、没有权限、其它 IO 错误分开说，
/// 并且带上路径——否则 Windows 上的“拒绝访问”或“找不到路径”透传到界面
/// 只是一句没有上下文的系统报错。
pub fn list(dir: &str) -> Result<Vec<RemoteEntry>> {
    let dir = Path::new(dir);
    let mut out = Vec::new();

    let entries = std::fs::read_dir(dir).map_err(|e| {
        let msg = match e.kind() {
            std::io::ErrorKind::NotFound => format!("目录不存在：{}", dir.display()),
            std::io::ErrorKind::PermissionDenied => {
                format!("没有权限读取目录：{}（{e}）", dir.display())
            }
            _ => format!("无法读取目录：{}（{e}）", dir.display()),
        };
        crate::Error::Other(msg)
    })?;

    for item in entries {
        let item = match item {
            Ok(v) => v,
            // 单个条目读不到（权限、竞态删除）不该让整页失败
            Err(_) => continue,
        };
        let name = item.file_name().to_string_lossy().to_string();
        match to_entry(&item.path(), name) {
            Ok(e) => out.push(e),
            Err(_) => continue,
        }
    }

    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

/// 新建目录（已存在则报错，不做静默成功）。
pub fn mkdir(path: &str) -> Result<()> {
    std::fs::create_dir(path)?;
    Ok(())
}

/// 删除文件或空目录。
pub fn remove(path: &str, is_dir: bool) -> Result<()> {
    if is_dir {
        std::fs::remove_dir_all(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// 改名 / 移动。目标已存在时覆盖（和 SFTP 的 rename 语义保持一致）。
pub fn rename(from: &str, to: &str) -> Result<()> {
    std::fs::rename(from, to)?;
    Ok(())
}

/// 复制（文件或整个目录）。
///
/// 目录是递归复制，遇到同名文件直接覆盖——和资源管理器的行为一致。
pub fn copy(from: &str, to: &str) -> Result<()> {
    let src = Path::new(from);
    let dst = Path::new(to);

    if src.is_dir() {
        copy_dir(src, dst)?;
    } else {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(src, dst)?;
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let child_dst = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &child_dst)?;
        } else {
            std::fs::copy(entry.path(), &child_dst)?;
        }
    }
    Ok(())
}

/// 目录是否存在且是目录（前端切路径前先探一下）。
pub fn is_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

/// 拼路径：自动识别分隔符，避免在 Windows 上拼出 `C:\a/b`。
pub fn join(base: &str, name: &str) -> String {
    let sep = if base.contains('\\') && !base.contains('/') {
        '\\'
    } else {
        '/'
    };
    if base.ends_with(sep) {
        format!("{base}{name}")
    } else {
        format!("{base}{sep}{name}")
    }
}

/// 取父目录（到根就停在根上）。
pub fn parent(path: &str) -> String {
    let p = Path::new(path);
    match p.parent() {
        Some(v) if !v.as_os_str().is_empty() => v.to_string_lossy().to_string(),
        _ => path.to_string(),
    }
}

/// 下载目录的解析：`<home>/Downloads`，不存在则创建；建不出来但主目录可用时
/// 退回主目录（界面至少还能打开一个有效目录）。拆出来便于单测，不依赖真实 HOME。
fn downloads_in(home: &Path) -> Result<String> {
    let dl = home.join("Downloads");
    match std::fs::create_dir_all(&dl) {
        Ok(_) => Ok(dl.to_string_lossy().to_string()),
        Err(_) if home.is_dir() => Ok(home.to_string_lossy().to_string()),
        Err(e) => Err(crate::Error::Other(format!(
            "无法创建下载目录 {}：{e}",
            dl.display()
        ))),
    }
}

/// 用户的下载目录：`~/Downloads`（不存在则创建）；建不出来就退回主目录。
///
/// 传输完成后的提示条 / “打开文件夹”都用它；不要用 `~/Downloads` 直接拼字符串，
/// 因为主目录可能是 OneDrive 重定向或自定义的（Windows 上尤其常见）。
pub fn downloads_dir() -> Result<String> {
    let home =
        dirs::home_dir().ok_or_else(|| crate::Error::Other("无法确定用户主目录".to_string()))?;
    downloads_in(&home)
}

/// 文件冲突时生成一个不重名的名字，例如 `a.txt` -> `a (1).txt`。
pub fn unique_name_in(dir: &str, name: &str) -> String {
    if !Path::new(&join(dir, name)).exists() {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 1..1000 {
        let candidate = format!("{stem} ({n}){ext}");
        if !Path::new(&join(dir, &candidate)).exists() {
            return candidate;
        }
    }
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("nexere-local-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn list_dirs_first_then_name() {
        let dir = tmp_dir("list");
        std::fs::write(dir.join("b.txt"), b"x").unwrap();
        std::fs::write(dir.join("a.txt"), b"y").unwrap();
        std::fs::create_dir(dir.join("zdir")).unwrap();

        let entries = list(dir.to_str().unwrap()).unwrap();
        assert_eq!(entries[0].name, "zdir", "目录要排在前面");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].name, "a.txt");
        assert_eq!(entries[2].name, "b.txt");
        assert_eq!(entries[1].size, 1);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn copy_recursive_and_rename() {
        let dir = tmp_dir("copy");
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("sub/a.txt"), b"hello").unwrap();

        let dst = dir.join("dst");
        copy(src.to_str().unwrap(), dst.to_str().unwrap()).unwrap();
        assert_eq!(
            std::fs::read(dst.join("sub/a.txt")).unwrap(),
            b"hello".to_vec()
        );

        let renamed = dir.join("dst2");
        rename(dst.to_str().unwrap(), renamed.to_str().unwrap()).unwrap();
        assert!(renamed.exists());

        // 清理
        remove(dir.to_str().unwrap(), true).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn unique_name_avoids_collision() {
        let dir = tmp_dir("unique");
        std::fs::write(dir.join("a.txt"), b"1").unwrap();
        let n = unique_name_in(dir.to_str().unwrap(), "a.txt");
        assert_eq!(n, "a (1).txt");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parent_and_join() {
        assert_eq!(parent("/home/user/a.txt"), "/home/user");
        assert_eq!(parent("/"), "/");
        assert_eq!(join("/home/user", "a.txt"), "/home/user/a.txt");
        assert_eq!(join("/", "etc"), "/etc");
    }

    #[test]
    fn list_errors_are_readable_and_include_path() {
        let dir = tmp_dir("list-err");
        let missing = dir.join("no-such-dir");
        let err = list(missing.to_str().unwrap()).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("目录不存在"), "错误要是中文可读：{text}");
        assert!(text.contains("no-such-dir"), "错误里要带上路径：{text}");

        // 对文件调用 list：不是目录，不应 panic，也要给出可读错误
        let file = dir.join("plain.txt");
        std::fs::write(&file, b"x").unwrap();
        let err = list(file.to_str().unwrap()).unwrap_err().to_string();
        assert!(!err.is_empty());
        assert!(err.contains("plain.txt"), "错误里要带上路径：{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn downloads_dir_prefers_downloads_and_falls_back_to_home() {
        let home = tmp_dir("downloads");
        // 正常情况下创建并使用 <home>/Downloads
        let dl = downloads_in(&home).unwrap();
        assert_eq!(PathBuf::from(&dl), home.join("Downloads"));
        assert!(home.join("Downloads").is_dir());

        // <home>/Downloads 被一个同名文件占住：建不出来就退回 home（仍可用）
        let home2 = tmp_dir("downloads-fallback");
        std::fs::write(home2.join("Downloads"), b"x").unwrap();
        let got = downloads_in(&home2).unwrap();
        assert_eq!(PathBuf::from(&got), home2, "建不出 Downloads 时回退主目录");

        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_dir_all(&home2).unwrap();
    }
}
