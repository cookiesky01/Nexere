/**
 * 前端与后端之间唯一的中间层。
 *
 * 两种运行形态：
 * - 在 Tauri 里：走 invoke / event
 * - 在浏览器里（`npm run dev`）：走内置 mock，方便调 UI，不需要后端
 *
 * 判断方式用 `__TAURI_INTERNALS__`，这是 Tauri 2 注入的标记。
 */
import { copyText } from "./clipboard";
import type {
  RdpKnownHost,
  RdpMonitor,
  AuditEntry,
  Bookmark,
  FindHit,
  UpdateInfo,
  UpdateProgress,
  LiveMetrics,
  ZmodemEvent,
  BatchDone,
  InspectRun,
  LogChunk,
  ServerSettings,
  BatchItem,
  ConflictPolicy,
  ExecResult,
  Host,
  KeyInfo,
  MarketApp,
  MarketLaunch,
  MarketProbe,
  Metrics,
  Preview,
  RemoteEntry,
  RemoteClientEvent,
  RemoteInput,
  RemoteShareEvent,
  RemoteShareInfo,
  SerialPortInfo,
  SerialSpec,
  SshConfigReport,
  TestResult,
  TreeOutcome,
  TunnelInfo,
  VncFrame,
  VncInfo,
} from "./types";

/** 哪些 sessionId 是 Telnet 会话（SSH 与 Telnet 共用同一套 data/exit 事件） */
const telnetSessions = new Set<string>();

/** 串口会话同理：write/close 要路由到 serial_* 命令 */
const serialSessions = new Set<string>();

const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in (window as any);

/**
 * 把本地绝对路径转成 WebView 能加载的 URL（`asset://localhost/...`）。
 * 只有 Tauri 模式可用；浏览器 mock 下原样返回，让 <img>/<video> 自然失败。
 */
export async function fileSrc(path: string): Promise<string> {
  if (!isTauri) return path;
  const core = await import("@tauri-apps/api/core");
  return core.convertFileSrc(path);
}

export { isTauri };

/**
 * 用系统默认程序打开外部链接。只放行 http/https/mailto，其它协议直接拒绝；
 * 系统打开失败时退化成复制到剪贴板，至少别让用户点了没反应。
 */
export async function openExternalUrl(url: string): Promise<boolean> {
  if (!/^(?:https?:|mailto:)/i.test(url)) return false;
  try {
    await invoke("plugin:opener|open_url", { url, with: null });
    return true;
  } catch {
    try {
      await copyText(url);
    } catch {
      /* 复制也不行就只能作罢 */
    }
    return false;
  }
}

type Unlisten = () => void;

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri) {
    return mockInvoke(cmd, args) as unknown as T;
  }
  const core = await import("@tauri-apps/api/core");
  return core.invoke<T>(cmd, args);
}

/** 演示模式下用一套内存事件总线，行为与 Tauri 的 listen 保持一致。 */
const mockBus = new Map<string, Set<(p: unknown) => void>>();

function emitMock(event: string, payload: unknown) {
  mockBus.get(event)?.forEach((fn) => fn(payload));
}

async function listen(event: string, cb: (payload: unknown) => void): Promise<Unlisten> {
  if (!isTauri) {
    if (!mockBus.has(event)) mockBus.set(event, new Set());
    mockBus.get(event)!.add(cb);
    return () => {
      mockBus.get(event)?.delete(cb);
    };
  }
  const ev = await import("@tauri-apps/api/event");
  const un = await ev.listen(event, (e) => cb(e.payload));
  return un;
}

// ---------------------------------------------------------------- 对外 API

