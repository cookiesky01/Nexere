# Nexere 0.9.3 验证证据索引

> 版本：**0.9.3**（2026-12-15）｜适用：Windows 10/11 x64（GitHub Releases 的安装版与便携版）
> 范围：0.9.3 的开源发布与更新通道（检查更新 / 百度网盘手动更新 / 发布链路 / 公开仓库隐私清理）+ 0.9.2 回归复核 + 文档/截图/构建一致性。
> 说明：本文只记录**实际验证过**的内容；未验证项在 §8 明列，不声称已验证。原始探针日志、截图与审计记录为内部留档，不随公开仓库或便携包发布；本文只写可复现命令、公开路径与关键结果。产物大小与 SHA-256 **不写死在本文件**，一律以当次 GitHub Release 附件与其中的 `SHA256SUMS.txt` / `.sha256` 为唯一权威。

## 1. 结论摘要

| 验收项 | 结果 | 见 |
|---|---|---|
| Rust 自动化测试 | workspace **108 passed / 0 failed**（rdp 22、core 78、vault 7、doctest 1；cli 0、web 0）；desktop **36 passed / 0 failed**（0.9.2 基线 35 + 新增 `update_repo_defaults_to_project`） | §2 |
| 静态检查 / 前端构建 | `cargo clippy --workspace --all-targets --offline -- -D warnings` 与 desktop 同命令通过；`npm run build`（tsc + vite）通过 | §2 |
| 交互回归（0.9.2 右键/剪贴板/下载/多选/市场停止） | 探针 **26 passed / 0 failed / 0 errors**（确认对话框 1 次，符合预期） | §3 |
| UI 溢出 / 对比度 / i18n | 审计 18 视图（1440/1152/960 × 亮/暗）**0 横向溢出**；扩展探针 36 视图 **0 溢出**；`.chip.on` 对比度 6.36（暗）/ 6.04（亮）；EN 616 key、缺失 0；更新面板 1440×900 无溢出 | §4 |
| RDP 端到端（mock 浏览器链路） | preview **83/83**、dev **45/45**、i18n 28 key 全在；修复 15 类问题；**真实 RDP 链路未验证** | §5、§8 |
| 更新器（0.9.3 新增） | mock 下当前=最新=0.9.3：显示「已是最新版本 0.9.3」并保留默认仓库说明与手动更新入口；默认仓库 `cookiesky01/Nexere`、旧配置自动迁移、12 秒超时；单元测试 `update_repo_defaults_to_project` 通过 | §6 |
| 文档 / 截图 | 38 张截图全部对应当前 0.9.3 品牌与界面；版本 8 处 = 0.9.3；`Assert-VersionConsistency` / `Assert-DocsSync` 通过 | §7 |
| 打包与 Release | 本地打包自检与 GitHub Actions Release **以当次 Actions 日志与 Release 附件为准**（公开文档不写死本地大小/SHA） | §7、§8 |

## 2. 自动化测试与静态检查

在仓库根目录执行（Windows；`--offline` 使用已缓存依赖；首次/新增依赖需联网解析）：

```powershell
cargo test --workspace --offline
# rdp 22 + core 78 + vault 7 + doctest 1 = 108 passed / 0 failed（cli 0、web 0）
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib --offline
# desktop 36 passed / 0 failed（含 update_repo_defaults_to_project：默认仓库 cookiesky01/Nexere）
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets --offline -- -D warnings
cd ui; npm run build          # tsc --noEmit + vite build，0 错误
```

- 测试覆盖：RDP 协议/编解码与前端交互状态（rdp 22）、核心命令与检测（core 78）、凭据库（vault 7）、桌面端命令与更新器（desktop 36）。
- 前端构建：主 chunk 约 696 kB（gzip 约 205 kB，0.9.2 构建记录；Vite 500 kB 提示线为既有已知项，不影响运行）；0.9.3 以当次构建日志为准。
- 说明：测试为离线运行；真实网络 / 真实远程主机不在自动化范围内（见 §8）。

## 3. 交互回归探针（0.9.2 能力）

0.9.3 未改动右键菜单、剪贴板、下载落点、多选批量、市场停止与性能条逻辑；0.9.2 的探针在 0.9.3 代码上回归通过：

