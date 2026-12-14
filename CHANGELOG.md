# 更新日志

版本号跟 `Cargo.toml` 的 workspace version 一致，打包时从这里抄 release notes。

## 0.9.3 — 2026-12-15

一句话：开源发布与更新通道——公开 GitHub 仓库（AGPL-3.0-or-later）、
“检查更新 + 百度网盘手动更新”入口、Read the Docs 文档站、GitHub Actions 发布链路与文档/隐私清理。

### 新增与改进

- **开源发布**：仓库公开为 `https://github.com/cookiesky01/Nexere`，许可证 AGPL-3.0-or-later；问题反馈走
  GitHub Issues；文档站 <https://nexere.readthedocs.io/>（由 `docs/` 构建）；README / Releases / 文档站外链用
  完整 URL，`docs/` 内互链用同目录相对路径（`FEATURES.md`、`USER-GUIDE.md` 等）。
- **检查更新**：设置 → 版本显示当前版本（`APP_VERSION`）；「检查更新」查询 GitHub Releases 最新版本
  （`https://api.github.com/repos/cookiesky01/Nexere/releases/latest`，12 秒超时，不经过任何中转服务）；
  默认仓库 `cookiesky01/Nexere`，旧配置里的 `nexere-ssh/nexere` 自动迁移；当前即最新时显示「已是最新版本 0.9.3」并保留默认仓库说明，
  有新版本时显示「发现新版本 x.y.z / 前往下载页」并附更新摘要；只比较版本与给链接，**不自动下载、不自动安装**。
- **手动更新入口**：GitHub 访问不畅时，版本区提供「手动更新（百度网盘，提取码 2026）」链接
  （<https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026>），手动下载安装包覆盖安装；提取码 2026。
- **发布链路**：`release.yml` 在维护者确认后手动推送的 `v*` tag 上于 `windows-latest` 构建 setup / portable / `.sha256` /
  `SHA256SUMS.txt`，由 `GITHUB_TOKEN` 创建/更新**非 draft** Release（`make_latest`）；`workflow_dispatch` 仅构建并上传
  Actions artifact，仅选中 `v*` tag ref 时才发布；`build.yml` 仅手动试编译；**推送/发布由维护者确认后手动执行，
  CI 不自动推送，客户端与脚本不上传任何本地文件或改动**。本地产物仅作自检（`dist/` 不入库），公开文档不写死
  本地产物大小/SHA，校验统一以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准。
- **隐私与公开边界**：公开仓库不包含本地证据探针/截图/报告、软著登记材料、设计稿与本地脚本；
  `docs/EVIDENCE-0.9.3.md` 只写可复现命令与关键结果；文档/截图去除本机路径与机器名；软著材料改为内部留档
  （不公开发布）。
- **文档与截图**：`docs/EVIDENCE-0.9.3.md` 取代 0.9.2 证据索引并汇总 0.9.2 回归摘要；截图 37 → **38 张**
  （新增 `update.png`：设置 → 版本，当前 0.9.3、GitHub Releases 检查更新与百度网盘手动更新入口）；
  README / CHANGELOG / FEATURES / ROADMAP / BUG-REVIEW / ARCHITECTURE / CONTRIBUTING / installer README /
  使用说明 / USER-GUIDE 对齐 0.9.3 与开源口径；USER-GUIDE 增补更新与开源章节；`使用说明.txt` 与 installer README
  更新发布/更新通道说明。

### 测试

- `cargo test --workspace --offline`：**108** 项通过 / 0 失败（与 0.9.2 基线一致）；
  桌面端 `cargo test --lib --offline`：**36** 项通过 / 0 失败（0.9.2 基线 35 + 新增
  `update_repo_defaults_to_project` 更新器默认仓库用例）。
- `cargo clippy --workspace --all-targets --offline -- -D warnings`、桌面端同命令、`npm run build`（tsc + vite）通过。
- 0.9.2 回归：审计 18 个视图 × 亮/暗主题 0 横向溢出；交互探针 26/26 通过；RDP 预览 83/83、开发 45/45 通过
  （详见 `docs/EVIDENCE-0.9.3.md`）。
- 更新器 mock 验证：当前=最新=0.9.3 时显示「已是最新版本 0.9.3」并保留默认仓库说明；默认仓库 `cookiesky01/Nexere`；百度网盘手动入口可见。
- 文档/构建校验：`Assert-VersionConsistency`（8 处 = 0.9.3）、`Assert-DocsSync`、`Assert-ArtifactFresh` 通过；
  本地 setup / portable 自检通过（最终产物以 Release 附件为准）。
- 发布链路首次实跑：CI 6/6 通过；`v0.9.3` Release 成功，5 个资产齐全，`SHA256SUMS.txt`、`.sha256` 与下载资产核对一致，
  便携包 48 项清单校验通过；发布记录见 `docs/EVIDENCE-0.9.3.md` §7。

## 0.9.2 — 2026-12-15

一句话：右键菜单与系统剪贴板、下载默认落点 `~/Downloads`、侧栏多选与批量执行/批量删除、
应用市场“停止”与 DSH 按实际端口/token 打开、性能条窄屏/缩放适配、筛选胶囊对比度修复、
RDP 认证失败/断线内联提示与证书变更确认。

### 新增与改进

- **右键菜单体系**：终端区（复制 / 粘贴 / 全选 / 清屏 / 搜索 / 回到最新输出）、文件/目录条目（沿用上传/下载/
  重命名/删除/压缩/解压/属性等并统一“粘贴”）、文件区空白（粘贴 / 新建文件夹 / 刷新 / 回到根目录）、
  侧栏主机（沿用连接/编辑/复制地址/删除并加多选/批量）；其它空白区不弹原生菜单；全局屏蔽 WebView
  默认菜单，可编辑输入框保留系统粘贴菜单。
- **下载落点与打开文件夹**：本地窗格默认打开 `~/Downloads`（不存在自动创建，失败回退 home）；下载落点 =
  本地窗格当前目录；传输条显示 `→ ~/Downloads/文件名` 与「打开文件夹」；同名文件直接覆盖（保持原行为）。
- **系统剪贴板**：新增后端 `clipboard_read` / `clipboard_write`；终端与文件面板的复制/粘贴优先走系统剪贴板，
  失败时回退并提示；空剪贴板提示“剪贴板为空”；复制成功沿用“已复制”，读取/写入失败不静默；跨窗格、本机、
  远端与 FTP 一致可用。
