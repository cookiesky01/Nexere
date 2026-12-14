//! Nexere 命令行客户端。
//!
//! 它的存在有两个目的：
//! 1. 让核心库在**没有 GUI** 的情况下也能被完整验证（CI 里跑）
//! 2. 给服务器管理场景提供一个纯文本的入口
//!
//! 用 `NEXERE_VAULT_PASSWORD` 环境变量可以免交互传主密码（脚本用）。

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use nexere_core::{
    download_file, upload_file, AuthMethod, ConflictPolicy, ConnectOptions, Host, Protocol,
    SftpClient, SshClient, SshSession,
};
use nexere_vault::Vault;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "nexere",
    version,
    about = "Nexere —— SSH / SFTP 远程运维客户端",
    long_about = None
)]
struct Cli {
    /// 凭据库路径，默认 ~/.nexere/vault.nxr
    #[arg(long, global = true, env = "NEXERE_VAULT")]
    vault: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 管理主机条目
    Hosts {
        #[command(subcommand)]
        cmd: HostsCmd,
    },
    /// 执行一条远程命令
    Exec {
        /// 主机名或 ID
        host: String,
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
    /// 打开交互式 shell
    Sh { host: String },
    /// 列目录
    Ls {
        host: String,
        #[arg(default_value = ".")]
        path: String,
    },
    /// 下载文件
    Get {
        host: String,
        remote: String,
        local: String,
    },
    /// 上传文件
    Put {
        host: String,
        local: String,
        remote: String,
    },
    /// 上传整个目录（递归）
    PutTree {
        host: String,
        local: String,
        remote: String,
        /// 目标已存在同名文件时：overwrite / skip / rename
        #[arg(long, default_value = "skip")]
        on_conflict: String,
    },
    /// 下载整个目录（递归）
    GetTree {
        host: String,
        remote: String,
        local: String,
        #[arg(long, default_value = "skip")]
        on_conflict: String,
    },
    /// 本地端口转发（等价 ssh -L）
    Forward {
        host: String,
        /// 本地监听，例如 127.0.0.1:13389
        bind: String,
        /// 远端目标，例如 localhost:3389
        target: String,
    },
}

#[derive(Subcommand)]
enum HostsCmd {
    /// 新增一台主机
    Add {
        name: String,
        hostname: String,
        #[arg(short = 'u', long)]
        user: String,
        #[arg(short, long, default_value_t = 22)]
        port: u16,
        /// 密码登录（不填则使用 -k 指定的私钥）
        #[arg(long)]
        password: Option<String>,
        /// 私钥路径
        #[arg(short = 'k', long)]
        key: Option<String>,
        /// 私钥口令
        #[arg(long)]
        passphrase: Option<String>,
        #[arg(short = 'g', long, default_value = "default")]
        group: String,
        /// 跳板机：填一个已存在的主机名，先连它再穿隧道过去（等价 ssh -J）
        #[arg(long)]
        jump: Option<String>,
    },
    /// 从 ~/.ssh/config 批量导入（已存在的同名主机跳过）
    ImportConfig {
        /// 指定 config 文件，默认 ~/.ssh/config
        #[arg(long)]
        file: Option<PathBuf>,
        /// 只打印会导入哪些，不写库
        #[arg(long)]
        dry_run: bool,
    },
    /// 列出所有主机
    List,
    /// 删除主机
    Remove { name: String },
}

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("错误：{e:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    let vault_path = cli.vault.unwrap_or_else(Vault::default_path);

    match cli.cmd {
        Cmd::Hosts { cmd } => handle_hosts(cmd, &vault_path),
        Cmd::Exec { host, command } => {
            let h = load_host(&vault_path, &host)?;
            let client = SshClient::connect(&h, ConnectOptions::default()).await?;
            let out = client.exec(&command.join(" ")).await?;
            print!("{}", out.stdout_lossy());
            eprint!("{}", out.stderr_lossy());
            client.disconnect().await;
            if !out.success() {
                std::process::exit(out.exit_code.unwrap_or(1) as i32);
            }
            Ok(())
        }
        Cmd::Sh { host } => {
            let h = load_host(&vault_path, &host)?;
            run_interactive_shell(&h).await
        }
        Cmd::Ls { host, path } => {
            let h = load_host(&vault_path, &host)?;
            let client = SshClient::connect(&h, ConnectOptions::default()).await?;
            let sftp = SftpClient::open(&client).await?;
            for e in sftp.list(&path).await? {
                println!(
                    "{:>10}  {:<8}  {}",
                    if e.is_dir {
                        "<DIR>".to_string()
                    } else {
                        human_size(e.size)
                    },
                    e.mode,
                    e.name
                );
            }
            sftp.close().await.ok();
            client.disconnect().await;
            Ok(())
        }
        Cmd::Get {
            host,
            remote,
            local,
        } => {
            let h = load_host(&vault_path, &host)?;
            let client = SshClient::connect(&h, ConnectOptions::default()).await?;
            let sftp = SftpClient::open(&client).await?;
            let n = download_file(&sftp, &remote, &local, Some(progress_printer())).await?;
            println!("\n已下载 {n} 字节 -> {local}");
            sftp.close().await.ok();
            client.disconnect().await;
            Ok(())
        }
        Cmd::Put {
            host,
            local,
            remote,
        } => {
            let h = load_host(&vault_path, &host)?;
            let client = SshClient::connect(&h, ConnectOptions::default()).await?;
            let sftp = SftpClient::open(&client).await?;
            let n = upload_file(&sftp, &local, &remote, Some(progress_printer())).await?;
            println!("\n已上传 {n} 字节 -> {remote}");
            sftp.close().await.ok();
            client.disconnect().await;
            Ok(())
        }
        Cmd::PutTree {
            host,
            local,
            remote,
            on_conflict,
        } => {
            let policy = ConflictPolicy::parse(&on_conflict)
                .ok_or_else(|| anyhow!("--on-conflict 只能是 overwrite / skip / rename"))?;
            let h = load_host(&vault_path, &host)?;
            let client = SshClient::connect(&h, ConnectOptions::default()).await?;
            let sftp = SftpClient::open(&client).await?;
            // 目标根目录要先建出来，否则文件写不进去
            sftp.mkdir(&remote).await.ok();
            let outcome = nexere_core::upload_tree(
                &sftp,
                std::path::Path::new(&local),
                &remote,
                policy,
                Some(tree_printer()),
            )
            .await?;
            report_tree("上传", &outcome);
            sftp.close().await.ok();
            client.disconnect().await;
            Ok(())
        }
        Cmd::GetTree {
            host,
            remote,
            local,
            on_conflict,
        } => {
            let policy = ConflictPolicy::parse(&on_conflict)
                .ok_or_else(|| anyhow!("--on-conflict 只能是 overwrite / skip / rename"))?;
            let h = load_host(&vault_path, &host)?;
            let client = SshClient::connect(&h, ConnectOptions::default()).await?;
            let sftp = SftpClient::open(&client).await?;
            let outcome = nexere_core::download_tree(
                &sftp,
                &remote,
                std::path::Path::new(&local),
                policy,
                Some(tree_printer()),
            )
            .await?;
            report_tree("下载", &outcome);
            sftp.close().await.ok();
            client.disconnect().await;
            Ok(())
        }
        Cmd::Forward { host, bind, target } => {
            let h = load_host(&vault_path, &host)?;
            let bind: std::net::SocketAddr = bind
                .parse()
                .with_context(|| format!("本地监听地址格式不对：{bind}"))?;
            let (th, tp) = target
                .rsplit_once(':')
                .ok_or_else(|| anyhow!("远端目标要写成 host:port，例如 localhost:3389"))?;
            let spec = nexere_core::ForwardSpec {
                bind,
                target_host: th.to_string(),
                target_port: tp.parse().context("远端端口不是数字")?,
            };
            let handle = nexere_core::forward::start(&h, spec).await?;
            println!(
                "转发已启动：{} -> {}:{}",
                handle.spec.bind, handle.spec.target_host, handle.spec.target_port
            );
            println!("按 Ctrl+C 停止");
            tokio::signal::ctrl_c().await?;
            handle.stop().await;
            Ok(())
        }
    }
}

fn handle_hosts(cmd: HostsCmd, vault_path: &Path) -> Result<()> {
    match cmd {
        HostsCmd::Add {
            name,
            hostname,
            user,
            port,
            password,
            key,
            passphrase,
            group,
            jump,
        } => {
            let mut vault = open_or_create_vault(vault_path)?;
            let auth = match (password, key) {
                (Some(p), _) => AuthMethod::Password { password: p },
                (None, Some(k)) => AuthMethod::Key {
                    path: k,
                    passphrase,
                },
                (None, None) => return Err(anyhow!("要么给 --password，要么给 --key <私钥路径>")),
            };

            // 跳板机从库里取，允许链式（跳板机自己也可以有跳板）
            let jump_host = match &jump {
                None => None,
                Some(jname) => {
                    let v = open_or_create_vault(vault_path)?;
                    let mut j = v
                        .find(jname)
                        .cloned()
                        .ok_or_else(|| anyhow!("找不到跳板机：{jname}"))?;
                    // 跳板机上不再叠一层，避免误配成自环
                    j.jump = None;
                    if j.hostname == hostname && j.port == port {
                        return Err(anyhow!("跳板机不能是它自己"));
                    }
                    Some(Box::new(j))
                }
            };

            let host = Host {
                id: format!("{}-{}", name, now_millis()),
                name,
                group,
                hostname,
                port,
                username: user,
                auth,
                tags: vec![],
                note: String::new(),
                jump: jump_host,
                protocol: Protocol::Ssh,
                agent_forward: false,
                serial: Default::default(),
            };
            println!(
                "已添加：{} ({}@{})",
                host.name, host.username, host.hostname
            );
            vault.add_host(host)?;
            Ok(())
        }
        HostsCmd::ImportConfig { file, dry_run } => {
            let from_file = file.is_some();
            let parsed = match file {
                Some(p) => {
                    let text = std::fs::read_to_string(&p)
                        .with_context(|| format!("读不了 {}", p.display()))?;
                    nexere_core::parse_ssh_config(&text, nexere_core::home_dir().as_deref())
                }
                None => nexere_core::sshconfig::load(None)?,
            };
            for n in &parsed.notes {
                eprintln!("提示：{n}");
            }
            if parsed.hosts.is_empty() {
                println!(
                    "没有解析到可导入的主机（{}）",
                    if from_file {
                        "检查文件内容"
                    } else {
                        "~/.ssh/config 不存在或为空"
                    }
                );
                return Ok(());
            }
            let candidates = ssh_config_to_hosts(&parsed);
            if dry_run {
                println!("{:<20} {:<30} 认证", "名称", "地址");
                for h in &candidates {
                    let auth = match &h.auth {
                        AuthMethod::Key { path, .. } => format!("key {path}"),
                        AuthMethod::Password { .. } => "待填密码".to_string(),
                    };
                    let addr = format!("{}@{}:{}", h.username, h.hostname, h.port);
                    println!("{:<20} {:<30} {}", h.name, addr, auth);
                }
                println!("\n共 {} 台（--dry-run 不写入）", candidates.len());
                return Ok(());
            }
            let mut vault = open_or_create_vault(vault_path)?;
            let mut added = 0usize;
            let mut skipped = 0usize;
            for h in candidates {
                if vault.hosts().iter().any(|x| x.name == h.name) {
                    skipped += 1;
                    continue;
                }
                vault.add_host(h)?;
                added += 1;
            }
            vault.save()?;
            println!("已导入 {added} 台，跳过重名 {skipped} 台");
            Ok(())
        }
        HostsCmd::List => {
            let vault = open_or_create_vault(vault_path)?;
            if vault.is_empty() {
                println!("（还没有主机，用 nexere hosts add 添加）");
                return Ok(());
            }
            for h in vault.hosts() {
                let auth = match &h.auth {
                    AuthMethod::Password { .. } => "password",
                    AuthMethod::Key { .. } => "key",
                };
                println!(
                    "{:<20} {:<6} {}@{}:{:<5} [{}]",
                    h.name, h.group, h.username, h.hostname, h.port, auth
                );
            }
            Ok(())
        }
        HostsCmd::Remove { name } => {
            let mut vault = open_or_create_vault(vault_path)?;
            if vault.remove_host(&name)? {
                println!("已删除：{name}");
            } else {
                println!("没找到：{name}");
            }
            Ok(())
        }
    }
}

/// 把解析结果转成 vault 里的 `Host`。
///
/// 几个刻意的取舍：
/// - 分组统一叫 `ssh-config`，方便一键删掉整批导入的条目
/// - 有 `IdentityFile` 就按密钥登录；没有就留一个空密码，等用户自己补
///   （从 config 里读不到密码，这是 OpenSSH 的设计）
/// - `ProxyJump` 只解析本文件里的别名，且只建**一层**跳板；
///   `ops@1.2.3.4:22` 这种内联写法没法在导入时安全展开，留给用户手填
fn ssh_config_to_hosts(parsed: &nexere_core::SshConfigParse) -> Vec<Host> {
    parsed
        .hosts
        .iter()
        .map(|h| {
            let jump = h.jump_alias(&parsed.hosts).map(|j| {
                Box::new(Host {
                    id: format!("{}-jump", j.name()),
                    name: format!("{}（跳板）", j.name()),
                    group: "ssh-config".into(),
                    hostname: j.hostname.clone(),
                    port: j.port,
                    username: j.user.clone(),
                    auth: j
                        .identity_file
                        .as_ref()
                        .map(|p| AuthMethod::Key {
                            path: p.display().to_string(),
                            passphrase: None,
                        })
                        .unwrap_or(AuthMethod::Password {
                            password: String::new(),
                        }),
                    tags: vec![],
                    note: "由 ~/.ssh/config 的 ProxyJump 推导".into(),
                    protocol: Protocol::Ssh,
                    jump: None,
                    agent_forward: false,
                    serial: Default::default(),
                })
            });
            Host {
                id: h.name().to_string(),
                name: h.name().to_string(),
                group: "ssh-config".into(),
                hostname: h.hostname.clone(),
                port: h.port,
                username: h.user.clone(),
                auth: match &h.identity_file {
                    Some(p) => AuthMethod::Key {
                        path: p.display().to_string(),
                        passphrase: None,
                    },
                    None => AuthMethod::Password {
                        password: String::new(),
                    },
                },
                tags: vec![],
                note: "从 ~/.ssh/config 导入".into(),
                protocol: Protocol::Ssh,
                jump,
                agent_forward: false,
                serial: Default::default(),
            }
        })
        .collect()
}

fn open_or_create_vault(path: &Path) -> Result<Vault> {
    let pw = vault_password()?;
    if Vault::exists(path) {
        Ok(Vault::open(path, &pw)?)
    } else {
        Ok(Vault::create(path, &pw)?)
    }
}

fn load_host(path: &Path, name: &str) -> Result<Host> {
    let vault = open_or_create_vault(path)?;
    vault
        .find(name)
        .cloned()
        .ok_or_else(|| anyhow!("找不到主机：{name}（用 nexere hosts list 看看有哪些）"))
}

fn vault_password() -> Result<String> {
    if let Ok(p) = std::env::var("NEXERE_VAULT_PASSWORD") {
        return Ok(p);
    }
    Ok(rpassword::prompt_password("凭据库主密码：")?)
}

/// 交互式 shell：raw 模式 + 双向搬运。
async fn run_interactive_shell(host: &Host) -> Result<()> {
    use std::io::Write;
    use tokio::io::AsyncReadExt;

    let client = SshClient::connect(host, ConnectOptions::default()).await?;
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let session: SshSession = client
        .open_shell("xterm-256color", cols as u32, rows as u32)
        .await?;

    crossterm::terminal::enable_raw_mode()?;

    let SshSession { mut read, write } = session;

    // 远端 -> 本地
    let printer = tokio::spawn(async move {
        let mut out = std::io::stdout();
        while let Some(msg) = read.wait().await {
            match msg {
                nexere_core::ChannelMsg::Data { data } => {
                    let _ = out.write_all(&data);
                    let _ = out.flush();
                }
                nexere_core::ChannelMsg::Eof | nexere_core::ChannelMsg::Close => break,
                _ => {}
            }
        }
    });

    // 本地 -> 远端
    let mut stdin = tokio::io::stdin();
    let mut buf = [0u8; 4096];
    loop {
        let n = stdin.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if write.data(&buf[..n]).await.is_err() {
            break;
        }
    }

    // 输入结束后先告诉远端「我说完了」，再等两秒让它把剩余输出吐干净，
    // 否则 `echo x | nexere sh host` 这种用法会看不到结果。
    let _ = write.eof().await;
    let mut printer = printer;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), &mut printer).await;
    printer.abort();

    crossterm::terminal::disable_raw_mode()?;
    client.disconnect().await;
    println!("\n[已断开]");
    Ok(())
}

