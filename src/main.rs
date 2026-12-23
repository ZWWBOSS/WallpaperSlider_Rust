#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use wallpaper_slider::autostart;
use wallpaper_slider::logging;
use wallpaper_slider::scheduler::spawn_scheduler;
use wallpaper_slider::settings::load_settings;
use wallpaper_slider::state::AppState;
use wallpaper_slider::ui::{default_window_size, window_icon, WallpaperApp};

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

fn main() -> eframe::Result<()> {
    logging::install_panic_hook();

    let _instance_guard = match ensure_single_instance() {
        Some(h) => h,
        None => {
            logging::info("检测到已有实例在运行，退出新实例");
            return Ok(());
        }
    };

    let mut settings = load_settings();
    // Keep checkbox state accurate against actual registry state on startup.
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

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("WallpaperSlider")
        .with_inner_size(default_window_size())
        .with_min_inner_size([540.0, 480.0]);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let app_state = Arc::clone(&state);
    eframe::run_native(
        "WallpaperSlider",
        options,
        Box::new(move |cc| {
            let repaint_ctx = cc.egui_ctx.clone();
            let on_update: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                repaint_ctx.request_repaint();
            });
            spawn_scheduler(Arc::clone(&app_state), on_update);
            Ok(Box::new(WallpaperApp::new(cc, app_state)))
        }),
    )
}
