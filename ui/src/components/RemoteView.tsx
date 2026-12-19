/**
 * 远程协助：本机共享屏幕（被控端） + 用连接码连接另一台电脑。
 *
 * 连接会在独立窗口（`RemoteSession`，label `remote-session`）中打开，
 * 这样画面能占满整个窗口，远程控制也不会和主界面标签混在一起。
 * 主页面只负责共享端，离开页面会停止共享。
 */
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type DragEvent as ReactDragEvent,
} from "react";
import { api, IS_MOCK } from "../api";
import { copyText, readClipboard } from "../clipboard";
import { useT } from "../i18n";
import type { RemoteShareEvent, RemoteShareInfo } from "../types";
import {
  IconArrowLeft,
  IconCheck,
  IconCopy,
  IconFile,
  IconFolder,
  IconLink,
} from "./Icons";
import {
  FPS_OPTIONS,
  makeMockTransfer,
  mergeFileEvent,
  TransferList,
  type FileTarget,
  type TransferItem,
} from "./remoteShared";
import { openRemoteSessionWindow } from "./remoteWindow";

const QUALITY_OPTIONS = [100, 75, 50];

interface Props {
  /** 退出远程协助，回到终端/标签视图 */
  onBack: () => void;
}

export default function RemoteView({ onBack }: Props) {
  const t = useT();
  const [share, setShare] = useState<RemoteShareInfo | null>(null);
  const [shareBusy, setShareBusy] = useState(false);
  const [allowInput, setAllowInput] = useState(() => localStorage.getItem("nexere.remote.allowInput") === "1");
  const [allowClipboard, setAllowClipboard] = useState(() => localStorage.getItem("nexere.remote.allowClipboard") === "1");
  const [allowAudio, setAllowAudio] = useState(() => localStorage.getItem("nexere.remote.allowAudio") === "1");
  const [clipboardSync, setClipboardSync] = useState(false);
  const [playAudio, setPlayAudio] = useState(() => localStorage.getItem("nexere.remote.playAudio") === "1");
  const [maxFps, setMaxFps] = useState(() => {
    const saved = Number(localStorage.getItem("nexere.remote.maxFps"));
    return FPS_OPTIONS.includes(saved) ? saved : 30;
  });
  const [requireApproval, setRequireApproval] = useState(() => localStorage.getItem("nexere.remote.requireApproval") !== "0");
  const [autoShare, setAutoShare] = useState(() => localStorage.getItem("nexere.remote.autoShare") === "1");
  const [maxKbps, setMaxKbps] = useState(() => {
    const saved = Number(localStorage.getItem("nexere.remote.maxKbps"));
    return [0, 8, 4, 2].includes(saved) ? saved : 0;
  });
  const [approvalPeer, setApprovalPeer] = useState<string | null>(null);
  const [quality, setQuality] = useState(() => {
    const saved = Number(localStorage.getItem("nexere.remote.quality"));
    return QUALITY_OPTIONS.includes(saved) ? saved : 100;
  });
  const [relayAddr, setRelayAddr] = useState(() => localStorage.getItem("nexere.remote.relay") ?? "");
  const [peer, setPeer] = useState<string | null>(null);
  const [shareNote, setShareNote] = useState("");
  const [copied, setCopied] = useState(false);
  const [code, setCode] = useState("");
  const [recentCodes, setRecentCodes] = useState<string[]>(() => {
    try {
      const raw = JSON.parse(localStorage.getItem("nexere.remote.recent") ?? "[]");
      return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string").slice(0, 5) : [];
    } catch {
      return [];
    }
  });
  const [connecting, setConnecting] = useState(false);
  const [sessionActive, setSessionActive] = useState(false);
  const [clientNote, setClientNote] = useState("");
  const [error, setError] = useState("");
  const [shareFiles, setShareFiles] = useState<TransferItem[]>([]);
  const [dragging, setDragging] = useState(false);
  const [dragTarget, setDragTarget] = useState<FileTarget | null>(null);

  const autoShareRef = useRef(autoShare);
  autoShareRef.current = autoShare;
  // 共享选项即时保存：即使未点击「开始共享」，无人值守/下次启动也会沿用最后选择
  useEffect(() => {
    try {
      localStorage.setItem("nexere.remote.allowInput", allowInput ? "1" : "0");
      localStorage.setItem("nexere.remote.allowClipboard", allowClipboard ? "1" : "0");
      localStorage.setItem("nexere.remote.allowAudio", allowAudio ? "1" : "0");
      localStorage.setItem("nexere.remote.playAudio", playAudio ? "1" : "0");
      localStorage.setItem("nexere.remote.maxFps", String(maxFps));
      localStorage.setItem("nexere.remote.requireApproval", requireApproval ? "1" : "0");
      localStorage.setItem("nexere.remote.autoShare", autoShare ? "1" : "0");
    } catch {
      /* 隐私模式或存储不可用时忽略 */
    }
  }, [allowInput, allowClipboard, allowAudio, playAudio, maxFps, requireApproval, autoShare]);
  const peerRef = useRef<string | null>(null);
  const mockFileId = useRef(1);
  const mockTimers = useRef<number[]>([]);
  const copyTimer = useRef<number | null>(null);
  peerRef.current = peer;

  // 监听共享端事件；离开页面只停止共享（远程会话窗口自己管理连接）。
  useEffect(() => {
    let disposed = false;
    const offs: Array<() => void> = [];
    if (!IS_MOCK) {
      void api
        .onRemoteShare((ev: RemoteShareEvent) => {
          if (disposed) return;
          if (ev.kind === "approval_request") {
            setApprovalPeer(ev.peer);
          } else if (ev.kind === "connected") {
            setPeer(ev.peer);
            setApprovalPeer(null);
            setShareFiles([]);
            setShareNote(t("对方已连接，正在观看本机屏幕"));
          } else if (ev.kind === "disconnected") {
            setPeer(null);
            setApprovalPeer(null);
            setShareNote(t("对方已断开：{reason}", { reason: ev.reason }));
          } else if (ev.kind === "code_changed") {
            setShare(ev.info);
          } else if (ev.kind === "file") {
            setShareFiles((prev) => mergeFileEvent(prev, ev));
            if (ev.done && ev.direction === "receive" && ev.path) {
              const cut = Math.max(ev.path.lastIndexOf("\\"), ev.path.lastIndexOf("/"));
              const dir = cut > 0 ? ev.path.slice(0, cut) : ev.path;
              window.dispatchEvent(new CustomEvent("nexere:local-cwd", { detail: { path: dir } }));
            }
          } else if (ev.kind === "error") {
            setShareNote(ev.message);
            setError(ev.message);
          }
        })
        .then((un) => (disposed ? un() : offs.push(un)));
    }
    const refresh = () => {
      if (IS_MOCK) return;
      void api
        .remoteStatus()
        .then(([info, isConnected]) => {
          if (disposed) return;
          if (info) setShare(info);
          setSessionActive(isConnected);
        })
        .catch(() => undefined);
    };
    const timer = window.setTimeout(refresh, 0);
    window.addEventListener("focus", refresh);
    return () => {
      disposed = true;
      window.removeEventListener("focus", refresh);
      window.clearTimeout(timer);
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
      mockTimers.current.forEach((item) => window.clearTimeout(item));
      mockTimers.current = [];
      offs.forEach((un) => un());
      setPeer(null);
      if (!autoShareRef.current) void api.remoteShareStop().catch(() => undefined);
    };
  }, [t]);

  const respondApproval = async (approve: boolean) => {
    setError("");
    try {
      await api.remoteShareApproval(approve);
      setApprovalPeer(null);
    } catch (e: unknown) {
      setError(String((e as { message?: string })?.message ?? e));
    }
  };

  const startShare = async () => {
    setShareBusy(true);
    setError("");
    setShareNote("");
    try {
      localStorage.setItem("nexere.remote.relay", relayAddr.trim());
      localStorage.setItem("nexere.remote.quality", String(quality));
      localStorage.setItem("nexere.remote.maxKbps", String(maxKbps));
      localStorage.setItem("nexere.remote.allowInput", allowInput ? "1" : "0");
      localStorage.setItem("nexere.remote.allowClipboard", allowClipboard ? "1" : "0");
      localStorage.setItem("nexere.remote.allowAudio", allowAudio ? "1" : "0");
      localStorage.setItem("nexere.remote.maxFps", String(maxFps));
      localStorage.setItem("nexere.remote.requireApproval", requireApproval ? "1" : "0");
      localStorage.setItem("nexere.remote.autoShare", autoShare ? "1" : "0");
      const info = await api.remoteShareStart(
        allowInput,
        allowClipboard,
        maxFps,
        relayAddr,
        quality,
        requireApproval,
        maxKbps,
        allowAudio,
      );
      setApprovalPeer(null);
      setShare(info);
      setPeer(null);
      setShareFiles([]);
      setShareNote(t("已开始共享，等待对方使用连接码连接"));
      if (IS_MOCK) {
        setShareNote(t("演示模式：连接码与地址为示例，不会真的共享屏幕"));
      }
    } catch (e: unknown) {
      setError(String((e as { message?: string })?.message ?? e));
    } finally {
      setShareBusy(false);
    }
  };

  const stopShare = async () => {
    setShareBusy(true);
    setError("");
    try {
      if (!IS_MOCK) await api.remoteShareStop();
      setShare(null);
      setPeer(null);
      setShareFiles([]);
      setShareNote("");
    } catch (e: unknown) {
      setError(String((e as { message?: string })?.message ?? e));
    } finally {
      setShareBusy(false);
    }
  };

  const copyCode = async () => {
    if (!share) return;
    try {
      await copyText(share.codeString);
      setCopied(true);
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(false), 1600);
    } catch (e: unknown) {
      setError(String((e as { message?: string })?.message ?? e));
    }
  };

  const pasteCode = async () => {
    try {
      const text = await readClipboard();
      if (text.trim()) setCode(text.trim());
      else setError(t("剪贴板为空"));
    } catch (e: unknown) {
      setError(String((e as { message?: string })?.message ?? e));
    }
  };

  const connectRemote = async () => {
    const trimmed = code.trim();
    if (!sessionActive && !trimmed) {
      setError(t("请先粘贴对方的连接码"));
      return;
    }
    if (IS_MOCK && !/^NXR[12]-[A-Za-z0-9_-]+$/.test(trimmed)) {
      setError(t("连接码格式不正确，请确认已完整复制"));
      return;
    }
    setConnecting(true);
    setError("");
    setClientNote("");
    try {
      const result = await openRemoteSessionWindow(trimmed, clipboardSync, playAudio);
      if (trimmed) {
        const next = [trimmed, ...recentCodes.filter((x) => x !== trimmed)].slice(0, 5);
        setRecentCodes(next);
        try {
          localStorage.setItem("nexere.remote.recent", JSON.stringify(next));
        } catch {
          /* 忽略存储失败 */
        }
      }
      if (result === "existing") {
        setClientNote(t("远程会话窗口已打开，请在该窗口中继续操作"));
      } else {
        setClientNote(t("已打开远程会话窗口"));
      }
    } catch (e: unknown) {
      setError(String((e as { message?: string })?.message ?? e));
    } finally {
      setConnecting(false);
    }
  };

  const mockSendFiles = (target: FileTarget, paths: string[]) => {
    const items: TransferItem[] = [];
    for (const path of paths.slice(0, 20)) {
      const id = mockFileId.current++;
      items.push(makeMockTransfer(target, id, path));
    }
    if (!items.length) return;
    setShareFiles((previous) => [...previous, ...items]);
    const ids = new Set(items.map((item) => item.id));
    const timer = window.setTimeout(() => {
      setShareFiles((previous) =>
        previous.map((item) =>
          ids.has(item.id) ? { ...item, transferred: item.total, done: true } : item
        )
      );
    }, 500);
    mockTimers.current.push(timer);
  };

  const sendShareFiles = useCallback(
    async (paths: string[]) => {
      if (!paths.length) return;
      if (IS_MOCK) {
        if (!share) {
          setError(t("对方尚未连接，无法发送文件"));
          return;
        }
        mockSendFiles("share", paths);
        return;
      }
      if (!peerRef.current) {
        setError(t("对方尚未连接，无法发送文件"));
        return;
      }
      try {
        await api.remoteShareSendFiles(paths);
      } catch (e: unknown) {
        setError(t("发送失败：{reason}", { reason: String((e as { message?: string })?.message ?? e) }));
      }
    },
    [share, t]
  );

  const pickShareFiles = async (folders: boolean) => {
    try {
      const paths = await api.remotePickFiles(
        folders,
        folders ? t("选择要发送的文件夹") : t("选择要发送的文件")
      );
      await sendShareFiles(paths);
    } catch (e: unknown) {
      setError(t("选择文件失败：{reason}", { reason: String((e as { message?: string })?.message ?? e) }));
    }
  };

  // 系统级拖拽（真实窗口由 Tauri 转发；演示模式用自定义事件/HTML5 模拟）
  useEffect(() => {
    if (IS_MOCK) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    const overShare = (position?: { x: number; y: number }): boolean => {
      if (!peerRef.current) return false;
      if (!position) return true;
      const dpr = window.devicePixelRatio || 1;
      const element = document.elementFromPoint(position.x / dpr, position.y / dpr);
      const card = element?.closest<HTMLElement>("[data-remote-drop]");
      return card?.dataset.remoteDrop === "share";
    };
    void api
      .onSystemDrag((phase, paths, position) => {
        if (disposed) return;
        if (phase === "enter" || phase === "over") {
          setDragging(true);
          setDragTarget(overShare(position) ? "share" : null);
          return;
        }
        if (phase === "leave") {
          setDragging(false);
          setDragTarget(null);
          return;
        }
        const ok = overShare(position);
        setDragging(false);
        setDragTarget(null);
        if (ok) void sendShareFiles(paths);
      })
      .then((un) => {
        if (disposed) un();
        else unlisten = un;
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [sendShareFiles]);

  const cardDragHandlers = IS_MOCK
    ? {
        onDragOver: (e: ReactDragEvent<HTMLElement>) => {
          e.preventDefault();
          setDragging(true);
          setDragTarget("share");
        },
        onDragLeave: () => {
          setDragging(false);
          setDragTarget(null);
        },
        onDrop: (e: ReactDragEvent<HTMLElement>) => {
          e.preventDefault();
          setDragging(false);
          setDragTarget(null);
          const paths = Array.from(e.dataTransfer.files).map(
            (file) => (file as File & { path?: string }).path ?? file.name
          );
          void sendShareFiles(paths);
        },
      }
    : {};

  const canShareSend = IS_MOCK ? !!share : !!peer;
  const canConnect = sessionActive || code.trim().length > 0;

  return (
    <div className="market remote-view">
      <div className="market-head">
        <button className="icon-btn" onClick={onBack} title={t("返回终端")} aria-label={t("返回终端")}>
          <IconArrowLeft />
        </button>
        <div className="market-head-title">
          <h2>{t("远程协助")}</h2>
          <span className="sub">
            {t("同一局域网内填连接码就能远程看屏和操作；不需要账号，也不经过中转服务器")}
          </span>
        </div>
      </div>

      {error && (
        <div className="remote-error" role="alert">
          <span>{error}</span>
          <button className="icon-btn tiny" onClick={() => setError("")} aria-label={t("关闭")}>
            ×
          </button>
        </div>
      )}

      {dragging && <div className="remote-drop-hint">{t("松开鼠标即可发送文件")}</div>}

      <div className="remote-body">
        <div className="remote-cards">
          <section
            className={`remote-card ${dragTarget === "share" ? "drop-target" : ""}`}
            data-remote-drop="share"
            {...cardDragHandlers}
          >
            <div className="remote-card-head">
              <div>
                <h3>{t("共享本机屏幕")}</h3>
                <p className="remote-desc">{t("让对方看到这台电脑的屏幕；默认只能观看")}</p>
              </div>
              <span className={`remote-badge ${share ? "on" : ""}`}>
                {share ? t("共享中") : t("未共享")}
              </span>
            </div>

            {share ? (
              <>
                <div className="remote-code-row">
                  <code className="remote-code" data-testid="remote-share-code">
                    {share.codeString}
                  </code>
                  <button className="btn" onClick={() => void copyCode()} title={t("复制连接码")}>
                    {copied ? <IconCheck size={13} /> : <IconCopy size={13} />}
                    {copied ? t("已复制") : t("复制")}
                  </button>
                </div>
                <div className="remote-meta">
                  <span>
                    {share.relay
                      ? t("中继") + "：" + share.relayHost + ":" + share.relayPort
                      : t("本机地址") + "：" + share.host + ":" + share.port}
                  </span>
                  <span>{share.allowInput ? t("允许对方控制鼠标键盘") : t("仅观看，不允许操作")}</span>
                  <span>{share.allowClipboard ? t("剪贴板文本已同步") : t("剪贴板不同步")}</span>
                  <span>{t("帧率上限 {fps} fps", { fps: share.maxFps })}</span>
                  <span>{allowAudio ? t("共享系统声音") : t("仅画面，不含声音")}</span>
                </div>
                {approvalPeer && (
                  <div className="remote-approval" data-testid="remote-approval">
                    <div className="remote-approval-text">
                      <strong>{t("有新连接请求：{peer}", { peer: approvalPeer })}</strong>
                      <span>{t("是否允许对方查看并操作这台电脑")}</span>
                    </div>
                    <div className="remote-approval-actions">
                      <button
                        className="btn primary"
                        data-testid="remote-approval-allow"
                        onClick={() => void respondApproval(true)}
                      >
                        {t("允许")}
                      </button>
                      <button
                        className="btn"
                        data-testid="remote-approval-deny"
                        onClick={() => void respondApproval(false)}
                      >
                        {t("拒绝")}
                      </button>
                    </div>
                  </div>
                )}
                <div className="remote-note">
                  {peer
                    ? t("对方已连接（{peer}），{what}", {
                        peer,
                        what: share.allowInput
                          ? t("并可以控制鼠标键盘")
                          : t("只能观看屏幕"),
                      })
                    : shareNote || t("正在等待对方连接…")}
                </div>
                <div className="remote-tip">
                  {share.relay
                    ? t("连接码一次有效，每次连接后会自动更换；对方需要能访问这个中继地址，中继只转发加密数据。")
                    : t("连接码一次有效，每次连接后会自动更换；只发给信任的人。跨公网使用需要自行把本机端口映射到公网，再在连接码中替换地址。")}
                </div>
                <button
                  className="btn danger"
                  disabled={shareBusy}
                  onClick={() => void stopShare()}
                >
                  {shareBusy ? t("正在停止…") : t("停止共享")}
                </button>
              </>
            ) : (
              <>
                <label className="remote-check">
                  <input
                    type="checkbox"
                    data-testid="remote-require-approval"
                    checked={requireApproval}
                    onChange={(e) => setRequireApproval(e.target.checked)}
                  />
                  <span>{t("连接前需要本机确认")}</span>
                </label>
                <label className="remote-check">
                  <input
                    type="checkbox"
                    data-testid="remote-allow-input"
                    checked={allowInput}
                    onChange={(e) => setAllowInput(e.target.checked)}
                  />
                  <span>{t("允许对方控制鼠标键盘")}</span>
                </label>
                <label className="remote-check">
                  <input
                    type="checkbox"
                    data-testid="remote-allow-clipboard"
                    checked={allowClipboard}
                    onChange={(e) => setAllowClipboard(e.target.checked)}
                  />
                  <span>{t("允许同步剪贴板文本")}</span>
                </label>
                <label className="remote-check">
                  <input
                    type="checkbox"
                    data-testid="remote-allow-audio"
                    checked={allowAudio}
                    onChange={(e) => setAllowAudio(e.target.checked)}
                  />
                  <span>{t("共享系统声音")}</span>
                </label>
                <label className="remote-check">
                  <input
                    type="checkbox"
                    data-testid="remote-auto-share"
                    checked={autoShare}
                    onChange={(e) => setAutoShare(e.target.checked)}
                  />
                  <span>{t("启动软件时自动开启共享（无人值守）")}</span>
                </label>
                <div className="remote-tip">
                  {t("无人值守需同时在设置中开启开机自启；开启后打开软件即开始共享，离开此页面不会停止。建议保持“连接前需要本机确认”。")}
                </div>
                <div className="remote-relay-row">
                  <label htmlFor="remote-relay">{t("自建中继地址（可选）")}</label>
                  <input
                    id="remote-relay"
                    className="input remote-select"
                    data-testid="remote-relay"
                    value={relayAddr}
                    onChange={(e) => setRelayAddr(e.target.value)}
                    placeholder={t("留空直连；中继填 host:port，例如 relay.example.com:7443")}
                    spellCheck={false}
                  />
                </div>
                <div className="remote-options">
                  <label className="remote-fps" htmlFor="remote-fps">
                    <span>{t("画面帧率上限")}</span>
                    <select
                      id="remote-fps"
                      className="input remote-select"
                      data-testid="remote-fps"
                      value={maxFps}
                      onChange={(e) => setMaxFps(Number(e.target.value))}
                    >
                      {FPS_OPTIONS.map((value) => (
                        <option key={value} value={value}>
                          {value} fps
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="remote-fps" htmlFor="remote-quality">
                    <span>{t("画质")}</span>
                    <select
                      id="remote-quality"
                      className="input remote-select"
                      data-testid="remote-quality"
                      value={quality}
                      onChange={(e) => setQuality(Number(e.target.value))}
                    >
                      {QUALITY_OPTIONS.map((value) => (
                        <option key={value} value={value}>
                          {value === 100
                            ? t("原画 100%")
                            : value === 75
                              ? t("均衡 75%")
                              : t("流畅 50%")}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="remote-fps" htmlFor="remote-max-kbps">
                    <span>{t("带宽上限")}</span>
                    <select
                      id="remote-max-kbps"
                      className="input remote-select"
                      data-testid="remote-max-kbps"
                      value={maxKbps}
                      onChange={(e) => setMaxKbps(Number(e.target.value))}
                    >
                      <option value={0}>{t("不限")}</option>
                      <option value={8}>{t("8 Mbps")}</option>
                      <option value={4}>{t("4 Mbps")}</option>
                      <option value={2}>{t("2 Mbps")}</option>
                    </select>
                  </label>
                </div>
                <div className="remote-tip">
                  {t("仅同步文本，不含图片和文件；同步会覆盖对方剪贴板")}
                </div>
                <div className="remote-tip">
                  {t("不勾选时对方只能看屏幕。共享期间不允许修改此选项，需要先停止共享。")}
                </div>
                <button
                  className="btn primary"
                  data-testid="remote-start"
                  disabled={shareBusy}
                  onClick={() => void startShare()}
                >
                  {shareBusy ? t("正在启动…") : t("开始共享")}
                </button>
              </>
            )}
            <div className="remote-files">
              <div className="remote-files-head">
                <span>{t("文件与文件夹")}</span>
                <span>{t("拖入窗口或点击发送")}</span>
              </div>
              <div className="remote-file-actions">
                <button
                  className="btn"
                  data-testid="remote-share-send-files"
                  disabled={!canShareSend}
                  onClick={() => void pickShareFiles(false)}
                >
                  <IconFile size={13} />
                  {t("发送文件")}
                </button>
                <button
                  className="btn"
                  data-testid="remote-share-send-folder"
                  disabled={!canShareSend}
                  onClick={() => void pickShareFiles(true)}
                >
                  <IconFolder size={13} />
                  {t("发送文件夹")}
                </button>
              </div>
              <TransferList items={shareFiles} testId="remote-share-file-list" />
            </div>
          </section>

          <section className="remote-card">
            <div className="remote-card-head">
              <div>
                <h3>{t("连接另一台电脑")}</h3>
                <p className="remote-desc">{t("粘贴对方发来的连接码，就能看到并操作对方桌面")}</p>
              </div>
              <span className={`remote-badge ${sessionActive ? "on" : ""}`}>
                {sessionActive ? t("已连接") : t("未连接")}
              </span>
            </div>
            <label className="remote-check">
              <input
                type="checkbox"
                data-testid="remote-clipboard-sync"
                checked={clipboardSync}
                disabled={sessionActive || connecting}
                onChange={(e) => setClipboardSync(e.target.checked)}
              />
              <span>{t("同步剪贴板")}</span>
            </label>
            <label className="remote-check">
              <input
                type="checkbox"
                data-testid="remote-play-audio"
                checked={playAudio}
                disabled={sessionActive || connecting}
                onChange={(e) => setPlayAudio(e.target.checked)}
              />
              <span>{t("播放对方声音")}</span>
            </label>
            <label className="remote-label" htmlFor="remote-code-input">
              {t("连接码")}
            </label>
            <div className="remote-code-row">
              <input
                id="remote-code-input"
                className="input mono remote-input"
                data-testid="remote-code"
                placeholder={t("粘贴连接码，例如 NXR1-… 或 NXR2-…")}
                value={code}
                disabled={connecting}
                onChange={(e) => setCode(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !connecting) void connectRemote();
                }}
              />
              <button className="btn" onClick={() => void pasteCode()} disabled={connecting}>
                {t("粘贴")}
              </button>
            </div>
            {recentCodes.length > 0 && (
              <div className="remote-recent">
                <span>{t("最近连接")}</span>
                {recentCodes.map((item) => (
                  <button
                    key={item}
                    type="button"
                    className="remote-recent-item"
                    title={item}
                    onClick={() => setCode(item)}
                  >
                    {item.length > 16 ? item.slice(0, 16) + "…" : item}
                  </button>
                ))}
              </div>
            )}
            <div className="remote-note">
              {connecting
                ? t("正在打开远程会话窗口…")
                : sessionActive
                  ? t("远程会话窗口已打开，请在该窗口中查看和操作对方桌面")
                  : clientNote || t("连接会在独立窗口中打开；关闭该窗口即断开连接")}
            </div>
            <div className="remote-tip">
              <IconLink size={12} />{" "}
              {t("首次连接需要对方电脑允许传入连接；如果对方未开启控制权限，你只能看，鼠标键盘不会生效。")}
            </div>
            <button
              className="btn primary"
              data-testid="remote-connect"
              disabled={connecting || !canConnect}
              onClick={() => void connectRemote()}
            >
              {connecting
                ? t("正在打开…")
                : sessionActive
                  ? t("打开会话窗口")
                  : t("连接")}
            </button>
          </section>
        </div>
      </div>
    </div>
  );
}
