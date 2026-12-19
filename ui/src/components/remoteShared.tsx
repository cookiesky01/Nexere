/**
 * 远程协助在「远程协助页」与「独立远程会话窗口」间共享的类型、
 * 键位映射和传输列表组件。
 */
import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { useT } from "../i18n";
import type { RemoteFileEvent } from "../types";
import { IconDownload, IconUpload } from "./Icons";

/** 帧率上限选项；服务端允许 1-60。 */
export const FPS_OPTIONS = [15, 24, 30, 45, 60];

export type FileTarget = "share" | "client";

/** e.code -> Windows 虚拟键码；返回 null 表示不发送。 */
const VK_MAP: Record<string, [number, boolean]> = {
  Enter: [13, false],
  NumpadEnter: [13, true],
  Escape: [27, false],
  Backspace: [8, false],
  Tab: [9, false],
  Space: [32, false],
  Minus: [189, false],
  Equal: [187, false],
  BracketLeft: [219, false],
  BracketRight: [221, false],
  Backslash: [220, false],
  Semicolon: [186, false],
  Quote: [222, false],
  Backquote: [192, false],
  Comma: [188, false],
  Period: [190, false],
  Slash: [191, false],
  CapsLock: [20, false],
  Insert: [45, true],
  Delete: [46, true],
  Home: [36, true],
  End: [35, true],
  PageUp: [33, true],
  PageDown: [34, true],
  ArrowLeft: [37, true],
  ArrowUp: [38, true],
  ArrowRight: [39, true],
  ArrowDown: [40, true],
  NumLock: [144, true],
  ScrollLock: [145, false],
  Pause: [19, false],
  PrintScreen: [44, true],
  ShiftLeft: [160, false],
  ShiftRight: [161, false],
  ControlLeft: [162, false],
  ControlRight: [163, true],
  AltLeft: [164, false],
  AltRight: [165, true],
  MetaLeft: [91, true],
  MetaRight: [92, true],
  ContextMenu: [93, true],
  NumpadMultiply: [106, false],
  NumpadAdd: [107, false],
  NumpadSubtract: [109, false],
  NumpadDecimal: [110, false],
  NumpadDivide: [111, true],
  F1: [112, false],
  F2: [113, false],
  F3: [114, false],
  F4: [115, false],
  F5: [116, false],
  F6: [117, false],
  F7: [118, false],
  F8: [119, false],
  F9: [120, false],
  F10: [121, false],
  F11: [122, false],
  F12: [123, false],
};

export function vkOf(
  e: ReactKeyboardEvent<HTMLDivElement>
): { vk: number; extended: boolean } | null {
  const code = e.code;
  if (/^Key[A-Z]$/.test(code)) return { vk: code.charCodeAt(3), extended: false };
  if (/^Digit[0-9]$/.test(code)) return { vk: code.charCodeAt(5), extended: false };
  if (/^Numpad[0-9]$/.test(code)) {
    return { vk: 96 + Number(code.charCodeAt(6) - 48), extended: false };
  }
  const mapped = VK_MAP[code];
  if (mapped) return { vk: mapped[0], extended: mapped[1] };
  // 某些输入法/合成事件没有 code，退回旧 keyCode（多数键与 Windows VK 一致）
  const kc = e.keyCode;
  if (kc > 0 && kc !== 229) {
    const extended = [33, 34, 35, 36, 37, 38, 39, 40, 45, 46, 144].includes(kc);
    return { vk: kc, extended };
  }
  return null;
}

export function buttonOf(b: number): "left" | "right" | "middle" | null {
  if (b === 0) return "left";
  if (b === 1) return "middle";
  if (b === 2) return "right";
  return null;
}

export interface TransferItem {
  key: string;
  id: number;
  name: string;
  direction: "send" | "receive";
  transferred: number;
  total: number;
  done: boolean;
  error: string | null;
  path: string | null;
}

export function baseName(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  const index = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  return index >= 0 ? trimmed.slice(index + 1) : trimmed;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function mergeFileEvent(previous: TransferItem[], ev: RemoteFileEvent): TransferItem[] {
  const key = `${ev.direction}:${ev.id}:${ev.name}`;
  const index = previous.findIndex((item) => item.key === key);
  const next: TransferItem = {
    key,
    id: ev.id,
    name: ev.name,
    direction: ev.direction,
    transferred: ev.transferred,
    total: ev.total,
    done: ev.done,
    error: ev.error,
    path: ev.path ?? (index >= 0 ? previous[index].path : null),
  };
  if (index < 0) return [...previous, next].slice(-30);
  const copy = previous.slice();
  copy[index] = next;
  return copy;
}

/** 创建一个演示用传输项（仅 IS_MOCK）。 */
export function makeMockTransfer(
  target: FileTarget,
  id: number,
  path: string
): TransferItem {
  const name = baseName(path) || path;
  const total = 256 * 1024 * ((id % 4) + 1);
  return {
    key: `${target}:send:${id}:${name}`,
    id,
    name,
    direction: "send",
    transferred: 0,
    total,
    done: false,
    error: null,
    path: null,
  };
}

export function TransferList({ items, testId }: { items: TransferItem[]; testId: string }) {
  const t = useT();
  if (!items.length) return null;
  return (
    <div className="remote-file-list" data-testid={testId}>
      {items.map((item) => {
        const pct =
          item.done || item.error
            ? 100
            : item.total > 0
              ? Math.min(100, Math.round((item.transferred / item.total) * 100))
              : 0;
        const receiving = item.direction === "receive";
        return (
          <div
            className={`remote-file-item ${item.error ? "failed" : item.done ? "done" : ""}`}
            key={item.key}
          >
            <div className="remote-file-line">
              <span className="remote-file-icon">
                {receiving ? <IconDownload size={13} /> : <IconUpload size={13} />}
              </span>
              <span className="remote-file-name" title={item.name}>
                {item.name}
              </span>
              <span className="remote-file-state">
                {item.error
                  ? receiving
                    ? t("接收失败")
                    : t("发送失败")
                  : item.done
                    ? receiving
                      ? t("已接收")
                      : t("已发送")
                    : receiving
                      ? t("正在接收")
                      : t("正在发送")}
              </span>
            </div>
            <div className="remote-file-bar">
              <span
                style={{ width: `${pct}%` }}
                className={item.error ? "failed" : item.done ? "done" : ""}
              />
            </div>
            <div className="remote-file-meta">
              <span>
                {formatBytes(item.transferred)} / {formatBytes(item.total)}
              </span>
              {item.error && <span className="remote-file-error">{item.error}</span>}
              {item.done && receiving && item.path && (
                <span title={item.path}>{t("保存到：{path}", { path: item.path })}</span>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}
