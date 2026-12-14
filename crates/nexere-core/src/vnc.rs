//! VNC（RFB 协议）客户端。
//!
//! 为什么自己写而不是找个库：Rust 生态里的 rfb 实现要么只做了一半、要么停在
//! RFB 3.3，用第三方反而要绕它的坑。协议本身不难，核心就三件事：
//!
//! 1. 握手 + 认证（None / VNC Auth）
//! 2. 请求帧更新，把服务端推过来的矩形解码成 RGBA
//! 3. 把键盘鼠标事件编码回去
//!
//! 支持的编码：Raw、CopyRect、Hextile（TigerVNC / RealVNC / UltraVNC 都支持这套组合）。
//! ZRLE / Tight 需要额外的 zlib 流状态，收益是带宽，局域网场景不是瓶颈，暂不做。
//!
//! 不支持：VeNCrypt / TLS 隧道（企业内网常见）、Apple Remote Desktop。
//! 这两种会在握手阶段明确报错，而不是连上以后花屏。

use crate::{Error, Result};
use des::cipher::{BlockEncrypt, KeyInit};
use des::Des;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// 一帧更新里的脏区域。
#[derive(Debug, Clone, Copy)]
pub struct DirtyRect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// 客户端期望的像素格式（服务端会按它转换，比自己在客户端做转换更省事）。
#[derive(Debug, Clone)]
struct PixelFormat {
    bpp: u8,
    depth: u8,
    big_endian: bool,
    true_color: bool,
    red_max: u16,
    green_max: u16,
    blue_max: u16,
    red_shift: u8,
    green_shift: u8,
    blue_shift: u8,
}

impl PixelFormat {
    /// 32 位真彩、小端、RGB 各 8 位——绝大多数服务端都能直接给这个格式，
    /// 也是我们统一向外输出的格式，省掉一层转换。
    fn rgba32() -> Self {
        Self {
            bpp: 32,
            depth: 24,
            big_endian: false,
            true_color: true,
            red_max: 255,
            green_max: 255,
            blue_max: 255,
            red_shift: 16,
            green_shift: 8,
            blue_shift: 0,
        }
    }

    fn from_bytes(b: &[u8]) -> Self {
        Self {
            bpp: b[0],
            depth: b[1],
            big_endian: b[2] != 0,
            true_color: b[3] != 0,
            red_max: u16::from_be_bytes([b[4], b[5]]),
            green_max: u16::from_be_bytes([b[6], b[7]]),
            blue_max: u16::from_be_bytes([b[8], b[9]]),
            red_shift: b[10],
            green_shift: b[11],
            blue_shift: b[12],
        }
    }

    fn to_bytes(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[0] = self.bpp;
        out[1] = self.depth;
        out[2] = self.big_endian as u8;
        out[3] = self.true_color as u8;
        out[4..6].copy_from_slice(&self.red_max.to_be_bytes());
        out[6..8].copy_from_slice(&self.green_max.to_be_bytes());
        out[8..10].copy_from_slice(&self.blue_max.to_be_bytes());
        out[10] = self.red_shift;
        out[11] = self.green_shift;
        out[12] = self.blue_shift;
        out
    }

    fn bytes_per_pixel(&self) -> usize {
        (self.bpp as usize).div_ceil(8)
    }

    /// 把一个像素解成 RGBA。缩放用 `value * 255 / max`，对 5-6-5 这种
    /// 非 8 位的通道是必要的，否则颜色会偏。
    fn decode(&self, px: &[u8]) -> [u8; 4] {
        let v = match self.bpp {
            8 => px[0] as u32,
            16 => {
                if self.big_endian {
                    u16::from_be_bytes([px[0], px[1]]) as u32
                } else {
                    u16::from_le_bytes([px[0], px[1]]) as u32
                }
            }
            32 => {
                if self.big_endian {
                    u32::from_be_bytes([px[0], px[1], px[2], px[3]])
                } else {
                    u32::from_le_bytes([px[0], px[1], px[2], px[3]])
                }
            }
            _ => 0,
        };

        let scale = |val: u32, max: u16| -> u8 {
            if max == 0 {
                0
            } else {
                ((val * 255) / max as u32).min(255) as u8
            }
        };

        let r = (v >> self.red_shift) & self.red_max as u32;
        let g = (v >> self.green_shift) & self.green_max as u32;
        let b = (v >> self.blue_shift) & self.blue_max as u32;
        [
            scale(r, self.red_max),
            scale(g, self.green_max),
            scale(b, self.blue_max),
            255,
        ]
    }
}

