//! VNC（RFB 协议）客户端。
//!
//! 为什么自己写而不是找个库：Rust 生态里的 rfb 实现要么只做了一半、要么停在
//! RFB 3.3，用第三方反而要绕它的坑。协议本身不难，核心就三件事：
//!
//! 1. 握手 + 认证（None / VNC Auth）
//! 2. 请求帧更新，把服务端推过来的矩形解码成 RGBA
//! 3. 把键盘鼠标事件编码回去
//!
//! 支持的编码：Raw、CopyRect、Hextile、ZRLE、Tight（含 TightPNG）。ZRLE/Tight 使用会话级 zlib 流，
//! 对带宽更友好；Tight 的 JPEG 压缩分支暂不支持（客户端不声明 JPEG 质量，
//! 合规服务端不会发送 JPEG 矩形）。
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

/// ZRLE/TRLE 的 CPIXEL 长度与对齐方式：32 位真彩色、深度 ≤24 且 RGB 位全部落在低 24 位
/// 或高 24 位时使用 3 字节压缩像素，否则与普通 PIXEL 相同。返回 (字节数, 是否取高 24 位)。
fn cpixel_kind(pf: &PixelFormat) -> (usize, bool) {
    if pf.true_color && pf.bpp == 32 && pf.depth <= 24 {
        let bits = |shift: u8, max: u16| -> (u8, u8) {
            let width = 16 - max.leading_zeros() as u8;
            (shift, shift.saturating_add(width))
        };
        let fields = [
            bits(pf.red_shift, pf.red_max),
            bits(pf.green_shift, pf.green_max),
            bits(pf.blue_shift, pf.blue_max),
        ];
        let low = fields.iter().all(|&(_, hi)| hi <= 24);
        let high = fields.iter().all(|&(lo, _)| lo >= 8);
        if low || high {
            // 两边都满足（RGB 位恰好落在中间 16 位）时按低 3 字节处理
            return (3, high && !low);
        }
    }
    (pf.bytes_per_pixel(), false)
}

/// 把一个 CPIXEL（3 或 4 字节）转换成 RGBA。
fn decode_cpixel(pf: &PixelFormat, bytes: &[u8]) -> [u8; 4] {
    let (cpb, high) = cpixel_kind(pf);
    if cpb == pf.bytes_per_pixel() {
        return pf.decode(bytes);
    }
    // 还原成 32 位像素值：3 字节是高 24 位还是低 24 位由布局决定
    let b = [bytes[0] as u32, bytes[1] as u32, bytes[2] as u32];
    let v = if high {
        if pf.big_endian {
            (b[0] << 24) | (b[1] << 16) | (b[2] << 8)
        } else {
            (b[0] << 8) | (b[1] << 16) | (b[2] << 24)
        }
    } else if pf.big_endian {
        (b[0] << 16) | (b[1] << 8) | b[2]
    } else {
        b[0] | (b[1] << 8) | (b[2] << 16)
    };
    let chan = |shift: u8, max: u16| -> u8 {
        if max == 0 {
            return 0;
        }
        let raw = (v >> shift) & max as u32;
        ((raw * 255 + max as u32 / 2) / max as u32) as u8
    };
    [
        chan(pf.red_shift, pf.red_max),
        chan(pf.green_shift, pf.green_max),
        chan(pf.blue_shift, pf.blue_max),
        255,
    ]
}

/// 向会话级 zlib 解码器写入一个 ZRLE 压缩块，并取回本次解出的字节。
fn inflate_zrle(
    decoder: &mut flate2::write::ZlibDecoder<Vec<u8>>,
    compressed: &[u8],
) -> Result<Vec<u8>> {
    use std::io::Write as _;
    decoder
        .write_all(compressed)
        .map_err(|e| Error::Other(format!("VNC ZRLE 解压失败：{e}")))?;
    decoder
        .flush()
        .map_err(|e| Error::Other(format!("VNC ZRLE 解压失败：{e}")))?;
    Ok(std::mem::take(decoder.get_mut()))
}

