# 架构说明

这份文档解释"为什么这样分层"，而不是"每行代码做什么"。代码注释负责后者。

## 一、一条连线从头到尾发生了什么

以"点开一台主机，看到终端提示符"为例：

```
用户点击侧栏主机
   │
   ├─ ui/src/App.tsx        openHost(host)
   │      ↓ api.connect(host.id)
   ├─ ui/src/api.ts         invoke("ssh_connect", { hostId })
   │      ↓ 跨进程（Tauri IPC）
   ├─ src-tauri/src/lib.rs  ssh_connect()
   │      ├─ host_of()          从 vault 取主机配置（克隆后立刻放锁）
   │      ├─ ensure_client()    复用连接，没有就 connect
   │      │    └─ core::SshClient::connect()
   │      │         ├─ TCP 连接（15s 超时，nodelay）
   │      │         ├─ 收服务器公钥 → 算 SHA256
   │      │         ├─ known_hosts 比对 ← 必须在认证之前
   │      │         └─ 密码 / 私钥认证
   │      ├─ client.open_shell("xterm-256color", 120, 32)
   │      └─ session.split() → (reader, writer)
   │           writer 存进 shells 表，reader 丢进 spawn 的读循环
   │      ↑ 返回 sessionId
   ├─ ui/src/components/TerminalView.tsx
   │      ├─ new Terminal() + FitAddon
   │      ├─ api.onData(sessionId)  ←── listen("ssh://data/{id}")
   │      └─ term.onData(d => api.write(sessionId, d))
   │
   └─ 远端输出 → 读循环 → emit("ssh://data/{id}") → term.write()
```

关键点：**shell、sftp、exec、端口转发共用一条已认证的 SSH 连接**。SSH 协议本身支持在同一条连接上开多个 channel，不需要为每种用途重新握手。这也是"轻量"的来源之一——开十个文件传输任务，不会多建九条 TCP。

## 二、为什么分三层

```
apps/desktop/src-tauri   外壳：命令翻译
        ↑
crates/nexere-core      核心：协议实现（可被 CLI / GUI / 手机 App 复用）
        ↑
crates/nexere-vault     存储：加密
crates/nexere-remote    远程协助：屏幕采集、输入注入、剪贴板/文件传输、加密直连与自建中继（nexere-relay）
```

如果只有一个 GUI，完全没有必要这么拆。拆的理由是**多端**：

- 桌面端要调用它 → Tauri 命令
- 服务器上要调用它 → CLI
- 手机端要调用它 → UniFFI 绑定（计划中）
- 将来要写测试 → 直接调库

所有调用方共享同一份认证、指纹、传输实现。**改一处 bug，四处一起修好**。这对一个人维护的项目是决定性的。

反过来，如果核心和 GUI 揉在一起（比如直接在 Tauri 命令里写 russh 调用），那就等于把项目钉死在一个外壳上，将来换壳要重写一遍。

## 三、前端为什么要走 `api.ts` 这一层

`ui/src/api.ts` 是唯一同时知道"Tauri 怎么调"和"mock 怎么造"的文件。

```ts
const isTauri = "__TAURI_INTERNALS__" in window;
```

浏览器里打开时 `isTauri` 为 false，所有 `invoke` 走内置 mock。带来三个好处：

1. **改 UI 不用起 Rust 编译**（首次编译要 3-5 分钟，改 CSS 等不起）
2. **截图、做设计稿、给别人看效果，不需要真服务器**
3. mock 是"规格说明书"——它精确定义了后端每个命令的输入输出，写后端时照着它实现就行

代价是 mock 和真实现可能漂移。防漂移的办法只有一个：真机端到端测试必须在发布前跑一遍。

## 四、错误处理

`crates/nexere-core/src/error.rs` 里每个变体都带上下文：

```rust
Timeout { host: String, port: u16 }     // "连接 10.0.3.21:22 超时（15 秒）"
HostKeyMismatch { host, expected, actual }  // 带两个指纹，用户能自己比对
AuthFailed { user, host }               // "deploy@10.0.3.21 认证失败"
```

`Display` 直接是中文人话，外壳层不做二次加工，直接 `to_string()` 丢给前端。这样 CLI 和 GUI 的错误提示天然一致。

**为什么不给用户"是否继续连接"的选项？** 因为出现 `HostKeyMismatch` 时，用户没有办法在 3 秒内判断新指纹是不是攻击者。给一个"继续"按钮，等于给一个"我懒得看，点掉"按钮。安全的默认值是拒绝。

