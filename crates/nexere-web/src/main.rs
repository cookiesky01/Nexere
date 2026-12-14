//! Nexere 浏览器端。
//!
//! 定位：在**一台你本来就开着的机器**上跑一个进程（家里的 NAS、公司跳板机、
//! 常开的开发机），手机、平板、别人的笔记本打开网页就能连你所有的服务器。
//! 不需要公网 IP、不需要买服务器——它跟桌面端读同一个加密凭据库。
//!
//! 安全边界（刻意做成这样）：
//! - 默认只监听 `127.0.0.1`，要对外必须显式 `--bind 0.0.0.0`
//! - 登录用凭据库主密码（能解开库才放行），另可加一道 `--token` 访问口令
//! - 会话 token 只存内存，进程重启即失效
//! - 主机列表返回的 DTO 里**没有**密码与私钥路径
//!
//! 传输协议：`/api/shell` 走 WebSocket，二进制帧直接是 SSH 的原始字节，
//! 这样前端可以 `xterm.write(Uint8Array)` 原样渲染 ANSI，不用做任何转码。

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tracing::{info, warn};

use nexere_core::{ChannelMsg, ConnectOptions, Host, RemoteEntry, SftpClient, SshClient};
use nexere_vault::Vault;

const INDEX_HTML: &str = include_str!("index.html");

#[derive(Parser, Debug)]
#[command(
    name = "nexere-web",
    about = "Nexere 的浏览器端：手机/平板打开网页就能连你的服务器"
)]
struct Args {
    /// 监听地址。默认只听本机；要给局域网访问改成 0.0.0.0
    #[arg(long, default_value = "127.0.0.1")]
    bind: String,

    #[arg(long, default_value_t = 8420)]
    port: u16,

    /// 访问口令（可选）。设了之后登录页要多填一项，防止同一台机器上的其他人直接打开
    #[arg(long)]
    token: Option<String>,

    /// 凭据库路径，默认与桌面端一致
    #[arg(long)]
    vault: Option<String>,
}

/// 进程内共享状态。
struct App {
    vault: Mutex<Option<Vault>>,
    /// 已登录的会话 token
    sessions: Mutex<HashSet<String>>,
    /// host_id -> 复用中的 SSH 连接（手机刷新页面不用重新握手）
    clients: Mutex<HashMap<String, Arc<SshClient>>>,
    /// 启动参数里给的口令；None 表示不校验
    token: Option<String>,
    vault_path: std::path::PathBuf,
}

// ------------------------------------------------------------------ 登录

#[derive(Deserialize)]
struct LoginReq {
    password: String,
    #[serde(default)]
    token: Option<String>,
}

#[derive(Serialize)]
struct LoginResp {
    token: String,
    hosts: usize,
}

async fn login(State(app): State<Arc<App>>, Json(req): Json<LoginReq>) -> Response {
    if let Some(expect) = &app.token {
        if req.token.as_deref() != Some(expect.as_str()) {
            return err(StatusCode::UNAUTHORIZED, "访问口令不对");
        }
    }

    // Argon2 解密是 CPU 密集的，别占着 async runtime 的线程
    let path = app.vault_path.clone();
    let pwd = req.password.clone();
    let opened = tokio::task::spawn_blocking(move || Vault::open(&path, &pwd)).await;

    let vault = match opened {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return err(StatusCode::UNAUTHORIZED, &format!("解锁失败：{e}")),
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, &format!("内部错误：{e}")),
    };

    let n = vault.len();
    *app.vault.lock().await = Some(vault);

    let token = random_token();
    app.sessions.lock().await.insert(token.clone());
    info!("新会话登录，主机 {n} 台");

    Json(LoginResp { token, hosts: n }).into_response()
}

fn random_token() -> String {
    use rand::RngCore;
    let mut buf = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(serde_json::json!({ "error": msg }))).into_response()
}

/// 从 `Authorization: Bearer xxx` 里取 token 并校验。
async fn authed(app: &Arc<App>, headers: &HeaderMap) -> bool {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    app.sessions.lock().await.contains(token)
}

// ------------------------------------------------------------------ 主机

/// 给浏览器的脱敏主机信息：**不含密码、不含私钥路径**。
#[derive(Serialize)]
struct HostView {
    id: String,
    name: String,
    group: String,
    hostname: String,
    port: u16,
    username: String,
    protocol: String,
}

