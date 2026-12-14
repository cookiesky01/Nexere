/**
 * 统一的剪贴板读写与"自动清空"守卫。
 *
 * 为什么要有这个模块：剪贴板守卫如果只监听 `copy` 事件，那么所有走
 * `navigator.clipboard.writeText` 的路径（预览复制、终端选中复制、VNC/RDP
 * 远端剪贴板同步）都会绕过它，用户以为设置生效了、实际密码还留在系统剪贴板里。
 *
 * 在 Tauri 里优先走后端 `clipboard_write/read`（arboard，WebView2 下
 * navigator.clipboard 经常因安全上下文/权限失败且静默），浏览器演示模式
 * 则回退到 navigator.clipboard。
 *
 * 约定：所有主动写剪贴板的代码都调用 `copyText`（或写完后 `armClipboardClear`）。
 * 守卫的定时器放在模块级，而不是组件 effect 局部：锁库会卸载 ClipboardGuard，
 * 但已经复制出去的内容仍应按时清空。
 */

let clearSecs = 0;
let timer: number | null = null;

async function backend() {
  // 延迟 import：api.ts 会 import 本模块的 copyText，避免循环初始化。
  const m = await import("./api");
  return m.api;
}

/** 由 ClipboardGuard 同步设置；0 表示关闭自动清空，并取消尚未触发的清空。 */
export function setClipboardClearSecs(secs: number) {
  clearSecs = Number.isFinite(secs) && secs > 0 ? Math.floor(secs) : 0;
  if (clearSecs === 0 && timer !== null) {
    window.clearTimeout(timer);
    timer = null;
  }
}

async function writeRaw(text: string): Promise<void> {
  try {
    const api = await backend();
    await api.clipboardWrite(text);
    return;
  } catch {
    // 浏览器/旧后端回退到 navigator；失败则由调用方提示
  }
  await navigator.clipboard.writeText(text);
}

/** 重新排一次清空定时器；连续复制会从最后一次复制开始重新计时。 */
export function armClipboardClear() {
  if (!clearSecs) return;
  if (timer !== null) window.clearTimeout(timer);
  timer = window.setTimeout(() => {
    timer = null;
    // 清空失败（没权限、窗口失焦）就算了，不能因此弹错误打断用户
    void writeRaw("").catch(() => {});
  }, clearSecs * 1000);
}

/** 写剪贴板并接入自动清空守卫；写失败时抛出，由调用方决定怎么提示。 */
export async function copyText(text: string): Promise<void> {
  await writeRaw(text);
  armClipboardClear();
}

/** 读系统剪贴板；空内容返回 ""，读取失败抛出可读错误。 */
export async function readClipboard(): Promise<string> {
  let backendErr: unknown = null;
  try {
    const api = await backend();
    const text = await api.clipboardRead();
    if (typeof text === "string") return text;
  } catch (e) {
    backendErr = e;
    const msg = String((e as any)?.message ?? e ?? "");
    // 后端约定：空/非文本剪贴板返回错误消息，这里归一成空串，由调用方提示“剪贴板为空”
    if (/没有文本|为空|empty/i.test(msg)) return "";
  }
  try {
    return await navigator.clipboard.readText();
  } catch {
    throw new Error(
      String((backendErr as any)?.message ?? backendErr ?? "") ||
        "无法读取系统剪贴板，请检查系统权限或手动按 Ctrl+V"
    );
  }
}
