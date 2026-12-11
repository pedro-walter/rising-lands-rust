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
#[port(0x45f352, frame = 0x4, abi = "", check = 0xc7bf_d553, clobbers = "eax, eflags")]
pub fn free_record_ptrs(ctx: &mut Ctx) {
    for i in 0..5 {
        let p = ctx.rd32(RECORD_PTRS + i * 4);
        crate::memory::free_locked(ctx, p);
    }
}

/// Guest `0x45f32b`: allocates the five record blocks of 0x10 bytes into [`RECORD_PTRS`] and
/// writes their sizes at `RECORD_PTRS + 0x14`. The counterpart of [`free_record_ptrs`].
#[port(0x45f32b, frame = 0x8, abi = "", check = 0x959b_a940, clobbers = "eax, eflags")]
pub fn alloc_record_ptrs(ctx: &mut Ctx) {
    for k in 0..5 {
        ctx.wr32(RECORD_PTRS + 0x14 + k * 4, 0x10);
        let p = crate::memory::alloc_locked(ctx, 0x10);
        ctx.wr32(RECORD_PTRS + k * 4, p);
    }
}

/// Guest `0x45f6e1`: allocates the colour tables. A 0x300-byte block goes to `0x4e24b0`, then
/// 0x100-byte blocks to [`REMAP_A`], [`REMAP_B`], [`REMAP_C`], `0x4e24c0` and [`REMAP_D`], then
/// one 0x100-byte block per [`TINT_TABLES`] entry 0 to 4.
#[port(0x45f6e1, frame = 0x8, abi = "", check = 0x0493_08e3, clobbers = "eax, eflags")]
pub fn alloc_remap_tables(ctx: &mut Ctx) {
    let block = crate::memory::alloc_locked(ctx, 0x300);
    ctx.wr32(0x4e24b0, block);
    let block = crate::memory::alloc_locked(ctx, 0x100);
    REMAP_A.set(ctx, block);
    let block = crate::memory::alloc_locked(ctx, 0x100);
    REMAP_B.set(ctx, block);
    let block = crate::memory::alloc_locked(ctx, 0x100);
    REMAP_C.set(ctx, block);
    let block = crate::memory::alloc_locked(ctx, 0x100);
    ctx.wr32(0x4e24c0, block);
    let block = crate::memory::alloc_locked(ctx, 0x100);
    REMAP_D.set(ctx, block);
    for i in 0..5 {
        let block = crate::memory::alloc_locked(ctx, 0x100);
        ctx.wr32(TINT_TABLES + i * 4, block);
    }
}

/// Guest `0x45f760`: frees what [`alloc_remap_tables`] allocated, in the reverse order: the five
/// tint tables, then [`REMAP_D`], `0x4e24c0`, [`REMAP_C`], [`REMAP_B`], [`REMAP_A`] and `0x4e24b0`.
#[port(0x45f760, frame = 0x4, abi = "", check = 0xbc77_0f10, clobbers = "eax, eflags")]
pub fn free_remap_tables(ctx: &mut Ctx) {
    for i in 0..5 {
        let block = ctx.rd32(TINT_TABLES + i * 4);
        crate::memory::free_locked(ctx, block);
    }
    for block in
        [REMAP_D.get(ctx), ctx.rd32(0x4e24c0), REMAP_C.get(ctx), REMAP_B.get(ctx), REMAP_A.get(ctx), ctx.rd32(0x4e24b0)]
    {
        crate::memory::free_locked(ctx, block);
    }
}

/// Guest `0x45fca5`: builds the table at [`REMAP_C`]. For each of the 256
/// three-byte entries at `points`, the target is the grey level (the least of its three bytes,
/// repeated), and the entry written is [`nearest_unlogged`] to it.
#[port(0x45fca5, abi = "eax=points:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn nearest_grey_map(ctx: &mut Ctx, points: u32) {
    let table = REMAP_C.get(ctx);
    let logged = logged_ranges(ctx);
    for k in 0..256u32 {
        let at = points.wrapping_add(k * 3);
        let grey = ctx.rd8(at).min(ctx.rd8(at + 1)).min(ctx.rd8(at + 2));
        let best = nearest_unlogged(ctx, points, &logged, [grey; 3]);
        ctx.wr8(table.wrapping_add(k), best);
    }
}

