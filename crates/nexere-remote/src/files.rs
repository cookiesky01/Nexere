//! 文件接收落点、名称清洗与发送前收集。

use crate::error::{Error, Result};
use crate::protocol::MAX_FILE_SIZE;

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// 一次最多收集的文件数，避免一次拖入目录导致内存/连接被打满。
pub const MAX_SEND_ENTRIES: usize = 5000;
/// 发送目录时的最大递归深度。
pub const MAX_SEND_DEPTH: usize = 8;

/// 接收文件的根目录：下载目录下的 `NexereRemote`。
pub fn receive_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .unwrap_or_else(std::env::temp_dir)
        .join("NexereRemote")
}

/// 清洗单个路径片段：去掉非法字符、末尾点和空格、Windows 保留名。
pub fn sanitize_segment(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    // Windows 会忽略末尾的点和空格，这里显式去掉，避免创建出与显示不一致的名称。
    let trimmed_end = out.trim_end_matches(['.', ' ']).to_string();
    if trimmed_end.is_empty() || trimmed_end == "." || trimmed_end == ".." {
        return None;
    }
    let upper = trimmed_end.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    let reserved = matches!(
        stem,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    let mut final_name = if reserved {
        format!("_{trimmed_end}")
    } else {
        trimmed_end
    };
    // 限制单段长度（保留扩展名之外按字符数截断，防止超出 Windows 路径限制）。
    if final_name.chars().count() > 100 {
        let truncated: String = final_name.chars().take(100).collect();
        final_name = truncated.trim_end_matches(['.', ' ']).to_string();
        if final_name.is_empty() {
            return None;
        }
    }
    Some(final_name)
}

/// 清洗相对路径（允许用 `/` 或 `\` 分隔多层目录），拒绝 `..` 穿越与空路径。
pub fn sanitize_relative(raw: &str) -> Option<String> {
    let mut segments = Vec::new();
    for part in raw.split(['/', '\\']) {
        if part.is_empty() {
            continue;
        }
        if part == "." || part == ".." {
            return None;
        }
        segments.push(sanitize_segment(part)?);
        if segments.len() > MAX_SEND_DEPTH + 1 {
            return None;
        }
    }
    if segments.is_empty() {
        return None;
    }
    let joined = segments.join("/");
    if joined.chars().count() > 240 {
        return None;
    }
    Some(joined)
}

/// 为接收文件挑选一个不重名的最终路径（不创建文件），返回（绝对路径、展示用相对名）。
pub fn allocate_incoming_path(root: &Path, relative: &str) -> io::Result<(PathBuf, String)> {
    let safe = sanitize_relative(relative).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "接收文件名无效或包含非法路径")
    })?;
    let (parent_rel, file_name) = match safe.rsplit_once('/') {
        Some((dir, name)) => (Some(dir.to_string()), name.to_string()),
        None => (None, safe.clone()),
    };
    let (stem, ext) = match file_name.rfind('.') {
        Some(i) if i > 0 => (&file_name[..i], &file_name[i..]),
        _ => (file_name.as_str(), ""),
    };
    for attempt in 0..1000u32 {
        let candidate = if attempt == 0 {
            file_name.clone()
        } else {
            format!("{stem} ({attempt}){ext}")
        };
        let rel = match &parent_rel {
            Some(dir) => format!("{dir}/{candidate}"),
            None => candidate,
        };
        let full = root.join(&rel);
        if !full.exists() {
            return Ok((full, rel));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "同名文件过多，无法创建接收文件",
    ))
}

/// 断点续传的临时文件路径（藏在接收目录里，用稳定的 resume_key 标识内容）。
pub fn partial_path(root: &Path, resume_key: &str) -> io::Result<PathBuf> {
    if resume_key.is_empty()
        || resume_key.len() > 64
        || !resume_key.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "续传标识无效"));
    }
    fs::create_dir_all(root)?;
    Ok(root.join(format!(".nexere-{resume_key}.part")))
}

