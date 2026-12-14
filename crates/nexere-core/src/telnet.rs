//! Telnet 协议的最小实现。
//!
//! 只做"远程登录能正常打字"需要的那部分协商，不做完整 RFC 854 的所有选项：
//! - 收到 `IAC IAC` 当字面 0xFF（否则文件名里带 0xFF 会把流冲垮）
//! - 收到 `WILL xxx` / `DO xxx` 时按白名单回复，其余一律拒绝
//! - 支持 TERMINAL-TYPE（告诉对方我们是 xterm-256color）和 NAWS（窗口尺寸）
//!
//! 解析器做成纯粹的"喂字节 → 吐事件"，IO 全在调用方，
//! 这样协议细节可以单测，不用起服务器。

/// 命令字节
pub const IAC: u8 = 255;
pub const DONT: u8 = 254;
pub const DO: u8 = 253;
pub const WONT: u8 = 252;
pub const WILL: u8 = 251;
pub const SB: u8 = 250;
pub const SE: u8 = 240;

/// 选项码
pub const OPT_ECHO: u8 = 1;
pub const OPT_SGA: u8 = 3;
pub const OPT_TTYPE: u8 = 24;
pub const OPT_NAWS: u8 = 31;

/// 解析出来的一件事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelnetEvent {
    /// 真正的终端数据（已经剔除控制序列）
    Data(Vec<u8>),
    /// 三字节协商：`verb` 是 WILL/WONT/DO/DONT
    Command { verb: u8, option: u8 },
    /// 子协商：`option` 是选项码，`data` 是中间的载荷
    Subnegotiation { option: u8, data: Vec<u8> },
}

#[derive(Default)]
enum State {
    #[default]
    Data,
    Iac,
    Negotiate(u8),
    /// 已经读到 `IAC SB <option>`，正在攒载荷
    Sub(u8),
    /// 子协商里遇到 IAC，可能是 SE 也可能是转义的 0xFF
    SubIac(u8),
}

/// 增量解析器。跨 chunk 的半截序列会被保留到下一次 `feed`。
#[derive(Default)]
pub struct TelnetCodec {
    state: State,
    /// 当前这段普通数据
    buf: Vec<u8>,
    /// 子协商载荷
    sub: Vec<u8>,
}

impl TelnetCodec {
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂一段字节，每解析出一件事就调一次 `sink`。
    pub fn feed(&mut self, input: &[u8], sink: &mut impl FnMut(TelnetEvent)) {
        for &b in input {
            // 用状态替换绕过所有权问题：状态都很小，拷贝无所谓
            let state = std::mem::take(&mut self.state);
            match state {
                State::Data => {
                    if b == IAC {
                        self.flush(sink);
                        self.state = State::Iac;
                    } else {
                        self.buf.push(b);
                    }
                }
                State::Iac => match b {
                    IAC => {
                        // 转义的 0xFF：是数据，不是命令
                        self.buf.push(IAC);
                        self.state = State::Data;
                    }
                    WILL | WONT | DO | DONT => {
                        self.state = State::Negotiate(b);
                    }
                    SB => {
                        self.sub.clear();
                        // 选项码还没读到，先占位，下一字节填
                        self.state = State::Sub(0);
                    }
                    _ => {
                        // 单字节命令（NOP/DM/...）：忽略
                        self.state = State::Data;
                    }
                },
                State::Negotiate(verb) => {
                    sink(TelnetEvent::Command { verb, option: b });
                    self.state = State::Data;
                }
                State::Sub(0) => {
                    self.sub.clear();
                    self.state = State::Sub(b);
                }
                State::Sub(option) => {
                    if b == IAC {
                        self.state = State::SubIac(option);
                    } else {
                        self.sub.push(b);
                        self.state = State::Sub(option);
                    }
                }
                State::SubIac(option) => match b {
                    SE => {
                        sink(TelnetEvent::Subnegotiation {
                            option,
                            data: std::mem::take(&mut self.sub),
                        });
                        self.state = State::Data;
                    }
                    IAC => {
                        // 载荷里的字面 0xFF
                        self.sub.push(IAC);
                        self.state = State::Sub(option);
                    }
                    _ => {
                        // 不该出现，丢掉这个子协商继续
                        self.sub.clear();
                        self.state = State::Data;
                    }
                },
            }
        }
    }

