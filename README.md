<div align="center">
  <img src="docs/assets/logo.png" width="96" alt="Nexere logo">
  <h1>Nexere 运维台</h1>
  <h3>一个窗口，连上所有机器</h3>
  <p>轻量、原生、凭据不出后端的远程运维客户端。<br>SSH 终端、SFTP / FTP 双栏文件、RDP / VNC 远程桌面、串口、运维工具台与应用市场，收进一个可执行文件。</p>

  <p>
    <a href="https://github.com/cookiesky01/Nexere/releases/latest"><img src="https://img.shields.io/github/v/release/cookiesky01/Nexere?style=flat-square&color=b03a24&label=release" alt="Latest release"></a>
    <a href="https://github.com/cookiesky01/Nexere/blob/main/LICENSE"><img src="https://img.shields.io/github/license/cookiesky01/Nexere?style=flat-square&color=2f6feb" alt="License"></a>
    <a href="https://nexere.readthedocs.io/"><img src="https://img.shields.io/badge/docs-Read%20the%20Docs-2f6feb?style=flat-square" alt="Documentation"></a>
    <a href="https://github.com/cookiesky01/Nexere/stargazers"><img src="https://img.shields.io/github/stars/cookiesky01/Nexere?style=flat-square&color=e2543c" alt="Stars"></a>
  </p>

  <p>
    <a href="#快速开始"><b>快速开始</b></a> ·
    <a href="#界面"><b>界面</b></a> ·
    <a href="#功能"><b>功能</b></a> ·
    <a href="docs/USER-GUIDE.md"><b>用户指南</b></a> ·
    <a href="https://nexere.readthedocs.io/"><b>在线文档</b></a> ·
    <a href="https://github.com/cookiesky01/Nexere/releases/latest"><b>下载</b></a>
  </p>
</div>

---

**Nexere** 是一个面向 Windows 的轻量远程运维客户端：终端、文件、远程桌面、串口和批量运维在同一窗口内完成，数据留在本机，**零账号、零遥测、零服务器**。

> **0.9.3 重点**：更新检查默认指向本仓库 GitHub Releases（`cookiesky01/Nexere`），并在「设置 → 版本」提供**百度网盘手动更新入口**；重写图文 README，新增 Read the Docs 在线文档与开源仓库整理（清理本机路径与内部材料）。0.9.2 的右键菜单体系、系统剪贴板、下载落点 `~/Downloads`、侧栏多选与批量执行/批量删除、应用市场「停止」、DSH 按实际端口与 `?token=` 打开、性能条与缩放适配、对比度修复与 RDP 断线/证书提示见 [CHANGELOG.md](CHANGELOG.md)。

## 亮点

- **一个窗口，全流程闭环**：SSH 终端、SFTP / FTP / FTPS 双栏文件、RDP / VNC 远程桌面、串口、Telnet、运维工具台、应用市场；不用在多个客户端之间复制粘贴。
- **凭据只留在后端**：Argon2id + AES-256-GCM 本地凭据库；密码、私钥口令和跳板机凭据不进入 WebView，列表接口统一脱敏。
- **连接前校验主机身份**：SSH / RDP 均采用 TOFU 指纹库；指纹变化时在发送凭据前中止，RDP 会弹窗对比旧/新指纹，只有显式信任才更新记录。
- **真正好用的批量运维**：侧栏多选 → 批量执行（预选到运维台）或批量删除；批量命令带超时与并发上限，支持系统监控、定时巡检、日志聚合、隧道与密钥管理。
- **应用市场一键部署**：Docker Engine、宝塔面板、DeepSeek Harness、Node.js、code-server、Uptime Kuma、Nginx 等；远端部署、本机打开、可停止并清理窗口与隧道。
- **桌面级细节**：多标签常驻、分屏终端、常显滚动条、内联重连、中英双语与浅色主题、可自定义强调色；右键菜单、系统剪贴板与下载落点均按桌面习惯工作。

## 界面

> 截图由仓库内 UI 的演示模式实拍，共 **38 张**，全部位于 [`docs/screenshots/`](docs/screenshots/)，逐界面说明见 [`docs/USER-GUIDE.md`](docs/USER-GUIDE.md)。`rdp.png` 为演示占位画面，真实 RDP 画面需连接 Windows 主机。

