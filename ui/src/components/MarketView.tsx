/**
 * 应用市场：给远端一键装服务，再从本机直接打开。
 *
 * 交互上就三件事，别让用户想别的：
 * 1. 卡片上先告诉你"装了没、在不在跑"
 * 2. 没装就一个「安装」按钮，装的时候能暂停、能取消，日志实时滚
 * 3. 装好了按钮变成「打开」，点一下开一个窗口，地址是 `127.0.0.1:随机端口`
 *
 * 背后那条本地端口是 SSH 隧道，所以远端的 127.0.0.1:3080 只有你本机能访问，
 * 不需要把服务暴露到公网，也不用改防火墙。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, isTauri } from "../api";
import { copyText } from "../clipboard";
import type { Host, MarketApp, MarketProbe } from "../types";
import { useLang, useT } from "../i18n";
import {
  IconAlert,
  IconArrowLeft,
  IconCheck,
  IconClose,
  IconCopy,
  IconDetails,
  IconPower,
  IconRefresh,
  IconSearch,
  IconTransfer,
} from "./Icons";

interface Props {
  hosts: Host[];
  hostId: string | null;
  onHostChange: (id: string) => void;
  onError: (msg: string) => void;
  onToast?: (msg: string) => void;
  /** 退出应用市场，回到终端/标签视图 */
  onBack?: () => void;
}

/** 卡片左上角的图标块：没有品牌 SVG 时用缩写，比硬凑图标诚实 */
const ICON_TEXT: Record<string, string> = {
  docker: "D",
  baota: "宝",
  ai: "DS",
  node: "JS",
  code: "</>",
  monitor: "U",
  nginx: "N",
};

const CATS: [string, string][] = [
  ["all", "全部"],
  ["runtime", "运行时"],
  ["panel", "面板"],
  ["ai", "AI 工具"],
  ["web", "Web 服务"],
  ["monitor", "监控"],
];

/** 一次安装任务的前端状态 */
interface Job {
  id: string;
  hostId: string;
  appId: string;
  log: string;
  running: boolean;
  paused: boolean;
  canceling?: boolean;
  code?: number;
  error?: string;
  startedAt: number;
}

interface OpenedInfo {
  label?: string;
  forwardId: string;
  win?: Window | null;
}

interface PendingEvent {
  log: string;
  done?: { code: number; error?: string };
}

/**
 * 已经打开的服务窗口。放在模块级而不是组件内：
 * 切回终端/切换标签时 MarketView 会卸载，组件内的 Map 会丢失，
 * 再进市场就找不到已打开的窗口和隧道，导致重复开窗口、关不掉。
 */
const OPENED = new Map<string, OpenedInfo>();
const EMPTY_PROBES: Record<string, MarketProbe> = {};

