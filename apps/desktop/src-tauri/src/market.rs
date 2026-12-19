//! 应用市场：在远端一键装好常用服务，然后从本机直接访问。
//!
//! 它解决的问题很具体：一台新机器上装 Docker / 面板 / AI 工具，通常要
//! 翻文档、复制一长串 curl | sudo sh、等十分钟、再自己开一条 `ssh -L` 才能用。
//! 这里把三件事串起来：
//!
//! 1. **探测**：`market_probe` 跑一段只读脚本，判断装没装、什么版本、监听哪个端口
//! 2. **安装**：`market_install` 用一条独立 channel 流式跑安装脚本，输出实时推给界面；
//!    进程用 `setsid` 起成独立进程组，因此可以真的 `SIGSTOP` 暂停、`SIGCONT` 继续、
//!    `SIGTERM/KILL` 取消——不是"假装暂停"
//! 3. **访问**：`market_launch` 确保服务在跑，再用**当前这条 SSH 连接**开一条
//!    本地端口转发，返回 `http://127.0.0.1:<随机端口>`，前端直接开窗口
//!
//! 为什么脚本写在 Rust 里而不是让前端传命令：应用市场是"产品功能"，
//! 不该变成前端拼 shell 的后门。要加应用就改 [`APPS`]，命令永远是固定的那几条。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use nexere_core::forward::{self, ForwardSpec};
use nexere_core::ChannelMsg;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;

use crate::{ensure_client, to_msg, AppState};

// ---------------------------------------------------------------- 目录

/// 一个可部署的应用。字段全是静态文案 + 三段脚本，前端只负责展示。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketApp {
    pub id: &'static str,
    pub name: &'static str,
    /// 英文显示名（品牌名一般是英文，只有宝塔需要用英文名）
    pub name_en: &'static str,
    /// 一句话说明它是什么
    pub tagline: &'static str,
    /// 英文版一句话（界面切英文时用；应用描述属于产品文案，得跟着语言走）
    pub tagline_en: &'static str,
    /// 分类：runtime / panel / ai / web / monitor
    pub category: &'static str,
    /// 图标代号，前端按它选图形
    pub icon: &'static str,
    /// 品牌色，卡片图标底色
    pub color: &'static str,
    /// 默认端口（探测脚本可以覆盖）
    pub port: Option<u16>,
    /// 安装后打开的路径，比如面板的 `/`
    pub path: &'static str,
    /// 文档/官网
    pub docs: &'static str,
    /// 是否需要 root（界面会提示需要免密 sudo）
    pub needs_root: bool,
    /// 安装体积的粗略提示，纯文案
    pub size_hint: &'static str,
    pub size_hint_en: &'static str,
    /// 只读探测脚本：打印 `__NEXERE_*__` 标记行
    pub probe: &'static str,
    /// 安装脚本（bash）
    pub install: &'static str,
    /// 拉起脚本；空串表示装完即用、没有常驻进程
    pub launch: &'static str,
    /// 停止脚本；空串表示不可停止（纯运行时没有常驻进程，或自定义应用没写 stop）
    pub stop: &'static str,
}

/// 探测脚本的输出约定：一行一个键值，Rust 侧解析后转成结构体。
const PROBE_HEAD: &str = r#"
p() { printf '__NEXERE_%s__=%s\n' "$1" "$2"; }
miss() { p INSTALLED 0; exit 0; }
"#;

