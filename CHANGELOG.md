# 更新日志

版本号与 `Cargo.toml` 的 workspace version 保持一致；发布说明从本文件按版本摘录。

## 0.9.3 — 2026-12-15

**开源发布与更新通道**：公开 GitHub 仓库（AGPL-3.0-or-later）、应用内检查更新与百度网盘手动更新入口、Read the Docs 文档站、GitHub Actions 发布链路，以及面向公开仓库的文档整理。

### 新增与改进

- **开源与文档站**：仓库公开为 <https://github.com/cookiesky01/Nexere>，许可证 AGPL-3.0-or-later；问题反馈走 GitHub Issues；文档站 <https://nexere.readthedocs.io/>。
- **检查更新**：设置 → 版本显示当前版本；「检查更新」查询 GitHub Releases 最新版本（`https://api.github.com/repos/cookiesky01/Nexere/releases/latest`，12 秒超时，无中转）。当前即最新时显示「已是最新版本 0.9.3」并保留默认仓库说明；有新版本时显示版本号、更新说明与「前往下载页」。只比较版本并给链接，**不自动下载、不自动安装、不做签名校验**。
- **手动更新入口**：版本区提供「手动更新（百度网盘，提取码 2026）」，用于 GitHub 访问不畅时手动下载安装包覆盖安装。
- **发布链路**：`release.yml` 在手动推送的 `v*` 标签上构建 setup / portable / `.sha256` / `SHA256SUMS.txt`，由 `GITHUB_TOKEN` 创建/更新**非 draft** Release；`workflow_dispatch` 仅构建并上传 Actions artifact，只有选中 `v*` 标签时才发布；`build.yml` 仅手动试编译。发布由维护者确认并手动执行，日常修改不会自动 push、打 tag、创建 Release 或上传任何文件。
- **更新说明与截图**：`docs/USER-GUIDE.md` 增补更新、开源与反馈章节；截图 38 张（新增 `update.png`：设置 → 版本）。
- **文档**：README、CHANGELOG、FEATURES、USER-GUIDE、ROADMAP、KNOWN-ISSUES、ARCHITECTURE、RELEASE、index、CONTRIBUTING、AGENTS、installer README 与 `使用说明.txt` 同步至 0.9.3，面向用户与贡献者；公开文档不写死本地产物大小与哈希，以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准。

### 发布与构建

- 版本号 0.9.3 在 8 处保持一致，`Assert-VersionConsistency` / `Assert-DocsSync` 通过。
- 便携包内容为 `Nexere.exe`、`nexere-cli.exe`、`nexere-web.exe`、README、CHANGELOG、LICENSE、`使用说明.txt`、`docs/USER-GUIDE.md`、`docs/FEATURES.md`、`docs/KNOWN-ISSUES.md`、`docs/screenshots/` 与 `SHA256SUMS.txt`。
- 安装包 / 便携包由 `installer/build-portable.ps1` 与 `installer/build-installer.ps1` 生成；本地产物仅作自检，正式产物以 GitHub Releases 为准。

## 0.9.2 — 2026-12-15

**桌面交互与可用性**：右键菜单、系统剪贴板、下载默认目录、侧栏多选与批量操作、应用市场“停止”、性能条适配与远程桌面可用性。

### 新增与改进

- **右键菜单**：终端、文件/目录条目、文件区空白与侧栏主机分别提供上下文菜单；全局屏蔽 WebView 默认菜单，可编辑输入框保留系统粘贴菜单。
- **系统剪贴板**：新增 `clipboard_read` / `clipboard_write`，终端与文件面板的复制/粘贴优先走系统剪贴板，失败时给出提示。
- **下载默认目录**：本地窗格默认打开 `~/Downloads`（不存在时自动创建）；下载落点为本地窗格当前目录，传输条显示目标路径并支持「打开文件夹」。
- **侧栏多选与批量**：新增「多选」开关，支持 Ctrl/Shift 多选；批量条提供批量执行（带入运维台并预选）与批量删除（一次确认、关闭相关标签、失败汇总）。
- **应用市场**：运行中的应用支持「停止」（结束远端服务、关闭本应用打开的窗口与隧道）；DSH 以 `--no-open` 启动，按实际监听端口与 `?token=` 打开。
- **性能条与缩放**：窄窗及 125% / 150% 缩放下优先隐藏迷你曲线、尺寸等次要项，CPU / MEM / NET 数值保持可见；监控大图保留完整曲线。
- **远程桌面**：RDP 认证失败/断线在标签内内联提示并可重连；证书变化弹窗确认；分辨率切换、适应 / 1:1 / 全屏；剪贴板同步提示；窗口失焦/隐藏时释放按键与鼠标。
- **界面细节**：筛选胶囊对比度修复；亮色输入框配色；标签栏溢出与激活可见；运维台/市场返回原终端；终端自定义滚动条；中英双语文案继续补全。

