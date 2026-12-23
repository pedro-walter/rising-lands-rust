//! Double-byte text: the glyph offset tables of the Korean and Japanese fonts, and the IME
//! switch.
//!
//! A character code holds the lead byte in its low byte and the trail byte above it (0 for a
//! single-byte character). A font starts with a table of dword offsets from its own start.

use crate::layout::objectives::OBJECTIVE_GFX;
use crate::layout::video::BLOCK_B;
use crate::port::{Ctx, Mem, Regs, port};
use crate::sprites::{self, runs};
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
            let h = ctx.rd16(h_out);
            ctx.wr16(esp + 4, h);
            // The unset upper word holds what an earlier callee left there, often one of another
            // port, which does not write it. The drawing callers use only the lower word of the
            // total, so it is read as an import reads: a difftest does not ask where it came
            // from, but still sees what comes of it.
            let unset = ctx.host_bytes(w_out + 2, 2);
            let w = ctx.rd16(w_out) as u32 | (u16::from_le_bytes([unset[0], unset[1]]) as u32) << 16;
            width = width.wrapping_add(w);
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

/// The first sprite of small font `font` (1-6; any other number uses the first).
fn font_base(font: u8) -> u16 {
    FONT_SPRITES.get(font.wrapping_sub(1) as usize).copied().unwrap_or(FONT_SPRITES[0])
}

/// Font `font` with an even number replaced by the odd one before it (0 becomes 0xff).
fn odd_font(font: u8) -> u8 {
    if font.is_multiple_of(2) { font.wrapping_sub(1) } else { font }
}

/// Guest `0x459454`: draws the line at `s` (up to a 0 or a newline) in small font `font`,
/// centred in the box from (`x0`, `y0`) to (`x1`, `y1`) unless `x0` equals `x1` (then drawn at
/// (`x0`, `y0`)); a line wider than the box starts at `x0` but is still centred vertically, on
/// the height of the font's `j`. A single-byte character is its sprite in `font` (a space draws
/// nothing): filled with `colour` when that is not 0 ([`runs::draw_filled`]), else plain, both
/// clipped by `clip`; it advances by the width of its sprite in the odd font of `font`. A
/// double-byte one goes through [`GLYPH_DRAW_FNS`] (colour 0x90 for font 2, else 1) and
/// [`GLYPH_WIDTH_FNS`] and advances by that width plus 2. The string index is a signed byte.
/// Each sprite width is read as a dword whose upper word is a frame local never set, so the
/// port keeps the original's frame.
#[port(
    0x459454,
    abi = "eax=x0:u32, edx=y0:u32, ebx=x1:u16, ecx=y1:u16, stack0=s:u32, stack1=font:u8, stack2=colour:u8, stack3=clip:u8",
    check = 0x8df6_df19,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