pub const APPS: &[MarketApp] = &[
    MarketApp {
        id: "docker",
        name: "Docker Engine",
        name_en: "Docker Engine",
        tagline: "容器运行时；宝塔、Uptime Kuma 等应用依赖其提供运行环境",
        tagline_en: "Container runtime. Panels and tools like Uptime Kuma run on top of it.",
        category: "runtime",
        icon: "docker",
        color: "#2496ed",
        port: None,
        path: "",
        docs: "https://docs.docker.com/engine/install/",
        needs_root: true,
        size_hint: "约 400 MB",
        size_hint_en: "~400 MB",
        probe: r#"
command -v docker >/dev/null 2>&1 || miss
p INSTALLED 1
p VERSION "$(docker --version 2>/dev/null | sed 's/^Docker version //; s/,.*//')"
p RUNNING "$(systemctl is-active docker 2>/dev/null | grep -qx active && echo 1 || echo 0)"
"#,
        install: r#"
set -e
echo "→ 下载 Docker 官方安装脚本"
curl -fsSL https://get.docker.com -o /tmp/nexere-get-docker.sh
echo "→ 开始安装（这一步通常 1~3 分钟，可以随时暂停）"
if [ "$(id -u)" = "0" ]; then
  sh /tmp/nexere-get-docker.sh
else
  sudo -n sh /tmp/nexere-get-docker.sh
fi
# 非 root 用户顺手加进 docker 组，省得每条命令都要 sudo
if [ "$(id -u)" != "0" ] && [ -n "$USER" ]; then
  sudo -n usermod -aG docker "$USER" || true
  echo "→ 已把 $USER 加入 docker 组，重新登录后生效"
fi
docker --version
"#,
        launch: "",
        stop: r#"
(sudo -n systemctl stop docker docker.socket 2>/dev/null || systemctl stop docker docker.socket 2>/dev/null || true)
echo "已停止"
"#,
    },
    MarketApp {
        id: "baota",
        name: "宝塔面板",
        name_en: "BT Panel",
        tagline: "图形化运维面板：站点、数据库、防火墙与计划任务统一在浏览器中管理",
        tagline_en:
            "Graphical server panel: sites, databases, firewall and cron jobs, all in the browser.",
        category: "panel",
        icon: "baota",
        color: "#20a53a",
        port: Some(8888),
        path: "/",
        docs: "https://www.bt.cn/new/download.html",
        needs_root: true,
        size_hint: "约 1.2 GB",
        size_hint_en: "~1.2 GB",
        probe: r#"
test -f /www/server/panel/BT-Panel || miss
p INSTALLED 1
p VERSION "$(cat /www/server/panel/data/version.pl 2>/dev/null || echo unknown)"
P="$(cat /www/server/panel/data/port.pl 2>/dev/null || echo 8888)"
[ -n "$P" ] || P=8888
p PORT "$P"
# 用"端口是否可达"判断运行：按完整命令行匹配进程会命中 bash -c 脚本自身（正文含面板路径），
# 导致永远显示"运行中"；端口检测与脚本正文无关，也不会误伤。
if (exec 3<>"/dev/tcp/127.0.0.1/$P") 2>/dev/null; then
  p RUNNING yes
else
  p RUNNING no
fi
"#,
        install: r#"
set -e
echo "→ 下载宝塔官方安装脚本（LTS 版）"
curl -fsSL https://download.bt.cn/install/install_lts.sh -o /tmp/nexere-bt.sh
echo "→ 开始安装，全程 5~15 分钟，期间可以暂停或取消"
if [ "$(id -u)" = "0" ]; then
  bash /tmp/nexere-bt.sh ed8484bec
else
  sudo -n bash /tmp/nexere-bt.sh ed8484bec
fi
echo "→ 安装结束。面板地址与初始账号见上方日志，也可以用「打开」按钮直接进"
"#,
        launch: r#"
P="$(cat /www/server/panel/data/port.pl 2>/dev/null || echo 8888)"
[ -n "$P" ] || P=8888
# 端口可达说明面板已在监听；不用按命令行匹配进程（会命中 bash -c 脚本自身，误判"已在运行"）
if ! (exec 3<>"/dev/tcp/127.0.0.1/$P") 2>/dev/null; then
  if [ -x /etc/init.d/bt ]; then
    sudo -n /etc/init.d/bt start || /etc/init.d/bt start || true
  elif command -v systemctl >/dev/null 2>&1; then
    sudo -n systemctl start bt || systemctl start bt || true
  fi
fi
sleep 1
echo "$P"
# 宝塔默认开启安全入口（admin_path.pl，内容形如 /vPavEyLF），只访问根路径会被拒绝，
# 在 WebView 里表现为空白页 / ERR_EMPTY_RESPONSE。把完整入口地址打印出来，由
# launch_suffix 解析成实际请求后缀。
ENT="$(cat /www/server/panel/data/admin_path.pl 2>/dev/null || true)"
case "$ENT" in
  /*) ;;
  *) ENT="/" ;;
esac
echo "http://127.0.0.1:$P$ENT"
"#,
        stop: r#"
pkill -f '[B]T-Panel' 2>/dev/null || true
sudo -n /etc/init.d/bt stop 2>/dev/null || /etc/init.d/bt stop 2>/dev/null || true
echo "已停止"
"#,
    },
    MarketApp {
        id: "deepseek-harness",
        name: "DeepSeek Harness",
        name_en: "DeepSeek Harness",
        tagline: "DeepSeek 开源的 Agent 运行框架（dsh），启动后提供本地 Web 界面",
        tagline_en: "DeepSeek's open-source agent harness (dsh). Starts a local web UI.",
        category: "ai",
        icon: "ai",
        color: "#4d6bfe",
        port: Some(3080),
        path: "/",
        docs: "https://www.deepseek.com/harness/",
        needs_root: false,
        size_hint: "约 300 MB（含依赖）",
        size_hint_en: "~300 MB with deps",
        probe: r#"
p INSTALLED 0
p PORT 3080
# 非交互 SSH 的 PATH 常缺 npm 全局前缀、nvm/volta 等目录，先补齐再找 dsh
PATH="$HOME/.npm-global/bin:$HOME/.local/bin:$HOME/.volta/bin:$HOME/.yarn/bin:$HOME/.bun/bin:/usr/local/bin:/opt/homebrew/bin:$PATH"
NPM_G="$(npm prefix -g 2>/dev/null)"
[ -n "$NPM_G" ] && PATH="$NPM_G/bin:$PATH"
for d in "$HOME"/.nvm/versions/node/*/bin; do [ -d "$d" ] && PATH="$d:$PATH"; done
export PATH
DSH_BIN="$(command -v dsh 2>/dev/null)"
if [ -n "$DSH_BIN" ]; then
  p INSTALLED 1
  p VERSION "$("$DSH_BIN" --version 2>/dev/null | head -1)"
elif command -v node >/dev/null 2>&1; then
  p NODE "$(node -v)"
fi
# 端口连得上或已有 dsh 的 Web 进程都算在跑；[d]sh 写法避免 pgrep 命中本脚本自身。
# 进程可执行文件可能是 npm 符号链接（bin/dsh 或 bin/dsh.js）或真实路径 dsh/lib/bin.js，
# 两者都以 web 子命令运行；所以 [d]sh 后允许 .js 或 /... 的路径尾。
# 注意：脚本正文（连注释）里都不要出现 dsh 与 web 相邻的写法，否则会匹配到 bash -c 自身。
if (exec 3<>/dev/tcp/127.0.0.1/3080) 2>/dev/null; then
  p RUNNING yes
elif pgrep -f '[d]sh(\.js|/[^[:space:]]*)?[[:space:]]+web' >/dev/null 2>&1; then
  p RUNNING yes
else
  p RUNNING no
fi
"#,
        install: r#"
set -e
if ! command -v node >/dev/null 2>&1; then
  echo "✗ 需要先装 Node.js 24.9+：回到应用市场装「Node.js 24」，然后重试"
  exit 3
fi
NODE_MAJOR="$(node -p 'process.versions.node.split(".")[0]')"
NODE_MINOR="$(node -p 'process.versions.node.split(".")[1]')"
if [ "$NODE_MAJOR" -lt 24 ] || { [ "$NODE_MAJOR" -eq 24 ] && [ "$NODE_MINOR" -lt 9 ]; }; then
  echo "✗ 当前 Node $(node -v) 太旧，dsh 需要 24.9+，请先升级 Node.js"
  exit 3
fi
echo "→ 通过 npm 全局安装 @deepseek-ai/dsh"
if [ "$(id -u)" = "0" ]; then
  npm install -g @deepseek-ai/dsh
else
  sudo -n npm install -g @deepseek-ai/dsh || npm install -g @deepseek-ai/dsh
fi
echo "→ 安装完成，点「打开」即可启动 Web UI"
"#,
        launch: r#"
# 与 probe 相同地补齐 PATH：dsh 可能装在 npm 全局前缀、nvm 或自定义目录里
PATH="$HOME/.npm-global/bin:$HOME/.local/bin:$HOME/.volta/bin:$HOME/.yarn/bin:$HOME/.bun/bin:/usr/local/bin:/opt/homebrew/bin:$PATH"
NPM_G="$(npm prefix -g 2>/dev/null)"
[ -n "$NPM_G" ] && PATH="$NPM_G/bin:$PATH"
for d in "$HOME"/.nvm/versions/node/*/bin; do [ -d "$d" ] && PATH="$d:$PATH"; done
export PATH
LOG="$HOME/.nexere/dsh.log"
mkdir -p "$HOME/.nexere"
# 从 dsh.log 取最近一次登录地址，并用本地 Node 向正在运行的 dsh 验证：
# 有效 token 返回 303（与浏览器登录流程一致），失效 token / 没有进程则 401 或连接失败。
verify_token() {
  command -v node >/dev/null 2>&1 || return 1
  timeout 2 node -e '
const fs = require("fs");
let text = "";
try { text = fs.readFileSync(process.argv[1], "utf8"); } catch { process.exit(1); }
text = text.replace(/\x1b\[[0-9;]*m/g, "");
const urls = [...text.matchAll(/https?:\/\/[^\s"<>]+/g)].map((m) => m[0]).filter((u) => u.includes("token="));
const url = urls[urls.length - 1];
if (!url) process.exit(1);
const clean = url.replace(/[.,;:)\]}]+$/, "");
(async () => {
  try {
    const res = await fetch(clean, {
      redirect: "manual",
      signal: AbortSignal.timeout(1500),
    });
    if (res.status === 303) {
      process.stdout.write(clean);
      process.exit(0);
    }
  } catch {}
  process.exit(1);
})();
' "$LOG" 2>/dev/null
}
# 校验通过才复用；不能只凭日志里出现 token=，旧进程的 token 早就在内存里变了。
URL="$(verify_token)"
if [ -n "$URL" ]; then
  echo "已在运行"
  echo "$URL"
  exit 0
fi
# 已在监听或已有 dsh 的 Web 进程但拿不到有效 token：重启一次取得新的登录地址。
# [d]sh 写法避免 pgrep 命中本脚本。
if (exec 3<>/dev/tcp/127.0.0.1/3080) 2>/dev/null || pgrep -f '[d]sh(\.js|/[^[:space:]]*)?[[:space:]]+web' >/dev/null 2>&1; then
  echo "→ 检测到正在运行的 dsh 缺少有效登录 token，正在重启以获取新的登录地址…"
  pkill -f '[d]sh(\.js|/[^[:space:]]*)?[[:space:]]+web' 2>/dev/null || true
  i=0
  while [ "$i" -lt 20 ]; do
    (exec 3<>/dev/tcp/127.0.0.1/3080) 2>/dev/null || break
    sleep 0.5
    i=$((i + 1))
  done
  if (exec 3<>/dev/tcp/127.0.0.1/3080) 2>/dev/null; then
    echo "✗ 检测到 dsh 服务仍在监听 3080（可能是 systemd 或手动启动），且当前登录地址已失效；请先停止旧服务，再回到应用市场点「打开」。"
    exit 4
  fi
fi
DSH_BIN="$(command -v dsh 2>/dev/null)"
if [ -z "$DSH_BIN" ]; then
  echo "✗ 没找到 dsh：请先点「安装」，或到应用市场装 Node.js 24 后重试"
  exit 3
fi
# 后台常驻：nohup，断开 SSH 也不会把 UI 带走；--no-open 防止在远端弹浏览器。
# 终端会打印带 token 的访问地址（形如 http://127.0.0.1:3080/?token=...），由 Rust 侧解析。
nohup "$DSH_BIN" web --no-open > "$LOG" 2>&1 &
# 等待新进程打印并验证登录地址（冷启动慢的机器给足 20 秒）
i=0
while [ "$i" -lt 40 ]; do
  URL="$(verify_token)"
  if [ -n "$URL" ]; then
    echo "$URL"
    exit 0
  fi
  sleep 0.5
  i=$((i + 1))
done
echo "✗ dsh 已启动，但 20 秒内没有取得可用的登录地址；请查看 $LOG"
tail -n 20 "$LOG" 2>/dev/null || true
exit 5
"#,
        stop: r#"
pkill -f '[d]sh(\.js|/[^[:space:]]*)?[[:space:]]+web' 2>/dev/null || true
echo "已停止"
"#,
    },
    MarketApp {
        id: "node24",
        name: "Node.js 24",
        name_en: "Node.js 24",
        tagline: "JavaScript 运行时；DeepSeek Harness、code-server 等均依赖",
        tagline_en: "JavaScript runtime — needed by DeepSeek Harness, code-server and friends.",
        category: "runtime",
        icon: "node",
        color: "#5fa04e",
        port: None,
        path: "",
        docs: "https://nodejs.org/",
        needs_root: true,
        size_hint: "约 120 MB",
        size_hint_en: "~120 MB",
        probe: r#"
command -v node >/dev/null 2>&1 || miss
p INSTALLED 1
p VERSION "$(node -v)"
p NPM "$(npm -v 2>/dev/null)"
"#,
        install: r#"
set -e
echo "→ 添加 NodeSource 源（24.x）"
curl -fsSL https://deb.nodesource.com/setup_24.x -o /tmp/nexere-node.sh
if [ "$(id -u)" = "0" ]; then
  bash /tmp/nexere-node.sh
  apt-get install -y nodejs
else
  sudo -n -E bash /tmp/nexere-node.sh
  sudo -n apt-get install -y nodejs
fi
node -v
npm -v
"#,
        launch: "",
        stop: "",
    },
    MarketApp {
        id: "code-server",
        name: "code-server",
        name_en: "code-server",
        tagline: "浏览器端代码编辑器，无需在本地安装开发环境",
        tagline_en: "VS Code in the browser. Edit remote code without a local editor.",
        category: "web",
        icon: "code",
        color: "#3b82f6",
        port: Some(8080),
        path: "/",
        docs: "https://coder.com/docs/code-server",
        needs_root: false,
        size_hint: "约 200 MB",
        size_hint_en: "~200 MB",
        probe: r#"
command -v code-server >/dev/null 2>&1 || miss
p INSTALLED 1
p VERSION "$(code-server --version 2>/dev/null | grep -Eo '[0-9]+\.[0-9]+\.[0-9]+' | head -1)"
p PORT 8080
# 端口 8080 可达即视为在跑。不能用按完整命令行匹配进程：脚本正文本身就含
# code-server 相关字面量，`bash -c <脚本>` 会匹配到自己，永远"运行中"。
if (exec 3<>/dev/tcp/127.0.0.1/8080) 2>/dev/null; then
  p RUNNING yes
else
  p RUNNING no
fi
"#,
        install: r#"
set -e
echo "→ 下载 code-server 官方安装脚本"
curl -fsSL https://code-server.dev/install.sh -o /tmp/nexere-cs.sh
bash /tmp/nexere-cs.sh
echo "→ 完成"
"#,
        launch: r#"
# 端口 8080 已被占用就说明在跑；不用按命令行匹配进程（脚本正文含 code-server 字面量会自匹配）
if (exec 3<>/dev/tcp/127.0.0.1/8080) 2>/dev/null; then
  echo "已在运行"
  exit 0
fi
mkdir -p "$HOME/.nexere" "$HOME/.config/code-server"
# 只监听 127.0.0.1：外部扫不到，必须经过 SSH 隧道才能访问，
# 所以这里关掉密码不会把编辑器暴露给公网
cat > "$HOME/.config/code-server/config.yaml" <<'YAML'
bind-addr: 127.0.0.1:8080
auth: none
cert: false
YAML
nohup code-server > "$HOME/.nexere/code-server.log" 2>&1 &
sleep 4
tail -n 10 "$HOME/.nexere/code-server.log" 2>/dev/null || true
"#,
        stop: r#"
pkill -f '[c]ode-server' 2>/dev/null || true
echo "已停止"
"#,
    },
    MarketApp {
        id: "uptime-kuma",
        name: "Uptime Kuma",
        name_en: "Uptime Kuma",
        tagline: "自托管监控面板：可用性探测、证书到期提醒与告警推送，单条容器命令部署",
        tagline_en:
            "Self-hosted monitoring: uptime checks, certificate expiry, alerts — one docker run.",
        category: "monitor",
        icon: "monitor",
        color: "#5cdd8b",
        port: Some(3001),
        path: "/",
        docs: "https://github.com/louislam/uptime-kuma",
        needs_root: false,
        size_hint: "约 500 MB 镜像",
        size_hint_en: "~500 MB image",
        probe: r#"
command -v docker >/dev/null 2>&1 || miss
if docker ps -a --format '{{.Names}}' 2>/dev/null | grep -qx uptime-kuma; then
  p INSTALLED 1
  p PORT 3001
  p RUNNING "$(docker inspect -f '{{.State.Running}}' uptime-kuma 2>/dev/null)"
  p VERSION "$(docker inspect -f '{{.Config.Image}}' uptime-kuma 2>/dev/null)"
else
  miss
fi
"#,
        install: r#"
set -e
command -v docker >/dev/null 2>&1 || { echo "✗ 需要先装 Docker Engine"; exit 3; }
DOCKER="docker"
docker ps >/dev/null 2>&1 || DOCKER="sudo -n docker"
echo "→ 拉取并启动 uptime-kuma（数据放在具名卷里，容器删了也不丢）"
$DOCKER run -d --restart=always \
  -p 127.0.0.1:3001:3001 \
  -v uptime-kuma:/app/data \
  --name uptime-kuma \
  louislam/uptime-kuma:1
echo "→ 完成，首次打开会让你设置管理员账号"
"#,
        launch: r#"
DOCKER="docker"
docker ps >/dev/null 2>&1 || DOCKER="sudo -n docker"
$DOCKER start uptime-kuma >/dev/null 2>&1 || true
sleep 1
echo 3001
"#,
        stop: r#"
DOCKER="docker"
docker ps >/dev/null 2>&1 || DOCKER="sudo -n docker"
$DOCKER stop uptime-kuma >/dev/null 2>&1 || true
echo "已停止"
"#,
    },
    MarketApp {
        id: "nginx",
        name: "Nginx",
        name_en: "Nginx",
        tagline: "常用反向代理与静态站点服务器，安装后接管 80 端口",
        tagline_en: "The go-to reverse proxy and static site server. Takes over port 80.",
        category: "web",
        icon: "nginx",
        color: "#009639",
        port: Some(80),
        path: "/",
        docs: "https://nginx.org/en/docs/",
        needs_root: true,
        size_hint: "约 20 MB",
        size_hint_en: "~20 MB",
        probe: r#"
command -v nginx >/dev/null 2>&1 || miss
p INSTALLED 1
p VERSION "$(nginx -v 2>&1 | sed 's#.*/##')"
p PORT 80
p RUNNING "$(pgrep -x nginx >/dev/null 2>&1 && echo yes || echo no)"
"#,
        install: r#"
set -e
echo "→ apt 安装 nginx"
if [ "$(id -u)" = "0" ]; then
  apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y nginx
else
  sudo -n apt-get update -qq && sudo -n DEBIAN_FRONTEND=noninteractive apt-get install -y nginx
fi
nginx -v
"#,
        launch: r#"
if ! pgrep -x nginx >/dev/null 2>&1; then
  sudo -n systemctl start nginx 2>/dev/null || sudo -n nginx 2>/dev/null || nginx 2>/dev/null || true
fi
sleep 1
echo 80
"#,
        stop: r#"
(sudo -n systemctl stop nginx 2>/dev/null || systemctl stop nginx 2>/dev/null || sudo -n nginx -s quit 2>/dev/null || nginx -s quit 2>/dev/null || true)
echo "已停止"
"#,
    },
];

