# 路线图

原则：**先把一条链路做扎实，再横向铺功能。**

v0.1 做的是"SSH + SFTP + 凭据库这条主链路挑不出毛病"，v0.2 把远程运维常用的协议和交互一次补齐，v0.3 全部花在"用起来像不像一个成熟工具"上，v0.4 收掉"接新机器还要手敲"和"日常多点三下"的摩擦，v0.5–v0.7 补齐远程桌面、串口、运维工具台与多端，v0.8 收品牌与交付（换名 + 全量体检 + 安装包），v0.9.0 收安全与稳定性（RDP TOFU、CSP、XSS、剪贴板、重连与生命周期），v0.9.1 收界面与交互（标签栏/滚动条/返回终端/亮色/双语/DSH/RDP 入口），v0.9.2 收交互与可用性（右键菜单/系统剪贴板/下载落点/多选批量/市场停止/性能条缩放/对比度/RDP 内联重连），v0.9.3 收开源发布与更新通道（公开仓库/AGPL/RTD 文档站/检查更新与百度网盘手动更新/CI 发布与隐私清理）。

当前版本：**v0.9.3**（0.9.3，2026-12-15）。下面的勾选状态以当前源码与构建产物为准，不再沿用旧版本预告。

## v0.1 —— 能用的最小内核（已完成）

- [x] SSH 连接：密码 / 私钥认证，15s 超时，TCP nodelay
- [x] 主机指纹 TOFU 校验（认证之前比对）
- [x] 交互式 shell：PTY、窗口缩放、读写并发
- [x] 一次性命令执行（exec），返回 stdout / stderr / exit code
- [x] SFTP：目录列表、读写、mkdir、删除、重命名
- [x] 文件传输：64KB 流式 + 进度回调
- [x] 本地端口转发（`-L`）
- [x] 加密凭据库：Argon2id + AES-256-GCM，原子写
- [x] 整目录递归传输（`walk` 枚举 → 逐文件 → 进度聚合），含同名冲突策略（跳过/覆盖/保留两者）
- [x] 系统级拖入（资源管理器 / Finder 拖文件进窗口即上传）
- [x] 双栏文件管理：本机 + 远端、拖拽、右键菜单、记住目录
- [x] CLI：hosts / exec / sh / ls / get / put / put-tree / get-tree / forward
- [x] 桌面端 Tauri 2 壳
- [x] Web UI：终端面板、文件面板、主机侧栏、搜索
- [x] 单元测试 + 真实 sshd 端到端验证

## v0.2 —— 补全"运维日常"（已完成）

- [x] **VNC 远程桌面**：自实现 RFB 客户端（3.3/3.7/3.8），None / VNC Auth，Raw / CopyRect / Hextile，PNG 帧 + Canvas 渲染，键鼠映射
- [x] **FTP / FTPS**：明文与显式 TLS，兼容 Unix / IIS 两种 LIST 格式
- [x] **跳板机（ProxyJump）**：SSH 级联，支持链式多级，真实双 sshd 验证通过
- [x] **多标签会话**：终端 / 文件 / 桌面各自一个标签，Ctrl+W 关闭
- [x] **文件视图切换**：详细信息 / 大图标 / 列表，选择持久化
- [x] **预览面板**：文本语法高亮、图片、二进制识别，支持直接在面板里改远端文本
- [x] **语法高亮引擎**：零依赖单趟扫描，12 种语言
- [x] **自托管字体**：Inter + JetBrains Mono（SIL OFL），仅 latin 子集 87KB

## v0.3 —— 精修：让它像个成熟工具（已完成）

