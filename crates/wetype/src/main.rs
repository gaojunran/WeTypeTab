#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod platform;
mod ui;

use tokio::sync::watch;
use wetype_core::{Dict, Engine, PINYIN_DICT, RADICAL_DICT};

#[cfg(target_os = "macos")]
use nsh_platform_macos as nsh;
#[cfg(target_os = "windows")]
use nsh_platform_windows as nsh;

/// 浮窗是覆盖层窗口（透明、点击穿透、不抢焦点），托盘菜单需要 application
const CAPABILITIES: &str = r#"{ "windows": { "overlay": true }, "application": true }"#;

fn main() -> std::process::ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let scheme = platform::scheme();
    log::info!("scheme: {scheme:?}");
    let (overlay, receiver) = watch::channel(None);
    ui::OVERLAY.set(receiver).expect("set once");
    if let Err(err) = platform::start(Engine::new(Dict::load(RADICAL_DICT, PINYIN_DICT, scheme)), overlay) {
        log::error!("{err}");
        return std::process::ExitCode::FAILURE;
    }
    nsh::run_app(
        nsh::AppSource::Rust(nsh::Root::of::<ui::App>().capabilities_json(CAPABILITIES)),
        nsh::AppOptions {
            title: "WeTypeTab".to_owned(),
            #[cfg(target_os = "windows")]
            app_id: "io.github.gaojunran.WeTypeTab".to_owned(),
            #[cfg(target_os = "macos")]
            activation_policy: nsh::ActivationPolicy::Accessory,
            ..Default::default()
        },
    )
}
