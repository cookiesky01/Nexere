//! ZMODEM 协议（接收方向 ZRINIT/ZFILE/ZDATA，发送方向 ZRQINIT→ZFILE→ZDATA）。
//!
//! 线格式严格对齐 lrzsz 0.12.21 `zm.c`（`zsbhdr`/`zshhdr`/`zsdata`/`zrdata`/`zgethdr`）：
//! - 头：7 字节 `type + pos(LE32) + crc16`。
//!   - ZHEX：`**\x18B` + 14 个小写 hex（type、pos 低→高 4 字节、crc 高/低）+ CR LF；
//!   - ZBIN：`*\x18A` + 转义后的 7 字节（type 也要转义）。
//!   - `pos` 是 32 位小端：`hdr[0]` 是最低位（ZP0），`hdr[3]` 是最高位（ZF0/ZP3），
//!     所以 ZRINIT 的能力位（ZF0）在 `pos << 24`。
//! - 数据帧：转义后的数据 + `ZDLE` + 结束标志（`h`=ZCRCE/`i`=ZCRCG/`j`=ZCRCQ/`k`=ZCRCW）
//!   + 转义后的 CRC16；结束标志为 `ZCRCW` 时尾随一个 XON。帧结束标志在数据**之后**。
//! - CRC16 用 lrzsz 的 `updcrc`（见 [`updcrc`]），不是常见的 XMODEM 更新公式；
//!   CRC 发送前再喂两个 0 字节，接收端把 CRC 两字节也喂进去后结果应为 0。
//! - 不启用 ZBIN32 / 32 位 FCS：ZRINIT 不置 CANFC32，对端自动退回 16 位 CRC。
//!
//! 这个模块不碰 IO：输入字节喂进来，输出"要写回终端的字节 + 语义事件"，
//! 由上层决定怎么落盘、怎么提示。这样协议逻辑可以纯单测，不必开终端。

/// 帧起始转义字节
pub const ZDLE: u8 = 0x18;

// 头类型
pub const ZRQINIT: u8 = 0;
pub const ZRINIT: u8 = 1;
pub const ZSINIT: u8 = 2;
pub const ZACK: u8 = 3;
pub const ZFILE: u8 = 4;
pub const ZSKIP: u8 = 5;
pub const ZNAK: u8 = 6;
pub const ZABORT: u8 = 7;
pub const ZFIN: u8 = 8;
pub const ZRPOS: u8 = 9;
pub const ZDATA: u8 = 10;
pub const ZEOF: u8 = 11;
pub const ZFERR: u8 = 12;
pub const ZCAN: u8 = 16;

// 编码类型
const ZBIN: u8 = b'A';
const ZHEX: u8 = b'B';

// 数据帧结束标志（注意是 'h'/'i'/'j'/'k'，不是 1/2/3/4 之类的序号）
const ZCRCE: u8 = b'h';
const ZCRCG: u8 = b'i';
const ZCRCQ: u8 = b'j';
const ZCRCW: u8 = b'k';

// 流量控制 / 取消
const XON: u8 = 0x11;
const XOFF: u8 = 0x13;

/// ZRINIT 的能力位：这里刻意不要求对端用 CRC32，换取实现简单。
const CANFDX: u8 = 0x01;
const CANOVIO: u8 = 0x02;

/// 上层要对终端做的事，以及要落盘的事件。
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// 把字节写回 SSH 通道（应答帧）
    Write(Vec<u8>),
    /// 开始接收一个文件
    FileStart { name: String, size: u64, mtime: u64 },
    /// 文件数据块
    Chunk(Vec<u8>),
    /// 当前文件结束
    FileEnd,
    /// 会话正常结束
    Done,
    /// 出错，`reason` 直接展示给用户
    Abort(String),
    /// 对端请求发送文件（rz）：上层据此选本地文件并调用 `Sender`
    WantSend,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// 尚未看到任何 ZMODEM 帧
    Idle,
    /// 作为接收方：已发 ZRINIT，等 ZFILE
    WaitFile,
    /// 已收到 ZFILE/名字帧，等 ZDATA 头（或下一文件/ZFIN）
    WaitData,
    /// 正在读一个数据帧
    InData,
}

/// CRC16/XMODEM（标准 XMODEM 更新式，仅作兼容保留；ZMODEM 线格式请用 `updcrc`）。
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// CRC32/ZMODEM：与以太网用的反射版本不同，这里高位在前且初值需取反
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// 生成 lrzsz `crctab.c` 里的 256 项 CRC 表（标准 XMODEM 表）。
const fn make_crc_table() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u16) << 8;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x8000 != 0 {
                (c << 1) ^ 0x1021
            } else {
                c << 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static CRC_TABLE: [u16; 256] = make_crc_table();

/// lrzsz `zm.c` 的 `updcrc(cp, crc)`：`crctab[(crc >> 8) & 0xff] ^ (crc << 8) ^ cp`。
///
/// 注意它和教科书的 XMODEM 更新式不同（"123456789" 用本式得到 0xBEEF，而 `crc16` 得到
/// 0x31C3）；ZMODEM 收发双方都用这个公式，因此线格式必须用本函数。
fn updcrc(cp: u8, crc: u16) -> u16 {
    CRC_TABLE[((crc >> 8) & 0xff) as usize] ^ (crc << 8) ^ (cp as u16)
}

/// 把整串字节（数据 + 结束标志 + CRC 两字节，或头的 7 字节）依次喂入，结果为 0 即校验通过。
fn crc_ok(bytes: &[u8]) -> bool {
    let mut crc: u16 = 0;
    for &b in bytes {
        crc = updcrc(b, crc);
    }
    crc == 0
}

/// 数据帧的 CRC：对 data 逐字节、再喂 end，最后喂两个 0（与 lrzsz `zsdata` 一致）。
fn frame_crc(data: &[u8], end: u8) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc = updcrc(b, crc);
    }
    crc = updcrc(end, crc);
    updcrc(0, updcrc(0, crc))
}

/// 头字段：`type & 0x7f` + 位置小端 4 字节（`pos` 是 32 位值，低字节在前）。
fn header_fields(ftype: u8, pos: u32) -> [u8; 5] {
    [
        ftype & 0x7f,
        pos as u8,
        (pos >> 8) as u8,
        (pos >> 16) as u8,
        (pos >> 24) as u8,
    ]
}