#[allow(clippy::too_many_arguments)]
pub fn draw_text_centred(ctx: &mut Ctx, x0: u32, y0: u32, x1: u16, y1: u16, s: u32, font: u8, colour: u8, clip: u8) {
    // The frame: 3 saved registers and 0x48 bytes of locals.
    ctx.with_stack(0x54, |ctx, esp| {
        ctx.wr16(esp + 0x18, x1);
        ctx.wr16(esp + 0x14, y1);
        let set = odd_font(font);
        ctx.wr32(esp, esp + 0x30);
        sprites::size(ctx, font_base(set).wrapping_add(0x4a), esp + 0x34, esp + 0x24);
        let h = ctx.rd16(esp + 0x24);
        ctx.wr16(esp + 0x30, h);
        // The callee reads stack words it never sets: its frame goes where the original's is,
        // below the return address of the call.
        let width = {
            ctx.call_residue(0, 0x459534);
            text_width(ctx, s, font)
        } as u16;
        let base = font_base(font);
        ctx.wr32(esp + 0x10, base as u32);
        let (mut x, mut y) = (x0, y0);
        if x0 as u16 != x1 {
            let span = x1 as i16 as i32 - x0 as i16 as i32;
            if width as i16 as i32 <= span {
                x = ((span - width as i16 as i32) / 2 + x0 as i16 as i32) as u32;
            }
            let span = y1 as i16 as i32 - y0 as i16 as i32 - h as i16 as i32;
            y = (span / 2 + y0 as i16 as i32) as u32;
        }
        let mut i: u8 = 0;
        ctx.wr8(esp + 0x44, font.wrapping_sub(1));
        loop {
            ctx.wr8(esp + 0x40, i);
            let p = s.wrapping_add(i as i8 as i32 as u32);
            let c = ctx.rd8(p);
            if c == 0 || c == 0xa {
                return;
            }
            let (sx, sy) = (x as u16 as i16 as i32 as u32, y as u16 as i16 as i32 as u32);
            let code = char_code(ctx, p);
            if code > 0xff {
                let arg = if code & 0xff00 == 0x100 {
                    i = i.wrapping_add(1);
                    code & 0xff
                } else {
                    i = i.wrapping_add(2);
                    code
                };
                let script = SCRIPT.get(ctx);
                let screen = crate::layout::sprites::SCREEN_BUFFER.get(ctx);
                let gfx = OBJECTIVE_GFX.get(ctx);
                let shade = if font == 2 { 0x90 } else { 1 };
                let f = ctx.rd32(GLYPH_DRAW_FNS.wrapping_add(script.wrapping_mul(4)));
                let regs =
                    Regs { eax: script << 2, ebx: arg, ecx: gfx, edx: sx, esi: x, edi: y, ebp: s, ..Regs::default() };
                let r = ctx.call(f, regs, &[sx, sy, shade, arg, gfx, screen]);
                let gfx = OBJECTIVE_GFX.get(ctx);
                let script = SCRIPT.get(ctx);
                let f = ctx.rd32(GLYPH_WIDTH_FNS.wrapping_add(script.wrapping_mul(4)));
                let regs =
                    Regs { eax: script, ebx: r.ebx, ecx: r.ecx, edx: gfx, esi: x, edi: y, ebp: s, ..Regs::default() };
                let r = ctx.call(f, regs, &[r.ebx, gfx]);
                x = x.wrapping_add((r.eax & !0xff00).wrapping_add(2));
                continue;
            }
            let c = ctx.rd8(p);
            if c != 0x20 {
                let base = ctx.rd32(esp + 0x10) as u16;
                let index = base.wrapping_add(c.wrapping_sub(0x20) as u16);
                if colour != 0 {
                    runs::draw_filled(ctx, sx as u16, sy as u16, index, clip, colour);
                } else {
                    sprites::draw_clipped(ctx, sx as u16, sy as u16, index, clip as u32);
                }
            }
            let c = ctx.rd8(p);
            ctx.wr8(esp + 0x3c, c);
            let set = if font.is_multiple_of(2) { ctx.rd8(esp + 0x44) } else { font };
            let index = if c == 0x20 {
                ctx.wr32(esp + 8, esp + 0x38);
                font_base(set) + SPACE_SPRITE
            } else {
                ctx.wr32(esp + 4, esp + 0x20);
                let glyph = ((esp + 0x20) & 0xffff_0000) | c.wrapping_sub(0x20) as u32;
                ctx.wr32(esp + 0x28, glyph);
                (font_base(set) as u32).wrapping_add(glyph) as u16
            };
            sprites::size(ctx, index, esp + 0x20, esp + 0x38);
            let h = ctx.rd16(esp + 0x38);
            ctx.wr16(esp + 0x1c, h);
            i = i.wrapping_add(1);
            // The original adds a dword whose upper word it never sets; only the lower one of `x` is used.
            x = x.wrapping_add(ctx.rd16(esp + 0x20) as u32);
        }
    })
}

/// The return address of `memset`'s call to its fill routine (`0x48c3c0`), left on the stack
/// below a frame that called [`sprites::outline_rect`].
pub const MEMSET_FILL_RET: u32 = 0x0048_c3c5;

