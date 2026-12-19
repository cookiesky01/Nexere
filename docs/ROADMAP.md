# 路线图

原则：**先把一条链路做扎实，再横向铺功能。**

项目从 SSH + SFTP + 凭据库的最小链路起步，逐步补齐远程运维常用协议与交互：远程桌面（VNC / RDP）、串口、运维工具台与应用市场，随后收口安全与稳定性，打磨界面与交互；0.9.3 完成开源发布与更新通道，0.9.4 优化文件面板路径栏并修复 DeepSeek Harness 登录地址复用，0.9.5 增加单实例、多开终端与内嵌窗口拖拽并修复稳定性问题；当前 0.10.0 推出远程协助（屏幕共享 + 远程控制 + 文本剪贴板 + 文件传输，直连加密，并支持自建中继）。后续计划见下方 v0.11 / v1.0。

当前版本：**v0.10.0**（2026-12-18）。下面的勾选状态以当前源码与实际交付为准，不再沿用旧版本预告。

## v0.1 —— 最小可用内核（已完成）

- [x] SSH 连接：密码 / 私钥认证
- [x] 主机指纹 TOFU 校验（认证之前比对）
- [x] 交互式 shell：PTY、窗口缩放、读写并发
- [x] 一次性命令执行（exec），返回 stdout / stderr / exit code
- [x] SFTP：目录列表、读写、mkdir、删除、重命名
- [x] 文件传输：流式传输 + 进度回调
- [x] 本地端口转发（`-L`）
- [x] 加密凭据库：Argon2id + AES-256-GCM，原子写
- [x] 整目录递归传输，含同名冲突策略（跳过/覆盖/保留两者）
- [x] 系统级拖入（资源管理器 / Finder 拖文件进窗口即上传）
- [x] 双栏文件管理：本机 + 远端、拖拽、右键菜单、记住目录
- [x] CLI：hosts / exec / sh / ls / get / put / put-tree / get-tree / forward
- [x] 桌面端 Tauri 2 壳
- [x] Web UI：终端面板、文件面板、主机侧栏、搜索

## v0.2 —— 补齐运维日常（已完成）

- [x] **VNC 远程桌面**：自实现 RFB 客户端（3.3/3.7/3.8），None / VNC Auth，Raw / CopyRect / Hextile，PNG 帧 + Canvas 渲染，键鼠映射
- [x] **FTP / FTPS**：明文与显式 TLS，兼容 Unix / IIS 两种 `LIST` 格式
- [x] **跳板机（ProxyJump）**：SSH 级联，支持链式多级
- [x] **多标签会话**：终端 / 文件 / 桌面各自一个标签，`Ctrl+W` 关闭
- [x] **文件视图切换**：详细信息 / 大图标 / 列表，选择持久化
- [x] **预览面板**：文本语法高亮、图片、二进制识别，支持直接在面板里改远端文本
- [x] **语法高亮引擎**：零依赖单趟扫描
- [x] **自托管字体**：Inter + JetBrains Mono（SIL OFL）

## v0.3 —— 精修：成熟工具体验（已完成）

- [x] **语法高亮引擎重写**：单趟扫描 + 专用扫描器，覆盖 Go / Java / C / TOML / ENV / nginx / logger / diff 等
- [x] **Markdown 围栏代码块按语言高亮**，识别常见别名
- [x] **预览面板增强**：语言徽章、行数 / 字节、自动换行、复制全文、编辑态高亮叠层 + 滚动同步
- [x] **命令面板**（`Ctrl K`）+ **快捷键速查**（`?`）+ `Ctrl L` 立即锁库
- [x] **文件多选与批量**：Ctrl / Shift 选择，批量传输、批量删除
- [x] **目录过滤**：每栏独立过滤框，Esc 清空，空结果单独提示
- [x] **强调色主题**：五套强调色，主按钮 / 选中态 / 焦点边框联动
- [x] **侧栏协议徽章**：按协议区分图标与底色，跳板机标“经 xxx”
- [x] **标签右键菜单**：关闭其他 / 关闭全部
- [x] 传输条清理、大图标文件名省略、两栏视图独立、预览尺寸以列表为准

