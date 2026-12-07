use std::mem::size_of;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use tokio::sync::watch;
use wetype_core::{Engine, Key, Scheme};
use windows::Win32::Foundation::{LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, TextPatternRangeEndpoint_End,
    TextPatternRangeEndpoint_Start, UIA_TextPatternId,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_LWIN, VK_MENU,
    VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, FindWindowW, GetMessageW, GetWindowRect, HC_ACTION, IsWindowVisible, KBDLLHOOKSTRUCT, MSG,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};
use windows::core::w;

use super::{Driver, Overlay, Platform, Rect};

/// 自己注入的按键的 `dwExtraInfo`，钩子据此忽略，避免递归
const MARK: usize = 0x5754_5244;

/// 钩子回调跑在安装钩子的线程上，只能通过全局变量拿到 `Driver`
static DRIVER: OnceLock<Arc<Driver<WinPlatform>>> = OnceLock::new();

/// UI Automation 工作线程的请求队列：每个请求带一个回复通道。
/// UIA 是跨进程 COM 调用，不放在低级键盘钩子的线程里做，钩子只带超时地等结果
static UIA: OnceLock<mpsc::Sender<mpsc::Sender<Option<String>>>> = OnceLock::new();

struct WinPlatform;

/// 微信输入法把引擎设置存成 JSON，放在 LevelDB `ServerKvDir` 里：
/// `enable_double_pin_global` 是否双拼，`double_pin_solution` 为方案编号（3 = 小鹤，与 macOS 一致）。
/// 正在写的 `.log` 被独占锁住，通常读不到，就退回到 `.ldb`：编号最大的文件最新，
/// 文件内同一 key 的新版本排在前面，所以取第一处。
pub fn scheme() -> Scheme {
    let dir = std::env::var_os("USERPROFILE")
        .map(|home| std::path::Path::new(&home).join(r"AppData\LocalLow\Tencent\WeType\ServerKvDir"));
    let Some(dir) = dir else { return Scheme::Pinyin };
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    files.retain(|path| path.extension().is_some_and(|ext| ext == "ldb" || ext == "log"));
    // .log 排在同编号 .ldb 之前；编号大的在前
    files.sort_by(|a, b| b.file_stem().cmp(&a.file_stem()).then(b.extension().cmp(&a.extension())));

    let setting = files.iter().find_map(|path| {
        let bytes = std::fs::read(path).inspect_err(|err| log::debug!("skip {}: {err}", path.display())).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        let starts: Vec<_> = text.match_indices("\"double_pin_solution\":").map(|(i, _)| i).collect();
        let start = if path.extension().is_some_and(|ext| ext == "log") { starts.last() } else { starts.first() }?;
        let solution: String = text[start + 22..].chars().take_while(char::is_ascii_digit).collect();
        let record = &text[text[..*start].rfind("{\"cloud_engine_opt\"").unwrap_or(0)..*start];
        let double_pin = record.contains("\"enable_double_pin_global\":true");
        log::info!("WeType settings from {}: double_pin={double_pin}, solution={solution}", path.display());
        Some((double_pin, solution))
    });
    match setting {
        Some((true, solution)) if solution == "3" => Scheme::Xiaohe,
        Some(_) => Scheme::Pinyin,
        None => {
            log::warn!("WeType settings not found in {}", dir.display());
            Scheme::Pinyin
        }
    }
}

pub fn start(engine: Engine, overlay: watch::Sender<Option<Overlay>>) -> Result<(), String> {
    let driver = Driver::new(engine, WinPlatform, overlay);
    let _ = DRIVER.set(Arc::clone(&driver));

    let (ready, installed) = mpsc::channel();
    std::thread::spawn(move || {
        // 低级键盘钩子的回调在本线程执行，所以消息循环也必须在本线程
        let hook = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), None, 0) } {
            Ok(hook) => {
                let _ = ready.send(Ok(()));
                hook
            }
            Err(err) => {
                let _ = ready.send(Err(format!("SetWindowsHookExW 失败：{err}")));
                return;
            }
        };
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {}
        let _ = unsafe { UnhookWindowsHookEx(hook) };
    });

    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(200));
            driver.tick();
        }
    });

    installed.recv_timeout(Duration::from_secs(5)).map_err(|_| "安装键盘钩子超时".to_owned())?
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let pass = || unsafe { CallNextHookEx(None, code, wparam, lparam) };
    if code != HC_ACTION as i32 || !matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        return pass();
    }
    let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    if info.dwExtraInfo == MARK {
        return pass();
    }
    let held = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0;
    // 修饰键本身按下时还未计入 GetAsyncKeyState，单独放行且不改变状态，否则组合键的首键会让浮窗收起；
    // 带 Ctrl / Alt / Win 的组合键也原样交给系统和应用（如截图）
    let modifier = matches!(info.vkCode as u16, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5);
    if modifier || held(VK_CONTROL) || held(VK_MENU) || held(VK_LWIN) || held(VK_RWIN) {
        return pass();
    }
    let Some(driver) = DRIVER.get() else { return pass() };

    let key = match info.vkCode as u16 {
        // 大写字母不是拼音，Shift+字母 记为 Other
        vk @ 0x41..=0x5A if !held(VK_SHIFT) => Key::Letter(char::from(vk as u8).to_ascii_lowercase()),
        vk @ 0x31..=0x39 => Key::Digit((vk - 0x30) as u8),
        vk if vk == VK_SPACE.0 => Key::Space,
        vk if vk == VK_TAB.0 => Key::Tab,
        vk if vk == VK_ESCAPE.0 => Key::Esc,
        vk if vk == VK_BACK.0 => Key::Backspace,
        vk if vk == VK_LEFT.0 => Key::Left,
        vk if vk == VK_RIGHT.0 => Key::Right,
        vk if vk == VK_UP.0 => Key::Up,
        vk if vk == VK_DOWN.0 => Key::Down,
        _ => Key::Other,
    };
    if driver.on_key(key) { LRESULT(1) } else { pass() }
}

