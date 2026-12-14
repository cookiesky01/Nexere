//! `~/.ssh/config` 解析与导入。
//!
//! 目标不是实现 OpenSSH 的全部语法，而是把**运维真会用到的字段**读出来：
//! `Host` / `HostName` / `Port` / `User` / `IdentityFile` / `ProxyJump`。
//!
//! 明确不做的事：
//! - `Match` 块（条件式配置）直接跳过，不猜
//! - `Include` 不展开（会引入递归与路径歧义），只在结果里标记 "有 Include 被忽略"
//! - 通配 Host（`Host web-*`）不导入：它不是一个具体的主机，导进来只会产生
//!   一条连不上的记录。`Host *` 例外，它被当作"默认值"应用到所有真实主机上。
//!
//! 解析是纯函数（`parse`），文件读取是薄封装（`load`），所以单测不需要碰文件系统。

use std::path::{Path, PathBuf};

/// 从 config 里解析出的一条主机。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshConfigHost {
    /// 这一行 `Host` 后面的所有别名，第一个作为显示名
    pub aliases: Vec<String>,
    pub hostname: String,
    pub port: u16,
    pub user: String,
    /// 私钥路径（已展开 `~`），没写就是 None
    pub identity_file: Option<PathBuf>,
    /// 原样保留的 ProxyJump 值：可能是 `user@host:port`，也可能是个别名
    pub proxy_jump: Option<String>,
}

impl SshConfigHost {
    /// 展示用名称
    pub fn name(&self) -> &str {
        self.aliases.first().map(String::as_str).unwrap_or("")
    }

    /// ProxyJump 指向的是本文件里的另一个 `Host` 别名吗？
    ///
    /// `user@jump:22` 形式不算别名；只有形如 `jump` / `jump-host` 这种
    /// 单段、且能在 `hosts` 里找到同名的才算。
    pub fn jump_alias<'a>(&self, hosts: &'a [SshConfigHost]) -> Option<&'a SshConfigHost> {
        let raw = self.proxy_jump.as_deref()?;
        if raw.contains('@') || raw.contains(':') {
            return None;
        }
        hosts.iter().find(|h| h.aliases.iter().any(|a| a == raw))
    }
}

/// 解析结果：主机列表 + 解析过程中的提醒（给界面用）。
#[derive(Debug, Clone, Default)]
pub struct SshConfigParse {
    pub hosts: Vec<SshConfigHost>,
    /// 例如 "第 12 行：Include 未展开"、"第 30 行：Match 块已跳过"
    pub notes: Vec<String>,
    /// 被忽略的通配 Host，例如 "web-*"
    pub skipped_patterns: Vec<String>,
}

/// 一个块的原始键值，最后再统一落成 `SshConfigHost`。
#[derive(Default, Clone)]
struct Block {
    aliases: Vec<String>,
    hostname: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    identity: Option<String>,
    jump: Option<String>,
    /// 是否来自 `Host *`：这种块不当主机，只当默认值
    is_default: bool,
    /// 通配但不等于 `*`
    is_pattern: bool,
}

type Kv = (String, String);

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 {
        let b = v.as_bytes();
        if (b[0] == b'"' && b[v.len() - 1] == b'"') || (b[0] == b'\'' && b[v.len() - 1] == b'\'') {
            return v[1..v.len() - 1].to_string();
        }
    }
    v.to_string()
}

/// 把 `~` 展开成 home。只处理开头的 `~/`，其他保持原样。
pub fn expand_tilde(p: &str, home: Option<&Path>) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Some(h) = home {
            return h.join(rest);
        }
    }
    if p == "~" {
        if let Some(h) = home {
            return h.to_path_buf();
        }
    }
    PathBuf::from(p)
}

