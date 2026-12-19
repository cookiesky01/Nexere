/**
 * 运维工具台：批量执行 / 系统监控 / 隧道与密钥。
 *
 * 三块能力放在同一个页面里，用顶部分段切换，因为它们的使用场景是连着的：
 * 先看监控发现某台机器不对 → 选中一批机器跑诊断命令 → 需要连数据库时开条隧道。
 * 分成三个侧栏入口反而要多点两次。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import { InspectPanel, LogPanel } from "./OpsExtra";
import { loadAuto, saveAuto, type AutoTunnel } from "../autotunnels";
import type {
  BatchDone,
  BatchItem,
  Host,
  KeyInfo,
  Metrics,
  TunnelInfo,
} from "../types";
import {
  IconAlert,
  IconArrowLeft,
  IconClose,
  IconCopy,
  IconLink,
  IconPlus,
  IconRefresh,
  IconServer,
  IconTerminal,
  IconClock,
  IconFile,
} from "./Icons";

type Tab = "batch" | "monitor" | "tunnels" | "inspect" | "logs";

interface Props {
  hosts: Host[];
  /** 侧栏多选“批量执行”预选的主机 id；普通进入为 null */
  seedHosts?: string[] | null;
  onToast: (msg: string) => void;
  /** 退出运维工具台，回到终端/标签视图 */
  onBack?: () => void;
}

