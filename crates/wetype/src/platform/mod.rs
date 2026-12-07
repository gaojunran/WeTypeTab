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
    /// 取消输入法当前的输入，再把 `text` 输入到当前应用。在独立线程上调用，可阻塞；
    /// 发出的按键必须带标记，让自己的钩子忽略
    fn commit(&self, text: &str);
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
        let anchor = self.platform.candidate_window();
        let mut engine = self.engine.lock().unwrap();
        let outcome = engine.handle(key, anchor.is_some());
        log::debug!("key {key:?} typed {:?} anchor {anchor:?} -> {outcome:?}", engine.typed());
        drop(engine);
        match outcome.effect {
            Some(Effect::Show { chosen, aux, items, highlight }) => match anchor {
                Some(anchor) => self.overlay.send_replace(Some(Overlay { chosen, aux, items, highlight, anchor })),
                None => None,
            },
            Some(Effect::Hide) => self.overlay.send_replace(None),
            Some(Effect::Commit(text)) => {
                self.overlay.send_replace(None);
                let driver = self.clone();
                std::thread::spawn(move || driver.platform.commit(&text));
                None
            }
            None => None,
        };
        outcome.swallow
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
