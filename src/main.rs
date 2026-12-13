#![cfg(windows)]
#![allow(non_snake_case)]

mod autofind;
mod capture;
mod click;
mod ocr;
mod overlay;
mod selftest;
mod testwin;

use anyhow::{anyhow, bail, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Console::{
    GetConsoleProcessList, SetConsoleCP, SetConsoleOutputCP, SetConsoleTitleW,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, VK_F10,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetSystemMetrics, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_HOTKEY,
};

static STOP: AtomicBool = AtomicBool::new(false);
const HOTKEY_ID: i32 = 0x4C41; // "LA"
const VT_Q: u32 = 0x51;
const SEARCH_THROTTLE: Duration = Duration::from_millis(2000);
const MISS_BEFORE_RELOCATE: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Region {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

struct Config {
    region: Option<Region>,
    manual: bool,
    interval: Duration,
    cooldown: Duration,
    scale: i32,
    debug: bool,
    once: bool,
    dry_run: bool,
    countdown_secs: u64,
    selftest: bool,
    test_window: bool,
    test_window_min: bool,
    dump_capture: Option<String>,
    ocr_image: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            region: None,
            manual: false,
            interval: Duration::from_millis(1000),
            cooldown: Duration::from_millis(5000),
            scale: 1,
            debug: false,
            once: false,
            dry_run: false,
            countdown_secs: 3,
            selftest: false,
            test_window: false,
            test_window_min: false,
            dump_capture: None,
            ocr_image: None,
        }
    }
}

impl Config {
    fn parse() -> Result<Self> {
        let mut cfg = Config::default();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-h" | "--help" => {
                    print_help();
                    std::process::exit(0);
                }
                "--region" => {
                    i += 1;
                    let value = args.get(i).context("--region 缺少参数（格式 x,y,w,h）")?;
                    cfg.region = Some(parse_region(value)?);
                }
                "--auto" => cfg.manual = false,
                "--manual" => cfg.manual = true,
                "--interval" => {
                    i += 1;
                    let v: u64 = args
                        .get(i)
                        .context("--interval 缺少参数")?
                        .parse()
                        .context("--interval 需要整数毫秒")?;
                    cfg.interval = Duration::from_millis(v.clamp(200, 600_000));
                }
                "--cooldown" => {
                    i += 1;
                    let v: u64 = args
                        .get(i)
                        .context("--cooldown 缺少参数")?
                        .parse()
                        .context("--cooldown 需要整数毫秒")?;
                    cfg.cooldown = Duration::from_millis(v.clamp(0, 600_000));
                }
                "--scale" => {
                    i += 1;
                    let v: i32 = args
                        .get(i)
                        .context("--scale 缺少参数")?
                        .parse()
                        .context("--scale 需要整数")?;
                    cfg.scale = v.clamp(1, 4);
                }
                "--debug" => cfg.debug = true,
                "--once" => cfg.once = true,
                "--dry-run" => cfg.dry_run = true,
                "--selftest" => cfg.selftest = true,
                "--test-window" => cfg.test_window = true,
                "--test-window-min" => cfg.test_window_min = true,
                "--dump-capture" => {
                    i += 1;
                    cfg.dump_capture = Some(
                        args.get(i)
                            .context("--dump-capture 缺少文件路径")?
                            .clone(),
                    );
                }
                "--ocr-image" => {
                    i += 1;
                    cfg.ocr_image = Some(
                        args.get(i)
                            .context("--ocr-image 缺少文件路径")?
                            .clone(),
                    );
                }
                "--no-countdown" => cfg.countdown_secs = 0,
                other => bail!("未知参数: {other}（使用 --help 查看帮助）"),
            }
            i += 1;
        }
        Ok(cfg)
    }
}

