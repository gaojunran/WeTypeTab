//! 浮窗：仿微信输入法候选条，显示在其候选窗上方。由 NSH 绘制，macOS 与 Windows 共用。

use std::sync::OnceLock;

use nsh_core::desktop::{MenuRole, QuitMode, SizeToContent, WindowAttributes, WindowFrame, WindowKind};
use nsh_core::element::desktop::{MenuItem, current_window, set_quit_mode, set_tray, tray, window};
use nsh_core::prelude::*;
use tokio::sync::watch;

use crate::platform::Overlay;

/// 平台层写入、界面读取的浮窗内容
pub static OVERLAY: OnceLock<watch::Receiver<Option<Overlay>>> = OnceLock::new();

const HEIGHT: f32 = 34.0;
/// 微信输入法 Assets.car 中的 bg03
const GREEN: AdaptiveColor = AdaptiveColor::rgb(0x00B176, 0x00A86F);

#[component]
pub fn App() -> impl IntoElement {
    set_quit_mode(QuitMode::Explicit);
    set_tray(tray().tooltip("WeTypeTab").menu([MenuItem::role(MenuRole::Quit)]));

    let overlay = signal(None::<Overlay>);
    let mut receiver = OVERLAY.get().expect("OVERLAY is set before the app runs").clone();
    spawn(async move {
        while receiver.changed().await.is_ok() {
            let next = receiver.borrow_and_update().clone();
            log::debug!("overlay {next:?}");
            overlay.set(next);
        }
    });

    let mut attributes = WindowAttributes::default();
    attributes.size_to_content = Some(SizeToContent::Width);
    window()
        .id("overlay")
        .kind(WindowKind::Overlay)
        .attributes(attributes)
        .default_size(size(px(1.0), px(HEIGHT)))
        .open(move || overlay.with(Option::is_some))
        .content(move || {
            let win = current_window();
            effect(move || {
                if let Some(anchor) = overlay.with(|o| o.as_ref().map(|o| o.anchor)) {
                    win.set_bounds(WindowFrame {
                        x: Some(px(anchor.x)),
                        y: Some(px(anchor.y - HEIGHT - 4.0)),
                        ..Default::default()
                    });
                }
            });
            dynamic(move || overlay.get().map(bar))
        })
}

fn bar(Overlay { chosen, aux, items, .. }: Overlay) -> impl IntoElement {
    let secondary = AdaptiveColor::new(rgba(0x00000066), rgba(0xFFFFFF73));
    let label = |content: String, color: AdaptiveColor, size: f32| text(content).text_color(color).text_size(px(size));
    let pill = || view().flex_row().items_center().gap(px(3.0)).px(px(7.0)).py(px(3.0)).rounded(px(7.0));
    let candidates: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(index, char)| {
            let first = index == 0;
            pill()
                .bg(if first { GREEN } else { AdaptiveColor::TRANSPARENT })
                .child(label(
                    format!("{}", index + 1),
                    if first { AdaptiveColor::new(rgba(0xFFFFFFD9), rgba(0xFFFFFFD9)) } else { secondary },
                    13.0,
                ))
                .child(label(
                    char.to_string(),
                    if first {
                        AdaptiveColor::rgb(0xFFFFFF, 0xFFFFFF)
                    } else {
                        AdaptiveColor::new(rgba(0x000000E0), rgba(0xFFFFFFEB))
                    },
                    16.0,
                ))
        })
        .collect();
    view()
        .flex_row()
        .items_center()
        .gap(px(1.0))
        .h(px(HEIGHT))
        .p(px(4.0))
        .rounded(px(10.0))
        .border(px(1.0))
        .border_color(AdaptiveColor::new(rgba(0x00000014), rgba(0xFFFFFF1F)))
        .bg(AdaptiveColor::rgb(0xFFFFFF, 0x1E1E1E))
        .child(pill().child(label(format!("⇥ {chosen}{aux}"), GREEN, 13.0)))
        .child(if candidates.is_empty() {
            vec![pill().child(label("无匹配".into(), secondary, 13.0))]
        } else {
            candidates
        })
}
