# AGENTS.md — 仓库协作约定

本文件写给在本仓库工作的自动化代理与贡献者。目标：让修改可验证、文档与版本同步、公开仓库不泄露本机信息，并避免误发布。

## 项目速览

- 产品：**Nexere 运维台**，Windows 10/11 x64 桌面端（Tauri 2 + Rust + React/TypeScript）。
- 版本：当前 `0.10.0`；许可证 `AGPL-3.0-or-later`。
- 公开仓库：`https://github.com/cookiesky01/Nexere`；文档站点：`https://nexere.readthedocs.io/`。
- 主要目录：
  - `crates/`：`nexere-ssh-core`（含 VNC 等核心）、`nexere-rdp`、`nexere-ssh-cli`、`nexere-vault`、`nexere-web`。
  - `apps/desktop/src-tauri/`：桌面端 Rust 命令与 Tauri 配置。
  - `ui/`：React 前端；`ui/src/components/` 为各功能面板。
  - `docs/`：公开文档；`docs/index.md` 为 RTD 首页；`docs/RELEASE.md` 为下载/更新/发布说明；`docs/KNOWN-ISSUES.md` 为已知限制与兼容性。
  - `installer/`：`common.ps1`（版本/文档/新鲜度校验）、`build-portable.ps1`、`build-installer.ps1`、`nexere.nsi`。
  - `.github/workflows/`：`ci.yml`、`release.yml`。

## 发布约定（重要）

- **日常修改不得自动 push、打 tag、创建 Release 或上传任何文件；只有用户明确说“上传”后才允许执行这些动作。** 任何对外发布动作必须由维护者在用户明确授权后手动执行。
- 发布路径：维护者在 `main` 上确认 → 创建并推送 `v<版本>` 标签 → `release.yml` 在 GitHub Actions 中构建并创建非 draft Release。CI 由 `GITHUB_TOKEN` 上传；本地构建只作自检。
- 不要用个人凭据或 API token 直接从本地上传 Release 资产；若凭据不可用，走 Actions。
- 发布失败时不要覆盖已发布 tag 的资产；按 `docs/RELEASE.md` 的回滚步骤先删错误 Release/tag 再重推。
- 公开文档**不写死本机构建产物的大小 / SHA-256**；以 Release 附件中的 `SHA256SUMS.txt` / `.sha256` 为唯一权威。
- 涉及用户数据/凭据/隐私的改动，先检查公开仓库边界（见下）。

## 公开仓库边界

**不要提交 / 不要在公开文档引用：**

- `docs/evidence/`（原始探针、截图、审计报告、内部留档，含 `docs/evidence/archive/`）
- `docs/copyright/`（软著 PDF、源稿、生成脚本；仅本地留档）
- `design/`（设计迭代稿）
- `.shots/`（本机探针与截图脚本）
- 根 `audit-ui-*.json`、`after/`、`supplement/`
- `dist/`、`target/`、`ui/dist/`、`node_modules/`、`.venv-docs/`、`site/`
- 本机绝对路径（盘符路径）、个人目录、用户名/邮箱、GitHub 凭据、SSH 私钥、token、cookie、任何真实服务器地址/密码

`docs/EVIDENCE-<版本>.md`、`docs/BUG-REVIEW.md` **仅作本地内部留档**（归档在 `docs/evidence/archive/`），不进入公开仓库、RTD 站点与便携包，公开文档不引用。公开文档只写面向用户与贡献者的功能、操作、限制、构建与发布说明，不写调试记录、审计/探针结果、测试计数、修复流水账或内部路径。需要原始验证记录时放在本地留档，按需单独提供。

## 版本与文档同步

版本号 8 处一致（`Assert-VersionConsistency`）：

1. 根 `Cargo.toml`（`[workspace.package].version`）
2. `apps/desktop/src-tauri/Cargo.toml`
3. `apps/desktop/src-tauri/tauri.conf.json`
4. `ui/package.json`
5. `ui/package-lock.json` 顶层 `version`
6. `ui/package-lock.json` `packages[""].version`
7. `installer/nexere.nsi` `PRODUCT_VERSION`
8. `installer/nexere.nsi` `VIProductVersion`（四段，如 `0.10.0.0`）

文档同步（`Assert-DocsSync`）：README（含 `Nexere_<版本>_x64-setup.exe`、`Nexere_<版本>_x64-portable.zip`）、CHANGELOG `## <版本>`、FEATURES/ROADMAP 对应当前版本、`使用说明.txt` 含 `Nexere <版本>`。

修改版本、功能、限制或交互时，同步更新：README、CHANGELOG、`docs/FEATURES.md`、`docs/USER-GUIDE.md`、`docs/ROADMAP.md`、`docs/KNOWN-ISSUES.md`、`docs/RELEASE.md`、`docs/index.md`、`installer/README.md`、`使用说明.txt`；`docs/ARCHITECTURE.md` 在结构或交互模型变化时同步。便携包文档为 `docs/USER-GUIDE.md`、`docs/FEATURES.md`、`docs/KNOWN-ISSUES.md` + 38 张截图；不打包内部留档文件。

## 构建与验证

在 PowerShell 中（本机环境；CI 见 workflow）：

