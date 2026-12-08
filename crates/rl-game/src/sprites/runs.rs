//! The clipped run-length sprite draws that do something else than copy the pixels (P3-024):
//! shade the screen through a colour table where the sprite has pixels (`0x45b796` and its
//! three twins), fill them with one colour (`0x45b4fd`) or copy them through a tint table
//! (`0x45c455`). They share the clipping of [`super::draw_clipped`] without its top-clip bug:
//! the rows above the clip rectangle are skipped first, then the rows are drawn until the bottom.

use super::{remap_a, remap_b, remap_c, remap_d, sprite};
use crate::crt::string::memset;
use crate::layout::sprites::*;
use crate::port::{Ctx, Mem, port};
use rl_mem::Global;

/// The clip limits, all inclusive: right column, bottom row, left column, top row.
#[derive(Clone, Copy)]
struct Limits {
    xmax: u16,
    ymax: u16,
    xmin: u16,
    ymin: u16,
}

impl Limits {
    /// The view rectangle when `clip` is set, else the screen: from [`VIEW_LIMITS`] when
    /// `fixed` is `None`, else the fixed right column and bottom row given.
    fn new(ctx: &Ctx, clip: u8, fixed: Option<(u16, u16)>) -> Limits {
        if clip != 0 {
            return Limits {
                xmax: ctx.rd16(VIEW_RECT + 6),
                ymax: ctx.rd16(VIEW_RECT + 2),
                xmin: ctx.rd16(VIEW_RECT + 4),
                ymin: ctx.rd16(VIEW_RECT),
            };
        }
        let (xmax, ymax) =
            fixed.unwrap_or_else(|| (ctx.rd16(VIEW_LIMITS).wrapping_sub(1), ctx.rd16(VIEW_LIMITS + 2).wrapping_sub(1)));
        Limits { xmax, ymax, xmin: 0, ymin: 0 }
    }
}

/// What a draw does with a literal run of `n` pixels (the data at `data`, the screen at `dst`).
#[derive(Clone, Copy)]
enum Mode {
    /// Maps the screen bytes through the colour table at `table` (a whole run with `run`).
    Shade(Global<u32>, fn(&mut Ctx, u32, u32)),
    /// Writes the colour.
    Fill(u8),
    /// Copies the data through table `n` of [`TINT_TABLES`].
    Tint(u8),
}

impl Mode {
    /// A literal run that lies inside the clip columns: done in one go.
    fn run(self, ctx: &mut Ctx, dst: u32, data: u32, n: u32) {
        match self {
            Mode::Shade(_, f) => f(ctx, dst, n),
            Mode::Fill(colour) => memset(ctx, dst, colour, n),
            Mode::Tint(table) => super::remap_copy(ctx, dst, data, n, table),
        }
    }

    /// One pixel of a literal run that is partly clipped.
    fn pixel(self, ctx: &mut Ctx, dst: u32, data: u32) {
        match self {
            Mode::Shade(table, _) => {
                let t = table.get(ctx);
                let v = ctx.rd8(dst);
                let m = ctx.rd8(t.wrapping_add(v as u32));
                ctx.wr8(dst, m);
            }
            Mode::Fill(colour) => ctx.wr8(dst, colour),
            Mode::Tint(table) => {
                let t = ctx.rd32(TINT_TABLES + table as u32 * 4);
                let v = ctx.rd8(data);
                let m = ctx.rd8(t.wrapping_add(v as u32));
                ctx.wr8(dst, m);
            }
        }
    }
}

