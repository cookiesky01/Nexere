<div align="center">
  <img src="docs/assets/logo.png" width="96" alt="Nexere logo">
  <h1>Nexere 运维台</h1>
  <h3>一个窗口，连上所有机器</h3>
  <p>轻量、原生、凭据不出后端的远程运维客户端。<br>SSH 终端、本机 PowerShell 终端（ConPTY）、SFTP / FTP 双栏文件、RDP / VNC 远程桌面、远程协助、串口、运维工具台与应用市场，收进一个可执行文件。</p>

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

## 亮点

- **一个窗口，全流程闭环**：SSH 终端、本机 PowerShell 终端（ConPTY）、SFTP / FTP / FTPS 双栏文件、RDP / VNC 远程桌面、远程协助（屏幕共享 + 键鼠控制）、串口、Telnet、运维工具台、应用市场；不用在多个客户端之间复制粘贴。
- **凭据只留在后端**：Argon2id + AES-256-GCM 本地凭据库；密码、私钥口令和跳板机凭据不进入 WebView，列表接口统一脱敏。
- **连接前校验主机身份**：SSH / RDP 均采用 TOFU 指纹库；指纹变化时在发送凭据前中止，RDP 会弹窗对比旧/新指纹，只有显式信任才更新记录。
- **真正好用的批量运维**：侧栏多选 → 批量执行（预选到运维台）或批量删除；批量命令带超时与并发上限，支持系统监控、定时巡检、日志聚合、隧道与密钥管理。
- **应用市场一键部署**：Docker Engine、宝塔面板、DeepSeek Harness、Node.js、code-server、Uptime Kuma、Nginx 等；远端部署、本机打开、可停止并清理窗口与隧道。
- **桌面级细节**：单实例运行（再次启动会唤起已有窗口）、标签栏「＋」多开终端标签、右上角一键打开本机 PowerShell 标签、多标签常驻、终端左右分屏、工作区四格分屏（可混排不同主机/标签并拖拽交换）、常显滚动条、内联重连、中英双语与浅色主题、可自定义强调色；右键菜单、系统剪贴板与下载落点均按桌面习惯工作。
- **远程协助**：不用账号，分享屏幕并粘贴连接码即可互相观看/控制；支持双向文本剪贴板同步、文件/文件夹传输（拖入窗口或点选发送）与系统声音播放（Windows，默认关闭），默认只读、每次连接后自动更换连接码，X25519 + AES-256-GCM 加密全部业务消息；可直连（局域网或手动端口映射），也可在自有主机运行 `nexere-relay` 使用自建中继（连接码 `NXR2-…`，中继只转发加密流量，被控端仅 Windows）。
- **一键覆盖更新**：应用启动后会查询一次 GitHub Releases 最新版本；发现新版本时在顶部提示，用户点击「下载并安装更新」后自动下载、校验 SHA-256 并静默覆盖安装后重启（个人数据保留），也可在「设置 → 版本」手动检查。便携版只提示前往发布页下载便携包，不在应用内安装；同时保留「前往下载页」与百度网盘手动更新入口；不会后台定时检查或静默升级。

## 界面

> 截图由仓库内 UI 的演示模式实拍，共 **38 张**，位于 [`docs/screenshots/`](docs/screenshots/)，逐界面说明见 [`docs/USER-GUIDE.md`](docs/USER-GUIDE.md)。`rdp.png` 为演示占位画面，真实 RDP 画面需连接 Windows 主机。

<table>
<tr>
<td width="50%"><img src="docs/screenshots/terminal.png" alt="终端"><br><sub><b>终端</b>：多标签常驻、失败/断线内联提示 + 重连、256 色</sub></td>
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
<td><img src="docs/screenshots/light.png" alt="浅色主题"><br><sub><b>浅色主题</b>：5 套强调色，亮/暗主题均可用</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/tabs.png" alt="多标签"><br><sub><b>标签栏</b>：横向滚动，当前标签自动滚入视野</sub></td>
<td><img src="docs/screenshots/scrollbar.png" alt="常显滚动条"><br><sub><b>终端滚动条</b>：常显自绘，可拖动 / 点击查看历史</sub></td>
</tr>
</table>

## 快速开始

### 1. 下载安装（Windows 10/11 x64）

- **GitHub Releases（推荐）**：<https://github.com/cookiesky01/Nexere/releases/latest>  
  下载 `Nexere_0.10.0_x64-setup.exe`（安装版）或 `Nexere_0.10.0_x64-portable.zip`（免安装）。
