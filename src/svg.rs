use resvg::tiny_skia::Pixmap;
use resvg::usvg::{Options, Transform, Tree};
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// If `path` is an SVG file, rasterize it to a cached PNG at `(target_w, target_h)`
/// and return the path to that PNG. For non-SVG files, return `path` unchanged.
pub fn resolve_wallpaper_path(path: &str, target_w: u32, target_h: u32) -> Result<String, String> {
    let p = Path::new(path);
    let is_svg = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("svg"))
        .unwrap_or(false);

    if !is_svg {
        return Ok(path.to_string());
    }

    let width = target_w.max(1);
    let height = target_h.max(1);
    let cache_path = cache_file_path(p, width, height);
    if cache_path.exists() {
        return Ok(cache_path.to_string_lossy().into_owned());
    }

    rasterize_svg_to_png(p, &cache_path, width, height)?;
    Ok(cache_path.to_string_lossy().into_owned())
}

fn cache_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("WallpaperSlider")
        .join("svg_cache")
}

fn cache_file_path(svg_path: &Path, width: u32, height: u32) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    svg_path.to_string_lossy().hash(&mut hasher);
    width.hash(&mut hasher);
    height.hash(&mut hasher);

    if let Ok(meta) = fs::metadata(svg_path) {
        meta.len().hash(&mut hasher);
        if let Ok(mtime) = meta.modified() {
            if let Ok(dur) = mtime.duration_since(UNIX_EPOCH) {
                dur.as_secs().hash(&mut hasher);
                dur.subsec_nanos().hash(&mut hasher);
            }
        }
    }

    cache_dir().join(format!("{:016x}_{width}x{height}.png", hasher.finish()))
}

fn rasterize_svg_to_png(
    svg_path: &Path,
    out_path: &Path,
    target_w: u32,
    target_h: u32,
) -> Result<(), String> {
    let svg_data =
        fs::read(svg_path).map_err(|e| format!("读取 SVG 文件失败 {}: {e}", svg_path.display()))?;

    let mut options = Options::default();
    options.resources_dir = svg_path.parent().map(|p| p.to_path_buf());
    options.fontdb_mut().load_system_fonts();

    let tree = Tree::from_data(&svg_data, &options)
        .map_err(|e| format!("解析 SVG 失败 {}: {e}", svg_path.display()))?;

    let svg_size = tree.size();
    let svg_w = svg_size.width().max(1.0);
    let svg_h = svg_size.height().max(1.0);

    let mut pixmap = Pixmap::new(target_w, target_h)
        .ok_or_else(|| format!("无法分配 SVG 渲染缓冲区 {target_w}x{target_h}"))?;

    // Scale to cover the target monitor while preserving aspect ratio, centered.
    let scale = (target_w as f32 / svg_w).max(target_h as f32 / svg_h);
    let offset_x = (target_w as f32 - svg_w * scale) * 0.5;
    let offset_y = (target_h as f32 - svg_h * scale) * 0.5;
    let transform = Transform::from_row(scale, 0.0, 0.0, scale, offset_x, offset_y);

    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let png = pixmap
        .encode_png()
        .map_err(|e| format!("编码 SVG PNG 失败: {e}"))?;

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建 SVG 缓存目录失败: {e}"))?;
    }

    let tmp_path = out_path.with_extension("png.tmp");
    fs::write(&tmp_path, &png).map_err(|e| format!("保存 SVG PNG 缓存失败: {e}"))?;
    fs::rename(&tmp_path, out_path).map_err(|e| format!("写入 SVG 缓存失败: {e}"))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn non_svg_path_is_returned_unchanged() {
        let p = "/some/dir/photo.jpg";
        assert_eq!(resolve_wallpaper_path(p, 1920, 1080).unwrap(), p);
    }

    #[test]
    fn rasterizes_simple_svg_and_caches_png() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ws_svg_test_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        let svg_file = dir.join("sample.svg");
        fs::write(
            &svg_file,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
                <rect width="100" height="50" fill="#2266aa"/>
            </svg>"##,
        )
        .unwrap();

        let out = resolve_wallpaper_path(svg_file.to_str().unwrap(), 200, 100).unwrap();
        let out_path = Path::new(&out);
        assert!(out_path.exists());
        assert_eq!(out_path.extension().and_then(|e| e.to_str()), Some("png"));
        let bytes = fs::read(out_path).unwrap();
        // PNG signature
        assert_eq!(&bytes[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);

        let out_cached = resolve_wallpaper_path(svg_file.to_str().unwrap(), 200, 100).unwrap();
        assert_eq!(out, out_cached);

        let _ = fs::remove_file(out_path);
        let _ = fs::remove_dir_all(&dir);
    }
}