/// 按 id 找应用。返回 owned 值：内置应用是 clone，自定义应用本来就现造，
/// 这样两边走同一条后续流程，不用为"引用还是所有权"分叉。
fn find_app(id: &str) -> Result<MarketApp, String> {
    if let Some(a) = APPS.iter().find(|a| a.id == id) {
        return Ok(a.clone());
    }
    crate::ext::custom_apps()
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| format!("未知应用：{id}"))
}

// ---------------------------------------------------------------- 状态

/// 一次安装任务的句柄。存 pgid 才能精确地对整个进程组发信号。
struct Job {
    host_id: String,
    pgid: Option<u32>,
    cancelled: bool,
}

/// 一条已打开的本地转发。记住它属于哪台主机、哪个应用：`market_stop`
/// 停掉服务时，要把同一服务开过的窗口/隧道一并回收。
pub(crate) struct ForwardEntry {
    pub(crate) handle: forward::ForwardHandle,
    pub(crate) host_id: String,
    pub(crate) app_id: String,
}

#[derive(Default)]
pub struct MarketState {
    jobs: Arc<Mutex<HashMap<String, Job>>>,
    forwards: Arc<Mutex<HashMap<String, ForwardEntry>>>,
}

impl MarketState {
    /// 关闭本地转发；`host_id` 为 `None` 时关闭全部（锁库/导入凭据库用），
    /// 指定主机时只关闭该主机的转发（修改/删除主机用）。
    pub(crate) async fn stop_forwards(&self, host_id: Option<&str>) {
        let handles: Vec<forward::ForwardHandle> = {
            let mut map = self.forwards.lock().await;
            match host_id {
                Some(hid) => {
                    let ids: Vec<String> = map
                        .iter()
                        .filter(|(_, f)| f.host_id == hid)
                        .map(|(id, _)| id.clone())
                        .collect();
                    ids.into_iter()
                        .filter_map(|id| map.remove(&id).map(|f| f.handle))
                        .collect()
                }
                None => map.drain().map(|(_, f)| f.handle).collect(),
            }
        };
        for h in handles {
            h.stop().await;
        }
    }
}