## v0.4 —— 减少日常摩擦（已完成）

- [x] **`~/.ssh/config` 导入**：多别名、`Host *` 默认值、`IdentityFile` 展开、`ProxyJump` 串链，`Include` / `Match` / 通配 Host 跳过并说明；CLI 也有 `hosts import-config`
- [x] **VNC 剪贴板双向**：`ServerCutText` 接收、`ClientCutText` 发送，`Ctrl+V` 直通
- [x] **VNC 缩放**：适应 / 1:1 / 全屏（Esc 退出）
- [x] **侧栏收起**：60px 只留协议图标，状态持久化
- [x] **三栏可调宽**：本机 / 远端 / 预览三条分界可拖，双击复位，宽度持久化

## v0.5 —— 远程桌面与运维工具台（已完成）

- [x] **RDP**：基于 `ironrdp`，NLA 认证、画面与键鼠
- [x] **RDP 动态分辨率**：Display Control 通道，预设 + 跟随窗口
- [x] **RDP 声音**：`rdpsnd` + `cpal`，48 kHz / 16 bit，无设备时静音降级
- [x] **VNC 编码**：Raw / CopyRect / Hextile / ZRLE / Tight（含 TightPNG，不含 JPEG）
- [x] **连接测试**：按协议探测（SSH / VNC / RDP / FTP / Telnet / 串口）
- [x] **密钥管理**：界面生成 ed25519 / rsa、推送公钥、导出公钥
- [x] **断线重连**：终端内联错误 + 重连；VNC / RDP 视图内重连
- [x] **分屏布局**：同一主机左右分屏 + 工作区四格分屏（不同主机/类型可混排；点击或拖动标签入格、拖动标题栏交换位置、关闭标签自动清理）
- [x] **批量执行**：多选主机并发跑一条命令，逐台回显
- [x] **会话录制与回放**：asciinema v2（`.cast`）
- [x] **命令片段**：内置 + 自定义
- [x] **主题**：深色 / 浅色 + 五套强调色；高对比度后补（见 v0.11）
- [x] **Markdown 渲染视图**：自研渲染器 + 内嵌高亮
- [x] **运维工具台**：批量执行、系统监控、隧道管理、SSH 密钥、配置备份/导入
- [x] **应用市场**：Docker Engine、宝塔面板、DeepSeek Harness、Node.js 24、code-server、Uptime Kuma、Nginx，支持自定义应用清单
- [x] **浏览器版 `nexere-web`**：终端 + 文件为主的单二进制 Web 服务

## v0.7 —— 终端效率与运维辅助（已完成）

- [x] ZMODEM：远端 `sz` 下载（接收）；上传（对端 `rz`）在 v0.11 接入
- [x] 目录跟随（OSC 7）、实时指标曲线、审计记录（`~/.nexere/audit.jsonl`，可导出 CSV / 清空）、危险命令拦截、远端递归检索、归档与属性、路径收藏、AI 命令助手、WebDAV / 自建 S3 / 本地文件夹配置同步、版本检查

## v0.7.1 — v0.7.3（已完成）

- [x] RDP 文本剪贴板（`CLIPRDR`）
- [x] RDP 动态分辨率（Display Control 通道）
- [x] RDP 音频播放（`rdpsnd` + `cpal`）
- [x] SSH Agent 转发（仅 Unix socket；Windows 命名管道未接）
- [x] 串口会话（枚举、8N1 可调、会话内改速、UTF-8 流式）
- [x] 三平台 CI 工作流（`ci.yml` 校验；`release.yml` 仅 Windows 发布；`build.yml` 手动试编译）

## v0.8 —— 品牌与交付（已完成）

- [x] 品牌统一为 **Nexere**（crate、命令、bundle id、数据目录 `~/.nexere`、凭据库 `.nxr` / magic `NXRE`，兼容旧数据）
- [x] 全量自检与修复（RDP 扫描码表、锁库彻底性、ZMODEM 元数据、Telnet 端口、vault 测试编译、clippy）
- [x] 修复 `tauri build` 路径错误与 release 白屏（`custom-protocol` feature）
- [x] 界面版本号改为从 `ui/package.json` 读取
- [x] 主密码强度校验（≥ 8 位，空/纯空白拒绝）
- [x] 手写 NSIS 安装包（per-user、免管理员、WebView2 检测）+ 免安装 zip

