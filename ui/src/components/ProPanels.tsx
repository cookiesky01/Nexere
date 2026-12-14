/**
 * 设置面板里的「高级」分区：AI 助手、版本检查、配置同步、审计留痕。
 *
 * 单独成文件的原因：这四块都要各自发请求、各自有加载与错误状态，
 * 直接塞进 SettingsDialog 会让那个组件从"读得懂"变成"翻不动"。
 */
import { useEffect, useState } from "react";
import type { AuditEntry, Bookmark, Settings, UpdateInfo } from "../types";
import { api } from "../api";
import { useT } from "../i18n";
import { APP_VERSION } from "../version";
import { IconClose, IconRefresh, IconTrash } from "./Icons";

// ------------------------------------------------------------------ AI 助手

/** 密钥读自 `~/.nexere/secrets.json`，不进 localStorage，也不随同步包外传。 */
export function AiSection({
  settings,
  onChange,
}: {
  settings: Settings;
  onChange: (s: Settings) => void;
}) {
  const t = useT();
  const [key, setKey] = useState("");
  const [saved, setSaved] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    api.secretGet("aiKey").then(setKey).catch(() => {});
  }, []);

  const saveKey = async () => {
    try {
      await api.secretSet("aiKey", key.trim());
      setSaved(true);
      setErr(null);
      setTimeout(() => setSaved(false), 1800);
    } catch (e) {
      setErr(String(e));
    }
  };

  return (
    <div className="pro-section">
      <div className="pro-section-title">{t("AI 命令行助手")}</div>
      <div className="setting-row">
        <div>
          <div className="setting-name">{t("接口地址")}</div>
          <div className="setting-desc">
            {t("OpenAI 兼容地址，例如 https://api.openai.com/v1，也支持本地 Ollama")}
          </div>
        </div>
        <input
          className="pro-input"
          placeholder="https://api.openai.com/v1"
          value={settings.aiBaseUrl}
          onChange={(e) => onChange({ ...settings, aiBaseUrl: e.target.value })}
          spellCheck={false}
        />
      </div>
      <div className="setting-row">
        <div>
          <div className="setting-name">{t("模型")}</div>
          <div className="setting-desc">{t("留空使用 gpt-4o-mini")}</div>
        </div>
        <input
          className="pro-input"
          placeholder="gpt-4o-mini"
          value={settings.aiModel}
          onChange={(e) => onChange({ ...settings, aiModel: e.target.value })}
          spellCheck={false}
        />
      </div>
      <div className="setting-row">
        <div>
          <div className="setting-name">{t("API 密钥")}</div>
          <div className="setting-desc">
            {t("仅保存在本机 ~/.nexere/secrets.json（权限 600），不上传、不同步")}
          </div>
        </div>
        <div className="pro-inline">
          <input
            className="pro-input"
            type="password"
            placeholder="sk-…"
            value={key}
            onChange={(e) => setKey(e.target.value)}
            spellCheck={false}
          />
          <button className="btn small" onClick={saveKey}>
            {saved ? t("已保存") : t("保存")}
          </button>
        </div>
      </div>
      {err && <div className="pro-error">{err}</div>}
    </div>
  );
}

// ------------------------------------------------------------------ 版本检查

/** 手动更新入口：GitHub 访问不畅时从百度网盘取安装包（提取码 2026）。 */
const MANUAL_UPDATE_URL =
  "https://pan.baidu.com/s/1t4VF3ucYG6mdZS7T1IoHNQ?pwd=2026";

