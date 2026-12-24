use std::path::PathBuf;

/// If a `portable` marker file sits next to the executable, the app runs in
/// portable mode and keeps all data (settings/logs/cache/composites) next to
/// the exe so the folder is self-contained and can be moved/copied freely.
/// Otherwise it falls back to the per-user AppData directories.
fn portable_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if dir.join("portable").exists() {
        Some(dir.to_path_buf())
    } else {
        None
    }
}

/// Root directory for logs / SVG cache / composite output.
pub fn data_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("WallpaperSlider");
    }
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("WallpaperSlider")
}

/// Root directory for the settings file.
pub fn config_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("WallpaperSlider");
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("WallpaperSlider")
}