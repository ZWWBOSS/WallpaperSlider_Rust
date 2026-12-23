fn main() {
    // Embed the app icon so the taskbar / Explorer / shortcuts show it.
    // The runtime `with_window_icon` only covers the window title bar.
    if cfg!(windows) {
        winres::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("FileDescription", "WallpaperSlider")
            .set("ProductName", "WallpaperSlider")
            .compile()
            .expect("failed to embed Windows icon resource");
    }
}