## v0.9 —— 安全与稳定性收口（已完成，2026-12-15）

- [x] **RDP TOFU**：首次连接记录 SHA-256 指纹；指纹变化在发送凭据前中止，弹窗对比“已记录 / 当前”，需显式“信任新指纹并重连”才更新记录
- [x] **按协议连接测试**：`host_test` 按协议探测（SSH/SFTP、VNC、RDP、FTP/FTPS、Telnet、串口）
- [x] **Markdown / HTML 预览 XSS 修复**：`safeUrl` 白名单，链接与图片统一走安全路径；外部链接经系统浏览器打开；HTML 预览使用 `sandbox=""` 的 iframe + `srcDoc`
- [x] **CSP**：`tauri.conf.json` 落地 `app.security.csp` 与 `devCsp`（生产 `script-src 'self'`、`frame-src 'none'`、`object-src 'none'`；`img-src` 放行自源/`asset:`/`data:`/`blob:` 与远程 `http/https` 图片，脚本仍被 `script-src 'self'` 阻断）
- [x] **统一剪贴板延迟清除**：连续复制及 VNC / RDP 远端剪贴板写入都从最后一次重新计时
- [x] **终端**：标签常驻不卸载；连接失败 / 断线内联显示原因 + 重连；分屏会话生命周期修复
- [x] **VNC**：重连、Unicode 按键、IME 提交、尺寸自适应、CutText 走统一剪贴板守卫
- [x] **RDP**：握手 10s 读超时；重连；动态尺寸；证书确认 / 指纹变更 / 断线重连共用会话重建
- [x] **Preview**：切换文件 / 退出编辑前的未保存改动确认
- [x] **密码与口令不进 WebView**：`list_hosts` 脱敏（含跳板机递归）；保存/测试由后端按主机 id 补回
- [x] **图片预览识别修复**：先按文件头 magic 判 PNG/JPEG/GIF/BMP/WebP，再判 NUL / 控制字符
- [x] **vault_import 重置**：导入后清空内存旧库并关闭全部会话
- [x] **known_hosts 损坏保护**：解析失败不再当首次运行；备份 `.corrupt-<时间戳>` 并拒绝连接
- [x] **ZMODEM**：按 lrzsz 线格式重写帧解析与校验；终端侧只接接收（远端 `sz` 下载），上传（对端 `rz`）在 v0.11 接入
- [x] **ssh_push_key 加固**：`authorized_keys` 先写临时文件再 rename，按密钥 blob 去重，保留既有内容与权限
- [x] **构建与交付**：`installer/build-portable.ps1`（便携包 + `SHA256SUMS.txt` + `.sha256`）、`installer/build-installer.ps1`（NSIS 安装包）、`installer/common.ps1`（版本 8 处 / 文档 / 产物新鲜度 / PE 版本 / zip 自检）；CI 增加文档校验 job

## v0.9.1 —— 界面与交互打磨（已完成，2026-12-15）

- [x] **标签栏**：多标签溢出/裁切修复；标签栏横向滚动（滚轮/拖动）；切换/新建标签时当前标签自动滚入视野；右键关闭其他/全部保留
- [x] **终端滚动条**：常显自绘滚动条（右侧 6px 拇指，可拖动/点击轨道）；工具栏「回到最新输出」配合跳回底部
- [x] **返回终端**：运维工具台、应用市场新增顶部/右下角「返回终端」；点任意标签或侧栏主机自动关闭浮层
- [x] **亮色主题**：设置、AI、同步、Pro/更新面板输入框与下拉恢复浅色
- [x] **中英双语补全**：设置、标签栏、协议名、市场分类、主题/语言下拉、RDP/VNC/运维台/应用市场动态文案通过 `t()` 本地化
- [x] **DSH 检测与打开**：常见安装路径 + `dsh web` 进程 + 端口监听；运行中或端口可达即视为已安装且运行中；已安装/运行中按钮为「打开」；检测/安装后自动刷新；Node.js 要求 24.9+
- [x] **RDP 桌面入口**：新增/编辑主机协议可选「RDP 桌面」（默认 3389）；隐藏私钥/跳板/Agent，只留用户名/密码，提示域账号 `DOMAIN\user`
- [x] **录制与版本号**：终端 `.cast` 保存到用户目录，修复 `~` 展开与 Windows 覆盖保存；Pro/更新面板当前版本改用 `APP_VERSION`
- [x] **文档与交付**：新增 [`USER-GUIDE.md`](USER-GUIDE.md) 图文指南（进便携包）；截图 25 张（新增 `light-settings.png`、`tabs.png`、`scrollbar.png`）