export default function MarketView({
  hosts,
  hostId,
  onHostChange,
  onError,
  onToast,
  onBack,
}: Props) {
  const t = useT();
  const lang = useLang();
  const [apps, setApps] = useState<MarketApp[]>([]);
  const [probesByHost, setProbesByHost] = useState<
    Record<string, Record<string, MarketProbe>>
  >({});
  const [probeErrByHost, setProbeErrByHost] = useState<Record<string, string>>({});
  const [probing, setProbing] = useState(false);
  const [cat, setCat] = useState("all");
  const [q, setQ] = useState("");
  const [sel, setSel] = useState<string | null>(null);
  const [job, setJob] = useState<Job | null>(null);
  const [launching, setLaunching] = useState(false);
  const [stopping, setStopping] = useState<string | null>(null);
  /** 已打开的服务窗口（按 hostId:appId）：停止/关闭时能关掉对应窗口，不残留 */
  const openedRef = useRef<Map<string, OpenedInfo>>(OPENED);
  const [opened, setOpened] = useState<Record<string, { label?: string }>>(() => {
    const o: Record<string, { label?: string }> = {};
    const prefix = `${hostId ?? ""}:`;
    for (const [k, v] of OPENED) if (k.startsWith(prefix)) o[k] = { label: v.label };
    return o;
  });
  const logRef = useRef<HTMLPreElement>(null);
  const hostIdRef = useRef(hostId);
  hostIdRef.current = hostId;
  const probeSeq = useRef(0);
  const jobIdRef = useRef<string | null>(null);
  const pendingRef = useRef<Map<string, PendingEvent>>(new Map());
  const installingRef = useRef(false);
  const launchingRef = useRef(false);
  const probes = probesByHost[hostId ?? ""] ?? EMPTY_PROBES;
  const probeErr = probeErrByHost[hostId ?? ""] ?? "";
  const keyOf = (id: string) => `${hostId ?? ""}:${id}`;
  const forgetWindow = (key: string) => {
    openedRef.current.delete(key);
    setOpened((prev) => {
      if (!(key in prev)) return prev;
      const next = { ...prev };
      delete next[key];
      return next;
    });
  };

  // 没指定主机时先用第一台：市场一打开就该有内容，而不是一句"请选择"
  useEffect(() => {
    if (!hostId && hosts.length) onHostChange(hosts[0].id);
  }, [hostId, hosts, onHostChange]);

  // 目录是静态的，一次拿全
  useEffect(() => {
    api.marketApps().then(setApps).catch((e) => onError(String(e)));
  }, [onError]);

  // 切主机/卸载时作废在途探测，避免旧主机的慢响应覆盖新主机状态
  useEffect(() => {
    probeSeq.current++;
    setProbing(false);
  }, [hostId]);

  /** 探测当前主机的所有应用：串行跑，别一上来并发 7 条 SSH exec */
  const probeAll = useCallback(async () => {
    if (!hostId) return;
    const myHost = hostId;
    const mySeq = ++probeSeq.current;
    setProbing(true);
    const next: Record<string, MarketProbe> = {};
    let failed = 0;
    let firstErr = "";
    for (const a of apps) {
      if (probeSeq.current !== mySeq || hostIdRef.current !== myHost) return;
      try {
        next[a.id] = await api.marketProbe(myHost, a.id);
      } catch (e: any) {
        failed++;
        if (!firstErr) firstErr = String(e?.message ?? e);
      }
    }
    if (probeSeq.current !== mySeq || hostIdRef.current !== myHost) return;
    setProbesByHost((prev) => ({
      ...prev,
      [myHost]: { ...(prev[myHost] ?? {}), ...next },
    }));
    setProbeErrByHost((prev) => ({
      ...prev,
      [myHost]: failed
        ? failed === apps.length
          ? t("检测失败：{msg}", { msg: firstErr })
          : t("部分应用检测失败（{n} 个）：{msg}", { n: failed, msg: firstErr })
        : "",
    }));
    setProbing(false);
  }, [apps, hostId, t]);

  useEffect(() => {
    if (hostId && apps.length) void probeAll();
  }, [hostId, apps.length, probeAll]);

  // 安装事件：输出、pgid、结束。事件可能早于 marketInstall 返回，先缓冲再回放
  useEffect(() => {
    let alive = true;
    const un: (() => void)[] = [];
    const add = (p: Promise<() => void>) => {
      void p.then((u) => {
        if (alive) un.push(u);
        else u();
      });
    };
    add(
      api.onMarketOutput((jobId, chunk) => {
        if (jobIdRef.current === jobId) {
          setJob((j) =>
            j && j.id === jobId ? { ...j, log: (j.log + chunk).slice(-400_000) } : j
          );
          return;
        }
        if (!jobIdRef.current || installingRef.current) {
          const b = pendingRef.current.get(jobId) ?? { log: "" };
          b.log = (b.log + chunk).slice(-400_000);
          pendingRef.current.set(jobId, b);
        }
      })
    );
    add(
      api.onMarketPid((jobId, pgid) => {
        // 把远端进程组号交给后端，暂停/取消才有目标
        void api.marketBindPid(jobId, pgid).catch(() => {});
      })
    );
    add(
      api.onMarketDone((jobId, code, error) => {
        if (jobIdRef.current === jobId) {
          setJob((j) =>
            j && j.id === jobId
              ? { ...j, running: false, paused: false, canceling: false, code, error }
              : j
          );
          // 装完重新探一次，卡片状态立刻变
          void probeAll();
          return;
        }
        if (!jobIdRef.current || installingRef.current) {
          const b = pendingRef.current.get(jobId) ?? { log: "" };
          b.done = { code, error };
          pendingRef.current.set(jobId, b);
        }
      })
    );
    return () => {
      alive = false;
      un.forEach((f) => f());
    };
  }, [probeAll]);

  // 日志自动滚到底，但用户往上翻的时候别抢
  useEffect(() => {
    const el = logRef.current;
    if (!el) return;
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 60;
    if (nearBottom) el.scrollTop = el.scrollHeight;
  }, [job?.log]);

  const filtered = useMemo(() => {
    const k = q.trim().toLowerCase();
    return apps.filter((a) => {
      if (cat !== "all" && a.category !== cat) return false;
      if (!k) return true;
      return (
        a.name.toLowerCase().includes(k) ||
        a.tagline.toLowerCase().includes(k) ||
        a.id.includes(k)
      );
    });
  }, [apps, cat, q]);

  const current = apps.find((a) => a.id === sel) ?? null;
  const curProbe = sel ? probes[sel] : undefined;
  const curKey = current ? keyOf(current.id) : "";
  const curOpened = current ? !!opened[curKey] : false;

  const install = async (app: MarketApp) => {
    if (!hostId) return onError(t("先选一台主机"));
    if (job?.running || installingRef.current)
      return onError(t("已有安装任务进行中，请等待完成或先取消"));
    setSel(app.id);
    installingRef.current = true;
    jobIdRef.current = null;
    pendingRef.current.clear();
    try {
      const id = await api.marketInstall(hostId, app.id);
      const b = pendingRef.current.get(id);
      pendingRef.current.clear();
      jobIdRef.current = id;
      const host = hostId;
      setJob({
        id,
        hostId: host,
        appId: app.id,
        log: b?.log ?? "",
        running: !b?.done,
        paused: false,
        canceling: false,
        code: b?.done?.code,
        error: b?.done?.error,
        startedAt: Date.now(),
      });
      if (b?.done) void probeAll();
    } catch (e) {
      onError(String(e));
    } finally {
      installingRef.current = false;
    }
  };

  const ctl = async (action: "pause" | "resume" | "cancel") => {
    if (!job) return;
    try {
      await api.marketJobCtl(job.hostId, job.id, action);
      setJob((j) =>
        j && j.id === job.id
          ? {
              ...j,
              paused: action === "pause" ? true : action === "resume" ? false : j.paused,
              canceling: action === "cancel" ? true : j.canceling,
            }
          : j
      );
    } catch (e) {
      onError(String(e));
    }
  };

  const open = async (app: MarketApp) => {
    if (!hostId) return onError(t("先选一台主机"));
    if (launchingRef.current) return;
    const key = keyOf(app.id);
    const existing = openedRef.current.get(key);
    if (existing) {
      // 窗口还开着：再点「打开」只把已有窗口提到前台，不重复建隧道/窗口
      let alive = false;
      try {
        if (isTauri && existing.label) {
          const { WebviewWindow } = await import("@tauri-apps/api/webviewWindow");
          const w = await WebviewWindow.getByLabel(existing.label);
          if (w) {
            await w.setFocus();
            alive = true;
          }
        } else {
          if (existing.win && !existing.win.closed) {
            existing.win.focus();
            alive = true;
          }
        }
      } catch {
        alive = false;
      }
      if (alive) return;
      // 窗口已不在：清掉残留记录并释放旧转发后重新开
      forgetWindow(key);
      void api.marketClose(existing.forwardId).catch(() => {});
    }
    launchingRef.current = true;
    setLaunching(true);
    let forwardId: string | null = null;
    try {
      const r = await api.marketLaunch(hostId, app.id);
      forwardId = r.forwardId;
      const w = await openWindow(r.url, app.name, r.forwardId, () => {
        forgetWindow(key);
      });
      openedRef.current.set(key, {
        label: w.label,
        forwardId: r.forwardId,
        win: w.win ?? null,
      });
      setOpened((prev) => ({ ...prev, [key]: { label: w.label } }));
      onHostChange(hostId);
    } catch (e) {
      if (forwardId) void api.marketClose(forwardId).catch(() => {});
      onError(String(e));
    } finally {
      launchingRef.current = false;
      setLaunching(false);
    }
  };

  /** 关闭服务窗口（服务继续在远端运行） */
  const closeOpened = async (key: string) => {
    const info = openedRef.current.get(key);
    if (!info) return;
    try {
      if (isTauri && info.label) {
        const { WebviewWindow } = await import("@tauri-apps/api/webviewWindow");
        const w = await WebviewWindow.getByLabel(info.label);
        if (w) await w.close();
      } else {
        info.win?.close();
      }
    } catch {
      /* 窗口可能已被用户关掉，继续释放转发 */
    }
    await api.marketClose(info.forwardId).catch(() => {});
    forgetWindow(key);
  };

  const closeWindow = async (app: MarketApp) => {
    const key = keyOf(app.id);
    if (!openedRef.current.has(key)) return;
    try {
      await closeOpened(key);
      onToast?.(t("已关闭「{name}」窗口", { name: app.name }));
    } catch (e) {
      onError(String(e));
    }
  };

  /** 停止远端服务：成功后再关窗口/转发（后端已同时释放 host+app 转发） */
  const stop = async (app: MarketApp) => {
    if (!hostId) return onError(t("先选一台主机"));
    const key = keyOf(app.id);
    const host = hostId;
    setStopping(app.id);
    try {
      await api.marketStop(host, app.id);
      // 非 root / systemd 权限不足时停止脚本可能“返回成功但服务仍在跑”，这里以探针复核为准；
      // 进程退出可能稍慢，给几次退避重试，避免过早探针误报失败。
      let after: MarketProbe | null = null;
      let lastErr = "";
      for (let i = 0; i < 6; i++) {
        try {
          after = await api.marketProbe(host, app.id);
          lastErr = "";
        } catch (e: any) {
          after = null;
          lastErr = String(e?.message ?? e);
        }
        if (after && !after.running) break;
        if (after?.running && i < 5) {
          await new Promise((r) => setTimeout(r, 400));
        } else if (!after && i >= 1) {
          break;
        }
      }
      // 后端 market_stop 已回收转发；无论复核结果如何，窗口记录都不能继续指向死隧道
      await closeOpened(key);
      await probeAll();
      if (!after) {
        throw new Error(t("无法确认服务是否已停止：{msg}", { msg: lastErr || "—" }));
      }
      if (after.running) {
        throw new Error(t("停止失败：服务仍在运行，请检查主机权限"));
      }
      onToast?.(t("已停止「{name}」", { name: app.name }));
    } catch (e) {
      onError(String(e));
    } finally {
      setStopping(null);
    }
  };

  const catLabel = (c: string) => {
    const found = CATS.find(([k]) => k === c);
    return found ? t(found[1]) : c;
  };

  return (
    <div className="market">
      <div className="market-head">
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
        <div className="market-head-title">
          <h2>{t("应用市场")}</h2>
          <span className="sub">
            {t("在远端一键装好服务，再从本机直接打开——不需要公网 IP，也不用改防火墙")}
          </span>
        </div>
        <div className="spacer" />
        <select
          className="market-host"
          value={hostId ?? ""}
          disabled={!!job?.running}
          title={job?.running ? t("安装任务进行中，暂不能切换主机") : undefined}
          onChange={(e) => onHostChange(e.target.value)}
        >
          {!hostId && <option value="">{t("选择主机")}</option>}
          {hosts.map((h) => (
            <option key={h.id} value={h.id}>
              {h.name} · {h.hostname}
            </option>
          ))}
        </select>
        <button
          className="btn"
          onClick={() => void probeAll()}
          disabled={!hostId || probing}
          title={t("重新检测已安装的应用")}
        >
          <IconRefresh size={13} />
          {probing ? t("检测中…") : t("重新检测")}
        </button>
      </div>

      <div className="market-cats">
        {CATS.map(([k, label]) => (
          <button
            key={k}
            className={`chip ${cat === k ? "on" : ""}`}
            onClick={() => setCat(k)}
          >
            {t(label)}
          </button>
        ))}
        <div className="spacer" />
        <div className="market-search">
          <IconSearch size={12} />
          <input
            placeholder={t("搜索应用")}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            spellCheck={false}
          />
        </div>
      </div>

      {hostId && probeErr && (
        <div className="market-probe-err" role="alert">
          <IconAlert size={12} />
          <span>{probeErr}</span>
        </div>
      )}

      <div className="market-body">
        <div className="market-grid">
          {!hostId && (
            <div className="market-blank">
              <IconAlert size={20} />
              <span>{t("先在右上角选一台主机，才知道装到哪儿")}</span>
            </div>
          )}
          {hostId &&
            filtered.map((a) => {
              const p = probes[a.id];
              const busy = job?.appId === a.id && job.running && job.hostId === hostId;
              const anyInstalling = !!job?.running;
              const key = keyOf(a.id);
              const isOpened = !!opened[key];
              return (
                <div
                  key={a.id}
                  className={`app-card ${sel === a.id ? "on" : ""}`}
                  onClick={() => setSel(a.id)}
                >
                  <div className="app-icon" style={{ background: a.color }}>
                    {ICON_TEXT[a.icon] ?? a.name.slice(0, 1)}
                  </div>
                  <div className="app-main">
                    <div className="app-title">
                      <span className="app-name">
                        {lang === "en" && a.nameEn ? a.nameEn : a.name}
                      </span>
                      {p?.installed ? (
                        <span className={`badge ${p.running ? "ok" : ""}`}>
                          {p.running ? t("运行中") : t("已安装")}
                        </span>
                      ) : probing && !p ? (
                        <span className="badge">{t("检测中")}</span>
                      ) : (
                        <span className="badge mute">{t("未安装")}</span>
                      )}
                    </div>
                    <span className="app-tagline">
                      {lang === "en" && a.taglineEn ? a.taglineEn : a.tagline}
                    </span>
                    <div className="app-foot">
                      <span className="sub mono">
                        {a.port ? `:${p?.port ?? a.port}` : t("无常驻端口")}
                        {p?.version ? ` · ${p.version}` : ""}
                      </span>
                      <div className="spacer" />
                      <div className="app-actions">
                        {busy ? (
                          <span className="sub accent">{t("安装中…")}</span>
                        ) : p?.installed ? (
                          <>
                            <button
                              className="btn tiny primary"
                              disabled={launching || !a.port}
                              onClick={(e) => {
                                e.stopPropagation();
                                void open(a);
                              }}
                            >
                              {t("打开")}
                            </button>
                            {isOpened && (
                              <button
                                className="btn tiny"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void closeWindow(a);
                                }}
                              >
                                {t("关闭窗口")}
                              </button>
                            )}
                            {a.stop && p.running && (
                              <button
                                className="btn tiny app-stop"
                                disabled={stopping === a.id}
                                title={t("停止远端服务并关闭已打开的窗口")}
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void stop(a);
                                }}
                              >
                                {stopping === a.id ? t("停止中…") : t("停止")}
                              </button>
                            )}
                          </>
                        ) : (
                          <button
                            className="btn tiny"
                            disabled={anyInstalling}
                            title={anyInstalling ? t("有安装任务进行中") : undefined}
                            onClick={(e) => {
                              e.stopPropagation();
                              void install(a);
                            }}
                          >
                            {t("安装")}
                          </button>
                        )}
                      </div>
                    </div>
                  </div>
                </div>
              );
            })}
        </div>

        {current && (
          <aside className="market-detail">
            <div className="md-head">
              <div className="app-icon" style={{ background: current.color }}>
                {ICON_TEXT[current.icon] ?? current.name.slice(0, 1)}
              </div>
              <div className="md-title">
                <span className="app-name">
                  {lang === "en" && current.nameEn ? current.nameEn : current.name}
                </span>
                <span className="sub">{catLabel(current.category)}</span>
              </div>
              <button className="icon-btn tiny" onClick={() => setSel(null)}>
                <IconClose size={13} />
              </button>
            </div>

            <p className="md-tagline">
              {lang === "en" && current.taglineEn ? current.taglineEn : current.tagline}
            </p>

            <div className="md-rows">
              <div className="md-row">
                <span>{t("状态")}</span>
                <span>
                  {curProbe?.installed
                    ? curProbe.running
                      ? t("已安装 · 运行中")
                      : t("已安装 · 未运行")
                    : t("未安装")}
                </span>
              </div>
              <div className="md-row">
                <span>{t("版本")}</span>
                <span className="mono">{curProbe?.version ?? "—"}</span>
              </div>
              <div className="md-row">
                <span>{t("端口")}</span>
                <span className="mono">
                  {current.port ? `127.0.0.1:${curProbe?.port ?? current.port}` : "—"}
                </span>
              </div>
              <div className="md-row">
                <span>{t("占用")}</span>
                <span>
                  {lang === "en" && current.sizeHintEn ? current.sizeHintEn : current.sizeHint}
                </span>
              </div>
              <div className="md-row">
                <span>{t("权限")}</span>
                <span>
                  {current.needsRoot ? t("需要 root 或免密 sudo") : t("当前用户即可")}
                </span>
              </div>
            </div>

            <div className="md-actions">
              <div className="app-actions">
                {curProbe?.installed ? (
                  <>
                    <button
                      className="btn primary"
                      disabled={launching || !current.port}
                      onClick={() => void open(current)}
                    >
                      <IconTransfer size={13} />
                      {launching ? t("正在建立隧道…") : t("打开服务")}
                    </button>
                    {curOpened && (
                      <button className="btn" onClick={() => void closeWindow(current)}>
                        <IconClose size={13} />
                        {t("关闭窗口")}
                      </button>
                    )}
                    {current.stop && curProbe.running && (
                      <button
                        className="btn app-stop"
                        disabled={stopping === current.id}
                        onClick={() => void stop(current)}
                      >
                        <IconPower size={13} />
                        {stopping === current.id ? t("停止中…") : t("停止服务")}
                      </button>
                    )}
                  </>
                ) : (
                  <button
                    className="btn primary"
                    disabled={!!job?.running}
                    onClick={() => void install(current)}
                  >
                    {job?.appId === current.id && job.running
                      ? t("安装中…")
                      : job?.running
                        ? t("有安装任务进行中")
                        : t("安装到这台主机")}
                  </button>
                )}
              </div>
              <button
                className="btn"
                onClick={() => void copyText(current.docs).catch((e) => onError(String(e)))}
                title={t("复制文档地址")}
              >
                <IconCopy size={13} />
              </button>
            </div>

            {job?.appId === current.id && job.hostId === hostId && (
              <div className="md-job">
                <div className="md-job-bar">
                  <span
                    className={`dot ${job.running ? (job.paused ? "warn" : "live") : "done"}`}
                  />
                  <span>
                    {!job.running
                      ? job.code === 0 && !job.error
                        ? t("安装完成")
                        : job.error
                          ? t("安装失败：{msg}", { msg: job.error })
                          : t("已结束（退出码 {c}）", { c: job.code ?? -1 })
                      : job.canceling
                        ? t("正在取消…")
                        : job.paused
                          ? t("已暂停")
                          : t("安装进行中")}
                  </span>
                  <div className="spacer" />
                  {job.running && !job.canceling && (
                    <>
                      {job.paused ? (
                        <button className="btn tiny" onClick={() => void ctl("resume")}>
                          {t("继续")}
                        </button>
                      ) : (
                        <button className="btn tiny" onClick={() => void ctl("pause")}>
                          {t("暂停")}
                        </button>
                      )}
                      <button className="btn tiny danger" onClick={() => void ctl("cancel")}>
                        {t("取消")}
                      </button>
                    </>
                  )}
                  {!job.running && job.code === 0 && (
                    <IconCheck size={13} className="ok-icon" />
                  )}
                </div>
                <pre className="md-log" ref={logRef}>
                  {job.log || t("等待输出…")}
                </pre>
                <span className="sub">
                  {t("安装过程就是一条远端 shell 脚本，改动都发生在服务器上")}
                </span>
              </div>
            )}

            {!job && (
              <div className="md-note">
                <IconDetails size={13} />
                <span>
                  {t("装好后「打开」会在本机开一个窗口，地址是 127.0.0.1 的随机端口，由 SSH 隧道转发过去。")}
                </span>
              </div>
            )}
          </aside>
        )}
      </div>
    </div>
  );
}