/// 把字符串压成 RFB 剪贴板要求的 Latin-1。
///
/// 一个字符一个字节；超出范围的（比如中文）替换成 `?`。
/// 长度上限 1MB，和 ServerCutText 的保护阈值对齐。
pub fn latin1_bytes(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| if (c as u32) <= 0xff { c as u8 } else { b'?' })
        .take(1 << 20)
        .collect()
}

/// 一个已连接的 VNC 会话。
pub struct VncSession {
    stream: TcpStream,
    pub width: u16,
    pub height: u16,
    /// 服务端报上来的桌面名，界面上显示在标题里
    pub name: String,
    pf: PixelFormat,
    /// 本地帧缓冲，RGBA，`width * height * 4`
    pub fb: Vec<u8>,
    /// Hextile 编码要求跨 tile 记住上一次的背景/前景色
    hex_last_bg: Option<[u8; 4]>,
    hex_last_fg: Option<[u8; 4]>,
    /// 服务端最近一次 ServerCutText 的文本，等上层取走
    clipboard: Option<String>,
}

impl VncSession {
    /// 建连并完成握手、认证。
    pub async fn connect(host: &str, port: u16, password: &str, shared: bool) -> Result<Self> {
        let mut stream = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            TcpStream::connect((host, port)),
        )
        .await
        .map_err(|_| Error::Timeout {
            host: host.to_string(),
            port,
        })?
        .map_err(|e| Error::Tcp {
            host: host.to_string(),
            port,
            source: e,
        })?;
        let _ = stream.set_nodelay(true);

        // ---- 版本协商 ----
        let mut buf = [0u8; 12];
        stream.read_exact(&mut buf).await?;
        let server_ver = String::from_utf8_lossy(&buf).trim().to_string();
        if !server_ver.starts_with("RFB ") {
            return Err(Error::Other(format!(
                "对方不是 VNC 服务（收到 {server_ver}），检查端口是不是 5900"
            )));
        }
        let minor: u32 = server_ver[4..]
            .split('.')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(8);
        // 统一用 3.8 说事：3.7/3.8 只差在安全类型列表的格式
        let our = if minor >= 8 {
            "RFB 003.008\n"
        } else {
            "RFB 003.007\n"
        };
        stream.write_all(our.as_bytes()).await?;

        // ---- 安全类型 ----
        let security: u8;
        if minor >= 7 {
            let count = stream.read_u8().await? as usize;
            if count == 0 {
                // 服务端拒绝，后面跟一段原因字符串
                let reason = read_reason(&mut stream).await;
                return Err(Error::Other(format!("VNC 服务拒绝连接：{reason}")));
            }
            let mut types = vec![0u8; count];
            stream.read_exact(&mut types).await?;
            // 优先 VNC Auth（有密码时），否则 None
            security = if types.contains(&2) && !password.is_empty() {
                2
            } else if types.contains(&1) {
                1
            } else {
                return Err(Error::Other(format!(
                    "服务端要求的安全类型（{types:?}）暂不支持：目前只支持 None 和 VNC Auth，\
                     如果它只给 VeNCrypt/TLS，请在服务端补上 VNC 密码认证"
                )));
            };
            stream.write_all(&[security]).await?;
        } else {
            // 3.3 由服务端单方面指定
            security = stream.read_u32().await? as u8;
        }

        match security {
            0 => return Err(Error::Other("服务端拒绝了连接（安全类型 0）".into())),
            1 => {}
            2 => {
                if password.is_empty() {
                    return Err(Error::Other(
                        "这台 VNC 需要密码。把密码填进主机的「密码」字段即可".into(),
                    ));
                }
                let mut challenge = [0u8; 16];
                stream.read_exact(&mut challenge).await?;
                let response = vnc_auth(password, &challenge);
                stream.write_all(&response).await?;
            }
            other => {
                return Err(Error::Other(format!(
                    "暂不支持的安全类型 {other}（只支持 None / VNC Auth）"
                )))
            }
        }