- 结果：`passed: 26`、`failed: 0`、`errors: []`、`dialogs: 1`（批量删除确认框，符合预期）。
- 覆盖：终端区右键（复制/粘贴/全选/清屏/搜索/回到最新输出）、文件条目菜单、文件区空白菜单、空白区不弹原生菜单、`clipboard_read` / `clipboard_write`（空剪贴板与失败提示）、下载落点（`~/Downloads`）与「打开文件夹」、侧栏多选（`Ctrl`/`Meta`/`Shift`）与批量执行预选、批量删除一次确认、应用市场「停止」与窗口/隧道关闭、性能条在 1440/1152/960 宽度下不重叠。
- 说明：探针脚本与本机日志为内部留档（不入公开仓库）；结果以 0.9.2 回归摘要记录在此。

## 4. UI 审计（溢出 / 对比度 / i18n / 更新面板）

- **溢出**：18 个视图（终端、文件、预览、设置、主机表单、运维台 5 个页签、应用市场、VNC、RDP、分屏等 × 1440/1152/960 × 亮/暗）横向溢出元素 **0**；扩展探针 36 视图 0 溢出；终端条/标签栏/性能条在 1152/960 宽下裁剪项符合预期（次要项隐藏，CPU/MEM/NET 数值不消失）。
- **对比度**：筛选胶囊 `.chip.on` 实心强调色底 + 白字：暗 **6.36**、亮 **6.04**（修复前 1.69 / 1.33）；市场应用图标等装饰性图形不在文字对比度要求内。
- **i18n**：EN 表 616 key、缺失 0；协议/分类/主题/语言下拉、标签/状态/提示与 0.9.2 新增右键/多选/下载/剪贴板文案已覆盖；快捷键速查等个别历史硬编码文案仍可能为中文（已知项）。
- **更新面板（0.9.3）**：1440×900 下「设置 → 版本」完整显示当前版本 `0.9.3`、默认仓库说明（`cookiesky01/Nexere`）、「检查更新」、手动更新（百度网盘，提取码 2026）与说明；无横向/纵向溢出，链接可点击；暗/亮主题下正文与控件对比度 ≥ 4.5。审计发现的手动更新链接对比度不足（暗 3.91 / 亮 4.33）已调整为更浅的强调色混合，复测为暗 5.80 / 亮 8.68、10 组强调色组合 5.57–8.68 全过；交付截图 `docs/screenshots/update.png` 为点击「检查更新」后的状态（同屏显示「已是最新版本 0.9.3」与仓库说明、手动更新入口）。
- 视口：1440×900（100%）、1152×900（约 125%）、960×900（约 150%）；浏览器为 Microsoft Edge headless（与 WebView2 同内核）。

## 5. RDP 端到端与回归

- 预览路径：**83/83** 通过（1280×800、DPR 2，覆盖连接、TOFU 指纹确认/变更阻断、认证失败/断线内联提示与重连、分辨率切换/适应/1:1/全屏、剪贴板提示、失焦释放按键、Unicode/IME 等，19 张过程截图）；开发路径：**45/45** 通过（DPR 1）。
- RDP i18n：28 个 key 全部存在（中/英），缺失 0。
- 0.9.2 起 15 类修复已复核；0.9.3 未改动 RDP 逻辑，回归通过。
- 未验证：真实 RDP 服务端链路（探针为 mock 浏览器链路）、浏览器快捷键拦截、运行中 DPR 变化、IME 组合输入、横向滚轮、剪贴板自动清空计时、证书保存失败、后端中文提示映射——见 §8。

## 6. 更新器（0.9.3）

- 行为（`apps/desktop/src-tauri/src/pro.rs` + `ui/src/components/ProPanels.tsx`）：`check_update` 查询 `https://api.github.com/repos/{repo}/releases/latest`（`User-Agent: Nexere-Desktop`，12 秒超时，不经过任何中转）；默认仓库 `cookiesky01/Nexere`，空配置回退默认，旧默认 `nexere-ssh/nexere` 自动迁移（用户自填的其他仓库保持不变）。
- mock 验证：当前=最新=0.9.3 时显示「已是最新版本 0.9.3」，保留默认仓库说明与「手动更新（百度网盘，提取码 2026）」入口；存在新版时显示「发现新版本 x.y.z / 前往下载页」与更新摘要，并始终保留默认仓库说明与手动更新入口。界面与截图见 `docs/screenshots/update.png`。
- 单元测试：`update_repo_defaults_to_project` 通过；`check_update` 的 12 秒超时、无中转、默认仓库与迁移在代码与单元测试/探针中核对。
- 边界：只比较版本并给链接，**不自动下载、不自动安装、不做签名校验**；依赖公开 GitHub API（未认证约 60 次/小时/IP 限流）；网络不通时引导手动更新/百度网盘。真实联网查询需在首次发布后手动核对一次（见 §8）。