impl Platform for WinPlatform {
    fn candidate_window(&self) -> Option<Rect> {
        // 候选窗是 WeType 渲染进程的顶层窗口：空闲时隐藏，合成时可见
        let Ok(hwnd) = (unsafe { FindWindowW(w!("WeType.NativeCandidate.Direct2D.v2"), None) }) else {
            log::debug!("WeType 候选窗未找到");
            return None;
        };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
        // 进程是 Per-Monitor-V2 DPI 感知，取到的是物理像素；NSH 用逻辑点。
        // 混合 DPI 多显示器下可能偏移，因为 NSH 坐标以主屏为基准
        let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
        Some(Rect {
            x: rect.left as f32 / scale,
            y: rect.top as f32 / scale,
            width: (rect.right - rect.left) as f32 / scale,
            height: (rect.bottom - rect.top) as f32 / scale,
        })
    }

    fn text_before_caret(&self) -> Option<String> {
        let (reply, response) = mpsc::channel();
        UIA.get_or_init(uia_worker).send(reply).ok()?;
        response.recv_timeout(Duration::from_millis(150)).ok().flatten()
    }

    fn cancel_composition(&self) {
        let esc = [key(VK_ESCAPE.0, 0, KEYBD_EVENT_FLAGS::default()), key(VK_ESCAPE.0, 0, KEYEVENTF_KEYUP)];
        let sent = unsafe { SendInput(&esc, size_of::<INPUT>() as i32) };
        if sent < esc.len() as u32 {
            log::warn!("SendInput 取消组合：只注入 {sent}/{} 个事件", esc.len());
        }
        // 等输入法处理完 Esc；若它仍拦截 Unicode 输入，退路是剪贴板 + Ctrl+V（未实现）
        std::thread::sleep(Duration::from_millis(30));
    }

    fn type_text(&self, text: &str) {
        let inputs: Vec<_> = text
            .encode_utf16()
            .flat_map(|unit| [key(0, unit, KEYEVENTF_UNICODE), key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])
            .collect();
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        if sent < inputs.len() as u32 {
            log::warn!("SendInput 输入 {text:?}：只注入 {sent}/{} 个事件", inputs.len());
        }
    }
}

fn uia_worker() -> mpsc::Sender<mpsc::Sender<Option<String>>> {
    let (requests, receiver) = mpsc::channel::<mpsc::Sender<Option<String>>>();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let automation: Option<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .inspect_err(|err| log::error!("CoCreateInstance(CUIAutomation) 失败：{err}"))
            .ok();
        for reply in receiver {
            let text = automation.as_ref().and_then(|automation| {
                uia_text_before_caret(automation).inspect_err(|err| log::debug!("UIA 读光标前文本失败：{err}")).ok()
            });
            let _ = reply.send(text);
        }
    });
    requests
}

/// 焦点控件 TextPattern 的文档范围，终点移到选区（光标）起点，即光标前的文本
fn uia_text_before_caret(automation: &IUIAutomation) -> windows::core::Result<String> {
    unsafe {
        let pattern: IUIAutomationTextPattern =
            automation.GetFocusedElement()?.GetCurrentPatternAs(UIA_TextPatternId)?;
        let caret = pattern.GetSelection()?.GetElement(0)?;
        let range = pattern.DocumentRange()?;
        range.MoveEndpointByRange(TextPatternRangeEndpoint_End, &caret, TextPatternRangeEndpoint_Start)?;
        Ok(range.GetText(-1)?.to_string())
    }
}

/// 构造一次按键事件；`vk` 为 0 时用 `scan` 作为 Unicode 码元
fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MARK },
        },
    }
}
