//! 通过 SendInput 模拟鼠标左键点击（支持多显示器与 DPI 缩放）。

use crate::virtual_screen;
use anyhow::{bail, Result};
use std::mem::size_of;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
};

pub fn click_at(x: i32, y: i32) -> Result<()> {
    let (vx, vy, vw, vh) = virtual_screen();
    if vw <= 1 || vh <= 1 {
        bail!("屏幕尺寸无效");
    }

    // SendInput 的绝对坐标基于虚拟桌面，范围 0..=65535。
    let nx = (((x - vx) as i64 * 65535) / (vw - 1) as i64) as i32;
    let ny = (((y - vy) as i64 * 65535) / (vh - 1) as i64) as i32;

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

    let clicked = send(&[
        mouse_input(MOUSEEVENTF_LEFTDOWN, 0, 0),
        mouse_input(MOUSEEVENTF_LEFTUP, 0, 0),
    ])?;
    if clicked != 2 {
        bail!("鼠标点击事件发送不完整（{clicked}/2）");
    }
    Ok(())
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
