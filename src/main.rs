#![recursion_limit = "1024"]
#![windows_subsystem = "windows"]

extern crate gpui_kit as gpui;

mod bridge;
mod chat;
mod config;
mod gguf;
mod gpu;
mod gui;
mod i18n;
mod log;
mod paths;
mod persona;
mod runtime;
mod server;
mod sysmon;
mod tools;
mod updater;
mod vision;

use config::Config;
use log::Logger;
use paths::AppPaths;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run_app() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let msg = format!("Snarta failed to start:\n\n{e}");
            eprintln!("error: {e}");
            if let Ok(paths) = AppPaths::discover() {
                let logger = Logger::new(paths.snarta_log_file(), 5 * 1024 * 1024);
                let _ = logger.error(&format!("startup failed: {e}"));
            }
            show_startup_error(&msg);
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn show_startup_error(msg: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let title: Vec<u16> = "Snarta".encode_utf16().chain(std::iter::once(0)).collect();
    let text: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(not(windows))]
fn show_startup_error(_msg: &str) {}

fn run_app() -> io::Result<()> {
    let paths = AppPaths::discover()?;
    paths.ensure_dirs()?;

    let (cfg, _cfg_state) = Config::load_or_create(&paths.config_file())?;
    let logger = Logger::new(paths.snarta_log_file(), cfg.limits.log_max_bytes);

    let bridge_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if cfg.telegram.enabled && !cfg.telegram.bot_token.trim().is_empty() {
        bridge::runner::start_bridge(
            paths.clone(),
            cfg.clone(),
            logger.clone(),
            std::sync::Arc::clone(&bridge_stop),
        );
    }

    let res = gui::run_gui(paths, cfg, logger);
    bridge_stop.store(true, std::sync::atomic::Ordering::SeqCst);
    res
}
