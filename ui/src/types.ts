/** 与 Rust 侧 serde 结构一一对应，改字段时两边一起改。 */

export type AuthKind = "password" | "key";

export type AuthMethod =
  | { kind: "password"; password: string }
  | { kind: "key"; path: string; passphrase?: string | null };

export type ProtocolKind =
  | "ssh"
  | "sftp"
  | "rdp"
  | "vnc"
  | "ftp"
  | "ftps"
  | "telnet"
  /** 本机串口：交换机 console、单片机、工控设备 */
  | "serial"
  /** 本机 PowerShell 终端（ConPTY），不经过 SSH */
  | "local";

/** 串口格式参数（设备名与波特率分别复用 Host.hostname / Host.port） */
export interface SerialParams {
  dataBits: number;
  stopBits: number;
  parity: "none" | "odd" | "even";
  flow: "none" | "software" | "hardware";
}

export interface Host {
  id: string;
  name: string;
  group: string;
  hostname: string;
  port: number;
  username: string;
  auth: AuthMethod;
  tags: string[];
  note: string;
  protocol: ProtocolKind;
  /** 跳板机（ProxyJump）：先连它，再从它开一条隧道连本机，链式也支持 */
  jump?: Host | null;
  /** 向远端申请 SSH Agent 转发（等同 ssh -A），私钥不出本机 */
  agentForward?: boolean;
  /** 串口格式（仅 protocol === "serial" 时有意义） */
  serial?: SerialParams;
}

/** 本机串口设备（serial_list 的返回项） */
export interface SerialPortInfo {
  name: string;
  /** usb / bluetooth / pci / unknown */
  kind: string;
  /** 厂商与产品名，拿不到时是 VID/PID 或空串 */
  detail: string;
}

/** 打开串口用的完整参数 */
export interface SerialSpec {
  port: string;
  baud: number;
  dataBits: number;
  stopBits: number;
  parity: "none" | "odd" | "even";
  flow: "none" | "software" | "hardware";
}

/** `~/.ssh/config` 里解析出来的一条候选主机（导入向导用） */
export interface SshConfigEntry {
  /** 第一个别名，作为默认名称 */
  name: string;
  aliases: string[];
  hostname: string;
  port: number;
  username: string;
  /** 私钥绝对路径（已展开 ~），没有则为 null */
  identityFile: string | null;
  /** 原样的 ProxyJump 值 */
  proxyJump: string | null;
  /** 跳板机指向的别名在这份 config 里能解析到，否则 null */
  jumpAlias: string | null;
}

export interface SshConfigReport {
  hosts: SshConfigEntry[];
  /** 解析过程中的提醒，比如 Include 未展开 */
  notes: string[];
  /** 被跳过的通配 Host，比如 web-* */
  skipped: string[];
  /** 实际读取的文件路径；没找到文件时是 null */
  path: string | null;
}

/** 本机与远端共用一套目录条目结构，双栏表格才能复用同一个组件。 */
export interface RemoteEntry {
  name: string;
  path: string;
  is_dir: boolean;
  is_symlink: boolean;
  size: number;
  mode: string;
  modified: number | null;
}

export interface ExecResult {
  stdout: string;
  stderr: string;
  exit_code: number | null;
}

export interface TestResult {
  ok: boolean;
  ms: number;
  message: string;
}

/** 同名冲突策略，与 Rust 侧 `ConflictPolicy` 对应。 */
export type ConflictPolicy = "overwrite" | "skip" | "rename";

/** 目录传输的最终结果；失败项不中断整体，最后一起返回。 */
export interface TreeOutcome {
  files: number;
  bytes: number;
  skipped: number;
  failed: [string, string][];
}

/** 一次传输任务，进入队列后由底部状态栏统一展示。 */
export type TransferDirection = "upload" | "download";