- **百度网盘（GitHub 访问不畅时）**：<https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026>，提取码 `2026`。  
  也可以直接在应用内打开「设置 → 版本」点击手动更新入口。

| 产物 | 说明 |
|---|---|
| `Nexere_0.10.0_x64-setup.exe` | 安装版：当前用户安装，免管理员；开始菜单与可选桌面快捷方式；带卸载项；安装前检测 WebView2 |
| `Nexere_0.10.0_x64-portable.zip` | 免安装版：解压即用，含桌面端、`nexere-cli.exe`、`nexere-web.exe`、使用说明、`docs/` 文档与 38 张截图 |

- **校验**：Release 附件中的 `SHA256SUMS.txt` 与对应 `.sha256` 文件；PowerShell 可用 `Get-FileHash <文件> -Algorithm SHA256`。**请以 Release 附件为准**。
- **未签名**：首次运行 SmartScreen 可能提示“更多信息 → 仍要运行”；介意可自行从源码构建。
- **安装位置**：默认 `%LOCALAPPDATA%\Programs\Nexere`；卸载会保留 `%USERPROFILE%\.nexere` 下的凭据库、指纹库、设置与审计记录（彻底清理请手动删该目录）。
- **系统要求**：Windows 10/11 x64；WebView2 Runtime（Win10/11 一般自带，缺失时安装程序会给出微软官方下载页）。

Linux / macOS 当前**不提供预编译包**，请按「从源码构建」在对应系统编译（Tauri 不支持交叉编译）。

### 2. 添加第一台主机

1. 打开 Nexere，点击左上角 **＋**（或工具栏添加主机）。
2. 填写地址、端口、用户名；认证方式选密码或私钥（可填写私钥口令 / 跳板机）。
3. 点「测试连接」——后端会按所选协议真实建连（SSH / SFTP / FTP / FTPS / Telnet / RDP / VNC / 串口），返回耗时与结果后再保存。
4. 首次连接会记录主机指纹；以后指纹变化会拒绝连接并提示。

### 3. 连接并开始工作

- **终端**：点主机即可打开标签；点击标签栏「＋」可为同一主机再开一个终端标签（自动编号）；标签常驻，切走再切回不丢输出。右键终端可复制、粘贴、全选、清屏、搜索、回到最新输出；右侧常显滚动条可拖动查看历史。
- **本地终端**：点击标签栏右上角的终端图标，在本机打开一个 PowerShell 标签（Windows 10 1809+，基于 ConPTY），无需添加主机；输入、拖拽改尺寸与关闭都走与远端终端相同的标签交互，关闭标签即结束本机进程。
- **文件**：打开「文件」标签进入双栏文件管理；本机窗格默认打开 `~/Downloads`，下载的文件落在本地窗格当前目录，传输完成后可直接「打开文件夹」。本机窗格工具栏的文件夹按钮可直接用资源管理器打开当前目录。路径栏可分段点击跳转或点铅笔/当前段编辑完整路径，长路径可横向滚动。
- **远程桌面**：在主机上添加 RDP 或 VNC 桌面，双击打开；支持适应窗口 / 1:1 / 全屏、剪贴板、断线内联重连与证书变更确认。
- **侧栏多选**：勾选多台主机后，可「批量执行」（自动带入运维台并预选）或「批量删除」；右键已选主机同样可批量操作。
- **远程协助**：点侧栏「远程协助」，被控端点「开始共享」并把连接码发给对方（需要操作键鼠时先勾选「允许对方控制鼠标键盘」，默认仅观看；需要同步文本剪贴板时勾选「允许对方同步剪贴板」，并可选择 15/24/30/45/60 fps 帧率上限（默认 30），并可选发送带宽上限不限/8/4/2 Mbps）；控制端粘贴连接码点「连接」后会在独立会话窗口中打开对方桌面（支持适应窗口/100%/150% 缩放与全屏，关闭窗口即断开），可勾选「启动软件时自动开启共享（无人值守）」并配合设置中的开机自启，软件启动并解锁后按已保存选项自动共享，离开远程协助页面不会停止；勾选「连接前需要本机确认」后对方连接需本机允许；连接前可选择「同步剪贴板」与「播放对方声音」；被控端可勾选「共享系统声音」采集系统输出（仅 Windows，不采集麦克风）；双方都可用「发送文件 / 发送文件夹」或把文件拖入窗口传输，接收方文件保存到下载目录的 `NexereRemote`；同一局域网直连，跨公网可自行做端口映射，或在自有主机运行 `nexere-relay`（默认监听 7443）并在「自建中继地址（可选）」填写 `host:port`，此时连接码为 `NXR2-…`，中继只转发加密数据。
- **应用市场**：在「运维工具台 → 应用市场」选择远端主机，一键安装；运行中的应用可「打开」或「停止」；应用内嵌窗口支持页面文件拖拽（如 DeepSeek Harness 上传文件）。DSH 会按实际监听端口与有效的 `?token=` 打开（旧 token 失效时自动重启），停止时同时关闭窗口与隧道。

