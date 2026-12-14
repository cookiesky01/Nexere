/**
 * `~/.ssh/config` 导入向导。
 *
 * 流程刻意做成"先看再导"：解析结果先摊在表格里，用户勾哪台导哪台，
 * 通配 Host 与未展开的 Include 会单独提示，而不是悄悄丢掉。
 *
 * 跳板机的处理：
 * - 如果 config 里的 `ProxyJump jump` 指向同文件里的另一条 Host，且那条也被勾选，
 *   就直接复用它作为跳板；
 * - 如果没勾选，导入时会**自动补一条**跳板主机（名字后面标「跳板」），
 *   否则这台机器导入进来也连不上。
 */
import { useEffect, useMemo, useState } from "react";
import { api } from "../api";
import { t, useT } from "../i18n";
import type { Host, SshConfigEntry, SshConfigReport } from "../types";
import { IconAlert, IconClose, IconDownload, IconServer } from "./Icons";

interface Props {
  /** 导入完成后回调，让外层刷新主机列表 */
  onDone: (added: number) => void;
  onClose: () => void;
}

let uid = 0;
function newId(prefix: string) {
  uid += 1;
  return `${prefix}-${Date.now().toString(36)}-${uid}`;
}

function toHost(e: SshConfigEntry, jump: Host | null, nameSuffix = ""): Host {
  return {
    id: newId(e.name),
    name: e.name + nameSuffix,
    group: "ssh-config",
    hostname: e.hostname,
    port: e.port,
    username: e.username,
    auth: e.identityFile
      ? { kind: "key", path: e.identityFile, passphrase: null }
      : { kind: "password", password: "" },
    tags: [],
    note: t("从 ~/.ssh/config 导入"),
    protocol: "ssh",
    jump,
  };
}