async fn hosts(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if !authed(&app, &headers).await {
        return err(StatusCode::UNAUTHORIZED, "请先登录");
    }
    let guard = app.vault.lock().await;
    let Some(v) = guard.as_ref() else {
        return err(StatusCode::UNAUTHORIZED, "凭据库未解锁");
    };
    let list: Vec<HostView> = v
        .hosts()
        .iter()
        .map(|h| HostView {
            id: h.id.clone(),
            name: h.name.clone(),
            group: h.group.clone(),
            hostname: h.hostname.clone(),
            port: h.port,
            username: h.username.clone(),
            protocol: format!("{:?}", h.protocol).to_lowercase(),
        })
        .collect();
    Json(list).into_response()
}

async fn get_host(app: &Arc<App>, host_id: &str) -> Result<Host, String> {
    let guard = app.vault.lock().await;
    let v = guard.as_ref().ok_or("凭据库未解锁")?;
    v.find(host_id)
        .cloned()
        .ok_or_else(|| format!("找不到主机 {host_id}"))
}

async fn get_client(app: &Arc<App>, host_id: &str) -> Result<Arc<SshClient>, String> {
    if let Some(c) = app.clients.lock().await.get(host_id).cloned() {
        return Ok(c);
    }
    let host = get_host(app, host_id).await?;
    let client = Arc::new(
        SshClient::connect(&host, ConnectOptions::default())
            .await
            .map_err(|e| e.to_string())?,
    );
    app.clients
        .lock()
        .await
        .insert(host_id.to_string(), client.clone());
    Ok(client)
}

// ------------------------------------------------------------------ 终端

#[derive(Deserialize)]
struct ShellQuery {
    host: String,
    token: String,
    #[serde(default = "def_cols")]
    cols: u32,
    #[serde(default = "def_rows")]
    rows: u32,
}

fn def_cols() -> u32 {
    100
}

fn def_rows() -> u32 {
    30
}

async fn shell(
    ws: WebSocketUpgrade,
    State(app): State<Arc<App>>,
    Query(q): Query<ShellQuery>,
) -> Response {
    if !app.sessions.lock().await.contains(&q.token) {
        return err(StatusCode::UNAUTHORIZED, "会话已失效，请重新登录");
    }
    ws.on_upgrade(move |socket| shell_loop(socket, app, q))
}

#[derive(Deserialize)]
#[serde(tag = "t")]
enum ClientMsg {
    /// 键盘输入
    #[serde(rename = "i")]
    Input { d: String },
    /// 终端尺寸变化
    #[serde(rename = "r")]
    Resize { c: u32, r: u32 },
}

