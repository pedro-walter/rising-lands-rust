//! Sprite and screen-buffer blits (P3-005). Sprites are records of a width word, a height word and
//! a pointer to run-length pixel data: a positive byte skips that many pixels, a negative byte
//! `-n` is followed by `n` literal pixels (`0x45b247` and its relatives). The screen buffer is
//! one byte per pixel, [`SCREEN_STRIDE`] bytes per row. Roles are inferred from the ports.

use crate::layout::sprites::*;
use crate::port::{Ctx, Mem, port};

/// The record of sprite `index` (1-based) in the table at [`SPRITE_TABLE`].
fn sprite(ctx: &Ctx, index: u16) -> u32 {
    ctx.rd32(SPRITE_TABLE.get(ctx).wrapping_add(index as u32 * 4).wrapping_sub(4))
}

/// `rep movsd` of `n / 4` dwords followed by `rep movsb` of `n % 4` bytes, forward.
fn rep_movs(ctx: &mut Ctx, dst: u32, src: u32, n: u32) {
    for i in 0..n / 4 {
        let v = ctx.rd32(src.wrapping_add(i * 4));
        ctx.wr32(dst.wrapping_add(i * 4), v);
    }
    let done = n / 4 * 4;
    for i in 0..n % 4 {
        let v = ctx.rd8(src.wrapping_add(done + i));
        ctx.wr8(dst.wrapping_add(done + i), v);
    }
}

/// Guest `0x45add4`: writes the width of sprite `index` to the word at `w_out` and its height to
/// the word at `h_out`.
#[port(0x45add4, abi = "eax=index:u16, edx=w_out:u32, ebx=h_out:u32", check = 0x383e_aa7c, clobbers = "eax, eflags")]
pub fn size(ctx: &mut Ctx, index: u16, w_out: u32, h_out: u32) {
    let s = sprite(ctx, index);
    let w = ctx.rd16(s);
    ctx.wr16(w_out, w);
    let h = ctx.rd16(s + 2);
    ctx.wr16(h_out, h);
}

/// Copies a `w` by `h` byte rectangle between a buffer (rows of `w` bytes) and the screen at
/// `(x, y)`, clipped to the view limits (`0x45adf3`: buffer to screen; `0x45aec2`: screen to buffer).
fn copy_rect(ctx: &mut Ctx, x: u16, y: u16, w: u16, h: u16, buf: u32, to_screen: bool) {
    let stride = SCREEN_STRIDE.get(ctx);
    let mut screen = SCREEN_BUFFER
        .get(ctx)
        .wrapping_add(x as i16 as i32 as u32)
        .wrapping_add((y as i16 as i32).wrapping_mul(stride as i32) as u32);
    let xmax = ctx.rd16(VIEW_LIMITS).wrapping_sub(1) as i32;
    let ymax = ctx.rd16(VIEW_LIMITS + 2).wrapping_sub(1) as i32;
    let mut buf = buf;
    let mut yc = y;
    let mut row = 0u32;
    while (row as u16) < h {
        let ycur = yc as i16 as i32;
        if ycur >= 0 && ycur <= ymax {
            let mut xc = x;
            for col in 0..w as u32 {
                let (s, d) = if to_screen { (buf, screen) } else { (screen, buf) };
                let v = ctx.rd8(s.wrapping_add(col));
                let xs = xc as i16 as i32;
                if xs >= 0 && xs <= xmax {
                    ctx.wr8(d.wrapping_add(col), v);
                }
                xc = xc.wrapping_add(1);
            }
        }
        yc = yc.wrapping_add(1);
        screen = screen.wrapping_add(stride);
        buf = buf.wrapping_add(w as u32);
        row += 1;
    }
}

/// Guest `0x45adf3`: draws the `w` by `h` byte image at `buf` on the screen with its corner at
/// `(x, y)`, skipping the pixels outside the view limits.
#[port(
    0x45adf3,
    abi = "eax=x:u16, edx=y:u16, ebx=w:u16, ecx=h:u16, stack0=buf:u32",
    check = 0x57ba_5d1f,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn put_rect(ctx: &mut Ctx, x: u16, y: u16, w: u16, h: u16, buf: u32) {
    copy_rect(ctx, x, y, w, h, buf, true);
}