/// The text box of [`draw_text_box`]: its corner, width and height (`0x45a218`).
pub const TEXT_BOX_X: Global<u16> = Global::new(0x49a046);
pub const TEXT_BOX_Y: Global<u16> = Global::new(0x49a048);
pub const TEXT_BOX_W: Global<u16> = Global::new(0x49a04a);
pub const TEXT_BOX_H: Global<u16> = Global::new(0x49a04c);

/// Guest `0x45a218`: a box holding the line at `s` in small font `font` near (`x`, `y`). Its
/// height is that of the font's `j` (in the odd font of `font`) plus 6 and its width the text
/// width plus 8, made odd by one less; negative coordinates become 0, and a box that would pass
/// the view limits (the bottom less 8) is moved back inside. The box is recorded in
/// [`TEXT_BOX_X`] to [`TEXT_BOX_H`], the screen under it saved to [`BLOCK_B`], then it is
/// outlined in colour 1, filled through the first colour table and the text drawn centred in
/// it, 3 pixels from its left. The two stack arguments are not read.
#[port(
    0x45a218,
    abi = "eax=x:u16, edx=y:u16, ebx=s:u32, ecx=font:u8",
    pop = 8,
    check = 0x2d7a_0829,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_text_box(ctx: &mut Ctx, x: u16, y: u16, s: u32, font: u8) {
    // Three saved registers and 0x28 bytes of locals; the font's size is written to +0xc, +0x10.
    ctx.with_stack(0x34, |ctx, esp| {
        // The callee reads its frame: keep it below the return address, as in the original.
        let width = {
            ctx.call_residue(0, 0x45a241);
            text_width(ctx, s, font)
        };
        let span = width.wrapping_add(2);
        let set = odd_font(font);
        sprites::size(ctx, font_base(set).wrapping_add(0x4a), esp + 0xc, esp + 0x10);
        let h = ctx.rd16(esp + 0x10);
        let limits = crate::layout::sprites::VIEW_LIMITS;
        let mut y = if (y as i16) < 0 { 0 } else { y };
        let mut x = if (x as i16) < 0 { 0 } else { x };
        let bottom = ctx.rd16(limits + 2);
        if y as i16 as i32 + h as i32 + 6 > bottom as i32 - 8 {
            y = bottom.wrapping_sub(9).wrapping_sub(h).wrapping_sub(6);
        }
        let right = ctx.rd16(limits);
        if span as u16 as i32 + x as i16 as i32 + 6 > right as i32 {
            x = right.wrapping_sub(span as u16).wrapping_sub(6);
        }
        TEXT_BOX_X.set(ctx, x);
        TEXT_BOX_Y.set(ctx, y);
        let bh = h.wrapping_add(6);
        TEXT_BOX_H.set(ctx, bh);
        let even = (span as u16).is_multiple_of(2);
        let bw = (span as u16).wrapping_add(6).wrapping_sub(even as u16);
        TEXT_BOX_W.set(ctx, bw);
        let block = BLOCK_B.get(ctx);
        sprites::get_rect(ctx, x, y, bw, bh, block);
        let (x1, y1) = (x.wrapping_add(bw).wrapping_sub(1), y.wrapping_add(bh).wrapping_sub(1));
        sprites::outline_rect(ctx, x, y, x1, y1, 1, 0);
        let (x1, y1) = (x.wrapping_add(bw).wrapping_sub(2), y.wrapping_add(bh).wrapping_sub(2));
        sprites::fill_span_clipped(ctx, x.wrapping_add(1), y.wrapping_add(1), x1, y1, 0);
        let tx = x.wrapping_add(3) as i16 as i32 as u32;
        let ty = y.wrapping_add(1) as i16 as i32 as u32;
        // The callee reads the upper word of a frame dword it never sets (see
        // [`draw_text_centred`]); in the original it is what `memset` left there inside the
        // outline: the return address of its call to the fill routine. Only the lower word is
        // used, so the port writes that address to give the read the original's value.
        ctx.wr32(esp.wrapping_sub(0x48), MEMSET_FILL_RET);
        // The pushed arguments and the return address, where the original leaves them.
        {
            ctx.call_residue(4, 0x45a469);
            draw_text_centred(ctx, tx, ty, x1, y1, s, font, 0, 0);
        };
    })
}