/// Guest `0x45fe31`: like [`nearest_grey_map`], but the target of entry k is its inverse
/// (`63 - byte` for each of its three bytes, wrapping as bytes), and the table is `0x4e24c0`.
#[port(0x45fe31, abi = "eax=points:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn nearest_inverse_map(ctx: &mut Ctx, points: u32) {
    let table = ctx.rd32(0x4e24c0);
    let logged = logged_ranges(ctx);
    for k in 0..256u32 {
        let at = points.wrapping_add(k * 3);
        let target = [0, 1, 2].map(|i| 0x3fu8.wrapping_sub(ctx.rd8(at + i)));
        let best = nearest_unlogged(ctx, points, &logged, target);
        ctx.wr8(table.wrapping_add(k), best);
    }
}

/// The `(first, last)` index ranges of the [`LOG_ENTRIES`] read by the two map builders.
fn logged_ranges(ctx: &mut Ctx) -> Vec<(u8, u8)> {
    let count = LOG_COUNT.get(ctx) as u32;
    (0..count).map(|i| (ctx.rd8(LOG_ENTRIES + i * 3), ctx.rd8(LOG_ENTRIES + i * 3 + 1))).collect()
}

/// The entry index (0 to 255) nearest to `target`: squared distances to the entries at `points`
/// are compared over indices 1 to 255 in order, a strictly smaller distance replacing the choice
/// (starting from entry 0) unless the index is inside one of `logged`.
fn nearest_unlogged(ctx: &mut Ctx, points: u32, logged: &[(u8, u8)], target: [u8; 3]) -> u8 {
    let mut dist = [0u32; 256];
    for (j, d) in dist.iter_mut().enumerate() {
        let q = points.wrapping_add(j as u32 * 3);
        *d = (0..3).fold(0u32, |sum, i| {
            let diff = ctx.rd8(q + i).abs_diff(target[i as usize]) as u32;
            sum.wrapping_add(diff * diff)
        });
    }
    let mut best = 0u8;
    for j in 1..256usize {
        let k = j as u8;
        if dist[j] < dist[best as usize] && !logged.iter().any(|&(lo, hi)| lo <= k && k <= hi) {
            best = k;
        }
    }
    best
}

/// Guest `0x45f940`: fills [`REMAP_A`] for the 256 entries. Entries 5, 6, 7 and 8 to 15 get the fixed
/// bytes 0xdf, 0xde, 0xdd and 0xa7. The others take the nearest entry (as in [`nearest_unlogged`])
/// to their palette colour scaled to `factor` percent: each byte becomes `byte * factor / 100`,
/// truncated to a byte.
#[port(0x45f940, abi = "eax=points:u32, edx=factor:u8", check = 0x02b0_f8b8, clobbers = "eax, edx, eflags")]
pub fn scaled_remap_a(ctx: &mut Ctx, points: u32, factor: u8) {
    let table = REMAP_A.get(ctx);
    let logged = logged_ranges(ctx);
    for k in 0..256u32 {
        let value = match k {
            5 => 0xdf,
            6 => 0xde,
            7 => 0xdd,
            8..=15 => 0xa7,
            _ => {
                let at = points.wrapping_add(k * 3);
                let target = [0, 1, 2].map(|i| ((ctx.rd8(at + i) as u32 * factor as u32) / 100) as u8);
                nearest_unlogged(ctx, points, &logged, target)
            }
        };
        ctx.wr8(table.wrapping_add(k), value);
    }
}

/// Guest `0x45fafc`: fills [`REMAP_B`]. Each palette byte is scaled to `100 * byte / divisor`,
/// where a result of 0 becomes 0x1e and anything above 0xff becomes 0xff. The nearest entry
/// (as in [`nearest_unlogged`]) to that colour is stored. A divisor of 0 is a divide error.
#[port(0x45fafc, abi = "eax=points:u32, edx=divisor:u8", check = 0x02b0_f8b8, clobbers = "eax, edx, eflags")]
pub fn divided_remap_b(ctx: &mut Ctx, points: u32, divisor: u8) {
    let table = REMAP_B.get(ctx);
    let logged = logged_ranges(ctx);
    for k in 0..256u32 {
        let at = points.wrapping_add(k * 3);
        let target = [0, 1, 2].map(|i| match ctx.rd8(at + i) as u32 * 100 / divisor as u32 {
            0 => 0x1e,
            v if v > 0xff => 0xff,
            v => v as u8,
        });
        let best = nearest_unlogged(ctx, points, &logged, target);
        ctx.wr8(table.wrapping_add(k), best);
    }
}

