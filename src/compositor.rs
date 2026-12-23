use image::imageops::{self, FilterType};
use image::{ImageFormat, RgbImage};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::logging;
use crate::settings::WallpaperStyle;
use crate::svg::resolve_wallpaper_path;
use crate::wallpaper::MonitorInfo;

static USE_SLOT_B: AtomicBool = AtomicBool::new(false);

/// Composite per-monitor wallpaper assignments into a single virtual-desktop BMP
/// aligned with Windows' tiled wallpaper origin `(0, 0)`.
///
/// Alternates between `composite_a.bmp` and `composite_b.bmp` so Windows
/// `SPI_SETDESKWALLPAPER` always detects a path change and refreshes immediately.
pub fn compose_wallpaper(
    monitors: &[MonitorInfo],
    assignments: &HashMap<String, String>,
    style: WallpaperStyle,
) -> Result<String, String> {
    if monitors.is_empty() {
        return Err("没有可用于合成壁纸的显示器".into());
    }

    let canvas = compose_to_canvas(monitors, assignments, style)?;

    let out_dir = composite_dir();
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建合成壁纸缓存目录失败: {e}"))?;

    let use_b = USE_SLOT_B.fetch_xor(true, Ordering::Relaxed);
    let filename = if use_b {
        "composite_b.bmp"
    } else {
        "composite_a.bmp"
    };
    let out_path = out_dir.join(filename);

    canvas
        .save_with_format(&out_path, ImageFormat::Bmp)
        .map_err(|e| format!("保存合成壁纸失败 ({}): {e}", out_path.display()))?;

    let path_str = out_path.to_string_lossy().into_owned();
    logging::info(format!(
        "已生成多屏合成壁纸: {path_str} ({}x{}, {} 台显示器, 样式={})",
        canvas.width(),
        canvas.height(),
        monitors.len(),
        style.short_name_zh()
    ));
    Ok(path_str)
}

fn composite_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("WallpaperSlider")
}

/// Core virtual-desktop compositor separated from disk I/O for unit testing.
pub fn compose_to_canvas(
    monitors: &[MonitorInfo],
    assignments: &HashMap<String, String>,
    style: WallpaperStyle,
) -> Result<RgbImage, String> {
    let min_x = monitors.iter().map(|m| m.left).min().unwrap_or(0);
    let min_y = monitors.iter().map(|m| m.top).min().unwrap_or(0);
    let max_x = monitors
        .iter()
        .map(|m| m.left.saturating_add(m.width as i32))
        .max()
        .unwrap_or(1920);
    let max_y = monitors
        .iter()
        .map(|m| m.top.saturating_add(m.height as i32))
        .max()
        .unwrap_or(1080);

    let canvas_w = (max_x.saturating_sub(min_x)).max(1) as u32;
    let canvas_h = (max_y.saturating_sub(min_y)).max(1) as u32;
    let mut canvas = RgbImage::new(canvas_w, canvas_h);

    if style == WallpaperStyle::Span {
        let first_path = monitors
            .iter()
            .find_map(|m| assignments.get(&m.id))
            .or_else(|| assignments.values().next())
            .ok_or_else(|| "跨区模式没有可用的壁纸图片".to_string())?;
        let img = load_rgb(first_path, canvas_w, canvas_h)?;
        let fitted = render_for_rect(&img, canvas_w, canvas_h, WallpaperStyle::Fill);
        blit_wrapped(&mut canvas, &fitted, min_x, min_y);
        return Ok(canvas);
    }

    let mut rendered_any = false;
    for monitor in monitors {
        let Some(raw_path) = assignments.get(&monitor.id) else {
            continue;
        };
        if raw_path.is_empty() {
            continue;
        }
        let img = match load_rgb(raw_path, monitor.width, monitor.height) {
            Ok(i) => i,
            Err(err) => {
                logging::error(format!(
                    "加载显示器 {} 壁纸失败 ({raw_path}): {err}",
                    monitor.index
                ));
                continue;
            }
        };
        let rendered = render_for_rect(&img, monitor.width, monitor.height, style);
        blit_wrapped(&mut canvas, &rendered, monitor.left, monitor.top);
        rendered_any = true;
    }

    if !rendered_any {
        return Err("没有任何壁纸图片可成功加载用于合成".into());
    }

    Ok(canvas)
}

fn load_rgb(path: &str, target_w: u32, target_h: u32) -> Result<RgbImage, String> {
    let resolved = resolve_wallpaper_path(path, target_w, target_h)?;
    let dyn_img = image::open(&resolved)
        .map_err(|e| format!("解码图片失败 ({resolved}): {e}"))?;
    Ok(dyn_img.to_rgb8())
}

