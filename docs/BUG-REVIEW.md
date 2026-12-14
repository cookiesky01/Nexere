# Nexere 0.9.3 体检与修复报告

> 日期：2026-12-15　　范围：根 workspace（core / vault / cli / web / rdp）+ `apps/desktop/src-tauri` + `ui` + `installer/` + `docs/` + `.github/workflows/`
> 触发原因：0.9.3 迭代（开源发布：公开仓库 / AGPL-3.0-or-later / Read the Docs 文档站 / 检查更新与百度网盘手动更新 / GitHub Actions 发布链路 / 公开仓库隐私清理）+ 0.9.2 回归复核与文档 0.9.3 同步。0.9.0 / 0.9.1 / 0.9.2 的体检记录保留在下文，便于追溯；本轮发现的文档口径、截图、证据索引与公开边界缺口已一并修复。

## 结论

- **开源发布就绪**：仓库公开为 `https://github.com/cookiesky01/Nexere`（AGPL-3.0-or-later），问题反馈走 GitHub Issues，文档站 <https://nexere.readthedocs.io/>；README / Releases / 文档站外链用完整 URL，`docs/` 内互链用同目录相对路径；`docs/EVIDENCE-0.9.3.md` 随便携包发布。
- **更新通道落地**：设置 → 版本显示当前版本（`APP_VERSION`），「检查更新」查询 `https://api.github.com/repos/cookiesky01/Nexere/releases/latest`（12 秒超时、不经中转；默认仓库 `cookiesky01/Nexere`，旧配置 `nexere-ssh/nexere` 自动迁移）；当前即最新显示「已是最新版本 0.9.3」，有新版本显示「发现新版本 x.y.z / 前往下载页」并附更新摘要；两种状态都保留默认仓库说明；GitHub 访问不畅时提供「手动更新（百度网盘，提取码 2026）」入口。只比较版本与给链接，**不自动下载、不自动安装**；mock 验证当前=最新=0.9.3 时显示「已是最新版本 0.9.3」且默认仓库正确。
- **发布链路**：推送到 `main` 后由 `ci.yml` 跑 fmt / clippy / test / UI build / 文档校验；发布由维护者确认后手动打并推送 `v*` tag，`release.yml` 在 `windows-latest` 构建 setup / portable / `.sha256` / `SHA256SUMS.txt`，并由 Actions 的 `GITHUB_TOKEN` 创建/更新**非 draft** Release（`make_latest`，同 tag 重跑幂等）；`workflow_dispatch` 只构建并上传 Actions artifact，仅选中 `v*` tag ref 时才发布；`build.yml` 仅手动试编译。**日常修改不自动 push / 打 tag / 发布 / 上传；发布必须由维护者确认后手动执行；客户端与脚本不上传本地文件或改动**。本地产物仅作自检（`dist/` 不入库）；公开文档不写死本地产物大小/SHA，校验统一以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准。
- **公开边界与隐私清理**：公开仓库不含本地证据探针/截图/报告、软著登记材料、设计稿与本地脚本（内部留档）；文档/截图去除本机路径与机器名；`docs/EVIDENCE-0.9.3.md` 只记录可复现命令与关键结果，取代 0.9.2 证据索引并汇总 0.9.2 回归摘要。
- **0.9.2 回归通过**：审计 18 个视图 × 亮/暗主题 0 横向溢出；交互探针 26/26 通过（0 失败、0 弹窗错误）；RDP 预览 83/83、开发 45/45 通过；0.9.2 的右键菜单、系统剪贴板、下载落点、多选批量、市场停止、性能条/缩放、对比度、RDP 内联提示等能力保持可用。详见 `docs/EVIDENCE-0.9.3.md`。
- **0.9 以来的主干修复保持落地**：0.9 安全/稳定性十项、0.9.1 界面与交互、0.9.2 交互与可用性均未回退（历史记录见下文与 `CHANGELOG.md`）；CSP 口径不变（`apps/desktop/src-tauri/tauri.conf.json`：`default-src 'self'`、`script-src 'self'`、`style-src 'self' 'unsafe-inline'`、`frame-src 'none'`、`object-src 'none'`、`base-uri 'self'`、`form-action 'none'`、`connect-src 'self' ipc: http://ipc.localhost`；`img-src` 保留远程 http/https 仅用于 Markdown 远程图片，脚本仍被 `script-src 'self'` 阻断；HTML 预览为 `sandbox=""` iframe + `srcDoc`，外链经 `safeUrl` 后走系统浏览器）。
- **验证（0.9.3 最终代码口径）**：`cargo test --workspace --offline` **108 项通过 / 0 失败**；桌面端 `cargo test --lib --offline` **36 项通过 / 0 失败**（0.9.2 基线 35 + 新增 `update_repo_defaults_to_project` 默认仓库用例；单独跑，不并入 workspace 计数）；`cargo clippy --workspace --all-targets --offline -- -D warnings` 与桌面端同命令均 exit 0；`npm run build`（tsc + vite）通过；`Assert-VersionConsistency`（8 处 = 0.9.3）、`Assert-DocsSync`、`Assert-ArtifactFresh` 通过；本地 setup / portable 自检通过（最终产物与校验以 GitHub Release 附件为准）。历史口径：0.9.2 为 108 + 35 项，0.9.1 为 106 + 24 项，0.9.0 为 103 + 20 项，见 `CHANGELOG.md`。
- **仍未产出 MSI（WiX）**：与 0.8 相同，Windows 交付仍是 NSIS 安装包 + 免安装 zip；要 MSI 需另搭 WiX 工具链（见"仍然存在的限制"）。

## 0.9.3 已修复