    /// 冲掉缓冲区：遇到控制序列前必须先把前面攒的数据交出去，
    /// 否则 `abc<IAC>...` 里的 "abc" 会等下一次数据来了才显示。
    pub fn flush(&mut self, sink: &mut impl FnMut(TelnetEvent)) {
        if !self.buf.is_empty() {
            sink(TelnetEvent::Data(std::mem::take(&mut self.buf)));
        }
    }
}

/// 把要发出去的数据做 IAC 转义：0xFF 必须写成两个。
pub fn escape_iac(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for &b in input {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
    out
}

/// 拼一个三字节协商。
pub fn cmd(verb: u8, option: u8) -> [u8; 3] {
    [IAC, verb, option]
}

/// 拼一个 NAWS 子协商（窗口尺寸）。
pub fn naws(cols: u16, rows: u16) -> Vec<u8> {
    // NAWS 的宽度/高度是网络字节序的 16 位，且 0xFF 要转义
    let w = cols.to_be_bytes();
    let h = rows.to_be_bytes();
    let mut out = vec![IAC, SB, OPT_NAWS];
    for b in [w[0], w[1], h[0], h[1]] {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
    out.push(IAC);
    out.push(SE);
    out
}

/// 拼一个 TERMINAL-TYPE IS 子协商。
pub fn terminal_type(name: &str) -> Vec<u8> {
    let mut out = vec![IAC, SB, OPT_TTYPE, 0]; // 0 = IS
    out.extend_from_slice(name.as_bytes());
    out.push(IAC);
    out.push(SE);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(input: &[u8]) -> Vec<TelnetEvent> {
        let mut c = TelnetCodec::new();
        let mut out = Vec::new();
        c.feed(input, &mut |e| out.push(e));
        c.flush(&mut |e| out.push(e));
        out
    }

    #[test]
    fn plain_text_passes_through() {
        assert_eq!(
            collect(b"hello"),
            vec![TelnetEvent::Data(b"hello".to_vec())]
        );
    }

    #[test]
    fn negotiate_is_parsed() {
        assert_eq!(
            collect(&[IAC, WILL, OPT_ECHO]),
            vec![TelnetEvent::Command {
                verb: WILL,
                option: OPT_ECHO
            }]
        );
    }

    #[test]
    fn escaped_iac_is_data() {
        assert_eq!(collect(&[IAC, IAC]), vec![TelnetEvent::Data(vec![IAC])]);
    }

    #[test]
    fn data_before_command_is_flushed_first() {
        // 关键场景：banner 末尾紧跟协商，前半段不能憋着
        assert_eq!(
            collect(&[b'a', b'b', IAC, DO, OPT_NAWS, b'c']),
            vec![
                TelnetEvent::Data(b"ab".to_vec()),
                TelnetEvent::Command {
                    verb: DO,
                    option: OPT_NAWS
                },
                TelnetEvent::Data(b"c".to_vec()),
            ]
        );
    }

    #[test]
    fn subnegotiation_is_parsed() {
        assert_eq!(
            collect(&[IAC, SB, OPT_NAWS, 0, 80, 0, 24, IAC, SE]),
            vec![TelnetEvent::Subnegotiation {
                option: OPT_NAWS,
                data: vec![0, 80, 0, 24]
            }]
        );
    }

    #[test]
    fn sequence_split_across_chunks_survives() {
        let mut c = TelnetCodec::new();
        let mut out = Vec::new();
        c.feed(&[b'x', IAC], &mut |e| out.push(e));
        c.feed(&[WILL], &mut |e| out.push(e));
        c.feed(&[OPT_TTYPE], &mut |e| out.push(e));
        c.flush(&mut |e| out.push(e));
        assert_eq!(
            out,
            vec![
                TelnetEvent::Data(b"x".to_vec()),
                TelnetEvent::Command {
                    verb: WILL,
                    option: OPT_TTYPE
                }
            ]
        );
    }

    #[test]
    fn escape_doubles_iac() {
        assert_eq!(escape_iac(&[1, IAC, 2]), vec![1, IAC, IAC, 2]);
    }

    #[test]
    fn naws_escapes_literal_iac() {
        // 宽 255 的两个字节里会有一个 0xFF，必须转义，否则对端会误认成命令
        let p = naws(255, 24);
        assert_eq!(&p[..3], &[IAC, SB, OPT_NAWS]);
        assert_eq!(&p[p.len() - 2..], &[IAC, SE]);
        // 0,255,0,24 中的 255 被写成两个
        assert_eq!(&p[3..p.len() - 2], &[0, IAC, IAC, 0, 24]);
    }
}
