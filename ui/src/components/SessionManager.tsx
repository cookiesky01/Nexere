import { IconAlert, IconClose, IconDesktop, IconFolder, IconTerminal } from "./Icons";
import { useT } from "../i18n";

type TabKind = "terminal" | "files" | "vnc" | "rdp";

type TabRow = {
  key: string;
  hostId: string;
  kind: TabKind;
  state?: "connecting" | "ready" | "failed" | "disconnected";
  detail?: string;
};

type HostRow = {
  id: string;
  name?: string;
  username?: string;
  hostname: string;
  port: number;
};

function kindIcon(kind: TabKind) {
  if (kind === "terminal") return <IconTerminal size={14} />;
  if (kind === "files") return <IconFolder size={14} />;
  return <IconDesktop size={14} />;
}

export default function SessionManager({
  tabs,
  hosts,
  activeKey,
  layout,
  onSelect,
  onClose,
  onDismiss,
}: {
  tabs: TabRow[];
  hosts: HostRow[];
  activeKey: string | null;
  layout: (string | null)[];
  onSelect: (key: string) => void;
  onClose: (key: string) => void;
  onDismiss: () => void;
}) {
  const t = useT();
  const KIND_LABEL: Record<TabKind, string> = {
    terminal: t("终端"),
    files: t("文件"),
    vnc: t("桌面"),
    rdp: t("桌面"),
  };
  const STATE_LABEL: Record<string, string> = {
    connecting: t("连接中"),
    ready: t("已连接"),
    failed: t("连接失败"),
    disconnected: t("已断开"),
  };
  return (
    <div className="modal-mask" onMouseDown={onDismiss}>
      <div
        className="modal narrow"
        role="dialog"
        aria-modal="true"
        aria-label={t("会话管理")}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="modal-head">
          <h3>
            {t("会话管理")}
            <span className="session-count">{t("共 {n} 个会话", { n: tabs.length })}</span>
          </h3>
          <button className="icon-btn" onClick={onDismiss} title={t("关闭")}>
            <IconClose size={14} />
          </button>
        </div>
        <div className="session-list">
          {tabs.length === 0 && <div className="session-empty">{t("没有打开的会话")}</div>}
          {tabs.map((tab) => {
            const host = hosts.find((h) => h.id === tab.hostId);
            const name = host?.name?.trim() || host?.hostname || t("主机");
            const active = tab.key === activeKey;
            const inSplit = layout.includes(tab.key);
            return (
              <div
                key={tab.key}
                className={`session-item${active ? " active" : ""}`}
                data-testid="session-item"
                data-session-key={tab.key}
                onClick={() => onSelect(tab.key)}
              >
                <span className="session-icon">{kindIcon(tab.kind)}</span>
                <div className="session-info">
                  <div className="session-title">
                    <strong>{name}</strong>
                    <span className="session-kind">{KIND_LABEL[tab.kind]}</span>
                    {active && <span className="session-badge current">{t("当前")}</span>}
                    {inSplit && <span className="session-badge split">{t("分屏中")}</span>}
                    {tab.state === "failed" && (
                      <span className="session-badge failed">
                        <IconAlert size={11} />
                        {t("连接失败")}
                      </span>
                    )}
                  </div>
                  <div className="session-meta">
                    {host ? `${host.username}@${host.hostname}:${host.port}` : tab.hostId}
                    {tab.state && tab.state !== "failed" && (
                      <>
                        {" · "}
                        {STATE_LABEL[tab.state]}
                      </>
                    )}
                    {tab.detail && ` · ${tab.detail}`}
                  </div>
                </div>
                <button
                  className="icon-btn tiny session-close"
                  title={t("关闭会话")}
                  aria-label={t("关闭会话")}
                  onClick={(e) => {
                    e.stopPropagation();
                    onClose(tab.key);
                  }}
                >
                  <IconClose size={12} />
                </button>
              </div>
            );
          })}
        </div>
        <div className="session-foot">
          <button className="btn" onClick={onDismiss}>
            {t("关闭")}
          </button>
        </div>
      </div>
    </div>
  );
}
