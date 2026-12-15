/**
 * 右侧预览面板。
 *
 * 设计原则：**左边选中什么，右边就显示什么**，不用按回车。
 * 预览失败（权限不足、文件被删）只在面板里显示一行提示，不弹窗、不打断操作。
 *
 * 支持的内容：
 * - 文本：语法高亮 + 行号，可切"渲染"视图（Markdown 转 HTML、HTML 文件丢进沙箱 iframe）
 * - 图片：缩放（适应 / 1:1 / ±），Ctrl+滚轮缩放
 * - 视频/音频：交给系统解码（asset 协议直读本地文件，不搬 base64）
 * - 二进制：只报大小，不假装看得懂
 *
 * 编辑用的是"高亮叠层"：背后一层 <pre> 渲染彩色代码，前面一层 textarea 文字透明、
 * 只留光标，两层共用字体/行高/内边距，滚动同步。本机和远端都能改、都能存。
 */
import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { api, fileSrc, isTauri, openExternalUrl } from "../api";
import { copyText } from "../clipboard";
import type { Preview as PreviewData, RemoteEntry } from "../types";
import { capLines, highlight, langLabel, langOf } from "../syntax";
import { renderMarkdown } from "../markdown";
import { useT } from "../i18n";
import {
  IconAlert,
  IconCheck,
  IconCode,
  IconCopy,
  IconEye,
  IconFile,
  IconMusic,
  IconPencil,
  IconRefresh,
  IconWrap,
  IconZoomIn,
  IconZoomOut,
} from "./Icons";

interface Props {
  hostId: string;
  side: "local" | "remote";
  entry: RemoteEntry | null;
  onError: (msg: string) => void;
  /** 保存成功后通知外面刷新列表（大小/时间会变） */
  onSaved?: () => void;
  /** 有未保存修改时通知外面，切换文件前由父组件确认 */
  onDirtyChange?: (dirty: boolean) => void;
}