/// A box as [`draw_text_box`]'s holding the line at `s` in small font 1, ending left of column
/// `right` and above row `bottom`, not past the view's left and top edges, clipped to the map view
/// (P6-43). It only draws: [`draw_text_box`] records the box and saves the screen under it, state
/// a box on the map must leave alone. The map is drawn anew every frame, so nothing has to be
/// restored.
pub fn draw_map_label(ctx: &mut Ctx, right: u16, bottom: u16, s: u32) {
    let width = text_width(ctx, s, 1) as u16;
    ctx.with_stack(8, |ctx, size| {
        sprites::size(ctx, font_base(1).wrapping_add(0x4a), size, size + 4);
        let h = ctx.rd16(size + 4).wrapping_add(6);
        let w = width.wrapping_add(7);
        let inside = |v: u16| if (v as i16) < 0 { 0 } else { v };
        let (x, y) = (inside(right.wrapping_sub(w)), inside(bottom.wrapping_sub(h)));
        let (x1, y1) = (x.wrapping_add(w).wrapping_sub(1), y.wrapping_add(h).wrapping_sub(1));
        sprites::outline_rect(ctx, x, y, x1, y1, 1, 1);
        sprites::fill_span_clipped(ctx, x.wrapping_add(1), y.wrapping_add(1), x1 - 1, y1 - 1, 1);
        let tx = x.wrapping_add(3) as i16 as i32 as u32;
        let ty = y.wrapping_add(1) as i16 as i32 as u32;
        draw_text_centred(ctx, tx, ty, x1, y1, s, 1, 0, 1);
    })
}

/// Draws the glyph at `glyph` (a byte of offset, a width, a height, then rows of one bit per
/// pixel, a byte for every eight) with `colour` at `dest`: the bytes of a row are read in turn,
/// and a set bit (from the top) writes `colour`; the rows are 0x320 apart. Returns the original's
/// EAX: the upper half of the position and the width.
fn draw_glyph_bits(ctx: &mut Ctx, glyph: u32, dest: u32, colour: u8, upper: u32) -> u32 {
    let (width, mut rows) = (ctx.rd8(glyph + 1), ctx.rd8(glyph + 2));
    let (mut p, mut row) = (glyph, dest);
    loop {
        let (mut at, mut left) = (row, width);
        'row: loop {
            let bits = ctx.rd8(p.wrapping_add(3));
            for bit in 0..8u32 {
                if bits & (0x80 >> bit) != 0 {
                    ctx.wr8(at.wrapping_add(bit), colour);
                }
                left = left.wrapping_sub(1);
                if left == 0 {
                    break 'row;
                }
            }
            at = at.wrapping_add(8);
            p = p.wrapping_add(1);
        }
        p = p.wrapping_add(1);
        row = row.wrapping_add(0x320);
        rows = rows.wrapping_sub(1);
        if rows == 0 {
            break;
        }
    }
    upper & 0xffff_0000 | width as u32
}

/// Guest `0x47cd5a`: the width of the Korean glyph of `code` in `font` (cdecl; the word after
/// the glyph's offset byte).
#[port(0x47cd5a, abi = "stack0=code:u32, stack1=font:u32 -> eax", check = 0x02f0_acb0)]
pub fn width_korean(ctx: &mut Ctx, code: u32, font: u32) -> u32 {
    let glyph = glyph_korean(ctx, code, font);
    ctx.rd16(glyph.wrapping_add(1)) as u32
}

