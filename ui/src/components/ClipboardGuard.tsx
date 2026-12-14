/**
 * 剪贴板守卫：按设置在一段时间后自动清空系统剪贴板。
 *
 * 场景很具体：从远端复制一段带密码/Token 的输出，忘了清，
 * 之后任何程序粘贴都能拿到。这里挂 `copy` 事件兜底浏览器原生复制
 * （右键菜单、Ctrl+C、预览面板等）；主动写剪贴板的路径统一走 `clipboard.ts`
 * 的 `copyText`，不再各自直写 `navigator.clipboard`。
 */
import { useEffect } from "react";
import { useServerSettings } from "../serverSettings";
import { armClipboardClear, setClipboardClearSecs } from "../clipboard";

export default function ClipboardGuard() {
  const [s] = useServerSettings();
  const secs = s.clipboardClearSecs;

  useEffect(() => {
    setClipboardClearSecs(secs);
    const onCopy = () => armClipboardClear();
    document.addEventListener("copy", onCopy);
    // 不在卸载时取消定时器：锁库后已经复制的敏感内容仍应按时清空
    return () => document.removeEventListener("copy", onCopy);
  }, [secs]);

  return null;
}