/// Guest `0x45aec2`: copies the `w` by `h` rectangle of the screen at `(x, y)` into `buf`,
/// leaving the bytes of the buffer for pixels outside the view limits.
#[port(
    0x45aec2,
    abi = "eax=x:u16, edx=y:u16, ebx=w:u16, ecx=h:u16, stack0=buf:u32",
    check = 0x57ba_5d1f,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn get_rect(ctx: &mut Ctx, x: u16, y: u16, w: u16, h: u16, buf: u32) {
    copy_rect(ctx, x, y, w, h, buf, false);
}

/// Draws sprite `index` at half size: only the pixels with even column and even row are kept
/// (through the colour table at [`REMAP_B`] when `remap` is set). Skip runs (positive bytes) are
/// read and ignored.
fn draw_half(ctx: &mut Ctx, x: u16, y: u16, index: u16, remap: bool) {
    let stride = SCREEN_STRIDE.get(ctx);
    let s = sprite(ctx, index);
    let mut dst = SCREEN_BUFFER
        .get(ctx)
        .wrapping_add(x as i16 as i32 as u32)
        .wrapping_add((y as i16 as i32).wrapping_mul(stride as i32) as u32);
    let mut data = ctx.rd32(s + 8);
    let mut row = 0u32;
    while (row as u16) < ctx.rd16(s + 2) {
        let mut col = 0u32;
        loop {
            let width = ctx.rd16(s);
            if (col as u16) >= width {
                if (row as u16).is_multiple_of(2) {
                    dst = dst.wrapping_add(stride.wrapping_sub((width / 2) as u32));
                }
                row += 1;
                break;
            }
            let b = ctx.rd8(data) as i8;
            data = data.wrapping_add(1);
            if b >= 0 {
                continue;
            }
            let n = (b as u8).wrapping_neg() as i8 as i32;
            let mut count = 0u8;
            while (count as i32) < n {
                if (col as u16).is_multiple_of(2) && (row as u16).is_multiple_of(2) {
                    let mut v = ctx.rd8(data);
                    if remap {
                        let pal = REMAP_B.get(ctx);
                        v = ctx.rd8(pal.wrapping_add(v as u32));
                    }
                    ctx.wr8(dst, v);
                    dst = dst.wrapping_add(1);
                }
                count += 1;
                col += 1;
                data = data.wrapping_add(1);
            }
        }
    }
}

/// Guest `0x45b074`: draws sprite `index` at half size at `(x, y)` with its pixels mapped through
/// the colour table [`REMAP_B`], without clipping.
#[port(
    0x45b074,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16",
    check = 0xcc6a_6ef2,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_half_remapped(ctx: &mut Ctx, x: u16, y: u16, index: u16) {
    draw_half(ctx, x, y, index, true);
}

/// Guest `0x45b164`: draws sprite `index` at half size at `(x, y)`, without clipping.
#[port(
    0x45b164,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16",
    check = 0xcc6a_6ef2,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_half_plain(ctx: &mut Ctx, x: u16, y: u16, index: u16) {
    draw_half(ctx, x, y, index, false);
}

/// Where `0x45b247` is: each label of the original that a jump reaches.
enum At {
    /// The row head (`0x45b342`).
    RowHead,
    /// Checks of the row to draw (`0x45b3d2`).
    RowStart,
    /// The run loop of a row (`0x45b407`).
    Runs,
    /// The pixel by pixel copy of a clipped literal run (`0x45b496`).
    Pixels,
}

