//! 平台层与引擎之间的约定。每个平台实现 [`Platform`] 和 `start`：
//! 在自己的线程上拦截按键，交给 [`Driver::on_key`] 决定是否吞掉。

use std::sync::{Arc, Mutex};

use tokio::sync::watch;
use wetype_core::{Effect, Engine, Key};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
pub use macos::{scheme, start};
#[cfg(target_os = "windows")]
pub use windows::{scheme, start};

/// 屏幕坐标（逻辑点，主屏左上角为原点，y 向下），与 NSH 的 `set_bounds` 一致
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 浮窗要显示的内容；`None` 表示收起
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    /// 前面音节已选的字
    pub chosen: String,
    pub aux: String,
    pub items: Vec<char>,
    pub highlight: usize,
    /// 输入法候选窗的位置，浮窗显示在它上方
    pub anchor: Rect,
}

pub trait Platform: Send + Sync + 'static {
    /// 输入法候选窗可见时返回其位置；在按键钩子里同步调用，必须很快
    fn candidate_window(&self) -> Option<Rect>;
    /// 焦点输入框里光标前的文本（含输入法正在组字的拼音）。只在按 Tab 时在钩子里调用，需要超时保护
    fn text_before_caret(&self) -> Option<String>;
    /// 取消输入法当前的输入，再把 `text` 输入到当前应用。在独立线程上调用，可阻塞；
    /// 发出的按键必须带标记，让自己的钩子忽略
    fn cancel_composition(&self);
    fn type_text(&self, text: &str);
}

pub struct Driver<P> {
    engine: Mutex<Engine>,
    platform: P,
    overlay: watch::Sender<Option<Overlay>>,
}

impl<P: Platform> Driver<P> {
    pub fn new(engine: Engine, platform: P, overlay: watch::Sender<Option<Overlay>>) -> Arc<Self> {
        Arc::new(Driver { engine: Mutex::new(engine), platform, overlay })
    }

    /// 按键钩子收到一次按下（已排除自己发出的按键和带 ⌘ / Ctrl / Alt / Win 的组合键）。返回是否吞掉
    pub fn on_key(self: &Arc<Self>, key: Key) -> bool {
        let mut engine = self.engine.lock().unwrap();
        let active = engine.active();
        // 未进入辅助码模式时只关心 Tab，其他键不碰 AX / UIA，保证打字不受影响
        if !active && key != Key::Tab {
            return false;
        }
        let anchor = self.platform.candidate_window();
        let outcome = if active {
            engine.handle(key)
        } else {
            let text = anchor.and_then(|_| self.platform.text_before_caret());
            let outcome = text.as_deref().and_then(|text| engine.enter(text));
            log::debug!("tab: anchor {anchor:?} text {text:?} -> entered {}", outcome.is_some());
            outcome.unwrap_or_default()
        };
        log::debug!("key {key:?} -> {outcome:?}");
        drop(engine);
        match outcome.effect {
            Some(Effect::Show { chosen, aux, items, highlight }) => match anchor {
                Some(anchor) => self.overlay.send_replace(Some(Overlay { chosen, aux, items, highlight, anchor })),
                None => None,
            },
            Some(Effect::Hide) => self.overlay.send_replace(None),
            Some(Effect::Commit { before, text }) => {
                self.overlay.send_replace(None);
                let driver = self.clone();
                std::thread::spawn(move || driver.commit(&before, &text));
                None
            }
            None => None,
        };
        outcome.swallow
    }

    /// 取消组字会把已在输入法里选好的字（如「辅助ma」里的「辅助」）一并丢掉：
    /// 取消后再读一次光标前文本，`before` 多出来的部分就是它们，与选中的字一起上屏
    fn commit(&self, before: &str, text: &str) {
        self.platform.cancel_composition();
        let after = self.platform.text_before_caret().unwrap_or_default();
        let selected = before.strip_prefix(after.as_str()).unwrap_or_else(|| {
            log::warn!("text after cancel {after:?} is not a prefix of {before:?}");
            ""
        });
        log::info!("commit {selected:?} + {text:?}");
        self.platform.type_text(&format!("{selected}{text}"));
    }

    /// 定时调用（约 200ms）：辅助码模式下候选窗被外部关闭（点击别处、切换应用）时收起浮窗
    pub fn tick(&self) {
        let mut engine = self.engine.lock().unwrap();
        if engine.active() && self.platform.candidate_window().is_none() {
            log::info!("candidate window closed, leaving aux mode");
            engine.exit();
            self.overlay.send_replace(None);
        }
    }
}
