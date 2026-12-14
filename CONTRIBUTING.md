# 贡献指南

先说结论：**提 PR 之前，`cargo test --workspace`、`cargo clippy --workspace --no-deps --all-targets -- -D warnings`、`tsc --noEmit` + `vite build` 三件套必须是绿的；改到桌面壳或打包脚本时，按下方“桌面端与打包”再跑一遍。**

> **发布约定（先读）**：日常修改**不得自动 push、打 tag、创建 Release 或上传任何文件**。只有维护者/用户**明确说“上传”**后，才允许执行 `git push`、创建并推送 `v*` 标签、创建 Release 或上传资产；未获明确授权时，一切发布动作保持禁止。发布由维护者确认后**手动执行**（确认 → 手动推送 `v*` 标签 → GitHub Actions 构建并创建非 draft Release）。CI 只在 tag 触发或手动 `workflow_dispatch` 时构建；`workflow_dispatch` 仅构建/上传 artifact，选中 tag ref 才发布。不要用个人凭据或 API token 从本地上传 Release 资产。详见 [RELEASE.md](docs/RELEASE.md) 与 [AGENTS.md](AGENTS.md)。

## 环境

| 需要 | 版本 / 说明 |
|---|---|
| Rust | 1.80+（`rust-toolchain.toml` 固定 stable，含 rustfmt / clippy，`rustup show` 会自动读取） |
| Node | 20（CI 用 20；`ui/` 下 `npm ci` 后 `npm run build`） |
| 系统库（Linux） | `build-essential pkg-config libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf libayatana-appindicator3-dev libasound2-dev libudev-dev libxdo-dev`（`libasound2-dev` 供 RDP 音频 `cpal`，`libudev-dev` 供串口，`libxdo-dev` 供桌面端输入/快捷键；WebKitGTK 4.1 自带 libsoup 3） |
| Windows 打包 | 本机 `makensis`（Tauri 的 NSIS 或自装 NSIS 3.x 均可，`build-installer.ps1` 会探测）；PowerShell 5.1 可直接跑 `installer/*.ps1`（脚本已用临时 `Continue` + `$LASTEXITCODE` 处理 PS 5.1 把 npm/cargo/makensis 的 stderr 进度当错误的问题） |
| 头文件 / 链接 | 已含在上行；Debian/Ubuntu 先 `sudo apt-get update` |

## 本地检查

```bash
# 后端：全部测试 + clippy（含测试/示例目标）
cargo test --workspace
cargo clippy --workspace --no-deps --all-targets -- -D warnings
cargo fmt --all -- --check

# 桌面端测试单独跑（不并入 workspace）
cd apps/desktop/src-tauri && cargo test --lib --offline && cd ../../..

# 前端：类型检查 + 构建（等价于 CI 的 ui job）
cd ui && npm ci && npm run build && cd ..

# 桌面端：必须带 custom-protocol，否则 release 会去连 devUrl 白屏
cd apps/desktop/src-tauri
CARGO_PROFILE_RELEASE_LTO=thin CARGO_BUILD_JOBS=6 cargo clippy --all-targets -- -D warnings
CARGO_PROFILE_RELEASE_LTO=thin CARGO_BUILD_JOBS=6 cargo build --release --features custom-protocol
```

> 本机（32 核 / 16 GB）实测 fat LTO 会崩 rustc，请用 `LTO=thin` 且 `-j 6~8`；CI runner 资源不同，不强制 LTO 档位。

## 桌面端与打包

- 桌面端产物：`apps/desktop/src-tauri/target/release/nexere-desktop.exe`（Windows）；根 workspace 构建出 `target/release/nexere.exe`（CLI，打包时改名为 `nexere-cli.exe`）与 `nexere-web.exe`。
- 版本号与文档必须一起动；打包脚本会拦截不同步：
  - `installer/build-portable.ps1`：重编前端 + 根 workspace + 桌面端 → 组装 `dist/Nexere_<版本>_x64-portable.zip` 与 `.sha256`（`-SkipBuild` 可复用现有产物）；打包 `docs/USER-GUIDE.md`、`docs/FEATURES.md`、`docs/KNOWN-ISSUES.md` 与 `docs/screenshots/`，缺文档会直接失败。
  - `installer/build-installer.ps1`：强制 `-DAPP_VERSION` / `-DAPP_SOURCE` 指向最新桌面端产物，校验 PE 版本资源与源码新鲜度后调用 `makensis`，产出 `dist/Nexere_<版本>_x64-setup.exe` 与 `.sha256`。
  - `installer/common.ps1` 的 `Assert-VersionConsistency`（8 个落点）、`Assert-DocsSync`、`Assert-ArtifactFresh` 会在打包前执行；只做调试时才用 `-SkipDocSync` / `-SkipFreshnessCheck`，不要带进发布。