## v0.9.2 —— 交互与可用性（已完成，2026-12-15）

- [x] **右键菜单体系**：终端区、文件/目录条目、文件区空白、侧栏主机四类自绘菜单；其它空白区不弹原生菜单，可编辑输入框保留系统粘贴菜单；全局屏蔽 WebView 默认菜单
- [x] **下载落点**：本地窗格默认打开 `~/Downloads`（不存在自动创建、失败回退 home）；下载落到本地窗格当前目录；传输条显示目标路径与「打开文件夹」；同名文件直接覆盖
- [x] **系统剪贴板**：终端与文件面板复制/粘贴优先系统剪贴板，失败回退并提示；空剪贴板提示“剪贴板为空”；跨窗格、本机、远端、FTP 一致
- [x] **侧栏多选与批量**：标题栏「多选」开关；`Ctrl`/`Meta` 点选、`Shift` 范围选；批量执行 = 关闭应用市场并打开运维台「批量执行」且预选主机；批量删除 = 一次确认、关闭相关标签、逐台删除、失败汇总
- [x] **应用市场停止与 DSH 打开**：运行中卡片/详情「停止」（停服务并关闭该应用打开的窗口/隧道，停止后刷新探测）；DSH 以 `--no-open` 启动，按实际端口与 `?token=` 打开；打开失败清理隧道；`market_close` 只关本地转发
- [x] **性能条与缩放**：窄屏与 125% / 150% 缩放下优先隐藏曲线、尺寸等次要项，CPU / MEM / NET 数值不消失、不重叠；监控大图保留完整曲线
- [x] **对比度**：`全部` 等筛选胶囊 `.chip.on` 实心强调色 + 白字；亮/暗主题其余低对比项一并修正
- [x] **RDP 可用性**：认证失败/断线内联提示 + 重连；证书变化弹窗「取消 / 信任新指纹并重连」；分辨率切换、适应 / 1:1 / 全屏；剪贴板提示；窗口失焦释放按键与鼠标
- [x] **文档与交付**：截图 25 → 37 张；`USER-GUIDE` 同步 0.9.2 操作与 FAQ；各文档与 `使用说明.txt` 口径同步

## v0.9.3 —— 开源发布与更新通道（已完成，2026-12-15）

- [x] **开源发布**：仓库公开为 <https://github.com/cookiesky01/Nexere>（AGPL-3.0-or-later）；问题反馈走 GitHub Issues；文档站 <https://nexere.readthedocs.io/>；README / Releases / 文档站外链用完整 URL，`docs/` 内互链用同目录相对路径
- [x] **检查更新**：设置 → 版本显示当前版本（`APP_VERSION`）；「检查更新」查 GitHub Releases 最新版本（`https://api.github.com/repos/cookiesky01/Nexere/releases/latest`，12 秒超时、不经中转）；默认仓库 `cookiesky01/Nexere`，旧配置 `nexere-ssh/nexere` 自动迁移；当前即最新显示「已是最新版本 0.9.3」，有新版本显示「发现新版本 x.y.z / 前往下载页」，两种状态都保留默认仓库说明与手动更新入口；只比较版本与给链接，不自动下载、不自动安装（0.10.0 已升级为顶部提示与用户点击后下载安装）
- [x] **手动更新入口**：GitHub 访问不畅时用「手动更新（百度网盘，提取码 2026）」下载安装包覆盖安装（<https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026>）
- [x] **发布链路**：维护者确认后手动推送 `v*` tag；`release.yml` 在 `windows-latest` 构建 setup / portable / `.sha256` / `SHA256SUMS.txt`，由 `GITHUB_TOKEN` 创建/更新**非 draft** Release（`make_latest`）；`workflow_dispatch` 仅构建并上传 Actions artifact（选中 `v*` tag ref 才发布）；`build.yml` 仅手动试编译；推送/发布由维护者确认后手动执行，CI 不自动推送；产物校验以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准
- [x] **公开边界**：公开仓库不含内部验证记录、归档材料、设计稿与本地脚本；文档与截图去除本机路径与机器名，不写本地产物大小与哈希
- [x] **文档与截图**：截图 37 → 38 张（新增 `update.png`：设置 → 版本，当前 0.9.3、检查更新与百度网盘入口）；新增 [`KNOWN-ISSUES.md`](KNOWN-ISSUES.md)（面向用户的已知问题与兼容性）与 [`RELEASE.md`](RELEASE.md)（下载/更新/发布说明）；USER-GUIDE 增补更新与开源章节；各文档同步 0.9.3