## 7. 文档 / 截图 / 构建与发布

- **截图**：`docs/screenshots/` 共 **38 张**（0.9.2 的 37 张 + `update.png`）；全部 0.9.3 品牌；无 `_probe_*`、无旧品牌；README / USER-GUIDE / FEATURES / BUG-REVIEW 引用一致。
- **版本 8 处**：根 `Cargo.toml`、`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/tauri.conf.json`、`ui/package.json`、`ui/package-lock.json`（顶层与 `packages[""]`）、`installer/nexere.nsi` 的 `PRODUCT_VERSION` 与 `VIProductVersion` 均为 0.9.3；`Assert-VersionConsistency -Version 0.9.3` 通过。
- **文档同步**：`Assert-DocsSync -Version 0.9.3` 通过（README 产物名、CHANGELOG `## 0.9.3`、FEATURES/ROADMAP/BUG-REVIEW 当前版本、`使用说明.txt` 含 `Nexere 0.9.3`）。
- **便携包清单**：`Nexere.exe`、`nexere-cli.exe`、`nexere-web.exe`、`README.md`、`CHANGELOG.md`、`LICENSE`、`使用说明.txt`、`docs/USER-GUIDE.md`、`docs/FEATURES.md`、`docs/EVIDENCE-0.9.3.md`、`docs/screenshots/`（38 张）、`SHA256SUMS.txt`；`SHA256SUMS.txt` 覆盖除自身外的全部文件；原始探针/截图/报告等内部留档不进包。
- **构建与 Release**：本地产物仅作自检（`dist/` 不入库，公开文档不写死本地大小/SHA）。正式产物由 `.github/workflows/release.yml` 在维护者确认后手动推送的 `v0.9.3` tag 上构建：`windows-latest` 安装 Rust / Node / NSIS → 构建 UI → `build-portable.ps1` → `build-installer.ps1` → 校验 SHA-256 → 由 `GITHUB_TOKEN` 创建/更新**非 draft** Release（`make_latest`）。本地打包自检与 Actions 结果以当次日志与 Release 附件为准。
- **0.9.3 发布结果（2026-12-15）**：`main` 首次推送 `da0b078` 后，CI（run `49395523093`）6 个 job 全部通过（Rust fmt/clippy/test、UI、文档版本同步、Windows / Ubuntu / macOS 桌面端 release 编译）；推送 `v0.9.3` 后 Release（run `49398153685`）成功，创建非 draft Release `Nexere v0.9.3`，5 个资产齐全（setup、portable、两个 `.sha256`、`SHA256SUMS.txt`），Release notes 占位符已全部替换。已下载资产核对：`SHA256SUMS.txt` 4 行、同名 `.sha256` 与实算 SHA-256 一致；便携包解压后 48 项全部通过包内 `SHA256SUMS.txt` 校验；`Nexere.exe --version` → `nexere 0.9.3`；setup PE `FileVersion/ProductVersion=0.9.3`；`/releases/latest` 302 到 v0.9.3。公开文档不复制产物哈希，校验值以 Release 附件与 `SHA256SUMS.txt` 为准。
- **校验方法**：下载 Release 附件中的 `SHA256SUMS.txt`（便携包内也有一份）与 `.sha256`，用 `Get-FileHash <文件> -Algorithm SHA256` 或 `sha256sum -c` 比对；不一致请重新下载，不要运行。

## 8. 未验证项与边界（如实记录）

