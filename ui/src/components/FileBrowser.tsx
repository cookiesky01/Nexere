/**
 * 双栏文件管理器：左边本机，右边远端。
 *
 * 交互约定（和 Total Commander / WinSCP 保持一致，减少学习成本）：
 * - 单击选中，双击进入目录
 * - 拖文件或**整个文件夹**到另一侧 = 传输
 * - 从系统（资源管理器 / Finder）拖文件进窗口 = 上传到远端当前目录
 * - 右键 = 上下文菜单（复制 / 粘贴 / 重命名 / 删除 / 新建文件夹 / 上传下载）
 *
 * 目录传输不是"协议里有个传目录的操作"，而是：
 * 枚举整棵树 → 逐文件传 → 进度按字节聚合成一个总进度。
 * 这部分在 Rust 侧（`nexere-core/src/tree.rs`）实现，这里只负责交互。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import { t as tr, useT } from "../i18n";
import { loadPath, savePath } from "../theme";
import type {
  FindHit,
  ConflictPolicy,
  ProtocolKind,
  RemoteEntry,
  Settings,
  TransferTask,
  ViewMode,
} from "../types";
import { DEFAULT_CONFLICT } from "../types";
import Preview from "./Preview";
import { BookmarkBar } from "./ProPanels";
import {
  IconAlert,
  IconArrowUp,
  IconCheck,
  IconSearch,
  IconClose,
  IconCopy,
  IconDetails,
  IconDownload,
  IconEye,
  IconGrid,
  IconList,
  IconFolderPlus,
  IconPaste,
  IconPencil,
  IconRefresh,
  IconSwap,
  IconTrash,
  IconArchive,
  IconExtract,
  IconGear,
  IconStar,
  IconUpload,
} from "./Icons";

type Side = "local" | "remote";

interface Props {
  hostId: string;
  /** 决定远端那一栏走 SFTP 还是 FTP/FTPS */
  protocol: ProtocolKind;
  settings: Settings;
  onTogglePreview: () => void;
}

const CONFLICT_KEY = "nexere.conflict";

function loadConflict(): ConflictPolicy {
  const v = localStorage.getItem(CONFLICT_KEY);
  return v === "overwrite" || v === "skip" || v === "rename" ? v : DEFAULT_CONFLICT;
}

/** 路径拼接：同时兼容 Windows 的 `\` 和 POSIX 的 `/`。 */
function joinPath(base: string, name: string): string {
  const sep = base.includes("\\") && !base.includes("/") ? "\\" : "/";
  if (!base) return name;
  return base.endsWith(sep) ? `${base}${name}` : `${base}${sep}${name}`;
}

/** 从绝对路径里取出最后一段，作为显示名。 */
function baseName(p: string): string {
  const parts = p.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || p;
}

function parentPath(path: string): string {
  if (path === "/" || path === "") return "/";
  const t = path.replace(/\/+$/, "");
  const i = t.lastIndexOf("/");
  return i <= 0 ? "/" : t.slice(0, i);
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
  return `${v.toFixed(1)} ${units[i]}`;
}

/**
 * 时间列只有 112px，写全 "YYYY-MM-DD HH:MM" 会被截断。
 * 当年省略年份、跨年省略时分，完整值放到 title 里。
 */
function fmtTime(ts: number | null): string {
  if (!ts) return "—";
  const d = new Date(ts * 1000);
  const p = (x: number) => String(x).padStart(2, "0");
  const sameYear = d.getFullYear() === new Date().getFullYear();
  return sameYear
    ? `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
    : `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** 悬停时给完整时间，避免信息丢失。 */
function fullTime(ts: number | null): string {
  if (!ts) return "";
  return new Date(ts * 1000).toLocaleString();
}

/** 文件类型 → 一个小色块，避免 emoji 在不同系统上渲染不一致。 */
function FileIcon({ entry, big = false }: { entry: RemoteEntry; big?: boolean }) {
  const size = big ? 40 : 15;
  if (entry.is_dir) {
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" className="ficon">
        <path
          d="M1.6 4.1c0-.6.5-1.1 1.1-1.1h3.1l1.3 1.5h6.2c.6 0 1.1.5 1.1 1.1v6.3c0 .6-.5 1.1-1.1 1.1H2.7c-.6 0-1.1-.5-1.1-1.1V4.1Z"
          fill="#e0a33c"
        />
        <path d="M1.6 5.6h12.8v1H1.6z" fill="#c98a28" opacity=".55" />
      </svg>
    );
  }
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" className="ficon">
      <path
        d="M3.6 1.8h5.1l3.7 3.7v8.7c0 .5-.4.9-.9.9H3.6a.9.9 0 0 1-.9-.9V2.7c0-.5.4-.9.9-.9Z"
        fill="#8b93a1"
      />
      <path d="M8.7 1.8v3.7h3.7" fill="#6c7484" />
    </svg>
  );
}

interface MenuState {
  x: number;
  y: number;
  side: Side;
  entry: RemoteEntry | null; // null = 点在空白处
}