## 0.9.1 — 2026-12-15

**界面与交互打磨**，并新增图文用户指南 `docs/USER-GUIDE.md`。

### 新增与改进

- **标签栏**：多标签溢出修复；标签栏可横向滚动（滚轮/拖动），切换或新建标签时当前标签自动滚入视野；保留右键“关闭其他 / 关闭全部”与 `Ctrl W`。
- **终端滚动条**：新增常显自绘滚动条（右侧 6px 拇指，可拖动/点击轨道），配合「回到最新输出」跳回底部。
- **返回终端**：运维工具台、应用市场新增「返回终端」；点击标签或侧栏主机也会关闭浮层回到终端。
- **远程桌面入口**：新增/编辑主机的协议列表加入「RDP 桌面」（默认端口 3389）；RDP 下隐藏私钥、跳板机与 SSH Agent 转发，只保留用户名/密码，并提示域账号写成 `DOMAIN\user`。
- **DeepSeek Harness**：检测覆盖常见安装路径、`npm prefix -g`、nvm 各版本 bin 与 `dsh web` 运行态；修正运行态误判；Node.js 要求统一为 24.9+。
- **中英双语**：设置、标签栏、协议名、应用市场分类、主题/语言下拉与 RDP/VNC/运维台/市场动态文案走 `t()`。
- **亮色主题**：设置、AI、同步、Pro/更新面板的输入框与下拉框恢复浅色配色。
- **预览未保存守卫**：编辑后切换文件、退出编辑或切换预览目标前确认；直接关闭标签/窗口仍可能丢改动。
- **本地文本保存**：`local_save_text` 展开 `~` 并修复 Windows 覆盖已有文件时的 rename 失败；会话录制保存到用户目录。
- **版本显示**：设置 → 版本使用 `APP_VERSION`，不再硬编码。
- **用户指南**：新增 `docs/USER-GUIDE.md`，涵盖安装、主机、终端、文件、预览、VNC/RDP、运维台、应用市场、AI/同步/审计、设置、快捷键、数据迁移、FAQ 与已知限制。

## 0.9.0 — 2026-12-15

**安全与稳定性收口**，并补齐 Windows 安装包 / 便携包脚本化构建与 CI。

### 安全

- **RDP 证书 TOFU**：首次成功连接记录服务端证书 SHA-256 到 `~/.nexere/rdp_known_hosts.json`；之后在发送凭据前比对，变化即中止握手并弹窗展示“已记录 / 当前”指纹，只有显式信任才更新。文件损坏时按未知处理，不静默放行。
- **预览 XSS 修复**：Markdown 链接/图片统一经 `safeUrl` 白名单；外链交系统浏览器；HTML 预览使用 `sandbox=""` iframe + `srcDoc`；`tauri.conf.json` 落地生产/开发 CSP。
- **凭据不落 WebView**：`list_hosts` 返回前脱敏；保存/测试连接由后端按主机 id 回填真实凭据；`vault_import` 导入后重置内存库并关闭全部会话。
- **剪贴板延迟清除统一**：手动复制、VNC 远端 CutText、RDP 文本剪贴板写入均从最后一次写入重新计时。

### 新增与改进

- **终端标签常驻**：切换标签不卸载终端；连接失败/断线时标签保留并内联展示原因与「重连」。
- **左右分屏**：标签工具栏新增「左右分屏」；关闭主标签或主会话时一并回收分屏会话。
- **VNC**：重连令牌隔离、Unicode 按键、输入法提交、尺寸自适应、CutText 修复。
- **RDP**：重连与窗口尺寸自适应、握手 10 秒读超时、证书指纹确认与 TOFU 记录。
- **运维台 / 应用市场**：按协议测试连接；实时指标解析修复；补齐 i18n。
- **可访问性**：图标按钮补 `aria-label`、键盘焦点可见；Preview 未保存守卫；ZMODEM 发送端补齐（终端侧仅接入接收）。

### 修复

- RDP 握手无读超时可能永久挂起；分屏会话泄漏；VNC 重连串画面；图片预览误判；`vault_import` 后旧库残留；定时巡检 / 日志聚合指标解析与 i18n 缺键。

### 构建与发布

