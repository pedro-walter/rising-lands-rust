//! 8-bit indexed frame representation, host-composited cursor sprite, and PNG export.

use std::{fs::File, io::BufWriter, path::Path};

/// A host-composited RGBA8 sprite (typically the cursor arrow).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sprite<'a> {
    /// RGBA8 pixels in row-major order (`w * h * 4` bytes).
    pub rgba: &'a [u8],
    /// Sprite width in pixels.
    pub w: u32,
    /// Sprite height in pixels.
    pub h: u32,
    /// Top-left X coordinate in game pixels.
    pub x: i32,
    /// Top-left Y coordinate in game pixels.
    pub y: i32,
}

/// One presented game frame: an 8-bit indexed pixel buffer, a 256-entry RGB palette, and an
/// optional host-drawn cursor sprite.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    /// 8-bit palette indices in row-major order (`w * h` bytes).
    pub pixels: &'a [u8],
    /// Frame width in pixels (for example `800` or `640`).
    pub w: u32,
    /// Frame height in pixels (for example `600` or `480`).
    pub h: u32,
    /// 256-entry RGB palette.
    pub palette: &'a [[u8; 3]; 256],
    /// Optional host-drawn cursor sprite composited over the frame.
    pub cursor: Option<Sprite<'a>>,
}

/// Optional 24-bit RGB frame used when playing full-colour AVI movies.
#[derive(Clone, Copy, Debug)]
pub struct RgbFrame<'a> {
    /// Packed RGB8 pixels (`w * h * 3` bytes).
    pub rgb: &'a [u8],
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
}

impl Frame<'_> {
    /// Converts this 8-bit indexed frame (and optional cursor sprite) into tightly packed RGBA8.
    pub fn to_rgba(&self) -> Vec<u8> {
        let n = (self.w as usize) * (self.h as usize);
        let mut rgba = Vec::with_capacity(n * 4);
        for &idx in self.pixels.iter().take(n) {
            let [r, g, b] = self.palette[idx as usize];
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        rgba.resize(n * 4, 0);
        if let Some(cur) = self.cursor {
            composite_sprite(&mut rgba, self.w, self.h, cur);
        }
        rgba
    }
}

/// Composites an RGBA8 sprite over an RGBA8 buffer, clipping to `[0, w) x [0, h)`.
pub fn composite_sprite(dst: &mut [u8], dst_w: u32, dst_h: u32, sprite: Sprite<'_>) {
    for sy in 0..sprite.h as i32 {
        let dy = sprite.y + sy;
        if dy < 0 || dy >= dst_h as i32 {
            continue;
        }
        for sx in 0..sprite.w as i32 {
            let dx = sprite.x + sx;
            if dx < 0 || dx >= dst_w as i32 {
                continue;
            }
            let so = (sy as usize * sprite.w as usize + sx as usize) * 4;
            let Some(src) = sprite.rgba.get(so..so + 4) else { continue };
            let a = src[3] as u32;
            if a == 0 {
                continue;
            }
            let doff = (dy as usize * dst_w as usize + dx as usize) * 4;
            if a == 255 {
                dst[doff..doff + 4].copy_from_slice(src);
            } else {
                let inv = 255 - a;
                for c in 0..3 {
                    dst[doff + c] = ((src[c] as u32 * a + dst[doff + c] as u32 * inv) / 255) as u8;
                }
                dst[doff + 3] = 255;
            }
        }
    }
}

/// Writes an RGBA8 image as a PNG file.
pub fn write_png_rgba(path: &Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    write_png(path, w, h, png::ColorType::Rgba, rgba)
}

/// Writes a packed RGB8 image as a PNG file.
pub fn write_png_rgb(path: &Path, w: u32, h: u32, rgb: &[u8]) -> std::io::Result<()> {
    write_png(path, w, h, png::ColorType::Rgb, rgb)
}

fn write_png(path: &Path, w: u32, h: u32, color: png::ColorType, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let mut enc = png::Encoder::new(BufWriter::new(file), w, h);
    enc.set_color(color);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(std::io::Error::other)?;
    writer.write_image_data(data).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_converts_palette_and_composites_clipped_cursor() {
        let mut pal = [[0u8; 3]; 256];
        pal[1] = [10, 20, 30];
        pal[2] = [40, 50, 60];
        let pixels = [1, 2, 1, 2];
        let cur_rgba = [
            255, 0, 0, 255, 0, 255, 0, 0, // row 0: opaque red, transparent
            0, 0, 255, 255, 1, 2, 3, 255, // row 1: opaque blue, off-edge
        ];
        let f = Frame {
            pixels: &pixels,
            w: 2,
            h: 2,
            palette: &pal,
            cursor: Some(Sprite { rgba: &cur_rgba, w: 2, h: 2, x: 1, y: 0 }),
        };
        let rgba = f.to_rgba();
        assert_eq!(&rgba[0..4], &[10, 20, 30, 255]);
        assert_eq!(&rgba[4..8], &[255, 0, 0, 255], "cursor overwrote (1,0)");
        assert_eq!(&rgba[8..12], &[10, 20, 30, 255]);
        assert_eq!(&rgba[12..16], &[0, 0, 255, 255], "cursor overwrote (1,1)");
    }

    #[test]
    fn png_round_trip_writes_valid_rgba_and_rgb() {
        let dir = std::env::temp_dir().join(format!("rl-platform-png-{}", std::process::id()));
        let rgba_path = dir.join("nested/test_rgba.png");
        let rgb_path = dir.join("test_rgb.png");
        write_png_rgba(&rgba_path, 2, 1, &[1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
        write_png_rgb(&rgb_path, 1, 2, &[7, 8, 9, 10, 11, 12]).unwrap();

        let dec = png::Decoder::new(File::open(&rgba_path).unwrap());
        let mut r = dec.read_info().unwrap();
        assert_eq!((r.info().width, r.info().height), (2, 1));
        let mut buf = vec![0; r.output_buffer_size()];
        r.next_frame(&mut buf).unwrap();
        assert_eq!(buf, [1, 2, 3, 255, 4, 5, 6, 255]);

        let dec = png::Decoder::new(File::open(&rgb_path).unwrap());
        let r = dec.read_info().unwrap();
        assert_eq!((r.info().width, r.info().height), (1, 2));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sprites_are_clipped_and_blended_by_alpha() {
        // A 2x2 destination of grey, a 3x2 sprite one pixel to the left and one down: only its
        // middle and right pixels of the first row land, on the second row.
        let mut dst = [100u8; 16];
        let rgba =
            [[1, 1, 1, 255], [200, 100, 0, 51], [9, 9, 9, 0], [2, 2, 2, 255], [3, 3, 3, 255], [4, 4, 4, 255]].concat();
        composite_sprite(&mut dst, 2, 2, Sprite { rgba: &rgba, w: 3, h: 2, x: -1, y: 1 });
        // (200*51 + 100*204) / 255 = 120, (100*51 + 100*204) / 255 = 100, (0 + 100*204) / 255 = 80.
        assert_eq!(dst[8..], [120, 100, 80, 255, 100, 100, 100, 100]);
        assert_eq!(dst[..8], [100; 8]);
        // Above the top and past the right edge: nothing.
        let mut dst = [7u8; 16];
        composite_sprite(&mut dst, 2, 2, Sprite { rgba: &rgba, w: 3, h: 2, x: 2, y: -2 });
        assert_eq!(dst, [7; 16]);
    }
}
