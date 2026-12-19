/**
 * VNC 远程桌面。
 *
 * 帧传输走"轮询拉帧"而不是服务端推送事件：后端 `vnc_poll` 内部是
 * 增量 FramebufferUpdateRequest + 300ms 超时，画面没动就返回 null，
 * 前端拿到 null 只是跳过重绘。这样既不需要长连接事件通道，也不会空转。
 *
 * 每帧是一张 PNG（base64）。浏览器侧用 `createImageBitmap` 解码后
 * `drawImage` 到 canvas——比 `putImageData` 快，而且能自动处理 DPI 缩放。
 *
 * 键鼠映射是 RFB 的 X11 keysym 体系，和浏览器 KeyboardEvent 不是一一对应，
 * 所以下面那张表是必需品，不能省。
 *
 * 生命周期：一个组件只允许一条"当前会话"。重连/重试先递增 run 令牌并关闭旧后端
 * 会话，旧帧循环看到令牌变化就退出；关闭旧会话前不能把 infoRef 清空又让旧循环
 * 拿旧 id 继续 poll，否则会冒出"会话不存在"的假报错。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import { copyText, readClipboard } from "../clipboard";
import type { VncInfo } from "../types";
import { IconAlert, IconClipboard, IconExpand, IconRefresh } from "./Icons";

interface Props {
  hostId: string;
  onError: (msg: string) => void;
}

/** 浏览器键名 → X11 keysym。只收那些"必须映射"的，可打印字符走字符码。 */
const KEYSYM: Record<string, number> = {
  Backspace: 0xff08,
  Tab: 0xff09,
  Enter: 0xff0d,
  Escape: 0xff1b,
  Delete: 0xffff,
  Home: 0xff50,
  End: 0xff57,
  PageUp: 0xff55,
  PageDown: 0xff56,
  ArrowLeft: 0xff51,
  ArrowUp: 0xff52,
  ArrowRight: 0xff53,
  ArrowDown: 0xff54,
  Insert: 0xff63,
  ShiftLeft: 0xffe1,
  ShiftRight: 0xffe2,
  ControlLeft: 0xffe3,
  ControlRight: 0xffe4,
  AltLeft: 0xffe9,
  AltRight: 0xffea,
  MetaLeft: 0xffeb,
  MetaRight: 0xffec,
  CapsLock: 0xffe5,
  F1: 0xffbe,
  F2: 0xffbf,
  F3: 0xffc0,
  F4: 0xffc1,
  F5: 0xffc2,
  F6: 0xffc3,
  F7: 0xffc4,
  F8: 0xffc5,
  F9: 0xffc6,
  F10: 0xffc7,
  F11: 0xffc8,
  F12: 0xffc9,
  Space: 0x20,
};

/**
 * 把 Unicode 码点映射成 X11 keysym。
 * 拉丁-1（0x20-0x7e、0xa0-0xff）与 keysym 同值；其余 Unicode 用
 * `0x01000000 | 码点`（X11 的 Unicode keysym 约定），中文/日文/emoji 都靠它。
 */
function unicodeKeysym(cp: number): number {
  if (cp >= 0x20 && cp <= 0x7e) return cp;
  if (cp >= 0xa0 && cp <= 0xff) return cp;
  return 0x01000000 | cp;
}

function keysymOf(e: KeyboardEvent): number {
  const mapped = KEYSYM[e.code];
  if (mapped) return mapped;
  if (e.key.length === 1) {
    const cp = e.key.codePointAt(0) ?? 0;
    return cp >= 0x20 ? unicodeKeysym(cp) : 0;
  }
  return 0;
}

/** base64 → Blob，用来喂给 createImageBitmap */
function b64ToBlob(b64: string): Blob {
  const bin = atob(b64);
  const buf = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) buf[i] = bin.charCodeAt(i);
  return new Blob([buf], { type: "image/png" });
}