fn next_job_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    format!(
        "job{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

// ---------------------------------------------------------------- DTO

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub installed: bool,
    pub version: Option<String>,
    /// 实际监听的端口（探测脚本给的，优先于目录里的默认值）
    pub port: Option<u16>,
    pub running: bool,
    /// 原始输出，界面折叠显示，排查用
    pub raw: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LaunchResult {
    pub url: String,
    pub forward_id: String,
    pub port: u16,
    /// 启动脚本的输出，出问题时给用户看
    pub log: String,
}

/// 应用目录 = 内置 7 个 + 用户自己放进 `~/.nexere/market/*.json` 的。
///
/// 自定义应用与内置的完全同构：同样能探测、安装、拉起，
/// 因为脚本本来就是"你自己会 SSH 上去敲的那几条命令"。
#[tauri::command]
pub fn market_apps() -> Vec<MarketApp> {
    let mut list = APPS.to_vec();
    list.extend(crate::ext::custom_apps());
    list
}

// ---------------------------------------------------------------- 探测

/// 探测某个应用在远端的状态。只跑只读命令，随时可以点，不影响服务。
#[tauri::command]
pub async fn market_probe(
    state: State<'_, AppState>,
    host_id: String,
    app_id: String,
) -> Result<ProbeResult, String> {
    let app = find_app(&app_id)?;
    let client = ensure_client(&state, &host_id).await?;
    let script = format!("{PROBE_HEAD}\nset +e\n{}\n", app.probe);
    let out = client
        .exec_timeout(
            &format!("bash -c {}", shell_quote(&script)),
            std::time::Duration::from_secs(20),
        )
        .await
        .map_err(to_msg)?;
    let raw = format!("{}{}", out.stdout_lossy(), out.stderr_lossy());
    Ok(parse_probe(&raw, app.port))
}

/// 解析 `__NEXERE_X__=y` 标记行。解析不出来就当没装，不抛错——
/// 探测失败最常见的原因就是命令不存在，那本来就该显示"未安装"。
fn parse_probe(raw: &str, default_port: Option<u16>) -> ProbeResult {
    let mut installed = false;
    let mut version = None;
    let mut port = default_port;
    let mut running = false;

    for line in raw.lines() {
        let Some(rest) = line.trim().strip_prefix("__NEXERE_") else {
            continue;
        };
        let Some((k, v)) = rest.split_once("__=") else {
            continue;
        };
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        match k {
            "INSTALLED" => installed = v == "1" || v.eq_ignore_ascii_case("true"),
            "VERSION" => version = Some(v.to_string()),
            "PORT" => {
                if let Ok(p) = v.parse::<u16>() {
                    port = Some(p);
                }
            }
            "RUNNING" => {
                running = v == "1"
                    || v.eq_ignore_ascii_case("true")
                    || v.eq_ignore_ascii_case("yes")
                    || v.eq_ignore_ascii_case("active")
                    || v.eq_ignore_ascii_case("running")
            }
            _ => {}
        }
    }

    ProbeResult {
        // 服务已经在跑（端口可达 / 进程在）就说明它其实装上了：可能只是 dsh 可执行
        // 文件不在非交互 SSH 的 PATH 里，或者装在了自定义前缀；不能显示成"未安装"。
        installed: installed || running,
        version,
        port,
        running,
        raw: raw.to_string(),
    }
}

// ---------------------------------------------------------------- 安装

/// 把脚本塞进单引号里传给 bash。脚本内部含单引号时转成 `'\''`，
/// 比"外层双引号 + 转义 $ 和 `"稳得多。
fn shell_quote(script: &str) -> String {
    format!("'{}'", script.replace('\'', r"'\''"))
}

/// 从 launch 脚本的 stdout 里取"独占一行的端口号"；没有就看日志里的 URL；再没有回落默认端口。
///
/// 宝塔面板的启动脚本最后一行 `echo "$P"` 只输出端口本身；dsh / code-server 的日志里
/// 是 `http://127.0.0.1:<port>/...`，所以 URL 里的端口是第二优先级；日期时间等其它数字
/// 既不是独占行也不在 http(s) URL 里，不会误覆盖默认端口。只看 stdout，避免 stderr 干扰。
fn port_from_log(stdout: &str, default_port: u16) -> u16 {
    if let Some(p) = stdout
        .lines()
        .rev()
        .filter_map(|l| l.trim().parse::<u16>().ok())
        .find(|p| *p >= 1)
    {
        return p;
    }
    extract_launch_url(stdout)
        .map(|(p, _)| p)
        .unwrap_or(default_port)
}

/// 从启动日志里找一个可用的 http(s) 地址，返回 `(端口, 请求后缀)`。
///
/// 只接受显式带端口的地址（本地转发要连 `127.0.0.1:<port>`）；后缀是 path+query，
/// 例如 `/?token=abc`。日志里可能出现多个地址（帮助链接、实际监听地址），
/// 优先取**最后一个带 `token=` 查询参数**的，没有就取最后一个合法地址。
/// 这样 dsh 的 `dsh web: http://127.0.0.1:3080/?token=<launchToken>` 能直接变成
/// 浏览器可用的本地地址。
fn extract_launch_url(log: &str) -> Option<(u16, String)> {
    let mut found: Vec<(u16, String)> = Vec::new();
    for (i, _) in log.char_indices() {
        let rest = &log[i..];
        let scheme = if rest.starts_with("http://") {
            7
        } else if rest.starts_with("https://") {
            8
        } else {
            continue;
        };
        let after = &rest[scheme..];
        // authority（host:port）：普通主机到 `/`、`?`、`#` 或分隔符为止；
        // IPv6 写成 `[::1]:4312`，`]` 是 host 的一部分而不是结束符（之前按通用分隔符
        // 截断会把 `[::1` 当成 authority，再按最后一个 `:` 切出端口 1）。
        let (auth_end, port) = if after.starts_with('[') {
            let Some(close) = after.find(']') else {
                continue;
            };
            let Some(rest_port) = after[close + 1..].strip_prefix(':') else {
                continue;
            };
            let digits = rest_port.bytes().take_while(|b| b.is_ascii_digit()).count();
            if digits == 0 {
                continue;
            }
            let Ok(port) = rest_port[..digits].parse::<u16>() else {
                continue;
            };
            (close + 1 + 1 + digits, port)
        } else {
            let end = after
                .find(|c: char| {
                    c == '/'
                        || c == '?'
                        || c == '#'
                        || c.is_whitespace()
                        || matches!(
                            c,
                            '"' | '\'' | '<' | '>' | '`' | ']' | '}' | ',' | ')' | '('
                        )
                })
                .unwrap_or(after.len());
            let authority = &after[..end];
            let Some((host, port_str)) = authority.rsplit_once(':') else {
                continue;
            };
            if host.is_empty()
                || port_str.is_empty()
                || !port_str.bytes().all(|b| b.is_ascii_digit())
            {
                continue;
            }
            let Ok(port) = port_str.parse::<u16>() else {
                continue;
            };
            (end, port)
        };
        if port == 0 {
            continue;
        }
        // 后缀：到空白/引号/尖括号/反引号/括号等为止，再去掉句末标点
        let tail = &after[auth_end..];
        let url_end = tail
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(c, '"' | '\'' | '<' | '>' | '`' | ']' | '}' | ')' | '(')
            })
            .unwrap_or(tail.len());
        let mut suffix = tail[..url_end]
            .trim_end_matches([',', ';', ':', '.'])
            .to_string();
        if suffix.is_empty() || suffix.starts_with('#') {
            suffix = "/".to_string();
        } else if !suffix.starts_with('/') {
            // `?token=...` 或裸 path 都补一个 `/`
            suffix = format!("/{suffix}");
        }
        found.push((port, suffix));
    }
    found
        .iter()
        .rev()
        .find(|(_, s)| s.contains("token="))
        .cloned()
        .or_else(|| found.last().cloned())
}