- [x] **语法高亮引擎重写**：单趟扫描 + 专用扫描器，扩到 20+ 语言（Go / Java / C / TOML / ENV / nginx / log / diff）
- [x] **Markdown 围栏代码块按语言高亮**，认别名（bash→shell、yml→yaml、golang→go…）
- [x] **预览面板增强**：语言徽章、行数 / 字节、自动换行、复制全文、编辑态高亮叠层 + 滚动同步
- [x] **命令面板**（`Ctrl K`）+ **快捷键速查**（`?`）+ `Ctrl L` 立即锁库
- [x] **文件多选与批量**：Ctrl / Shift 选择，批量传输、批量删除
- [x] **目录过滤**：每栏独立过滤框，Esc 清空，空结果单独提示
- [x] **强调色主题**：五套强调色，主按钮 / 选中态 / 焦点边框联动
- [x] **侧栏协议徽章**：按协议区分图标与底色，跳板机标"经 xxx"
- [x] **标签右键菜单**：关闭其他 / 关闭全部
- [x] 传输条清理、大图标文件名省略、两栏视图独立、预览尺寸以列表为准

## v0.4 —— 收掉摩擦（已完成）

- [x] **`~/.ssh/config` 导入**：多别名、`Host *` 默认值、`IdentityFile` 展开、`ProxyJump` 串链，`Include` / `Match` / 通配 Host 跳过并说明；CLI 也有 `hosts import-config`
- [x] **VNC 剪贴板双向**：`ServerCutText` 接收、`ClientCutText` 发送，`Ctrl V` 直通
- [x] **VNC 缩放**：适应 / 1:1 / 全屏（Esc 退出）
- [x] **侧栏收起**：60px 只留协议图标，状态持久化
- [x] **三栏可调宽**：本机 / 远端 / 预览三条分界可拖，双击复位，宽度持久化
- [x] **修桌面端编译**：跨模块命令可见性、缺失的 `use`、`import_ssh_config` 真实实现

## v0.5 —— 把"远程桌面"补完（已完成）

- [x] **RDP**：基于 `ironrdp`，NLA 认证、画面与键鼠、文本剪贴板已通（0.7.1）
- [x] **RDP 动态分辨率**：Display Control 通道，预设 + 跟随窗口
- [x] **RDP 声音**：`rdpsnd` + `cpal`，48 kHz / 16 bit，无设备时静音降级
- [x] **VNC 编码**：Raw / CopyRect / Hextile；ZRLE / Tight 仍未做
- [x] **连接测试**：按协议探测（SSH / VNC / RDP / FTP / Telnet / 串口），0.9 落地
- [x] **密钥管理**：界面生成 ed25519 / rsa、推送公钥、导出公钥
- [x] **断线重连**：终端内联错误 + 重连；VNC / RDP 视图内重连（0.9 收口）
- [x] **分屏布局**：同一主机左右分屏（非四格）
- [x] **批量执行**：多选主机并发跑一条命令，逐台回显
- [x] **会话录制与回放**：asciinema v2（`.cast`）
- [x] **命令片段**：内置 + 自定义
- [x] **主题**：深色 / 浅色 + 五套强调色；高对比度未做
- [x] **Markdown 渲染视图**：自研渲染器 + 内嵌高亮（0.9 补 XSS 修复与安全白名单）

> 仍留在"以后"的项：RDP 多屏、VNC ZRLE/Tight、传输续传、四格分屏、高对比度主题——见 v0.10。

## v0.7（已完成）

终端 ZMODEM 接收、目录跟随、左右分屏、实时指标曲线、审计留痕、危险命令拦截、
远端递归检索、归档与属性、路径收藏、AI 命令助手、WebDAV 加密同步、版本检查。

- [x] ZMODEM：远端 `sz` 下载（接收）；上传（对端 `rz`）仍未接入
- [x] 目录跟随（OSC 7）、实时指标、审计留痕、危险命令拦截、远端递归检索、归档/属性、路径收藏、AI 助手、WebDAV 同步、版本检查

## v0.7.1 — v0.7.3（已完成）

RDP 剪贴板（文本）、RDP 动态分辨率、**RDP 音频播放**、SSH Agent 转发、
**串口会话**、三平台 CI 工作流。这一段的共同点是"把协议补齐到能干活"，而不是加新面板。

- [x] RDP 文本剪贴板、动态分辨率、音频
- [x] SSH Agent 转发（仅 Unix socket；Windows 命名管道未接）
- [x] 串口会话（枚举、8N1 可调、会话内改速、UTF-8 流式）
- [x] CI 工作流（`ci.yml` 校验；`release.yml` 仅 Windows 发布；`build.yml` 手动试编译三平台 Tauri bundle）