/// Render `src` into a `(target_w, target_h)` RGB buffer according to `style`.
pub fn render_for_rect(
    src: &RgbImage,
    target_w: u32,
    target_h: u32,
    style: WallpaperStyle,
) -> RgbImage {
    let tw = target_w.max(1);
    let th = target_h.max(1);
    let sw = src.width().max(1);
    let sh = src.height().max(1);

    match style {
        WallpaperStyle::Fill | WallpaperStyle::Span => {
            let scale = (tw as f64 / sw as f64).max(th as f64 / sh as f64);
            let rw = ((sw as f64 * scale).round() as u32).max(tw);
            let rh = ((sh as f64 * scale).round() as u32).max(th);
            let resized = imageops::resize(src, rw, rh, FilterType::Triangle);
            let crop_x = (rw - tw) / 2;
            let crop_y = (rh - th) / 2;
            imageops::crop_imm(&resized, crop_x, crop_y, tw, th).to_image()
        }
        WallpaperStyle::Fit => {
            let scale = (tw as f64 / sw as f64).min(th as f64 / sh as f64);
            let rw = ((sw as f64 * scale).round() as u32).clamp(1, tw);
            let rh = ((sh as f64 * scale).round() as u32).clamp(1, th);
            let resized = imageops::resize(src, rw, rh, FilterType::Triangle);
            let mut out = RgbImage::new(tw, th);
            let ox = (tw - rw) / 2;
            let oy = (th - rh) / 2;
            copy_rect(&mut out, &resized, ox, oy);
            out
        }
        WallpaperStyle::Stretch => imageops::resize(src, tw, th, FilterType::Triangle),
        WallpaperStyle::Center => {
            let mut out = RgbImage::new(tw, th);
            let (src_x, dst_x, copy_w) = if sw >= tw {
                ((sw - tw) / 2, 0, tw)
            } else {
                (0, (tw - sw) / 2, sw)
            };
            let (src_y, dst_y, copy_h) = if sh >= th {
                ((sh - th) / 2, 0, th)
            } else {
                (0, (th - sh) / 2, sh)
            };
            let cropped = imageops::crop_imm(src, src_x, src_y, copy_w, copy_h).to_image();
            copy_rect(&mut out, &cropped, dst_x, dst_y);
            out
        }
        WallpaperStyle::Tile => {
            let mut out = RgbImage::new(tw, th);
            let mut y = 0;
            while y < th {
                let mut x = 0;
                while x < tw {
                    let cw = sw.min(tw - x);
                    let ch = sh.min(th - y);
                    let tile_slice = if cw == sw && ch == sh {
                        None
                    } else {
                        Some(imageops::crop_imm(src, 0, 0, cw, ch).to_image())
                    };
                    match &tile_slice {
                        Some(slice) => copy_rect(&mut out, slice, x, y),
                        None => copy_rect(&mut out, src, x, y),
                    }
                    x += sw;
                }
                y += sh;
            }
            out
        }
    }
}

/// Copy `src` onto `dst` at `(dst_x, dst_y)` without wrapping.
fn copy_rect(dst: &mut RgbImage, src: &RgbImage, dst_x: u32, dst_y: u32) {
    let dst_w = dst.width() as usize;
    let src_w = src.width() as usize;
    let copy_w = src_w.min(dst_w.saturating_sub(dst_x as usize));
    let copy_h = (src.height() as usize).min((dst.height() as usize).saturating_sub(dst_y as usize));
    let dst_buf = dst.as_mut();
    let src_buf = src.as_raw();
    let row_bytes = copy_w * 3;
    for row in 0..copy_h {
        let s_off = row * src_w * 3;
        let d_off = ((dst_y as usize + row) * dst_w + dst_x as usize) * 3;
        dst_buf[d_off..d_off + row_bytes].copy_from_slice(&src_buf[s_off..s_off + row_bytes]);
    }
}