> 更细的逐按钮说明、快捷键、FAQ 与数据迁移见 [`docs/USER-GUIDE.md`](docs/USER-GUIDE.md)；在线版见 <https://nexere.readthedocs.io/>。

## 更新与发布

- **应用内检查更新**：`设置 → 版本` 与启动查询均读取 `https://api.github.com/repos/cookiesky01/Nexere/releases/latest`；有新版本时顶部提示并显示更新说明，安装版可在提示条或设置页点「下载并安装更新」，便携版提示前往发布页下载新便携包；已是最新时显示当前版本与仓库说明。
- **一键覆盖更新**：启动时自动查询一次（可在提示条选择稍后/忽略此版本），也可在「设置 → 版本」手动检查。安装版发现新版本且 Release 提供可校验安装包时，用户点击「下载并安装更新」后自动下载 `Nexere_<版本>_x64-setup.exe`、校验 SHA-256（资产 digest / 同名 `.sha256` / `SHA256SUMS.txt`）、静默运行安装程序覆盖安装并重启；数据目录 `~/.nexere` 保留。便携版仅提示前往发布页下载新便携包，不在应用内安装。不会后台定时检查或静默升级，也不做代码签名校验。
- **手动更新**：同一区域提供百度网盘链接与提取码；下载安装包后覆盖安装即可，数据目录 `~/.nexere` 不受影响。GitHub 不可达或资产缺少 SHA-256 时可改用此渠道。
- **发布口径**：Release 由 GitHub Actions 在维护者确认后推送的 `v*` 标签上构建发布；**后续修改不会自动上传**，需要发布时由维护者明确执行。详情见 [`docs/RELEASE.md`](docs/RELEASE.md) 与 [CONTRIBUTING.md](CONTRIBUTING.md)。
- **历史版本**：全部版本与资产见 <https://github.com/cookiesky01/Nexere/releases>；变更明细见 [CHANGELOG.md](CHANGELOG.md)。

## 功能

| 模块 | 能力 |
|---|---|
| SSH 终端 | 多标签（「＋」多开终端）、分屏、跳板机、ProxyJump、`~/.ssh/config` 导入、主机指纹 TOFU、内联重连、滚动条、搜索、ZMODEM 接收、终端录制、X11 转发（需本机 X 服务器） |
| 本地终端 | Windows 10 1809+ 通过 ConPTY 打开本机 PowerShell 标签，无需添加主机；关闭标签即结束进程 |
| 文件传输 | SFTP / FTP / FTPS；双栏、三视图、拖拽、断点续传、在线预览与编辑、权限/重命名/新建/删除、系统剪贴板复制粘贴、同名冲突策略（跳过/覆盖/保留两者）、下载落点与打开文件夹、本机窗格一键在资源管理器中打开当前目录 |
| 远程桌面 | 原生 RDP（NLA、动态分辨率、适应/1:1/全屏、文本与静态图片剪贴板（图片仅 Windows）、证书 TOFU、断线重连）；VNC（RFB、Hextile/CopyRect/ZRLE/Tight（含 TightPNG，不含 JPEG）、重连、Unicode 输入） |
| 远程协助 | 屏幕共享 + 远程键鼠控制 + 双向文本剪贴板 + 双向文件/文件夹传输（拖拽或点选、进度显示）+ 系统声音采集/播放（Windows，默认关闭）；连接码直连或自建中继（`NXR1-…` / `NXR2-…`）、X25519 + AES-256-GCM 加密、默认只读、每次连接后换码；被控端支持 Windows GDI 采集与 SendInput 注入；支持启动时自动共享（无人值守，需开启开机自启） |
| 串口 / Telnet | 串口参数配置、收发日志、清屏；Telnet 明文会话（含不加密提醒） |
| 运维工具台 | 批量执行、并发/超时控制、系统监控（CPU/内存/网络/磁盘/进程）、定时巡检、日志聚合、端口转发、SSH 密钥、命令片段 |
| 应用市场 | Docker Engine、宝塔面板、DeepSeek Harness、Node.js、code-server、Uptime Kuma、Nginx；安装/打开/停止/卸载，探测端口与运行状态 |
| 设置与个性化 | 5 套强调色、亮/暗主题、中英双语、主密码锁定与空闲自动锁定、剪贴板自动清除、数据库备份/恢复、WebDAV / 自建 S3 / 本地文件同步、版本更新 |
| 命令行与 Web | `nexere-cli.exe`（`nexere`）主机/执行/传输/转发；`nexere-web.exe` 浏览器版（终端与文件为主） |