## v0.8 —— 换名与交付（已完成）

原计划"RDP 多屏 / X11 / RDP 图片文件剪贴板 / 自动更新 / Android / 连接诊断"未在 0.8 交付，全部顺延（见 v0.10）。0.8 实际做的是：

- [x] 品牌换名 Kestrel / Goshawk → **Nexere**（crate、命令、bundle id、数据目录 `~/.nexere`、凭据库 `.nxr` / magic `NXRE`，兼容旧数据）
- [x] 全量自检与修复（RDP 扫描码表、锁库彻底性、ZMODEM 元数据、Telnet 端口 0、vault 测试编译、clippy 9 处）
- [x] 修 `tauri build` 路径错误与 release 白屏（`custom-protocol` feature）
- [x] 界面版本号改为从 `ui/package.json` 读取（不再硬编码）
- [x] 主密码强度校验（≥ 8 位，空/纯空白拒绝）
- [x] 手写 NSIS 安装包（per-user、免管理员、WebView2 检测）+ 免安装 zip
- [x] 清理旧品牌截图与文档口径（0.8 起持续）

## v0.9 —— 安全与稳定性收口（已完成，2026-12-15）

- [x] **RDP TOFU**：首次连接记录 SHA-256 指纹；指纹变化在发送凭据前中止，弹窗对比"已记录 / 当前"，需显式"信任新指纹并重连"才会更新记录；重连时重新走校验
- [x] **按协议连接测试**：`host_test` 按协议探测（SSH/SFTP、VNC、RDP、FTP/FTPS、Telnet、串口），失败原因给到协议层
- [x] **Markdown / HTML 预览 XSS 修复**：`safeUrl` 白名单（拒绝 `javascript:` 及控制字符，图片仅 `data:image/*;base64`），链接与图片统一走安全路径；外部链接统一经系统浏览器打开；HTML 预览使用 `sandbox=""` 的 iframe + `srcDoc`（禁脚本/表单/同源）
- [x] **CSP**：`tauri.conf.json` 落地 `app.security.csp` 与 `devCsp`（生产 `script-src 'self'`、`connect-src 'self' ipc: http://ipc.localhost`、`frame-src 'none'`、`object-src 'none'`、`base-uri 'self'`、`form-action 'none'`；`img-src` 放行自源/`asset:`/`data:`/`blob:` 与远程 `http/https` 图片——远程图片是有意保留的 Markdown 预览能力，脚本仍被 `script-src 'self'` 阻断；dev 额外放行 Vite HMR 与内联/求值）
- [x] **统一剪贴板延迟清除**：`copyText` / `armClipboardClear` 统一入口，连续复制及 VNC / RDP 远端剪贴板写入都从最后一次重新计时；`ClipboardGuard` 监听 copy 事件
- [x] **终端**：标签常驻不卸载（切换仅隐藏，保留滚动历史 / 远端画面 / 文件面板状态）；连接失败 / 断线在终端内联显示原因 + 重连按钮，点击失败标签即重连；分屏会话生命周期修复（关主标签 / 主会话退出同步清理）
- [x] **VNC**：重连（run 令牌递增并关闭旧会话）、Unicode 按键、IME 提交、尺寸自适应、`ServerCutText` 走统一剪贴板守卫
- [x] **RDP**：握手 10s 读超时；重连；动态尺寸（跟随窗口 / 原始尺寸，最小 640×480、偶数对齐）；证书确认 / 指纹变更 / 断线重连共用会话重建
- [x] **Preview**：切换文件 / 退出编辑前的未保存改动确认
- [x] **密码与口令不进 WebView**：`list_hosts` 对密码 / 私钥口令脱敏（含跳板机递归）；空值保存 / 测试由后端按主机 id 从凭据库补回
- [x] **图片预览识别修复**：先按文件头 magic 判 PNG/JPEG/GIF/BMP/WebP，再判 NUL / 控制字符
- [x] **vault_import 重置**：导入后清空内存旧库并关闭 SSH/SFTP/VNC/RDP/FTP/串口/Telnet 全部会话（与锁库同一套清理）
- [x] **known_hosts 损坏保护**：解析失败不再当首次运行；备份 `.corrupt-<秒级时间戳>` 并拒绝连接 / 停止自动记录新指纹
- [x] **ZMODEM**：帧格式按 lrzsz 重写（ZPAD/ZDLE、14 位十六进制头、类型与位置小端、CRC16、二进制头、ZFILE 名称转义），附 6 项线格式单测；核心层 `Sender` 状态机有单测与回环，终端侧只接接收（远端 `sz` 下载），上传（对端 `rz`）仍未接入
- [x] **ssh_push_key 加固**：`authorized_keys` 先写临时文件再 rename，按密钥 blob 去重（不因注释/选项重复追加），保留既有内容与权限
- [x] **Pro live_metrics 解析修复**；**a11y 基础项**；**i18n 缺键补齐**（中英双语）
- [x] **构建与交付**：`installer/build-portable.ps1`（便携包 + SHA256SUMS + `.sha256`）、`installer/build-installer.ps1`（NSIS 安装包）、`installer/common.ps1`（版本 8 处 / 文档 / 产物新鲜度 / PE 版本 / zip 自检）；CI 增加 `docs` job（`Assert-VersionConsistency` + `Assert-DocsSync`）；NSIS 脚本改为按脚本目录定位，不再依赖当前工作目录
- [x] **文档与产物同步**：README / CHANGELOG / FEATURES / ROADMAP / BUG-REVIEW / ARCHITECTURE / CONTRIBUTING / installer README / 使用说明 / 截图全部对齐 0.9.0；`docs/screenshots/` 22 张重拍（`real-run.png` → `split.png`，RDP 为演示模式占位）；内部留档重出 Nexere 版软著 PDF，旧 Kestrel 版归入内部归档

