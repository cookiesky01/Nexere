//! VNC 远程桌面、FTP/FTPS、文件预览、SSH config 导入这几组命令。
//!
//! 从 `lib.rs` 拆出来的原因只有一个：`lib.rs` 已经装下了 SSH 主流程，
//! 再往里堆会让"一条连接怎么建立"这条主线被淹掉。
//! 这里只依赖 `AppState` 和几个小工具函数，不碰凭据库的内部结构。

use std::sync::Arc;

use serde::Serialize;
use tauri::State;
use tokio::sync::Mutex;

use nexere_core::transfer::download_file;
use nexere_core::RemoteEntry;

use crate::{ensure_sftp, host_of, next_session_id, to_msg, AppState, VncEntry};

// ------------------------------------------------------------------ VNC 远程桌面

/// 一帧画面的载荷。
///
/// 全部走 PNG + base64：`1024×768` 的静止桌面压完通常 20–60KB，
/// 一张满是代码的编辑器也就 300KB 上下，比传原始 RGBA（3MB）省一个数量级。
#[derive(Serialize)]
pub(crate) struct VncFrame {
    width: u16,
    height: u16,
    /// PNG 的 base64；前端直接丢给 `createImageBitmap`。
    /// 空串表示这一趟只有剪贴板事件、没有新画面。
    png: String,
    /// 服务端刚发来的剪贴板文本（Latin-1 解码后）。取过就清空。
    #[serde(skip_serializing_if = "Option::is_none")]
    clipboard: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct VncInfo {
    id: String,
    width: u16,
    height: u16,
    name: String,
}

#[tauri::command]
pub(crate) async fn vnc_connect(
    state: State<'_, AppState>,
    host_id: String,
) -> Result<VncInfo, String> {
    let host = host_of(&state, &host_id).await?;
    let password = match &host.auth {
        nexere_core::AuthMethod::Password { password } => password.clone(),
        // VNC 只有"密码"一种凭据，用密钥连不上，这里直接说清楚
        nexere_core::AuthMethod::Key { .. } => {
            return Err("VNC 只支持密码认证，请把这台主机改成密码登录".into())
        }
    };

    // 主机表单里的 port 对 VNC 是 5900 起的显示号，用户填 1 就是 :1 → 5901
    let port = if host.port < 100 {
        5900 + host.port
    } else {
        host.port
    };

    let session = nexere_core::VncSession::connect(&host.hostname, port, &password, true)
        .await
        .map_err(to_msg)?;

    let info = VncInfo {
        id: next_session_id(),
        width: session.width,
        height: session.height,
        name: session.name.clone(),
    };

    state.vncs.lock().await.insert(
        info.id.clone(),
        VncEntry {
            host_id: host_id.clone(),
            session: Arc::new(Mutex::new(session)),
        },
    );
    Ok(info)
}

/// 取一帧。
///
/// 用增量请求 + 300ms 超时：画面没动时服务端不回包，这里超时返回 `None`，
/// 前端就不用白白重绘。首次调用传 `full=true` 拿全屏。
#[tauri::command]
pub(crate) async fn vnc_poll(
    state: State<'_, AppState>,
    id: String,
    full: bool,
) -> Result<Option<VncFrame>, String> {
    let session = {
        let map = state.vncs.lock().await;
        map.get(&id).map(|e| e.session.clone())
    }
    .ok_or_else(|| format!("VNC 会话不存在：{id}"))?;

    let mut s = session.lock().await;

    if full {
        // 全屏请求一定会回包，但网络慢时也别无限等
        tokio::time::timeout(std::time::Duration::from_secs(12), s.request_update(false))
            .await
            .map_err(|_| "VNC 等待首帧超时，检查服务端是否在推流".to_string())?
            .map_err(to_msg)?;
    } else {
        match tokio::time::timeout(
            std::time::Duration::from_millis(300),
            s.request_update(true),
        )
        .await
        {
            Ok(Ok(_)) => {}
            // 超时 = 画面这 300ms 没变。但如果这期间收到了剪贴板，
            // 得单独回一趟，否则文本要等到下次画面变化才送得出去。
            Err(_) => {
                return Ok(s.take_clipboard().map(|t| VncFrame {
                    width: s.width,
                    height: s.height,
                    png: String::new(),
                    clipboard: Some(t),
                }))
            }
            Ok(Err(e)) => return Err(to_msg(e)),
        }
    }

    let png = s.encode_png().map_err(to_msg)?;
    Ok(Some(VncFrame {
        width: s.width,
        height: s.height,
        png: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png),
        clipboard: s.take_clipboard(),
    }))
}

