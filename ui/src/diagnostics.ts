/**
 * 把底层连接错误翻译成用户可以执行的排查建议。
 *
 * 只做保守匹配：不认识的错误返回 null，保持原始报错不变，避免误导。
 */
const RULES: Array<[RegExp, string]> = [
  [
    /timed? ?out|timeout|超时/i,
    "连接超时：检查主机地址与端口、网络连通性、防火墙或跳板机设置，确认目标服务在监听。",
  ],
  [
    /connection refused|refused|拒绝连接|主动拒绝/i,
    "连接被拒绝：确认目标服务已启动且端口正确（SSH 22、FTP 21、VNC 5900、RDP 3389）。",
  ],
  [
    /permission denied|authentication failed|auth(?:entication)? failed|login failed|invalid password|no supported authentication|认证失败|密码错误|用户名或密码/i,
    "认证失败：检查用户名、密码或私钥，确认账号允许登录并且认证方式与服务端配置匹配。",
  ],
  [
    /fingerprint|host key|known[_ -]?hosts|指纹|证书.*(变化|不匹配|校验)/i,
    "主机指纹或证书校验失败：确认服务器是否重装或更换密钥；核实无误后再重新信任，不要忽略提示。",
  ],
  [
    /dns|resolve|no such host|名称解析|解析失败|找不到主机/i,
    "无法解析主机名：检查地址拼写、DNS 设置，或临时改用 IP 地址连接。",
  ],
  [
    /no route to host|network is unreachable|unreachable|不可达|网络不可用/i,
    "主机不可达：检查本机网络、路由、VPN 或堡垒机连通性。",
  ],
  [
    /connection reset|broken pipe|unexpected eof|connection closed|连接被(重置|关闭)|已断开/i,
    "连接被对端中断：检查服务端日志、会话空闲超时或网络稳定性，然后重试。",
  ],
];

export function connectionAdvice(message: string): string | null {
  if (!message) return null;
  for (const [re, hint] of RULES) {
    if (re.test(message)) return hint;
  }
  return null;
}
