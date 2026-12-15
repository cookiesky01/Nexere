/**
 * 新增 / 编辑主机的表单。
 *
 * 设计上刻意不做"高级选项"折叠面板：运维场景里最烦的就是加台机器要点三次
 * 才能填端口。常用字段全部平铺，其余（标签、备注）放最后。
 */
import { useEffect, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import type { Host, ProtocolKind, SerialPortInfo } from "../types";
import { IconClose, IconEye, IconEyeOff, IconPlug } from "./Icons";

interface Props {
  initial?: Host | null;
  groups: string[];
  /** 已有主机列表，用来选跳板机（不能选自己） */
  hosts: Host[];
  onClose: () => void;
  onSaved: () => void;
}

/** 每种协议的默认端口 + 能不能用密钥。 */
const PROTOCOLS: { id: ProtocolKind; label: string; port: number; key: boolean }[] = [
  { id: "ssh", label: "SSH", port: 22, key: true },
  { id: "rdp", label: "RDP 桌面", port: 3389, key: false },
  { id: "vnc", label: "VNC 桌面", port: 5900, key: false },
  { id: "ftp", label: "FTP", port: 21, key: false },
  { id: "ftps", label: "FTPS", port: 21, key: false },
  { id: "telnet", label: "Telnet", port: 23, key: false },
  { id: "serial", label: "串口", port: 115200, key: false },
];

/** 常见波特率。老设备 9600/19200 仍很常见，工控与调试口常用到 921600 */
const BAUD_RATES = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];

function emptyHost(): Host {
  return {
    id: "",
    name: "",
    group: "",
    hostname: "",
    port: 22,
    username: "",
    auth: { kind: "password", password: "" },
    tags: [],
    note: "",
    protocol: "ssh",
    jump: null,
    agentForward: false,
  };
}