- **侧栏多选与批量**：标题栏新增「多选」开关；`Ctrl`/`Meta` 点选、`Shift` 范围选；批量条提供
  “已选 N 台 / 批量执行 / 删除 / 取消”。批量执行 = 关闭应用市场并打开运维台「批量执行」且预选这些主机；
  批量删除 = 一次确认、关闭相关标签、逐台删除、失败汇总；普通点击打开主机并清空选择，多选模式下点击为勾选。
- **应用市场“停止”与 DSH 打开**：运行中卡片/详情新增「停止」（停止服务并关闭该应用打开的窗口/隧道，
  停止后刷新探测）；「打开」改用 WebviewWindow 并记录，DSH 以 `--no-open` 启动、从 `~/.nexere/dsh.log`
  解析实际监听端口与 `?token=` 拼本地转发 URL；打开失败清理隧道；`market_close` 只关闭本地转发，窗口 X 可关闭。
- **性能条与缩放**：状态栏保留连接数 / 尺寸 / CPU / MEM / NET + 迷你曲线；窄屏与 125% / 150% 缩放下
  优先隐藏曲线、尺寸等次要项，CPU / MEM / NET 数值不消失、不重叠；监控大图保留完整曲线。
- **对比度**：`全部` 等筛选胶囊 `.chip.on` 改为实心强调色底 + 白字（≥4.5:1）；亮/暗主题下其余低对比项一并修复。
- **RDP 可用性**：认证失败/断线在标签内内联提示并可重连；证书变化弹窗「取消 / 信任新指纹并重连」；
  分辨率切换、适应 / 1:1 / 全屏；剪贴板同步提示；窗口失焦/隐藏时释放按键与鼠标。
- **其它**：标签栏溢出与激活可见、运维台/市场返回原终端、终端自定义滚动条、亮色输入框、中英双语继续补全
  （右键菜单、多选批量、下载/剪贴板提示等新文案）、DSH 检测（`command -v` + 常见路径 + 运行态）。

### 文档与交付

- 界面截图从 25 张增至 **37 张**：25 张按 0.9.2 界面重拍 + 12 张新增（`ctx-terminal.png`、`ctx-file.png`、
  `ctx-blank.png`、`download-dest.png`、`multi-select.png`、`market-stop.png`、`market-dsh.png`、`perfbar.png`、
  `scale-125.png`、`scale-150.png`、`contrast-light.png`、`contrast-dark.png`）。
- 验证证据索引（0.9.2 的测试、探针、RDP 与审计结果已汇总进 [`docs/EVIDENCE-0.9.3.md`](docs/EVIDENCE-0.9.3.md)）；
  `docs/USER-GUIDE.md` 同步 0.9.2 操作与 FAQ；README / FEATURES / BUG-REVIEW / ROADMAP / ARCHITECTURE /
  CONTRIBUTING / `installer/README.md` / `使用说明.txt` 口径同步。
- 版本统一 **0.9.2**（8 处：根 `Cargo.toml`、桌面端 `Cargo.toml`、`tauri.conf.json`、`ui/package.json`、
  `ui/package-lock.json` 根两处、`installer/nexere.nsi` 的 `PRODUCT_VERSION` 与 `VIProductVersion`）；
  便携包加入验证证据索引，`docs/screenshots/` 37 张随包更新（本地自检 zip 共 48 个文件，
  `SHA256SUMS.txt` 覆盖其余 47 个文件）。
- 发布产物：0.9.2 为开源前的本地构建自检（`dist/Nexere_0.9.2_x64-setup.exe` 与
  `dist/Nexere_0.9.2_x64-portable.zip`，同目录 `.sha256`；本地归档，不入公开仓库）；0.9.3 起公开产物统一以
  GitHub Releases 附件与 `SHA256SUMS.txt` / `.sha256` 为准，文档不写死本地产物大小与哈希。
- 软著登记材料为内部留档（不随公开仓库/便携包发布）；本轮不重生成，材料仍对应 V1.0 的 0.9.1 口径。

### 测试

- `cargo test --workspace --offline`：**108**（分项见 `docs/EVIDENCE-0.9.3.md` 的 0.9.2 回归摘要）；
  桌面端 `cargo test --lib --offline`：**35**（单独跑，不并入 workspace 计数）。
- `cargo clippy --workspace --all-targets --offline -- -D warnings` 与桌面端同命令、`tsc --noEmit`、`vite build` 全绿。
- 文档/构建校验：`Assert-VersionConsistency`（8 处）、`Assert-DocsSync`、`Assert-ArtifactFresh` 通过；
  安装包 / 便携包由 `installer/build-*.ps1` 重新生成并做 PE 版本与 zip 自检。

## 0.9.1 — 2026-12-15

一句话：界面与交互打磨——标签栏溢出/横向滚动与当前标签自动滚入视野、终端自绘常显滚动条、
运维台/应用市场「返回终端」、亮色主题输入框修复、中英双语补全、远程桌面（RDP）入口与可用性修复；
新增图文用户指南 `docs/USER-GUIDE.md`。

### 新增与改进

- **标签栏**：多标签溢出/裁切修复；标签栏可横向滚动（滚轮/拖动），切换或新建标签时当前标签自动滚入视野；
  右键"关闭其他标签 / 关闭全部标签"与 `Ctrl W` 保持不变。
- **终端滚动条**：新增**常显自绘滚动条**（右侧 6px 拇指，可拖动/点击轨道），解决 Windows 11 / Edge 下
  overlay 滚动条在暗色终端里不可见、无法拖拽的问题；配合工具栏「回到最新输出」跳回底部。
- **返回终端**：运维工具台、应用市场新增「返回终端」；点击任意标签或侧栏主机也会自动关闭浮层回到终端。
- **远程桌面入口**：新增/编辑主机的协议列表加入「RDP 桌面」（默认端口 3389）；RDP 下自动隐藏私钥、跳板机、
  SSH Agent 转发，只保留用户名/密码，并提示域账号写成 `DOMAIN\user`。
- **远程桌面修复**：RDP 的 TOFU 指纹确认、断线重连、动态尺寸、键盘输入与文本剪贴板问题随本轮修复；
  VNC/RDP 重连后状态与尺寸保持一致。