/// Guest `0x45b247`: draws sprite `index` with its corner at `(x, y)`, clipped to the view
/// rectangle (`clip` nonzero in CL) or to the 800 by 600 screen. Returns ECX, which the callers
/// read: the input when the sprite lies off the right or bottom, the sprite record when off the
/// left or top, otherwise the row it stopped at (`row + y`) or the record.
///
/// Original bug kept: after the first row the top clip limit (DI) is overwritten with a column or
/// row counter, so the top clip only holds for the first row.
#[port(
    0x45b247,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16, ecx=clip:u32 -> ecx",
    check = 0x0d9f_df44,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_clipped(ctx: &mut Ctx, x: u16, y: u16, index: u16, clip: u32) -> u32 {
    let (x, y) = (x as i16 as i32, y as i16 as i32);
    let s = sprite(ctx, index);
    let (xmax, ymax, xmin, mut di, ecx_c) = if clip as u8 != 0 {
        (
            ctx.rd16(VIEW_RECT + 6) as i32,
            ctx.rd16(VIEW_RECT + 2) as i32,
            ctx.rd16(VIEW_RECT + 4) as i32,
            ctx.rd16(VIEW_RECT),
            clip,
        )
    } else {
        (0x31f, 0x257, 0, 0, 0x257)
    };
    if x > xmax || y > ymax {
        return ecx_c;
    }
    if x < xmin && x + (ctx.rd16(s) as i32) < xmin {
        return s;
    }
    if y < di as i32 && y + (ctx.rd16(s + 2) as i32) < di as i32 {
        return s;
    }
    let stride = SCREEN_STRIDE.get(ctx);
    let mut dst = SCREEN_BUFFER.get(ctx).wrapping_add(x as u32).wrapping_add((y.wrapping_mul(stride as i32)) as u32);
    let mut data = ctx.rd32(s + 8);
    let mut row = 0u32;
    let mut col = 0u32;
    let mut at = At::RowHead;
    // The literal run being drawn: its (negated) length and the pixels done.
    let (mut n, mut done) = (0i32, 0u8);
    loop {
        match at {
            At::RowHead => {
                let ry = (row as u16 as i32) + y;
                if ry < di as i32 && ry <= ymax && (row as u16) < ctx.rd16(s + 2) {
                    // The row lies above the clip rectangle: skip its data.
                    let mut cx = 0u16;
                    while cx < ctx.rd16(s) {
                        let mut v = ctx.rd8(data) as i8;
                        data = data.wrapping_add(1);
                        if v < 0 {
                            v = v.wrapping_neg();
                            data = data.wrapping_add(v as i32 as u32);
                        }
                        cx = cx.wrapping_add(v as i16 as u16);
                        dst = dst.wrapping_add(v as i32 as u32);
                    }
                    row += 1;
                    dst = dst.wrapping_add(stride.wrapping_sub(ctx.rd16(s) as u32));
                } else {
                    at = At::RowStart;
                }
            }
            At::RowStart => {
                if (row as u16) >= ctx.rd16(s + 2) {
                    return s;
                }
                let ry = (row as u16 as i32) + y;
                if ry > ymax {
                    return ry as u32;
                }
                di = 0;
                col = 0;
                at = At::Runs;
            }
            At::Runs => {
                let width = ctx.rd16(s);
                if (col as u16) >= width {
                    row += 1;
                    di = row as u16;
                    dst = dst.wrapping_add(stride.wrapping_sub(width as u32));
                    at = At::RowStart;
                    continue;
                }
                let b = ctx.rd8(data) as i8;
                data = data.wrapping_add(1);
                if b >= 0 {
                    col = col.wrapping_add(b as i16 as u16 as u32);
                    dst = dst.wrapping_add(b as i32 as u32);
                    continue;
                }
                n = (b as u8).wrapping_neg() as i8 as i32;
                let left = x + (col as u16 as i32);
                if left < xmin || left + n > xmax {
                    done = 0;
                    at = At::Pixels;
                    continue;
                }
                rep_movs(ctx, dst, data, n as u32);
                col = col.wrapping_add(n as i16 as u16 as u32);
                di = col as u16;
                data = data.wrapping_add(n as u32);
                dst = dst.wrapping_add(n as u32);
            }
            At::Pixels => {
                if (done as i32) >= n {
                    at = At::Runs;
                    continue;
                }
                let px = x + (col as u16 as i32);
                if px >= xmin && px <= xmax {
                    let v = ctx.rd8(data);
                    ctx.wr8(dst, v);
                }
                col = col.wrapping_add(1);
                dst = dst.wrapping_add(1);
                data = data.wrapping_add(1);
                done = done.wrapping_add(1);
            }
        }
    }
}

/// Guest `0x45c72a`: copies a 32 by 32 block from `src` (rows of 33 bytes, starting one byte in)
/// to `dst` on the screen.
#[port(0x45c72a, abi = "eax=dst:u32, edx=src:u32", check = 0x724f_adc2, clobbers = "eax, edx, eflags")]
pub fn put_tile(ctx: &mut Ctx, dst: u32, src: u32) {
    let (mut dst, mut src) = (dst, src.wrapping_add(1));
    for _ in 0..0x20 {
        rep_movs(ctx, dst, src, 0x20);
        let stride = SCREEN_STRIDE.get(ctx);
        src = src.wrapping_add(0x21);
        dst = dst.wrapping_add(stride);
    }
}

