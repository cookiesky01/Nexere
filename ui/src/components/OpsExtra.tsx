/**
 * 运维工具台的两个补充面板：**定时巡检** 与 **多机日志聚合**。
 *
 * 为什么单独放一个文件：`OpsView.tsx` 已经九百多行，再加两块会很难翻。
 * 这里的两个面板复用同一套 `ops-*` 样式，视觉上和批量执行是一体的。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import type { Host, InspectRun, LogChunk } from "../types";

/** 主机选择列。批量/巡检/日志三处都要，抽出来避免复制三遍。 */
function HostPicker({
  hosts,
  sel,
  setSel,
  dots,
}: {
  hosts: Host[];
  sel: Set<string>;
  setSel: (s: Set<string>) => void;
  dots?: Record<string, boolean | undefined>;
}) {
  const t = useT();
  const [filter, setFilter] = useState("");
  const shown = useMemo(() => {
    const k = filter.trim().toLowerCase();
    if (!k) return hosts;
    return hosts.filter(
      (h) =>
        h.name.toLowerCase().includes(k) ||
        h.hostname.toLowerCase().includes(k) ||
        h.group.toLowerCase().includes(k)
    );
  }, [hosts, filter]);

  const toggle = (id: string) => {
    const next = new Set(sel);
    next.has(id) ? next.delete(id) : next.add(id);
    setSel(next);
  };

  return (
    <div className="ops-side">
      <div className="ops-side-head">
        <span>
          {t("主机")} · {sel.size}/{hosts.length}
        </span>
        <div className="ops-side-actions">
          <button className="btn tiny" onClick={() => setSel(new Set(shown.map((h) => h.id)))}>
            {t("全选")}
          </button>
          <button className="btn tiny" onClick={() => setSel(new Set())}>
            {t("清空")}
          </button>
        </div>
      </div>
      <input
        className="input ops-filter"
        placeholder={t("过滤主机…")}
        value={filter}
        onChange={(e) => setFilter(e.target.value)}
      />
      <div className="ops-hostlist">
        {shown.map((h) => (
          <label key={h.id} className={`ops-hostrow${sel.has(h.id) ? " on" : ""}`}>
            <input type="checkbox" checked={sel.has(h.id)} onChange={() => toggle(h.id)} />
            <span className="ops-dot" data-ok={dots?.[h.id]} />
            <span className="ops-hname">{h.name}</span>
            <span className="ops-haddr">
              {h.username}@{h.hostname}
            </span>
          </label>
        ))}
        {shown.length === 0 && <div className="ops-empty">{t("没有匹配的主机")}</div>}
      </div>
    </div>
  );
}

const fmtTime = (ms: number) =>
  new Date(ms).toLocaleTimeString(undefined, { hour12: false });

// ------------------------------------------------------------------ 定时巡检