- **DeepSeek Harness 检测与打开**：
  - 检测不再只看 `command -v dsh`：补齐 `~/.npm-global/bin`、`~/.local/bin`、`~/.volta/bin`、`~/.yarn/bin`、`~/.bun/bin`、
    `/usr/local/bin`、`/opt/homebrew/bin`、`npm prefix -g` 与 nvm 各版本 bin，并检查 `dsh web` 进程与 `127.0.0.1:3080` 监听；运行中或端口可达即视为已安装且运行中，
    即使 `dsh` 不在 PATH 也能正确显示。
  - 修复 `pgrep -f 'dsh web'` 误命中探测脚本自身导致"运行中"恒为真的问题；卡片按"运行中 / 已安装 / 未安装"
    显示，已安装/运行中按钮为「打开」；检测、安装完成后自动刷新；打开时使用解析到的 `dsh` 可执行路径。
  - Node.js 要求统一为 **24.9+**（安装 dsh 前检查版本并给出可读提示）。
- **中英双语补全**：设置、标签栏、协议名、应用市场分类、主题/语言下拉、RDP/VNC/运维台/应用市场等动态文案
  走 `t()`（EN 581 key、缺键 0）；个别历史硬编码文案仍可能残留中文。
- **亮色主题**：设置、AI、同步、Pro/更新面板的输入框、下拉框恢复浅色配色（此前残留深色底）。
- **预览未保存守卫**：编辑后切换文件、退出编辑或切换预览目标前确认；直接关闭标签/窗口仍可能丢改动（见限制）。
- **本地文本保存**：`local_save_text` 展开 `~` / `~\` 为用户目录，并修复 Windows 下覆盖已有文件时的 rename 失败；
 终端录制 `.cast` 保存到用户目录（`~/nexere-session-<时间>.cast`），提示条显示完整路径。
- **版本号显示**：设置 → Pro/更新面板的当前版本改用 `APP_VERSION`（此前一处硬编码 `0.7.0`）。

### 文档与交付

- 新增 [`docs/USER-GUIDE.md`](docs/USER-GUIDE.md)：面向使用者的图文指南（安装、主机、终端、文件、预览、VNC/RDP、
  运维台、应用市场、AI/同步/审计、设置、快捷键、数据迁移、FAQ、已知限制），README / `使用说明.txt` 已加入口。
- 界面截图从 22 张增至 **25 张**：新增 `light-settings.png`、`tabs.png`、`scrollbar.png`；`ops.png`、`market.png`
  等按 0.9.1 界面重拍，RDP 仍为演示模式占位画面。
- 版本统一 **0.9.1**（8 处：根 `Cargo.toml`、桌面端 `Cargo.toml`、`tauri.conf.json`、`ui/package.json`、
  `ui/package-lock.json` 根两处、`installer/nexere.nsi` 的 `PRODUCT_VERSION` 与 `VIProductVersion`）；
  便携包新增 `docs/USER-GUIDE.md`，`docs/screenshots/` 随包更新（zip 共 35 个文件）。
- 内部留档软著材料（`gen_manual.py` / `gen_source.py`，不入公开仓库）的 `APP_VERSION` 更新为 0.9.1 并重出 PDF
  （软件说明书 24 页、源程序 60 页）。
- 发布产物：`dist/Nexere_0.9.1_x64-setup.exe`（4,392,386 字节，SHA-256 `905ed90ea428773558330616c62fc6f3f22f3cd0bbecf09db01f23f7d70bf8b5`）与
  `dist/Nexere_0.9.1_x64-portable.zip`（约 18.8 MB，SHA-256 见同目录 `.sha256`）；README 下载表已回填。

### 测试

- `cargo test --workspace --offline`：**106**（分项：core 76 / vault 7 / rdp 22 / CLI 0 / web 0 / doctest 1）；
  桌面端 `cargo test --lib --offline`：**24**（单独跑，不并入 workspace 计数）。
- `cargo clippy --workspace --all-targets --offline -- -D warnings` 与桌面端同命令、`tsc --noEmit`、`vite build` 全绿。
- 文档/构建校验：`Assert-VersionConsistency`（8 处）、`Assert-DocsSync`、`Assert-ArtifactFresh` 通过；
  安装包 / 便携包由 `installer/build-*.ps1` 重新生成并做 PE 版本与 zip 自检。

## 0.9.0 — 2026-12-15

一句话：安全与稳定性收口——RDP 证书指纹 TOFU、预览 XSS 修复与 CSP 落地、剪贴板延迟清除统一、
终端标签常驻/内联重连、分屏会话生命周期、凭据不进 WebView；同时补齐 Windows 安装包 / 便携包
构建脚本、CI 文档同步校验、内部留档软著材料重出与 22 张截图重拍。

### 安全

- **RDP 证书 TOFU**：RDP 连接首次成功时记录服务端证书 SHA-256 到独立的
  `~/.nexere/rdp_known_hosts.json`；之后在**发送凭据前**比对指纹，变化即中止握手并弹窗展示
  "已记录 / 当前"指纹，只有显式点"信任新指纹并重连"才更新记录。指纹文件损坏时按"未知"处理，
  不静默放行（SSH 的 `known_hosts.json` 沿用 0.8 的损坏拒绝 + `.corrupt-<时间戳>` 备份语义）。
- **Markdown / HTML 预览 XSS 修复**：
  - Markdown 链接与图片统一经 `safeUrl` 白名单：拒绝 `javascript:`、`vbscript:`、`data:`（图片除外）
    与夹杂控制字符的伪协议；外链不再经 WebView 直接跳转，统一交给系统浏览器（`shell` 插件）。
  - HTML 预览改为 `sandbox=""` 的 iframe + `srcDoc` 渲染：脚本、表单、同源访问全部禁用。
  - `tauri.conf.json` 落地生产/开发 CSP：`default-src 'self'`、`script-src 'self'`、
    `style-src 'self' 'unsafe-inline'`、`connect-src 'self' ipc: http://ipc.localhost`、
    `frame-src 'none'`、`object-src 'none'`、`base-uri 'self'`、`form-action 'none'`；
    `img-src` 放行 `asset:`、`data:`/`blob:` 与远程 `http/https`（仅用于 Markdown 远程图片，
    不会引入脚本执行），`media-src` 放行 `asset:`/`data:`/`blob:`。`devCsp` 仅额外放行
    Vite HMR 与 `'unsafe-inline'`/`'unsafe-eval'`，不影响打包产物。
