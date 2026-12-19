import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, IS_MOCK } from "./api";
import {
  applyAccent,
  applyTheme,
  broadcastAppearance,
  loadSettings,
  saveSettings,
} from "./theme";
import { applyLang, useT } from "./i18n";
import {
  DEFAULT_SETTINGS,
  type Host,
  type Settings,
  type UpdateInfo,
  type UpdateProgress,
} from "./types";
import { APP_VERSION } from "./version";
import { connectionAdvice } from "./diagnostics";
import ClipboardGuard from "./components/ClipboardGuard";
import Sidebar from "./components/Sidebar";
import WindowMemory from "./components/WindowMemory";
import TerminalView from "./components/TerminalView";
import FileBrowser from "./components/FileBrowser";
import VncView from "./components/VncView";
import RdpView from "./components/RdpView";
import Palette from "./components/Palette";
import HostDialog from "./components/HostDialog";
import SettingsDialog from "./components/SettingsDialog";
import Shortcuts from "./components/Shortcuts";
import SshImport from "./components/SshImport";
import MarketView from "./components/MarketView";
import OpsView from "./components/OpsView";
import RemoteView from "./components/RemoteView";
import SessionManager from "./components/SessionManager";
import { restoreAuto } from "./autotunnels";
import {
  IconCheck,
  IconClose,
  IconDesktop,
  IconDownload,
  IconFolder,
  IconGrid,
  IconList,
  IconMoon,
  IconPlus,
  IconRefresh,
  IconSettings,
  IconSun,
  IconTerminal,
} from "./components/Icons";

/** 一个标签页 = 一台主机的一个能力视图，三者互相独立地开。 */
type TabKind = "terminal" | "files" | "vnc" | "rdp";

interface WorkTab {
  key: string;
  hostId: string;
  kind: TabKind;
  /** 只有终端标签有；VNC/RDP 的连接在各自视图内部管理 */
  sessionId?: string;
  /** 终端连接状态：失败/断开时标签保留、内容区直接给出原因与重连按钮 */
  state?: "connecting" | "ready" | "failed" | "disconnected";
  /** 失败或断开原因，显示在标签内容区 */
  detail?: string;
}

/** 标签类型的中文名（英文由 t() 翻） */
const LOCAL_HOST_ID = "__local__";

const KIND_TEXT: Record<TabKind, string> = {
  terminal: "终端",
  files: "文件",
  vnc: "桌面",
  rdp: "桌面",
};

function kindIcon(kind: TabKind) {
  if (kind === "terminal") return <IconTerminal size={13} />;
  if (kind === "files") return <IconFolder size={13} />;
  return <IconDesktop size={13} />;
}

