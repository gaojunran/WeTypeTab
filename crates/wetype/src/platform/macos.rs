//! macOS 平台层：CGEventTap 拦截按键，Accessibility 读取 WeType 候选窗。

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::Duration;

use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_application_services::{
    AXError, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFMachPort, CFRange, CFRetained, CFRunLoop, CFString, CFType, CGPoint, CGSize,
    ConcreteType, kCFBooleanTrue, kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy,
    CGEventType,
};
use objc2_foundation::NSString;
use tokio::sync::watch;
use wetype_core::{Engine, Key, Scheme};

use super::{Driver, Overlay, Platform, Rect};

const WE_TYPE_BUNDLE_ID: &str = "com.tencent.inputmethod.wetype";
/// 标记自己发出的按键，避免被钩子再次拦截
const SYNTHETIC_MARK: i64 = 0x5754_5244;
const TAB_KEYCODE: u16 = 48;
const SPACE_KEYCODE: u16 = 49;
const DELETE_KEYCODE: u16 = 51;
const LEFT_KEYCODE: u16 = 123;
const RIGHT_KEYCODE: u16 = 124;
const DOWN_KEYCODE: u16 = 125;
const UP_KEYCODE: u16 = 126;
const ESC_KEYCODE: u16 = 53;
/// 数字键 1-9 的虚拟键码
const DIGIT_KEYCODES: [u16; 9] = [18, 19, 20, 21, 23, 22, 26, 28, 25];

static DRIVER: OnceLock<Arc<Driver<MacPlatform>>> = OnceLock::new();

thread_local! {
    /// tap 只在创建它的线程（run loop 线程）上重新启用；CFMachPort 不是 Send + Sync
    static TAP: RefCell<Option<CFRetained<CFMachPort>>> = const { RefCell::new(None) };
}

struct MacPlatform;

impl Platform for MacPlatform {
    fn candidate_window(&self) -> Option<Rect> {
        candidate_window()
    }

    fn text_before_caret(&self) -> Option<String> {
        text_before_caret()
    }

    fn cancel_composition(&self) {
        post_key(ESC_KEYCODE, None);
        thread::sleep(Duration::from_millis(30));
    }

    fn type_text(&self, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        post_key(0, Some(&units));
    }
}

pub fn scheme() -> Scheme {
    let input = we_type_setting("InputScheme");
    let shuangpin = we_type_setting("ShuangpinScheme");
    log::info!("WeType settings: InputScheme={input:?}, ShuangpinScheme={shuangpin:?}");
    if input == Some(1) && shuangpin == Some(3) { Scheme::Xiaohe } else { Scheme::Pinyin }
}

pub fn start(engine: Engine, overlay: watch::Sender<Option<Overlay>>) -> Result<(), String> {
    let prompt = unsafe { kAXTrustedCheckOptionPrompt };
    let trusted = unsafe { kCFBooleanTrue }.expect("kCFBooleanTrue is non-null");
    let options = CFDictionary::<CFString, CFBoolean>::from_slices(&[prompt], &[trusted]);
    if !unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) } {
        return Err("需要辅助功能权限，授权后重新运行".to_owned());
    }

    let driver = Driver::new(engine, MacPlatform, overlay);
    DRIVER.set(driver.clone()).map_err(|_| "start called twice".to_owned())?;

    let (ready, created) = mpsc::channel::<Result<(), String>>();
    let _ = thread::spawn(move || {
        let Some(tap) = (unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                1u64 << CGEventType::KeyDown.0,
                Some(on_event),
                ptr::null_mut(),
            )
        }) else {
            let _ = ready.send(Err("创建 event tap 失败（需要辅助功能 / 输入监控权限）".to_owned()));
            return;
        };
        let run_loop = CFRunLoop::current().expect("CFRunLoopGetCurrent never returns null");
        let source = CFMachPort::new_run_loop_source(None, Some(&tap), 0).expect("run loop source is non-null");
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        TAP.with(|cell| *cell.borrow_mut() = Some(tap));
        let _ = ready.send(Ok(()));
        CFRunLoop::run();
    });
    created.recv().map_err(|_| "event tap thread exited".to_owned())??;

    let _ = thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(200));
            driver.tick();
        }
    });
    Ok(())
}

unsafe extern "C-unwind" fn on_event(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    _user_info: *mut c_void,
) -> *mut CGEvent {
    let passthrough = event.as_ptr();
    if event_type == CGEventType::TapDisabledByTimeout || event_type == CGEventType::TapDisabledByUserInput {
        TAP.with(|cell| {
            if let Some(tap) = cell.borrow().as_ref() {
                CGEvent::tap_enable(tap, true);
            }
        });
        return passthrough;
    }
    if event_type != CGEventType::KeyDown {
        return passthrough;
    }

    let event = unsafe { event.as_ref() };
    if CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUserData) == SYNTHETIC_MARK {
        return passthrough;
    }
    let modifiers = CGEventFlags::MaskCommand | CGEventFlags::MaskControl | CGEventFlags::MaskAlternate;
    if CGEvent::flags(Some(event)).intersects(modifiers) {
        return passthrough;
    }

    let Some(driver) = DRIVER.get() else { return passthrough };
    if driver.on_key(key_from_event(event)) { ptr::null_mut() } else { passthrough }
}

