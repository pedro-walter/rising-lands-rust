//! Unit tests for the double-byte text paths.

use super::*;
use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE};
use crate::port::testing::{FlatBackend, clear_screen, drawn, sprite_screen};

const FONT: u32 = 0x65_0000;
const TEXT: u32 = 0x65_9000;

/// A font entry for table `index`: the glyph record at `0x100 * n` past the table with its first
/// byte, width, height and rows of bits.
fn glyph_at(ctx: &mut Ctx, index: u32, n: u32, record: &[u8]) {
    let at = 0x1000 + 0x100 * n;
    ctx.wr32(FONT + index * 4, at);
    ctx.wr_bytes(FONT + at, record);
}

/// One-pixel sprites, the double-byte functions of both scripts and a font with three glyphs:
/// the Korean pair `b0 a1` (width 10, two rows), the Japanese pair `82 40` and the half-width
/// kana `b1` (width 4, one row).
fn setup(ctx: &mut Ctx, script: u32) {
    sprite_screen(ctx, 0x23d5..0x2500);
    OBJECTIVE_GFX.set(ctx, FONT);
    DOUBLE_BYTE.set(ctx, 1);
    SCRIPT.set(ctx, script);
    ctx.wr32(GLYPH_WIDTH_FNS + 6 * 4, 0x47cd5a);
    ctx.wr32(GLYPH_WIDTH_FNS + 9 * 4, 0x47cea2);
    ctx.wr32(GLYPH_DRAW_FNS + 6 * 4, 0x47cd76);
    ctx.wr32(GLYPH_DRAW_FNS + 9 * 4, 0x47cebe);
    // Two bytes a row: pixel 0 and 9 of the first row, pixel 7 and 8 of the second.
    glyph_at(ctx, 0x80, 0, &[5, 10, 2, 0x80, 0x40, 0x01, 0x80]);
    glyph_at(ctx, 0xc0 + 0xbc, 1, &[0xfe, 3, 1, 0xa0]);
    glyph_at(ctx, 0x91, 2, &[0, 4, 1, 0x90]);
}

fn line(ctx: &mut Ctx, bytes: &[u8]) {
    ctx.wr_bytes(TEXT, bytes);
    ctx.wr8(TEXT + bytes.len() as u32, 0);
}

#[test]
fn glyph_drawers_write_the_set_bits() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx, 6);
    let buf = SCREEN_BUFFER.get(&ctx);
    assert_eq!(width_korean(&mut ctx, 0xa1b0, FONT) & 0xff, 10);
    assert_eq!(width_japanese(&mut ctx, 0x4082, FONT) & 0xff, 3);
    let r = draw_glyph_korean(&mut ctx, 3, 2, 7, 0xa1b0, FONT, buf);
    assert_eq!(r, 10);
    assert_eq!(drawn(&ctx), [(3, 2, 7), (12, 2, 7), (10, 3, 7), (11, 3, 7)]);
    clear_screen(&mut ctx);
    // The Japanese one: its first byte (-2) plus 0x13 rows lower.
    draw_glyph_japanese(&mut ctx, 0, 1, 9, 0x4082, FONT, buf);
    assert_eq!(drawn(&ctx), [(0, 18, 9), (2, 18, 9)]);
}

#[test]
fn the_width_of_double_byte_lines() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx, 6);
    // A pair is 10 + 2; the single byte after it is its one-pixel sprite.
    line(&mut ctx, &[0xb0, 0xa1, b'A', 0xb0, 0xa1]);
    assert_eq!(text_width(&mut ctx, TEXT, 1) & 0xffff, 25);
    SCRIPT.set(&mut ctx, 9);
    // The pair (3 + 2), the kana of one byte (4 + 2), then 'A'.
    line(&mut ctx, &[0x82, 0x40, 0xb1, b'A']);
    assert_eq!(text_width(&mut ctx, TEXT, 1) & 0xffff, 12);
}

#[test]
fn a_double_byte_line_is_drawn() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx, 6);
    line(&mut ctx, &[0xb0, 0xa1, b'A']);
    draw_text(&mut ctx, 100, 50, TEXT, 0);
    // The glyph, then 'A' 12 further.
    assert_eq!(drawn(&ctx), [(100, 50, 0xe9), (109, 50, 0xe9), (112, 50, 0xf6), (107, 51, 0xe9), (108, 51, 0xe9)]);
    clear_screen(&mut ctx);
    SCRIPT.set(&mut ctx, 9);
    line(&mut ctx, &[0x82, 0x40, 0xb1, b'A']);
    draw_text(&mut ctx, 100, 50, TEXT, 0);
    // The pair 17 rows down (0x13 - 2), the kana 19; 'A' at 100 + 5 + 6.
    assert_eq!(drawn(&ctx), [(111, 50, 0xf6), (100, 67, 0xe9), (102, 67, 0xe9), (105, 69, 0xe9), (108, 69, 0xe9)]);
    assert_eq!(SCREEN_STRIDE.get(&ctx), 0x320);
}

#[test]
fn a_double_byte_line_is_centred_in_a_colour_of_its_font() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx, 9);
    line(&mut ctx, &[0x82, 0x40, 0xb1]);
    for (font, shade) in [(2u8, 0x90u8), (1, 1), (3, 1)] {
        clear_screen(&mut ctx);
        // 11 wide and one high in the box (10, 20) to (31, 41): from (15, 30).
        draw_text_centred(&mut ctx, 10, 20, 31, 41, TEXT, font, 0, 0);
        assert_eq!(drawn(&ctx), [(15, 47, shade), (17, 47, shade), (20, 49, shade), (23, 49, shade)], "font {font}");
    }
}

#[test]
fn a_section_code_without_a_name_reads_nothing() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    LINE_COUNT.set(&mut ctx, 7);
    for code in [4, 7, 8, 10] {
        load_section(&mut ctx, code, 0);
    }
    assert_eq!(LINE_COUNT.get(&ctx), 7);
}
