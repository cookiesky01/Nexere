//! FTP / FTPS 客户端。
//!
//! 为什么单独一套：FTP 不走 SSH，是它自己的协议（控制连接 + 每次传输一条数据连接），
//! 所以不能复用 SSH 那条通道。用在老设备上——摄像头、打印机、老 NAS、交换机备份目录。
//!
//! 两个必须处理好的点：
//!
//! 1. **LIST 输出是给人看的**，不是给机器看的。同一段 `drwxr-xr-x 2 u g 4096 Jan 12 10:22 app`
//!    在不同服务器上空格数量都可能不一样，所以解析要宽松，解析不了就退化，绝不能让整个
//!    列表失败。
//! 2. **FTPS 是显式 TLS**（AUTH TLS），端口还是 21，先明文建连再升级——这和隐式 FTPS（990）
//!    不一样，隐式那套现在基本没人用了。

use crate::sftp::RemoteEntry;
use crate::{Error, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use suppaftp::rustls::{ClientConfig, RootCertStore};
use suppaftp::{FtpStream, RustlsConnector, RustlsFtpStream};

/// 底层的两种连接。FTPS 升级后类型变了，只能分开存。
enum Inner {
    Plain(FtpStream),
    Secure(RustlsFtpStream),
}

/// 一个 FTP 会话。
///
/// suppaftp 是同步 API。桌面端在 `spawn_blocking` 里调用，
/// 外面用 `Mutex` 串行化——FTP 协议本身就是一条控制连接，本来也不能并发。
pub struct FtpClient {
    inner: Arc<Mutex<Inner>>,
    /// 用于拼绝对路径（FTP 的 LIST 只给名字，不给完整路径）
    pub base: String,
}

/// 进度回调，和 SSH 传输共用一套签名。
pub type ProgressFn = Arc<dyn Fn(u64, u64) + Send + Sync>;

impl FtpClient {
    /// 建立连接并登录。
    ///
    /// `explicit_tls` 为真时走 AUTH TLS（FTPS），否则明文。
    pub fn connect(
        hostname: &str,
        port: u16,
        user: &str,
        password: &str,
        explicit_tls: bool,
    ) -> Result<Self> {
        let addr = format!("{hostname}:{port}");

        let inner = if explicit_tls {
            // 根证书用系统自己的——企业内网常自签，那类证书用户需要自己往系统里装
            let mut roots = RootCertStore::empty();
            for cert in rustls_native_certs::load_native_certs().certs {
                let _ = roots.add(cert);
            }
            // 用默认 builder 就够；换成 builder_with_provider 需要把 rustls 的
            // crypto provider 也显式引进来，对这个场景没有收益
            #[allow(deprecated)]
            let config = ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();

            let ftp = RustlsFtpStream::connect(&addr)
                .map_err(|e| Error::Other(format!("FTP 连接失败：{e}")))?;
            let mut ftp = ftp
                .into_secure(RustlsConnector::from(Arc::new(config)), hostname)
                .map_err(|e| Error::Other(format!("FTPS 握手失败：{e}")))?;
            // 登录失败时 suppaftp 只给一个泛化的响应码，这里统一翻译成人话
            ftp.login(user, password).map_err(|_| {
                Error::Other(format!(
                    "FTP 登录失败（{user}@{hostname}）：账号或密码不正确"
                ))
            })?;
            ftp.transfer_type(suppaftp::types::FileType::Binary).ok();
            Inner::Secure(ftp)
        } else {
            let mut ftp = FtpStream::connect(&addr)
                .map_err(|e| Error::Other(format!("FTP 连接失败：{e}")))?;
            ftp.login(user, password).map_err(|_| {
                Error::Other(format!(
                    "FTP 登录失败（{user}@{hostname}）：账号或密码不正确"
                ))
            })?;
            ftp.transfer_type(suppaftp::types::FileType::Binary).ok();
            // PASV 模式在 NAT 后面更可靠
            ftp.set_mode(suppaftp::Mode::Passive);
            Inner::Plain(ftp)
        };

        Ok(Self {
            inner: Arc::new(Mutex::new(inner)),
            base: "/".to_string(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // 锁中毒说明上一次操作 panic 了，这里直接恢复，不让整个会话报废
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 列目录。`path` 为空表示当前目录。
    pub fn list(&self, path: &str) -> Result<Vec<RemoteEntry>> {
        let mut g = self.lock();
        let raw = match &mut *g {
            Inner::Plain(f) => f.list(if path.is_empty() { None } else { Some(path) }),
            Inner::Secure(f) => f.list(if path.is_empty() { None } else { Some(path) }),
        }
        .map_err(|e| Error::Other(format!("读取目录失败：{e}")))?;

        let prefix = path.trim_end_matches('/');
        let mut out: Vec<RemoteEntry> = raw
            .iter()
            .filter_map(|line| parse_list_line(line, prefix))
            .collect();

        // 和 SFTP 面板保持一致：目录在前，然后按名字排
        out.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    /// 当前工作目录。
    pub fn pwd(&self) -> Result<String> {
        let mut g = self.lock();
        let r = match &mut *g {
            Inner::Plain(f) => f.pwd(),
            Inner::Secure(f) => f.pwd(),
        };
        r.map_err(|e| Error::Other(format!("获取当前目录失败：{e}")))
    }

    pub fn cwd(&self, path: &str) -> Result<()> {
        let mut g = self.lock();
        let r = match &mut *g {
            Inner::Plain(f) => f.cwd(path),
            Inner::Secure(f) => f.cwd(path),
        };
        r.map_err(|e| Error::Other(format!("进入目录失败：{e}")))
    }

    pub fn mkdir(&self, path: &str) -> Result<()> {
        let mut g = self.lock();
        let r = match &mut *g {
            Inner::Plain(f) => f.mkdir(path),
            Inner::Secure(f) => f.mkdir(path),
        };
        r.map_err(|e| Error::Other(format!("创建目录失败：{e}")))
    }

    /// 删除文件或空目录（FTP 没有递归删除原语）。
    pub fn remove(&self, path: &str, is_dir: bool) -> Result<()> {
        let mut g = self.lock();
        let r = match &mut *g {
            Inner::Plain(f) => {
                if is_dir {
                    f.rmdir(path)
                } else {
                    f.rm(path)
                }
            }
            Inner::Secure(f) => {
                if is_dir {
                    f.rmdir(path)
                } else {
                    f.rm(path)
                }
            }
        };
        r.map_err(|e| Error::Other(format!("删除失败：{e}")))
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let mut g = self.lock();
        let r = match &mut *g {
            Inner::Plain(f) => f.rename(from, to),
            Inner::Secure(f) => f.rename(from, to),
        };
        r.map_err(|e| Error::Other(format!("重命名失败：{e}")))
    }

    /// 上传。用 `CountingReader` 包一层，边读边报进度，不占内存。
    pub fn upload(&self, local: &Path, remote: &str, on: Option<ProgressFn>) -> Result<u64> {
        let total = std::fs::metadata(local)?.len();
        let file = std::fs::File::open(local)?;
        let mut reader = CountingReader {
            inner: file,
            done: 0,
            total,
            on,
        };

        let mut g = self.lock();
        let res = match &mut *g {
            Inner::Plain(f) => f.put_file(remote, &mut reader),
            Inner::Secure(f) => f.put_file(remote, &mut reader),
        };
        res.map_err(|e| Error::Other(format!("上传失败：{e}")))
    }

    /// 下载。分块写盘，同样不占内存。
    pub fn download(&self, remote: &str, local: &Path, on: Option<ProgressFn>) -> Result<u64> {
        let mut file = std::fs::File::create(local)?;
        let total = {
            let mut g = self.lock();
            match &mut *g {
                Inner::Plain(f) => f.size(remote).unwrap_or(0),
                Inner::Secure(f) => f.size(remote).unwrap_or(0),
            }
        } as u64;

        let mut g = self.lock();
        let mut done = 0u64;
        let mut buf = vec![0u8; 64 * 1024];

        macro_rules! pump {
            ($f:expr) => {{
                let mut stream = $f
                    .retr_as_stream(remote)
                    .map_err(|e| Error::Other(format!("下载失败：{e}")))?;
                loop {
                    let n = stream
                        .read(&mut buf)
                        .map_err(|e| Error::Other(format!("下载中断：{e}")))?;
                    if n == 0 {
                        break;
                    }
                    file.write_all(&buf[..n])?;
                    done += n as u64;
                    if let Some(cb) = &on {
                        cb(done, total.max(done));
                    }
                }
                $f.finalize_retr_stream(stream)
                    .map_err(|e| Error::Other(format!("下载收尾失败：{e}")))?;
            }};
        }

        match &mut *g {
            Inner::Plain(f) => pump!(f),
            Inner::Secure(f) => pump!(f),
        }

        Ok(done)
    }

    pub fn quit(&self) {
        let mut g = self.lock();
        let _ = match &mut *g {
            Inner::Plain(f) => f.quit(),
            Inner::Secure(f) => f.quit(),
        };
    }
}

/// 读文件时顺带计数，用来产生上传进度。
struct CountingReader<R> {
    inner: R,
    done: u64,
    total: u64,
    on: Option<ProgressFn>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.done += n as u64;
        if let Some(cb) = &self.on {
            cb(self.done, self.total.max(self.done));
        }
        Ok(n)
    }
}

/// 解析一行 LIST 输出。
///
/// 支持两种主流格式：
/// - Unix：`drwxr-xr-x 2 user group 4096 Jan 12 10:22 name`
/// - DOS/IIS：`01-12-26  12:34PM       <DIR>          name`
///
/// 解析不出来就返回 `None`（跳过这一行），而不是整段失败。
fn parse_list_line(line: &str, prefix: &str) -> Option<RemoteEntry> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() {
        return None;
    }

    // ---- DOS / IIS 格式 ----
    // 判定要宽松：目录行带 <DIR>，文件行只靠"日期 + 时间"两段识别
    if looks_like_dos(line) {
        return parse_dos_line(line, prefix);
    }

    // ---- Unix 格式 ----
    let mut parts = line.split_whitespace();
    let perm = parts.next()?;
    if perm.len() < 10 {
        return None;
    }
    let is_dir = perm.starts_with('d');
    let is_symlink = perm.starts_with('l');

    let mode = perm_to_mode(perm);

    // 跳过 links / owner / group
    parts.next()?;
    parts.next()?;
    parts.next()?;
    let size: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);

    // 接下来是时间：可能是 "Jan 12 10:22"（3 段）或 "Jan 12 2025"（3 段）
    let mon = parts.next()?;
    let day: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let third = parts.next()?;

    let modified = parse_list_time(mon, day, third);

    // 余下的是文件名（可能含空格）
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return None;
    }
    let mut name = rest.join(" ");
    // 符号链接：`name -> target`，只留名字
    if let Some(i) = name.find(" -> ") {
        name.truncate(i);
    }
    if name == "." || name == ".." {
        return None;
    }

    Some(RemoteEntry {
        path: join_ftp(prefix, &name),
        name,
        is_dir,
        is_symlink,
        size: if is_dir { 0 } else { size },
        mode,
        modified,
    })
}

/// 判断是不是 DOS/IIS 的 LIST 格式。
fn looks_like_dos(line: &str) -> bool {
    let mut it = line.split_whitespace();
    let (Some(date), Some(time)) = (it.next(), it.next()) else {
        return false;
    };
    // 日期 `01-12-26` / `2024-01-12`，时间 `12:34PM`
    date.matches('-').count() == 2
        && date.chars().next().is_some_and(|c| c.is_ascii_digit())
        && time.contains(':')
}

fn parse_dos_line(line: &str, prefix: &str) -> Option<RemoteEntry> {
    let mut parts = line.split_whitespace();
    let _date = parts.next()?;
    let _time = parts.next()?;
    let is_dir = line.contains("<DIR>");
    // <DIR> 之后（或大小之后）才是名字
    let name_idx = line.find("<DIR>").map(|i| i + 5);
    let mut size = 0u64;
    let name = match name_idx {
        Some(i) => line[i..].trim().to_string(),
        None => {
            // 文件行：日期 时间 大小 名字
            let mut it = line.split_whitespace();
            it.next();
            it.next();
            size = it
                .next()
                .and_then(|s| s.replace(',', "").parse().ok())
                .unwrap_or(0);
            it.collect::<Vec<_>>().join(" ")
        }
    };
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    Some(RemoteEntry {
        path: join_ftp(prefix, &name),
        name,
        is_dir,
        is_symlink: false,
        size: if is_dir { 0 } else { size },
        mode: if is_dir { "755".into() } else { "644".into() },
        modified: None,
    })
}

/// `drwxr-xr-x` → `755`。FTP 面板不显示特殊位，够了。
fn perm_to_mode(perm: &str) -> String {
    let bits = |s: &str| -> u32 {
        let mut v = 0;
        let chars: Vec<char> = s.chars().collect();
        if chars.first() == Some(&'r') {
            v |= 4;
        }
        if chars.get(1) == Some(&'w') {
            v |= 2;
        }
        if chars.get(2).map(|c| *c == 'x' || *c == 's' || *c == 't') == Some(true) {
            v |= 1;
        }
        v
    };
    let p: Vec<char> = perm.chars().collect();
    let s = |a: usize, b: usize| -> String { p[a..b].iter().collect() };
    format!("{}{}{}", bits(&s(1, 4)), bits(&s(4, 7)), bits(&s(7, 10)))
}

/// LIST 里的时间没有年份时按今年算（跨年那一两天会有误差，可接受）。
fn parse_list_time(mon: &str, day: u32, third: &str) -> Option<u64> {
    let month = match mon {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };

    let (year, hh, mm) = if third.contains(':') {
        let mut it = third.split(':');
        let h: u32 = it.next()?.parse().ok()?;
        let m: u32 = it.next()?.parse().ok()?;
        (this_year(), h, m)
    } else {
        (third.parse().ok()?, 0, 0)
    };

    Some(ymd_to_ts(year, month, day, hh, mm))
}

fn this_year() -> i32 {
    // 不引入 chrono：从系统时间戳反推年份
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs / 86400;
    let (y, _, _) = civil_from_days(days);
    y
}

/// 年月日 → Unix 时间戳（Howard Hinnant 的 days_from_civil）。
fn ymd_to_ts(y: i32, m: u32, d: u32, hh: u32, mm: u32) -> u64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i32 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era as i64 * 146097 + doe as i64 - 719468;
    let ts = days * 86400 + hh as i64 * 3600 + mm as i64 * 60;
    ts.max(0) as u64
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m, d)
}