- **凭据不落 WebView**：`list_hosts` 返回前脱敏——密码、私钥口令、跳板机凭据递归清空；
  "保存/测试连接"由后端按主机 id 回填真实凭据；编辑表单里口令留空表示保留原值。
  `vault_import` 导入后即重置内存中的凭据库并关闭全部会话，不再出现"导入后旧会话仍用旧库"。
- **剪贴板延迟清除统一**：新增统一的 `copyText` / 清除计时器；手动复制、VNC 远端 CutText、
  RDP 文本剪贴板写入都会从最后一次写入重新计时，避免"刚复制就被清空"或"远端写入后永不清理"。

### 新增与改进

- **终端标签常驻**：切换标签不再卸载终端组件，滚动历史、远端画面、文件面板状态完整保留；
  连接失败/断线时标签保留并**内联**展示原因与"重连"按钮，不再只弹一次性提示。
- **左右分屏**：标签工具栏新增"左右分屏"，同一会话并排对比；关闭主标签或主会话退出时
  分屏会话一并回收，重连后不会残留半截分屏。
- **VNC**：重连（旧连接的迟到消息按 run 令牌丢弃，不污染新会话）、Unicode 按键、输入法提交、
  窗口尺寸自适应；`CutText` 的 8 字节头修复，远端剪贴板可读，本地复制会同步到远端。
- **RDP**：重连修复、窗口尺寸变化自适应（`ResizeObserver`）、握手段读超时 10 秒（TCP/TLS 均生效，
  不再无响应挂死）、服务端证书指纹确认弹窗与 TOFU 记录。
- **运维台 / 应用市场**：按协议测试连接（SSH / RDP / Telnet / VNC / FTP / 串口分别探测，不再一律当 SSH）；
  Pro 实时指标解析修复（`live_metrics`）；补齐缺失的 i18n 文案。
- **可访问性基础项**：图标按钮补 `aria-label`、键盘焦点可见。
- **Preview 未保存守卫**：编辑后切换文件、退出编辑或切换预览目标前会确认，避免静默丢改动。
- **ZMODEM**：核心层补齐 `Sender` 状态机（ZRQINIT→ZFILE→ZDATA）、线格式/帧校验细节，新增 6 项协议单测与
  回环验证；终端侧只接入接收方向（远端 `sz` 下载），上传（对端 `rz`）尚未接线，见 `docs/BUG-REVIEW.md`。

### 修复

- **RDP 握手可能永久挂起**：连接阶段无读超时，服务端不回包时会一直卡住；现在 10 秒超时并返回明确错误。
- **分屏会话泄漏**：关闭主标签/主会话后分屏仍留在后台继续收发；现在随主会话一起回收。
- **VNC 重连串画面**：旧会话的异步消息可能写进新会话；以单调 run 令牌隔离。
- **图片预览误判**：此前按扩展名/文本嗅探会把部分二进制当文本；改为先看文件头魔数。
- **`vault_import` 后旧库残留**：导入完成后重置内存库并关闭旧会话。
- **定时巡检 / 日志聚合**：Pro 指标解析、i18n 缺键、a11y 标签随本轮一并修复。

### 构建与发布

- 版本统一 0.9.0：`Cargo.toml`（workspace + `nexere-desktop`）、`ui/package.json`、
  `ui/package-lock.json`、`tauri.conf.json`、`installer/nexere.nsi` 版本资源，
  由 `installer/common.ps1` 的 `Assert-VersionConsistency` 校验 8 个落点。
- **Windows 安装包 / 便携包脚本化**（不依赖 Tauri 自举 NSIS）：
  - `installer/build-portable.ps1`：构建前端 + CLI + Web + 桌面端 → 组装 `Nexere.exe`、
    `nexere-cli.exe`、`nexere-web.exe`、`使用说明.txt`、README、截图与 `SHA256SUMS.txt`，
    产出 `dist/Nexere_0.9.0_x64-portable.zip` 与 `.sha256`。
  - `installer/build-installer.ps1`：强制 `-DAPP_VERSION` / `-DAPP_SOURCE` 指向
    `target/release/nexere-desktop.exe`，校验 PE 版本资源与可执行文件新鲜度，调用本机
    `makensis` 产出 `dist/Nexere_0.9.0_x64-setup.exe` 与 `.sha256`。
  - `installer/common.ps1`：版本一致性、文档同步（`README`/`CHANGELOG`/`FEATURES`/`ROADMAP`/
    `BUG-REVIEW`/`使用说明.txt`）、产物新鲜度与 SHA256 校验；不通过直接中止打包。
  - 打包健壮性：`installer/nexere.nsi` 保持 **UTF-8 with BOM**（NSIS 3.13 缺 BOM 报
    `Bad text encoding: nexere.nsi:1`）；PS 5.1 下 npm/cargo/makensis 写 stderr 的正常进度不再被当终止错误
    （临时 `Continue` + `$LASTEXITCODE` 判定）；`.gitignore` 忽略 `dist/`、`*.exe`、`*.zip`、`*.sha256`，
    发布产物不入库（正式分发走 GitHub Releases）。
- **CI**：`ci.yml` 增加 `docs` job（`Assert-VersionConsistency` + `Assert-DocsSync`）与 `desktop` job 的
  `--features custom-protocol` 构建，并补齐 Linux 依赖（`libasound2-dev`/`libudev-dev`/`libxdo-dev`）；
  `build.yml` 改为仅 `workflow_dispatch` 的备用 Tauri 打包（不发布）；`release.yml` 仅 Windows 发布，
  调用 `build-portable.ps1` + `build-installer.ps1` 并把 setup / portable / `.sha256` 挂到 Draft Release。
  CI 未在本机实际运行（本仓库无 git 仓库），已在 `installer/README.md` 注明。
- **文档**：README、FEATURES、ROADMAP、BUG-REVIEW、ARCHITECTURE、CONTRIBUTING、
  `installer/README.md`、使用说明同步到 0.9.0；内部留档软著材料（`gen_manual.py` / `gen_source.py`，
  不入公开仓库）改为 Nexere 文案、相对截图路径与自动查找 Chromium/Edge，重出 PDF（24 页 / 60 页）；
  旧 Kestrel 版 PDF 归档；22 张界面截图按 0.9.0 重拍（旧 22 张去掉 `real-run.png`、新增 `split.png`；
  RDP 为演示模式占位画面）。

