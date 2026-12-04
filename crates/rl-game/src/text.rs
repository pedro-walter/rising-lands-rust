//! Double-byte text: the glyph offset tables of the Korean and Japanese fonts, and the IME
//! switch.
//!
//! A character code holds the lead byte in its low byte and the trail byte above it (0 for a
//! single-byte character). A font starts with a table of dword offsets from its own start.

use crate::layout::objectives::OBJECTIVE_GFX;
use crate::port::{Ctx, Mem, Regs, port};
use crate::sprites;
use rl_mem::Global;

/// The glyph of the font at `font` for table index `index`: `font` plus the offset stored there.
fn glyph<M: Mem + ?Sized>(m: &M, font: u32, index: u32) -> u32 {
    font.wrapping_add(m.rd32((index << 2).wrapping_add(font)))
}

/// Guest `0x47cd08`: the glyph of `code` in a KS C 5601 (Korean) font at `font`. Single bytes
/// index the table directly; pairs are rows of 94 from index 0x80 (lead bytes 0xb0-0xc8, then
/// 0xca on).
#[port(
    0x47cd08,
    abi = "ecx=code:u32, esi=font:u32 -> esi",
    check = 0xd4e2_fc21,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn glyph_korean(ctx: &mut Ctx, code: u32, font: u32) -> u32 {
    let index = if code & 0xff00 == 0 {
        code
    } else {
        let lead = (code & 0xff) as i32;
        let trail = (code & 0xffff) >> 8;
        let row = if lead <= 0xc8 { lead - 0xb0 } else { lead - 0xca + 0x19 };
        (0x5e_u32.wrapping_mul(row as u32)).wrapping_add(trail.wrapping_sub(0xa1)).wrapping_add(0x80)
    };
    glyph(ctx, font, index)
}

/// Guest `0x47ce1c`: the glyph of `code` in a Shift-JIS (Japanese) font at `font`. Bytes from
/// 0x80 drop the gap 0x80-0x9f (half-width kana follow ASCII); pairs are rows of 188 from index
/// 0xc0 (lead bytes 0x81-0x9f, 0xe0-0xef, then 0xfa on; trail bytes skip 0x7f).
#[port(
    0x47ce1c,
    abi = "ecx=code:u32, esi=font:u32 -> esi",
    check = 0xc0e2_dca5,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn glyph_japanese(ctx: &mut Ctx, code: u32, font: u32) -> u32 {
    let index = if code & 0xff00 == 0 {
        if code >= 0x80 { code.wrapping_sub(0xa0).wrapping_add(0x80) } else { code }
    } else {
        let lead = (code & 0xff) as i32;
        let trail = ((code & 0xffff) >> 8) as i32;
        let row = if lead <= 0x9f {
            lead - 0x81
        } else if lead <= 0xef {
            lead - 0xe0 + 0x1f
        } else {
            lead - 0xfa + 0x2f
        };
        let col = if trail <= 0x7e { trail - 0x40 } else { trail - 0x80 + 0x3f };
        (0xbc_u32.wrapping_mul(row as u32)).wrapping_add(col as u32).wrapping_add(0xc0)
    };
    glyph(ctx, font, index)
}

/// `"WINNLS32.DLL"` and `"WINNLS32EnableIME"` in the exe's data.
const WINNLS32_DLL: u32 = 0x494f08;
const ENABLE_IME: u32 = 0x494f15;

/// Guest `0x47cf6c`: turns the IME off through `WINNLS32EnableIME(0, 0)` from `WINNLS32.DLL`
/// (loaded with critical-error boxes off). AL is 1 when it was called, else 0; the rest of EAX
/// is what the last import returned (`SetErrorMode`, or `FreeLibrary` after the call, or 0 when
/// the export is missing). The host never loads a DLL, so this always answers 0.
#[port(0x47cf6c, abi = "-> eax", check = 0xee6a_1926, clobbers = "eflags")]
pub fn disable_ime(ctx: &mut Ctx) -> u32 {
    let mode = ctx.host().win32.set_error_mode(0x8000);
    let name = ctx.host_cstr(WINNLS32_DLL);
    let module = ctx.host().win32.load_library(&name);
    let r = ctx.host().win32.set_error_mode(mode);
    if module <= 0x1f {
        return r & !0xff;
    }
    let name = ctx.host_cstr(ENABLE_IME);
    let proc = ctx.host().win32.get_proc_address(module, &name);
    if proc == 0 {
        return 0;
    }
    // A stdcall export with two arguments; reached only if a host ever returns a guest address.
    ctx.call(proc, Regs::default(), &[0, 0]);
    let r = ctx.host().win32.free_library(module);
    (r & !0xff) | 1
}

