//! 通过 SendInput 模拟鼠标左键点击（支持多显示器与 DPI 缩放）。

use crate::{autofind::ClientWindow, ocr::Hit, virtual_screen};
use anyhow::{bail, Context, Result};
use std::mem::size_of;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

pub fn click_at(hit: Hit, client: Option<ClientWindow>, debug: bool) -> Result<()> {
    let Hit { x, y, .. } = hit;
    let (vx, vy, vw, vh) = virtual_screen();
    let nx = absolute_coord(x, vx, vw).context("目标 X 坐标不在可定位的屏幕范围内")?;
    let ny = absolute_coord(y, vy, vh).context("目标 Y 坐标不在可定位的屏幕范围内")?;

    let moved = send(&[mouse_input(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        nx,
        ny,
    )])?;
    if moved != 1 {
        bail!("鼠标移动事件发送不完整");
    }

    // 给目标窗口一点时间更新悬停状态，再按下/抬起。
    sleep(Duration::from_millis(20));

    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor) }.context("无法读取当前鼠标坐标")?;
    if !cursor_matches_hit(cursor, hit) {
        bail!(
            "鼠标实际位置 ({}, {}) 与目标 ({x}, {y}) 不一致，未发送点击",
            cursor.x,
            cursor.y
        );
    }
    if client.is_some_and(|window| !window.is_current() || !window.owns_point(cursor.x, cursor.y)) {
        bail!("客户端窗口位置或可见性已变化，未发送点击");
    }
    let was_foreground = if debug {
        client.map(ClientWindow::is_foreground)
    } else {
        None
    };

    let clicked = send(&[
        mouse_input(MOUSEEVENTF_LEFTDOWN, 0, 0),
        mouse_input(MOUSEEVENTF_LEFTUP, 0, 0),
    ])?;
    if clicked != 2 {
        bail!("鼠标点击事件发送不完整（{clicked}/2）");
    }
    if debug {
        match was_foreground {
            Some(foreground) => println!(
                "  点击前：鼠标实际位置 ({}, {})，客户端在前台: {}",
                cursor.x,
                cursor.y,
                if foreground { "是" } else { "否" }
            ),
            None => println!(
                "  点击前：鼠标实际位置 ({}, {})，未绑定客户端窗口",
                cursor.x, cursor.y
            ),
        }
    }
    Ok(())
}

fn cursor_matches_hit(cursor: POINT, hit: Hit) -> bool {
    // 实际光标可能偏移一个像素；仅在文字范围内允许这种小偏差。
    cursor.x.abs_diff(hit.x) <= 1
        && cursor.y.abs_diff(hit.y) <= 1
        && (hit.rect.x..hit.rect.right()).contains(&cursor.x)
        && (hit.rect.y..hit.rect.bottom()).contains(&cursor.y)
}

// Windows 将绝对坐标映射为 floor(value * size / 65536)，向上取整进入目标像素。
fn absolute_coord(pixel: i32, origin: i32, size: i32) -> Option<i32> {
    let offset = i64::from(pixel) - i64::from(origin);
    let size = i64::from(size);
    if size > 65536 || !(0..size).contains(&offset) {
        return None;
    }
    Some(((offset * 65536 + size - 1) / size) as i32)
}

fn send(inputs: &[INPUT]) -> Result<u32> {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent == 0 {
        bail!("SendInput 失败（可能被更高权限的窗口拦截）");
    }
    Ok(sent)
}

fn mouse_input(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS, dx: i32, dy: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{absolute_coord, cursor_matches_hit, Hit, POINT};
    use crate::Region;

    #[test]
    fn cursor_must_stay_near_the_hit_and_inside_its_bounds() {
        let hit = Hit {
            x: 300,
            y: 172,
            rect: Region {
                x: 298,
                y: 170,
                w: 4,
                h: 3,
            },
        };
        assert!(cursor_matches_hit(POINT { x: 299, y: 171 }, hit));
        assert!(!cursor_matches_hit(POINT { x: 300, y: 173 }, hit));
        assert!(!cursor_matches_hit(POINT { x: 298, y: 172 }, hit));
    }

    #[test]
    fn mouse_coordinates_round_trip_on_virtual_desktop() {
        for (origin, size) in [(-2560, 4480), (0, 1920), (-1440, 2520), (0, 65536)] {
            for offset in 0..size {
                let value = absolute_coord(origin + offset, origin, size).unwrap();
                assert!((0..=65535).contains(&value));
                assert_eq!(
                    i64::from(value) * i64::from(size) / 65536,
                    i64::from(offset)
                );
            }
        }
    }

    #[test]
    fn mouse_coordinates_reject_offscreen_targets() {
        assert_eq!(absolute_coord(-1921, -1920, 3840), None);
        assert_eq!(absolute_coord(1920, -1920, 3840), None);
        assert_eq!(absolute_coord(0, 0, 0), None);
    }
}