| # | 位置 | 问题 | 处理 |
|---|---|---|---|
| 1 | `apps/desktop/src-tauri/src/pro.rs`、`ui/src/components/ProPanels.tsx`、`ui/src/theme.ts`、`ui/src/api.ts` | 更新检查的默认仓库指向旧仓库；旧配置不会迁移；更新失败/最新/有新版提示不完整 | 默认仓库 `cookiesky01/Nexere`（`DEFAULT_UPDATE_REPO` / `update_repo()` / 前端兜底一致）；旧 `nexere-ssh/nexere` 配置自动迁移；`check_update` 查 GitHub Releases 最新版本（12 秒超时、无中转），已是最新/发现新版本/前往下载页/更新摘要齐全；新增 `update_repo_defaults_to_project` 用例 |
| 2 | `ui/src/components/ProPanels.tsx`、`ui/src/i18n.ts` | GitHub 访问不畅时无替代更新入口；手动更新说明缺失 | 版本区新增「手动更新（百度网盘，提取码 2026）」链接与说明；明确“只比较版本与给链接，不自动下载/安装”；中英文案同步 |
| 3 | `.github/workflows/release.yml`、`build.yml`、`ci.yml`、`installer/README.md`、`CONTRIBUTING.md` | 发布链路与“维护者确认后手动发布”口径不一致；公开文档写死本地产物大小/SHA；可能被理解为自动推送/上传 | 发布由维护者确认后手动推送的 `v*` tag 触发：`windows-latest` 构建 setup / portable / `.sha256` / `SHA256SUMS.txt` → `GITHUB_TOKEN` 创建/更新**非 draft** Release（同 tag 重跑幂等）；`workflow_dispatch` 仅构建并上传 Actions artifact（仅选中 `v*` tag ref 时才发布）；`build.yml` 仅手动试编译；CI 不自动推送、不上传本地产物；公开文档不写本地大小/SHA（以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准）；CONTRIBUTING 写明“发布/推送由维护者确认后手动执行” |
| 4 | `README.md`、`docs/`、`docs/index.md`、`mkdocs.yml`、`.readthedocs.yaml` | 开源后缺少文档站/仓库/Issues 入口；docs 互链与外部链接口径混用 | 文档站 <https://nexere.readthedocs.io/>（由 `docs/` 构建）；README/Releases/文档站外链用完整 URL，`docs/` 内互链用同目录相对路径；AGPL-3.0-or-later 与 Issues 入口在 README / FEATURES / USER-GUIDE / 使用说明 / installer README 统一 |
| 5 | 仓库公开范围与本地留档 | 公开仓库可能混入本地证据探针/报告、软著登记材料、设计稿、本地脚本等内部内容；文档含本机路径/机器名 | 原始探针/截图/报告、软著材料、设计稿、本地脚本与临时审计产物等仅内部留档，不入公开仓库与便携包；公开文档不引用本地留档路径；软著材料改为“内部留档（不公开发布）”；清理本机路径与机器名 |
| 6 | `docs/EVIDENCE-0.9.3.md` | 0.9.2 证据索引写死本地产物大小/SHA 与内部留档路径，公开后不可复现 | 0.9.2 证据文件不再随仓库/发布分发；0.9.2 回归摘要并入 `docs/EVIDENCE-0.9.3.md`；证据只写可复现命令/关键结果，校验以 Release 附件与 `.sha256`/`SHA256SUMS.txt` 为准；所有 docs 引用改 `EVIDENCE-0.9.3.md` |
| 7 | `docs/screenshots/`、`README.md`、`docs/USER-GUIDE.md` | 更新面板无截图；截图总数与图注未对齐 | 截图 37 → **38 张**，新增 `update.png`（设置 → 版本：当前 0.9.3、GitHub Releases 检查更新与百度网盘手动更新入口）；README / USER-GUIDE / FEATURES / BUG-REVIEW 图注与数量对齐；无 `_probe_*`、无旧品牌 |
| 8 | `docs/CHANGELOG.md`、`docs/FEATURES.md`、`docs/ROADMAP.md`、`docs/BUG-REVIEW.md`、`docs/ARCHITECTURE.md`、`CONTRIBUTING.md`、`installer/README.md`、`使用说明.txt`、`docs/USER-GUIDE.md` | 0.9.3 开源/更新/发布/隐私口径缺失；0.9.2 历史条目残留本地大小/SHA 与内部路径；软著表述过时 | 全部文档同步 0.9.3；CHANGELOG 0.9.2 历史保留但去掉本地大小/SHA 与内部路径（改为“本地归档，不入公开仓库 / 以当次 Release 附件为准”）；ROADMAP 增 v0.9.3 章节并更新版本节奏；USER-GUIDE 增补更新与开源章节（§11 / §14 / §17）与 FAQ；使用说明加 USER-GUIDE/EVIDENCE 入口、更新与开源说明 |
| 9 | `docs/ARCHITECTURE.md` | 更新检查/发布与公开边界未记录 | 增补“更新与发布”要点：默认仓库与迁移、GitHub API 查询、不中转/不自动安装、CI 仅 `v*` tag/手动触发（`workflow_dispatch` 只构建 artifact）；发布须维护者确认后手动打 tag/push 并由 `GITHUB_TOKEN` 创建非 draft Release；本地脚本仅自检 |
| 10 | 验证与回归 | 0.9.3 需要证明 0.9.2 能力未回退、更新器口径正确 | 测试 108（workspace）+ 36（desktop）；clippy / `npm run build` 通过；0.9.2 回归：审计 18 视图 0 溢出、探针 26/26、RDP 预览 83/83 + 开发 45/45；更新器 mock 验证通过；证据见 `docs/EVIDENCE-0.9.3.md` |

## 0.9.2 已修复