#[tauri::command]
pub(crate) async fn vnc_key(
    state: State<'_, AppState>,
    id: String,
    keysym: u32,
    down: bool,
) -> Result<(), String> {
    let session = {
        let map = state.vncs.lock().await;
        map.get(&id).map(|e| e.session.clone())
    }
    .ok_or_else(|| format!("VNC 会话不存在：{id}"))?;
    let mut s = session.lock().await;
    s.key_event(down, keysym).await.map_err(to_msg)
}

#[tauri::command]
pub(crate) async fn vnc_pointer(
    state: State<'_, AppState>,
    id: String,
    x: u16,
    y: u16,
    mask: u8,
) -> Result<(), String> {
    let session = {
        let map = state.vncs.lock().await;
        map.get(&id).map(|e| e.session.clone())
    }
    .ok_or_else(|| format!("VNC 会话不存在：{id}"))?;
    let mut s = session.lock().await;
    s.pointer_event(mask, x, y).await.map_err(to_msg)
}

/// 把本地剪贴板推到远端（Ctrl+V 用）。
#[tauri::command]
pub(crate) async fn vnc_cut_text(
    state: State<'_, AppState>,
    id: String,
    text: String,
) -> Result<(), String> {
    let session = {
        let map = state.vncs.lock().await;
        map.get(&id).map(|e| e.session.clone())
    }
    .ok_or_else(|| format!("VNC 会话不存在：{id}"))?;
    let mut s = session.lock().await;
    s.send_cut_text(&text).await.map_err(to_msg)
}

/// 主动向服务端要一次剪贴板（"复制远端的复制内容"）。
#[tauri::command]
pub(crate) async fn vnc_request_clipboard(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    let session = {
        let map = state.vncs.lock().await;
        map.get(&id).map(|e| e.session.clone())
    }
    .ok_or_else(|| format!("VNC 会话不存在：{id}"))?;
    let mut s = session.lock().await;
    s.request_cut_text().await.map_err(to_msg)
}

