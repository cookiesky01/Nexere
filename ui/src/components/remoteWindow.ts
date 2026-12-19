/**
 * 打开独立的远程桌面会话窗口。
 *
 * 固定窗口 label `remote-session`：同一时间只允许一个远程会话窗口，
 * 避免多个窗口共用后端唯一 controller 时互相踢下线。
 */
import { IS_MOCK } from "../api";

export const REMOTE_SESSION_LABEL = "remote-session";

export async function openRemoteSessionWindow(
  code: string,
  clipboardSync: boolean,
  playAudio = false
): Promise<"opened" | "existing"> {
  const query = new URLSearchParams();
  query.set("view", "remote-session");
  query.set("code", code);
  if (clipboardSync) query.set("clipboard", "1");
  if (playAudio) query.set("audio", "1");
  if (IS_MOCK) {
    location.assign(`?${query.toString()}`);
    return "opened";
  }

  const { WebviewWindow } = await import("@tauri-apps/api/webviewWindow");
  const existing = await WebviewWindow.getByLabel(REMOTE_SESSION_LABEL).catch(() => null);
  if (existing) {
    await existing.setFocus().catch(() => undefined);
    return "existing";
  }

  let width = 1500;
  let height = 950;
  try {
    const { currentMonitor } = await import("@tauri-apps/api/window");
    const monitor = await currentMonitor();
    if (monitor) {
      const logicalWidth = monitor.size.width / (monitor.scaleFactor || 1);
      const logicalHeight = monitor.size.height / (monitor.scaleFactor || 1);
      width = Math.max(960, Math.min(2200, Math.round(logicalWidth * 0.92)));
      height = Math.max(600, Math.min(1400, Math.round(logicalHeight * 0.9)));
    }
  } catch {
    /* 取不到显示器信息时用默认尺寸 */
  }

  const created = new WebviewWindow(REMOTE_SESSION_LABEL, {
    url: `index.html?${query.toString()}`,
    title: "Nexere",
    width,
    height,
    minWidth: 960,
    minHeight: 600,
    resizable: true,
    center: true,
    // 需要 Tauri 转发真实文件路径（系统拖拽进窗口发送文件），不能关掉
    dragDropEnabled: true,
  });
  await new Promise<void>((resolve, reject) => {
    let settled = false;
    const finish = (error?: Error) => {
      if (settled) return;
      settled = true;
      if (error) reject(error);
      else resolve();
    };
    const createdOff = created.once("tauri://created", () => finish());
    const errorOff = created.once("tauri://error", (event) => {
      const payload = (event as { payload?: unknown }).payload;
      finish(new Error(typeof payload === "string" ? payload : "创建远程会话窗口失败"));
    });
    void createdOff;
    void errorOff;
    window.setTimeout(() => finish(), 4000);
  });
  return "opened";
}
