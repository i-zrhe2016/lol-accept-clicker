//! 使用 GDI 截取屏幕区域，并按倍数放大以提升 OCR 识别率。

use crate::Region;
use anyhow::{anyhow, bail, Context, Result};
use std::io::Write;
use std::mem::size_of;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, HALFTONE, HGDIOBJ, SRCCOPY,
};

pub struct Shot {
    pub width: i32,
    pub height: i32,
    pub scale: i32,
    pub pixels: Vec<u8>,
}

pub fn grab(region: &Region, scale: i32) -> Result<Shot> {
    let scale = scale.clamp(1, 4);
    let mut width = region.w.checked_mul(scale).unwrap_or(0);
    let mut height = region.h.checked_mul(scale).unwrap_or(0);
    if width <= 0 || height <= 0 {
        bail!("截图尺寸无效");
    }

    // 防止误选巨大区域导致内存暴涨或超出 OCR 支持的尺寸。
    if width as i64 * height as i64 > 8_000_000 {
        width = region.w;
        height = region.h;
    }
    let used_scale = if width == region.w { 1 } else { scale };

    unsafe {
        let screen = GetDC(None);
        if screen.0.is_null() {
            bail!("获取屏幕 DC 失败");
        }

        let mem = CreateCompatibleDC(Some(screen));
        if mem.0.is_null() {
            ReleaseDC(None, screen);
            bail!("创建内存 DC 失败");
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // 负值表示自上而下
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(
            Some(mem),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            Option::<HANDLE>::None,
            0,
        ) {
            Ok(bitmap) => bitmap,
            Err(err) => {
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                return Err(err.into());
            }
        };

        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            bail!("创建位图缓冲区失败");
        }

        let old_object = SelectObject(mem, HGDIOBJ(bitmap.0));
        SetStretchBltMode(mem, HALFTONE);

        let blt = if used_scale == 1 {
            BitBlt(
                mem,
                0,
                0,
                width,
                height,
                Some(screen),
                region.x,
                region.y,
                SRCCOPY | CAPTUREBLT,
            )
            .map_err(|err| anyhow!("BitBlt 截图失败: {err}"))
        } else {
            let ok = StretchBlt(
                mem,
                0,
                0,
                width,
                height,
                Some(screen),
                region.x,
                region.y,
                region.w,
                region.h,
                SRCCOPY | CAPTUREBLT,
            );
            if ok.as_bool() {
                Ok(())
            } else {
                Err(anyhow!("StretchBlt 截图失败"))
            }
        };

        let result = match blt {
            Ok(()) => {
                let len = width as usize * height as usize * 4;
                let mut pixels =
                    std::slice::from_raw_parts(bits as *const u8, len).to_vec();
                // DIB 的 alpha 通道默认是 0，设为不透明，避免 OCR 把图像当作透明。
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel[3] = 255;
                }
                Ok(Shot {
                    width,
                    height,
                    scale: used_scale,
                    pixels,
                })
            }
            Err(err) => Err(err.into()),
        };

        SelectObject(mem, old_object);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(None, screen);

        result
    }
}

/// 读取 32 位 BMP（自上而下或自下而上），返回 BGRA 像素。
pub fn load_bmp(path: &str) -> Result<Shot> {
    let data = std::fs::read(path).with_context(|| format!("无法读取截图文件 {path}"))?;
    if data.len() < 54 || &data[0..2] != b"BM" {
        bail!("不是有效的 BMP 文件");
    }
    let offset = u32::from_le_bytes(data[10..14].try_into().unwrap()) as usize;
    let width = i32::from_le_bytes(data[18..22].try_into().unwrap());
    let signed_height = i32::from_le_bytes(data[22..26].try_into().unwrap());
    let bit_count = u16::from_le_bytes(data[28..30].try_into().unwrap());
    let compression = u32::from_le_bytes(data[30..34].try_into().unwrap());
    if bit_count != 32 || compression != 0 || width <= 0 || signed_height == 0 {
        bail!("仅支持 32 位未压缩 BMP");
    }
    let height = signed_height.abs();
    let stride = width as usize * 4;
    let expected = stride * height as usize;
    if data.len() < offset + expected {
        bail!("BMP 数据不完整");
    }

    let mut pixels = data[offset..offset + expected].to_vec();
    if signed_height > 0 {
        // 自下而上：按行翻转。
        let mut flipped = vec![0u8; expected];
        for row in 0..height as usize {
            let src = (height as usize - 1 - row) * stride;
            let dst = row * stride;
            flipped[dst..dst + stride].copy_from_slice(&pixels[src..src + stride]);
        }
        pixels = flipped;
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    Ok(Shot {
        width,
        height,
        scale: 1,
        pixels,
    })
}

/// 将截图写成 32 位 BMP，便于排查“截图与屏幕不一致”的问题。
pub fn save_bmp(shot: &Shot, path: &str) -> Result<()> {
    let image_size = shot.pixels.len() as u32;
    let header_size = 14u32 + 40u32;
    let mut file = std::fs::File::create(path)
        .with_context(|| format!("无法创建截图文件 {path}"))?;

    let mut file_header = Vec::with_capacity(14);
    file_header.extend_from_slice(b"BM");
    file_header.extend_from_slice(&(header_size + image_size).to_le_bytes());
    file_header.extend_from_slice(&0u16.to_le_bytes());
    file_header.extend_from_slice(&0u16.to_le_bytes());
    file_header.extend_from_slice(&header_size.to_le_bytes());
    file.write_all(&file_header)?;

    let mut info = Vec::with_capacity(40);
    info.extend_from_slice(&40u32.to_le_bytes());
    info.extend_from_slice(&shot.width.to_le_bytes());
    info.extend_from_slice(&(-shot.height).to_le_bytes()); // 自上而下
    info.extend_from_slice(&1u16.to_le_bytes());
    info.extend_from_slice(&32u16.to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    info.extend_from_slice(&image_size.to_le_bytes());
    info.extend_from_slice(&2835i32.to_le_bytes());
    info.extend_from_slice(&2835i32.to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes());
    file.write_all(&info)?;
    file.write_all(&shot.pixels)?;
    Ok(())
}
