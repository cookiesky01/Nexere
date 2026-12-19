//! 屏幕采集。Windows 使用 GDI BitBlt；其他平台返回不支持。

use crate::error::{Error, Result};

/// 一帧原始屏幕数据（BGRA，自上而下）。
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// 把 BGRA 原始帧编码为 PNG（RGB 8bit，快速压缩）。
pub fn encode_png(frame: &RawFrame) -> Result<Vec<u8>> {
    let pixel_count = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .ok_or_else(|| Error::Capture("屏幕尺寸溢出".into()))?;
    if frame.bgra.len() != pixel_count * 4 {
        return Err(Error::Capture("屏幕像素数据长度不匹配".into()));
    }
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    for pixel in frame.bgra.chunks_exact(4) {
        rgb.push(pixel[2]);
        rgb.push(pixel[1]);
        rgb.push(pixel[0]);
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, frame.width, frame.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder
            .write_header()
            .map_err(|e| Error::Capture(format!("PNG 头写入失败：{e}")))?;
        writer
            .write_image_data(&rgb)
            .map_err(|e| Error::Capture(format!("PNG 编码失败：{e}")))?;
        writer
            .finish()
            .map_err(|e| Error::Capture(format!("PNG 结束块写入失败：{e}")))?;
    }
    Ok(out)
}

/// 按百分比缩小已采集的帧（最近邻采样，25%–100%），用于在带宽有限时降低画质。
pub fn resize_frame(frame: RawFrame, scale_percent: u32) -> RawFrame {
    let percent = scale_percent.clamp(25, 100);
    let width = ((frame.width * percent + 50) / 100).max(1);
    let height = ((frame.height * percent + 50) / 100).max(1);
    if percent >= 100 || (width >= frame.width && height >= frame.height) {
        return frame;
    }
    let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
    let x_map: Vec<usize> = (0..width as usize)
        .map(|x| (x * frame.width as usize / width as usize).min(frame.width as usize - 1))
        .collect();
    for y in 0..height as usize {
        let sy = (y * frame.height as usize / height as usize).min(frame.height as usize - 1);
        let src_row =
            &frame.bgra[sy * frame.width as usize * 4..(sy + 1) * frame.width as usize * 4];
        let dst_row = &mut bgra[y * width as usize * 4..(y + 1) * width as usize * 4];
        for (x, sx) in x_map.iter().enumerate() {
            dst_row[x * 4..x * 4 + 4].copy_from_slice(&src_row[sx * 4..sx * 4 + 4]);
        }
    }
    RawFrame {
        width,
        height,
        bgra,
    }
}

/// 屏幕尺寸（虚拟桌面，多显示器时包含全部显示器）。
#[cfg(windows)]
pub fn screen_size() -> Result<(u32, u32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    if width <= 0 || height <= 0 {
        return Err(Error::Capture(
            "无法读取桌面尺寸（可能没有可用的交互式桌面）".into(),
        ));
    }
    Ok((width as u32, height as u32))
}

#[cfg(not(windows))]
pub fn screen_size() -> Result<(u32, u32)> {
    Err(Error::Unsupported(
        "屏幕共享目前仅支持 Windows 被控端".into(),
    ))
}

/// 把当前鼠标指针画进帧里，方便远端看到鼠标位置。
#[cfg(windows)]
unsafe fn draw_cursor(
    mem_dc: windows_sys::Win32::Graphics::Gdi::HDC,
    origin_x: i32,
    origin_y: i32,
) {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{DeleteObject, HGDIOBJ};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DrawIconEx, GetCursorInfo, GetCursorPos, GetIconInfo, CURSORINFO, CURSOR_SHOWING,
        DI_NORMAL, ICONINFO,
    };

    let mut cursor_info: CURSORINFO = std::mem::zeroed();
    cursor_info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
    if GetCursorInfo(&mut cursor_info) == 0
        || cursor_info.flags & CURSOR_SHOWING == 0
        || cursor_info.hCursor.is_null()
    {
        return;
    }
    let mut position = POINT { x: 0, y: 0 };
    if GetCursorPos(&mut position) == 0 {
        return;
    }
    let mut icon_info: ICONINFO = std::mem::zeroed();
    if GetIconInfo(cursor_info.hCursor, &mut icon_info) == 0 {
        return;
    }
    let x = position.x - origin_x - icon_info.xHotspot as i32;
    let y = position.y - origin_y - icon_info.yHotspot as i32;
    DrawIconEx(
        mem_dc,
        x,
        y,
        cursor_info.hCursor,
        0,
        0,
        0,
        std::ptr::null_mut(),
        DI_NORMAL,
    );
    if !icon_info.hbmMask.is_null() {
        DeleteObject(icon_info.hbmMask as HGDIOBJ);
    }
    if !icon_info.hbmColor.is_null() {
        DeleteObject(icon_info.hbmColor as HGDIOBJ);
    }
}