/// Guest `0x47cea2`: the width of the Japanese glyph of `code` in `font` (as [`width_korean`]).
#[port(0x47cea2, abi = "stack0=code:u32, stack1=font:u32 -> eax", check = 0x02f0_acb0)]
pub fn width_japanese(ctx: &mut Ctx, code: u32, font: u32) -> u32 {
    let glyph = glyph_japanese(ctx, code, font);
    ctx.rd16(glyph.wrapping_add(1)) as u32
}

/// Guest `0x47cd76`: draws the Korean glyph of `code` in `font` at `(x, y)` of the screen
/// buffer `buf` with `colour` (cdecl; rows of 0x320 bytes).
#[port(
    0x47cd76,
    abi = "stack0=x:u32, stack1=y:u32, stack2=colour:u8, stack3=code:u32, stack4=font:u32, stack5=buf:u32 -> eax",
    check = 0xbef0_41a4
)]
pub fn draw_glyph_korean(ctx: &mut Ctx, x: u32, y: u32, colour: u8, code: u32, font: u32, buf: u32) -> u32 {
    let glyph = glyph_korean(ctx, code, font);
    let offset = y.wrapping_mul(0x320).wrapping_add(x);
    draw_glyph_bits(ctx, glyph, buf.wrapping_add(offset), colour, offset)
}

/// Guest `0x47cebe`: draws the Japanese glyph of `code` in `font` as [`draw_glyph_korean`], its
/// first byte (signed) plus 0x13 rows lower.
#[port(
    0x47cebe,
    abi = "stack0=x:u32, stack1=y:u32, stack2=colour:u8, stack3=code:u32, stack4=font:u32, stack5=buf:u32 -> eax",
    check = 0xbef0_41a4
)]
pub fn draw_glyph_japanese(ctx: &mut Ctx, x: u32, y: u32, colour: u8, code: u32, font: u32, buf: u32) -> u32 {
    let glyph = glyph_japanese(ctx, code, font);
    let row = (ctx.rd8(glyph) as i8 as i32 as u32).wrapping_add(0x13).wrapping_add(y);
    let offset = row.wrapping_mul(0x320).wrapping_add(x);
    draw_glyph_bits(ctx, glyph, buf.wrapping_add(offset), colour, offset)
}

#[cfg(test)]
mod dbcs_tests;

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
        // The space has a picture too (the first of the font), which is not drawn.
        for (index, w) in [(0x23d5u32 + 0x21, 2u16), (0x23d5 + 0x4c, 3), (0x23d5, 3)] {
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
        // A local of its frame, below the return address of the direct call.
        assert_eq!(ecx, ctx.sp() - 4 - 0x20);
        ctx.wr8(s, 0xa);
        assert_eq!(draw_text(&mut ctx, 1, 0, s, 0x1234), 0x1234);
    }

    #[test]
    fn centred_line() {
        use crate::port::testing::{pixel, sprite_screen};
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        sprite_screen(&mut ctx, 0x23d5..0x2520);
        let s = 0x60_0000;
        ctx.wr_bytes(s, b"AB C\0");
        // Three one-pixel glyphs and a space, in a 100 by 20 box: from x 48, y 9.
        draw_text_centred(&mut ctx, 0, 0, 100, 20, s, 1, 0, 0);
        assert_eq!(
            [pixel(&ctx, 48, 9), pixel(&ctx, 49, 9), pixel(&ctx, 50, 9), pixel(&ctx, 51, 9)],
            [0xf6, 0xf7, 0, 0xf8]
        );
        // Filled with a colour, at the corner when x0 equals x1 (font 2 draws its own glyphs, measured in font 1).
        draw_text_centred(&mut ctx, 200, 300, 200, 20, s, 2, 7, 0);
        assert_eq!(pixel(&ctx, 200, 300), 7);
        // A line wider than its box starts at x0.
        draw_text_centred(&mut ctx, 400, 100, 402, 120, s, 1, 0, 0);
        assert_eq!(pixel(&ctx, 400, 109), 0xf6);
    }
}