export const api = {
  hasVault: () => invoke<boolean>("has_vault"),

  unlock: (password: string) => invoke<void>("unlock_vault", { password }),

  createVault: (password: string) => invoke<void>("create_vault", { password }),

  listHosts: () => invoke<Host[]>("list_hosts"),

  /** 锁库：丢掉内存里的主密钥并断开所有连接 */
  lock: () => invoke<void>("lock_vault"),

  addHost: (host: Host) => invoke<void>("add_host", { host }),

  /** 读 ~/.ssh/config 并解析成候选主机；path 为空则用默认位置 */
  importSshConfig: (path?: string) =>
    invoke<SshConfigReport>("import_ssh_config", { path: path ?? null }),

  removeHost: (id: string) => invoke<boolean>("remove_host", { id }),

  /** 建连并返回 sessionId */
  connect: (hostId: string) => invoke<string>("ssh_connect", { hostId }),
  localShellOpen: () => invoke<string>("local_shell_open"),

  /**
   * Telnet 会话。
   *
   * 会话 ID 记在这里，write/resize/close 就能自己路由到 telnet_* 命令，
   * 终端组件完全不用关心底下是什么协议。
   */
  telnetConnect: async (hostId: string) => {
    const id = await invoke<string>("telnet_connect", { hostId });
    telnetSessions.add(id);
    return id;
  },

  /**
   * 串口会话：列出设备、打开、运行中改速。
   *
   * 设备名与波特率来自主机记录（hostname / port），格式来自 host.serial；
   * 会话结束后记得 close，否则设备句柄会一直被占着。
   */
  serialList: () => invoke<SerialPortInfo[]>("serial_list"),

  serialOpen: async (spec: SerialSpec) => {
    const id = await invoke<string>("serial_open", { spec });
    serialSessions.add(id);
    return id;
  },

  serialInfo: (sessionId: string) =>
    invoke<string>("serial_info", { sessionId }),

  serialConfig: (sessionId: string, spec: SerialSpec) =>
    invoke<void>("serial_config", { sessionId, spec }),

  zmodemUploadPick: (sessionId: string) =>
    invoke<void>("zmodem_upload_pick", { sessionId }),

  write: (sessionId: string, data: string) =>
    serialSessions.has(sessionId)
      ? invoke<void>("serial_write", { sessionId, data })
      : telnetSessions.has(sessionId)
      ? invoke<void>("telnet_write", { sessionId, data })
      : invoke<void>("ssh_write", { sessionId, data }),

  resize: (sessionId: string, cols: number, rows: number) =>
    // 串口没有终端尺寸概念，不要错误地路由到 ssh_resize
    serialSessions.has(sessionId)
      ? Promise.resolve()
      : telnetSessions.has(sessionId)
      ? invoke<void>("telnet_resize", { sessionId, cols, rows })
      : invoke<void>("ssh_resize", { sessionId, cols, rows }),

  close: (sessionId: string) => {
    if (serialSessions.has(sessionId)) {
      serialSessions.delete(sessionId);
      return invoke<void>("serial_close", { sessionId });
    }
    if (telnetSessions.has(sessionId)) {
      telnetSessions.delete(sessionId);
      return invoke<void>("telnet_close", { sessionId });
    }
    return invoke<void>("ssh_close", { sessionId });
  },

  /**
   * 订阅完成后再调：把"订阅之前"已经推来的输出补上。
   *
   * 不补的话，登录 banner 和第一个 shell 提示符会落在订阅之前的空档里，
   * 用户看到的是一个全黑的终端。
   */
  shellBacklog: (sessionId: string) =>
    invoke<string>("shell_backlog", { sessionId }),

  onData: (sessionId: string, cb: (data: string) => void) =>
    listen(`ssh://data/${sessionId}`, (p) => cb(p as string)),

  onExit: (sessionId: string, cb: (reason: string) => void) =>
    listen(`ssh://exit/${sessionId}`, (p) => cb(typeof p === "string" ? p : "")),

  // ---------------------------------------------------------- 0.7 工具箱

  /** 写一条审计记录。连接、传文件、执行危险命令时调用，失败不影响主流程 */
  auditAppend: (
    kind: string,
    hostId: string,
    host: string,
    detail: string,
    ok = true,
  ) => invoke<void>("audit_append", { kind, hostId, host, detail, ok }),

  auditTail: (limit = 200) => invoke<AuditEntry[]>("audit_tail", { limit }),
  auditExport: (path: string) => invoke<number>("audit_export", { path }),
  auditClear: () => invoke<void>("audit_clear"),

  /** 实时指标：CPU 占用、内存、网卡速率、负载、磁盘 */
  liveMetrics: (hostId: string) => invoke<LiveMetrics>("live_metrics", { hostId }),

  /** 远端按文件名检索，深度上限 4 层 */
  findPaths: (hostId: string, dir: string, pattern: string, limit?: number) =>
    invoke<FindHit[]>("find_paths", { hostId, dir, pattern, limit }),

  /** 打包选中的条目，返回生成的文件名 */
  archiveCreate: (
    hostId: string,
    dir: string,
    names: string[],
    fmt: string,
  ) => invoke<string>("archive_create", { hostId, dir, names, fmt }),

  archiveExtract: (hostId: string, path: string, dest: string) =>
    invoke<void>("archive_extract", { hostId, path, dest }),

  /** 改权限 / 属主 / 时间，传空串表示不改这一项 */
  setAttrs: (
    hostId: string,
    path: string,
    attrs: { mode?: string; owner?: string; mtime?: string },
  ) =>
    invoke<void>("set_attrs", {
      hostId,
      path,
      mode: attrs.mode ?? "",
      owner: attrs.owner ?? "",
      mtime: attrs.mtime ?? "",
    }),

  bookmarksGet: () => invoke<Bookmark[]>("bookmarks_get"),
  bookmarksSet: (items: Bookmark[]) => invoke<void>("bookmarks_set", { items }),

  checkUpdate: (repo: string, current: string) =>
    invoke<UpdateInfo>("check_update", { repo, current }),

  /** 下载最新安装包、校验 SHA-256 后静默覆盖安装并重启（成功后进程会退出） */
  applyUpdate: (repo: string, current: string) =>
    invoke<void>("apply_update", { repo, current }),

  onUpdateProgress: (cb: (p: UpdateProgress) => void) =>
    listen("update://progress", (p) => cb(p as UpdateProgress)),

  /** 自然语言转命令。只返回建议，不执行 */
  aiSuggest: (p: {
    baseUrl: string;
    model: string;
    apiKey: string;
    prompt: string;
    shell?: string;
  }) => invoke<string>("ai_suggest", p),

  syncPush: (url: string, user: string, pass: string, payload: string) =>
    invoke<void>("sync_push", { url, user, pass, payload }),
  syncPull: (url: string, user: string, pass: string) =>
    invoke<string>("sync_pull", { url, user, pass }),
  syncS3Push: (
    endpoint: string,
    region: string,
    bucket: string,
    key: string,
    access: string,
    secret: string,
    payload: string,
  ) => invoke<void>("sync_s3_push", { endpoint, region, bucket, key, access, secret, payload }),
  syncS3Pull: (
    endpoint: string,
    region: string,
    bucket: string,
    key: string,
    access: string,
    secret: string,
  ) => invoke<string>("sync_s3_pull", { endpoint, region, bucket, key, access, secret }),
  syncFolderPush: (path: string, payload: string) =>
    invoke<void>("sync_folder_push", { path, payload }),
  syncFolderPull: (path: string) => invoke<string>("sync_folder_pull", { path }),

  /** 本地文件 ↔ Base64，供"自带 WebDAV 同步"搬运加密备份 */
  fileToB64: (path: string) => invoke<string>("file_to_b64", { path }),
  b64ToFile: (path: string, data: string) =>
    invoke<void>("b64_to_file", { path, data }),

  secretGet: (key: string) => invoke<string>("secret_get", { key }),
  secretSet: (key: string, value: string) =>
    invoke<void>("secret_set", { key, value }),

  /** ZMODEM 传输事件：开始、单文件完成、出错 */
  onZmodem: (sessionId: string, cb: (e: ZmodemEvent) => void) =>
    listen(`zmodem://event/${sessionId}`, (p) => cb(p as ZmodemEvent)),

  updateHost: (host: Host) => invoke<void>("update_host", { host }),

  /** 表单里的「测试连接」：直接传表单里的 Host，新建时也能测；按协议走完整校验 */
  testHost: (host: Host) => invoke<TestResult>("host_test", { host }),

  // ---- 本机文件 ----
  localHome: () => invoke<string>("local_home"),
  listLocal: (path: string) => invoke<RemoteEntry[]>("local_list", { path }),
  localMkdir: (path: string) => invoke<void>("local_mkdir", { path }),
  localRemove: (path: string, isDir: boolean) =>
    invoke<void>("local_remove", { path, isDir }),
  localRename: (from: string, to: string) =>
    invoke<void>("local_rename", { from, to }),
  localCopy: (from: string, to: string) =>
    invoke<void>("local_copy", { from, to }),
  localJoin: (base: string, name: string) =>
    invoke<string>("local_join", { base, name }),
  localParent: (path: string) => invoke<string>("local_parent", { path }),
  /** 默认下载目录（~/Downloads；后端不存在时创建，失败回退 home） */
  localDownloads: () => invoke<string>("local_downloads"),
  /** 在系统文件管理器里定位/打开一个本地路径 */
  localReveal: (path: string) => invoke<void>("local_reveal", { path }),

  // ---- 系统剪贴板（WebView2 下 navigator.clipboard 常失败） ----
  clipboardRead: () => invoke<string>("clipboard_read"),
  clipboardWrite: (text: string) => invoke<void>("clipboard_write", { text }),

  sftpMkdir: (hostId: string, path: string) =>
    invoke<void>("sftp_mkdir", { hostId, path }),

  sftpRemove: (hostId: string, path: string, isDir: boolean) =>
    invoke<void>("sftp_remove", { hostId, path, isDir }),

  sftpRename: (hostId: string, from: string, to: string) =>
    invoke<void>("sftp_rename", { hostId, from, to }),

  /** 远端复制（SFTP 没有 copy 原语，由核心库流式搬运） */
  sftpCopy: (hostId: string, from: string, to: string) =>
    invoke<void>("sftp_copy", { hostId, from, to }),

  /** 传输进度：多个任务并发时靠 hostId + direction 区分 */
  onProgress: (
    cb: (p: {
      hostId: string;
      direction: "upload" | "download" | string;
      transferred: number;
      total: number;
    }) => void
  ) => listen("transfer://progress", (p) => cb(p as any)),

  exec: (hostId: string, cmd: string) =>
    invoke<ExecResult>("ssh_exec", { hostId, command: cmd }),

  listDir: (hostId: string, path: string) =>
    invoke<RemoteEntry[]>("sftp_list", { hostId, path }),

  download: (hostId: string, remote: string, local: string) =>
    invoke<void>("sftp_download", { hostId, remote, local }),

  upload: (hostId: string, local: string, remote: string) =>
    invoke<void>("sftp_upload", { hostId, local, remote }),

  // ---- 目录传输（整棵树）----
  /**
   * 上传整个目录。后端先把目录结构建好，再逐个文件传，
   * 单文件失败不中断，最后返回 `{ files, bytes, skipped, failed[] }`。
   */
  uploadTree: (args: {
    hostId: string;
    localRoot: string;
    remoteRoot: string;
    policy: ConflictPolicy;
    transferId: string;
  }) => invoke<TreeOutcome>("sftp_upload_tree", args as unknown as Record<string, unknown>),

  downloadTree: (args: {
    hostId: string;
    remoteRoot: string;
    localRoot: string;
    policy: ConflictPolicy;
    transferId: string;
  }) => invoke<TreeOutcome>("sftp_download_tree", args as unknown as Record<string, unknown>),

  /** 目录级进度：带 filesDone/filesTotal，用来显示「12/37 个文件」 */
  onTreeProgress: (
    cb: (p: {
      hostId: string;
      transferId: string;
      direction: "upload" | "download" | string;
      filesDone: number;
      filesTotal: number;
      bytesDone: number;
      bytesTotal: number;
    }) => void
  ) => listen("transfer://tree", (p) => cb(p as any)),

  /**
   * 系统级拖入（从资源管理器 / Finder / Nautilus 把文件拖进窗口）。
   *
   * 这条路径在 WebView 里接不到 —— HTML5 的 drop 事件拿不到真实文件路径，
   * 必须由 Tauri 的窗口事件给。它给的是**绝对路径**，
   * 而且拖进来的目录只给一个根路径、不展开，展开交给 Rust 侧的 walk。
   */
  // ---------------------------------------------------------------- RDP 远程桌面

  /** 打开一个 RDP 会话。凭据在后端解密，前端只传主机 id。 */
  rdpOpen: (hostId: string, width: number, height: number) =>
    invoke<number>("rdp_open", { hostId, width, height }),

  /**
   * 拉走最新一帧。前 8 字节是 x/y/w/h（小端 u16），其后是 RGBA 原始像素。
   * 后端返回的是 `Response::new`，所以在 JS 侧直接是 ArrayBuffer，不过 JSON。
   */
  rdpTakeFrame: (id: number) =>
    invoke<ArrayBuffer>("rdp_take_frame", { id }),

  rdpInput: (id: number, ops: unknown[]) =>
    invoke<void>("rdp_input", { id, ops }),

  rdpClose: (id: number) => invoke<void>("rdp_close", { id }),

  /** 请求远端切换桌面分辨率；宽度会被后端对齐为偶数 */
  rdpResize: (id: number, width: number, height: number) =>
    invoke<void>("rdp_resize", { id, width, height }),

  /** 请求远端应用多显示器布局；需存在且仅存在一个 primary */
  rdpLayout: (id: number, monitors: RdpMonitor[]) =>
    invoke<void>("rdp_layout", { id, monitors }),

  /** 首次信任 / 用户确认新指纹后记录某台主机的 RDP 证书指纹 */
  rdpTrust: (hostId: string, fingerprint: string) =>
    invoke<string>("rdp_trust_fingerprint", { hostId, fingerprint }),
  rdpKnownHosts: () => invoke<RdpKnownHost[]>("rdp_known_hosts"),
  rdpForgetHost: (host: string, port: number) =>
    invoke<boolean>("rdp_forget_host", { host, port }),

  /** 服务器证书指纹与记录不一致（连接已在发送凭据前中止） */
  onRdpCertMismatch: (cb: (id: number, expected: string, actual: string) => void): Promise<Unlisten> =>
    listen("rdp://cert-mismatch", (p) => {
      const { id, expected, actual } = p as { id: number; expected: string; actual: string };
      cb(id, expected, actual);
    }),

  onRdpReady: (cb: (id: number, w: number, h: number) => void): Promise<Unlisten> =>
    listen("rdp://ready", (p) => {
      const { id, width, height } = p as { id: number; width: number; height: number };
      cb(id, width, height);
    }),

  onRdpDirty: (cb: (id: number) => void): Promise<Unlisten> =>
    listen("rdp://dirty", (p) => cb((p as { id: number }).id)),

  onRdpClosed: (cb: (id: number, reason: string) => void): Promise<Unlisten> =>
    listen("rdp://closed", (p) => {
      const { id, reason } = p as { id: number; reason: string };
      cb(id, reason);
    }),

  onRdpFingerprint: (cb: (id: number, fp: string) => void): Promise<Unlisten> =>
    listen("rdp://fingerprint", (p) => {
      const { id, fingerprint } = p as { id: number; fingerprint: string };
      cb(id, fingerprint);
    }),

  /** 非致命提示（例如分辨率切换被服务端拒绝） */
  onRdpNotice: (cb: (id: number, text: string) => void): Promise<Unlisten> =>
    listen("rdp://notice", (p) => {
      const { id, text } = p as { id: number; text: string };
      cb(id, text);
    }),

  /** 远端剪贴板已落到本机；只带字符数，不带内容 */
  onRdpClipboard: (cb: (id: number, chars: number) => void): Promise<Unlisten> =>
    listen("rdp://clipboard", (p) => {
      const { id, chars } = p as { id: number; chars: number };
      cb(id, chars);
    }),

  // ---------------------------------------------------------------- VNC 远程桌面

  vncConnect: (hostId: string) =>
    invoke<VncInfo>("vnc_connect", { hostId }),

  /** 取一帧；画面没变化时后端返回 null */
  vncPoll: (id: string, full: boolean) =>
    invoke<VncFrame | null>("vnc_poll", { id, full }),

  vncKey: (id: string, keysym: number, down: boolean) =>
    invoke<void>("vnc_key", { id, keysym, down }),

  vncPointer: (id: string, x: number, y: number, mask: number) =>
    invoke<void>("vnc_pointer", { id, x, y, mask }),

  /** 把本地剪贴板推到远端（Ctrl+V） */
  vncCutText: (id: string, text: string) =>
    invoke<void>("vnc_cut_text", { id, text }),

  /** 主动要一次远端剪贴板 */
  vncRequestClipboard: (id: string) =>
    invoke<void>("vnc_request_clipboard", { id }),

  vncClose: (id: string) => invoke<void>("vnc_close", { id }),

  // ---------------------------------------------------------------- FTP / FTPS

  ftpConnect: (hostId: string) => invoke<string>("ftp_connect", { hostId }),
  ftpList: (hostId: string, path: string) =>
    invoke<RemoteEntry[]>("ftp_list", { hostId, path }),
  ftpMkdir: (hostId: string, path: string) =>
    invoke<void>("ftp_mkdir", { hostId, path }),
  ftpRemove: (hostId: string, path: string, isDir: boolean) =>
    invoke<void>("ftp_remove", { hostId, path, isDir }),
  ftpRename: (hostId: string, from: string, to: string) =>
    invoke<void>("ftp_rename", { hostId, from, to }),
  ftpUpload: (hostId: string, local: string, remote: string) =>
    invoke<number>("ftp_upload", { hostId, local, remote }),
  ftpDownload: (hostId: string, remote: string, local: string) =>
    invoke<number>("ftp_download", { hostId, remote, local }),
  ftpClose: (hostId: string) => invoke<void>("ftp_close", { hostId }),

  // ---------------------------------------------------------------- 文件预览

  localPreview: (path: string) => invoke<Preview>("local_preview", { path }),
  remotePreview: (hostId: string, path: string) =>
    invoke<Preview>("remote_preview", { hostId, path }),
  remoteSaveText: (hostId: string, path: string, text: string) =>
    invoke<void>("remote_save_text", { hostId, path, text }),
  localSaveText: (path: string, text: string) =>
    invoke<void>("local_save_text", { path, text }),

  // ---------------------------------------------------------------- 应用市场

  marketApps: () => invoke<MarketApp[]>("market_apps"),
  marketProbe: (hostId: string, appId: string) =>
    invoke<MarketProbe>("market_probe", { hostId, appId }),
  /** 立刻返回 jobId；日志走 onMarketOutput，结束时 onMarketDone */
  marketInstall: (hostId: string, appId: string) =>
    invoke<string>("market_install", { hostId, appId }),
  marketJobCtl: (hostId: string, jobId: string, action: "pause" | "resume" | "cancel") =>
    invoke<void>("market_job_ctl", { hostId, jobId, action }),
  /** 把安装进程的 pgid 交给后端，暂停/取消才有目标 */
  marketBindPid: (jobId: string, pgid: number) =>
    invoke<void>("market_bind_pid", { jobId, pgid }),
  marketLaunch: (hostId: string, appId: string) =>
    invoke<MarketLaunch>("market_launch", { hostId, appId }),
  marketClose: (forwardId: string) => invoke<void>("market_close", { forwardId }),
  /** 停止远端服务（不删除）；返回停止输出/提示 */
  marketStop: (hostId: string, appId: string) =>
    invoke<string>("market_stop", { hostId, appId }),

  // ---------------------------------------------------------------- 运维工具

  /** 立刻返回 jobId，结果走 onBatchProgress，全部结束走 onBatchDone */
  batchExec: (hostIds: string[], command: string, concurrency?: number) =>
    invoke<string>("batch_exec", { hostIds, command, concurrency: concurrency ?? null }),
  batchCancel: (jobId: string) => invoke<void>("batch_cancel", { jobId }),
  onBatchProgress: (cb: (item: BatchItem) => void): Promise<Unlisten> =>
    listen("batch://progress", (p) => cb(p as BatchItem)),
  onBatchDone: (cb: (d: BatchDone) => void): Promise<Unlisten> =>
    listen("batch://done", (p) => cb(p as BatchDone)),

  // ---------------------------------------------------------------- 0.6 新增

  /** 后端偏好：限速、关窗进托盘、剪贴板自动清空 */
  settingsGet: () => invoke<ServerSettings>("settings_get"),
  settingsSet: (settings: ServerSettings) => invoke<void>("settings_set", { settings }),

  /** 开机自启（Windows 注册表 / Linux autostart / macOS LaunchAgent） */
  autostartGet: () => invoke<boolean>("autostart_get"),
  autostartSet: (enabled: boolean) => invoke<void>("autostart_set", { enabled }),

  /** 定时巡检：立刻返回 jobId，每轮结果走 onInspectRun */
  inspectStart: (hostIds: string[], command: string, everySecs: number) =>
    invoke<string>("inspect_start", { hostIds, command, everySecs }),
  inspectStop: (jobId: string) => invoke<void>("inspect_stop", { jobId }),
  inspectJobs: () => invoke<string[]>("inspect_jobs"),
  inspectHistory: () => invoke<InspectRun[]>("inspect_history"),
  onInspectRun: (cb: (r: InspectRun) => void): Promise<Unlisten> =>
    listen("inspect://run", (p) => cb(p as InspectRun)),

  /** 一次抓多台机器上同一个日志文件的末尾 */
  logAggregate: (hostIds: string[], path: string, lines: number) =>
    invoke<LogChunk[]>("log_aggregate", { hostIds, path, lines }),

  sysMetrics: (hostId: string) => invoke<Metrics>("sys_metrics", { hostId }),

  tunnelStart: (
    hostId: string,
    bindPort: number,
    targetHost: string,
    targetPort: number,
    auto = false
  ) => invoke<TunnelInfo>("tunnel_start", { hostId, bindPort, targetHost, targetPort, auto }),
  tunnelList: () => invoke<TunnelInfo[]>("tunnel_list"),
  tunnelStop: (id: string) => invoke<void>("tunnel_stop", { id }),

  sshKeygen: (name: string, comment: string) =>
    invoke<KeyInfo>("ssh_keygen", { name, comment }),
  sshPushKey: (hostId: string, publicKey: string) =>
    invoke<string>("ssh_push_key", { hostId, publicKey }),

  /** 导出加密的凭据库文件到指定路径 */
  vaultExport: (dest: string) => invoke<number>("vault_export", { dest }),
  vaultImport: (src: string) => invoke<string>("vault_import", { src }),

  onMarketOutput: (cb: (jobId: string, chunk: string) => void): Promise<Unlisten> =>
    listen("market:output", (p) => {
      const { jobId, chunk } = p as { jobId: string; chunk: string };
      cb(jobId, chunk);
    }),
  onMarketPid: (cb: (jobId: string, pgid: number) => void): Promise<Unlisten> =>
    listen("market:pid", (p) => {
      const { jobId, pgid } = p as { jobId: string; pgid: number };
      cb(jobId, pgid);
    }),
  onMarketDone: (cb: (jobId: string, code: number, error?: string) => void): Promise<Unlisten> =>
    listen("market:done", (p) => {
      const { jobId, code, error } = p as { jobId: string; code: number; error?: string };
      cb(jobId, code, error);
    }),

  // ---- 远程协助（屏幕共享 + 控制端 + 剪贴板/文件） ----
  remoteShareStart: (
    allowInput: boolean,
    allowClipboard: boolean,
    maxFps: number,
    relayAddr: string,
    scalePercent: number,
    requireApproval: boolean,
    maxKbps: number,
    allowAudio = false,
  ) =>
    invoke<RemoteShareInfo>("remote_share_start", {
      allowInput,
      allowClipboard,
      maxFps,
      relayAddr,
      scalePercent,
      requireApproval,
      maxKbps,
      allowAudio,
    }),
  remoteShareApproval: (approve: boolean) =>
    invoke<void>("remote_share_approval", { approve }),
  remoteShareStop: () => invoke<void>("remote_share_stop"),
  remoteConnect: (code: string, clipboardSync: boolean, playAudio = false) =>
    invoke<void>("remote_connect", { code, clipboardSync, playAudio }),
  remoteDisconnect: () => invoke<void>("remote_disconnect"),
  remoteSendInput: (event: RemoteInput) => invoke<void>("remote_send_input", { event }),
  remoteSendFiles: (paths: string[]) => invoke<void>("remote_send_files", { paths }),
  remoteShareSendFiles: (paths: string[]) => invoke<void>("remote_share_send_files", { paths }),
  remotePickFiles: (folders: boolean, title: string) =>
    invoke<string[]>("remote_pick_files", { folders, title }),
  remoteSaveCapture: (data: string, kind: "screenshot" | "recording") =>
    invoke<string>("remote_save_capture", { data, kind }),
  remoteStatus: () =>
    invoke<[RemoteShareInfo | null, boolean]>("remote_status"),
  onRemoteShare: (cb: (event: RemoteShareEvent) => void): Promise<Unlisten> =>
    listen("remote://share-event", (p) => cb(p as RemoteShareEvent)),
  onRemoteClient: (cb: (event: RemoteClientEvent) => void): Promise<Unlisten> =>
    listen("remote://client-event", (p) => cb(p as RemoteClientEvent)),

  onSystemDrag: (
    cb: (
      phase: "enter" | "over" | "leave" | "drop",
      paths: string[],
      position?: { x: number; y: number }
    ) => void
  ): Promise<Unlisten> => {
    if (!isTauri) {
      // 演示模式：用自定义事件模拟“从资源管理器拖入”，便于前端探针验证
      const onDrop = (e: Event) => {
        const detail = (e as CustomEvent).detail;
        if (Array.isArray(detail)) {
          cb("drop", detail as string[]);
        } else if (detail && typeof detail === "object") {
          const d = detail as { paths?: string[]; x?: number; y?: number };
          const pos =
            typeof d.x === "number" && typeof d.y === "number" ? { x: d.x, y: d.y } : undefined;
          cb("drop", d.paths ?? [], pos);
        }
      };
      window.addEventListener("nexere:mock-sysdrop", onDrop);
      return Promise.resolve(() => window.removeEventListener("nexere:mock-sysdrop", onDrop));
    }
    return import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
      getCurrentWebview().onDragDropEvent((event) => {
        const p = event.payload;
        const pos = (p as { position?: { x: number; y: number } }).position;
        const position = pos ? { x: pos.x, y: pos.y } : undefined;
        if (p.type === "drop") cb("drop", p.paths, position);
        else if (p.type === "enter") cb("enter", p.paths, position);
        else if (p.type === "leave") cb("leave", []);
        else cb("over", [], position);
      })
    );
  },
};

