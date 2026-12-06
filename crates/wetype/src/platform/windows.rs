use std::mem::size_of;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use tokio::sync::watch;
use wetype_core::{Engine, Key, Scheme};
use windows::Win32::Foundation::{LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    VK_SPACE, VK_TAB,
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

struct WinPlatform;

pub fn scheme() -> Scheme {
    // Windows 版双拼设置位置未知：不在 %APPDATA%\Tencent\WeType\MMKV，
    // 可能在 %USERPROFILE%\AppData\LocalLow\Tencent\WeType\ServerKvDir（LevelDB，未验证）
    Scheme::Pinyin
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
    // 带 Ctrl / Alt / Win 的组合键留给系统和应用
    if held(VK_CONTROL) || held(VK_MENU) || held(VK_LWIN) || held(VK_RWIN) {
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

    fn commit(&self, char: char) {
        let esc = [key(VK_ESCAPE.0, 0, KEYBD_EVENT_FLAGS::default()), key(VK_ESCAPE.0, 0, KEYEVENTF_KEYUP)];
        let sent = unsafe { SendInput(&esc, size_of::<INPUT>() as i32) };
        if sent < esc.len() as u32 {
            log::warn!("SendInput 取消组合：只注入 {sent}/{} 个事件", esc.len());
        }
        // 等输入法处理完 Esc；若它仍拦截 Unicode 输入，退路是剪贴板 + Ctrl+V（未实现）
        std::thread::sleep(Duration::from_millis(30));

        let mut buf = [0u16; 2];
        let units = char.encode_utf16(&mut buf);
        let mut inputs = Vec::with_capacity(units.len() * 2);
        for &unit in units.iter() {
            inputs.push(key(0, unit, KEYEVENTF_UNICODE));
            inputs.push(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        if sent < inputs.len() as u32 {
            log::warn!("SendInput 输入 {char:?}：只注入 {sent}/{} 个事件", inputs.len());
        }
        log::info!("commit {char:?}");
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