## v0.9.1 —— 界面与交互打磨（已完成，2026-12-15）

- [x] **标签栏**：多标签溢出/裁切修复；标签栏横向滚动（滚轮/拖动）；切换/新建标签时当前标签自动滚入视野；右键关闭其他/全部保留
- [x] **终端滚动条**：常显自绘滚动条（右侧 6px 拇指，可拖动/点击轨道），不依赖系统 overlay 滚动条；工具栏「回到最新输出」配合跳回底部
- [x] **返回终端**：运维工具台、应用市场新增顶部/右下角「返回终端」；点任意标签或侧栏主机自动关闭浮层
- [x] **亮色主题**：设置、AI、同步、Pro/更新面板输入框与下拉恢复浅色
- [x] **中英双语补全**：设置、标签栏、协议名、市场分类、主题/语言下拉、RDP/VNC/运维台/应用市场动态文案全部走 `t()`（EN 581 key、缺键 0）；个别历史硬编码文案仍可能残留中文
- [x] **DSH 检测与打开**：`command -v` + 常见安装路径（`~/.npm-global/bin`、`~/.local/bin`、`~/.volta/bin`、`~/.yarn/bin`、`~/.bun/bin`、`/usr/local/bin`、`/opt/homebrew/bin`、`npm prefix -g`、nvm 各版本 bin）+ `dsh web` 进程 + `127.0.0.1:3080` 监听；运行中或端口可达即「已安装且运行中」（dsh 不在 PATH 亦可）；卡片显示「运行中/已安装/未安装」，已安装/运行中按钮为「打开」；检测/安装后自动刷新；修复 `pgrep -f 'dsh web'` 误命中探测脚本自身导致恒为运行中；Node.js 要求统一 24.9+
- [x] **RDP 桌面入口**：新增/编辑主机协议可选「RDP 桌面」（默认 3389）；隐藏私钥/跳板/Agent，只留用户名/密码，提示域账号 `DOMAIN\user`
- [x] **远程桌面修复**：TOFU 指纹确认/变更阻断与重连一致；VNC/RDP 重连、尺寸自适应、Unicode 按键/IME、文本剪贴板与统一剪贴板守卫
- [x] **录制与版本号**：终端 `.cast` 保存到用户目录（`~/nexere-session-<时间>.cast`），修复 `~` 展开与 Windows 覆盖保存；Pro/更新面板当前版本改用 `APP_VERSION`（不再显示 0.7.0）
- [x] **文档与交付**：新增 `docs/USER-GUIDE.md` 图文指南（进便携包，`使用说明.txt`/README 有入口）；`docs/screenshots/` 25 张重拍/新增（`light-settings.png`、`tabs.png`、`scrollbar.png`）；README/CHANGELOG/FEATURES/ROADMAP/BUG-REVIEW/ARCHITECTURE/CONTRIBUTING/installer README/使用说明/软著材料同步 0.9.1

