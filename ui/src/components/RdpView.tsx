/**
 * 原生 RDP 远程桌面。
 *
 * 和前端的 VNC 视图不同，这里没有 PNG 编解码：
 * 后端（`nexere-rdp`）直接把解码后的 RGBA 脏矩形送过来，
 * 前端的活儿只有三件——`putImageData` 贴图、把鼠标键盘翻译成输入、按容器缩放。
 *
 * 帧传输是"事件通知 + 命令拉取"：
 * 后端 emit `rdp://dirty` 只说"有新画面"，真正几 MB 的像素走
 * `rdp_take_frame` 的二进制返回，避免 Tauri 的 JSON 序列化把内存打爆。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { api, IS_MOCK } from "../api";
import type { RdpMonitor } from "../types";
import { armClipboardClear } from "../clipboard";
import { t } from "../i18n";
import { IconAlert, IconClipboard, IconExpand, IconKeyboard, IconPower } from "./Icons";

interface Props {
  hostId: string;
  onError: (msg: string) => void;
}

type Mode = "fit" | "actual";

/**
 * 连接状态与界面语言解耦：state 里只存"发生了什么"，渲染时再按当前语言翻译，
 * 这样切语言后"正在连接/已断开/证书中止"等已有状态立刻跟着变。
 * `raw` 只用于后端通知与错误原文（后端目前只发中文，前端无法可靠翻译）。
 */
type Status =
  | { kind: "connecting" }
  | { kind: "empty" }
  | { kind: "raw"; text: string }
  | { kind: "disconnected"; reason: string }
  | { kind: "certAborted" }
  | { kind: "cancelled" }
  | { kind: "closedByUser" };

// 与后端 rdp_open 的钳制范围保持一致（640..3840 × 480..2160）；宽度按后端要求取偶数
const clampW = (w: number) => {
  const n = Number.isFinite(w) ? Math.round(w) : 1600;
  return Math.min(3840, Math.max(640, n & ~1));
};
const clampH = (h: number) => {
  const n = Number.isFinite(h) ? Math.round(h) : 900;
  return Math.min(2160, Math.max(480, n));
};
const parseRes = (mode: string): { w: number; h: number } => {
  const [w, h] = mode.split("x").map(Number);
  return { w: clampW(w), h: clampH(h) };
};

type LayoutMode = "single" | "dual-h" | "dual-v" | "triple-h";

const layoutCount = (mode: LayoutMode) => (mode === "single" ? 1 : mode === "triple-h" ? 3 : 2);

/** 根据布局模式与分辨率选项生成显示器列表（第一块为主屏，坐标从 0,0 起）。 */
const layoutMonitors = (mode: LayoutMode, resMode: string, extra?: { w: number; h: number }): RdpMonitor[] => {
  const n = layoutCount(mode);
  let w: number;
  let h: number;
  if (resMode !== "follow") {
    const size = parseRes(resMode);
    w = size.w;
    h = size.h;
  } else if (extra) {
    w = extra.w;
    h = extra.h;
  } else {
    w = 1600;
    h = 900;
  }
  // 固定分辨率：每块屏都是所选分辨率；跟随窗口：把窗口总尺寸切给各屏
  if (resMode === "follow") {
    if (mode === "dual-h") w = clampW(w / 2);
    if (mode === "triple-h") w = clampW(w / 3);
    if (mode === "dual-v") h = clampH(h / 2);
  }
  const monitors: RdpMonitor[] = [];
  for (let i = 0; i < n; i++) {
    const horizontal = mode === "dual-h" || mode === "triple-h";
    monitors.push({
      width: w,
      height: h,
      left: horizontal ? w * i : 0,
      top: horizontal ? 0 : h * i,
      primary: i === 0,
    });
  }
  return monitors;
};

const monitorsTotal = (monitors: RdpMonitor[]): { w: number; h: number } => {
  let maxX = 0;
  let maxY = 0;
  for (const m of monitors) {
    maxX = Math.max(maxX, m.left + m.width);
    maxY = Math.max(maxY, m.top + m.height);
  }
  return { w: maxX, h: maxY };
};