逐项状态与边界见 [`docs/FEATURES.md`](docs/FEATURES.md)，已知限制见 [`docs/KNOWN-ISSUES.md`](docs/KNOWN-ISSUES.md)，规划见 [`docs/ROADMAP.md`](docs/ROADMAP.md)。

## 安全与隐私

- **本地优先**：数据都在 `~/.nexere/`（Windows 为 `%USERPROFILE%\.nexere`）；无账号、无遥测、无云端依赖；只有你主动配置的 WebDAV / 自建 S3 备份、AI 助手接口或 GitHub 更新检查会访问网络。
- **凭据库**：Argon2id 派生 + AES-256-GCM，单文件 `vault.nxr`；主密码至少 8 位，遗忘无法恢复。`list_hosts` 返回前脱敏；保存/测试时由后端按主机 id 补回真实凭据；空表单口令表示保留原值。
- **主机指纹**：SSH `known_hosts.json`、RDP `rdp_known_hosts.json`；TOFU，认证前比对；文件损坏时备份 `.corrupt-<时间戳>` 并拒绝自动信任。
- **预览安全**：Markdown 链接/图片经 `safeUrl` 白名单，拒绝 `javascript:` 与控制字符；外链走系统浏览器；HTML 预览用 `sandbox=""` iframe + `srcDoc`；`tauri.conf.json` 启用 CSP。
- **剪贴板**：优先走系统剪贴板；读取失败明确提示；复制后按设置延迟清空；VNC / RDP 远端写入会重置计时。
- **右键菜单**：应用内自绘，全局屏蔽 WebView 默认菜单；可编辑输入框保留系统粘贴菜单；菜单项只调用与按钮同源的受控命令。
- **应用市场**：安装/停止/卸载均在远端执行；DSH 按实际端口与 token 打开；停止会结束服务并关闭窗口/隧道，打开失败会清理隧道。
- **发布与仓库**：公开仓库不包含内部材料、本机路径或凭据；发布约定见 [CONTRIBUTING.md](CONTRIBUTING.md) 与 [`docs/RELEASE.md`](docs/RELEASE.md)。

## 平台与已知限制