export interface TransferTask {
  id: string;
  /** 所属主机：并发传输时按主机 + 方向匹配进度事件 */
  hostId?: string;
  name: string;
  direction: TransferDirection;
  /** 0 ~ 1；未知总量时为 null（显示不确定进度） */
  progress: number | null;
  bytes: { done: number; total: number };
  status: "running" | "done" | "failed";
  error?: string;
  startedAt: number;
  /** 目录传输才有：已完成 / 总文件数，用来显示「12/37 个文件」 */
  files?: { done: number; total: number };
  /** 目录传输才有：部分文件失败的条数 */
  failedCount?: number;
  /** 标记这是整个目录的传输（UI 上给个文件夹图标） */
  isTree?: boolean;
  /** 下载落点（本机绝对路径）：供传输条展示并可一键打开所在文件夹 */
  target?: string;
}

/** 文件列表的三种视图，对应 Windows 资源管理器的"详细信息 / 大图标 / 列表"。 */
export type ViewMode = "details" | "grid" | "list";

/** 预览面板返回的数据。`kind` 决定怎么渲染。 */
export interface Preview {
  /** video / audio 只给 `path`（本地临时文件），图片给 `data_url`，文本给 `text` */
  kind: "text" | "image" | "binary" | "video" | "audio";
  /** 视频/音频的本地绝对路径；前端 convertFileSrc 后交给 <video>/<audio> */
  path?: string | null;
  text: string | null;
  data_url: string | null;
  size: number;
  truncated: boolean;
}

/** 一条 VNC 桌面会话的基本信息。 */
export interface VncInfo {
  id: string;
  width: number;
  height: number;
  name: string;
}

export interface VncFrame {
  width: number;
  height: number;
  /** PNG 的 base64；空串表示这一趟只有剪贴板事件，没有新画面 */
  png: string;
  /** 远端刚发来的剪贴板文本 */
  clipboard?: string;
}

/** 用户偏好，存在 localStorage，不进加密库（它不含敏感信息）。 */
export type Accent = "nexere" | "teal" | "violet" | "amber" | "blue";

export interface Settings {
  theme: "dark" | "light" | "high-contrast";
  /** 强调色：主色、选中态、按钮会一起换 */
  accent: Accent;
  rememberPaths: boolean;
  terminalFontSize: number;
  /** 闲置多少分钟后自动锁库；0 表示不锁 */
  autoLockMinutes: number;
  /** 文件列表视图，跟着用户走而不是跟着主机走 */
  fileView: ViewMode;
  /** 是否显示右侧预览面板 */
  showPreview: boolean;
  /** 界面语言。`auto` 跟随系统（navigator.language），其余固定 */
  lang: Lang;
  /** 终端里 cd 之后，文件面板是否跟着跳过去（靠 shell 上报 OSC 7） */
  followCwd: boolean;
  /** 执行危险命令前是否二次确认 */
  confirmDanger: boolean;
  /** AI 助手的接口地址（OpenAI 兼容），密钥不在这里 */
  aiBaseUrl: string;
  /** AI 助手使用的模型名 */
  aiModel: string;
  /** 版本检查用的仓库，形如 owner/repo */
  updateRepo: string;
}

/** 支持的语言。加语言时这里、`i18n.ts` 的字典、设置里的下拉三处一起加。 */
export type Lang = "zh" | "en" | "auto";

/** 版本检查默认仓库：GitHub Releases 是唯一自动更新源，不经过任何中转服务。 */
export const DEFAULT_UPDATE_REPO = "cookiesky01/Nexere";

export const DEFAULT_SETTINGS: Settings = {
  theme: "dark",
  accent: "nexere",
  rememberPaths: true,
  terminalFontSize: 13,
  autoLockMinutes: 0,
  fileView: "details",
  showPreview: true,
  lang: "zh",
  followCwd: false,
  confirmDanger: true,
  aiBaseUrl: "",
  aiModel: "",
  updateRepo: DEFAULT_UPDATE_REPO,
};

/** 目录传输遇同名文件时默认怎么办。覆盖是能出事故的操作，所以默认跳过。 */
export const DEFAULT_CONFLICT: ConflictPolicy = "skip";
// ---------------------------------------------------------------- 应用市场