## 五、凭据库的格式

```
偏移  长度   内容
0     4     "NXRE"          魔数
4     1     版本号（当前 1）
5     4     m_cost（KiB）
9     4     t_cost（轮数）
13    4     p_cost（并行度）
17    16    salt
33    12    nonce
45    N     AES-256-GCM 密文（含 16 字节 tag）
```

KDF 参数写在文件头，意味着**将来调高强度不影响老文件**——打开时读头里的参数，用同样的参数派生。

salt 必须复用：改一次 salt，旧文件就永远打不开了。nonce 必须每次换：GCM 的 nonce 重用是灾难性的（直接泄露明文异或值）。

## 六、端口转发怎么工作

```
本地程序 → 127.0.0.1:13389
              ↓
        accept() 得到 TCP 流
              ↓
        SSH channel_open_direct_tcpip("127.0.0.1", 3306)
              ↓ （服务器侧发起连接）
        远端 3306
```

两个方向的搬运是独立的 async 任务：上行 `TCP read → channel.data()`，下行 `channel.wait() → TCP write`。任一侧关闭就结束整个转发。

注意：`target_host` 是**服务器视角**的地址。`127.0.0.1:3306` 指的是"服务器本机的 3306"，不是"你本机的 3306"。这一点和 `ssh -L` 一致，但新手常搞混。

## 七、远程桌面与同步

- **VNC**：自实现 RFB 客户端（3.3/3.7/3.8，None/VNC Auth，Raw/CopyRect/Hextile/ZRLE/Tight（含 TightPNG，不含 JPEG），PNG 帧 + Canvas 渲染），支持缩放/剪贴板/重连/Unicode 与 IME。
- **RDP**：基于 `ironrdp` 的纯 Rust 客户端（NLA/CredSSP、位图与键鼠、文本剪贴板、Windows 下的静态图片 `CF_DIB/CF_DIBV5` 与文件列表 `CF_HDROP` 剪贴板、动态分辨率、`rdpsnd` 音频、会话重连、认证失败/断线内联提示、证书变更确认、分辨率切换/适应/1:1/全屏、窗口失焦释放按键）；独立 TOFU 指纹库 `~/.nexere/rdp_known_hosts.json`（指纹变更在发送凭据前阻断，设置面板可查看并逐条删除）；主机表单提供「RDP 桌面」入口。不需要 FreeRDP 动态库或 `mstsc`。
- **远程协助（直连 / 自建中继）**：新增 `crates/nexere-remote`。被控端在 Windows 上用 GDI `BitBlt` 采集整个虚拟桌面，编码为 PNG 帧（帧率上限可配置，默认 30 fps、最高 60 fps），通过 TCP 发送；控制端收到帧后在独立远程会话窗口（`RemoteSession`）中显示，并把鼠标移动/点击/滚轮/键盘按键作为输入事件发回，被控端用 `SendInput` 注入。握手使用 X25519 临时密钥交换 + HKDF-SHA256 + AES-256-GCM（`aes-gcm`），口令（连接码中的随机段）在加密通道内校验，每次会话或口令错误后自动换码；直连连接码为 `NXR1-` + base64url(`host:port:口令`)；自建中继模式先在自有主机运行 `nexere-relay`（默认 `0.0.0.0:7443`），中继按随机口令配对两个 TCP 连接并双向转发字节流，连接码为 `NXR2-` + base64url(`relay_host:relay_port:token:口令`)，中继无法解密 AES-GCM 会话；均不含账号或公共服务器。协议在帧/输入之外增加系统声音（`MSG_AUDIO`，48 kHz 双声道 16 位 PCM 分块；Windows 被控端用 WASAPI 回环采集、控制端用 waveOut 播放，默认关闭）、纯文本剪贴板（`MSG_CLIPBOARD`，单次 ≤256 KB）与文件传输（`MSG_FILE_OFFER/CHUNK/ACK`，64 KiB 分块、单文件 ≤4 GB，支持同一连接内断点续传 `.nexere-<标识>.part`）；剪贴板通过 `ClipboardState` 轮询并去重，双端可选开启；文件传输由 `files`/`transfer` 模块负责路径清洗、重名处理、进度与失败清理，接收目录默认为下载目录下的 `NexereRemote`。发送端由 `Arc<Mutex<SecureSender>>` 串行化加密发送，避免输入、剪贴板与文件分块并发写乱序。后端 `apps/desktop/src-tauri/src/remote.rs` 提供 `remote_share_start/stop`、`remote_connect/disconnect`、`remote_send_input`、`remote_send_files`、`remote_share_send_files`、`remote_pick_files`、`remote_status` 命令，通过 `remote://share-event` 与 `remote://client-event` 推送状态、PNG 帧（base64）、剪贴板与文件事件；锁库/退出清理时停止共享与连接。该协议支持直连（同局域网或手动端口映射）与自建中继，不含公共 STUN/TURN 穿透、图片/文件剪贴板与多控制端；系统声音仅 Windows 支持且不采集麦克风。
- **还没做**：公共 STUN/TURN 自动穿透、移动端、插件机制——见 `ROADMAP.md` 的后续版本与 v1.0。
- **同步**：`SyncSection` 支持 WebDAV、自建 S3（路径风格 SigV4）与本地文件夹三种存储（上传/恢复 `.kvault` 加密备份）；前端按 `syncProvider` 分派到 `sync_push` / `sync_s3_push` / `sync_folder_push` 等命令，尚未抽象成 Rust trait，也绝不内置官方服务器。