## v0.9.4 —— 路径交互与 DSH 登录修复（已完成，2026-12-15）

- [x] **文件面板路径栏**：两行标题区；第二行为独立全宽路径栏，面包屑分段、长路径横向滚动；点击前段跳转，点击当前段或铅笔进入宽编辑框，聚焦高亮、回车跳转、Esc 取消；支持 Windows 盘符与远端 `/`
- [x] **FTP 目录传输失败汇总**：递归目录传输存在失败文件时标记任务失败，并显示失败数量与首个错误
- [x] **DSH 打开与登录**：打开前用最后一个 `?token=` 地址向当前服务换取登录 Cookie（检查 303）以验证有效性；有效则复用，失效/缺失时自动重启 dsh；启动后最多等待 20 秒，超时或旧进程无法停止时明确报错并取消打开
- [x] **文档**：README / 文档站图标统一为应用图标；各文档与 `使用说明.txt` 同步 0.9.4

## v0.9.5 —— 单实例、多终端与稳定性修复（已完成，2026-12-18）

- [x] **单实例运行**：同一时间只运行一个 Nexere 窗口，再次启动唤起已有窗口（Windows 命名互斥量/事件，Unix 本地 socket）
- [x] **多开终端**：标签栏「＋」为当前主机新建终端标签并自动编号；串口/无终端主机禁用并提示
- [x] **应用市场窗口拖拽**：内嵌 WebView 关闭原生拖放接管，支持页面内文件拖放（如 DeepSeek Harness）
- [x] **文件冲突策略**：单文件上传/下载同样遵循跳过/覆盖/保留两者（默认跳过）
- [x] **稳定性修复**：锁库/导入/删除主机清理隧道、转发与 FTP/VNC/RDP 会话；RDP 断线回收会话与帧缓存；Telnet 读任务取消；ZMODEM 下载落点；非 GNU find 搜索兼容；保存文件覆盖失败保护；VNC 快捷键不再穿透；英文界面补全与命令面板 Esc/Ctrl+K 修正
- [x] **文档**：各文档与 `使用说明.txt` 同步 0.9.5

## v0.10.0 —— 远程协助（已完成，2026-12-18）

