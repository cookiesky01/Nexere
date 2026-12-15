/**
 * 终端顶栏的实时指标：CPU、内存、网卡速率各带一条迷你曲线。
 *
 * 为什么自己画 SVG 而不引图表库：三条线一共六十个点，
 * 为它拉一个 300KB 的依赖不划算，而且动画和配色还得跟着主题走一遍。
 */
import { useEffect, useRef, useState } from "react";
import type { LiveMetrics } from "../types";
import { api } from "../api";
import { useT } from "../i18n";

/** 采样间隔。1 秒够敏感，又不至于让远端主机一直起 ps/df */
const INTERVAL = 2000;
const POINTS = 40;

function Spark({
  data,
  color,
  max,
}: {
  data: number[];
  color: string;
  max?: number;
}) {
  const w = 46;
  const h = 14;
  const top = Math.max(max ?? 0, ...data, 1);
  if (data.length < 2) {
    return <svg width={w} height={h} className="spark" />;
  }
  const step = w / (POINTS - 1);
  const offset = (POINTS - data.length) * step;
  const pts = data
    .map((v, i) => {
      const x = offset + i * step;
      const y = h - (Math.min(v, top) / top) * (h - 2) - 1;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
  return (
    <svg width={w} height={h} className="spark" viewBox={`0 0 ${w} ${h}`}>
      <polyline
        points={pts}
        fill="none"
        style={{ stroke: color }}
        strokeWidth="1.2"
        strokeLinejoin="round"
        strokeLinecap="round"
      />
    </svg>
  );
}

function rate(n: number): string {
  if (n < 1024) return `${n} B/s`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB/s`;
  return `${(n / 1024 / 1024).toFixed(1)} MB/s`;
}

export default function MetricsBar({
  hostId,
  enabled = true,
}: {
  hostId: string;
  enabled?: boolean;
}) {
  const t = useT();
  const [m, setM] = useState<LiveMetrics | null>(null);
  const [cpu, setCpu] = useState<number[]>([]);
  const [mem, setMem] = useState<number[]>([]);
  const [net, setNet] = useState<number[]>([]);
  const [dead, setDead] = useState(false);
  const timer = useRef<number | null>(null);

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    setM(null);
    setCpu([]);
    setMem([]);
    setNet([]);
    setDead(false);
    // 用串行 setTimeout 而不是 setInterval：上一次采样没回来时绝不叠加请求
    const tick = async () => {
      try {
        const v = await api.liveMetrics(hostId);
        if (!alive) return;
        setM(v);
        setDead(false);
        setCpu((a) => [...a, v.cpu].slice(-POINTS));
        setMem((a) =>
          [...a, v.memTotal ? (v.memUsed / v.memTotal) * 100 : 0].slice(-POINTS)
        );
        setNet((a) => [...a, (v.rxBps + v.txBps) / 1024].slice(-POINTS));
      } catch {
        if (alive) setDead(true);
      } finally {
        if (alive) timer.current = window.setTimeout(tick, INTERVAL);
      }
    };
    void tick();
    return () => {
      alive = false;
      if (timer.current) window.clearTimeout(timer.current);
    };
  }, [hostId, enabled]);

  if (!enabled) return null;
  if (dead) {
    return (
      <span className="metrics-bar muted" title={t("指标采集失败，主机可能已断开")}>
        {t("指标不可用")}
      </span>
    );
  }
  if (!m) return <span className="metrics-bar muted">{t("采样中…")}</span>;

  return (
    <span className="metrics-bar" title={t("每 2 秒采样一次 /proc")}>
      <span className="mb-item">
        <em>CPU</em>
        <b>{m.cpu.toFixed(0)}%</b>
        <Spark data={cpu} color="var(--accent)" max={100} />
      </span>
      <span className="mb-item">
        <em>MEM</em>
        <b>{m.memTotal ? ((m.memUsed / m.memTotal) * 100).toFixed(0) : 0}%</b>
        <Spark data={mem} color="var(--ok)" max={100} />
      </span>
      <span className="mb-item">
        <em>NET</em>
        <b>{rate(m.rxBps + m.txBps)}</b>
        <Spark data={net} color="var(--tk-n, #79c0ff)" />
      </span>
    </span>
  );
}