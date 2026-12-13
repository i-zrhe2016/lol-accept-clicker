//! 自动定位英雄联盟客户端窗口，作为 OCR 查找「接受」按钮的搜索范围。

use crate::Region;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowPlacement,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, ShowWindowAsync,
    WindowFromPoint, GA_ROOT, GWL_EXSTYLE, GW_OWNER, SW_SHOWNOACTIVATE, WINDOWPLACEMENT,
    WS_EX_TOOLWINDOW,
};

#[derive(Clone, Copy)]
pub struct ClientWindow {
    hwnd: HWND,
    pub region: Region,
}

impl ClientWindow {
    pub fn is_current(self) -> bool {
        visible_region(self.hwnd) == Some(self.region)
    }

    pub fn owns_point(self, x: i32, y: i32) -> bool {
        unsafe {
            let window = WindowFromPoint(POINT { x, y });
            GetAncestor(window, GA_ROOT) == self.hwnd
        }
    }

    pub fn is_foreground(self) -> bool {
        unsafe { GetForegroundWindow() == self.hwnd }
    }

    pub fn restore(self) -> bool {
        unsafe { ShowWindowAsync(self.hwnd, SW_SHOWNOACTIVATE).as_bool() }
    }
}

#[derive(Default)]
pub struct ClientInfo {
    pub visible: Option<ClientWindow>,
    pub restorable: Option<ClientWindow>,
    pub running: bool,
}

/// 查找英雄联盟客户端窗口。
pub fn league_client() -> ClientInfo {
    let mut client = ClientInfo::default();
    unsafe {
        let _ = EnumWindows(
            Some(enum_window),
            LPARAM(&mut client as *mut ClientInfo as isize),
        );
    }
    client
}

unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let client = &mut *(lparam.0 as *mut ClientInfo);

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return BOOL(1);
    }

    let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return BOOL(1);
    };
    let mut buffer = [0u16; 512];
    let mut size = buffer.len() as u32;
    let ok = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(buffer.as_mut_ptr()),
        &mut size,
    )
    .is_ok();
    let _ = CloseHandle(process);
    if !ok {
        return BOOL(1);
    }

    let path = String::from_utf16_lossy(&buffer[..size as usize]).to_ascii_lowercase();
    if !path.ends_with("leagueclientux.exe") && !path.ends_with("leagueclient.exe") {
        return BOOL(1);
    }
    client.running = true;

    let (candidate, region) = if let Some(region) = visible_region(hwnd) {
        (&mut client.visible, region)
    } else if let Some(region) = restorable_region(hwnd) {
        (&mut client.restorable, region)
    } else {
        return BOOL(1);
    };

    if candidate.is_none_or(|current| area(region) > area(current.region)) {
        *candidate = Some(ClientWindow { hwnd, region });
    }
    BOOL(1)
}

fn visible_region(hwnd: HWND) -> Option<Region> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        window_region(rect)
    }
}

fn restorable_region(hwnd: HWND) -> Option<Region> {
    unsafe {
        let minimized = IsIconic(hwnd).as_bool();
        if !minimized {
            // 隐藏的辅助窗口也可能属于客户端，只恢复主窗口候选。
            if IsWindowVisible(hwnd).as_bool()
                || GetWindow(hwnd, GW_OWNER).is_ok()
                || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
            {
                return None;
            }
        }
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        GetWindowPlacement(hwnd, &mut placement).ok()?;
        window_region(placement.rcNormalPosition)
    }
}

fn window_region(rect: RECT) -> Option<Region> {
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w < 200 || h < 150 || rect.left <= -10_000 || rect.top <= -10_000 {
        return None;
    }
    Some(Region {
        x: rect.left,
        y: rect.top,
        w,
        h,
    })
}

fn area(region: Region) -> u64 {
    region.w as u64 * region.h as u64
}