| # | 位置 | 问题 | 处理 |
|---|---|---|---|
| 1 | `ui/src/App.tsx`、`TerminalView.tsx`、`FileBrowser.tsx`、`Sidebar.tsx`、`styles.css` | WebView 默认右键菜单不可控；终端/文件/空白区/主机缺少统一的自绘菜单，无法完成复制粘贴、搜索、回到最新、新建文件夹、刷新、批量等操作 | 四类自绘菜单：终端区（复制/粘贴/全选/清屏/搜索/回到最新输出）、文件与目录条目（沿用上传/下载/重命名/删除/新建文件夹/压缩/解压/属性并统一“粘贴”）、文件区空白（粘贴/新建文件夹/刷新/回到根目录）、侧栏主机（沿用连接/编辑/复制地址/删除并加多选/批量）；其它空白区不弹原生菜单，可编辑输入框保留系统粘贴菜单；全局屏蔽 WebView 默认菜单；菜单项只调用与按钮同源的受控命令 |
| 2 | `apps/desktop/src-tauri`、`ui/src/clipboard.ts`、`TerminalView.tsx`、`FileBrowser.tsx` | 终端/文件复制粘贴依赖浏览器剪贴板 API，WebView2 下读取受焦点限制；空剪贴板/失败静默无提示 | 新增后端 `clipboard_read` / `clipboard_write`（arboard）；终端与文件面板复制/粘贴优先系统剪贴板，失败回退并提示；空剪贴板提示“剪贴板为空”；复制成功沿用“已复制”，读取/写入失败不静默；跨窗格、本机、远端、FTP 一致 |
| 3 | `apps/desktop/src-tauri`、`ui/src/components/FileBrowser.tsx`、`App.tsx` | 本地窗格默认打开 home，下载落点不明确；下载完无法直接定位文件；传输条只显示文件名 | 本地窗格默认打开 `~/Downloads`（不存在自动创建、失败回退 home）；下载落到本地窗格当前目录；传输条显示 `→ ~/Downloads/文件名` 与「打开文件夹」（`local_reveal`）；同名直接覆盖（保持原行为） |
| 4 | `ui/src/components/Sidebar.tsx`、`App.tsx`、`OpsView.tsx` | 批量执行需逐台在运维台勾选；删除多台主机要逐台确认；侧栏没有多选状态 | 标题栏「多选」开关；`Ctrl`/`Meta` 点选、`Shift` 范围选；批量条“已选 N 台 / 批量执行 / 删除 / 取消”；批量执行=关闭市场并打开运维台「批量执行」且预选主机；批量删除=一次确认、关闭相关标签、逐台删除、失败汇总；普通点击打开主机并清空选择，多选模式下点击为勾选 |
| 5 | `apps/desktop/src-tauri/src/market.rs`、`ui/src/components/MarketView.tsx`、`App.tsx` | 应用市场只能安装/打开，不能停止；DSH 打开写死 3080，未用实际端口与 token；打开失败会残留隧道 | 运行中卡片/详情「停止」（停止服务并关闭其窗口/隧道，停止后刷新探测）；「打开」改 WebviewWindow 并记录；DSH 以 `--no-open` 启动，从 `~/.nexere/dsh.log` 解析实际端口与 `?token=` 拼本地转发 URL；打开失败清理隧道；`market_close` 只关本地转发；窗口 X 可关闭 |
| 6 | `ui/src/styles.css`（状态栏/指标条）、`MarketView.tsx`、`styles.css` | 窄屏 / 125% / 150% 缩放下性能条数值与曲线挤压重叠；筛选胶囊 `.chip.on` 对比度不足；亮/暗主题个别低对比项 | 状态栏保留连接数 / 尺寸 / CPU / MEM / NET + 迷你曲线；窄屏与 1152 / 960 宽下优先隐藏曲线、尺寸等次要项，CPU / MEM / NET 数值不消失、不重叠；监控大图保留完整曲线；`.chip.on` 改实心强调色底 + 白字（≥4.5:1），其余低对比项一并修复 |
| 7 | `ui/src/components/RdpView.tsx`、`crates/nexere-rdp` | RDP 认证失败/断线只停在“正在连接…”；证书变化缺显式确认；分辨率切换/适应/全屏与剪贴板提示不完整；窗口失焦后按键/鼠标可能卡住 | 认证失败/断线在标签内内联提示并可重连；证书变化在发送凭据前中止并弹窗「取消 / 信任新指纹并重连」；分辨率切换、适应 / 1:1 / 全屏；剪贴板同步提示；窗口失焦/隐藏时释放按键与鼠标 |
| 8 | `ui/src/components/HostDialog.tsx`、`i18n.ts`、`App.tsx`、`Sidebar.tsx` | 右键/多选/下载/剪贴板/市场停止等新文案硬编码；标签栏多标签时右侧会话地址/演示模式被挤出裁切 | 新文案全部走 `t()`（中英同步）；标签栏右侧会话地址允许截断且不再挤掉「演示模式」/主题/设置；`?view=market|ops` 在 mock 下可直达（不自动开终端覆盖） |
| 9 | 文档 / 截图 / 证据 / 交付 | 0.9.2 的右键/剪贴板/下载/多选/市场停止/性能条/对比度/RDP 口径缺失；截图仍为 0.9.1 的 25 张；无验证证据索引 | README / CHANGELOG / FEATURES / ROADMAP / BUG-REVIEW / ARCHITECTURE / CONTRIBUTING / installer README / 使用说明 / USER-GUIDE 对齐 0.9.2；截图 25 → **37 张**（25 重拍 + 12 新增）；验证证据与回归摘要并入 `docs/EVIDENCE-0.9.3.md`（0.9.2 原证据索引已合并并下线）；`docs/screenshots/` 不含 `_probe_*`；便携包打包清单加入证据文件与新截图；旧 0.9.1 产物本地归档；内部留档软著材料保留 V1.0 的 0.9.1 口径、本轮不重生成（不公开发布） |
| 10 | `docs/USER-GUIDE.md`、`README.md`、`使用说明.txt` | 用户指南停留在 0.9.1；右键、系统剪贴板、下载落点、多选批量、市场停止、性能条/缩放、对比度、RDP 内联提示等新操作无说明 | USER-GUIDE 新增/改写对应章节与 FAQ、更新图 4-1（右键菜单）、4-2（滚动条）、10-1（标签栏）并新增 12 张 0.9.2 截图引用；README 安全模型/限制/路线图/文档表同步；使用说明加入 USER-GUIDE 与 EVIDENCE 入口、更新已知限制与版本 |

## 0.9.1 已修复