- [x] **远程协助面板**：侧栏「远程协助」入口，含本机共享与连接对方桌面；窗口内展示实时画面并转发键鼠，支持文本剪贴板与文件发送/接收
- [x] **被控端（Windows）**：GDI 虚拟桌面采集 + PNG 帧，`SendInput` 鼠标键盘注入；帧率上限可选 15/24/30/45/60 fps（默认 30）、单会话
- [x] **安全连接**：连接码 `NXR1-…`（直连）或 `NXR2-…`（自建中继），host:port + 一次性口令，base64url，X25519 + HKDF-SHA256 + AES-256-GCM 加密，认证码加密后校验，每次会话或口令错误后自动换码；默认仅观看，可显式允许控制
- [x] **连接模式**：同一局域网直连；跨公网可自行端口映射，或运行 `nexere-relay` 使用自建中继（`NXR2-…`，仅转发加密流量）；不含公共 STUN/TURN 穿透（后续版本补）
- [x] **剪贴板与文件传输**：双向纯文本剪贴板同步（默认关闭、可选开启、单次 ≤256 KB）；文件/文件夹双向传输（点选或拖拽、进度与保存路径、64 KiB 分块、单文件 ≤4 GB、单次 ≤5000 项、支持同一连接内断点续传）
- [x] **界面细节**：窄窗口文件面板自动收起预览、品牌区单行、设置 Esc 关闭、英文品牌简称 Ops；连接后使用独立远程会话窗口（缩放/全屏），原生标题栏与下拉菜单跟随亮/暗主题
- [x] **应用内下载并安装更新**：启动后查询一次并在顶部提示（可稍后/忽略此版本），也可手动检查；安装版发现新版本且 Release 提供可校验安装包时，用户点击「下载并安装更新」下载 `Nexere_<版本>_x64-setup.exe`、校验 SHA-256（资产 digest / `.sha256` / `SHA256SUMS.txt`）、静默覆盖安装并重启；便携版只提示前往发布页；不后台定时升级，不做代码签名校验
- [x] **文档**：各文档与 `使用说明.txt` 同步 0.10.0

## v0.11 —— 计划（未开始）

- [x] **RDP 多屏**：Display Control 单屏 / 双屏（左右 / 上下）/ 三屏（左右）布局与坐标映射（mock 探针通过，仍需真实多屏主机验证）
- [x] **VNC 编码（ZRLE / Tight）**：ZRLE 与 Tight（Fill、zlib、Copy/Palette/Gradient 过滤、TightPNG、4 个会话级 zlib 流）解码；Tight JPEG 暂不支持，服务端强制发送 JPEG 时会明确报错
- [x] **X11 转发**：设置中开启并填写显示地址；新建 SSH 终端请求 MIT-MAGIC-COOKIE-1，通过 TCP 6000+display 或 Linux `/tmp/.X11-unix` 转发；需本机 X 服务器与远端 `X11Forwarding`（未做真实图形程序端到端验证）
- [x] **RDP 图片剪贴板**：Windows 下双向同步静态图片（CF_DIB / CF_DIBV5，24/32 位 BI_RGB 与标准掩码 BI_BITFIELDS），单张 ≤1600 万像素 / ≤64 MB
- [x] **RDP 文件剪贴板**：Windows 下经 `CF_HDROP` 双向同步文件列表剪贴板（本机 ↔ 远端），临时文件落在 `NexereRemote` 收件目录，单次 ≤200 项 / ≤64 MB
- [x] **连接诊断增强**：错误横幅按超时、连接被拒绝、认证失败、指纹/证书校验、DNS 解析、主机不可达与连接中断分类给出可执行排查建议
- [x] **高对比度主题**：设置 → 主题 → 高对比，纯黑背景、粗边框、黄焦点与高对比终端配色
- [x] **传输续传增强**：远程协助文件传输支持断点续传（`.nexere-<标识>.part` 接收，重发同一文件时续传，旧版对端自动回退）
- [x] **Preview 关闭标签 / 关闭窗口时的未保存确认**：关闭含未保存草稿的文件标签或主窗口时弹出确认，取消则保留标签/窗口
- [x] **RDP TOFU 记录管理 UI**：设置 → 「已信任的 RDP 证书」列出已记录指纹，可逐条删除（删除后下次连接重新按首次信任处理）
- [ ] **Android 壳 / iOS**：Tauri 移动端工程与签名
- [x] **ZMODEM 上传**：对端执行 `rz` 时终端出现「选择要发送的文件」，通过 ZMODEM Sender 发送本地单文件（100 MB 以内）
- [x] **本地终端**：Windows 下通过 ConPTY 打开本机 PowerShell 标签（标签栏终端图标），输出走与 SSH 相同的终端事件通道；关闭标签即结束进程

## v1.0 —— 完整形态

