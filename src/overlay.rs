//! 全屏半透明框选窗口（Win32 原生实现，避免额外 GUI 依赖）。

use crate::{virtual_screen, Region};
use anyhow::{bail, Result};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetStockObject, InvalidateRect, Rectangle, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DT_CENTER, DT_NOPREFIX,
    DT_SINGLELINE, DT_TOP, FW_BOLD, HGDIOBJ, NULL_BRUSH, OUT_DEFAULT_PRECIS, PS_SOLID,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetActiveWindow, SetCapture, SetFocus, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, LoadCursorW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetLayeredWindowAttributes, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, IDC_CROSS,
    LWA_ALPHA, MSG, SW_SHOW, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const CLASS_NAME: windows::core::PCWSTR = w!("LolAcceptRegionOverlay");
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

#[derive(Default)]
struct SelState {
    start: Option<POINT>,
    cur: Option<POINT>,
    finish: Option<RECT>,
    cancelled: bool,
    origin: POINT,
}

thread_local! {
    static STATE: RefCell<SelState> = RefCell::new(SelState::default());
}

pub enum Selection {
    Region(Region),
    Cancelled,
    Invalid,
}

/// 反复弹出框选窗口，直到用户选出有效区域或按 ESC 取消。
pub fn choose_region() -> Result<Option<Region>> {
    loop {
        match select_once()? {
            Selection::Region(region) => return Ok(Some(region)),
            Selection::Cancelled => return Ok(None),
            Selection::Invalid => println!("框选的区域太小，请重新选择。"),
        }
    }
}

fn select_once() -> Result<Selection> {
    unsafe {
        let (vx, vy, vw, vh) = virtual_screen();
        if vw <= 0 || vh <= 0 {
            bail!("无法获取屏幕尺寸");
        }

        let hinstance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            hCursor: LoadCursorW(None, IDC_CROSS)?,
            hbrBackground: CreateSolidBrush(COLORREF(0)),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            let err = windows::Win32::Foundation::GetLastError().0;
            if err != ERROR_CLASS_ALREADY_EXISTS {
                bail!("注册框选窗口失败 (错误码 {err})");
            }
        }

        STATE.with(|state| {
            *state.borrow_mut() = SelState {
                origin: POINT { x: vx, y: vy },
                ..SelState::default()
            };
        });

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!("选择监控区域"),
            WS_POPUP,
            vx,
            vy,
            vw,
            vh,
            None,
            None,
            Some(hinstance),
            None,
        )?;

        if let Err(err) = SetLayeredWindowAttributes(hwnd, COLORREF(0), 90, LWA_ALPHA) {
            let _ = DestroyWindow(hwnd);
            return Err(err.into());
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetActiveWindow(hwnd);
        let _ = SetFocus(Some(hwnd));

        let mut msg = MSG::default();
        loop {
            let result = GetMessageW(&mut msg, None, 0, 0);
            if result.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let (finish, cancelled) = STATE.with(|state| {
            let state = state.borrow();
            (state.finish, state.cancelled)
        });

        if cancelled {
            return Ok(Selection::Cancelled);
        }
        if let Some(rect) = finish {
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            if w >= 10 && h >= 10 {
                return Ok(Selection::Region(Region {
                    x: rect.left,
                    y: rect.top,
                    w,
                    h,
                }));
            }
            return Ok(Selection::Invalid);
        }
        Ok(Selection::Cancelled)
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
        WM_LBUTTONDOWN => {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    state.start = Some(pt);
                    state.cur = Some(pt);
                    state.finish = None;
                });
                SetCapture(hwnd);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                let dragging = STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    if state.start.is_some() {
                        state.cur = Some(pt);
                        true
                    } else {
                        false
                    }
                });
                if dragging {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    if let Some(start) = state.start {
                        state.cur = Some(pt);
                        state.finish = Some(RECT {
                            left: start.x.min(pt.x),
                            top: start.y.min(pt.y),
                            right: start.x.max(pt.x),
                            bottom: start.y.max(pt.y),
                        });
                    }
                });
            }
            let _ = ReleaseCapture();
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                STATE.with(|state| state.borrow_mut().cancelled = true);
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);

    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);

    // 半透明黑色背景
    let background = CreateSolidBrush(COLORREF(0));
    FillRect(hdc, &client, background);
    let _ = DeleteObject(HGDIOBJ(background.0));

    // 顶部提示文字
    let _ = SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00FF_FFFF));
    let font = CreateFontW(
        -32,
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
        0, // DEFAULT_PITCH
        w!("Microsoft YaHei"),
    );
    let old_font = if font.0.is_null() {
        HGDIOBJ::default()
    } else {
        SelectObject(hdc, HGDIOBJ(font.0))
    };

    let mut text: Vec<u16> = "拖动鼠标框选「接受」按钮所在区域  ·  ESC 取消"
        .encode_utf16()
        .collect();
    let mut text_rect = RECT {
        left: 0,
        top: client.bottom / 10,
        right: client.right,
        bottom: client.bottom / 10 + 60,
    };
    DrawTextW(
        hdc,
        &mut text,
        &mut text_rect,
        DT_CENTER | DT_SINGLELINE | DT_TOP | DT_NOPREFIX,
    );

    if !old_font.0.is_null() {
        SelectObject(hdc, old_font);
    }
    if !font.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }

    // 红色选框
    STATE.with(|state| {
        let state = state.borrow();
        if let (Some(start), Some(cur)) = (state.start, state.cur) {
            let left = start.x.min(cur.x) - state.origin.x;
            let top = start.y.min(cur.y) - state.origin.y;
            let right = start.x.max(cur.x) - state.origin.x;
            let bottom = start.y.max(cur.y) - state.origin.y;

            let pen = CreatePen(PS_SOLID, 2, COLORREF(0x0000_00FF));
            let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
            let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
            let _ = Rectangle(hdc, left, top, right, bottom);
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
    });

    let _ = EndPaint(hwnd, &ps);
}