/// 1 when the text is double-byte (Korean or Japanese builds). Role inferred from `0x458f5c`.
pub const DOUBLE_BYTE: Global<u32> = Global::new(0x4e1d98);
/// The script of the text: the index into [`GLYPH_WIDTH_FNS`]; 9 is Shift-JIS (Japanese), 6
/// presumably Korean. Role inferred from `0x458f5c`.
pub const SCRIPT: Global<u32> = Global::new(0x4e1d94);
/// The functions that give the width of a double-byte glyph, by [`SCRIPT`] (cdecl: the code and
/// the font). Only entries 6 (`0x47cd5a`) and 9 (`0x47cea2`) are set.
pub const GLYPH_WIDTH_FNS: u32 = 0x496d04;

/// The first sprite of each of the six small fonts of [`text_width`] (any other font number
/// uses the first).
const FONT_SPRITES: [u16; 6] = [0x23d5, 0x24b5, 0x2595, 0x2675, 0x2755, 0x2835];
/// The sprite of a space in a font, after its first sprite (the glyphs start at `!`).
const SPACE_SPRITE: u16 = 0x4c;

/// Where [`text_width`]'s character code starts: one byte, or a lead byte and a trail byte
/// (code `lead | trail << 8`), or a Japanese half-width katakana (`0xa0..=0xdf`, code `| 0x100`).
fn char_code(ctx: &mut Ctx, p: u32) -> u32 {
    let c = ctx.rd8(p) as u32;
    if DOUBLE_BYTE.get(ctx) != 1 {
        return c;
    }
    let lead = if SCRIPT.get(ctx) != 9 { c > 0x80 } else { (0x80..0xa0).contains(&c) || c > 0xdf };
    if lead {
        c | (ctx.rd8(p.wrapping_add(1)) as u32) << 8
    } else if c > 0x7f && SCRIPT.get(ctx) == 9 {
        c | 0x100
    } else {
        c
    }
}

/// Guest `0x458f5c`: the width in pixels of the line at `s` (up to a 0 or a newline) in small font
/// `font`. A single-byte character adds the width of its sprite in font `font` (an even `font`
/// uses `font - 1`); a double-byte one the width from [`GLYPH_WIDTH_FNS`] (with its second byte
/// cleared) plus 2. The original reads each sprite width as a dword whose upper word is a stack
/// local it never sets, so that word is added once per character too: the port keeps the
/// original's frame and reads it from there.
#[port(0x458f5c, abi = "eax=s:u32, edx=font:u8 -> eax", check = 0xafcb_bf66, clobbers = "edx, eflags")]
pub fn text_width(ctx: &mut Ctx, s: u32, font: u8) -> u32 {
    // The frame: 5 saved registers, 0x1c bytes of locals and the pushed string pointer.
    ctx.with_stack(0x34, |ctx, esp| {
        let (w_out, h_out) = (esp + 8, esp + 0x10);
        let mut i: u16 = 0;
        let mut width: u32 = 0;
        loop {
            let p = s.wrapping_add(i as u32);
            let c = ctx.rd8(p);
            if c == 0 || c == 0xa {
                return width;
            }
            let code = char_code(ctx, p);
            if code > 0xff {
                let arg = if code & 0xff00 == 0x100 {
                    i = i.wrapping_add(1);
                    code & 0xff
                } else {
                    i = i.wrapping_add(2);
                    code
                };
                let f = ctx.rd32(GLYPH_WIDTH_FNS.wrapping_add(SCRIPT.get(ctx).wrapping_mul(4)));
                let gfx = OBJECTIVE_GFX.get(ctx);
                let r = ctx.call(f, Regs { eax: code, ebx: gfx, edx: arg, ..Regs::default() }, &[arg, gfx]);
                width = width.wrapping_add((r.eax & !0xff00).wrapping_add(2));
                continue;
            }
            let set = if font.is_multiple_of(2) { font.wrapping_sub(1) } else { font };
            let base = FONT_SPRITES.get(set.wrapping_sub(1) as usize).copied().unwrap_or(FONT_SPRITES[0]);
            let sprite = if c == 0x20 { base + SPACE_SPRITE } else { base.wrapping_add(c.wrapping_sub(0x20) as u16) };
            sprites::size(ctx, sprite, w_out, h_out);
            let h = ctx.rd32(h_out);
            ctx.wr16(esp + 4, h as u16);
            width = width.wrapping_add(ctx.rd32(w_out));
            i = i.wrapping_add(1);
        }
    })
}

/// The functions that draw a double-byte glyph, by [`SCRIPT`] (cdecl: x, y, a colour 0xe9, the
/// code, the font and the screen buffer). Role inferred from `0x4591c8`.
pub const GLYPH_DRAW_FNS: u32 = 0x496cdc;

