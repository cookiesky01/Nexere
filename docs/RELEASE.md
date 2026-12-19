# 更新与发布

本文说明 Nexere 的下载渠道、版本检查、发布流程与文档站点。所有产物以 GitHub Releases 附件和其中的校验文件为准；本文档不记录本机构建产物的哈希。

## 下载渠道

| 渠道 | 地址 | 说明 |
|---|---|---|
| GitHub Releases（推荐） | <https://github.com/cookiesky01/Nexere/releases/latest> | 每个版本附带 `Nexere_<版本>_x64-setup.exe`、`Nexere_<版本>_x64-portable.zip`、对应 `.sha256` 与 `SHA256SUMS.txt` |
| 百度网盘（手动） | <https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026>（提取码 `2026`） | GitHub 访问不畅时使用；应用内「设置 → 版本」也提供同一入口 |
| 源码 | <https://github.com/cookiesky01/Nexere> | 按 [README](https://github.com/cookiesky01/Nexere#从源码构建) 或 [installer/README](https://github.com/cookiesky01/Nexere/blob/main/installer/README.md) 构建 |

### 校验

1. 下载 Release 附件中的 `SHA256SUMS.txt`（便携包内也附带一份）。
2. 在下载目录执行：

```powershell
Get-FileHash .\Nexere_0.10.0_x64-setup.exe -Algorithm SHA256
```

3. 与 `SHA256SUMS.txt` / `.sha256` 中的值比对；不一致请重新下载，不要运行。

> 不要以 README、教程或历史文章里写死的数字作为校验依据；版本迭代后以当次 Release 附件为准。

## 应用内检查与一键更新

- 入口：**设置 → 版本**。
- 默认查询 `https://api.github.com/repos/cookiesky01/Nexere/releases/latest`（仓库 `cookiesky01/Nexere`）。查询只读取公开的 GitHub Releases 最新版本信息，不经过任何中转服务。
- 启动后查询一次并在顶部提示，或在设置里手动检查；发现新版本时显示新版本号、更新说明、「前往下载页」；安装版显示「下载并安装更新」，便携版只提示前往发布页下载便携包；已是最新时显示「已是最新版本 0.10.0」与仓库说明。
- 旧版本配置里的默认仓库 `nexere-ssh/nexere` 会自动迁移为 `cookiesky01/Nexere`；用户自行填写的其他仓库保持不变。
- 同一区域提供**百度网盘手动更新**入口与提取码 `2026`，用于 GitHub 访问不畅的场景。
- **下载并安装更新（用户触发）**：安装版点击「下载并安装更新」后，后端重新查询 Release，自动选择 `Nexere_<版本>_x64-setup.exe` 及其 SHA-256（优先使用 Release 资产 digest，其次读取同名 `.sha256` 或 `SHA256SUMS.txt`）；缺少可校验安装包时不会提供应用内更新，仅保留手动下载入口。安装包下载并校验 SHA-256 通过后，以静默参数运行安装程序覆盖当前安装并重启 Nexere。便携版只提示前往发布页下载新便携包，不在应用内安装。
- **范围与限制**：仅 Windows x64 安装版可被覆盖；便携版一键更新后会安装到 `%LOCALAPPDATA%\Programs\Nexere` 并变为安装版。不会后台定时检查或静默升级，不做代码签名校验；一键更新需要访问 `api.github.com` 与 `github.com` 下载资产，GitHub 不可达或资产缺少 SHA-256 时请走百度网盘手动更新。手动运行安装包时若 Nexere 正在运行，安装器会询问是否关闭并继续安装（选择「否」则取消安装）；自动更新模式会等待旧进程退出（最多约 30 秒）。
- 更新不会修改 `~/.nexere/` 下的凭据库、指纹库、审计记录与设置；覆盖安装后数据保留（仍建议定期在「设置 → 数据」备份）。
- 历史版本的安装包请到 Releases 页面选择对应 tag；公开文档不列产物的本地大小与哈希。

## 版本策略

- 版本号格式 `主.次.修订`，当前 `0.10.0`。
- 版本号在 8 处保持一致：根 `Cargo.toml`、`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/tauri.conf.json`、`ui/package.json`、`ui/package-lock.json`（顶层与 `packages[""]`）、`installer/nexere.nsi`（`PRODUCT_VERSION` 与 `VIProductVersion`）；构建前由 `installer/common.ps1` 的 `Assert-VersionConsistency` 校验。
- 文档口径由 `Assert-DocsSync` 校验：README 中出现当前版本的两个产物名；CHANGELOG 有 `## <版本>`；FEATURES / ROADMAP 对应当前版本；`使用说明.txt` 含当前版本。
- 版本变更时同步：README、CHANGELOG、`docs/FEATURES.md`、`docs/USER-GUIDE.md`、`docs/ROADMAP.md`、`docs/KNOWN-ISSUES.md`、`docs/ARCHITECTURE.md`、`docs/RELEASE.md`、`docs/index.md`、`installer/README.md`、`使用说明.txt`。

## 发布流程（GitHub Actions）

发布由维护者**明确确认后手动执行**，日常修改不会自动上传：

1. 在本地完成修改与验证（测试、构建自检、文档同步）。
2. 提交到 `main`；`ci.yml` 运行测试、clippy、文档校验与构建检查。
3. 维护者确认发布版本与日期后，创建并推送标签：