#[tauri::command]
pub(crate) async fn vnc_close(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let session = state.vncs.lock().await.remove(&id);
    if let Some(s) = session.map(|e| e.session) {
        // 拿到独占才关得干净；拿不到说明正在传帧，直接丢掉引用也会触发 TCP 关闭
        if let Ok(mut g) = s.try_lock() {
            g.shutdown().await;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ FTP / FTPS

#[tauri::command]
pub(crate) async fn ftp_connect(
    state: State<'_, AppState>,
    host_id: String,
) -> Result<String, String> {
    let host = host_of(&state, &host_id).await?;
    let password = match &host.auth {
        nexere_core::AuthMethod::Password { password } => password.clone(),
        nexere_core::AuthMethod::Key { .. } => return Err("FTP 只支持用户名密码认证".into()),
    };
    let tls = matches!(host.protocol, nexere_core::Protocol::Ftps);
    // 表单里端口留空（0）时按协议给默认值：FTPS 走显式 TLS，端口仍是 21
    let port = if host.port == 0 { 21 } else { host.port };

    let user = host.username.clone();
    let hostname = host.hostname.clone();
    // suppaftp 是阻塞的，扔到阻塞线程池，别把 async 运行时堵死
    let client = tokio::task::spawn_blocking(move || {
        nexere_core::FtpClient::connect(&hostname, port, &user, &password, tls)
    })
    .await
    .map_err(|e| format!("FTP 连接任务失败：{e}"))?
    .map_err(to_msg)?;

    let pwd = client.pwd().map_err(to_msg)?;
    state.ftps.lock().await.insert(host_id, Arc::new(client));
    Ok(pwd)
}

async fn ftp_of(
    state: &State<'_, AppState>,
    host_id: &str,
) -> Result<Arc<nexere_core::FtpClient>, String> {
    if let Some(c) = state.ftps.lock().await.get(host_id).cloned() {
        return Ok(c);
    }
    ftp_connect(state.clone(), host_id.to_string()).await?;
    state
        .ftps
        .lock()
        .await
        .get(host_id)
        .cloned()
        .ok_or_else(|| "FTP 会话建立失败".to_string())
}

#[tauri::command]
pub(crate) async fn ftp_list(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
) -> Result<Vec<RemoteEntry>, String> {
    let c = ftp_of(&state, &host_id).await?;
    tokio::task::spawn_blocking(move || c.list(&path))
        .await
        .map_err(|e| format!("FTP 任务失败：{e}"))?
        .map_err(to_msg)
}

#[tauri::command]
pub(crate) async fn ftp_mkdir(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
) -> Result<(), String> {
    let c = ftp_of(&state, &host_id).await?;
    tokio::task::spawn_blocking(move || c.mkdir(&path))
        .await
        .map_err(|e| format!("FTP 任务失败：{e}"))?
        .map_err(to_msg)
}

#[tauri::command]
pub(crate) async fn ftp_remove(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
    is_dir: bool,
) -> Result<(), String> {
    let c = ftp_of(&state, &host_id).await?;
    tokio::task::spawn_blocking(move || c.remove(&path, is_dir))
        .await
        .map_err(|e| format!("FTP 任务失败：{e}"))?
        .map_err(to_msg)
}

#[tauri::command]
pub(crate) async fn ftp_rename(
    state: State<'_, AppState>,
    host_id: String,
    from: String,
    to: String,
) -> Result<(), String> {
    let c = ftp_of(&state, &host_id).await?;
    tokio::task::spawn_blocking(move || c.rename(&from, &to))
        .await
        .map_err(|e| format!("FTP 任务失败：{e}"))?
        .map_err(to_msg)
}

#[tauri::command]
pub(crate) async fn ftp_upload(
    state: State<'_, AppState>,
    host_id: String,
    local: String,
    remote: String,
) -> Result<u64, String> {
    let c = ftp_of(&state, &host_id).await?;
    tokio::task::spawn_blocking(move || c.upload(std::path::Path::new(&local), &remote, None))
        .await
        .map_err(|e| format!("FTP 上传任务失败：{e}"))?
        .map_err(to_msg)
}

#[tauri::command]
pub(crate) async fn ftp_download(
    state: State<'_, AppState>,
    host_id: String,
    remote: String,
    local: String,
) -> Result<u64, String> {
    let c = ftp_of(&state, &host_id).await?;
    tokio::task::spawn_blocking(move || c.download(&remote, std::path::Path::new(&local), None))
        .await
        .map_err(|e| format!("FTP 下载任务失败：{e}"))?
        .map_err(to_msg)
}

#[tauri::command]
pub(crate) async fn ftp_close(state: State<'_, AppState>, host_id: String) -> Result<(), String> {
    if let Some(c) = state.ftps.lock().await.remove(&host_id) {
        let _ = tokio::task::spawn_blocking(move || c.quit()).await;
    }
    Ok(())
}

// ------------------------------------------------------------------ 文件预览

/// 预览结果。`kind` 决定前端怎么渲染。
#[derive(Serialize)]
pub(crate) struct Preview {
    /// `text` / `image` / `binary` / `video` / `audio`
    kind: &'static str,
    /// 视频/音频用：本机绝对路径，前端 `convertFileSrc` 后丢给 `<video>`。
    ///
    /// 不走 base64：一个 60MB 的录屏转 base64 要 80MB 字符串，WebView 直接卡死。
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    /// 文本内容（最多 200KB，超出截断并置 `truncated`）
    text: Option<String>,
    /// 图片的 data URL
    data_url: Option<String>,
    size: u64,
    truncated: bool,
}

/// 给临时文件名用的稳定哈希（FNV-1a 64 位）。
///
/// 不引 md5 依赖：这里只要"同一路径每次算出来一样、不同路径基本不撞"，
/// 不需要密码学强度。
fn md5ish(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

/// 常见图片格式的 magic 识别（返回 MIME）。
///
/// 必须在 NUL / 控制字符判定**之前**调用：PNG 第 8 字节、JPEG 第 4 字节、
/// GIF 的宽高、BMP 的保留区、WebP 的 RIFF 长度里天然带 `0x00`，先判 NUL
/// 会把所有常见图片都误判成二进制，图片预览分支永远走不到。
fn image_kind(buf: &[u8]) -> Option<&'static str> {
    if buf.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some("image/png");
    }
    if buf.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some("image/jpeg");
    }
    if buf.starts_with(b"GIF87a") || buf.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    // BMP：'BM' + 4 字节文件大小 + 4 字节保留区（必须为 0） + 4 字节像素偏移。
    // 要求保留区为 0，避免把以 "BM" 开头的普通文本（如 "BMW ..."）误判成图片。
    if buf.len() >= 14 && &buf[0..2] == b"BM" && buf[6..10] == [0, 0, 0, 0] {
        return Some("image/bmp");
    }
    if buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

/// 判断一段字节是不是"能当文本看"。
///
/// 规则和 `file` 命令的经验一致：有 NUL 就当二进制；控制字符超过 5% 也当二进制。
/// 纯 UTF-8 校验不够——很多 GBK 文本过不了校验但确实该按文本显示。
/// 图片先按 magic 识别：它们的二进制头里本来就有 NUL，不能走后面的判定。
fn classify(buf: &[u8]) -> &'static str {
    if buf.is_empty() {
        return "text";
    }
    if image_kind(buf).is_some() {
        return "image";
    }
    if buf.contains(&0) {
        return "binary";
    }
    let ctrl = buf
        .iter()
        .filter(|b| **b < 0x09 || (**b > 0x0d && **b < 0x20))
        .count();
    if ctrl * 20 > buf.len() {
        return "binary";
    }
    "text"
}

/// 按扩展名判断媒体类型。视频/音频的前 64KB 里没有可靠 magic
/// （mkv 是 EBML、mp4 的 `ftyp` 在偏移 4），按后缀判更省事也更准。
fn media_kind(path: &str) -> Option<(&'static str, &'static str)> {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    Some(match ext.as_str() {
        "mp4" | "m4v" => ("video", "video/mp4"),
        "webm" => ("video", "video/webm"),
        "ogv" => ("video", "video/ogg"),
        "mov" => ("video", "video/quicktime"),
        "mkv" => ("video", "video/x-matroska"),
        "avi" => ("video", "video/x-msvideo"),
        "mp3" => ("audio", "audio/mpeg"),
        "wav" => ("audio", "audio/wav"),
        "ogg" | "oga" => ("audio", "audio/ogg"),
        "flac" => ("audio", "audio/flac"),
        "m4a" => ("audio", "audio/mp4"),
        "opus" => ("audio", "audio/opus"),
        _ => return None,
    })
}

fn image_mime(buf: &[u8]) -> &'static str {
    image_kind(buf).unwrap_or("image/webp")
}

