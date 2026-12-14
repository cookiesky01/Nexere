//! 串口会话：参数校验、端口枚举、以及流式 UTF-8 解码。
//!
//! 串口大多用来接交换机/路由器的 console 口、单片机、PLC、工控设备。
//! 这里只做"字节流 ⇄ 终端"的搬运，不猜协议：设备吐什么就显示什么，
//! 敲什么就原样发过去（换行由用户自己按，不做 CR/LF 自动转换）。
//!
//! 两个容易踩的点，都在本模块里处理掉：
//! 1. 一次 `read` 可能把设备输出的多字节 UTF-8 字符从中间切断，
//!    直接 `from_utf8_lossy` 会在每次分包处蹦出半个乱码；要用 [`Utf8Stream`] 攒尾巴。
//! 2. 设备可能压根不是 UTF-8（很多国产设备是 GBK），这时不能让缓冲无限增长，
//!    超过上限就整体按 lossy 清掉，保证终端还能继续刷。

use serde::{Deserialize, Serialize};

/// 串口连接参数。字段与前端表单一一对应。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SerialSpec {
    /// 设备名：Windows 是 `COM3`，Linux 是 `/dev/ttyUSB0`，macOS 是 `/dev/tty.usbserial-XXXX`
    pub port: String,
    pub baud: u32,
    pub data_bits: u8,
    /// 1 或 2
    pub stop_bits: u8,
    /// `none` / `odd` / `even`
    pub parity: String,
    /// `none` / `software`(XON-XOFF) / `hardware`(RTS-CTS)
    pub flow: String,
}

impl Default for SerialSpec {
    fn default() -> Self {
        Self {
            port: String::new(),
            baud: 115_200,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow: "none".into(),
        }
    }
}

impl SerialSpec {
    /// 打开前校验。宁可在这里报一句人话，也别让底层抛 `InvalidInput`。
    pub fn validate(&self) -> Result<(), String> {
        if self.port.trim().is_empty() {
            return Err("未指定串口设备".into());
        }
        // 常见波特率之外也允许自定义（部分工控设备用 250000、1000000）
        if !(50..=4_000_000).contains(&self.baud) {
            return Err(format!("波特率 {} 超出范围（50–4000000）", self.baud));
        }
        if !(5..=8).contains(&self.data_bits) {
            return Err("数据位只能是 5–8".into());
        }
        if !matches!(self.stop_bits, 1 | 2) {
            return Err("停止位只能是 1 或 2".into());
        }
        if !matches!(self.parity.as_str(), "none" | "odd" | "even") {
            return Err("校验位只能是 none / odd / even".into());
        }
        if !matches!(self.flow.as_str(), "none" | "software" | "hardware") {
            return Err("流控只能是 none / software / hardware".into());
        }
        Ok(())
    }

    /// 一行摘要，用于标签标题与审计日志，例如 `COM3 · 115200 8N1`。
    pub fn summary(&self) -> String {
        let parity = match self.parity.as_str() {
            "odd" => "O",
            "even" => "E",
            _ => "N",
        };
        format!(
            "{} · {} {}{}{}",
            self.port, self.baud, self.data_bits, parity, self.stop_bits
        )
    }
}

/// 主机记录里保存的串口参数（设备名与波特率复用 `Host.hostname` / `Host.port`，
/// 这里只放"格式"部分，多数设备是 8N1）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SerialParams {
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: String,
    pub flow: String,
}

impl Default for SerialParams {
    fn default() -> Self {
        Self {
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow: "none".into(),
        }
    }
}

impl SerialSpec {
    /// 用主机记录 + 默认格式拼出完整参数。
    pub fn for_host(port: &str, baud: u32, p: &SerialParams) -> Self {
        Self {
            port: port.to_string(),
            baud,
            data_bits: p.data_bits,
            stop_bits: p.stop_bits,
            parity: p.parity.clone(),
            flow: p.flow.clone(),
        }
    }
}