| # | 位置 | 问题 | 处理 |
|---|---|---|---|
| 1 | `ui/src/App.tsx`、`ui/src/styles.css` | 多标签时标签被裁切/溢出，看不到当前标签；标签栏不能滚动 | 标签栏改横向滚动（滚轮/拖动 + 细滚动条）；切换/新建标签后 `scrollIntoView` 把当前标签滚入视野；右键关闭其他/全部保留 |
| 2 | `ui/src/components/TerminalView.tsx`、`styles.css` | Win11/Edge 的 overlay 滚动条自动隐藏，长输出时看不到位置、不能拖 | 右侧常显 6px 自绘滚动条：thumb 高度/位置随缓冲区与滚动同步，可拖动、可点击轨道；原生 xterm 滚动条隐藏；保留「回到最新输出」 |
| 3 | `ui/src/App.tsx`、`OpsView.tsx`、`MarketView.tsx`、`Sidebar.tsx` | 进入运维台/应用市场后没有显式返回入口；点标签或主机不关浮层 | 新增「返回终端」（顶部 + 右下角）；点任意标签或侧栏主机自动关闭运维台/应用市场；`Esc` 仅关最上层弹窗 |
| 4 | `ui/src/styles.css`、设置/AI/同步/Pro 面板 | 亮色主题下输入框、下拉框仍是深色底，终端条/RDP overlay/VNC 错误态残留深色 | 亮色主题变量覆盖到设置、AI、同步、Pro/更新面板与输入框/下拉；终端条、RDP overlay、VNC 错误态一并改浅色 |
| 5 | `ui/src/i18n.ts` 及各视图 | 设置、标签、协议、市场分类、主题/语言下拉、RDP/VNC/运维台/应用市场大量硬编码中文，切英文后不生效 | 动态文案统一走 `t()`（EN 581 key、缺键 0），主题/语言下拉、协议名、市场分类、标签/状态/提示均双语；少数历史硬编码文案（快捷键面板等）仍可能残留中文 |
| 6 | `apps/desktop/src-tauri/src/market.rs` | DSH 检测只认 `command -v`/`pgrep -f 'dsh web'`：会命中 `bash -c` 探测脚本自身导致恒为运行中；`~/.npm-global/bin`、nvm、npm 全局不在 PATH 时找不到；运行中但不在 PATH 时误判未安装；打开按钮不出现 | 检测 = `command -v dsh` + 常见路径（`~/.npm-global/bin`、`~/.local/bin`、`~/.volta/bin`、`~/.yarn/bin`、`~/.bun/bin`、`/usr/local/bin`、`/opt/homebrew/bin`、`npm prefix -g`、nvm 各版本 bin）+ `dsh web` 进程 + `127.0.0.1:3080` 监听；运行中或端口可达即「已安装且运行中」；卡片显示运行中/已安装/未安装，已安装/运行中按钮为「打开」；检测/安装后自动刷新；Node.js 要求统一 24.9+ |
| 7 | `ui/src/components/HostDialog.tsx`、`ui/src/i18n.ts` | 主机表单协议里没有 RDP，用户无法新建 RDP 主机 | 协议加「RDP 桌面」（默认 3389，RDP 下隐藏私钥/跳板/Agent，只留用户名/密码，提示域账号 `DOMAIN\user`；EN 同步） |
| 8 | `ui/src/components/RdpView.tsx`、`VncView.tsx`、`crates/nexere-rdp` | TOFU 指纹确认/变更阻断与重连状态不一致；尺寸、Unicode 按键/IME、文本剪贴板、重连后残留旧会话 | 统一会话重建路径：TOFU 指纹确认/变更阻断后重连；重连、尺寸自适应（跟随窗口/原始尺寸，最小 640×480、偶数对齐）、Unicode/IME、文本剪贴板双向走统一剪贴板守卫；VNC 重连/Unicode/IME/尺寸同步修复 |
| 9 | `ui/src/components/TerminalView.tsx`、`apps/desktop/src-tauri/src/commands_extra.rs` | 录制保存路径依赖当前目录，`~` 未展开；Windows 覆盖同名文件失败 | `.cast` 保存到用户目录 `~/nexere-session-<时间>.cast`（Windows 为 `%USERPROFILE%` 下），提示显示完整路径；`local_save_text` 展开 `~`/`~\` 且修复 Windows rename 覆盖；新增测试 `local_path_expands_tilde` |
| 10 | `ui/src/components/ProPanels.tsx` | Pro/更新面板当前版本硬编码 0.7.0，与 APP_VERSION 不一致 | 改用 `APP_VERSION`（由 `ui/package.json` 注入），与侧栏/关于一致 |
| 11 | 文档 / 截图 / 软著 / 交付 | 0.9.1 的界面、双语、DSH、RDP、指南、产物尚无文档口径；旧文档仍按 0.9.0 写；截图不含新界面 | README / CHANGELOG / FEATURES / ROADMAP / BUG-REVIEW / ARCHITECTURE / CONTRIBUTING / installer README / 使用说明 对齐 0.9.1；新增 `docs/USER-GUIDE.md`（进便携包，README/使用说明有入口）；`docs/screenshots/` 25 张（0.9.0 的 22 张去掉 `real-run.png`、保留 `split.png`，0.9.1 新增 `light-settings.png`、`tabs.png`、`scrollbar.png`）；内部留档软著材料按 0.9.1 重出（`Nexere_软件说明书_V1.0.pdf` / `Nexere_源程序_V1.0.pdf`，仅本地留档、不公开发布）；旧 0.9.0 产物本地归档 |

## 0.9.0 已修复

| # | 位置 | 问题 | 处理 |
|---|---|---|---|
| 1 | `apps/desktop/src-tauri/src/rdp.rs`、`ui/src/components/RdpView.tsx` | RDP 证书只显示指纹、默认接受自签，指纹变化不拦截；重连会沿用旧会话状态 | 新增独立指纹库 `~/.nexere/rdp_known_hosts.json`：首次成功连接后记录 SHA-256；之后在**发送凭据前**比对，不一致即中止并弹窗展示"已记录 / 当前"两个指纹，取消或"信任新指纹并重连"（显式信任才更新记录）；主动断开 / 失败 / 远端退出都可在视图内重连 |
| 2 | `crates/nexere-rdp/src/lib.rs` | 握手阶段可能长期阻塞，界面停在"正在连接…" | 握手读超时 10s（`HANDSHAKE_READ_TIMEOUT`），超时给出可读错误；覆盖 TCP 与 TLS 两条路径 |
| 3 | `crates/nexere-rdp/src/lib.rs`、`ui/src/components/RdpView.tsx` | RDP 动态尺寸只在手动选档时生效，跟随窗口时不会重算 | `ResizeObserver` 监听容器，按 DPR 换算后调 `rdp_resize`（最小 640×480、宽高偶数对齐）；保留"适应窗口 / 原始尺寸"切换 |
| 4 | `crates/nexere-core/src/vnc.rs` | `request_cut_text` 只发 4 字节头，服务端不认；缺失 `ClientCutText` 的 8 字节头处理 | 补全 `type(1)+pad(3)+length(4)` 头；`request_cut_text` 发长度 0 的 `ClientCutText`；新增 `send_cut_text` 与 `cut_text_message` 单测 |
| 5 | `ui/src/components/VncView.tsx` | 重连会残留旧会话事件；Unicode 按键 / IME 提交 / 尺寸适配缺失 | 一个组件只允许一条当前会话（run 令牌递增并关闭旧后端）；Unicode 按键按 keysym 发送、IME 组合提交后发送、容器尺寸变化同步远端；远端 `CutText` 与本地→远端剪贴板都走统一守卫 |
| 6 | `ui/src/markdown.ts`、`ui/src/components/Preview.tsx`、`apps/desktop/src-tauri/tauri.conf.json` | Markdown 链接 / 图片可注入 `javascript:` 等危险 URL；HTML 预览未隔离；CSP 为空 | 新增 `safeUrl(raw, image)`：先整体拒绝控制字符（含 `java\tscript:` 这类被浏览器忽略的制表/换行），再按白名单放行——链接仅 `http/https/mailto`，图片仅 `http/https` 与 `data:image/(png\|jpe?g\|gif\|webp\|bmp);base64`；链接与图片全部经 `safeUrl`，外部链接统一经系统浏览器（`openExternalUrl`）打开，打不开则复制；HTML 预览改用 `sandbox=""` 的 iframe + `srcDoc`（禁脚本、禁表单、禁同源）；`tauri.conf.json` 落地生产 `csp` 与 `devCsp`（`script-src 'self'`、`frame-src/object-src 'none'`；`img-src` 保留远程 http/https 仅用于 Markdown 远程图片，见结论口径） |
| 7 | `ui/src/clipboard.ts`、`ClipboardGuard.tsx`、`VncView.tsx`、`RdpView.tsx`、`Preview.tsx`、`TerminalView.tsx` | 延迟清空只挂 `copy` 事件，VNC / RDP 的远端→本机写入不计时；多处各自为政 | 统一 `copyText` / `armClipboardClear` / `setClipboardClearSecs`；任何主动写剪贴板（含远端 CutText / RDP 剪贴板 / 复制按钮 / 右键复制）都从最后一次重新计时 |
| 8 | `ui/src/App.tsx`、`TerminalView.tsx` | 终端连接失败 / 断线只有全局提示；切标签会卸载面板丢失状态；点失败标签只切换不重连 | 标签常驻（非激活仅 `display:none`，保留滚动历史 / 远端画面 / 文件面板）；失败 / 断线在终端内联显示原因 + "重连"按钮；点失败或已断开标签即重连；分屏 `splits` 与 `splitsRef` 同步，关主标签 / 主会话退出时同步清理 |
| 9 | `ui/src/App.tsx` | 分屏会话在关闭主标签 / 主会话退出后仍残留，尺寸与输入事件可能串 | 分屏随主会话生命周期回收；`split` 增删与主标签关闭走同一清理路径 |
| 10 | `ui/src/components/Preview.tsx` | 有未保存改动时切换文件 / 退出编辑会静默丢弃 | `onDirtyChange` 上报脏状态，切换预览目标前弹确认；仍不拦"关闭标签 / 关闭窗口"（见限制） |
| 11 | `apps/desktop/src-tauri/src/lib.rs` | `list_hosts` 把密码 / 私钥口令原样发给 WebView，前端状态里常驻明文；表单回写会覆盖真实凭据 | `redact_host_secrets` 递归清空主机及跳板机的密钥材料后才返回；保存 / 测试前由后端按主机 id 从凭据库补回空密钥（`host_of` / 测试命令）；表单空口令表示"保留原值" |
| 12 | `apps/desktop/src-tauri/src/commands_extra.rs` | 图片预览先判 NUL / 控制字符，PNG / JPEG 等天然含 `0x00` 被误判为二进制 | 先按文件头 magic 判 PNG/JPEG/GIF/BMP/WebP（`image_kind`），再判 NUL / 控制字符；补单测 |
| 13 | `apps/desktop/src-tauri/src/ops.rs` | `vault_import` 只替换磁盘文件，内存仍是旧库，导入后界面与命令继续用旧凭据，甚至写回覆盖新库 | 导入前备份 `.nxr.bak`；导入成功后清空内存旧库并关闭 SSH/SFTP/VNC/RDP/FTP/串口/Telnet 全部会话（与 `lock_vault` 同一套清理），前缀校验失败不落盘 |
| 14 | `crates/nexere-core/src/known_hosts.rs` | 指纹库文件损坏时被当成"首次运行"，静默重新 TOFU，等于绕过失败关闭 | 解析失败不做首次运行：复制为 `<file>.corrupt-<秒级时间戳>` 留证，保留原文件，记录加载错误并拒绝连接 / 停止自动记录新指纹；下次保存不会覆盖损坏文件；支持 `NEXERE_KNOWN_HOSTS` 定向测试；补单测（损坏拒绝 + 留备份） |
| 15 | `crates/nexere-core/src/zmodem.rs`、`apps/desktop/src-tauri/src/zmodem_shell.rs` | ZMODEM 帧格式与 lrzsz 不一致（头/长度/CRC/二进制头/名称转义），真实 `sz` 可能对不上；仅接收方向接线 | 按 lrzsz 线格式重写：ZPAD/ZDLE 转义、14 位十六进制头、类型与位置小端、CRC16（含 CRC 校验 `0x89A1897F` 回归）、二进制头、ZFILE 名称转义与八进制元数据；新增 6 个线格式单测；接收（远端 `sz` 下载）可用，发送方向（对端 `rz`）`WantSend` 仍为空实现 |
| 16 | `apps/desktop/src-tauri/src/ops.rs` | `ssh_push_key` 直接追加写，写一半失败会破坏 `authorized_keys`；同密钥不同注释会重复追加 | 先写临时文件再 `rename` 覆盖；按密钥 blob 判重（忽略注释与选项）；保留既有内容与权限（chmod 700/600）；补单测 |
| 17 | `ui/src/App.tsx`、`ui/src/components/Icons.tsx`、i18n | 重连按钮缺图标 / `IconRefresh` 未使用导致 `tsc` 失败；中英缺键；可访问性基础项缺失 | `IconRefresh` 用于重连按钮；补齐 i18n 缺键（中英同键）；a11y 基础项（标签按钮可键盘操作、图标按钮 `aria-label` / `title`） |
| 18 | `ui` / 文档 / 构建 | 版本号漂移（`ui/package-lock.json` 根两处仍 0.7.3、FEATURES 头部仍 v0.7.3、ROADMAP 停在 v0.4）、README "Windows 无预编译包"与 `dist/` 现状矛盾、BUG-REVIEW 限制过期、截图旧名 / 旧版本、软著 PDF 仍为旧品牌、各文档对 CSP/CI/安装包口径描述互相矛盾 | 版本 8 处统一 0.9.0（根 `Cargo.toml`、桌面端 `Cargo.toml`、`tauri.conf.json`、`ui/package.json`、`ui/package-lock.json` 根两处、nsi 的 `PRODUCT_VERSION` / `VIProductVersion`）；README / CHANGELOG / FEATURES / ROADMAP / BUG-REVIEW / ARCHITECTURE / CONTRIBUTING / installer README / 使用说明 全面对齐 0.9.0；22 张截图重拍（旧 22 张去掉 `real-run.png`、新增 `split.png`，RDP 为演示模式占位）；内部留档软著材料重出为 Nexere 版（见"仍然存在的限制"第 3 条） |
| 19 | `installer/nexere.nsi` | 源文件 / `OutFile` / 图标走相对路径，依赖 makensis 当前目录；打包脚本与校验缺失；便携包无脚本 | 全部路径改用 `${__FILEDIR__}`（`OutFile`、`MUI_ICON`、`MUI_UNICON`、`File` 源）；便携包/安装包/公共校验脚本化（`installer/build-portable.ps1`、`build-installer.ps1`、`common.ps1`）；构建前校验 nsi 版本、目标 exe 版本与新鲜度；产物旁生成 `.sha256`，便携包内附 `SHA256SUMS.txt` 并自检；nsi 保持 UTF-8 with BOM（NSIS 3.13 必需）；`.gitignore` 补 `dist/`、`*.exe`、`*.zip`、`*.sha256`（发布产物不入库） |
| 20 | `.github/workflows/ci.yml`、`build.yml`、`release.yml` | CI 只跑测试，不校验版本/文档；release 不产出 Windows 安装包与便携包；`build.yml` 与 `release.yml` 都在各平台打包，口径与"仅 Windows 预编译"冲突 | ci 增加 `docs` job（`Assert-VersionConsistency` + `Assert-DocsSync`），`rust`/`desktop` job 补 Linux 依赖（`libasound2-dev libudev-dev libxdo-dev` 等）并统一 `custom-protocol`；`release.yml` 只在 `windows-latest` 调用 `build-portable.ps1` + `build-installer.ps1`，把 setup.exe / portable.zip / `.sha256` 挂到 Release（0.9.0 时为 Draft；0.9.3 起改为构建后直接发布非 draft Release，由维护者确认后手动打 tag 触发）；`build.yml` 改为仅 `workflow_dispatch` 的备用 Tauri 打包（不发布）；CI 未在本机实际跑过（无 git 仓库），已在 `installer/README.md` 注明 |
| 21 | `README.md`、`使用说明.txt` | README 两处写"许可证 MIT"，而 `LICENSE`、`Cargo.toml`、使用说明均为 AGPL-3.0-or-later；使用说明仍写"Linux deb 安装包 / macOS CI 构建"，数据目录漏 `rdp_known_hosts.json` | README 许可证改为 AGPL-3.0-or-later；使用说明系统要求改为"Windows 预编译 + Linux/macOS 源码构建"，数据目录区分 `known_hosts.json`（SSH）与 `rdp_known_hosts.json`（RDP），补 ZMODEM 仅接收的限制 |

## 0.8.0 历史（已归档）

0.8 是"换名 + 体检 + 首次打包"版本，主要内容保留在 `CHANGELOG.md` 的 0.8.0 条目：

- Kestrel / Goshawk → **Nexere**：5 个 crate 目录、包名、lib 名、命令、bundle id（`dev.nexere.terminal`）；数据目录 `~/.kestrel` → `~/.nexere` 自动迁移；凭据库 `.kstr` → `.nxr`、magic `KSTR` → `NXRE`（继续接受 `KSTR` / `GSHK`）。
- 体检修复：vault 测试构造缺字段、RDP 虚拟键码→扫描码全表、`lock_vault` 补 VNC/RDP/FTP/串口/Telnet、ZMODEM 元数据八进制与 mtime、Telnet 端口 0→23、clippy 9 处、串口波特率入口。
- 打包阶段修复：`beforeDevCommand`/`beforeBuildCommand` 路径、release 加载 devUrl 白屏（`custom-protocol` feature）、界面版本号硬编码、主密码可为空。
- 当时的限制（MSI 未做、fat LTO 崩溃、软著 PDF 仍为 Kestrel、23 张截图旧名、主 chunk 651 kB）在本轮逐项处理：截图已重拍（0.9.0 为 22 张，0.9.1 为 25 张，0.9.2 为 37 张，0.9.3 为 38 张）、内部留档软著材料已重出 Nexere 版、主 chunk 约 696 kB（gzip 约 205 kB，仍超 Vite 提示线；以当次打包日志为准）；MSI 与 fat LTO 见下节。

## 仍然存在的限制 / 待决策

1. **Windows 的 MSI（WiX）没做**：与 0.8 相同，当前只出 NSIS 安装包 + 免安装 zip；要 MSI 再单独搭 WiX 工具链。
2. **本机 fat LTO 会崩 rustc**（32 核 / 16 GB，`STATUS_HEAP_CORRUPTION`）。构建请用 `CARGO_PROFILE_RELEASE_LTO=thin` 且 `-j 6~8`（脚本已默认如此）。
3. **软著登记材料为内部留档，不公开发布**：本地保留 V1.0 口径的 Nexere 版（软件说明书 + 源程序节选，含 `Nexere` 源码与截图，对应软件 0.9.1），不进入公开仓库与便携包。0.9.2（右键/剪贴板/下载/多选/市场停止/性能条/对比度/RDP 可用性等界面交互）与 0.9.3（开源发布/更新通道/隐私清理）不改变软著所载功能与源码结构，故 0.9.3 不重生成、不随公开发布；若重新申报，按当时版本重出。旧 Kestrel 材料仅本地归档，不再作为申报/交付材料。
4. **RDP TOFU 记录管理**：暂无"查看/删除已记录 RDP 指纹"的界面，需手动编辑 `~/.nexere/rdp_known_hosts.json` 或删条目；删除后重新连接会再次走首次信任确认。
5. **ZMODEM 上传未接入终端**：核心层 `crates/nexere-core/src/zmodem.rs` 的 `Sender` 有单测与回环，终端侧只接入了接收方向（远端 `sz` 下载）；远端 `rz` 时 `zmodem_shell.rs` 的 `Action::WantSend` 仍为空实现。
6. **Preview 的未保存确认只覆盖"切换文件 / 退出编辑"**：直接关闭标签或关闭窗口仍可能丢改动（需后续接 `onCloseRequested`）。
7. **未做**：RDP 多屏 / VNC ZRLE/Tight / X11 转发 / RDP 图片与文件剪贴板 / 自动下载安装更新 / 移动端 / 插件机制，已列入 `ROADMAP.md` 的 v0.10 / v1.0。更新只做"检查版本 + 跳转下载页 + 百度网盘手动入口"，不自动下载/替换/安装。
8. **前端主 chunk 约 696 kB**（gzip 约 205 kB，Vite 口径；0.9.2 构建记录，0.9.3 以构建日志为准）仍超过 Vite 500 kB 提示线，不影响运行；要消掉可对 xterm / ironrdp 相关面板做动态 import。
9. **Linux / macOS 无预编译包、未在本机实际跑过 CI**：0.9.3 只交付 Windows 的 setup.exe 与 portable.zip；Linux/macOS 仅提供源码构建说明（见 `README.md` / `installer/README.md`）。`release.yml` 只在 `windows-latest` 构建发布；`ci.yml` 的 linux / desktop job 与 `build.yml` 未在本机 git 仓库实际运行过，首次以 Actions 日志校准系统依赖版本。
10. **WebView2**：Windows 10/11 通常自带；安装前检测到缺失时给出微软官方下载页，不自动联网安装。
11. **界面语言残留**：0.9.1 已覆盖动态文案（EN 581 key、缺键 0），0.9.2 补齐右键菜单、多选批量、下载/剪贴板提示、市场停止与 RDP 内联提示等新文案；0.9.3 补齐更新面板/手动更新入口文案；快捷键速查面板等个别历史硬编码文案仍可能为中文；如遇遗漏按 `i18n.ts` 的 key 补齐即可。
12. **未纳入 0.9.2 的低优先级后端加固项**：批量执行超时/输出上限与 `batch_cancel` 真实取消、锁库时清空 `tunnels` 及 forward 半关闭、Telnet close 读循环退出、Web 端 token TTL/下载头加固。这些项不影响已验收功能，留在后续迭代处理；0.9.2 已处理应用市场窗口/隧道清理与下载落点相关路径。
13. **右键菜单与系统剪贴板的边界**：应用内右键菜单仅在桌面端生效，纯浏览器版使用浏览器默认菜单；可编辑输入框保留系统粘贴菜单；系统剪贴板读写依赖桌面会话，纯浏览器环境回退浏览器剪贴板 API；下载同名直接覆盖、不做逐文件确认。
14. **窄屏 / 缩放**：125% / 150% 用 1152 / 960 宽窗口模拟验证；极端窄窗口下仅保证标签、会话、演示、主题/设置、CPU / MEM / NET 数值与主要操作不消失，次要说明与图表会隐藏；不保证所有信息同屏可见。
15. **更新检查的边界**：依赖公开的 GitHub Releases API（未认证约 60 次/小时/IP 限流；网络不通时引导手动更新/百度网盘）；只比较版本并给链接，不做签名校验、不自动下载安装。mock 验证当前=最新=0.9.3 时显示「已是最新版本 0.9.3」且默认仓库为 `cookiesky01/Nexere`；真实 API 已核对返回 `v0.9.3` 非 draft Release，客户端真实联网点击检查更新仍需在安装版桌面会话中手动核对一次。
16. **开源协作与发布**：日常修改不自动 push、打 tag、创建 Release 或上传；发布由维护者确认后手动推送 `v*` tag，`release.yml` 用 `GITHUB_TOKEN` 创建非 draft Release；`workflow_dispatch` 只构建 artifact（选中 tag ref 才发布）。0.9.3 首次 Actions 实跑通过（CI 6/6；Release 成功；5 资产齐全，哈希自检一致）；后续以 Actions 日志与 Release 附件为准。
17. **文档站**：<https://nexere.readthedocs.io/> 由 `docs/` 构建（`mkdocs.yml` / `.readthedocs.yaml` / `docs/requirements.txt`）；本地 `mkdocs build --strict` 已通过；RTD 项目 `nexere` 已关联仓库（默认分支 `main`），但截至发布完成仍为 0 次构建/0 个版本，需维护者在 RTD 后台点击 **Build version**（或确认 GitHub 集成/webhook）触发首次构建；首次构建前站点仍 404。
18. **公开仓库边界**：原始探针/截图/报告、软著材料、设计稿、本地脚本、临时审计产物，以及 `dist/`、`target/`、`ui/dist/`、`.venv-docs/`、`site/` 等构建/站点产物均为本地留档或本机产物，不入公开仓库；公开文档只引用公开路径（`docs/EVIDENCE-0.9.3.md`、`docs/screenshots/`、`docs/RELEASE.md` 等）。

## 安装包与便携包怎么做出来的

不依赖 Tauri 自举 NSIS（0.8 记录：它会下载 `nsis-3.13.zip`，但改名为 `%LOCALAPPDATA%\tauri\NSIS` 时必报 `拒绝访问 (os error 5)`），改为手写 `installer/nexere.nsi` + 本机 makensis：

```powershell
# 一条命令：构建 UI + CLI + Web + 桌面端 → 便携 zip → 安装包（含版本/文档/新鲜度校验）
cd installer
.\build-portable.ps1
.\build-installer.ps1
```

- **正式产物**：0.9.3 的 `Nexere_0.9.3_x64-setup.exe`、`Nexere_0.9.3_x64-portable.zip` 与各自 `.sha256` 由 GitHub Actions 在维护者确认后手动推送的 `v0.9.3` tag 上构建并发布到 GitHub Releases；**公开文档不写死本地产物大小/SHA-256**，一律以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准（0.9.2 及更早为开源前的本地自检构建，仅本地归档，不公开发布）。
- **安装包行为**：per-user 装到 `%LOCALAPPDATA%\Programs\Nexere`，免管理员；MUI2 中文向导；开始菜单 + 可选桌面快捷方式；写 HKCU 卸载项；装前检测 WebView2，缺失时弹窗引导下载并中止安装；带 exe 版本资源（`VIProductVersion` / `FileVersion` / `ProductVersion`）；卸载清理安装目录 / 快捷方式 / 注册表；**不删除** `%USERPROFILE%\.nexere` 用户数据目录。
- **便携包内容**：`Nexere.exe`（桌面端）、`nexere-cli.exe`、`nexere-web.exe`、`README.md`、`CHANGELOG.md`、`LICENSE`、`使用说明.txt`、`docs/USER-GUIDE.md`、`docs/FEATURES.md`、`docs/EVIDENCE-0.9.3.md`、`docs/screenshots/`（38 张）、`SHA256SUMS.txt`；解压即用、不写注册表。原始探针/截图/报告等内部留档不进 zip、不进公开仓库。
- **校验**：两个产物旁各生成 `.sha256`；便携包内 `SHA256SUMS.txt` 覆盖除自身外的全部文件（逐文件校验 missing=[]、bad=[]；0.9.2 历史值为 zip 48 个文件、覆盖 47 个，0.9.3 以当次 Release 实际构建为准）。README 不写 zip 自身哈希（zip 内含 README，回填后哈希会变，无法自含），校验以 `.sha256` / 包内 `SHA256SUMS.txt` 为准。`docs/EVIDENCE-0.9.3.md` 随 zip 分发，其哈希及包内 README / USER-GUIDE 哈希均由当次 Release 产物决定，不在公开文档写死。
- **旧包归档**：0.8.0–0.9.2 的 `Nexere_*_x64-setup.exe` / `Nexere_*_x64-portable.zip` 已移至本地 `dist\archive\` 留档（不入公开仓库）；`dist\` 顶层只保留当前版本。
- **Windows 兼容**：`nexere-web.exe` / `nexere-cli.exe` 是独立 console 程序；桌面端为 GUI 子系统（`#![windows_subsystem = "windows"]`）。
- 版本号 **8 处**一致：根 `Cargo.toml`、`apps/desktop/src-tauri/Cargo.toml`、`tauri.conf.json`、`ui/package.json`、`ui/package-lock.json`（根 `version` 与 `packages[""].version` 两处）、`installer/nexere.nsi` 的 `PRODUCT_VERSION` 与 `VIProductVersion`；构建脚本与 CI 会校验。
- **命令行程序名**：便携包内是 `nexere-cli.exe`（由 `target\release\nexere.exe` 改名），`nexere-web.exe` 为 Web 服务；文档中的 `nexere` 指加入 PATH 后的等价命令。