export default function HostDialog({ initial, groups, hosts, onClose, onSaved }: Props) {
  const t = useT();
  const [form, setForm] = useState<Host>(initial ? { ...initial } : emptyHost());
  const [authKind, setAuthKind] = useState<"password" | "key">(initial?.auth.kind ?? "password");
  // 后端 `list_hosts` 已脱敏，前端拿不到明文密码/口令；编辑时留空即沿用原值
  const [password, setPassword] = useState("");
  const [keyPath, setKeyPath] = useState(
    initial?.auth.kind === "key" ? initial.auth.path : ""
  );
  const [passphrase, setPassphrase] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [tags, setTags] = useState((initial?.tags ?? []).join(", "));
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<string | null>(null);
  const [testOk, setTestOk] = useState(false);
  const [saving, setSaving] = useState(false);
  const [jumpId, setJumpId] = useState(initial?.jump?.id ?? "");
  const [serialPorts, setSerialPorts] = useState<SerialPortInfo[]>([]);

  const proto = PROTOCOLS.find((p) => p.id === form.protocol) ?? PROTOCOLS[0];
  const isSerial = form.protocol === "serial";

  useEffect(() => {
    if (!isSerial) return;
    let alive = true;
    api
      .serialList()
      .then((list) => alive && setSerialPorts(list))
      .catch(() => alive && setSerialPorts([]));
    return () => {
      alive = false;
    };
  }, [isSerial]);
  const serialFmt = form.serial ?? { dataBits: 8, stopBits: 1, parity: "none" as const, flow: "none" as const };

  /** 换协议时把端口拉到该协议的默认值——但用户自己改过的端口不覆盖 */
  const switchProtocol = (id: ProtocolKind) => {
    const next = PROTOCOLS.find((p) => p.id === id)!;
    const oldDefault = PROTOCOLS.find((p) => p.id === form.protocol)?.port;
    const keepPort = form.port && form.port !== oldDefault;
    setForm({
      ...form,
      protocol: id,
      port: keepPort ? form.port : next.port,
      jump: id === "ssh" ? form.jump : null,
    });
    if (!next.key && authKind === "key") setAuthKind("password");
  };

  /** 把表单状态拼成后端要的 Host（id 为空表示新建）。 */
  const buildHost = (): Host => ({
    ...form,
    id: form.id || `h-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
    name: form.name.trim(),
    hostname: form.hostname.trim(),
    username: form.username.trim(),
    tags: tags
      .split(",")
      .map((t) => t.trim())
      .filter(Boolean),
    auth:
      authKind === "password"
        ? { kind: "password", password }
        : { kind: "key", path: keyPath.trim(), passphrase: passphrase || null },
    jump: (() => {
      if (form.protocol !== "ssh" || !jumpId) return null;
      const j = jumpCandidates.find((h) => h.id === jumpId);
      return j ? { ...j } : null;
    })(),
  });

  /** 可选的跳板机：必须是别的 SSH 主机，且不能自己跳自己 */
  const jumpCandidates = hosts.filter(
    (h) => h.protocol === "ssh" && h.id !== (initial?.id ?? "") && h.id !== form.id
  );

  const validate = (h: Host): string | null => {
    if (!h.name) return t("主机名不能为空");
    if (!h.hostname) return isSerial ? t("请选择或填写串口设备") : t("地址不能为空");
    if (isSerial) {
      // 串口没有账号密码，波特率也不是端口号
      if (!(h.port >= 50 && h.port <= 4_000_000)) return t("波特率必须在 50-4000000 之间");
      return null;
    }
    if (!h.username) return t("用户名不能为空");
    if (!(h.port > 0 && h.port < 65536)) return t("端口必须在 1-65535 之间");
    if (
      h.auth.kind === "password" &&
      !h.auth.password &&
      (!initial || initial.auth.kind !== "password")
    ) {
      return t("请填写密码（也可以改用密钥登录）");
    }
    if (h.auth.kind === "key" && !h.auth.path) return t("请填写私钥路径");
    return null;
  };

  const save = async () => {
    const h = buildHost();
    const bad = validate(h);
    if (bad) {
      setError(bad);
      return;
    }
    setSaving(true);
    setError(null);
    try {
      if (initial) await api.updateHost(h);
      else await api.addHost(h);
      onSaved();
      onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const test = async () => {
    const h = buildHost();
    const bad = validate(h);
    if (bad) {
      setError(bad);
      return;
    }
    setTesting(true);
    setTestResult(null);
    setError(null);
    try {
      const r = await api.testHost(h);
      setTestOk(r.ok);
      setTestResult(r.message);
    } catch (e) {
      setTestOk(false);
      setTestResult(String(e));
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-label={initial ? t("编辑主机") : t("新增主机")}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="modal-head">
          <h3>{initial ? t("编辑主机") : t("新增主机")}</h3>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            <IconClose />
          </button>
        </div>

        <div className="modal-body">
          <div className="form-row">
            <label>{t("协议")}</label>
            <div className="seg wide">
              {PROTOCOLS.map((p) => (
                <button
                  key={p.id}
                  className={form.protocol === p.id ? "active" : ""}
                  onClick={() => switchProtocol(p.id)}
                >
                  {t(p.label)}
                </button>
              ))}
            </div>
          </div>

          <div className="form-row two">
            <label>
              {t("名称")}
              <input
                autoFocus
                value={form.name}
                placeholder="web-prod-01"
                onChange={(e) => setForm({ ...form, name: e.target.value })}
              />
            </label>
            <label>
              {t("分组")}
              <input
                list="nexere-groups"
                value={form.group}
                placeholder={t("生产环境")}
                onChange={(e) => setForm({ ...form, group: e.target.value })}
              />
              <datalist id="nexere-groups">
                {groups.map((g) => (
                  <option key={g} value={g} />
                ))}
              </datalist>
            </label>
          </div>

          {isSerial ? (
            <>
              <div className="form-row two">
                <label>
                  {t("串口设备")}
                  <input
                    list="nexere-serial-ports"
                    value={form.hostname}
                    placeholder={t("/dev/ttyUSB0 或 COM3")}
                    spellCheck={false}
                    onChange={(e) => setForm({ ...form, hostname: e.target.value })}
                  />
                  <datalist id="nexere-serial-ports">
                    {serialPorts.map((p) => (
                      <option key={p.name} value={p.name}>
                        {p.detail || p.kind}
                      </option>
                    ))}
                  </datalist>
                </label>
                <label>
                  {t("波特率")}
                  <input
                    list="nexere-baud"
                    type="number"
                    value={form.port}
                    onChange={(e) =>
                      setForm({ ...form, port: Number(e.target.value) || 0 })
                    }
                  />
                  <datalist id="nexere-baud">
                    {BAUD_RATES.map((b) => (
                      <option key={b} value={b} />
                    ))}
                  </datalist>
                </label>
              </div>

              <div className="form-row serial-fmt">
                <label>
                  {t("数据位")}
                  <select
                    className="sel-input"
                    value={serialFmt.dataBits}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        serial: { ...serialFmt, dataBits: Number(e.target.value) },
                      })
                    }
                  >
                    {[5, 6, 7, 8].map((v) => (
                      <option key={v} value={v}>
                        {v}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  {t("停止位")}
                  <select
                    className="sel-input"
                    value={serialFmt.stopBits}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        serial: { ...serialFmt, stopBits: Number(e.target.value) },
                      })
                    }
                  >
                    <option value={1}>1</option>
                    <option value={2}>2</option>
                  </select>
                </label>
                <label>
                  {t("校验位")}
                  <select
                    className="sel-input"
                    value={serialFmt.parity}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        serial: {
                          ...serialFmt,
                          parity: e.target.value as typeof serialFmt.parity,
                        },
                      })
                    }
                  >
                    <option value="none">{t("无 (N)")}</option>
                    <option value="odd">{t("奇 (O)")}</option>
                    <option value="even">{t("偶 (E)")}</option>
                  </select>
                </label>
                <label>
                  {t("流控")}
                  <select
                    className="sel-input"
                    value={serialFmt.flow}
                    onChange={(e) =>
                      setForm({
                        ...form,
                        serial: {
                          ...serialFmt,
                          flow: e.target.value as typeof serialFmt.flow,
                        },
                      })
                    }
                  >
                    <option value="none">{t("无")}</option>
                    <option value="software">{t("软件 (XON/XOFF)")}</option>
                    <option value="hardware">{t("硬件 (RTS/CTS)")}</option>
                  </select>
                </label>
              </div>

              <div className="form-hint">
                {serialPorts.length === 0
                  ? t("未检测到本机串口设备，可直接手动填写设备名")
                  : t("已检测到 {n} 个串口设备", { n: serialPorts.length })}
              </div>
            </>
          ) : (
            <div className="form-row addr">
              <label>
                {t("地址")}
                <input
                  value={form.hostname}
                  placeholder={t("10.0.3.21 或 example.com")}
                  spellCheck={false}
                  onChange={(e) => setForm({ ...form, hostname: e.target.value })}
                />
              </label>
              <label>
                {t("端口")}
                <input
                  type="number"
                  value={form.port}
                  onChange={(e) =>
                    setForm({ ...form, port: Number(e.target.value) || 0 })
                  }
                />
              </label>
              <label>
                {t("用户名")}
                <input
                  value={form.username}
                  placeholder="deploy"
                  spellCheck={false}
                  onChange={(e) => setForm({ ...form, username: e.target.value })}
                />
              </label>
            </div>
          )}

          {!isSerial && (
          <div className="form-row">
            <label>{t("认证方式")}</label>
            <div className="seg">
              <button
                className={authKind === "password" ? "active" : ""}
                onClick={() => setAuthKind("password")}
              >
                {t("密码")}
              </button>
              <button
                className={authKind === "key" ? "active" : ""}
                disabled={!proto.key}
                title={proto.key ? "" : t("{proto} 只支持用户名密码", { proto: t(proto.label) })}
                onClick={() => proto.key && setAuthKind("key")}
              >
                {t("私钥")}
              </button>
            </div>
          </div>
          )}

          {!isSerial && (authKind === "password" ? (
            <label className="full">
              {t("密码")}
              <div className="input-with-btn">
                <input
                  type={showPassword ? "text" : "password"}
                  value={password}
                  placeholder={initial ? t("留空则保留原密码") : t("只保存在本地加密库中")}
                  onChange={(e) => setPassword(e.target.value)}
                />
                <button
                  className="icon-btn"
                  onClick={() => setShowPassword((v) => !v)}
                  title={showPassword ? t("隐藏") : t("显示")}
                >
                  {showPassword ? <IconEyeOff size={15} /> : <IconEye size={15} />}
                </button>
              </div>
            </label>
          ) : (
            <>
              <label className="full">
                {t("私钥路径")}
                <input
                  value={keyPath}
                  placeholder="~/.ssh/id_ed25519"
                  spellCheck={false}
                  onChange={(e) => setKeyPath(e.target.value)}
                />
              </label>
              <label className="full">
                {t("私钥口令（没有就留空）")}
                <input
                  type="password"
                  value={passphrase}
                  placeholder={initial ? t("留空则保留原口令") : ""}
                  onChange={(e) => setPassphrase(e.target.value)}
                />
              </label>
            </>
          ))}

          {form.protocol === "rdp" && (
            <div className="form-row single">
              <span className="hint">
                {t("RDP 使用用户名/密码登录；域账号请写成 DOMAIN\\user。连接凭据只保存在本机加密库中。")}
              </span>
            </div>
          )}

          {form.protocol === "ssh" && jumpCandidates.length > 0 && (
            <div className="form-row single">
              <label>{t("跳板机")}</label>
              <select
                className="sel-input"
                value={jumpId}
                onChange={(e) => setJumpId(e.target.value)}
              >
                <option value="">{t("直连，不经过跳板")}</option>
                {jumpCandidates.map((h) => (
                  <option key={h.id} value={h.id}>
                    {h.name}（{h.username}@{h.hostname}:{h.port}）
                  </option>
                ))}
              </select>
            </div>
          )}

          {form.protocol === "ssh" && (
            <div className="form-row single">
              <label className="check-line">
                <input
                  type="checkbox"
                  checked={!!form.agentForward}
                  onChange={(e) => setForm({ ...form, agentForward: e.target.checked })}
                />
                <span>
                  {t("启用 SSH Agent 转发")}
                  <em className="hint">
                    {t("远端可借用本机 ssh-agent 完成 git push、二次跳转；私钥不出本机")}
                  </em>
                </span>
              </label>
            </div>
          )}

          <div className="form-row two">
            <label>
              {t("标签（逗号分隔）")}
              <input
                value={tags}
                placeholder="nginx, prod"
                onChange={(e) => setTags(e.target.value)}
              />
            </label>
            <label>
              {t("备注")}
              <input
                value={form.note}
                placeholder={t("可选")}
                onChange={(e) => setForm({ ...form, note: e.target.value })}
              />
            </label>
          </div>

          {testResult && (
            <div className={`test-result ${testOk ? "ok" : "bad"}`}>{testResult}</div>
          )}
          {error && <div className="error-banner">{error}</div>}
        </div>

        <div className="modal-foot">
          {form.protocol === "ssh" ? (
            <button className="btn icon-text" onClick={test} disabled={testing}>
              <IconPlug size={14} />
              {testing ? t("测试中…") : t("测试连接")}
            </button>
          ) : (
            <span className="hint">
              {t("{proto} 的连接测试在打开标签后直接验证", { proto: t(proto.label) })}
            </span>
          )}
          <div className="spacer" />
          <button className="btn" onClick={onClose}>
            {t("取消")}
          </button>
          <button className="btn primary" onClick={save} disabled={saving}>
            {saving ? t("保存中…") : t("保存")}
          </button>
        </div>
      </div>
    </div>
  );
}