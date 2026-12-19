/**
 * 终端面板。
 *
 * 数据流：xterm 按键 -> invoke ssh_write -> Rust -> SSH channel
 *         远端输出 -> tauri event -> term.write
 *
 * 注意点：
 * - 必须用 ResizeObserver 而不是 window.resize，因为侧边栏折叠时窗口尺寸不变
 * - 卸载时要 dispose，否则重连几次会漏一堆事件监听
 * - 字号/主题走"就地改 options"，不要重建终端——重建会丢掉滚动历史和订阅
 * - 输出先订阅事件、再补拉 backlog，否则登录 banner 会丢（见 shell_backlog）
 *
 * 视觉上是 Termius 那种"冷色底 + 高对比 16 色"，配 JetBrains Mono 与连字；
 * 顶栏放几个常用动作（字号、清屏、复制、粘贴），比记住 Ctrl+Shift+C 友好。
 */
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { api } from "../api";
import { copyText, readClipboard } from "../clipboard";
import type { Settings } from "../types";
import { useT } from "../i18n";
import { loadSettings } from "../theme";
import MetricsBar from "./MetricsBar";
import {
  IconCheck,
  IconClose,
  IconCopy,
  IconPaste,
  IconPlay,
  IconRefresh,
  IconSearch,
  IconTrash,
  IconSpark,
  IconColumns,
} from "./Icons";

/** 一条命中：buffer 内的绝对行号 + 列号 */
interface Hit {
  row: number;
  col: number;
}

/**
 * 内置命令片段。用户自己加的存 localStorage，key 是 `nexere.snippets`。
 * 选的都是"连上机器第一分钟就要用"的那几条，不做大而全的速查表。
 */
const BUILTIN_SNIPPETS: { name: string; cmd: string }[] = [
  { name: "系统信息", cmd: "uname -a && uptime" },
  { name: "磁盘占用", cmd: "df -h" },
  { name: "内存 TOP10", cmd: "ps aux --sort=-%mem | head -11" },
  { name: "CPU TOP10", cmd: "ps aux --sort=-%cpu | head -11" },
  { name: "监听端口", cmd: "ss -tulnp" },
  { name: "Docker 容器", cmd: "docker ps --format 'table {{.Names}}\\t{{.Image}}\\t{{.Status}}\\t{{.Ports}}'" },
  { name: "最近登录", cmd: "last -n 15" },
  { name: "看 nginx 错误", cmd: "tail -n 100 /var/log/nginx/error.log" },
];

const SNIPPET_KEY = "nexere.snippets";

function loadSnippets(): { name: string; cmd: string }[] {
  try {
    const raw = localStorage.getItem(SNIPPET_KEY);
    const own = raw ? (JSON.parse(raw) as { name: string; cmd: string }[]) : [];
    return [...BUILTIN_SNIPPETS, ...(Array.isArray(own) ? own : [])];
  } catch {
    return BUILTIN_SNIPPETS;
  }
}

interface Props {
  sessionId: string;
  /** 所属主机。实时指标与目录跟随要用它定位资源 */
  hostId?: string;
  /** 主机名，只用于审计留痕的可读描述 */
  hostName?: string;
  /** 是否拦截危险命令，由设置面板控制 */
  confirmDanger?: boolean;
  /** 会话协议：只有 SSH 终端显示系统指标，telnet/serial 不显示 */
  protocol?: string;
  fontSize: number;
  theme: Settings["theme"];
  onExit: (reason: string) => void;
  /** 请求再开一个终端分屏 */
  onSplit?: () => void;
  /** 关闭当前分屏（只在分屏里出现） */
  onCloseSplit?: () => void;
  /** 串口会话的当前波特率；只有串口会传，别的会话不显示换速入口 */
  serialBaud?: number;
  /** 串口会话里换速：不重开设备，直接改参数 */
  onSerialBaud?: (baud: number) => void;
}

/** 串口换速下拉里的候选值，覆盖工控设备常见的几档 */
const BAUD_CHOICES = [
  1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
];

/**
 * 危险命令模式。
 *
 * 只拦"一条命令就能把机器弄没"的那几类：删根、格盘、fork 炸弹、递归改权限。
 * 不做语义分析（判断不了 `./clean.sh` 里写了什么），也不试图穷举。
 */
const DANGER_PATTERNS: { re: RegExp; why: string }[] = [
  { re: /\brm\s+(-[a-zA-Z]+\s+)*\/(\s|$)/, why: "删除根目录" },
  { re: /\brm\s+-[a-zA-Z]*[rf][a-zA-Z]*\s+\/(\s|$)/, why: "递归删除根目录" },
  { re: /\bmkfs(\.\w+)?\b/, why: "格式化文件系统" },
  { re: /\bdd\b[^|]*of=\/dev\/(sd|nvme|hd|vd)/, why: "直接写入块设备" },
  { re: /:\(\)\s*\{[^}]*\}\s*;\s*:/, why: "fork 炸弹" },
  { re: /\bchmod\s+-R\s+777\s+\/(\s|$)/, why: "全盘开放写权限" },
];

/**
 * 两套 16 色。暗色偏冷（#0d1117 系），亮色用 GitHub 那套浅底深字，
 * 都保证 ANSI 红/绿/黄在白底或黑底上对比度 ≥ 4.5。
 */