/// Guest `0x45c7ff`: draws the run-length image of sprite `src` into the pixel data of sprite
/// `dst`, whose rows are one byte wider than the image (skip runs advance, literals copy).
#[port(0x45c7ff, abi = "eax=dst:u16, edx=src:u16", check = 0xbbcb_d24a, clobbers = "eax, edx, eflags")]
pub fn draw_into(ctx: &mut Ctx, dst: u16, src: u16) {
    let (d, s) = (sprite(ctx, dst), sprite(ctx, src));
    let mut out = ctx.rd32(d + 8);
    let (width, height) = (ctx.rd16(s), ctx.rd16(s + 2));
    let mut data = ctx.rd32(s + 8);
    let mut row = 0u32;
    while (row as u16) < height {
        out = out.wrapping_add(1);
        let mut col = 0u32;
        while (col as u16) < width {
            let mut v = ctx.rd8(data) as i8;
            data = data.wrapping_add(1);
            if v < 0 {
                v = v.wrapping_neg();
                rep_movs(ctx, out, data, v as i32 as u32);
                data = data.wrapping_add(v as i32 as u32);
            }
            col = col.wrapping_add(v as i16 as u16 as u32);
            out = out.wrapping_add(v as i32 as u32);
        }
        row += 1;
    }
}

/// Guest `0x45c8a2`: copies the 0x420 pixel bytes of sprite `src` to sprite `dst`.
#[port(0x45c8a2, abi = "eax=dst:u16, edx=src:u16", check = 0xbc26_6be6, clobbers = "eax, edx, eflags")]
pub fn copy_pixels(ctx: &mut Ctx, dst: u16, src: u16) {
    let (d, s) = (sprite(ctx, dst), sprite(ctx, src));
    let (from, to) = (ctx.rd32(s + 8), ctx.rd32(d + 8));
    rep_movs(ctx, to, from, 0x420);
}

/// Maps `n` bytes at `p` through the 256-byte table pointed to by `table`.
fn remap(ctx: &mut Ctx, table: Global32, p: u32, n: u32) {
    for i in 0..n {
        let t = table.get(ctx);
        let v = ctx.rd8(p.wrapping_add(i));
        let m = ctx.rd8(t.wrapping_add(v as u32));
        ctx.wr8(p.wrapping_add(i), m);
    }
}

type Global32 = crate::layout::Global<u32>;

/// Guest `0x45f7ba`: maps `n` bytes at `p` through the colour table [`REMAP_A`].
#[port(0x45f7ba, abi = "eax=p:u32, edx=n:u32", check = 0xb7e4_3792, clobbers = "eax, edx, eflags")]
pub fn remap_a(ctx: &mut Ctx, p: u32, n: u32) {
    remap(ctx, REMAP_A, p, n);
}

/// Guest `0x45f7d8`: maps `n` bytes at `p` through the colour table [`REMAP_B`].
#[port(0x45f7d8, abi = "eax=p:u32, edx=n:u32", check = 0xb7e4_3792, clobbers = "eax, edx, eflags")]
pub fn remap_b(ctx: &mut Ctx, p: u32, n: u32) {
    remap(ctx, REMAP_B, p, n);
}

/// Guest `0x45f7f6`: maps `n` bytes at `p` through the colour table [`REMAP_C`].
#[port(0x45f7f6, abi = "eax=p:u32, edx=n:u32", check = 0xb7e4_3792, clobbers = "eax, edx, eflags")]
pub fn remap_c(ctx: &mut Ctx, p: u32, n: u32) {
    remap(ctx, REMAP_C, p, n);
}

/// Guest `0x45f832`: maps `n` bytes at `p` through the colour table [`REMAP_D`].
#[port(0x45f832, abi = "eax=p:u32, edx=n:u32", check = 0xb7e4_3792, clobbers = "eax, edx, eflags")]
pub fn remap_d(ctx: &mut Ctx, p: u32, n: u32) {
    remap(ctx, REMAP_D, p, n);
}

/// Guest `0x45f850`: copies `count` bytes from `src` to `dst`, each mapped through the colour
/// table `table` of [`TINT_TABLES`] (the table pointer is read once). Forward, byte by byte.
#[port(
    0x45f850,
    abi = "eax=dst:u32, edx=src:u32, ebx=count:u32, ecx=table:u8",
    check = 0x9de3_dd64,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn remap_copy(ctx: &mut Ctx, dst: u32, src: u32, count: u32, table: u8) {
    let table = ctx.rd32(TINT_TABLES + table as u32 * 4);
    for i in 0..count {
        let v = ctx.rd8(src.wrapping_add(i));
        let m = ctx.rd8(table.wrapping_add(v as u32));
        ctx.wr8(dst.wrapping_add(i), m);
    }
}