const PREVIEW_TEXT_LIMIT: usize = 200 * 1024;
const PREVIEW_IMAGE_LIMIT: usize = 12 * 1024 * 1024;

#[tauri::command]
pub(crate) async fn local_preview(path: String) -> Result<Preview, String> {
    // 视频/音频先按后缀拦掉：它们要么没法当文本读，要么 base64 太大
    if let Some((kind, _mime)) = media_kind(&path) {
        let size = tokio::fs::metadata(&path)
            .await
            .map_err(|e| format!("读取文件信息失败：{e}"))?
            .len();
        return Ok(Preview {
            kind,
            path: Some(path),
            text: None,
            data_url: None,
            size,
            truncated: false,
        });
    }

    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|e| format!("读取文件信息失败：{e}"))?;
    let size = meta.len();

    // 只读前 64KB 判断类型，避免为一个 2GB 的镜像分配内存
    use tokio::io::AsyncReadExt;
    let mut f = tokio::fs::File::open(&path)
        .await
        .map_err(|e| format!("打开文件失败：{e}"))?;
    let mut head = vec![0u8; 64 * 1024];
    let n = f.read(&mut head).await.map_err(|e| e.to_string())?;
    head.truncate(n);
    let kind = classify(&head);

    match kind {
        "image" => {
            if size as usize > PREVIEW_IMAGE_LIMIT {
                return Ok(Preview {
                    kind: "binary",
                    path: None,
                    text: None,
                    data_url: None,
                    size,
                    truncated: true,
                });
            }
            let data = tokio::fs::read(&path).await.map_err(|e| e.to_string())?;
            let mime = image_mime(&data);
            Ok(Preview {
                kind: "image",
                path: None,
                text: None,
                data_url: Some(format!(
                    "data:{mime};base64,{}",
                    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &data)
                )),
                size,
                truncated: false,
            })
        }
        "binary" => Ok(Preview {
            kind: "binary",
            path: None,
            text: None,
            data_url: None,
            size,
            truncated: false,
        }),
        _ => {
            // 只读需要的那一段：一个 2GB 的日志文件不该为了预览被整个读进内存
            use tokio::io::AsyncReadExt;
            let mut f = tokio::fs::File::open(&path)
                .await
                .map_err(|e| format!("打开文件失败：{e}"))?;
            let want = (size as usize).min(PREVIEW_TEXT_LIMIT);
            let mut data = vec![0u8; want];
            let mut filled = 0usize;
            while filled < want {
                let n = f
                    .read(&mut data[filled..])
                    .await
                    .map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                filled += n;
            }
            data.truncate(filled);
            let truncated = (size as usize) > PREVIEW_TEXT_LIMIT;
            let slice = data.as_slice();
            // 非法 UTF-8 按有损转换，宁可显示几个问号也不要整块空白
            let text = String::from_utf8_lossy(slice).to_string();
            Ok(Preview {
                kind: "text",
                path: None,
                text: Some(text),
                data_url: None,
                size,
                truncated,
            })
        }
    }
}

