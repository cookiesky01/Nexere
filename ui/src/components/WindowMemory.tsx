/**
 * 记住窗口大小与位置。
 *
 * 为什么不引 `tauri-plugin-window-state`：它会把配置文件塞进应用数据目录，
 * 而且多显示器拔掉后不会做越界校验。这里自己存 localStorage，
 * 恢复前先判断"这个位置还在不在某个屏幕里"，避免窗口跑到看不见的地方。
 */
import { useEffect } from "react";

const KEY = "nexere.winsize";
const MIN_W = 880;
const MIN_H = 520;

interface Saved {
  w: number;
  h: number;
  x?: number;
  y?: number;
  /** v2 起保存物理像素；旧版本是逻辑像素，按当前 dpr 换算兼容 */
  v?: number;
}

/** 至少要有这么大一块落在某块屏幕的工作区里，才认为窗口可见 */
function visibleOn(monitors: { x: number; y: number; w: number; h: number }[], s: Saved) {
  if (monitors.length === 0) return true;
  if (typeof s.x !== "number" || typeof s.y !== "number") return true;
  return monitors.some((m) => {
    const ix = Math.min(s.x! + s.w, m.x + m.w) - Math.max(s.x!, m.x);
    const iy = Math.min(s.y! + s.h, m.y + m.h) - Math.max(s.y!, m.y);
    return ix >= 80 && iy >= 40;
  });
}

export default function WindowMemory() {
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;

    let disposed = false;
    let unResize: (() => void) | undefined;
    let unMove: (() => void) | undefined;
    let timer = 0;

    void (async () => {
      const win = await import("@tauri-apps/api/window");
      const w = win.getCurrentWindow();
      if (disposed) return;

      // 1) 先恢复
      const raw = localStorage.getItem(KEY);
      if (raw) {
        try {
          const stored = JSON.parse(raw) as Saved;
          const dpr = (await w.scaleFactor().catch(() => window.devicePixelRatio || 1)) || 1;
          const s: Saved =
            stored.v === 2
              ? stored
              : {
                  w: Math.round(stored.w * dpr),
                  h: Math.round(stored.h * dpr),
                  x:
                    typeof stored.x === "number" ? Math.round(stored.x * dpr) : undefined,
                  y:
                    typeof stored.y === "number" ? Math.round(stored.y * dpr) : undefined,
                  v: 2,
                };
          if (disposed) return;
          if (s.w >= MIN_W && s.h >= MIN_H) {
            await w.setSize(new win.PhysicalSize(Math.round(s.w), Math.round(s.h)));
            if (disposed) return;
            const monitors = await win.availableMonitors().catch(() => []);
            const areas = monitors.map((m) => ({
              x: m.workArea?.position?.x ?? m.position.x,
              y: m.workArea?.position?.y ?? m.position.y,
              w: m.workArea?.size?.width ?? m.size.width,
              h: m.workArea?.size?.height ?? m.size.height,
            }));
            // 位置要真正落在当前某块屏幕的工作区里才恢复（拔掉副屏后旧坐标会跑出屏幕）
            if (visibleOn(areas, s) && typeof s.x === "number" && typeof s.y === "number") {
              await w.setPosition(new win.PhysicalPosition(Math.round(s.x), Math.round(s.y)));
            }
          }
        } catch {
          /* 旧版本存坏的内容直接忽略 */
        }
      }
      if (disposed) return;

      // 2) 再持续记录（防抖 400ms，拖拽过程中不写盘）
      const save = async () => {
        if (disposed) return;
        try {
          const size = await w.innerSize();
          const pos = await w.outerPosition();
          if (disposed) return;
          // innerSize/outerPosition 都是物理像素，原样保存物理值，
          // 避免混合 DPI 多屏用当前窗口 dpr 换算产生偏移
          localStorage.setItem(
            KEY,
            JSON.stringify({
              w: Math.round(size.width),
              h: Math.round(size.height),
              x: Math.round(pos.x),
              y: Math.round(pos.y),
              v: 2,
            } satisfies Saved)
          );
        } catch {
          /* 窗口正在销毁 */
        }
      };
      const later = () => {
        window.clearTimeout(timer);
        timer = window.setTimeout(save, 400);
      };

      const u1 = await w.onResized(later);
      if (disposed) {
        u1();
        return;
      }
      unResize = u1;
      const u2 = await w.onMoved(later);
      if (disposed) {
        u1();
        u2();
        return;
      }
      unMove = u2;
    })();

    return () => {
      disposed = true;
      window.clearTimeout(timer);
      unResize?.();
      unMove?.();
    };
  }, []);

  return null;
}