fn print_help() {
    println!(
        r#"LOL 自动接受工具 {version}

用法: lol-accept [选项]

默认自动在英雄联盟客户端窗口中寻找「接受」按钮，无需框选。

选项:
  --region x,y,w,h   直接指定监控区域（跳过自动/手动选区域）
  --manual           手动框选监控区域（旧模式）
  --auto             自动寻找区域（默认）
  --interval <毫秒>   找到区域后的检测间隔，默认 1000
  --cooldown <毫秒>   点击后冷却时间，默认 5000
  --scale <1-4>     区域截图放大倍数，默认 1（识别失败时会自动尝试其它倍数）
  --debug            打印每一帧识别到的文字
  --once             只检测/查找一次后退出
  --dry-run          只检测不点击（配合 --once 测试）
  --selftest         离屏自检 OCR（不弹窗、不截图、不点击）
  --test-window      显示集成测试窗口（内部测试用，10 秒后自动关闭）
  --test-window-min  显示并最小化测试窗口（内部测试用）
  --dump-capture <文件>  保存一次截图（配合 --region，排查识别问题）
  --ocr-image <文件>  对 32 位 BMP 做一次 OCR（排查识别问题）
  --no-countdown     手动模式下跳过框选前的倒计时
  -h, --help         显示此帮助

运行中可按 Ctrl+Alt+Q 或控制台 Ctrl+C 停止。
"#,
        version = env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let code = match run() {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("错误: {err:#}");
            pause_if_double_clicked();
            1
        }
    };
    std::process::exit(code);
}

