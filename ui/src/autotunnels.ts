/**
 * "解锁后自动建立"的隧道配置。
 *
 * 为什么存在前端而不是 Rust：这些配置只是"用户意图"，真正的
 * 转发句柄在后端内存里，进程一退就没了。存 localStorage 的好处是
 * 切换机器、切换数据目录都不会丢；坏处是清缓存会丢——所以界面上
 * 同时提供"配置备份"把整个凭据库导出，隧道配置不随库走。
 */
import { api } from "./api";

const KEY = "nexere.autoTunnels";

export interface AutoTunnel {
  hostId: string;
  bindPort: number;
  targetHost: string;
  targetPort: number;
}

export function loadAuto(): AutoTunnel[] {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return [];
    const list = JSON.parse(raw);
    return Array.isArray(list) ? list : [];
  } catch {
    // localStorage 被禁用或内容被手改坏了，当作没有
    return [];
  }
}

export function saveAuto(list: AutoTunnel[]) {
  try {
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch {
    /* 隐私模式下写不进去，忽略即可 */
  }
}

/**
 * 解锁后调用：把标记过"自动"的隧道重新建起来。
 *
 * 已经存在的（同一本地端口）会跳过，避免重复绑定导致端口占用报错。
 * 返回实际重建成功的条数，调用方可以用来提示"已恢复 2 条隧道"。
 */
export async function restoreAuto(): Promise<number> {
  const cfg = loadAuto();
  if (cfg.length === 0) return 0;

  const live = await api.tunnelList().catch(() => []);
  const taken = new Set(live.map((t) => t.bind));

  let n = 0;
  for (const c of cfg) {
    if (taken.has(`127.0.0.1:${c.bindPort}`)) continue;
    try {
      await api.tunnelStart(c.hostId, c.bindPort, c.targetHost, c.targetPort, true);
      n++;
    } catch {
      // 主机被删了、端口被别的程序占了，都只是这一条失败，不影响其它
    }
  }
  return n;
}