/** 应用市场里的一个可部署服务，字段与 Rust `MarketApp` 对应 */
export interface MarketApp {
  id: string;
  name: string;
  /** 英文显示名 */
  nameEn: string;
  tagline: string;
  /** 英文描述，界面语言为英文时优先用 */
  taglineEn: string;
  /** runtime / panel / ai / web / monitor */
  category: string;
  icon: string;
  color: string;
  port: number | null;
  path: string;
  docs: string;
  needsRoot: boolean;
  /** 远端停止脚本；空串 / 缺省表示该应用不支持一键停止（如 Node.js 运行时） */
  stop?: string;
  sizeHint: string;
  sizeHintEn: string;
}

/** 一次探测的结果 */
export interface MarketProbe {
  installed: boolean;
  version: string | null;
  port: number | null;
  running: boolean;
  raw: string;
}

/** 打开服务后拿到的本地地址 */
export interface MarketLaunch {
  url: string;
  forwardId: string;
  port: number;
  log: string;
}

// ---------------------------------------------------------------- 运维工具

/** 批量执行里一台主机的结果，对应 Rust `BatchItem` */
export interface BatchItem {
  jobId: string;
  hostId: string;
  name: string;
  ok: boolean;
  exitCode: number | null;
  stdout: string;
  stderr: string;
  ms: number;
  /** 连接失败这类"压根没跑起来"的错误 */
  error: string | null;
}

export interface BatchDone {
  jobId: string;
  ok: number;
  fail: number;
  total: number;
  cancelled: boolean;
}

export interface DiskStat {
  mount: string;
  device: string;
  total: number;
  used: number;
  avail: number;
}

export interface ProcStat {
  pid: number;
  name: string;
  cpu: number;
  mem: number;
  rssKb: number;
}

/** 系统指标快照，对应 Rust `Metrics`。速率字段第一次采样为 0。 */
export interface Metrics {
  os: string;
  kernel: string;
  hostname: string;
  uptimeSecs: number;
  cores: number;
  load1: number;
  load5: number;
  load15: number;
  cpuPercent: number;
  cpuUser: number;
  cpuSys: number;
  cpuIdle: number;
  memTotalKb: number;
  memUsedKb: number;
  memAvailKb: number;
  swapTotalKb: number;
  swapUsedKb: number;
  disks: DiskStat[];
  netRxBps: number;
  netTxBps: number;
  netRxTotal: number;
  netTxTotal: number;
  procs: ProcStat[];
  /** 采集失败时的原始输出 */
  raw: string;
}

/** 一条本地端口转发 */
export interface TunnelInfo {
  id: string;
  hostId: string;
  hostName: string;
  bind: string;
  target: string;
  createdAt: number;
  auto: boolean;
}

export interface KeyInfo {
  privatePath: string;
  publicPath: string;
  publicKey: string;
  fingerprint: string;
}

/** 后端保存的偏好：限速、关窗行为、剪贴板清空。这些要 Rust 侧真的用上，不能只存 localStorage。 */
export interface ServerSettings {
  /** KB/s，0 表示不限速 */
  rateLimitKbps: number;
  /** 点关闭按钮时收进托盘而不是退出 */
  closeToTray: boolean;
  /** 复制后多少秒清空剪贴板，0 表示不清 */
  clipboardClearSecs: number;
  /** RDP 会话是否双向同步剪贴板（CLIPRDR 通道） */
  rdpClipboard: boolean;
  /** 是否播放远端音频 */
  rdpAudio: boolean;
  /** SSH 终端是否请求 X11 转发 */
  x11Forward: boolean;
  /** 本机 X 服务器显示地址，如 127.0.0.1:0 */
  x11Display: string;
}

/** 巡检里单台主机的一轮结果 */
export interface InspectHost {
  hostId: string;
  name: string;
  ok: boolean;
  exitCode: number | null;
  stdout: string;
  stderr: string;
  ms: number;
  error: string | null;
}

/** 一次完整巡检 */
export interface InspectRun {
  id: string;
  at: number;
  command: string;
  items: InspectHost[];
}