/// 打开应用时拼在本地端口后面的请求后缀：日志里解析到地址就用它（带 token），
/// 否则回退目录里配置的 `path`。
fn launch_suffix(log: &str, app_path: &str) -> String {
    if let Some((_, suffix)) = extract_launch_url(log) {
        return suffix;
    }
    let p = app_path.trim();
    if p.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", p.trim_start_matches('/'))
    }
}

/// DSH 的 Web UI 需要启动日志里的 `?token=` 才能进入；拿不到 token 时宁可报错，
/// 也不要把不带 token 的地址交给窗口，否则用户只能看到一段 “authentication required”。
fn launch_has_login_token(app: &MarketApp, suffix: &str) -> bool {
    app.id != "deepseek-harness" || suffix.contains("token=")
}

/// 启动一次安装。立刻返回 jobId，输出通过 `market:output` 事件流式推送。
///
/// 命令结构：外层 `setsid -w bash -c` 建一个独立进程组，脚本第一行打印自己的
/// `$$`（此时它就是组长，pid == pgid），Rust 解析出来存进 Job，
/// 之后暂停/取消就是对整个进程组发信号。
#[tauri::command]
pub async fn market_install(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    market: State<'_, MarketState>,
    host_id: String,
    app_id: String,
) -> Result<String, String> {
    let app = find_app(&app_id)?;
    let client = ensure_client(&state, &host_id).await?;

    let job_id = next_job_id();
    market.jobs.lock().await.insert(
        job_id.clone(),
        Job {
            host_id: host_id.clone(),
            pgid: None,
            cancelled: false,
        },
    );

    // 脚本落到远端临时文件再执行：避免多层引号，也方便用户在服务器上
    // 事后翻 `/tmp/.nexere-<job>.sh` 看我们到底跑了什么。
    let script = format!(
        "set -o pipefail\ncd \"$HOME\" 2>/dev/null || true\n{}\n",
        app.install
    );
    let encoded = base64_encode(script.as_bytes());
    let path = format!("/tmp/.nexere-{job_id}.sh");
    let cmd = format!(
        "printf '%s' '{encoded}' | base64 -d > {path} && \
         setsid -w bash -c 'echo \"__NEXERE_PID__=$$\"; bash {path}'"
    );

    let jid = job_id.clone();
    let market_handle = app_handle.clone();
    let jobs = Arc::clone(&market.jobs);

    // 后台跑，不阻塞命令返回
    tauri::async_runtime::spawn(async move {
        let mut channel = match client.channel_open_session().await {
            Ok(c) => c,
            Err(e) => {
                let _ = market_handle.emit(
                    "market:done",
                    serde_json::json!({ "jobId": jid.clone(), "code": -1, "error": to_msg(e) }),
                );
                jobs.lock().await.remove(&jid);
                return;
            }
        };
        if let Err(e) = channel.exec(true, cmd.as_bytes().to_vec()).await {
            let _ = market_handle.emit(
                "market:done",
                serde_json::json!({ "jobId": jid.clone(), "code": -1, "error": to_msg(e) }),
            );
            jobs.lock().await.remove(&jid);
            return;
        }

        let mut code: Option<i32> = None;
        let mut head = String::new();
        let mut head_done = false;

        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    let text = String::from_utf8_lossy(&data).to_string();
                    if !head_done {
                        // 首行约定是 pid 标记，可能被拆成多个 chunk，先攒着
                        head.push_str(&text);
                        if let Some(nl) = head.find('\n') {
                            let first = head[..nl].to_string();
                            if let Some(pid) = first
                                .trim()
                                .strip_prefix("__NEXERE_PID__=")
                                .and_then(|v| v.trim().parse::<u32>().ok())
                            {
                                // 这里没法再拿 market state（已被 move），
                                // 交给下面的 pgid 回传通道
                                let _ = market_handle.emit(
                                    "market:pid",
                                    serde_json::json!({ "jobId": jid, "pgid": pid }),
                                );
                            }
                            let rest = head[nl + 1..].to_string();
                            head_done = true;
                            if !rest.is_empty() {
                                let _ = market_handle.emit(
                                    "market:output",
                                    serde_json::json!({ "jobId": jid, "chunk": rest }),
                                );
                            }
                        }
                        continue;
                    }
                    let _ = market_handle.emit(
                        "market:output",
                        serde_json::json!({ "jobId": jid, "chunk": text }),
                    );
                }
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status as i32),
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        let _ = channel.close().await;
        // 没有收到 ExitStatus（SSH 断开/通道异常关闭）不能当成成功，更不能报“安装完成”
        let (code, error) = match code {
            Some(c) => (c, None),
            None => (
                -1,
                Some("安装通道意外关闭，未收到退出码，安装可能未完成；请重新检测状态".to_string()),
            ),
        };
        let payload = match &error {
            Some(err) => serde_json::json!({ "jobId": jid.clone(), "code": code, "error": err }),
            None => serde_json::json!({ "jobId": jid.clone(), "code": code }),
        };
        let _ = market_handle.emit("market:done", payload);
        jobs.lock().await.remove(&jid);
    });

    Ok(job_id)
}