// ---------------------------------------------------------------- mock 实现

const MOCK_HOSTS: Host[] = [
  {
    id: "demo-1",
    name: "web-prod-01",
    group: "生产环境",
    hostname: "10.0.3.21",
    port: 22,
    username: "deploy",
    auth: { kind: "password", password: "" },
    tags: ["nginx"],
    note: "",
    protocol: "ssh",
  },
  {
    id: "demo-2",
    name: "db-master",
    group: "生产环境",
    hostname: "10.0.3.30",
    port: 22,
    username: "dba",
    auth: { kind: "key", path: "~/.ssh/id_ed25519" },
    tags: ["mysql"],
    note: "",
    protocol: "ssh",
    jump: {
      id: "demo-1",
      name: "web-prod-01",
      group: "生产环境",
      hostname: "10.0.3.21",
      port: 22,
      username: "deploy",
      auth: { kind: "password", password: "" },
      tags: [],
      note: "",
      protocol: "ssh",
    },
  },
  {
    id: "demo-ftp",
    name: "nas-ftp",
    group: "内网环境",
    hostname: "192.168.1.9",
    port: 21,
    username: "ftpuser",
    auth: { kind: "password", password: "" },
    tags: ["ftp"],
    note: "",
    protocol: "ftp",
  },
  {
    id: "demo-vnc",
    name: "win-jump",
    group: "生产环境",
    hostname: "10.0.3.44",
    port: 5900,
    username: "ops",
    auth: { kind: "password", password: "" },
    tags: ["vnc"],
    note: "",
    protocol: "vnc",
  },
  {
    id: "demo-rdp",
    name: "win-build-01",
    group: "生产环境",
    hostname: "10.0.4.21",
    port: 3389,
    username: "Administrator",
    auth: { kind: "password", password: "" },
    tags: ["rdp", "windows"],
    note: "",
    protocol: "rdp",
  },
  {
    id: "demo-3",
    name: "home-nas",
    group: "内网环境",
    hostname: "192.168.1.8",
    port: 2222,
    username: "admin",
    auth: { kind: "key", path: "~/.ssh/id_ed25519" },
    tags: [],
    note: "",
    protocol: "ssh",
  },
];