fn key_from_event(event: &CGEvent) -> Key {
    let code = CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventKeycode) as u16;
    match code {
        TAB_KEYCODE => Key::Tab,
        ESC_KEYCODE => Key::Esc,
        DELETE_KEYCODE => Key::Backspace,
        SPACE_KEYCODE => Key::Space,
        LEFT_KEYCODE => Key::Left,
        RIGHT_KEYCODE => Key::Right,
        DOWN_KEYCODE => Key::Down,
        UP_KEYCODE => Key::Up,
        _ => match DIGIT_KEYCODES.iter().position(|&digit| digit == code) {
            Some(index) => Key::Digit(index as u8 + 1),
            None => {
                let mut buffer = [0u16; 2];
                let mut length = 0;
                unsafe {
                    CGEvent::keyboard_get_unicode_string(
                        Some(event),
                        buffer.len() as _,
                        &mut length,
                        buffer.as_mut_ptr(),
                    );
                }
                match char::from_u32(u32::from(buffer[0])) {
                    Some(letter) if length == 1 && letter.is_ascii_lowercase() => Key::Letter(letter),
                    _ => Key::Other,
                }
            }
        },
    }
}

fn post_key(keycode: u16, text: Option<&[u16]>) {
    for down in [true, false] {
        let Some(event) = CGEvent::new_keyboard_event(None, keycode, down) else { return };
        if let Some(text) = text {
            unsafe { CGEvent::keyboard_set_unicode_string(Some(&event), text.len() as _, text.as_ptr()) };
        }
        CGEvent::set_flags(Some(&event), CGEventFlags::empty());
        CGEvent::set_integer_value_field(Some(&event), CGEventField::EventSourceUserData, SYNTHETIC_MARK);
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
    }
}

/// 读 WeType 的 MMKV 设置：前 4 字节是有效长度，之后是 `key 长度 + key + value 长度 + value`，同名 key 最后一次生效
fn we_type_setting(key: &str) -> Option<u8> {
    let path = std::env::var("HOME").ok()? + "/Library/Application Support/WeType/mmkv/wetype.settings";
    let file = std::fs::read(path).ok()?;
    let size = u32::from_le_bytes(file.get(..4)?.try_into().ok()?) as usize;
    let data = &file[4..(4 + size).min(file.len())];
    let mut pattern = vec![key.len() as u8];
    pattern.extend_from_slice(key.as_bytes());
    let end = data.windows(pattern.len()).rposition(|window| window == pattern)? + pattern.len();
    if data.get(end) != Some(&1) {
        return None;
    }
    data.get(end + 1).copied()
}

fn candidate_window() -> Option<Rect> {
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(WE_TYPE_BUNDLE_ID));
    let pid = running.firstObject()?.processIdentifier();
    let application = unsafe { AXUIElement::new_application(pid) };
    let windows: CFRetained<CFArray> = ax_attribute(&application, "AXWindows")?;
    // AXWindows 是 AXUIElement 数组，泛型信息由我们自己补上
    let window = unsafe { windows.cast_unchecked::<AXUIElement>() }.get(0)?;
    let position: CFRetained<AXValue> = ax_attribute(&window, "AXPosition")?;
    let size: CFRetained<AXValue> = ax_attribute(&window, "AXSize")?;

    let mut origin = CGPoint::ZERO;
    let mut extent = CGSize::ZERO;
    unsafe {
        if !position.value(AXValueType::CGPoint, NonNull::from(&mut origin).cast())
            || !size.value(AXValueType::CGSize, NonNull::from(&mut extent).cast())
        {
            return None;
        }
    }
    Some(Rect { x: origin.x as f32, y: origin.y as f32, width: extent.width as f32, height: extent.height as f32 })
}

/// 前台应用焦点元素的 `AXValue` 中光标之前的部分。输入法正在组字的拼音也写在 `AXValue` 里
/// （如 `辅助ma`、双拼的 `fu'vu'ma`），而 `AXMarkedTextRange` 通常为空，所以只能从光标往前取。
/// 系统级的 `AXFocusedUIElement` 在部分应用里读不到，故从前台应用取
/// 焦点元素。
fn text_before_caret() -> Option<String> {
    let pid = NSWorkspace::sharedWorkspace().frontmostApplication()?.processIdentifier();
    let application = unsafe { AXUIElement::new_application(pid) };
    // 钩子里同步调用，目标应用卡住时不能让打字跟着卡
    unsafe { application.set_messaging_timeout(0.1) };
    let focused: CFRetained<AXUIElement> = ax_attribute(&application, "AXFocusedUIElement")?;
    let value: CFRetained<CFString> = ax_attribute(&focused, "AXValue")?;
    let selection: CFRetained<AXValue> = ax_attribute(&focused, "AXSelectedTextRange")?;
    let mut range = CFRange { location: 0, length: 0 };
    if !unsafe { selection.value(AXValueType::CFRange, NonNull::from(&mut range).cast()) } {
        return None;
    }
    // AX 的位置以 UTF-16 码元计
    let units: Vec<u16> = value.to_string().encode_utf16().take(range.location.max(0) as usize).collect();
    Some(String::from_utf16_lossy(&units))
}

fn ax_attribute<T: ConcreteType>(element: &AXUIElement, name: &'static str) -> Option<CFRetained<T>> {
    let attribute = CFString::from_static_str(name);
    let mut value: *const CFType = ptr::null();
    let error = unsafe { element.copy_attribute_value(&attribute, NonNull::from(&mut value)) };
    if error != AXError::Success {
        return None;
    }
    // AX 的 Copy 规则返回 +1 引用
    let value = NonNull::new(value.cast_mut())?;
    unsafe { CFRetained::from_raw(value) }.downcast().ok()
}