/// 解析 config 文本。`home` 用于展开 `~`，传 None 就保持原样。
pub fn parse(text: &str, home: Option<&Path>) -> SshConfigParse {
    let mut out = SshConfigParse::default();
    let mut blocks: Vec<Block> = Vec::new();
    let mut cur: Option<Block> = None;
    // 全局键值（出现在第一个 Host 之前的），作为所有主机的默认值
    let mut global: Vec<Kv> = Vec::new();
    let mut in_match = false;

    for (idx, raw_line) in text.lines().enumerate() {
        let lineno = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // 键和值之间可以是空白也可以是 `=`
        let (key, value) = match line.find('=') {
            Some(eq) if !line[..eq].contains(char::is_whitespace) => {
                (line[..eq].trim(), line[eq + 1..].trim())
            }
            _ => {
                let mut it = line.splitn(2, char::is_whitespace);
                let k = it.next().unwrap_or("").trim();
                let v = it.next().unwrap_or("").trim();
                (k, v)
            }
        };
        let key_l = key.to_ascii_lowercase();
        let value = unquote(value);

        match key_l.as_str() {
            "host" => {
                in_match = false;
                if let Some(b) = cur.take() {
                    blocks.push(b);
                }
                let aliases: Vec<String> = value
                    .split_whitespace()
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if aliases.is_empty() {
                    out.notes
                        .push(format!("第 {lineno} 行：Host 后面没有名字，已忽略"));
                    continue;
                }
                let is_default = aliases.len() == 1 && aliases[0] == "*";
                let is_pattern = aliases.iter().any(|a| a.contains('*') || a.contains('?'));
                cur = Some(Block {
                    aliases,
                    is_default,
                    is_pattern: is_pattern && !is_default,
                    ..Default::default()
                });
            }
            "match" => {
                in_match = true;
                out.notes
                    .push(format!("第 {lineno} 行：Match 块不支持，已跳过"));
            }
            "include" => {
                out.notes
                    .push(format!("第 {lineno} 行：Include {value} 未展开"));
            }
            _ => {
                // Match 块里的键全部丢弃（条件式配置无法静态求值）
                if in_match {
                    continue;
                }
                if let Some(b) = cur.as_mut() {
                    match key_l.as_str() {
                        "hostname" => b.hostname = Some(value.clone()),
                        "port" => {
                            // OpenSSH 允许 `Port 2222`，非法值就当没写，只提示
                            if let Ok(p) = value.parse::<u16>() {
                                b.port = Some(p);
                            } else {
                                out.notes.push(format!(
                                    "第 {lineno} 行：Port {value} 不是合法端口，已忽略"
                                ));
                            }
                        }
                        "user" => b.user = Some(value.clone()),
                        "identityfile" => b.identity = Some(value.clone()),
                        "proxyjump" => b.jump = Some(value.clone()),
                        _ => {}
                    }
                } else {
                    // 第一个 Host 之前的键 = 全局默认值
                    global.push((key_l, value));
                }
            }
        }
    }
    if let Some(b) = cur.take() {
        blocks.push(b);
    }

    // 全局默认值
    let mut def_hostname: Option<String> = None;
    let mut def_port: u16 = 22;
    let mut def_user: String = String::new();
    let mut def_identity: Option<String> = None;
    let mut def_jump: Option<String> = None;
    for (k, v) in &global {
        match k.as_str() {
            "hostname" => def_hostname = Some(v.clone()),
            "port" => {
                if let Ok(p) = v.parse() {
                    def_port = p;
                }
            }
            "user" => def_user = v.clone(),
            "identityfile" => def_identity = Some(v.clone()),
            "proxyjump" => def_jump = Some(v.clone()),
            _ => {}
        }
    }

    // Host * 块也是默认值，优先级高于全局（按 OpenSSH 的"首次匹配生效"，
    // 但为了直觉，这里让具体块 > Host * > 全局）
    let mut star: Option<&Block> = None;
    for b in blocks.iter().filter(|b| b.is_default) {
        star = Some(b);
    }

    for b in &blocks {
        if b.is_default {
            continue;
        }
        if b.is_pattern {
            out.skipped_patterns.push(b.aliases.join(" "));
            continue;
        }
        let pick = |f: fn(&Block) -> Option<&String>| -> Option<String> {
            f(b).or_else(|| star.and_then(f)).cloned()
        };
        let port = b.port.or(star.and_then(|s| s.port)).unwrap_or(def_port);
        let hostname = pick(|x| x.hostname.as_ref())
            .or_else(|| def_hostname.clone())
            .unwrap_or_else(|| b.aliases[0].clone());
        let user = pick(|x| x.user.as_ref())
            .or_else(|| Some(def_user.clone()).filter(|s| !s.is_empty()))
            .unwrap_or_default();
        let identity = pick(|x| x.identity.as_ref()).or_else(|| def_identity.clone());
        let jump = pick(|x| x.jump.as_ref()).or_else(|| def_jump.clone());

        out.hosts.push(SshConfigHost {
            aliases: b.aliases.clone(),
            hostname,
            port,
            user,
            identity_file: identity.as_deref().map(|p| expand_tilde(p, home)),
            proxy_jump: jump,
        });
    }

    out
}