        // ---- 认证结果 ----
        if minor >= 7 && security != 1 {
            let status = stream.read_u32().await?;
            if status != 0 {
                let reason = read_reason(&mut stream).await;
                return Err(Error::Other(format!(
                    "VNC 认证失败：密码不对（服务端说：{reason}）"
                )));
            }
        }

        // ---- ClientInit ----
        stream.write_all(&[shared as u8]).await?;

        // ---- ServerInit ----
        let mut width = stream.read_u16().await?;
        let mut height = stream.read_u16().await?;

        // 兼容性坑：RFC 6143 说 3.8 下若安全类型是 None 就不发 SecurityResult，
        // 但 TigerVNC / 部分 RealVNC 版本照发不误（4 字节 0）。这里靠"尺寸为 0"
        // 识别这种情况，多读一次即可，两种服务端都能连。
        if width == 0 || height == 0 {
            width = stream.read_u16().await?;
            height = stream.read_u16().await?;
        }
        let mut pf_buf = [0u8; 16];
        stream.read_exact(&mut pf_buf).await?;
        let pf = PixelFormat::from_bytes(&pf_buf);
        let name_len = stream.read_u32().await? as usize;
        let mut name_buf = vec![0u8; name_len.min(4096)];
        stream.read_exact(&mut name_buf).await?;
        let name = String::from_utf8_lossy(&name_buf).to_string();

        if width == 0 || height == 0 {
            return Err(Error::Other("服务端上报的桌面尺寸是 0×0".into()));
        }

        let mut session = Self {
            stream,
            width,
            height,
            name,
            pf,
            fb: vec![0u8; width as usize * height as usize * 4],
            hex_last_bg: None,
            hex_last_fg: None,
            clipboard: None,
        };

        // 统一像素格式：让服务端直接给 32 位 RGBA 字节序，客户端不做逐像素转换
        session.set_pixel_format(PixelFormat::rgba32()).await?;
        session.pf = PixelFormat::rgba32();