async fn shell_loop(socket: WebSocket, app: Arc<App>, q: ShellQuery) {
    let client = match get_client(&app, &q.host).await {
        Ok(c) => c,
        Err(e) => {
            let mut s = socket;
            let _ = s
                .send(Message::Text(format!(
                    "\r\n\x1b[31m连接失败：{e}\x1b[0m\r\n"
                )))
                .await;
            let _ = s.close().await;
            return;
        }
    };

    let session = match client.open_shell("xterm-256color", q.cols, q.rows).await {
        Ok(s) => s,
        Err(e) => {
            let mut s = socket;
            let _ = s
                .send(Message::Text(format!(
                    "\r\n\x1b[31m打开终端失败：{e}\x1b[0m\r\n"
                )))
                .await;
            let _ = s.close().await;
            return;
        }
    };

    let (mut reader, writer) = session.split();
    let writer = Arc::new(writer);
    let (mut tx, mut rx) = socket.split();

    // 远端 → 浏览器：直接发二进制，前端原样喂给 xterm
    let mut pump = tokio::spawn(async move {
        while let Some(msg) = reader.next().await {
            match msg {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    if tx.send(Message::Binary(data.to_vec())).await.is_err() {
                        break;
                    }
                }
                ChannelMsg::ExitStatus { .. } | ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
    });

    // 浏览器 → 远端：文本是 JSON 控制帧，二进制是裸输入
    let w = writer.clone();
    let mut input = tokio::spawn(async move {
        while let Some(Ok(msg)) = rx.next().await {
            match msg {
                Message::Text(t) => match serde_json::from_str::<ClientMsg>(&t) {
                    Ok(ClientMsg::Input { d }) => {
                        if w.write_bytes(d.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    Ok(ClientMsg::Resize { c, r }) => {
                        let _ = w.resize(c, r).await;
                    }
                    Err(_) => {
                        // 不是控制帧就当成原始按键
                        if w.write_bytes(t.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                },
                Message::Binary(b) => {
                    if w.write_bytes(&b).await.is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });

    tokio::select! {
        _ = &mut pump => {}
        _ = &mut input => {}
    }
    pump.abort();
    input.abort();
    let _ = writer.close().await;
}

// ------------------------------------------------------------------ 文件

#[derive(Deserialize)]
struct PathQuery {
    host: String,
    #[serde(default)]
    path: String,
}

async fn need_auth(app: &Arc<App>, headers: &HeaderMap) -> Option<Response> {
    if authed(app, headers).await {
        None
    } else {
        Some(err(StatusCode::UNAUTHORIZED, "请先登录"))
    }
}

async fn open_sftp(app: &Arc<App>, host: &str) -> Result<SftpClient, String> {
    let client = get_client(app, host).await?;
    SftpClient::open(&client).await.map_err(|e| e.to_string())
}

async fn files(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Query(q): Query<PathQuery>,
) -> Response {
    if let Some(r) = need_auth(&app, &headers).await {
        return r;
    }
    let sftp = match open_sftp(&app, &q.host).await {
        Ok(s) => s,
        Err(e) => return err(StatusCode::BAD_GATEWAY, &e),
    };
    let path = if q.path.trim().is_empty() {
        "."
    } else {
        q.path.as_str()
    };
    match sftp.list(path).await {
        Ok(list) => {
            let mut entries: Vec<RemoteEntry> = list;
            entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            Json(entries).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

async fn download(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Query(q): Query<PathQuery>,
) -> Response {
    if let Some(r) = need_auth(&app, &headers).await {
        return r;
    }
    let sftp = match open_sftp(&app, &q.host).await {
        Ok(s) => s,
        Err(e) => return err(StatusCode::BAD_GATEWAY, &e),
    };
    // 浏览器端下载走内存，超过 128MB 先劝退——这种文件本来就该用桌面端传
    match sftp.stat(&q.path).await {
        Ok(st) if st.size > 128 * 1024 * 1024 => {
            return err(
                StatusCode::PAYLOAD_TOO_LARGE,
                "文件超过 128MB，请用桌面端下载",
            )
        }
        _ => {}
    }
    match sftp.read_file(&q.path).await {
        Ok(data) => {
            let name = q.path.rsplit('/').next().unwrap_or("download");
            let mut resp = data.into_response();
            resp.headers_mut().insert(
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\"").parse().unwrap(),
            );
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                "application/octet-stream".parse().unwrap(),
            );
            resp
        }
        Err(e) => err(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

async fn upload(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Query(q): Query<PathQuery>,
    body: Bytes,
) -> Response {
    if let Some(r) = need_auth(&app, &headers).await {
        return r;
    }
    if q.path.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "缺少目标路径");
    }
    let sftp = match open_sftp(&app, &q.host).await {
        Ok(s) => s,
        Err(e) => return err(StatusCode::BAD_GATEWAY, &e),
    };
    match sftp.write_file(&q.path, &body).await {
        Ok(()) => Json(serde_json::json!({ "ok": true, "bytes": body.len() })).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

// ------------------------------------------------------------------ 入口

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true, "app": "nexere-web" }))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "nexere_web=info".into()),
        )
        .init();

    let args = Args::parse();
    let vault_path = args
        .vault
        .map(std::path::PathBuf::from)
        .unwrap_or_else(Vault::default_path);

    if !vault_path.exists() {
        warn!(
            "凭据库不存在：{}。请先在桌面端创建并添加主机，或用 --vault 指定路径。",
            vault_path.display()
        );
    }

    let app = Arc::new(App {
        vault: Mutex::new(None),
        sessions: Mutex::new(HashSet::new()),
        clients: Mutex::new(HashMap::new()),
        token: args.token.clone(),
        vault_path,
    });

    let router = Router::new()
        .route("/", get(index))
        .route("/api/health", get(health))
        .route("/api/login", post(login))
        .route("/api/hosts", get(hosts))
        .route("/api/shell", get(shell))
        .route("/api/files", get(files))
        .route("/api/download", get(download))
        .route("/api/upload", post(upload))
        // 上传走内存，给 256MB 上限；再大就该用桌面端的流式传输
        .layer(axum::extract::DefaultBodyLimit::max(256 * 1024 * 1024))
        .with_state(app);

    let addr: SocketAddr = format!("{}:{}", args.bind, args.port).parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;

    if args.bind == "0.0.0.0" || args.bind == "::" {
        info!("监听 {addr}（对所有网卡开放）");
        info!("局域网内用 http://<本机IP>:{} 访问", args.port);
    } else {
        info!("监听 {addr}");
        info!("打开 http://127.0.0.1:{}", args.port);
        info!("手机要访问就先加 --bind 0.0.0.0，再用本机局域网 IP 打开");
    }
    if args.token.is_none() {
        info!("未设置访问口令（--token）。登录只需凭据库主密码。");
    }

    axum::serve(listener, router).await?;
    Ok(())
}
