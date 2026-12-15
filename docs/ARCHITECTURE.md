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

- **VNC**：自实现 RFB 客户端（3.3/3.7/3.8，None/VNC Auth，Raw/CopyRect/Hextile，PNG 帧 + Canvas 渲染），支持缩放/剪贴板/重连/Unicode 与 IME。ZRLE/Tight 仍未实现。
- **RDP**：基于 `ironrdp` 的纯 Rust 客户端（NLA/CredSSP、位图与键鼠、文本剪贴板、动态分辨率、`rdpsnd` 音频、会话重连、认证失败/断线内联提示、证书变更确认、分辨率切换/适应/1:1/全屏、窗口失焦释放按键）；独立 TOFU 指纹库 `~/.nexere/rdp_known_hosts.json`（指纹变更在发送凭据前阻断）；主机表单提供「RDP 桌面」入口。不需要 FreeRDP 动态库或 `mstsc`。
- **还没做**：被控端（屏幕共享 + 输入注入）、移动端、插件机制、RDP 多屏、RDP 图片/文件剪贴板、VNC ZRLE/Tight、X11 转发——见 `ROADMAP.md` 的 v0.10 / v1.0。
- **同步**：WebDAV 加密同步已可用（`SyncSection` 上传/恢复 `.kvault`）；`SyncProvider` 目前只是规划中的可插拔接口，尚未抽象成 trait，也绝不内置官方服务器。

## 八、界面层与发布要点