- 版本 0.9.0 在 8 处统一；`installer/build-portable.ps1` 与 `installer/build-installer.ps1` 脚本化构建便携包与 NSIS 安装包（不依赖 Tauri 自举 NSIS）；`installer/nexere.nsi` 保持 UTF-8 with BOM。
- `ci.yml` 增加文档同步校验与桌面端 `custom-protocol` 构建，补齐 Linux 依赖；`build.yml` 改为仅手动触发的备用试编译；`release.yml` 仅 Windows 发布。

## 0.8.0 — 2026-12-14

### 破坏性变更

- **项目改名为 Nexere**：crate 与命令统一为 `nexere-*` / `nexere`，配置目录统一为 `~/.nexere`（自动迁移旧目录），凭据库统一为 `vault.nxr`（旧库仍可打开并自动升级）。

### 修复

- RDP 键盘映射改用 VK → PC 扫描码表，不再把虚拟键码当扫描码发送。
- 锁库时一并关闭 VNC、RDP、FTP、串口、Telnet 会话。
- ZMODEM 文件属性解析取错字段；Telnet 端口留空回落 23；`nexere-ssh-vault` 测试编译失败；clippy `-D warnings` 告警清零。

## 0.7.x — 2026-12-14

- **0.7.3**：RDP 音频播放（`rdpsnd`，`cpal`；无输出设备时静音并提示）；串口会话（端口枚举、波特率/数据位/停止位/校验/流控，UTF-8 流式解码，会话内可改参数）。
- **0.7.2**：RDP 动态分辨率（Display Control 通道，跟随窗口 800ms 防抖）；SSH Agent 转发（仅 Unix，Windows 命名管道未接）。
- **0.7.1**：RDP 文本剪贴板同步（`CLIPRDR`，4 MB 上限，仅文本）。
- **0.7.0**：ZMODEM 接收、终端目录跟随（OSC 7）、终端左右分屏、实时指标与迷你曲线、审计记录（`audit.jsonl`，可刷新/导出 CSV/清空）、危险命令拦截、远端检索、归档与属性、路径收藏、AI 命令助手、WebDAV 配置同步、版本检查。

## 0.6.x — 2026-12-14

- **0.6.1**：界面文案专业化；英文词条补全；文档同步。
- **0.6.0**：传输断点续传（`.nexere-part`）与全局限速；定时巡检；多机日志聚合；Telnet（IAC 协商）；自定义应用市场（`~/.nexere/market/*.json`）；托盘常驻与开机自启；窗口尺寸/位置记忆；剪贴板自动清空；修复 `tauri.conf.json` 的 `beforeBuildCommand` 路径、deb `depends`、RDP `crop_rgba` 越界与续传 rename 顺序。

## 0.5.0 — 2026-12

- 原生 RDP（IronRDP，NLA/CredSSP，脏矩形增量、25fps、FastPath 键鼠、Ctrl+Alt+Del、适应/1:1/全屏）。
- 运维工具台：批量执行、系统监控、隧道管理、SSH 密钥、配置备份/导入。
- 终端增强：搜索、命令片段、会话录制（asciinema v2）；应用市场（Docker、宝塔、DeepSeek Harness、Node、code-server、Uptime Kuma、Nginx）；`nexere-web` 浏览器版；Nexere 图标。

## 0.4.0 — 2026-12

- `~/.ssh/config` 导入（多别名、`Host *`、`IdentityFile`、`ProxyJump`；`Include`/`Match` 跳过并说明）。
- VNC 剪贴板与缩放/全屏；侧栏收起；三栏可调宽；主机列表滚动条与分组命名改进；修复桌面端编译、`import_ssh_config` 缺实现与 clippy 告警。

## 0.3.0 — 2026-12

- 命令面板（`Ctrl K`）、快捷键速查（`?`）、多选与批量、目录过滤、五套强调色、标签右键菜单、传输条清理、协议徽章。
- 语法高亮引擎重写（新增 Go/Java/C/C++/TOML/ENV/nginx/日志/diff 等）；预览面板信息条与换行；远端编辑同步；大图标省略；时间列格式；修复跳板机下拉、时间列截断、VNC 参数顺序与 `?tab=vnc` 调试参数问题。

## 0.2.0 — 2026-11

- VNC 远程桌面（RFB 3.3/3.7/3.8，None/VNC Auth，Raw/CopyRect/Hextile）；FTP/FTPS；跳板机（ProxyJump 链式）；多标签；文件三视图；预览面板；自托管字体（Inter + JetBrains Mono）。

## 0.1.0 — 2026-10

首个可用版本：SSH（密码/私钥）+ 主机指纹 TOFU；PTY shell、SFTP、流式传输、本地端口转发；Argon2id + AES-256-GCM 凭据库；CLI、Tauri 2 壳、Web UI、双栏文件管理、整目录递归传输、亮暗主题。