export function UpdateSection({ settings }: { settings: Settings }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [err, setErr] = useState<string | null>(null);

  const current = APP_VERSION;
  const check = async () => {
    setBusy(true);
    setErr(null);
    try {
      setInfo(await api.checkUpdate(settings.updateRepo, current));
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="pro-section">
      <div className="pro-section-title">{t("版本")}</div>
      <div className="setting-row">
        <div>
          <div className="setting-name">
            {t("当前版本")} {current}
          </div>
          <div className="setting-desc">
            {info ? (
              <>
                <div>
                  {info.hasUpdate
                    ? t("发现新版本 {v}", { v: info.latest })
                    : t("已是最新版本 {v}", { v: current })}
                </div>
                <div>
                  {t("从 GitHub Releases 查询更新（{repo}），不经过任何中转服务", {
                    repo: settings.updateRepo,
                  })}
                </div>
              </>
            ) : (
              t("从 GitHub Releases 查询更新（{repo}），不经过任何中转服务", {
                repo: settings.updateRepo,
              })
            )}
          </div>
        </div>
        <button className="btn small" onClick={check} disabled={busy}>
          <IconRefresh size={14} />
          {busy ? t("检查中…") : t("检查更新")}
        </button>
      </div>
      {info?.hasUpdate && info.url && (
        <div className="pro-note">
          <a href={info.url} target="_blank" rel="noreferrer">
            {t("前往下载页")}
          </a>
          {info.notes && <pre className="pro-pre">{info.notes}</pre>}
        </div>
      )}
      <div className="pro-note">
        <a href={MANUAL_UPDATE_URL} target="_blank" rel="noreferrer">
          {t("手动更新（百度网盘，提取码 2026）")}
        </a>
        <div className="setting-desc">
          {t("如果 GitHub 访问不畅，可手动下载安装包覆盖安装；提取码 2026。")}
        </div>
      </div>
      {err && <div className="pro-error">{err}</div>}
    </div>
  );
}

// ------------------------------------------------------------------ 配置同步

/**
 * 把凭据库导出成加密文件，推到用户自己的 WebDAV。
 *
 * 密文由凭据库生成，WebDAV 服务商只见到一串二进制，读不出主机清单。
 */
export function SyncSection() {
  const t = useT();
  const [url, setUrl] = useState("");
  const [user, setUser] = useState("");
  const [pass, setPass] = useState("");
  const [msg, setMsg] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api.secretGet("syncUrl").then(setUrl).catch(() => {});
    api.secretGet("syncUser").then(setUser).catch(() => {});
    api.secretGet("syncPass").then(setPass).catch(() => {});
  }, []);

  const persist = async () => {
    await api.secretSet("syncUrl", url.trim());
    await api.secretSet("syncUser", user.trim());
    await api.secretSet("syncPass", pass);
  };

  const push = async () => {
    setBusy(true);
    setErr(null);
    setMsg(null);
    try {
      await persist();
      // 导出到临时路径再读成 Base64：与手工"导出凭据库"同一份密文格式
      const home = await api.localHome();
      const tmp = await api.localJoin(home, "nexere-sync.kvault");
      const size = await api.vaultExport(tmp);
      const b64 = await api.fileToB64(tmp);
      await api.syncPush(url.trim(), user.trim(), pass, b64);
      setMsg(t("已上传，共 {n} 字节", { n: String(size) }));
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  };

  const pull = async () => {
    setBusy(true);
    setErr(null);
    setMsg(null);
    try {
      await persist();
      const b64 = await api.syncPull(url.trim(), user.trim(), pass);
      if (!b64.trim()) {
        setErr(t("远端没有可用的备份"));
        return;
      }
      const home = await api.localHome();
      const tmp = await api.localJoin(home, "nexere-pull.kvault");
      await api.b64ToFile(tmp, b64);
      const r = await api.vaultImport(tmp);
      setMsg(r);
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="pro-section">
      <div className="pro-section-title">{t("配置同步（自带 WebDAV）")}</div>
      <div className="setting-row">
        <div>
          <div className="setting-name">{t("备份地址")}</div>
          <div className="setting-desc">
            {t("指向一个 .kvault 文件，例如 https://dav.example.com/nexere/vault.kvault")}
          </div>
        </div>
        <input
          className="pro-input"
          placeholder="https://…/vault.kvault"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          spellCheck={false}
        />
      </div>
      <div className="setting-row">
        <div>
          <div className="setting-name">{t("用户名")}</div>
          <div className="setting-desc">{t("WebDAV 的 Basic 认证凭据")}</div>
        </div>
        <input
          className="pro-input"
          placeholder="user@example.com"
          value={user}
          onChange={(e) => setUser(e.target.value)}
          spellCheck={false}
        />
      </div>
      <div className="setting-row">
        <div>
          <div className="setting-name">{t("口令")}</div>
          <div className="setting-desc">{t("仅存本机 secrets.json，不写入同步包")}</div>
        </div>
        <input
          className="pro-input"
          type="password"
          placeholder="••••••••"
          value={pass}
          onChange={(e) => setPass(e.target.value)}
        />
      </div>
      <div className="setting-row">
        <div />
        <div className="pro-inline">
          <button className="btn small" onClick={push} disabled={busy || !url}>
            {t("上传备份")}
          </button>
          <button className="btn small" onClick={pull} disabled={busy || !url}>
            {t("从备份恢复")}
          </button>
        </div>
      </div>
      {msg && <div className="pro-note">{msg}</div>}
      {err && <div className="pro-error">{err}</div>}
    </div>
  );
}

// ------------------------------------------------------------------ 审计留痕

const KIND_LABEL: Record<string, string> = {
  connect: "连接",
  command: "命令",
  transfer: "传输",
  danger: "拦截",
  deploy: "部署",
  config: "配置",
};

export function AuditSection() {
  const t = useT();
  const [rows, setRows] = useState<AuditEntry[]>([]);
  const [busy, setBusy] = useState(false);

  const load = async () => {
    setBusy(true);
    try {
      setRows(await api.auditTail(200));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    load();
  }, []);

  const fmt = (ts: number) => {
    const d = new Date(ts);
    const p = (n: number) => String(n).padStart(2, "0");
    return `${d.getMonth() + 1}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
  };

  return (
    <div className="pro-section">
      <div className="pro-section-title">{t("审计留痕")}</div>
      <div className="setting-row">
        <div>
          <div className="setting-name">{t("最近 200 条操作")}</div>
          <div className="setting-desc">
            {t("记录连接、命令、文件传输与拦截事件，仅存本机")}
          </div>
        </div>
        <div className="pro-inline">
          <button className="btn small" onClick={load} disabled={busy}>
            <IconRefresh size={14} />
            {t("刷新")}
          </button>
          <button
            className="btn small"
            onClick={async () => {
              const dest = `nexere-audit-${Date.now()}.csv`;
              const n = await api.auditExport(dest);
              setRows((r) => r);
              // 导出成功后刷新一次，让用户看到落地位置
              alert(t("已导出 {n} 条到 {p}", { n: String(n), p: dest }));
            }}
          >
            {t("导出 CSV")}
          </button>
          <button
            className="btn small danger"
            onClick={async () => {
              if (!confirm(t("确认清空本机审计记录？此操作不可恢复"))) return;
              await api.auditClear();
              setRows([]);
            }}
          >
            <IconTrash size={14} />
          </button>
        </div>
      </div>
      <div className="audit-list">
        {rows.length === 0 && <div className="audit-empty">{t("暂无记录")}</div>}
        {rows.map((r, i) => (
          <div className={`audit-row ${r.ok ? "" : "bad"}`} key={`${r.ts}-${i}`}>
            <span className="audit-time">{fmt(r.ts)}</span>
            <span className="audit-kind">{t(KIND_LABEL[r.kind] ?? r.kind)}</span>
            <span className="audit-host">{r.host || r.hostId}</span>
            <span className="audit-detail">{r.detail}</span>
          </div>
        ))}
      </div>
    </div>
  );
}

export function BookmarkBar({
  hostId,
  onGo,
}: {
  hostId: string;
  onGo: (path: string) => void;
}) {
  const t = useT();
  const [items, setItems] = useState<Bookmark[]>([]);
  const [open, setOpen] = useState(false);

  const load = async () => {
    try {
      setItems(await api.bookmarksGet());
    } catch {
      setItems([]);
    }
  };

  useEffect(() => {
    load();
  }, [hostId]);

  const mine = items.filter((b) => b.hostId === hostId);

  return (
    <div className="bm-bar">
      <button className="bm-toggle" onClick={() => setOpen((v) => !v)}>
        {t("收藏")} {mine.length > 0 && <em>{mine.length}</em>}
      </button>
      {open && (
        <div className="bm-pop" onMouseLeave={() => setOpen(false)}>
          {mine.length === 0 && <div className="bm-empty">{t("当前主机还没有收藏路径")}</div>}
          {mine.map((b) => (
            <div className="bm-item" key={b.id}>
              <button
                className="bm-go"
                onClick={() => {
                  onGo(b.path);
                  setOpen(false);
                }}
                title={b.path}
              >
                {b.label}
                <span>{b.path}</span>
              </button>
              <button
                className="bm-del"
                title={t("移除")}
                onClick={async () => {
                  const next = items.filter((x) => x.id !== b.id);
                  setItems(next);
                  await api.bookmarksSet(next);
                }}
              >
                <IconClose size={12} />
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}