#[tauri::command]
pub(crate) async fn remote_preview(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
) -> Result<Preview, String> {
    let sftp = ensure_sftp(&state, &host_id).await?;

    // 远端视频/音频：先落到本地临时目录，再用 asset:// 播。
    // 超过 512MB 直接拒，别把磁盘写满。
    if let Some((kind, _mime)) = media_kind(&path) {
        const MEDIA_LIMIT: u64 = 512 * 1024 * 1024;
        // stat 一下拿大小，别为一个"预览"把 1GB 文件拉下来
        let size = sftp.stat(&path).await.map_err(to_msg)?.size;
        if size > MEDIA_LIMIT {
            return Ok(Preview {
                kind: "binary",
                path: None,
                text: None,
                data_url: None,
                size,
                truncated: true,
            });
        }
        let dir = std::env::temp_dir().join("nexere-preview");
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| format!("创建临时目录失败：{e}"))?;
        let name = std::path::Path::new(&path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "media".to_string());
        // 用主机 + 路径做 key，避免同名文件互相覆盖
        let key = format!("{:x}", md5ish(&format!("{host_id}:{path}")));
        let local = dir.join(format!("{key}-{name}"));
        // 走流式下载：64KB 一块写盘，512MB 的录屏也不会把内存吃满
        download_file(&sftp, &path, &local, None)
            .await
            .map_err(to_msg)?;
        return Ok(Preview {
            kind,
            path: Some(local.to_string_lossy().to_string()),
            text: None,
            data_url: None,
            size,
            truncated: false,
        });
    }
    let (head, size) = sftp.read_head(&path, 64 * 1024).await.map_err(to_msg)?;
    let kind = classify(&head);

    match kind {
        "image" => {
            if size as usize > PREVIEW_IMAGE_LIMIT {
                return Ok(Preview {
                    kind: "binary",
                    path: None,
                    text: None,
                    data_url: None,
                    size,
                    truncated: true,
                });
            }
            let data = sftp.read_file(&path).await.map_err(to_msg)?;
            let mime = image_mime(&data);
            Ok(Preview {
                kind: "image",
                path: None,
                text: None,
                data_url: Some(format!(
                    "data:{mime};base64,{}",
                    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &data)
                )),
                size,
                truncated: false,
            })
        }
        "binary" => Ok(Preview {
            kind: "binary",
            path: None,
            text: None,
            data_url: None,
            size,
            truncated: false,
        }),
        _ => {
            let (data, total) = sftp
                .read_head(&path, PREVIEW_TEXT_LIMIT)
                .await
                .map_err(to_msg)?;
            Ok(Preview {
                kind: "text",
                path: None,
                text: Some(String::from_utf8_lossy(&data).to_string()),
                data_url: None,
                size: total,
                truncated: (total as usize) > data.len(),
            })
        }
    }
}

