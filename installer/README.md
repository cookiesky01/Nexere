# 安装包与发布构建说明

本文件说明 Nexere 0.10.0 的交付物、本机构建方法与发布流程。

| 平台 | 0.10.0 交付物 | 构建方式 |
| --- | --- | --- |
| Windows x64 | GitHub Releases 附件：`Nexere_0.10.0_x64-setup.exe`（NSIS 安装包）、`Nexere_0.10.0_x64-portable.zip`（免安装）与各自 `.sha256` | GitHub Actions（`v0.10.0` tag）或本机脚本 + makensis，见下 |
| Linux x86_64 | **无预编译包**；从源码构建（`cargo build --release --features custom-protocol`，或 `.github/workflows/build.yml` 手动触发 Tauri 打包） | 源码构建 |
| macOS 11+ | **无预编译包**；从源码构建，需要 Xcode Command Line Tools 与 WebView（系统自带） | 源码构建 |

> 0.10.0 只发布 Windows 预编译包，不提供 deb / AppImage / dmg / MSI 成品；`.github/workflows/build.yml` 仅作为三平台 Tauri 打包的备用试编译，不产生正式发布物。**发布/上传由维护者确认后手动执行**（确认 → 手动推送 `v*` tag → Actions 构建并创建非 draft Release）；本地构建只做自检，公开文档不写死本地产物大小 / SHA-256。

## 一、前置工具

- **Rust**：`rustup` + stable（仓库根有 `rust-toolchain.toml`，要求 `rustfmt`、`clippy`）；workspace MSRV 1.80。本机若未进 PATH，先加载 rustup 的 `env.ps1`（如 `%USERPROFILE%\.cargo\env.ps1`）或按自己的 `CARGO_HOME` 设置。
- **Node.js 20+ / npm**：`ui/` 构建用（脚本里是 `npm ci` / `npm run build`，即 `tsc --noEmit && vite build`）。
- **makensis（NSIS 3.x）**：按顺序查找 `NEXERE_MAKENSIS` → `PATH` → `%LOCALAPPDATA%\tauri\NSIS\makensis.exe`。Tauri 自带的是 3.13，可直接用。
- **Windows PowerShell 5.1 或 PowerShell 7**：`installer/*.ps1` 含中文，文件必须保存为 **UTF-8 with BOM**，否则 PS 5.1 会乱码/解析失败（`common.ps1` 头部有注释）；**`installer/nexere.nsi` 同样必须 UTF-8 with BOM**（NSIS 3.13 缺 BOM 会报 `Bad text encoding: nexere.nsi:1`），后续编辑不要用会去 BOM 的方式改它（`Format-Hex` 确认开头为 `EF BB BF`）。
- **PS 5.1 的 stderr 约定**：`$ErrorActionPreference='Stop'` 会把 npm / cargo / makensis 写到 stderr 的正常进度当成终止错误；`build-portable.ps1` 的 `Invoke-Checked` 与 `--version` 读取、`build-installer.ps1` 的 makensis 调用已改为临时 `Continue` 后按 `$LASTEXITCODE` 判定，新增外部命令调用请沿用同一写法。
- 目标机器需要 WebView2 Runtime（Win10/11 一般自带；Win11 自带，Win10 一般随 Edge 提供）；安装包会检测并提示。

## 二、一键构建（推荐，本地自检）

在仓库根目录依次执行（先出便携包，再编译安装程序；顺序不可颠倒，安装程序打的是桌面端 `target\release\nexere-desktop.exe`）：

