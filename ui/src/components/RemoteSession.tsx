/**
 * 独立远程桌面会话窗口（`?view=remote-session&code=...`）。
 *
 * 连接建立后由本窗口接管：全窗口显示对方桌面，支持缩放/全屏、键鼠输入、
 * 双向文件发送（按钮 + 拖拽）与连接码剪贴板同步。关闭窗口即断开连接。
 */
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type DragEvent as ReactDragEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { api, IS_MOCK } from "../api";
import { copyText } from "../clipboard";
import { applyLang, useT } from "../i18n";
import { applyAccent, applyTheme, listenAppearance } from "../theme";
import type { RemoteClientEvent, RemoteInput } from "../types";
import {
  IconClose,
  IconDesktop,
  IconDownload,
  IconExpand,
  IconFile,
  IconFolder,
} from "./Icons";
import {
  buttonOf,
  formatBytes,
  makeMockTransfer,
  mergeFileEvent,
  TransferList,
  vkOf,
  type TransferItem,
} from "./remoteShared";

type ZoomMode = "fit" | "100" | "150";

const MOCK_PNG =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

export default function RemoteSession() {
  const t = useT();
  const params = useMemo(() => new URLSearchParams(location.search), []);
  const code = (params.get("code") ?? "").trim();
  const clipboardSync = params.get("clipboard") === "1";
  const playAudio = params.get("audio") === "1";

  const [connecting, setConnecting] = useState(true);
  const [connected, setConnected] = useState(false);
  const [frame, setFrame] = useState<{ width: number; height: number; url: string } | null>(null);
  const [fps, setFps] = useState(0);
  const [note, setNote] = useState("");
  const [error, setError] = useState("");
  const [mockFrame, setMockFrame] = useState(false);
  const [files, setFiles] = useState<TransferItem[]>([]);
  const [dragging, setDragging] = useState(false);
  const [zoom, setZoom] = useState<ZoomMode>("fit");
  const [imeOn, setImeOn] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const [recording, setRecording] = useState(false);
  const [recordingSecs, setRecordingSecs] = useState(0);
  const [diag, setDiag] = useState({ frames: 0, bytes: 0, secs: 0, kbps: 0 });

  const stageRef = useRef<HTMLDivElement>(null);
  const imeRef = useRef<HTMLTextAreaElement>(null);
  const composingRef = useRef(false);
  const imgRef = useRef<HTMLImageElement>(null);
  const connectedRef = useRef(false);
  const frameRef = useRef(frame);
  const pressedRef = useRef(new Set<number>());
  const lastMoveRef = useRef(0);
  const frameCountRef = useRef(0);
  const fpsAtRef = useRef(Date.now());
  const frameTotalRef = useRef(0);
  const bytesRef = useRef(0);
  const connectedAtRef = useRef(Date.now());
  const lastDiagAtRef = useRef(Date.now());
  const lastDiagBytesRef = useRef(0);
  const mockFileId = useRef(1);
  const mockTimers = useRef<number[]>([]);
  const errorTimer = useRef<number | null>(null);
  const attemptRef = useRef(0);
  const recordingRef = useRef(false);
  const recorderRef = useRef<MediaRecorder | null>(null);
  const recStreamRef = useRef<MediaStream | null>(null);
  const recCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const recTimerRef = useRef<number | null>(null);
  const recFinalizeRef = useRef<((save: boolean) => Promise<void>) | null>(null);
  connectedRef.current = connected;
  frameRef.current = frame;

  const closeError = useCallback(() => setError(""), []);

  const showError = useCallback((message: string) => {
    setError(message);
    if (errorTimer.current) window.clearTimeout(errorTimer.current);
    errorTimer.current = window.setTimeout(() => setError(""), 6000);
  }, []);

  const send = useCallback(
    (event: RemoteInput) => {
      if (IS_MOCK) return;
      void api.remoteSendInput(event).catch((e: unknown) => {
        showError(String((e as { message?: string })?.message ?? e));
      });
    },
    [showError]
  );

  // 跟随主窗口切换亮/暗、强调色和语言
  useEffect(() => {
    let disposed = false;
    let off: (() => void) | null = null;
    void listenAppearance((appearance) => {
      applyTheme(appearance.theme);
      applyAccent(appearance.accent);
      applyLang(appearance.lang);
    }).then((un) => {
      if (disposed) un();
      else off = un;
    });
    return () => {
      disposed = true;
      off?.();
    };
  }, []);

  // 录制时把收到的屏幕帧绘制到画布，由 MediaRecorder 编码为 WebM。
  useEffect(() => {
    if (!recording || !frame) return;
    const canvas = recCanvasRef.current;
    if (!canvas) return;
    if (canvas.width !== frame.width || canvas.height !== frame.height) {
      canvas.width = frame.width;
      canvas.height = frame.height;
    }
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const img = new Image();
    img.onload = () => {
      ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    };
    img.src = frame.url;
  }, [frame, recording]);

  // 每秒刷新一次连接诊断统计。
  useEffect(() => {
    if (!connected) return;
    const timer = window.setInterval(() => {
      const now = Date.now();
      const dt = Math.max(1, (now - lastDiagAtRef.current) / 1000);
      const kbps = Math.round((bytesRef.current - lastDiagBytesRef.current) / dt / 1024);
      lastDiagAtRef.current = now;
      lastDiagBytesRef.current = bytesRef.current;
      setDiag({
        frames: frameTotalRef.current,
        bytes: bytesRef.current,
        secs: Math.max(0, Math.floor((now - connectedAtRef.current) / 1000)),
        kbps,
      });
    }, 1000);
    return () => window.clearInterval(timer);
  }, [connected]);

  const copyDiagnostics = async () => {
    const mode = code.startsWith("NXR2-") ? t("自建中继") : t("直连");
    const lines = [
      t("远程协助诊断"),
      `${t("连接方式")}: ${mode}`,
      `${t("画面")}: ${frame ? `${frame.width}×${frame.height}` : "—"}`,
      `${t("接收帧率")}: ${fps || 1} fps`,
      `${t("接收帧数")}: ${diag.frames}`,
      `${t("累计流量")}: ${formatBytes(diag.bytes)} (${diag.kbps} KB/s)`,
      `${t("已连接时长")}: ${Math.floor(diag.secs / 60)}:${String(diag.secs % 60).padStart(2, "0")}`,
      `${t("剪贴板同步")}: ${clipboardSync ? t("已开启") : t("未开启")}`,
      `${t("输入法")}: ${imeOn ? t("已开启") : t("未开启")}`,
      `${t("录制")}: ${recording ? t("录制中") : t("未录制")}`,
    ];
    await copyText(lines.join("\n"));
    setNote(t("诊断信息已复制到剪贴板"));
  };

  // 建立连接并监听后端事件；窗口关闭/组件卸载时断开。
  useEffect(() => {
    let disposed = false;
    const attempt = ++attemptRef.current;
    const offs: Array<() => void> = [];
    if (!code) {
      setConnecting(false);
      setNote(t("缺少连接码，请从远程协助页面重新打开会话"));
      return;
    }
    void api
      .onRemoteClient((ev: RemoteClientEvent) => {
        if (disposed) return;
        if (ev.kind === "frame") {
          if (!connectedRef.current) {
            connectedAtRef.current = Date.now();
            frameTotalRef.current = 0;
            bytesRef.current = 0;
            lastDiagAtRef.current = Date.now();
            lastDiagBytesRef.current = 0;
            setDiag({ frames: 0, bytes: 0, secs: 0, kbps: 0 });
          }
          frameTotalRef.current += 1;
          bytesRef.current += Math.floor((ev.png.length * 3) / 4);
          setFrame({
            width: ev.width,
            height: ev.height,
            url: `data:image/png;base64,${ev.png}`,
          });
          setConnected(true);
          connectedRef.current = true;
          setConnecting(false);
          reconnectLeft = 5;
          setNote("");
          frameCountRef.current += 1;
          const now = Date.now();
          const elapsed = now - fpsAtRef.current;
          if (elapsed >= 1000) {
            setFps(Math.max(1, Math.round((frameCountRef.current * 1000) / elapsed)));
            frameCountRef.current = 0;
            fpsAtRef.current = now;
          }
        } else if (ev.kind === "disconnected") {
          setConnected(false);
          connectedRef.current = false;
          setConnecting(false);
          setFrame(null);
          setMockFrame(false);
          setFps(0);
          if (reconnectLeft > 0 && !disposed) {
            reconnectLeft -= 1;
            setNote(t("连接已断开，正在自动重连…"));
            scheduleReconnect();
          } else {
            setNote(t("连接已断开：{reason}", { reason: ev.reason }));
          }
        } else if (ev.kind === "file") {
          setFiles((prev) => mergeFileEvent(prev, ev));
        } else if (ev.kind === "error") {
          showError(ev.message);
        }
      })
      .then((un) => (disposed ? un() : offs.push(un)));

    let reconnectLeft = 5;
    let reconnectTimer: number | null = null;
    const scheduleReconnect = () => {
      if (disposed) return;
      if (reconnectTimer !== null) window.clearTimeout(reconnectTimer);
      reconnectTimer = window.setTimeout(() => {
        reconnectTimer = null;
        if (disposed) return;
        setConnecting(true);
        void (async () => {
          try {
            await api.remoteDisconnect().catch(() => undefined);
            await api.remoteConnect(code, clipboardSync, playAudio);
            if (disposed) {
              if (attemptRef.current === attempt) void api.remoteDisconnect().catch(() => undefined);
              return;
            }
          } catch (e: unknown) {
            if (disposed) return;
            setConnecting(false);
            setConnected(false);
            connectedRef.current = false;
            if (reconnectLeft > 0) {
              reconnectLeft -= 1;
              setNote(t("连接已断开，正在自动重连…"));
              scheduleReconnect();
            } else {
              const reason = String((e as { message?: string })?.message ?? e);
              setNote(t("连接失败：{reason}", { reason }));
              showError(reason);
            }
          }
        })();
      }, 2000);
    };

    const start = async () => {
      try {
        if (IS_MOCK) {
          if (!/^NXR[12]-[A-Za-z0-9_-]+$/.test(code)) {
            throw new Error(t("连接码格式不正确，请确认已完整复制"));
          }
          await new Promise<void>((resolve) => window.setTimeout(resolve, 120));
          if (disposed) return;
          setConnected(true);
          connectedRef.current = true;
          setMockFrame(true);
          setFps(30);
          setConnecting(false);
        } else {
          await api.remoteConnect(code, clipboardSync, playAudio);
          // StrictMode 会先执行一次 setup→cleanup→setup。只有本次 attempt 仍是
          // 最新一次时才在卸载后断开，避免把新一轮已经建立的连接误断开。
          if (disposed || attemptRef.current !== attempt) {
            if (attemptRef.current === attempt) {
              void api.remoteDisconnect().catch(() => undefined);
            }
            return;
          }
          setConnecting(false);
        }
        window.setTimeout(() => stageRef.current?.focus(), 0);
      } catch (e: unknown) {
        if (disposed) return;
        const reason = String((e as { message?: string })?.message ?? e);
        setConnected(false);
        connectedRef.current = false;
        setConnecting(false);
        setNote(t("连接失败：{reason}", { reason }));
        showError(reason);
      }
    };
    void start();

    return () => {
      disposed = true;
      if (reconnectTimer !== null) window.clearTimeout(reconnectTimer);
      offs.forEach((un) => un());
      mockTimers.current.forEach((timer) => window.clearTimeout(timer));
      mockTimers.current = [];
      void recFinalizeRef.current?.(false);
      if (errorTimer.current) window.clearTimeout(errorTimer.current);
      if (connectedRef.current) {
        void api.remoteDisconnect().catch(() => undefined);
      }
    };
  }, [code, clipboardSync, playAudio, showError, t]);

  // 关闭窗口前主动断开，避免后端连接悬挂。
  useEffect(() => {
    if (IS_MOCK) return;
    let disposed = false;
    let off: (() => void) | null = null;
    void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => {
      const current = getCurrentWindow();
      return current.onCloseRequested(async (event) => {
        event.preventDefault();
        if (recFinalizeRef.current) await recFinalizeRef.current(true);
        if (connectedRef.current) {
          await api.remoteDisconnect().catch(() => undefined);
        }
        await current.destroy().catch(() => undefined);
      });
    }).then((un) => {
      if (disposed) un();
      else off = un;
    });
    return () => {
      disposed = true;
      off?.();
    };
  }, []);

  // 切换输入法模式后把焦点放到隐藏文本框 / 画布
  useEffect(() => {
    if (!connected) return;
    const handle = window.setTimeout(() => {
      (imeOn ? imeRef.current : stageRef.current)?.focus();
    }, 0);
    return () => window.clearTimeout(handle);
  }, [imeOn, connected]);

  // 鼠标滚轮必须用非被动监听才能阻止页面滚动
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      if (!connectedRef.current || e.deltaY === 0) return;
      send({ type: "wheel", delta: e.deltaY < 0 ? 120 : -120 });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [send]);

  // 窗口失焦时释放仍按下的键，避免远端粘键
  const releaseKeys = useCallback(() => {
    for (const vk of pressedRef.current) {
      const extended =
        vk === 163 || vk === 165 || [33, 34, 35, 36, 37, 38, 39, 40, 45, 46, 144].includes(vk);
      send({ type: "key", vk, down: false, extended });
    }
    pressedRef.current.clear();
  }, [send]);

  useEffect(() => {
    const onBlur = () => releaseKeys();
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, [releaseKeys]);

  const mockSendFiles = useCallback((paths: string[]) => {
    const items: TransferItem[] = [];
    for (const path of paths.slice(0, 20)) {
      const id = mockFileId.current++;
      items.push(makeMockTransfer("client", id, path));
    }
    if (!items.length) return;
    setFiles((previous) => [...previous, ...items]);
    const ids = new Set(items.map((item) => item.id));
    const timer = window.setTimeout(() => {
      setFiles((previous) =>
        previous.map((item) =>
          ids.has(item.id) ? { ...item, transferred: item.total, done: true } : item
        )
      );
    }, 500);
    mockTimers.current.push(timer);
  }, []);

  const sendFiles = useCallback(
    async (paths: string[]) => {
      if (!paths.length) return;
      if (!IS_MOCK && !connectedRef.current) {
        showError(t("尚未连接，无法发送文件"));
        return;
      }
      if (IS_MOCK) {
        mockSendFiles(paths);
        return;
      }
      try {
        await api.remoteSendFiles(paths);
      } catch (e: unknown) {
        showError(t("发送失败：{reason}", { reason: String((e as { message?: string })?.message ?? e) }));
      }
    },
    [mockSendFiles, showError, t]
  );

  const pickFiles = useCallback(
    async (folders: boolean) => {
      try {
        const paths = await api.remotePickFiles(
          folders,
          folders ? t("选择要发送的文件夹") : t("选择要发送的文件")
        );
        await sendFiles(paths);
      } catch (e: unknown) {
        showError(t("选择文件失败：{reason}", { reason: String((e as { message?: string })?.message ?? e) }));
      }
    },
    [sendFiles, showError, t]
  );

  // 系统级文件拖拽：Tauri 下由后端转发路径；演示模式用 HTML5 drop 模拟。
  useEffect(() => {
    if (IS_MOCK) return;
    let disposed = false;
    let un: (() => void) | null = null;
    void api
      .onSystemDrag((phase, paths) => {
        if (disposed) return;
        if (phase === "enter" || phase === "over") {
          if (connectedRef.current) setDragging(true);
          return;
        }
        if (phase === "leave") {
          setDragging(false);
          return;
        }
        setDragging(false);
        if (connectedRef.current) void sendFiles(paths);
      })
      .then((off) => {
        if (disposed) off();
        else un = off;
      });
    return () => {
      disposed = true;
      un?.();
    };
  }, [sendFiles]);

  const mockDropHandlers = IS_MOCK
    ? {
        onDragOver: (e: ReactDragEvent<HTMLDivElement>) => {
          e.preventDefault();
          setDragging(true);
        },
        onDragLeave: () => setDragging(false),
        onDrop: (e: ReactDragEvent<HTMLDivElement>) => {
          e.preventDefault();
          setDragging(false);
          const paths = Array.from(e.dataTransfer.files).map(
            (file) => (file as File & { path?: string }).path ?? file.name
          );
          if (connected) void sendFiles(paths);
        },
      }
    : {};

  const toRemote = (e: ReactMouseEvent<HTMLDivElement>): { x: number; y: number } | null => {
    const f = frameRef.current;
    if (!f) return null;
    const stage = stageRef.current;
    if (!stage) return null;
    const rect = imgRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0 || rect.height <= 0) return null;
    const px = e.clientX - rect.left;
    const py = e.clientY - rect.top;
    if (px < 0 || py < 0 || px > rect.width || py > rect.height) return null;
    return {
      x: Math.round((px / rect.width) * 65535),
      y: Math.round((py / rect.height) * 65535),
    };
  };

  const onMouseMove = (e: ReactMouseEvent<HTMLDivElement>) => {
    if (!connected) return;
    const now = performance.now();
    if (now - lastMoveRef.current < 28) return;
    lastMoveRef.current = now;
    const p = toRemote(e);
    if (p) send({ type: "mouse_move", x: p.x, y: p.y });
  };

  const onMouseButton = (e: ReactMouseEvent<HTMLDivElement>, down: boolean) => {
    if (!connected) return;
    e.preventDefault();
    if (down) (imeOn ? imeRef.current : stageRef.current)?.focus();
    const button = buttonOf(e.button);
    const p = toRemote(e);
    if (button && p) {
      send({ type: "mouse_move", x: p.x, y: p.y });
      send({ type: "mouse_button", button, down });
    }
  };

  const onKey = (e: ReactKeyboardEvent<HTMLDivElement>, down: boolean) => {
    if (!connected) return;
    if (imeOn) return; // 输入法模式下键盘交给隐藏文本框，组合完成后提交文本
    e.preventDefault();
    e.stopPropagation();
    const key = vkOf(e);
    if (!key) return;
    if (down) {
      if (e.repeat) return;
      pressedRef.current.add(key.vk);
    } else {
      if (!pressedRef.current.has(key.vk)) return;
      pressedRef.current.delete(key.vk);
    }
    send({ type: "key", vk: key.vk, down, extended: key.extended });
  };

  const toggleFullscreen = async () => {
    if (IS_MOCK) {
      setFullscreen((value) => !value);
      return;
    }
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      const current = getCurrentWindow();
      const next = !fullscreen;
      await current.setFullscreen(next);
      setFullscreen(next);
    } catch (e: unknown) {
      showError(String((e as { message?: string })?.message ?? e));
    }
  };

  const stopRecording = useCallback(async (save: boolean) => {
    const finalize = recFinalizeRef.current;
    if (finalize) await finalize(save);
  }, []);

  const startRecording = () => {
    if (recordingRef.current) return;
    if (IS_MOCK) {
      setRecording(true);
      recordingRef.current = true;
      setRecordingSecs(0);
      recTimerRef.current = window.setInterval(() => setRecordingSecs((s) => s + 1), 1000);
      recFinalizeRef.current = async (save) => {
        if (recTimerRef.current) {
          window.clearInterval(recTimerRef.current);
          recTimerRef.current = null;
        }
        setRecording(false);
        recordingRef.current = false;
        recFinalizeRef.current = null;
        if (save) {
          try {
            const path = await api.remoteSaveCapture(MOCK_PNG, "recording");
            setNote(t("录制已保存：{path}", { path }));
          } catch (e: unknown) {
            showError(String((e as { message?: string })?.message ?? e));
          }
        }
      };
      return;
    }
    try {
      if (typeof MediaRecorder === "undefined") throw new Error(t("当前环境不支持录制"));
      const canvas = document.createElement("canvas");
      canvas.width = frameRef.current?.width ?? 1280;
      canvas.height = frameRef.current?.height ?? 720;
      const ctx = canvas.getContext("2d");
      if (ctx) {
        ctx.fillStyle = "#0b0e14";
        ctx.fillRect(0, 0, canvas.width, canvas.height);
      }
      recCanvasRef.current = canvas;
      const stream = canvas.captureStream(15);
      recStreamRef.current = stream;
      const mime = MediaRecorder.isTypeSupported("video/webm;codecs=vp9")
        ? "video/webm;codecs=vp9"
        : MediaRecorder.isTypeSupported("video/webm;codecs=vp8")
          ? "video/webm;codecs=vp8"
          : "video/webm";
      const rec = new MediaRecorder(stream, { mimeType: mime, videoBitsPerSecond: 4_000_000 });
      recorderRef.current = rec;
      const chunks: Blob[] = [];
      let saveOnStop = false;
      let resolveStop: (() => void) | null = null;
      const stopped = new Promise<void>((resolve) => {
        resolveStop = resolve;
      });
      rec.ondataavailable = (e) => {
        if (e.data.size > 0) chunks.push(e.data);
      };
      rec.onstop = () => {
        void (async () => {
          try {
            stream.getTracks().forEach((track) => track.stop());
          } catch {
            /* ignore */
          }
          recStreamRef.current = null;
          recCanvasRef.current = null;
          recorderRef.current = null;
          recFinalizeRef.current = null;
          if (recTimerRef.current) {
            window.clearInterval(recTimerRef.current);
            recTimerRef.current = null;
          }
          setRecording(false);
          recordingRef.current = false;
          if (saveOnStop) {
            try {
              if (chunks.length === 0) throw new Error(t("没有录制到画面"));
              const blob = new Blob(chunks, { type: "video/webm" });
              const buf = new Uint8Array(await blob.arrayBuffer());
              let binary = "";
              const step = 0x8000;
              for (let i = 0; i < buf.length; i += step) {
                binary += String.fromCharCode(...buf.subarray(i, i + step));
              }
              const path = await api.remoteSaveCapture(btoa(binary), "recording");
              setNote(t("录制已保存：{path}", { path }));
            } catch (e: unknown) {
              showError(
                t("保存录制失败：{reason}", { reason: String((e as { message?: string })?.message ?? e) })
              );
            }
          }
          resolveStop?.();
        })();
      };
      recFinalizeRef.current = async (save: boolean) => {
        saveOnStop = save;
        if (rec.state !== "inactive") rec.stop();
        await stopped;
      };
      rec.start(500);
      setRecording(true);
      recordingRef.current = true;
      setRecordingSecs(0);
      recTimerRef.current = window.setInterval(() => setRecordingSecs((s) => s + 1), 1000);
    } catch (e: unknown) {
      showError(
        t("开始录制失败：{reason}", { reason: String((e as { message?: string })?.message ?? e) })
      );
    }
  };

  const toggleRecording = () => {
    if (recordingRef.current) void stopRecording(true);
    else startRecording();
  };

  const saveScreenshot = async () => {
    const current = frameRef.current;
    const data = current?.url.split(",")[1] ?? (mockFrame ? MOCK_PNG : "");
    if (!data) return;
    try {
      const path = await api.remoteSaveCapture(data, "screenshot");
      setNote(t("截图已保存：{path}", { path }));
    } catch (e: unknown) {
      showError(
        t("保存截图失败：{reason}", { reason: String((e as { message?: string })?.message ?? e) })
      );
    }
  };

  const closeSession = async () => {
    if (recordingRef.current) await stopRecording(true);
    releaseKeys();
    if (IS_MOCK) {
      setConnected(false);
      connectedRef.current = false;
      setFrame(null);
      setMockFrame(false);
      setConnecting(false);
      setNote(t("已断开连接"));
      return;
    }
    await api.remoteDisconnect().catch(() => undefined);
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().close();
    } catch (e: unknown) {
      showError(String((e as { message?: string })?.message ?? e));
    }
  };

  const imgStyle = useMemo(() => {
    if (!frame || zoom === "fit") return undefined;
    const factor = zoom === "100" ? 1 : 1.5;
    return {
      width: `${Math.round(frame.width * factor)}px`,
      height: `${Math.round(frame.height * factor)}px`,
      maxWidth: "none",
      maxHeight: "none",
    };
  }, [frame, zoom]);

  const statusText = connecting
    ? t("正在连接，正在校验连接码…")
    : connected
      ? mockFrame
        ? t("演示模式：这里会显示对方的屏幕画面")
        : t("已连接 · {w}×{h} · {fps} fps", {
            w: frame?.width ?? 0,
            h: frame?.height ?? 0,
            fps: fps || 1,
          })
      : note || t("对方需要先点「开始共享」，再把连接码发给你");

  return (
    <div className="remote-session">
      <header className="remote-session-bar">
        <span className="remote-session-title">
          <IconDesktop size={15} />
          <span>{t("远程桌面")}</span>
        </span>
        <span className={`remote-badge ${connected ? "on" : ""}`}>
          {connected ? t("已连接") : t("未连接")}
        </span>
        {connected && (
          <span className="pill mono" data-testid="remote-session-stats">
            {frame
              ? `${frame.width}×${frame.height} · ${fps || 1} fps`
              : `1600×900 · ${fps || 1} fps`}
          </span>
        )}
        <span className="remote-session-status" title={statusText}>
          {statusText}
        </span>
        <span className="remote-session-spacer" />
        <label className="remote-fps" htmlFor="remote-zoom">
          <span>{t("缩放")}</span>
          <select
            id="remote-zoom"
            className="input remote-select"
            data-testid="remote-zoom"
            value={zoom}
            disabled={!connected || mockFrame}
            onChange={(e) => setZoom(e.target.value as ZoomMode)}
          >
            <option value="fit">{t("适配窗口")}</option>
            <option value="100">100%</option>
            <option value="150">150%</option>
          </select>
        </label>
        <button
          className="btn"
          data-testid="remote-diagnostics"
          disabled={!connected && !IS_MOCK}
          onClick={() => void copyDiagnostics()}
        >
          {t("诊断")}
        </button>
        <button
          className="btn"
          data-testid="remote-screenshot"
          disabled={!connected || (!frame && !mockFrame)}
          onClick={() => void saveScreenshot()}
        >
          <IconDownload size={13} />
          {t("截图")}
        </button>
        <button
          className={recording ? "btn danger" : "btn"}
          data-testid="remote-record"
          data-on={recording ? "true" : undefined}
          disabled={!connected}
          onClick={toggleRecording}
        >
          <span className="remote-rec-dot" />
          {recording
            ? t("停止录制 {s}", {
                s: `${Math.floor(recordingSecs / 60)}:${String(recordingSecs % 60).padStart(2, "0")}`,
              })
            : t("录制")}
        </button>
        <button
          className="btn"
          data-testid="remote-ime"
          data-on={imeOn ? "true" : undefined}
          disabled={!connected}
          title={t("输入法：组合完成后把文字发送到对方（本机输入法切换快捷键仍可用）")}
          onClick={() => {
            releaseKeys();
            setImeOn((v) => !v);
          }}
        >
          {t("输入法")}
        </button>
        <button
          className="icon-btn"
          data-testid="remote-fullscreen"
          title={fullscreen ? t("退出全屏") : t("全屏")}
          aria-label={fullscreen ? t("退出全屏") : t("全屏")}
          onClick={() => void toggleFullscreen()}
        >
          <IconExpand size={15} />
        </button>
        <button
          className="btn"
          data-testid="remote-session-send-files"
          disabled={!connected}
          onClick={() => void pickFiles(false)}
        >
          <IconFile size={13} />
          {t("发送文件")}
        </button>
        <button
          className="btn"
          data-testid="remote-session-send-folder"
          disabled={!connected}
          onClick={() => void pickFiles(true)}
        >
          <IconFolder size={13} />
          {t("发送文件夹")}
        </button>
        <button
          className="btn danger"
          data-testid="remote-session-close"
          onClick={() => void closeSession()}
        >
          <IconClose size={13} />
          {connected || connecting ? t("断开并关闭") : t("关闭窗口")}
        </button>
      </header>

      {error && (
        <div className="remote-error remote-session-error" role="alert">
          <span>{error}</span>
          <button className="icon-btn tiny" onClick={closeError} aria-label={t("关闭")}>
            ×
          </button>
        </div>
      )}

      {files.length > 0 && (
        <div className="remote-session-files">
          <TransferList items={files} testId="remote-file-list" />
        </div>
      )}

      {dragging && (
        <div className="remote-session-drop">{t("松开鼠标即可发送文件")}</div>
      )}

      <div
        className={`remote-stage remote-session-stage zoom-${zoom} ${dragging ? "drop-target" : ""}`}
        ref={stageRef}
        tabIndex={0}
        data-testid="remote-stage"
        data-remote-drop="client"
        onMouseMove={onMouseMove}
        onMouseDown={(e) => onMouseButton(e, true)}
        onMouseUp={(e) => onMouseButton(e, false)}
        onContextMenu={(e) => e.preventDefault()}
        onKeyDown={(e) => onKey(e, true)}
        onKeyUp={(e) => onKey(e, false)}
        onBlur={releaseKeys}
        {...mockDropHandlers}
      >
        <textarea
          ref={imeRef}
          className="remote-ime-input"
          data-testid="remote-ime-input"
          aria-label={t("输入法")}
          autoComplete="off"
          spellCheck={false}
          onKeyDown={(e) => e.stopPropagation()}
          onKeyUp={(e) => e.stopPropagation()}
          onCompositionStart={() => {
            composingRef.current = true;
          }}
          onCompositionEnd={(e) => {
            composingRef.current = false;
            const value = e.currentTarget.value || e.data || "";
            if (value && connected) send({ type: "text", text: value });
            e.currentTarget.value = "";
          }}
          onInput={(e) => {
            if (composingRef.current) return;
            const value = e.currentTarget.value;
            if (value && connected) {
              send({ type: "text", text: value });
              e.currentTarget.value = "";
            }
          }}
        />
        {frame ? (
          <img
            ref={imgRef}
            src={frame.url}
            alt={t("对方桌面画面")}
            style={imgStyle}
            draggable={false}
            onDragStart={(e) => e.preventDefault()}
          />
        ) : mockFrame ? (
          <div className="remote-mock-frame remote-mock-frame-large">
            <div className="remote-mock-title">{t("演示模式 · 远程桌面预览")}</div>
            <div className="remote-mock-lines">
              <span />
              <span />
              <span />
              <span />
            </div>
          </div>
        ) : (
          <div className="remote-session-empty" data-testid="remote-session-empty">
            <IconDesktop size={30} />
            <span>
              {connecting
                ? t("正在连接…")
                : connected
                  ? t("正在等待对方的屏幕画面…")
                  : note || t("对方需要先点「开始共享」，再把连接码发给你")}
            </span>
            {!connected && !connecting && (
              <button className="btn" onClick={() => void closeSession()}>
                {t("关闭窗口")}
              </button>
            )}
          </div>
        )}
      </div>

      <footer className="remote-session-foot">
        <span className="remote-session-hint">
          {t("点击画面后可发送键盘鼠标；滚轮与快捷键会发给对方")}
        </span>
        {connected && (
          <span className="remote-session-meta" data-testid="remote-diagnostics-stats">
            {t("接收 {frames} 帧 · {size} · {secs} 秒", {
              frames: diag.frames,
              size: formatBytes(diag.bytes),
              secs: diag.secs,
            })}
          </span>
        )}
        {note && (
          <span className="remote-session-meta remote-save-note" data-testid="remote-save-note" title={note}>
            {note}
          </span>
        )}
        <span className="remote-session-meta">
          {clipboardSync ? t("剪贴板同步已开启") : t("剪贴板同步未开启")}
        </span>
      </footer>
    </div>
  );
}