- `installer/*.ps1` 必须保存为 **UTF-8 with BOM**：Windows PowerShell 5.1 按 ANSI 读无 BOM 的中文与 here-string 会直接语法错误；`installer/nexere.nsi` 也必须 **UTF-8 with BOM**（NSIS 3.13 缺 BOM 报 `Bad text encoding: nexere.nsi:1`）。编辑后请检查 BOM 是否还在（`Format-Hex` 看开头 `EF BB BF`），不要用会去 BOM 的方式覆盖 nsi。
- PS 5.1 会把 npm / cargo / makensis 写到 stderr 的正常进度当终止错误；打包脚本里的外部命令一律临时 `$ErrorActionPreference='Continue'` 后用 `$LASTEXITCODE` 判定，新增调用请沿用（见 `installer/README.md` 第一节）。
- 打包前请关闭正在运行的 Nexere（`Nexere.exe` / `nexere-cli.exe` 占用会令 `Remove-Item`/复制失败）。
- 只改了文档/截图时不必重编二进制；`Assert-ArtifactFresh` 以源码与产物时间比较，源码更新后必须重新出包。
- 本地产物只作自检：`dist/`、`target/`、`ui/dist/` 不入库；**公开文档不写死本机构建产物的大小 / SHA-256**，一律以当次 GitHub Release 附件中的 `SHA256SUMS.txt` / `.sha256` 为唯一权威。

## 版本与文档同步清单（发版必做）

1. 版本号 8 个落点：根 `Cargo.toml` 的 `workspace.package.version`、`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/tauri.conf.json`、`ui/package.json`、`ui/package-lock.json`（根 `version` 与 `packages[""]` 两处）、`installer/nexere.nsi` 的 `PRODUCT_VERSION` 与 `VIProductVersion`（四段，末位补 0）。
2. 文档：`CHANGELOG.md` 新增 `## <版本> — <日期>`；`README.md` 更新版本、下载入口/产物名、功能与限制；`docs/FEATURES.md`、`docs/USER-GUIDE.md`、`docs/ROADMAP.md`、`docs/KNOWN-ISSUES.md`、`docs/RELEASE.md`、`docs/index.md`、`installer/README.md`、根 `使用说明.txt` 同步；`docs/ARCHITECTURE.md` 只写分层/格式/设计（结构或交互模型变化时同步）。公开文档只保留面向用户与贡献者的内容，不写开发调试过程、内部验证细节或本机环境信息。
3. 截图：界面或品牌文案变化时重拍 `docs/screenshots/` 并更新 README / USER-GUIDE / FEATURES 引用；不要保留旧品牌截图、调试截图或旧版本截图。当前 38 张（含 `update.png`：设置 → 版本）；`real-run.png` 已移除、`split.png` 保留；RDP 为演示模式占位画面（`rdp.png` 与 README 图注均注明）。
4. 公开仓库边界：不提交、不在公开文档引用本地留档与本机产物——原始验证记录、调试截图、内部报告、设计稿、本地脚本、临时产物、内部留档（验证记录与缺陷审查等）、`dist/`、`target/`、`ui/dist/`、`node_modules/`、`.venv-docs/`、`site/`；不写本机绝对路径、个人目录、用户名/邮箱、GitHub 凭据、SSH 私钥、token、cookie、真实服务器地址/密码。示例 IP 用 `192.168.x` / `10.0.x` 文档段。
5. 本地验证：`installer\common.ps1` 的 `Assert-VersionConsistency`、`Assert-DocsSync` 通过；跑一次 `build-portable.ps1` 与 `build-installer.ps1` 作打包自检。**不在公开文档回填本地大小/SHA**；校验以 Release 附件与 `SHA256SUMS.txt` / `.sha256` 为准。便携包内文档回填完成即冻结，之后再改须重打 zip 并重算哈希。
6. 发布：只有维护者/用户**明确说“上传”**后，才由维护者手动推送 `v*` 标签；`release.yml` 在 `windows-latest` 上构建（安装 Rust / Node / NSIS → 构建 UI → `build-portable.ps1` → `build-installer.ps1` → 校验 SHA-256 → 由 `GITHUB_TOKEN` 创建/更新**非 draft** Release 并 `make_latest`）；`workflow_dispatch` 仅构建/上传 artifact，选中 `v*` tag ref 才进入发布；`build.yml` 仅手动试编译。Linux / macOS 不发布预编译包。校验和、`SHA256SUMS.txt`、release notes 随构建生成；不要在 tag 之后手改源码再补包；发布失败按 `docs/RELEASE.md` 的回滚步骤先删错误 Release/tag 再重推。
7. 文档站：`docs/` 同时构建 Read the Docs（`mkdocs.yml` / `.readthedocs.yaml` / `docs/requirements.txt`）。依赖版本固定（`mkdocs-material` 固定版本，不要改成开放范围）；本地验证 `.venv-docs\Scripts\python -m mkdocs build --strict`。`docs/` 内互链用同目录相对路径（`USER-GUIDE.md`、`FEATURES.md` 等）；README/Releases/RTD 外链用完整 URL。`docs/index.md`、`mkdocs.yml`、`.readthedocs.yaml` 由维护者维护，改动需同步 `docs/RELEASE.md`。