/// 保存编辑后的文本（预览面板里"编辑 → 保存"用）。
#[tauri::command]
pub(crate) async fn remote_save_text(
    state: State<'_, AppState>,
    host_id: String,
    path: String,
    text: String,
) -> Result<(), String> {
    let sftp = ensure_sftp(&state, &host_id).await?;
    sftp.write_file(&path, text.as_bytes())
        .await
        .map_err(to_msg)
}
// ------------------------------------------------------------------ ~/.ssh/config 导入

/// 一个待导入的主机，字段名和前端 `SshConfigEntry` 一一对应。
///
/// 不能直接序列化 `nexere_core::sshconfig::SshConfigHost`：
/// core 用的是 `user` / `identity_file` 这种 Rust 风格命名，
/// 前端要的是 `username` / `identityFile`，中间这一层做映射最省事。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SshConfigEntry {
    name: String,
    aliases: Vec<String>,
    hostname: String,
    port: u16,
    username: String,
    identity_file: Option<String>,
    proxy_jump: Option<String>,
    /// 跳板别名能在这份 config 里解析到时，指向那个 Host 的别名
    jump_alias: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SshConfigReport {
    hosts: Vec<SshConfigEntry>,
    notes: Vec<String>,
    skipped: Vec<String>,
    path: Option<String>,
}

/// 读 `~/.ssh/config`（或指定文件）并解析成主机列表。
///
/// 只做解析，不写凭据库：真正落库由前端逐条调 `add_host` 完成，
/// 这样用户能在导入向导里勾选、改认证方式。
#[tauri::command]
pub(crate) async fn import_ssh_config(path: Option<String>) -> Result<SshConfigReport, String> {
    let home = nexere_core::home_dir();
    let file = match path {
        Some(p) if !p.trim().is_empty() => std::path::PathBuf::from(p),
        _ => home
            .as_ref()
            .map(|h| h.join(".ssh").join("config"))
            .ok_or_else(|| "读不到用户主目录，无法定位 ~/.ssh/config".to_string())?,
    };

    let text = tokio::fs::read_to_string(&file)
        .await
        .map_err(|e| format!("读取 {} 失败：{e}", file.display()))?;

    // home 供解析器展开 IdentityFile 里的 `~`
    let parsed = nexere_core::parse_ssh_config(&text, home.as_deref());

    let hosts = parsed
        .hosts
        .iter()
        .map(|h| {
            // jump_alias 只在别名能落到本文件里的 Host 时才有值，
            // 写成 user@host:port 的那种内联跳板交给用户手填
            let jump_alias = h.jump_alias(&parsed.hosts).map(|j| j.name().to_string());
            SshConfigEntry {
                name: h.name().to_string(),
                aliases: h.aliases.clone(),
                hostname: h.hostname.clone(),
                port: h.port,
                username: h.user.clone(),
                identity_file: h
                    .identity_file
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string()),
                proxy_jump: h.proxy_jump.clone(),
                jump_alias,
            }
        })
        .collect();

    Ok(SshConfigReport {
        hosts,
        notes: parsed.notes,
        skipped: parsed.skipped_patterns,
        path: Some(file.to_string_lossy().to_string()),
    })
}