### 测试

- `cargo test --workspace --offline`：core 76、vault 7、rdp 19、CLI 0、web 0、doctest 1，共 **103 项通过 / 0 失败**；
  桌面端 `cargo test --lib --offline` **20 项通过 / 0 失败**（单独跑，不并入 workspace 计数）。
- `cargo clippy --workspace --all-targets --offline -- -D warnings` 与桌面端同命令、`tsc --noEmit`、`vite build` 全绿。
- 文档/构建校验：`Assert-VersionConsistency`（8 处）、`Assert-DocsSync`、`Assert-ArtifactFresh` 通过；
  Windows 安装包 / 便携包由 `installer/build-*.ps1` 生成并做 PE 版本与 zip 自检（产物大小与 SHA-256 见 README 下载表）。

## 0.8.0 — 2026-12-14

### 破坏性变更

- **项目改名为 Nexere（奈克塞雷）。** 词源是拉丁语 *nectere / nexere*——"系、编、把两端连接起来"。
  原名 Kestrel（红隼）已被注册为商标，过渡期的 Goshawk（苍鹰）也撞名，所以这次直接用生造词，
  不再走"词典里的猛禽"这条路。
  - crate / 包名：`kestrel-*` → `nexere-*`；命令 `kestrel` → `nexere`；
    桌面端 `productName` 与 bundle id（`dev.nexere.terminal`）同步更新。
  - 配置目录 `~/.kestrel` → `~/.nexere`。启动时会**自动把老目录整体搬过去**
    （仅在新目录不存在时执行一次，`.goshawk` 与 `.kestrel` 两代旧目录都认），
    凭据库、known_hosts 不会丢。
  - 凭据库文件头 magic `KSTR` → `NXRE`，扩展名 `.kstr` → `.nxr`。
    老库仍可直接打开（`KSTR` / `GSHK` 两代旧 magic 都接受），下次保存时自动升级，无需手动转换。

### 修复

- **RDP 键盘映射错误**：此前把浏览器的 `keyCode`（虚拟键码）直接当成扫描码发出，
  `A` 的 VK 0x41 会被当作扫描码发出去，远端实际收到的是别的键。
  现在加了标准的 VK → PC 扫描码表（字母、数字、小键盘、F 键、方向键、OEM 符号、
  扩展键），表里没有的键直接丢弃，不再发乱码。
- **锁库没有断干净**：`lock_vault` 原本只关 SSH / SFTP，VNC、RDP、FTP、串口、Telnet
  会话仍然活着，锁屏后仍可继续操作远端。现在这五类会话一并关闭。
- **ZMODEM 文件属性解析取错字段**：`mtime` 实际读的是 `mode` 那一列（`nth(1)` 多跳了一格）；
  同时长度 / 时间按规范改用八进制解析（遇到 8、9 这类非法八进制位自动退回十进制）。
- **Telnet 端口留空时去连 0 端口**：现在回落到默认 23。
- **`kestrel-ssh-vault` 测试编译不过**：`Host` 新增 `serial` 字段后，测试里的构造点漏了这个字段，
  `cargo test` 直接编译失败（0.7.3 声称测试通过，实际不行）。
- **clippy `-D warnings` 不通过**：清掉 9 处告警（无用 `mut`、`&PathBuf` 参数、
  `new()` 缺 `Default`、`field_reassign_with_default`、无用的 `into()`、
  字面量里的"看起来像八进制"的转义、两处死字段）。

### 测试

- `cargo test --workspace`：core 62 项、vault 6 项（新增"老 magic 仍可打开"）、rdp 12 项，
  全部通过。
- `cargo clippy --workspace --all-targets -- -D warnings` 与桌面端同理，全绿。
- `tsc --noEmit`、`vite build`、`cargo build --release`（两个 workspace）通过。

## 0.7.3 — 2026-12-14

### 新增

- **RDP 音频播放**：接上 `rdpsnd` 静态通道，远端桌面的声音在本机播放。
  - 通道在 `ClientConnector` 阶段随 GCC 声明，服务端选格式后持续推 PCM；
  - 播放走 `cpal`（Windows WASAPI / Linux ALSA / macOS CoreAudio），
    主动声明 48 kHz / 双声道 / 16 bit PCM —— Windows 的 RDP 服务端一定支持这一档；
  - 播放放在独立线程：`cpal::Stream` 在部分平台不是 `Send`，且设备回调不能被打断；
    主线程只往 channel 塞字节，队列上限约 2 秒，网络抖动时丢最旧的帧而不是让声音越拖越晚；
  - 没有输出设备（服务器、容器）时降级为静音，会话内提示一次，画面与键鼠不受影响；
  - 设置项「远程桌面音频播放」，关掉后连通道都不声明。
- **串口会话**：新增「串口」协议，用于交换机 console 口、单片机、PLC、工控设备。
  - 主机表单给出设备下拉（`serial_list` 枚举本机 COM / ttyUSB，带厂商与产品名）、
    波特率（含 9600–921600 常见值）、数据位 / 停止位 / 校验位 / 流控四项格式；
  - 参数校验、端口枚举、UTF-8 流式解码都在 `nexere-core::serial`（带单测）：
    一次 `read` 把中文字符切成两半时不会蹦半个乱码，非 UTF-8（GBK）设备也不会把缓冲撑爆；
  - 会话复用终端视图（同一套 `ssh://data` 事件），打开时会冲掉设备里的残留字节，
    避免一进来先看到半行旧日志；
  - `serial_config` 支持会话中改波特率与格式（console 调试高频操作），不必重开。

### 工程

- `Host` 结构新增 `serial: SerialParams`（默认 8N1），CLI / 导入 / 测试的构造点已同步。
- 新增依赖：`cpal 0.15`（音频输出）、`serialport 4`（串口）。
  Linux 侧编译需要 `libasound2-dev`（cpal）与 `libudev-dev`（serialport）。

### 测试

- `cargo test -p nexere-ssh-core`：62 项通过（新增串口 6 项）；`-p nexere-rdp`：12 项通过（新增音频 2 项）。
- 前端 `tsc --noEmit` + `vite build` 通过；`cargo build --release` 通过。
- 截图复核：串口主机表单、设置面板音频开关。

### 已知限制