struct ZrleReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ZrleReader<'a> {
    fn u8(&mut self) -> Result<u8> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| Error::Other("VNC ZRLE 数据不完整".into()))?;
        self.pos += 1;
        Ok(b)
    }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| Error::Other("VNC ZRLE 数据越界".into()))?;
        if end > self.data.len() {
            return Err(Error::Other("VNC ZRLE 数据不完整".into()));
        }
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_zrle_into(
    pf: &PixelFormat,
    fb: &mut [u8],
    fb_w: u16,
    fb_h: u16,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    data: &[u8],
) -> Result<()> {
    let cpb = cpixel_kind(pf).0;
    let mut rd = ZrleReader { data, pos: 0 };
    let set_px = |fb: &mut [u8], px: usize, py: usize, color: [u8; 4]| {
        if px < fb_w as usize && py < fb_h as usize {
            let o = (py * fb_w as usize + px) * 4;
            if o + 4 <= fb.len() {
                fb[o..o + 4].copy_from_slice(&color);
            }
        }
    };
    let tile_color = |pf: &PixelFormat, rd: &mut ZrleReader| -> Result<[u8; 4]> {
        let b = rd.bytes(cpb)?;
        Ok(decode_cpixel(pf, b))
    };

    let mut ty = 0u16;
    while ty < h {
        let th = 64.min(h - ty);
        let mut tx = 0u16;
        while tx < w {
            let tw = 64.min(w - tx);
            let tile_w = tw as usize;
            let tile_h = th as usize;
            let tile_px = tile_w * tile_h;
            let sub = rd.u8()?;
            let ox = (x + tx) as usize;
            let oy = (y + ty) as usize;

            match sub {
                0 => {
                    // Raw：逐行读 CPIXEL（无需按行补齐）
                    for row in 0..tile_h {
                        for col in 0..tile_w {
                            let color = tile_color(pf, &mut rd)?;
                            set_px(fb, ox + col, oy + row, color);
                        }
                    }
                }
                1 => {
                    let color = tile_color(pf, &mut rd)?;
                    for row in 0..tile_h {
                        for col in 0..tile_w {
                            set_px(fb, ox + col, oy + row, color);
                        }
                    }
                }
                2..=16 => {
                    let n = sub as usize;
                    let mut palette = Vec::with_capacity(n);
                    for _ in 0..n {
                        palette.push(tile_color(pf, &mut rd)?);
                    }
                    let bpp = if n == 2 {
                        1
                    } else if n <= 4 {
                        2
                    } else {
                        4
                    };
                    let row_bytes = (tile_w * bpp).div_ceil(8);
                    for row in 0..tile_h {
                        let packed = rd.bytes(row_bytes)?;
                        for col in 0..tile_w {
                            let bit = col * bpp;
                            let byte = packed[bit / 8];
                            let shift = 8 - bpp - (bit % 8);
                            let idx = ((byte >> shift) & ((1u8 << bpp) - 1)) as usize;
                            let color = palette
                                .get(idx)
                                .ok_or_else(|| Error::Other("VNC ZRLE 调色板索引越界".into()))?;
                            set_px(fb, ox + col, oy + row, *color);
                        }
                    }
                }
                128 => {
                    // 纯 RLE：像素 + 长度（255 表示继续累加，最终长度 = 累加和 + 1）
                    let mut placed = 0usize;
                    while placed < tile_px {
                        let color = tile_color(pf, &mut rd)?;
                        let mut len_minus_one = 0usize;
                        loop {
                            let b = rd.u8()?;
                            len_minus_one += b as usize;
                            if b != 255 {
                                break;
                            }
                        }
                        let run = (len_minus_one + 1).min(tile_px - placed);
                        for _ in 0..run {
                            let col = placed % tile_w;
                            let row = placed / tile_w;
                            set_px(fb, ox + col, oy + row, color);
                            placed += 1;
                        }
                    }
                }
                130..=255 => {
                    // 调色板 RLE：调色板大小 sub-128；索引字节最高位为 1 表示带长度
                    let n = (sub - 128) as usize;
                    let mut palette = Vec::with_capacity(n);
                    for _ in 0..n {
                        palette.push(tile_color(pf, &mut rd)?);
                    }
                    let mut placed = 0usize;
                    while placed < tile_px {
                        let first = rd.u8()?;
                        let (idx, run) = if first & 0x80 != 0 {
                            let idx = (first & 0x7f) as usize;
                            let mut len_minus_one = 0usize;
                            loop {
                                let b = rd.u8()?;
                                len_minus_one += b as usize;
                                if b != 255 {
                                    break;
                                }
                            }
                            (idx, len_minus_one + 1)
                        } else {
                            (first as usize, 1)
                        };
                        let color = *palette
                            .get(idx)
                            .ok_or_else(|| Error::Other("VNC ZRLE 调色板索引越界".into()))?;
                        let run = run.min(tile_px - placed);
                        for _ in 0..run {
                            let col = placed % tile_w;
                            let row = placed / tile_w;
                            set_px(fb, ox + col, oy + row, color);
                            placed += 1;
                        }
                    }
                }
                _ => {
                    return Err(Error::Other(format!("VNC ZRLE 不支持子编码 {sub}")));
                }
            }
            tx += 64;
        }
        ty += 64;
    }
    Ok(())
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

/// Tight 编码的 TPIXEL 字节数：32 位真彩色、depth=24 且 RGB 各 8 位时压缩成 3 字节 R,G,B。
fn tight_tpixel_len(pf: &PixelFormat) -> usize {
    if pf.true_color
        && pf.bpp == 32
        && pf.depth == 24
        && pf.red_max == 255
        && pf.green_max == 255
        && pf.blue_max == 255
    {
        3
    } else {
        pf.bytes_per_pixel()
    }
}

fn decode_tpixel(pf: &PixelFormat, bytes: &[u8]) -> [u8; 4] {
    if tight_tpixel_len(pf) == 3 && pf.bytes_per_pixel() == 4 {
        [bytes[0], bytes[1], bytes[2], 255]
    } else {
        pf.decode(bytes)
    }
}

/// Tight 的 1~3 字节紧凑长度：每字节 7 位小端分组，第三字节用满 8 位。
#[cfg_attr(not(test), allow(dead_code))]
fn tight_compact_len(data: &[u8], pos: &mut usize) -> Result<usize> {
    let b0 = *data
        .get(*pos)
        .ok_or_else(|| Error::Other("VNC Tight 数据不完整".into()))?;
    *pos += 1;
    if b0 & 0x80 == 0 {
        return Ok(b0 as usize);
    }
    let b1 = *data
        .get(*pos)
        .ok_or_else(|| Error::Other("VNC Tight 数据不完整".into()))?;
    *pos += 1;
    if b1 & 0x80 == 0 {
        return Ok(((b0 & 0x7f) as usize) | (((b1 & 0x7f) as usize) << 7));
    }
    let b2 = *data
        .get(*pos)
        .ok_or_else(|| Error::Other("VNC Tight 数据不完整".into()))?;
    *pos += 1;
    Ok(((b0 & 0x7f) as usize) | (((b1 & 0x7f) as usize) << 7) | ((b2 as usize) << 14))
}

/// 向 Tight 的某个会话级 zlib 流写入一块数据并取出本次解出的字节。
fn inflate_tight(
    decoder: &mut flate2::write::ZlibDecoder<Vec<u8>>,
    compressed: &[u8],
) -> Result<Vec<u8>> {
    use std::io::Write as _;
    decoder
        .write_all(compressed)
        .map_err(|e| Error::Other(format!("VNC Tight 解压失败：{e}")))?;
    decoder
        .flush()
        .map_err(|e| Error::Other(format!("VNC Tight 解压失败：{e}")))?;
    Ok(std::mem::take(decoder.get_mut()))
}

/// 就地还原 Tight 渐变过滤器：逐分量用左侧+上方-左上预测，差值按 MAX+1 回绕。
fn tight_reconstruct_gradient(data: &mut [u8], w: usize, h: usize, tpx: usize) -> Result<()> {
    if tpx != 3 {
        return Err(Error::Other(
            "VNC Tight 渐变过滤器目前只支持 32 位 RGB 真彩色（3 字节 TPIXEL）".into(),
        ));
    }
    let row_len = w * tpx;
    if data.len() < row_len * h {
        return Err(Error::Other("VNC Tight 渐变数据不完整".into()));
    }
    for r in 0..h {
        for c in 0..w {
            for k in 0..tpx {
                let idx = r * row_len + c * tpx + k;
                let up = if r > 0 {
                    data[(r - 1) * row_len + c * tpx + k] as i32
                } else {
                    0
                };
                let left = if c > 0 {
                    data[r * row_len + (c - 1) * tpx + k] as i32
                } else {
                    0
                };
                let up_left = if r > 0 && c > 0 {
                    data[(r - 1) * row_len + (c - 1) * tpx + k] as i32
                } else {
                    0
                };
                let mut pred = up + left - up_left;
                pred = pred.clamp(0, 255);
                let delta = data[idx] as i32;
                data[idx] = ((pred + delta) & 0xff) as u8;
            }
        }
    }
    Ok(())
}

/// 解 TightPNG 压缩块：PNG 的宽高必须与服务端矩形一致，统一输出 RGBA8。
fn decode_tight_png(data: &[u8], w: u16, h: u16) -> Result<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| Error::Other(format!("VNC TightPNG 头解析失败：{e}")))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| Error::Other(format!("VNC TightPNG 解码失败：{e}")))?;
    if info.width != w as u32 || info.height != h as u32 {
        return Err(Error::Other(format!(
            "VNC TightPNG 尺寸不匹配：期望 {w}×{h}，实际 {}×{}",
            info.width, info.height
        )));
    }
    let bytes = &buf[..info.buffer_size()];
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    match info.color_type {
        png::ColorType::Rgba => out.extend_from_slice(bytes),
        png::ColorType::Rgb => {
            for px in bytes.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::Grayscale => {
            for &v in bytes {
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in bytes.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        other => {
            return Err(Error::Other(format!(
                "VNC TightPNG 使用了不支持的 PNG 颜色类型 {other:?}"
            )))
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn blit_rgba(fb: &mut [u8], fb_w: u16, fb_h: u16, x: u16, y: u16, w: u16, h: u16, rgba: &[u8]) {
    let stride = fb_w as usize * 4;
    for row in 0..h as usize {
        let yy = y as usize + row;
        if yy >= fb_h as usize {
            continue;
        }
        let src_row = row * w as usize * 4;
        for col in 0..w as usize {
            let xx = x as usize + col;
            if xx >= fb_w as usize {
                continue;
            }
            let src = src_row + col * 4;
            if src + 4 > rgba.len() {
                return;
            }
            let o = yy * stride + xx * 4;
            fb[o..o + 4].copy_from_slice(&rgba[src..src + 4]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tight_blit_pixels(
    fb: &mut [u8],
    fb_w: u16,
    fb_h: u16,
    pf: &PixelFormat,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    tpxels: &[u8],
) {
    let tpx = tight_tpixel_len(pf);
    let stride = fb_w as usize * 4;
    for row in 0..h as usize {
        let yy = y as usize + row;
        if yy >= fb_h as usize {
            continue;
        }
        for col in 0..w as usize {
            let xx = x as usize + col;
            if xx >= fb_w as usize {
                continue;
            }
            let src = (row * w as usize + col) * tpx;
            if src + tpx > tpxels.len() {
                return;
            }
            let px = decode_tpixel(pf, &tpxels[src..src + tpx]);
            let o = yy * stride + xx * 4;
            fb[o..o + 4].copy_from_slice(&px);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tight_blit_palette(
    fb: &mut [u8],
    fb_w: u16,
    fb_h: u16,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    palette: &[[u8; 4]],
    bits: u8,
    indices: &[u8],
) -> Result<()> {
    let row_bytes = if bits == 1 {
        (w as usize).div_ceil(8)
    } else {
        w as usize
    };
    for row in 0..h as usize {
        let yy = y as usize + row;
        if yy >= fb_h as usize {
            continue;
        }
        let row_start = row * row_bytes;
        for col in 0..w as usize {
            let xx = x as usize + col;
            if xx >= fb_w as usize {
                continue;
            }
            let idx = if bits == 1 {
                let byte = *indices
                    .get(row_start + col / 8)
                    .ok_or_else(|| Error::Other("VNC Tight 调色板数据不完整".into()))?;
                ((byte >> (7 - (col % 8))) & 1) as usize
            } else {
                *indices
                    .get(row_start + col)
                    .ok_or_else(|| Error::Other("VNC Tight 调色板数据不完整".into()))?
                    as usize
            };
            let color = *palette
                .get(idx)
                .ok_or_else(|| Error::Other("VNC Tight 调色板索引越界".into()))?;
            let o = yy * fb_w as usize * 4 + xx * 4;
            fb[o..o + 4].copy_from_slice(&color);
        }
    }
    Ok(())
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
    /// ZRLE：整个连接共用一个 zlib 解压流（服务端在每个矩形结束后 flush，不重置流）
    zrle: flate2::write::ZlibDecoder<Vec<u8>>,
    /// Tight：整个连接共用 4 个独立的 zlib 流，压缩控制字节 bit0..3 可重置对应流
    tight_streams: [flate2::write::ZlibDecoder<Vec<u8>>; 4],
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
            zrle: flate2::write::ZlibDecoder::new(Vec::new()),
            tight_streams: std::array::from_fn(|_| flate2::write::ZlibDecoder::new(Vec::new())),
            clipboard: None,
        };

        // 统一像素格式：让服务端直接给 32 位 RGBA 字节序，客户端不做逐像素转换
        session.set_pixel_format(PixelFormat::rgba32()).await?;
        session.pf = PixelFormat::rgba32();

        // 声明支持的编码：Tight / ZRLE / Hextile / CopyRect / Raw / DesktopSize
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
        let encodings: [i32; 8] = [
            7,    // Tight（4 个会话级 zlib 流 + Copy/Palette/Gradient 过滤；不含 JPEG）
            -260, // TightPNG：允许服务端在 Tight 矩形里用 PNG 压缩块
            16,   // ZRLE（会话级 zlib 流 + 瓦片调色/RLE 压缩）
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
                16 => self.read_zrle(x, y, w, h).await?,
                7 | -260 => self.read_tight(x, y, w, h).await?,
                -223 => {
                    // DesktopSize：尺寸变了，重开缓冲
                    self.resize(w, h);
                    continue;
                }
                -224 => break, // LastRect
                other => {
                    return Err(Error::Other(format!(
                    "VNC 服务端用了未支持的编码 {other}；请把服务端编码改成 Raw/Hextile/ZRLE/Tight"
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

    /// ZRLE：16 字节长度前缀 + 会话级 zlib 流，解压后是 64×64 瓦片。
    /// 瓦片编码与 TRLE 相同（Raw / 纯色 / 调色板 / 纯 RLE / 调色板 RLE），
    /// 但不允许复用上一个瓦片的调色板（子编码 127/129 在 ZRLE 中非法）。
    async fn read_zrle(&mut self, x: u16, y: u16, w: u16, h: u16) -> Result<()> {
        let len = self.stream.read_u32().await? as usize;
        if len > 64 * 1024 * 1024 {
            return Err(Error::Other(format!(
                "VNC ZRLE 压缩块异常过大（{len} 字节）"
            )));
        }
        let mut compressed = vec![0u8; len];
        self.stream.read_exact(&mut compressed).await?;
        // 解码器保留 zlib 状态供下一个 ZRLE 矩形继续使用
        let data = inflate_zrle(&mut self.zrle, &compressed)?;
        decode_zrle_into(
            &self.pf,
            &mut self.fb,
            self.width,
            self.height,
            x,
            y,
            w,
            h,
            &data,
        )
    }

    /// Tight：每个矩形开头一个压缩控制字节。
    /// - bit0..3：重置对应的会话级 zlib 流（Fill/JPEG 也要处理重置）
    /// - bit7=0：基础压缩，bit5..4 选流号，bit6 表示是否读取过滤类型字节
    /// - bit7=1：高半字节 0x8=Fill，0x9=JPEG（暂不支持），0xA/0xE=无 zlib 基础压缩
    async fn read_tight(&mut self, x: u16, y: u16, w: u16, h: u16) -> Result<()> {
        let ctl = self.stream.read_u8().await?;
        for (bit, dec) in self.tight_streams.iter_mut().enumerate() {
            if ctl & (1 << bit) != 0 {
                *dec = flate2::write::ZlibDecoder::new(Vec::new());
            }
        }
        if ctl & 0x80 != 0 {
            let kind = (ctl >> 4) & 0x07;
            let filter_flag = ctl & 0x40 != 0;
            match kind {
                0 => {
                    // FillCompression：一个 TPIXEL 填满整个矩形
                    let n = tight_tpixel_len(&self.pf);
                    let mut px = vec![0u8; n];
                    self.stream.read_exact(&mut px).await?;
                    let color = decode_tpixel(&self.pf, &px);
                    self.fill_rect(x, y, w, h, color);
                    Ok(())
                }
                1 => Err(Error::Other(
                    "VNC Tight 服务端发来了 JPEG 压缩画面，本客户端不支持 JPEG；请改用 ZRLE/Hextile"
                        .into(),
                )),
                2 => {
                    if filter_flag {
                        return Err(Error::Other(
                            "VNC TightPNG 压缩块不接受 Tight 过滤器".into(),
                        ));
                    }
                    self.read_tight_png(x, y, w, h).await
                }
                other => Err(Error::Other(format!(
                    "VNC Tight 压缩控制字节无效（{ctl:#04x}，kind={other}）"
                ))),
            }
        } else {
            let stream_id = ((ctl >> 4) & 0x03) as usize;
            let filter_flag = ctl & 0x40 != 0;
            self.read_tight_basic(x, y, w, h, stream_id, filter_flag, true)
                .await
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn read_tight_basic(
        &mut self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        stream_id: usize,
        filter_flag: bool,
        use_zlib: bool,
    ) -> Result<()> {
        if w > 2048 {
            return Err(Error::Other(format!("VNC Tight 矩形宽度超过 2048（{w}）")));
        }
        let filter = if filter_flag {
            self.stream.read_u8().await?
        } else {
            0
        };
        let tpx = tight_tpixel_len(&self.pf);
        match filter {
            0 => {
                let raw_size = w as usize * tpx * h as usize;
                let data = self
                    .read_tight_payload(raw_size, use_zlib, stream_id)
                    .await?;
                tight_blit_pixels(
                    &mut self.fb,
                    self.width,
                    self.height,
                    &self.pf,
                    x,
                    y,
                    w,
                    h,
                    &data,
                );
                Ok(())
            }
            1 => {
                let count = self.stream.read_u8().await? as usize + 1;
                let mut palette = Vec::with_capacity(count);
                for _ in 0..count {
                    let mut px = vec![0u8; tpx];
                    self.stream.read_exact(&mut px).await?;
                    palette.push(decode_tpixel(&self.pf, &px));
                }
                let bits = if count == 2 { 1u8 } else { 8u8 };
                let row_bytes = if bits == 1 {
                    (w as usize).div_ceil(8)
                } else {
                    w as usize
                };
                let raw_size = row_bytes * h as usize;
                let data = self
                    .read_tight_payload(raw_size, use_zlib, stream_id)
                    .await?;
                tight_blit_palette(
                    &mut self.fb,
                    self.width,
                    self.height,
                    x,
                    y,
                    w,
                    h,
                    &palette,
                    bits,
                    &data,
                )
            }
            2 => {
                if self.pf.bpp != 16 && self.pf.bpp != 32 {
                    return Err(Error::Other(
                        "VNC Tight 渐变过滤器只允许 16/32 位色深".into(),
                    ));
                }
                let row_size = w as usize * tpx;
                let raw_size = row_size * h as usize;
                let mut data = self
                    .read_tight_payload(raw_size, use_zlib, stream_id)
                    .await?;
                tight_reconstruct_gradient(&mut data, w as usize, h as usize, tpx)?;
                tight_blit_pixels(
                    &mut self.fb,
                    self.width,
                    self.height,
                    &self.pf,
                    x,
                    y,
                    w,
                    h,
                    &data,
                );
                Ok(())
            }
            other => Err(Error::Other(format!("VNC Tight 使用了未知过滤器 {other}"))),
        }
    }

    /// TightPNG 压缩块：紧凑长度 + 完整 PNG 字节，PNG 覆盖整个矩形。
    async fn read_tight_png(&mut self, x: u16, y: u16, w: u16, h: u16) -> Result<()> {
        let len = self.read_tight_len().await?;
        if len == 0 || len > 64 * 1024 * 1024 {
            return Err(Error::Other(format!(
                "VNC TightPNG 压缩块大小无效（{len} 字节）"
            )));
        }
        let mut data = vec![0u8; len];
        self.stream.read_exact(&mut data).await?;
        let rgba = decode_tight_png(&data, w, h)?;
        blit_rgba(&mut self.fb, self.width, self.height, x, y, w, h, &rgba);
        Ok(())
    }

    /// 读取 Tight 的紧凑长度（1~3 字节，每字节 7 位小端分组，第三字节用满 8 位）。
    async fn read_tight_len(&mut self) -> Result<usize> {
        let b0 = self.stream.read_u8().await?;
        if b0 & 0x80 == 0 {
            return Ok(b0 as usize);
        }
        let b1 = self.stream.read_u8().await?;
        if b1 & 0x80 == 0 {
            return Ok(((b0 & 0x7f) as usize) | (((b1 & 0x7f) as usize) << 7));
        }
        let b2 = self.stream.read_u8().await?;
        Ok(((b0 & 0x7f) as usize) | (((b1 & 0x7f) as usize) << 7) | ((b2 as usize) << 14))
    }

    /// 读取一块 Tight 基础压缩数据：过滤后原始大小 <12 时不压缩也不带长度；
    /// 否则先读紧凑长度，再读压缩块（无 zlib 模式则是原始过滤字节）。
    async fn read_tight_payload(
        &mut self,
        raw_size: usize,
        use_zlib: bool,
        stream_id: usize,
    ) -> Result<Vec<u8>> {
        if raw_size > 256 * 1024 * 1024 {
            return Err(Error::Other(format!(
                "VNC Tight 矩形异常过大（过滤后 {raw_size} 字节）"
            )));
        }
        if raw_size < 12 {
            let mut raw = vec![0u8; raw_size];
            self.stream.read_exact(&mut raw).await?;
            return Ok(raw);
        }
        let len = self.read_tight_len().await?;
        if len > 64 * 1024 * 1024 {
            return Err(Error::Other(format!(
                "VNC Tight 压缩块异常过大（{len} 字节）"
            )));
        }
        let mut compressed = vec![0u8; len];
        self.stream.read_exact(&mut compressed).await?;
        let data = if use_zlib {
            inflate_tight(&mut self.tight_streams[stream_id], &compressed)?
        } else {
            compressed
        };
        if data.len() < raw_size {
            return Err(Error::Other(format!(
                "VNC Tight 数据长度不足：需要 {raw_size} 字节，实际 {} 字节",
                data.len()
            )));
        }
        Ok(data[..raw_size].to_vec())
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

    #[test]
    fn zrle_solid_and_raw_tiles() {
        let pf = PixelFormat::rgba32();
        let mut fb = vec![0u8; 4 * 4 * 4];
        // 1×1 纯色瓦片（蓝）：sub=1 + CPIXEL(3 字节 little-endian: B,G,R)
        decode_zrle_into(&pf, &mut fb, 4, 4, 0, 0, 4, 4, &[1, 255, 0, 0]).unwrap();
        assert_eq!(&fb[0..4], &[0, 0, 255, 255]);
        // 2×1 raw 瓦片：红、绿
        decode_zrle_into(&pf, &mut fb, 4, 4, 1, 2, 2, 1, &[0, 0, 0, 255, 0, 255, 0]).unwrap();
        let o = (2 * 4 + 1) * 4;
        assert_eq!(&fb[o..o + 4], &[255, 0, 0, 255]);
        assert_eq!(&fb[o + 4..o + 8], &[0, 255, 0, 255]);
    }

    #[test]
    fn zrle_packed_palette_pads_rows() {
        let pf = PixelFormat::rgba32();
        let mut fb = [0u8; 4 * 2 * 4];
        // 3×2 瓦片，2 色调色板（红/绿），每行 3 bit + 补齐到 1 字节
        // 行1 索引 0,1,0 => 010_00000 = 0x40；行2 索引 1,1,0 => 110_00000 = 0xC0
        let data = [2, 0, 0, 255, 0, 255, 0, 0x40, 0xC0];
        decode_zrle_into(&pf, &mut fb, 4, 2, 0, 0, 3, 2, &data).unwrap();
        assert_eq!(&fb[0..4], &[255, 0, 0, 255]);
        assert_eq!(&fb[4..8], &[0, 255, 0, 255]);
        assert_eq!(&fb[8..12], &[255, 0, 0, 255]);
        let row2 = 4 * 4;
        assert_eq!(&fb[row2..row2 + 4], &[0, 255, 0, 255]);
        assert_eq!(&fb[row2 + 4..row2 + 8], &[0, 255, 0, 255]);
        assert_eq!(&fb[row2 + 8..row2 + 12], &[255, 0, 0, 255]);
    }

    #[test]
    fn zrle_plain_rle_and_palette_rle() {
        let pf = PixelFormat::rgba32();
        let mut fb = vec![0u8; 4 * 4 * 4];
        // 纯 RLE：红×3（长度 2），绿×1（长度 0）
        let data = [128, 0, 0, 255, 2, 0, 255, 0, 0];
        decode_zrle_into(&pf, &mut fb, 4, 4, 0, 0, 4, 1, &data).unwrap();
        assert_eq!(&fb[0..4], &[255, 0, 0, 255]);
        assert_eq!(&fb[8..12], &[255, 0, 0, 255]);
        assert_eq!(&fb[12..16], &[0, 255, 0, 255]);
        // 调色板 RLE（sub=130 → 2 色：红/蓝）：索引 0 带长度 2 => 红×3，再索引 1 => 蓝
        let data = [130, 0, 0, 255, 255, 0, 0, 128, 2, 1];
        let mut fb2 = vec![0u8; 4 * 4];
        decode_zrle_into(&pf, &mut fb2, 4, 1, 0, 0, 4, 1, &data).unwrap();
        assert_eq!(&fb2[0..4], &[255, 0, 0, 255]);
        assert_eq!(&fb2[8..12], &[255, 0, 0, 255]);
        assert_eq!(&fb2[12..16], &[0, 0, 255, 255]);
    }

    #[test]
    fn zrle_rejects_reused_palette_and_truncated_data() {
        let pf = PixelFormat::rgba32();
        let mut fb = vec![0u8; 4];
        assert!(decode_zrle_into(&pf, &mut fb, 1, 1, 0, 0, 1, 1, &[127]).is_err());
        assert!(decode_zrle_into(&pf, &mut fb, 1, 1, 0, 0, 1, 1, &[1, 1, 2]).is_err());
    }

    #[test]
    fn zrle_zlib_stream_continues_across_rectangles() {
        use std::io::Write as _;
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&[1, 0, 0, 255]).unwrap(); // 纯红 1×1
        enc.flush().unwrap();
        let first = std::mem::take(enc.get_mut());
        enc.write_all(&[1, 0, 255, 0]).unwrap(); // 纯绿 1×1
        enc.flush().unwrap();
        let second = std::mem::take(enc.get_mut());
        let mut dec = flate2::write::ZlibDecoder::new(Vec::new());
        let pf = PixelFormat::rgba32();
        let mut fb = vec![0u8; 4];
        let d1 = inflate_zrle(&mut dec, &first).unwrap();
        decode_zrle_into(&pf, &mut fb, 1, 1, 0, 0, 1, 1, &d1).unwrap();
        assert_eq!(&fb[0..4], &[255, 0, 0, 255]);
        let d2 = inflate_zrle(&mut dec, &second).unwrap();
        decode_zrle_into(&pf, &mut fb, 1, 1, 0, 0, 1, 1, &d2).unwrap();
        assert_eq!(&fb[0..4], &[0, 255, 0, 255]);
    }

    #[tokio::test]
    async fn tight_framed_rectangles_decode_over_stream() {
        use std::io::Write as _;
        use tokio::io::AsyncWriteExt as _;
        use tokio::net::TcpListener;

        fn compact(mut n: usize) -> Vec<u8> {
            let mut out = Vec::new();
            out.push((n & 0x7f) as u8);
            n >>= 7;
            if n > 0 {
                out[0] |= 0x80;
                out.push((n & 0x7f) as u8);
                n >>= 7;
                if n > 0 {
                    out[1] |= 0x80;
                    out.push((n & 0xff) as u8);
                }
            }
            out
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut wire = Vec::new();
        // 1) Fill 红色 4×1
        wire.extend_from_slice(&[0x80, 255, 0, 0]);
        // 2) CopyFilter 1×2，原始 6 字节（<12 不压缩）
        wire.push(0x00);
        wire.extend_from_slice(&[255, 0, 0, 0, 255, 0]);
        // 3) PaletteFilter 3×1，2 色（红/绿），索引 0,1,0 => 0x40
        wire.extend_from_slice(&[0x40, 1, 1]);
        wire.extend_from_slice(&[255, 0, 0, 0, 255, 0]);
        wire.push(0x40);
        // 4) Zlib CopyFilter 2×2（12 字节触发压缩），同一流连续两块
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        let rect1 = [255u8, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 0];
        enc.write_all(&rect1).unwrap();
        enc.flush().unwrap();
        let block = std::mem::take(enc.get_mut());
        wire.push(0x00);
        wire.extend_from_slice(&compact(block.len()));
        wire.extend_from_slice(&block);
        let rect2 = [0u8, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 255];
        enc.write_all(&rect2).unwrap();
        enc.flush().unwrap();
        let block2 = std::mem::take(enc.get_mut());
        wire.push(0x00);
        wire.extend_from_slice(&compact(block2.len()));
        wire.extend_from_slice(&block2);

        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            s.write_all(&wire).await.unwrap();
        });
        let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut session = VncSession {
            stream,
            width: 4,
            height: 4,
            name: String::new(),
            pf: PixelFormat::rgba32(),
            fb: vec![0u8; 4 * 4 * 4],
            hex_last_bg: None,
            hex_last_fg: None,
            zrle: flate2::write::ZlibDecoder::new(Vec::new()),
            tight_streams: std::array::from_fn(|_| flate2::write::ZlibDecoder::new(Vec::new())),
            clipboard: None,
        };
        session.read_tight(0, 0, 4, 1).await.unwrap();
        assert_eq!(&session.fb[0..4], &[255, 0, 0, 255]);
        assert_eq!(&session.fb[12..16], &[255, 0, 0, 255]);
        session.read_tight(0, 1, 1, 2).await.unwrap();
        let o = 4 * 4;
        assert_eq!(&session.fb[o..o + 4], &[255, 0, 0, 255]);
        assert_eq!(&session.fb[o + 16..o + 20], &[0, 255, 0, 255]);
        session.read_tight(0, 3, 3, 1).await.unwrap();
        let o = 3 * 4 * 4;
        assert_eq!(&session.fb[o..o + 4], &[255, 0, 0, 255]);
        assert_eq!(&session.fb[o + 4..o + 8], &[0, 255, 0, 255]);
        assert_eq!(&session.fb[o + 8..o + 12], &[255, 0, 0, 255]);
        session.read_tight(2, 0, 2, 2).await.unwrap();
        assert_eq!(&session.fb[2 * 4..2 * 4 + 4], &[255, 0, 0, 255]);
        assert_eq!(&session.fb[6 * 4..6 * 4 + 4], &[0, 255, 0, 255]);
        session.read_tight(2, 2, 2, 2).await.unwrap();
        assert_eq!(&session.fb[10 * 4..10 * 4 + 4], &[0, 0, 255, 255]);
        assert_eq!(&session.fb[15 * 4..15 * 4 + 4], &[0, 255, 255, 255]);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn tight_rejects_jpeg_and_bad_control() {
        use tokio::io::AsyncWriteExt as _;
        use tokio::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            s.write_all(&[0x90, 0xA0]).await.unwrap();
        });
        let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut session = VncSession {
            stream,
            width: 1,
            height: 1,
            name: String::new(),
            pf: PixelFormat::rgba32(),
            fb: vec![0u8; 4],
            hex_last_bg: None,
            hex_last_fg: None,
            zrle: flate2::write::ZlibDecoder::new(Vec::new()),
            tight_streams: std::array::from_fn(|_| flate2::write::ZlibDecoder::new(Vec::new())),
            clipboard: None,
        };
        assert!(session.read_tight(0, 0, 1, 1).await.is_err());
        // 控制字 0xF0 是未定义类型
        assert!(session.read_tight(0, 0, 1, 1).await.is_err());
        server.await.unwrap();
    }

    #[test]
    fn tight_png_decodes_rgb_and_rejects_mismatch() {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 2, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[255, 0, 0, 0, 255, 0]).unwrap();
        }
        let rgba = decode_tight_png(&buf, 2, 1).unwrap();
        assert_eq!(rgba, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        assert!(decode_tight_png(&buf, 1, 1).is_err());

        let mut fb = vec![0u8; 4 * 2 * 4];
        blit_rgba(&mut fb, 4, 2, 1, 0, 2, 1, &rgba);
        assert_eq!(&fb[4..12], &[255, 0, 0, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn tight_compact_lengths_decode() {
        let mut pos = 0;
        assert_eq!(tight_compact_len(&[0x05], &mut pos).unwrap(), 5);
        let mut pos = 0;
        // 10000 = 0x90 0x4E（RFC 示例）
        assert_eq!(tight_compact_len(&[0x90, 0x4e], &mut pos).unwrap(), 10000);
        let mut pos = 0;
        assert_eq!(
            tight_compact_len(&[0x81, 0x80, 0x01], &mut pos).unwrap(),
            1 | (1 << 14)
        );
        let mut pos = 0;
        assert!(tight_compact_len(&[0x81], &mut pos).is_err());
    }

    #[test]
    fn tight_fill_and_copy_filters() {
        let pf = PixelFormat::rgba32();
        // Fill：一个 3 字节 TPIXEL 填满 2×1 矩形（红）
        let mut fb = [0u8; 4 * 2 * 4];
        let s = [0x80u8, 255, 0, 0];
        // 直接验证辅助路径
        let color = decode_tpixel(&pf, &s[1..4]);
        fb[0..4].copy_from_slice(&color);
        fb[4..8].copy_from_slice(&color);
        assert_eq!(&fb[0..4], &[255, 0, 0, 255]);
        assert_eq!(&fb[4..8], &[255, 0, 0, 255]);
        // CopyFilter，1×2 共 6 字节 <12：红、绿原始 TPIXEL 无压缩
        let data = [255, 0, 0, 0, 255, 0];
        let mut fb2 = [0u8; 4 * 2 * 4];
        tight_blit_pixels(&mut fb2, 4, 2, &pf, 0, 0, 1, 2, &data);
        assert_eq!(&fb2[0..4], &[255, 0, 0, 255]);
        assert_eq!(&fb2[16..20], &[0, 255, 0, 255]);
    }

    #[test]
    fn tight_palette_filters() {
        let mut fb = [0u8; 4 * 2 * 4];
        // 2 色调色板（红/绿），3×2，每行 3bit 补齐到 1 字节
        // 行1: 0,1,0 => 010_00000 = 0x40；行2: 1,1,0 => 110_00000 = 0xC0
        let pal = [[255, 0, 0, 255], [0, 255, 0, 255]];
        tight_blit_palette(&mut fb, 4, 2, 0, 0, 3, 2, &pal, 1, &[0x40, 0xC0]).unwrap();
        assert_eq!(&fb[0..4], &[255, 0, 0, 255]);
        assert_eq!(&fb[4..8], &[0, 255, 0, 255]);
        assert_eq!(&fb[8..12], &[255, 0, 0, 255]);
        assert_eq!(&fb[16..20], &[0, 255, 0, 255]);
        assert_eq!(&fb[20..24], &[0, 255, 0, 255]);
        assert_eq!(&fb[24..28], &[255, 0, 0, 255]);
        assert!(tight_blit_palette(&mut fb, 4, 2, 0, 0, 3, 2, &pal, 1, &[0x40]).is_err());
        // 3 色（>2）用 8 位索引
        let pal3 = [[0, 0, 0, 255], [255, 0, 0, 255], [0, 0, 255, 255]];
        let mut fb2 = vec![0u8; 4];
        tight_blit_palette(&mut fb2, 1, 1, 0, 0, 1, 1, &pal3, 8, &[2]).unwrap();
        assert_eq!(&fb2[0..4], &[0, 0, 255, 255]);
        assert!(tight_blit_palette(&mut fb2, 1, 1, 0, 0, 1, 1, &pal3, 8, &[3]).is_err());
    }

    #[test]
    fn tight_gradient_filter_reconstructs() {
        // 2×1：第一个像素红（增量 255,0,0），第二个像素红（预测=左=红，增量 0,0,0）
        let mut data = [255u8, 0, 0, 0, 0, 0];
        tight_reconstruct_gradient(&mut data, 2, 1, 3).unwrap();
        assert_eq!(&data[0..3], &[255, 0, 0]);
        assert_eq!(&data[3..6], &[255, 0, 0]);
        let pf = PixelFormat::rgba32();
        let mut fb = vec![0u8; 2 * 4];
        tight_blit_pixels(&mut fb, 2, 1, &pf, 0, 0, 2, 1, &data);
        assert_eq!(&fb[0..4], &[255, 0, 0, 255]);
        assert_eq!(&fb[4..8], &[255, 0, 0, 255]);
    }

    #[test]
    fn tight_zlib_stream_continues_across_rectangles() {
        use std::io::Write as _;
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&[255, 0, 0]).unwrap(); // 1×1 红
        enc.flush().unwrap();
        let first = std::mem::take(enc.get_mut());
        enc.write_all(&[0, 255, 0]).unwrap(); // 1×1 绿
        enc.flush().unwrap();
        let second = std::mem::take(enc.get_mut());
        let mut dec = flate2::write::ZlibDecoder::new(Vec::new());
        assert_eq!(
            inflate_tight(&mut dec, &first).unwrap(),
            vec![255, 0, 0][..]
        );
        assert_eq!(
            inflate_tight(&mut dec, &second).unwrap(),
            vec![0, 255, 0][..]
        );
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