/// 暂停 / 继续 / 取消。`action` = `pause` | `resume` | `cancel`。
///
/// 对**整个进程组**发信号：安装脚本里常带 sudo、apt、curl 子进程，
/// 只停父进程的话子进程还在下载，看起来像没停住。
#[tauri::command]
pub async fn market_job_ctl(
    state: State<'_, AppState>,
    market: State<'_, MarketState>,
    host_id: String,
    job_id: String,
    action: String,
) -> Result<(), String> {
    let pgid = {
        let jobs = market.jobs.lock().await;
        let job = jobs.get(&job_id).ok_or("任务不存在或已结束")?;
        // 主机对不上说明前端传错了 id，宁可报错也别去 kill 别的机器
        if job.host_id != host_id {
            return Err("任务与主机会话不匹配".into());
        }
        job.pgid.ok_or("还没拿到进程号，稍等一下再试")?
    };
    let client = ensure_client(&state, &host_id).await?;

    let is_cancel = action == "cancel";
    let cmd = match action.as_str() {
        "pause" => format!("kill -STOP -- -{pgid}"),
        "resume" => format!("kill -CONT -- -{pgid}"),
        "cancel" => {
            if let Some(job) = market.jobs.lock().await.get_mut(&job_id) {
                job.cancelled = true;
            }
            // 先礼后兵：TERM 让脚本有机会清理，1.5 秒后 KILL 兜底
            format!("kill -TERM -- -{pgid} 2>/dev/null; sleep 1.5; kill -KILL -- -{pgid} 2>/dev/null; true")
        }
        other => return Err(format!("未知操作：{other}")),
    };
    client
        .exec_timeout(&cmd, std::time::Duration::from_secs(15))
        .await
        .map_err(to_msg)?;
    // 取消后立即清理任务句柄，避免结束后的旧 jobId 再对复用中的 pgid 发信号
    if is_cancel {
        market.jobs.lock().await.remove(&job_id);
    }
    Ok(())
}

// ---------------------------------------------------------------- 打开 / 关闭

/// 确保服务在跑，然后用当前 SSH 连接开一条本地转发，返回可直接访问的 URL。
///
/// 端口是本地随机端口：不占固定端口，也不会和本机已有服务撞车。
/// 转发句柄存在 MarketState 里，关掉窗口时由 `market_close` 回收。
#[tauri::command]
pub async fn market_launch(
    state: State<'_, AppState>,
    market: State<'_, MarketState>,
    host_id: String,
    app_id: String,
) -> Result<LaunchResult, String> {
    let app = find_app(&app_id)?;
    if app.port.is_none() {
        return Err("这个应用没有常驻的服务端口，装好就能用".into());
    }
    let client = ensure_client(&state, &host_id).await?;

    // 1) 需要常驻进程的先拉起来
    let mut log = String::new();
    let mut stdout_for_port = String::new();
    if !app.launch.trim().is_empty() {
        let out = client
            .exec_timeout(
                &format!("bash -c {}", shell_quote(app.launch)),
                std::time::Duration::from_secs(45),
            )
            .await
            .map_err(to_msg)?;
        stdout_for_port = out.stdout_lossy();
        log = format!("{}{}", stdout_for_port, out.stderr_lossy());
        // 启动脚本用非 0 退出码报告“旧服务停不掉 / 没装 Node / 找不到 dsh”等错误；
        // 必须原样把日志交回前端，不能继续按默认端口打开一个注定鉴权失败的页面。
        if let Some(code) = out.exit_code {
            if code != 0 {
                let text = log.trim();
                return Err(if text.is_empty() {
                    format!("启动脚本失败（退出码 {code}）")
                } else {
                    format!("启动失败：\n{text}")
                });
            }
        }
    }

    // 2) 端口与请求后缀：launch 脚本可能把真实端口单独打印成一行（宝塔面板改过端口），
    //    也可能在日志里打印带端口的 URL（dsh 的 `http://127.0.0.1:3080/?token=...`）。
    //    端口优先级：独占纯数字行 > 日志 URL 的端口 > 目录默认端口；后缀（path+query）
    //    优先取日志里的 URL，拿不到才回退 app.path。
    let port = port_from_log(&stdout_for_port, app.port.unwrap_or(0));
    if port == 0 {
        return Err("没能确定服务端口".into());
    }
    let suffix = launch_suffix(&stdout_for_port, app.path);
    if !launch_has_login_token(&app, &suffix) {
        return Err(format!(
            "未能从 DSH 启动日志取得带 token 的登录地址，已取消打开。\n请查看远端 ~/.nexere/dsh.log，或先停止旧的 dsh 进程后重试。\n{}",
            log.trim()
        ));
    }

    // 3) 等端口起来（最多 20 秒），顺便验证隧道真的通。
    //    探测用的 channel 用完即关；端口确认前不创建转发，失败不会留下本地端口。
    let mut ok = false;
    for _ in 0..20 {
        if let Ok(ch) = client.handle_direct_tcpip("127.0.0.1", port).await {
            let _ = ch.close().await;
            ok = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
    }
    if !ok {
        return Err(format!(
            "服务没有在 127.0.0.1:{port} 上监听。启动日志：\n{}",
            log.trim()
        ));
    }

    // 4) 本地随机端口 -> 远端 127.0.0.1:port
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0u16))
        .await
        .map_err(|e| format!("本机端口绑定失败：{e}"))?;
    let local_port = listener.local_addr().map_err(to_msg)?.port();
    drop(listener);

    let spec = ForwardSpec {
        bind: format!("127.0.0.1:{local_port}")
            .parse()
            .map_err(|e: std::net::AddrParseError| e.to_string())?,
        target_host: "127.0.0.1".into(),
        target_port: port,
    };
    let handle = forward::start_on(Arc::clone(&client), spec)
        .await
        .map_err(to_msg)?;

    let forward_id = next_job_id();
    market.forwards.lock().await.insert(
        forward_id.clone(),
        ForwardEntry {
            handle,
            host_id: host_id.clone(),
            app_id: app_id.clone(),
        },
    );

    Ok(LaunchResult {
        url: format!("http://127.0.0.1:{local_port}{suffix}"),
        forward_id,
        port,
        log,
    })
}

/// 停止一个远端服务，并回收它对应的本地转发。
///
/// 停服务后，之前 `market_launch` 开的窗口/隧道已经没有意义（页面会连不上），
/// 所以这里一并关掉该 host + app 名下的转发；前端窗口状态由调用方复位。
/// 返回停止脚本的输出（trim 后）；脚本没有输出时返回「已停止」。
#[tauri::command]
pub async fn market_stop(
    state: State<'_, AppState>,
    market: State<'_, MarketState>,
    host_id: String,
    app_id: String,
) -> Result<String, String> {
    let app = find_app(&app_id)?;
    if app.stop.trim().is_empty() {
        return Err("这个应用没有配置停止脚本，无法停止".into());
    }
    let client = ensure_client(&state, &host_id).await?;
    let out = client
        .exec_timeout(
            &format!("bash -c {}", shell_quote(app.stop)),
            std::time::Duration::from_secs(15),
        )
        .await
        .map_err(to_msg)?;

    // 停止脚本失败时不要先拆本地隧道、也不要谎报成功：
    // 把脚本输出带回去给用户排查（前端仍会用 probe 复核实际运行状态）。
    if !out.success() {
        let detail = format!("{}{}", out.stdout_lossy(), out.stderr_lossy());
        let code = out
            .exit_code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "未知".into());
        return Err(format!(
            "停止脚本执行失败（退出码 {code}）：{}",
            detail.trim()
        ));
    }

    // 回收该服务名下的转发：先收集 id，再逐个摘除/停止，锁不跨 await 持有
    let ids: Vec<String> = {
        let forwards = market.forwards.lock().await;
        forwards
            .iter()
            .filter(|(_, f)| f.host_id == host_id && f.app_id == app_id)
            .map(|(id, _)| id.clone())
            .collect()
    };
    for id in ids {
        let entry = market.forwards.lock().await.remove(&id);
        if let Some(e) = entry {
            e.handle.stop().await;
        }
    }

    let text = format!("{}{}", out.stdout_lossy(), out.stderr_lossy());
    let text = text.trim();
    Ok(if text.is_empty() {
        "已停止".to_string()
    } else {
        text.to_string()
    })
}

