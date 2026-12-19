/**
 * 设置面板。
 *
 * 只放"改了立刻能感觉到"的选项，不做大而全的配置中心——
 * 运维工具最怕的就是设置项比功能还多。
 *
 * 语言放第一栏：它是"进来第一眼要改"的东西，藏在最后一行等于没有。
 */
import { useEffect, useState } from "react";
import type { Lang, RdpKnownHost, Settings } from "../types";
import { useT } from "../i18n";
import { api } from "../api";
import { useServerSettings } from "../serverSettings";
import { IconClose } from "./Icons";
import { AiSection, AuditSection, SyncSection, UpdateSection } from "./ProPanels";

interface Props {
  settings: Settings;
  onChange: (s: Settings) => void;
  onClose: () => void;
  onLock: () => void;
}

/** 语言下拉的选项。加语言时这里和 `i18n.ts` 一起加。 */
const LANGS: [Lang, string][] = [
  ["zh", "简体中文"],
  ["en", "English"],
  ["auto", "跟随系统"],
];

/** 限速档位。写成固定档而不是自由输入：绝大多数人只是想"别把公司带宽吃满"。 */
const RATE_STEPS: [number, string][] = [
  [0, "不限速"],
  [128, "128 KB/s"],
  [512, "512 KB/s"],
  [1024, "1 MB/s"],
  [2048, "2 MB/s"],
  [5120, "5 MB/s"],
  [10240, "10 MB/s"],
];