/// 枚举本机串口。失败（比如容器里没有 udev）返回空列表而不是报错 ——
/// 用户看到"没有发现串口"比看到一段 errno 更有用。
pub fn list_ports() -> Vec<SerialPortInfo> {
    let Ok(ports) = serialport::available_ports() else {
        return Vec::new();
    };
    ports
        .into_iter()
        .map(|p| {
            let (kind, detail) = match &p.port_type {
                serialport::SerialPortType::UsbPort(info) => {
                    let mut d = String::new();
                    if let Some(m) = &info.manufacturer {
                        d.push_str(m);
                    }
                    if let Some(prod) = &info.product {
                        if !d.is_empty() {
                            d.push_str(" · ");
                        }
                        d.push_str(prod);
                    }
                    if d.is_empty() {
                        d = format!("VID {:04X} PID {:04X}", info.vid, info.pid);
                    }
                    ("usb", d)
                }
                serialport::SerialPortType::BluetoothPort => ("bluetooth", String::new()),
                serialport::SerialPortType::PciPort => ("pci", String::new()),
                serialport::SerialPortType::Unknown => ("unknown", String::new()),
            };
            SerialPortInfo {
                name: p.port_name,
                kind: kind.to_string(),
                detail,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialPortInfo {
    pub name: String,
    /// `usb` / `bluetooth` / `pci` / `unknown`
    pub kind: String,
    /// 厂商与产品名，拿不到时是 VID/PID 或空串
    pub detail: String,
}

/// 流式 UTF-8 解码：把任意切分的字节块拼成合法字符串。
///
/// 尾部不完整的多字节序列会留到下一次 `push`；真正的非法字节替换成 U+FFFD。
#[derive(Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

/// 待处理尾巴的上限。设备吐的是 GBK 之类非 UTF-8 时，`pending` 会一直"不完整"，
/// 超过这个量就整体按 lossy 输出，避免内存被一段永远凑不齐的字节拖住。
const MAX_PENDING: usize = 64 * 1024;

impl Utf8Stream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();

        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(s) => {
                    out.push_str(s);
                    self.pending.clear();
                    break;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    if valid > 0 {
                        // SAFETY 不必要：valid_up_to 保证这段是合法 UTF-8
                        out.push_str(std::str::from_utf8(&self.pending[..valid]).unwrap_or(""));
                        self.pending.drain(..valid);
                    }
                    match e.error_len() {
                        // 尾部不完整，等下一块数据
                        None => break,
                        // 真非法字节：替换并跳过
                        Some(n) => {
                            out.push('\u{FFFD}');
                            self.pending.drain(..n);
                        }
                    }
                }
            }
        }

        if self.pending.len() > MAX_PENDING {
            out.push_str(&String::from_utf8_lossy(&self.pending));
            self.pending.clear();
        }
        out
    }

    /// 会话结束时把残留字节冲出来，不丢最后半截输出。
    pub fn flush(&mut self) -> String {
        let s = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 默认参数合法() {
        let s = SerialSpec {
            port: "/dev/ttyUSB0".into(),
            ..SerialSpec::default()
        };
        assert!(s.validate().is_ok());
        assert_eq!(s.summary(), "/dev/ttyUSB0 · 115200 8N1");
    }

    #[test]
    fn 非法参数被拦住() {
        let mut s = SerialSpec::default();
        assert!(s.validate().is_err()); // 没填端口
        s.port = "COM3".into();
        s.baud = 0;
        assert!(s.validate().is_err());
        s.baud = 115200;
        s.data_bits = 9;
        assert!(s.validate().is_err());
        s.data_bits = 8;
        s.parity = "mark".into();
        assert!(s.validate().is_err());
    }

    #[test]
    fn 中文跨包不产生乱码() {
        let text = "交换机 login: 请输入用户名\n";
        let bytes = text.as_bytes();
        let mut st = Utf8Stream::new();
        let mut got = String::new();
        // 逐字节喂，最坏情况：每个多字节字符都被切断
        for b in bytes {
            got.push_str(&st.push(&[*b]));
        }
        assert_eq!(got, text);
    }

    #[test]
    fn 非法字节替换成_fffd() {
        let mut st = Utf8Stream::new();
        // 0xFF 不是任何合法 UTF-8 的首字节
        assert_eq!(st.push(&[b'A', 0xFF, b'B']), "A\u{FFFD}B");
    }

    #[test]
    fn 残留尾巴可以冲洗() {
        let mut st = Utf8Stream::new();
        // 只给"中"的前两个字节
        let out = st.push(&[0xE4, 0xB8]);
        assert_eq!(out, "");
        // flush 时给出替换字符，绝不 panic
        assert_eq!(st.flush(), "\u{FFFD}");
    }

    #[test]
    fn gbk_数据不会撑爆缓冲() {
        let mut st = Utf8Stream::new();
        // 一串 GBK 双字节（首字节 0xB0-0xF7 在 UTF-8 里都是非法起始）
        let chunk = [0xB0u8, 0xA1];
        for _ in 0..40_000 {
            let _ = st.push(&chunk);
        }
        assert!(st.pending.len() <= MAX_PENDING);
    }
}