## 代码约定

- **业务逻辑放 `crates/`，不放 `apps/`**。桌面壳和 CLI 都只是“翻译层”，同一份逻辑要能被两边复用；`crates/nexere-web` 也只用 core / vault，不反向依赖桌面端。
- 错误信息写给人看，不写给编译器看。`Error::Timeout` 的文案应该是“连不上 10.0.3.21:22，15 秒超时”，不是“io error”。
- 注释解释“为什么”，不解释“是什么”。`// 这里比对指纹必须在认证之前，否则凭据已经发出去了` 是好注释；`// 调用 verify` 不是。
- 公共 API 的文档注释用中文，保持和现有代码一致。
- 前端不直接 `import` 后端实现，一律经 `ui/src/api.ts`；演示模式与真机模式只差这一个文件，新增能力两边都要有可演示路径。
- 界面文案走 `ui/src/i18n.ts` 的 `t()`，中英两套键同时补齐；规范见 `docs/FEATURES.md` 末尾“文案与文档规范”。
- 安全相关：凭据只在 Rust 侧解密；任何返回给 WebView 的 DTO 不得包含密码、私钥口令或跳板机凭据；预览/链接走 `safeUrl` 与系统浏览器；不要在 WebView 里拼未净化的 HTML。
- 更新器（`apps/desktop/src-tauri/src/pro.rs` + `ui/src/components/ProPanels.tsx`）：只查询公开 GitHub API（`releases/latest`，`User-Agent: Nexere-Desktop`，12 秒超时、无中转），只做版本比较与链接跳转；不自动下载、不自动安装、不做签名校验；默认仓库 `cookiesky01/Nexere`，空配置回退默认，旧默认自动迁移，用户自填仓库保持；GitHub 不可达时给手动更新（百度网盘）入口。

## 提交信息

```
feat(sftp): 支持拖拽上传
fix(ssh): 修正指纹校验发生在认证之后的问题
docs: 补充 IPv6 连接排查
```

## 加一个新能力（以 X11 转发为例）

1. 若涉及新协议，先在 `crates/nexere-core/src/model.rs` 的 `Protocol` 枚举与主机表单里加类型，并补迁移/默认值。
2. 在 `crates/nexere-core` 新建模块（如 `x11.rs`），对外暴露与 `SshClient` / `SftpClient` 同构的接口；协议解析尽量做成无 IO 的纯函数，便于单测。
3. 在 `crates/nexere-core/src/lib.rs` 里 `pub use` 出去。
4. CLI 加子命令/参数，桌面端加 `#[tauri::command]` 并在 `lib.rs` 注册，前端加面板与 `api.ts` 的演示/真机两条路径。
5. 涉及凭据或指纹的，按“关于安全”写清流转；涉及会话的，锁库 / 退出 / 关标签时的清理路径都要覆盖。
6. 补单测；能起真实服务器的场景补一个集成测试或可复现的手工验证步骤，并在 PR 描述中附上复现方式与结果。

**不要**为了让某个 UI 好用就去改核心接口的语义——先想清楚 CLI 用不用得上。

## 关于安全与公开仓库边界

- 任何涉及密钥、密码、指纹的改动，都要在 PR 描述里写清楚“凭据在什么时候、经过哪里、存到哪”。
- 禁止把密码写进日志、错误信息、崩溃报告；`list_hosts` 等 DTO 返回前必须脱敏。
- 不允许引入“跳过指纹校验”或“默认接受新指纹”的开关；真要重置，让用户手工删 `known_hosts.json` / `rdp_known_hosts.json` 记录。
- 新增页面/预览能力时考虑 XSS 与 CSP：不要放宽 `tauri.conf.json` 的生产 CSP，不要在 `sandbox` iframe 上加 `allow-scripts` / `allow-same-origin`。
- 安全修复请附复现步骤与验证方式（尽量补回归测试），不要只写结论。
- **公开仓库边界**：不提交、不在公开文档引用本地留档与本机产物：原始验证记录、调试截图、内部报告、设计稿、本地脚本、临时产物、内部留档（验证记录与缺陷审查等）、`dist/`、`target/`、`ui/dist/`、`node_modules/`、`.venv-docs/`、`site/`；不写本机绝对路径、个人目录、用户名/邮箱、GitHub 凭据、SSH 私钥、token、cookie、真实服务器地址/密码。示例 IP 用 `192.168.x` / `10.0.x` 文档段。
- **发布/上传**：日常修改不自动 push、不自动打 tag、不自动创建 Release、不上传任何文件；只有用户明确说“上传”并由维护者确认后，才手动执行（`git push` → 手动打并推送 `v*` tag → Actions 构建）。PR 合并前请自查 `git status`、`git diff` 与上述边界。