/// 把前端传来的 `~` / `~/...` / `~\...` 展开成本机用户主目录。
/// 预览面板和终端录制都允许用户填 `~/xxx`，但 Rust 侧不会自动展开波浪号，
/// 之前 Windows 上会真的去写一个名为 `~` 的相对目录。
///
/// `pub(crate)`：`local_reveal`（lib.rs）也要用同一套展开规则。
pub(crate) fn expand_local_path(path: &str) -> std::path::PathBuf {
    let trimmed = path.trim();
    let home = nexere_core::home_dir();
    if trimmed == "~" {
        if let Some(h) = home {
            return h;
        }
    } else if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Some(h) = home {
            return h.join(rest);
        }
    }
    std::path::PathBuf::from(path)
}

/// 保存本机文本文件（预览面板里"编辑 → 保存"、终端录制保存用）。
///
/// 和远端那份走同一套前端逻辑，只是不用开 SFTP。
/// 先写临时文件再替换，避免写到一半断电留下半截文件。
/// Windows 的 rename 不能覆盖已存在文件，不能像旧实现那样先删原文件再 rename：
/// 第二步一旦失败（杀软/占用/磁盘满），原文件就永久丢了。这里改成先把原文件
/// 改成备份，新文件就位后再删备份；新文件放不进去就把备份改回来。
#[tauri::command]
pub(crate) async fn local_save_text(path: String, text: String) -> Result<(), String> {
    let target = expand_local_path(&path);
    let tmp = target.with_extension(format!(
        "{}.nexere-tmp",
        target
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default()
    ));
    tokio::fs::write(&tmp, text.as_bytes())
        .await
        .map_err(|e| format!("写入失败：{e}（文件可能只读）"))?;

    let result = if tokio::fs::metadata(&target).await.is_ok() {
        let backup = target.with_extension(format!(
            "{}.nexere-bak",
            target
                .extension()
                .map(|e| e.to_string_lossy().to_string())
                .unwrap_or_default()
        ));
        // 上次异常退出残留的备份直接清掉，避免 rename 因备份已存在而失败
        let _ = tokio::fs::remove_file(&backup).await;
        if let Err(e) = tokio::fs::rename(&target, &backup).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(format!("备份原文件失败：{e}"));
        }
        match tokio::fs::rename(&tmp, &target).await {
            Ok(()) => {
                let _ = tokio::fs::remove_file(&backup).await;
                Ok(())
            }
            Err(e) => {
                let restored = tokio::fs::rename(&backup, &target).await;
                let _ = tokio::fs::remove_file(&tmp).await;
                if restored.is_ok() {
                    Err(format!("替换原文件失败：{e}"))
                } else {
                    Err(format!(
                        "替换原文件失败：{e}；原文件恢复也失败，备份保留在 {}",
                        backup.display()
                    ))
                }
            }
        }
    } else {
        tokio::fs::rename(&tmp, &target)
            .await
            .map_err(|e| format!("保存文件失败：{e}"))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&tmp);
            })
    };
    if result.is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    result
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    /// 最小可用的图片头：这些字节里都带 `0x00`，正是旧实现误判的根源。
    fn png() -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        v.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
        v.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        v
    }

    fn jpeg() -> Vec<u8> {
        vec![
            0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01,
        ]
    }

    fn gif() -> Vec<u8> {
        let mut v = b"GIF89a".to_vec();
        v.extend_from_slice(&[0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00]);
        v
    }

    fn bmp() -> Vec<u8> {
        let mut v = b"BM".to_vec();
        v.extend_from_slice(&[
            0x3e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x36, 0x00, 0x00, 0x00,
        ]);
        v.extend_from_slice(&[0x28, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00]);
        v
    }

    fn webp() -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&[0x24, 0x00, 0x00, 0x00]);
        v.extend_from_slice(b"WEBPVP8 ");
        v.extend_from_slice(&[0x18, 0x00, 0x00, 0x00, 0x30, 0x01, 0x00]);
        v
    }

    #[test]
    fn common_image_headers_are_images_not_binary() {
        // 修复前：PNG/JPEG/GIF/BMP/WebP 的头部含 NUL，classify 一律返回 binary。
        for (name, bytes) in [
            ("png", png()),
            ("jpeg", jpeg()),
            ("gif", gif()),
            ("bmp", bmp()),
            ("webp", webp()),
        ] {
            assert_eq!(classify(&bytes), "image", "{name} 应识别为 image");
            assert!(
                bytes.contains(&0),
                "{name} 测试样本应包含 NUL，才能覆盖旧 bug"
            );
        }
    }

    #[test]
    fn image_mime_matches_magic() {
        assert_eq!(image_mime(&png()), "image/png");
        assert_eq!(image_mime(&jpeg()), "image/jpeg");
        assert_eq!(image_mime(&gif()), "image/gif");
        assert_eq!(image_mime(&bmp()), "image/bmp");
        assert_eq!(image_mime(&webp()), "image/webp");
        assert_eq!(classify(&png()), "image");
    }

    #[test]
    fn binary_with_nul_is_still_binary() {
        // 没有任何图片 magic、但含 NUL 的数据仍按二进制处理
        assert_eq!(classify(b"hello\0world"), "binary");
        assert_eq!(classify(&[0u8; 32]), "binary");
    }

    #[test]
    fn plain_text_and_bm_prefix_text_stay_text() {
        assert_eq!(classify(b""), "text");
        assert_eq!(classify(b"hello\nworld\n"), "text");
        assert_eq!(classify(b"BMW is a car, not a bitmap"), "text");
        assert_eq!(classify(b"BM"), "text");
        assert_eq!(classify(b"GIF is a format"), "text");
    }

    #[test]
    fn local_save_text_overwrites_and_leaves_no_temp_files() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("nexere-local-save-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("note.txt");
        let path = target.to_string_lossy().to_string();
        tauri::async_runtime::block_on(local_save_text(path.clone(), "first".into())).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "first");
        tauri::async_runtime::block_on(local_save_text(path, "second".into())).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "second");
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n != "note.txt")
            .collect();
        assert!(leftovers.is_empty(), "不应残留临时/备份文件：{leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_path_expands_tilde() {
        if let Some(home) = nexere_core::home_dir() {
            assert_eq!(
                expand_local_path("~/nexere-session.cast"),
                home.join("nexere-session.cast")
            );
            assert_eq!(
                expand_local_path("~\\nexere-session.cast"),
                home.join("nexere-session.cast")
            );
            assert_eq!(expand_local_path("~"), home);
        }
        // 非 ~ 开头的路径原样保留
        assert_eq!(
            expand_local_path("/tmp/a.txt"),
            std::path::PathBuf::from("/tmp/a.txt")
        );
        assert_eq!(
            expand_local_path("C:\\tmp\\a.txt"),
            std::path::PathBuf::from("C:\\tmp\\a.txt")
        );
    }
}