<table>
<tr>
<td width="50%"><img src="docs/screenshots/terminal.png" alt="终端"><br><sub><b>终端</b>：多标签常驻、失败/断线内联提示 + 重连、16 色</sub></td>
<td width="50%"><img src="docs/screenshots/files.png" alt="文件管理"><br><sub><b>文件管理</b>：双栏、三视图、拖拽传输、断点续传、右键菜单</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/rdp.png" alt="RDP"><br><sub><b>RDP</b>：原生实现、NLA、动态尺寸、证书 TOFU 与断线重连</sub></td>
<td><img src="docs/screenshots/vnc.png" alt="VNC"><br><sub><b>VNC</b>：自实现 RFB，剪贴板双向、重连、Unicode 输入</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/ops.png" alt="运维台"><br><sub><b>运维台</b>：批量执行、系统监控、定时巡检、日志聚合、隧道与密钥</sub></td>
<td><img src="docs/screenshots/market.png" alt="应用市场"><br><sub><b>应用市场</b>：远端一键部署，本机打开，可停止清理</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/update.png" alt="更新面板"><br><sub><b>更新</b>：GitHub Releases 检查 + 百度网盘手动入口</sub></td>
<td><img src="docs/screenshots/multi-select.png" alt="多选与批量"><br><sub><b>多选</b>：勾选多台主机 → 批量执行 / 批量删除</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/ctx-terminal.png" alt="终端右键菜单"><br><sub><b>终端右键</b>：复制 / 粘贴 / 全选 / 清屏 / 搜索 / 回到最新</sub></td>
<td><img src="docs/screenshots/download-dest.png" alt="下载落点"><br><sub><b>下载落点</b>：默认 <code>~/Downloads</code>，显示目标路径并可打开文件夹</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/market-dsh.png" alt="DSH 打开"><br><sub><b>DSH</b>：按实际监听端口与 token 打开本地转发</sub></td>
<td><img src="docs/screenshots/light.png" alt="浅色主题"><br><sub><b>浅色主题</b>：5 套强调色，亮/暗对比度均校验</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/tabs.png" alt="多标签"><br><sub><b>标签栏</b>：横向滚动，当前标签自动滚入视野</sub></td>
<td><img src="docs/screenshots/scrollbar.png" alt="常显滚动条"><br><sub><b>终端滚动条</b>：常显自绘，可拖动 / 点击查看历史</sub></td>
</tr>
</table>

## 快速开始

### 1. 下载安装（Windows 10/11 x64）

- **GitHub Releases（推荐）**：<https://github.com/cookiesky01/Nexere/releases/latest>  
  下载 `Nexere_0.9.3_x64-setup.exe`（安装版）或 `Nexere_0.9.3_x64-portable.zip`（免安装）。
- **百度网盘（GitHub 访问不畅时）**：<https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026>，提取码 `2026`。  
  也可以直接在应用内打开「设置 → 版本」点击手动更新入口。

| 产物 | 说明 |
|---|---|
| `Nexere_0.9.3_x64-setup.exe` | 安装版：当前用户安装，免管理员；开始菜单与可选桌面快捷方式；带卸载项；安装前检测 WebView2 |
| `Nexere_0.9.3_x64-portable.zip` | 免安装版：解压即用，含桌面端、`nexere-cli.exe`、`nexere-web.exe`、使用说明、`docs/` 文档与 38 张截图 |

- **校验**：Release 附件中的 `SHA256SUMS.txt` 与对应 `.sha256` 文件；PowerShell 可用 `Get-FileHash <文件> -Algorithm SHA256`。**请以 Release 附件为准**，不要以本文档或历史文章里的数字为准。
- **未签名**：首次运行 SmartScreen 可能提示“更多信息 → 仍要运行”；介意可自行从源码构建。
- **安装位置**：默认 `%LOCALAPPDATA%\Programs\Nexere`；卸载会保留 `%USERPROFILE%\.nexere` 下的凭据库、指纹库、审计与设置（彻底清理请手动删该目录）。
- **系统要求**：Windows 10/11 x64；WebView2 Runtime（Win10/11 一般自带，缺失时安装程序会给出微软官方下载页）。

Linux / macOS 当前**不提供预编译包**，请按「从源码构建」在对应系统编译（Tauri 不支持交叉编译）。

### 2. 添加第一台主机

