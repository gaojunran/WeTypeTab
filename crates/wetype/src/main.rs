#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
compile_error!("WeTypeTab 只支持 macOS 和 Windows；其他平台只能测试 wetype-core");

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
    // Windows 的 GUI 程序没有控制台，日志写到临时目录
    let log = std::env::temp_dir().join("WeTypeTab.log");
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,WeTypeTab=debug"))
        .target(env_logger::Target::Pipe(Box::new(std::fs::File::create(&log).expect("create log file"))))
        .init();
    eprintln!("log: {}", log.display());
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
