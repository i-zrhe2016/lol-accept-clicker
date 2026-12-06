//! 自动定位英雄联盟客户端窗口，作为 OCR 查找「接受」按钮的搜索范围。

use crate::Region;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

#[derive(Clone, Copy, Default)]
pub struct ClientInfo {
    /// 可用于 OCR 的客户端窗口矩形。
    pub region: Option<Region>,
    /// 客户端进程是否存在（即使窗口已最小化）。
    pub running: bool,
}

struct SearchContext {
    best_area: u64,
    best_rect: Option<Region>,
    running: bool,
}

/// 查找英雄联盟客户端窗口。
pub fn league_client() -> ClientInfo {
    let mut context = SearchContext {
        best_area: 0,
        best_rect: None,
        running: false,
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_window),
            LPARAM(&mut context as *mut SearchContext as isize),
        );
    }
    ClientInfo {
        region: context.best_rect,
        running: context.running,
    }
}

unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let context = &mut *(lparam.0 as *mut SearchContext);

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
    context.running = true;

    // 最小化、不可见或过小的窗口不能用于截图，但上面的 running 已经记录了。
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return BOOL(1);
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width < 200 || height < 150 || rect.left <= -10_000 || rect.top <= -10_000 {
        return BOOL(1);
    }

    let area = width as u64 * height as u64;
    if area > context.best_area {
        context.best_area = area;
        context.best_rect = Some(Region {
            x: rect.left,
            y: rect.top,
            w: width,
            h: height,
        });
    }
    BOOL(1)
}