1. 打开 Nexere，点击左上角 **＋**（或工具栏添加主机）。
2. 填写地址、端口、用户名；认证方式选密码或私钥（可填写私钥口令 / 跳板机）。
3. 点「测试连接」——后端会按所选协议真实建连（SSH / SFTP / FTP / FTPS / Telnet / RDP / VNC / 串口），返回耗时与结果后再保存。
4. 首次连接会记录主机指纹；以后指纹变化会拒绝连接并提示。

### 3. 连接并开始工作

- **终端**：点主机即可打开标签；标签常驻，切走再切回不丢输出。右键终端可复制、粘贴、全选、清屏、搜索、回到最新输出；右侧常显滚动条可拖动查看历史。
- **文件**：打开「文件」标签进入双栏文件管理；本机窗格默认打开 `~/Downloads`，下载的文件落在本地窗格当前目录，传输完成后可直接「打开文件夹」。
- **远程桌面**：在主机上添加 RDP 或 VNC 桌面，双击打开；支持适应窗口 / 1:1 / 全屏、剪贴板、断线内联重连与证书变更确认。
- **侧栏多选**：勾选多台主机后，可「批量执行」（自动带入运维台并预选）或「批量删除」；右键已选主机同样可批量操作。
- **应用市场**：在「运维工具台 → 应用市场」选择远端主机，一键安装；运行中的应用可「打开」或「停止」。DSH 会按实际监听端口与 `?token=` 打开，停止时同时关闭窗口与隧道。

> 更细的逐按钮说明、快捷键、FAQ 与数据迁移见 [`docs/USER-GUIDE.md`](docs/USER-GUIDE.md)；在线版见 <https://nexere.readthedocs.io/>。

## 更新与发布

- **应用内检查更新**：`设置 → 版本`，默认查询 `https://github.com/cookiesky01/Nexere/releases`；有新版本时显示更新说明与「前往下载页」。
- **手动更新**：同一区域提供百度网盘链接与提取码；下载安装包后覆盖安装即可，数据目录 `~/.nexere` 不受影响。
- **不自动下载安装**：Nexere 只做版本检查与跳转，不静默下载或替换自身。
- **发布口径**：Release 由 GitHub Actions 在维护者确认后推送的 `v*` 标签上构建发布；**后续修改不会自动上传**，需要发布时由维护者明确执行。详情见 [`docs/RELEASE.md`](docs/RELEASE.md) 与 [CONTRIBUTING.md](CONTRIBUTING.md)。
- **历史版本**：全部版本与资产见 <https://github.com/cookiesky01/Nexere/releases>；变更明细见 [CHANGELOG.md](CHANGELOG.md)。

## 功能

| 模块 | 能力 |
|---|---|
| SSH 终端 | 多标签、分屏、跳板机、ProxyJump、`~/.ssh/config` 导入、主机指纹 TOFU、内联重连、滚动条、搜索、ZMODEM 接收、终端录制 |
| 文件传输 | SFTP / FTP / FTPS；双栏、三视图、拖拽、断点续传、在线预览与编辑、权限/重命名/新建/删除、系统剪贴板复制粘贴、下载落点与打开文件夹 |
| 远程桌面 | 原生 RDP（NLA、动态分辨率、适应/1:1/全屏、文本剪贴板、证书 TOFU、断线重连）；VNC（RFB、Hextile/CopyRect、重连、Unicode 输入） |
| 串口 / Telnet | 串口参数配置、收发日志、清屏；Telnet 明文会话（含不加密提醒） |
| 运维工具台 | 批量执行、并发/超时控制、系统监控（CPU/内存/网络/磁盘/进程）、定时巡检、日志聚合、端口转发、SSH 密钥、命令片段 |
| 应用市场 | Docker Engine、宝塔面板、DeepSeek Harness、Node.js、code-server、Uptime Kuma、Nginx；安装/打开/停止/卸载，探测端口与运行状态 |
| 设置与个性化 | 5 套强调色、亮/暗主题、中英双语、主密码锁定与空闲自动锁定、剪贴板自动清除、数据库备份/恢复、WebDAV 同步、版本更新 |
| 命令行与 Web | `nexere-cli.exe`（`nexere`）主机/执行/传输/转发；`nexere-web.exe` 浏览器版（终端与文件为主） |

逐项状态、边界与未做项见 [`docs/FEATURES.md`](docs/FEATURES.md) 与 [`docs/ROADMAP.md`](docs/ROADMAP.md)。

## 安全与隐私

