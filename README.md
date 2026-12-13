# LOL 自动接受匹配（Rust 版）

自动识别并点击英雄联盟的「接受」按钮。默认**自动寻找按钮区域**，无需手动框选。

相比旧的 Python 版本，这一版使用 Rust + Windows 原生 OCR：

- 自动定位英雄联盟客户端窗口，并在其中查找「接受」按钮
- 不需要下载 OCR 模型，exe 约 450 KB，启动快
- 不依赖 Python、onnxruntime、pyautogui
- 找到按钮后每 1 秒检测一次，更不容易错过接受窗口
- 识别失败时自动尝试其它截图倍数，降低漏检
- 支持多显示器、高 DPI 缩放，截图坐标与实际点击坐标一致
- 单帧识别失败不会退出，自动继续监控
- 客户端窗口移动或连续 3 次未命中时，自动重新定位
- 支持 Ctrl+Alt+Q 全局停止热键（被占用时自动换用备用组合）
- 同一时间只允许运行一个实例

## 使用方法

1. 从 [Releases](https://github.com/i-zrhe2016/lol-accept-clicker/releases) 下载最新 `lol-accept.exe`
2. 运行 exe（建议让英雄联盟客户端保持可见，不要被其他窗口完全遮挡）
3. 程序会自动找到客户端窗口并等待「接受」按钮出现。自动模式会尝试恢复最小化或隐藏的客户端主窗口，窗口可见后继续检测。
4. 识别到「接受」后自动点击；点击后冷却 5 秒
5. 按 `Ctrl+Alt+Q` 或控制台 `Ctrl+C` 停止

如果自动定位不理想，可以改用手动框选：

```powershell
.\lol-accept.exe --manual
```

> 需要系统安装「中文(简体)」的 OCR 语言包。中文版 Windows 10/11 通常已自带；
> 可在「设置 → 时间和语言 → 语言」中确认。运行 `lol-accept.exe --selftest` 可快速自检。

## 命令行选项

```text
lol-accept [选项]

  --region x,y,w,h   直接指定监控区域（跳过自动/手动选区域）
  --manual           手动框选监控区域（旧模式）
  --auto             自动寻找区域（默认）
  --interval <毫秒>   找到区域后的检测间隔，默认 1000
  --cooldown <毫秒>   点击后冷却时间，默认 5000
  --scale <1-4>     区域截图放大倍数，默认 1（失败时会自动尝试其它倍数）
  --debug            打印每一帧识别到的文字
  --once             只检测/查找一次后退出
  --dry-run          只检测不点击（配合 --once 测试）
  --selftest         离屏自检 OCR（不弹窗、不截图、不点击）
  --test-window      显示集成测试窗口（内部测试用）
  --dump-capture <文件>  保存一次截图（配合 --region）
  --ocr-image <文件>  对 32 位 BMP 做一次 OCR
  --no-countdown     手动模式下跳过框选前的倒计时
  -h, --help         显示帮助
```

示例：不点击、只检查自动定位是否成功：

```powershell
.\lol-accept.exe --once --dry-run --debug
```

## 本地构建

安装 [Rust](https://rustup.rs)（Windows 默认使用 MSVC 工具链，需要安装 Visual Studio Build Tools 的 C++ 组件）后：

```powershell
cargo build --release
```

生成 `target\release\lol-accept.exe`。也可以双击 `build.bat`，会自动复制到 `dist\`。

## 自检

```powershell
cargo run --release -- --selftest
```

自检会离屏绘制「接受」文字并交给 Windows OCR，全程不弹窗、不截图。
`cargo test` 还包含文字匹配和区域合并的单元测试。

## 常见问题

- **点击无效**：英雄联盟客户端以管理员身份运行时，本工具也需要以管理员身份运行（Windows 的权限隔离会拦截低权限进程的模拟输入）。
- **识别不到**：先用 `--selftest` 确认 OCR 语言包正常，再用 `--debug` 查看识别结果。如果客户端被其他窗口遮挡，请手动将客户端移到前面。也可以用 `--manual` 框选按钮附近区域。
- **客户端最小化或隐藏**：自动模式会尝试恢复客户端主窗口并继续检测。窗口恢复前会暂停截图和点击。
- **全屏游戏**：请使用「无边框」窗口模式；独占全屏下系统截图可能为黑屏。接受按钮位于游戏客户端窗口，正常窗口模式下没有问题。

## 旧版

Python 版本保留在 [`legacy/accept_clicker.py`](legacy/accept_clicker.py)，仅作参考，不再维护。