export default function VncView({ hostId, onError }: Props) {
  const t = useT();
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const infoRef = useRef<VncInfo | null>(null);
  const runRef = useRef(0);
  const maskRef = useRef(0);
  /** 最后一次指针坐标：失焦/离开时在原位抬起按键，不能把远端鼠标跳回左上角 */
  const pointerRef = useRef<[number, number]>([0, 0]);
  /** 当前按下的 keysym，失焦/离开画面时统一抬起，避免远端卡键 */
  const pressedRef = useRef<Set<number>>(new Set());
  // 回调放 ref：父组件重渲染不能导致重连（重连会清空远端画面）
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  const [info, setInfo] = useState<VncInfo | null>(null);
  const [status, setStatus] = useState<"connecting" | "live" | "dead">("connecting");
  const [fps, setFps] = useState(0);
  const [scale, setScale] = useState(1);
  /** 缩放模式：适应面板 / 1:1 原始像素。全屏走浏览器 API，切完重新 layout */
  const [fitMode, setFitMode] = useState<"fit" | "one">("fit");

  /** 把 canvas 按容器缩放，同时记录缩放比用于反算鼠标坐标 */
  const layout = useCallback(() => {
    const c = canvasRef.current;
    const w = wrapRef.current;
    const i = infoRef.current;
    if (!c || !w || !i) return;
    const availW = w.clientWidth - 24;
    const availH = w.clientHeight - 24;
    // 1:1 时不放大也不缩小，超出部分靠 vnc-stage 滚动
    const s =
      fitMode === "one" ? 1 : Math.min(availW / i.width, availH / i.height, 1);
    c.style.width = `${Math.round(i.width * s)}px`;
    c.style.height = `${Math.round(i.height * s)}px`;
    setScale(s);
  }, [fitMode]);
  // 帧循环/事件回调里拿最新 layout，不因 fitMode 变化重建会话
  const layoutRef = useRef(layout);
  layoutRef.current = layout;

  useEffect(() => {
    layout();
  }, [layout]);

  const toggleFullscreen = () => {
    const el = wrapRef.current;
    if (!el) return;
    if (document.fullscreenElement) void document.exitFullscreen();
    else void el.requestFullscreen?.().catch(() => {});
  };

  /** 剪贴板事件的短暂提示，2 秒后自动消失 */
  const [clipNote, setClipNote] = useState<string | null>(null);
  useEffect(() => {
    if (!clipNote) return;
    const timer = setTimeout(() => setClipNote(null), 2200);
    return () => clearTimeout(timer);
  }, [clipNote]);

  const start = useCallback(async () => {
    const run = ++runRef.current;
    // 先关旧会话，再连新的；旧帧循环的 run 已不匹配，会自行退出
    const oldId = infoRef.current?.id;
    infoRef.current = null;
    pressedRef.current.clear();
    maskRef.current = 0;
    if (oldId) void api.vncClose(oldId).catch(() => {});
    setInfo(null);
    setFps(0);
    setStatus("connecting");
    try {
      const vi = await api.vncConnect(hostId);
      if (runRef.current !== run) {
        // 会话建立期间组件已卸载/已重连：把新会话关掉，别泄漏
        void api.vncClose(vi.id).catch(() => {});
        return;
      }
      infoRef.current = vi;
      setInfo(vi);
      const c = canvasRef.current;
      if (c) {
        // 高分屏下让画布后备存储跟随 DPR，否则在 125%/150% 缩放下画面会发糊
        const dpr = Math.min(window.devicePixelRatio || 1, 2);
        c.width = Math.max(1, Math.round(vi.width * dpr));
        c.height = Math.max(1, Math.round(vi.height * dpr));
        const ctx = c.getContext("2d");
        ctx?.fillRect(0, 0, c.width, c.height);
      }
      requestAnimationFrame(() => layoutRef.current());
      setStatus("live");

      // 帧循环：每帧处理完再排下一帧，避免网络慢时请求堆积
      let first = true;
      let frames = 0;
      let t0 = performance.now();
      const tick = async () => {
        if (runRef.current !== run) return;
        try {
          const f = await api.vncPoll(vi.id, first);
          if (runRef.current !== run) return;
          first = false;
          if (f) {
            // 远端剪贴板：写进本机，失败就算了（WebView 可能没授权）。
            // 走 copyText 才能接入"自动清空剪贴板"守卫。
            if (f.clipboard) {
              void copyText(f.clipboard)
                .then(() => setClipNote(t("已同步远端剪贴板")))
                .catch(() => {});
            }
            if (f.png) {
              const bmp = await createImageBitmap(b64ToBlob(f.png));
              if (runRef.current !== run) {
                bmp.close();
                return;
              }
              const cv = canvasRef.current;
              if (cv) {
                const ctx2 = cv.getContext("2d");
                ctx2?.drawImage(bmp, 0, 0, cv.width, cv.height);
              }
              bmp.close();
              frames++;
              const now = performance.now();
              if (now - t0 > 1000) {
                setFps(Math.round((frames * 1000) / (now - t0)));
                frames = 0;
                t0 = now;
              }
            }
          }
        } catch (e) {
          if (runRef.current === run) {
            setStatus("dead");
            onErrorRef.current(String(e));
          }
          return;
        }
        if (runRef.current === run) setTimeout(tick, 50);
      };
      void tick();
    } catch (e) {
      if (runRef.current === run) {
        setStatus("dead");
        onErrorRef.current(String(e));
      }
    }
  }, [hostId]);

  useEffect(() => {
    void start();
    return () => {
      // 只让当前令牌失效，再关当前会话；不要把它当成"远端断开"去报错
      runRef.current++;
      pressedRef.current.clear();
      maskRef.current = 0;
      const id = infoRef.current?.id;
      infoRef.current = null;
      if (id) void api.vncClose(id).catch(() => {});
    };
  }, [start]);

  // 容器尺寸变化（侧栏折叠/全屏/切标签）都要重排，不能只监听 window.resize
  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => layoutRef.current());
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // ---------------------------------------------------------------- 输入

  const releaseInput = () => {
    const id = infoRef.current?.id;
    const hadButtons = maskRef.current !== 0;
    maskRef.current = 0;
    if (id) {
      for (const ks of pressedRef.current) {
        void api.vncKey(id, ks, false).catch(() => {});
      }
      if (hadButtons) {
        const [x, y] = pointerRef.current;
        void api.vncPointer(id, x, y, 0).catch(() => {});
      }
    }
    pressedRef.current.clear();
  };

  const sendKey = (e: KeyboardEvent, down: boolean) => {
    const id = infoRef.current?.id;
    if (!id) return;
    const ks = keysymOf(e);
    if (!ks) return;
    if (down) pressedRef.current.add(ks);
    else pressedRef.current.delete(ks);
    void api.vncKey(id, ks, down).catch(() => {});
  };

  useEffect(() => {
    if (status !== "live") return;
    const onBlur = () => releaseInput();
    const onVis = () => {
      if (document.hidden) releaseInput();
    };
    window.addEventListener("blur", onBlur);
    document.addEventListener("visibilitychange", onVis);
    return () => {
      window.removeEventListener("blur", onBlur);
      document.removeEventListener("visibilitychange", onVis);
      releaseInput();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status]);

  /** 把一段文本按 X11 keysym 逐字符发到远端（输入法提交 / 粘贴长文本） */
  const sendText = (text: string) => {
    const id = infoRef.current?.id;
    if (!id || !text) return;
    for (const ch of text) {
      let ks: number;
      if (ch === "\n" || ch === "\r") ks = 0xff0d;
      else if (ch === "\t") ks = 0xff09;
      else {
        const cp = ch.codePointAt(0) ?? 0;
        if (!cp) continue;
        ks = unicodeKeysym(cp);
      }
      void api.vncKey(id, ks, true).catch(() => {});
      void api.vncKey(id, ks, false).catch(() => {});
    }
  };

  /** 本地 → 远端：把本机剪贴板推过去 */
  const pasteToRemote = async () => {
    const id = infoRef.current?.id;
    if (!id) return;
    try {
      // 走统一封装：Tauri 下优先用后端 arboard 读取，WebView2 的 navigator 常因权限失败
      const text = await readClipboard();
      if (!text) return;
      await api.vncCutText(id, text);
      // VNC 的 CutText 只是把文本放进远端的剪贴板，不会自动粘贴到当前窗口；
      // 再补发一次 Ctrl+V 按键序列，用户才能像本地一样直接粘贴。
      await new Promise((resolve) => setTimeout(resolve, 40));
      const ctrl = 0xffe3;
      const v = 0x0076;
      for (const [ks, down] of [
        [ctrl, true],
        [v, true],
        [v, false],
        [ctrl, false],
      ] as [number, boolean][]) {
        await api.vncKey(id, ks, down).catch(() => {});
      }
      setClipNote(t("已发送本地剪贴板"));
    } catch {
      setClipNote(t("系统不允许读剪贴板，请在远端窗口里手动输入"));
    }
  };

  /** 远端 → 本地：主动要一次 */
  const pullClipboard = async () => {
    const id = infoRef.current?.id;
    if (!id) return;
    try {
      await api.vncRequestClipboard(id);
      setClipNote(t("已向远端请求剪贴板"));
    } catch {
      setClipNote(t("请求失败"));
    }
  };

  /** 屏幕坐标 → 远端像素坐标 */
  const toRemote = (e: React.MouseEvent): [number, number] | null => {
    const c = canvasRef.current;
    const i = infoRef.current;
    if (!c || !i) return null;
    const r = c.getBoundingClientRect();
    const x = Math.round(((e.clientX - r.left) / r.width) * i.width);
    const y = Math.round(((e.clientY - r.top) / r.height) * i.height);
    return [Math.max(0, Math.min(i.width - 1, x)), Math.max(0, Math.min(i.height - 1, y))];
  };

  const pushPointer = (e: React.MouseEvent, mask = maskRef.current) => {
    const id = infoRef.current?.id;
    const p = toRemote(e);
    if (!id || !p) return;
    pointerRef.current = p;
    void api.vncPointer(id, p[0], p[1], mask).catch(() => {});
  };

  return (
    <div className="vnc-wrap" ref={wrapRef}>
      <div className="vnc-bar">
        <span className={`vnc-dot ${status}`} />
        <span className="vnc-state">
          {status === "connecting" ? t("连接中…") : status === "live" ? t("已连接") : t("连接已断开")}
        </span>
        {info && (
          <span className="pill mono">
            {info.name || t("远端桌面")} · {info.width}×{info.height}
            {scale < 1 && ` · ${Math.round(scale * 100)}%`}
          </span>
        )}
        {status === "live" && <span className="pill mono">{fps} fps</span>}
        <div className="spacer" />
        {clipNote && <span className="vnc-clip-note">{clipNote}</span>}
        {status === "live" && <span className="hint">{t("点击画面后可直接用键盘 · Ctrl V 粘贴 · Ctrl+Alt+Del 发不出去")}</span>}
        {status === "live" && (
          <>
            <div className="seg vnc-zoom" title={t("缩放方式")}>
              <button
                className={fitMode === "fit" ? "on" : ""}
                onClick={() => setFitMode("fit")}
                title={t("等比缩放到面板")}
              >
                {t("适应")}
              </button>
              <button
                className={fitMode === "one" ? "on" : ""}
                onClick={() => setFitMode("one")}
                title={t("原始像素，超出部分可滚动")}
              >
                1:1
              </button>
            </div>
            <button
              className="btn icon-text"
              onClick={toggleFullscreen}
              title={t("全屏（Esc 退出）")}
            >
              <IconExpand size={14} />
            </button>
            <button className="btn icon-text" onClick={() => void pullClipboard()} title={t("请求远端剪贴板内容")}>
              <IconClipboard size={14} />
              {t("取剪贴板")}
            </button>
          </>
        )}
        <button className="btn icon-text" onClick={() => void start()}>
          <IconRefresh size={14} />
          {t("重连")}
        </button>
      </div>

      <div className="vnc-stage">
        {status === "dead" && (
          <div className="vnc-error">
            <IconAlert size={20} />
            <span>{t("桌面连接中断")}</span>
          </div>
        )}
        <canvas
          ref={canvasRef}
          className="vnc-canvas"
          tabIndex={0}
          onMouseMove={(e) => pushPointer(e)}
          onMouseDown={(e) => {
            e.preventDefault();
            (e.target as HTMLElement).focus();
            maskRef.current |= [1, 2, 4][e.button] ?? 0;
            pushPointer(e);
          }}
          onMouseUp={(e) => {
            maskRef.current &= ~([1, 2, 4][e.button] ?? 0);
            pushPointer(e);
          }}
          onMouseLeave={() => {
            // 鼠标离开画面时把鼠标按键与键盘按键一并抬起，否则回来会一直"按着"
            releaseInput();
          }}
          onBlur={() => releaseInput()}
          onContextMenu={(e) => e.preventDefault()}
          onWheel={(e) => {
            e.preventDefault();
            const id = infoRef.current?.id;
            const p = toRemote(e as unknown as React.MouseEvent);
            if (!id || !p) return;
            const up = e.deltaY < 0;
            // 滚轮是"按下+抬起"两个事件，RFB 里由 mask 的 bit3/bit4 表示
            void api.vncPointer(id, p[0], p[1], maskRef.current | (up ? 8 : 16)).catch(() => {});
            setTimeout(() => {
              void api.vncPointer(id, p[0], p[1], maskRef.current).catch(() => {});
            }, 30);
          }}
          onKeyDown={(e) => {
            // 焦点在远端画面里时，所有按键都归远端会话：不冒泡到窗口的全局快捷键
            // （否则 Ctrl+W/L/N/K、? 会被 App 拦走，关标签/锁屏/开弹窗）
            e.stopPropagation();
            // 这些组合留给应用本身，不要在远端触发浏览器行为
            if (e.key === "F5" || e.key === "F11" || e.key === "F12") e.preventDefault();
            if (e.ctrlKey && e.key.toLowerCase() === "r") e.preventDefault();
            // Ctrl+V：把本机剪贴板内容推过去，而不是发一个 "v" 键
            if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "v") {
              e.preventDefault();
              void pasteToRemote();
              return;
            }
            // 输入法组合期间交给 onCompositionEnd，按原始按键会重复发送
            if (e.nativeEvent.isComposing) return;
            sendKey(e.nativeEvent, true);
          }}
          onKeyUp={(e) => {
            e.stopPropagation();
            if (e.nativeEvent.isComposing) return;
            sendKey(e.nativeEvent, false);
          }}
          onCompositionEnd={(e) => {
            // 中文/日文输入法：把提交的整段文本按 Unicode keysym 发过去
            sendText(e.data || "");
          }}
        />
      </div>
    </div>
  );
}