fn join_ftp(base: &str, name: &str) -> String {
    if base.is_empty() || base == "/" {
        format!("/{name}")
    } else {
        format!("{}/{}", base.trim_end_matches('/'), name)
    }
}

/// 让编译期知道 TcpStream 被用过（FTPS 隐式模式留的接口位）。
#[allow(dead_code)]
fn _assert_send(_: TcpStream) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_unix_dir_line() {
        let e = parse_list_line(
            "drwxr-xr-x    2 deploy deploy     4096 Jan 12 10:22 app",
            "/var",
        )
        .unwrap();
        assert_eq!(e.name, "app");
        assert_eq!(e.path, "/var/app");
        assert!(e.is_dir);
        assert_eq!(e.mode, "755");
    }

    #[test]
    fn parse_unix_file_with_spaces() {
        let e = parse_list_line(
            "-rw-r--r--    1 root root     1832 Jan 12 2025 my notes.txt",
            "/",
        )
        .unwrap();
        assert_eq!(e.name, "my notes.txt");
        assert_eq!(e.path, "/my notes.txt");
        assert!(!e.is_dir);
        assert_eq!(e.size, 1832);
        assert_eq!(e.mode, "644");
    }

    #[test]
    fn parse_symlink_strips_target() {
        let e = parse_list_line(
            "lrwxrwxrwx 1 root root 7 Jan 1 00:00 current -> releases/1",
            "/opt",
        )
        .unwrap();
        assert_eq!(e.name, "current");
        assert!(e.is_symlink);
    }

    #[test]
    fn parse_dos_line() {
        let e = parse_list_line("01-12-26  12:34PM       <DIR>          backup", "/").unwrap();
        assert_eq!(e.name, "backup");
        assert!(e.is_dir);
    }

    #[test]
    fn time_roundtrip_is_stable() {
        // 2024-02-29 12:00 UTC 是闰日，用来验证日期算法
        let ts = ymd_to_ts(2024, 2, 29, 12, 0);
        let days = (ts / 86400) as i64;
        assert_eq!(civil_from_days(days), (2024, 2, 29));
    }

    #[test]
    fn garbage_line_is_skipped_not_fatal() {
        assert!(parse_list_line("total 32", "/").is_none());
        assert!(parse_list_line("", "/").is_none());
    }
}