/** 多机日志聚合里单台主机的一段 */
export interface LogChunk {
  hostId: string;
  name: string;
  ok: boolean;
  text: string;
}

// ---------------------------------------------------------------- 0.7 工具箱

/** 一条审计记录，`kind` 为 connect/command/transfer/danger/deploy/config */
export interface AuditEntry {
  ts: number;
  kind: string;
  hostId: string;
  host: string;
  detail: string;
  ok: boolean;
}

/** 远端文件名检索的结果项 */
export interface FindHit {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  mtime: number;
}

/** 常用路径书签，按主机归类 */
export interface Bookmark {
  id: string;
  hostId: string;
  label: string;
  path: string;
}

/** GitHub Releases 的最新版本信息 */
export interface UpdateInfo {
  current: string;
  latest: string;
  url: string;
  notes: string;
  hasUpdate: boolean;
  assetName: string;
  assetUrl: string;
  assetSize: number;
  sha256: string;
  canAutoUpdate: boolean;
  installed: boolean;
}

/** 自动更新下载/安装进度（update://progress 事件） */
export interface UpdateProgress {
  phase: "checking" | "downloading" | "verifying" | "installing";
  version: string;
  downloaded: number;
  total: number;
}

/** ZMODEM 传输过程中后端推给前端的进度事件 */
export interface ZmodemEvent {
  kind: "begin" | "start" | "done" | "error" | "upload" | "sending" | "sent";
  name: string;
  path: string;
  bytes: number;
  message: string;
}

/** 实时采样指标（与 `Metrics` 的快照字段不同：这里含速率与负载） */
export interface LiveMetrics {
  cpu: number;
  memUsed: number;
  memTotal: number;
  swapUsed: number;
  swapTotal: number;
  load1: number;
  load5: number;
  load15: number;
  rxBps: number;
  txBps: number;
  uptime: number;
  procs: number;
  diskUsed: number;
  diskTotal: number;
}

// ---------------------------------------------------------------- 远程协助

/** 本机共享屏幕后返回的分享信息 */
export interface RemoteShareInfo {
  host: string;
  port: number;
  authCode: string;
  codeString: string;
  allowInput: boolean;
  allowClipboard: boolean;
  maxFps: number;
  /** 是否经由自建中继共享 */
  relay: boolean;
  relayHost: string | null;
  relayPort: number | null;
}

/** 远程协助中的文件传输进度（direction 相对本机：send=本机发给对方） */
export interface RemoteFileEvent {
  kind: "file";
  id: number;
  name: string;
  direction: "send" | "receive";
  transferred: number;
  total: number;
  path: string | null;
  done: boolean;
  error: string | null;
}

/** 被控端事件（对方连接/断开、连接码轮换、错误、文件进度） */
export type RemoteShareEvent =
  | { kind: "connected"; peer: string }
  | { kind: "disconnected"; reason: string }
  | { kind: "code_changed"; info: RemoteShareInfo }
  | { kind: "approval_request"; peer: string }
  | { kind: "error"; message: string }
  | RemoteFileEvent;

/** 控制端事件（屏幕帧/断开/错误/文件进度） */
export type RemoteClientEvent =
  | { kind: "frame"; width: number; height: number; png: string }
  | { kind: "disconnected"; reason: string }
  | { kind: "error"; message: string }
  | RemoteFileEvent;

/** 远程协助里发送给被控端的输入事件 */
export type RemoteInput =
  | { type: "mouse_move"; x: number; y: number }
  | { type: "mouse_button"; button: "left" | "right" | "middle"; down: boolean }
  | { type: "wheel"; delta: number }
  | { type: "key"; vk: number; down: boolean; extended: boolean }
  | { type: "text"; text: string };

/** RDP 多显示器布局中的一个显示器（像素坐标）。 */
export interface RdpMonitor {
  width: number;
  height: number;
  left: number;
  top: number;
  primary: boolean;
}

/** 已信任的 RDP 服务器证书（TOFU）。 */
export interface RdpKnownHost {
  key: string;
  fingerprint: string;
}