fn header_crc(fields: &[u8; 5]) -> u16 {
    let mut crc: u16 = 0;
    for &b in fields {
        crc = updcrc(b, crc);
    }
    updcrc(0, updcrc(0, crc))
}

/// 数据流里转义：`c & 0x60 == 0` 的字节前插 ZDLE 并异或 0x40。
/// 与 lrzsz `zsendline` 的 `zsendline_tab` 规则一致（XON/XOFF/ZDLE/控制字符都会转义）。
fn escape(data: &[u8], out: &mut Vec<u8>) {
    for &c in data {
        if c & 0x60 == 0 {
            out.push(ZDLE);
            out.push(c ^ 0x40);
        } else {
            out.push(c);
        }
    }
}

/// 拼一个十六进制头：`**\x18B` + 14 个小写 hex（type、pos 低→高 4 字节、crc 高/低）+ CR LF。
/// lrzsz 自己的 hex 头尾巴是 CR + 0x8A（+ CAN）；对端 `zrhhdr` 对 CR 后多丢一个字符，
/// 所以 CR LF 同样被接受，且解析端两种尾巴都能吃。
fn hex_header(ftype: u8, pos: u32) -> Vec<u8> {
    let fields = header_fields(ftype, pos);
    let crc = header_crc(&fields);
    let mut out = Vec::with_capacity(20);
    out.extend_from_slice(&[b'*', b'*', ZDLE, ZHEX]);
    for b in fields.into_iter().chain([(crc >> 8) as u8, crc as u8]) {
        out.push(hex_digit(b >> 4));
        out.push(hex_digit(b & 0x0f));
    }
    out.extend_from_slice(b"\r\n");
    out
}

/// 拼二进制头：`*` ZDLE `A` + 转义后的 7 字节（type、pos 低→高 4 字节、crc 高/低）。
fn bin_header(ftype: u8, pos: u32) -> Vec<u8> {
    let fields = header_fields(ftype, pos);
    let crc = header_crc(&fields);
    let mut raw = [0u8; 7];
    raw[..5].copy_from_slice(&fields);
    raw[5] = (crc >> 8) as u8;
    raw[6] = crc as u8;
    let mut out = Vec::with_capacity(16);
    out.extend_from_slice(&[b'*', ZDLE, ZBIN]);
    escape(&raw, &mut out);
    out
}

fn hex_digit(v: u8) -> u8 {
    if v < 10 {
        b'0' + v
    } else {
        b'a' + (v - 10)
    }
}

fn unhex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// 解析 ZFILE 属性里的数字。
///
/// 规范写的是八进制（`sz` 用 `%lo` 输出），但历史上也有实现直接写十进制。
/// 先按八进制解析：`8` / `9` 在八进制里非法，解析会失败并自动退回十进制，
/// 这样两种发送端都能拿到正确的值。
fn parse_num(s: &str) -> u64 {
    u64::from_str_radix(s, 8)
        .or_else(|_| s.parse::<u64>())
        .unwrap_or(0)
}

/// ZRINIT：告诉对端"我准备好了，请发"。ZF0 放能力位（最高字节），不置 CANFC32。
fn zrinit() -> Vec<u8> {
    hex_header(ZRINIT, ((CANFDX | CANOVIO) as u32) << 24)
}

fn zack(pos: u32) -> Vec<u8> {
    hex_header(ZACK, pos)
}

fn zrpos(pos: u32) -> Vec<u8> {
    hex_header(ZRPOS, pos)
}

fn znak() -> Vec<u8> {
    hex_header(ZNAK, 0)
}

fn zfin() -> Vec<u8> {
    hex_header(ZFIN, 0)
}

/// 打包一个数据帧：转义数据 + ZDLE + 结束标志 + 转义 CRC16（ZCRCW 再补 XON）。
fn pack(data: &[u8], end: u8) -> Vec<u8> {
    let crc = frame_crc(data, end);
    let mut out = Vec::with_capacity(data.len() + 10);
    escape(data, &mut out);
    out.push(ZDLE);
    out.push(end);
    escape(&[(crc >> 8) as u8, crc as u8], &mut out);
    if end == ZCRCW {
        out.push(XON);
    }
    out
}

/// 头扫描结果。
enum Scan {
    /// 需要更多字节（未消费的半个头留在缓冲区里）
    NeedMore,
    /// 消费了一段垃圾/坏头，继续扫
    Junk,
    /// 看到 CAN*5（对端强制取消）
    Cancel,
    /// 解析出一个有效头
    Header { ftype: u8, pos: u32 },
}