- **本地优先**：数据都在 `~/.nexere/`（Windows 为 `%USERPROFILE%\.nexere`）；无账号、无遥测、无云端依赖；只有你主动配置的 WebDAV 备份、AI 助手接口或 GitHub 更新检查会访问网络。
- **凭据库**：Argon2id 派生 + AES-256-GCM，单文件 `vault.nxr`；主密码至少 8 位，遗忘无法恢复。`list_hosts` 返回前脱敏；保存/测试时由后端按主机 id 补回真实凭据；空表单口令表示保留原值。
- **主机指纹**：SSH `known_hosts.json`、RDP `rdp_known_hosts.json`；TOFU，认证前比对；文件损坏时备份 `.corrupt-<时间戳>` 并拒绝自动信任。
- **预览安全**：Markdown 链接/图片经 `safeUrl` 白名单，拒绝 `javascript:` 与控制字符；外链走系统浏览器；HTML 预览用 `sandbox=""` iframe + `srcDoc`；`tauri.conf.json` 启用 CSP。
- **剪贴板**：优先走系统剪贴板；读取失败明确提示；复制后按设置延迟清空；VNC / RDP 远端写入会重置计时。
- **右键菜单**：应用内自绘，全局屏蔽 WebView 默认菜单；可编辑输入框保留系统粘贴菜单；菜单项只调用与按钮同源的受控命令。
- **应用市场**：安装/停止/卸载均在远端执行；DSH 按实际端口与 token 打开；停止会结束服务并关闭窗口/隧道，打开失败会清理隧道。
- **发布与仓库**：公开仓库不包含本机证据原始产物、软著留档、本机路径或凭据；隐私与发布约定见 [CONTRIBUTING.md](CONTRIBUTING.md) 与 [`docs/RELEASE.md`](docs/RELEASE.md)。

## 平台与已知限制

- **平台**：Windows 10/11 x64（发布安装版 + 便携版）；Linux / macOS 仅源码构建，未提供预编译包；未签名。
- **RDP**：多显示器、图片/文件剪贴板未做（仅文本）；TOFU 暂无管理界面，需手动编辑 `rdp_known_hosts.json`；Windows 命名管道形式的 SSH Agent 转发未接。
- **VNC**：只解 Raw / CopyRect / Hextile；服务端只开 ZRLE / Tight 会黑屏，请在服务端启用 Hextile；剪贴板按 RFB 规范为 Latin-1。
- **ZMODEM**：终端侧只接入接收（远端 `sz` 下载）；上传（对端 `rz`）尚未接线。
- **其他**：X11 转发、自动下载安装更新、Android / iOS 未实现；Preview 未保存确认只覆盖切换预览文件/退出编辑，直接关标签或窗口仍可能丢改动；纯浏览器版走浏览器默认右键菜单。
- **界面语言**：主要界面、菜单、协议/分类/主题/语言、批量与更新提示已中英双语；个别历史硬编码文案可能残留中文，欢迎反馈具体位置。
- **缩放与窄窗**：状态栏优先保留 CPU / MEM / NET 与关键操作；125% / 150% 或窄窗下会隐藏迷你曲线、尺寸等次要项，不保证所有文案都显示。

完整限制与复验命令见 [`docs/BUG-REVIEW.md`](docs/BUG-REVIEW.md)、[`docs/USER-GUIDE.md`](docs/USER-GUIDE.md) 和 [`docs/EVIDENCE-0.9.3.md`](docs/EVIDENCE-0.9.3.md)。

## 从源码构建

要求：Rust 1.80+（`rust-toolchain.toml` 固定 stable，含 rustfmt / clippy）、Node 18+、npm；Linux 桌面端另需 GTK 3 / WebKitGTK 4.1 等系统库（见 [`installer/README.md`](installer/README.md)）。

```bash
# 1) 前端（含 tsc 类型检查）
cd ui && npm install && npm run build && cd ..

# 2) CLI / Web / 核心
cargo build --release

# 3) 桌面端（release 必须带 custom-protocol，否则会去连 devUrl 而白屏）
cd apps/desktop/src-tauri
export CARGO_PROFILE_RELEASE_LTO=thin CARGO_BUILD_JOBS=6
cargo build --release --features custom-protocol
```

打包（脚本会校验版本一致性、文档同步与产物新鲜度）：