fn run() -> Result<()> {
    unsafe {
        let _ = SetConsoleOutputCP(65001);
        let _ = SetConsoleCP(65001);
        let _ = SetConsoleTitleW(w!("LOL 自动接受"));
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // WinRT OCR 需要在 COM 初始化的线程上调用。
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let cfg = Config::parse()?;

    println!("=== LOL 自动接受匹配工具 v{} ===", env!("CARGO_PKG_VERSION"));

    if cfg.selftest {
        return selftest::run();
    }
    if cfg.test_window || cfg.test_window_min {
        return testwin::run(10, cfg.test_window_min);
    }
    if let Some(path) = &cfg.ocr_image {
        let shot = capture::load_bmp(path)?;
        let ocr = ocr::Ocr::new()?;
        let texts = ocr.recognize_texts(&shot.pixels, shot.width, shot.height)?;
        println!("OCR 语言: {}", ocr.language_tag());
        for text in texts {
            println!("  {text:?}");
        }
        return Ok(());
    }

    println!("提示: 运行中可按 Ctrl+Alt+Q 停止\n");
    println!(
        "权限提示: 若英雄联盟客户端以管理员身份运行，请也以管理员身份运行本程序，否则模拟点击可能被 Windows 拦截。\n"
    );

    acquire_single_instance()?;

    // 固定区域 / 手动框选 / 自动查找，三种模式。
    let mut locked_region: Option<Region> = None;
    if let Some(region) = cfg.region {
        let region = validate_region(region)?;
        println!(
            "固定监控区域: x={} y={} w={} h={}",
            region.x, region.y, region.w, region.h
        );
        locked_region = Some(region);
    } else if cfg.manual {
        countdown(cfg.countdown_secs);
        println!("请拖动鼠标框选「接受」按钮所在的区域（ESC 取消）...\n");
        match overlay::choose_region()? {
            Some(region) => {
                let region = validate_region(region)?;
                println!(
                    "监控区域: x={} y={} w={} h={}",
                    region.x, region.y, region.w, region.h
                );
                locked_region = Some(region);
            }
            None => {
                println!("已取消。");
                return Ok(());
            }
        }
    } else {
        println!("自动模式：无需框选，将自动定位「接受」按钮。");
        println!("提示: 请让英雄联盟客户端保持可见（不要被其他窗口完全遮挡）。\n");
    }
    let auto_mode = locked_region.is_none();

    if let Some(path) = &cfg.dump_capture {
        let region = locked_region.context("--dump-capture 需要配合 --region 或 --manual 使用")?;
        let shot = capture::grab(&region, cfg.scale)?;
        capture::save_bmp(&shot, path)?;
        println!("已保存截图: {path}");
        return Ok(());
    }

    println!("正在初始化 OCR 引擎...");
    let ocr = ocr::Ocr::new()?;
    println!("OCR 引擎就绪，识别语言: {}", ocr.language_tag());
    if auto_mode {
        let client = autofind::league_client();
        let range = match (client.visible, client.running) {
            (Some(window), _) => {
                let region = window.region;
                format!(
                    "英雄联盟客户端窗口 x={} y={} w={} h={}",
                    region.x, region.y, region.w, region.h
                )
            }
            (None, true) => "客户端窗口当前不可见，将尝试自动恢复".to_string(),
            (None, false) => "整个屏幕（未找到客户端窗口）".to_string(),
        };
        println!("自动查找范围: {range}");
    }
    println!(
        "开始检测（区域间隔 {} 毫秒），按 Ctrl+Alt+Q 或 Ctrl+C 停止\n",
        cfg.interval.as_millis()
    );

    match register_stop_hotkey() {
        Some(name) => println!("停止热键: {name}（或控制台 Ctrl+C）"),
        None => eprintln!("提示: 未能注册停止热键，仍可用 Ctrl+C 停止"),
    }
    let _ = ctrlc::set_handler(|| STOP.store(true, Ordering::SeqCst));

    let mut locked_client: Option<autofind::ClientWindow> = None;
    let mut last_click: Option<Instant> = None;
    let mut last_search: Option<Instant> = None;
    let mut miss_streak = 0u32;
    let mut announced_waiting = false;
    let mut announced_hidden = false;

    loop {
        if should_stop() {
            break;
        }

        let started = Instant::now();
        let mut hit: Option<ocr::Hit> = None;

        if locked_client.is_some_and(|window| !window.is_current()) {
            locked_client = None;
            locked_region = None;
            last_search = None;
            miss_streak = 0;
            announced_waiting = false;
        }

        if let Some(region) = locked_region {
            match scan_region(&ocr, region, cfg.scale, cfg.debug) {
                Ok(scan) => {
                    if let Some(found) = scan.hit.filter(|found| {
                        locked_client.is_none_or(|window| window.owns_point(found.x, found.y))
                    }) {
                        hit = Some(found);
                        miss_streak = 0;
                        announced_waiting = false;
                    } else {
                        miss_streak += 1;
                        if auto_mode && miss_streak >= MISS_BEFORE_RELOCATE {
                            if cfg.debug {
                                println!("锁定区域连续未命中，重新自动定位...");
                            }
                            locked_region = None;
                            locked_client = None;
                            miss_streak = 0;
                            announced_waiting = false;
                        }
                    }
                }
                Err(err) => {
                    // 单帧失败不应导致程序退出：打印后继续监控。
                    eprintln!("  检测出错: {err:#}");
                    miss_streak += 1;
                    if auto_mode && miss_streak >= MISS_BEFORE_RELOCATE {
                        locked_region = None;
                        locked_client = None;
                        miss_streak = 0;
                    }
                }
            }
        } else if auto_mode {
            let due = last_search
                .map(|time| time.elapsed() >= SEARCH_THROTTLE)
                .unwrap_or(true);
            if due {
                last_search = Some(Instant::now());
                let client = autofind::league_client();
                match auto_search_area(&client) {
                    Ok(Some(area)) => {
                        if announced_hidden && client.visible.is_some() {
                            println!("客户端窗口已恢复可见，继续检测。");
                        }
                        announced_hidden = false;
                        match ocr.scan(area, 1, ocr::MatchMode::Locate, cfg.debug) {
                            Ok(scan) => {
                                print_debug_lines(&scan, cfg.debug);
                                if let Some(found) = scan.hit.filter(|found| {
                                    client.visible.is_none_or(|window| {
                                        window.owns_point(found.x, found.y)
                                    })
                                }) {
                                    let region = expand_region(found.rect);
                                    println!(
                                        "[{}] 自动定位到「接受」({}, {})，监控区域 x={} y={} w={} h={}",
                                        chrono::Local::now().format("%H:%M:%S"),
                                        found.x,
                                        found.y,
                                        region.x,
                                        region.y,
                                        region.w,
                                        region.h
                                    );
                                    locked_region = Some(region);
                                    locked_client = client.visible;
                                    hit = Some(found);
                                    miss_streak = 0;
                                    announced_waiting = false;
                                } else if !announced_waiting {
                                    println!(
                                        "[{}] 等待「接受」按钮出现...",
                                        chrono::Local::now().format("%H:%M:%S")
                                    );
                                    announced_waiting = true;
                                }
                            }
                            Err(err) => eprintln!("  自动搜索出错: {err:#}"),
                        }
                    }
                    // 客户端在运行但窗口不可见：不要退回到全屏，避免误点其它程序的「接受」。
                    Ok(None) => {
                        if let Some(window) = client.restorable {
                            if !window.restore() && cfg.debug {
                                eprintln!("  无法提交客户端窗口恢复请求，将重试");
                            }
                        }
                        if !announced_hidden {
                            println!(
                                "[{}] 客户端窗口当前不可见，等待自动恢复...",
                                chrono::Local::now().format("%H:%M:%S")
                            );
                            announced_hidden = true;
                            announced_waiting = false;
                        }
                    }
                    Err(err) => eprintln!("  自动搜索出错: {err:#}"),
                }
            }
        }

        if let Some(found) = hit {
            let cooling = last_click
                .map(|time| time.elapsed() < cfg.cooldown)
                .unwrap_or(false);
            if cooling {
                if cfg.debug {
                    println!("  命中「接受」，但仍在点击冷却中");
                }
            } else {
                println!(
                    "[{}] 找到「接受」({}, {})",
                    chrono::Local::now().format("%H:%M:%S"),
                    found.x,
                    found.y
                );
                if cfg.dry_run {
                    println!("  [dry-run] 未点击");
                } else {
                    match click::click_at(found, locked_client, cfg.debug) {
                        Ok(()) => {
                            println!("  已发送「接受」点击");
                            last_click = Some(Instant::now());
                        }
                        Err(err) => eprintln!("  点击失败: {err:#}"),
                    }
                }
                if cfg.once {
                    break;
                }
            }
        } else if cfg.once {
            if cfg.debug {
                println!(
                    "[{}] 未检测到「接受」",
                    chrono::Local::now().format("%H:%M:%S")
                );
            }
            break;
        }

        let elapsed = started.elapsed();
        if sleep_interruptible(cfg.interval.saturating_sub(elapsed)) {
            break;
        }
    }

    unsafe {
        let _ = UnregisterHotKey(None, HOTKEY_ID);
    }
    println!("\n已停止。");
    Ok(())
}

/// 先按首选倍数识别；失败时换用其它倍数再试。
/// Windows OCR 对某些放大后的文字会整行漏检，多试一个倍数能明显提高稳定性。
fn scan_region(
    ocr: &ocr::Ocr,
    region: Region,
    preferred_scale: i32,
    debug: bool,
) -> Result<ocr::Scan> {
    let mut scales = Vec::with_capacity(3);
    for scale in [preferred_scale, 1, 3] {
        if (1..=4).contains(&scale) && !scales.contains(&scale) {
            scales.push(scale);
        }
    }
    // 大区域反复尝试多个倍数代价较高；自动定位出的小区域才做回退。
    if region.w as i64 * region.h as i64 > 600_000 {
        scales.truncate(1);
    }

    let mut last_scan: Option<ocr::Scan> = None;
    let mut last_error: Option<anyhow::Error> = None;
    for scale in scales {
        match ocr.scan(region, scale, ocr::MatchMode::Monitor, debug) {
            Ok(scan) => {
                if scan.hit.is_some() {
                    print_debug_lines(&scan, debug);
                    return Ok(scan);
                }
                last_scan = Some(scan);
            }
            Err(err) => last_error = Some(err),
        }
    }

    if let Some(scan) = last_scan {
        print_debug_lines(&scan, debug);
        Ok(scan)
    } else {
        Err(last_error.unwrap_or_else(|| anyhow!("OCR 扫描失败")))
    }
}

fn print_debug_lines(scan: &ocr::Scan, debug: bool) {
    if !debug {
        return;
    }
    if scan.lines.is_empty() {
        println!("  未识别到文字");
    } else {
        for line in &scan.lines {
            println!("  识别: {line:?}");
        }
    }
}

/// 返回本轮 OCR 的搜索范围；`None` 表示客户端在运行但窗口不可见。
fn auto_search_area(client: &autofind::ClientInfo) -> Result<Option<Region>> {
    if let Some(region) = client.visible.and_then(|window| clamp_to_screen(window.region)) {
        return Ok(Some(region));
    }
    if client.running {
        return Ok(None);
    }
    let (vx, vy, vw, vh) = virtual_screen();
    if vw <= 0 || vh <= 0 {
        bail!("无法获取屏幕尺寸");
    }
    Ok(Some(Region {
        x: vx,
        y: vy,
        w: vw,
        h: vh,
    }))
}

/// 在命中文字周围扩展出监控区域，避免按钮位置轻微抖动导致漏检。
fn expand_region(rect: Region) -> Region {
    let padding = (rect.h * 2).max(40);
    let expanded = Region {
        x: rect.x - padding,
        y: rect.y - padding,
        w: rect.w + padding * 2,
        h: rect.h + padding * 2,
    };
    clamp_to_screen(expanded).unwrap_or(expanded)
}

fn parse_region(value: &str) -> Result<Region> {
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        bail!("--region 格式应为 x,y,w,h，例如 100,100,300,120");
    }
    let nums: Vec<i32> = parts
        .iter()
        .map(|p| p.parse::<i32>())
        .collect::<std::result::Result<_, _>>()
        .context("--region 需要四个整数")?;
    let region = Region {
        x: nums[0],
        y: nums[1],
        w: nums[2],
        h: nums[3],
    };
    if region.w < 10 || region.h < 10 {
        bail!("--region 的宽高至少为 10");
    }
    Ok(region)
}