/// 从缓冲区里找下一个 ZMODEM 头（ZHEX 或 ZBIN），跳过前面的普通输出/垃圾。
///
/// 与 lrzsz `zgethdr` 对齐：允许 `**`/`*` 前缀、ZPAD|0x80、CR/LF/XON 垃圾；
/// 头部 CRC 不对就跳过该头继续找；任意位置出现 5 个连续 ZDLE 视为 CAN*5 取消。
fn take_header(buf: &mut Vec<u8>) -> Scan {
    let mut i = 0;
    while i < buf.len() {
        if buf[i] != ZDLE {
            i += 1;
            continue;
        }
        // CAN*5：对端强制取消（ZMODEM 规定 ZDLE 连续 5 次）。
        if i + 5 <= buf.len() && buf[i..i + 5].iter().all(|&b| b == ZDLE) {
            buf.drain(..i + 5);
            return Scan::Cancel;
        }
        if i + 5 > buf.len() && buf[i..].iter().all(|&b| b == ZDLE) {
            buf.drain(..i);
            return Scan::NeedMore;
        }
        if i + 1 >= buf.len() {
            buf.drain(..i);
            return Scan::NeedMore;
        }
        match buf[i + 1] {
            ZHEX => {
                // `**\x18B` + 14 hex（7 字节）
                if i + 16 > buf.len() {
                    buf.drain(..i);
                    return Scan::NeedMore;
                }
                let mut raw = [0u8; 7];
                let mut ok = true;
                for (k, raw_byte) in raw.iter_mut().enumerate() {
                    match (unhex(buf[i + 2 + k * 2]), unhex(buf[i + 3 + k * 2])) {
                        (Some(h), Some(l)) => *raw_byte = (h << 4) | l,
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok && crc_ok(&raw) {
                    let mut consumed = i + 16;
                    // 头尾：本实现发 CR LF；lrzsz 发 CR 0x8A（+ CAN）。两种都吃掉。
                    while consumed < buf.len()
                        && matches!(buf[consumed], b'\r' | b'\n' | 0x8a | 0x8d | XON)
                    {
                        consumed += 1;
                    }
                    let ftype = raw[0];
                    let pos = u32::from_le_bytes([raw[1], raw[2], raw[3], raw[4]]);
                    buf.drain(..consumed);
                    return Scan::Header { ftype, pos };
                }
                // 坏 hex / 坏 CRC：跳过 ZDLE+ZHEX 继续找下一个头
                buf.drain(..i + 2);
                return Scan::Junk;
            }
            ZBIN => {
                // `*\x18A` + 转义后的 7 字节
                let mut j = i + 2;
                let mut raw = [0u8; 7];
                let mut got = 0;
                let mut ok = true;
                while got < 7 {
                    if j >= buf.len() {
                        buf.drain(..i);
                        return Scan::NeedMore;
                    }
                    let b = buf[j];
                    j += 1;
                    if b == ZDLE {
                        if j >= buf.len() {
                            buf.drain(..i);
                            return Scan::NeedMore;
                        }
                        let n = buf[j];
                        j += 1;
                        if n & 0x60 == 0x40 {
                            raw[got] = n ^ 0x40;
                            got += 1;
                        } else if n == XON || n == XOFF {
                            // 转义序列里误插的流控字符：忽略
                        } else {
                            ok = false;
                            break;
                        }
                    } else {
                        raw[got] = b;
                        got += 1;
                    }
                }
                if ok && crc_ok(&raw) {
                    let ftype = raw[0];
                    let pos = u32::from_le_bytes([raw[1], raw[2], raw[3], raw[4]]);
                    buf.drain(..j);
                    return Scan::Header { ftype, pos };
                }
                buf.drain(..i + 2);
                return Scan::Junk;
            }
            _ => {
                // 不是头起始：跳过这个 ZDLE 继续扫
                buf.drain(..i + 1);
                return Scan::Junk;
            }
        }
    }
    buf.clear();
    Scan::NeedMore
}

/// 接收方状态机。
pub struct Receiver {
    state: State,
    /// 已解析但未消费的输入
    buf: Vec<u8>,
    /// 当前文件名 / 大小 / 已收字节
    name: String,
    size: u64,
    mtime: u64,
    received: u64,
    /// 一个文件接收完成
    finished: bool,
    /// ZFILE 之后的第一块数据是「文件名 + 属性」而不是文件内容
    expect_name: bool,
    /// 当前数据帧对应的 ZDATA 头位置与已收字节不符：丢弃该帧并重新请求
    discard: bool,
}

impl Default for Receiver {
    fn default() -> Self {
        Self::new()
    }
}

impl Receiver {
    pub fn new() -> Self {
        Self {
            state: State::Idle,
            buf: Vec::new(),
            name: String::new(),
            size: 0,
            mtime: 0,
            received: 0,
            finished: false,
            expect_name: false,
            discard: false,
        }
    }

    /// 判断这段字节是否可能是 ZMODEM 会话的开头。
    ///
    /// 用于在 SSH 输出流里做"拦截"判断：lrzsz 的 hex 头发 `**\x18B`、二进制头发 `*\x18A`，
    /// 只有出现这类特征才切进协议模式，避免误吃普通输出。
    pub fn looks_like_start(data: &[u8]) -> bool {
        data.windows(4).any(|w| w == [b'*', b'*', ZDLE, ZHEX])
            || data.windows(3).any(|w| w == [b'*', ZDLE, ZBIN])
    }

    /// 喂入终端输出，返回需要执行的动作用于应答/落盘。
    pub fn feed(&mut self, data: &[u8]) -> Vec<Action> {
        self.buf.extend_from_slice(data);
        let mut acts = Vec::new();
        loop {
            match self.step(&mut acts) {
                Ok(true) => continue,
                Ok(false) => break,
                Err(e) => {
                    acts.push(Action::Abort(e));
                    self.buf.clear();
                    self.state = State::Idle;
                    break;
                }
            }
        }
        acts
    }

    /// 解析一步。返回 true 表示还能继续解析。
    fn step(&mut self, acts: &mut Vec<Action>) -> Result<bool, String> {
        if self.state == State::InData {
            return self.step_data(acts);
        }
        match take_header(&mut self.buf) {
            Scan::NeedMore => Ok(false),
            Scan::Junk => Ok(true),
            Scan::Cancel => {
                acts.push(Action::Abort("对端取消了传输".into()));
                self.state = State::Idle;
                self.buf.clear();
                Ok(false)
            }
            Scan::Header { ftype, pos } => {
                self.on_header(ftype, pos, acts);
                Ok(true)
            }
        }
    }

    /// 当前帧无法恢复（非法转义等）：请求从已收位置重传；名字帧则回 ZNAK。
    fn data_broken(&mut self, acts: &mut Vec<Action>) -> Result<bool, String> {
        self.discard = false;
        self.buf.clear();
        if self.expect_name {
            self.expect_name = false;
            self.state = State::WaitFile;
            acts.push(Action::Write(znak()));
        } else {
            self.state = State::WaitData;
            acts.push(Action::Write(zrpos(self.received as u32)));
        }
        Ok(true)
    }

    /// 读一个数据帧：转义数据 + `ZDLE` + end + CRC16。帧结束标志在数据之后。
    fn step_data(&mut self, acts: &mut Vec<Action>) -> Result<bool, String> {
        let mut plain: Vec<u8> = Vec::new();
        let mut i = 0;
        while i < self.buf.len() {
            let c = self.buf[i];
            if c != ZDLE {
                if !self.discard {
                    plain.push(c);
                }
                i += 1;
                continue;
            }
            // 数据里出现 CAN*5：对端强制取消
            if i + 5 <= self.buf.len() && self.buf[i..i + 5].iter().all(|&b| b == ZDLE) {
                self.buf.drain(..i + 5);
                self.state = State::Idle;
                self.discard = false;
                self.expect_name = false;
                self.buf.clear();
                acts.push(Action::Abort("对端取消了传输".into()));
                return Ok(true);
            }
            if i + 1 >= self.buf.len() {
                return Ok(false);
            }
            let n = self.buf[i + 1];
            if n == ZDLE {
                // 可能是还没收齐的 CAN 序列
                if self.buf[i..].iter().all(|&b| b == ZDLE) {
                    return Ok(false);
                }
                i += 1;
                continue;
            }
            if matches!(n, ZCRCE | ZCRCG | ZCRCQ | ZCRCW) {
                // 帧结束：`ZDLE` + end 之后跟两个 CRC 字节（可能被转义）
                let mut j = i + 2;
                let mut crc_bytes = [0u8; 2];
                let mut got = 0;
                while got < 2 {
                    if j >= self.buf.len() {
                        return Ok(false);
                    }
                    let b = self.buf[j];
                    j += 1;
                    if b == ZDLE {
                        if j >= self.buf.len() {
                            return Ok(false);
                        }
                        let nb = self.buf[j];
                        j += 1;
                        if nb & 0x60 == 0x40 {
                            crc_bytes[got] = nb ^ 0x40;
                            got += 1;
                        } else if nb == XON || nb == XOFF {
                            // 忽略误插的流控字符
                        } else {
                            return self.data_broken(acts);
                        }
                    } else {
                        crc_bytes[got] = b;
                        got += 1;
                    }
                }

                let crc_good = if self.discard {
                    true
                } else {
                    let mut check = Vec::with_capacity(plain.len() + 3);
                    check.extend_from_slice(&plain);
                    check.push(n);
                    check.extend_from_slice(&crc_bytes);
                    crc_ok(&check)
                };
                self.buf.drain(..j);

                if self.discard {
                    // ZDATA 头位置与已收字节不符：丢弃本帧并请对端从 received 重发
                    self.discard = false;
                    self.state = State::WaitData;
                    acts.push(Action::Write(zrpos(self.received as u32)));
                    return Ok(true);
                }
                if !crc_good {
                    if self.expect_name {
                        self.expect_name = false;
                        self.state = State::WaitFile;
                        acts.push(Action::Write(znak()));
                    } else {
                        self.state = State::WaitData;
                        acts.push(Action::Write(zrpos(self.received as u32)));
                    }
                    return Ok(true);
                }
                if self.expect_name {
                    // lrzsz 的 tryz 只在名字帧以 ZCRCW 结束时才接受 ZFILE；否则回 ZNAK。
                    if n != ZCRCW {
                        self.expect_name = false;
                        self.state = State::WaitFile;
                        acts.push(Action::Write(znak()));
                        return Ok(true);
                    }
                    self.expect_name = false;
                    // 形如 `name\0<length> <mtime> <mode> <serial> <files_left>\0`
                    // length / mtime / mode 按 ZMODEM 规范是八进制，个别实现写十进制，
                    // 这里先按八进制解析，碰到 8/9 这类非法八进制位再退回十进制。
                    let text = String::from_utf8_lossy(&plain);
                    let mut seg = text.split('\0');
                    let name = seg.next().unwrap_or("download.bin").to_string();
                    let meta = seg.next().unwrap_or("");
                    let mut it = meta.split_whitespace();
                    let size = it.next().map(parse_num).unwrap_or(0);
                    let mtime = it.next().map(parse_num).unwrap_or(0);
                    self.name = name.clone();
                    self.size = size;
                    self.mtime = mtime;
                    self.received = 0;
                    self.finished = false;
                    acts.push(Action::FileStart { name, size, mtime });
                    // 关键：对 ZFILE+名字帧的应答是 ZRPOS(0)，不是 ZACK（lrzsz rzfile 的行为）。
                    acts.push(Action::Write(zrpos(0)));
                    self.state = State::WaitData;
                    return Ok(true);
                }

                self.received += plain.len() as u64;
                if !plain.is_empty() {
                    acts.push(Action::Chunk(plain));
                }
                match n {
                    // ZCRCG：后面直接跟下一个数据帧，不应答
                    ZCRCG => {}
                    // ZCRCQ：应答 ZACK 后继续读数据帧
                    ZCRCQ => {
                        acts.push(Action::Write(zack(self.received as u32)));
                    }
                    // ZCRCW：应答 ZACK，然后等下一个头（ZDATA/ZEOF/ZFIN）
                    ZCRCW => {
                        acts.push(Action::Write(zack(self.received as u32)));
                        self.state = State::WaitData;
                    }
                    // ZCRCE：帧结束、下一个是头，不应答
                    ZCRCE => {
                        self.state = State::WaitData;
                    }
                    _ => {}
                }
                return Ok(true);
            }
            // 数据里的普通转义字节（控制字符）
            if n == XON || n == XOFF {
                i += 2;
                continue;
            }
            if n == b'l' {
                // ZRUB0 → 0x7f
                if !self.discard {
                    plain.push(0x7f);
                }
                i += 2;
                continue;
            }
            if n == b'm' {
                // ZRUB1 → 0xff
                if !self.discard {
                    plain.push(0xff);
                }
                i += 2;
                continue;
            }
            if n & 0x60 == 0x40 {
                if !self.discard {
                    plain.push(n ^ 0x40);
                }
                i += 2;
                continue;
            }
            // 非法转义：当前帧无法恢复，按 lrzsz 的做法请求重传
            return self.data_broken(acts);
        }
        Ok(false)
    }

    fn on_header(&mut self, ftype: u8, pos: u32, acts: &mut Vec<Action>) {
        match ftype {
            ZRQINIT => {
                // 对端想发文件：回 ZRINIT 表示接受
                self.state = State::WaitFile;
                self.expect_name = false;
                acts.push(Action::Write(zrinit()));
            }
            ZFILE => {
                // ZFILE 头之后紧跟「名字 + 属性」数据帧；头本身不回应，
                // 应答由名字帧后的 ZRPOS(0) 完成（lrzsz rzfile 的行为）。
                self.state = State::InData;
                self.expect_name = true;
                self.discard = false;
                self.received = 0;
                self.finished = false;
                self.size = 0;
                self.mtime = 0;
            }
            ZDATA => {
                // ZDATA 头的 pos 是文件偏移（不是长度）；与已收字节不符则丢弃本帧重同步。
                self.state = State::InData;
                self.discard = pos as u64 != self.received;
                self.expect_name = false;
            }
            ZEOF => {
                // 偏移一致才算文件结束；不一致按 lrzsz 忽略这个 ZEOF。
                if pos as u64 == self.received {
                    if !self.finished {
                        self.finished = true;
                        acts.push(Action::FileEnd);
                    }
                    // 回到"等下个文件"，对端会继续发 ZFILE 或 ZFIN
                    self.state = State::WaitFile;
                    acts.push(Action::Write(zrinit()));
                }
            }
            ZFIN => {
                acts.push(Action::Write(zfin()));
                acts.push(Action::Done);
                self.state = State::Idle;
                self.buf.clear();
            }
            ZABORT => {
                acts.push(Action::Abort("对端中止了传输".into()));
                self.state = State::Idle;
                self.buf.clear();
            }
            ZSKIP => {
                acts.push(Action::Abort("对端跳过了文件".into()));
                self.state = State::Idle;
                self.buf.clear();
            }
            ZCAN => {
                acts.push(Action::Abort("对端取消了传输".into()));
                self.state = State::Idle;
                self.buf.clear();
            }
            _ => {}
        }
    }
}

/// 发送方状态。
#[derive(Debug, Clone, Copy, PartialEq)]
enum TxState {
    /// 已发 ZRQINIT，等对端 ZRINIT
    WaitRinit,
    /// 已发 ZFILE+名字帧，等对端 ZRPOS(0)（或 ZNAK/ZSKIP）
    WaitZrpos,
    /// 已发数据帧，等 ZACK/ZRPOS
    WaitAck,
    /// 已发 ZEOF，等对端 ZRINIT 后回 ZFIN
    WaitZinit,
    /// 已发 ZFIN，等对端 ZFIN 后回 "OO"
    WaitZfin,
    Idle,
}

/// 发送方：把本地文件推给对端（`rz` 场景，对端执行 rz 等我们发）。
pub struct Sender {
    state: TxState,
    name: String,
    data: Vec<u8>,
    offset: usize,
    /// 每个数据块字节数
    chunk: usize,
    /// 跨 feed 保留的未消费输入（头可能被任意切块）
    buf: Vec<u8>,
}

impl Sender {
    pub fn new(name: String, data: Vec<u8>) -> Self {
        Self {
            state: TxState::WaitRinit,
            name,
            data,
            offset: 0,
            chunk: 1024,
            buf: Vec::new(),
        }
    }

    /// 主动发起：发 ZRQINIT 请对端回 ZRINIT。
    pub fn start(&mut self) -> Vec<Action> {
        self.state = TxState::WaitRinit;
        vec![Action::Write(hex_header(ZRQINIT, 0))]
    }

    /// 处理对端回应（ZRINIT/ZRPOS/ZACK/ZFIN/ZNAK/...）。
    pub fn feed(&mut self, input: &[u8]) -> Vec<Action> {
        self.buf.extend_from_slice(input);
        let mut acts = Vec::new();
        loop {
            match take_header(&mut self.buf) {
                Scan::NeedMore => break,
                Scan::Junk => continue,
                Scan::Cancel => {
                    acts.push(Action::Abort("对端取消了传输".into()));
                    self.state = TxState::Idle;
                    self.buf.clear();
                    break;
                }
                Scan::Header { ftype, pos } => {
                    if !self.on_header(ftype, pos, &mut acts) {
                        break;
                    }
                }
            }
        }
        acts
    }

    /// 返回 false 表示会话已终止，不必继续解析。
    fn on_header(&mut self, ftype: u8, pos: u32, acts: &mut Vec<Action>) -> bool {
        match (self.state, ftype) {
            (_, ZABORT) | (_, ZSKIP) => {
                acts.push(Action::Abort(if ftype == ZABORT {
                    "对端中止了传输".into()
                } else {
                    "对端跳过了文件".into()
                }));
                self.state = TxState::Idle;
                self.buf.clear();
                false
            }
            (TxState::WaitRinit, ZRINIT) => {
                acts.extend(self.send_file_header());
                self.state = TxState::WaitZrpos;
                true
            }
            // rz 在收到 ZRQINIT 前后各发一次 ZRINIT；已发 ZFILE 后忽略重复的 ZRINIT。
            (TxState::WaitZrpos, ZRINIT) => true,
            (TxState::WaitZrpos, ZRPOS) => {
                acts.extend(self.send_from(pos as usize));
                self.state = TxState::WaitAck;
                true
            }
            (TxState::WaitZrpos, ZNAK) => {
                // 对端没收到/没收下 ZFILE：重发 ZFILE + 名字帧
                acts.extend(self.send_file_header());
                true
            }
            (TxState::WaitZrpos, ZFIN) => {
                acts.push(Action::Write(b"OO".to_vec()));
                acts.push(Action::Done);
                self.state = TxState::Idle;
                false
            }
            (TxState::WaitAck, ZACK) => {
                if pos as usize >= self.data.len() {
                    // 数据发完：发 ZEOF，等对端回 ZRINIT
                    acts.extend(self.send_eof());
                    self.state = TxState::WaitZinit;
                } else {
                    // 对端只确认到前面：从 pos 继续重发
                    acts.extend(self.send_from(pos as usize));
                }
                true
            }
            (TxState::WaitAck, ZRPOS) => {
                acts.extend(self.send_from(pos as usize));
                true
            }
            (TxState::WaitAck, ZNAK) => {
                acts.extend(self.send_from(self.offset));
                true
            }
            (TxState::WaitZinit, ZRINIT) | (TxState::WaitZfin, ZRINIT) => {
                // 对端准备收下一文件/结束：回 ZFIN；对端随后会回 ZFIN 并写 "OO"
                acts.push(Action::Write(zfin()));
                self.state = TxState::WaitZfin;
                true
            }
            (TxState::WaitZinit, ZFIN) | (TxState::WaitZfin, ZFIN) => {
                acts.push(Action::Write(b"OO".to_vec()));
                acts.push(Action::Done);
                self.state = TxState::Idle;
                false
            }
            _ => true,
        }
    }

    fn send_file_header(&mut self) -> Vec<Action> {
        // ZFILE 头后紧跟名字/属性数据帧：
        // `name\0<八进制 len> <八进制 mtime> <八进制 mode> 0 0\0`（lrzsz procheader 顺序）。
        // mode 带 S_IFREG（0100644），对端才会按普通文件 chmod。
        let mut body = Vec::new();
        body.extend_from_slice(self.name.as_bytes());
        body.push(0);
        body.extend_from_slice(format!("{:o} 0 {:o} 0 0", self.data.len(), 0o100_644).as_bytes());
        body.push(0);

        // ZFILE 的 pos：ZF0 = ZCBIN（二进制传输，不做换行转换）
        let mut out = bin_header(ZFILE, 0x0100_0000);
        out.extend_from_slice(&pack(&body, ZCRCW));
        vec![Action::Write(out)]
    }

    /// 从 offset 开始发：先 ZDATA 头（pos=offset），随后一个或多个数据帧；
    /// 中间帧用 ZCRCG，最后一帧用 ZCRCW（要 ZACK），然后等对端 ZACK。
    fn send_from(&mut self, offset: usize) -> Vec<Action> {
        let mut off = offset.min(self.data.len());
        self.offset = off;
        let mut out = bin_header(ZDATA, off as u32);
        if self.data.is_empty() {
            out.extend_from_slice(&pack(&[], ZCRCW));
        } else {
            while off < self.data.len() {
                let end = (off + self.chunk).min(self.data.len());
                let last = end == self.data.len();
                out.extend_from_slice(&pack(
                    &self.data[off..end],
                    if last { ZCRCW } else { ZCRCG },
                ));
                off = end;
            }
            self.offset = off;
        }
        vec![Action::Write(out)]
    }

    fn send_eof(&self) -> Vec<Action> {
        vec![Action::Write(hex_header(ZEOF, self.data.len() as u32))]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_chunks(acts: &[Action]) -> Vec<u8> {
        acts.iter()
            .filter_map(|a| match a {
                Action::Chunk(c) => Some(c.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn crc16_known_vector() {
        // "123456789" 的 XMODEM CRC 是 0x31C3
        assert_eq!(crc16(b"123456789"), 0x31C3);
    }

    #[test]
    fn crc32_known_vector() {
        // ZMODEM 用的非反射 CRC32，"123456789" 结果为 0x0376E6E7
        assert_eq!(crc32(b"123456789"), 0x0376_E6E7);
    }

    #[test]
    fn lrzsz_updcrc_known_vector() {
        // lrzsz `zm.c` 的 updcrc：'A' → 0x0041；再喂两个 0 → 0x58E5（即 'A' 头的 CRC）
        // 该向量用于确认用的是 lrzsz 公式而不是标准 XMODEM 更新式。
        let mut crc: u16 = 0;
        crc = updcrc(b'A', crc);
        assert_eq!(crc, 0x0041);
        crc = updcrc(0, updcrc(0, crc));
        assert_eq!(crc, 0x58E5);
    }

    #[test]
    fn lrzsz_header_vectors() {
        // 以下向量按 lrzsz 0.12.21 zm.c 的 zshhdr/zsbhdr 公式逐字节核对：
        // hex 头 = `**\x18B` + 14 小写 hex(type, pos 低→高 4 字节, crc 高/低) + CR LF。
        assert_eq!(
            hex_header(ZRQINIT, 0),
            b"**\x18B00000000000000\r\n".to_vec()
        );
        assert_eq!(
            hex_header(ZRINIT, 0x0300_0000),
            b"**\x18B01000000039a32\r\n".to_vec()
        );
        assert_eq!(hex_header(ZRPOS, 0), b"**\x18B0900000000a87c\r\n".to_vec());
        assert_eq!(hex_header(ZEOF, 12), b"**\x18B0b0c000000a3cd\r\n".to_vec());
        assert_eq!(hex_header(ZFIN, 0), b"**\x18B0800000000022d\r\n".to_vec());
        assert_eq!(hex_header(ZACK, 0), b"**\x18B0300000000eed2\r\n".to_vec());
        assert_eq!(hex_header(ZACK, 12), b"**\x18B030c000000a1e0\r\n".to_vec());
        assert_eq!(hex_header(ZNAK, 0), b"**\x18B0600000000cd85\r\n".to_vec());

        // ZFILE 用二进制头：`*` ZDLE ZBIN + 转义后的 7 字节 04 00 00 00 01 99 27。
        // 0x04 → ZDLE 0x44，0x00 → ZDLE 0x40，0x01 → ZDLE 0x41，0x99 → ZDLE 0xD9。
        assert_eq!(
            bin_header(ZFILE, 0x0100_0000),
            vec![
                b'*', 0x18, b'A', 0x18, 0x44, 0x18, 0x40, 0x18, 0x40, 0x18, 0x40, 0x18, 0x41, 0x18,
                0xd9, 0x27
            ]
        );
        // ZDATA(0)：`0a 00 00 00 00 46 ae` → 仅 0x0a/0x00 被转义。
        assert_eq!(
            bin_header(ZDATA, 0),
            vec![
                b'*', 0x18, b'A', 0x18, 0x4a, 0x18, 0x40, 0x18, 0x40, 0x18, 0x40, 0x18, 0x40, 0x46,
                0xae
            ]
        );
    }

    #[test]
    fn lrzsz_data_frame_vectors() {
        // "hello zmodem" + ZCRCW：CRC=0x32e7（lrzsz 公式），帧尾补 XON。
        let mut want = b"hello zmodem".to_vec();
        want.extend_from_slice(&[0x18, 0x6b, 0x32, 0xe7, 0x11]);
        assert_eq!(pack(b"hello zmodem", ZCRCW), want);

        // 空数据 + ZCRCW：CRC=0xddcd。
        assert_eq!(pack(b"", ZCRCW), vec![0x18, 0x6b, 0xdd, 0xcd, 0x11]);

        // "abc" + ZCRCG(0x69)：CRC=0x799b，低字节 0x9b 属于 c&0x60==0，被转义为 ZDLE 0xdb。
        assert_eq!(
            pack(b"abc", ZCRCG),
            vec![b'a', b'b', b'c', 0x18, 0x69, 0x79, 0x18, 0xdb]
        );

        // "abc" + ZCRCW(0x6b)：CRC=0x59d9，两字节都无需转义，尾随 XON。
        assert_eq!(
            pack(b"abc", ZCRCW),
            vec![b'a', b'b', b'c', 0x18, 0x6b, 0x59, 0xd9, 0x11]
        );

        // 文件信息 `a.txt\0` + `3 0 100644 0 0\0` + ZCRCW：CRC=0x108b。
        // 0x00 → ZDLE 0x40；CRC 的 0x10 → ZDLE 0x50，0x8b → ZDLE 0xcb。
        assert_eq!(
            pack(b"a.txt\x003 0 100644 0 0\x00", ZCRCW),
            vec![
                b'a', b'.', b't', b'x', b't', 0x18, 0x40, b'3', b' ', b'0', b' ', b'1', b'0', b'0',
                b'6', b'4', b'4', b' ', b'0', b' ', b'0', 0x18, 0x40, 0x18, 0x6b, 0x18, 0x50, 0x18,
                0xcb, 0x11
            ]
        );
    }

    #[test]
    fn detects_session_start() {
        // hex 头 `**\x18B`；二进制头 `*\x18A`
        assert!(Receiver::looks_like_start(b"junk**\x18B00000000000000\r\n"));
        assert!(Receiver::looks_like_start(b"junk*\x18A\x18D..."));
        assert!(!Receiver::looks_like_start(b"hello world\r\n"));
        assert!(!Receiver::looks_like_start(b"a**b\x18c"));
        assert!(!Receiver::looks_like_start(b"*\x18\x18"));
    }

    #[test]
    fn receiver_follows_lrzsz_handshake() {
        let mut r = Receiver::new();

        // 1) lsz 发 ZRQINIT：hex 头 + CR 0x8A CAN（lrzsz 的真实尾巴）
        let zrq = b"**\x18B00000000000000\r\x8a\x11";
        let acts = r.feed(zrq);
        assert_eq!(acts, vec![Action::Write(hex_header(ZRINIT, 0x0300_0000))]);

        // 2) lsz 发 ZFILE(0x01000000) + 名字帧：
        //    名字帧之前不应答；收到名字帧后回的是 ZRPOS(0)，不是 ZACK。
        let body = b"test.txt\x0014 0 100644 0 0\x00"; // 14(八进制) = 12 字节
        let mut zfile = bin_header(ZFILE, 0x0100_0000);
        zfile.extend_from_slice(&pack(body, ZCRCW));
        let acts = r.feed(&zfile);
        assert_eq!(acts.len(), 2);
        assert!(matches!(
            &acts[0],
            Action::FileStart { name, size, .. } if name == "test.txt" && *size == 12
        ));
        assert_eq!(acts[1], Action::Write(hex_header(ZRPOS, 0)));

        // 3) ZDATA(0) + 两块数据：第一块 ZCRCG 无应答续传，第二块 ZCRCW 回 ZACK(12)。
        let mut zdata = bin_header(ZDATA, 0);
        zdata.extend_from_slice(&pack(b"hello ", ZCRCG));
        zdata.extend_from_slice(&pack(b"zmodem", ZCRCW));
        let acts = r.feed(&zdata);
        assert_eq!(collect_chunks(&acts), b"hello zmodem");
        assert_eq!(acts.last(), Some(&Action::Write(hex_header(ZACK, 12))));

        // 4) ZEOF(12) → FileEnd + ZRINIT；ZFIN → ZFIN + Done。
        let acts = r.feed(&hex_header(ZEOF, 12));
        assert_eq!(
            acts,
            vec![
                Action::FileEnd,
                Action::Write(hex_header(ZRINIT, 0x0300_0000))
            ]
        );
        let acts = r.feed(&hex_header(ZFIN, 0));
        assert_eq!(acts, vec![Action::Write(hex_header(ZFIN, 0)), Action::Done]);
    }

    #[test]
    fn receiver_handles_arbitrary_chunking() {
        // 与上面相同的会话，但按不同块长切碎喂入，验证头/数据跨块缓冲。
        let mut wire: Vec<u8> = Vec::new();
        wire.extend_from_slice(b"**\x18B00000000000000\r\x8a\x11");
        let body = b"test.txt\x0014 0 100644 0 0\x00";
        wire.extend_from_slice(&bin_header(ZFILE, 0x0100_0000));
        wire.extend_from_slice(&pack(body, ZCRCW));
        wire.extend_from_slice(&bin_header(ZDATA, 0));
        wire.extend_from_slice(&pack(b"hello ", ZCRCG));
        wire.extend_from_slice(&pack(b"zmodem", ZCRCW));
        wire.extend_from_slice(&hex_header(ZEOF, 12));
        wire.extend_from_slice(&hex_header(ZFIN, 0));

        for step in [1usize, 2, 3, 5, 7, 16] {
            let mut r = Receiver::new();
            let mut acts = Vec::new();
            for chunk in wire.chunks(step) {
                acts.extend(r.feed(chunk));
            }
            assert_eq!(collect_chunks(&acts), b"hello zmodem", "chunk size {step}");
            assert!(acts.contains(&Action::FileEnd), "chunk size {step}");
            assert!(acts.contains(&Action::Done), "chunk size {step}");
            assert!(
                !acts.iter().any(|a| matches!(a, Action::Abort(_))),
                "chunk size {step}"
            );
        }
    }

    #[test]
    fn receiver_requests_retransmit_on_bad_crc_and_wrong_offset() {
        let mut r = Receiver::new();
        let body = b"a.bin\x003 0 100644 0 0\x00";
        let mut zfile = bin_header(ZFILE, 0x0100_0000);
        zfile.extend_from_slice(&pack(body, ZCRCW));
        let _ = r.feed(&zfile);
        assert_eq!(
            r.feed(&bin_header(ZDATA, 0)).len(),
            0,
            "空 ZDATA 头后不应答，等数据帧"
        );

        // 1) 数据帧 CRC 错：不产出 Chunk，回 ZRPOS(0) 请对端重传。
        let hdr_len = bin_header(ZDATA, 0).len();
        let mut bad = bin_header(ZDATA, 0);
        bad.extend_from_slice(&pack(b"abc", ZCRCW));
        bad[hdr_len] ^= 0x01; // 破坏数据首字节 'a' → '`'
        let acts = r.feed(&bad);
        assert!(collect_chunks(&acts).is_empty());
        assert_eq!(acts, vec![Action::Write(hex_header(ZRPOS, 0))]);

        // 2) 重传正确帧：Chunk + ZACK(3)
        let mut good = bin_header(ZDATA, 0);
        good.extend_from_slice(&pack(b"abc", ZCRCW));
        let acts = r.feed(&good);
        assert_eq!(collect_chunks(&acts), b"abc");
        assert_eq!(acts.last(), Some(&Action::Write(hex_header(ZACK, 3))));

        // 3) ZDATA 头位置与已收字节不符：丢弃该帧、回 ZRPOS(3)，不产出数据。
        let mut wrong = bin_header(ZDATA, 10);
        wrong.extend_from_slice(&pack(b"xyz", ZCRCW));
        let acts = r.feed(&wrong);
        assert!(collect_chunks(&acts).is_empty());
        assert_eq!(acts, vec![Action::Write(hex_header(ZRPOS, 3))]);

        // 4) 从偏移 3 重发：Chunk + ZACK(6)
        let mut resumed = bin_header(ZDATA, 3);
        resumed.extend_from_slice(&pack(b"def", ZCRCW));
        let acts = r.feed(&resumed);
        assert_eq!(collect_chunks(&acts), b"def");
        assert_eq!(acts.last(), Some(&Action::Write(hex_header(ZACK, 6))));
    }

    #[test]
    fn receiver_reports_cancel_and_abort() {
        // CAN*5 → Abort
        let mut r = Receiver::new();
        let acts = r.feed(&[0x18, 0x18, 0x18, 0x18, 0x18]);
        assert!(matches!(acts.as_slice(), [Action::Abort(_)]));
        // ZABORT → Abort；ZFIN → Done
        let mut r = Receiver::new();
        let acts = r.feed(&hex_header(ZABORT, 0));
        assert!(matches!(acts.as_slice(), [Action::Abort(_)]));
        let mut r = Receiver::new();
        let acts = r.feed(&hex_header(ZFIN, 0));
        assert!(acts.contains(&Action::Done));
    }

    #[test]
    fn sender_talks_to_rz() {
        let mut s = Sender::new("a.txt".into(), b"abc".to_vec());
        assert_eq!(s.start(), vec![Action::Write(hex_header(ZRQINIT, 0))]);

        // ZRINIT → ZFILE + 名字帧（`a.txt\0` + `3 0 100644 0 0\0`）
        let acts = s.feed(&hex_header(ZRINIT, 0x0300_0000));
        let want = {
            let mut v = bin_header(ZFILE, 0x0100_0000);
            v.extend_from_slice(&pack(b"a.txt\x003 0 100644 0 0\x00", ZCRCW));
            v
        };
        assert_eq!(acts, vec![Action::Write(want)]);

        // rz 会再发一次 ZRINIT；已发 ZFILE 后忽略重复项。
        assert!(s.feed(&hex_header(ZRINIT, 0x0300_0000)).is_empty());

        // ZRPOS(0) → ZDATA(0) + 单个 ZCRCW 帧（3 字节 ≤ chunk）
        let acts = s.feed(&hex_header(ZRPOS, 0));
        let want = {
            let mut v = bin_header(ZDATA, 0);
            v.extend_from_slice(&pack(b"abc", ZCRCW));
            v
        };
        assert_eq!(acts, vec![Action::Write(want)]);

        // ZACK(3) → ZEOF(3)
        let acts = s.feed(&hex_header(ZACK, 3));
        assert_eq!(acts, vec![Action::Write(hex_header(ZEOF, 3))]);

        // rz 关文件后发 ZRINIT → 我们发 ZFIN；rz 回 ZFIN → 写 "OO" + Done
        let acts = s.feed(&hex_header(ZRINIT, 0x0300_0000));
        assert_eq!(acts, vec![Action::Write(hex_header(ZFIN, 0))]);
        let acts = s.feed(&hex_header(ZFIN, 0));
        assert_eq!(acts, vec![Action::Write(b"OO".to_vec()), Action::Done]);
    }

    #[test]
    fn sender_retransmits_from_zrpos() {
        let mut s = Sender::new("a.bin".into(), b"abcdef".to_vec());
        let _ = s.start();
        let _ = s.feed(&hex_header(ZRINIT, 0x0300_0000));
        // 对端要 3 之后的字节：ZDATA(3) + 单个 ZCRCW 帧 "def"
        let acts = s.feed(&hex_header(ZRPOS, 3));
        let want = {
            let mut v = bin_header(ZDATA, 3);
            v.extend_from_slice(&pack(b"def", ZCRCW));
            v
        };
        assert_eq!(acts, vec![Action::Write(want)]);
    }

    #[test]
    fn sender_aborts_on_cancel() {
        let mut s = Sender::new("a.bin".into(), b"abc".to_vec());
        let _ = s.start();
        let acts = s.feed(&[0x18, 0x18, 0x18, 0x18, 0x18]);
        assert!(matches!(acts.as_slice(), [Action::Abort(_)]));
    }

    #[test]
    fn loopback_sender_and_receiver() {
        // 回环：Sender 产出的字节喂给 Receiver，Receiver 的应答再喂回 Sender；
        // 覆盖 ZRQINIT→ZRINIT→ZFILE/ZRPOS→ZDATA(ZCRCG+ZCRCW)→ZACK→ZEOF→ZRINIT→ZFIN/OO 全流程。
        let payload: Vec<u8> = (0..2000u32)
            .map(|i| (i.wrapping_mul(37).wrapping_add(11) & 0xff) as u8)
            .collect();
        let mut tx = Sender::new("data.bin".into(), payload.clone());
        let mut rx = Receiver::new();
        let mut to_tx: Vec<u8> = Vec::new();
        let mut to_rx: Vec<u8> = Vec::new();
        let mut rx_acts: Vec<Action> = Vec::new();
        let mut tx_done = false;
        let mut rx_done = false;

        for a in tx.start() {
            if let Action::Write(b) = a {
                to_rx.extend(b);
            }
        }

        let mut guard = 0;
        while !(tx_done && rx_done) && guard < 100 {
            guard += 1;
            if !to_rx.is_empty() {
                let input = std::mem::take(&mut to_rx);
                for a in rx.feed(&input) {
                    match a {
                        Action::Write(b) => to_tx.extend(b),
                        Action::Done => {
                            rx_acts.push(Action::Done);
                            rx_done = true;
                        }
                        Action::Chunk(c) => rx_acts.push(Action::Chunk(c)),
                        other => rx_acts.push(other),
                    }
                }
            }
            if !to_tx.is_empty() {
                let input = std::mem::take(&mut to_tx);
                for a in tx.feed(&input) {
                    match a {
                        Action::Write(b) => to_rx.extend(b),
                        Action::Done => tx_done = true,
                        Action::Abort(m) => panic!("sender aborted: {m}"),
                        _ => {}
                    }
                }
            }
        }
        assert!(
            tx_done && rx_done,
            "loopback did not converge in {guard} rounds"
        );

        let got = collect_chunks(&rx_acts);
        assert_eq!(got, payload);
        assert!(rx_acts.iter().any(
            |a| matches!(a, Action::FileStart { name, size, .. } if name == "data.bin" && *size == 2000)
        ));
        assert!(rx_acts.contains(&Action::FileEnd));
        assert!(rx_acts.contains(&Action::Done));
    }
}