        // 声明支持的编码：Raw / CopyRect / Hextile / DesktopSize
        session.set_encodings().await?;
        Ok(session)
    }

    async fn set_pixel_format(&mut self, pf: PixelFormat) -> Result<()> {
        let mut msg = Vec::with_capacity(20);
        msg.push(0); // SetPixelFormat
        msg.extend_from_slice(&[0, 0, 0]); // padding
        msg.extend_from_slice(&pf.to_bytes());
        self.stream.write_all(&msg).await?;
        Ok(())
    }

    async fn set_encodings(&mut self) -> Result<()> {
        // 数值越靠前越优先
        let encodings: [i32; 5] = [
            5,    // Hextile
            1,    // CopyRect
            0,    // Raw
            -223, // DesktopSize（分辨率变化时重开缓冲）
            -224, // LastRect
        ];
        let mut msg = Vec::new();
        msg.push(2); // SetEncodings
        msg.push(0);
        msg.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
        for e in encodings {
            msg.extend_from_slice(&e.to_be_bytes());
        }
        self.stream.write_all(&msg).await?;
        Ok(())
    }

    /// 请求一次更新。`incremental = false` 表示要全屏。
    pub async fn request_update(&mut self, incremental: bool) -> Result<Vec<DirtyRect>> {
        let mut msg = [0u8; 10];
        msg[0] = 3; // FramebufferUpdateRequest
        msg[1] = incremental as u8;
        // x, y = 0,0
        msg[6..8].copy_from_slice(&self.width.to_be_bytes());
        msg[8..10].copy_from_slice(&self.height.to_be_bytes());
        self.stream.write_all(&msg).await?;

        // 服务端可能先发 Bell / CutText 之类，要一直读到真正的 FramebufferUpdate
        loop {
            let ty = self.stream.read_u8().await?;
            match ty {
                // 注意：FramebufferUpdate 是 0，SetColourMapEntries 才是 1。
                // 这两个数字很容易记反（服务端→客户端方向），搞反会让整帧被当成调色板吃掉。
                0 => return self.read_framebuffer_update().await,
                1 => {
                    // SetColourMapEntries：只有 8 位色深的老服务端才会发，读掉忽略
                    let _ = self.stream.read_u8().await?;
                    let _ = self.stream.read_u16().await?;
                    let n = self.stream.read_u16().await? as usize;
                    let mut skip = vec![0u8; n * 6];
                    self.stream.read_exact(&mut skip).await?;
                }
                2 => {} // Bell
                3 => {
                    // ServerCutText：3 字节 padding + 4 字节长度 + Latin-1 文本。
                    // 文本存起来等上层取；超过 1MB 的当异常截断，避免被服务端撑爆内存。
                    let _ = self.stream.read_u8().await?;
                    let _ = self.stream.read_u8().await?;
                    let _ = self.stream.read_u8().await?;
                    let len = self.stream.read_u32().await? as usize;
                    let take = len.min(1 << 20);
                    let mut buf = vec![0u8; take];
                    self.stream.read_exact(&mut buf).await?;
                    if len > take {
                        // 多出来的字节必须读掉，否则后续消息会错位
                        let mut rest = vec![0u8; len - take];
                        self.stream.read_exact(&mut rest).await?;
                    }
                    self.clipboard = Some(buf.iter().map(|&b| b as char).collect());
                }
                other => {
                    return Err(Error::Other(format!(
                        "VNC 收到未知消息类型 {other}，连接可能已损坏"
                    )))
                }
            }
        }
    }

    async fn read_framebuffer_update(&mut self) -> Result<Vec<DirtyRect>> {
        let _padding = self.stream.read_u8().await?;
        let n = self.stream.read_u16().await?;
        let mut dirty = Vec::with_capacity(n as usize);

        for _ in 0..n {
            let x = self.stream.read_u16().await?;
            let y = self.stream.read_u16().await?;
            let w = self.stream.read_u16().await?;
            let h = self.stream.read_u16().await?;
            let enc = self.stream.read_i32().await?;
            if std::env::var("VNC_DEBUG").is_ok() {
                eprintln!("[vnc] rect x={x} y={y} w={w} h={h} enc={enc}");
            }

            match enc {
                0 => self.read_raw(x, y, w, h).await?,
                1 => {
                    // CopyRect：从已有画面里搬一块（滚动时服务端常用）
                    let sx = self.stream.read_u16().await?;
                    let sy = self.stream.read_u16().await?;
                    self.blit(sx, sy, x, y, w, h);
                }
                5 => self.read_hextile(x, y, w, h).await?,
                -223 => {
                    // DesktopSize：尺寸变了，重开缓冲
                    self.resize(w, h);
                    continue;
                }
                -224 => break, // LastRect
                other => {
                    return Err(Error::Other(format!(
                        "VNC 服务端用了未支持的编码 {other}；请把服务端编码改成 Raw/Hextile"
                    )))
                }
            }

            dirty.push(DirtyRect { x, y, w, h });
        }

        Ok(dirty)
    }

    async fn read_raw(&mut self, x: u16, y: u16, w: u16, h: u16) -> Result<()> {
        let bpp = self.pf.bytes_per_pixel();
        let mut row = vec![0u8; w as usize * bpp];
        for dy in 0..h as usize {
            self.stream.read_exact(&mut row).await?;
            self.blit_row(x, y as usize + dy, w, &row);
        }
        Ok(())
    }

    /// Hextile：16×16 的瓦片，每个瓦片自带子编码。比 Raw 省 50%~80% 带宽。
    async fn read_hextile(&mut self, x: u16, y: u16, w: u16, h: u16) -> Result<()> {
        let bpp = self.pf.bytes_per_pixel();
        let mut ty = 0u16;
        while ty < h {
            let th = 16.min(h - ty);
            let mut tx = 0u16;
            while tx < w {
                let tw = 16.min(w - tx);
                let sub = self.stream.read_u8().await?;

                if sub & 0x01 != 0 {
                    // Raw 瓦片
                    let mut data = vec![0u8; tw as usize * th as usize * bpp];
                    self.stream.read_exact(&mut data).await?;
                    for r in 0..th as usize {
                        self.blit_row(
                            x + tx,
                            (y + ty) as usize + r,
                            tw,
                            &data[r * tw as usize * bpp..],
                        );
                    }
                    self.hex_last_bg = None;
                    self.hex_last_fg = None;
                } else {
                    let mut bg = self.hex_last_bg;
                    let mut fg = self.hex_last_fg;

                    if sub & 0x02 != 0 {
                        let mut px = vec![0u8; bpp];
                        self.stream.read_exact(&mut px).await?;
                        bg = Some(self.pf.decode(&px));
                    }
                    if sub & 0x04 != 0 {
                        let mut px = vec![0u8; bpp];
                        self.stream.read_exact(&mut px).await?;
                        fg = Some(self.pf.decode(&px));
                    }

                    // 先用背景色铺满整个瓦片
                    if let Some(c) = bg {
                        self.fill_rect(x + tx, y + ty, tw, th, c);
                    }
                    self.hex_last_bg = bg;
                    self.hex_last_fg = fg;

                    if sub & 0x08 != 0 {
                        let n = self.stream.read_u8().await?;
                        let coloured = sub & 0x10 != 0;
                        for _ in 0..n {
                            let color = if coloured {
                                let mut px = vec![0u8; bpp];
                                self.stream.read_exact(&mut px).await?;
                                self.pf.decode(&px)
                            } else {
                                fg.unwrap_or([0, 0, 0, 255])
                            };
                            let pos = self.stream.read_u8().await?;
                            let dim = self.stream.read_u8().await?;
                            let sx = (pos >> 4) as u16;
                            let sy = (pos & 0x0f) as u16;
                            let sw = ((dim >> 4) as u16) + 1;
                            let sh = ((dim & 0x0f) as u16) + 1;
                            // 子矩形不能越出瓦片边界，越界的服务端有（编码器 bug），裁掉
                            let sw = sw.min(tw.saturating_sub(sx));
                            let sh = sh.min(th.saturating_sub(sy));
                            if sw > 0 && sh > 0 {
                                self.fill_rect(x + tx + sx, y + ty + sy, sw, sh, color);
                            }
                        }
                    }
                }
                tx += 16;
            }
            ty += 16;
        }
        Ok(())
    }

    /// 把一块已有画面搬到新位置（CopyRect）。
    ///
    /// 用临时缓冲：源和目标重叠时直接逐行拷会污染数据。
    fn blit(&mut self, sx: u16, sy: u16, dx: u16, dy: u16, w: u16, h: u16) {
        let stride = self.width as usize * 4;
        let row_bytes = w as usize * 4;
        let mut tmp = Vec::with_capacity(row_bytes * h as usize);
        for row in 0..h as usize {
            let sy = sy as usize + row;
            if sy >= self.height as usize {
                break;
            }
            let off = sy * stride + sx as usize * 4;
            let end = (off + row_bytes).min(self.fb.len());
            tmp.extend_from_slice(&self.fb[off..end]);
        }
        for row in 0..h as usize {
            let dyy = dy as usize + row;
            if dyy >= self.height as usize {
                break;
            }
            let off = dyy * stride + dx as usize * 4;
            let src = row * row_bytes;
            let end = (off + row_bytes).min(self.fb.len());
            let n = end - off;
            if n > 0 && src + n <= tmp.len() {
                self.fb[off..end].copy_from_slice(&tmp[src..src + n]);
            }
        }
    }

    fn blit_row(&mut self, x: u16, y: usize, w: u16, row: &[u8]) {
        if y >= self.height as usize {
            return;
        }
        let stride = self.width as usize * 4;
        let bpp = self.pf.bytes_per_pixel();
        let x = x as usize;
        let w = (w as usize).min(self.width as usize - x.min(self.width as usize));
        if w == 0 {
            return;
        }
        let base = y * stride + x * 4;

        // 快路径：32 位 RGBA 直接整行 memcpy
        if bpp == 4 && self.pf.red_shift == 16 && !self.pf.big_endian && self.pf.red_max == 255 {
            self.fb[base..base + w * 4].copy_from_slice(&row[..w * 4]);
            return;
        }

        for i in 0..w {
            let px = self.pf.decode(&row[i * bpp..]);
            let o = base + i * 4;
            self.fb[o..o + 4].copy_from_slice(&px);
        }
    }

    fn fill_rect(&mut self, x: u16, y: u16, w: u16, h: u16, color: [u8; 4]) {
        let stride = self.width as usize * 4;
        for row in 0..h as usize {
            let yy = y as usize + row;
            if yy >= self.height as usize {
                break;
            }
            let start = yy * stride + x as usize * 4;
            let end = (start + w as usize * 4).min(self.fb.len());
            if start >= end {
                continue;
            }
            for px in self.fb[start..end].chunks_mut(4) {
                px.copy_from_slice(&color);
            }
        }
    }

    fn resize(&mut self, w: u16, h: u16) {
        if w == 0 || h == 0 {
            return;
        }
        self.width = w;
        self.height = h;
        self.fb = vec![0u8; w as usize * h as usize * 4];
    }

    // ---------------------------------------------------------------- 输入事件

    pub async fn key_event(&mut self, down: bool, keysym: u32) -> Result<()> {
        let mut msg = [0u8; 8];
        msg[0] = 4;
        msg[1] = down as u8;
        msg[4..8].copy_from_slice(&keysym.to_be_bytes());
        self.stream.write_all(&msg).await?;
        Ok(())
    }

    pub async fn pointer_event(&mut self, mask: u8, x: u16, y: u16) -> Result<()> {
        let mut msg = [0u8; 6];
        msg[0] = 5;
        msg[1] = mask;
        msg[2..4].copy_from_slice(&x.to_be_bytes());
        msg[4..6].copy_from_slice(&y.to_be_bytes());
        self.stream.write_all(&msg).await?;
        Ok(())
    }

    /// 取走服务端最近一次发来的剪贴板文本（取过就清空，避免重复覆盖本地剪贴板）。
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard.take()
    }

    /// 把本地剪贴板推给远端（ClientCutText）。
    ///
    /// 协议规定文本是 Latin-1，超出 0xFF 的字符会被替换成 `?`：
    /// 中文在 VNC 剪贴板里本来就传不了，这是协议限制不是我们的 bug。
    pub async fn send_cut_text(&mut self, text: &str) -> Result<()> {
        let msg = cut_text_message(&latin1_bytes(text));
        self.stream.write_all(&msg).await?;
        Ok(())
    }

    /// 让服务端把剪贴板内容发过来（键盘复制粘贴用）。
    ///
    /// RFB 的 ClientCutText 头固定 8 字节：`type(1) + pad(3) + length(4)`。
    /// 这里不是"只要 type 就行"——`request_cut_text` 曾经只发 4 字节，
    /// 服务端会把下一条消息的前 4 字节当成 length，整个流从此错位。
    /// 请求"让对端发剪贴板"就是发一个长度为 0 的 ClientCutText。
    pub async fn request_cut_text(&mut self) -> Result<()> {
        let msg = cut_text_message(&[]);
        self.stream.write_all(&msg).await?;
        Ok(())
    }

    pub async fn close(mut self) {
        let _ = self.stream.shutdown().await;
    }

    /// 不消耗自身上关闭连接。
    ///
    /// 桌面端把会话放进 `Arc<Mutex<_>>` 里共享，拿不到所有权，
    /// 但又需要在关标签页时主动断开——留这一个借用版本。
    pub async fn shutdown(&mut self) {
        let _ = self.stream.shutdown().await;
    }

    /// 把当前帧缓冲编码成 PNG。
    ///
    /// 桌面端每帧都要把它推过 Tauri 的 IPC 边界，直接传 `width*height*4` 的
    /// RGBA 会有 3MB 上下，PNG 能把静止画面压到几十 KB。解码成本在浏览器侧，
    /// 用 `createImageBitmap` 几乎零开销。
    pub fn encode_png(&self) -> Result<Vec<u8>> {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, self.width as u32, self.height as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc
                .write_header()
                .map_err(|e| Error::Other(format!("PNG 编码失败：{e}")))?;
            writer
                .write_image_data(&self.fb)
                .map_err(|e| Error::Other(format!("PNG 编码失败：{e}")))?;
        }
        Ok(buf)
    }
}