function humanSize(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`;
}

/** 哪些文本能切"渲染"视图 */
function renderKind(name: string): "md" | "html" | null {
  const n = name.toLowerCase();
  if (/\.(md|markdown|mdown)$/.test(n)) return "md";
  if (/\.(html?|xhtml)$/.test(n)) return "html";
  return null;
}

export default function Preview({ hostId, side, entry, onError, onSaved, onDirtyChange }: Props) {
  const t = useT();
  const [data, setData] = useState<PreviewData | null>(null);
  const [loading, setLoading] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [dirty, setDirty] = useState(false);
  const [wrap, setWrap] = useState(false);
  const [copied, setCopied] = useState(false);
  /** 渲染视图（只对 md/html 有意义） */
  const [rendered, setRendered] = useState(false);
  /** 图片缩放：null = 适应窗口，数字 = 实际像素比例 */
  const [zoom, setZoom] = useState<number | null>(null);
  /** 媒体文件的 asset URL */
  const [mediaUrl, setMediaUrl] = useState<string | null>(null);
  const reqId = useRef(0);

  // 把"是否有未保存修改"同步给父组件：父组件在切换文件前做确认，避免编辑内容悄悄丢失
  useEffect(() => {
    onDirtyChange?.(dirty);
  }, [dirty, onDirtyChange]);

  // 预览面板被收起/卸载时清掉脏标记，否则父组件会一直认为还有未保存草稿
  useEffect(() => {
    return () => onDirtyChange?.(false);
  }, [onDirtyChange]);

  const confirmDiscard = useCallback(() => {
    if (!dirty) return true;
    return window.confirm(t("放弃未保存的修改？"));
  }, [dirty, t]);

  const load = useCallback(
    async (e: RemoteEntry) => {
      const my = ++reqId.current;
      setLoading(true);
      setRendered(false);
      setZoom(null);
      // 切换/刷新文件时先清掉旧内容，避免加载期间复制或编辑到上一个文件的数据
      setData(null);
      setMediaUrl(null);
      setDraft("");
      setDirty(false);
      setEditing(false);
      try {
        const d =
          side === "local"
            ? await api.localPreview(e.path)
            : await api.remotePreview(hostId, e.path);
        // 用户可能已经点到别的文件了，晚到的结果直接丢掉
        if (my !== reqId.current) return;
        setData(d);
        setDraft(d.text ?? "");
        setDirty(false);
        setEditing(false);
        if ((d.kind === "video" || d.kind === "audio") && d.path) {
          const url = await fileSrc(d.path);
          if (my === reqId.current) setMediaUrl(url);
        } else {
          setMediaUrl(null);
        }
      } catch (err) {
        if (my !== reqId.current) return;
        setData(null);
        onError(String(err));
      } finally {
        if (my === reqId.current) setLoading(false);
      }
    },
    [hostId, side, onError]
  );

  useEffect(() => {
    // 切换文件时旧文件的"脏"标记立即失效：否则新文件还没加载完/加载失败时，
    // 父组件仍会按旧状态弹"未保存"确认；并确保加载失败后不会残留可保存的旧草稿。
    setDirty(false);
    setEditing(false);
    if (!entry || entry.is_dir) {
      setData(null);
      setMediaUrl(null);
      return;
    }
    void load(entry);
  }, [entry, load]);

  const lang = useMemo(
    () => (entry && data?.kind === "text" ? langOf(entry.name) : "text"),
    [entry, data]
  );

  const view = useMemo(() => {
    if (!data?.text) return null;
    const { text, cut } = capLines(data.text);
    return {
      html: highlight(text, lang),
      lines: text.split("\n").length,
      bytes: data.text.length,
      cut,
    };
  }, [data, lang]);

  /** 渲染视图的 HTML：Markdown 自己转，HTML 文件塞进 sandbox iframe */
  const docHtml = useMemo(() => {
    if (!rendered || data?.kind !== "text" || !entry) return "";
    const kind = renderKind(entry.name);
    if (kind === "md") return renderMarkdown(data.text ?? "");
    return "";
  }, [rendered, data, entry]);

  // 编辑态的高亮：输入过程中随敲随算，但只在文本不算太大时做，避免大文件打字卡
  const editHtml = useMemo(() => {
    if (!editing) return "";
    const { text } = capLines(draft, 5000);
    return highlight(text, lang) + "\n";
  }, [editing, draft, lang]);

  const editRef = useRef<HTMLTextAreaElement>(null);
  const hlRef = useRef<HTMLPreElement>(null);

  const save = useCallback(async () => {
    if (!entry || !dirty || loading || !data) return;
    try {
      if (side === "local") await api.localSaveText(entry.path, draft);
      else await api.remoteSaveText(hostId, entry.path, draft);
      setDirty(false);
      setEditing(false);
      setData((d) => (d ? { ...d, text: draft, size: draft.length } : d));
      onSaved?.();
    } catch (e) {
      onError(String(e));
    }
  }, [entry, dirty, loading, data, side, draft, hostId, onSaved, onError]);

  // Ctrl+S 存盘、Esc 退出编辑；弹窗打开时不要劫持按键
  useEffect(() => {
    if (!editing) return;
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector(".modal-mask")) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void save();
      } else if (e.key === "Escape") {
        e.preventDefault();
        if (!confirmDiscard()) return;
        setEditing(false);
        setDraft(data?.text ?? "");
        setDirty(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [editing, save, data, confirmDiscard]);

  const copyAll = async () => {
    try {
      await copyText(data?.text ?? "");
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    } catch {
      onError(t("剪贴板不可用（需要窗口焦点）"));
    }
  };

  /** Markdown 渲染视图里的链接统一交给系统浏览器，绝不让 WebView 直接导航 */
  const openMdLink = (e: MouseEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement | null;
    const a = target?.closest?.("a.md-link") as HTMLAnchorElement | null;
    if (!a) return;
    e.preventDefault();
    e.stopPropagation();
    const href = a.getAttribute("href") ?? "";
    void openExternalUrl(href).then((ok) => {
      if (!ok) onError(t("无法打开链接：{u}", { u: href }));
    });
  };

  if (!entry) {
    return (
      <div className="preview empty-preview">
        <IconEye size={22} />
        <span>{t("选中文件看预览")}</span>
        <span className="sub">{t("文本高亮 · 图片 · 音视频 · Markdown 渲染")}</span>
      </div>
    );
  }

  if (entry.is_dir) {
    return (
      <div className="preview">
        <div className="preview-head">
          <span className="pv-name" title={entry.path}>
            {entry.name}
          </span>
          <span className="pv-badge">{t("目录")}</span>
        </div>
        <div className="preview-body center-col">
          <span className="pv-kind">{t("文件夹")}</span>
          <span className="sub mono ellipsis" title={entry.path}>
            {entry.path}
          </span>
          <span className="sub">{t("双击这一行即可进入")}</span>
        </div>
      </div>
    );
  }

  const canRender = renderKind(entry.name) !== null;
  const isHtmlDoc = renderKind(entry.name) === "html";

  return (
    <div className="preview">
      <div className="preview-head">
        <span className="pv-name" title={entry.path}>
          {entry.name}
        </span>
        {data?.kind === "text" && <span className="pv-badge">{langLabel(lang)}</span>}
        <span className="pv-size mono">{humanSize(entry.size || data?.size || 0)}</span>
        <div className="spacer" />
        {data?.kind === "text" && !editing && (
          <>
            {canRender && (
              <button
                className={`icon-btn tiny ${rendered ? "on" : ""}`}
                title={rendered ? t("看源码") : t("渲染成 HTML")}
                onClick={() => setRendered(!rendered)}
              >
                {rendered ? <IconCode size={13} /> : <IconEye size={13} />}
              </button>
            )}
            <button
              className={`icon-btn tiny ${wrap ? "on" : ""}`}
              title={wrap ? t("关闭自动换行") : t("自动换行")}
              onClick={() => setWrap(!wrap)}
            >
              <IconWrap size={13} />
            </button>
            <button className="icon-btn tiny" title={t("复制全文")} onClick={copyAll}>
              {copied ? <IconCheck size={13} /> : <IconCopy size={13} />}
            </button>
          </>
        )}
        {data?.kind === "image" && (
          <>
            <button
              className="icon-btn tiny"
              title={t("缩小")}
              onClick={() => setZoom((z) => Math.max(0.1, (z ?? 1) - 0.2))}
            >
              <IconZoomOut size={13} />
            </button>
            <button
              className="icon-btn tiny"
              title={t("原始大小")}
              onClick={() => setZoom(1)}
            >
              <span className="mono zoom-label">{zoom === null ? t("适应") : `${Math.round(zoom * 100)}%`}</span>
            </button>
            <button
              className="icon-btn tiny"
              title={t("放大")}
              onClick={() => setZoom((z) => Math.min(8, (z ?? 1) + 0.2))}
            >
              <IconZoomIn size={13} />
            </button>
          </>
        )}
        {data?.kind === "text" && (
          <button
            className={`icon-btn tiny ${editing ? "on" : ""}`}
            title={editing ? t("退出编辑") : t("编辑（保存写回{s}）", { s: side === "local" ? t("本机") : t("远端") })}
            onClick={() => {
              if (editing && !confirmDiscard()) return;
              setEditing(!editing);
              if (editing) setDraft(data.text ?? "");
              setDirty(false);
            }}
          >
            <IconPencil size={13} />
          </button>
        )}
        <button
          className="icon-btn tiny"
          title={t("重新读取")}
          onClick={() => {
            if (confirmDiscard()) void load(entry);
          }}
        >
          <IconRefresh size={13} />
        </button>
      </div>

      {loading && (
        <div className="preview-body center-col">
          <span className="sub">{t("读取中…")}</span>
        </div>
      )}

      {!loading && !data && (
        <div className="preview-body center-col">
          <IconAlert size={18} />
          <span className="sub">{t("读不出内容")}</span>
        </div>
      )}

      {!loading && data?.kind === "image" && (
        <div
          className="preview-body preview-image-wrap"
          onWheel={(e) => {
            if (!e.ctrlKey) return;
            e.preventDefault();
            setZoom((z) => {
              const base = z ?? 1;
              return Math.min(8, Math.max(0.1, base + (e.deltaY < 0 ? 0.1 : -0.1)));
            });
          }}
        >
          <div className="pv-img-stage">
            <img
              src={data.data_url ?? ""}
              alt={entry.name}
              style={
                zoom === null
                  ? { maxWidth: "100%", maxHeight: "100%" }
                  : { width: `${zoom * 100}%`, maxWidth: "none", imageRendering: zoom > 2 ? "pixelated" : "auto" }
              }
            />
          </div>
          <span className="sub mono">
            {humanSize(entry.size || data.size)}
            {data.truncated ? ` · ${t("已截断")}` : ""}
            {zoom === null ? "" : ` · ${Math.round(zoom * 100)}%`}
          </span>
        </div>
      )}

      {(data?.kind === "video" || data?.kind === "audio") && !loading && (
        <div className="preview-body preview-media">
          {!isTauri || !mediaUrl ? (
            <div className="center-col">
              <IconAlert size={18} />
              <span className="sub">{t("浏览器演示模式无法播放本地媒体")}</span>
            </div>
          ) : data.kind === "video" ? (
            <video src={mediaUrl} controls autoPlay={false} preload="metadata" />
          ) : (
            <div className="pv-audio-card">
              <div className="pv-audio-art">
                <IconMusic size={30} />
              </div>
              <div className="pv-audio-meta">
                <span className="pv-name ellipsis" title={entry.name}>
                  {entry.name}
                </span>
                <span className="sub mono">{humanSize(entry.size || data.size)}</span>
              </div>
              <audio src={mediaUrl} controls preload="metadata" />
            </div>
          )}
          <span className="sub">
            {data.kind === "video" ? t("远端文件已缓存到本地临时目录") : t("音频直接流式播放")}
          </span>
        </div>
      )}

      {!loading && data?.kind === "binary" && (
        <div className="preview-body center-col">
          <IconFile size={20} />
          <span className="pv-kind">{t("二进制文件")}</span>
          <span className="sub mono">{humanSize(entry.size || data.size)}</span>
          <span className="sub">{t("不尝试解码，下载后用对应工具打开")}</span>
        </div>
      )}

      {!loading && data?.kind === "text" && editing && (
        <div className="preview-edit">
          <div className="pv-edit-wrap">
            <pre
              className="pv-edit-hl"
              ref={hlRef}
              aria-hidden
              dangerouslySetInnerHTML={{ __html: editHtml }}
            />
            <textarea
              ref={editRef}
              className="pv-edit-input"
              value={draft}
              spellCheck={false}
              onChange={(e) => {
                setDraft(e.target.value);
                setDirty(true);
              }}
              onScroll={() => {
                if (hlRef.current && editRef.current) {
                  hlRef.current.scrollTop = editRef.current.scrollTop;
                  hlRef.current.scrollLeft = editRef.current.scrollLeft;
                }
              }}
            />
          </div>
          <div className="preview-edit-bar">
            <span className={`sub ${dirty ? "dirty" : ""}`}>
              {dirty ? t("有未保存的修改") : t("未修改")} · {draft.split("\n").length} {t("行")}
            </span>
            <div className="spacer" />
            <span className="sub mono kbd-hint">Ctrl+S</span>
            <button
              className="btn"
              onClick={() => {
                if (!confirmDiscard()) return;
                setDraft(data.text ?? "");
                setDirty(false);
                setEditing(false);
              }}
            >
              {t("取消")}
            </button>
            <button className="btn primary" disabled={!dirty} onClick={save}>
              {t("保存")}
            </button>
          </div>
        </div>
      )}

      {/* 渲染视图 */}
      {!loading && data?.kind === "text" && !editing && rendered && (
        <div className="preview-render">
          {isHtmlDoc ? (
            <iframe
              className="pv-doc-frame"
              title={entry.name}
              // sandbox 留空 = 禁脚本、禁表单、禁同源，只渲染静态 HTML
              sandbox=""
              srcDoc={data.text ?? ""}
            />
          ) : (
            <div
              className="md-body"
              onClick={openMdLink}
              dangerouslySetInnerHTML={{ __html: docHtml }}
            />
          )}
          <div className="preview-foot">
            <span>
              {isHtmlDoc ? t("HTML 静态渲染（脚本已禁用）") : t("Markdown 渲染")} ·{" "}
              {humanSize(data.size)}
            </span>
            {data.truncated && <span className="sub">{t("内容较长，仅渲染已加载部分")}</span>}
          </div>
        </div>
      )}

      {/* 源码视图 */}
      {!loading && data?.kind === "text" && !editing && !rendered && view && (
        <>
          <div className={`preview-code ${wrap ? "wrap" : ""}`}>
            <pre className="pv-gutter" aria-hidden>
              {Array.from({ length: view.lines }, (_, i) => i + 1).join("\n")}
            </pre>
            <pre className="pv-code">
              <code
                className={`lang-${lang}`}
                dangerouslySetInnerHTML={{ __html: view.html }}
              />
            </pre>
          </div>
          <div className="preview-foot">
            <span>
              {view.lines} {t("行")} · {humanSize(view.bytes)}
              {lang !== "text" ? ` · ${langLabel(lang)}` : ""}
            </span>
            {view.cut && <span className="sub">{t("文件较大，只显示前 3000 行")}</span>}
          </div>
        </>
      )}
    </div>
  );
}