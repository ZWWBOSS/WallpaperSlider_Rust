//! Regenerates `assets/icon.ico` (multi-resolution) from the in-crate icon
//! design, plus a PNG preview for visual inspection.
//!
//! Run with: `cargo run --example gen_icon`
//!
//! The .ico is embedded into the executable by `build.rs` (via `winres`) so the
//! taskbar / Explorer / shortcuts show the app icon.

use std::fs;
use std::path::Path;

use wallpaper_slider::tray::render_icon;

const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn main() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    fs::create_dir_all(&assets).expect("create assets dir");

    let ico = build_ico(&SIZES);
    let ico_path = assets.join("icon.ico");
    fs::write(&ico_path, &ico).expect("write icon.ico");
    println!("wrote {} ({} bytes)", ico_path.display(), ico.len());

    // PNG previews for visual inspection.
    for &size in &[32u32, 256] {
        let rgba = render_icon(size);
        let png_path = assets.join(format!("icon_preview_{size}.png"));
        write_png(&png_path, size, size, &rgba);
        println!("wrote {}", png_path.display());
    }
}

/// Builds a multi-image .ico from the given sizes.
fn build_ico(sizes: &[u32]) -> Vec<u8> {
    let dibs: Vec<Vec<u8>> = sizes.iter().map(|&s| build_dib(s, &render_icon(s))).collect();

    let mut out = Vec::new();
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = icon
    out.extend_from_slice(&((sizes.len() as u16).to_le_bytes())); // count

    let header_size = 6 + 16 * sizes.len();
    let mut offset = header_size;
    let mut offsets = Vec::with_capacity(sizes.len());
    for dib in &dibs {
        offsets.push(offset);
        offset += dib.len();
    }

    // ICONDIRENTRYs
    for (i, &size) in sizes.iter().enumerate() {
        let dim = if size >= 256 { 0u8 } else { size as u8 };
        out.push(dim); // width (0 => 256)
        out.push(dim); // height (0 => 256)
        out.push(0); // color count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bit count
        out.extend_from_slice(&(dibs[i].len() as u32).to_le_bytes()); // bytes in resource
        out.extend_from_slice(&(offsets[i] as u32).to_le_bytes()); // image offset
    }

    // Image data
    for dib in &dibs {
        out.extend_from_slice(dib);
    }
    out
}

/// Encodes one RGBA image as a 32bpp DIB (BITMAPINFOHEADER + bottom-up BGRA XOR
/// mask + zeroed AND mask), the canonical BMP-in-ICO representation.
fn build_dib(size: u32, rgba: &[u8]) -> Vec<u8> {
    let s = size as usize;
    let and_row_bytes = ((s + 31) / 32) * 4;
    let mut dib = Vec::with_capacity(40 + s * s * 4 + and_row_bytes * s);

    // BITMAPINFOHEADER
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&0u32.to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // XOR mask: bottom-up BGRA.
    for row in (0..s).rev() {
        for col in 0..s {
            let src = (row * s + col) * 4;
            dib.push(rgba[src + 2]); // B
            dib.push(rgba[src + 1]); // G
            dib.push(rgba[src]); // R
            dib.push(rgba[src + 3]); // A
        }
    }
    // AND mask: all zero (fully opaque; alpha channel carries transparency).
    dib.extend(std::iter::repeat(0u8).take(and_row_bytes * s));
    dib
}

/// Writes a minimal RGBA PNG (stored-deflate, no external crates).
fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    // Raw scanlines, each prefixed with filter byte 0.
    let mut raw = Vec::with_capacity(((w as usize * 4) + 1) * h as usize);
    for y in 0..h {
        raw.push(0u8);
        let start = (y * w * 4) as usize;
        raw.extend_from_slice(&rgba[start..start + (w as usize * 4)]);
    }

    // zlib stream: header + stored (uncompressed) deflate blocks + adler32.
    let mut zlib = vec![0x78, 0x01];
    let mut i = 0;
    while i < raw.len() {
        let block = (raw.len() - i).min(65535);
        let final_block = i + block >= raw.len();
        zlib.push(if final_block { 1 } else { 0 });
        zlib.push((block & 0xff) as u8);
        zlib.push((block >> 8) as u8);
        zlib.push((!(block) & 0xff) as u8);
        zlib.push((!(block) >> 8) as u8);
        zlib.extend_from_slice(&raw[i..i + block]);
        i += block;
    }
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend_from_slice(&(((b << 16) | a).to_be_bytes()));

    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // color type: RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);

    fs::write(path, png).expect("write png");
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc_input);
    out.extend_from_slice(&(crc32(&crc_input) as u32).to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}