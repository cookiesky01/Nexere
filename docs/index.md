# Nexere 运维台

**一个窗口，连上所有机器。**

轻量、原生、凭据不出后端的远程运维客户端。SSH 终端、SFTP / FTP 双栏文件、RDP / VNC 远程桌面、远程协助、串口、运维工具台与应用市场，收进一个可执行文件——**零账号、零遥测、零服务器**。

<p>
  <a href="https://github.com/cookiesky01/Nexere/releases/latest"><b>下载最新版</b></a> ·
  <a href="https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026"><b>百度网盘（提取码 2026）</b></a> ·
  <a href="https://github.com/cookiesky01/Nexere"><b>GitHub 仓库</b></a> ·
  <a href="USER-GUIDE.md"><b>用户指南</b></a>
</p>

![Nexere 终端界面](screenshots/terminal.png)

> 当前版本 **0.10.0** · Windows 10/11 x64 · AGPL-3.0-or-later · 截图来自仓库内 UI 的演示模式；全部 38 张见 [USER-GUIDE.md](USER-GUIDE.md) 与 `docs/screenshots/`。

## 为什么是 Nexere

<div class="nexere-grid">
  <div class="nexere-card"><strong>一个窗口，全流程闭环</strong>SSH、SFTP / FTP / FTPS、RDP、VNC、远程协助、串口、Telnet、运维工具台与应用市场，不用在多个客户端之间复制粘贴。</div>
  <div class="nexere-card"><strong>凭据只留在后端</strong>Argon2id + AES-256-GCM 本地凭据库；密码、私钥口令与跳板机凭据不进入 WebView，列表接口统一脱敏。</div>
  <div class="nexere-card"><strong>连接前校验身份</strong>SSH / RDP 均使用 TOFU 指纹库；指纹变化在发送凭据前中止，RDP 会弹窗对比旧/新指纹，只有显式信任才更新记录。</div>
  <div class="nexere-card"><strong>批量运维真的能用</strong>侧栏多选 → 批量执行（预选到运维台）或批量删除；监控、定时巡检、日志聚合、隧道与密钥管理一站完成。</div>
  <div class="nexere-card"><strong>应用市场一键部署</strong>Docker、宝塔面板、DeepSeek Harness、Node.js、code-server、Uptime Kuma、Nginx 等；远端部署、本机打开、可停止并清理窗口与隧道。</div>
  <div class="nexere-card"><strong>远程协助零成本</strong>共享本机屏幕并粘贴连接码即可远程观看/控制，还能同步文本剪贴板、互传文件/文件夹；默认只读、连接码每次自动更换、X25519 + AES-256-GCM 加密，不经过账号或中转服务器（局域网直连；跨公网需自行端口映射，被控端仅 Windows）。</div>
  <div class="nexere-card"><strong>桌面级细节</strong>多标签常驻、终端左右分屏、四格分屏（可混排多主机并拖拽交换）、常显滚动条、内联重连、中英双语、浅色主题与 5 套强调色；右键菜单、系统剪贴板、下载落点都按桌面习惯工作。</div>
</div>

## 快速开始

### 1. 下载安装

- **GitHub Releases（推荐）**：<https://github.com/cookiesky01/Nexere/releases/latest>  
  下载 `Nexere_0.10.0_x64-setup.exe`（安装版）或 `Nexere_0.10.0_x64-portable.zip`（免安装）。
- **百度网盘（GitHub 访问不畅时）**：<https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026>，提取码 `2026`。  
  也可以在应用内打开「设置 → 版本」点击手动更新入口。
- **校验**：以 Release 附件的 `SHA256SUMS.txt` 与 `.sha256` 为准；PowerShell 使用 `Get-FileHash <文件> -Algorithm SHA256`。
- **未签名**：首次运行 SmartScreen 可能提示“更多信息 → 仍要运行”；介意请从源码构建。
- **系统要求**：Windows 10/11 x64；WebView2 Runtime（一般自带，缺失时安装程序会给出微软官方下载页）。

