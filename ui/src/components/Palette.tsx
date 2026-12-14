/**
 * 命令面板（Ctrl+K）。
 *
 * 侧栏几十台主机时，用鼠标找比打字慢得多。这里把「连接某台机器」和几个高频动作
 * 放进同一个搜索框：输入 `prod` 直接回车就连，输入 `主题` 直接切。
 *
 * 键盘约定：↑↓ 选择、Enter 执行、Esc 关闭。不做分组折叠，扁平列表更快。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import type { Host } from "../types";
import { useT, useLang } from "../i18n";
import { IconDesktop, IconCloudFolder, IconSearch, IconTerminal, IconTransfer } from "./Icons";

interface Action {
  id: string;
  label: string;
  hint?: string;
  group: "动作" | "主机";
  icon?: "terminal" | "vnc" | "folder" | "transfer";
  run: () => void;
}

interface Props {
  hosts: Host[];
  onClose: () => void;
  onOpenHost: (h: Host) => void;
  onAddHost: () => void;
  onSettings: () => void;
  onToggleTheme: () => void;
  onLock: () => void;
  onHelp: () => void;
}

function hostIcon(p: Host["protocol"]) {
  switch (p) {
    case "vnc":
      return <IconDesktop size={14} />;
    case "ftp":
    case "ftps":
      return <IconCloudFolder size={14} />;
    case "sftp":
      return <IconTransfer size={14} />;
    default:
      return <IconTerminal size={14} />;
  }
}

export default function Palette({
  hosts,
  onClose,
  onOpenHost,
  onAddHost,
  onSettings,
  onToggleTheme,
  onLock,
  onHelp,
}: Props) {
  const t = useT();
  const lang = useLang();
  const [q, setQ] = useState("");
  const [idx, setIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  const items = useMemo<Action[]>(() => {
    const actions: Action[] = [
      { id: "add", label: t("新增主机"), group: "动作", hint: "N", run: onAddHost },
      { id: "settings", label: t("打开设置"), group: "动作", hint: t("偏好与安全"), run: onSettings },
      { id: "theme", label: t("切换亮 / 暗主题"), group: "动作", run: onToggleTheme },
      { id: "lock", label: t("立即锁定凭据库"), group: "动作", hint: "Ctrl L", run: onLock },
      { id: "help", label: t("查看快捷键"), group: "动作", hint: "?", run: onHelp },
    ];
    const hostItems: Action[] = hosts.map((h) => ({
      id: h.id,
      label: h.name,
      hint: `${h.username}@${h.hostname}:${h.port}${h.jump ? t(" · 经跳板") : ""}`,
      group: "主机" as const,
      run: () => onOpenHost(h),
    }));

    const k = q.trim().toLowerCase();
    const filteredActions = k ? actions.filter((a) => a.label.toLowerCase().includes(k)) : actions;
    const filteredHosts = !k
      ? hostItems
      : hostItems.filter((a) => a.label.toLowerCase().includes(k) || (a.hint ?? "").toLowerCase().includes(k));

    return [...filteredHosts, ...filteredActions];
  }, [q, hosts, onAddHost, onOpenHost, onLock, onSettings, onToggleTheme, onHelp, lang]);

  useEffect(() => setIdx(0), [q]);

  // 选中项滚进视野：只滚列表容器，避免整页跟着跳
  useEffect(() => {
    const el = listRef.current?.querySelector<HTMLElement>(`[data-i="${idx}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [idx]);

  const exec = (a: Action | undefined) => {
    if (!a) return;
    a.run();
    onClose();
  };

  return (
    <div className="palette-mask" onMouseDown={onClose}>
      <div
        className="palette"
        role="dialog"
        aria-modal="true"
        aria-label={t("命令面板")}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="palette-input">
          <IconSearch size={15} />
          <input
            ref={inputRef}
            value={q}
            placeholder={t("搜索主机，或输入动作…")}
            spellCheck={false}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                onClose();
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                setIdx((i) => Math.min(i + 1, items.length - 1));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setIdx((i) => Math.max(i - 1, 0));
              } else if (e.key === "Enter") {
                e.preventDefault();
                exec(items[idx]);
              }
            }}
          />
          <span className="palette-kbd">ESC</span>
        </div>

        <div className="palette-list" ref={listRef}>
          {items.length === 0 && <div className="palette-empty">{t("没有匹配项")}</div>}
          {items.map((a, i) => {
            const host = a.group === "主机" ? hosts.find((h) => h.id === a.id) : null;
            return (
              <button
                key={`${a.group}-${a.id}`}
                data-i={i}
                className={`palette-item ${i === idx ? "on" : ""}`}
                onMouseEnter={() => setIdx(i)}
                onClick={() => exec(a)}
              >
                <span className="palette-ico">
                  {host ? hostIcon(host.protocol) : <IconSearch size={14} />}
                </span>
                <span className="palette-label">{a.label}</span>
                {a.hint && <span className="palette-hint">{a.hint}</span>}
              </button>
            );
          })}
        </div>

        <div className="palette-foot">
          <span>{t("↑↓ 选择")}</span>
          <span>{t("Enter 执行")}</span>
          <span>{t("Esc 关闭")}</span>
        </div>
      </div>
    </div>
  );
}