/// 读 `~/.ssh/config`。文件不存在返回空（不算错误）。
pub fn load(home: Option<&Path>) -> Result<SshConfigParse, std::io::Error> {
    let base = home
        .map(Path::to_path_buf)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let path = base.join(".ssh").join("config");
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(parse(&text, Some(&base))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(SshConfigParse::default()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_block() {
        let text = r#"
Host web
  HostName 10.0.3.21
  User deploy
  Port 2222
  IdentityFile ~/.ssh/id_ed25519
"#;
        let r = parse(text, Some(Path::new("/home/z")));
        assert_eq!(r.hosts.len(), 1);
        let h = &r.hosts[0];
        assert_eq!(h.name(), "web");
        assert_eq!(h.hostname, "10.0.3.21");
        assert_eq!(h.port, 2222);
        assert_eq!(h.user, "deploy");
        assert_eq!(
            h.identity_file.as_deref(),
            Some(Path::new("/home/z/.ssh/id_ed25519"))
        );
    }

    #[test]
    fn defaults_apply_in_order() {
        // 全局 User + Host * 的 Port，都应被继承；具体块覆盖 User
        let text = r#"
User global-user
Host *
  Port 2200
Host db
  HostName 10.0.4.11
  User dba
"#;
        let r = parse(text, None);
        assert_eq!(r.hosts.len(), 1);
        let h = &r.hosts[0];
        assert_eq!(h.port, 2200);
        assert_eq!(h.user, "dba");
        assert_eq!(h.hostname, "10.0.4.11");
    }

    #[test]
    fn multiple_aliases_and_comments() {
        let text = "# 注释\nHost a b c\n    Hostname=example.com\n";
        let r = parse(text, None);
        assert_eq!(r.hosts.len(), 1);
        assert_eq!(r.hosts[0].aliases, vec!["a", "b", "c"]);
        assert_eq!(r.hosts[0].hostname, "example.com");
        assert_eq!(r.hosts[0].port, 22);
    }

    #[test]
    fn quotes_are_stripped() {
        let text = "Host q\n  HostName \"my host\"\n  User 'root'\n";
        let r = parse(text, None);
        assert_eq!(r.hosts[0].hostname, "my host");
        assert_eq!(r.hosts[0].user, "root");
    }

    #[test]
    fn pattern_hosts_are_skipped() {
        let text = "Host web-*\n  User x\nHost real\n  HostName 1.2.3.4\n";
        let r = parse(text, None);
        assert_eq!(r.hosts.len(), 1);
        assert_eq!(r.hosts[0].name(), "real");
        assert_eq!(r.skipped_patterns, vec!["web-*"]);
    }

    #[test]
    fn match_and_include_are_reported() {
        let text = "Include config.d/*\nMatch host foo\n  User nope\nHost ok\n  HostName 9.9.9.9\n";
        let r = parse(text, None);
        assert_eq!(r.hosts.len(), 1);
        assert_eq!(r.hosts[0].name(), "ok");
        assert!(r.notes.iter().any(|n| n.contains("Include")));
        assert!(r.notes.iter().any(|n| n.contains("Match")));
    }

    #[test]
    fn jump_alias_resolution() {
        let text = r#"
Host jump
  HostName 10.0.0.2
  User ops
Host target
  HostName 10.0.3.21
  ProxyJump jump
Host raw
  HostName 10.0.3.99
  ProxyJump ops@1.2.3.4:22
"#;
        let r = parse(text, None);
        assert_eq!(r.hosts.len(), 3);
        let target = r.hosts.iter().find(|h| h.name() == "target").unwrap();
        assert_eq!(target.jump_alias(&r.hosts).map(|h| h.name()), Some("jump"));
        let raw = r.hosts.iter().find(|h| h.name() == "raw").unwrap();
        assert!(raw.jump_alias(&r.hosts).is_none());
    }

    #[test]
    fn missing_hostname_falls_back_to_alias() {
        let r = parse("Host box\n  User root\n", None);
        assert_eq!(r.hosts[0].hostname, "box");
    }

    #[test]
    fn invalid_port_is_reported_not_fatal() {
        let r = parse("Host p\n  Port 99999\n  HostName 1.1.1.1\n", None);
        assert_eq!(r.hosts[0].port, 22);
        assert!(r.notes.iter().any(|n| n.contains("Port")));
    }
}
