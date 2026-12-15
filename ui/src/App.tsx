import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, IS_MOCK } from "./api";
import { applyAccent, applyTheme, loadSettings, saveSettings } from "./theme";
import { applyLang, useT } from "./i18n";
import { DEFAULT_SETTINGS, type Host, type Settings } from "./types";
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
import { restoreAuto } from "./autotunnels";
import {
  IconCheck,
  IconClose,
  IconDesktop,
  IconFolder,
  IconMoon,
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
  const [hosts, setHosts] = useState<Host[]>([]);
  const [tabs, setTabs] = useState<WorkTab[]>([]);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** 每个标签的额外分屏会话：key 是标签 key，value 是另开的 sessionId */
  const [splits, setSplits] = useState<Record<string, string>>({});
  /**
   * 标签/分屏的同步镜像：异步建连回来时不能看闭包里的旧 state
   * （否则刚关掉的标签会被重新写回会话，关全部/删主机也会漏关）。
   */
  const tabsRef = useRef<WorkTab[]>([]);
  const splitsRef = useRef<Record<string, string>>({});
  /** 标签 DOM：切标签/新开标签时把当前标签滚进可视区，避免被右侧工具条挤没 */
  const tabElsRef = useRef(new Map<string, HTMLDivElement>());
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

  const [needUnlock, setNeedUnlock] = useState(!IS_MOCK);
  const [hasVault, setHasVault] = useState(true);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const lastActive = useRef(Date.now());

  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [hostDialog, setHostDialog] = useState<{ host?: Host } | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  /** 应用市场：覆盖在内容区之上，保留当前标签，关掉就回到原来的视图 */
  const [marketOpen, setMarketOpen] = useState(false);
  const [opsOpen, setOpsOpen] = useState(false);
  const [marketHost, setMarketHost] = useState<string | null>(null);
  /** 侧栏多选“批量执行”带到运维台的预选主机；普通进入运维台时为 null */
  const [opsSeed, setOpsSeed] = useState<string[] | null>(null);
  /** 关掉运维/市场浮层，回到当前标签的视图（点标签、侧栏主机、返回按钮都走这里） */
  const closeAux = useCallback(() => {
    setMarketOpen(false);
    setOpsOpen(false);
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
  const activeHost = useMemo(
    () => hosts.find((h) => h.id === activeTab?.hostId) ?? null,
    [hosts, activeTab]
  );

  // 关闭当前标签后自动落到新的最后一个标签；全部关闭则回到空状态
  useEffect(() => {
    if (activeKey && !tabs.some((x) => x.key === activeKey)) {
      setActiveKey(tabs.length ? tabs[tabs.length - 1].key : null);
    }
  }, [tabs, activeKey]);

  // 当前标签始终滚进标签栏可视区：多标签时不会"打开的新标签看不见"
  useEffect(() => {
    if (!activeKey || marketOpen || opsOpen) return;
    tabElsRef.current.get(activeKey)?.scrollIntoView({
      block: "nearest",
      inline: "nearest",
    });
  }, [activeKey, tabs.length, marketOpen, opsOpen]);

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
  }, []);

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
  }, []);

  const patchSettings = useCallback((patch: Partial<Settings>) => {
    setSettings((cur) => {
      const next = { ...cur, ...patch };
      saveSettings(next);
      if (patch.theme) applyTheme(next.theme);
      if (patch.accent) applyAccent(next.accent);
      if (patch.lang) applyLang(next.lang);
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
    setActiveKey(null);
    setError(null);
    setBaudOf({});
    setSettingsOpen(false);
    setPaletteOpen(false);
    setHelpOpen(false);
    setImportOpen(false);
    setMarketOpen(false);
    setOpsOpen(false);
    setTabMenu(null);
    setHostDialog(null);
    setPassword("");
    await api.lock().catch(() => {});
    setNeedUnlock(true);
  }, [applyTabs, applySplits]);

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
          host.protocol === "serial"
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
      if (splitsRef.current[key]) return;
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
   * 同一台主机的同一类视图只会有一个：再点一次是「切过去」而不是「再开一个」，
   * 否则用户很容易在终端里开出五六个一模一样的会话。
   */
  const openTab = useCallback(
    async (host: Host, kind: TabKind) => {
      // 从侧栏/其他入口打开标签时，先退出运维/市场浮层，避免"点了没反应"
      closeAux();
      const existing = tabsRef.current.find((x) => x.hostId === host.id && x.kind === kind);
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

      const key = `${host.id}:${kind}`;
      setError(null);
      const tab: WorkTab =
        kind === "terminal"
          ? { key, hostId: host.id, kind, state: "connecting" }
          : { key, hostId: host.id, kind };
      // 先占位再建连：连不上时标签里要能显示错误，而不是静默什么都不发生
      applyTabs((list) => [...list, tab]);
      setActiveKey(key);
      if (kind === "terminal") await connectTerminal(host, key);
    },
    [applyTabs, closeAux, connectTerminal, retryTerminal]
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
      const ids = [tab.sessionId, splitsRef.current[key]].filter(Boolean) as string[];
      // 先卸 UI 再关会话：标签里的终端/VNC/RDP 会随卸载关闭自己的连接
      applyTabs((list) => list.filter((x) => x.key !== key));
      applySplits((m) => {
        if (!(key in m)) return m;
        const next = { ...m };
        delete next[key];
        return next;
      });
      for (const id of ids) await api.close(id).catch(() => {});
    },
    [applyTabs, applySplits]
  );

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
    // 直达市场/运维台时不要自动开终端标签：openTab 会 closeAux 把直达视图关掉
    const direct = new URLSearchParams(location.search).get("view");
    if (direct === "market" || direct === "ops") return;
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
      if (inTyping(el)) return;
      if (k === "k") {
        // 命令面板打开时，Ctrl+K 只负责关闭；面板搜索框会先命中上面的输入框守卫
        e.preventDefault();
        if (paletteOpen) setPaletteOpen(false);
        else if (!shortcutBlocked) setPaletteOpen(true);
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
  };
  useEffect(() => {
    const flags: Record<string, boolean> = {
      host: !!hostDialog,
      import: importOpen,
      settings: settingsOpen,
      help: helpOpen,
      palette: paletteOpen,
    };
    for (const key of Object.keys(modalClosers.current)) {
      if (flags[key] && !(key in modalOpenSince.current)) {
        modalOpenSince.current[key] = ++modalSeq.current;
      } else if (!flags[key]) {
        delete modalOpenSince.current[key];
      }
    }
  }, [hostDialog, importOpen, settingsOpen, helpOpen, paletteOpen]);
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
          setOpsSeed(null);
        }}
        marketOpen={marketOpen}
        onOps={() => {
          setOpsSeed(null);
          setOpsOpen(true);
          setMarketOpen(false);
        }}
        opsOpen={opsOpen}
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
        <div className="tabbar">
          <div className="tabs">
            {tabs.map((tab) => {
              const h = hosts.find((x) => x.id === tab.hostId);
              return (
                <div
                  key={tab.key}
                  ref={(el) => {
                    if (el) tabElsRef.current.set(tab.key, el);
                    else tabElsRef.current.delete(tab.key);
                  }}
                  className={`tab session ${tab.key === activeKey ? "active" : ""}`}
                  onClick={() => {
                    closeAux();
                    setActiveKey(tab.key);
                  }}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    setTabMenu({ x: e.clientX, y: e.clientY, key: tab.key });
                  }}
                  title={`${h?.name ?? tab.hostId} · ${KIND_LABEL[tab.kind]}`}
                >
                  {kindIcon(tab.kind)}
                  <span className="tab-name">{h?.name ?? t("主机")}</span>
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
              <span>{error}</span>
              <button className="icon-btn tiny" onClick={() => setError(null)}>
                <IconClose size={13} />
              </button>
            </div>
          )}

          {opsOpen && !needUnlock && (
            <OpsView
              hosts={hosts}
              seedHosts={opsSeed}
              onToast={setToast}
              onBack={closeAux}
            />
          )}

          {marketOpen && !needUnlock && (
            <MarketView
              hosts={hosts}
              hostId={marketHost ?? activeHost?.id ?? null}
              onHostChange={setMarketHost}
              onError={setError}
              onToast={setToast}
              onBack={closeAux}
            />
          )}

          {!marketOpen && !opsOpen && !activeTab && (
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
          {tabs.map((tab) => {
              const host = hosts.find((h) => h.id === tab.hostId) ?? null;
              const active = tab.key === activeKey && !marketOpen && !opsOpen;
              const paneClass = `tab-pane${active ? "" : " hidden"}`;
              if (tab.kind === "terminal") {
                const splitId = splits[tab.key];
                return (
                  <div key={tab.key} className={paneClass}>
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
                  <div key={tab.key} className={paneClass}>
                    <FileBrowser
                      hostId={host.id}
                      protocol={host.protocol}
                      settings={settings}
                      active={active}
                      onTogglePreview={() => patchSettings({ showPreview: !settings.showPreview })}
                    />
                  </div>
                );
              }
              if (tab.kind === "vnc") {
                return (
                  <div key={tab.key} className={paneClass}>
                    <VncView hostId={host.id} onError={setError} />
                  </div>
                );
              }
              return (
                <div key={tab.key} className={paneClass}>
                  <RdpView hostId={host.id} onError={setError} />
                </div>
              );
            })}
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