/// 在接收目录中创建一个不重名的文件，返回（实际路径、展示用相对名、文件句柄）。
pub fn create_incoming_file(root: &Path, relative: &str) -> io::Result<(PathBuf, String, File)> {
    let safe = sanitize_relative(relative).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "接收文件名无效或包含非法路径")
    })?;
    let path = root.join(&safe);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (parent_rel, file_name) = match safe.rsplit_once('/') {
        Some((dir, name)) => (Some(dir.to_string()), name.to_string()),
        None => (None, safe.clone()),
    };
    let (stem, ext) = match file_name.rfind('.') {
        Some(i) if i > 0 => (&file_name[..i], &file_name[i..]),
        _ => (file_name.as_str(), ""),
    };
    for attempt in 0..1000u32 {
        let candidate = if attempt == 0 {
            file_name.clone()
        } else {
            format!("{stem} ({attempt}){ext}")
        };
        let rel = match &parent_rel {
            Some(dir) => format!("{dir}/{candidate}"),
            None => candidate,
        };
        let full = root.join(&rel);
        match OpenOptions::new().write(true).create_new(true).open(&full) {
            Ok(file) => return Ok((full, rel, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "同名文件过多，无法创建接收文件",
    ))
}

/// 待发送文件。
#[derive(Debug, Clone)]
pub struct SendEntry {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

/// 收集要发送的文件或文件夹（文件夹会递归展开为相对路径）。
pub fn collect_files(paths: &[String]) -> Result<Vec<SendEntry>> {
    let mut out = Vec::new();
    for raw in paths {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let path = PathBuf::from(raw);
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| Error::Protocol(format!("无法读取 {raw}：{e}")))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            let base = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(sanitize_segment)
                .ok_or_else(|| Error::Protocol(format!("文件名无效：{raw}")))?;
            push_entry(&mut out, base, &path, meta.len())?;
        } else if meta.is_dir() {
            let base = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(sanitize_segment)
                .ok_or_else(|| Error::Protocol(format!("文件夹名无效：{raw}")))?;
            walk_dir(&path, &base, 1, &mut out)?;
        } else {
            return Err(Error::Protocol(format!("只能发送文件或文件夹：{raw}")));
        }
    }
    if out.is_empty() {
        return Err(Error::Protocol("没有可发送的文件".into()));
    }
    Ok(out)
}

fn push_entry(out: &mut Vec<SendEntry>, name: String, path: &Path, size: u64) -> Result<()> {
    if out.len() >= MAX_SEND_ENTRIES {
        return Err(Error::Protocol(format!(
            "一次最多发送 {MAX_SEND_ENTRIES} 个文件"
        )));
    }
    if size > MAX_FILE_SIZE {
        return Err(Error::Protocol(format!("文件超过 4 GiB 上限：{name}")));
    }
    let sanitized =
        sanitize_relative(&name).ok_or_else(|| Error::Protocol(format!("文件路径无效：{name}")))?;
    out.push(SendEntry {
        name: sanitized,
        path: path.to_path_buf(),
        size,
    });
    Ok(())
}

fn walk_dir(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<SendEntry>) -> Result<()> {
    if depth > MAX_SEND_DEPTH {
        return Err(Error::Protocol("文件夹层级过深".into()));
    }
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| Error::Protocol(format!("无法读取文件夹：{e}")))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(raw_name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        let Some(segment) = sanitize_segment(&raw_name) else {
            continue;
        };
        let name = format!("{prefix}/{segment}");
        if meta.is_dir() {
            walk_dir(&path, &name, depth + 1, out)?;
        } else if meta.is_file() {
            push_entry(out, name, &path, meta.len())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_segments_and_rejects_traversal() {
        assert_eq!(sanitize_segment("a:b?.txt").unwrap(), "a_b_.txt");
        assert_eq!(sanitize_segment("CON.txt").unwrap(), "_CON.txt");
        assert_eq!(sanitize_segment("..."), None);
        assert_eq!(sanitize_relative("../../etc/passwd"), None);
        assert_eq!(sanitize_relative("folder/../a.txt"), None);
        assert_eq!(
            sanitize_relative("folder//sub/a.txt").unwrap(),
            "folder/sub/a.txt"
        );
        assert_eq!(sanitize_relative("C:/temp/a.txt").unwrap(), "C_/temp/a.txt");
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "nexere-remote-files-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn incoming_files_do_not_overwrite() {
        let root = temp_root("incoming");
        let (_, rel1, _f1) = create_incoming_file(&root, "a.txt").unwrap();
        let (_, rel2, _f2) = create_incoming_file(&root, "a.txt").unwrap();
        let (_, rel3, _f3) = create_incoming_file(&root, "sub/a.txt").unwrap();
        assert_eq!(rel1, "a.txt");
        assert_eq!(rel2, "a (1).txt");
        assert_eq!(rel3, "sub/a.txt");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn collects_files_recursively_with_clean_names() {
        let root = temp_root("collect");
        fs::create_dir_all(root.join("dir/sub")).unwrap();
        fs::write(root.join("dir/a.txt"), b"abc").unwrap();
        fs::write(root.join("dir/sub/b.txt"), b"hello").unwrap();
        let entries = collect_files(&[root.join("dir").to_string_lossy().into_owned()]).unwrap();
        let names: Vec<_> = entries.iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, vec!["dir/a.txt", "dir/sub/b.txt"]);
        assert_eq!(entries[0].size, 3);
        fs::remove_dir_all(root).unwrap();
    }
}