fn clamp_to_screen(region: Region) -> Option<Region> {
    let (vx, vy, vw, vh) = virtual_screen();
    let left = region.x.max(vx);
    let top = region.y.max(vy);
    let right = region.right().min(vx + vw);
    let bottom = region.bottom().min(vy + vh);
    if right - left < 10 || bottom - top < 10 {
        return None;
    }
    Some(Region {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    })
}

fn validate_region(region: Region) -> Result<Region> {
    let Some(clamped) = clamp_to_screen(region) else {
        bail!("监控区域不在屏幕范围内或太小");
    };
    if clamped.x != region.x
        || clamped.y != region.y
        || clamped.w != region.w
        || clamped.h != region.h
    {
        println!("提示: 监控区域已裁剪到屏幕范围内");
    }
    Ok(clamped)
}

pub fn virtual_screen() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn countdown(secs: u64) {
    if secs == 0 {
        return;
    }
    println!("{secs} 秒后开始框选区域...");
    for i in (1..=secs).rev() {
        println!("  {i}...");
        if sleep_interruptible(Duration::from_secs(1)) {
            return;
        }
    }
}

fn should_stop() -> bool {
    if STOP.load(Ordering::SeqCst) {
        return true;
    }
    // 每轮顺手处理线程消息，用于响应全局热键。
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_HOTKEY && msg.wParam.0 == HOTKEY_ID as usize {
                return true;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    false
}

fn sleep_interruptible(duration: Duration) -> bool {
    let end = Instant::now() + duration;
    loop {
        if should_stop() {
            return true;
        }
        let now = Instant::now();
        if now >= end {
            return false;
        }
        std::thread::sleep((end - now).min(Duration::from_millis(100)));
    }
}

fn register_stop_hotkey() -> Option<&'static str> {
    let combos: [(HOT_KEY_MODIFIERS, u32, &'static str); 3] = [
        (MOD_CONTROL | MOD_ALT, VT_Q, "Ctrl+Alt+Q"),
        (MOD_CONTROL | MOD_ALT, VK_F10.0 as u32, "Ctrl+Alt+F10"),
        (MOD_CONTROL | MOD_ALT | MOD_SHIFT, VT_Q, "Ctrl+Alt+Shift+Q"),
    ];
    for (modifiers, vk, name) in combos {
        if unsafe { RegisterHotKey(None, HOTKEY_ID, modifiers, vk) }.is_ok() {
            return Some(name);
        }
    }
    None
}

fn acquire_single_instance() -> Result<()> {
    unsafe {
        let _handle = CreateMutexW(None, true, w!("Local\\LolAcceptClicker"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            println!("已有另一个实例在运行，本次退出。");
            std::process::exit(0);
        }
        // 句柄在进程退出前保持打开，即可保证同一时间只有一个实例。
    }
    Ok(())
}

fn pause_if_double_clicked() {
    // 双击 exe 启动时控制台通常只附着当前进程；此时让用户看清错误信息。
    unsafe {
        let mut pids = [0u32; 2];
        let count = GetConsoleProcessList(&mut pids);
        if count <= 1 && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            println!("\n按回车键退出...");
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
        }
    }
}