/// Draws sprite `index` with its corner at `(x, y)` within `lim`, doing `mode` with its literal
/// runs. Returns what ECX holds at the end of `0x45c455`: the limit or sum compared last when
/// the sprite lies outside, the sprite record when it has no row to draw, else `stride - width`
/// of the last row drawn (the bottom row limit when the sprite runs past it).
fn draw_runs(ctx: &mut Ctx, x: u16, y: u16, index: u16, lim: Limits, mode: Mode) -> u32 {
    let (x, y) = (x as i16 as i32, y as i16 as i32);
    let s = sprite(ctx, index);
    let (xmax, ymax, xmin, ymin) = (lim.xmax as i32, lim.ymax as i32, lim.xmin as i32, lim.ymin as i32);
    if x > xmax {
        return xmax as u32;
    }
    if y > ymax {
        return ymax as u32;
    }
    if x < xmin && x + (ctx.rd16(s) as i32) < xmin {
        return xmin as u32;
    }
    if y < ymin {
        let bottom = y + ctx.rd16(s + 2) as i32;
        if bottom < ymin {
            return bottom as u32;
        }
    }
    let stride = SCREEN_STRIDE.get(ctx);
    let mut dst = SCREEN_BUFFER.get(ctx).wrapping_add(x.wrapping_add(y.wrapping_mul(stride as i32)) as u32);
    let mut data = ctx.rd32(s + 8);
    let mut row = 0u16;
    // The rows above the clip rectangle: skip their data.
    let mut ecx = loop {
        let ry = row as i32 + y;
        if ry >= ymin {
            break ymin as u32;
        }
        if ry > ymax {
            break ymax as u32;
        }
        if row >= ctx.rd16(s + 2) {
            break s;
        }
        let mut col = 0u16;
        while col < ctx.rd16(s) {
            let mut v = ctx.rd8(data) as i8;
            data = data.wrapping_add(1);
            if v < 0 {
                v = v.wrapping_neg();
                data = data.wrapping_add(v as i32 as u32);
            }
            col = col.wrapping_add(v as i16 as u16);
            dst = dst.wrapping_add(v as i32 as u32);
        }
        row = row.wrapping_add(1);
        dst = dst.wrapping_add(stride.wrapping_sub(ctx.rd16(s) as u32));
    };
    loop {
        if row >= ctx.rd16(s + 2) {
            return ecx;
        }
        if row as i32 + y > ymax {
            return ymax as u32;
        }
        let mut col = 0u16;
        loop {
            let width = ctx.rd16(s);
            if col >= width {
                ecx = SCREEN_STRIDE.get(ctx).wrapping_sub(width as u32);
                dst = dst.wrapping_add(ecx);
                row = row.wrapping_add(1);
                break;
            }
            let b = ctx.rd8(data) as i8;
            data = data.wrapping_add(1);
            if b >= 0 {
                dst = dst.wrapping_add(b as u32);
                col = col.wrapping_add(b as u16);
                continue;
            }
            let n = b.wrapping_neg() as i32;
            let left = x + col as i32;
            if left >= xmin && left + n <= xmax {
                // The callee takes the run length sign-extended (a run of 0x80 is -0x80).
                mode.run(ctx, dst, data, n as u32);
                data = data.wrapping_add(n as u32);
                dst = dst.wrapping_add(n as u32);
                col = col.wrapping_add(n as u16);
                continue;
            }
            let mut done = 0u8;
            while (done as i32) < n {
                let px = x + col as i32;
                if px >= xmin && px <= xmax {
                    mode.pixel(ctx, dst, data);
                }
                col = col.wrapping_add(1);
                dst = dst.wrapping_add(1);
                data = data.wrapping_add(1);
                done = done.wrapping_add(1);
            }
        }
    }
}

/// Guest `0x45b4fd`: draws the shape of sprite `index` in `colour` with its corner at `(x, y)`,
/// clipped to the view rectangle (`clip` nonzero) or to the screen ([`VIEW_LIMITS`]).
#[port(
    0x45b4fd,
    frame = 0x2c,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16, ecx=clip:u8, stack0=colour:u8",
    check = 0x5117_f438,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_filled(ctx: &mut Ctx, x: u16, y: u16, index: u16, clip: u8, colour: u8) {
    let lim = Limits::new(ctx, clip, None);
    draw_runs(ctx, x, y, index, lim, Mode::Fill(colour));
}