/// Guest `0x45c779`: draws run-length rows. Record `a` (1-based in [`RECORD_FIELD`], word 0 width,
/// word 2 height, dword at +8 the destination) and record `b` (1-based, its +8 the data). Each
/// data byte `v` is a run: a non-negative run skips `v` columns; a negative one maps the next
/// `-v` bytes through [`REMAP_A`] to the destination and advances the data by `-v`. Each run also
/// advances the column count and the destination by its length `|v|`. The destination grows by 1
/// at the start of each row.
#[port(0x45c779, frame = 0x1c, abi = "eax=a:u16, edx=b:u16", check = 0xb263_9a3a, clobbers = "eax, edx, eflags")]
pub fn draw_rle_rows(ctx: &mut Ctx, a: u16, b: u16) {
    let fields = crate::layout::map::RECORD_FIELD.get(ctx);
    let dst_rec = ctx.rd32(fields.wrapping_add(a as u32 * 4).wrapping_sub(4));
    let src_rec = ctx.rd32(fields.wrapping_add(b as u32 * 4).wrapping_sub(4));
    let width = ctx.rd16(src_rec) as u32;
    let height = ctx.rd16(src_rec + 2) as u32;
    let mut data = ctx.rd32(src_rec + 8);
    let mut dst = ctx.rd32(dst_rec + 8);
    for _row in 0..height {
        dst = dst.wrapping_add(1);
        let mut col = 0u32;
        while col < width {
            let v = ctx.rd8(data) as i8;
            data = data.wrapping_add(1);
            let len = v.unsigned_abs();
            if v < 0 {
                remap_a(ctx, dst, len as u32);
                data = data.wrapping_add(len as u32);
            }
            col = col.wrapping_add(len as u32) & 0xffff;
            dst = dst.wrapping_add(len as u32);
        }
    }
}

/// Guest `0x45cc35`: fills a span of screen bytes through [`REMAP_A`]. The span runs from column
/// `x0` to `x1` on rows `y0` to `y1` of [`SCREEN_BUFFER`] (stride [`SCREEN_STRIDE`]), clipped to a
/// rectangle: the map view ([`VIEW_RECT`]: top, bottom, left, right) when `full` is set, else
/// `0..VIEW_LIMITS` (right and bottom are the limit words minus 1). Nothing is drawn when the span
/// lies outside the rectangle. Each row is `x1 - x0 + 1` bytes long, as signed words.
#[port(
    0x45cc35,
    abi = "eax=x0:u16, edx=y0:u16, ebx=x1:u16, ecx=y1:u16, stack0=full:u8",
    pop = 4,
    check = 0x7b55_b4ea,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn fill_span_clipped(ctx: &mut Ctx, x0: u16, y0: u16, x1: u16, y1: u16, full: u8) {
    clip_span(ctx, x0, y0, x1, y1, full, |ctx, p, len| remap(ctx, REMAP_A, p, len));
}

/// Guest `0x45cd91`: the same clipped span fill as [`fill_span_clipped`], through [`REMAP_D`].
#[port(
    0x45cd91,
    abi = "eax=x0:u16, edx=y0:u16, ebx=x1:u16, ecx=y1:u16, stack0=full:u8",
    pop = 4,
    check = 0x7b55_b4ea,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn fill_span_clipped_d(ctx: &mut Ctx, x0: u16, y0: u16, x1: u16, y1: u16, full: u8) {
    clip_span(ctx, x0, y0, x1, y1, full, |ctx, p, len| remap(ctx, REMAP_D, p, len));
}

/// Guest `0x45cacd`: the clipped span fill of [`fill_span_clipped`] with `memset` (byte `fill`)
/// for each row instead of the colour table.
#[port(
    0x45cacd,
    frame = 0x28,
    abi = "eax=x0:u16, edx=y0:u16, ebx=x1:u16, ecx=y1:u16, stack0=fill:u8, stack1=full:u8",
    pop = 8,
    check = 0x9c16_d749,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn fill_span_bytes(ctx: &mut Ctx, x0: u16, y0: u16, x1: u16, y1: u16, fill: u8, full: u8) {
    clip_span(ctx, x0, y0, x1, y1, full, |ctx, p, len| crate::crt::string::memset(ctx, p, fill, len));
}