export default function App() {
  const t = useT();
  // 注意：t 是稳定函数引用，不能把结果 useMemo 在 [t] 上，否则切语言后标签名不刷新
  const KIND_LABEL: Record<TabKind, string> = {
    terminal: t(KIND_TEXT.terminal),
    files: t(KIND_TEXT.files),
    vnc: t(KIND_TEXT.vnc),
    rdp: t(KIND_TEXT.rdp),
  };
  // 本地终端是"伪主机"：不进侧栏主机列表、不需要凭据库，只用来挂终端标签
  const localHost: Host = {
    id: LOCAL_HOST_ID,
    name: t("本地终端"),
    group: t("本机"),
    hostname: "localhost",
    port: 0,
    username: "",
    auth: { kind: "password", password: "" },
    tags: [],
    note: "",
    protocol: "local",
  };
  const [hosts, setHosts] = useState<Host[]>([]);
  const [tabs, setTabs] = useState<WorkTab[]>([]);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** 每个标签的额外分屏会话：key 是标签 key，value 是另开的 sessionId */
  const [splits, setSplits] = useState<Record<string, string>>({});
  /** 工作区四格布局：每个格子放一个标签 key，null 表示空格 */
  const [layout, setLayout] = useState<(string | null)[]>([null, null, null, null]);
  /**
   * 标签/分屏的同步镜像：异步建连回来时不能看闭包里的旧 state
   * （否则刚关掉的标签会被重新写回会话，关全部/删主机也会漏关）。
   */
  const tabsRef = useRef<WorkTab[]>([]);
  /** 每个标签的文件预览是否有未保存草稿：关闭标签/窗口时确认 */
  const dirtyTabsRef = useRef<Record<string, boolean>>({});
  const splitsRef = useRef<Record<string, string>>({});
  const layoutRef = useRef<(string | null)[]>([null, null, null, null]);
  const activeKeyRef = useRef<string | null>(null);
  const [dragPaneSlot, setDragPaneSlot] = useState<number | null>(null);
  /** 四格分屏内部拖动：Windows 上 Tauri 会接管原生 HTML5 拖放，改用指针事件 + 命中测试 */
  const paneDragPendingRef = useRef<
    | { kind: "tab"; tabKey: string; fromSlot: number; x: number; y: number }
    | { kind: "pane"; fromSlot: number; x: number; y: number }
    | null
  >(null);
  const paneDragActiveRef = useRef<
    | { kind: "tab"; tabKey: string; fromSlot: number; x: number; y: number }
    | { kind: "pane"; fromSlot: number; x: number; y: number }
    | null
  >(null);
  const paneDragMovedRef = useRef(false);
  const [paneDrag, setPaneDrag] = useState<{ x: number; y: number } | null>(null);
  const [dropSlot, setDropSlot] = useState<number | null>(null);
  /** 正在建连的分屏标签：连点/连按不会重复建第二条会话 */
  const pendingSplitsRef = useRef<Set<string>>(new Set());
  const remoteAutoShareRef = useRef(false);
  /** 标签 DOM：切标签/新开标签时把当前标签滚进可视区，避免被右侧工具条挤没 */
  const tabElsRef = useRef(new Map<string, HTMLDivElement>());
  /** 同一主机可以开多个终端标签，用自增序号保证标签 key 唯一 */
  const tabSeq = useRef(0);
  const applyTabs = useCallback((updater: (list: WorkTab[]) => WorkTab[]) => {
    const next = updater(tabsRef.current);
    tabsRef.current = next;
    setTabs(next);
  }, []);
  const applySplits = useCallback(
    (updater: (map: Record<string, string>) => Record<string, string>) => {
      const next = updater(splitsRef.current);
      splitsRef.current = next;
      setSplits(next);
    },
    []
  );
  const applyLayout = useCallback((updater: (cur: (string | null)[]) => (string | null)[]) => {
    const next = updater(layoutRef.current);
    layoutRef.current = next;
    setLayout(next);
  }, []);
  const splitOn = layout.some(Boolean);

  const [needUnlock, setNeedUnlock] = useState(!IS_MOCK);
  const [hasVault, setHasVault] = useState(true);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const lastActive = useRef(Date.now());

  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  /** 启动时检查到的新版本；只提示，不自动下载 */
  const [updateNotice, setUpdateNotice] = useState<UpdateInfo | null>(null);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgress | null>(null);
  const [updateApplying, setUpdateApplying] = useState(false);
  const [updateErr, setUpdateErr] = useState<string | null>(null);
  const updateCheckedRef = useRef(false);
  const [hostDialog, setHostDialog] = useState<{ host?: Host } | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [sessionMgrOpen, setSessionMgrOpen] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  /** 应用市场：覆盖在内容区之上，保留当前标签，关掉就回到原来的视图 */
  const [marketOpen, setMarketOpen] = useState(false);
  const [opsOpen, setOpsOpen] = useState(false);
  /** 首次打开后才挂载：关闭时保留组件状态（安装/批量任务不会被卸载丢失），未打开前不产生探测请求 */
  const [marketVisited, setMarketVisited] = useState(false);
  const [opsVisited, setOpsVisited] = useState(false);
  useEffect(() => {
    if (marketOpen) setMarketVisited(true);
  }, [marketOpen]);
  useEffect(() => {
    if (opsOpen) setOpsVisited(true);
  }, [opsOpen]);
  /** 远程协助：覆盖在内容区之上，离开页面会停止共享/连接 */
  const [remoteOpen, setRemoteOpen] = useState(false);
  const [marketHost, setMarketHost] = useState<string | null>(null);
  /** 侧栏多选“批量执行”带到运维台的预选主机；普通进入运维台时为 null */
  const [opsSeed, setOpsSeed] = useState<string[] | null>(null);
  /** 关掉运维/市场浮层，回到当前标签的视图（点标签、侧栏主机、返回按钮都走这里） */
  const closeAux = useCallback(() => {
    setMarketOpen(false);
    setOpsOpen(false);
    setRemoteOpen(false);
    setOpsSeed(null);
  }, []);
  /** 轻量提示：成功类的反馈走这里，错误仍走 error banner */
  const [toast, setToast] = useState<string | null>(null);
  /** 侧栏收起状态：和设备相关，存 localStorage 比存 vault 合适 */
  const [sideCollapsed, setSideCollapsed] = useState(
    () => localStorage.getItem("nexere.sidebar") === "collapsed"
  );
  const [tabMenu, setTabMenu] = useState<{ x: number; y: number; key: string } | null>(
    null
  );
  /** 串口会话里临时改过的波特率：主机条目里的 port 是"打开时的值"，改速不回写条目 */
  const [baudOf, setBaudOf] = useState<Record<string, number>>({});

  const activeTab = useMemo(
    () => tabs.find((t) => t.key === activeKey) ?? null,
    [tabs, activeKey]
  );
  const findHost = (id: string | undefined): Host | null =>
    hosts.find((h) => h.id === id) ?? (id === LOCAL_HOST_ID ? localHost : null);
  const activeHost = findHost(activeTab?.hostId);

  // 关闭当前标签后自动落到新的最后一个标签；全部关闭则回到空状态
  useEffect(() => {
    if (activeKey && !tabs.some((x) => x.key === activeKey)) {
      setActiveKey(tabs.length ? tabs[tabs.length - 1].key : null);
    }
  }, [tabs, activeKey]);

  useEffect(() => {
    activeKeyRef.current = activeKey;
  }, [activeKey]);

  // 当前标签始终滚进标签栏可视区：多标签时不会"打开的新标签看不见"
  useEffect(() => {
    if (!activeKey || marketOpen || opsOpen || remoteOpen) return;
    tabElsRef.current.get(activeKey)?.scrollIntoView({
      block: "nearest",
      inline: "nearest",
    });
  }, [activeKey, tabs.length, marketOpen, opsOpen, remoteOpen]);

  // 外部文件拖入交给 Tauri 原生事件 / 文件面板处理；拦掉 WebView 默认的文件导航，
  // 避免松手后页面被本地文件路径替换、界面状态回到初始目录。
  useEffect(() => {
    const guard = (e: DragEvent) => {
      if (e.dataTransfer?.types?.includes("Files")) e.preventDefault();
    };
    window.addEventListener("dragover", guard);
    window.addEventListener("drop", guard);
    return () => {
      window.removeEventListener("dragover", guard);
      window.removeEventListener("drop", guard);
    };
  }, []);

  // ---------------------------------------------------------------- 偏好

  useEffect(() => {
    const s = loadSettings();
    const q = new URLSearchParams(location.search).get("theme");
    if (q === "light" || q === "dark") s.theme = q;
    setSettings(s);
    applyTheme(s.theme);
    applyAccent(s.accent);
    applyLang(s.lang);
    // 调试 / 截图用：?dialog=host|settings|help 直接打开对应弹窗
    const dlg = new URLSearchParams(location.search).get("dialog");
    if (dlg === "host") setHostDialog({});
    if (dlg === "settings") setSettingsOpen(true);
    if (dlg === "help") setHelpOpen(true);
    if (dlg === "import") setImportOpen(true);
    // 截图 / 直达：?view=market|ops 打开应用市场/运维工具
    const view = new URLSearchParams(location.search).get("view");
    if (view === "market") setMarketOpen(true);
    if (view === "ops") setOpsOpen(true);
    if (view === "remote") setRemoteOpen(true);
  }, []);

  // 无人值守：若用户勾选了自动共享，解锁后自动按已保存的设置开启共享（每次运行只尝试一次）
  useEffect(() => {
    if (needUnlock || IS_MOCK || remoteAutoShareRef.current) return;
    try {
      if (localStorage.getItem("nexere.remote.autoShare") !== "1") return;
      remoteAutoShareRef.current = true;
      const allowInput = localStorage.getItem("nexere.remote.allowInput") === "1";
      const allowClipboard = localStorage.getItem("nexere.remote.allowClipboard") === "1";
      const allowAudio = localStorage.getItem("nexere.remote.allowAudio") === "1";
      const fps = Number(localStorage.getItem("nexere.remote.maxFps"));
      const maxFps = [15, 24, 30, 45, 60].includes(fps) ? fps : 30;
      const qualityRaw = Number(localStorage.getItem("nexere.remote.quality"));
      const quality = [100, 75, 50].includes(qualityRaw) ? qualityRaw : 100;
      const kbpsRaw = Number(localStorage.getItem("nexere.remote.maxKbps"));
      const maxKbps = [0, 8, 4, 2].includes(kbpsRaw) ? kbpsRaw : 0;
      const relayAddr = localStorage.getItem("nexere.remote.relay") ?? "";
      const requireApproval = localStorage.getItem("nexere.remote.requireApproval") !== "0";
      void api
        .remoteShareStart(allowInput, allowClipboard, maxFps, relayAddr, quality, requireApproval, maxKbps, allowAudio)
        .catch(() => undefined);
    } catch {
      /* 隐私模式或存储不可用时忽略 */
    }
  }, [needUnlock]);

  // 启动时检查更新：只查询，不下载、不安装；发现新版本只在顶部提示，用户点击后才下载并自动安装
  useEffect(() => {
    if (needUnlock || updateCheckedRef.current) return;
    updateCheckedRef.current = true;
    let alive = true;
    api
      .checkUpdate(settings.updateRepo, APP_VERSION)
      .then((info) => {
        if (!alive || !info.hasUpdate || !info.latest) return;
        let skipped = "";
        try {
          skipped = localStorage.getItem("nexere.update.skipped") ?? "";
        } catch {
          /* 忽略隐私模式写入失败 */
        }
        if (skipped === info.latest) return;
        setUpdateNotice(info);
        setUpdateErr(null);
      })
      .catch(() => {
        /* 离线或 GitHub 限流时不打扰用户 */
      });
    return () => {
      alive = false;
    };
  }, [needUnlock, settings.updateRepo]);

  useEffect(() => {
    let alive = true;
    let un: (() => void) | undefined;
    api.onUpdateProgress((p) => {
      if (alive) setUpdateProgress(p);
    }).then((u) => {
      if (alive) un = u;
      else u();
    });
    return () => {
      alive = false;
      un?.();
    };
  }, []);

  const dismissUpdate = useCallback(() => {
    setUpdateNotice((cur) => {
      if (cur) {
        try {
          localStorage.setItem("nexere.update.skipped", cur.latest);
        } catch {
          /* 忽略 */
        }
      }
      return null;
    });
    setUpdateErr(null);
  }, []);

  const remindUpdateLater = useCallback(() => {
    setUpdateNotice(null);
    setUpdateErr(null);
  }, []);

  const applyUpdate = useCallback(async () => {
    if (!updateNotice || updateApplying) return;
    setUpdateApplying(true);
    setUpdateErr(null);
    setUpdateProgress(null);
    try {
      await api.applyUpdate(settings.updateRepo, APP_VERSION);
      // 真实安装成功后应用会退出；演示模式下在这里收尾
      setUpdateApplying(false);
      setUpdateNotice(null);
    } catch (e) {
      setUpdateErr(String(e));
      setUpdateApplying(false);
    }
  }, [updateNotice, updateApplying, settings.updateRepo]);

  const updatePercent =
    updateProgress && updateProgress.total > 0
      ? Math.min(100, Math.round((updateProgress.downloaded / updateProgress.total) * 100))
      : 0;
  const updatePhaseText = (() => {
    if (!updateNotice) return "";
    if (!updateApplying) {
      return updateNotice.installed
        ? t("点击后自动下载、校验并覆盖安装，完成后重启。")
        : t("当前为便携版，请前往发布页下载新版便携包替换。");
    }
    if (!updateProgress) return t("正在准备更新…");
    switch (updateProgress.phase) {
      case "checking":
        return t("正在检查更新…");
      case "downloading":
        return updateProgress.total > 0
          ? t("正在下载安装包… {p}%", { p: updatePercent })
          : t("正在下载安装包…");
      case "verifying":
        return t("正在校验安装包…");
      case "installing":
        return t("正在启动安装程序并重启…");
      default:
        return t("正在准备更新…");
    }
  })();

  // toast 2.4s 自动消失；再次触发会重置计时器
  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 2400);
    return () => clearTimeout(t);
  }, [toast]);

  const updateSettings = useCallback((next: Settings) => {
    setSettings(next);
    saveSettings(next);
    applyTheme(next.theme);
    applyAccent(next.accent);
    applyLang(next.lang);
    broadcastAppearance({ theme: next.theme, accent: next.accent, lang: next.lang });
  }, []);

  const patchSettings = useCallback((patch: Partial<Settings>) => {
    setSettings((cur) => {
      const next = { ...cur, ...patch };
      saveSettings(next);
      if (patch.theme) applyTheme(next.theme);
      if (patch.accent) applyAccent(next.accent);
      if (patch.lang) applyLang(next.lang);
      if (patch.theme || patch.accent || patch.lang) {
        broadcastAppearance({
          theme: next.theme,
          accent: next.accent,
          lang: next.lang,
        });
      }
      return next;
    });
  }, []);

  // ---------------------------------------------------------------- 数据

  const refresh = useCallback(async () => {
    try {
      setHosts(await api.listHosts());
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    if (needUnlock) {
      api
        .hasVault()
        .then(setHasVault)
        .catch(() => setHasVault(false));
      return;
    }
    refresh();
  }, [needUnlock, refresh]);

  // ---------------------------------------------------------------- 锁库

  const lockNow = useCallback(async () => {
    // 先清空视图状态再锁后端：隐藏标签的终端/VNC/RDP 会随之卸载并关闭各自会话
    applyTabs(() => []);
    applySplits(() => ({}));
    applyLayout(() => [null, null, null, null]);
    setDragPaneSlot(null);
    setActiveKey(null);
    setError(null);
    setBaudOf({});
    setSettingsOpen(false);
    setPaletteOpen(false);
    setHelpOpen(false);
    setSessionMgrOpen(false);
    setImportOpen(false);
    setMarketOpen(false);
    setOpsOpen(false);
    setRemoteOpen(false);
    setTabMenu(null);
    setHostDialog(null);
    setPassword("");
    await api.lock().catch(() => {});
    setNeedUnlock(true);
  }, [applyTabs, applySplits, applyLayout]);

  useEffect(() => {
    if (needUnlock || !settings.autoLockMinutes) return;
    const bump = () => (lastActive.current = Date.now());
    window.addEventListener("mousemove", bump);
    window.addEventListener("keydown", bump);
    window.addEventListener("mousedown", bump);
    const timer = window.setInterval(() => {
      if (Date.now() - lastActive.current > settings.autoLockMinutes * 60_000) {
        lockNow();
      }
    }, 20_000);
    return () => {
      window.removeEventListener("mousemove", bump);
      window.removeEventListener("keydown", bump);
      window.removeEventListener("mousedown", bump);
      window.clearInterval(timer);
    };
  }, [needUnlock, settings.autoLockMinutes, lockNow]);

  // ---------------------------------------------------------------- 解锁

  /** 新建凭据库时主密码的最小长度（解锁沿用旧库，不卡长度） */
  const MIN_NEW_PASSWORD = 8;

  const submitPassword = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!hasVault && password.trim().length < MIN_NEW_PASSWORD) {
      setError(t("主密码至少 {n} 位", { n: MIN_NEW_PASSWORD }));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      if (hasVault) await api.unlock(password);
      else await api.createVault(password);
      setPassword("");
      lastActive.current = Date.now();
      setNeedUnlock(false);
      // 解锁后把标记过"自动"的隧道重建起来；失败不影响进入界面，但要给出反馈
      restoreAuto()
        .then((n) => {
          if (n) setToast(t("已恢复 {n} 条自动隧道", { n }));
        })
        .catch((err) => setError(t("自动隧道恢复失败：{e}", { e: String(err) })));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  // ---------------------------------------------------------------- 标签

  /** 建连；成功/失败都只改这一个标签的状态，不再依赖会过期的闭包 */
  const connectTerminal = useCallback(
    async (host: Host, key: string) => {
      try {
        // 三种"字节流"会话共用同一个终端视图：SSH / Telnet / 串口
        const fmt = host.serial ?? {
          dataBits: 8,
          stopBits: 1,
          parity: "none" as const,
          flow: "none" as const,
        };
        const id =
          host.protocol === "local"
            ? await api.localShellOpen()
            : host.protocol === "serial"
            ? await api.serialOpen({
                port: host.hostname,
                baud: baudOf[host.id] ?? (host.port || 115200),
                dataBits: fmt.dataBits,
                stopBits: fmt.stopBits,
                parity: fmt.parity,
                flow: fmt.flow,
              })
            : host.protocol === "telnet"
            ? await api.telnetConnect(host.id)
            : await api.connect(host.id);
        // 建连期间用户可能已关闭标签/删主机/锁库：把新会话关掉，别泄漏
        if (!tabsRef.current.some((x) => x.key === key)) {
          void api.close(id).catch(() => {});
          return;
        }
        applyTabs((list) =>
          list.map((x) =>
            x.key === key ? { ...x, sessionId: id, state: "ready", detail: undefined } : x
          )
        );
      } catch (err) {
        if (!tabsRef.current.some((x) => x.key === key)) return;
        applyTabs((list) =>
          list.map((x) =>
            x.key === key
              ? { ...x, sessionId: undefined, state: "failed", detail: String(err) }
              : x
          )
        );
      }
    },
    [applyTabs, baudOf]
  );

  /** 重连失败/已断开的标签：清掉旧会话信息后重新走一次建连 */
  const retryTerminal = useCallback(
    (tab: WorkTab, host: Host) => {
      applyTabs((list) =>
        list.map((x) =>
          x.key === tab.key
            ? { ...x, sessionId: undefined, state: "connecting", detail: undefined }
            : x
        )
      );
      void connectTerminal(host, tab.key);
    },
    [applyTabs, connectTerminal]
  );

  /** 打开/关闭分屏会话；关主标签或主会话退出时会一起清掉，必须同步镜像 */
  const openSplit = useCallback(
    async (host: Host, key: string) => {
      if (splitsRef.current[key] || pendingSplitsRef.current.has(key)) return;
      pendingSplitsRef.current.add(key);
      try {
        const id =
          host.protocol === "telnet" ? await api.telnetConnect(host.id) : await api.connect(host.id);
        if (!tabsRef.current.some((x) => x.key === key)) {
          void api.close(id).catch(() => {});
          return;
        }
        applySplits((m) => ({ ...m, [key]: id }));
      } catch (err) {
        setError(String(err));
      } finally {
        pendingSplitsRef.current.delete(key);
      }
    },
    [applySplits]
  );

  const closeSplit = useCallback(
    (key: string) => {
      const id = splitsRef.current[key];
      if (id) void api.close(id).catch(() => {});
      applySplits((m) => {
        if (!(key in m)) return m;
        const next = { ...m };
        delete next[key];
        return next;
      });
    },
    [applySplits]
  );

  /** 把一个标签放到布局格子里：已有则挪过去，没有则填第一个空格/替换当前聚焦格 */
  const placeTabInLayout = useCallback(
    (key: string) => {
      applyLayout((cur) => {
        const existing = cur.indexOf(key);
        if (existing >= 0) return cur;
        const empty = cur.findIndex((x) => !x);
        if (empty >= 0) {
          const next = [...cur];
          next[empty] = key;
          return next;
        }
        const focus = cur.indexOf(activeKeyRef.current ?? "");
        const next = [...cur];
        next[focus >= 0 ? focus : 0] = key;
        return next;
      });
    },
    [applyLayout]
  );

  const selectSession = useCallback(
    (key: string) => {
      closeAux();
      if (layoutRef.current.some(Boolean) && !layoutRef.current.includes(key)) {
        placeTabInLayout(key);
      }
      setActiveKey(key);
      setSessionMgrOpen(false);
    },
    [closeAux, placeTabInLayout]
  );

  const toggleSplitWorkspace = useCallback(() => {
    if (layoutRef.current.some(Boolean)) {
      applyLayout(() => [null, null, null, null]);
      setDragPaneSlot(null);
      return;
    }
    const first = activeKeyRef.current ?? tabsRef.current[0]?.key ?? null;
    if (!first) return;
    applyLayout(() => [first, null, null, null]);
  }, [applyLayout]);

  const assignTabToSlot = useCallback(
    (tabKey: string, slot: number) => {
      if (!tabsRef.current.some((t) => t.key === tabKey) || slot < 0 || slot > 3) return;
      applyLayout((cur) => {
        const existing = cur.indexOf(tabKey);
        const next = [...cur];
        if (existing >= 0 && existing !== slot) next[existing] = cur[slot] ?? null;
        next[slot] = tabKey;
        return next;
      });
      setActiveKey(tabKey);
    },
    [applyLayout]
  );

  const movePaneSlot = useCallback(
    (from: number, to: number) => {
      if (from === to || from < 0 || to < 0 || from > 3 || to > 3) return;
      applyLayout((cur) => {
        const next = [...cur];
        const tmp = next[to];
        next[to] = next[from];
        next[from] = tmp;
        return next;
      });
    },
    [applyLayout]
  );

  /** 四格分屏拖动统一走指针事件：拖标签→放格子，拖格子标题栏→交换位置 */
  useEffect(() => {
    const slotAt = (x: number, y: number): number | null => {
      const el = document.elementFromPoint(x, y) as HTMLElement | null;
      const pane = el?.closest("[data-slot]") as HTMLElement | null;
      const s = pane?.dataset.slot;
      return s === undefined ? null : Number(s);
    };
    const onMove = (ev: PointerEvent) => {
      const pending = paneDragPendingRef.current;
      if (!pending) return;
      let active = paneDragActiveRef.current;
      if (!active) {
        if (Math.hypot(ev.clientX - pending.x, ev.clientY - pending.y) < 6) return;
        active = { ...pending, x: ev.clientX, y: ev.clientY };
        paneDragActiveRef.current = active;
        document.body.classList.add("pane-dragging");
        if (active.kind === "pane") setDragPaneSlot(active.fromSlot);
      } else {
        active = { ...active, x: ev.clientX, y: ev.clientY };
        paneDragActiveRef.current = active;
      }
      setPaneDrag({ x: ev.clientX, y: ev.clientY });
      const target = slotAt(ev.clientX, ev.clientY);
      const same =
        target !== null &&
        (active.kind === "pane"
          ? target === active.fromSlot
          : layoutRef.current.indexOf(active.tabKey) === target);
      setDropSlot(target !== null && !same ? target : null);
    };
    const finish = (ev: PointerEvent, cancelled: boolean) => {
      paneDragPendingRef.current = null;
      const active = paneDragActiveRef.current;
      paneDragActiveRef.current = null;
      if (!active) return;
      paneDragMovedRef.current = true;
      document.body.classList.remove("pane-dragging");
      setPaneDrag(null);
      setDropSlot(null);
      setDragPaneSlot(null);
      const target = cancelled ? null : slotAt(ev.clientX, ev.clientY);
      if (target !== null && target >= 0 && target <= 3) {
        if (active.kind === "pane") {
          if (active.fromSlot !== target) movePaneSlot(active.fromSlot, target);
        } else if (layoutRef.current.indexOf(active.tabKey) !== target) {
          assignTabToSlot(active.tabKey, target);
        }
      }
      // 让紧随 pointerup 的 click 不再触发标签切换
      window.setTimeout(() => {
        paneDragMovedRef.current = false;
      }, 0);
    };
    const onUp = (ev: PointerEvent) => finish(ev, false);
    const onCancel = (ev: PointerEvent) => finish(ev, true);
    const onBlur = () => {
      paneDragPendingRef.current = null;
      paneDragActiveRef.current = null;
      paneDragMovedRef.current = false;
      document.body.classList.remove("pane-dragging");
      setPaneDrag(null);
      setDropSlot(null);
      setDragPaneSlot(null);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("blur", onBlur);
      document.body.classList.remove("pane-dragging");
    };
  }, [assignTabToSlot, movePaneSlot]);

  /** 终端会话退出：保留标签并显示"连接已断开 + 原因"，不把整页错误横幅打出来 */
  const handleTermExit = useCallback(
    (key: string, reason: string) => {
      const splitId = splitsRef.current[key];
      if (splitId) void api.close(splitId).catch(() => {});
      applySplits((m) => {
        if (!(key in m)) return m;
        const next = { ...m };
        delete next[key];
        return next;
      });
      applyTabs((list) =>
        list.map((x) =>
          x.key === key
            ? { ...x, sessionId: undefined, state: "disconnected", detail: reason }
            : x
        )
      );
    },
    [applyTabs, applySplits]
  );

  /**
   * 打开一个标签。
   *
   * 同一台主机的同一类视图默认只会有一个：再点一次是「切过去」而不是「再开一个」，
   * 否则用户很容易在终端里开出五六个一模一样的会话。
   * `forceNew` 为 true 时（标签栏的 + 按钮）允许同一主机再开一个独立终端。
   */
  const openTab = useCallback(
    async (host: Host, kind: TabKind, forceNew = false) => {
      // 从侧栏/其他入口打开标签时，先退出运维/市场浮层，避免"点了没反应"
      closeAux();
      const allowDuplicate = forceNew && kind === "terminal";
      const existing = allowDuplicate
        ? undefined
        : tabsRef.current.find((x) => x.hostId === host.id && x.kind === kind);
      if (existing) {
        setActiveKey(existing.key);
        // 失败/断开的旧标签再点一次 = 重连，而不是只切过去看错误
        if (
          existing.kind === "terminal" &&
          (existing.state === "failed" || existing.state === "disconnected")
        ) {
          retryTerminal(existing, host);
        }
        return;
      }

      const key = allowDuplicate
        ? `${host.id}:terminal:${++tabSeq.current}`
        : `${host.id}:${kind}`;
      setError(null);
      const tab: WorkTab =
        kind === "terminal"
          ? { key, hostId: host.id, kind, state: "connecting" }
          : { key, hostId: host.id, kind };
      // 先占位再建连：连不上时标签里要能显示错误，而不是静默什么都不发生
      applyTabs((list) => [...list, tab]);
      if (layoutRef.current.some(Boolean)) placeTabInLayout(key);
      setActiveKey(key);
      if (kind === "terminal") await connectTerminal(host, key);
    },
    [applyTabs, closeAux, connectTerminal, retryTerminal, placeTabInLayout]
  );

  /**
   * 串口会话在线换速。
   *
   * 后端直接对已打开的句柄重设参数，不重开设备——重开会让 DTR 抖一下，
   * 接在串口上的工控板多半会因此复位，现场调试时很讨厌。
   */
  const changeBaud = useCallback(
    async (host: Host, sessionId: string, baud: number) => {
      const fmt = host.serial ?? {
        dataBits: 8,
        stopBits: 1,
        parity: "none" as const,
        flow: "none" as const,
      };
      try {
        await api.serialConfig(sessionId, { ...fmt, port: host.hostname, baud });
        setBaudOf((m) => ({ ...m, [host.id]: baud }));
      } catch (err) {
        setError(String(err));
      }
    },
    []
  );

  const closeTab = useCallback(
    async (key: string) => {
      const tab = tabsRef.current.find((x) => x.key === key);
      if (!tab) return;
      if (
        dirtyTabsRef.current[key] &&
        !window.confirm(t("当前文件有未保存的修改，关闭标签后会丢失。继续关闭？"))
      ) {
        return;
      }
      delete dirtyTabsRef.current[key];
      const ids = [tab.sessionId, splitsRef.current[key]].filter(Boolean) as string[];
      // 先卸 UI 再关会话：标签里的终端/VNC/RDP 会随卸载关闭自己的连接
      applyTabs((list) => list.filter((x) => x.key !== key));
      applySplits((m) => {
        if (!(key in m)) return m;
        const next = { ...m };
        delete next[key];
        return next;
      });
      applyLayout((cur) => cur.map((x) => (x === key ? null : x)));
      for (const id of ids) await api.close(id).catch(() => {});
    },
    [applyTabs, applySplits, applyLayout, t]
  );

  // 窗口关闭前若有未保存的文件草稿则确认；浏览器环境用 beforeunload 兜底
  useEffect(() => {
    const anyDirty = () => Object.values(dirtyTabsRef.current).some(Boolean);
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      if (!anyDirty()) return;
      e.preventDefault();
      e.returnValue = "";
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    let disposed = false;
    let unlisten: (() => void) | undefined;
    if (!IS_MOCK) {
      void import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) => {
          if (disposed) return;
          return getCurrentWindow()
            .onCloseRequested((event) => {
              if (
                anyDirty() &&
                !window.confirm(t("当前有未保存的文件修改，关闭窗口后会丢失。继续关闭？"))
              ) {
                event.preventDefault();
              }
            })
            .then((u) => {
              if (disposed) u();
              else unlisten = u;
            });
        })
        .catch(() => {});
    }
    return () => {
      disposed = true;
      window.removeEventListener("beforeunload", onBeforeUnload);
      unlisten?.();
    };
  }, [t]);

  /**
   * 侧栏点一下 = 打开这台主机最合适的视图：
   * SSH 进终端，FTP 直接进文件，VNC 直接进桌面——不要点进去先报一个错。
   */
  const openHost = useCallback(
    (host: Host) => {
      const kind: TabKind =
        host.protocol === "ftp" || host.protocol === "ftps" || host.protocol === "sftp"
          ? "files"
          : host.protocol === "vnc"
          ? "vnc"
          : host.protocol === "rdp"
          ? "rdp"
          : "terminal";
      void openTab(host, kind);
    },
    [openTab]
  );

  /** 这台主机支持的视图。FTP 没有终端，VNC 没有文件管理。 */
  const kindsOf = (h: Host | null): TabKind[] => {
    if (!h) return [];
    if (h.protocol === "ftp" || h.protocol === "ftps") return ["files"];
    if (h.protocol === "vnc") return ["vnc"];
    if (h.protocol === "rdp") return ["rdp"];
    // Telnet / 串口只有一个终端，没有 SFTP 也没有图形桌面
    if (h.protocol === "telnet" || h.protocol === "serial") return ["terminal"];
    // SSH/SFTP 共用 SSH 连接：终端 + 文件；VNC 只属于 SSH 主机
    if (h.protocol === "sftp") return ["terminal", "files"];
    if (h.protocol === "ssh") return ["terminal", "files", "vnc"];
    return ["terminal"];
  };

  // 演示/截图用：`?tab=files` / `?tab=vnc` 直接落到对应视图，不用手点
  useEffect(() => {
    if (!IS_MOCK || needUnlock || hosts.length === 0 || tabs.length > 0) return;
    // 直达市场/运维台/远程协助时不要自动开终端标签：openTab 会 closeAux 把直达视图关掉
    const direct = new URLSearchParams(location.search).get("view");
    if (direct === "market" || direct === "ops" || direct === "remote") return;
    const q = new URLSearchParams(location.search).get("tab");
    const kind: TabKind =
      q === "files" ? "files" : q === "vnc" ? "vnc" : q === "rdp" ? "rdp" : "terminal";
    // 协议要匹配：桌面视图只能落在对应协议主机上，文件视图落在 SSH/SFTP 主机上
    const wants =
      kind === "vnc"
        ? ["vnc"]
        : kind === "rdp"
        ? ["rdp"]
        : kind === "files"
        ? ["ssh", "sftp"]
        : ["ssh"];
    const pick =
      hosts.find((h) => wants.includes(h.protocol) && !h.jump) ??
      hosts.find((h) => wants.includes(h.protocol)) ??
      hosts[0];
    void openTab(pick, kind);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [needUnlock, hosts]);

  const deleteHost = useCallback(
    async (host: Host) => {
      try {
        // 先关闭这台主机的全部标签（含分屏/桌面会话），再删主机，否则后台会话会泄漏
        const hostTabs = tabsRef.current.filter((x) => x.hostId === host.id);
        for (const tab of hostTabs) await closeTab(tab.key);
        await api.removeHost(host.id);
        await refresh();
      } catch (e) {
        setError(String(e));
      }
    },
    [closeTab, refresh]
  );

  /** 批量删除：只确认一次；逐台关标签/会话并删除，部分失败时保留成功结果并提示 */
  const deleteHosts = useCallback(
    async (ids: string[]) => {
      const targets = hosts.filter((h) => ids.includes(h.id));
      if (targets.length === 0) return;
      if (
        !window.confirm(
          t("删除所选 {n} 台主机？将同时关闭这些主机的标签/会话，且不可恢复。", {
            n: targets.length,
          })
        )
      )
        return;
      let removed = 0;
      const failed: string[] = [];
      for (const host of targets) {
        try {
          const hostTabs = tabsRef.current.filter((x) => x.hostId === host.id);
          for (const tab of hostTabs) await closeTab(tab.key);
          await api.removeHost(host.id);
          removed++;
        } catch (e) {
          failed.push(`${host.name}：${String(e)}`);
        }
      }
      await refresh();
      if (failed.length) {
        setError(t("部分主机删除失败：{e}", { e: failed.join("；") }));
        if (removed > 0) setToast(t("已删除 {n} 台主机", { n: removed }));
      } else {
        setToast(t("已删除 {n} 台主机", { n: removed }));
      }
    },
    [hosts, closeTab, refresh, t]
  );

  /** 侧栏多选 → 运维台批量执行：打开运维台并预选这批主机 */
  const batchExec = useCallback((ids: string[]) => {
    if (ids.length === 0) return;
    setOpsSeed(ids);
    setOpsOpen(true);
    setMarketOpen(false);
    setRemoteOpen(false);
    setToast(t("已选 {n} 台主机，已在批量执行中预选", { n: ids.length }));
  }, [t]);

  // 全局右键：除输入框（保留系统编辑/粘贴菜单）、终端（组件自带菜单）外，
  // 阻止 WebView2 原生“返回/刷新/另存为/打印”菜单；各区域自己的菜单自行 preventDefault 后弹出
  useEffect(() => {
    const onCtx = (e: MouseEvent) => {
      const el = e.target as Element | null;
      if (!el) return;
      if (el.closest(".xterm")) return; // TerminalView 的 onContextMenu 负责
      if (el.closest("input, textarea, [contenteditable='true']")) return; // 保留输入框的原生编辑菜单
      e.preventDefault();
    };
    document.addEventListener("contextmenu", onCtx, true);
    return () => document.removeEventListener("contextmenu", onCtx, true);
  }, []);

  // 全局快捷键只在没有弹窗/浮层、焦点不在输入框或终端时生效：
  // 避免覆盖终端/输入框自己的编辑键，也避免在表单里按 Ctrl+N/Ctrl+W 误开/误关。
  const shortcutBlocked =
    needUnlock ||
    !!hostDialog ||
    importOpen ||
    settingsOpen ||
    helpOpen ||
    marketOpen ||
    opsOpen ||
    remoteOpen ||
    sessionMgrOpen ||
    !!tabMenu;
  useEffect(() => {
    const inTyping = (el: HTMLElement | null) => {
      if (!el) return false;
      const tag = el.tagName;
      return (
        tag === "INPUT" ||
        tag === "TEXTAREA" ||
        tag === "SELECT" ||
        el.isContentEditable ||
        !!el.closest("input, textarea, select, [contenteditable='true']")
      );
    };
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      const k = e.key.toLowerCase();
      const el = e.target as HTMLElement | null;
      // 终端里所有全局快捷键都让给 shell/readline（Ctrl+K/W/L/N 等）
      if (el?.closest(".xterm")) return;
      // 命令面板打开时，Ctrl+K 只负责关闭——即使焦点正在面板搜索框里
      if (k === "k" && paletteOpen) {
        e.preventDefault();
        setPaletteOpen(false);
        return;
      }
      if (inTyping(el)) return;
      if (k === "k") {
        e.preventDefault();
        if (!shortcutBlocked) setPaletteOpen(true);
        return;
      }
      if (shortcutBlocked) return;
      if (k === "n") {
        e.preventDefault();
        setHostDialog({});
      }
      if (k === "w" && activeKey) {
        e.preventDefault();
        void closeTab(activeKey);
      }
      if (k === "l") {
        e.preventDefault();
        void lockNow();
      }
      if (k === "/" || e.key === "?") {
        e.preventDefault();
        setHelpOpen((v) => !v);
      }
    };
    /** `?` 不带修饰键也要能开，但输入框里打字不能误触 */
    const onPlainKey = (e: KeyboardEvent) => {
      if (e.key !== "?" || e.ctrlKey || e.metaKey || e.altKey) return;
      const el = e.target as HTMLElement | null;
      if (inTyping(el)) return;
      // 终端里 `?` 是输入给远端 shell 的普通字符
      if (el?.closest(".xterm")) return;
      if (shortcutBlocked) return;
      e.preventDefault();
      setHelpOpen((v) => !v);
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("keydown", onPlainKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("keydown", onPlainKey);
    };
  }, [
    needUnlock,
    activeKey,
    closeTab,
    lockNow,
    shortcutBlocked,
    paletteOpen,
  ]);

  // Esc 按实际打开顺序关闭最上层弹窗（后打开的优先），而不是固定优先级
  const modalSeq = useRef(0);
  const modalOpenSince = useRef<Record<string, number>>({});
  const modalClosers = useRef<Record<string, () => void>>({});
  modalClosers.current = {
    host: () => setHostDialog(null),
    import: () => setImportOpen(false),
    settings: () => setSettingsOpen(false),
    help: () => setHelpOpen(false),
    palette: () => setPaletteOpen(false),
    sessions: () => setSessionMgrOpen(false),
  };
  useEffect(() => {
    const flags: Record<string, boolean> = {
      host: !!hostDialog,
      import: importOpen,
      settings: settingsOpen,
      help: helpOpen,
      palette: paletteOpen,
      sessions: sessionMgrOpen,
    };
    for (const key of Object.keys(modalClosers.current)) {
      if (flags[key] && !(key in modalOpenSince.current)) {
        modalOpenSince.current[key] = ++modalSeq.current;
      } else if (!flags[key]) {
        delete modalOpenSince.current[key];
      }
    }
  }, [hostDialog, importOpen, settingsOpen, helpOpen, paletteOpen, sessionMgrOpen]);
  useEffect(() => {
    const onEsc = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const top = Object.entries(modalOpenSince.current).sort((a, b) => b[1] - a[1])[0];
      if (!top) return;
      modalClosers.current[top[0]]?.();
    };
    window.addEventListener("keydown", onEsc);
    return () => window.removeEventListener("keydown", onEsc);
  }, []);

  const groups = useMemo(
    () => [...new Set(hosts.map((h) => h.group?.trim()).filter(Boolean))] as string[],
    [hosts]
  );

  // ---------------------------------------------------------------- 渲染

  if (needUnlock) {
    return (
      <div className="app">
        <WindowMemory />
        <div className="empty lock-screen">
          <div className="brand center">
            <img className="brand-mark lg" src="/logo.png" alt="Nexere" />
          </div>
          <h2>{hasVault ? t("解锁凭据库") : t("创建凭据库")}</h2>
          <p className="lock-hint">
            {hasVault
              ? t("主密码用于本地密钥派生，不存储明文；一旦遗忘无法恢复")
              : t("设置主密码，用于加密本地全部主机凭据")}
          </p>
          <form onSubmit={submitPassword} className="lock-form">
            <input
              type="password"
              autoFocus
              placeholder={t("主密码")}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
            <button
              className="btn primary"
              disabled={busy || (hasVault ? password.length === 0 : password.trim().length < MIN_NEW_PASSWORD)}
            >
              {hasVault ? t("解锁") : t("创建")}
            </button>
          </form>
          {!hasVault && (
            <div className="lock-tip">{t("至少 {n} 位，遗忘后无法恢复", { n: MIN_NEW_PASSWORD })}</div>
          )}
          {error && <div className="error-banner">{error}</div>}
        </div>
      </div>
    );
  }

  const canNewTerminal =
    !!activeHost &&
    kindsOf(activeHost).includes("terminal") &&
    activeHost.protocol !== "serial";
  const newTerminalTitle = !activeHost
    ? t("先选一台主机")
    : !canNewTerminal
      ? activeHost.protocol === "serial"
        ? t("串口会话不支持多开")
        : t("当前主机不支持终端")
      : t("新建终端标签");

  return (
    <div className="app">
      <WindowMemory />
      <ClipboardGuard />
      <Sidebar
        hosts={hosts}
        activeId={activeTab?.hostId ?? null}
        onOpen={openHost}
        onAdd={() => setHostDialog({})}
        onEdit={(h) => setHostDialog({ host: h })}
        onDelete={deleteHost}
        onBatchExec={batchExec}
        onBatchDelete={deleteHosts}
        onPalette={() => setPaletteOpen(true)}
        onImport={() => setImportOpen(true)}
        onMarket={() => {
          setMarketHost((cur) => cur ?? activeHost?.id ?? hosts[0]?.id ?? null);
          setMarketOpen(true);
          setOpsOpen(false);
          setRemoteOpen(false);
          setOpsSeed(null);
        }}
        marketOpen={marketOpen}
        onOps={() => {
          setOpsSeed(null);
          setOpsOpen(true);
          setMarketOpen(false);
          setRemoteOpen(false);
        }}
        opsOpen={opsOpen}
        onRemote={() => {
          setOpsSeed(null);
          setRemoteOpen(true);
          setMarketOpen(false);
          setOpsOpen(false);
        }}
        remoteOpen={remoteOpen}
        collapsed={sideCollapsed}
        onToggleCollapse={() => {
          setSideCollapsed((v) => {
            const next = !v;
            localStorage.setItem("nexere.sidebar", next ? "collapsed" : "open");
            return next;
          });
        }}
      />

      <div className="main">
        {updateNotice && (
          <div className="update-banner" role="status">
            <IconDownload size={16} />
            <div className="update-banner-body">
              <div className="update-banner-title">
                {t("发现新版本 {v}", { v: updateNotice.latest })}
              </div>
              <div className="update-banner-desc">{updatePhaseText}</div>
              {updateApplying && updateProgress?.phase === "downloading" && updateProgress.total > 0 && (
                <div className="pro-update-bar">
                  <span style={{ width: `${updatePercent}%` }} />
                </div>
              )}
              {updateErr && <div className="update-banner-err">{updateErr}</div>}
              {!updateApplying && updateNotice.notes && (
                <div className="update-banner-notes">{updateNotice.notes}</div>
              )}
            </div>
            <div className="update-banner-actions">
              {updateNotice.installed && updateNotice.canAutoUpdate ? (
                <button
                  className="btn small primary"
                  onClick={() => void applyUpdate()}
                  disabled={updateApplying}
                >
                  {updateApplying ? t("正在更新…") : t("下载并安装更新")}
                </button>
              ) : (
                !updateNotice.installed ? null : (
                  <span className="update-banner-desc">
                    {t("请前往发布页手动下载安装包。")}
                  </span>
                )
              )}
              <button className="btn small" onClick={remindUpdateLater} disabled={updateApplying}>
                {t("稍后")}
              </button>
              <button className="btn small" onClick={dismissUpdate} disabled={updateApplying}>
                {t("忽略此版本")}
              </button>
            </div>
          </div>
        )}
        <div className="tabbar">
          <div className="tabs">
            {tabs.map((tab) => {
              const h = hosts.find((x) => x.id === tab.hostId) ?? (tab.hostId === LOCAL_HOST_ID ? localHost : undefined);
              const same = tabs.filter(
                (x) => x.hostId === tab.hostId && x.kind === tab.kind,
              );
              const ordinal = same.findIndex((x) => x.key === tab.key) + 1;
              const suffix = same.length > 1 ? ` ${ordinal}` : "";
              return (
                <div
                  key={tab.key}
                  ref={(el) => {
                    if (el) tabElsRef.current.set(tab.key, el);
                    else tabElsRef.current.delete(tab.key);
                  }}
                  className={`tab session ${tab.key === activeKey ? "active" : ""}`}
                  onPointerDown={(e) => {
                    if (!splitOn || e.button !== 0) return;
                    if ((e.target as HTMLElement).closest(".tab-x")) return;
                    paneDragPendingRef.current = {
                      kind: "tab",
                      tabKey: tab.key,
                      fromSlot: layoutRef.current.indexOf(tab.key),
                      x: e.clientX,
                      y: e.clientY,
                    };
                  }}
                  onClick={() => {
                    if (paneDragMovedRef.current) return;
                    closeAux();
                    if (splitOn && !layoutRef.current.includes(tab.key)) placeTabInLayout(tab.key);
                    setActiveKey(tab.key);
                  }}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    setTabMenu({ x: e.clientX, y: e.clientY, key: tab.key });
                  }}
                  title={`${h?.name ?? tab.hostId}${suffix} · ${KIND_LABEL[tab.kind]}`}
                >
                  {kindIcon(tab.kind)}
                  <span className="tab-name">
                    {h?.name ?? t("主机")}
                    {suffix}
                  </span>
                  <span className="tab-kind">{KIND_LABEL[tab.kind]}</span>
                  <button
                    className="tab-x"
                    title={t("关闭（Ctrl+W）")}
                    onClick={(e) => {
                      e.stopPropagation();
                      void closeTab(tab.key);
                    }}
                  >
                    <IconClose size={11} />
                  </button>
                </div>
              );
            })}
            {tabs.length === 0 && <span className="tab-hint">{t("选一台主机开始")}</span>}
          </div>
          <button
            className="icon-btn"
            title={t("打开本地终端")}
            aria-label={t("打开本地终端")}
            onClick={() => void openTab(localHost, "terminal")}
          >
            <IconTerminal size={15} />
          </button>
          <button
            className="icon-btn"
            title={newTerminalTitle}
            aria-label={newTerminalTitle}
            disabled={!canNewTerminal}
            onClick={() => {
              if (activeHost) void openTab(activeHost, "terminal", true);
            }}
          >
            <IconPlus size={15} />
          </button>
          <button
            className={`icon-btn${splitOn ? " active-toggle" : ""}`}
            title={splitOn ? t("退出四格分屏") : t("四格分屏布局")}
            aria-label={splitOn ? t("退出四格分屏") : t("四格分屏布局")}
            disabled={tabs.length === 0}
            onClick={toggleSplitWorkspace}
          >
            <IconGrid size={15} />
          </button>
          <button
            className="icon-btn"
            title={t("会话管理")}
            aria-label={t("会话管理")}
            disabled={tabs.length === 0}
            onClick={() => setSessionMgrOpen(true)}
          >
            <IconList size={15} />
          </button>

          {activeHost && (
            <span className="pill mono">
              {activeHost.username}@{activeHost.hostname}:{activeHost.port}
            </span>
          )}
          {/* 当前主机的另外两种视图：点一下就地开一个新标签 */}
          {activeHost && (
            <div className="seg" title={t("新开标签")}>
              {kindsOf(activeHost)
                .filter((k) => k !== activeTab?.kind)
                .map((k) => (
                  <button key={k} title={KIND_LABEL[k]} onClick={() => void openTab(activeHost, k)}>
                    {kindIcon(k)}
                  </button>
                ))}
            </div>
          )}
          {IS_MOCK && <span className="pill">{t("演示模式")}</span>}
          <button
            className="icon-btn"
            title={settings.theme === "dark" ? t("切换到亮色") : t("切换到暗色")}
            onClick={() =>
              patchSettings({ theme: settings.theme === "dark" ? "light" : "dark" })
            }
          >
            {settings.theme === "dark" ? <IconSun /> : <IconMoon />}
          </button>
          <button className="icon-btn" title={t("设置")} onClick={() => setSettingsOpen(true)}>
            <IconSettings />
          </button>
        </div>

        <div className="content">
          {error && (
            <div className="error-banner">
              <div className="error-main">
                <span>{error}</span>
                {connectionAdvice(error) && (
                  <span className="error-hint" data-testid="connection-advice">
                    {t(connectionAdvice(error) as string)}
                  </span>
                )}
              </div>
              <button className="icon-btn tiny" onClick={() => setError(null)}>
                <IconClose size={13} />
              </button>
            </div>
          )}

          {remoteOpen && !needUnlock && <RemoteView onBack={closeAux} />}

          {!needUnlock && (opsVisited || opsOpen) && (
            <div className={`aux-pane${opsOpen ? "" : " hidden"}`}>
              <OpsView
                hosts={hosts}
                seedHosts={opsSeed}
                onToast={setToast}
                onBack={closeAux}
              />
            </div>
          )}

          {!needUnlock && (marketVisited || marketOpen) && (
            <div className={`aux-pane${marketOpen ? "" : " hidden"}`}>
              <MarketView
                hosts={hosts}
                hostId={marketHost ?? activeHost?.id ?? null}
                onHostChange={setMarketHost}
                onError={setError}
                onToast={setToast}
                onBack={closeAux}
              />
            </div>
          )}

          {!marketOpen && !opsOpen && !remoteOpen && !activeTab && (
            <div className="empty">
              <h2>{t("选一台主机开始")}</h2>
              <span>{t("终端、文件管理、远程桌面各自一个标签，互不打断")}</span>
              <button className="btn primary" onClick={() => setHostDialog({})}>
                {t("添加主机")}
              </button>
            </div>
          )}

          {/*
            所有标签常驻渲染、只切显隐：切标签、进运维台/应用市场都不会卸载
            终端/VNC/RDP；滚动历史、远端画面、文件面板状态与终端回放都保留。
            注意：这里不能加 `!marketOpen && !opsOpen` 条件，否则返回时终端被
            重新挂载，xterm 历史会丢，只剩新输出（返回后空白）。
          */}
          <div
            className={`work-area${splitOn ? " split-grid" : ""}${
              marketOpen || opsOpen || remoteOpen ? " hidden" : ""
            }`}
          >
          {tabs.map((tab) => {
              const host = findHost(tab.hostId);
              const slot = splitOn ? layout.indexOf(tab.key) : -1;
              const active =
                !marketOpen &&
                !opsOpen &&
                !remoteOpen &&
                (splitOn ? slot >= 0 : tab.key === activeKey);
              const paneClass = `tab-pane${active ? "" : " hidden"}${splitOn && slot >= 0 ? " split-pane" : ""}${
                splitOn && slot >= 0 && dropSlot === slot ? " drop-target" : ""
              }`;
              const paneStyle =
                splitOn && slot >= 0
                  ? { gridColumn: (slot % 2) + 1, gridRow: Math.floor(slot / 2) + 1 }
                  : undefined;
              const paneFx = splitOn
                ? {
                    style: paneStyle,
                    "data-slot": slot >= 0 ? slot : undefined,
                    onMouseDown: () => {
                      if (!paneDragMovedRef.current) setActiveKey(tab.key);
                    },
                  }
                : { style: undefined };
              const paneHead =
                splitOn && slot >= 0 ? (
                  <div
                    className={`split-pane-head${dragPaneSlot === slot ? " dragging" : ""}`}
                    title={t("拖动标题栏调整分屏位置")}
                    onPointerDown={(e) => {
                      if (e.button !== 0) return;
                      if ((e.target as HTMLElement).closest("button")) return;
                      e.stopPropagation();
                      paneDragPendingRef.current = {
                        kind: "pane",
                        fromSlot: slot,
                        x: e.clientX,
                        y: e.clientY,
                      };
                    }}
                  >
                    {kindIcon(tab.kind)}
                    <span className="split-pane-title">
                      {host?.name ?? t("主机")}
                    </span>
                    <span className="split-pane-kind">{KIND_LABEL[tab.kind]}</span>
                    <button
                      className="icon-btn tiny"
                      title={t("移出分屏")}
                      onClick={(e) => {
                        e.stopPropagation();
                        applyLayout((cur) => cur.map((x, i) => (i === slot ? null : x)));
                      }}
                    >
                      <IconClose size={11} />
                    </button>
                  </div>
                ) : null;
              if (tab.kind === "terminal") {
                const splitId = splits[tab.key];
                return (
                  <div key={tab.key} className={paneClass} {...paneFx}>
                    {paneHead}
                    {!tab.sessionId && (
                      <div className="pane-state">
                        {tab.state === "failed" || tab.state === "disconnected" ? (
                          <>
                            <div className="pane-state-title">
                              {tab.state === "failed" ? t("连接失败") : t("连接已断开")}
                            </div>
                            {tab.detail && <div className="pane-state-detail">{tab.detail}</div>}
                            <div className="pane-state-actions">
                              <button
                                className="btn primary"
                                disabled={!host}
                                onClick={() => host && retryTerminal(tab, host)}
                              >
                                <IconRefresh size={13} />
                                {t("重连")}
                              </button>
                              <button className="btn" onClick={() => void closeTab(tab.key)}>
                                {t("关闭")}
                              </button>
                            </div>
                          </>
                        ) : (
                          <div className="pane-state-title">{t("正在建立连接…")}</div>
                        )}
                      </div>
                    )}
                    {tab.sessionId && host && (
                      <div className={splitId ? "term-split" : "term-single"}>
                        <TerminalView
                          key={tab.sessionId}
                          sessionId={tab.sessionId}
                          hostId={tab.hostId}
                          hostName={host.name}
                          protocol={host.protocol}
                          confirmDanger={settings.confirmDanger}
                          fontSize={settings.terminalFontSize}
                          theme={settings.theme}
                          onExit={(reason) => handleTermExit(tab.key, reason)}
                          serialBaud={
                            host.protocol === "serial"
                              ? baudOf[host.id] ?? (host.port || 115200)
                              : undefined
                          }
                          onSerialBaud={
                            host.protocol === "serial"
                              ? (b) => void changeBaud(host, tab.sessionId as string, b)
                              : undefined
                          }
                          onSplit={
                            // 串口是独占设备，再开一条会打不开端口，所以不给分屏
                            host.protocol !== "serial" && !splitId
                              ? () => void openSplit(host, tab.key)
                              : undefined
                          }
                        />
                        {splitId && (
                          <TerminalView
                            key={splitId}
                            sessionId={splitId}
                            hostId={tab.hostId}
                            hostName={host.name}
                            protocol={host.protocol}
                            confirmDanger={settings.confirmDanger}
                            fontSize={settings.terminalFontSize}
                            theme={settings.theme}
                            onExit={(reason) => {
                              closeSplit(tab.key);
                              setToast(t("分屏会话已结束：{reason}", { reason }));
                            }}
                            onCloseSplit={() => closeSplit(tab.key)}
                          />
                        )}
                      </div>
                    )}
                  </div>
                );
              }
              if (!host) return null;
              if (tab.kind === "files") {
                return (
                  <div key={tab.key} className={paneClass} {...paneFx}>
                    {paneHead}
                    <FileBrowser
                      hostId={host.id}
                      protocol={host.protocol}
                      settings={settings}
                      active={active}
                      onDirtyChange={(d) => {
                        dirtyTabsRef.current[tab.key] = d;
                      }}
                      onTogglePreview={() => patchSettings({ showPreview: !settings.showPreview })}
                    />
                  </div>
                );
              }
              if (tab.kind === "vnc") {
                return (
                  <div key={tab.key} className={paneClass} {...paneFx}>
                    {paneHead}
                    <VncView hostId={host.id} onError={setError} />
                  </div>
                );
              }
              return (
                <div key={tab.key} className={paneClass} {...paneFx}>
                  {paneHead}
                  <RdpView hostId={host.id} onError={setError} />
                </div>
              );
            })}
            {splitOn &&
              layout.map((key, slot) =>
                key ? null : (
                  <div
                    key={`split-empty-${slot}`}
                    className={`split-empty${dropSlot === slot ? " drop-target" : ""}`}
                    style={{ gridColumn: (slot % 2) + 1, gridRow: Math.floor(slot / 2) + 1 }}
                    data-slot={slot}
                  >
                    <span>{t("拖入标签到这里分屏")}</span>
                  </div>
                )
              )}
            {paneDrag && (
              <div
                className="split-drag-ghost"
                style={{ left: paneDrag.x + 12, top: paneDrag.y + 12 }}
              >
                {t("拖放到分屏位置")}
              </div>
            )}
          </div>
        </div>
      </div>

      {hostDialog && (
        <HostDialog
          key={hostDialog.host?.id ?? "new"}
          initial={hostDialog.host ?? null}
          groups={groups}
          hosts={hosts}
          onClose={() => setHostDialog(null)}
          onSaved={refresh}
        />
      )}

      {settingsOpen && (
        <SettingsDialog
          settings={settings}
          onChange={updateSettings}
          onClose={() => setSettingsOpen(false)}
          onLock={lockNow}
        />
      )}

      {toast && (
        <div className="toast" role="status">
          <IconCheck size={13} />
          <span>{toast}</span>
        </div>
      )}

      {sessionMgrOpen && (
        <SessionManager
          tabs={tabs}
          hosts={[...hosts, localHost]}
          activeKey={activeKey}
          layout={layout}
          onSelect={selectSession}
          onClose={(key) => void closeTab(key)}
          onDismiss={() => setSessionMgrOpen(false)}
        />
      )}

      {helpOpen && <Shortcuts onClose={() => setHelpOpen(false)} />}

      {importOpen && (
        <SshImport
          existing={hosts}
          onClose={() => setImportOpen(false)}
          onDone={(n) => {
            void refresh();
            setToast(t("已导入 {n} 台主机", { n }));
          }}
        />
      )}

      {paletteOpen && (
        <Palette
          hosts={hosts}
          onHelp={() => {
            setPaletteOpen(false);
            setHelpOpen(true);
          }}
          onClose={() => setPaletteOpen(false)}
          onOpenHost={openHost}
          onAddHost={() => setHostDialog({})}
          onSettings={() => setSettingsOpen(true)}
          onToggleTheme={() =>
            patchSettings({ theme: settings.theme === "dark" ? "light" : "dark" })
          }
          onLock={lockNow}
        />
      )}

      {tabMenu && (
        <>
          <div className="ctx-scrim" onClick={() => setTabMenu(null)} />
          <div
            className="ctx-menu tab-menu"
            style={{
              left: Math.min(tabMenu.x, window.innerWidth - 180),
              top: tabMenu.y,
            }}
          >
            <button
              onClick={() => {
                for (const tab of tabs) if (tab.key !== tabMenu.key) void closeTab(tab.key);
                setTabMenu(null);
              }}
            >
              {t("关闭其他标签")}
            </button>
            <button
              onClick={() => {
                for (const tab of [...tabs]) void closeTab(tab.key);
                setTabMenu(null);
              }}
            >
              {t("关闭全部标签")}
            </button>
          </div>
        </>
      )}
    </div>
  );
}