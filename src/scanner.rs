use std::fs;
use std::path::Path;

const SUPPORTED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "bmp", "webp", "svg"];

/// Scan a directory for supported wallpaper images.
/// Results are sorted deterministically so Sequential mode behaves predictably.
pub fn scan_directories(folder: &str, recursive: bool) -> Vec<String> {
    let mut images = Vec::new();
    let path = Path::new(folder);
    if !path.exists() || !path.is_dir() {
        return images;
    }

    collect_images(path, recursive, &mut images);
    images.sort();
    images
}

fn collect_images(dir: &Path, recursive: bool, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                if SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
                    if let Some(path_str) = p.to_str() {
                        out.push(path_str.to_string());
                    }
                }
            }
        } else if recursive && p.is_dir() {
            collect_images(&p, true, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ws_scanner_{name}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scans_supported_extensions_and_respects_recursive_flag() {
        let root = make_temp_dir("ext");
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();

        fs::write(root.join("b.PNG"), b"fake").unwrap();
        fs::write(root.join("a.jpg"), b"fake").unwrap();
        fs::write(root.join("c.svg"), b"<svg/>").unwrap();
        fs::write(root.join("ignore.txt"), b"nope").unwrap();
        fs::write(sub.join("nested.webp"), b"fake").unwrap();

        let flat = scan_directories(root.to_str().unwrap(), false);
        assert_eq!(flat.len(), 3);
        assert!(flat[0].ends_with("a.jpg"));
        assert!(flat[1].ends_with("b.PNG"));
        assert!(flat[2].ends_with("c.svg"));

        let deep = scan_directories(root.to_str().unwrap(), true);
        assert_eq!(deep.len(), 4);
        assert!(deep.iter().any(|p| p.ends_with("nested.webp")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_folder_returns_empty() {
        let res = scan_directories("/nonexistent/path/for/wallpaper_slider_test", true);
        assert!(res.is_empty());
    }
}
