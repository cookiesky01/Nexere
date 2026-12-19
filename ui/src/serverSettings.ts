/**
 * 后端偏好的前端镜像。
 *
 * 这些开关（限速、关窗进托盘、剪贴板清空）必须落到 Rust 侧才真的有效，
 * 所以不能只放 localStorage。这里做一个极小的模块级 store：
 * - 启动时 `initServerSettings()` 拉一次
 * - 设置面板改动 → 立刻写后端 + 通知所有订阅者（比如剪贴板守卫）
 *
 * 为什么不上 Context：只有两三个订阅者，Context 的样板代码反而更多。
 */
import { useEffect, useState } from "react";
import { api } from "./api";
import type { ServerSettings } from "./types";

const DEFAULT: ServerSettings = {
  rateLimitKbps: 0,
  closeToTray: true,
  clipboardClearSecs: 0,
  rdpClipboard: true,
  rdpAudio: true,
  x11Forward: false,
  x11Display: "127.0.0.1:0",
};

let current: ServerSettings = DEFAULT;
const subs = new Set<(s: ServerSettings) => void>();

function publish(next: ServerSettings) {
  current = next;
  subs.forEach((f) => f(next));
}

export function useServerSettings() {
  const [s, setS] = useState(current);

  useEffect(() => {
    subs.add(setS);
    return () => {
      subs.delete(setS);
    };
  }, []);

  const update = async (patch: Partial<ServerSettings>) => {
    publish({ ...current, ...patch });
    try {
      await api.settingsSet(current);
    } catch {
      /* 写失败就维持内存里的值，下次启动会退回上次成功保存的配置 */
    }
  };

  return [s, update] as const;
}

/** 应用启动时调用一次；后端不可用（浏览器演示模式）时保持默认值。 */
export function initServerSettings() {
  api
    .settingsGet()
    .then((s) => publish(s))
    .catch(() => {});
}