## 八、界面层与发布要点

- **本地终端**：`apps/desktop/src-tauri/src/local_shell.rs` 在 Windows 下用系统 ConPTY（`CreatePseudoConsole` + `STARTUPINFOEXW` 属性列表）启动 `powershell.exe -NoLogo`；会话 id 由前端 `local_shell_open` 创建，输入/缩放/关闭分别走 `ssh_write` / `ssh_resize` / `ssh_close` 对本地会话表的转发，输出复用 `ssh://data/{sid}` 事件并把启动阶段的输出先写入 backlog；前端以虚拟主机 `__local__` 复用 TerminalView。
- **终端标签常驻**：标签切换只隐藏、不卸载（非激活面板 `display:none`），保留 xterm 缓冲区、VNC/RDP 画面与文件面板状态；断线/失败内联在终端内，带重连按钮。
- **文件面板路径栏**：`FileBrowser` 每个窗格的标题区为两行：第一行放新建、收藏、过滤、搜索与视图切换；第二行是独立的全宽 `PathBar`，路径按分段渲染为面包屑（支持远端 POSIX、本地 Windows 盘符与相对路径），长路径横向滚动；点击前段跳转，点击当前段或铅笔按钮切换为宽输入框（聚焦高亮、回车提交、Esc 取消）。
- **文件面板拖拽**：栏间拖拽用指针事件与命中测试实现（Windows 上 Tauri 原生拖放会接管 HTML5 DnD），拖已选条目可整批传到对侧；系统资源管理器拖入由 `onSystemDrag` 处理，标签常驻且隐藏标签不响应，上传目标与刷新都取当前远端目录，松手后停留在当前目录。全局拦截拖入文件的 WebView 默认导航，避免界面跳回初始目录。
- **终端滚动条**：xterm 原生 viewport 滚动条隐藏，右侧自绘 6px 常显拇指（拖动/点击轨道），与缓冲区滚动同步；工具栏保留「回到最新输出」。
- **远程协助面板与独立会话窗口**：`RemoteView` 由侧栏「远程协助」入口打开，只负责共享卡片（勾选控制/剪贴板、帧率上限、自建中继地址、发送文件/文件夹与列表）与连接卡片（粘贴连接码、剪贴板同步、发送文件/文件夹与列表、连接状态）；连接后由 `remoteWindow.ts` 打开固定 label `remote-session` 的独立 `WebviewWindow`（`RemoteSession`，默认约显示器 92%×90%、最低 960×600、允许系统拖放），工具栏提供适应窗口/100%/150% 缩放、全屏、文件发送与「断开并关闭」，关闭窗口自动断开并清理 `Controller`。`remoteShared.tsx` 提供事件类型、图标、文件列表与拖拽辅助；`RemoteView` 卸载时停止共享并清理共享监听，不主动断开独立会话窗口；事件监听在 effect 中成对释放（含 await 期间卸载的竞态保护）；文件可通过按钮或拖拽发送（Tauri 系统拖放按指针坐标路由到会话窗口/共享卡片，演示模式用自定义事件模拟）。演示模式显示占位画面并模拟文件进度，不发起真实采集/连接或写文件。
- **命令与外观同步**：`remoteWindow.ts` 通过 `core:webview:allow-create-webview-window` 创建会话窗口；`theme.ts` 的 `applyTheme` 在 Tauri 下调用 `getCurrentWindow().setTheme()` 同步原生标题栏，主窗口改外观后广播 `nexere://appearance`，会话窗口监听后同步主题、强调色与语言；`styles.css` 用 `color-scheme` 与 `select option` 变量让原生下拉菜单跟随亮/暗主题。
- **标签栏**：多标签横向滚动 + 当前标签 `scrollIntoView`；右键菜单关闭其他/全部；右侧会话地址可截断，不挤掉「演示模式」/主题/设置；「＋」按钮为当前主机多开终端（自动编号，关闭后重排；串口/无终端主机禁用）。
- **四格分屏**：标签栏「四格分屏」按钮把工作区切换为 2×2 网格；`layout` 为 4 个 `WorkTab.key` 的数组并持久化到 `nexere.layout.v1`，空格可接受点击或拖入的任意标签（可跨主机/类型），拖动分屏标题栏交换位置，关闭标签会清理对应槽位。四格内拖动使用指针事件与 `data-slot` 命中测试（Windows 上 Tauri 会接管原生 HTML5 拖放，不能用 DragEvent）。左右分屏仍由终端标签内部 `openSplit` 创建第二条同主机会话。
- **单实例**：`apps/desktop/src-tauri/src/single_instance.rs` 在启动最早阶段获取实例锁；Windows 用命名互斥量 + 命名事件判断/唤起已有窗口（`FindWindowW` 回退），Unix 用本地 socket；已有实例收到信号后恢复并置前主窗口。
- **双语**：`ui/src/i18n.ts` 的 `t()` 覆盖设置、标签、协议、分类、主题/语言下拉、运维台/应用市场/RDP/VNC 动态文案及右键菜单、多选批量、下载/剪贴板提示；语言存储为 `zh`/`en`/`auto`，切换即时生效。
- **DSH 检测**（`apps/desktop/src-tauri/src/market.rs`）：`command -v dsh` + 常见安装路径（`~/.npm-global/bin`、`~/.local/bin`、`/usr/local/bin`、`npm prefix -g`、nvm 各版本 bin 等）+ `dsh web` 进程 + `127.0.0.1:3080` 监听；运行中或端口可达即「已安装且运行中」，已安装/运行中可「打开」；检测/安装后自动刷新；Node 24.9+；运行中可「停止」。启动脚本以 `--no-open` 启动，并通过远端 Node 对日志中最后一个 `?token=` 地址发起 `fetch(..., {redirect: "manual"})`，仅当当前服务返回 303 时认为该地址有效；有效则复用现有进程，失效/缺失 token 且旧进程可停止时重启 dsh，最多轮询 20 秒取得新的有效地址；超时、无法停止或未安装时返回明确的非零退出码。
- **演示模式**：`ui` 的 `mock` 层在无 Tauri 环境（如 `vite preview`）下提供模拟主机/终端/文件/运维/应用市场数据（含本地 `~/Downloads`、市场运行态与停止），用于演示与截图；RDP 截图为演示模式占位画面。
- **录制保存**：`TerminalView` 生成 `.cast` 后经 `local_save_text` 写到用户目录（`~/nexere-session-<时间>.cast`，展开 `~`；Windows 上先备份原文件再替换，失败时恢复备份）。
- **应用内右键菜单**：终端区、文件/目录条目、文件区空白、侧栏主机四类自绘菜单；全局屏蔽 WebView 默认菜单，可编辑输入框保留系统粘贴菜单；菜单项只调用与按钮同源的受控命令。
- **系统剪贴板**：后端 `clipboard_read` / `clipboard_write`（arboard）；前端 `clipboard.ts` 优先系统剪贴板、失败回退浏览器 API，空剪贴板/失败明确提示；与延迟清除守卫共用同一写入口。
- **下载落点**：本地窗格默认 `~/Downloads`（不存在自动建、失败回退 home）；下载落到本地窗格当前目录；传输条显示 `→ ~/Downloads/文件名` 与「打开文件夹」（`local_reveal`）；同名文件在单文件与目录传输中均按冲突策略（跳过/覆盖/保留两者，默认跳过）处理。
- **侧栏多选与批量**：`Sidebar` 维护选择集（`Ctrl`/`Meta` 点选、`Shift` 范围选、标题栏「多选」开关）；批量执行交由 `App` 关市场 → 开运维台「批量执行」并预选主机；批量删除一次确认、关闭相关标签、逐台删除并汇总失败。
- **应用市场打开/停止**：`market_launch` 打开 WebviewWindow 并记录；DSH 以 `--no-open` 启动，启动脚本从 `~/.nexere/dsh.log` 验证并取出可换取登录 Cookie 的实际监听端口与 `?token=`，前端/后端据此拼本地转发 URL；`market_stop` 停服务并关闭其窗口/隧道；`market_close` 只关本地转发；打开失败清理隧道；应用市场窗口设置 `dragDropEnabled: false`，使页面内 HTML5 文件拖放（如 DSH 上传）不被原生拖放接管。
- **窄窗口适配**：`.filebrowser` 作为查询容器，宽度不足 800px 时隐藏预览列与预览切换按钮，释放双栏文件列表空间；侧栏品牌区在窄宽度下截断副标题并保持单行；设置弹窗支持 Esc 关闭。
- **性能条与缩放**：状态栏保留连接数 / 尺寸 / CPU / MEM / NET + 迷你曲线；窄屏与 1152 / 960 宽（模拟 125% / 150%）下优先隐藏曲线、尺寸等次要项，CPU / MEM / NET 数值不消失、不重叠；监控大图保留完整曲线。
- **对比度**：筛选胶囊 `.chip.on` 实心强调色底 + 白字；亮/暗主题其余低对比项统一修正。
- **检查更新与一键覆盖更新**：`apps/desktop/src-tauri/src/pro.rs` 的 `check_update` 请求 `https://api.github.com/repos/{repo}/releases/latest`（`User-Agent: Nexere-Desktop`、12 秒超时、客户端直连无中转）；默认仓库 `cookiesky01/Nexere`，空配置回退默认、旧默认 `nexere-ssh/nexere` 自动迁移。`resolve_setup_asset` 在 Release 资产中选择 `Nexere_<版本>_x64-setup.exe`，从资产 digest、同名 `.sha256` 或 `SHA256SUMS.txt` 解析 SHA-256；缺任何一项则 `can_auto_update=false`，前端只显示手动入口。`installed` 由 `installed_exe_path()` 读取注册表 `HKCU\Software\Nexere` 的 `InstallDir` 判定（回退 `%LOCALAPPDATA%\Programs\Nexere`）。应用启动后、以及解锁打开主界面时自动查询一次并显示顶部更新条（稍后 / 忽略此版本），也可手动检查；便携版 `apply_update` 直接拒绝并提示到发布页下载便携包。用户点击「下载并安装更新」调用 `apply_update`：重新查询 Release → 下载安装包到 `%LOCALAPPDATA%\Nexere\updates`（流式写入 `.part`，通过 `update://progress` 上报 checking/downloading/verifying/installing）→ 校验大小与 SHA-256 → 以 `/S` 静默启动 NSIS 安装程序并设置 `NEXERE_AUTO_UPDATE=1` → 退出本进程。`installer/nexere.nsi` 在自动更新模式下等待旧 `Nexere.exe` 退出（最多 30 秒）后覆盖安装，并在安装成功后重启 Nexere；数据目录 `~/.nexere` 保留。仅执行用户主动触发的下载与安装，不做后台定时检查或静默升级，不做代码签名校验；便携版不会自动安装，只提示手动下载。顶部更新条与 `ui/src/components/ProPanels.tsx` 的「设置 → 版本」共用同一套接口：顶部提供「下载并安装更新 / 稍后 / 忽略此版本」（忽略的版本记在 `nexere.update.skipped`），设置页保留「前往下载页」、更新摘要与「手动更新（百度网盘，提取码 2026）」入口；演示模式 `?update=1` 模拟发现新版本，`?portable=1` 模拟便携版提示，默认演示模式当前=最新=0.10.0。`update_repo_defaults_to_project` 覆盖默认仓库/迁移。
- **发布与公开边界**：`.github/workflows/release.yml` 在维护者确认后手动推送的 `v*` tag 上构建并创建**非 draft** Release（`GITHUB_TOKEN`、`make_latest`；`workflow_dispatch` 仅构建/上传 artifact，选中 tag ref 才发布）；`build.yml` 仅手动试编译；`ci.yml` 只做校验。公开仓库不包含内部验证记录、归档材料、设计稿、本地脚本与 `dist/`、`target/` 等内部/本机产物；文档站由 `docs/index.md` + `mkdocs.yml` + `.readthedocs.yaml` 发布到 Read the Docs，公开文档互链用同目录相对路径，仓库/Releases/RTD 用完整 URL。