export default function SshImport({ onDone, onClose }: Props) {
  const t = useT();
  const [report, setReport] = useState<SshConfigReport | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    api
      .importSshConfig()
      .then((r) => {
        if (!alive) return;
        setReport(r);
        // 默认全选，但已经存在的同名主机不勾（外层没传列表，导入时再跳过）
        setPicked(new Set(r.hosts.map((h) => h.name)));
      })
      .catch((e) => alive && setErr(String(e)));
    return () => {
      alive = false;
    };
  }, []);

  const entries = report?.hosts ?? [];
  const needJump = useMemo(() => {
    const auto: string[] = [];
    for (const e of entries) {
      if (!picked.has(e.name)) continue;
      if (e.jumpAlias && !picked.has(e.jumpAlias) && !auto.includes(e.jumpAlias)) {
        auto.push(e.jumpAlias);
      }
    }
    return auto;
  }, [entries, picked]);

  const toggle = (name: string) => {
    setPicked((s) => {
      const next = new Set(s);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
  };

  const allOn = entries.length > 0 && picked.size === entries.length;

  const doImport = async () => {
    if (!report) return;
    setBusy(true);
    setErr(null);
    try {
      // 先建好在本次导入范围内的主机原型，供跳板引用
      const byName = new Map<string, Host>();
      const queue: Host[] = [];

      const build = (e: SshConfigEntry, suffix = ""): Host => toHost(e, null, suffix);

      for (const e of entries) {
        if (!picked.has(e.name)) continue;
        const h = build(e);
        byName.set(e.name, h);
        queue.push(h);
      }

      // 补跳板：被引用但没勾选的，自动补一条，名字后加「（跳板）」
      for (const alias of needJump) {
        const e = entries.find((x) => x.name === alias);
        if (!e) continue;
        const jh = build(e, t("（跳板）"));
        byName.set(alias, jh);
        queue.push(jh);
      }

      // 第二次遍历补上 jump 关系（此时所有跳板都在 byName 里了）
      for (const e of entries) {
        if (!picked.has(e.name) || !e.jumpAlias) continue;
        const self = byName.get(e.name);
        const jump = byName.get(e.jumpAlias);
        // 跳板自己不能再挂跳板，否则会绕成环
        if (self && jump && jump !== self) self.jump = { ...jump };
      }

      for (const h of queue) await api.addHost(h);
      onDone(queue.length);
      onClose();
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal wide"
        role="dialog"
        aria-modal="true"
        aria-label={t("导入 SSH 配置")}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="modal-head">
          <h3>{t("从 SSH config 导入")}</h3>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            <IconClose />
          </button>
        </div>

        <div className="modal-body">
          {err && (
            <div className="imp-error">
              <IconAlert size={14} />
              <span>{err}</span>
            </div>
          )}

          {!report && !err && <div className="imp-loading dim">{t("正在读取 ~/.ssh/config…")}</div>}

          {report && (
            <>
              <div className="imp-src mono dim">
                {report.path ?? t("~/.ssh/config（未找到文件）")}
              </div>

              {entries.length === 0 && (
                <div className="imp-empty">
                  <IconServer size={26} />
                  <strong>{t("没有可导入的主机")}</strong>
                  <span className="dim">
                    {t("文件不存在、为空，或只写了通配 Host。也可以手动逐台添加。")}
                  </span>
                </div>
              )}

              {entries.length > 0 && (
                <>
                  <div className="imp-bar">
                    <label className="imp-check">
                      <input
                        type="checkbox"
                        checked={allOn}
                        onChange={() =>
                          setPicked(allOn ? new Set() : new Set(entries.map((h) => h.name)))
                        }
                      />
                      <span>{t("全选")}</span>
                    </label>
                    <span className="spacer" />
                    <span className="dim">
                      {t("选中 {n} / {m} 台", { n: picked.size, m: entries.length })}
                      {needJump.length > 0 && t(" · 将自动补 {n} 台跳板", { n: needJump.length })}
                    </span>
                  </div>

                  <div className="imp-list">
                    <div className="imp-row head">
                      <span />
                      <span>{t("名称")}</span>
                      <span>{t("地址")}</span>
                      <span>{t("认证")}</span>
                      <span>{t("跳板")}</span>
                    </div>
                    {entries.map((e) => (
                      <label
                        key={e.name}
                        className={`imp-row ${picked.has(e.name) ? "on" : ""}`}
                      >
                        <input
                          type="checkbox"
                          checked={picked.has(e.name)}
                          onChange={() => toggle(e.name)}
                        />
                        <span className="imp-name">
                          {e.name}
                          {e.aliases.length > 1 && (
                            <span className="imp-alias dim">
                              {" "}
                              +{e.aliases.length - 1}
                            </span>
                          )}
                        </span>
                        <span className="mono dim">
                          {e.username ? `${e.username}@` : ""}
                          {e.hostname}:{e.port}
                        </span>
                        <span className="mono dim imp-auth">
                          {e.identityFile ? (
                            <span title={e.identityFile}>
                              {t("密钥")} {e.identityFile.split("/").pop()}
                            </span>
                          ) : (
                            t("待填密码")
                          )}
                        </span>
                        <span className="dim">{e.jumpAlias ?? e.proxyJump ?? "—"}</span>
                      </label>
                    ))}
                  </div>
                </>
              )}

              {(report.notes.length > 0 || report.skipped.length > 0) && (
                <div className="imp-notes">
                  {report.skipped.length > 0 && (
                    <div>
                      <span className="imp-tag">{t("跳过通配")}</span>
                      <span className="mono dim">{report.skipped.join("  ")}</span>
                    </div>
                  )}
                  {report.notes.map((n) => (
                    <div key={n} className="dim">
                      · {n}
                    </div>
                  ))}
                </div>
              )}

              <div className="imp-hint dim">
                {t('没有 IdentityFile 的条目会先存成"待填密码"，编辑主机时补上密码即可；跳板只解析本文件内的别名，`user@host:port` 这种内联写法需要手填。')}
              </div>
            </>
          )}
        </div>

        <div className="modal-foot">
          <button className="btn ghost" onClick={onClose}>
            {t("取消")}
          </button>
          <span className="spacer" />
          <button
            className="btn primary"
            disabled={busy || picked.size === 0}
            onClick={doImport}
          >
            {busy ? (
              t("导入中…")
            ) : (
              <>
                <IconDownload size={14} />
                {t("导入 {n} 台", { n: picked.size + needJump.length })}
              </>
            )}
          </button>
        </div>
      </div>
    </div>
  );
}