## v0.9.2 —— 交互与可用性（已完成，2026-12-15）

- [x] **右键菜单体系**：终端区（复制 / 粘贴 / 全选 / 清屏 / 搜索 / 回到最新输出）、文件/目录条目（沿用现有菜单并统一“粘贴”）、文件区空白（粘贴 / 新建文件夹 / 刷新 / 回到根目录）、侧栏主机（沿用现有 + 多选/批量）；其它空白区不弹原生菜单，可编辑输入框保留系统粘贴菜单；全局屏蔽 WebView 默认菜单
- [x] **下载落点**：本地窗格默认打开 `~/Downloads`（不存在自动创建、失败回退 home）；下载落到本地窗格当前目录；传输条显示 `→ ~/Downloads/文件名` 与「打开文件夹」（`local_reveal`）；同名文件直接覆盖
- [x] **系统剪贴板**：后端 `clipboard_read` / `clipboard_write`（arboard）；终端与文件面板复制/粘贴优先系统剪贴板，失败回退并提示；空剪贴板提示“剪贴板为空”，复制/粘贴失败不静默；跨窗格、本机、远端、FTP 一致
- [x] **侧栏多选与批量**：标题栏「多选」开关；`Ctrl`/`Meta` 点选、`Shift` 范围选；批量条“已选 N 台 / 批量执行 / 删除 / 取消”；批量执行 = 关闭应用市场并打开运维台「批量执行」且预选主机；批量删除 = 一次确认、关闭相关标签、逐台删除、失败汇总
- [x] **应用市场停止与 DSH 打开**：运行中卡片/详情「停止」（停服务并关闭该应用打开的窗口/隧道，停止后刷新探测）；「打开」改 WebviewWindow 并记录；DSH 以 `--no-open` 启动，从 `~/.nexere/dsh.log` 解析实际端口与 `?token=` 拼本地转发 URL；打开失败清理隧道；`market_close` 只关本地转发；窗口 X 可关
- [x] **性能条与缩放**：状态栏保留连接数 / 尺寸 / CPU / MEM / NET + 迷你曲线；窄屏与 125% / 150% 缩放下优先隐藏曲线、尺寸等次要项，CPU / MEM / NET 数值不消失、不重叠；监控大图保留完整曲线
- [x] **对比度**：`全部` 等筛选胶囊 `.chip.on` 改实心强调色 + 白字（≥4.5:1）；亮/暗主题其余低对比项一并修复
- [x] **RDP 可用性**：认证失败/断线内联提示 + 重连；证书变化弹窗「取消 / 信任新指纹并重连」；分辨率切换、适应 / 1:1 / 全屏；剪贴板提示；窗口失焦释放按键与鼠标
- [x] **文档与交付**：截图 25 → **37 张**（25 重拍 + 12 新增）；验证证据索引（0.9.2 的测试/探针/RDP/审计结果已汇总进 `docs/EVIDENCE-0.9.3.md`）；`USER-GUIDE` 同步 0.9.2 操作与 FAQ；README/CHANGELOG/FEATURES/BUG-REVIEW/ARCHITECTURE/CONTRIBUTING/installer README/使用说明同步 0.9.2

## v0.9.3 —— 开源发布与更新通道（已完成，2026-12-15）