/// Guest `0x4591c8`: draws the line at `s` (up to a 0 or a newline) in the first small font
/// with its first character's corner at `(x, y)`, clipped as [`sprites::draw_clipped`] does with
/// `clip` (the low byte of ECX). A single-byte character is its sprite (a space draws nothing)
/// and advances by the sprite width; a double-byte one is drawn and measured by the functions of
/// [`GLYPH_DRAW_FNS`] and [`GLYPH_WIDTH_FNS`] and advances by that width plus 2. The string
/// index is a signed byte. Like [`text_width`], each sprite width is read as a dword whose upper
/// word is a stack local never set, so the port keeps the original's frame. Returns ECX: the
/// input when the line is empty, else the address of a frame local or what the width function
/// left in ECX.
#[port(
    0x4591c8,
    abi = "eax=x:u32, edx=y:u16, ebx=s:u32, ecx=ecx:u32 -> ecx",
    check = 0x7c55_b67d,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_text(ctx: &mut Ctx, x: u32, y: u16, s: u32, ecx: u32) -> u32 {
    // The frame: 3 saved registers and 0x1c bytes of locals.
    ctx.with_stack(0x28, |ctx, esp| {
        let (w_out, h_out) = (esp + 0xc, esp);
        let clip = ecx as u8;
        ctx.wr16(esp + 4, y);
        ctx.wr8(esp + 0x14, clip);
        let (mut x, mut ecx, mut i) = (x, ecx, 0u8);
        loop {
            ctx.wr8(esp + 0x18, i);
            let p = s.wrapping_add(i as i8 as i32 as u32);
            let c = ctx.rd8(p);
            if c == 0 || c == 0xa {
                return ecx;
            }
            let code = char_code(ctx, p);
            if code > 0xff {
                let arg = if code & 0xff00 == 0x100 {
                    i = i.wrapping_add(1);
                    code & 0xff
                } else {
                    i = i.wrapping_add(2);
                    code
                };
                let screen = crate::layout::sprites::SCREEN_BUFFER.get(ctx);
                let gfx = OBJECTIVE_GFX.get(ctx);
                let script = SCRIPT.get(ctx);
                let f = ctx.rd32(GLYPH_DRAW_FNS.wrapping_add(script.wrapping_mul(4)));
                let regs = Regs { eax: script, ebx: arg, ecx: gfx, edx: x & 0xffff, esi: x, edi: s, ..Regs::default() };
                let r = ctx.call(f, regs, &[x & 0xffff, y as u32, 0xe9, arg, gfx, screen]);
                let gfx = OBJECTIVE_GFX.get(ctx);
                let script = SCRIPT.get(ctx);
                let f = ctx.rd32(GLYPH_WIDTH_FNS.wrapping_add(script.wrapping_mul(4)));
                let regs = Regs {
                    eax: script,
                    ebx: r.ebx,
                    ecx: r.ecx,
                    edx: r.edx,
                    esi: x,
                    edi: s,
                    ebp: gfx,
                    ..Regs::default()
                };
                let r = ctx.call(f, regs, &[r.ebx, gfx]);
                ecx = r.ecx;
                x = x.wrapping_add((r.eax & !0xff00).wrapping_add(2));
                continue;
            }
            let c = ctx.rd8(p);
            if c != 0x20 {
                let index = FONT_SPRITES[0].wrapping_add(c.wrapping_sub(0x20) as u16);
                sprites::draw_clipped(ctx, x as u16, y, index, clip as u32);
            }
            let c = ctx.rd8(p);
            ecx = esp + 8;
            let index = if c == 0x20 {
                FONT_SPRITES[0] + SPACE_SPRITE
            } else {
                let glyph = (i as i8 as i32 as u32 & 0xffff_0000) | c.wrapping_sub(0x20) as u32;
                ctx.wr32(esp + 0x10, glyph);
                (FONT_SPRITES[0] as u32).wrapping_add(glyph) as u16
            };
            sprites::size(ctx, index, w_out, h_out);
            let h = ctx.rd32(h_out);
            ctx.wr16(esp + 8, h as u16);
            x = x.wrapping_add(ctx.rd32(w_out));
            i = i.wrapping_add(1);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn line_width_adds_the_sprite_widths() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let table = 0x50_0000;
        crate::layout::sprites::SPRITE_TABLE.set(&mut ctx, table);
        // Font 2 uses font 1: sprites from 0x23d5; 'A' is 0x21 after it, a space 0x4c.
        for (index, w) in [(0x23d5u32 + 0x21, 7u16), (0x23d5 + 0x4c, 3)] {
            let rec = 0x58_0000 + index * 4;
            ctx.wr32(table + index * 4 - 4, rec);
            ctx.wr16(rec, w);
            ctx.wr16(rec + 2, 9);
        }
        let s = 0x60_0000;
        ctx.wr_bytes(s, b"A A\nA\0");
        assert_eq!(text_width(&mut ctx, s, 2), 17);
        ctx.wr8(s, 0);
        assert_eq!(text_width(&mut ctx, s, 1), 0);
    }

    #[test]
    fn double_byte_codes() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let s = 0x60_0000;
        ctx.wr_bytes(s, &[0x81, 0x40, 0xb1, 0x41]);
        assert_eq!(char_code(&mut ctx, s), 0x81);
        DOUBLE_BYTE.set(&mut ctx, 1);
        assert_eq!(char_code(&mut ctx, s), 0x4081);
        assert_eq!(char_code(&mut ctx, s + 2), 0x41b1);
        SCRIPT.set(&mut ctx, 9);
        assert_eq!(
            (char_code(&mut ctx, s), char_code(&mut ctx, s + 2), char_code(&mut ctx, s + 3)),
            (0x4081, 0x1b1, 0x41)
        );
    }

    const FONT: u32 = 0x60_0000;

    #[test]
    fn glyph_tables() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let set = |ctx: &mut Ctx, index: u32| ctx.wr32(FONT + index * 4, index * 0x10);
        for i in [
            0x41,
            0x80,
            0x80 + 0x5e + 1,
            0x80 + 0x19 * 0x5e,
            0xc0,
            0xc0 + 0xbc + 0x3f,
            0xc0 + 0x1f * 0xbc,
            0xc0 + 0x2f * 0xbc + 1,
        ] {
            set(&mut ctx, i);
        }
        let k = |ctx: &mut Ctx, code: u32| glyph_korean(ctx, code, FONT) - FONT;
        assert_eq!(k(&mut ctx, 0x41), 0x410);
        assert_eq!(k(&mut ctx, 0xa1b0), 0x800);
        assert_eq!(k(&mut ctx, 0xa2b1), (0x80 + 0x5e + 1) * 0x10);
        assert_eq!(k(&mut ctx, 0xa1ca), (0x80 + 0x19 * 0x5e) * 0x10);
        let j = |ctx: &mut Ctx, code: u32| glyph_japanese(ctx, code, FONT) - FONT;
        assert_eq!(j(&mut ctx, 0x41), 0x410);
        assert_eq!(j(&mut ctx, 0xa0), 0x800);
        assert_eq!(j(&mut ctx, 0xe0), 0xc00);
        assert_eq!(j(&mut ctx, 0x4081), 0xc00);
        assert_eq!(j(&mut ctx, 0x8082), (0xc0 + 0xbc + 0x3f) * 0x10);
        assert_eq!(j(&mut ctx, 0x40e0), (0xc0 + 0x1f * 0xbc) * 0x10);
        assert_eq!(j(&mut ctx, 0x41fa), (0xc0 + 0x2f * 0xbc + 1) * 0x10);
    }

    #[test]
    fn ime_needs_a_dll() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        assert_eq!(disable_ime(&mut ctx), 0);
    }

    #[test]
    fn a_line_is_drawn_sprite_by_sprite() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let table = 0x50_0000;
        crate::layout::sprites::SPRITE_TABLE.set(&mut ctx, table);
        crate::layout::sprites::SCREEN_BUFFER.set(&mut ctx, 0x70_0000);
        crate::layout::sprites::SCREEN_STRIDE.set(&mut ctx, 0x40);
        for (index, w) in [(0x23d5u32 + 0x21, 2u16), (0x23d5 + 0x4c, 3)] {
            let rec = 0x58_0000 + index * 0x10;
            ctx.wr32(table + index * 4 - 4, rec);
            ctx.wr16(rec, w);
            ctx.wr16(rec + 2, 1);
            ctx.wr32(rec + 8, 0x5c_0000);
        }
        // 'A' is one literal pixel then a skip of one.
        ctx.wr_bytes(0x5c_0000, &[0xff, 0x33, 1]);
        let s = 0x60_0000;
        ctx.wr_bytes(s, b"A A\0");
        let ecx = draw_text(&mut ctx, 1, 0, s, 0);
        let row: Vec<u8> = (0..8).map(|x| ctx.rd8(0x70_0000 + x)).collect();
        assert_eq!(row, vec![0, 0x33, 0, 0, 0, 0, 0x33, 0]);
        assert_eq!(ecx, ctx.sp() - 0x20);
        ctx.wr8(s, 0xa);
        assert_eq!(draw_text(&mut ctx, 1, 0, s, 0x1234), 0x1234);
    }
}