export default function RdpView({ hostId, onError }: Props) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const trustBtnRef = useRef<HTMLButtonElement | null>(null);
  const idRef = useRef<number>(0);
  // 是否已收到 ready：输入/滚轮/缩放都以它为准，避免把事件发给未就绪或已断开的会话
  const readyRef = useRef(false);
  const [ready, setReady] = useState(false);
  const [dims, setDims] = useState({ w: 1600, h: 900 });
  const dimsRef = useRef({ w: 1600, h: 900 });
  const [status, setStatus] = useState<Status>({ kind: "connecting" });
  const [mode, setMode] = useState<Mode>("fit");
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [fingerprint, setFingerprint] = useState<string>("");
  // 远端剪贴板落到本机时的浮层提示（只显示规模/类型，不显示内容）
  // null = 不显示；>0 = 文本字符数；0 = 图片
  const [clipToast, setClipToast] = useState<number | null>(null);
  const clipTimer = useRef<number | undefined>(undefined);
  // 重连序号：断开后点"重新连接"时 +1，整个会话 effect 重建
  const [generation, setGeneration] = useState(0);
  // 证书指纹变化时展示确认弹窗；此时连接已在发送凭据前中止
  const [cert, setCert] = useState<{ expected: string; actual: string } | null>(null);
  const [certBusy, setCertBusy] = useState(false);
  // 同步防重入：setState 要等下次渲染才生效，双击/回车连发时只有 ref 拦得住
  const certBusyRef = useRef(false);
  const [certError, setCertError] = useState("");
  // 主动断开/连接失败/远端退出后显示"重新连接"，与"正在连接…"区分
  const [disconnected, setDisconnected] = useState(false);
  const intentionalRef = useRef(false);
  const sessionRef = useRef<{ id: number; early: Map<string, { kind: string; sid: number; data: any }> } | null>(null);
  // 回调放 ref：父组件重渲染或传内联箭头函数时不能重建整条 RDP 会话
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  // 远端剪贴板落地提示：2.2 秒后自动消失
  const flashClipboard = useCallback((chars: number) => {
    setClipToast(chars);
    window.clearTimeout(clipTimer.current);
    clipTimer.current = window.setTimeout(() => setClipToast(null), 2200);
  }, []);
  // 断开/重连/卸载时立刻收掉剪贴板提示，避免旧会话的提示挂在新会话上
  const clearClipToast = useCallback(() => {
    window.clearTimeout(clipTimer.current);
    setClipToast(null);
  }, []);
  // 容器尺寸：fit 模式下用它算等比缩放，避免依赖 object-fit（不同 WebView 表现不一致）
  const [box, setBox] = useState({ w: 0, h: 0 });
  // 当前设备像素比；跨显示器拖动/系统缩放变化时更新，用于跟随分辨率与 1:1 显示尺寸
  const [dpr, setDpr] = useState(() => (typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1));
  // 远端桌面分辨率：固定值或跟随窗口
  const [resMode, setResMode] = useState("1600x900");
  const resModeRef = useRef(resMode);
  resModeRef.current = resMode;
  // 多显示器布局：单屏 / 双屏左右 / 双屏上下 / 三屏左右
  const [layoutMode, setLayoutMode] = useState<LayoutMode>("single");
  const layoutModeRef = useRef(layoutMode);
  layoutModeRef.current = layoutMode;
  // 连接还没就绪时选了分辨率：先记下，ready 后补发一次
  const pendingResRef = useRef<{ w: number; h: number } | null>(null);
  // 本次会话是否已经推送过多屏布局（避免服务端每次 Ready 触发重复发送）
  const layoutPushedRef = useRef(false);
  const resTimer = useRef<number | undefined>(undefined);

  const applyResize = useCallback((w: number, h: number) => {
    const id = idRef.current;
    if (!id || !readyRef.current) return;
    // 范围/偶数对齐与 rdp_open 保持一致，避免服务端直接拒
    api.rdpResize(id, clampW(w), clampH(h)).catch(() => {});
  }, []);

  /** 当前应使用的显示器布局与合并桌面尺寸（固定值取选项；跟随时用可见容器 × DPR） */
  const currentLayout = useCallback((): { monitors: RdpMonitor[]; total: { w: number; h: number } } => {
    const mode = layoutModeRef.current;
    const m = resModeRef.current;
    let monitors: RdpMonitor[];
    if (m !== "follow") {
      monitors = layoutMonitors(mode, m);
    } else {
      const el = stageRef.current;
      const dpr = window.devicePixelRatio || 1;
      const cw = el?.clientWidth || 0;
      const ch = el?.clientHeight || 0;
      // 标签页隐藏 / 窗口最小化时是 0×0：先退回 1600×900，等可见后由 ResizeObserver 校正
      const base = cw > 0 && ch > 0 ? { w: clampW(cw * dpr), h: clampH(ch * dpr) } : { w: 1600, h: 900 };
      monitors = layoutMonitors(mode, m, base);
    }
    return { monitors, total: monitorsTotal(monitors) };
  }, []);
  /** 当前应使用的远端合并分辨率 */
  const currentTarget = useCallback((): { w: number; h: number } => currentLayout().total, [currentLayout]);

  /** 把键盘焦点交给画布（只在画布可见、页面可见时） */
  const focusCanvas = useCallback(() => {
    const el = canvasRef.current;
    const stage = stageRef.current;
    if (!el || !stage || stage.clientWidth <= 0 || stage.clientHeight <= 0 || document.hidden) return;
    try {
      el.focus({ preventScroll: true });
    } catch {
      el.focus();
    }
  }, []);

  // 跟随时窗口一变就请求远端改分辨率，800ms 防抖避免拖动窗口期间狂发
  useEffect(() => {
    if (resMode !== "follow" || !ready) return;
    const el = stageRef.current;
    if (!el) return;

    const schedule = () => {
      window.clearTimeout(resTimer.current);
      // 标签页隐藏 / 窗口最小化时容器是 0×0，绝不能把 0 当分辨率发给后端
      if (!el.isConnected || el.clientWidth <= 0 || el.clientHeight <= 0) return;
      resTimer.current = window.setTimeout(() => {
        if (!el.isConnected || el.clientWidth <= 0 || el.clientHeight <= 0) return;
        const layout = currentLayout();
        const target = layout.total;
        const cur = dimsRef.current;
        // 远端已经是这个尺寸（例如刚按跟随尺寸 open）就不再重复 resize/重复发布局
        if (target.w === cur.w && target.h === cur.h) return;
        if (layoutModeRef.current === "single") {
          applyResize(target.w, target.h);
        } else {
          const id = idRef.current;
          if (id) {
            layoutPushedRef.current = true;
            api.rdpLayout(id, layout.monitors).catch(() => {});
          }
        }
      }, 800);
    };

    const ro = new ResizeObserver(schedule);
    ro.observe(el);
    schedule();
    return () => {
      ro.disconnect();
      window.clearTimeout(resTimer.current);
    };
  }, [resMode, ready, applyResize, currentLayout, dpr]);

  // 容器尺寸变化 → 重新计算缩放
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const sync = () => {
      const w = el.clientWidth;
      const h = el.clientHeight;
      setBox((prev) => (prev.w === w && prev.h === h ? prev : { w, h }));
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // 跨显示器拖动 / 系统缩放变化时 DPR 会变：follow 分辨率与 1:1 尺寸都要重算。
  // matchMedia 精确监听当前 DPR 的变化；window resize 作为部分 WebView 的兜底。
  useEffect(() => {
    const mq = window.matchMedia(`(resolution: ${dpr}dppx)`);
    const onChange = () => {
      const next = window.devicePixelRatio || 1;
      setDpr((prev) => (prev === next ? prev : next));
    };
    mq.addEventListener("change", onChange);
    window.addEventListener("resize", onChange);
    return () => {
      mq.removeEventListener("change", onChange);
      window.removeEventListener("resize", onChange);
    };
  }, [dpr]);

  // 鼠标移动节流用：每帧最多发一次，避免 mousemove 把 IPC 打满
  const movePending = useRef<{ x: number; y: number } | null>(null);
  const moveScheduled = useRef(false);
  // 当前按住的鼠标键 / 做过 pointer capture 的指针 id
  const buttonsRef = useRef<Set<number>>(new Set());
  const captureRef = useRef<number | null>(null);
  // 已经发给远端的按键（keyCode）：只转发确实按下过的 keyup，
  // 避免焦点切换/按钮回车产生"无对应 keydown 的 keyup"打乱远端按键状态。
  const keysRef = useRef<Set<number>>(new Set());
  // 滚轮累计量：后端按 100 像素 1 格取整，触控板/高精度滚轮的小 delta 要累计到半格再发
  const wheelAccumRef = useRef(0);

  /** 浏览器预览模式：画一张占位桌面，只用于看 UI，不代表真实画面。 */
  const paintMock = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const { w, h } = { w: canvas.width, h: canvas.height };
    const g = ctx.createLinearGradient(0, 0, w, h);
    g.addColorStop(0, "#0f2a44");
    g.addColorStop(0.6, "#123a5c");
    g.addColorStop(1, "#0a1a2a");
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, w, h);

    // 任务栏
    ctx.fillStyle = "rgba(8,12,18,0.82)";
    ctx.fillRect(0, h - 56, w, 56);
    // 窗口
    ctx.fillStyle = "#0d1117";
    ctx.strokeStyle = "rgba(255,255,255,0.10)";
    ctx.lineWidth = 2;
    const wx = w * 0.14;
    const wy = h * 0.12;
    const ww = w * 0.5;
    const wh = h * 0.56;
    ctx.beginPath();
    ctx.roundRect(wx, wy, ww, wh, 10);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = "#161b22";
    ctx.fillRect(wx, wy, ww, 40);
    ctx.fillStyle = "#e2543c";
    for (let i = 0; i < 3; i++) {
      ctx.beginPath();
      ctx.arc(wx + 20 + i * 18, wy + 20, 5, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.fillStyle = "#8b949e";
    ctx.font = "500 15px Inter, system-ui, sans-serif";
    ctx.fillText(t("Nexere · RDP 预览占位画面"), wx + 78, wy + 25);
    ctx.fillStyle = "#30363d";
    for (let i = 0; i < 9; i++) {
      ctx.fillRect(wx + 26, wy + 74 + i * 24, ww * (0.35 + ((i * 7) % 45) / 100), 10);
    }
  }, []);

  /** 把一帧二进制贴到画布。布局：x,y,w,h 各 2 字节小端，之后是 RGBA。 */
  const drawFrame = useCallback((buf: ArrayBuffer) => {
    const canvas = canvasRef.current;
    if (!canvas || buf.byteLength <= 8) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const dv = new DataView(buf);
    const x = dv.getUint16(0, true);
    const y = dv.getUint16(2, true);
    const w = dv.getUint16(4, true);
    const h = dv.getUint16(6, true);
    if (w === 0 || h === 0) return;
    if (x + w > canvas.width || y + h > canvas.height) return;
    if (buf.byteLength < 8 + w * h * 4) return;
    const pixels = new Uint8ClampedArray(buf, 8, w * h * 4);
    ctx.putImageData(new ImageData(pixels, w, h), x, y);
  }, []);

  // ---------------------------------------------------------------- 会话生命周期
  useEffect(() => {
    let disposed = false;
    let draining = false;
    let queued = false;
    const unlisteners: Array<() => void> = [];
    // 先注册监听再 open：后端线程可能在我们拿到 id 之前就发出 fingerprint/ready。
    // 这些早到事件按 id 暂存在 early 里，open 返回后再按序补放。
    const session = {
      id: 0,
      early: new Map<string, { kind: string; sid: number; data: any }>(),
    };
    sessionRef.current = session;
    intentionalRef.current = false;
    readyRef.current = false;
    buttonsRef.current.clear();
    keysRef.current.clear();
    wheelAccumRef.current = 0;
    captureRef.current = null;
    pendingResRef.current = null;
    certBusyRef.current = false;
    clearClipToast();
    setReady(false);
    setDisconnected(false);
    setCert(null);
    setCertError("");
    setFingerprint("");
    setStatus({ kind: "connecting" });

    // 有脏区域就把后端缓冲里的帧全部抽干，一帧 rAF 内合并多次通知
    const drain = async (id: number) => {
      if (draining || disposed || !id || idRef.current !== id) return;
      draining = true;
      let exhausted = false;
      try {
        for (let i = 0; i < 8; i++) {
          const buf = await api.rdpTakeFrame(id);
          // await 期间可能已经重连/断开：旧会话的帧绝不能画到新画布上
          if (disposed || idRef.current !== id) {
            exhausted = true;
            break;
          }
          if (!buf || buf.byteLength === 0) {
            exhausted = true;
            break;
          }
          drawFrame(buf);
        }
      } catch {
        // 会话关闭/后端异常导致拉帧失败：停止本轮，等下一次 dirty 或 ready 再拉。
        // 不能让 queued 保持为 true 继续排 rAF——后端持续失败时会变成无限重试风暴。
        exhausted = true;
      } finally {
        draining = false;
        // 一轮 8 帧还没抽空就排下一帧继续；被取消/切会话/拉帧失败则不再续排
        if (!exhausted) queued = true;
        if (queued && !disposed && idRef.current === id) {
          queued = false;
          requestAnimationFrame(() => void drain(id));
        } else if (disposed || idRef.current !== id) {
          queued = false;
        }
      }
    };
    const scheduleDrain = (id: number) => {
      if (disposed || idRef.current !== id) return;
      if (draining) {
        queued = true;
        return;
      }
      requestAnimationFrame(() => void drain(id));
    };

    const apply = (kind: string, sid: number, data: any) => {
      if (disposed) return;
      switch (kind) {
        case "ready": {
          const canvas = canvasRef.current;
          if (canvas) {
            canvas.width = data.w;
            canvas.height = data.h;
          }
          const wasReady = readyRef.current;
          const prevDims = dimsRef.current;
          const resized = prevDims.w !== data.w || prevDims.h !== data.h;
          dimsRef.current = { w: data.w, h: data.h };
          setDims({ w: data.w, h: data.h });
          // 连接期间的非致命提示（如"远端音频已禁用"）不要被 ready 冲掉；
          // 分辨率切换成功（尺寸确实变了）时才清掉上一次的失败提示。
          setStatus((prev) => {
            const clearable =
              prev.kind === "connecting" ||
              prev.kind === "disconnected" ||
              prev.kind === "certAborted" ||
              prev.kind === "cancelled" ||
              prev.kind === "closedByUser" ||
              (wasReady && resized);
            return clearable ? { kind: "empty" } : prev;
          });
          readyRef.current = true;
          setReady(true);
          setDisconnected(false);
          if (IS_MOCK) paintMock();
          // 连接期间用户已经选了固定分辨率：open 用的还是旧值，这里补发一次
          const pending = pendingResRef.current;
          pendingResRef.current = null;
          if (pending && (pending.w !== data.w || pending.h !== data.h)) {
            applyResize(pending.w, pending.h);
          }
          // 多屏：连接刚就绪（或远端重新激活）后把当前显示器布局发给服务端；
          // 后端在 Display Control caps 到达前会先排队，不会丢。
          if (layoutModeRef.current !== "single" && !layoutPushedRef.current) {
            const sid = idRef.current;
            if (sid) {
              layoutPushedRef.current = true;
              api.rdpLayout(sid, currentLayout().monitors).catch(() => {});
            }
          }
          break;
        }
        case "fingerprint":
          setFingerprint(data);
          break;
        case "clipboard":
          // 后端剪贴板桥已经把远端内容写进系统剪贴板；这里只负责让"自动清空"重新计时
          armClipboardClear();
          flashClipboard(data);
          break;
        case "notice":
          // 后端通知目前只有中文原文，原样展示（无法安全翻译）
          setStatus({ kind: "raw", text: data });
          break;
        case "dirty":
          scheduleDrain(sid);
          break;
        case "closed":
          // 用户主动断开不再弹错误；意外断线留在视图里提供"重新连接"
          readyRef.current = false;
          buttonsRef.current.clear();
          keysRef.current.clear();
          wheelAccumRef.current = 0;
          captureRef.current = null;
          setReady(false);
          setDisconnected(true);
          setStatus({ kind: "disconnected", reason: data });
          break;
        case "cert":
          readyRef.current = false;
          buttonsRef.current.clear();
          keysRef.current.clear();
          wheelAccumRef.current = 0;
          captureRef.current = null;
          setReady(false);
          setDisconnected(true);
          setStatus({ kind: "certAborted" });
          setCert({ expected: data.expected, actual: data.actual });
          break;
      }
    };

    const onEvent = (kind: string, sid: number, data?: any) => {
      if (disposed) return;
      const s = sessionRef.current;
      if (!s) return;
      if (kind === "closed" && intentionalRef.current) return;
      if (s.id === 0) {
        s.early.set(kind, { kind, sid, data });
        return;
      }
      if (s.id !== sid) return; // 旧会话的迟到事件，忽略
      apply(kind, sid, data);
    };

    (async () => {
      try {
        // 每条监听注册后立刻检查 disposed：StrictMode 双挂载 / 快速重连时 cleanup
        // 可能已经跑过，晚到的 unlisten 必须当场执行，否则监听器会泄漏。
        const register = async (p: Promise<() => void>) => {
          const fn = await p;
          if (disposed) {
            try {
              fn();
            } catch {
              /* ignore */
            }
          } else {
            unlisteners.push(fn);
          }
        };

        await Promise.all([
          register(api.onRdpReady((sid, cw, ch) => onEvent("ready", sid, { w: cw, h: ch }))),
          register(api.onRdpFingerprint((sid, fp) => onEvent("fingerprint", sid, fp))),
          register(api.onRdpClipboard((sid, chars) => onEvent("clipboard", sid, chars))),
          register(api.onRdpNotice((sid, text) => onEvent("notice", sid, text))),
          register(api.onRdpDirty((sid) => onEvent("dirty", sid))),
          register(api.onRdpClosed((sid, reason) => onEvent("closed", sid, reason))),
          register(
            api.onRdpCertMismatch((sid, expected, actual) =>
              onEvent("cert", sid, { expected, actual })
            )
          ),
        ]);
        if (disposed) return;

        // 初始分辨率：固定值按所选值；跟随时按可见容器 × DPR；隐藏时退回 1600×900
        const target = currentTarget();
        const id = await api.rdpOpen(hostId, target.w, target.h);
        // 连按"断开"时 open 可能还在路上：会话已被放弃（sessionRef 被置空）就立刻关掉后端会话
        if (disposed || sessionRef.current !== session) {
          await api.rdpClose(id).catch(() => {});
          return;
        }
        session.id = id;
        idRef.current = id;
        const early = [...session.early.values()];
        session.early.clear();
        for (const ev of early) {
          if (ev.sid === id) apply(ev.kind, ev.sid, ev.data);
        }
      } catch (e) {
        if (!disposed) {
          const msg = String(e);
          readyRef.current = false;
          buttonsRef.current.clear();
          keysRef.current.clear();
          wheelAccumRef.current = 0;
          captureRef.current = null;
          setReady(false);
          setDisconnected(true);
          setStatus({ kind: "raw", text: msg });
          onErrorRef.current(msg);
        }
      }
    })();

    return () => {
      disposed = true;
      readyRef.current = false;
      buttonsRef.current.clear();
      keysRef.current.clear();
      wheelAccumRef.current = 0;
      captureRef.current = null;
      // 只有仍归属本 effect 的会话才由 cleanup 关闭：reconnect()/disconnect()/cancelCert()
      // 已经把 sessionRef 置空并自行关过会话，这里再拿闭包里的 session.id 会重复 rdp_close。
      const id = idRef.current || (sessionRef.current === session ? session.id : 0);
      unlisteners.forEach((fn) => {
        try {
          fn();
        } catch {
          /* ignore */
        }
      });
      sessionRef.current = null;
      if (id) api.rdpClose(id).catch(() => {});
      idRef.current = 0;
    };
    // hostId 变了或用户点"重新连接"（generation）就整条会话重建
  }, [
    hostId,
    generation,
    drawFrame,
    paintMock,
    flashClipboard,
    clearClipToast,
    applyResize,
    currentLayout,
    currentTarget,
  ]);

  /** 关掉当前会话并从零建一条（证书确认、断线重连共用）。 */
  const reconnect = useCallback(() => {
    const id = idRef.current;
    if (id) api.rdpClose(id).catch(() => {});
    idRef.current = 0;
    readyRef.current = false;
    sessionRef.current = null;
    buttonsRef.current.clear();
    keysRef.current.clear();
    wheelAccumRef.current = 0;
    captureRef.current = null;
    intentionalRef.current = false;
    setCert(null);
    setCertError("");
    setGeneration((g) => g + 1);
  }, []);

  /** 主动断开：标记 intentional，避免后端 closed 事件被当作异常。 */
  const disconnect = useCallback(() => {
    intentionalRef.current = true;
    readyRef.current = false;
    sessionRef.current = null;
    buttonsRef.current.clear();
    keysRef.current.clear();
    wheelAccumRef.current = 0;
    captureRef.current = null;
    const id = idRef.current;
    idRef.current = 0;
    if (id) api.rdpClose(id).catch(() => {});
    clearClipToast();
    setReady(false);
    setDisconnected(true);
    setStatus({ kind: "closedByUser" });
  }, [clearClipToast]);

  const cancelCert = useCallback(() => {
    readyRef.current = false;
    sessionRef.current = null;
    buttonsRef.current.clear();
    keysRef.current.clear();
    wheelAccumRef.current = 0;
    captureRef.current = null;
    const id = idRef.current;
    if (id) api.rdpClose(id).catch(() => {});
    idRef.current = 0;
    clearClipToast();
    setCert(null);
    setDisconnected(true);
    setStatus({ kind: "cancelled" });
  }, [clearClipToast]);

  const trustCert = useCallback(async () => {
    if (!cert || certBusyRef.current) return;
    // 先同步占位再 setState：双击/回车连发只会有一次真正写入信任
    certBusyRef.current = true;
    setCertBusy(true);
    setCertError("");
    try {
      await api.rdpTrust(hostId, cert.actual);
    } catch (e) {
      certBusyRef.current = false;
      setCertBusy(false);
      setCertError(String(e));
      return;
    }
    certBusyRef.current = false;
    setCertBusy(false);
    reconnect();
  }, [cert, hostId, reconnect]);

  // ---------------------------------------------------------------- 输入

  /** 屏幕坐标 → 远端像素坐标；画布不可见/尚未就绪时返回 null，避免除零和越界 */
  const toRemote = (e: { clientX: number; clientY: number }): { x: number; y: number } | null => {
    const canvas = canvasRef.current;
    if (!canvas || canvas.width <= 0 || canvas.height <= 0) return null;
    const r = canvas.getBoundingClientRect();
    if (!r.width || !r.height) return null;
    const x = Math.round(((e.clientX - r.left) / r.width) * canvas.width);
    const y = Math.round(((e.clientY - r.top) / r.height) * canvas.height);
    return {
      x: Math.max(0, Math.min(canvas.width - 1, x)),
      y: Math.max(0, Math.min(canvas.height - 1, y)),
    };
  };

  const send = useCallback((ops: unknown[]) => {
    const id = idRef.current;
    if (!id || !readyRef.current) return;
    api.rdpInput(id, ops).catch(() => {});
  }, []);

  /** 全松开：键盘键 + 所有鼠标键（后端 ReleaseAll 两者都清） */
  const releaseAll = useCallback(() => {
    buttonsRef.current.clear();
    keysRef.current.clear();
    wheelAccumRef.current = 0;
    captureRef.current = null;
    const id = idRef.current;
    if (!id || !readyRef.current) return;
    api.rdpInput(id, [{ t: "release" }]).catch(() => {});
  }, []);

  /** 只松开当前按住的鼠标键：鼠标移出画布/指针被取消时不能误放键盘上的组合键 */
  const releaseButtons = useCallback(() => {
    const id = idRef.current;
    const btns = [...buttonsRef.current];
    buttonsRef.current.clear();
    if (!id || !readyRef.current || btns.length === 0) return;
    api.rdpInput(
      id,
      btns.map((b) => ({ t: "btn", b, down: false }))
    ).catch(() => {});
  }, []);

  const onPointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!readyRef.current) return;
    const p = toRemote(e);
    if (!p) return;
    movePending.current = p;
    if (moveScheduled.current) return;
    moveScheduled.current = true;
    requestAnimationFrame(() => {
      moveScheduled.current = false;
      const pending = movePending.current;
      if (pending && readyRef.current) {
        movePending.current = null;
        send([{ t: "move", x: pending.x, y: pending.y }]);
      }
    });
  };

  const onPointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!readyRef.current) return;
    if (e.pointerType === "touch") return; // 触屏不做指针平移，避免误触
    const canvas = e.currentTarget;
    focusCanvas();
    // 捕获指针：拖出画布后仍能收到 move/up，避免拖拽在边缘被中断
    try {
      canvas.setPointerCapture(e.pointerId);
      captureRef.current = e.pointerId;
    } catch {
      /* 个别 WebView 不支持 pointer capture，退回普通事件 */
    }
    const p = toRemote(e);
    if (!p) return;
    buttonsRef.current.add(e.button);
    send([
      { t: "move", x: p.x, y: p.y },
      { t: "btn", b: e.button, down: true },
    ]);
    e.preventDefault();
  };

  const onPointerUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const canvas = e.currentTarget;
    if (captureRef.current === e.pointerId) {
      captureRef.current = null;
      try {
        if (canvas.hasPointerCapture(e.pointerId)) canvas.releasePointerCapture(e.pointerId);
      } catch {
        /* ignore */
      }
    }
    // 只对确实记录为按下的键发 btn up：blur/leave/releaseButtons 已经松过的不要再重复发
    const had = buttonsRef.current.delete(e.button);
    if (!had || !readyRef.current) return;
    const p = toRemote(e);
    if (!p) return;
    send([
      { t: "move", x: p.x, y: p.y },
      { t: "btn", b: e.button, down: false },
    ]);
  };

  const onPointerCancel = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (captureRef.current === e.pointerId) {
      captureRef.current = null;
      try {
        if (e.currentTarget.hasPointerCapture(e.pointerId)) {
          e.currentTarget.releasePointerCapture(e.pointerId);
        }
      } catch {
        /* ignore */
      }
    }
    releaseButtons();
  };

  const onPointerLeave = () => {
    // 拖拽时已做 pointer capture，移出画布仍会收到 move/up；只有未捕获时才兜底松键
    if (captureRef.current === null) releaseButtons();
  };

  const onLostPointerCapture = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (captureRef.current === e.pointerId) {
      captureRef.current = null;
      releaseButtons();
    }
  };

  const onKey = (e: React.KeyboardEvent, down: boolean) => {
    // 浏览器 keyCode 是 Windows 虚拟键码；后端 key_operation 会先经
    // vk_to_scancode 转成 FastPath 需要的 PC 扫描码。
    const code = (e as unknown as { keyCode: number }).keyCode;
    // 输入法组合中的 229 不能当按键发给远端；但别让事件冒泡触发 App 的全局快捷键
    e.stopPropagation();
    if (e.nativeEvent.isComposing || code === 229 || !code) return;
    // 别让 WebView 抢走 F5 / Ctrl+R / Ctrl+W 之类的快捷键
    const meta = e.ctrlKey || e.altKey || e.metaKey;
    if (down && (e.key === "F5" || (meta && ["r", "R", "w", "W", "p", "P"].includes(e.key)))) {
      e.preventDefault();
    }
    if (down) {
      if (!readyRef.current) return;
      keysRef.current.add(code);
      send([{ t: "key", code, down: true }]);
    } else {
      // 只转发确实按下过的 keyup：没有对应 keydown 的 keyup（焦点切换、按钮回车）直接丢弃，
      // 否则远端可能收到"从未按下"的松键；已由 release/blur 清空过的也不再重发。
      if (!readyRef.current || !keysRef.current.delete(code)) return;
      send([{ t: "key", code, down: false }]);
    }
    e.preventDefault();
  };

  // 滚轮用非 passive 原生监听：部分 WebView 里 React 的 onWheel 无法 preventDefault；
  // 同时把 deltaMode=行/页 归一化成像素，否则后端按 100 像素取整会得到 0 格（滚不动）。
  useEffect(() => {
    const el = canvasRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      if (!readyRef.current) return;
      // 行/页归一化成像素；后端每 100 像素 1 格并四舍五入（d 为负 = 向下滚）
      const unit = e.deltaMode === 1 ? 100 : e.deltaMode === 2 ? 300 : 1;
      const d = -e.deltaY * unit;
      if (!d) return;
      // 触控板/高精度滚轮单次 delta 很小，直接发会被后端 round(d/100) 取整成 0 格；
      // 先累计到半格（50px）再发，保证慢速滚动也能滚起来。
      wheelAccumRef.current += d;
      const acc = wheelAccumRef.current;
      if (Math.abs(acc) < 50) return;
      wheelAccumRef.current = 0;
      send([{ t: "wheel", d: acc }]);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [send]);

  // 失焦 / 页面隐藏 / 在画布外松开鼠标时，把按住的键和鼠标键全松开，
  // 否则远端会一直"按住 Ctrl"或处于拖拽状态。
  useEffect(() => {
    const onBlur = () => releaseAll();
    const onVisibility = () => {
      if (document.hidden) releaseAll();
    };
    const onPointerUp = () => releaseButtons();
    window.addEventListener("blur", onBlur);
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerUp);
    return () => {
      window.removeEventListener("blur", onBlur);
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerUp);
    };
  }, [releaseAll, releaseButtons]);

  // 连接就绪 / 切回标签页（box 从 0 恢复）时把键盘焦点交给画布，点完主机就能直接打字；
  // 用户正在输入文字或弹窗打开时不抢焦点。
  useEffect(() => {
    if (!ready || box.w <= 0 || box.h <= 0) return;
    const active = document.activeElement as HTMLElement | null;
    if (active && active !== document.body && active !== document.documentElement) {
      if (active.closest(".modal-mask, .modal")) return;
      const tag = active.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || active.isContentEditable) {
        return;
      }
    }
    focusCanvas();
  }, [ready, box.w, box.h, focusCanvas]);

  // 全屏按钮状态跟随浏览器（用户按 Esc 退出全屏时也能同步）
  useEffect(() => {
    const onChange = () => {
      const root = rootRef.current;
      const on = !!root && document.fullscreenElement === root;
      setIsFullscreen(on);
      if (on) focusCanvas();
    };
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, [focusCanvas]);

  const toggleFullscreen = () => {
    const root = rootRef.current;
    if (!root) return;
    if (document.fullscreenElement) {
      document.exitFullscreen().catch(() => {});
      return;
    }
    root.requestFullscreen?.().catch(() => {});
  };

  // 证书弹窗：初始焦点放到"取消连接"；关闭后把焦点还给原来的元素
  useEffect(() => {
    if (!cert) return;
    const prev = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const raf = requestAnimationFrame(() => cancelBtnRef.current?.focus());
    return () => {
      cancelAnimationFrame(raf);
      if (prev && prev.isConnected && prev !== document.body) {
        try {
          prev.focus({ preventScroll: true });
        } catch {
          /* ignore */
        }
      }
    };
  }, [cert]);

  // 证书弹窗：Esc 取消连接，Tab 在两个按钮间循环，避免键盘焦点跑到弹窗后面
  useEffect(() => {
    if (!cert) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        if (!certBusyRef.current) {
          cancelCert();
          // 弹窗卸载后焦点会落回 body；把焦点交还画布，取消后可以直接重新操作
          focusCanvas();
        }
        return;
      }
      if (e.key !== "Tab") return;
      const a = cancelBtnRef.current;
      const b = trustBtnRef.current;
      if (!a || !b) return;
      e.preventDefault();
      const active = document.activeElement;
      if (e.shiftKey) (active === a ? b : a).focus();
      else (active === b ? a : b).focus();
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [cert, cancelCert, focusCanvas]);

  // 卸载时清掉剪贴板提示定时器
  useEffect(() => () => window.clearTimeout(clipTimer.current), []);

  // 状态文案在渲染时按当前语言生成（state 里只存结构化状态，切语言立即生效）
  const statusText =
    status.kind === "connecting"
      ? t("正在连接…")
      : status.kind === "empty"
        ? ""
        : status.kind === "raw"
          ? status.text
          : status.kind === "disconnected"
            ? t("连接已断开：{reason}", { reason: status.reason })
            : status.kind === "certAborted"
              ? t("服务器证书指纹已变化，连接已中止")
              : status.kind === "cancelled"
                ? t("已取消：服务器证书指纹与记录不一致")
                : t("已断开");

  return (
    // .rdp 在 styles.css 里没有 position；toast/overlay 是 absolute，靠这里的
    // relative 固定在本面板内（否则会相对 .content 定位，多标签时错位）。
    <div className="rdp" ref={rootRef} style={{ position: "relative" }}>
      <div className="rdp-bar">
        <span className={`rdp-dot${ready ? " on" : ""}`} aria-hidden="true" />
        <span className="rdp-title">
          {statusText || `${dims.w} × ${dims.h}`}
          {fingerprint ? ` · SHA256 ${fingerprint.slice(0, 17)}…` : ""}
        </span>
        <span className="spacer" />
        <select
          className="rdp-res rdp-layout"
          title={t("显示器布局")}
          value={layoutMode}
          onChange={(e) => {
            const v = e.target.value as LayoutMode;
            setLayoutMode(v);
            layoutModeRef.current = v;
            focusCanvas();
            const layout = currentLayout();
            const size = layout.total;
            pendingResRef.current = size;
            if (idRef.current && readyRef.current) {
              if (v === "single") applyResize(size.w, size.h);
              else {
                layoutPushedRef.current = true;
                api.rdpLayout(idRef.current, layout.monitors).catch(() => {});
              }
            }
          }}
        >
          <option value="single">{t("单屏")}</option>
          <option value="dual-h">{t("双屏（左右）")}</option>
          <option value="dual-v">{t("双屏（上下）")}</option>
          <option value="triple-h">{t("三屏（左右）")}</option>
        </select>
        <select
          className="rdp-res"
          title={t("远端桌面分辨率")}
          value={resMode}
          onChange={(e) => {
            const v = e.target.value;
            setResMode(v);
            resModeRef.current = v;
            focusCanvas();
            const layout = currentLayout();
            const size = layout.total;
            // 未连接时记下来，等 ready 后补发；已连接则立即改远端分辨率
            pendingResRef.current = size;
            if (idRef.current && readyRef.current) {
              if (layoutModeRef.current === "single") applyResize(size.w, size.h);
              else {
                layoutPushedRef.current = true;
                api.rdpLayout(idRef.current, layout.monitors).catch(() => {});
              }
            }
          }}
        >
          <option value="1280x720">1280 × 720</option>
          <option value="1600x900">1600 × 900</option>
          <option value="1920x1080">1920 × 1080</option>
          <option value="follow">{t("跟随窗口")}</option>
        </select>
        <button
          className="rdp-btn"
          title="Ctrl+Alt+Del"
          onClick={() => {
            focusCanvas();
            send([{ t: "cad" }]);
          }}
        >
          <IconKeyboard size={15} />
        </button>
        <button
          className="rdp-btn"
          title={mode === "fit" ? t("切换到原始尺寸") : t("适应窗口")}
          onClick={() => {
            setMode(mode === "fit" ? "actual" : "fit");
            focusCanvas();
          }}
        >
          <span className="rdp-mode">{mode === "fit" ? t("适应") : t("1:1")}</span>
        </button>
        <button className="rdp-btn" title={isFullscreen ? t("退出全屏") : t("全屏")} onClick={toggleFullscreen}>
          <IconExpand size={15} />
        </button>
        <button className="rdp-btn danger" title={t("断开")} onClick={disconnect}>
          <IconPower size={15} />
        </button>
      </div>

      <div className={`rdp-stage ${mode}`} ref={stageRef}>
        <canvas
          ref={canvasRef}
          className="rdp-canvas"
          style={
            mode === "fit"
              ? box.w > 0 && box.h > 0
                ? {
                    width: Math.max(1, Math.floor(Math.min(box.w / dims.w, box.h / dims.h) * dims.w)),
                    height: Math.max(1, Math.floor(Math.min(box.w / dims.w, box.h / dims.h) * dims.h)),
                  }
                : undefined
              : // 1:1：远端物理像素 / dpr = CSS 像素，高 DPI 下也是点对点
                {
                  width: Math.max(1, Math.round(dims.w / dpr)),
                  height: Math.max(1, Math.round(dims.h / dpr)),
                }
          }
          tabIndex={0}
          aria-label={t("远程桌面画面")}
          onPointerMove={onPointerMove}
          onPointerDown={onPointerDown}
          onPointerUp={onPointerUp}
          onPointerCancel={onPointerCancel}
          onPointerLeave={onPointerLeave}
          onLostPointerCapture={onLostPointerCapture}
          onBlur={() => releaseAll()}
          onKeyDown={(e) => onKey(e, true)}
          onKeyUp={(e) => onKey(e, false)}
          onContextMenu={(e) => e.preventDefault()}
        />
      </div>

      {clipToast !== null && (
        <div className="rdp-toast" role="status">
          <IconClipboard size={14} />
          <span>
            {clipToast > 0
              ? t("已将远端剪贴板同步至本机 · {n} 字符", { n: clipToast })
              : clipToast < 0
                ? t("已将远端文件同步到本机剪贴板，可直接粘贴")
                : t("已将远端剪贴板图片同步至本机")}
          </span>
        </div>
      )}

      {!ready && statusText && !cert && (
        <div className="rdp-overlay">
          <IconAlert size={18} />
          <span role={disconnected ? "alert" : "status"}>{statusText}</span>
          {disconnected && !cert && (
            <button className="rdp-btn" onClick={reconnect}>
              {t("重新连接")}
            </button>
          )}
        </div>
      )}

      {cert && (
        <div className="modal-mask rdp-cert-mask">
          <div className="modal narrow" role="dialog" aria-modal="true" aria-labelledby="rdp-cert-title">
            <div className="modal-head">
              <h3 id="rdp-cert-title">{t("服务器证书指纹已变化")}</h3>
            </div>
            <div className="modal-body">
              <p className="rdp-cert-lead">
                {t("这台服务器的证书和之前记录的不一致。连接已在发送密码/凭据之前中止——")}
                {t("可能是服务器重装或换了证书，也可能是有人正在中间人攻击。")}
              </p>
              <div className="rdp-cert-row">
                <span>{t("已记录指纹")}</span>
                <code>{cert.expected}</code>
              </div>
              <div className="rdp-cert-row">
                <span>{t("当前指纹")}</span>
                <code>{cert.actual}</code>
              </div>
              <p className="rdp-cert-hint">
                {t("确认这是预期的证书变更后，再点“信任新指纹并重连”；否则请取消并联系服务器管理员。")}
              </p>
              {certError && <p className="rdp-cert-error">{t("保存失败：{e}", { e: certError })}</p>}
            </div>
            <div className="modal-foot">
              <span className="spacer" />
              <button
                ref={cancelBtnRef}
                className="btn"
                onClick={() => {
                  cancelCert();
                  focusCanvas();
                }}
                disabled={certBusy}
              >
                {t("取消连接")}
              </button>
              <button
                ref={trustBtnRef}
                className="btn danger"
                onClick={() => void trustCert()}
                disabled={certBusy}
              >
                {certBusy ? t("保存中…") : t("信任新指纹并重连")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}