let mockHosts = [...MOCK_HOSTS];
/** sessionId -> 键盘输入的处理函数 */
const mockSessions = new Map<string, (data: string) => void>();

/** 演示模式下的串口会话 ID */
const mockSerialSessions = new Set<string>();

/** 演示模式下的 RDP 会话：id -> 当前远端分辨率（只用于模拟 resize/关闭/剪贴板事件） */
let mockRdpNextId = 1;
const mockRdpSessions = new Map<number, { width: number; height: number }>();

// 仅演示模式：给 RDP 探针一个注入事件/读取会话的钩子，不影响真实链路。
if (typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window)) {
  (window as any).__nexereMockRdp = {
    emit: (event: string, payload: unknown) => emitMock(event, payload),
    sessions: mockRdpSessions,
  };
}

const MOCK_FS: Record<string, RemoteEntry[]> = {
  "/": [
    { name: "app", path: "/app", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765587300 },
    { name: "etc", path: "/etc", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765587300 },
    { name: "home", path: "/home", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765587300 },
    { name: "logs", path: "/logs", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765587300 },
    { name: "opt", path: "/opt", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765587300 },
    { name: "tmp", path: "/tmp", is_dir: true, is_symlink: false, size: 0, mode: "1777", modified: 1765587300 },
    { name: "usr", path: "/usr", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765587300 },
    { name: "var", path: "/var", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765587300 },
    { name: "docker-compose.yml", path: "/docker-compose.yml", is_dir: false, is_symlink: false, size: 1832, mode: "644", modified: 1765585900 },
    { name: "deploy.sh", path: "/deploy.sh", is_dir: false, is_symlink: false, size: 2048, mode: "755", modified: 1765585000 },
    { name: "nginx.conf", path: "/nginx.conf", is_dir: false, is_symlink: false, size: 1320, mode: "644", modified: 1765500000 },
    { name: "readme.md", path: "/readme.md", is_dir: false, is_symlink: false, size: 2048, mode: "644", modified: 1765400000 },
  ],
  "/logs": [
    { name: "..", path: "/", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765587300 },
    { name: "access.log", path: "/logs/access.log", is_dir: false, is_symlink: false, size: 12582912, mode: "644", modified: 1765587300 },
    { name: "error.log", path: "/logs/error.log", is_dir: false, is_symlink: false, size: 524288, mode: "644", modified: 1765587290 },
    { name: "app.log", path: "/logs/app.log", is_dir: false, is_symlink: false, size: 8388608, mode: "640", modified: 1765587280 },
  ],
};

/** 演示模式下的本机目录（假的，但不瞎编——结构照着真实 home 目录来） */
const MOCK_LOCAL: Record<string, RemoteEntry[]> = {
  "/home/zachary": [
    { name: "Documents", path: "/home/zachary/Documents", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765500000 },
    { name: "Downloads", path: "/home/zachary/Downloads", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765580000 },
    { name: "Projects", path: "/home/zachary/Projects", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765590000 },
    { name: ".ssh", path: "/home/zachary/.ssh", is_dir: true, is_symlink: false, size: 0, mode: "700", modified: 1765000000 },
    { name: "notes.md", path: "/home/zachary/notes.md", is_dir: false, is_symlink: false, size: 4096, mode: "644", modified: 1765570000 },
    { name: "nexere-0.1.0-src.zip", path: "/home/zachary/nexere-0.1.0-src.zip", is_dir: false, is_symlink: false, size: 487424, mode: "644", modified: 1765589000 },
  ],
  "/home/zachary/Documents": [
    { name: "论文", path: "/home/zachary/Documents/论文", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765400000 },
    { name: "预算表.xlsx", path: "/home/zachary/Documents/预算表.xlsx", is_dir: false, is_symlink: false, size: 102400, mode: "644", modified: 1765300000 },
  ],
  "/home/zachary/Downloads": [
    { name: "Nexere_0.1.0_x64-setup.exe", path: "/home/zachary/Downloads/Nexere_0.1.0_x64-setup.exe", is_dir: false, is_symlink: false, size: 12582912, mode: "644", modified: 1765585000 },
  ],
  "/home/zachary/Projects": [
    { name: "nexere", path: "/home/zachary/Projects/nexere", is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1765590000 },
  ],
  "/home/zachary/.ssh": [
    { name: "id_ed25519", path: "/home/zachary/.ssh/id_ed25519", is_dir: false, is_symlink: false, size: 411, mode: "600", modified: 1764000000 },
    { name: "id_ed25519.pub", path: "/home/zachary/.ssh/id_ed25519.pub", is_dir: false, is_symlink: false, size: 102, mode: "644", modified: 1764000000 },
  ],
};

/** 演示模式的文件传输：走一个定时器把进度事件发出去，让队列 UI 有东西可看 */
function mockTransfer(
  id: string,
  args: Record<string, unknown> | undefined,
  direction: "upload" | "download"
) {
  const total = direction === "upload" ? 487424 : 12582912;
  let done = 0;
  const hostId = (args?.hostId as string) || "demo-1";
  const timer = setInterval(() => {
    done = Math.min(total, done + Math.ceil(total / 12));
    emitMock("transfer://progress", {
      hostId,
      direction,
      transferred: done,
      total,
    });
    if (done >= total) clearInterval(timer);
  }, 120);
  return id;
}

/**
 * 演示模式下的目录传输：按文件名列表逐个"传"，把目录级进度发出去。
 * 纯前端模拟，只为了让 UI 的「12/37 个文件」有东西可显示。
 */
function mockTree(transferId: string, args: Record<string, unknown>, direction: "upload" | "download") {
  const hostId = (args?.hostId as string) || "demo-1";
  const total = 9; // 摆 9 个文件，看起来像个小项目目录
  const bytesTotal = 3_204_512;
  let done = 0;
  // 只有真正跑完才 resolve —— 否则前端会先收到"完成"再收到进度，队列会闪
  return new Promise((resolve) => {
    const timer = setInterval(() => {
      done += 1;
      emitMock("transfer://tree", {
        hostId,
        transferId,
        direction,
        filesDone: done,
        filesTotal: total,
        bytesDone: Math.round((bytesTotal * done) / total),
        bytesTotal,
      });
      if (done >= total) {
        clearInterval(timer);
        resolve({ files: total, bytes: bytesTotal, skipped: 0, failed: [] });
      }
    }, 240);
  });
}

/**
 * 演示模式下的"远端桌面"。
 *
 * 这里不是造假数据糊弄人，而是**必须**走一遍真实链路：canvas 画一张 1024×768
 * 的图 → toDataURL 出 PNG → 前端 createImageBitmap 解码 → drawImage 上屏，
 * 和真实 VNC 帧的处理路径完全一致，只是像素来源不同。
 */
let vncCache: string | null = null;
async function mockVncFrame(): Promise<VncFrame> {
  if (!vncCache) {
    const c = document.createElement("canvas");
    c.width = 1024;
    c.height = 768;
    const x = c.getContext("2d")!;

    const g = x.createLinearGradient(0, 0, 1024, 768);
    g.addColorStop(0, "#123049");
    g.addColorStop(0.55, "#1b2540");
    g.addColorStop(1, "#2b1b3d");
    x.fillStyle = g;
    x.fillRect(0, 0, 1024, 768);

    // 桌面图标
    const icons = ["Home", "Terminal", "Files", "Trash"];
    icons.forEach((name, i) => {
      const px = 42;
      const py = 60 + i * 92;
      x.fillStyle = "rgba(255,255,255,0.10)";
      x.beginPath();
      x.roundRect(px - 18, py - 14, 60, 52, 10);
      x.fill();
      x.fillStyle = "#e6e9ef";
      x.font = "12px sans-serif";
      x.textAlign = "center";
      x.fillText(name, px + 12, py + 50);
    });

    // 应用窗口
    const wx = 140;
    const wy = 70;
    const ww = 720;
    const wh = 470;
    x.shadowColor = "rgba(0,0,0,0.45)";
    x.shadowBlur = 28;
    x.fillStyle = "#161a22";
    x.beginPath();
    x.roundRect(wx, wy, ww, wh, 10);
    x.fill();
    x.shadowBlur = 0;

    // 标题栏
    x.fillStyle = "#1e2430";
    x.beginPath();
    x.roundRect(wx, wy, ww, 36, [10, 10, 0, 0]);
    x.fill();
    ["#e2543c", "#e0a33c", "#3fbf8f"].forEach((col, i) => {
      x.fillStyle = col;
      x.beginPath();
      x.arc(wx + 18 + i * 18, wy + 18, 5.5, 0, Math.PI * 2);
      x.fill();
    });
    x.fillStyle = "#8b94a7";
    x.font = "12px sans-serif";
    x.textAlign = "center";
    x.fillText("deploy@web-prod-01 — nexere", wx + ww / 2, wy + 22);

    // 侧栏
    x.fillStyle = "#12161d";
    x.fillRect(wx, wy + 36, 180, wh - 36);
    x.textAlign = "left";
    ["终端", "文件", "桌面", "日志"].forEach((t, i) => {
      if (i === 0) {
        x.fillStyle = "rgba(226,84,60,0.16)";
        x.fillRect(wx + 8, wy + 52 + i * 32, 164, 26);
      }
      x.fillStyle = i === 0 ? "#e6e9ef" : "#8b94a7";
      x.font = "12.5px sans-serif";
      x.fillText(t, wx + 22, wy + 69 + i * 32);
    });

    // 终端正文
    const lines: [string, string][] = [
      ["$ ", "#3fbf8f"],
      ["docker compose ps", "#e6e9ef"],
      ["NAME      IMAGE            STATUS   PORTS", "#8b94a7"],
      ["web       shop/web:1.4.2   Up 3d    0.0.0.0:8080->8080", "#7fb2ff"],
      ["db        postgres:16      Up 3d    5432/tcp", "#7fb2ff"],
      ["cache     redis:7          Up 3d    6379/tcp", "#7fb2ff"],
      ["", "#e6e9ef"],
      ["$ ", "#3fbf8f"],
      ["tail -n 3 logs/app.log", "#e6e9ef"],
      ["2026-12-13 09:12:04 INFO  request 200 /healthz 3ms", "#e6e9ef"],
      ["2026-12-13 09:12:07 WARN  slow query 812ms users", "#e0a33c"],
      ["2026-12-13 09:12:11 ERROR upstream timeout shop-api", "#e2543c"],
      ["", "#e6e9ef"],
      ["$ ", "#3fbf8f"],
    ];
    x.font = "13px 'JetBrains Mono', monospace";
    lines.forEach(([text, color], i) => {
      x.fillStyle = color;
      x.fillText(text, wx + 200, wy + 76 + i * 22);
    });
    // 光标
    x.fillStyle = "#e2543c";
    x.fillRect(wx + 216, wy + 76 + 14 * 22 - 13, 8, 16);

    // 底部 dock
    x.fillStyle = "rgba(10,12,16,0.72)";
    x.beginPath();
    x.roundRect(352, 700, 320, 44, 12);
    x.fill();
    for (let i = 0; i < 6; i++) {
      x.fillStyle = ["#e2543c", "#3fbf8f", "#7fb2ff", "#e0a33c", "#c792ea", "#5fd3c0"][i];
      x.beginPath();
      x.roundRect(374 + i * 48, 710, 30, 24, 6);
      x.fill();
    }

    vncCache = c.toDataURL("image/png").split(",")[1];
  }
  return { width: 1024, height: 768, png: vncCache };
}