/// Guest `0x45b796`: maps the screen pixels under sprite `index` (corner at `(x, y)`) through
/// the colour table [`REMAP_A`], clipped like [`draw_filled`].
#[port(
    0x45b796,
    frame = 0x30,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16, ecx=clip:u8",
    check = 0x0d9f_df44,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn shade_a(ctx: &mut Ctx, x: u16, y: u16, index: u16, clip: u8) {
    let lim = Limits::new(ctx, clip, None);
    draw_runs(ctx, x, y, index, lim, Mode::Shade(REMAP_A, remap_a));
}

/// Guest `0x45ba23`: [`shade_a`] through the colour table [`REMAP_B`].
#[port(
    0x45ba23,
    frame = 0x30,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16, ecx=clip:u8",
    check = 0x0d9f_df44,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn shade_b(ctx: &mut Ctx, x: u16, y: u16, index: u16, clip: u8) {
    let lim = Limits::new(ctx, clip, None);
    draw_runs(ctx, x, y, index, lim, Mode::Shade(REMAP_B, remap_b));
}

/// Guest `0x45bcb0`: [`shade_a`] through the colour table [`REMAP_D`].
#[port(
    0x45bcb0,
    frame = 0x30,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16, ecx=clip:u8",
    check = 0x0d9f_df44,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn shade_d(ctx: &mut Ctx, x: u16, y: u16, index: u16, clip: u8) {
    let lim = Limits::new(ctx, clip, None);
    draw_runs(ctx, x, y, index, lim, Mode::Shade(REMAP_D, remap_d));
}

/// Guest `0x45bf3d`: [`shade_a`] through the colour table [`REMAP_C`]; unclipped it keeps to
/// the 800 by 600 screen whatever [`VIEW_LIMITS`] says.
#[port(
    0x45bf3d,
    frame = 0x30,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16, ecx=clip:u8",
    check = 0x0d9f_df44,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn shade_c(ctx: &mut Ctx, x: u16, y: u16, index: u16, clip: u8) {
    let lim = Limits::new(ctx, clip, Some((0x31f, 0x257)));
    draw_runs(ctx, x, y, index, lim, Mode::Shade(REMAP_C, remap_c));
}