/// 采集当前桌面一帧。
#[cfg(windows)]
pub fn capture_screen() -> Result<RawFrame> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::null_mut;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT,
        DIB_RGB_COLORS, HGDIOBJ, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };

    let (width, height) = screen_size()?;
    let origin_x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let origin_y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width_i = width as i32;
    let height_i = height as i32;
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| Error::Capture("屏幕尺寸溢出".into()))?;

    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err(Error::Capture("无法获取屏幕设备上下文".into()));
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
            return Err(Error::Capture("无法创建兼容设备上下文".into()));
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, width_i, height_i);
        if bitmap.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return Err(Error::Capture("无法创建屏幕位图".into()));
        }
        let old = SelectObject(mem_dc, bitmap as HGDIOBJ);
        let copied = BitBlt(
            mem_dc,
            0,
            0,
            width_i,
            height_i,
            screen_dc,
            origin_x,
            origin_y,
            SRCCOPY | CAPTUREBLT,
        );
        // 把系统指针画进帧里，避免远端只看到屏幕却找不到鼠标。
        if copied != 0 {
            draw_cursor(mem_dc, origin_x, origin_y);
        }
        // 取回像素前必须把位图移出设备上下文。
        SelectObject(mem_dc, old);

        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width_i;
        bmi.bmiHeader.biHeight = -height_i; // 负高度表示自上而下
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = 0; // BI_RGB

        let mut pixels = vec![0u8; pixel_bytes];
        let lines = GetDIBits(
            mem_dc,
            bitmap,
            0,
            height,
            pixels.as_mut_ptr() as *mut c_void,
            &mut bmi,
            DIB_RGB_COLORS,
        );

        DeleteObject(bitmap as HGDIOBJ);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);

        if copied == 0 {
            return Err(Error::Capture(
                "BitBlt 失败（桌面可能已锁定或当前处于安全桌面）".into(),
            ));
        }
        if lines != height_i {
            return Err(Error::Capture("GetDIBits 未能读取完整屏幕像素".into()));
        }
        Ok(RawFrame {
            width,
            height,
            bgra: pixels,
        })
    }
}

#[cfg(not(windows))]
pub fn capture_screen() -> Result<RawFrame> {
    Err(Error::Unsupported(
        "屏幕共享目前仅支持 Windows 被控端".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_frame_scales_down_without_losing_pixels() {
        let frame = RawFrame {
            width: 4,
            height: 2,
            bgra: vec![255; 4 * 2 * 4],
        };
        let small = resize_frame(frame, 50);
        assert_eq!((small.width, small.height), (2, 1));
        assert_eq!(small.bgra.len(), 2 * 4);
        assert!(small.bgra.iter().all(|b| *b == 255));
    }

    #[test]
    fn encodes_tiny_frame_to_png() {
        // 2x1 像素：红、绿（BGRA 存储）。
        let frame = RawFrame {
            width: 2,
            height: 1,
            bgra: vec![0, 0, 255, 255, 0, 255, 0, 255],
        };
        let png = encode_png(&frame).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let decoder = png::Decoder::new(std::io::Cursor::new(&png));
        let reader = decoder.read_info().unwrap();
        assert_eq!(reader.info().width, 2);
        assert_eq!(reader.info().height, 1);
    }

    #[test]
    fn rejects_wrong_pixel_length() {
        let frame = RawFrame {
            width: 2,
            height: 2,
            bgra: vec![0; 4],
        };
        assert!(encode_png(&frame).is_err());
    }
}