- **终端标签常驻**：标签切换只隐藏、不卸载（非激活面板 `display:none`），保留 xterm 缓冲区、VNC/RDP 画面与文件面板状态；断线/失败内联在终端内，带重连按钮。
- **文件面板路径栏**：`FileBrowser` 每个窗格的标题区为两行：第一行放新建、收藏、过滤、搜索与视图切换；第二行是独立的全宽 `PathBar`，路径按分段渲染为面包屑（支持远端 POSIX、本地 Windows 盘符与相对路径），长路径横向滚动；点击前段跳转，点击当前段或铅笔按钮切换为宽输入框（聚焦高亮、回车提交、Esc 取消）。
- **文件面板拖拽**：栏间拖拽用指针事件与命中测试实现（Windows 上 Tauri 原生拖放会接管 HTML5 DnD），拖已选条目可整批传到对侧；系统资源管理器拖入由 `onSystemDrag` 处理，标签常驻且隐藏标签不响应，上传目标与刷新都取当前远端目录，松手后停留在当前目录。全局拦截拖入文件的 WebView 默认导航，避免界面跳回初始目录。
- **终端滚动条**：xterm 原生 viewport 滚动条隐藏，右侧自绘 6px 常显拇指（拖动/点击轨道），与缓冲区滚动同步；工具栏保留「回到最新输出」。
- **标签栏**：多标签横向滚动 + 当前标签 `scrollIntoView`；右键菜单关闭其他/全部；右侧会话地址可截断，不挤掉「演示模式」/主题/设置。
- **双语**：`ui/src/i18n.ts` 的 `t()` 覆盖设置、标签、协议、分类、主题/语言下拉、运维台/应用市场/RDP/VNC 动态文案及右键菜单、多选批量、下载/剪贴板提示；语言存储为 `zh`/`en`/`auto`，切换即时生效。
- **DSH 检测**（`apps/desktop/src-tauri/src/market.rs`）：`command -v dsh` + 常见安装路径（`~/.npm-global/bin`、`~/.local/bin`、`/usr/local/bin`、`npm prefix -g`、nvm 各版本 bin 等）+ `dsh web` 进程 + `127.0.0.1:3080` 监听；运行中或端口可达即「已安装且运行中」，已安装/运行中可「打开」；检测/安装后自动刷新；Node 24.9+；运行中可「停止」。启动脚本以 `--no-open` 启动，并通过远端 Node 对日志中最后一个 `?token=` 地址发起 `fetch(..., {redirect: "manual"})`，仅当当前服务返回 303 时认为该地址有效；有效则复用现有进程，失效/缺失 token 且旧进程可停止时重启 dsh，最多轮询 20 秒取得新的有效地址；超时、无法停止或未安装时返回明确的非零退出码。
- **演示模式**：`ui` 的 `mock` 层在无 Tauri 环境（如 `vite preview`）下提供模拟主机/终端/文件/运维/应用市场数据（含本地 `~/Downloads`、市场运行态与停止），用于演示与截图；RDP 截图为演示模式占位画面。
- **录制保存**：`TerminalView` 生成 `.cast` 后经 `local_save_text` 写到用户目录（`~/nexere-session-<时间>.cast`，展开 `~`，Windows rename 覆盖安全）。
- **应用内右键菜单**：终端区、文件/目录条目、文件区空白、侧栏主机四类自绘菜单；全局屏蔽 WebView 默认菜单，可编辑输入框保留系统粘贴菜单；菜单项只调用与按钮同源的受控命令。
- **系统剪贴板**：后端 `clipboard_read` / `clipboard_write`（arboard）；前端 `clipboard.ts` 优先系统剪贴板、失败回退浏览器 API，空剪贴板/失败明确提示；与延迟清除守卫共用同一写入口。
- **下载落点**：本地窗格默认 `~/Downloads`（不存在自动建、失败回退 home）；下载落到本地窗格当前目录；传输条显示 `→ ~/Downloads/文件名` 与「打开文件夹」（`local_reveal`）；同名直接覆盖。
- **侧栏多选与批量**：`Sidebar` 维护选择集（`Ctrl`/`Meta` 点选、`Shift` 范围选、标题栏「多选」开关）；批量执行交由 `App` 关市场 → 开运维台「批量执行」并预选主机；批量删除一次确认、关闭相关标签、逐台删除并汇总失败。
- **应用市场打开/停止**：`market_launch` 打开 WebviewWindow 并记录；DSH 以 `--no-open` 启动，启动脚本从 `~/.nexere/dsh.log` 验证并取出可换取登录 Cookie 的实际监听端口与 `?token=`，前端/后端据此拼本地转发 URL；`market_stop` 停服务并关闭其窗口/隧道；`market_close` 只关本地转发；打开失败清理隧道。
- **性能条与缩放**：状态栏保留连接数 / 尺寸 / CPU / MEM / NET + 迷你曲线；窄屏与 1152 / 960 宽（模拟 125% / 150%）下优先隐藏曲线、尺寸等次要项，CPU / MEM / NET 数值不消失、不重叠；监控大图保留完整曲线。
- **对比度**：筛选胶囊 `.chip.on` 实心强调色底 + 白字；亮/暗主题其余低对比项统一修正。
- **检查更新**：`apps/desktop/src-tauri/src/pro.rs` 的 `check_update` 请求 `https://api.github.com/repos/{repo}/releases/latest`（`User-Agent: Nexere-Desktop`、12 秒超时、客户端直连无中转）；默认仓库 `cookiesky01/Nexere`，空配置回退默认、旧默认 `nexere-ssh/nexere` 自动迁移（用户自填的其他仓库保留）。`ui/src/components/ProPanels.tsx` 的「设置 → 版本」只比较版本并给「前往下载页」/更新摘要，不自动下载、不自动安装、不做签名校验；始终保留默认仓库说明与「手动更新（百度网盘，提取码 2026）」入口；演示模式下当前=最新=0.9.4 显示「已是最新版本 0.9.4」。`update_repo_defaults_to_project` 覆盖默认仓库/迁移。
- **发布与公开边界**：`.github/workflows/release.yml` 在维护者确认后手动推送的 `v*` tag 上构建并创建**非 draft** Release（`GITHUB_TOKEN`、`make_latest`；`workflow_dispatch` 仅构建/上传 artifact，选中 tag ref 才发布）；`build.yml` 仅手动试编译；`ci.yml` 只做校验。公开仓库不包含内部验证记录、归档材料、设计稿、本地脚本与 `dist/`、`target/` 等内部/本机产物；文档站由 `docs/index.md` + `mkdocs.yml` + `.readthedocs.yaml` 发布到 Read the Docs，公开文档互链用同目录相对路径，仓库/Releases/RTD 用完整 URL。