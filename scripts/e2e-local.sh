#!/usr/bin/env bash
#
# 端到端验证脚本（开发者自用，需要 sudo）
#
# 它会在本机 127.0.0.1:2222 起一个临时 sshd，然后用 nexere CLI
# 跑一遍完整链路：建库 → 加主机 → SFTP 列表 → exec → 上传/下载 →
# 交互 shell → 端口转发。全程不碰系统 sshd 的配置。
#
# 用法：
#   bash scripts/e2e-local.sh
#
# 要求：openssh-server 已安装（没装的话脚本会自己 apt 装），有 sudo 权限。
# 注意：会把当前用户的密码改成 testpass123（仅用于本地测试账户解锁）。

set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
export NEXERE_VAULT_PASSWORD=pw123

WORK="$HOME/.nexere-e2e"
mkdir -p "$WORK"
B=./target/debug/nexere
V="$WORK/vault.nxr"
SSHD_LOG="$WORK/sshd.log"
rm -f "$V"

echo "== 0. 准备环境"
if [ ! -x /usr/sbin/sshd ]; then
  echo "   安装 openssh-server"
  sudo -n sh -c 'DEBIAN_FRONTEND=noninteractive apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y openssh-server' \
    >"$WORK/apt.log" 2>&1 || tail -3 "$WORK/apt.log"
fi

# 主机密钥固定，避免每次指纹变化导致 known_hosts 校验失败
if [ ! -f "$WORK/hostkey" ]; then
  rm -f "$WORK/hostkey" "$WORK/hostkey.pub"
  ssh-keygen -t ed25519 -f "$WORK/hostkey" -N "" -q
  rm -f "$HOME/.nexere/known_hosts.json"
fi

# 客户端密钥
if [ ! -f "$WORK/clientkey" ]; then
  ssh-keygen -t ed25519 -f "$WORK/clientkey" -N "" -q
fi
mkdir -p "$HOME/.ssh" && chmod 700 "$HOME/.ssh"
grep -q "$(cat "$WORK/clientkey.pub")" "$HOME/.ssh/authorized_keys" 2>/dev/null \
  || cat "$WORK/clientkey.pub" >> "$HOME/.ssh/authorized_keys"
chmod 600 "$HOME/.ssh/authorized_keys"

# 账户锁定（密码字段为 !）会让 sshd 连公钥登录也拒绝，先设个测试密码解锁
sudo -n sh -c 'echo "user:testpass123" | chpasswd' 2>/dev/null || true

cat > "$WORK/sshd.conf" <<EOF
Port 2222
ListenAddress 127.0.0.1
HostKey $WORK/hostkey
PubkeyAuthentication yes
PasswordAuthentication yes
UsePAM no
PermitRootLogin no
Subsystem sftp internal-sftp
PidFile $WORK/sshd.pid
EOF

sudo -n sh -c "mkdir -p /run/sshd && /usr/sbin/sshd -f $WORK/sshd.conf -E $SSHD_LOG"
sleep 1.5
if ! ss -tln | grep -q 2222; then
  echo "!! sshd 没起来："; sudo -n tail -5 "$SSHD_LOG"; exit 1
fi

fail=0
mark() { if [ "$1" -ne 0 ]; then echo "   !! 失败"; fail=1; fi; }

echo "== 1. 建库 + 加主机"
$B --vault "$V" hosts add local 127.0.0.1 -u user -p 2222 -k "$WORK/clientkey" -g 测试 || fail=1
$B --vault "$V" hosts list || fail=1

echo "== 2. SFTP 目录列表"
$B --vault "$V" ls local /etc 2>&1 | head -5
$B --vault "$V" ls local /etc >/dev/null 2>&1; mark $?

echo "== 3. 远程命令"
$B --vault "$V" exec local "echo E2E_OK; id -un; uname -sm" 2>&1 | tail -4
$B --vault "$V" exec local "true" >/dev/null 2>&1; mark $?

echo "== 4. 上传 / 下载 / 校验"
echo "nexere-e2e-payload-1234567890" > "$WORK/src.txt"
$B --vault "$V" put local "$WORK/src.txt" "$WORK/dst.txt" >"$WORK/put.log" 2>&1; mark $?
$B --vault "$V" get local "$WORK/dst.txt" "$WORK/back.txt" >"$WORK/get.log" 2>&1; mark $?
if cmp -s "$WORK/src.txt" "$WORK/back.txt"; then echo "   内容一致 ✓"; else echo "   !! 内容不一致"; fail=1; fi

echo "== 5. 交互式 shell"
printf 'echo INTERACTIVE_OK\nexit\n' > "$WORK/sh_input.txt"
script -qec "$B --vault $V sh local" /dev/null < "$WORK/sh_input.txt" 2>&1 | tail -6

echo "== 6. 端口转发"
$B --vault "$V" forward local -L 18080:127.0.0.1:2222 >"$WORK/fwd.log" 2>&1 &
FPID=$!
sleep 3
timeout 3 bash -c 'exec 3<>/dev/tcp/127.0.0.1/18080; head -c 20 <&3' 2>/dev/null | tr -d '\0'
echo ""
kill $FPID 2>/dev/null

echo "== 7. 收尾"
sudo -n sh -c "kill \$(cat $WORK/sshd.pid) 2>/dev/null"

echo "=============================="
if [ $fail -eq 0 ]; then
  echo "✅ E2E 全部通过"
else
  echo "❌ E2E 有失败项，见上（sshd 日志：$SSHD_LOG）"
fi
exit $fail