/// 进度条回调：往 stderr 画一行 `\r` 覆盖式进度。
fn progress_printer() -> nexere_core::transfer::ProgressFn {
    use std::io::Write;
    std::sync::Arc::new(|p: nexere_core::Progress| {
        let pct = (p.fraction() * 100.0) as u32;
        eprint!(
            "\r{:>3}%  {}/{}",
            pct,
            human_size(p.transferred),
            human_size(p.total)
        );
        let _ = std::io::stderr().flush();
    })
}

/// 目录传输的进度：终端里只有一行，交替显示文件和字节。
fn tree_printer() -> nexere_core::TreeProgressFn {
    use std::io::Write;
    std::sync::Arc::new(|p: nexere_core::TreeProgress| {
        eprint!(
            "\r{:>3}%  {}/{} 个文件  {} / {}",
            (p.fraction() * 100.0) as u32,
            p.files_done,
            p.files_total,
            human_size(p.bytes_done),
            human_size(p.bytes_total)
        );
        let _ = std::io::stderr().flush();
    })
}

fn report_tree(verb: &str, o: &nexere_core::TreeOutcome) {
    println!(
        "\n{verb}完成：{} 个文件，{}{}",
        o.files,
        human_size(o.bytes),
        if o.skipped > 0 {
            format!("，跳过 {}", o.skipped)
        } else {
            String::new()
        }
    );
    if !o.failed.is_empty() {
        println!("以下 {} 个文件失败：", o.failed.len());
        for (path, err) in o.failed.iter().take(10) {
            println!("  {path}: {err}");
        }
    }
}

fn human_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}
