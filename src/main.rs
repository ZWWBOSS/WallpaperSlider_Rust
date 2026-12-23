#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use wallpaper_slider::autostart;
use wallpaper_slider::logging;
use wallpaper_slider::settings::load_settings;
use wallpaper_slider::state::AppState;
use wallpaper_slider::ui::run_app;

#[cfg(target_os = "windows")]
fn ensure_single_instance() -> Option<isize> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = OsStr::new("Local\\WallpaperSlider_Rust_SingleInstance")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.ok()?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return None;
    }
    Some(handle.0 as isize)
}

#[cfg(not(target_os = "windows"))]
fn ensure_single_instance() -> Option<isize> {
    Some(0)
}

fn main() {
    logging::install_panic_hook();

    let _instance_guard = match ensure_single_instance() {
        Some(h) => h,
        None => {
            logging::info("检测到已有实例在运行，退出新实例");
            return;
        }
    };

    let mut settings = load_settings();
    if cfg!(target_os = "windows") {
        settings.autostart = autostart::is_autostart_enabled();
    }

    logging::info(format!(
        "WallpaperSlider 启动 (folder={}, style={}, multi_mode={:?}, interval={}m)",
        settings.folder_path,
        settings.wallpaper_style.short_name_zh(),
        settings.multi_monitor_mode,
        settings.interval_minutes
    ));

    let state = Arc::new(AppState::new(settings));
    run_app(state);
}