1. **真实 RDP 服务端链路**未做端到端验证（探针为 mock 浏览器链路）；TOFU/认证失败/重连/尺寸/剪贴板等为前端与协议层验证。
2. **真实联网的更新检查**：mock 覆盖了最新/有新版/默认仓库/迁移；公开 API 已核对——`https://api.github.com/repos/cookiesky01/Nexere/releases/latest` 返回 `v0.9.3` 非 draft Release，客户端真实联网点击检查更新（及限流、网络异常提示）仍需在安装版桌面会话中手动核对一次。
3. **GitHub Actions**：`ci.yml`（6 job）与 `release.yml` 首次实跑均通过，见 §7 发布结果；后续仅需在改动后继续以 Actions 日志为准。
4. **Read the Docs**：文档站由 `docs/` 构建（`mkdocs.yml` / `.readthedocs.yaml` / `docs/requirements.txt`）；本地 `mkdocs build --strict` 已通过；RTD 项目 `nexere` 已关联仓库（`repository.url=.../Nexere.git`、默认分支 `main`），但截至发布完成 `builds=0`、`versions=0`，需维护者在 RTD 后台点击 **Build version**（或确认 GitHub 集成/webhook）触发首次构建；首次构建前 `https://nexere.readthedocs.io/` 仍为 404。
5. **Linux / macOS**：CI 已完成 Ubuntu / macOS 桌面端 release 编译（仅编译验证，无工作流产物）；无预编译包，仅提供源码构建说明。MSI（WiX）未产出。
6. **更新边界**：不自动下载/安装/替换、不做签名校验；百度网盘为手动渠道（提取码 2026）；GitHub 不可达时的回退依赖用户手动下载。
7. **界面语言**：快捷键速查等个别历史硬编码文案可能残留中文（已知小问题）。
8. **0.9.2 已列出的其他边界**（RDP 多屏/图片文件剪贴板、VNC ZRLE/Tight、X11 转发、Preview 关闭标签/窗口不入确认、ZMODEM 仅接收、窄屏次要信息隐藏等）保持不变，详见 `BUG-REVIEW.md` 与 `USER-GUIDE.md`。

## 9. 复现命令

```powershell
# 仓库根目录（PowerShell）
. .\installer\common.ps1
Assert-VersionConsistency -Version 0.9.3 -RepoRoot (Get-Location)
Assert-DocsSync -Version 0.9.3 -RepoRoot (Get-Location)

cargo test --workspace --offline                     # 108
cargo clippy --workspace --all-targets --offline -- -D warnings
cd ui; npm run build; cd ..

cd apps\desktop\src-tauri
cargo test --lib --offline                           # 36
cargo clippy --all-targets --offline -- -D warnings
$env:CARGO_PROFILE_RELEASE_LTO="thin"; $env:CARGO_BUILD_JOBS="6"
cargo build --release --features custom-protocol     # 缺 feature 会连 devUrl 而白屏
cd ..\..\..\installer
.\build-portable.ps1                                 # 本地自检：便携包 + .sha256 + SHA256SUMS.txt
.\build-installer.ps1                                # 本地自检：安装包 + .sha256（makensis 自动探测）
```

- 本机 Rust 需设置 `CARGO_HOME` / `RUSTUP_HOME`（见 `installer/README.md`）；fat LTO 会崩 `rustc`，用 `CARGO_PROFILE_RELEASE_LTO=thin`、`CARGO_BUILD_JOBS=6`（脚本默认如此）；`makensis` 需在 PATH 或通过环境变量指定（脚本自动探测）。
- 文档站：`.venv-docs\Scripts\python -m mkdocs build --strict`（或 `mkdocs serve`）。
- 更新器复现：演示模式/mock 下打开 `设置 → 版本`，查看当前版本、默认仓库说明、`检查更新` 与 `手动更新（百度网盘，提取码 2026）`；mock 下当前=最新=0.9.3 显示「已是最新版本 0.9.3」。
- 探针脚本为内部留档，不复现在公开仓库中；结果摘要见 §3–§6。

## 10. 0.9.2 回归摘要（并入本文件）

0.9.2（2026-12-15，开源前最后一代交互版本）的验证记录原为独立证据文件，0.9.3 起合并于此，不再单独打包：

- 测试：workspace 108（rdp 22 + core 78 + vault 7 + doctest 1）、desktop 36（0.9.2 基线 35 + 1 项更新器用例）；clippy 与 `npm run build` 通过。
- 交互探针：26/26 通过、0 失败、0 错误；覆盖右键菜单、系统剪贴板、下载落点、多选批量、市场停止、性能条/缩放。
- UI 审计：18 视图官方审计 + 36 视图扩展探针均 0 溢出；`.chip.on` 对比度 6.36/6.04；EN 616 key 缺失 0。
- RDP：preview 83/83、dev 45/45、i18n 28 key；15 类修复；真实 RDP 链路未验证。
- 文档/截图：0.9.2 的 37 张截图（25 重拍 + 12 新增）已全部重拍为 0.9.3 版本，0.9.3 新增 `update.png` 共 38 张；0.9.2 的本地产物与证据原始记录为内部留档，不公开发布。

更早的 0.9.0 / 0.9.1 体检与验证结论见 `BUG-REVIEW.md` 对应章节与 `CHANGELOG.md`。