export function InspectPanel({ hosts }: { hosts: Host[] }) {
  const t = useT();
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [cmd, setCmd] = useState("uptime; free -m | head -2; df -h / | tail -1");
  const [every, setEvery] = useState(300);
  const [job, setJob] = useState<string | null>(null);
  const [jobEvery, setJobEvery] = useState<number | null>(null);
  const [stopping, setStopping] = useState(false);
  const [runs, setRuns] = useState<InspectRun[]>([]);
  const [err, setErr] = useState("");
  const aliveRef = useRef(true);

  // 挂上事件：每轮结果直接插到最前面，不用轮询
  useEffect(() => {
    let alive = true;
    aliveRef.current = true;
    let un: (() => void) | undefined;
    api.onInspectRun((r) => {
      if (!alive) return;
      setRuns((prev) => [r, ...prev].slice(0, 30));
    }).then((u) => (un = u));
    // 页面切回来时把历史捞一遍，避免"刷新后一片空白"
    api.inspectHistory().then((h) => alive && setRuns(h)).catch(() => {});
    api
      .inspectJobs()
      .then((ids) => {
        if (!alive || !ids.length) return;
        setJob(ids[0]);
        setJobEvery(null);
      })
      .catch(() => {});
    return () => {
      alive = false;
      aliveRef.current = false;
      un?.();
    };
  }, []);

  const start = async () => {
    if (job) return;
    if (sel.size === 0) {
      setErr(t("请至少选择一台主机"));
      return;
    }
    try {
      setErr("");
      const id = await api.inspectStart([...sel], cmd, every);
      if (!aliveRef.current) return;
      setJob(id);
      setJobEvery(every);
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    }
  };

  const stop = async () => {
    if (!job || stopping) return;
    setStopping(true);
    setErr("");
    try {
      await api.inspectStop(job);
      // 等后端真正结束在途一轮再放开"开始巡检"，避免旧轮结果/新任务混在一起
      for (let i = 0; i < 40; i++) {
        await new Promise((r) => setTimeout(r, 300));
        if (!aliveRef.current) return;
        try {
          const ids = await api.inspectJobs();
          if (!ids.includes(job)) {
            setJob(null);
            setJobEvery(null);
            return;
          }
        } catch {
          /* 单次查询失败继续等 */
        }
      }
      if (aliveRef.current) setErr(t("巡检仍在停止中，请稍候再试"));
    } catch (e: any) {
      if (aliveRef.current) setErr(String(e?.message ?? e));
    } finally {
      if (aliveRef.current) setStopping(false);
    }
  };

  const dotMap = useMemo(() => {
    const last = runs[0];
    const m: Record<string, boolean | undefined> = {};
    last?.items.forEach((i) => (m[i.hostId] = i.ok));
    return m;
  }, [runs]);

  return (
    <div className="ops-split">
      <HostPicker hosts={hosts} sel={sel} setSel={setSel} dots={dotMap} />
      <div className="ops-main">
        <div className="ops-toolbar">
          <span className="ops-title">{t("定时巡检")}</span>
          <span className="ops-hint">
            {job
              ? jobEvery
                ? t("巡检进行中，周期 {n} 秒", { n: jobEvery })
                : t("巡检进行中")
              : t("按设定间隔周期性执行同一批命令")}
          </span>
          <label className="ops-inline">
            {t("间隔")}
            <input
              className="input ops-num"
              type="number"
              min={15}
              max={86400}
              value={every}
              disabled={!!job}
              onChange={(e) => setEvery(Math.max(15, Math.min(86400, Number(e.target.value) || 60)))}
            />
            {t("秒")}
          </label>
        </div>

        <textarea
          className="input ops-cmd"
          spellCheck={false}
          value={cmd}
          disabled={!!job}
          onChange={(e) => setCmd(e.target.value)}
          placeholder={t("每轮在每台主机上执行的命令")}
        />

        <div className="ops-runbar">
          {job ? (
            <button className="btn" disabled={stopping} onClick={() => void stop()}>
              {stopping ? t("正在停止…") : t("停止巡检")}
            </button>
          ) : (
            <button className="btn primary" onClick={start}>
              {t("开始巡检")}
            </button>
          )}
          {err && <span className="ops-err">{err}</span>}
          <div className="spacer" />
          <span className="ops-hint">{t("最近 {n} 轮", { n: runs.length })}</span>
        </div>

        <div className="ops-results">
          {runs.length === 0 && <div className="ops-empty">{t("暂无巡检记录")}</div>}
          {runs.map((r) => {
            const bad = r.items.filter((i) => !i.ok).length;
            return (
              <div className="card ops-card" key={r.id}>
                <div className="ops-card-head">
                  <span className="ops-card-name">{fmtTime(r.at)}</span>
                  <span className={`pill ${bad ? "warn" : "ok"}`}>
                    {bad ? t("{n} 台异常", { n: bad }) : t("全部正常")}
                  </span>
                  <div className="spacer" />
                  <code className="ops-card-cmd">{r.command}</code>
                </div>
                <div className="inspect-grid">
                  {r.items.map((i) => (
                    <div key={i.hostId} className={`inspect-item${i.ok ? "" : " bad"}`}>
                      <div className="inspect-head">
                        <span className={`ops-dot ${i.ok ? "ok" : "bad"}`} />
                        <span className="inspect-name">{i.name}</span>
                        <span className="ops-haddr">{t("{n} ms", { n: i.ms })}</span>
                      </div>
                      <pre className="inspect-out">{i.error ? i.error : i.stdout || i.stderr || "—"}</pre>
                    </div>
                  ))}
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

// ------------------------------------------------------------------ 日志聚合

export function LogPanel({ hosts }: { hosts: Host[] }) {
  const t = useT();
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [path, setPath] = useState("/var/log/syslog");
  const [lines, setLines] = useState(200);
  const [chunks, setChunks] = useState<LogChunk[] | null>(null);
  const [meta, setMeta] = useState<{ ids: string[]; path: string; lines: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [open, setOpen] = useState<Set<string>>(new Set());
  const wrap = useRef<HTMLDivElement>(null);

  const run = async () => {
    if (busy) return;
    if (sel.size === 0) {
      setErr(t("请至少选择一台主机"));
      return;
    }
    const ids = [...sel];
    try {
      setErr("");
      setBusy(true);
      const r = await api.logAggregate(ids, path, lines);
      setChunks(r);
      setMeta({ ids, path, lines });
      setOpen(new Set(r.map((c) => c.hostId)));
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    } finally {
      setBusy(false);
    }
  };

  const staleMeta = (() => {
    if (!meta) return false;
    const cur = [...sel].sort().join(",");
    const old = [...meta.ids].sort().join(",");
    return cur !== old || meta.path !== path || meta.lines !== lines;
  })();

  const toggle = (id: string) => {
    const n = new Set(open);
    n.has(id) ? n.delete(id) : n.add(id);
    setOpen(n);
  };

  return (
    <div className="ops-split">
      <HostPicker hosts={hosts} sel={sel} setSel={setSel} />
      <div className="ops-main">
        <div className="ops-toolbar">
          <span className="ops-title">{t("日志聚合")}</span>
          <span className="ops-hint">{t("同一日志文件的多主机横向对照")}</span>
        </div>

        <div className="ops-runbar">
          <input
            className="input ops-path"
            value={path}
            spellCheck={false}
            onChange={(e) => setPath(e.target.value)}
            placeholder="/var/log/nginx/error.log"
          />
          <label className="ops-inline">
            {t("行数")}
            <input
              className="input ops-num"
              type="number"
              min={1}
              max={5000}
              value={lines}
              onChange={(e) => setLines(Math.max(1, Math.min(5000, Number(e.target.value) || 200)))}
            />
          </label>
          <button className="btn primary" onClick={run} disabled={busy}>
            {busy ? t("读取中…") : t("抓取")}
          </button>
          {err && <span className="ops-err">{err}</span>}
        </div>

        <div className="ops-results" ref={wrap}>
          {chunks === null && <div className="ops-empty">{t("请选择主机与日志路径后执行检索")}</div>}
          {staleMeta && <div className="ops-hint">{t("上方勾选或参数已变更，以下为上次抓取结果")}</div>}
          {chunks?.map((c) => (
            <div className="card ops-card" key={c.hostId}>
              <button className="ops-card-head as-btn" onClick={() => toggle(c.hostId)}>
                <span className={`pill ${c.ok ? "ok" : "warn"}`}>{c.ok ? t("正常") : t("失败")}</span>
                <span className="ops-card-name">{c.name}</span>
                <div className="spacer" />
                <span className="ops-hint">
                  {t("{n} 行", { n: c.text ? c.text.split("\n").length : 0 })}
                </span>
              </button>
              {open.has(c.hostId) && <pre className="inspect-out tall">{c.text}</pre>}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}