- 音频与串口都需要真实设备做端到端验证（当前环境无 Windows 主机、无串口设备）。
- RDP 图片剪贴板（`CF_DIB`/`CF_HDROP`）、多屏布局、X11 转发、自动下载安装更新仍未做。

---

## 0.7.2 — 2026-12-14

### 新增

- **RDP 动态分辨率**：接上 Display Control 动态虚拟通道（`DRDYNVC`），会话内可把远端桌面改成
  1280×720 / 1600×900 / 1920×1080，或选"跟随窗口"由窗口尺寸驱动远端分辨率。
  - 宽度按 MS-RDPEDISP 2.2.2.2.1 强制对齐偶数，并夹在 200–8192 之间；
  - 跟随窗口做了 800ms 防抖，拖拽窗口期间不会连续下发；
  - 服务端拒绝时通过 `rdp://notice` 回一行提示，不中断会话。
- **SSH Agent 转发**：主机表单新增开关（等同 `ssh -A`）。远端可借用本机 ssh-agent
  完成 `git push`、二次跳转，私钥始终不出本机。
  - 实现在 `SshHandler::server_channel_open_agent_forward`：收到远端通道后
    接本机 `SSH_AUTH_SOCK`，双向搬运字节，只转发不解析；
  - 打开会话通道时先发 `auth-agent-req@openssh.com`，顺序在 `request_shell` 之前；
  - 仅 Unix；Windows 的命名管道（`\\.\pipe\openssh-ssh-agent`）未接。

### 工程

- **三平台 CI**：`.github/workflows/build.yml`，推 tag 自动出 deb / AppImage / nsis / msi / dmg
  并挂 draft release，手动触发只留 artifact。Windows 的 exe 与 macOS 的 dmg 只能在对应
  runner 上构建，这个文件就是为此存在的。
- **浏览器版复核**：`nexere-web` 冒烟通过（`/api/health` 返回 ok、首页 200），
  功能边界见 `docs/FEATURES.md`。

### 测试

- `cargo check` / `cargo build --release` 全绿；`cargo test -p nexere-ssh-core -p nexere-rdp` 通过；
  前端 `tsc --noEmit` + `vite build` 通过。

### 已知限制

- Agent 转发、动态分辨率都需要真实服务器 / Windows 主机做端到端验证，当前只保证协议实现与编译正确。
- X11 转发（`russh` 有接口，缺 `Xauthority` 解析与图形会话验证）、串口、RDP 声音与多屏仍未做。

---

## 0.7.1 — 2026-12-14

### 新增

- **RDP 剪贴板（文本）**：补上 `CLIPRDR` 静态虚拟通道，本机与远端双向同步文字。
  远端复制的内容自动进本机剪贴板，本机复制的内容在远端 `Ctrl+V` 可直接粘。
  - 新增 `nexere-rdp::clipboard`：`arboard` 负责本机读写，`Bridge` 管轮询与回环抑制；
  - 通道在 `ClientConnector` 阶段挂入，随 GCC 一起声明，服务端才会分配 channel id；
  - 写入交给常驻轮询线程执行——Linux 下剪贴板所有权绑在实例上，就地 `new` 一个写完即失效；
  - 单次同步上限 4 MB，超出放弃；只做文本，图片与文件剪贴板不处理；
  - 设置面板新增"远程桌面剪贴板同步"开关，关闭后连通道都不声明。
- **剪贴板落地提示**：远端内容写进本机后，画布右下角浮出"已同步 N 字符"，2.2 秒淡出。

### 变更

- `ironrdp-cliprdr` 由 `0.9.1` 降到 `0.7.0`。0.9 起改用 `ironrdp-svc 0.10`，`SvcProcessor`
  trait 与 `ironrdp 0.17` 依赖的 0.8 不兼容；0.7 是 0.17 的配套版本，类型直接通用。
  同时启用 `ironrdp` 的 `svc` feature，新增 `arboard`、`ironrdp-core` 两个依赖。

### 测试

- `clipboard::pick_format` 四个用例：优先 Unicode、回落 ANSI、纯图片清单、空清单。
- `cargo test -p nexere-rdp`：10 项通过；前端 `tsc` + `vite build` 通过。

### 已知限制

- 没有真实 Windows 主机做端到端验证，通道协商与文本往返为按 MS-RDPECLIP 规范实现。
- 图片、`CF_HDROP` 文件剪贴板、声音、多屏仍未做。

---

## 0.7.0 — 2026-12-14

### 新增

- **ZMODEM**：`nexere-core::zmodem` 自实现协议子集（ZHEX/ZBIN 头、ZCRCG/ZCRCQ/ZCRCW 数据帧、
  CRC16），终端里 `sz` 的文件直接落盘到 `~/Downloads`，二进制帧不再污染屏幕。
- **终端目录跟随**：解析 shell 的 OSC 7 上报，文件面板同步跳转，设置里可关闭。
- **终端左右分屏**：同一标签内两个独立会话，各自测量行列并单独 resize。
- **实时指标**：CPU / 内存 / 网卡速率 + 迷你曲线，2 秒采样 `/proc`，
  CPU 与速率用前后两次计数求差，不依赖 `vmstat`。
- **审计留痕**：`~/.nexere/audit.jsonl`，8 MB 滚动；面板内可刷新、导出 CSV、清空。
- **危险命令拦截**：删根、格盘、写块设备、fork 炸弹、全盘 777，回车前拦一次并给确认条。
- **远端检索**：`find` 有界递归（深度 4、200 条），结果可直接跳目录。
- **归档与属性**：右键 tar.gz / zip 打包、解压；对话框改 chmod / chown / touch。
- **路径收藏**：按主机记录，下拉直达，随 `bookmarks.json` 持久化。
- **AI 命令助手**：OpenAI 兼容接口，Key 存 `secrets.json`（0600），生成结果只填入终端不执行。
- **配置同步**：加密库导出后 PUT 到用户自己的 WebDAV，恢复时写回并走 `vault_import`。
- **版本检查**：GitHub Releases 查询，版本号逐段数字比较。

### 修复

- `sys_metrics` 与运维台同名命令冲突，实时采样改用 `live_metrics`。
- 设置面板长中文标签在窄宽度下换行成两行，统一给 168px 首列。
- 终端顶栏在分屏半宽下溢出，分屏时隐藏尺寸与次要指标。

### 已知限制