export default function FileBrowser({
  hostId,
  protocol,
  settings,
  onTogglePreview,
}: Props) {
  const t = useT();
  const isFtp = protocol === "ftp" || protocol === "ftps";
  const [viewL, setViewL] = useState<ViewMode>(settings.fileView);
  /** 每栏一个过滤器，只影响显示，不改目录内容 */
  const [filter, setFilter] = useState({ local: "", remote: "" });
  /**
   * 多选：Ctrl 点 = 加减，Shift 点 = 连选一段，普通点 = 单选并清空。
   * 只在同一侧生效，切换目录时自动清空（见下方 useEffect）。
   */
  const [marks, setMarks] = useState<{ side: Side; paths: string[] }>({
    side: "remote",
    paths: [],
  });
  const [anchor, setAnchor] = useState<string | null>(null);
  /** 左右两栏的分割点（本机占的百分比），存在 localStorage，跨会话记住 */
  const [splitPct, setSplitPct] = useState(() => {
    const v = Number(localStorage.getItem("nexere.split"));
    return Number.isFinite(v) && v >= 20 && v <= 80 ? v : 50;
  });
  /** 预览面板宽度（px） */
  const [pvWidth, setPvWidth] = useState(() => {
    const v = Number(localStorage.getItem("nexere.pvwidth"));
    return Number.isFinite(v) && v >= 280 && v <= 760 ? v : 400;
  });
  const panesRef = useRef<HTMLDivElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const [viewR, setViewR] = useState<ViewMode>(settings.fileView);
  const [localPath, setLocalPath] = useState<string | null>(null);
  const [remotePath, setRemotePath] = useState("/");
  const [localEntries, setLocalEntries] = useState<RemoteEntry[]>([]);
  const [remoteEntries, setRemoteEntries] = useState<RemoteEntry[]>([]);
  const [selected, setSelected] = useState<{ side: Side; entry: RemoteEntry } | null>(
    null
  );
  /** 预览区是否有未保存的编辑；切换文件前用它做确认，避免草稿被静默丢弃 */
  const previewDirtyRef = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const [tasks, setTasks] = useState<TransferTask[]>([]);
  const [menu, setMenu] = useState<MenuState | null>(null);
  const [clipboard, setClipboard] = useState<
    { side: Side; entry: RemoteEntry } | null
  >(null);
  const [renaming, setRenaming] = useState<
    { side: Side; entry: RemoteEntry; value: string } | null
  >(null);
  const [editingPath, setEditingPath] = useState<{ side: Side; value: string } | null>(
    null
  );
  const [dragging, setDragging] = useState<{ side: Side; entry: RemoteEntry } | null>(
    null
  );
  const [dropSide, setDropSide] = useState<Side | null>(null);
  const [conflict, setConflict] = useState<ConflictPolicy>(loadConflict);
  /** 系统拖入（从资源管理器拖进窗口）的高亮状态 */
  const [sysDrag, setSysDrag] = useState(false);
  /** 远端递归检索：目录内过滤只能看当前层，找配置得能往下钻 */
  const [finder, setFinder] = useState<{
    open: boolean;
    q: string;
    busy: boolean;
    hits: FindHit[];
    err: string | null;
  }>({ open: false, q: "", busy: false, hits: [], err: null });
  /** 属性对话框：权限 / 属主 / 时间 */
  const [attr, setAttr] = useState<{ entry: RemoteEntry } | null>(null);
  const [attrForm, setAttrForm] = useState({ mode: "", owner: "", mtime: "" });
  const [busyTip, setBusyTip] = useState<string | null>(null);

  const dragRef = useRef(dragging);
  dragRef.current = dragging;
  // 系统拖拽回调里要读最新的远端目录，用 ref 避免反复解绑监听
  const remotePathRef = useRef(remotePath);

  // 终端 cd 之后同步远端路径：靠 shell 发的 OSC 7，终端组件转发成窗口事件
  useEffect(() => {
    if (!settings.followCwd) return;
    const onCwd = (e: Event) => {
      const d = (e as CustomEvent).detail as { hostId?: string; path?: string };
      if (!d?.path) return;
      if (d.hostId && d.hostId !== hostId) return;
      setRemotePath(d.path);
      setMarks({ side: "remote", paths: [] });
    };
    window.addEventListener("nexere:cwd", onCwd);
    return () => window.removeEventListener("nexere:cwd", onCwd);
  }, [settings.followCwd, hostId]);

  useEffect(() => {
    setMarks({ side: "remote", paths: [] });
    setAnchor(null);
  }, [localPath, remotePath]);
  remotePathRef.current = remotePath;
  const conflictRef = useRef(conflict);
  conflictRef.current = conflict;

  // ---------------------------------------------------------------- 初始化

  useEffect(() => {
    let alive = true;
    (async () => {
      const home = await api.localHome();
      if (!alive) return;
      // 下载默认落在系统“下载”目录；后端不可用时回退 home
      const downloads = await api.localDownloads().catch(() => home);
      if (!alive) return;
      const savedLocal = settings.rememberPaths ? loadPath(hostId, "local") : null;
      const savedRemote = settings.rememberPaths ? loadPath(hostId, "remote") : null;
      setLocalPath(savedLocal || downloads || home);
      setRemotePath(savedRemote || "/");
    })();
    return () => {
      alive = false;
    };
  }, [hostId, settings.rememberPaths]);

  // ---------------------------------------------------------------- 加载

  const loadLocal = useCallback(async (p: string) => {
    try {
      setLocalEntries(await api.listLocal(p));
      setError(null);
    } catch (e) {
      setError(String(e));
      // 路径失效（目录被删）时退回下载目录/主目录，避免卡死在错误态
      const home = await api.localDownloads().catch(() => api.localHome());
      if (p !== home) setLocalPath(home);
    }
  }, []);

  const loadRemote = useCallback(
    async (p: string) => {
      try {
        const list = isFtp ? await api.ftpList(hostId, p) : await api.listDir(hostId, p);
        // FTP 的 LIST 里常有 "." 和 ".."，列表里不需要，导航靠面包屑
        setRemoteEntries(list.filter((e) => e.name !== "." && e.name !== ".."));
        setError(null);
      } catch (e) {
        setError(String(e));
      }
    },
    [hostId, isFtp]
  );

  useEffect(() => {
    if (!localPath) return;
    loadLocal(localPath);
    if (settings.rememberPaths) savePath(hostId, "local", localPath);
  }, [localPath, loadLocal, settings.rememberPaths, hostId]);

  useEffect(() => {
    loadRemote(remotePath);
    if (settings.rememberPaths) savePath(hostId, "remote", remotePath);
  }, [remotePath, loadRemote, settings.rememberPaths, hostId]);

  // ---------------------------------------------------------------- 进度

  // 单文件进度
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    api
      .onProgress((p) => {
        setTasks((list) => {
          const idx = list.findIndex(
            (t) => t.status === "running" && !t.isTree && t.direction === p.direction
          );
          if (idx < 0) return list;
          const next = [...list];
          next[idx] = {
            ...next[idx],
            progress: p.total > 0 ? p.transferred / p.total : null,
            bytes: { done: p.transferred, total: p.total },
          };
          return next;
        });
      })
      .then((un) => {
        unlisten = un;
      });
    return () => unlisten?.();
  }, []);

  // 目录进度：按 transferId 精确匹配，不靠猜
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    api
      .onTreeProgress((p) => {
        setTasks((list) =>
          list.map((t) =>
            t.id === p.transferId
              ? {
                  ...t,
                  progress:
                    p.bytesTotal > 0
                      ? p.bytesDone / p.bytesTotal
                      : p.filesTotal > 0
                      ? p.filesDone / p.filesTotal
                      : null,
                  bytes: { done: p.bytesDone, total: p.bytesTotal },
                  files: { done: p.filesDone, total: p.filesTotal },
                }
              : t
          )
        );
      })
      .then((un) => {
        unlisten = un;
      });
    return () => unlisten?.();
  }, []);

  // ---------------------------------------------------------------- 传输

  const newTask = (patch: Partial<TransferTask> & { name: string; direction: TransferTask["direction"] }) => {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const task: TransferTask = {
      id,
      progress: 0,
      bytes: { done: 0, total: 0 },
      status: "running",
      startedAt: Date.now(),
      ...patch,
    };
    setTasks((t) => [task, ...t].slice(0, 20));
    return id;
  };

  const patchTask = (id: string, patch: Partial<TransferTask>) =>
    setTasks((t) => t.map((x) => (x.id === id ? { ...x, ...patch } : x)));

  /** 单文件传输 */
  const runFile = useCallback(
    async (from: Side, entry: RemoteEntry) => {
      const direction = from === "local" ? "upload" : "download";
      const target = from === "local" ? undefined : joinPath(localPath ?? "", entry.name);
      const id = newTask({
        name: entry.name,
        direction,
        bytes: { done: 0, total: entry.size },
        target,
      });
      setError(null);
      try {
        if (from === "local") {
          if (isFtp) await api.ftpUpload(hostId, entry.path, joinPath(remotePath, entry.name));
          else await api.upload(hostId, entry.path, joinPath(remotePath, entry.name));
          loadRemote(remotePath);
        } else {
          if (isFtp) await api.ftpDownload(hostId, entry.path, target!);
          else await api.download(hostId, entry.path, target!);
          if (localPath) loadLocal(localPath);
        }
        patchTask(id, { status: "done", progress: 1, target });
        if (direction === "download" && target) {
          setBusyTip(t("已下载到 {p}", { p: target }));
          setTimeout(() => setBusyTip(null), 3600);
        }
        void api.auditAppend(
          "transfer",
          hostId,
          hostId,
          `${from === "local" ? t("上传") : t("下载")} ${entry.name}`
        );
      } catch (e) {
        patchTask(id, { status: "failed", error: String(e), target });
        setError(String(e));
      }
    },
    [hostId, remotePath, localPath, loadLocal, loadRemote, isFtp]
  );

  /**
   * 目录传输。
   *
   * 只传一层"根"：`localRoot` 的**内容**会被放进 `remoteRoot` 里，
   * 也就是拖一个 `site/` 过去，远端得到 `当前目录/site/...`。
   */
  const runTree = useCallback(
    async (direction: "upload" | "download", srcPath: string, name: string) => {
      const target =
        direction === "upload"
          ? joinPath(remotePath, name)
          : joinPath(localPath ?? "", name);
      const id = newTask({
        name,
        direction,
        isTree: true,
        target: direction === "download" ? target : undefined,
        bytes: { done: 0, total: 0 },
        files: { done: 0, total: 0 },
      });
      setError(null);
      try {
        // FTP 协议本身没有"递归传输"的原语，服务端也不认 SFTP 那套。
      // 这里在前端自己 walk 一遍，逐个文件传，进度按完成数折算。
      if (isFtp) {
        const files: string[] = [];
        const dirs: [string, string][] = [];
        const walk = async (local: string, remote: string, depth: number) => {
          if (depth > 32) return;
          const list = await api.listLocal(local);
          for (const e of list) {
            if (e.is_dir) {
              const r = joinPath(remote, e.name);
              dirs.push([r, e.name]);
              await walk(e.path, r, depth + 1);
            } else {
              files.push(`${local}\u0000${remote}\u0000${e.name}\u0000${e.path}`);
            }
          }
        };
        await walk(srcPath, target, 0);
        for (const [r] of dirs) await api.ftpMkdir(hostId, r).catch(() => {});
        let done = 0;
        for (const item of files) {
          const [, remote, , localFile] = item.split("\u0000");
          try {
            await api.ftpUpload(hostId, localFile, joinPath(remote, baseName(localFile)));
          } catch (e) {
            setError(String(e));
          }
          done++;
          patchTask(id, {
            progress: files.length ? done / files.length : 1,
            files: { done, total: files.length },
          });
        }
        patchTask(id, { status: "done", progress: 1, files: { done, total: files.length } });
        loadRemote(remotePath);
        return;
      }

      const outcome =
          direction === "upload"
            ? await api.uploadTree({
                hostId,
                localRoot: srcPath,
                remoteRoot: target,
                policy: conflictRef.current,
                transferId: id,
              })
            : await api.downloadTree({
                hostId,
                remoteRoot: srcPath,
                localRoot: target,
                policy: conflictRef.current,
                transferId: id,
              });

        patchTask(id, {
          status: outcome.failed.length > 0 ? "failed" : "done",
          progress: 1,
          failedCount: outcome.failed.length,
          error:
            outcome.failed.length > 0
              ? t("{n} 个文件失败，例如 {f}：{e}", { n: outcome.failed.length, f: outcome.failed[0][0], e: outcome.failed[0][1] })
              : undefined,
        });
        if (outcome.skipped > 0) {
          setError(t("已跳过 {n} 个同名文件（当前策略：{p}）", { n: outcome.skipped, p: policyLabel(conflictRef.current) }));
        }
        if (direction === "upload") {
          loadRemote(remotePath);
        } else {
          if (localPath) loadLocal(localPath);
          setBusyTip(t("已下载到 {p}", { p: target }));
          setTimeout(() => setBusyTip(null), 3600);
        }
      } catch (e) {
        patchTask(id, { status: "failed", error: String(e) });
        setError(String(e));
      }
    },
    [hostId, remotePath, localPath, loadLocal, loadRemote, isFtp]
  );

  const runTransfer = useCallback(
    (from: Side, entry: RemoteEntry) => {
      if (entry.is_dir) {
        runTree(from === "local" ? "upload" : "download", entry.path, entry.name);
      } else {
        runFile(from, entry);
      }
    },
    [runFile, runTree]
  );

  // ---------------------------------------------------------------- 系统拖入

  useEffect(() => {
    let un: (() => void) | undefined;
    api
      .onSystemDrag((phase, paths) => {
        if (phase === "enter" || phase === "over") setSysDrag(true);
        else if (phase === "leave") setSysDrag(false);
        else if (phase === "drop") {
          setSysDrag(false);
          void (async () => {
            for (const p of paths) {
              const name = baseName(p);
              // 判断是不是目录：本地目录能列出内容就当目录处理
              let isDir = false;
              try {
                await api.listLocal(p);
                isDir = true;
              } catch {
                isDir = false;
              }
              if (isDir) await runTree("upload", p, name);
              else
                await runFile("local", {
                  name,
                  path: p,
                  is_dir: false,
                  is_symlink: false,
                  size: 0,
                  mode: "",
                  modified: null,
                });
            }
          })();
        }
      })
      .then((u) => {
        un = u;
      });
    return () => un?.();
  }, [runTree, runFile]);

  // ---------------------------------------------------------------- 文件操作

  const pathOf = (side: Side) => (side === "local" ? localPath ?? "" : remotePath);
  const refresh = (side: Side) =>
    side === "local" ? localPath && loadLocal(localPath) : loadRemote(remotePath);

  const doMkdir = async (side: Side) => {
    const name = window.prompt(t("新建文件夹名称"), t("新建文件夹"));
    if (!name) return;
    const target = joinPath(pathOf(side), name);
    try {
      if (side === "local") await api.localMkdir(target);
      else if (isFtp) await api.ftpMkdir(hostId, target);
      else await api.sftpMkdir(hostId, target);
      refresh(side);
    } catch (e) {
      setError(String(e));
    }
  };

  const doRename = async (side: Side, entry: RemoteEntry, name: string) => {
    if (!name || name === entry.name) {
      setRenaming(null);
      return;
    }
    const target = joinPath(pathOf(side), name);
    try {
      if (side === "local") await api.localRename(entry.path, target);
      else if (isFtp) await api.ftpRename(hostId, entry.path, target);
      else await api.sftpRename(hostId, entry.path, target);
      setRenaming(null);
      refresh(side);
    } catch (e) {
      setError(String(e));
    }
  };

  const doDelete = async (side: Side, entry: RemoteEntry) => {
    const ok = window.confirm(
      t(entry.is_dir ? "确定删除 {name}（含其中所有内容）？" : "确定删除 {name}？", { name: entry.name })
    );
    if (!ok) return;
    try {
      if (side === "local") await api.localRemove(entry.path, entry.is_dir);
      else if (isFtp) await api.ftpRemove(hostId, entry.path, entry.is_dir);
      else await api.sftpRemove(hostId, entry.path, entry.is_dir);
      refresh(side);
    } catch (e) {
      setError(String(e));
    }
  };

  /** 批量删除：只弹一次确认，逐条删，失败的收集起来一起报 */
  const doDeleteMany = async (side: Side, list: RemoteEntry[]) => {
    const ok = window.confirm(t("确定删除选中的 {n} 项？（含目录内所有内容）", { n: list.length }));
    if (!ok) return;
    const failed: string[] = [];
    for (const e of list) {
      try {
        if (side === "local") await api.localRemove(e.path, e.is_dir);
        else if (isFtp) await api.ftpRemove(hostId, e.path, e.is_dir);
        else await api.sftpRemove(hostId, e.path, e.is_dir);
      } catch (err) {
        failed.push(`${e.name}：${String(err)}`);
      }
    }
    setMarks({ side: marks.side, paths: [] });
    refresh(side);
    if (failed.length) setError([t("有 {n} 项没删掉", { n: failed.length }), ...failed].join("\n"));
  };

  const doPaste = async (side: Side) => {
    if (!clipboard) {
      setBusyTip(
        t("剪贴板里没有 Nexere 复制的文件：请先在文件列表右键「复制」，或到终端里粘贴文本")
      );
      setTimeout(() => setBusyTip(null), 3200);
      return;
    }
    try {
      if (clipboard.side === side) {
        // 同侧粘贴 = 复制一份，自动避开重名
        const dot = clipboard.entry.name.lastIndexOf(".");
        const base = dot > 0 ? clipboard.entry.name.slice(0, dot) : clipboard.entry.name;
        const ext = dot > 0 ? clipboard.entry.name.slice(dot) : "";
        const copyTarget = joinPath(pathOf(side), t("{base} 副本{ext}", { base, ext }));
        if (side === "local") await api.localCopy(clipboard.entry.path, copyTarget);
        else if (isFtp)
          throw new Error(t("FTP 协议没有复制命令，请下载后再上传一份"));
        else await api.sftpCopy(hostId, clipboard.entry.path, copyTarget);
      } else if (side === "local") {
        if (clipboard.entry.is_dir)
          await runTree("download", clipboard.entry.path, clipboard.entry.name);
        else await runFile("remote", clipboard.entry);
      } else {
        if (clipboard.entry.is_dir)
          await runTree("upload", clipboard.entry.path, clipboard.entry.name);
        else await runFile("local", clipboard.entry);
      }
      refresh(side);
    } catch (e) {
      setError(String(e));
    }
  };

  // ---------------------------------------------------------------- 渲染

  const running = useMemo(() => tasks.filter((t) => t.status === "running"), [tasks]);

  const openEntry = useCallback((side: Side, e: RemoteEntry) => {
    if (!e.is_dir) return;
    if (side === "local") setLocalPath(e.path);
    else setRemotePath(e.path);
  }, []);

  /** 切换预览对象；预览区有未保存编辑时先确认，取消则保持原文件不动 */
  const selectEntry = useCallback((side: Side, entry: RemoteEntry) => {
    if (previewDirtyRef.current) {
      if (!window.confirm(t("当前文件有未保存的修改，切换后会丢失。继续？"))) return;
      previewDirtyRef.current = false;
    }
    setSelected({ side, entry });
  }, []);

  /** 单元格里的名称：图标 + 文本 + 重命名输入框。三种视图共用。 */
  const nameCell = (side: Side, e: RemoteEntry, big = false) => {
    const isRenaming = renaming?.side === side && renaming.entry.path === e.path;
    return (
      <span className={`fname ${e.is_dir ? "dir" : ""} ${big ? "big" : ""}`}>
        <FileIcon entry={e} big={big} />
        {isRenaming ? (
          <input
            className="rename-input"
            autoFocus
            value={renaming.value}
            onChange={(ev) => setRenaming({ side, entry: e, value: ev.target.value })}
            onBlur={() => doRename(side, e, renaming.value)}
            onKeyDown={(ev) => {
              if (ev.key === "Enter") doRename(side, e, renaming.value);
              if (ev.key === "Escape") setRenaming(null);
            }}
            onClick={(ev) => ev.stopPropagation()}
          />
        ) : (
          <span className="fname-text">{e.name}</span>
        )}
        {e.is_symlink && <span className="link-mark">link</span>}
      </span>
    );
  };

  // ---------------------------------------------------------------- 分栏拖拽

  /** 左右两栏的分割线：按拖动位置换算成百分比，限制在 20%–80% */
  const startSplitDrag = (e: React.MouseEvent) => {
    e.preventDefault();
    const el = panesRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    // 用像素而不是百分比做下限：窗口再宽，180px 的栏也放不下"名称"
    const minPx = Math.min(300, rect.width * 0.45);
    const onMove = (ev: MouseEvent) => {
      const x = Math.min(rect.width - minPx, Math.max(minPx, ev.clientX - rect.left));
      setSplitPct((x / rect.width) * 100);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      document.body.classList.remove("col-resizing");
      // 松手才写盘，拖动过程中不碰 localStorage
      setSplitPct((v) => {
        localStorage.setItem("nexere.split", String(Math.round(v)));
        return v;
      });
    };
    document.body.classList.add("col-resizing");
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  /** 预览面板左边缘：向右拖变窄，向左拖变宽 */
  const startPvDrag = (e: React.MouseEvent) => {
    e.preventDefault();
    const el = bodyRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const onMove = (ev: MouseEvent) => {
      const w = Math.min(760, Math.max(280, rect.right - ev.clientX));
      setPvWidth(w);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      document.body.classList.remove("col-resizing");
      setPvWidth((v) => {
        localStorage.setItem("nexere.pvwidth", String(Math.round(v)));
        return v;
      });
    };
    document.body.classList.add("col-resizing");
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  /** 三种视图共用的一套事件绑定，避免行为分叉。 */
  const itemHandlers = (side: Side, e: RemoteEntry, list: RemoteEntry[] = []) => ({
    draggable: true,
    onDragStart: () => setDragging({ side, entry: e }),
    onDragEnd: () => {
      setDragging(null);
      setDropSide(null);
    },
    onClick: (ev: React.MouseEvent) => {
      if (ev.ctrlKey || ev.metaKey) {
        // Ctrl：把这一项从已选集合里加上或去掉
        setMarks((m) => {
          const base = m.side === side ? m.paths : [];
          const paths = base.includes(e.path)
            ? base.filter((x) => x !== e.path)
            : [...base, e.path];
          return { side, paths };
        });
        setAnchor(e.path);
        selectEntry(side, e);
        return;
      }
      if (ev.shiftKey && anchor && list.length) {
        // Shift：以锚点到当前点连选一段（按屏幕上的顺序，不是字典序）
        const i = list.findIndex((x) => x.path === anchor);
        const j = list.findIndex((x) => x.path === e.path);
        if (i >= 0 && j >= 0) {
          const [a, b] = i <= j ? [i, j] : [j, i];
          const seg = list.slice(a, b + 1).map((x) => x.path);
          setMarks((m) => ({
            side,
            paths: Array.from(new Set([...(m.side === side ? m.paths : []), ...seg])),
          }));
          selectEntry(side, e);
          return;
        }
      }
      selectEntry(side, e);
      setMarks({ side, paths: [] });
      setAnchor(e.path);
    },
    onDoubleClick: () => openEntry(side, e),
    onContextMenu: (ev: React.MouseEvent) => {
      ev.preventDefault();
      // 右键点在已选中的一批上 → 保留选择，让菜单对整批生效
      const inMarks = marks.side === side && marks.paths.includes(e.path);
      if (!inMarks) {
        setMarks({ side, paths: [] });
        setAnchor(e.path);
      }
      selectEntry(side, e);
      setMenu({
        x: Math.min(ev.clientX, Math.max(8, window.innerWidth - 240)),
        y: Math.min(ev.clientY, Math.max(8, window.innerHeight - 420)),
        side,
        entry: e,
      });
    },
  });

  const renderPane = (side: Side, entries: RemoteEntry[], path: string) => {
    const isRemote = side === "remote";
    // 两栏各自记自己的显示方式：可以左边详细信息、右边大图标，跟资源管理器一致
    const view = isRemote ? viewR : viewL;

    // 过滤只作用于当前渲染，不碰真实目录列表
    const q = filter[side].trim().toLowerCase();
    const total = entries.length;
    if (q) entries = entries.filter((e) => e.name.toLowerCase().includes(q));
    const setView = (v: ViewMode) => (isRemote ? setViewR(v) : setViewL(v));

    return (
      <div
        className={`pane ${dropSide === side ? "drop-target" : ""}`}
        onContextMenu={(e) => {
          const el = e.target as Element | null;
          // 条目/表头/输入框/菜单有自己的交互；其余空白区弹“粘贴/新建/刷新”菜单，避免浏览器原生菜单
          if (
            el?.closest(
              "button, input, select, textarea, .row, tr, .tile, .pane-head, .pane-filter, .mark-bar, .ctx-menu"
            )
          ) {
            return;
          }
          e.preventDefault();
          e.stopPropagation();
          setMenu({
            x: Math.min(e.clientX, Math.max(8, window.innerWidth - 240)),
            y: Math.min(e.clientY, Math.max(8, window.innerHeight - 300)),
            side,
            entry: null,
          });
        }}
        onDragOver={(e) => {
          if (!dragRef.current) return;
          e.preventDefault();
          setDropSide(side);
        }}
        onDragLeave={() => setDropSide((s) => (s === side ? null : s))}
        onDrop={(e) => {
          e.preventDefault();
          setDropSide(null);
          const d = dragRef.current;
          setDragging(null);
          if (d && d.side !== side) runTransfer(d.side, d.entry);
        }}
      >
        <div className="pane-head">
          <span className="pane-title">
            {isRemote ? (isFtp ? t("远端 · FTP") : t("远端")) : t("本机")}
          </span>
          <button
            className="icon-btn"
            title={t("返回上级")}
            onClick={() => {
              if (!isRemote) api.localParent(path).then(setLocalPath);
              else setRemotePath(parentPath(path));
            }}
          >
            <IconArrowUp />
          </button>
          <button className="icon-btn" title={t("刷新")} onClick={() => refresh(side)}>
            <IconRefresh />
          </button>
          <button className="icon-btn" title={t("新建文件夹")} onClick={() => doMkdir(side)}>
            <IconFolderPlus />
          </button>
          <div
            className="pane-path"
            title={t("点击可直接编辑路径")}
            onClick={() => setEditingPath({ side, value: path })}
          >
            {editingPath?.side === side ? null : path}
          </div>
          {isRemote && !isFtp && (
            <>
              <BookmarkBar
                hostId={hostId}
                onGo={(p) => {
                  setRemotePath(p);
                  setMarks({ side: "remote", paths: [] });
                }}
              />
              <button
                className="icon-btn"
                title={t("在该目录下递归检索文件")}
                onClick={() =>
                  setFinder({ open: true, q: "", busy: false, hits: [], err: null })
                }
              >
                <IconSearch />
              </button>
            </>
          )}
          {editingPath?.side === side && (
            <input
              className="path-input"
              autoFocus
              value={editingPath.value}
              onChange={(e) => setEditingPath({ side, value: e.target.value })}
              onBlur={() => {
                const v = editingPath.value.trim();
                setEditingPath(null);
                if (!v) return;
                if (side === "local") setLocalPath(v);
                else setRemotePath(v);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                if (e.key === "Escape") setEditingPath(null);
              }}
            />
          )}
          <div
            className={`pane-filter ${filter[side] ? "on" : ""}`}
            onClick={(ev) => ev.currentTarget.querySelector("input")?.focus()}
          >
            <IconSearch size={12} />
            <input
              value={filter[side]}
              placeholder={t("过滤")}
              spellCheck={false}
              onChange={(e) =>
                setFilter((f) => ({ ...f, [side]: e.target.value }))
              }
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  setFilter((f) => ({ ...f, [side]: "" }));
                  (e.target as HTMLInputElement).blur();
                }
              }}
            />
            {filter[side] && (
              <button
                className="filter-clear"
                title={t("清空过滤")}
                onClick={() => setFilter((f) => ({ ...f, [side]: "" }))}
              >
                ×
              </button>
            )}
          </div>
          {/* 视图切换：和 Windows 资源管理器一样的三种排布 */}
          <div className="seg" title={t("显示方式")}>
            <button
              className={view === "details" ? "on" : ""}
              title={t("详细信息")}
              onClick={() => {
                setView("details");
              }}
            >
              <IconDetails size={13} />
            </button>
            <button
              className={view === "grid" ? "on" : ""}
              title={t("大图标")}
              onClick={() => {
                setView("grid");
              }}
            >
              <IconGrid size={13} />
            </button>
            <button
              className={view === "list" ? "on" : ""}
              title={t("列表")}
              onClick={() => {
                setView("list");
              }}
            >
              <IconList size={13} />
            </button>
          </div>
        </div>

        {marks.side === side && marks.paths.length > 1 && (
          <div className="mark-bar">
            <span className="mark-count">{t("已选 {n} 项", { n: marks.paths.length })}</span>
            <span className="spacer" />
            <button
              className="mark-act"
              onClick={() => {
                const picked = entries.filter((x) => marks.paths.includes(x.path));
                picked.forEach((x) => runTransfer(side, x));
                setMarks({ side, paths: [] });
              }}
            >
              {t("传到对侧")}
            </button>
            <button
              className="mark-act danger"
              onClick={() => {
                const picked = entries.filter((x) => marks.paths.includes(x.path));
                void doDeleteMany(side, picked);
              }}
            >
              {t("删除")}
            </button>
            <button className="mark-act quiet" onClick={() => setMarks({ side, paths: [] })}>
              {t("取消")}
            </button>
          </div>
        )}

        <div className="pane-body">
          {entries.length === 0 && (
            <div className="empty-row">
              {q && total > 0 ? t("没有匹配「{q}」的条目", { q: filter[side].trim() }) : t("空目录")}
            </div>
          )}

          {view === "details" && entries.length > 0 && (
            <table className="files">
              <thead>
                <tr>
                  <th>{t("名称")}</th>
                  <th className="right">{t("大小")}</th>
                  <th className="time-col">{t("修改时间")}</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((e) => {
                  const isSel = selected?.side === side && selected.entry.path === e.path;
                  const isMarked = marks.side === side && marks.paths.includes(e.path);
                  return (
                    <tr
                      key={e.path}
                      className={`${isSel ? "selected" : ""} ${isMarked ? "marked" : ""}`}
                      {...itemHandlers(side, e, entries)}
                    >
                      <td>{nameCell(side, e)}</td>
                      <td className="right mono">{e.is_dir ? "—" : humanSize(e.size)}</td>
                      <td className="mono time-col" title={fullTime(e.modified)}>
                        {fmtTime(e.modified)}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}

          {view === "grid" && entries.length > 0 && (
            <div className="file-grid">
              {entries.map((e) => {
                const isSel = selected?.side === side && selected.entry.path === e.path;
                const isMarked = marks.side === side && marks.paths.includes(e.path);
                return (
                  <div
                    key={e.path}
                    className={`grid-cell ${isSel ? "selected" : ""} ${
                      isMarked ? "marked" : ""
                    } ${e.is_dir ? "is-dir" : ""}`}
                    title={`${e.name}\n${e.is_dir ? t("目录") : humanSize(e.size)}`}
                    {...itemHandlers(side, e, entries)}
                  >
                    <FileIcon entry={e} big />
                    <span className="grid-name">{e.name}</span>
                    {renaming?.side === side && renaming.entry.path === e.path && (
                      <input
                        className="rename-input"
                        autoFocus
                        value={renaming.value}
                        onChange={(ev) =>
                          setRenaming({ side, entry: e, value: ev.target.value })
                        }
                        onBlur={() => doRename(side, e, renaming.value)}
                        onKeyDown={(ev) => {
                          if (ev.key === "Enter") doRename(side, e, renaming.value);
                          if (ev.key === "Escape") setRenaming(null);
                        }}
                        onClick={(ev) => ev.stopPropagation()}
                      />
                    )}
                  </div>
                );
              })}
            </div>
          )}

          {view === "list" && entries.length > 0 && (
            <div className="file-rows">
              {entries.map((e) => {
                const isSel = selected?.side === side && selected.entry.path === e.path;
                const isMarked = marks.side === side && marks.paths.includes(e.path);
                return (
                  <div
                    key={e.path}
                    className={`row ${isSel ? "selected" : ""} ${isMarked ? "marked" : ""}`}
                    {...itemHandlers(side, e, entries)}
                  >
                    {nameCell(side, e)}
                    <span className="spacer" />
                    <span className="dim mono">{e.is_dir ? "" : humanSize(e.size)}</span>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
    );
  };

  return (
    <div className="filebrowser" onClick={() => menu && setMenu(null)}>
      <div className="fb-toolbar">
        <span className="hint">
          <IconSwap size={14} /> {t("拖文件或文件夹到另一侧即传输 · 双击进目录 · 右键更多操作")}
        </span>
        <div className="spacer" />
        <button
          className={`btn icon-text ${settings.showPreview ? "on" : ""}`}
          title={settings.showPreview ? t("收起预览面板") : t("显示预览面板")}
          onClick={onTogglePreview}
        >
          <IconEye size={14} />
          {t("预览")}
        </button>
        <label className="sel" title={t("目标已存在同名文件时怎么办")}>
          <span>{t("冲突")}</span>
          <select
            value={conflict}
            onChange={(e) => {
              const v = e.target.value as ConflictPolicy;
              setConflict(v);
              localStorage.setItem(CONFLICT_KEY, v);
            }}
          >
            <option value="skip">{t("跳过")}</option>
            <option value="overwrite">{t("覆盖")}</option>
            <option value="rename">{t("保留两者")}</option>
          </select>
        </label>
        {clipboard && (
          <button
            className="btn icon-text"
            onClick={() => doPaste(clipboard.side === "local" ? "remote" : "local")}
          >
            <IconPaste size={14} />
            {t("粘贴「{name}」", { name: clipboard.entry.name })}
          </button>
        )}
        {running.length > 0 && (
          <span className="pill">
            {t("{n} 个传输中", { n: running.length })}
            {running.some((x) => x.isTree) && t(" · 含目录")}
          </span>
        )}
      </div>

      {error && (
        <div className="error-banner">
          <IconAlert size={14} />
          <span>{error}</span>
          <button className="icon-btn tiny" onClick={() => setError(null)}>
            <IconClose size={13} />
          </button>
        </div>
      )}

      <div
        className="fb-body"
        ref={bodyRef}
        style={
          {
            "--pv-w": `${Math.round(pvWidth)}px`,
            "--split": `${splitPct}%`,
          } as React.CSSProperties
        }
      >
        <div className="fb-panes" ref={panesRef}>
          {renderPane("local", localEntries, localPath ?? "")}
          <div
            className="fb-divider"
            onMouseDown={startSplitDrag}
            onDoubleClick={() => {
              setSplitPct(50);
              localStorage.setItem("nexere.split", "50");
            }}
            title={t("拖动调整两栏宽度，双击复位")}
          />
          {renderPane("remote", remoteEntries, remotePath)}
        </div>
        {settings.showPreview && (
          <div
            className="pv-resizer"
            onMouseDown={startPvDrag}
            onDoubleClick={() => {
              setPvWidth(400);
              localStorage.setItem("nexere.pvwidth", "400");
            }}
            title={t("拖动调整预览宽度，双击复位")}
          />
        )}
        {settings.showPreview && (
          <Preview
            hostId={hostId}
            side={selected?.side ?? "remote"}
            entry={selected?.entry ?? null}
            onError={setError}
            onDirtyChange={(d) => {
              previewDirtyRef.current = d;
            }}
          />
        )}
      </div>

      {sysDrag && (
        <div className="sys-drop-overlay">
          <div className="sys-drop-box">
            <IconUpload size={26} />
            <strong>{t("松手上传到远端")}</strong>
            <span className="mono">{remotePath}</span>
            <span className="sub">{t("文件夹会整棵传过去，同名文件按「{p}」处理", { p: policyLabel(conflict) })}</span>
          </div>
        </div>
      )}

      {tasks.length > 0 && (
        <div className="transfer-bar">
          <div className="transfer-head">
            <span className="mono dim">
              {tasks.filter((t) => t.status === "running").length > 0
                ? t("{n} 个进行中", { n: tasks.filter((x) => x.status === "running").length })
                : t("传输完成")}
              {tasks.length > 3 ? t(" · 共 {n} 项", { n: tasks.length }) : ""}
            </span>
            <span className="spacer" />
            {tasks.some((t) => t.status !== "running") && (
              <button
                className="tclear"
                title={t("从列表里移除已完成 / 失败的条目")}
                onClick={() => setTasks((list) => list.filter((t) => t.status === "running"))}
              >
                {t("清除已完成")}
              </button>
            )}
          </div>
          {tasks.slice(0, 3).map((task) => (
            <div className={`transfer-item ${task.status}`} key={task.id}>
              <span className="tidir">
                {task.status === "done" ? (
                  <IconCheck size={13} />
                ) : task.status === "failed" ? (
                  <IconAlert size={13} />
                ) : task.direction === "upload" ? (
                  <IconUpload size={13} />
                ) : (
                  <IconDownload size={13} />
                )}
              </span>
              <span className="tname" title={task.error ?? task.name}>
                {task.isTree && <span className="tbadge">{t("目录")}</span>}
                {task.name}
              </span>
              <span className="tbar">
                <span
                  className={`tfill ${task.status}`}
                  style={{ width: `${Math.round((task.progress ?? 0) * 100)}%` }}
                />
              </span>
              <span className="tstate mono">
                {task.status === "running"
                  ? task.isTree && task.files && task.files.total > 0
                    ? `${task.files.done}/${task.files.total} · ${Math.round((task.progress ?? 0) * 100)}%`
                    : `${Math.round((task.progress ?? 0) * 100)}%`
                  : task.status === "done"
                  ? t("完成")
                  : task.failedCount
                  ? t("{n} 个失败", { n: task.failedCount })
                  : t("失败")}
              </span>
              {task.target && task.direction === "download" && (
                <span className="tdest" title={task.target}>
                  <span className="tdest-path">{task.target}</span>
                  {task.status === "done" && (
                    <button
                      className="tdest-link"
                      title={t("在文件管理器里打开下载位置")}
                      onClick={() => {
                        api.localReveal(task.target!).catch((e) => {
                          setError(String(e));
                        });
                      }}
                    >
                      {t("打开文件夹")}
                    </button>
                  )}
                </span>
              )}
            </div>
          ))}
        </div>
      )}

      {busyTip && <div className="fb-toast">{busyTip}</div>}

      {finder.open && (
        <div className="finder" onClick={(e) => e.stopPropagation()}>
          <div className="finder-head">
            <IconSearch size={14} />
            <input
              autoFocus
              value={finder.q}
              placeholder={t("在 / 目录下递归检索文件名")}
              spellCheck={false}
              onChange={(e) => setFinder({ ...finder, q: e.target.value })}
              onKeyDown={async (e) => {
                if (e.key === "Escape") setFinder({ ...finder, open: false });
                if (e.key !== "Enter") return;
                const q = finder.q.trim();
                if (!q) return;
                setFinder({ ...finder, busy: true, err: null });
                try {
                  const hits = await api.findPaths(hostId, remotePath, q, 200);
                  setFinder({ open: true, q, busy: false, hits, err: null });
                } catch (err) {
                  setFinder({
                    open: true,
                    q,
                    busy: false,
                    hits: [],
                    err: String(err),
                  });
                }
              }}
            />
            <button
              className="btn small"
              onClick={() => setFinder({ ...finder, open: false })}
            >
              {t("关闭")}
            </button>
          </div>
          <div className="finder-body">
            {finder.busy && <div className="finder-tip">{t("检索中…")}</div>}
            {finder.err && <div className="pro-error">{finder.err}</div>}
            {!finder.busy && !finder.err && finder.hits.length === 0 && (
              <div className="finder-tip">
                {t("输入关键字后回车。深度上限 4 层，最多 200 条")}
              </div>
            )}
            {finder.hits.map((h) => (
              <button
                className="finder-row"
                key={h.path}
                onClick={() => {
                  setRemotePath(parentPath(h.path));
                  setFinder({ ...finder, open: false });
                }}
                title={h.path}
              >
                <span className="fh-name">{h.name}</span>
                <span className="fh-path">{parentPath(h.path)}</span>
                <span className="fh-size">
                  {h.isDir ? t("目录") : humanSize(h.size)}
                </span>
              </button>
            ))}
          </div>
        </div>
      )}

      {attr && (
        <div className="modal-mask" onMouseDown={() => setAttr(null)}>
          <div className="modal narrow" onMouseDown={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h3>{t("属性与权限")}</h3>
              <button className="icon-btn" onClick={() => setAttr(null)} title={t("关闭")}>
                <IconClose />
              </button>
            </div>
            <div className="modal-body">
              <div className="setting-row">
                <div>
                  <div className="setting-name">{t("路径")}</div>
                  <div className="setting-desc">{attr.entry.path}</div>
                </div>
              </div>
              <div className="setting-row">
                <div>
                  <div className="setting-name">{t("权限")}</div>
                  <div className="setting-desc">{t("八进制，例如 644、755")}</div>
                </div>
                <input
                  className="pro-input"
                  placeholder="644"
                  value={attrForm.mode}
                  onChange={(e) =>
                    setAttrForm({ ...attrForm, mode: e.target.value })
                  }
                />
              </div>
              <div className="setting-row">
                <div>
                  <div className="setting-name">{t("属主")}</div>
                  <div className="setting-desc">{t("user 或 user:group")}</div>
                </div>
                <input
                  className="pro-input"
                  placeholder="www-data:www-data"
                  value={attrForm.owner}
                  onChange={(e) =>
                    setAttrForm({ ...attrForm, owner: e.target.value })
                  }
                />
              </div>
              <div className="setting-row">
                <div>
                  <div className="setting-name">{t("修改时间")}</div>
                  <div className="setting-desc">{t("2026-12-14 10:00 这种格式")}</div>
                </div>
                <input
                  className="pro-input"
                  placeholder="2026-12-14 10:00"
                  value={attrForm.mtime}
                  onChange={(e) =>
                    setAttrForm({ ...attrForm, mtime: e.target.value })
                  }
                />
              </div>
            </div>
            <div className="modal-foot">
              <div className="spacer" />
              <button className="btn" onClick={() => setAttr(null)}>
                {t("取消")}
              </button>
              <button
                className="btn primary"
                onClick={async () => {
                  try {
                    await api.setAttrs(hostId, attr.entry.path, attrForm);
                    setAttr(null);
                    refresh("remote");
                    setBusyTip(t("属性已更新"));
                    setTimeout(() => setBusyTip(null), 2000);
                  } catch (err) {
                    setBusyTip(t("修改失败：") + String(err));
                  }
                }}
              >
                {t("保存")}
              </button>
            </div>
          </div>
        </div>
      )}

      {menu && (
        <div
          className="ctx-menu"
          style={{ left: menu.x, top: menu.y }}
          onClick={(e) => e.stopPropagation()}
        >
          {menu.entry?.is_dir && (
            <button
              onClick={() => {
                openEntry(menu.side, menu.entry!);
                setMenu(null);
              }}
            >
              <IconFolderPlus size={14} />
              {t("打开")}
            </button>
          )}
          {menu.entry && (
            <button
              onClick={() => {
                runTransfer(menu.side, menu.entry!);
                setMenu(null);
              }}
            >
              {menu.side === "local" ? <IconUpload size={14} /> : <IconDownload size={14} />}
              {menu.side === "local" ? t("上传到远端") : t("下载到本机")}
              {menu.entry.is_dir && t("（含全部内容）")}
            </button>
          )}
          {menu.entry && (
            <>
              <button
                onClick={() => {
                  setClipboard({ side: menu.side, entry: menu.entry! });
                  setMenu(null);
                }}
              >
                <IconCopy size={14} />
                {t("复制")}
              </button>
              <button
                onClick={() => {
                  setRenaming({
                    side: menu.side,
                    entry: menu.entry!,
                    value: menu.entry!.name,
                  });
                  setMenu(null);
                }}
              >
                <IconPencil size={14} />
                {t("重命名")}
              </button>
              <button
                className="danger"
                onClick={() => {
                  doDelete(menu.side, menu.entry!);
                  setMenu(null);
                }}
              >
                <IconTrash size={14} />
                {t("删除")}
              </button>
              {menu.side === "remote" && !isFtp && (
                <>
                  <div className="ctx-sep" />
                  <button
                    onClick={async () => {
                      const e = menu.entry!;
                      setMenu(null);
                      const names =
                        marks.side === "remote" && marks.paths.includes(e.path)
                          ? marks.paths.map((p) => p.split("/").pop() || p)
                          : [e.name];
                      setBusyTip(t("正在打包…"));
                      try {
                        const out = await api.archiveCreate(
                          hostId,
                          remotePath,
                          names,
                          "tar.gz"
                        );
                        await refresh("remote");
                        setBusyTip(t("已生成 {p}", { p: out }));
                      } catch (err) {
                        setBusyTip(t("打包失败：") + String(err));
                      } finally {
                        setTimeout(() => setBusyTip(null), 2600);
                      }
                    }}
                  >
                    <IconArchive size={14} />
                    {t("压缩为 tar.gz")}
                  </button>
                  <button
                    onClick={async () => {
                      const e = menu.entry!;
                      setMenu(null);
                      setBusyTip(t("正在打包…"));
                      try {
                        const out = await api.archiveCreate(
                          hostId,
                          remotePath,
                          [e.name],
                          "zip"
                        );
                        await refresh("remote");
                        setBusyTip(t("已生成 {p}", { p: out }));
                      } catch (err) {
                        setBusyTip(t("打包失败：") + String(err));
                      } finally {
                        setTimeout(() => setBusyTip(null), 2600);
                      }
                    }}
                  >
                    <IconArchive size={14} />
                    {t("压缩为 zip")}
                  </button>
                  {/\.(zip|tar\.gz|tgz|tar\.xz|txz|tar\.bz2|tar|gz)$/i.test(
                    menu.entry!.name
                  ) && (
                    <button
                      onClick={async () => {
                        const e = menu.entry!;
                        setMenu(null);
                        setBusyTip(t("正在解压…"));
                        try {
                          await api.archiveExtract(hostId, e.path, remotePath);
                          await refresh("remote");
                          setBusyTip(null);
                        } catch (err) {
                          setBusyTip(t("解压失败：") + String(err));
                          setTimeout(() => setBusyTip(null), 3000);
                        }
                      }}
                    >
                      <IconExtract size={14} />
                      {t("解压到当前目录")}
                    </button>
                  )}
                  <button
                    onClick={() => {
                      const e = menu.entry!;
                      setAttr({ entry: e });
                      setAttrForm({ mode: "", owner: "", mtime: "" });
                      setMenu(null);
                    }}
                  >
                    <IconGear size={14} />
                    {t("属性与权限")}
                  </button>
                  <button
                    onClick={async () => {
                      const dir = menu.entry!.is_dir
                        ? menu.entry!.path
                        : remotePath;
                      const label = dir.split("/").filter(Boolean).pop() || "/";
                      try {
                        const all = await api.bookmarksGet();
                        if (all.some((b) => b.hostId === hostId && b.path === dir)) {
                          setBusyTip(t("该路径已在收藏中"));
                        } else {
                          await api.bookmarksSet([
                            ...all,
                            {
                              id: `b${Date.now()}`,
                              hostId,
                              label,
                              path: dir,
                            },
                          ]);
                          setBusyTip(t("已加入收藏"));
                        }
                      } catch (err) {
                        setBusyTip(t("收藏失败：") + String(err));
                      } finally {
                        setTimeout(() => setBusyTip(null), 2200);
                      }
                    }}
                  >
                    <IconStar size={14} />
                    {t("收藏此路径")}
                  </button>
                </>
              )}
            </>
          )}
          <button
            onClick={() => {
              void doPaste(menu.side);
              setMenu(null);
            }}
          >
            <IconPaste size={14} />
            {t("粘贴到此处")}
          </button>
          <div className="ctx-sep" />
          <button
            onClick={() => {
              doMkdir(menu.side);
              setMenu(null);
            }}
          >
            <IconFolderPlus size={14} />
            {t("新建文件夹")}
          </button>
          <button
            onClick={() => {
              refresh(menu.side);
              setMenu(null);
            }}
          >
            <IconRefresh size={14} />
            {t("刷新")}
          </button>
          {menu.side === "remote" && (
            <button
              onClick={() => {
                setRemotePath("/");
                setMenu(null);
              }}
            >
              <IconArrowUp size={14} />
              {t("回到根目录")}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

function policyLabel(p: ConflictPolicy): string {
  switch (p) {
    case "overwrite":
      return tr("覆盖");
    case "skip":
      return tr("跳过");
    case "rename":
      return tr("保留两者");
  }
}