```powershell
# 版本 / 文档校验（先 dot-source common.ps1）
. .\installer\common.ps1
Assert-VersionConsistency -Version 0.10.0 -RepoRoot (Get-Location)
Assert-DocsSync -Version 0.10.0 -RepoRoot (Get-Location)

# UI
cd ui; npm run build; cd ..

# 测试（必需）
cargo test --workspace --offline
cd apps\desktop\src-tauri; cargo test --lib --offline
cd ..\..\..
cargo clippy --workspace --no-deps --all-targets -- -D warnings
cargo clippy --manifest-path apps\desktop\src-tauri\Cargo.toml --no-deps --all-targets -- -D warnings

# 本地打包自检
cd installer
.\build-portable.ps1
.\build-installer.ps1
```

- 本机 Rust 需显式设置 `CARGO_HOME` / `RUSTUP_HOME`（见 `installer/README.md`）；本机 fat LTO 会崩 `rustc`，用 `CARGO_PROFILE_RELEASE_LTO=thin`、`CARGO_BUILD_JOBS=6`。依赖已缓存可加 `--offline`；首次/新增依赖需联网解析。
- `*.ps1` 必须保留 UTF-8 BOM：PowerShell 5.1 无 BOM 时会按 ANSI 解析导致中文/引号错误；编辑后检查 BOM（`ef bb bf`）。
- `docs/` 站点本地验证：`.venv-docs\Scripts\python -m mkdocs build --strict`（或 `mkdocs serve`）。
- 验证要求：不能只说“检查无误”；改动需给出可复现命令与结果（测试结果、构建/文档校验、必要的探针或日志）。前端交互用浏览器探针（`.shots/`，不进仓库）在 1440 / 1152 / 960 宽度与亮/暗主题下验证，不只看编译通过。验证记录留在本地留档，不写入公开文档。

## 代码约定

- Rust：`cargo fmt --all` 后再提交；`clippy -D warnings` 必须通过；错误用 `thiserror`（`nexere-core::Error`），不要静默 `unwrap` 用户输入；用户可见报错中文 + 英文 i18n 由前端映射。
- 前端：函数组件 + hooks；所有用户可见文案走 `t("中文", {占位符})` 并在 `ui/src/i18n.ts` 的 `en` 表补英文；动态标签（协议/分类/主题/语言）也要进表；避免硬编码中文（RDP 后端返回的少量英文提示在 `RdpView` 映射）。
- 右键菜单：全局 `contextmenu` 仅对可编辑输入（非 `.xterm`）放行原生菜单；终端/文件/空白区/侧栏主机各自 `onContextMenu` 并 `preventDefault`，坐标按视口夹取。
- 下载落点：本机窗格默认 `~/Downloads`（`local_downloads` 自动创建）；下载到本机窗格当前目录，传输项显示目标路径并支持「打开文件夹」。
- 侧栏多选：`host-check` 为 `span`（`.host-check` 样式），不要改为 `input`；批量执行通过 `opsSeed` 预选到 `BatchPanel`。
- 应用市场：停止 = 结束远端服务 + 关闭本应用打开的窗口（`app-*`）+ 关闭隧道；DSH 以 `--no-open` 启动，按日志实际端口与 `?token=` 打开；停止后用 `marketProbe` 复核，仍在运行要报失败，不谎报已停止。
- 测试：每个后端修复配单元测试/回归测试；前端修复配探针断言（可用演示模式 `IS_MOCK`）；关键路径在本地留档验证结果，不写入公开文档。

## 文档站点（Read the Docs）

- `docs/index.md`：RTD 首页；`mkdocs.yml`：导航/主题/`exclude_docs`；`.readthedocs.yaml`：RTD 构建配置；`docs/requirements.txt`：固定 `mkdocs-material` 版本。
- 公开文档互链用同目录相对路径（`USER-GUIDE.md`、`FEATURES.md`、`KNOWN-ISSUES.md`）；GitHub/Releases/RTD 外链用完整 URL。
- RTD 项目：`nexere`（<https://readthedocs.io/projects/nexere/>），公开地址 <https://nexere.readthedocs.io/>。若项目 slug/默认分支变化，同步改 `mkdocs.yml`、README、`docs/RELEASE.md`、`docs/index.md`。
- RTD 后台若显示 “no versions yet”，需确认 GitHub 集成已连接并触发首次构建（或按项目设置使用 Direct upload/手动 Build）。

## 提交前检查清单

- [ ] `git status` 中没有 `docs/evidence`、`docs/copyright`、`design`、`.shots`、`dist`、`target`、`ui/dist`、`.venv-docs`、`site`、根临时 JSON 等敏感/本机文件
- [ ] `grep` 确认无本机绝对路径、用户名、token、私钥、真实主机地址/密码（示例 IP 用 192.168/10.0 文档段）；公开文档无调试记录/审计/探针/测试计数/内部路径
- [ ] 版本 8 处一致 + README/CHANGELOG/FEATURES/ROADMAP/KNOWN-ISSUES/使用说明 已同步
- [ ] 测试与 clippy 全绿；文档校验与 `mkdocs build --strict` 通过
- [ ] 未执行 `git push` / tag / Release（除非用户明确说“上传”并经维护者确认）