/**
 * 打开服务窗口。
 *
 * Tauri 里用独立 WebviewWindow：比系统浏览器干净（没有地址栏、能记住尺寸），
 * 关窗口时顺手释放隧道，不留后台监听。网页版（开发预览）退化成新标签页。
 */
let appWindowSeq = 0;

async function openWindow(
  url: string,
  title: string,
  forwardId: string,
  onClosed?: () => void
): Promise<{ label?: string; win?: Window | null }> {
  if (!isTauri) {
    // 开发预览/浏览器：新标签页也要留着句柄，停止服务时才能顺手关掉
    const win = window.open(url, "_blank");
    return { win };
  }
  const { WebviewWindow } = await import("@tauri-apps/api/webviewWindow");
  const label = `app-${Date.now().toString(36)}-${++appWindowSeq}`;
  const w = new WebviewWindow(label, {
    url,
    title,
    width: 1280,
    height: 860,
    minWidth: 720,
    minHeight: 520,
    resizable: true,
    // 这些是远端应用的网页（如 DeepSeek Harness）：关掉 Tauri 的原生文件拖放拦截，
    // 让页面自己收到 HTML5 拖拽事件，拖入文件才能落到网页编辑器/输入框里。
    dragDropEnabled: false,
  });
  w.once("tauri://error", () => {
    // 建窗口失败（比如权限没给）就退回系统浏览器，功能不能丢；
    // 隧道必须继续保留，否则浏览器立刻打开的是一个死地址。
    void import("@tauri-apps/api/core")
      .then(({ invoke }) => invoke("plugin:opener|open_url", { url, with: null }))
      .catch(() => window.open(url, "_blank"));
  });
  // 关窗不能被 SSH 清理阻塞：先让窗口立即关闭，隧道关闭在后台完成；
  // 否则 SSH 卡住时用户点 X 会一直没反应（历史“应用关不掉”的根因之一）。
  w.onCloseRequested(() => {
    onClosed?.();
    void api.marketClose(forwardId).catch(() => {});
  });
  return { label };
}