- SSH Agent 转发、X11 转发、串口未实现，原因见 `docs/FEATURES.md`；RDP 剪贴板文本已在 0.7.1 补齐。

---

## 0.6.1 — 2026-12-14

### 改进

- **界面文案专业化**：设置项、巡检、日志聚合、锁屏、应用市场描述统一改为规范表述，
  去掉口语化措辞（例如"离开座位时自动丢掉内存里的主密钥"→"空闲超时后清除内存中的主密钥，
  恢复会话需重新验证"）。
- 英文词条同步补全，避免切换语言后中英混排。

### 文档

- 新增内部留档的软件著作权登记材料（源程序 60 页、软件说明书 22 页）及生成脚本（不入公开仓库）。
- `docs/FEATURES.md`、`README.md`、本文件同步更新。

---

## 0.6.0 — 2026-12-14

把 v0.5 里标着 🚧 的那批"差一口气"的功能补齐，同时修掉两个会咬人的细节。

### 新增

- **传输断点续传**：先写 `<目标>.nexere-part`，传完才 `rename`。只续自己的半成品，
  不会把已有同名文件当半成品接着写。上传用远端 `APPEND`，下载用本地 append + 远端 `seek`。
- **传输限速**：全局限速（128KB/s ~ 10MB/s），累计式补偿——网络本身就慢时不会被二次惩罚。
- **定时巡检**：勾一批主机 + 一条命令 + 间隔，后台循环跑，结果实时上图，保留最近 30 轮。
- **多机日志聚合**：同一个日志路径一次抓多台，并发执行；路径做单引号转义。
- **Telnet**：自实现 IAC 协商（TERMINAL-TYPE / NAWS / ECHO / SGA 白名单），
  0xFF 双向转义，8 个协议单测。明文协议，别跨公网用。
- **自定义应用市场**：`~/.nexere/market/*.json` 丢清单即上架，与内置应用同构。
- **托盘常驻 + 开机自启**：默认关窗进托盘，托盘菜单可真正退出。
- **窗口尺寸与位置记忆**：存逻辑像素；位置越界（拔副屏）不恢复。
- **剪贴板自动清空**：复制后 15 秒 ~ 2 分钟自动清，挂 `copy` 事件覆盖所有复制入口。
- 设置面板新增：限速、剪贴板清空、关窗进托盘、开机自启，并补全英文词条。

### 修复

- **`tauri.conf.json` 的 `beforeBuildCommand` 指错目录**（`../../ui` → 实际是 `apps/ui`），
  任何平台 `tauri build` 都会因找不到前端资源失败。改为 `../../../ui`。
- **deb 的 `depends` 是空数组**：装完缺 webkit 会起不来。补 `libwebkit2gtk-4.1-0, libgtk-3-0`。
- **RDP `crop_rgba` 横向越界**：原先只判总长度，宽矩形会读到下一行像素导致画面斜切。
- **续传收尾顺序**：先直接 `rename`（POSIX 原子替换），失败才"先删再改名"，
  避免 rename 失败时原文件已被删掉。

### 自检

`cargo test --workspace` 62 项全过；`tsc --noEmit` 通过；clippy 仅剩 russh 上游提示。

---

## 0.5.0 — 2026-12

这一版补的是"只有真干活才会用到的"那些功能：批量、监控、隧道、应用市场，以及第二个远程桌面协议。

### 新增

- **原生 RDP**（`crates/nexere-rdp`）：基于纯 Rust 的 IronRDP，不依赖 FreeRDP 的 `.so`，也不需要外部 exe。走 NLA/CredSSP（自签证书的 SHA-256 指纹会显示在标题栏，便于 TOFU 核对）。画面按脏矩形增量下发、节流 25fps，前端 `putImageData` 直接贴图；键鼠走 FastPath，`keyCode` 直接当扫描码用，失焦自动松开全部按键，支持 `Ctrl+Alt+Del`、适应窗口 / 1:1、全屏。
- **运维工具台**（侧栏「运维工具」）：
  - 批量执行：多选主机 + 一条命令并发跑，并发数 1–32 可调，逐台回显，可随时中断；
  - 系统监控：CPU / 内存 / 磁盘 / 负载 / 网络速率 / Top 进程，3 秒刷新，折线与仪表盘都是手写 SVG；
  - 隧道管理：新建本地/远程/动态转发，可"记住并在解锁后自动恢复"；
  - SSH 密钥：`ed25519` / `rsa` 生成、一键推到远端 `authorized_keys`（自动 `chmod 700/600`）；
  - 配置备份：整个凭据库导出/导入，导入前把旧库改名 `.nxr.bak`。
- **终端增强**：`Ctrl+F` 搜索（带 `n/total` 计数与上下跳转）、命令片段（8 条内置 + 自定义，点击直接执行）、会话录制（导出 asciinema v2 `.cast`）。
- **应用市场**：Docker / 宝塔 / DeepSeek Harness / Node 24 / code-server / Uptime Kuma / Nginx 一键部署。装之前先探测，装的时候能暂停/继续/取消（`SIGSTOP`/`SIGCONT`/`SIGTERM` 打在独立进程组上），装完直接在本机端口打开。
- **浏览器版** `nexere-web`（`crates/nexere-web`）：`axum` 起一个单二进制服务，手机浏览器登录后可以看主机、开终端、传文件。终端帧走 WebSocket 二进制直传。
- **图标**：Nexere侧面线稿，圆角黑底 `#0a0c10`，朱红 `#e2543c`；小尺寸单独走了加粗渲染，`.ico` 里 16–256 七个尺寸逐个生成。

### 改进

- 默认窗口加宽到 1440×900，侧栏固定 262px，折叠后 60px。
- 终端 16 色换成冷调，开启连字，工具栏常驻。
- 应用界面文案全面接 i18n（中文原文当 key，`EN` 缺翻译时回落原文）。

### 修复

- **RDP 脏矩形裁剪越界**：`crop_rgba` 原来只判断"末字节是否超出缓冲总长"，横向超出时会读到下一行像素，画面出现斜切。补了 `x + w <= stride/4` 的检查，并写了单测锁住。
- 侧栏「运维工具 / 应用市场」与终端、文件视图的渲染条件互斥，避免叠层。
- `i18n` 字典里三条重复键（先选一台主机 / 取消 / 没有匹配的主机）。

## 0.4.0 — 2026-12