- **平台**：Windows 10/11 x64（发布安装版 + 便携版）；Linux / macOS 仅源码构建，未提供预编译包；未签名。
- **远程协助**：被控端仅 Windows（GDI 采集 + SendInput）；支持屏幕、键鼠、输入法文本提交、纯文本剪贴板与文件/文件夹传输（文件接收目录为下载目录下的 `NexereRemote`，单文件 ≤4 GB、单次 ≤5000 项，支持同一连接内断点续传：中断后保留 `.nexere-*.part`，重发同一文件时从断点继续）；不支持图片/文件剪贴板与 Ctrl+Alt+Del；系统声音仅 Windows（WASAPI 回环采集系统输出、waveOut 播放，48 kHz 双声道 16 位 PCM，不采集麦克风，默认关闭）；直连不含公共 NAT 穿透/中继，跨公网需自行端口映射或使用自建中继 `nexere-relay`（中继只转发加密数据）；一次仅一个控制端；管理员/UAC 窗口可能收不到注入输入。无人值守自动共享需要先登录 Windows 并启动 Nexere，不是登录前的系统服务。
- **RDP**：支持 Display Control 单屏 / 双屏（左右 / 上下）/ 三屏（左右）布局（需服务端支持，真实多屏主机待验证）；剪贴板支持文本、静态图片与文件列表（图片与文件剪贴板仅 Windows；图片 CF_DIB / CF_DIBV5，24/32 位 BI_RGB 与标准掩码 BI_BITFIELDS，单张 ≤1600 万像素、≤64 MB；文件经 CF_HDROP 双向同步，单次 ≤200 项 / ≤64 MB，临时文件位于下载目录下 `NexereRemote`）；TOFU 指纹可在设置中管理；Windows 命名管道形式的 SSH Agent 转发未接。
- **VNC**：解 Raw / CopyRect / Hextile / ZRLE / Tight（Copy/Palette/Gradient 过滤与 TightPNG，4 个会话级 zlib 流；不含 JPEG）；服务端若只发送 Tight JPEG 画面会明确报错，请在服务端改用 ZRLE/Hextile/TightPNG 或关闭 JPEG 质量选项；剪贴板按 RFB 规范为 Latin-1。
- **本地终端**：仅 Windows（ConPTY），固定启动 `powershell.exe -NoLogo`；暂不支持 WSL/其他 Shell 选择、提权启动，也不提供 SSH 专属的跳板、ZMODEM、远程监控等能力，关闭标签后本机进程立即结束。
- **ZMODEM**：终端侧支持接收（远端 `sz` 下载）与单文件上传（远端 `rz`，选择本地文件，100 MB 以内）；多文件队列与中文文件名兼容性未验证。
- **其他**：Android / iOS 未实现；更新只在启动时查询一次并提示、或手动点击检查；安装版需用户点击「下载并安装更新」，便携版仅提示，不后台定时检查或静默升级，且不做代码签名校验；预览未保存确认覆盖切换文件、重命名/删除、关闭标签与关闭主窗口（应用崩溃或强制结束进程仍可能丢失草稿）；纯浏览器版走浏览器默认右键菜单。
- **界面语言**：主要界面、菜单、协议/分类/主题/语言、批量与更新提示已中英双语；个别历史文案可能残留中文，欢迎反馈具体位置。
- **缩放与窄窗**：状态栏优先保留 CPU / MEM / NET 与关键操作；125% / 150% 或窄窗下会隐藏迷你曲线、尺寸等次要项，不保证所有文案都显示。

完整限制与使用注意见 [`docs/KNOWN-ISSUES.md`](docs/KNOWN-ISSUES.md) 与 [`docs/USER-GUIDE.md`](docs/USER-GUIDE.md)。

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
.\build-portable.ps1        # UI + CLI + Web + 桌面端 → dist\Nexere_0.10.0_x64-portable.zip
.\build-installer.ps1       # makensis 编译 nexere.nsi → dist\Nexere_0.10.0_x64-setup.exe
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
| [docs/KNOWN-ISSUES.md](docs/KNOWN-ISSUES.md) | 已知限制与兼容性说明 |
| [docs/RELEASE.md](docs/RELEASE.md) | 下载、更新、发布流程与版本策略 |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 分层、凭据库格式、端口转发等设计说明 |
| [docs/ROADMAP.md](docs/ROADMAP.md) | 路线图、版本节奏、发布检查清单 |
| [CHANGELOG.md](CHANGELOG.md) | 版本变更历史 |
| [installer/README.md](installer/README.md) | 安装包 / 便携包、Linux / macOS 与 CI 构建说明 |
| [CONTRIBUTING.md](CONTRIBUTING.md) | 环境、检查命令、代码约定、提交流程与发布约定 |

## 参与贡献

欢迎提交 Issue 与 Pull Request；复现步骤、版本号、平台、日志片段越具体越好。提 PR 前请保证：

```bash
cargo test --workspace --offline
cd apps/desktop/src-tauri && cargo test --lib --offline
cargo clippy --workspace --no-deps --all-targets -- -D warnings
cd ui && npm run build
```

改动版本号、功能或限制时，请同步更新 README、CHANGELOG、`docs/*.md`、`docs/USER-GUIDE.md`、`docs/KNOWN-ISSUES.md` 与 `使用说明.txt`。**发布约定**：推送 `main` 与创建 Release 必须由维护者确认后手动执行，CI 只在 `v*` 标签或手动触发时构建；日常修改不会自动上传。详见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 许可证

[AGPL-3.0-or-later](LICENSE)，与根 `Cargo.toml` 的 `license = "AGPL-3.0-or-later"` 一致。第三方组件（Rust crates、xterm.js、Inter / JetBrains Mono 等）遵循各自许可证；本项目不包含遥测、广告或云端账号依赖。