/// 编码一条 ClientCutText：`type(1)=6 + pad(3) + length(4, BE) + text`。
///
/// 文本按协议是 Latin-1；调用方传入已转换的字节。抽出来是为了让
/// "请求剪贴板"（空文本）和"发送剪贴板"共用同一份头格式，并可直接单测字节序列。
fn cut_text_message(bytes: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(8 + bytes.len());
    msg.push(6u8); // ClientCutText
    msg.extend_from_slice(&[0, 0, 0]);
    msg.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    msg.extend_from_slice(bytes);
    msg
}

/// VNC 认证：DES-ECB 加密 16 字节挑战，密钥是密码（每字节 bit-reverse）。
///
/// 这是 RFB 协议里最反直觉的一处：密码要**先反转每个字节的位序**再当 DES 密钥，
/// 而且密码超过 8 字节会被截断。照抄规范就对了，别自己改。
fn vnc_auth(password: &str, challenge: &[u8; 16]) -> [u8; 16] {
    let mut key = [0u8; 8];
    for (i, b) in password.as_bytes().iter().take(8).enumerate() {
        key[i] = b.reverse_bits();
    }
    let cipher = Des::new_from_slice(&key).expect("DES 密钥长度固定为 8");
    let mut out = [0u8; 16];
    out.copy_from_slice(challenge);
    for block in out.chunks_mut(8) {
        let mut b = [0u8; 8];
        b.copy_from_slice(block);
        let mut ga = des::cipher::generic_array::GenericArray::from(b);
        cipher.encrypt_block(&mut ga);
        block.copy_from_slice(&ga);
    }
    out
}

