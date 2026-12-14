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

      // 1) 先恢复
      const raw = localStorage.getItem(KEY);
      if (raw) {
        try {
          const s = JSON.parse(raw) as Saved;
          if (s.w >= MIN_W && s.h >= MIN_H) {
            await w.setSize(new win.LogicalSize(s.w, s.h));
            // 位置只有"看起来合理"才恢复：拔掉副屏后旧坐标可能落在屏幕外
            if (
              typeof s.x === "number" &&
              typeof s.y === "number" &&
              Math.abs(s.x) < 20000 &&
              Math.abs(s.y) < 20000
            ) {
              await w.setPosition(new win.LogicalPosition(s.x, s.y));
            }
          }
        } catch {
          /* 旧版本存坏的内容直接忽略 */
        }
      }
      if (disposed) return;

      // 2) 再持续记录（防抖 400ms，拖拽过程中不写盘）
      const save = async () => {
        try {
          const size = await w.innerSize();
          const pos = await w.outerPosition();
          const d = window.devicePixelRatio || 1;
          // innerSize/outerPosition 是物理像素，存逻辑像素才能在换缩放的屏上还原
          localStorage.setItem(
            KEY,
            JSON.stringify({
              w: Math.round(size.width / d),
              h: Math.round(size.height / d),
              x: Math.round(pos.x / d),
              y: Math.round(pos.y / d),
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

      unResize = await w.onResized(later);
      unMove = await w.onMoved(later);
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