const BASE_THEMES: Record<"dark" | "light", Record<string, string>> = {
  dark: {
    background: "#0d1117",
    foreground: "#c9d1d9",
    cursor: "#e2543c",
    cursorAccent: "#0d1117",
    selectionBackground: "#2b4a6f",
    selectionInactiveBackground: "#22364d",
    black: "#161b22",
    red: "#ff7b72",
    green: "#7ee787",
    yellow: "#e3b341",
    blue: "#79c0ff",
    magenta: "#d2a8ff",
    cyan: "#56d4dd",
    white: "#c9d1d9",
    brightBlack: "#6e7681",
    brightRed: "#ffa198",
    brightGreen: "#a5f3b8",
    brightYellow: "#f2cc60",
    brightBlue: "#a5d6ff",
    brightMagenta: "#e2c5ff",
    brightCyan: "#9be9f2",
    brightWhite: "#f0f6fc",
  },
  light: {
    background: "#fbfaf8",
    foreground: "#24292f",
    cursor: "#c2410c",
    cursorAccent: "#fbfaf8",
    selectionBackground: "#cfe3ff",
    selectionInactiveBackground: "#e2edf9",
    black: "#24292f",
    red: "#cf222e",
    green: "#116329",
    yellow: "#7d4e00",
    blue: "#0550ae",
    magenta: "#8250df",
    cyan: "#0a5b6b",
    white: "#6e7781",
    brightBlack: "#57606a",
    brightRed: "#a40e26",
    brightGreen: "#1a7f37",
    brightYellow: "#633c01",
    brightBlue: "#0969da",
    brightMagenta: "#6639ba",
    brightCyan: "#0f6f7d",
    brightWhite: "#8c959f",
  },
};

const THEMES: Record<Settings["theme"], Record<string, string>> = {
  ...BASE_THEMES,
  "high-contrast": {
    ...BASE_THEMES.dark,
    background: "#000000",
    foreground: "#ffffff",
    cursor: "#ffd400",
    cursorAccent: "#000000",
    selectionBackground: "#0000cc",
    selectionInactiveBackground: "#000080",
    brightBlack: "#a8a8a8",
    white: "#ffffff",
    brightWhite: "#ffffff",
  },
};

const FONT_STACK =
  '"JetBrains Mono", "SF Mono", Menlo, Consolas, "PingFang SC", monospace';

