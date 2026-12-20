//! The shortcut icon, made from the banner picture: a centred square, 256 x 256.

use crate::error::Res;
use image::{ImageFormat, imageops::FilterType};
use std::io::Cursor;

pub const SIZE: u32 = 256;

pub fn square_png(image_bytes: &[u8]) -> Res<Vec<u8>> {
    let img = image::load_from_memory(image_bytes)?.to_rgba8();
    let side = img.width().min(img.height());
    let (x, y) = ((img.width() - side) / 2, (img.height() - side) / 2);
    let sq = image::imageops::crop_imm(&img, x, y, side, side).to_image();
    let small = image::imageops::resize(&sq, SIZE, SIZE, FilterType::Lanczos3);
    let mut out = Vec::new();
    small.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)?;
    Ok(out)
}

/// A one-image .ico holding the PNG (Windows Vista and later read PNG inside ICO).
pub fn ico_from_png(png: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(22 + png.len());
    v.extend_from_slice(&[0, 0, 1, 0, 1, 0]); // ICONDIR: reserved, type 1, one image
    v.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0]); // 256x256 (0 = 256), no palette, 1 plane, 32 bit
    v.extend_from_slice(&(png.len() as u32).to_le_bytes());
    v.extend_from_slice(&22u32.to_le_bytes());
    v.extend_from_slice(png);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn crops_to_a_256_square() {
        let out = square_png(&png(640, 480)).unwrap();
        let back = image::load_from_memory(&out).unwrap();
        assert_eq!((back.width(), back.height()), (SIZE, SIZE));
    }

    #[test]
    fn ico_header_points_at_the_png() {
        let ico = ico_from_png(b"PNGDATA");
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(u32::from_le_bytes(ico[14..18].try_into().unwrap()), 7);
        assert_eq!(&ico[22..], b"PNGDATA");
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(square_png(b"not an image").is_err());
    }
}