/// Guest `0x45c455`: draws sprite `index` with its corner at `(x, y)` with its pixels mapped
/// through tint table `table` of [`TINT_TABLES`], clipped like [`draw_filled`]. Returns ECX,
/// which the callers may read (see [`draw_runs`]).
#[port(
    0x45c455,
    frame = 0x30,
    abi = "eax=x:u16, edx=y:u16, ebx=index:u16, ecx=clip:u8, stack0=table:u8 -> ecx",
    check = 0x0d9f_df44,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_tinted(ctx: &mut Ctx, x: u16, y: u16, index: u16, clip: u8, table: u8) -> u32 {
    let lim = Limits::new(ctx, clip, None);
    draw_runs(ctx, x, y, index, lim, Mode::Tint(table))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    const SCREEN: u32 = 0x0070_0000;
    const TABLE: u32 = 0x0060_0000;
    const STRIDE: u32 = 16;
    const MAP: u32 = 0x0066_0000;

    fn setup(ctx: &mut Ctx) {
        SCREEN_STRIDE.set(ctx, STRIDE);
        SCREEN_BUFFER.set(ctx, SCREEN);
        SPRITE_TABLE.set(ctx, TABLE);
        ctx.wr16(VIEW_LIMITS, 16);
        ctx.wr16(VIEW_LIMITS + 2, 8);
        // Clip rectangle: rows 1-6, columns 2-12.
        ctx.wr16(VIEW_RECT, 1);
        ctx.wr16(VIEW_RECT + 2, 6);
        ctx.wr16(VIEW_RECT + 4, 2);
        ctx.wr16(VIEW_RECT + 6, 12);
        for g in [REMAP_A, REMAP_B, REMAP_C, REMAP_D] {
            g.set(ctx, MAP);
        }
        ctx.wr32(TINT_TABLES + 4, MAP);
        for i in 0..0x100u32 {
            ctx.wr8(MAP + i, (i as u8).wrapping_add(0x10));
        }
        for i in 0..STRIDE * 8 {
            ctx.wr8(SCREEN + i, 1);
        }
        // Sprite 1: 4 by 3, each row "skip 1, three literals".
        let rec = 0x0062_0000;
        let px = 0x0061_0000;
        ctx.wr32(TABLE, rec);
        ctx.wr16(rec, 4);
        ctx.wr16(rec + 2, 3);
        ctx.wr32(rec + 8, px);
        ctx.wr_bytes(px, &[1, 0xfd, 5, 6, 7, 1, 0xfd, 5, 6, 7, 1, 0xfd, 5, 6, 7]);
    }

    fn row(ctx: &Ctx, y: u32) -> Vec<u8> {
        (0..STRIDE).map(|x| ctx.rd8(SCREEN + y * STRIDE + x)).collect()
    }

    #[test]
    fn fill_shade_and_tint_inside_the_screen() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        draw_filled(&mut ctx, 0, 0, 1, 0, 9);
        assert_eq!(&row(&ctx, 0)[..5], &[1, 9, 9, 9, 1]);
        shade_a(&mut ctx, 8, 1, 1, 0);
        assert_eq!(&row(&ctx, 1)[8..13], &[1, 0x11, 0x11, 0x11, 1]);
        let ecx = draw_tinted(&mut ctx, 4, 4, 1, 0, 1);
        assert_eq!(&row(&ctx, 4)[4..9], &[1, 0x15, 0x16, 0x17, 1]);
        assert_eq!(ecx, STRIDE - 4);
        // Unclipped, `shade_c` keeps to 800 by 600 rather than the view limits.
        assert_eq!(draw_tinted(&mut ctx, 16, 0, 1, 0, 1), 15);
        shade_c(&mut ctx, 15, 6, 1, 0);
        assert_eq!(ctx.rd8(SCREEN + 6 * STRIDE + 16), 0x11);
    }

    #[test]
    fn clipped_runs_go_pixel_by_pixel() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        // Corner at (0, 0): row 0 is above the clip, column 1 left of it.
        let ecx = draw_tinted(&mut ctx, 0, 0, 1, 1, 1);
        assert_eq!(row(&ctx, 0), vec![1; 16]);
        assert_eq!(&row(&ctx, 1)[..5], &[1, 1, 0x16, 0x17, 1]);
        assert_eq!(ecx, STRIDE - 4);
        // Past the bottom row: stops there.
        assert_eq!(draw_tinted(&mut ctx, 4, 5, 1, 1, 1), 6);
        shade_b(&mut ctx, 10, 3, 1, 1);
        assert_eq!(&row(&ctx, 3)[10..14], &[1, 0x11, 0x11, 1]);
        shade_d(&mut ctx, 10, 2, 1, 1);
        draw_filled(&mut ctx, 10, 2, 1, 1, 9);
        assert_eq!(&row(&ctx, 2)[10..14], &[1, 9, 9, 1]);
    }

    #[test]
    fn outside_the_clip_returns_the_limit() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        assert_eq!(draw_tinted(&mut ctx, 13, 2, 1, 1, 1), 12);
        assert_eq!(draw_tinted(&mut ctx, 2, 7, 1, 1, 1), 6);
        assert_eq!(draw_tinted(&mut ctx, 0xfffb, 2, 1, 1, 1), 2);
        assert_eq!(draw_tinted(&mut ctx, 2, 0xfffd, 1, 1, 1), 0);
        // A sprite with no rows: the top row limit it compared last.
        ctx.wr16(0x0062_0002, 0);
        assert_eq!(draw_tinted(&mut ctx, 2, 2, 1, 1, 1), 1);
        assert_eq!(row(&ctx, 2), vec![1; 16]);
    }
}