/// Clips the span (see [`fill_span_clipped`]) and calls `op(ctx, first byte, length)` on each row.
fn clip_span(ctx: &mut Ctx, x0: u16, y0: u16, x1: u16, y1: u16, full: u8, mut op: impl FnMut(&mut Ctx, u32, u32)) {
    let (left, right, top, bottom) = if full != 0 {
        let r = VIEW_RECT;
        (ctx.rd16(r + 4), ctx.rd16(r + 6), ctx.rd16(r), ctx.rd16(r + 2))
    } else {
        let l = VIEW_LIMITS;
        (0, ctx.rd16(l).wrapping_sub(1), 0, ctx.rd16(l + 2).wrapping_sub(1))
    };
    let s = |v: u16| v as i16 as i32;
    let z = |v: u16| v as i32;
    if s(x0) > z(right) || s(y0) > z(bottom) || s(x1) < z(left) || s(y1) < z(top) {
        return;
    }
    let x0 = if s(x0) < z(left) { left } else { x0 };
    let y0 = if s(y0) < z(top) { top } else { y0 };
    let x1 = if s(x1) > z(right) { right } else { x1 };
    let y1 = if s(y1) > z(bottom) { bottom } else { y1 };
    let stride = SCREEN_STRIDE.get(ctx);
    let base = SCREEN_BUFFER.get(ctx);
    let mut p = base.wrapping_add((stride as i32).wrapping_mul(s(y0)) as u32).wrapping_add(s(x0) as u32);
    let len = (s(x1) - s(x0) + 1) as u32;
    let mut row = y0;
    while (row as i32) <= s(y1) {
        op(ctx, p, len);
        p = p.wrapping_add(stride);
        row = row.wrapping_add(1);
    }
}

/// Guest `0x45c912`: outlines the rectangle `x0..=x1` by `y0..=y1` (clipped to the map view when
/// `full` is set, else to `0..VIEW_LIMITS`, as in [`fill_span_clipped`]) with `fill`: the top and
/// bottom rows are filled with `memset`, and the left and right columns of every row in between
/// are set to `fill`. Corners given in the wrong order are swapped first.
#[port(
    0x45c912,
    frame = 0x2c,
    abi = "eax=x0:u16, edx=y0:u16, ebx=x1:u16, ecx=y1:u16, stack0=fill:u8, stack1=full:u8",
    pop = 8,
    check = 0x5117_f438,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn outline_rect(ctx: &mut Ctx, x0: u16, y0: u16, x1: u16, y1: u16, fill: u8, full: u8) {
    let (left, right, top, bottom) = if full != 0 {
        let r = VIEW_RECT;
        (ctx.rd16(r + 4), ctx.rd16(r + 6), ctx.rd16(r), ctx.rd16(r + 2))
    } else {
        let l = VIEW_LIMITS;
        (0, ctx.rd16(l).wrapping_sub(1), 0, ctx.rd16(l + 2).wrapping_sub(1))
    };
    let s = |v: u16| v as i16 as i32;
    let z = |v: u16| v as i32;
    if s(x0) > z(right) || s(y0) > z(bottom) || s(x1) < z(left) || s(y1) < z(top) {
        return;
    }
    let (mut x0, mut y0) = (if s(x0) < z(left) { left } else { x0 }, if s(y0) < z(top) { top } else { y0 });
    let (mut x1, mut y1) = (if s(x1) > z(right) { right } else { x1 }, if s(y1) > z(bottom) { bottom } else { y1 });
    if (x1 as i16) < (x0 as i16) {
        std::mem::swap(&mut x0, &mut x1);
    }
    if (y1 as i16) < (y0 as i16) {
        std::mem::swap(&mut y0, &mut y1);
    }
    let stride = SCREEN_STRIDE.get(ctx);
    let first =
        SCREEN_BUFFER.get(ctx).wrapping_add((stride as i32).wrapping_mul(s(y0)) as u32).wrapping_add(s(x0) as u32);
    let len = (s(x1) - s(x0) + 1) as u32;
    let bottom_row = first.wrapping_add((stride as i32).wrapping_mul(s(y1) - s(y0)) as u32);
    crate::crt::string::memset(ctx, first, fill, len);
    crate::crt::string::memset(ctx, bottom_row, fill, len);
    let span = (s(x1) - s(x0)) as u32;
    let mut row = y0;
    let mut p = first;
    while (row as i16) <= (y1 as i16) {
        ctx.wr8(p, fill);
        ctx.wr8(p.wrapping_add(span), fill);
        p = p.wrapping_add(stride);
        row = row.wrapping_add(1);
    }
}
