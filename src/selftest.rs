//! 离屏自检：用 GDI 画一张「接受」图片，再交给 OCR 识别。
//!
//! 不弹窗、不截图、不点击，适合在后台或 CI 里验证 OCR 链路。

use crate::ocr::Ocr;
use anyhow::{bail, Result};
use std::mem::size_of;
use windows::Win32::Foundation::{COLORREF, HANDLE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject,
    DrawTextW, FillRect, SelectObject, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, FW_BOLD, HGDIOBJ, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::core::w;

const WIDTH: i32 = 480;
const HEIGHT: i32 = 200;

pub fn run() -> Result<()> {
    println!("=== OCR 离屏自检 ===");

    let pixels = render_accept_image()?;
    let ocr = Ocr::new()?;
    let texts = ocr.recognize_texts(&pixels, WIDTH, HEIGHT)?;

    println!("识别结果:");
    if texts.is_empty() {
        println!("  (无)");
    } else {
        for text in &texts {
            println!("  {text:?}");
        }
    }

    let found = texts
        .iter()
        .any(|text| text.contains("接受") || text.contains('接'));
    if found {
        println!("\n自检通过：成功识别到「接受」。");
        Ok(())
    } else {
        bail!(
            "自检失败：未能识别「接受」。请确认系统已安装「中文(简体)」OCR 语言包（当前 OCR 语言: {}）",
            ocr.language_tag()
        );
    }
}

/// 生成一张黑底白字、内容为「接受」的 BGRA 位图。
fn render_accept_image() -> Result<Vec<u8>> {
    unsafe {
        let mem = CreateCompatibleDC(None);
        if mem.0.is_null() {
            bail!("创建内存 DC 失败");
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: WIDTH,
                biHeight: -HEIGHT,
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
                return Err(err.into());
            }
        };
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(mem);
            bail!("创建自检位图失败");
        }

        let old_object = SelectObject(mem, HGDIOBJ(bitmap.0));

        let client = windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: WIDTH,
            bottom: HEIGHT,
        };
        let background = CreateSolidBrush(COLORREF(0));
        FillRect(mem, &client, background);
        let _ = DeleteObject(HGDIOBJ(background.0));

        let _ = SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, COLORREF(0x00FF_FFFF));
        let font = CreateFontW(
            -40,
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Microsoft YaHei"),
        );
        let old_font = if font.0.is_null() {
            HGDIOBJ::default()
        } else {
            SelectObject(mem, HGDIOBJ(font.0))
        };

        let mut text: Vec<u16> = "接受".encode_utf16().collect();
        let mut text_rect = client;
        DrawTextW(
            mem,
            &mut text,
            &mut text_rect,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );

        if !old_font.0.is_null() {
            SelectObject(mem, old_font);
        }
        if !font.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }

        let len = WIDTH as usize * HEIGHT as usize * 4;
        let mut pixels = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel[3] = 255;
        }

        SelectObject(mem, old_object);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(mem);

        Ok(pixels)
    }
}