Linux / macOS 当前不提供预编译包，请从源码构建（见 [RELEASE.md](RELEASE.md)）。

### 2. 添加第一台主机

1. 点击左上角 **＋**，填写地址、端口、用户名。
2. 认证方式选密码或私钥（可填私钥口令 / 跳板机）。
3. 点「测试连接」——后端按所选协议真实建连（SSH / SFTP / FTP / FTPS / Telnet / RDP / VNC / 串口），返回耗时与结果后再保存。
4. 首次连接记录主机指纹；以后指纹变化会拒绝连接并提示。

### 3. 连接并开始工作

- **终端**：点主机打开标签；标签常驻，切走再切回不丢输出。右键终端可复制、粘贴、全选、清屏、搜索、回到最新；右侧常显滚动条可拖动查看历史。
- **文件**：双栏文件管理；本机窗格默认 `~/Downloads`，下载落在本地窗格当前目录，完成后可「打开文件夹」。
- **远程桌面**：添加 RDP / VNC 桌面后双击打开；支持适应窗口 / 1:1 / 全屏、剪贴板、断线内联重连与证书变更确认。
- **远程协助**：侧栏「远程协助」→ 被控端点「开始共享」并发送连接码；控制端粘贴连接码即可观看/控制（默认只读，需被控端开始前允许控制）；双方可同步文本剪贴板（需分别勾选），也可发送或拖入文件/文件夹，接收方保存到下载目录的 `NexereRemote`。
- **侧栏多选**：勾选多台主机后可「批量执行」（自动带入运维台并预选）或「批量删除」；右键已选主机同样可批量操作。
- **应用市场**：在「运维工具台 → 应用市场」选择远端主机，一键安装；运行中的应用可「打开」或「停止」。DSH 按实际监听端口与 `?token=` 打开，停止时同时关闭窗口与隧道。

> 逐按钮说明、快捷键、FAQ 与数据迁移见 [用户指南](USER-GUIDE.md)。

## 更新

- 应用启动后查询一次、也可在「设置 → 版本」手动检查 `https://api.github.com/repos/cookiesky01/Nexere/releases/latest`；有新版本时顶部提示并可选择稍后/忽略，设置页显示更新说明与「前往下载页」；安装版显示「下载并安装更新」，便携版只提示。
- 「下载并安装更新」仅在用户点击后执行：下载 Release 安装包、校验 SHA-256、静默覆盖安装并重启，`~/.nexere` 数据保留；不做后台定时升级与代码签名校验；便携版只提示前往发布页手动替换。
- 同一区域始终提供百度网盘手动更新入口与提取码 `2026`；GitHub 不可达或缺少可校验安装包时可手动下载覆盖安装。
- 发布由维护者在 GitHub Actions 中按 `v*` 标签构建；**日常修改不会自动上传**。详见 [更新与发布](RELEASE.md)。

## 文档导航

- [用户指南](USER-GUIDE.md)：安装、界面逐项操作、更新、FAQ、数据迁移与已知限制（图文）。
- [功能清单](FEATURES.md)：模块逐项状态、边界与未做项。
- [架构设计](ARCHITECTURE.md)：分层、凭据库格式、端口转发等设计说明。
- [更新与发布](RELEASE.md)：下载校验、版本策略、CI 发布流程与文档站点。
- [已知问题](KNOWN-ISSUES.md)：已知限制与兼容性说明。
- [路线图](ROADMAP.md)：版本节奏、已做 / 计划 / 明确不做。

