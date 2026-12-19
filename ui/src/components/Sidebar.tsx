/**
 * 主机侧栏：分组、搜索、右键菜单（编辑 / 删除 / 复制地址）。
 */
import { useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
import type { Host } from "../types";
import { copyText } from "../clipboard";
import { useT } from "../i18n";
import { APP_VERSION } from "../version";
import {
  IconActivity,
  IconCheck,
  IconCloudFolder,
  IconDesktop,
  IconDownload,
  IconGrid,
  IconKeyboard,
  IconLink,
  IconPlay,
  IconPlus,
  IconServer,
  IconSidebar,
  IconTerminal,
  IconTransfer,
  IconTrash,
} from "./Icons";

interface Props {
  hosts: Host[];
  activeId: string | null;
  onOpen: (host: Host) => void;
  onAdd: () => void;
  /** 打开 ~/.ssh/config 导入向导 */
  onImport: () => void;
  onEdit: (host: Host) => void;
  onDelete: (host: Host) => void;
  /** 打开命令面板（Ctrl+K） */
  onPalette: () => void;
  /** 打开应用市场（一键部署到当前主机） */
  onMarket: () => void;
  /** 应用市场是否正开着，用来高亮入口 */
  marketOpen: boolean;
  /** 打开运维工具（批量执行 / 监控 / 隧道） */
  onOps: () => void;
  opsOpen: boolean;
  /** 打开远程协助（共享本机屏幕 / 连接另一台电脑） */
  onRemote: () => void;
  remoteOpen: boolean;
  /** 侧栏是否收起（只留图标） */
  collapsed: boolean;
  onToggleCollapse: () => void;
  /** 多选后批量执行：打开运维台“批量执行”并预选这些主机 */
  onBatchExec: (ids: string[]) => void;
  /** 多选后批量删除：由 App 统一确认、关闭相关标签并逐台删除 */
  onBatchDelete: (ids: string[]) => void;
}

/** 按分组归并，未分组的排在最后。 */
function groupHosts(hosts: Host[]): [string, Host[]][] {
  const map = new Map<string, Host[]>();
  for (const h of hosts) {
    const key = h.group?.trim() || "未分组";
    if (!map.has(key)) map.set(key, []);
    map.get(key)!.push(h);
  }
  return [...map.entries()].sort((a, b) => {
    if (a[0] === "未分组") return 1;
    if (b[0] === "未分组") return -1;
    return a[0].localeCompare(b[0]);
  });
}

/** 协议决定行首图标：一眼看出这台是终端、桌面还是文件服务。 */
function protocolIcon(p: Host["protocol"]) {
  switch (p) {
    case "rdp":
    case "vnc":
      return <IconDesktop size={14} />;
    case "ftp":
    case "ftps":
      return <IconCloudFolder size={14} />;
    case "sftp":
      return <IconTransfer size={14} />;
    case "telnet":
    case "serial":
      return <IconServer size={14} />;
    default:
      return <IconTerminal size={14} />;
  }
}

/** 协议含义：中文原文交给 t() 翻，英文模式显示 "SSH Terminal" 这类 */
const PROTO_LABEL: Record<string, string> = {
  ssh: "SSH 终端",
  sftp: "SFTP 文件",
  ftp: "FTP 文件",
  ftps: "FTPS 文件",
  rdp: "RDP 桌面",
  vnc: "VNC 桌面",
  telnet: "Telnet",
  serial: "串口",
};

const DEFAULT_PORTS: Record<string, number> = {
  ssh: 22,
  sftp: 22,
  ftp: 21,
  ftps: 21,
  vnc: 5900,
  rdp: 3389,
  telnet: 23,
};

/** 复制/展示用的连接地址：串口只显示设备名，默认端口省略。 */
function hostAddress(h: Host): string {
  if (h.protocol === "serial") return h.hostname;
  const user = h.username ? `${h.username}@` : "";
  const port = h.port && h.port !== (DEFAULT_PORTS[h.protocol] ?? 0) ? `:${h.port}` : "";
  return `${user}${h.hostname}${port}`;
}

export default function Sidebar({
  hosts,
  activeId,
  onOpen,
  onAdd,
  onImport,
  onEdit,
  onDelete,
  onPalette,
  onMarket,
  marketOpen,
  onOps,
  opsOpen,
  onRemote,
  remoteOpen,
  collapsed,
  onToggleCollapse,
  onBatchExec,
  onBatchDelete,
}: Props) {
  const t = useT();
  const [q, setQ] = useState("");
  const [menu, setMenu] = useState<{ x: number; y: number; host: Host } | null>(null);
  /** 多选态：multi=复选框模式；selected 可跨分组、跨搜索保留 */
  const [multi, setMulti] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const anchorRef = useRef<string | null>(null);

  const filtered = useMemo(() => {
    const k = q.trim().toLowerCase();
    if (!k) return hosts;
    return hosts.filter(
      (h) =>
        h.name.toLowerCase().includes(k) ||
        h.hostname.toLowerCase().includes(k) ||
        h.username.toLowerCase().includes(k) ||
        h.tags.some((t) => t.toLowerCase().includes(k))
    );
  }, [hosts, q]);

  const groups = useMemo(() => groupHosts(filtered), [filtered]);

  // 主机被删/被筛掉后，保留的选中项必须仍然存在
  useEffect(() => {
    const alive = new Set(hosts.map((h) => h.id));
    setSelected((prev) => {
      const next = new Set([...prev].filter((id) => alive.has(id)));
      return next.size === prev.size ? prev : next;
    });
  }, [hosts]);

  // 侧栏收起时退出多选，避免批量条无处显示
  useEffect(() => {
    if (collapsed) {
      setMulti(false);
      setSelected(new Set());
      setMenu(null);
    }
  }, [collapsed]);

  // 右键菜单：点外面或按 Esc 关闭
  useEffect(() => {
    if (!menu) return;
    const onDown = (e: PointerEvent) => {
      const el = e.target as Element | null;
      if (el?.closest(".ctx-menu")) return;
      setMenu(null);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setMenu(null);
    };
    window.addEventListener("pointerdown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [menu]);

  const toggleOne = (id: string) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const clearSelection = () => {
    setSelected(new Set());
    setMulti(false);
    anchorRef.current = null;
  };

  const onRowClick = (h: Host, e: ReactMouseEvent) => {
    // 多选模式 / Ctrl·Cmd 点选 / Shift 范围选 都只改选择，不打开主机
    if (multi || e.ctrlKey || e.metaKey) {
      toggleOne(h.id);
      anchorRef.current = h.id;
      return;
    }
    if (e.shiftKey && anchorRef.current) {
      const ids = filtered.map((x) => x.id);
      const i = ids.indexOf(anchorRef.current);
      const j = ids.indexOf(h.id);
      if (i >= 0 && j >= 0) {
        const [a, b] = i <= j ? [i, j] : [j, i];
        setSelected((prev) => new Set([...prev, ...ids.slice(a, b + 1)]));
        anchorRef.current = h.id;
        return;
      }
    }
    clearSelection();
    onOpen(h);
  };

  const onRowMenu = (h: Host, e: ReactMouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    // 右键未选中的行：普通菜单（保留原有单机操作）；右键已选中的一批：批量菜单
    if (selected.size > 0 && !selected.has(h.id)) {
      setSelected(new Set());
      setMulti(false);
    }
    setMenu({
      x: Math.min(e.clientX, Math.max(8, window.innerWidth - 240)),
      y: Math.min(e.clientY, Math.max(8, window.innerHeight - 300)),
      host: h,
    });
  };

  const copyAddress = async (hostsToCopy: Host[]) => {
    const text = hostsToCopy.map(hostAddress).join("\n");
    try {
      await copyText(text);
    } catch {
      /* 复制失败不打断；终端/粘贴会提示 */
    }
  };

  const batchIds = hosts.filter((h) => selected.has(h.id)).map((h) => h.id);
  const showCheck = !collapsed && (multi || selected.size > 0);
  const menuIsBatch = menu !== null && selected.size > 0 && selected.has(menu.host.id);

  return (
    <aside
      className={`sidebar ${collapsed ? "collapsed" : ""}`}
      onClick={() => menu && setMenu(null)}
    >
      <div className="brand">
        <img
          className="brand-mark"
          src="/logo.png"
          alt="Nexere"
          onClick={() => collapsed && onToggleCollapse()}
          title={collapsed ? t("展开侧栏") : undefined}
        />
        <div className="brand-text">
          <div className="brand-name">Nexere</div>
          <div className="brand-sub">{t("运维台")} · {APP_VERSION}</div>
        </div>
        <div className="spacer" />
        {!collapsed && (
          <>
            <button
              className={`icon-btn${multi ? " on" : ""}`}
              title={t("多选")}
              aria-label={t("多选")}
              aria-pressed={multi}
              onClick={() =>
                setMulti((v) => {
                  const next = !v;
                  if (!next) {
                    setSelected(new Set());
                    anchorRef.current = null;
                  }
                  return next;
                })
              }
            >
              <IconCheck />
            </button>
            <button
              className="icon-btn"
              title={t("从 ~/.ssh/config 导入")}
              onClick={onImport}
            >
              <IconDownload />
            </button>
            <button className="icon-btn" title={t("新增主机")} onClick={onAdd}>
              <IconPlus />
            </button>
          </>
        )}
        <button
          className="icon-btn collapse-btn"
          title={collapsed ? t("展开侧栏") : t("收起侧栏")}
          onClick={onToggleCollapse}
        >
          <IconSidebar />
        </button>
      </div>

      <div className="search">
        <input
          placeholder={t("搜索主机 / IP / 用户 / 标签")}
          value={q}
          onChange={(e) => setQ(e.target.value)}
          spellCheck={false}
        />
      </div>

      {!collapsed && (multi || selected.size > 0) && (
        <div className="sb-batch" role="toolbar" aria-label={t("批量操作")}>
          <span className="sb-batch-info">
            {t("已选 {n} 台", { n: batchIds.length })}
          </span>
          <span className="spacer" />
          <button
            className="sb-batch-btn"
            disabled={batchIds.length === 0}
            title={t("打开运维台批量执行并预选这些主机")}
            onClick={() => onBatchExec(batchIds)}
          >
            <IconPlay size={11} /> {t("批量执行")}
          </button>
          <button
            className="sb-batch-btn danger"
            disabled={batchIds.length === 0}
            title={t("删除所选主机")}
            onClick={() => onBatchDelete(batchIds)}
          >
            <IconTrash size={11} /> {t("删除")}
          </button>
          <button
            className="sb-batch-btn quiet"
            onClick={clearSelection}
            title={t("取消选择")}
          >
            {t("取消")}
          </button>
        </div>
      )}

      <div className="host-list">
        {groups.length === 0 && (
          <div className="list-empty">
            {hosts.length === 0 ? (
              <>
                <p>{t("还没有主机")}</p>
                <button className="btn primary" onClick={onAdd}>
                  {t("添加第一台")}
                </button>
              </>
            ) : (
              <p>{t("没有匹配的主机")}</p>
            )}
          </div>
        )}
        {groups.map(([group, items]) => (
          <div key={group}>
            <div className="group-title">
              {group === "未分组" ? t("未分组") : group}
              <span className="group-count">{items.length}</span>
            </div>
            {items.map((h) => (
              <button
                key={h.id}
                className={`host-item ${h.id === activeId ? "active" : ""} ${selected.has(h.id) ? "selected" : ""}`}
                onClick={(e) => onRowClick(h, e)}
                onContextMenu={(e) => onRowMenu(h, e)}
                title={`${h.name} · ${hostAddress(h)}`}
                aria-pressed={selected.has(h.id) || undefined}
              >
                {showCheck && (
                  <span
                    className={`host-check${selected.has(h.id) ? " on" : ""}`}
                    role="checkbox"
                    aria-checked={selected.has(h.id)}
                    aria-label={t("选择主机 {name}", { name: h.name })}
                    onClick={(e) => {
                      e.stopPropagation();
                      toggleOne(h.id);
                      anchorRef.current = h.id;
                    }}
                  >
                    <IconCheck size={11} />
                  </span>
                )}
                <span
                  className={`host-badge proto-${h.protocol}`}
                  title={t(PROTO_LABEL[h.protocol] ?? h.protocol)}
                >
                  {protocolIcon(h.protocol)}
                  <span className="host-dot" />
                </span>
                <span className="host-meta">
                  <span className="host-name">{h.name}</span>
                  <span className="host-addr">
                    {h.username}@{h.hostname}
                    {h.port !== 22 && h.port !== 21 ? `:${h.port}` : ""}
                  </span>
                  {h.jump && (
                    <span className="host-jump">
                      <IconLink size={9} /> {t("经 {name}", { name: h.jump.name })}
                    </span>
                  )}
                </span>
              </button>
            ))}
          </div>
        ))}
      </div>

      <button
        className={`market-entry ${remoteOpen ? "on" : ""}`}
        onClick={onRemote}
        title={t("远程协助：共享本机屏幕或连接另一台电脑")}
      >
        <IconDesktop size={14} />
        {!collapsed && <span>{t("远程协助")}</span>}
      </button>

      <button
        className={`market-entry ${opsOpen ? "on" : ""}`}
        onClick={onOps}
        title={t("运维工具：批量执行、监控、隧道")}
      >
        <IconActivity size={14} />
        {!collapsed && <span>{t("运维工具")}</span>}
      </button>

      <button
        className={`market-entry ${marketOpen ? "on" : ""}`}
        onClick={onMarket}
        title={t("应用市场：一键部署到远端")}
      >
        <IconGrid size={14} />
        {!collapsed && <span>{t("应用市场")}</span>}
      </button>

      <div className="sidebar-foot">
        <span>{t("{n} 台主机", { n: hosts.length })}</span>
        <button className="kbd-hint" title={t("打开命令面板")} onClick={onPalette}>
          <IconKeyboard size={11} />
          Ctrl K
        </button>
      </div>

      {menu && (
        <div
          className="ctx-menu"
          style={{ left: menu.x, top: menu.y }}
          onClick={(e) => e.stopPropagation()}
        >
          {menuIsBatch ? (
            <>
              <div className="ctx-title">{t("已选 {n} 台主机", { n: batchIds.length })}</div>
              <button
                onClick={() => {
                  onBatchExec(batchIds);
                  setMenu(null);
                }}
              >
                <IconPlay size={13} /> {t("批量执行")}
              </button>
              <button
                onClick={() => {
                  void copyAddress(hosts.filter((x) => selected.has(x.id)));
                  setMenu(null);
                }}
              >
                {t("复制地址")}
              </button>
              <div className="ctx-sep" />
              <button
                className="danger"
                onClick={() => {
                  onBatchDelete(batchIds);
                  setMenu(null);
                }}
              >
                <IconTrash size={13} /> {t("删除已选")}
              </button>
              <button
                onClick={() => {
                  clearSelection();
                  setMenu(null);
                }}
              >
                {t("取消选择")}
              </button>
            </>
          ) : (
            <>
              <button
                onClick={() => {
                  onOpen(menu.host);
                  setMenu(null);
                }}
              >
                {t("连接")}
              </button>
              <button
                onClick={() => {
                  onEdit(menu.host);
                  setMenu(null);
                }}
              >
                {t("编辑")}
              </button>
              <button
                onClick={() => {
                  void copyAddress([menu.host]);
                  setMenu(null);
                }}
              >
                {t("复制地址")}
              </button>
              <div className="ctx-sep" />
              <button
                className="danger"
                onClick={() => {
                  if (window.confirm(t("删除主机「{name}」？", { name: menu.host.name })))
                    onDelete(menu.host);
                  setMenu(null);
                }}
              >
                {t("删除")}
              </button>
            </>
          )}
        </div>
      )}
    </aside>
  );
}