```powershell
# 1) 全量构建 + 版本/文档/新鲜度校验 + 组装便携 zip + 生成 .sha256
powershell -ExecutionPolicy Bypass -File installer\build-portable.ps1

# 2) 编译 NSIS 安装包 + 校验版本资源 + 生成 .sha256
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

本地产物（仅自检，`dist/` 不入公开仓库；正式产物以 GitHub Releases 附件为准）：

- `dist\Nexere_0.10.0_x64-portable.zip` 与 `.sha256`
- `dist\Nexere_0.10.0_x64-setup.exe` 与 `.sha256`

`build-portable.ps1` 的行为（步骤与手工命令等价）：

1. `ui/`：无 `node_modules` 时先 `npm ci`，再 `npm run build`（`tsc --noEmit` + `vite build`）。
2. 根目录：`cargo build --release -p nexere-ssh-cli -p nexere-web` → `target\release\nexere.exe`（CLI）与 `nexere-web.exe`。
3. `apps\desktop\src-tauri`：`CARGO_PROFILE_RELEASE_LTO=thin`、`CARGO_BUILD_JOBS=6` 下 `cargo build --release --features custom-protocol` → `target\release\nexere-desktop.exe`。**必须带 `custom-protocol`**，否则 release 版不会内嵌前端、启动白屏。
4. 校验后暂存并打包：`Nexere.exe`（桌面端改名）、`nexere-cli.exe`（CLI 改名）、`nexere-web.exe`、`README.md`、`CHANGELOG.md`、`LICENSE`、`使用说明.txt`、`docs/USER-GUIDE.md`、`docs/FEATURES.md`、`docs/KNOWN-ISSUES.md`、`docs/screenshots/`（当前 38 张，版本变化时以实际截图数为准），生成 `SHA256SUMS.txt`，压缩为 zip，再自检条目并写 `.sha256` sidecar。**当前 zip 共 49 个文件**（`SHA256SUMS.txt` 覆盖其余 48 个）。构建脚本按版本校验 `docs/KNOWN-ISSUES.md` 等必需文档，缺文件会直接失败。

`build-installer.ps1` 的行为：校验版本/文档/新鲜度/桌面端 PE 版本 → `makensis /V2 nexere.nsi` → 校验生成的 `setup.exe` 的 `FileVersion`/`ProductVersion` 与 `FileDescription` → 写 `.sha256`。

常用参数：`build-portable.ps1` 支持 `-SkipBuild`（复用已构建产物，仍校验）、`-SkipFreshnessCheck`、`-SkipDocSync`、`-Version`、`-DistDir`、`-KeepStage`；`build-installer.ps1` 支持 `-SkipFreshnessCheck`、`-SkipDocSync`、`-Version`、`-Makensis`、`-DistDir`。后三个开关仅调试用，正式出包不要带。

> 文档冻结后、构建前不要改会被 `Assert-DocsSync` 检查的文件。公开文档不写占位符、不写死本地产物大小 / SHA；zip 内文档的哈希由当次 Release 产物决定。若确需重打 zip，必须重新构建并重算 `SHA256SUMS.txt` 与 `.sha256`。

## 三、手工构建（等价命令，排查用）

```powershell
# 前端
cd ui; npm ci; npm run build; cd ..

# CLI + Web
cargo build --release -p nexere-ssh-cli -p nexere-web

# 桌面端（LTO=thin，避免 fat LTO 吃内存）
cd apps\desktop\src-tauri
$env:CARGO_PROFILE_RELEASE_LTO = "thin"; $env:CARGO_BUILD_JOBS = "6"
cargo build --release --features custom-protocol
cd ..\..\..

# 安装包（makensis 路径按本机实际替换）
& "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe" /V2 installer\nexere.nsi
```

手工跑 makensis 不会做 PE 版本校验与 sidecar 生成；正式产物请以脚本/CI 为准。

## 四、版本号与文档同步

版本号的唯一权威来源是根 `Cargo.toml` 的 `[workspace.package].version`；`installer/common.ps1` 的 `Assert-VersionConsistency` 会校验以下 **8 处**：

1. `Cargo.toml` → `[workspace.package].version`
2. `apps/desktop/src-tauri/Cargo.toml` → `version`
3. `apps/desktop/src-tauri/tauri.conf.json` → `version`
4. `ui/package.json` → `version`
5. `ui/package-lock.json` → 根 `version`
6. `ui/package-lock.json` → `packages[""].version`
7. `installer/nexere.nsi` → `PRODUCT_VERSION`
8. `installer/nexere.nsi` → `VIProductVersion`（4 段：`<ver>.0`）

`Assert-DocsSync` 检查：`README.md` 出现两个产物名、`CHANGELOG.md` 有 `## <version>`、`docs/FEATURES.md` 与 `docs/ROADMAP.md` 含 `v<version>`、根目录 `使用说明.txt` 含 `Nexere <version>`。