- [x] **被控端基础**：屏幕共享 + 远程输入（服务端），连接码直连
- [ ] **公网一键连接**：公共 STUN/TURN 打洞/托管中继（自建中继 `nexere-relay` 已在 0.10.0 提供）
- [x] **同步 Provider**：WebDAV / 文件系统 / 自建 S3（路径风格 SigV4，兼容 MinIO / Garage 等）；前端按存储方式分派，暂未抽象成 Rust trait
- [ ] **移动端**：Android APK（Tauri Mobile 或 Capacitor），复用同一套 UI
- [ ] 插件机制：协议扩展不 fork 主仓库
- [x] 国际化：中文 / 英文

## 明确不做

| 不做 | 原因 |
|---|---|
| 官方云 vault | 需要服务器 = 需要成本 = 需要订阅 = 违背项目前提 |
| 账号系统 | 一旦有账号，就有“找回密码”，就有“服务器存了你的密钥” |
| 遥测 / 埋点 | 运维工具的连接目标本身就是敏感信息 |
| 自动更新强推 | 不做后台定时检查或静默强推；启动/手动检查只提示并允许用户点击「下载并安装更新」（便携版提示手动替换）或手动下载，装不装、何时装由用户决定 |
| 自动上传 / 自动推送 / 静默发布 | 只有用户明确说“上传”并经维护者确认后，才手动推送/打 tag/发布；CI 不自动推送；客户端与脚本不上传本地文件或改动 |
| 把 22 / 3389 暴露公网 | 这不是软件该鼓励的事 |
| “跳过主机指纹校验” / “跳过 RDP 证书校验”开关 | 那等于拆掉 TOFU 的意义；指纹变化只提供查看对比后显式信任 |
| MSI 安装包 | Windows 只出 NSIS 安装包 + 便携 zip；MSI 需 WiX 与签名链，当前收益不大 |
| Electron 壳 | 体积与“轻量”矛盾 |
| 内置广告 / 推荐位 / 会员 | 与“零成本、纯工具”冲突 |

## 版本节奏

不承诺日期。一个人维护，功能做完了、测过了才发版。每个版本发布前必须走一遍：

1. 版本号 **8 处**一致：根 `Cargo.toml`、`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/tauri.conf.json`、`ui/package.json`、`ui/package-lock.json`（根两处）、`installer/nexere.nsi`（`PRODUCT_VERSION` 与 `VIProductVersion`）；由 `installer/common.ps1` 的 `Assert-VersionConsistency` 与 CI 的 `docs` job 校验（`cargo test` 不做版本/文档校验）
2. `cargo test --workspace --offline` 全绿 + 桌面端 `cargo test --lib --offline` 全绿
3. `cargo clippy --workspace --no-deps --all-targets -- -D warnings` 与桌面端同命令无告警
4. 真实 sshd 端到端：认证 / exec / SFTP 上传下载 / 交互 shell / 端口转发 / 指纹篡改拒绝；更新检查在真实 GitHub Releases 上验证（演示模式仅验证界面与默认仓库）
5. Windows 安装包与便携包都能装、能启动、能连（`installer/build-installer.ps1` + `build-portable.ps1`）；当前不发布 Linux / macOS 预编译包，若将来发布须在对应系统实机验证
6. UI 在 1280×800、1920×1080 以及 125% / 150% 宽度（1152 / 960）下不溢出；截图全部对应当前版本（当前 38 张，RDP 图为演示模式占位，README 图注注明）
7. **文档同步**：README / CHANGELOG / `docs/*.md`（含 `USER-GUIDE.md`、`KNOWN-ISSUES.md`、`RELEASE.md`）/ `installer/README.md` / 使用说明 / 截图 / 版本号一并更新；公开文档不写本机路径、机器名与本地产物大小/SHA（以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准）；内部验证记录与归档材料仅本地保存，不入公开仓库；`installer/common.ps1` 的 `Assert-VersionConsistency` / `Assert-DocsSync` / `Assert-ArtifactFresh` 由构建脚本与 CI 自动检查
8. **发布**：只有用户明确说“上传”并经维护者确认后，才推送与发布；`release.yml` 仅在手动推送的 `v*` tag 上构建 Windows setup / portable，并由 `GITHUB_TOKEN` 创建/更新**非 draft** Release（`workflow_dispatch` 仅构建并上传 Actions artifact）；CI 不自动推送、不上传任何本地产物；`build.yml` 仅手动试编译