这一版把"日常要多点几下"的地方和"接一台新机器要手敲"的地方一起收拾了。

### 新增

- **`~/.ssh/config` 导入**：侧栏导入按钮 → 选表 → 一键落库。支持多别名、`Host *` 全局默认值、`IdentityFile` 自动展开 `~`、`ProxyJump` 自动串成跳板；`Include` / `Match` / 通配 Host 跳过并在向导里说明原因。CLI 也能干：`nexere hosts import-config --dry-run`。
- **VNC 剪贴板**：远端复制的东西自动进本机剪贴板，`Ctrl V` 本机复制的内容直接发到远端（RFB `ClientCutText` / `ServerCutText`，Latin-1 编解码）。
- **VNC 缩放**：适应窗口 / 1:1 原尺寸切换，外加全屏（`Esc` 退出）。
- **侧栏收起**：宽度收到 60px 只留协议图标，主机多的时候一屏能多看六七台；状态记在本地，下次打开还是收起的。
- **三栏可调宽**：本机 / 远端 / 预览三条分界都可以拖，双击复位。宽度存本地，下次打开还是你调好的样子。

### 改进

- 主机列表滚动条改用更深的描边色，主机一多也看得见能滚。
- 分组默认名从"家里 / 生产"改成"内网环境 / 生产环境"，跟企业的说法对齐。

### 修复

- **桌面端编译不过**：`commands_extra.rs` 从 `lib.rs` 拆出去之后丢了 `use`，且所有 `#[tauri::command]` 函数是私有的，跨模块的 `generate_handler!` 找不到它们；`host_of` / `ensure_sftp` / `to_msg` / `next_session_id` 也补上了 `pub(crate)`。现在 `cargo build --release` 能真出一份二进制。
- **`import_ssh_config` 命令缺实现**：前端点了导入会报"命令不存在"。现已补齐，并让返回结构直接对齐前端的 camelCase 字段。
- `if_same_then_else` / `print_literal` / `unused_doc_comments` 三处 clippy 告警。

## 0.3.0 — 2026-12

这一版没加新协议，全部花在"用起来像不像一个成熟工具"上。

### 新增

- **命令面板**：`Ctrl K` 唤出，输主机名或动作名直接跳，↑↓ 选、Enter 执行。
- **快捷键速查**：`?` 或 `Ctrl /`，全局 / 文件 / 终端三组一张表；`Ctrl L` 立即锁库。
- **多选与批量**：Ctrl 点击加减、Shift 点击连选；选中后一键传到对侧或一起删除，删一批只确认一次。
- **目录过滤**：每栏一个过滤框，输入即筛，Esc 清空；无匹配时提示"没有匹配的条目"。
- **强调色**：朱红 / 青 / 紫 / 琥珀 / 蓝五套，主按钮、选中态、焦点边框一起换，存在本地设置里。
- **标签右键菜单**：关闭其他 / 关闭全部。
- **传输条清理**：底部显示进行中数量，可一键清除已完成 / 失败条目。
- **协议徽章**：侧栏每台主机按协议显示不同底色图标（终端 / 文件 / 传输 / 桌面 / 云），跳板机标"经 xxx"，一眼能分清是哪一类。

### 改进

- **语法高亮引擎重写**（`ui/src/syntax.ts`）：单趟扫描 + 专用扫描器，静态体积零增长。
  - 新增语言：Go、Java、C/C++、TOML、ENV、nginx、日志、diff。
  - 新增 token：键名、类型 / 标签、操作符、变量、正则、日志级别、diff 的增删行、引用。
  - HTML / XML 按"标签名 / 属性名 / 属性值"分层；CSS 按花括号深度区分选择器、属性、值，识别单位、颜色、`url()`。
  - 日志专用：时间戳淡色、级别上色、IP、4xx/5xx、绝对路径可辨。
- **Markdown 里的围栏代码块真的按语言高亮**了，且认别名（`bash`→shell、`yml`→yaml、`golang`→go、`console`→shell、`docker`→dockerfile…）。
- **预览面板**：加语言徽章、行数 / 字节 / 语言信息条、自动换行开关、复制全文（带勾选反馈）。
- **远端直接编辑**：编辑时下面就是同一套高亮，两层字体、行高、tab 宽、内边距完全对齐，滚动同步，不再"写着写着对不上"。
- **两栏视图独立**：左边详细信息、右边大图标可以同时存在；设置里的"文件视图"只作为新面板的默认值。
- **大图标文件名不再折行**，超长省略并带 tooltip。
- **预览显示的文件大小以目录列表为准**，不再出现"列表 476 KB、预览 12 MB"。
- 终端内的 `Ctrl W / Ctrl L / Ctrl N` 不再被全局快捷键劫持，交还给 shell。
- 下拉框改成自绘样式，设置里两处分段控件的选中态统一。

### 修复

- 跳板机下拉的原生 `select` 被 flex 压成竖排文字。
- 修改时间列被截断，现按"当年 `MM-DD HH:mm` / 跨年 `YYYY-MM-DD`"显示，悬停看完整时间。
- `commands_extra.rs` 里 VNC `key_event` / `pointer_event` 的参数顺序与核心库签名相反。
- 调试参数 `?tab=vnc` 会给 SSH 主机开桌面标签。

## 0.2.0 — 2026-11

- **VNC 远程桌面**：自实现 RFB 客户端（3.3 / 3.7 / 3.8、None / VNC Auth、Raw / CopyRect / Hextile、键鼠注入、PNG 推流到 Canvas）。
- **FTP / FTPS**：暴露式 TLS，兼容 Unix / IIS 两种 LIST 格式。
- **跳板机**：ProxyJump，支持链式多级。
- **多标签**：同一主机可开终端 / 文件 / 桌面。
- **文件三视图**：详细信息 / 大图标 / 列表。
- **预览面板**：语法高亮、图片、二进制识别、远端直接编辑。
- **自托管字体**：Inter + JetBrains Mono（SIL OFL，latin 子集 87KB）。

## 0.1.0 — 2026-10

首个可用版本。

- SSH（密码 / 私钥）+ 主机指纹 TOFU。
- PTY shell、SFTP、64KB 流式传输、本地端口转发。
- Argon2id + AES-256-GCM 凭据库。
- CLI、Tauri 2 壳、Web UI、双栏文件管理、整目录递归传输、亮暗主题。