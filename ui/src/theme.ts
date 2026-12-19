/**
 * 主题与偏好的持久化。
 *
 * 为什么放 localStorage 而不是加密库：
 * 这些值（亮/暗、字号、记住的目录）不含任何凭据，放进 vault 只会让
 * 每次改主题都要重新输主密码。localStorage 在 Tauri 的 WebView 里
 * 同样是持久化的，且不随 vault 一起被锁。
 */
import { DEFAULT_SETTINGS, type Settings } from "./types";

const KEY = "nexere.settings.v1";

export function loadSettings(): Settings {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return { ...DEFAULT_SETTINGS };
    const s: Settings = {
      ...DEFAULT_SETTINGS,
      ...(JSON.parse(raw) as Partial<Settings>),
    };
    // 旧版本默认值是 nexere-ssh/nexere；仓库迁到 cookiesky01/Nexere 后自动迁移，
    // 否则老用户会一直查到旧仓库（或 404）。用户自定义的其他仓库保留。
    if (!s.updateRepo || s.updateRepo === "nexere-ssh/nexere") {
      s.updateRepo = DEFAULT_SETTINGS.updateRepo;
    }
    return s;
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

export function saveSettings(s: Settings) {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* 隐私模式下写不进去，忽略即可 */
  }
}

const inTauri = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/**
 * 主题通过 `<html data-theme="light">` 切换，CSS 里只改变量，不动结构。
 * Tauri 下还要同步原生窗口主题，否则标题栏/系统菜单会一直停在配置里的
 * 初始值（之前写死为 Dark），与页面亮暗不一致。
 */
export function applyTheme(theme: Settings["theme"]) {
  document.documentElement.dataset.theme = theme;
  if (!inTauri()) return;
  void import("@tauri-apps/api/window")
    .then(({ getCurrentWindow }) => getCurrentWindow().setTheme(theme === "high-contrast" ? "dark" : theme))
    .catch(() => undefined);
}

export type Appearance = Pick<Settings, "theme" | "accent" | "lang">;

/** 主窗口改了外观后通知其它窗口（例如独立远程会话窗口）。 */
export function broadcastAppearance(appearance: Appearance) {
  if (!inTauri()) return;
  void import("@tauri-apps/api/event")
    .then(({ emit }) => emit("nexere://appearance", appearance))
    .catch(() => undefined);
}

export async function listenAppearance(
  onChange: (appearance: Appearance) => void
): Promise<() => void> {
  if (!inTauri()) return () => undefined;
  const { listen } = await import("@tauri-apps/api/event");
  return listen<Appearance>("nexere://appearance", (event) =>
    onChange(event.payload)
  );
}

/** 强调色同理：`data-accent` 覆盖 --accent 两个变量即可，不需要重排任何组件。 */
export function applyAccent(accent: Settings["accent"]) {
  if (!accent || accent === "nexere") delete document.documentElement.dataset.accent;
  else document.documentElement.dataset.accent = accent;
}

// ------------------------------------------------------------ 记住目录

const pathKey = (hostId: string, side: "local" | "remote") =>
  `nexere.path.${hostId}.${side}`;

export function loadPath(hostId: string, side: "local" | "remote"): string | null {
  try {
    return localStorage.getItem(pathKey(hostId, side));
  } catch {
    return null;
  }
}

export function savePath(hostId: string, side: "local" | "remote", path: string) {
  try {
    localStorage.setItem(pathKey(hostId, side), path);
  } catch {
    /* 忽略 */
  }
}