```powershell
cd installer
.\build-portable.ps1        # UI + CLI + Web + 桌面端 → dist\Nexere_0.9.3_x64-portable.zip
.\build-installer.ps1       # makensis 编译 nexere.nsi → dist\Nexere_0.9.3_x64-setup.exe
```

本机产物在 `dist/`（已忽略提交）；正式分发以 GitHub Releases 为准。CI / 发布流程、Linux / macOS 源码构建与手动打包说明见 [`installer/README.md`](installer/README.md) 与 [`docs/RELEASE.md`](docs/RELEASE.md)。

## 命令行（`nexere` / 便携版 `nexere-cli.exe`）

```bash
nexere hosts add prod 10.0.3.21 -u deploy -k ~/.ssh/id_ed25519   # 也支持 --password / --passphrase / --jump / -p / -g
nexere hosts list
nexere hosts import-config --dry-run                              # 预览 ~/.ssh/config 会导入哪些主机
nexere exec prod "uptime && df -h"
nexere sh prod
nexere ls prod /var/log
nexere get prod /etc/nginx/nginx.conf ./nginx.conf
nexere put ./app.tar.gz prod /tmp/app.tar.gz
nexere forward prod 127.0.0.1:13389 127.0.0.1:3306                # 等价 ssh -L，把远端 3306 映射到本机 13389
```

- `--vault <路径>` 或环境变量 `NEXERE_VAULT` 指定凭据库，默认 `~/.nexere/vault.nxr`。
- `forward` 的 `bind` 是**本机**监听地址，`target` 是**服务器视角**的目标地址，两者都要写 `host:port`。
- 浏览器版：`nexere-web --port 8420`（默认只监听 `127.0.0.1`；对外暴露请加 `--bind 0.0.0.0` 并自行套 HTTPS / 反代，建议同时加 `--token`）。浏览器版以终端与文件为主，不含 VNC / RDP / 应用市场 / 运维工具台。

## 文档

| 文档 | 内容 |
|---|---|
| [在线文档（Read the Docs）](https://nexere.readthedocs.io/) | 与仓库同步的在线阅读版，支持搜索与亮/暗主题 |
| [docs/USER-GUIDE.md](docs/USER-GUIDE.md) | 图文用户指南：安装、界面逐项操作、更新、FAQ、数据迁移与已知限制 |
| [docs/FEATURES.md](docs/FEATURES.md) | 功能逐项状态与边界 |
| [docs/RELEASE.md](docs/RELEASE.md) | 下载、更新、发布流程与版本策略 |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 分层、凭据库格式、端口转发等设计说明 |
| [docs/EVIDENCE-0.9.3.md](docs/EVIDENCE-0.9.3.md) | 0.9.3 验证证据：测试、浏览器探针、截图与构建自检 |
| [docs/BUG-REVIEW.md](docs/BUG-REVIEW.md) | 体检与修复报告、已知限制、复验命令 |
| [docs/ROADMAP.md](docs/ROADMAP.md) | 路线图、版本节奏、发布检查清单 |
| [CHANGELOG.md](CHANGELOG.md) | 逐版本变更与修复明细 |
| [installer/README.md](installer/README.md) | 安装包 / 便携包、Linux / macOS 与 CI 构建说明 |
| [CONTRIBUTING.md](CONTRIBUTING.md) | 环境、检查命令、代码约定、提交流程与发布约定 |

## 参与贡献

欢迎提交 Issue 与 Pull Request；复现步骤、版本号、平台、日志片段越具体越好。提 PR 前请保证：

```bash
cargo test --workspace --offline          # 108 项
cd apps/desktop/src-tauri && cargo test --lib --offline   # 36 项
cargo clippy --workspace --no-deps --all-targets -- -D warnings
cd ui && npm run build
```

改动版本号、功能或限制时，请同步更新 README、CHANGELOG、`docs/*.md`、`docs/USER-GUIDE.md`、`docs/EVIDENCE-*.md` 与 `使用说明.txt`。**发布约定**：推送 `main` 与创建 Release 必须由维护者确认后手动执行，CI 只在 `v*` 标签或手动触发时构建；日常修改不会自动上传。详见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 许可证

[AGPL-3.0-or-later](LICENSE)，与根 `Cargo.toml` 的 `license = "AGPL-3.0-or-later"` 一致。第三方组件（Rust crates、xterm.js、Inter / JetBrains Mono 等）遵循各自许可证；本项目不包含遥测、广告或云端账号依赖。