- [x] **开源发布**：仓库公开为 `https://github.com/cookiesky01/Nexere`（AGPL-3.0-or-later）；问题反馈走 GitHub Issues；文档站 <https://nexere.readthedocs.io/>；README / Releases / 文档站外链用完整 URL，`docs/` 内互链用同目录相对路径
- [x] **检查更新**：设置 → 版本显示当前版本（`APP_VERSION`）；「检查更新」查 GitHub Releases 最新版本（`https://api.github.com/repos/cookiesky01/Nexere/releases/latest`，12 秒超时、不经中转）；默认仓库 `cookiesky01/Nexere`，旧配置 `nexere-ssh/nexere` 自动迁移；当前即最新显示「已是最新版本 0.9.3」，有新版本显示「发现新版本 x.y.z / 前往下载页」，两种状态都保留默认仓库说明与手动更新入口；只比较版本与给链接，不自动下载、不自动安装
- [x] **手动更新入口**：GitHub 访问不畅时用「手动更新（百度网盘，提取码 2026）」下载安装包覆盖安装（<https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026>）
- [x] **发布链路**：维护者确认后手动推送 `v*` tag；`release.yml` 在 `windows-latest` 构建 setup / portable / `.sha256` / `SHA256SUMS.txt`，由 `GITHUB_TOKEN` 创建/更新**非 draft** Release（`make_latest`）；`workflow_dispatch` 仅构建并上传 Actions artifact（选中 `v*` tag ref 才发布）；`build.yml` 仅手动试编译；推送/发布由维护者确认后手动执行，CI 不自动推送，客户端与脚本不上传本地文件或改动；产物校验以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准
- [x] **隐私与公开边界**：公开仓库不含本地证据探针/报告、软著材料、设计稿与本地脚本；`docs/EVIDENCE-0.9.3.md` 只记录可复现命令与关键结果；文档/截图去除本机路径与机器名
- [x] **文档与截图**：截图 37 → **38 张**（新增 `update.png`：设置 → 版本，当前 0.9.3、检查更新与百度网盘入口）；`docs/EVIDENCE-0.9.3.md` 取代 0.9.2 证据索引并汇总 0.9.2 回归摘要；USER-GUIDE 增补更新与开源章节；README/CHANGELOG/FEATURES/ROADMAP/BUG-REVIEW/ARCHITECTURE/CONTRIBUTING/installer README/使用说明同步 0.9.3
- [x] **验证**：`cargo test --workspace --offline` 108 项、桌面端 `cargo test --lib --offline` 36 项全通过；clippy 与 `npm run build` 通过；0.9.2 回归（审计 18 个视图 × 亮/暗主题 0 溢出、交互探针 26/26、RDP 预览 83/83、开发 45/45）；更新器 mock 验证当前=最新=0.9.3 →「已是最新版本 0.9.3」+ 仓库说明 + 百度网盘入口；详见 `docs/EVIDENCE-0.9.3.md`

## v0.10 —— 计划（未开始）

- [ ] **RDP 多屏**：Display Control 多显示器布局 UI 与坐标映射（需真实多屏主机验证）
- [ ] **VNC 编码**：ZRLE / Tight 解码，避免服务端只开 ZRLE/Tight 时黑屏
- [ ] **X11 转发**：解析 `~/.Xauthority` 并转发本地 display socket（需图形会话验证）
- [ ] **RDP 图片 / 文件剪贴板**：`CF_HDROP` 与图片格式协商
- [ ] **自动下载安装更新**：Tauri updater 签名密钥与固定分发地址（当前为「检查更新 + 前往下载页 / 百度网盘手动下载」，安装由用户手动完成）
- [ ] **连接诊断增强**：把网络错误翻译成可执行建议（超时 / 拒绝 / 认证 / 指纹分类）
- [ ] **RDP 多屏 / VNC 多显示器 / 传输续传 / 四格分屏 / 高对比度主题**
- [ ] **Preview 关闭标签 / 关闭窗口时的未保存确认**（当前只拦截切换文件与退出编辑）
- [ ] **RDP TOFU 记录管理 UI**（当前需手动删 `~/.nexere/rdp_known_hosts.json` 对应条目）
- [ ] **Android 壳 / iOS**：Tauri 移动端工程与签名
- [ ] **ZMODEM 上传**：对端 `rz` 的发送方向接入（`zmodem_shell` 的 `WantSend` 目前为空实现）