/// Blit `tile` onto `canvas` at virtual desktop coordinates `(vx, vy)`,
/// wrapping modulo `(canvas_w, canvas_h)` so negative coordinates match
/// Windows' tiled wallpaper origin `(0, 0)`.
pub fn blit_wrapped(canvas: &mut RgbImage, tile: &RgbImage, vx: i32, vy: i32) {
    let cw = canvas.width() as usize;
    let ch = canvas.height() as usize;
    let tw = tile.width() as usize;
    let th = tile.height() as usize;
    if cw == 0 || ch == 0 || tw == 0 || th == 0 {
        return;
    }

    let cw_i = cw as i32;
    let ch_i = ch as i32;
    let start_x = vx.rem_euclid(cw_i) as usize;
    let copy_tw = tw.min(cw);
    let first_len = copy_tw.min(cw - start_x);
    let second_len = copy_tw.saturating_sub(first_len);

    let canvas_buf = canvas.as_mut();
    let tile_buf = tile.as_raw();

    for dy in 0..th.min(ch) {
        let ty = vy.saturating_add(dy as i32).rem_euclid(ch_i) as usize;
        let src_row_off = dy * tw * 3;
        let dst_row_off = ty * cw * 3;

        let first_bytes = first_len * 3;
        canvas_buf[dst_row_off + start_x * 3..dst_row_off + start_x * 3 + first_bytes]
            .copy_from_slice(&tile_buf[src_row_off..src_row_off + first_bytes]);

        if second_len > 0 {
            let second_bytes = second_len * 3;
            canvas_buf[dst_row_off..dst_row_off + second_bytes]
                .copy_from_slice(&tile_buf[src_row_off + first_bytes..src_row_off + first_bytes + second_bytes]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_solid_png(dir: &PathBuf, name: &str, w: u32, h: u32, color: [u8; 3]) -> String {
        let img = RgbImage::from_pixel(w, h, Rgb(color));
        let p = dir.join(name);
        img.save_with_format(&p, ImageFormat::Png).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ws_comp_{tag}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn dual_monitor_negative_coordinates_wrap_correctly() {
        let dir = temp_dir("neg");
        let left_img = make_solid_png(&dir, "left_red.png", 10, 10, [255, 0, 0]);
        let right_img = make_solid_png(&dir, "right_blue.png", 10, 10, [0, 0, 255]);

        let monitors = vec![
            MonitorInfo {
                id: "L".into(),
                index: 1,
                width: 100,
                height: 50,
                left: -100,
                top: 0,
                is_primary: false,
            },
            MonitorInfo {
                id: "R".into(),
                index: 2,
                width: 100,
                height: 50,
                left: 0,
                top: 0,
                is_primary: true,
            },
        ];

        let mut map = HashMap::new();
        map.insert("L".into(), left_img);
        map.insert("R".into(), right_img);

        let canvas = compose_to_canvas(&monitors, &map, WallpaperStyle::Fill).unwrap();
        assert_eq!((canvas.width(), canvas.height()), (200, 50));
        // Primary monitor at (0,0) sits in [0..100).
        assert_eq!(canvas.get_pixel(10, 10).0, [0, 0, 255]);
        // Left monitor at (-100,0) wraps to [100..200).
        assert_eq!(canvas.get_pixel(110, 10).0, [255, 0, 0]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn triple_monitor_mixed_resolutions_compose_distinctly() {
        let dir = temp_dir("triple");
        let p1 = make_solid_png(&dir, "m1.png", 16, 9, [255, 0, 0]);
        let p2 = make_solid_png(&dir, "m2.png", 16, 9, [0, 255, 0]);
        let p3 = make_solid_png(&dir, "m3.png", 9, 16, [0, 0, 255]);

        let monitors = vec![
            MonitorInfo {
                id: "M1".into(),
                index: 1,
                width: 192,
                height: 108,
                left: 0,
                top: 0,
                is_primary: true,
            },
            MonitorInfo {
                id: "M2".into(),
                index: 2,
                width: 256,
                height: 144,
                left: 192,
                top: 0,
                is_primary: false,
            },
            MonitorInfo {
                id: "M3".into(),
                index: 3,
                width: 108,
                height: 192,
                left: 448,
                top: 0,
                is_primary: false,
            },
        ];

        let mut map = HashMap::new();
        map.insert("M1".into(), p1);
        map.insert("M2".into(), p2);
        map.insert("M3".into(), p3);

        let canvas = compose_to_canvas(&monitors, &map, WallpaperStyle::Fill).unwrap();
        assert_eq!((canvas.width(), canvas.height()), (556, 192));
        assert_eq!(canvas.get_pixel(50, 50).0, [255, 0, 0]);
        assert_eq!(canvas.get_pixel(300, 70).0, [0, 255, 0]);
        assert_eq!(canvas.get_pixel(500, 100).0, [0, 0, 255]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_six_wallpaper_styles_render_expected_dimensions() {
        let dir = temp_dir("styles");
        let img = make_solid_png(&dir, "src.png", 40, 20, [20, 140, 220]);
        let monitors = vec![
            MonitorInfo {
                id: "M1".into(),
                index: 1,
                width: 100,
                height: 100,
                left: 0,
                top: 0,
                is_primary: true,
            },
            MonitorInfo {
                id: "M2".into(),
                index: 2,
                width: 100,
                height: 100,
                left: 100,
                top: 0,
                is_primary: false,
            },
        ];
        let mut map = HashMap::new();
        map.insert("M1".into(), img.clone());
        map.insert("M2".into(), img);

        for style in WallpaperStyle::all() {
            let canvas = compose_to_canvas(&monitors, &map, *style).unwrap();
            assert_eq!((canvas.width(), canvas.height()), (200, 100));
            // Center of monitor 1 must be colored in all styles.
            assert_eq!(canvas.get_pixel(50, 50).0, [20, 140, 220], "style={style:?}");
        }

        // Fit leaves black letterbox bars at top/bottom for a 2:1 image inside 1:1 monitor.
        let src = RgbImage::from_pixel(40, 20, Rgb([20, 140, 220]));
        let fit = render_for_rect(&src, 100, 100, WallpaperStyle::Fit);
        assert_eq!(fit.get_pixel(50, 2).0, [0, 0, 0]);
        assert_eq!(fit.get_pixel(50, 50).0, [20, 140, 220]);

        // Center leaves black border around smaller unscaled image.
        let center = render_for_rect(&src, 100, 100, WallpaperStyle::Center);
        assert_eq!(center.get_pixel(5, 5).0, [0, 0, 0]);
        assert_eq!(center.get_pixel(50, 50).0, [20, 140, 220]);

        let _ = fs::remove_dir_all(&dir);
    }
}