## 复验命令

```powershell
# 在仓库根目录（PowerShell）；本机 Rust 未进 PATH 时先加载 rustup 的 env.ps1（如 %USERPROFILE%\.cargo\env.ps1）
. .\installer\common.ps1
Assert-VersionConsistency -Version 0.9.3 -RepoRoot (Get-Location)
Assert-DocsSync -Version 0.9.3 -RepoRoot (Get-Location)

cargo test --workspace --offline               # 108 项：rdp 22 + core 78 + vault 7 + doctest 1
cargo clippy --workspace --all-targets --offline -- -D warnings

cd ui
npm run build                                  # tsc --noEmit && vite build; cd ..

cd apps\desktop\src-tauri
cargo test --lib --offline                     # 桌面端 36 项单独跑，不并入 workspace 计数
cargo clippy --all-targets --offline -- -D warnings
$env:CARGO_PROFILE_RELEASE_LTO="thin"; $env:CARGO_BUILD_JOBS="6"
cargo build --release --features custom-protocol     # 缺 feature 就会退化成连 devUrl
cd ..\..\..

cd installer
.\build-portable.ps1                           # 便携包 + .sha256（本地自检）
.\build-installer.ps1                          # 安装包 + .sha256（makensis 自动探测）
```

0.9.3 只发布 Windows 预编译包；Linux / macOS 不提供 deb / AppImage / dmg，只能按 `README.md` 与 `installer/README.md` 的「从源码构建」在对应系统上编译（Tauri 不支持交叉编译）。CI 的 `build.yml` 仅手动试编译三平台 Tauri bundle，`release.yml` 只在 `v*` tag 上发布 Windows setup / portable（`workflow_dispatch` 仅构建 artifact）；两者均以 GitHub Actions 日志为准（未在本机实际运行）。

0.9.3 的测试、探针、审计、RDP、更新器与交付验证摘要见 [`docs/EVIDENCE-0.9.3.md`](EVIDENCE-0.9.3.md)；原始探针/截图/报告为内部留档，不公开发布。复验时先跑 `installer/common.ps1` 的 `Assert-VersionConsistency` / `Assert-DocsSync` / `Assert-ArtifactFresh` 再执行上面的命令；0.9.2 的回归结果已并入 `EVIDENCE-0.9.3.md`。