`Assert-ArtifactFresh` 比较产物与源码最新修改时间：CLI/Web 看 `crates/` + 根 `Cargo.toml`/`Cargo.lock`；桌面端额外看 `apps/desktop/src-tauri/src`、`Cargo.toml`、`tauri.conf.json`、`ui/src`、`ui/dist/index.html`、`ui/index.html`、`ui/package.json`、`ui/vite.config.ts`。**只改文档/截图不会使二进制过期；改了上述源码就必须重新构建**。

产物大小与哈希口径：

- **公开文档（README / CHANGELOG / 使用说明 / USER-GUIDE / KNOWN-ISSUES 等）不写本地产物大小与 SHA-256**；一律以当次 GitHub Release 附件与 `SHA256SUMS.txt` / `.sha256` 为唯一权威。
- `SHA256SUMS.txt` 覆盖便携包内除自身外的全部文件；zip 自身哈希以 Release 附件的 `.sha256` 为准（zip 内含文档，无法自含自身哈希）；`setup.exe` 以同名 `.sha256` 为准。

`nexere-cli.exe` 口径：便携包内命令行程序名为 `nexere-cli.exe`（构建脚本把 `target\release\nexere.exe` 改名为 `nexere-cli.exe` 再打包）；命令行示例中的 `nexere` 指已加入 PATH 的等价命令，在便携包目录里请写作 `.\nexere-cli.exe`。桌面端为 `Nexere.exe`，Web 服务为 `nexere-web.exe`。

## 五、安装包行为（`installer/nexere.nsi`）

- 安装目录：`%LOCALAPPDATA%\Programs\Nexere`（**per-user，不需要管理员权限**），可选修改；不写 HKLM。
- 开始菜单快捷方式固定创建；桌面快捷方式在“组件”页可选（默认勾选）。
- 写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Nexere` 卸载项（显示名、版本、发布者、安装目录、图标、大小估算）；卸载时删除安装目录、开始菜单项、桌面快捷方式与卸载注册表项。
- 安装前检测 WebView2 Runtime（`SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`、`SOFTWARE\Microsoft\EdgeUpdate\Clients\...`、`HKCU\Software\Microsoft\EdgeUpdate\Clients\...` 三处）；缺失时弹窗询问是否打开官方下载页，随后**中止安装**（用户装完 WebView2 后重跑安装程序）。
- 版本资源：`VIProductVersion` / `VIAddVersionKey`（ProductName、FileDescription、CompanyName、FileVersion、ProductVersion、LegalCopyright）。
- 卸载只删除程序文件（`Nexere.exe`、`Uninstall.exe`）、安装目录、开始菜单项、桌面快捷方式与 HKCU 下的卸载/安装信息；**不会删除用户数据目录** `%USERPROFILE%\.nexere`（凭据库、配置、SSH/RDP 指纹、审计记录等）。主密码遗忘无法恢复，卸载/重装前请自行备份。

## 六、Linux / macOS 源码构建（0.10.0 无预编译包）

Linux（Ubuntu 22.04+ 参考）：

```bash
sudo apt-get install -y build-essential curl wget file pkg-config libssl-dev \
  libgtk-3-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf \
  libayatana-appindicator3-dev libasound2-dev libudev-dev libxdo-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

构建（在仓库根目录）：