/** 演示模式下的文本预览样例：用来看语法高亮的效果 */
const MOCK_TEXT: Record<string, string> = {
  "/docker-compose.yml": `version: "3.9"
# 生产环境的编排文件，改动前先在 staging 上跑一遍
services:
  web:
    image: registry.example.com/shop/web:1.4.2
    restart: unless-stopped
    ports:
      - "8080:8080"
    environment:
      DATABASE_URL: postgres://app:s3cret@db:5432/shop
      REDIS_URL: redis://cache:6379/0
      LOG_LEVEL: info
    healthcheck:
      test: ["CMD", "curl", "-fsS", "http://localhost:8080/healthz"]
      interval: 15s
      timeout: 3s
      retries: 5
    depends_on:
      db:
        condition: service_healthy

  db:
    image: postgres:16-alpine
    volumes:
      - pgdata:/var/lib/postgresql/data
    environment:
      POSTGRES_USER: app
      POSTGRES_PASSWORD: s3cret
      POSTGRES_DB: shop

volumes:
  pgdata:
`,
  "/deploy.sh": `#!/usr/bin/env bash
# 滚动发布：一次只换一台，出错立刻回滚
set -euo pipefail

readonly TAG="\${1:?用法: deploy.sh <tag>}"
readonly HOSTS=(10.0.3.21 10.0.3.22 10.0.3.23)

log() { printf '\\033[38;5;%sm[%s]\\033[0m %s\\n' "$1" "$(date +%H:%M:%S)" "$2"; }

for h in "\${HOSTS[@]}"; do
  log 110 "部署到 $h ..."
  ssh -o BatchMode=yes "deploy@$h" "docker pull registry.example.com/shop/web:$TAG && \
    docker service update --image registry.example.com/shop/web:$TAG shop_web"
  if ! curl -fsS "http://$h:8080/healthz" >/dev/null; then
    log 203 "健康检查失败，回滚 $h"
    ssh "deploy@$h" "docker service rollback shop_web"
    exit 1
  fi
done
log 114 "全部完成：$TAG"
`,
  "/nginx.conf": `user  nginx;
worker_processes  auto;

events {
    worker_connections  4096;
}

http {
    include       mime.types;
    default_type  application/octet-stream;
    sendfile      on;
    keepalive_timeout  65;

    # 上游服务，按权重分流
    upstream app {
        least_conn;
        server 10.0.3.21:8080 weight=3;
        server 10.0.3.22:8080;
        server 10.0.3.23:8080 backup;
    }

    server {
        listen 80;
        server_name shop.example.com;

        location / {
            proxy_pass http://app;
            proxy_set_header Host $host;
            proxy_set_header X-Real-IP $remote_addr;
        }

        location ~* \\.(js|css|png|jpg|woff2)$ {
            expires 30d;
            add_header Cache-Control "public, immutable";
        }
    }
}
`,
  "/readme.md": `# 部署说明

## 目录结构

- \`/app\` 应用代码，由 CI 推送
- \`/logs\` 挂载卷，保留 14 天
- \`/etc/nginx\` 反向代理配置

## 常用命令

\`\`\`bash
#!/usr/bin/env bash
set -euo pipefail

APP_DIR="/opt/nexere"
if [[ ! -d "$APP_DIR" ]]; then
  echo "目录不存在：$APP_DIR" >&2
  exit 1
fi

for svc in web api worker; do
  docker compose up -d --no-deps "$svc"
  echo "已重启 $svc"
done

systemctl reload nginx   # 改完配置要重载
\`\`\`

> 注意：**不要**直接改线上文件，改仓库再走流水线。

| 环境 | 地址 | 负责人 |
|------|------|--------|
| prod | 10.0.3.21 | 运维组 |
| stage | 10.0.4.11 | 测试组 |
`,
  "/home/zachary/notes.md": `# 待办

- [x] 换掉 Termius，找一个能连 VNC 的
- [ ] 给 Nexere 提个 issue：文件列表要能切视图
- [ ] 周五前把跳板机链路打通

## 记一下

学校服务器是 202 开头，走教育网 IPv6 能直接从家里连上，
不用折腾内网穿透。\`ssh -6 user@2001:da8:xxx::1\` 就行。
`,
  "default": `# 选择左侧任意文件查看预览

预览面板会按扩展名做语法高亮，支持：

- 文本：shell / js / ts / json / python / rust / yaml / ini / sql / xml / css / markdown
- 图片：png / jpg / gif / webp / bmp
- 其它：显示大小与类型，不尝试解码
`,
};

/** 演示模式用的一张占位图（1×1 的 PNG，够触发 <img> 渲染路径） */
const MOCK_IMAGE =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";


/** 应用市场在演示模式下的目录（与 Rust 侧 APPS 保持一致，方便调 UI） */
const MOCK_MARKET: MarketApp[] = [
  { id: "docker", name: "Docker Engine", nameEn: "Docker Engine", tagline: "容器运行时；宝塔、Uptime Kuma 等应用依赖其提供运行环境", category: "runtime", icon: "docker", color: "#2496ed", port: null, path: "", docs: "https://docs.docker.com/engine/install/", needsRoot: true, sizeHint: "约 400 MB", taglineEn: "Container runtime. Panels and tools like Uptime Kuma run on top of it.", sizeHintEn: "~400 MB" },
  { id: "baota", name: "宝塔面板", nameEn: "BT Panel", tagline: "图形化运维面板：站点、数据库、防火墙与计划任务统一在浏览器中管理", category: "panel", icon: "baota", color: "#20a53a", port: 8888, path: "/", docs: "https://www.bt.cn/new/download.html", needsRoot: true, sizeHint: "约 1.2 GB", taglineEn: "Graphical server panel: sites, databases, firewall and cron jobs, all in the browser.", sizeHintEn: "~1.2 GB" },
  { id: "deepseek-harness", name: "DeepSeek Harness", nameEn: "DeepSeek Harness", tagline: "DeepSeek 开源的 Agent 运行框架（dsh），启动后提供本地 Web 界面", category: "ai", icon: "ai", color: "#4d6bfe", port: 3080, path: "/", docs: "https://www.deepseek.com/harness/", needsRoot: false, sizeHint: "约 300 MB（含依赖）", taglineEn: "DeepSeek's open-source agent harness (dsh). Starts a local web UI.", sizeHintEn: "~300 MB with deps" },
  { id: "node24", name: "Node.js 24", nameEn: "Node.js 24", tagline: "JavaScript 运行时；DeepSeek Harness、code-server 等均依赖", category: "runtime", icon: "node", color: "#5fa04e", port: null, path: "", docs: "https://nodejs.org/", needsRoot: true, sizeHint: "约 120 MB", taglineEn: "JavaScript runtime — needed by DeepSeek Harness, code-server and friends.", sizeHintEn: "~120 MB" },
  { id: "code-server", name: "code-server", nameEn: "code-server", tagline: "浏览器端代码编辑器，无需在本地安装开发环境", category: "web", icon: "code", color: "#3b82f6", port: 8080, path: "/", docs: "https://coder.com/docs/code-server", needsRoot: false, sizeHint: "约 200 MB", taglineEn: "VS Code in the browser. Edit remote code without a local editor.", sizeHintEn: "~200 MB" },
  { id: "uptime-kuma", name: "Uptime Kuma", nameEn: "Uptime Kuma", tagline: "自托管监控面板：可用性探测、证书到期提醒与告警推送，单条容器命令部署", category: "monitor", icon: "monitor", color: "#5cdd8b", port: 3001, path: "/", docs: "https://github.com/louislam/uptime-kuma", needsRoot: false, sizeHint: "约 500 MB 镜像", taglineEn: "Self-hosted monitoring: uptime checks, certificate expiry, alerts — one docker run.", sizeHintEn: "~500 MB image" },
  { id: "nginx", name: "Nginx", nameEn: "Nginx", tagline: "常用反向代理与静态站点服务器，安装后接管 80 端口", category: "web", icon: "nginx", color: "#009639", port: 80, path: "/", docs: "https://nginx.org/en/docs/", needsRoot: true, sizeHint: "约 20 MB", taglineEn: "The go-to reverse proxy and static site server. Takes over port 80.", sizeHintEn: "~20 MB" },
];

/** 演示模式的市场运行态：DSH 默认运行中，方便验证“停止/关闭窗口/鉴权 URL”。 */
const mockMarketState = new Map<string, { installed: boolean; running: boolean; version: string | null }>([
  ["docker", { installed: true, running: true, version: "27.3.1" }],
  ["code-server", { installed: true, running: true, version: "4.92.0" }],
  ["deepseek-harness", { installed: true, running: true, version: "0.2.2-rc.1" }],
]);

/** 模拟安装输出：分段推，方便看进度条和"暂停/取消"按钮 */
function mockInstall(jobId: string) {
  const lines = [
    "→ 连接软件源 https://mirrors.example.com ...",
    "Get:1 https://mirrors.example.com/ubuntu jammy InRelease [270 kB]",
    "Get:2 https://mirrors.example.com/ubuntu jammy-updates InRelease [128 kB]",
    "Fetched 398 kB in 1s (312 kB/s)",
    "→ 解析依赖 ...",
    "正在解包 libc6 (2.35-0ubuntu3.8) ...",
    "正在解包 libssl3 (3.0.13-0ubuntu3.4) ...",
    "正在设置 ca-certificates (20240203~22.04.1) ...",
    "→ 写入启动脚本 /usr/lib/systemd/system/app.service",
    "→ 启动服务 ...",
    "● app.service - Nexere managed service",
    "   Active: active (running)",
    "→ 安装完成，可以点「打开」直接访问",
  ];
  emitMock("market:pid", { jobId, pgid: 4242 });
  let i = 0;
  const timer = setInterval(() => {
    if (i >= lines.length) {
      clearInterval(timer);
      emitMock("market:done", { jobId, code: 0 });
      return;
    }
    emitMock("market:output", { jobId, chunk: lines[i] + "\n" });
    i++;
  }, 420);
}

