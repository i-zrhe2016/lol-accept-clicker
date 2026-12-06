//! 内部集成测试窗口：显示一个「接受」按钮文字，用于验证自动定位链路。
//!
//! 把 exe 复制成 `LeagueClientUx.exe` 后运行 `--test-window`，
//! 自动模式就能像定位真实客户端一样定位到这个窗口。

use anyhow::{bail, Result};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FW_BOLD, HGDIOBJ, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, PeekMessageW,
    RegisterClassW, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT,
    WNDCLASSW, MSG, PM_REMOVE, SW_MINIMIZE, SW_SHOWNOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

const CLASS_NAME: windows::core::PCWSTR = w!("LolAcceptTestWindow");
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

pub fn run(seconds: u64, minimize: bool) -> Result<()> {
    unsafe {
        let hinstance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            hbrBackground: CreateSolidBrush(COLORREF(0x0010_1010)),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            let err = windows::Win32::Foundation::GetLastError().0;
            if err != ERROR_CLASS_ALREADY_EXISTS {
                bail!("注册测试窗口失败 (错误码 {err})");
            }
        }

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!(""),
            WS_POPUP,
            40,
            40,
            520,
            260,
            None,
            None,
            Some(hinstance),
            None,
        )?;

        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if minimize {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        println!("TESTPID={}", std::process::id());

        let start = Instant::now();
        let mut msg = MSG::default();
        while start.elapsed() < Duration::from_secs(seconds) {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        let _ = DestroyWindow(hwnd);
        Ok(())
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE | WM_DESTROY => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);

    let background = CreateSolidBrush(COLORREF(0x0010_1010));
    FillRect(hdc, &client, background);
    let _ = DeleteObject(HGDIOBJ(background.0));

    let _ = SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00FF_FFFF));
    let font = CreateFontW(
        -44,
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
        SelectObject(hdc, HGDIOBJ(font.0))
    };

    let mut text: Vec<u16> = "接受".encode_utf16().collect();
    let mut text_rect = client;
    DrawTextW(
        hdc,
        &mut text,
        &mut text_rect,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );

    if !old_font.0.is_null() {
        SelectObject(hdc, old_font);
    }
    if !font.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
    let _ = EndPaint(hwnd, &ps);
}