```bash
(cd ui && npm ci && npm run build)
cargo build --release -p nexere-ssh-cli -p nexere-web
(cd apps/desktop/src-tauri && CARGO_PROFILE_RELEASE_LTO=thin cargo build --release --features custom-protocol)
```

- 为什么需要 `libasound2-dev` / `libudev-dev`：`nexere-rdp` 的 `cpal`（RDP 音频，Linux 走 ALSA）与桌面端串口 `serialport`（libudev）。
- 为什么需要 `libxdo-dev`：Tauri 全局快捷键/输入模拟相关依赖（`tray-icon`/`opener` 等配套）。
- 低配机器（≤4 GB 内存）：`CARGO_BUILD_JOBS=2 CARGO_PROFILE_RELEASE_LTO=false`，否则 fat LTO 可能吃光内存。

macOS（11+）：装好 Xcode Command Line Tools 与 Node 20+ 后同上命令（`ui` 构建 → `cargo build --release -p nexere-ssh-cli -p nexere-web` → 桌面端 `cargo build --release --features custom-protocol`）；本地无签名时 Gatekeeper 会拦截，正式分发需要 Apple 开发者证书并在 `tauri.conf.json` 的 `bundle.macOS` 配置签名/公证。

0.10.0 不提供 `.deb` / `.AppImage` / `.dmg` / `.msi` 成品；如后续恢复，`bundle.targets` 与 CI 需另行对齐。

## 七、CI 与发布说明

- `.github/workflows/ci.yml`：`fmt` / `clippy --workspace --no-deps --all-targets` / `cargo test --workspace`、`ui` 的 `npm ci` + `npm run build`、桌面端 `cargo test --lib` + `cargo clippy` + `cargo build --release --features custom-protocol`（Ubuntu 22.04 与 Windows），以及文档同步检查（`Assert-VersionConsistency` / `Assert-DocsSync`）。仅 PR / push 校验，不发布；macOS 不进入必需矩阵，由手动 `build.yml` 覆盖。
- `.github/workflows/build.yml`：**仅手动触发**的三平台试编译（Tauri 打包 deb/AppImage/nsis/msi/dmg 作为 artifact），不发布、不产生本仓库的正式 setup.exe/portable.zip。
- `.github/workflows/release.yml`：在维护者确认后**手动推送的 `v*` tag** 上运行于 `windows-latest`：安装 Rust / Node / NSIS → 构建 UI → `installer/build-portable.ps1` → `installer/build-installer.ps1` → 校验 SHA-256 → 用 `GITHUB_TOKEN` 创建/更新**非 draft** Release（`make_latest`，同 tag 重跑幂等），上传 `Nexere_<版本>_x64-setup.exe`、`Nexere_<版本>_x64-portable.zip` 与各自 `.sha256`；`workflow_dispatch` 仅构建并上传 Actions artifact，只有选中 `v*` tag ref 时才进入发布。Linux/macOS 不发布预编译包（沿用“从源码构建”口径）。
- 日常修改**不得自动 push、打 tag、创建 Release 或上传任何文件**；发布由维护者确认后手动执行（详见 `docs/RELEASE.md` 与 `CONTRIBUTING.md`）。
- 主 CI 在 GitHub Actions 的 Ubuntu 22.04 与 Windows runner 上运行；macOS runner 容量不足时会把必需任务直接取消，因此仅保留手动 `build.yml`。发布流程在 `windows-latest` 上安装 NSIS（`choco install nsis` 或另设 `NEXERE_MAKENSIS`）；Node/Rust 版本以 workflow 为准。

## 八、故障排查