export default function SettingsDialog({ settings, onChange, onClose, onLock }: Props) {
  const t = useT();
  const [server, patchServer] = useServerSettings();
  const [autostart, setAutostart] = useState(false);
  const [rdpHosts, setRdpHosts] = useState<RdpKnownHost[] | null>(null);
  const [rdpErr, setRdpErr] = useState("");

  useEffect(() => {
    api.autostartGet().then(setAutostart).catch(() => {});
    api
      .rdpKnownHosts()
      .then(setRdpHosts)
      .catch(() => setRdpHosts([]));
  }, []);

  const splitRdpKey = (key: string): [string, number] => {
    if (key.startsWith("[")) {
      const end = key.lastIndexOf("]:");
      return [key.slice(1, end), Number(key.slice(end + 2))];
    }
    const at = key.lastIndexOf(":");
    return [key.slice(0, at), Number(key.slice(at + 1))];
  };
  const forgetRdp = async (key: string) => {
    const [host, port] = splitRdpKey(key);
    try {
      await api.rdpForgetHost(host, port);
      setRdpHosts((list) => (list ?? []).filter((h) => h.key !== key));
      setRdpErr("");
    } catch {
      setRdpErr(t("删除失败"));
    }
  };

  // Esc 关闭设置；与其它对话框保持一致，避免设置面板挡住后续操作
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const toggleAutostart = async (next: boolean) => {
    setAutostart(next);
    try {
      await api.autostartSet(next);
    } catch {
      // 失败回滚，别让开关停在一个没生效的状态上
      setAutostart(!next);
    }
  };
  const set = <K extends keyof Settings>(key: K, value: Settings[K]) =>
    onChange({ ...settings, [key]: value });

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal narrow"
        role="dialog"
        aria-modal="true"
        aria-label={t("设置")}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="modal-head">
          <h3>{t("设置")}</h3>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            <IconClose />
          </button>
        </div>

        <div className="modal-body">
          <div className="setting-row">
            <div>
              <div className="setting-name">{t("界面语言")}</div>
              <div className="setting-desc">
                {t("切换即时生效；跟随系统时按系统区域设置自动选择")}
              </div>
            </div>
            <select
              value={settings.lang}
              onChange={(e) => set("lang", e.target.value as Lang)}
            >
              {LANGS.map(([v, label]) => (
                <option key={v} value={v}>
                  {t(label)}
                </option>
              ))}
            </select>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("主题")}</div>
              <div className="setting-desc">{t("深色主题适用于低光照环境，浅色主题适用于明亮环境；高对比度强化边框、文字与焦点提示")}</div>
            </div>
            <div className="seg">
              <button
                className={settings.theme === "dark" ? "on" : ""}
                onClick={() => set("theme", "dark")}
              >
                {t("暗色")}
              </button>
              <button
                className={settings.theme === "light" ? "on" : ""}
                onClick={() => set("theme", "light")}
              >
                {t("亮色")}
              </button>
              <button
                className={settings.theme === "high-contrast" ? "on" : ""}
                onClick={() => set("theme", "high-contrast")}
                data-testid="theme-high-contrast"
              >
                {t("高对比")}
              </button>
            </div>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("强调色")}</div>
              <div className="setting-desc">{t("统一作用于主按钮、选中态与焦点边框")}</div>
            </div>
            <div className="accent-row">
              {(
                [
                  ["nexere", "#e2543c", "朱红"],
                  ["teal", "#14a08c", "青"],
                  ["violet", "#8b5cf6", "紫"],
                  ["amber", "#d9962a", "琥珀"],
                  ["blue", "#3b82f6", "蓝"],
                ] as const
              ).map(([key, color, label]) => (
                <button
                  key={key}
                  className={`accent-dot ${settings.accent === key ? "on" : ""}`}
                  style={{ background: color }}
                  title={t(label)}
                  onClick={() => set("accent", key)}
                />
              ))}
            </div>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("记住文件目录")}</div>
              <div className="setting-desc">
                {t("重新连接同一主机时恢复上次的本机与远端路径")}
              </div>
            </div>
            <button
              className={`switch ${settings.rememberPaths ? "on" : ""}`}
              onClick={() => set("rememberPaths", !settings.rememberPaths)}
              aria-pressed={settings.rememberPaths}
            >
              <span />
            </button>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("终端字号")}</div>
              <div className="setting-desc">
                {t("当前 {n}px", { n: settings.terminalFontSize })}
              </div>
            </div>
            <input
              type="range"
              min={11}
              max={18}
              value={settings.terminalFontSize}
              onChange={(e) => set("terminalFontSize", Number(e.target.value))}
            />
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("文件列表视图")}</div>
              <div className="setting-desc">{t("新建面板的默认视图，两侧面板可独立切换")}</div>
            </div>
            <div className="seg">
              {(
                [
                  ["details", "详细"],
                  ["grid", "大图标"],
                  ["list", "列表"],
                ] as const
              ).map(([v, label]) => (
                <button
                  key={v}
                  className={settings.fileView === v ? "on" : ""}
                  onClick={() => set("fileView", v)}
                >
                  {t(label)}
                </button>
              ))}
            </div>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("显示预览面板")}</div>
              <div className="setting-desc">
                {t("选中文件时在右侧显示内容，文本自动进行语法着色")}
              </div>
            </div>
            <button
              className={`switch ${settings.showPreview ? "on" : ""}`}
              onClick={() => set("showPreview", !settings.showPreview)}
              aria-pressed={settings.showPreview}
            >
              <span />
            </button>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("传输限速")}</div>
              <div className="setting-desc">
                {t("上传与下载共用此上限，避免传输占满整条链路")}
              </div>
            </div>
            <select
              value={server.rateLimitKbps}
              onChange={(e) => patchServer({ rateLimitKbps: Number(e.target.value) })}
            >
              {RATE_STEPS.map(([v, label]) => (
                <option key={v} value={v}>
                  {t(label)}
                </option>
              ))}
            </select>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("复制后清空剪贴板")}</div>
              <div className="setting-desc">
                {t("复制敏感内容后按设定延时清除系统剪贴板")}
              </div>
            </div>
            <select
              value={server.clipboardClearSecs}
              onChange={(e) => patchServer({ clipboardClearSecs: Number(e.target.value) })}
            >
              <option value={0}>{t("不清空")}</option>
              <option value={15}>{t("15 秒")}</option>
              <option value={30}>{t("30 秒")}</option>
              <option value={60}>{t("1 分钟")}</option>
              <option value={120}>{t("2 分钟")}</option>
            </select>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("远程桌面剪贴板同步")}</div>
              <div className="setting-desc">
                {t("RDP 会话内本机与远端双向同步文本剪贴板；关闭后不声明 CLIPRDR 通道")}
              </div>
            </div>
            <button
              className={`switch ${server.rdpClipboard ? "on" : ""}`}
              onClick={() => patchServer({ rdpClipboard: !server.rdpClipboard })}
              aria-pressed={server.rdpClipboard}
            >
              <span />
            </button>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("远程桌面音频播放")}</div>
              <div className="setting-desc">
                {t("播放远端桌面的声音；本机无音频输出设备时自动静音并在会话内提示")}
              </div>
            </div>
            <button
              className={`switch ${server.rdpAudio ? "on" : ""}`}
              onClick={() => patchServer({ rdpAudio: !server.rdpAudio })}
              aria-pressed={server.rdpAudio}
            >
              <span />
            </button>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("X11 转发")}</div>
              <div className="setting-desc">
                {t("在 SSH 终端中转发远端 X11 到本机 X 服务器；需先启动 VcXsrv/Xming 并允许本地连接，对新建终端生效")}
              </div>
            </div>
            <button
              className={`switch ${server.x11Forward ? "on" : ""}`}
              onClick={() => patchServer({ x11Forward: !server.x11Forward })}
              aria-pressed={server.x11Forward}
            >
              <span />
            </button>
          </div>

          {server.x11Forward && (
            <div className="setting-row">
              <div>
                <div className="setting-name">{t("X11 显示地址")}</div>
                <div className="setting-desc">
                  {t("本机 X 服务器地址，如 127.0.0.1:0（VcXsrv/Xming 默认 TCP 6000）或 Linux 下的 :0")}
                </div>
              </div>
              <input
                className="input"
                style={{ width: 170 }}
                value={server.x11Display}
                placeholder="127.0.0.1:0"
                onChange={(e) => patchServer({ x11Display: e.target.value })}
                aria-label={t("X11 显示地址")}
              />
            </div>
          )}

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("文件面板跟随终端目录")}</div>
              <div className="setting-desc">
                {t("终端内 cd 之后，文件面板同步跳到该路径（需 shell 支持 OSC 7 上报）")}
              </div>
            </div>
            <button
              className={`switch ${settings.followCwd ? "on" : ""}`}
              onClick={() => set("followCwd", !settings.followCwd)}
              aria-pressed={settings.followCwd}
            >
              <span />
            </button>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("危险命令执行前确认")}</div>
              <div className="setting-desc">
                {t("命中删除根目录、格式化磁盘等模式时拦截一次，确认后才发送")}
              </div>
            </div>
            <button
              className={`switch ${settings.confirmDanger ? "on" : ""}`}
              onClick={() => set("confirmDanger", !settings.confirmDanger)}
              aria-pressed={settings.confirmDanger}
            >
              <span />
            </button>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("关闭窗口时最小化到托盘")}</div>
              <div className="setting-desc">
                {t("关闭此项后，关闭主窗口即退出进程；托盘菜单始终提供退出项")}
              </div>
            </div>
            <button
              className={`switch ${server.closeToTray ? "on" : ""}`}
              onClick={() => patchServer({ closeToTray: !server.closeToTray })}
              aria-pressed={server.closeToTray}
            >
              <span />
            </button>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("开机自动启动")}</div>
              <div className="setting-desc">{t("登录系统后在后台启动并驻留托盘")}</div>
            </div>
            <button
              className={`switch ${autostart ? "on" : ""}`}
              onClick={() => toggleAutostart(!autostart)}
              aria-pressed={autostart}
            >
              <span />
            </button>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-name">{t("闲置自动锁库")}</div>
              <div className="setting-desc">
                {t("空闲超时后清除内存中的主密钥，恢复会话需重新验证")}
              </div>
            </div>
            <select
              value={settings.autoLockMinutes}
              onChange={(e) => set("autoLockMinutes", Number(e.target.value))}
            >
              <option value={0}>{t("不自动锁")}</option>
              <option value={5}>{t("5 分钟")}</option>
              <option value={15}>{t("15 分钟")}</option>
              <option value={30}>{t("30 分钟")}</option>
              <option value={60}>{t("60 分钟")}</option>
            </select>
          </div>

          <AiSection settings={settings} onChange={onChange} />
          <SyncSection />
          <UpdateSection settings={settings} />
          <div className="setting-section rdp-known-section">
            <div className="setting-section-title">{t("已信任的 RDP 证书")}</div>
            <div className="setting-desc">
              {t("首次连接记录的服务器证书 SHA-256 指纹；删除后下次连接会重新按首次信任处理")}
            </div>
            {rdpHosts !== null && rdpHosts.length === 0 && (
              <div className="rdp-known-empty">{t("暂无已信任的 RDP 证书")}</div>
            )}
            {rdpHosts !== null && rdpHosts.length > 0 && (
              <ul className="rdp-known-list">
                {rdpHosts.map((h) => (
                  <li key={h.key} className="rdp-known-item">
                    <div className="rdp-known-info">
                      <div className="rdp-known-host">{h.key}</div>
                      <div className="rdp-known-fp" title={h.fingerprint}>
                        SHA256 {h.fingerprint}
                      </div>
                    </div>
                    <button
                      className="btn"
                      data-testid="rdp-forget"
                      onClick={() => void forgetRdp(h.key)}
                    >
                      {t("删除")}
                    </button>
                  </li>
                ))}
              </ul>
            )}
            {rdpErr && <div className="remote-error">{rdpErr}</div>}
          </div>
          <AuditSection />
        </div>

        <div className="modal-foot">
          <button className="btn" onClick={onLock}>
            {t("立即锁定")}
          </button>
          <div className="spacer" />
          <button className="btn primary" onClick={onClose}>
            {t("完成")}
          </button>
        </div>
      </div>
    </div>
  );
}