/// 关掉一条转发（关窗口时前端调用，避免本地端口一直挂着）
#[tauri::command]
pub async fn market_close(
    market: State<'_, MarketState>,
    forward_id: String,
) -> Result<(), String> {
    let entry = market.forwards.lock().await.remove(&forward_id);
    if let Some(e) = entry {
        e.handle.stop().await;
    }
    Ok(())
}

/// 记录下来自前端的 pgid 回传（前端收到 `market:pid` 后再调这个存进来）。
///
/// 之所以绕一圈：安装任务是 spawn 出去的，闭包里拿不到 `State`，
/// 只能把 pid 通过事件发给前端、由前端回调写入。多一次 IPC，但换来
/// 一个真正可暂停的安装过程，值得。
#[tauri::command]
pub async fn market_bind_pid(
    market: State<'_, MarketState>,
    job_id: String,
    pgid: u32,
) -> Result<(), String> {
    if let Some(job) = market.jobs.lock().await.get_mut(&job_id) {
        job.pgid = Some(pgid);
    }
    Ok(())
}

// ---------------------------------------------------------------- 小工具

fn base64_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_parses_marks() {
        let raw = "__NEXERE_INSTALLED__=1\n__NEXERE_VERSION__=24.0.5\n__NEXERE_PORT__=8888\n__NEXERE_RUNNING__=yes\n";
        let r = parse_probe(raw, Some(80));
        assert!(r.installed);
        assert_eq!(r.version.as_deref(), Some("24.0.5"));
        assert_eq!(r.port, Some(8888));
        assert!(r.running);
    }

    #[test]
    fn probe_accepts_systemd_active_as_running() {
        // systemctl is-active 的原始输出是 active，不能因此把运行中的 Docker 判成未运行。
        let r = parse_probe("__NEXERE_INSTALLED__=1\n__NEXERE_RUNNING__=active\n", None);
        assert!(r.installed);
        assert!(r.running);
    }

    #[test]
    fn probe_missing_commands_is_not_installed() {
        let r = parse_probe("bash: nginx: command not found\n", Some(80));
        assert!(!r.installed);
        assert_eq!(r.port, Some(80));
    }

    #[test]
    fn quote_handles_single_quotes() {
        assert_eq!(shell_quote("echo 'hi'"), r#"'echo '\''hi'\'''"#);
    }

    #[test]
    fn catalog_ids_are_unique() {
        let mut ids: Vec<_> = APPS.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "应用 id 有重复");
    }

    #[test]
    fn running_without_dsh_on_path_counts_as_installed() {
        // 非交互 SSH 的 PATH 可能找不到 dsh 可执行文件；但 3080 已在监听 / dsh web
        // 进程还在时，界面不能显示成"未安装、未运行"。
        let r = parse_probe("__NEXERE_PORT__=3080\n__NEXERE_RUNNING__=yes\n", Some(3080));
        assert!(r.running);
        assert!(r.installed, "运行中必须同时视为已安装");
        assert_eq!(r.version, None, "没找到 dsh 可执行文件时版本可以为空");
        assert_eq!(r.port, Some(3080));
    }

    #[test]
    fn dsh_scripts_do_not_self_match_pgrep() {
        let app = APPS
            .iter()
            .find(|a| a.id == "deepseek-harness")
            .expect("dsh 应存在");
        // pgrep -f 会看进程完整命令行：脚本里若出现字面量 "dsh web"，`bash -c <script>`
        // 自身就会被匹配到，导致永远"已在运行"、launch 直接退出不起服务。
        // 必须用 [d]sh 写法规避自匹配。
        assert!(
            !app.probe.contains("dsh web"),
            "probe 脚本不能含字面量 dsh web"
        );
        assert!(
            !app.launch.contains("dsh web"),
            "launch 脚本不能含字面量 dsh web"
        );
        assert!(
            !app.stop.contains("dsh web"),
            "stop 脚本不能含字面量 dsh web"
        );
        assert!(
            app.probe.contains("[d]sh"),
            "probe 应用 [d]sh 写法规避自匹配"
        );
        assert!(
            app.launch.contains("[d]sh"),
            "launch 应用 [d]sh 写法规避自匹配"
        );
        assert!(app.stop.contains("[d]sh"), "stop 应用 [d]sh 写法规避自匹配");
        assert!(
            app.stop.contains("pkill -f"),
            "stop 要真正杀掉 dsh 的 Web 进程"
        );
        // 首次启动用 --no-open，避免在远端（无桌面环境）弹浏览器；URL 仍会打印到日志
        assert!(app.launch.contains("--no-open"), "launch 要带 --no-open");
        // 旧进程/手动启动的 dsh 日志里可能没有 token，或 token 已随进程重启失效：
        // 不能只 grep token=，要用当前运行的服务实际验证（303 = 有效，401 = 失效）。
        assert!(
            app.launch.contains("verify_token"),
            "launch 应通过 verify_token 校验登录地址"
        );
        assert!(
            app.launch.contains("redirect: \"manual\""),
            "校验 token 时不要跟随重定向，直接判断 303"
        );
        assert!(
            app.launch.contains("res.status === 303"),
            "有效 token 必须由服务返回 303 才能复用"
        );
        assert!(
            app.launch.contains("正在重启以获取新的登录地址"),
            "没有可用 token 时应重启 dsh 获取新登录地址"
        );
        assert!(
            app.launch.contains("exit 4"),
            "旧服务无法停止时应明确报错，不能打开无 token 的页面"
        );
        // 启动后要轮询等待新的登录地址，而不是固定 sleep 后只 tail 日志
        assert!(
            app.launch.contains("while [ \"$i\" -lt 40 ]"),
            "新进程启动后应轮询等待可用的登录地址"
        );
        assert!(
            !app.launch.contains("sleep 4"),
            "不应再用固定 sleep 4 赌冷启动速度"
        );
        assert!(
            app.launch.contains("web --no-open >"),
            "首次启动仍在后台常驻"
        );
        // 端口检测 + 常见安装前缀 PATH 补齐都要在
        assert!(app.probe.contains("/dev/tcp/127.0.0.1/3080"));
        assert!(app.launch.contains("/dev/tcp/127.0.0.1/3080"));
        assert!(app.probe.contains("npm prefix -g") && app.probe.contains(".nvm/versions/node"));
        assert!(app.launch.contains("npm prefix -g") && app.launch.contains(".nvm/versions/node"));
        // 安装脚本的 Node 门槛必须是 24.9+，而不是只挡 <22
        assert!(app.install.contains("NODE_MINOR"), "应检查 minor 版本");
        assert!(app.install.contains("24.9+"));
    }

    #[test]
    fn dsh_launch_requires_login_token() {
        let dsh = APPS
            .iter()
            .find(|a| a.id == "deepseek-harness")
            .expect("dsh 应存在");
        assert!(!launch_has_login_token(dsh, "/"));
        assert!(launch_has_login_token(dsh, "/?token=abc123"));
        // 其他应用不要求 token，保持原行为
        let code = APPS
            .iter()
            .find(|a| a.id == "code-server")
            .expect("code-server 应存在");
        assert!(launch_has_login_token(code, "/"));
    }

    #[test]
    fn port_from_log_only_takes_standalone_port_line() {
        // 宝塔：stdout 最后一行就是端口
        assert_eq!(port_from_log("→ 启动宝塔面板…\n8888\n", 80), 8888);
        // dsh：日志里出现 URL 和数字，但都不是独占一行的纯端口，不能覆盖默认值
        let dsh_log =
            "→ 启动 dsh…\n2026-12-15 10:00:00 info listening on http://127.0.0.1:3080\n退出码 0\n";
        assert_eq!(port_from_log(dsh_log, 3080), 3080);
        // 普通应用：脚本 echo 的端口
        assert_eq!(port_from_log("3001\n", 80), 3001);
        // 没有任何数字：回落默认
        assert_eq!(port_from_log("已在运行\n", 80), 80);
        assert_eq!(port_from_log("", 80), 80);
    }

    #[test]
    fn extract_launch_url_reads_dsh_token_url() {
        // 本机 dsh 0.2.2-rc.5 的 dsh-web-app/lib/index.js:162 原样输出：
        //   `dsh web: http://127.0.0.1:<port>/?token=<launchToken>`
        let log = "→ 启动 dsh…\ndsh web: http://127.0.0.1:3080/?token=abc123\n";
        assert_eq!(
            extract_launch_url(log),
            Some((3080, "/?token=abc123".to_string()))
        );
    }

    #[test]
    fn extract_launch_url_prefers_token_url_and_ignores_punctuation() {
        // 多个地址时优先带 token 的；括号/句末标点要剥掉
        let log = "docs: http://127.0.0.1:3000/help\n(listen: http://127.0.0.1:4312/?token=xyz).\n";
        assert_eq!(
            extract_launch_url(log),
            Some((4312, "/?token=xyz".to_string()))
        );
        // 没有 token 时取最后一个合法地址
        let log2 = "a http://127.0.0.1:3000/ b http://127.0.0.1:8080/console\n";
        assert_eq!(
            extract_launch_url(log2),
            Some((8080, "/console".to_string()))
        );
        // `?query` 直接跟在 authority 后面时补上 `/`
        assert_eq!(
            extract_launch_url("http://127.0.0.1:3080?token=t"),
            Some((3080, "/?token=t".to_string()))
        );
        // 无路径、IPv6、非法端口、无端口
        assert_eq!(
            extract_launch_url("http://127.0.0.1:3080"),
            Some((3080, "/".to_string()))
        );
        assert_eq!(
            extract_launch_url("http://[::1]:4312/?token=v6"),
            Some((4312, "/?token=v6".to_string()))
        );
        assert_eq!(extract_launch_url("http://127.0.0.1:99999/x"), None);
        assert_eq!(extract_launch_url("http://127.0.0.1:0/x"), None);
        assert_eq!(extract_launch_url("http://example.com/x"), None);
        assert_eq!(extract_launch_url("no url here"), None);
    }

    #[test]
    fn launch_suffix_uses_login_url_then_falls_back_to_path() {
        // dsh：日志 URL 带 token，直接作为本地 URL 的后缀
        assert_eq!(
            launch_suffix("dsh web: http://127.0.0.1:3080/?token=abc\n", "/"),
            "/?token=abc"
        );
        // 宝塔/nginx：没有 URL → 回退 app.path
        assert_eq!(launch_suffix("已在运行\n8888\n", "/"), "/");
        // 宝塔安全入口：launch 脚本会追加带入口路径的本地地址
        assert_eq!(
            launch_suffix(
                "→ 启动宝塔面板…\n8888\nhttp://127.0.0.1:8888/vPavEyLF\n",
                "/"
            ),
            "/vPavEyLF"
        );
        assert_eq!(launch_suffix("", ""), "/");
        assert_eq!(launch_suffix("", "console"), "/console");
    }

    #[test]
    fn port_from_log_prefers_number_line_then_url() {
        // 独占一行的端口（宝塔）优先
        assert_eq!(port_from_log("→ 启动宝塔面板…\n8888\n", 80), 8888);
        // 没有独占行时取日志 URL 里的端口（dsh 实际监听端口与默认值不同也能拿到）
        assert_eq!(
            port_from_log("dsh web: http://127.0.0.1:4312/?token=x\n", 3080),
            4312
        );
        // 独占行优先于 URL
        assert_eq!(port_from_log("8888\nhttp://127.0.0.1:4312/\n", 80), 8888);
        // 补：日期时间等其它数字不误判
        let dsh_log =
            "→ 启动 dsh…\n2026-12-15 10:00:00 info listening on http://127.0.0.1:3080\n退出码 0\n";
        assert_eq!(port_from_log(dsh_log, 3080), 3080);
        assert_eq!(port_from_log("3001\n", 80), 3001);
        assert_eq!(port_from_log("已在运行\n", 80), 80);
        assert_eq!(port_from_log("", 80), 80);
    }

    #[test]
    fn builtin_scripts_do_not_self_match_pgrep() {
        // `pgrep -f` / `pkill -f` 匹配完整命令行：脚本正文里若出现目标字面量，
        // `bash -c <script>` 自己也会被匹配到（永远"运行中" / 启动即"已在运行"）。
        // 宝塔与 code-server 已改为端口检测；停止脚本必须用 [B]/[c] 字符类写法。
        for app in APPS {
            for (name, script) in [
                ("probe", app.probe),
                ("launch", app.launch),
                ("stop", app.stop),
            ] {
                assert!(
                    !script.contains("pgrep -f 'BT-Panel'"),
                    "{} {name} 不能 pgrep -f BT-Panel 字面量",
                    app.id
                );
                assert!(
                    !script.contains("pgrep -f 'code-server"),
                    "{} {name} 不能 pgrep -f code-server 字面量",
                    app.id
                );
                assert!(
                    !script.contains("pkill -f 'BT-Panel'"),
                    "{} {name} 要写 [B]T-Panel 规避自匹配",
                    app.id
                );
                assert!(
                    !script.contains("pkill -f 'code-server"),
                    "{} {name} 要写 [c]ode-server 规避自匹配",
                    app.id
                );
            }
        }
        // 宝塔与 code-server 的 probe/launch 一律端口探测，不再用 pgrep
        for id in ["baota", "code-server"] {
            let app = APPS.iter().find(|a| a.id == id).expect(id);
            assert!(!app.probe.contains("pgrep"), "{id} probe 应改用端口检测");
            assert!(!app.launch.contains("pgrep"), "{id} launch 应改用端口检测");
            assert!(
                app.probe.contains("/dev/tcp/127.0.0.1"),
                "{id} probe 应有端口探测"
            );
            assert!(
                app.launch.contains("/dev/tcp/127.0.0.1"),
                "{id} launch 应有端口探测"
            );
        }
        // 停止脚本里不能再出现裸露的目标字面量，否则 pkill 会把脚本自己也带走
        let baota = APPS.iter().find(|a| a.id == "baota").unwrap();
        assert!(
            !baota.stop.contains("BT-Panel"),
            "baota stop 只能用 [B]T-Panel"
        );
        let cs = APPS.iter().find(|a| a.id == "code-server").unwrap();
        assert!(
            !cs.stop.contains("code-server"),
            "code-server stop 只能用 [c]ode-server"
        );
    }

    #[test]
    fn every_app_declares_stop_except_pure_runtime() {
        let stoppable: Vec<&str> = APPS
            .iter()
            .filter(|a| !a.stop.trim().is_empty())
            .map(|a| a.id)
            .collect();
        for id in [
            "docker",
            "baota",
            "deepseek-harness",
            "code-server",
            "uptime-kuma",
            "nginx",
        ] {
            assert!(stoppable.contains(&id), "{id} 应配置停止脚本");
        }
        let node = APPS.iter().find(|a| a.id == "node24").unwrap();
        assert!(
            node.stop.is_empty(),
            "纯运行时 node24 没有常驻进程，不应有 stop"
        );
        for app in APPS.iter().filter(|a| !a.stop.trim().is_empty()) {
            assert!(
                app.stop.contains("已停止"),
                "{} 的 stop 应输出可读结果（已停止）",
                app.id
            );
        }
    }
}