- **桌面端白屏 / "localhost 拒绝连接"**：桌面端构建漏了 `--features custom-protocol`，或 `ui/dist` 未构建/过期；重新 `npm run build` 后按 `--features custom-protocol` 重编桌面端。
- **`Assert-ArtifactFresh` 失败**：源码比 exe 新。重跑 `build-portable.ps1`（不带 `-SkipBuild`）；只有确认接受旧产物时才加 `-SkipFreshnessCheck`。
- **`Assert-DocsSync` 失败**：按报错补齐版本号/文档；ROADMAP 要写 `v<version>` 字面量（`当前版本：**v0.10.0**`），使用说明要含 `Nexere <version>`。
- **`makensis` 找不到**：设 `NEXERE_MAKENSIS` 或传 `-Makensis`；不要依赖 Tauri 自举下载 NSIS（网络差时会报 `拒绝访问 (os error 5)`）。
- **PS 5.1 中文乱码/解析错误**：`installer/*.ps1` 必须 UTF-8 with BOM；不要用无 BOM 的 UTF-8 覆盖。
- **`Bad text encoding: nexere.nsi:1`**：`installer/nexere.nsi` 被去掉了 UTF-8 BOM；重新以 UTF-8 with BOM 保存（NSIS 3.13 必需），不要用默认 ANSI/无 BOM 的编辑器另存。
- **PS 5.1 把正常进度当错误**：npm / cargo / makensis 往 stderr 写进度时会触发 `NativeCommandError`；打包脚本已用 `Continue` + `$LASTEXITCODE` 处理，手写命令请勿在调用前设 `$ErrorActionPreference='Stop'`。
- **`ui/package-lock.json` 版本校验失败**：根 `version` 与 `packages[""].version` 两处都要改；PS 5.1 不要直接 `ConvertFrom-Json` 该文件。
- **便携包缺 `docs/KNOWN-ISSUES.md` 等文档**：`build-portable.ps1` 要求 `docs/FEATURES.md`、`docs/USER-GUIDE.md`、`docs/KNOWN-ISSUES.md` 均存在，缺失会直接失败；补齐后再打包。

## 九、更新检查（0.10.0）

- `apps/desktop/src-tauri/src/pro.rs` 的 `check_update` 查询 `https://api.github.com/repos/<repo>/releases/latest`（`User-Agent: Nexere-Desktop`，12 秒超时，客户端直连、无中转）；默认仓库 `cookiesky01/Nexere`，空配置回退默认，旧默认 `nexere-ssh/nexere` 自动迁移，用户自填的其他仓库保持不变。
- UI（`ui/src/App.tsx`、`ui/src/components/ProPanels.tsx`）：启动后查询一次并在顶部显示「发现新版本 x.y.z」提示条（下载并安装更新 / 稍后 / 忽略此版本），设置 → 版本可手动检查；当前版本 = 最新时显示「已是最新版本 0.10.0」，有新版时显示「发现新版本 x.y.z / 前往下载页 / 下载并安装更新」与更新摘要，并始终保留默认仓库说明与「手动更新（百度网盘，提取码 2026）」入口；检查只比较版本并提示，安装版由用户点击后下载、校验 SHA-256、静默覆盖安装并重启，便携版只提示前往发布页手动替换，**不后台定时升级、不做签名校验**。
- 一键更新流程：`apply_update` 重新查询 Release → `resolve_setup_asset` 选择 `Nexere_<版本>_x64-setup.exe` → 下载到 `%LOCALAPPDATA%\Nexere\updates` 并上报进度 → 校验大小与 SHA-256 → 以 `/S` 静默启动 NSIS 安装程序（`NEXERE_AUTO_UPDATE=1`）→ 退出本进程；`nexere.nsi` 等待旧进程退出后覆盖安装并重启；缺 SHA-256 或 GitHub 不可达时仅保留手动入口（详见 `docs/RELEASE.md` 与 `KNOWN-ISSUES.md`）。
- 手动运行安装包时若 `Nexere.exe` 正在运行，`nexere.nsi` 的 `.onInit` 会检测到并弹出「是否关闭 Nexere 并继续安装」确认框：选择「是」会结束旧进程并等待退出后覆盖文件，选择「否」则取消安装；`/S` 静默安装（非自动更新）会直接结束旧进程，自动更新模式保持原有的等待退出逻辑。