const fmtBytes = (n: number) => {
  if (!n) return "0 B";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  let v = n;
  while (v >= 1024 && i < u.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${u[i]}`;
};

/** KB 数转人类可读（内存、磁盘都按 KB 给） */
const fmtKb = (kb: number) => fmtBytes(kb * 1024);

const fmtDuration = (secs: number, t: (key: string, vars?: Record<string, string | number>) => string) => {
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  if (d > 0) return t("{d} 天 {h} 小时", { d, h });
  if (h > 0) return t("{h} 小时 {m} 分", { h, m });
  return t("{m} 分", { m });
};

const pct = (a: number, b: number) => (b > 0 ? Math.min(100, (a / b) * 100) : 0);

// ------------------------------------------------------------------ 批量执行

function BatchPanel({
  hosts,
  initialSelected,
}: {
  hosts: Host[];
  initialSelected?: string[] | null;
}) {
  const t = useT();
  const [sel, setSel] = useState<Set<string>>(
    () => new Set((initialSelected ?? []).filter((id) => hosts.some((h) => h.id === id)))
  );
  const [cmd, setCmd] = useState("uptime && free -h | head -3");
  const [conc, setConc] = useState(6);
  const [job, setJob] = useState<string | null>(null);
  const [items, setItems] = useState<Record<string, BatchItem>>({});
  const [done, setDone] = useState<BatchDone | null>(null);
  const [targets, setTargets] = useState<string[]>([]);
  const [canceling, setCanceling] = useState(false);
  const [filter, setFilter] = useState("");
  const [err, setErr] = useState("");
  const jobRef = useRef<string | null>(null);
  jobRef.current = job;
  const startingRef = useRef(false);
  const pendingItems = useRef<Map<string, BatchItem[]>>(new Map());
  const pendingDone = useRef<Map<string, BatchDone>>(new Map());

  useEffect(() => {
    let alive = true;
    let un1: (() => void) | undefined;
    let un2: (() => void) | undefined;
    api.onBatchProgress((item) => {
      if (!alive) return;
      if (item.jobId === jobRef.current) {
        setItems((prev) => ({ ...prev, [item.hostId]: item }));
        return;
      }
      // 事件可能早于 batchExec 返回，先按 jobId 缓冲，拿到 id 后回放
      if (startingRef.current && !jobRef.current) {
        const list = pendingItems.current.get(item.jobId) ?? [];
        list.push(item);
        pendingItems.current.set(item.jobId, list);
      }
    }).then((u) => (alive ? (un1 = u) : u()));
    api.onBatchDone((d) => {
      if (!alive) return;
      if (d.jobId === jobRef.current) {
        setDone(d);
        setJob(null);
        return;
      }
      if (startingRef.current && !jobRef.current) {
        pendingDone.current.set(d.jobId, d);
      }
    }).then((u) => (alive ? (un2 = u) : u()));
    return () => {
      alive = false;
      un1?.();
      un2?.();
    };
  }, []);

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

  const toggle = (id: string) =>
    setSel((prev) => {
      const next = new Set(prev);
      next.has(id) ? next.delete(id) : next.add(id);
      return next;
    });

  const run = async () => {
    if (job || startingRef.current) return;
    if (sel.size === 0) {
      setErr(t("请至少选择一台主机"));
      return;
    }
    const ids = [...sel];
    startingRef.current = true;
    try {
      setErr("");
      setItems({});
      setDone(null);
      setTargets(ids);
      const id = await api.batchExec(ids, cmd, conc);
      jobRef.current = id;
      const buffered: Record<string, BatchItem> = {};
      for (const it of pendingItems.current.get(id) ?? []) buffered[it.hostId] = it;
      const finished = pendingDone.current.get(id);
      pendingItems.current.clear();
      pendingDone.current.clear();
      setItems(buffered);
      if (finished) {
        setDone(finished);
        jobRef.current = null;
        setJob(null);
      } else {
        setJob(id);
      }
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    } finally {
      startingRef.current = false;
    }
  };

  const cancel = async () => {
    if (!job) return;
    setCanceling(true);
    try {
      await api.batchCancel(job);
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    } finally {
      setCanceling(false);
    }
  };

  const results = Object.values(items);
  const running = job !== null;
  const rowIds = targets.length ? targets : [...sel];

  return (
    <div className="ops-split">
      <div className="ops-side">
        <div className="ops-side-head">
          <span>{t("主机")} · {sel.size}/{hosts.length}</span>
          <div className="ops-side-actions">
            <button
              className="btn tiny"
              onClick={() => setSel(new Set(shown.map((h) => h.id)))}
            >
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
              <input
                type="checkbox"
                checked={sel.has(h.id)}
                onChange={() => toggle(h.id)}
              />
              <span className="ops-dot" data-ok={items[h.id]?.ok} />
              <span className="ops-hname">{h.name}</span>
              <span className="ops-haddr">{h.username}@{h.hostname}</span>
            </label>
          ))}
          {shown.length === 0 && <div className="ops-empty">{t("没有匹配的主机")}</div>}
        </div>
      </div>

      <div className="ops-main">
        <div className="ops-toolbar">
          <span className="ops-title">{t("批量执行")}</span>
          <span className="ops-hint">
            {t("命令在各主机独立执行，互不影响")}
          </span>
          <label className="ops-inline">
            {t("并发")}
            <input
              className="input ops-num"
              type="number"
              min={1}
              max={32}
              value={conc}
              onChange={(e) => setConc(Math.max(1, Math.min(32, Number(e.target.value) || 1)))}
            />
          </label>
        </div>

        <textarea
          className="input ops-cmd"
          spellCheck={false}
          placeholder={t("要执行的命令，支持多行，例如：\nuname -a\nsystemctl status nginx --no-pager")}
          value={cmd}
          onChange={(e) => setCmd(e.target.value)}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
              e.preventDefault();
              if (!running) void run();
            }
          }}
        />

        <div className="ops-runbar">
          {running ? (
            <button className="btn danger" disabled={canceling} onClick={() => void cancel()}>
              {canceling ? t("正在取消…") : t("取消")}
            </button>
          ) : (
            <button className="btn primary" onClick={run}>
              {t("在 {n} 台主机上执行", { n: sel.size })}
            </button>
          )}
          <span className="kbd-hint">Ctrl Enter</span>
          {done && (
            <span className="ops-summary">
              <b className="ok">{done.ok}</b> {t("成功")} ·{" "}
              <b className="bad">{done.fail}</b> {t("失败")}
              {done.cancelled ? ` · ${t("已取消")}` : ""}
            </span>
          )}
          {running && (
            <span className="ops-summary">
              {t("进行中")} {results.length}/{targets.length}
            </span>
          )}
        </div>

        {err && (
          <div className="ops-banner bad">
            <IconAlert size={13} /> {err}
          </div>
        )}

        <div className="ops-results">
          {rowIds.length === 0 && results.length === 0 && (
            <div className="ops-empty big">
              <IconTerminal size={28} />
              <p>{t("选择目标主机并输入命令，回车执行")}</p>
              <p className="dim">
                {t("常用：uptime、df -h、systemctl status nginx、docker ps")}
              </p>
            </div>
          )}
          {rowIds.map((hid) => {
            const h = hosts.find((x) => x.id === hid);
            const it = items[hid];
            return (
              <div key={hid} className={`ops-result${it ? (it.ok ? " ok" : " bad") : ""}`}>
                <div className="ops-result-head">
                  <span className="ops-dot" data-ok={it?.ok} />
                  <b>{h?.name ?? hid}</b>
                  <span className="ops-haddr">{h?.hostname}</span>
                  {it && (
                    <span className="ops-meta">
                      {it.error ? t("连接失败") : `exit ${it.exitCode ?? "?"}`} · {it.ms} ms
                    </span>
                  )}
                  {!it && running && <span className="ops-meta pulse">{t("执行中…")}</span>}
                  {!it && !running && targets.length > 0 && (
                    <span className="ops-meta">{t("未执行")}</span>
                  )}
                </div>
                {it?.error && <pre className="ops-out err">{it.error}</pre>}
                {it?.stdout && <pre className="ops-out">{it.stdout}</pre>}
                {it?.stderr && <pre className="ops-out warn">{it.stderr}</pre>}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

// ------------------------------------------------------------------ 系统监控

/** 迷你折线：只画最近 60 个点，不引图表库 */
function Spark({ data, max = 100, color }: { data: number[]; max?: number; color: string }) {
  if (data.length < 2) return <div className="spark" />;
  const w = 240;
  const h = 44;
  const step = w / (data.length - 1);
  const pts = data
    .map((v, i) => `${(i * step).toFixed(1)},${(h - (Math.min(v, max) / max) * h).toFixed(1)}`)
    .join(" ");
  return (
    <svg className="spark" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none">
      <polyline points={pts} fill="none" stroke={color} strokeWidth="1.6" />
    </svg>
  );
}

function Gauge({
  label,
  value,
  sub,
  color,
}: {
  label: string;
  value: number;
  sub: string;
  color?: string;
}) {
  const v = Math.max(0, Math.min(100, value));
  return (
    <div className="gauge">
      <div className="gauge-top">
        <span>{label}</span>
        <b>{v.toFixed(1)}%</b>
      </div>
      <div className="gauge-bar">
        <i
          style={{
            width: `${v}%`,
            background: color ?? (v > 85 ? "var(--bad, #f85149)" : v > 65 ? "var(--warn)" : "var(--ok)"),
          }}
        />
      </div>
      <div className="gauge-sub">{sub}</div>
    </div>
  );
}

function MonitorPanel({ hosts, active = true }: { hosts: Host[]; active?: boolean }) {
  const t = useT();
  const [hostId, setHostId] = useState(hosts[0]?.id ?? "");
  const [m, setM] = useState<Metrics | null>(null);
  const [err, setErr] = useState("");
  const [live, setLive] = useState(true);
  const [cpuHist, setCpuHist] = useState<number[]>([]);
  const [memHist, setMemHist] = useState<number[]>([]);
  const [loading, setLoading] = useState(false);
  const seq = useRef(0);

  useEffect(() => {
    if (!hostId && hosts[0]) setHostId(hosts[0].id);
  }, [hosts, hostId]);

  const pull = useCallback(async () => {
    if (!hostId) return;
    const mySeq = ++seq.current;
    setLoading(true);
    try {
      const r = await api.sysMetrics(hostId);
      if (seq.current !== mySeq) return;
      setM(r);
      setErr(r.raw && r.os !== "Linux" ? r.raw : "");
      if (r.os === "Linux") {
        setCpuHist((h) => [...h.slice(-59), r.cpuPercent]);
        setMemHist((h) => [...h.slice(-59), pct(r.memUsedKb, r.memTotalKb)]);
      }
    } catch (e: any) {
      if (seq.current !== mySeq) return;
      setErr(String(e?.message ?? e));
    } finally {
      if (seq.current === mySeq) setLoading(false);
    }
  }, [hostId]);

  useEffect(() => {
    seq.current++;
    setM(null);
    setCpuHist([]);
    setMemHist([]);
    return () => {
      seq.current++;
    };
  }, [hostId]);

  useEffect(() => {
    if (active) void pull();
  }, [active, pull]);

  useEffect(() => {
    if (!live || !active) return;
    const timer = setInterval(pull, 3000);
    return () => clearInterval(timer);
  }, [live, pull, active]);

  if (hosts.length === 0)
    return <div className="ops-empty big">{t("还没有主机，先在左侧新增一台")}</div>;

  if (err && !m)
    return (
      <div className="ops-empty big">
        <IconAlert size={26} />
        <p>{t("采集失败")}</p>
        <pre className="ops-out err">{err}</pre>
      </div>
    );

  const cpu = m?.cpuPercent ?? 0;
  const memPct = m ? pct(m.memUsedKb, m.memTotalKb) : 0;
  const swapPct = m && m.swapTotalKb > 0 ? pct(m.swapUsedKb, m.swapTotalKb) : 0;

  return (
    <div className="mon">
      <div className="ops-toolbar">
        <select
          className="input ops-select"
          value={hostId}
          onChange={(e) => setHostId(e.target.value)}
        >
          {hosts.map((h) => (
            <option key={h.id} value={h.id}>
              {h.name} · {h.hostname}
            </option>
          ))}
        </select>
        <button className="btn" onClick={pull} disabled={loading}>
          <IconRefresh size={13} /> {t("刷新")}
        </button>
        <label className="ops-inline">
          <input type="checkbox" checked={live} onChange={(e) => setLive(e.target.checked)} />
          {t("每 3 秒自动刷新")}
        </label>
        {m && (
          <span className="ops-hint">
            {m.os} {m.kernel} · {m.hostname} · {t("已运行")} {fmtDuration(m.uptimeSecs, t)}
          </span>
        )}
      </div>

      {m?.raw && m.os !== "Linux" && <div className="ops-banner warn">{m.raw}</div>}

      <div className="mon-gauges">
        <div className="mon-card">
          <Gauge
            label="CPU"
            value={cpu}
            sub={`${m?.cores ?? 0} ${t("核")} · ${t("负载")} ${m?.load1.toFixed(2) ?? "-"} / ${m?.load5.toFixed(2) ?? "-"} / ${m?.load15.toFixed(2) ?? "-"}`}
          />
          <div className="mon-legend">
            <span><i style={{ background: "var(--ok)" }} />user {m?.cpuUser.toFixed(1)}%</span>
            <span><i style={{ background: "var(--warn)" }} />sys {m?.cpuSys.toFixed(1)}%</span>
            <span><i style={{ background: "var(--border-strong)" }} />idle {m?.cpuIdle.toFixed(1)}%</span>
          </div>
          <Spark data={cpuHist} color="var(--accent)" />
        </div>

        <div className="mon-card">
          <Gauge
            label={t("内存")}
            value={memPct}
            sub={`${fmtKb(m?.memUsedKb ?? 0)} / ${fmtKb(m?.memTotalKb ?? 0)} · ${t("可用")} ${fmtKb(m?.memAvailKb ?? 0)}`}
          />
          <Gauge
            label="Swap"
            value={swapPct}
            sub={
              m && m.swapTotalKb > 0
                ? `${fmtKb(m.swapUsedKb)} / ${fmtKb(m.swapTotalKb)}`
                : t("未启用")
            }
          />
          <Spark data={memHist} color="var(--accent)" />
        </div>

        <div className="mon-card">
          <div className="mon-net">
            <div>
              <span className="dim">↓ {t("接收")}</span>
              <b>{fmtBytes(m?.netRxBps ?? 0)}/s</b>
              <em>{t("累计")} {fmtBytes(m?.netRxTotal ?? 0)}</em>
            </div>
            <div>
              <span className="dim">↑ {t("发送")}</span>
              <b>{fmtBytes(m?.netTxBps ?? 0)}/s</b>
              <em>{t("累计")} {fmtBytes(m?.netTxTotal ?? 0)}</em>
            </div>
          </div>
          <div className="mon-disks">
            {(m?.disks ?? []).map((d) => (
              <div key={d.mount} className="disk">
                <div className="disk-top">
                  <b>{d.mount}</b>
                  <span>{fmtKb(d.used)} / {fmtKb(d.total)}</span>
                </div>
                <div className="gauge-bar">
                  <i
                    style={{
                      width: `${pct(d.used, d.total)}%`,
                      background: pct(d.used, d.total) > 90 ? "var(--bad,#f85149)" : "var(--accent)",
                    }}
                  />
                </div>
                <div className="disk-sub">{d.device} · {t("可用")} {fmtKb(d.avail)}</div>
              </div>
            ))}
            {(!m || m.disks.length === 0) && <div className="ops-empty">{t("没有拿到磁盘信息")}</div>}
          </div>
        </div>
      </div>

      <div className="mon-table">
        <div className="mon-table-head">
          <span>{t("进程")}</span>
          <span className="dim">{t("按 CPU 排序，取前 8")}</span>
        </div>
        <div className="mon-procs">
          <div className="mon-proc head">
            <span>PID</span>
            <span>{t("名称")}</span>
            <span>CPU</span>
            <span>{t("内存")}</span>
            <span>RSS</span>
          </div>
          {(m?.procs ?? []).map((p) => (
            <div key={p.pid} className="mon-proc">
              <span className="dim">{p.pid}</span>
              <span>{p.name}</span>
              <span>{p.cpu.toFixed(1)}%</span>
              <span>{p.mem.toFixed(1)}%</span>
              <span className="dim">{fmtKb(p.rssKb)}</span>
            </div>
          ))}
          {(!m || m.procs.length === 0) && <div className="ops-empty">{t("没有进程数据")}</div>}
        </div>
      </div>
    </div>
  );
}

// ------------------------------------------------------------------ 隧道

function TunnelPanel({ hosts, onToast }: { hosts: Host[]; onToast: (m: string) => void }) {
  const t = useT();
  const [list, setList] = useState<TunnelInfo[]>([]);
  const [hostId, setHostId] = useState(hosts[0]?.id ?? "");
  const [bindPort, setBindPort] = useState(13306);
  const [targetHost, setTargetHost] = useState("127.0.0.1");
  const [targetPort, setTargetPort] = useState(3306);
  const [auto, setAuto] = useState(false);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(() => {
    api.tunnelList().then(setList).catch(() => {});
  }, []);

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, 5000);
    return () => clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    if (!hostId && hosts[0]) setHostId(hosts[0].id);
  }, [hosts, hostId]);

  const create = async () => {
    if (!hostId) return onToast(t("先选一台主机"));
    if (!Number.isInteger(bindPort) || bindPort < 1024 || bindPort > 65535)
      return onToast(t("本地端口要在 1024–65535 之间"));
    const th = targetHost.trim();
    if (!th) return onToast(t("请填写远端地址"));
    if (/\s/.test(th)) return onToast(t("远端地址不能包含空格"));
    if (!Number.isInteger(targetPort) || targetPort < 1 || targetPort > 65535)
      return onToast(t("远端端口要在 1–65535 之间"));
    setBusy(true);
    try {
      const info = await api.tunnelStart(hostId, bindPort, th, targetPort, auto);
      if (auto) {
        const cfg: AutoTunnel = { hostId, bindPort, targetHost: th, targetPort };
        saveAuto([...loadAuto().filter((a) => a.bindPort !== bindPort), cfg]);
      }
      onToast(t("隧道已建立：{bind} → {target}", { bind: info.bind, target: info.target }));
      refresh();
    } catch (e: any) {
      onToast(String(e?.message ?? e));
    } finally {
      setBusy(false);
    }
  };

  const stop = async (id: string) => {
    try {
      await api.tunnelStop(id);
    } catch (e: any) {
      onToast(String(e?.message ?? e));
      return;
    }
    const cur = list.find((x) => x.id === id);
    if (cur?.auto) saveAuto(loadAuto().filter((a) => a.bindPort !== Number(cur.bind.split(":")[1])));
    refresh();
  };

  return (
    <div className="tun">
      <div className="tun-form">
        <div className="ops-toolbar">
          <span className="ops-title">{t("新建本地转发")}</span>
          <span className="ops-hint">{t("等价于 ssh -L，本地端口 → 远端地址")}</span>
        </div>
        <div className="tun-inputs">
          <label>
            {t("主机")}
            <select className="input" value={hostId} onChange={(e) => setHostId(e.target.value)}>
              {hosts.map((h) => (
                <option key={h.id} value={h.id}>{h.name}</option>
              ))}
            </select>
          </label>
          <label>
            {t("本地端口")}
            <input
              className="input"
              type="number"
              value={bindPort}
              onChange={(e) => setBindPort(Number(e.target.value) || 0)}
            />
          </label>
          <label>
            {t("远端地址")}
            <input
              className="input"
              value={targetHost}
              onChange={(e) => setTargetHost(e.target.value)}
              placeholder="127.0.0.1"
            />
          </label>
          <label>
            {t("远端端口")}
            <input
              className="input"
              type="number"
              value={targetPort}
              onChange={(e) => setTargetPort(Number(e.target.value) || 0)}
            />
          </label>
          <label className="tun-auto">
            <input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} />
            {t("解锁后自动建立")}
          </label>
          <button className="btn primary" onClick={create} disabled={busy}>
            <IconPlus size={13} /> {t("建立")}
          </button>
        </div>
      </div>

      <div className="tun-list">
        <div className="mon-table-head">
          <span>{t("活跃隧道")} · {list.length}</span>
          <button className="btn tiny" onClick={refresh}><IconRefresh size={12} /> {t("刷新")}</button>
        </div>
        {list.length === 0 && (
          <div className="ops-empty big">
            <IconLink size={26} />
            <p>{t("还没有隧道。上面填好端口点「建立」就行")}</p>
            <p className="dim">
              {t("例：本地 13306 → 远端 127.0.0.1:3306，然后本机客户端连 127.0.0.1:13306")}
            </p>
          </div>
        )}
        {list.map((x) => (
          <div key={x.id} className="tun-row">
            <span className="tun-bind">{x.bind}</span>
            <span className="tun-arrow">→</span>
            <span className="tun-target">{x.target}</span>
            <span className="tun-host">{x.hostName}</span>
            {x.auto && <span className="badge soft">{t("自动")}</span>}
            <button className="btn tiny danger" onClick={() => stop(x.id)}>
              <IconClose size={11} /> {t("停止")}
            </button>
          </div>
        ))}
      </div>

      <KeyPanel hosts={hosts} onToast={onToast} />
      <BackupPanel onToast={onToast} />
    </div>
  );
}

// ------------------------------------------------------------------ 密钥

function KeyPanel({ hosts, onToast }: { hosts: Host[]; onToast: (m: string) => void }) {
  const t = useT();
  const [name, setName] = useState("nexere_ed25519");
  const [comment, setComment] = useState("");
  const [key, setKey] = useState<KeyInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [pushTo, setPushTo] = useState("");

  useEffect(() => {
    if (!pushTo && hosts[0]) setPushTo(hosts[0].id);
  }, [hosts, pushTo]);

  const gen = async () => {
    setBusy(true);
    try {
      const k = await api.sshKeygen(name, comment);
      setKey(k);
      onToast(t("密钥已生成：{p}", { p: k.privatePath }));
    } catch (e: any) {
      onToast(String(e?.message ?? e));
    } finally {
      setBusy(false);
    }
  };

  const push = async () => {
    if (!key) return;
    if (!pushTo) return onToast(t("先选一台主机"));
    setBusy(true);
    try {
      const msg = await api.sshPushKey(pushTo, key.publicKey);
      onToast(msg);
    } catch (e: any) {
      onToast(String(e?.message ?? e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="keys">
      <div className="mon-table-head">
        <span>{t("SSH 密钥")}</span>
        <span className="dim">{t("生成 ed25519、一键装到远端，之后免密登录")}</span>
      </div>
      <div className="tun-inputs">
        <label>
          {t("文件名")}
          <input className="input" value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <label>
          {t("注释")}
          <input
            className="input"
            value={comment}
            onChange={(e) => setComment(e.target.value)}
            placeholder="zachary@laptop"
          />
        </label>
        <button className="btn" onClick={gen} disabled={busy}>
          {t("生成密钥")}
        </button>
        <label>
          {t("推送到")}
          <select className="input" value={pushTo} onChange={(e) => setPushTo(e.target.value)}>
            {hosts.map((h) => (
              <option key={h.id} value={h.id}>{h.name}</option>
            ))}
          </select>
        </label>
        <button className="btn primary" onClick={push} disabled={!key || busy}>
          <IconServer size={13} /> {t("装到远端")}
        </button>
      </div>

      {key && (
        <div className="key-out">
          <div className="key-meta">
            <span>{key.fingerprint}</span>
            <button
              className="btn tiny"
              onClick={() => {
                navigator.clipboard?.writeText(key.publicKey).then(
                  () => onToast(t("公钥已复制")),
                  () => {}
                );
              }}
            >
              <IconCopy size={11} /> {t("复制公钥")}
            </button>
          </div>
          <code className="key-pub">{key.publicKey}</code>
          <div className="dim key-path">{key.privatePath}</div>
        </div>
      )}
    </div>
  );
}

// ------------------------------------------------------------------ 备份

function BackupPanel({ onToast }: { onToast: (m: string) => void }) {
  const t = useT();
  const [path, setPath] = useState("~/nexere-backup.nxr");
  const [busy, setBusy] = useState(false);

  const exportVault = async () => {
    setBusy(true);
    try {
      const n = await api.vaultExport(path);
      onToast(t("已导出 {n} 字节到 {p}", { n, p: path }));
    } catch (e: any) {
      onToast(String(e?.message ?? e));
    } finally {
      setBusy(false);
    }
  };

  const importVault = async () => {
    if (!window.confirm(t("导入会覆盖当前凭据库（旧库自动备份为 .nxr.bak），继续？"))) return;
    setBusy(true);
    try {
      const msg = await api.vaultImport(path);
      onToast(msg);
    } catch (e: any) {
      onToast(String(e?.message ?? e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="backup">
      <div className="mon-table-head">
        <span>{t("配置备份")}</span>
        <span className="dim">
          {t("导出的文件本身就是加密的（Argon2id + AES-256-GCM），可以放网盘或私有仓库")}
        </span>
      </div>
      <div className="tun-inputs">
        <label style={{ flex: 1 }}>
          {t("文件路径")}
          <input className="input" value={path} onChange={(e) => setPath(e.target.value)} />
        </label>
        <button className="btn" onClick={exportVault} disabled={busy}>{t("导出")}</button>
        <button className="btn" onClick={importVault} disabled={busy}>{t("导入")}</button>
      </div>
    </div>
  );
}

// ------------------------------------------------------------------ 外壳

export default function OpsView({ hosts, seedHosts, onToast, onBack }: Props) {
  const t = useT();
  const [tab, setTab] = useState<Tab>("batch");

  return (
    <div className="ops">
      <div className="ops-head">
        {onBack && (
          <button
            className="icon-btn"
            onClick={onBack}
            title={t("返回终端")}
            aria-label={t("返回终端")}
          >
            <IconArrowLeft />
          </button>
        )}
        <div className="ops-tabs">
          <button className={tab === "batch" ? "on" : ""} onClick={() => setTab("batch")}>
            <IconTerminal size={13} /> {t("批量执行")}
          </button>
          <button className={tab === "monitor" ? "on" : ""} onClick={() => setTab("monitor")}>
            <IconServer size={13} /> {t("系统监控")}
          </button>
          <button className={tab === "tunnels" ? "on" : ""} onClick={() => setTab("tunnels")}>
            <IconLink size={13} /> {t("隧道与工具")}
          </button>
          <button className={tab === "inspect" ? "on" : ""} onClick={() => setTab("inspect")}>
            <IconClock size={13} /> {t("定时巡检")}
          </button>
          <button className={tab === "logs" ? "on" : ""} onClick={() => setTab("logs")}>
            <IconFile size={13} /> {t("日志聚合")}
          </button>
        </div>
        <span className="ops-head-hint">
          {hosts.length} {t("台主机")}
        </span>
      </div>

      <div className="ops-body">
        {/* 所有面板保持挂载、仅隐藏非当前页：批量/巡检/日志切标签不丢运行状态与结果 */}
        <div style={{ display: tab === "batch" ? "contents" : "none" }}>
          <BatchPanel hosts={hosts} initialSelected={seedHosts} />
        </div>
        <div style={{ display: tab === "monitor" ? "contents" : "none" }}>
          <MonitorPanel hosts={hosts} active={tab === "monitor"} />
        </div>
        <div style={{ display: tab === "tunnels" ? "contents" : "none" }}>
          <TunnelPanel hosts={hosts} onToast={onToast} />
        </div>
        <div style={{ display: tab === "inspect" ? "contents" : "none" }}>
          <InspectPanel hosts={hosts} />
        </div>
        <div style={{ display: tab === "logs" ? "contents" : "none" }}>
          <LogPanel hosts={hosts} />
        </div>
      </div>
    </div>
  );
}