仓库内还有 [CHANGELOG.md](https://github.com/cookiesky01/Nexere/blob/main/CHANGELOG.md)、[CONTRIBUTING.md](https://github.com/cookiesky01/Nexere/blob/main/CONTRIBUTING.md) 与 [installer/README.md](https://github.com/cookiesky01/Nexere/blob/main/installer/README.md)。

## 安全与隐私

- **本地优先**：数据都在 `~/.nexere/`（Windows 为 `%USERPROFILE%\.nexere`）；无账号、无遥测、无云端依赖。只有你主动配置的 WebDAV / 自建 S3 备份、AI 助手接口或 GitHub 更新检查会访问网络。
- **凭据库**：Argon2id 派生 + AES-256-GCM，单文件 `vault.nxr`；主密码至少 8 位，遗忘无法恢复。`list_hosts` 返回前脱敏；保存 / 测试时由后端按主机 id 补回真实凭据；空表单口令表示保留原值。
- **主机指纹**：SSH `known_hosts.json`、RDP `rdp_known_hosts.json`；TOFU，认证前比对；文件损坏时备份 `.corrupt-<时间戳>` 并拒绝自动信任。
- **预览安全**：Markdown 链接 / 图片经 `safeUrl` 白名单，拒绝 `javascript:` 与控制字符；外链走系统浏览器；HTML 预览用 `sandbox=""` iframe + `srcDoc`；`tauri.conf.json` 启用 CSP。
- **剪贴板**：优先走系统剪贴板；读取失败明确提示；复制后按设置延迟清空；VNC / RDP 远端写入会重置计时。
- **右键菜单**：应用内自绘，全局屏蔽 WebView 默认菜单；可编辑输入框保留系统粘贴菜单；菜单项只调用与按钮同源的受控命令。
- **应用市场**：安装 / 停止 / 卸载均在远端执行；DSH 按实际端口与 token 打开；停止会结束服务并关闭窗口 / 隧道，打开失败会清理隧道。
- **公开仓库边界**：不包含内部资料、本机路径或任何凭据；发布约定见 [CONTRIBUTING.md](https://github.com/cookiesky01/Nexere/blob/main/CONTRIBUTING.md) 与 [RELEASE.md](RELEASE.md)。

## 平台与已知限制

- **平台**：Windows 10/11 x64（安装版 + 便携版）；Linux / macOS 仅源码构建；未签名。
- **RDP**：支持 Display Control 单屏 / 双屏（左右 / 上下）/ 三屏（左右）布局（需服务端支持，真实多屏主机待验证）；支持文本、静态图片与文件列表剪贴板（图片与文件仅 Windows）；TOFU 指纹可在设置 →「已信任的 RDP 证书」中管理；Windows 命名管道形式的 SSH Agent 转发未接。
- **VNC**：解 Raw / CopyRect / Hextile / ZRLE / Tight（含 TightPNG，不含 JPEG；服务端强制发送 JPEG Tight 矩形会明确报错）；剪贴板按 RFB 规范为 Latin-1。
- **ZMODEM**：终端侧支持接收（远端 `sz` 下载）与单文件上传（远端 `rz`，选择本地文件，100 MB 以内）；多文件队列与中文文件名兼容性未验证。
- **其他**：Android / iOS 未实现；X11 转发需本机运行 X 服务器（如 VcXsrv/Xming）并允许本地连接，远端 sshd 需开启 X11Forwarding；启动与手动检查只提示，安装版需用户点击「下载并安装更新」，后台不自动定时升级；Preview 未保存确认覆盖切换文件、重命名/删除、关闭标签与关闭主窗口（应用崩溃或强制结束进程仍可能丢失草稿）；纯浏览器版走浏览器默认右键菜单。
- **界面语言**：主要界面、菜单、协议 / 分类 / 主题 / 语言、批量与更新提示已中英双语；个别历史文案可能残留中文，欢迎反馈具体位置。
- **缩放与窄窗**：状态栏优先保留 CPU / MEM / NET 与关键操作；125% / 150% 或窄窗下会隐藏迷你曲线、尺寸等次要项，不保证所有文案都显示。

完整限制与使用注意见 [KNOWN-ISSUES.md](KNOWN-ISSUES.md) 与 [USER-GUIDE.md](USER-GUIDE.md)。

## 许可证

[AGPL-3.0-or-later](https://github.com/cookiesky01/Nexere/blob/main/LICENSE)。第三方组件（Rust crates、xterm.js、Inter / JetBrains Mono 等）遵循各自许可证；本项目不包含遥测、广告或云端账号依赖。