function mockInvoke(cmd: string, args?: Record<string, unknown>): unknown {
  switch (cmd) {
    case "has_vault":
      return Promise.resolve(true);
    case "unlock_vault":
    case "create_vault":
    case "lock_vault":
    case "ssh_resize":
    case "ssh_close":
      return Promise.resolve();
    case "shell_backlog":
      return Promise.resolve("");

    // RDP：演示模式模拟一条最小会话：指纹 → ready → resize 后重新 ready →
    // 剪贴板通知；关闭时回 closed。画面仍由 RdpView 自己画的占位图负责。
    case "rdp_open": {
      const id = mockRdpNextId++;
      const width = Math.min(3840, Math.max(640, Math.round(Number(args?.width) || 1600)));
      const height = Math.min(2160, Math.max(480, Math.round(Number(args?.height) || 900)));
      mockRdpSessions.set(id, { width, height });
      setTimeout(
        () =>
          emitMock("rdp://fingerprint", {
            id,
            fingerprint: "9f2c4a7e1b6d8035c2f4a6e8b0d1c3e5f7a9b1c3d5e7f9a1b3c5d7e9f1a3b5c7",
          }),
        20
      );
      setTimeout(() => emitMock("rdp://ready", { id, width, height }), 60);
      return Promise.resolve(id);
    }
    case "rdp_take_frame":
      return Promise.resolve(new ArrayBuffer(0));
    case "rdp_input": {
      const id = Number(args?.id);
      const ops = (args?.ops ?? []) as Array<Record<string, unknown>>;
      if (ops.some((op) => op.t === "cad") && mockRdpSessions.has(id)) {
        // 模拟后端剪贴板桥：写入系统剪贴板后通知前端重新计时自动清空
        setTimeout(() => emitMock("rdp://clipboard", { id, chars: 16 }), 30);
      }
      if (ops.some((op) => op.t === "pasteFiles") && mockRdpSessions.has(id)) {
        // 演示模式：-1 表示远端文件列表已写入本机剪贴板
        setTimeout(() => emitMock("rdp://clipboard", { id, chars: -1 }), 30);
      }
      return Promise.resolve();
    }
    case "rdp_resize": {
      const id = Number(args?.id);
      const s = mockRdpSessions.get(id);
      if (s) {
        const width = Math.min(8192, Math.max(200, Math.round(Number(args?.width) || s.width) & ~1));
        const height = Math.min(8192, Math.max(200, Math.round(Number(args?.height) || s.height) & ~1));
        s.width = width;
        s.height = height;
        // 与期望的后端行为一致：真正改完远端分辨率后重新发 ready 告知新尺寸
        setTimeout(() => emitMock("rdp://ready", { id, width, height }), 30);
      }
      return Promise.resolve();
    }
    case "rdp_layout": {
      const id = Number(args?.id);
      const s = mockRdpSessions.get(id);
      const monitors = (args?.monitors ?? []) as RdpMonitor[];
      if (s && monitors.length > 0) {
        let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
        for (const m of monitors) {
          minX = Math.min(minX, m.left);
          minY = Math.min(minY, m.top);
          maxX = Math.max(maxX, m.left + m.width);
          maxY = Math.max(maxY, m.top + m.height);
        }
        const width = Math.min(8192, Math.max(200, Math.round(maxX - minX) & ~1));
        const height = Math.min(8192, Math.max(200, Math.round(maxY - minY)));
        s.width = width;
        s.height = height;
        // 与期望的后端行为一致：布局生效后重新发 ready，前端按合并桌面重建画布
        setTimeout(() => emitMock("rdp://ready", { id, width, height }), 30);
      }
      return Promise.resolve();
    }
    case "rdp_close": {
      const id = Number(args?.id);
      if (mockRdpSessions.delete(id)) {
        setTimeout(() => emitMock("rdp://closed", { id, reason: "会话已关闭" }), 20);
      }
      return Promise.resolve();
    }
    case "rdp_trust_fingerprint":
      return Promise.resolve(args?.fingerprint ?? "");
    case "rdp_known_hosts":
      return Promise.resolve([
        { key: "10.0.5.20:3389", fingerprint: "SHA256:9f2c1d7b4e5a8c3f6b0d2e7a1c4f8b3d5e9a2c7f" },
      ]);
    case "rdp_forget_host":
      return Promise.resolve(true);

    // Telnet：演示模式回一个登录提示符，并让 write 有回显
    case "telnet_connect": {
      const id = `telnet-mock-${Date.now()}`;
      telnetSessions.add(id);
      mockSessions.set(id, (data: string) => {
        const cmd = data.replace(/[\r\n]+/g, "");
        emitMock(
          `ssh://data/${id}`,
          (cmd ? `\r\n[演示] 收到命令：${cmd}\r\n` : "") + "switch# "
        );
      });
      setTimeout(
        () => emitMock(`ssh://data/${id}`, "\r\nWelcome to Nexere Telnet 演示\r\nswitch# "),
        120
      );
      return Promise.resolve(id);
    }
    case "telnet_write":
      mockSessions.get(args?.sessionId as string)?.(args?.data as string);
      return Promise.resolve();
    case "telnet_resize":
      return Promise.resolve();
    case "telnet_close": {
      const id = (args?.sessionId as string) ?? "";
      telnetSessions.delete(id);
      mockSessions.delete(id);
      return Promise.resolve();
    }

    // 串口：演示模式给两个假设备，打开后回一段设备 banner，方便看排版
    case "serial_list":
      return Promise.resolve([
        { name: "/dev/ttyUSB0", kind: "usb", detail: "FTDI · USB-Serial Controller" },
        { name: "/dev/ttyACM0", kind: "usb", detail: "Arduino LLC · Uno" },
      ]);
    case "serial_open": {
      const id = `serial-mock-${Date.now()}`;
      mockSerialSessions.add(id);
      setTimeout(() => emitMock(`ssh://data/${id}`, "\r\nCisco IOS Software, C2960\r\nSwitch>"), 120);
      return Promise.resolve(id);
    }
    case "serial_write":
    case "serial_config":
      return Promise.resolve();
    case "serial_info":
      return Promise.resolve("/dev/ttyUSB0 · 115200 8N1");
    case "serial_close":
      mockSerialSessions.delete((args?.sessionId as string) ?? "");
      return Promise.resolve();

    case "import_ssh_config":
      return Promise.resolve({
        path: "/home/zachary/.ssh/config",
        notes: ["第 21 行：Include config.d/* 未展开"],
        skipped: ["web-*"],
        hosts: [
          {
            name: "jump",
            aliases: ["jump"],
            hostname: "10.0.0.2",
            port: 2200,
            username: "ops",
            identityFile: null,
            proxyJump: null,
            jumpAlias: null,
          },
          {
            name: "web-prod",
            aliases: ["web-prod", "web"],
            hostname: "10.0.3.21",
            port: 2200,
            username: "deploy",
            identityFile: "/home/zachary/.ssh/id_ed25519",
            proxyJump: "jump",
            jumpAlias: "jump",
          },
          {
            name: "db-master",
            aliases: ["db-master", "db"],
            hostname: "10.0.4.11",
            port: 2200,
            username: "dba",
            identityFile: null,
            proxyJump: "jump",
            jumpAlias: "jump",
          },
          {
            name: "nas",
            aliases: ["nas"],
            hostname: "192.168.1.8",
            port: 2222,
            username: "admin",
            identityFile: "/home/zachary/.ssh/id_rsa",
            proxyJump: null,
            jumpAlias: null,
          },
        ],
      } as SshConfigReport);
    case "add_host":
      mockHosts = [...mockHosts, args?.host as Host];
      return Promise.resolve();
    case "update_host": {
      const h = args?.host as Host;
      mockHosts = mockHosts.map((x) => (x.id === h.id ? h : x));
      return Promise.resolve();
    }
    case "host_test":
      return new Promise((resolve) =>
        setTimeout(
          () =>
            resolve({
              ok: true,
              ms: 86,
              message: "连接成功（86 ms）",
            } as TestResult),
          600
        )
      );
    case "local_home":
      return Promise.resolve("/home/zachary");
    case "local_downloads":
      return Promise.resolve("/home/zachary/Downloads");
    case "local_reveal":
      return Promise.resolve();
    case "clipboard_write":
      return navigator.clipboard?.writeText(String(args?.text ?? "")).catch(() => undefined);
    case "clipboard_read":
      return navigator.clipboard?.readText().catch(() => "");
    case "local_list": {
      const p = (args?.path as string) || "/home/zachary";
      return Promise.resolve(MOCK_LOCAL[p] ?? []);
    }
    case "local_mkdir":
    case "local_remove":
    case "local_rename":
    case "local_copy":
    case "sftp_copy":
    case "sftp_mkdir":
    case "sftp_remove":
    case "sftp_rename":
      return Promise.resolve();
    case "local_join":
      return Promise.resolve(`${args?.base}/${args?.name}`);
    case "local_parent": {
      const p = (args?.path as string) || "/";
      const i = p.lastIndexOf("/");
      return Promise.resolve(i <= 0 ? "/" : p.slice(0, i));
    }
    case "sftp_upload_tree":
      return mockTree(args?.transferId as string, args ?? {}, "upload");
    case "sftp_download_tree":
      return mockTree(args?.transferId as string, args ?? {}, "download");
    case "ftp_upload":
      return Promise.resolve(mockTransfer("t", args, "upload"));
    case "ftp_download":
      return Promise.resolve(mockTransfer("t", args, "download"));
    case "local_preview":
    case "remote_preview": {
      const path = (args?.path as string) || "";
      // mock 模式下没有 asset 协议，media 只能给个占位路径，
      // 预览面板会显示"系统未开放本地资源访问"之类的提示
      if (/\.(mp4|webm|mkv|mov|ogv)$/i.test(path)) {
        return Promise.resolve({
          kind: "video",
          path: MOCK_IMAGE,
          text: null,
          data_url: null,
          size: 18_432_000,
          truncated: false,
        } as Preview);
      }
      if (/\.(mp3|wav|ogg|flac|m4a|opus)$/i.test(path)) {
        return Promise.resolve({
          kind: "audio",
          path: MOCK_IMAGE,
          text: null,
          data_url: null,
          size: 4_112_000,
          truncated: false,
        } as Preview);
      }
      if (/\.(png|jpg|jpeg|gif|webp|bmp)$/i.test(path)) {
        return Promise.resolve({
          kind: "image",
          text: null,
          data_url: MOCK_IMAGE,
          size: 24576,
          truncated: false,
        } as Preview);
      }
      if (/\.(exe|zip|bin|so)$/i.test(path)) {
        return Promise.resolve({
          kind: "binary",
          text: null,
          data_url: null,
          size: 12582912,
          truncated: false,
        } as Preview);
      }
      return Promise.resolve({
        kind: "text",
        text: MOCK_TEXT[path] ?? MOCK_TEXT.default,
        data_url: null,
        size: 1320,
        truncated: false,
      } as Preview);
    }
    case "remote_save_text":
    case "local_save_text":
      return Promise.resolve();
    case "sftp_download":
      return Promise.resolve(mockTransfer("t", args, "download"));
    case "sftp_upload":
      return Promise.resolve(mockTransfer("t", args, "upload"));
    case "list_hosts":
      return Promise.resolve(mockHosts);
    case "remove_host":
      mockHosts = mockHosts.filter((h) => h.id !== args?.id);
      return Promise.resolve(true);
    case "ssh_connect": {
      const id = Math.random().toString(36).slice(2);
      const push = (data: string) => emitMock(`ssh://data/${id}`, data);

      mockSessions.set(id, (data: string) => {
        // 终端会把回车发成 \r，这里模拟一次执行 + 提示符
        const cmd = data.replace(/[\r\n]+/g, "");
        push(
          (cmd ? `\r\n\x1b[38;5;245m[演示]\x1b[0m 收到命令：${cmd}\r\n` : "") +
            "\x1b[38;5;209mdeploy@web-prod-01\x1b[0m:\x1b[38;5;110m~\x1b[0m$ "
        );
      });

      setTimeout(() => {
        // 一段接近真实的登录画面，用来验收排版（字体、行高、颜色、折行）
        push(
          "Welcome to Ubuntu 22.04.4 LTS (GNU/Linux 5.15.0-105-generic x86_64)\r\n" +
            "\r\n" +
            " * Documentation:  https://help.ubuntu.com\r\n" +
            " * Management:     https://landscape.canonical.com\r\n" +
            " * Support:        https://ubuntu.com/pro\r\n" +
            "\r\n" +
            "  System information as of Sat Dec 13 09:12:04 CST 2026\r\n" +
            "\r\n" +
            "  System load:  0.08               Processes:             128\r\n" +
            "  Usage of /:   42.3% of 78.12GB   Users logged in:       1\r\n" +
            "  Memory usage: 31%                IPv4 address for eth0: 10.0.3.21\r\n" +
            "  Swap usage:   0%\r\n" +
            "\r\n" +
            "Last login: Fri Dec 12 22:41:30 2026 from 10.0.3.5\r\n" +
            "\x1b[38;5;209mdeploy@web-prod-01\x1b[0m:\x1b[38;5;110m~\x1b[0m$ " +
            "ls -la\r\n" +
            "total 32\r\n" +
            "drwxr-xr-x 5 deploy deploy 4096 Dec 13 09:12 \x1b[38;5;110m.\x1b[0m\r\n" +
            "drwxr-xr-x 3 root   root   4096 Dec  1 11:02 ..\r\n" +
            "-rw------- 1 deploy deploy  412 Dec 10 18:20 .bash_history\r\n" +
            "-rw-r--r-- 1 deploy deploy  220 Dec  1 11:02 .bashrc\r\n" +
            "drwxr-xr-x 4 deploy deploy 4096 Dec 13 08:55 \x1b[38;5;110mapp\x1b[0m\r\n" +
            "drwxr-xr-x 2 deploy deploy 4096 Dec 12 20:11 \x1b[38;5;110mlogs\x1b[0m\r\n" +
            "-rw-r--r-- 1 deploy deploy 1832 Dec 13 07:40 docker-compose.yml\r\n" +
            "\x1b[38;5;209mdeploy@web-prod-01\x1b[0m:\x1b[38;5;110m~\x1b[0m$ "
        );
      }, 150);
      return Promise.resolve(id);
    }
    case "zmodem_upload_pick":
      return undefined;
    case "local_shell_open": {
      const id = "local-" + Math.random().toString(36).slice(2);
      const push = (data: string) => emitMock(`ssh://data/${id}`, data);
      mockSessions.set(id, (data: string) => {
        const cmd = data.replace(/[\r\n]+/g, "");
        push(
          (cmd ? `\r\n\x1b[38;5;39m${cmd}\x1b[0m\r\n` : "") +
            "\x1b[38;5;39mPS C:\\Users\\demo>\x1b[0m ",
        );
      });
      setTimeout(() => {
        push(
          "Windows PowerShell\r\nCopyright (C) Microsoft Corporation. 保留所有权利。\r\n\r\n" +
            "尝试新的跨平台 PowerShell https://aka.ms/pscore6\r\n\r\n" +
            "\x1b[38;5;39mPS C:\\Users\\demo>\x1b[0m ",
        );
      }, 150);
      return Promise.resolve(id);
    }
    case "ssh_write":
      mockSessions.get(args?.sessionId as string)?.(args?.data as string);
      return Promise.resolve();
    case "ssh_exec":
      return Promise.resolve({
        stdout: "Linux web-prod-01 6.1.0 #1 SMP\n",
        stderr: "",
        exit_code: 0,
      });
    case "vnc_connect":
      return Promise.resolve({
        id: "vnc-demo",
        width: 1024,
        height: 768,
        name: "demo-vnc",
      } as VncInfo);
    case "vnc_poll":
      return mockVncFrame();
    case "vnc_cut_text":
    case "vnc_request_clipboard":
    case "vnc_key":
    case "vnc_pointer":
    case "vnc_close":
    case "ftp_connect":
    case "ftp_mkdir":
    case "ftp_remove":
    case "ftp_rename":
    case "ftp_close":
      return Promise.resolve();
    case "ftp_list":
    case "sftp_list": {
      const path = (args?.path as string) || "/";
      return Promise.resolve(
        MOCK_FS[path] ?? [
          { name: "app", path: `${path}/app`, is_dir: true, is_symlink: false, size: 0, mode: "755", modified: 1700000000 },
          { name: "access.log", path: `${path}/access.log`, is_dir: false, is_symlink: false, size: 1_204_224, mode: "644", modified: 1700000000 },
        ]
      );
    }
    case "remote_share_start": {
      const relayAddr = String(args?.relayAddr ?? "").trim();
      let relayHost: string | null = null;
      let relayPort: number | null = null;
      if (relayAddr && relayAddr.includes(":")) {
        const cut = relayAddr.lastIndexOf(":");
        relayHost = relayAddr.slice(0, cut).replace(/^\[|\]$/g, "");
        relayPort = Number(relayAddr.slice(cut + 1)) || 7443;
      }
      return Promise.resolve({
        host: relayHost ?? "192.168.1.20",
        port: relayPort ?? 53210,
        authCode: "ABCD-EFGH",
        codeString: relayHost
          ? "NXR2-TW9jay1yZWxheS1jb2Rl"
          : "NXR1-MTkyLjE2OC4xLjIwOjUzMjEwOkFCQ0QtRUZHSA",
        allowInput: Boolean(args?.allowInput),
        allowClipboard: Boolean(args?.allowClipboard),
        maxFps: Number(args?.maxFps) || 30,
        relay: Boolean(relayHost),
        relayHost,
        relayPort,
      } as RemoteShareInfo);
    }
    case "remote_share_stop":
    case "remote_share_approval":
    case "remote_disconnect":
      return Promise.resolve();
    case "remote_send_files":
    case "remote_share_send_files":
      return Promise.resolve();
    case "remote_save_capture": {
      const kind = args?.kind === "recording" ? "webm" : "png";
      return Promise.resolve(`C:/Users/Public/Downloads/NexereRemote/远程协助-demo.${kind}`);
    }
    case "remote_pick_files": {
      const folders = Boolean(args?.folders);
      return Promise.resolve(
        folders
          ? ["C:/Users/Public/Documents/Nexere 演示文件夹"]
          : [
              "C:/Users/Public/Documents/演示报告.pdf",
              "C:/Users/Public/Documents/发布记录.txt",
            ]
      );
    }
    case "remote_connect": {
      const code = String(args?.code ?? "").trim();
      if (!/^NXR[12]-[A-Za-z0-9_-]+$/.test(code)) {
        return Promise.reject(new Error("连接码格式不正确，请确认已完整复制"));
      }
      return Promise.resolve();
    }
    case "remote_send_input":
      return Promise.resolve();
    case "remote_status":
      return Promise.resolve([null, false]);
    case "market_apps":
      return Promise.resolve(
        MOCK_MARKET.map((a) => ({
          ...a,
          stop: a.id === "node24" ? "" : "mock stop script",
        }))
      );
    case "market_probe": {
      const id = args?.appId as string;
      const st = mockMarketState.get(id);
      const installed = st?.installed ?? false;
      return Promise.resolve({
        installed,
        version: installed ? (st?.version ?? null) : null,
        port: MOCK_MARKET.find((a) => a.id === id)?.port ?? null,
        running: st?.running ?? false,
        raw: installed ? "mock: installed" : "mock: not installed",
      } as MarketProbe);
    }
    case "market_install": {
      const jobId = `mockjob-${Date.now()}`;
      const app = MOCK_MARKET.find((a) => a.id === (args?.appId as string));
      if (app) mockMarketState.set(app.id, { installed: true, running: false, version: "0.2.2-rc.1" });
      setTimeout(() => {
        mockInstall(jobId);
        if (app) mockMarketState.set(app.id, { installed: true, running: true, version: "0.2.2-rc.1" });
      }, 300);
      return Promise.resolve(jobId);
    }
    case "market_stop": {
      const id = args?.appId as string;
      const st = mockMarketState.get(id);
      if (st) mockMarketState.set(id, { ...st, running: false });
      return Promise.resolve("已停止（演示）");
    }
    case "market_job_ctl":
    case "market_bind_pid":
      return Promise.resolve();
    case "market_launch": {
      const app = MOCK_MARKET.find((a) => a.id === (args?.appId as string));
      // 与真实后端一致：DSH 需要带 token 的鉴权 URL；其余应用回退 app.path
      const suffix =
        app?.id === "deepseek-harness" ? "/?token=mock-launch-token" : app?.path ?? "/";
      return Promise.resolve({
        url: `http://127.0.0.1:8899${suffix}`,
        forwardId: `mockfwd-${Date.now()}`,
        port: app?.port ?? 8080,
        log: `mock: ${app?.name ?? ""} started`,
      } as MarketLaunch);
    }
    case "market_close":
      return Promise.resolve();

    // ------------------------------------------------------ 0.6 新增（演示）
    case "settings_get":
      return Promise.resolve({
        rateLimitKbps: 0,
        closeToTray: true,
        clipboardClearSecs: 0,
        rdpClipboard: true,
        rdpAudio: true,
        x11Forward: false,
        x11Display: "127.0.0.1:0",
      } as ServerSettings);
    case "settings_set":
      return Promise.resolve();
    case "autostart_get":
      return Promise.resolve(false);
    case "autostart_set":
      return Promise.resolve();
    case "inspect_start": {
      const jobId = `mockinspect-${Date.now()}`;
      const ids = (args?.hostIds as string[]) ?? [];
      emitMock("inspect://run", {
        id: `${jobId}-0`,
        at: Date.now(),
        command: String(args?.command ?? ""),
        items: ids.map((hid, i) => ({
          hostId: hid,
          name: MOCK_HOSTS.find((h) => h.id === hid)?.name ?? hid,
          ok: i % 3 !== 2 ? true : false,
          exitCode: i % 3 !== 2 ? 0 : 1,
          stdout: i % 3 !== 2 ? "load average: 0.42, 0.38, 0.31\nMem: 3.1Gi/7.7Gi" : "",
          stderr: i % 3 === 2 ? "connect timeout" : "",
          ms: 120 + i * 40,
          error: null,
        })),
      } as InspectRun);
      // 演示模式不需要真的循环，记个 id 就够了
      return Promise.resolve(jobId);
    }
    case "inspect_stop":
    case "inspect_jobs":
      return Promise.resolve(Array.isArray(args) ? [] : []);
    case "inspect_history":
      return Promise.resolve([]);
    case "log_aggregate": {
      const ids = (args?.hostIds as string[]) ?? [];
      return Promise.resolve(
        ids.map((hid) => ({
          hostId: hid,
          name: MOCK_HOSTS.find((h) => h.id === hid)?.name ?? hid,
          ok: true,
          text: `2026-12-01T10:12:03Z INFO  app started\n2026-12-01T10:12:04Z INFO  listening on 0.0.0.0:8080\n2026-12-01T10:15:22Z WARN  slow query 1.2s`,
        })) as LogChunk[]
      );
    }

    // ------------------------------------------------------ 运维工具（演示）
    case "batch_exec": {
      const jobId = `mockbatch-${Date.now()}`;
      const ids = (args?.hostIds as string[]) ?? [];
      const names = MOCK_HOSTS.filter((h) => ids.includes(h.id)).map((h) => h.name);
      setTimeout(async () => {
        for (const [i, hid] of ids.entries()) {
          const name = names[i] ?? hid;
          emitMock("batch://progress", {
            jobId,
            hostId: hid,
            name,
            ok: i !== 1,
            exitCode: i !== 1 ? 0 : 1,
            stdout: `$ ${args?.command}\n${name}: 内存 62% / 负载 0.4\nup 12 days, 3:12`,
            stderr: i === 1 ? "Permission denied (publickey)." : "",
            ms: 180 + i * 90,
            error: null,
          } as BatchItem);
        }
        emitMock("batch://done", {
          jobId,
          ok: Math.max(0, ids.length - 1),
          fail: ids.length > 1 ? 1 : 0,
          total: ids.length,
          cancelled: false,
        } as BatchDone);
      }, 600);
      return Promise.resolve(jobId);
    }
    case "batch_cancel":
      return Promise.resolve();
    case "sys_metrics": {
      const host = MOCK_HOSTS.find((h) => h.id === (args?.hostId as string));
      return Promise.resolve({
        os: "Linux",
        kernel: "5.15.0-91-generic",
        hostname: host?.hostname ?? "demo-host",
        uptimeSecs: 1_093_284,
        cores: 8,
        load1: 0.42,
        load5: 0.55,
        load15: 0.61,
        cpuPercent: 23.4,
        cpuUser: 15.2,
        cpuSys: 8.2,
        cpuIdle: 76.6,
        memTotalKb: 16_384_000,
        memUsedKb: 6_225_408,
        memAvailKb: 10_158_592,
        swapTotalKb: 2_097_152,
        swapUsedKb: 0,
        disks: [
          { mount: "/", device: "/dev/sda1", total: 102_400_000, used: 40_960_000, avail: 61_440_000 },
          { mount: "/data", device: "/dev/sdb1", total: 204_800_000, used: 10_240_000, avail: 194_560_000 },
        ],
        netRxBps: 1_248_000,
        netTxBps: 384_000,
        netRxTotal: 88_210_334_112,
        netTxTotal: 12_882_004_992,
        procs: [
          { pid: 991, name: "nginx", cpu: 3.2, mem: 0.8, rssKb: 20_480 },
          { pid: 1201, name: "postgres", cpu: 1.1, mem: 2.4, rssKb: 102_400 },
          { pid: 2205, name: "node", cpu: 0.9, mem: 3.1, rssKb: 131_072 },
          { pid: 431, name: "dockerd", cpu: 0.4, mem: 1.2, rssKb: 49_152 },
        ],
        raw: "",
      } as Metrics);
    }
    case "tunnel_list":
      return Promise.resolve([
        {
          id: "mockt1",
          hostId: "h1",
          hostName: "web-prod-01",
          bind: "127.0.0.1:13306",
          target: "127.0.0.1:3306",
          createdAt: Math.floor(Date.now() / 1000) - 620,
          auto: true,
        },
        {
          id: "mockt2",
          hostId: "h1",
          hostName: "web-prod-01",
          bind: "127.0.0.1:16379",
          target: "10.0.3.9:6379",
          createdAt: Math.floor(Date.now() / 1000) - 90,
          auto: false,
        },
      ] as TunnelInfo[]);
    case "tunnel_start": {
      const hp = args?.hostId as string;
      const host = MOCK_HOSTS.find((h) => h.id === hp);
      return Promise.resolve({
        id: `mockt-${Date.now()}`,
        hostId: hp,
        hostName: host?.name ?? hp,
        bind: `127.0.0.1:${args?.bindPort}`,
        target: `${args?.targetHost}:${args?.targetPort}`,
        createdAt: Math.floor(Date.now() / 1000),
        auto: Boolean(args?.auto),
      } as TunnelInfo);
    }
    case "tunnel_stop":
      return Promise.resolve();
    case "ssh_keygen":
      return Promise.resolve({
        privatePath: `/home/zachary/.ssh/${args?.name}`,
        publicPath: `/home/zachary/.ssh/${args?.name}.pub`,
        publicKey: `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI${"x".repeat(40)} ${args?.comment}`,
        fingerprint: "SHA256:9f2c1d7b4e5a8c3f6b0d2e7a1c4f8b3d5e9a2c7f",
      } as KeyInfo);
    case "ssh_push_key":
      return Promise.resolve("已写入 /home/zachary/.ssh/authorized_keys，下次连接可直接用密钥登录");
    case "vault_export":
      return Promise.resolve(19_204);
    case "vault_import":
      return Promise.resolve("导入完成，旧库已备份，请重新解锁");
    case "audit_append":
    case "audit_clear":
    case "bookmarks_set":
    case "secret_set":
    case "sync_push":
    case "sync_s3_push":
    case "sync_folder_push":
      return Promise.resolve();
    case "audit_tail":
      return Promise.resolve([
        {
          ts: Date.now() - 600_000,
          kind: "connect",
          hostId: "h1",
          host: "web-prod-01",
          detail: "建立 SSH 会话 deploy@10.0.3.21:22",
          ok: true,
        },
        {
          ts: Date.now() - 420_000,
          kind: "command",
          hostId: "h1",
          host: "web-prod-01",
          detail: "systemctl restart nginx",
          ok: true,
        },
        {
          ts: Date.now() - 300_000,
          kind: "transfer",
          hostId: "h2",
          host: "db-master",
          detail: "上传 backup.sql（128.4 MB）",
          ok: true,
        },
        {
          ts: Date.now() - 120_000,
          kind: "danger",
          hostId: "h3",
          host: "win-build-01",
          detail: "拦截：rm -rf /var/lib（未执行）",
          ok: false,
        },
      ] as AuditEntry[]);
    case "audit_export":
      return Promise.resolve(4);
    case "live_metrics":
      return Promise.resolve({
        cpu: 23.4,
        memUsed: 5.2e9,
        memTotal: 16e9,
        swapUsed: 0,
        swapTotal: 2e9,
        load1: 0.62,
        load5: 0.54,
        load15: 0.41,
        rxBps: 184_320,
        txBps: 96_256,
        uptime: 1_209_600,
        procs: 214,
        diskUsed: 42e9,
        diskTotal: 120e9,
      } as LiveMetrics);
    case "find_paths":
      return Promise.resolve([
        {
          name: "nginx.conf",
          path: "/etc/nginx/nginx.conf",
          isDir: false,
          size: 1448,
          mtime: Math.floor(Date.now() / 1000) - 86400,
        },
        {
          name: "nginx.conf.bak",
          path: "/etc/nginx/nginx.conf.bak",
          isDir: false,
          size: 1402,
          mtime: Math.floor(Date.now() / 1000) - 172800,
        },
      ] as FindHit[]);
    case "archive_create":
      return Promise.resolve(`${args?.names ?? "archive"}.tar.gz`);
    case "archive_extract":
    case "set_attrs":
      return Promise.resolve();
    case "bookmarks_get":
      return Promise.resolve([
        {
          id: "b1",
          hostId: "h1",
          label: "Nginx 配置",
          path: "/etc/nginx",
        },
        {
          id: "b2",
          hostId: "h1",
          label: "站点日志",
          path: "/var/log/nginx",
        },
      ] as Bookmark[]);
    case "check_update": {
      const cur = String(args?.current ?? "0.10.0");
      const repo = String(args?.repo ?? "cookiesky01/Nexere");
      // 演示模式：?update=1 时模拟一个可自动更新的新版本，便于验证更新界面
      const params = typeof location !== "undefined" ? new URLSearchParams(location.search) : null;
      const demo = !!params?.has("update");
      const portable = !!params?.has("portable");
      if (demo) {
        return Promise.resolve({
          current: cur,
          latest: "0.11.0",
          url: `https://github.com/${repo}/releases`,
          notes: "演示模式：模拟的新版本说明。",
          hasUpdate: true,
          assetName: "Nexere_0.11.0_x64-setup.exe",
          assetUrl: "https://example.invalid/Nexere_0.11.0_x64-setup.exe",
          assetSize: 4496828,
          sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
          canAutoUpdate: true,
          installed: !portable,
        } as UpdateInfo);
      }
      return Promise.resolve({
        current: cur,
        latest: cur,
        url: `https://github.com/${repo}/releases`,
        notes: "",
        hasUpdate: false,
        assetName: "",
        assetUrl: "",
        assetSize: 0,
        sha256: "",
        canAutoUpdate: false,
        installed: true,
      } as UpdateInfo);
    }
    case "apply_update": {
      const total = 4496828;
      const version = "0.11.0";
      return (async () => {
        emitMock("update://progress", { phase: "checking", version: "", downloaded: 0, total: 0 });
        for (const ratio of [0.12, 0.45, 0.8, 1]) {
          await new Promise((r) => setTimeout(r, 120));
          emitMock("update://progress", {
            phase: "downloading",
            version,
            downloaded: Math.round(total * ratio),
            total,
          });
        }
        emitMock("update://progress", { phase: "verifying", version, downloaded: total, total });
        await new Promise((r) => setTimeout(r, 120));
        emitMock("update://progress", { phase: "installing", version, downloaded: total, total });
        await new Promise((r) => setTimeout(r, 180));
      })();
    }
    case "ai_suggest":
      return Promise.resolve("systemctl status nginx --no-pager");
    case "sync_pull":
    case "sync_s3_pull":
    case "sync_folder_pull":
      return Promise.resolve("");
    case "secret_get":
      return Promise.resolve("");
    case "file_to_b64":
      return Promise.resolve("");
    case "b64_to_file":
      return Promise.resolve();
    default:
      return Promise.reject(new Error(`未实现的命令：${cmd}`));
  }
}

export const IS_MOCK = !isTauri;