```bash
git tag -a v0.10.0 -m "Nexere 0.10.0"
git push origin main
git push origin v0.10.0
```

4. `release.yml` 在 `windows-latest` 上：检出 → 安装 Rust / Node / NSIS → 构建 UI → `build-portable.ps1` → `build-installer.ps1` → 校验 SHA-256 → 由 Actions 的 `GITHUB_TOKEN` 创建/更新 Release（**非 draft**，`make_latest`）。
5. Release 附件包含 setup、portable、两者 `.sha256` 与 `SHA256SUMS.txt`；资产由 CI 产出，**资产哈希以 Release 为准**，本地构建仅作自检。
6. 发布后核对：Releases 页面为 Latest 且非 draft；资产齐全；`SHA256SUMS.txt` 可逐个校验；README 下载链接可打开；RTD 构建成功。

> 约定：**不接受“改完自动 push / 自动发版”**。任何 `git push`、tag、Release 或上传都必须由维护者明确授权后手动执行；CI 只在 `v*` 标签或手动 `workflow_dispatch` 时运行发布任务。详见 [CONTRIBUTING.md](https://github.com/cookiesky01/Nexere/blob/main/CONTRIBUTING.md)。

### 发布失败时

- 若 Actions 在创建 Release 前失败：修复后删除并重新打 tag（`git push origin :refs/tags/v0.10.0` 后再推）。
- 若已生成错误 Release：先在 GitHub Releases 删除该 Release 与 tag，再修复并重推；不要在旧 tag 上重复上传不同内容的资产。
- 若仅有部分资产上传失败：重新运行失败的 workflow job（`workflow_dispatch` 或 rerun），由工作流重新校验并补齐。

### 为什么资产在 CI 构建

- 本地构建环境（Rust 缓存路径、Node 版本、NSIS 版本）与 CI 不同，二进制与哈希必然不同；公开文档写死本机哈希会导致校验失败。
- 由 CI 统一构建、统一校验、统一上传，可复现且不依赖任何个人机器。
- 因此：**公开文档不写产物大小 / SHA-256**，只有 `SHA256SUMS.txt` / `.sha256` 与当次 Release 附件是权威值。

## 失败回滚与历史版本

- 历史版本保留在 Releases 页面；不覆盖已发布 tag 的资产。
- 各版本变更摘要见 [CHANGELOG.md](https://github.com/cookiesky01/Nexere/blob/main/CHANGELOG.md)；已知限制见 [KNOWN-ISSUES.md](KNOWN-ISSUES.md)。
- 旧版本归档只保留在维护者本地（不进入公开仓库）。

## 文档站点（Read the Docs）

- 在线地址：<https://nexere.readthedocs.io/>；项目页：<https://readthedocs.org/projects/nexere/>。
- 站点由 MkDocs Material 构建：`mkdocs.yml` + `docs/requirements.txt` + `.readthedocs.yaml`；RTD 在 GitHub 推送后自动构建（若项目设置为手动/直传，需在 RTD 后台触发构建）。
- 本地预览与严格校验：

```bash
python -m venv .venv-docs
.venv-docs/Scripts/python -m pip install -r docs/requirements.txt   # Linux/macOS 用 .venv-docs/bin/python
.venv-docs/Scripts/python -m mkdocs serve
.venv-docs/Scripts/python -m mkdocs build --strict
```

- 内部资料（开发记录、设计稿、构建日志等）不进入公开仓库、RTD 站点与便携包；`mkdocs.yml` 已排除对应目录。
- 文档内互链使用同目录相对路径（如 `USER-GUIDE.md`）；指向仓库文件、Releases、RTD 的链接使用完整 URL。
- 若 RTD 项目 slug 或默认分支与 `nexere` / `main` 不同，请同步修改 `mkdocs.yml` 的 `site_url`、`repo_url`、`edit_uri` 与 README / 文档中的 RTD 链接。

## 便携包内容

`build-portable.ps1` 产出的 `Nexere_<版本>_x64-portable.zip` 包含：

- `Nexere.exe`（桌面端）、`nexere-cli.exe`、`nexere-web.exe`；
- `README.md`、`CHANGELOG.md`、`LICENSE`、`使用说明.txt`；
- `docs/USER-GUIDE.md`、`docs/FEATURES.md`、`docs/KNOWN-ISSUES.md`、`docs/screenshots/`（当前 38 张）；
- `SHA256SUMS.txt`（覆盖除自身外的全部文件）。

内部资料不进入便携包，也不进入公开仓库。

## 相关文档

- [用户指南](USER-GUIDE.md) §11 / §14：更新面板与数据迁移的逐步说明
- [KNOWN-ISSUES.md](KNOWN-ISSUES.md)：已知限制与兼容性
- [CHANGELOG.md](https://github.com/cookiesky01/Nexere/blob/main/CHANGELOG.md)：版本变更历史
- [CONTRIBUTING.md](https://github.com/cookiesky01/Nexere/blob/main/CONTRIBUTING.md)：开发检查与发布约定
- [installer/README.md](https://github.com/cookiesky01/Nexere/blob/main/installer/README.md)：安装包 / 便携包与 Linux / macOS 构建