/// 读一段以 u32 长度前缀的原因字符串（协议里多处用到）。
async fn read_reason(stream: &mut TcpStream) -> String {
    let Ok(len) = stream.read_u32().await else {
        return "（服务端没有给出原因）".into();
    };
    let mut buf = vec![0u8; (len as usize).min(4096)];
    if stream.read_exact(&mut buf).await.is_err() {
        return "（读取原因失败）".into();
    }
    String::from_utf8_lossy(&buf).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_decode_rgb565() {
        let pf = PixelFormat {
            bpp: 16,
            depth: 16,
            big_endian: true,
            true_color: true,
            red_max: 31,
            green_max: 63,
            blue_max: 31,
            red_shift: 11,
            green_shift: 5,
            blue_shift: 0,
        };
        // 0xF800 = 纯红
        let px = pf.decode(&[0xF8, 0x00]);
        assert_eq!(&px[..3], &[255, 0, 0]);
    }

    #[test]
    fn pixel_decode_32bit_little_endian() {
        let pf = PixelFormat::rgba32();
        // 小端 32 位，值 0x0000FF = 蓝
        let px = pf.decode(&[0xFF, 0x00, 0x00, 0x00]);
        assert_eq!(&px[..3], &[0, 0, 255]);
        assert_eq!(px[3], 255);
    }

    #[test]
    fn vnc_auth_is_deterministic() {
        // 同样的密码 + 挑战必须得到同样的响应，否则认证永远失败
        let ch = [0x11u8; 16];
        assert_eq!(vnc_auth("secret", &ch), vnc_auth("secret", &ch));
        assert_ne!(vnc_auth("secret", &ch), vnc_auth("other", &ch));
    }

    #[test]
    fn vnc_auth_truncates_long_password() {
        // RFB 只取前 8 字节，第 9 位以后必须没有影响
        let ch = [0x22u8; 16];
        assert_eq!(vnc_auth("12345678aaaa", &ch), vnc_auth("12345678bbbb", &ch));
    }

    #[test]
    fn request_cut_text_is_a_full_eight_byte_client_cut_text() {
        // RFB ClientCutText：type(6) + 3 字节 pad + 4 字节大端 length(=0)。
        // 少写 length 时服务端会把下一条消息的头当长度，流从此错位。
        assert_eq!(cut_text_message(&[]), [6, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn cut_text_message_frames_latin1_payload() {
        let msg = cut_text_message(b"hi");
        assert_eq!(msg.len(), 10);
        assert_eq!(&msg[..4], &[6, 0, 0, 0]);
        assert_eq!(&msg[4..8], &2u32.to_be_bytes());
        assert_eq!(&msg[8..], b"hi");
    }
}

#[cfg(test)]
mod latin1_tests {
    use super::latin1_bytes;

    #[test]
    fn ascii_passes_through() {
        assert_eq!(latin1_bytes("hello"), b"hello".to_vec());
    }

    #[test]
    fn latin1_high_bytes_kept() {
        // é = U+00E9，正好落在 Latin-1 范围内
        assert_eq!(latin1_bytes("café"), vec![b'c', b'a', b'f', 0xE9]);
    }

    #[test]
    fn cjk_becomes_question_mark() {
        // 中文超出 Latin-1，按协议只能变成 '?'
        assert_eq!(latin1_bytes("中文"), b"??".to_vec());
    }

    #[test]
    fn length_is_capped() {
        let big = "a".repeat(1 << 21);
        assert_eq!(latin1_bytes(&big).len(), 1 << 20);
    }
}