/// The language file's section names: `[FRANCAIS]` and so on. The table is indexed by the
/// section code of [`load_section`] (codes 4, 7 and 8 have none): the code, the address of
/// the name and the offset in the frame of the line buffer that case uses.
const SECTION_NAMES: [(u8, u32, u32); 7] = [
    (0, 0x494dbc, 0x000),
    (1, 0x494dc5, 0x600),
    (2, 0x494dcd, 0x500),
    (3, 0x494dd4, 0x700),
    (5, 0x494ddc, 0x300),
    (6, 0x494de3, 0x100),
    (9, 0x494dec, 0x200),
];

/// How many lines the last [`load_section`] stored (a word).
const LINE_COUNT: Global<u16> = Global::new(0x4973ec);

/// Reads one line (at most 0xff bytes) of the open file into `buf` with [`crate::savefile::read_line`];
/// true when a line came.
fn next_line(ctx: &mut Ctx, buf: u32, ebx: u32) -> bool {
    crate::savefile::read_line(ctx, buf, 0x100, ebx) & 0xff != 0
}

/// Guest `0x478ea8`: reads the open file to the section header `[NAME` of the language `section`
/// (a code from 0 to 9, see [`SECTION_NAMES`]; other codes do nothing), skipping `//` comment
/// lines and lines that do not start with `[` and comparing only the length of the name. At the
/// end of the file it keeps reading, as the original does. Then every following line is copied up to
/// its line feed, with the feed replaced by a NUL, into the next block of the table at
/// [`DWORD_TABLE_PTR`], until a line starting with `[` (lines starting with `/` are skipped; a
/// line without a feed runs on into the stack). At the end of the file or the next header the
/// number of lines is stored in [`LINE_COUNT`]. The line buffers are stack locals of the
/// original's frame; the register `ebx` only shows in the stack residue of the line reads.
#[port(0x478ea8, abi = "eax=section:u8, ebx=ebx:u32", check = 0x051a_7fb1, clobbers = "eax, eflags")]
pub fn load_section(ctx: &mut Ctx, section: u8, ebx: u32) {
    let Some(&(_, name, offset)) = SECTION_NAMES.iter().find(|e| e.0 == section) else {
        return;
    };
    // Five saved registers and 0x820 bytes of locals.
    ctx.with_stack(0x834, |ctx, frame| {
        let buf = frame.wrapping_add(offset);
        let len = {
            let mut n = 0;
            while ctx.rd8(name + n) != 0 {
                n += 1;
            }
            n
        };
        loop {
            if !next_line(ctx, buf, ebx) {
                continue;
            }
            let first = ctx.rd8(buf);
            if first == 0x2f && ctx.rd8(buf + 1) == 0x2f || first != 0x5b {
                continue;
            }
            if crate::crt::string::strncmp(ctx, name, buf + 1, len) == 0 {
                break;
            }
        }
        let line = frame.wrapping_add(0x400);
        let mut count = 0u16;
        while next_line(ctx, line, ebx) {
            let first = ctx.rd8(line);
            if first == 0x5b {
                break;
            }
            if first == 0x2f {
                continue;
            }
            let mut i = 0u32;
            loop {
                let b = ctx.rd8(line.wrapping_add(i & 0xffff));
                if b == 0xa {
                    let dest =
                        ctx.rd32(crate::layout::misc::DWORD_TABLE_PTR.get(ctx).wrapping_add((count as u32) << 2));
                    ctx.wr8(dest.wrapping_add(i & 0xffff), 0);
                    count = count.wrapping_add(1);
                    break;
                }
                let dest = ctx.rd32(crate::layout::misc::DWORD_TABLE_PTR.get(ctx).wrapping_add((count as u32) << 2));
                ctx.wr8(dest.wrapping_add(i & 0xffff), b);
                i = i.wrapping_add(1);
            }
        }
        LINE_COUNT.set(ctx, count);
    });
}