export default function TerminalView({
  sessionId,
  hostId,
  hostName,
  confirmDanger,
  protocol,
  fontSize,
  theme,
  onExit,
  onSplit,
  onCloseSplit,
  serialBaud,
  onSerialBaud,
}: Props) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const [localFont, setLocalFont] = useState(fontSize);
  /** 本地维护当前输入行，用于在回车前识别危险命令 */
  const lineRef = useRef("");
  /** 上一次被拦截的命令；再按一次回车即视为确认 */
  const pendingRef = useRef<string | null>(null);
  /** 被拦截的整段直接写入（粘贴/片段/AI 填入），确认后原样发送 */
  const dangerPayloadRef = useRef<string | null>(null);
  const confirmRef = useRef(confirmDanger ?? false);
  confirmRef.current = confirmDanger ?? false;
  const [danger, setDanger] = useState<{ line: string; why: string } | null>(null);
  /** ZMODEM 传输提示 */
  const [zev, setZev] = useState<{
    kind: string;
    name: string;
    path: string;
    bytes: number;
    message: string;
  } | null>(null);
  const [zmodemUploadBusy, setZmodemUploadBusy] = useState(false);
  /** AI 命令行助手 */
  const [aiOpen, setAiOpen] = useState(false);
  const [aiPrompt, setAiPrompt] = useState("");
  const [aiBusy, setAiBusy] = useState(false);
  const [aiOut, setAiOut] = useState<string | null>(null);
  const [aiErr, setAiErr] = useState<string | null>(null);
  const [size, setSize] = useState({ cols: 0, rows: 0 });
  const [flash, setFlash] = useState<"copy" | "paste" | null>(null);
  /** 终端右键菜单（自绘；WebView2 的原生菜单会弹出“返回/刷新/打印”，必须屏蔽） */
  const [ctx, setCtx] = useState<{ x: number; y: number } | null>(null);
  /** 自绘滚动条：Win11/WebView2 的 overlay 滚动条平时不可见，xterm 自带滚动条验收时看不到 */
  const scrollTrackRef = useRef<HTMLDivElement>(null);
  const [scrollBar, setScrollBar] = useState({ show: false, top: 0, thumb: 0 });
  // 回调放 ref：父组件每次重渲染都会生成新闭包，不能让 onExit 进终端生命周期依赖，
  // 否则每次 setState 都重建 xterm、清空滚动历史和 backlog。
  const onExitRef = useRef(onExit);
  onExitRef.current = onExit;

  // 搜索：命中列表 + 当前序号。搜索走 buffer 遍历，不引 addon-search，
  // 因为整个 addon 只为了一个 indexOf，却要多带 30KB 和一套装饰器 API。
  const [searchOpen, setSearchOpen] = useState(false);
  const [q, setQ] = useState("");
  const [hits, setHits] = useState<Hit[]>([]);
  const [hitIdx, setHitIdx] = useState(-1);
  const searchRef = useRef<HTMLInputElement>(null);

  // 片段面板
  const [snipOpen, setSnipOpen] = useState(false);
  const [snippets, setSnippets] = useState(loadSnippets);
  const [newName, setNewName] = useState("");
  const [newCmd, setNewCmd] = useState("");

  // 录制：asciinema v2 的 .cast 格式只要 header + 每行 [秒, "o", 内容]
  const [recording, setRecording] = useState(false);
  const recRef = useRef<{ start: number; rows: { t: number; d: string }[] } | null>(null);

  const syncSize = useCallback(() => {
    const term = termRef.current;
    if (!term) return;
    setSize({ cols: term.cols, rows: term.rows });
  }, []);

  /** 用与残留输入相同的方式同步本地输入行，覆盖粘贴/AI/片段 */
  const trackInput = (d: string) => {
    for (const ch of d) {
      if (ch === "\r" || ch === "\n") {
        lineRef.current = "";
        pendingRef.current = null;
      } else if (ch === "\x7f" || ch === "\b") {
        lineRef.current = lineRef.current.slice(0, -1);
      } else if (ch === "\x15" || ch === "\x03") {
        lineRef.current = "";
      } else if (ch >= " " && ch !== "\x7f") {
        lineRef.current = (lineRef.current + ch).slice(-1024);
      }
    }
  };

  const blockDanger = (line: string, why: string, payload: string | null) => {
    pendingRef.current = line;
    dangerPayloadRef.current = payload;
    setDanger({ line: line.trim(), why });
    void api.auditAppend(
      "danger",
      hostId ?? "",
      hostName ?? "",
      t("拦截危险命令（{why}）：{cmd}", { why: t(why), cmd: line.trim() }),
      false
    );
  };

  const checkTextForDanger = (text: string): { line: string; why: string } | null => {
    if (!confirmRef.current) return null;
    const parts = (lineRef.current + text).split(/\r\n|\r|\n/);
    for (const part of parts) {
      const line = part.trim();
      if (!line) continue;
      const hit = DANGER_PATTERNS.find((p) => p.re.test(line));
      if (hit) return { line, why: hit.why };
    }
    return null;
  };

  useEffect(() => {
    if (!ref.current) return;
    let disposed = false;
    const term = new Terminal({
      fontFamily: FONT_STACK,
      fontSize: localFont,
      // 1.4 比默认 1.0 松，长命令和报错堆叠时更好读，也不至于一屏只放十几行
      lineHeight: 1.4,
      letterSpacing: 0.2,
      fontWeight: "400",
      fontWeightBold: "600",
      cursorBlink: true,
      cursorStyle: "bar",
      cursorWidth: 2,
      cursorInactiveStyle: "outline",
      scrollback: 20000,
      smoothScrollDuration: 90,
      drawBoldTextInBrightColors: true,
      // 连字（-> => != >=）打开，JetBrains Mono 自带，Termius 也是这个观感
      // @ts-expect-error xterm 5.5 的 d.ts 还没收录 ligatures
      ligatures: true,
      // 亮色下把 256 色里过浅的颜色自动压暗，保证对比度（ANSI 208 那种橙在
      // 白底上本来只有 2:1，不开这个会看不清）
      minimumContrastRatio: theme === "light" ? 4.5 : 1,
      theme: THEMES[theme],
    });
    termRef.current = term;

    const fit = new FitAddon();
    fitRef.current = fit;
    term.loadAddon(fit);
    term.open(ref.current);
    // 不主动拿焦点的话，点完主机直接敲键盘是没反应的
    term.focus();

    // 终端滚动条：xterm 的 viewport 仍负责真实滚动，这里只按 scrollTop/scrollHeight
    // 画一个始终可见的 thumb；Windows 的 overlay 滚动条不悬停时是隐藏的。
    const viewport = () => ref.current?.querySelector<HTMLElement>(".xterm-viewport") ?? null;
    const syncScroll = () => {
      const vp = viewport();
      const track = scrollTrackRef.current;
      const sh = vp?.scrollHeight ?? 0;
      const ch = vp?.clientHeight ?? 0;
      const trackH = track?.clientHeight ?? 0;
      if (!vp || !track || sh <= ch + 2 || trackH <= 0) {
        setScrollBar((s) => (s.show ? { show: false, top: 0, thumb: 0 } : s));
        return;
      }
      const thumb = Math.max(26, Math.min(trackH, (trackH * ch) / sh));
      const top = ((trackH - thumb) * vp.scrollTop) / Math.max(1, sh - ch);
      setScrollBar((s) =>
        s.show && Math.abs(s.top - top) < 0.5 && Math.abs(s.thumb - thumb) < 0.5
          ? s
          : { show: true, top, thumb }
      );
    };
    const onViewportScroll = () => syncScroll();
    viewport()?.addEventListener("scroll", onViewportScroll, { passive: true });
    const writeDisp = term.onWriteParsed(() => syncScroll());
    const scrollDisp = term.onScroll(() => syncScroll());

    // 首次 fit 要在下一帧，否则容器还没拿到宽高
    requestAnimationFrame(() => {
      try {
        fit.fit();
        syncSize();
        if (!disposed) api.resize(sessionId, term.cols, term.rows).catch(() => {});
        syncScroll();
      } catch {
        /* 容器还没布局好，忽略 */
      }
    });

    const dataSub = term.onData((d) => {
      // 逐段判断危险命令：只有回车才需要拦，其余字节照常前进
      if (d === "\r" && confirmRef.current) {
        const line = lineRef.current;
        const hit = DANGER_PATTERNS.find((p) => p.re.test(line.trim()));
        if (hit) {
          if (pendingRef.current === line) {
            // 第二次回车：用户确认过了
            pendingRef.current = null;
            dangerPayloadRef.current = null;
            lineRef.current = "";
            setDanger(null);
            api.write(sessionId, "\r").catch(() => {});
            return;
          }
          blockDanger(line, hit.why, null);
          return;
        }
      }
      if (d === "\r" || d === "\n") {
        lineRef.current = "";
        pendingRef.current = null;
      } else if (d === "\x7f") {
        lineRef.current = lineRef.current.slice(0, -1);
      } else if (d === "\x15" || d === "\x03") {
        lineRef.current = "";
      } else if (!d.startsWith("\x1b")) {
        lineRef.current = (lineRef.current + d).slice(-1024);
      }
      api.write(sessionId, d).catch((e) => {
        term.writeln(`\r\n\x1b[31m${t("写入失败：{e}", { e: String(e) })}\x1b[0m`);
      });
    });

    // 终端里的 URL 可以直接点。Tauri 里没有 window.open 的语义，
    // 交给 opener 插件；打不开就退化成"复制链接"，至少不让用户手抄。
    const linkProv = term.registerLinkProvider({
      provideLinks(y, cb) {
        const line = term.buffer.active.getLine(y - 1)?.translateToString(true);
        if (!line) return cb(undefined);
        const re = /(?:https?:\/\/|ftp:\/\/)[^\s"'`<>)\]]+/g;
        const links = [] as {
          range: { start: { x: number; y: number }; end: { x: number; y: number } };
          text: string;
          activate: (e: MouseEvent, text: string) => void;
        }[];
        let m: RegExpExecArray | null;
        while ((m = re.exec(line))) {
          links.push({
            range: {
              start: { x: m.index + 1, y },
              end: { x: m.index + m[0].length, y },
            },
            text: m[0],
            activate: (_e, text) => {
              void openExternal(text);
            },
          });
        }
        cb(links.length ? links : undefined);
      },
    });

    let unData: (() => void) | undefined;
    let unExit: (() => void) | undefined;
    let unZmodem: (() => void) | undefined;

    // 先把事件订阅上，再补拉订阅之前的输出；
    // 顺序反过来的话中间那段会既不在事件里也不在 backlog 里
    api.onData(sessionId, (chunk) => {
      if (disposed) return;
      // OSC 7：shell 上报当前工作目录（iTerm2 / 现代 bash 都会发）
      const osc = /\x1b\]7;file:\/\/[^/\x07\x1b]*([^\x07\x1b]*)(?:\x07|\x1b\\)/g;
      let om: RegExpExecArray | null;
      while ((om = osc.exec(chunk))) {
        let p = om[1] || "/";
        try {
          p = decodeURIComponent(p);
        } catch {
          /* 非法百分号编码：保留原文，不打断终端输出 */
        }
        if (p) {
          window.dispatchEvent(
            new CustomEvent("nexere:cwd", { detail: { hostId, path: p } })
          );
        }
      }
      term.write(chunk);
      // 录制期间把每段输出连同时刻记下来，最后拼成 .cast
      const rec = recRef.current;
      if (rec) rec.rows.push({ t: (performance.now() - rec.start) / 1000, d: chunk });
    }).then((un) => {
      if (disposed) {
        un();
        return;
      }
      unData = un;
      void api
        .shellBacklog(sessionId)
        .then((early) => {
          if (!disposed && early) term.write(early);
        })
        .catch(() => {});
    });
    api
      .onExit(sessionId, (reason) =>
        onExitRef.current(typeof reason === "string" && reason ? reason : t("连接已断开"))
      )
      .then((un) => {
        if (disposed) un();
        else unExit = un;
      });
    api
      .onZmodem(sessionId, (e) => {
        if (disposed) return;
        setZev(e);
        if (e.kind === "done" || e.kind === "sent") setTimeout(() => setZev(null), 9000);
        if (e.kind === "upload") setTimeout(() => setZev(null), 30000);
        if (e.kind === "error") setTimeout(() => setZev(null), 12000);
      })
      .then((un) => {
        if (disposed) un();
        else unZmodem = un;
      });

    const ro = new ResizeObserver(() => {
      const { cols, rows } = term;
      try {
        fit.fit();
      } catch {
        return;
      }
      if (term.cols !== cols || term.rows !== rows) {
        syncSize();
        api.resize(sessionId, term.cols, term.rows).catch(() => {});
      }
      requestAnimationFrame(syncScroll);
    });
    ro.observe(ref.current);

    return () => {
      disposed = true;
      ro.disconnect();
      viewport()?.removeEventListener("scroll", onViewportScroll);
      writeDisp.dispose();
      scrollDisp.dispose();
      dataSub.dispose();
      linkProv.dispose();
      unData?.();
      unExit?.();
      unZmodem?.();
      term.dispose();
      termRef.current = null;
    };
    // fontSize / theme 不在这里依赖：改它们只更新 options，不重建终端；
    // onExit 走 ref，切标签/父组件重渲染不会重建终端。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionId]);

  // 设置里的字号变化时，终端也跟随（用户仍可用 A-/A+ 临时微调）
  useEffect(() => {
    setLocalFont(fontSize);
  }, [fontSize]);

  // 字号变化：改 options 后必须重新 fit，否则列数不对
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.fontSize = localFont;
    requestAnimationFrame(() => {
      try {
        fitRef.current?.fit();
        syncSize();
        api.resize(sessionId, term.cols, term.rows).catch(() => {});
      } catch {
        /* ignore */
      }
    });
  }, [localFont, sessionId, syncSize]);

  // 主题变化：只换配色
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.theme = THEMES[theme];
    term.options.minimumContrastRatio = theme === "light" ? 4.5 : 1;
  }, [theme]);

  const doCopy = async () => {
    const term = termRef.current;
    const sel = term?.getSelection() ?? "";
    if (!sel) {
      term?.focus();
      return;
    }
    try {
      await copyText(sel);
      setFlash("copy");
      setTimeout(() => setFlash(null), 1100);
      term?.clearSelection();
    } catch (e: any) {
      setHint(t("复制失败：{e}", { e: String(e?.message ?? e) }));
      setTimeout(() => setHint(""), 2600);
    }
  };

  const doPaste = async () => {
    try {
      const text = await readClipboard();
      if (!text) {
        setHint(t("剪贴板为空"));
        setTimeout(() => setHint(""), 2200);
        termRef.current?.focus();
        return;
      }
      const hit = checkTextForDanger(text);
      if (hit) {
        blockDanger(hit.line, hit.why, text);
        termRef.current?.focus();
        return;
      }
      trackInput(text);
      await api.write(sessionId, text);
      setFlash("paste");
      setTimeout(() => setFlash(null), 1100);
    } catch (e: any) {
      setHint(
        t("粘贴失败：{e}", {
          e: String(e?.message ?? e) || t("无法读取系统剪贴板"),
        })
      );
      setTimeout(() => setHint(""), 3200);
    }
    termRef.current?.focus();
  };

  const doClear = () => {
    termRef.current?.clear();
    termRef.current?.focus();
  };

  // ---------------------------------------------------------------- 搜索

  /** 把命中项标出来并滚到可视区中间；`len` 是关键词长度，用来定选区宽度 */
  const jump = useCallback((list: Hit[], i: number, len: number) => {
    const term = termRef.current;
    if (!term || list.length === 0) return;
    const n = ((i % list.length) + list.length) % list.length;
    const h = list[n];
    term.scrollToLine(Math.max(0, h.row - Math.floor(term.rows / 2)));
    term.select(h.col, h.row, Math.max(1, len));
    setHitIdx(n);
  }, []);

  const runSearch = useCallback(
    (query: string, from = 0) => {
      const term = termRef.current;
      if (!term) return;
      const needle = query.toLowerCase();
      const found: Hit[] = [];
      if (needle) {
        const buf = term.buffer.active;
        for (let y = 0; y < buf.length; y++) {
          const line = buf.getLine(y)?.translateToString(true) ?? "";
          const low = line.toLowerCase();
          if (!low) continue;
          let idx = low.indexOf(needle);
          while (idx >= 0) {
            found.push({ row: y, col: idx });
            idx = low.indexOf(needle, idx + needle.length);
          }
        }
      }
      setHits(found);
      if (found.length) jump(found, from, query.length);
      else setHitIdx(-1);
    },
    [jump]
  );

  // Ctrl+F 打开搜索；只在焦点确实在终端里时接管，避免影响别的输入框
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        const wrap = ref.current;
        if (!wrap || !wrap.contains(document.activeElement)) return;
        e.preventDefault();
        setSearchOpen(true);
        setTimeout(() => searchRef.current?.focus(), 0);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  // ---------------------------------------------------------------- 片段

  const sendSnippet = (cmd: string) => {
    const full = lineRef.current + cmd;
    const hit = confirmRef.current
      ? DANGER_PATTERNS.find((p) => p.re.test(full.trim()))
      : undefined;
    if (hit) {
      // 片段带回车直接执行，必须先拦下整段，确认后原样发送
      blockDanger(full, hit.why, cmd + "\r");
      setSnipOpen(false);
      termRef.current?.focus();
      return;
    }
    lineRef.current = "";
    api.write(sessionId, cmd + "\r").catch(() => {});
    setSnipOpen(false);
    termRef.current?.focus();
  };

  const saveSnippet = () => {
    const name = newName.trim();
    const cmd = newCmd.trim();
    if (!name || !cmd) return;
    let own: { name: string; cmd: string }[] = [];
    try {
      own = JSON.parse(localStorage.getItem(SNIPPET_KEY) ?? "[]");
      if (!Array.isArray(own)) own = [];
    } catch {
      own = [];
    }
    own.push({ name, cmd });
    localStorage.setItem(SNIPPET_KEY, JSON.stringify(own));
    setSnippets(loadSnippets());
    setNewName("");
    setNewCmd("");
  };

  // ---------------------------------------------------------------- 录制

  const [hint, setHint] = useState("");

  const toggleRec = async () => {
    if (!recording) {
      recRef.current = { start: performance.now(), rows: [] };
      setRecording(true);
      setHint(t("开始录制，再次点击保存为 .cast"));
      setTimeout(() => setHint(""), 2400);
      return;
    }

    const rec = recRef.current;
    recRef.current = null;
    setRecording(false);
    if (!rec) return;

    const term = termRef.current;
    const header = JSON.stringify({
      version: 2,
      width: term?.cols ?? 80,
      height: term?.rows ?? 24,
      timestamp: Math.floor(Date.now() / 1000),
      env: { TERM: "xterm-256color", SHELL: "/bin/bash" },
    });
    const body = rec.rows
      .map((r) => JSON.stringify([Number(r.t.toFixed(3)), "o", r.d]))
      .join("\n");
    const path = `~/nexere-session-${new Date()
      .toISOString()
      .replace(/[:.]/g, "-")}.cast`;
    try {
      await api.localSaveText(path, `${header}\n${body}\n`);
      setHint(t("已保存到 {p}，可用 asciinema play 回放", { p: path }));
    } catch (e: any) {
      setHint(t("保存失败：{e}", { e: String(e?.message ?? e) }));
    }
    setTimeout(() => setHint(""), 4200);
  };

  // ---------------------------------------------------------------- 自绘滚动条
  const getViewport = () =>
    ref.current?.querySelector<HTMLElement>(".xterm-viewport") ?? null;

  const onScrollTrackDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.target !== e.currentTarget) return;
    const vp = getViewport();
    const track = scrollTrackRef.current;
    if (!vp || !track) return;
    const rect = track.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (e.clientY - rect.top) / rect.height));
    vp.scrollTop = ratio * (vp.scrollHeight - vp.clientHeight);
  };

  const onScrollThumbDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    const vp = getViewport();
    const track = scrollTrackRef.current;
    if (!vp || !track) return;
    const startY = e.clientY;
    const startTop = vp.scrollTop;
    const max = vp.scrollHeight - vp.clientHeight;
    const trackH = track.clientHeight || 1;
    const thumbH = e.currentTarget.getBoundingClientRect().height || 1;
    const movable = Math.max(1, trackH - thumbH);
    const move = (ev: PointerEvent) => {
      vp.scrollTop = Math.min(max, Math.max(0, startTop + ((ev.clientY - startY) / movable) * max));
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  useEffect(() => {
    if (!ctx) return;
    const close = (e: MouseEvent) => {
      if (!(e.target as Element | null)?.closest?.(".ctx-menu")) setCtx(null);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setCtx(null);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [ctx]);

  const openCtx = (e: ReactMouseEvent) => {
    const el = e.target as Element | null;
    // 顶栏是按钮区，不给菜单；其余终端区域用自绘菜单替代 WebView2 原生菜单
    if (el?.closest(".term-bar")) return;
    e.preventDefault();
    e.stopPropagation();
    setCtx({
      x: Math.min(e.clientX, Math.max(8, window.innerWidth - 210)),
      y: Math.min(e.clientY, Math.max(8, window.innerHeight - 270)),
    });
  };

  return (
    <div className="term-pane" onContextMenu={openCtx}>
      <div className="term-bar">
        <span className="term-dot" />
        <span className="term-state">{t("已连接")}</span>
        <span className="term-dims mono">
          {size.cols}×{size.rows}
        </span>
        {hostId && (!protocol || protocol === "ssh") && (
          <MetricsBar hostId={hostId} enabled={!protocol || protocol === "ssh"} />
        )}
        {serialBaud !== undefined && onSerialBaud && (
          <select
            className="term-baud mono"
            title={t("波特率（切换不需要重开设备）")}
            value={serialBaud}
            onChange={(e) => onSerialBaud(Number(e.target.value))}
          >
            {BAUD_CHOICES.includes(serialBaud) ? null : (
              <option value={serialBaud}>{serialBaud}</option>
            )}
            {BAUD_CHOICES.map((b) => (
              <option key={b} value={b}>
                {b}
              </option>
            ))}
          </select>
        )}
        <div className="spacer" />
        {onSplit && (
          <button className="icon-btn tiny" title={t("左右分屏")} onClick={onSplit}>
            <IconColumns size={13} />
          </button>
        )}
        {onCloseSplit && (
          <button
            className="icon-btn tiny"
            title={t("关闭分屏")}
            onClick={onCloseSplit}
          >
            <IconClose size={13} />
          </button>
        )}
        <button
          className={`icon-btn tiny${aiOpen ? " on" : ""}`}
          title={t("AI 命令助手：用中文描述需求，生成命令后由你决定是否执行")}
          onClick={() => setAiOpen((v) => !v)}
        >
          <IconSpark size={13} />
        </button>
        <button
          className={`icon-btn tiny${searchOpen ? " on" : ""}`}
          title={t("搜索（Ctrl+F）")}
          onClick={() => {
            setSearchOpen((v) => !v);
            setTimeout(() => searchRef.current?.focus(), 0);
          }}
        >
          <IconSearch size={13} />
        </button>
        <button
          className={`icon-btn tiny${snipOpen ? " on" : ""}`}
          title={t("命令片段")}
          onClick={() => setSnipOpen((v) => !v)}
        >
          <IconPlay size={13} />
        </button>
        <button
          className={`icon-btn tiny${recording ? " rec" : ""}`}
          title={recording ? t("停止录制并保存") : t("录制会话（asciinema .cast）")}
          onClick={toggleRec}
        >
          <span className="rec-dot" />
        </button>
        <button
          className="icon-btn tiny"
          title={t("缩小字号")}
          onClick={() => setLocalFont((f) => Math.max(9, f - 1))}
        >
          <span className="mono font-step">A-</span>
        </button>
        <button
          className="icon-btn tiny"
          title={t("放大字号")}
          onClick={() => setLocalFont((f) => Math.min(24, f + 1))}
        >
          <span className="mono font-step">A+</span>
        </button>
        <button className="icon-btn tiny" title={t("复制选中")} onClick={doCopy}>
          {flash === "copy" ? <IconCheck size={13} /> : <IconCopy size={13} />}
        </button>
        <button className="icon-btn tiny" title={t("粘贴")} onClick={doPaste}>
          {flash === "paste" ? <IconCheck size={13} /> : <IconPaste size={13} />}
        </button>
        <button className="icon-btn tiny" title={t("清屏")} onClick={doClear}>
          <IconTrash size={13} />
        </button>
        <button
          className="icon-btn tiny"
          title={t("回到最新输出")}
          onClick={() => termRef.current?.scrollToBottom()}
        >
          <IconRefresh size={13} />
        </button>
      </div>
      <div className="term-wrap" ref={ref} />
      <div
        className={`term-scroll${scrollBar.show ? "" : " hidden"}`}
        ref={scrollTrackRef}
        onPointerDown={onScrollTrackDown}
        aria-hidden="true"
      >
        <div
          className="term-scroll-thumb"
          style={{ top: scrollBar.top, height: scrollBar.thumb }}
          onPointerDown={onScrollThumbDown}
        />
      </div>

      {danger && (
        <div className="term-danger">
          <span>
            {t("该命令被判为危险操作（{why}）：", { why: t(danger.why) })}
            <code>{danger.line}</code>
          </span>
          <div className="spacer" />
          <button
            className="btn small danger"
            onClick={() => {
              // 清掉本地未提交的一行，免得它和确认后的回车拼在一起执行两次
              api.write(sessionId, "\x15").catch(() => {});
              lineRef.current = "";
              pendingRef.current = null;
              dangerPayloadRef.current = null;
              setDanger(null);
            }}
          >
            {t("取消")}
          </button>
          <button
            className="btn small primary"
            onClick={() => {
              const payload = dangerPayloadRef.current;
              if (payload) {
                // 粘贴/片段被整段拦下时，确认后原样发送；末尾没有换行就补一个回车
                const data = /[\r\n]$/.test(payload) ? payload : payload + "\r";
                api.write(sessionId, data).catch(() => {});
              } else {
                api.write(sessionId, "\r").catch(() => {});
              }
              lineRef.current = "";
              pendingRef.current = null;
              dangerPayloadRef.current = null;
              setDanger(null);
            }}
          >
            {t("确认执行")}
          </button>
        </div>
      )}

      {zev && (
        <div className={`term-zmodem ${zev.kind}`}>
          {zev.kind === "begin" && t("检测到 ZMODEM 传输，正在协商…")}
          {zev.kind === "start" &&
            t("正在接收 {name}（{size}）", {
              name: zev.name,
              size: zev.bytes ? `${(zev.bytes / 1024).toFixed(0)} KB` : t("未知大小"),
            })}
          {zev.kind === "done" &&
            t("已保存 {name}（{size}）到 {path}", {
              name: zev.name,
              size: `${(zev.bytes / 1024).toFixed(0)} KB`,
              path: zev.path,
            })}
          {zev.kind === "upload" && (
            <>
              {t("对端正在等待接收文件（rz）")}
              <button
                className="zmodem-act"
                data-testid="zmodem-upload"
                disabled={zmodemUploadBusy}
                onClick={() => {
                  setZmodemUploadBusy(true);
                  api
                    .zmodemUploadPick(sessionId)
                    .catch((e) =>
                      setZev({
                        kind: "error",
                        name: "",
                        path: "",
                        bytes: 0,
                        message: String(e),
                      })
                    )
                    .finally(() => setZmodemUploadBusy(false));
                }}
              >
                {t("选择要发送的文件")}
              </button>
            </>
          )}
          {zev.kind === "sending" &&
            t("正在发送 {name}（{size}）", {
              name: zev.name,
              size: `${(zev.bytes / 1024).toFixed(0)} KB`,
            })}
          {zev.kind === "sent" &&
            t("已发送 {name}（{size}）", {
              name: zev.name,
              size: `${(zev.bytes / 1024).toFixed(0)} KB`,
            })}
          {zev.kind === "error" && t("ZMODEM 传输失败：{m}", { m: zev.message })}
          <button className="zmodem-x" onClick={() => setZev(null)}>
            ×
          </button>
        </div>
      )}

      {aiOpen && (
        <div className="term-ai">
          <div className="term-ai-head">
            <IconSpark size={14} />
            <span>{t("AI 命令助手")}</span>
            <div className="spacer" />
            <button className="btn small" onClick={() => setAiOpen(false)}>
              {t("关闭")}
            </button>
          </div>
          <div className="term-ai-body">
            <input
              autoFocus
              value={aiPrompt}
              placeholder={t("例如：查看占用 80 端口的进程并输出 PID")}
              onChange={(e) => setAiPrompt(e.target.value)}
              onKeyDown={async (e) => {
                if (e.key === "Escape") setAiOpen(false);
                if (e.key !== "Enter" || !aiPrompt.trim()) return;
                setAiBusy(true);
                setAiErr(null);
                setAiOut(null);
                try {
                  const st = loadSettings();
                  const key = await api.secretGet("aiKey");
                  const cmd = await api.aiSuggest({
                    baseUrl: st.aiBaseUrl || "",
                    model: st.aiModel || "",
                    apiKey: key,
                    prompt: aiPrompt.trim(),
                    shell: "bash",
                  });
                  setAiOut(cmd);
                } catch (err) {
                  setAiErr(String(err));
                } finally {
                  setAiBusy(false);
                }
              }}
            />
            <button
              className="btn small"
              disabled={aiBusy || !aiPrompt.trim()}
              onClick={async () => {
                setAiBusy(true);
                setAiErr(null);
                setAiOut(null);
                try {
                  const st = loadSettings();
                  const key = await api.secretGet("aiKey");
                  const cmd = await api.aiSuggest({
                    baseUrl: st.aiBaseUrl || "",
                    model: st.aiModel || "",
                    apiKey: key,
                    prompt: aiPrompt.trim(),
                    shell: "bash",
                  });
                  setAiOut(cmd);
                } catch (err) {
                  setAiErr(String(err));
                } finally {
                  setAiBusy(false);
                }
              }}
            >
              {aiBusy ? t("生成中…") : t("生成")}
            </button>
          </div>
          {aiErr && <div className="pro-error">{aiErr}</div>}
          {aiOut && (
            <div className="term-ai-out">
              <code>{aiOut}</code>
              <button
                className="btn small"
                onClick={() => {
                  // 只填进终端，不回车：执行与否由用户按回车决定
                  trackInput(aiOut);
                  api.write(sessionId, aiOut).catch(() => {});
                  setAiOpen(false);
                }}
              >
                {t("填入终端")}
              </button>
            </div>
          )}
          {!aiOut && !aiErr && (
            <div className="term-ai-tip">
              {t("在设置 → AI 命令行助手 中填写接口地址与密钥后可用")}
            </div>
          )}
        </div>
      )}

      {searchOpen && (
        <div className="term-search">
          <IconSearch size={12} />
          <input
            ref={searchRef}
            value={q}
            placeholder={t("在当前回滚缓冲里搜索")}
            onChange={(e) => {
              setQ(e.target.value);
              runSearch(e.target.value, 0);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                jump(hits, hitIdx + (e.shiftKey ? -1 : 1), q.length);
              } else if (e.key === "Escape") {
                e.preventDefault();
                setSearchOpen(false);
                termRef.current?.focus();
              }
            }}
          />
          <span className="term-search-count">
            {hits.length === 0 ? "0/0" : `${hitIdx + 1}/${hits.length}`}
          </span>
          <button
            className="icon-btn tiny"
            title={t("上一个")}
            onClick={() => jump(hits, hitIdx - 1, q.length)}
          >
            ↑
          </button>
          <button
            className="icon-btn tiny"
            title={t("下一个")}
            onClick={() => jump(hits, hitIdx + 1, q.length)}
          >
            ↓
          </button>
          <button
            className="icon-btn tiny"
            title={t("关闭")}
            onClick={() => {
              setSearchOpen(false);
              termRef.current?.focus();
            }}
          >
            <IconClose size={12} />
          </button>
        </div>
      )}

      {snipOpen && (
        <div className="term-snips">
          <div className="snips-head">
            <span>{t("命令片段")}</span>
            <span className="dim">{t("点一下直接发送")}</span>
          </div>
          <div className="snips-list">
            {snippets.map((s, i) => (
              <button key={`${s.name}-${i}`} className="snip" onClick={() => sendSnippet(s.cmd)}>
                <b>{t(s.name)}</b>
                <code>{s.cmd}</code>
              </button>
            ))}
          </div>
          <div className="snips-add">
            <input
              className="input"
              placeholder={t("名称")}
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
            />
            <input
              className="input"
              placeholder={t("命令")}
              value={newCmd}
              onChange={(e) => setNewCmd(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") saveSnippet();
              }}
            />
            <button className="btn tiny" onClick={saveSnippet}>
              {t("添加")}
            </button>
          </div>
        </div>
      )}

      {ctx && (
        <div
          className="ctx-menu wide"
          style={{ left: ctx.x, top: ctx.y }}
          onContextMenu={(e) => e.preventDefault()}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <button
            className="ctx-item"
            disabled={!termRef.current?.hasSelection()}
            onClick={() => {
              setCtx(null);
              void doCopy();
            }}
          >
            {t("复制")}
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              setCtx(null);
              void doPaste();
            }}
          >
            {t("粘贴")}
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              setCtx(null);
              termRef.current?.selectAll();
            }}
          >
            {t("全选")}
          </button>
          <div className="ctx-sep" />
          <button
            className="ctx-item"
            onClick={() => {
              setCtx(null);
              doClear();
            }}
          >
            {t("清屏")}
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              setCtx(null);
              setSearchOpen(true);
              setTimeout(() => searchRef.current?.focus(), 0);
            }}
          >
            {t("搜索")}
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              setCtx(null);
              termRef.current?.scrollToBottom();
            }}
          >
            {t("回到最新输出")}
          </button>
        </div>
      )}

      {hint && <div className="term-hint">{hint}</div>}
    </div>
  );
}

/** 在系统浏览器里打开链接；失败就退化成复制 */
async function openExternal(url: string) {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("plugin:opener|open_url", { url, with: null });
  } catch {
    try {
      await copyText(url);
    } catch {
      /* 都不行就算了 */
    }
  }
}