## v1.0 —— 完整形态

- [ ] **被控端**：屏幕共享 + 远程输入（服务端），连接码 + 公共 STUN 打洞
- [ ] **同步 Provider**：WebDAV / 文件系统 / 自建 S3，接口可插拔（当前 WebDAV 已可用）
- [ ] **移动端**：Android APK（Tauri Mobile 或 Capacitor），复用同一套 UI
- [ ] 插件机制：协议扩展不 fork 主仓库
- [x] 国际化：中文 / 英文（0.9 补齐缺键；0.9.1 覆盖动态文案，EN 581 key / 缺键 0；0.9.2 补齐右键菜单、多选批量、下载/剪贴板提示等新文案）

## 明确不做

| 不做 | 原因 |
|---|---|
| 官方云 vault | 需要服务器 = 需要钱 = 需要订阅 = 违背项目前提 |
| 账号系统 | 一旦有账号，就有"找回密码"，就有"服务器存了你的密钥" |
| 遥测 / 埋点 | 运维工具的连接目标本身就是敏感信息 |
| 自动更新强推 | 只做「检查更新 + 手动下载安装」，装不装、何时装由用户决定 |
| 自动上传 / 自动推送 / 静默发布 | 修改、推送与发布由维护者确认后手动执行，CI 不自动推送；客户端与脚本不上传本地文件或改动 |
| 把 22 / 3389 暴露公网 | 这不是软件该鼓励的事 |

## 版本节奏

不承诺日期。一个人维护，功能做完了、测过了才发版。每个版本发布前必须走一遍：

1. 版本号 **8 处**一致：根 `Cargo.toml`、`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/tauri.conf.json`、`ui/package.json`、`ui/package-lock.json`（根两处）、`installer/nexere.nsi`（`PRODUCT_VERSION` 与 `VIProductVersion`）；由 `installer/common.ps1` 的 `Assert-VersionConsistency` 与 CI 的 `docs` job 校验（`cargo test` 不做版本/文档校验）
2. `cargo test --workspace --offline` 全绿 + 桌面端 `cargo test --lib --offline` 全绿（当前 108 + 36 项）
3. `cargo clippy --workspace --no-deps --all-targets -- -D warnings` 与桌面端同命令无告警
4. 真实 sshd 端到端：认证 / exec / SFTP 上传下载 / 交互 shell / 端口转发 / 指纹篡改拒绝；更新检查在真实 GitHub Releases 上复验（mock 仅验证界面与默认仓库）
5. Windows 安装包与便携包都能装、能启动、能连（`installer/build-installer.ps1` + `build-portable.ps1`）；0.9.3 不发布 Linux / macOS 预编译包，若将来发布须在对应系统实机验证
6. UI 在 1280×800、1920×1080 以及 125% / 150% 宽度（1152 / 960）下不溢出；截图全部对应当前版本（0.9.3 为 38 张，RDP 图为演示模式占位，README 图注注明）
7. **文档同步**：README / CHANGELOG / `docs/*.md`（含 `USER-GUIDE.md`、`EVIDENCE-0.9.3.md`）/ `installer/README.md` / 使用说明 / 截图 / 版本号一并更新；公开文档不写本机路径、机器名与本地产物大小/SHA（以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准）；软著材料与原始探针/报告为内部留档，不入公开仓库；`installer/common.ps1` 的 `Assert-VersionConsistency` / `Assert-DocsSync` / `Assert-ArtifactFresh` 由构建脚本与 CI 自动检查
8. **发布**：推送与发布由维护者确认后手动执行；`release.yml` 仅在维护者确认后手动推送的 `v*` tag 上构建 Windows setup / portable，并由 `GITHUB_TOKEN` 创建/更新**非 draft** Release（`workflow_dispatch` 仅构建并上传 Actions artifact）；CI 不自动推送、不上传任何本地产物；`build.yml` 仅手动试编译