/// Guest `0x45fddf`: fills the colour table [`REMAP_D`] from the palette at `palette` (256 RGB
/// triples): entry `i` is `0x2f - (((r + g + b) / 3) >> 3)`, so a dark colour maps to a high
/// index.
#[port(0x45fddf, abi = "eax=palette:u32", check = 0x0074_c10d, clobbers = "eax, eflags")]
pub fn build_remap_d(ctx: &mut Ctx, palette: u32) {
    for i in 0..0x100u32 {
        let at = palette.wrapping_add(i * 3);
        let g = ctx.rd8(at.wrapping_add(1)) as u32;
        let r = ctx.rd8(at) as u32;
        let b = ctx.rd8(at.wrapping_add(2)) as u32;
        let level = ((r + g + b) / 3) >> 3;
        let table = REMAP_D.get(ctx);
        ctx.wr8(table.wrapping_add(i), (0x2f - level) as u8);
    }
}

/// Guest `0x45ff61`: sets up the five colour tables of [`TINT_TABLES`]: all identity, then
/// entries `0xa0..0xa8` of tables 1, 2 and 3 get the three runs of eight colours at
/// [`TINT_SOURCE`] and those of table 4 the colour `0x2f`. The byte at `0xa0` of each table is
/// copied to [`TINT_COLOURS`] (`0x46003b` answers from them).
#[port(0x45ff61, abi = "", check = 0x2862_a70b, clobbers = "eax, eflags")]
pub fn init_tint_tables(ctx: &mut Ctx) {
    let source: [u8; 32] = std::array::from_fn(|i| ctx.rd8(TINT_SOURCE + i as u32));
    for t in 0..4u32 {
        for i in 0..0x100u32 {
            let table = ctx.rd32(TINT_TABLES + t * 4);
            ctx.wr8(table.wrapping_add(i), i as u8);
        }
    }
    for i in 0..0x100u32 {
        let table = ctx.rd32(TINT_TABLES + 0x10);
        ctx.wr8(table.wrapping_add(i), i as u8);
    }
    for i in 0..8u32 {
        let at = TINT_FIRST + i;
        for (t, base) in [(1u32, 0usize), (2, 8), (3, 0x10)] {
            let table = ctx.rd32(TINT_TABLES + t * 4);
            ctx.wr8(table.wrapping_add(at), source[base + i as usize]);
        }
        let table = ctx.rd32(TINT_TABLES + 0x10);
        ctx.wr8(table.wrapping_add(at), 0x2f);
    }
    for t in 0..5u32 {
        let table = ctx.rd32(TINT_TABLES + t * 4);
        let v = ctx.rd8(table.wrapping_add(TINT_FIRST));
        ctx.wr8(TINT_COLOURS + t, v);
    }
}

/// Guest `0x46003b`: the tint colour of table `index` ([`TINT_COLOURS`]), or 0x1e for index 0xc8.
#[port(0x46003b, abi = "eax=index:u8 -> eax", check = 0x75b6_ceee, clobbers = "eflags")]
pub fn tint_colour(ctx: &mut Ctx, index: u8) -> u8 {
    if index == 0xc8 { 0x1e } else { ctx.rd8(TINT_COLOURS + index as u32) }
}

pub mod runs;

#[cfg(test)]
mod tests;

/// Guest `0x45f352`: frees the five record blocks in [`RECORD_PTRS`].
#[port(0x45f352, abi = "", check = 0xc7bf_d553, clobbers = "eax, eflags")]
pub fn free_record_ptrs(ctx: &mut Ctx) {
    for i in 0..5 {
        let p = ctx.rd32(RECORD_PTRS + i * 4);
        crate::memory::free_locked(ctx, p);
    }
}

/// Guest `0x45f32b`: allocates the five record blocks of 0x10 bytes into [`RECORD_PTRS`] and
/// writes their sizes at `RECORD_PTRS + 0x14`. The counterpart of [`free_record_ptrs`].
#[port(0x45f32b, abi = "", check = 0x959b_a940, clobbers = "eax, eflags")]
pub fn alloc_record_ptrs(ctx: &mut Ctx) {
    for k in 0..5 {
        ctx.wr32(RECORD_PTRS + 0x14 + k * 4, 0x10);
        let p = crate::memory::alloc_locked(ctx, 0x10);
        ctx.wr32(RECORD_PTRS + k * 4, p);
    }
}
