//! The mini-map overlay and the scrolling view: conversions between mini-map pixels and map
//! tiles, and keeping the overlay and the view inside their limits. Roles are inferred from the
//! ports and *unverified* ([`crate::layout::map`]).

use crate::layout::map::*;
use crate::layout::video::VIEW_OFFSET_DWORD;
use crate::port::{Ctx, Mem, port};

/// Guest `0x46a01b`: keeps the overlay position ([`MINIMAP_X`], [`MINIMAP_Y`]) inside the view,
/// with the signed border (the top byte of the dword at [`VIEW_OFFSET_DWORD`], times 32): below
/// the border it is set to it, and when the overlay would reach past the view width (or height)
/// less the border, it is moved back to fit (with a 2 pixel gap). Then the view origin is pulled
/// back so that the view ends at the map's edge.
#[port(0x46a01b, abi = "", check = 0xec57_76d1, clobbers = "eax, eflags")]
pub fn clamp(ctx: &mut Ctx) {
    let border = ((ctx.rd8(VIEW_OFFSET_DWORD + 3) as i8 as i32) << 5) as u32;
    for (pos, size, extent) in
        [(MINIMAP_X, MINIMAP_W.get(ctx), VIEW_W.get(ctx)), (MINIMAP_Y, MINIMAP_H.get(ctx), VIEW_H.get(ctx))]
    {
        let at = pos.get(ctx) as i32;
        if at < border as i32 {
            pos.set(ctx, border as u16);
        } else if at + size as i32 + 2 > ((extent as u32) << 5).wrapping_sub(border) as i32 {
            pos.set(ctx, ((extent as u32) << 5).wrapping_sub(border).wrapping_sub(size as u32).wrapping_sub(2) as u16);
        }
    }
    for (origin, extent, limit) in [(VIEW_X, VIEW_W, MAP_WIDTH), (VIEW_Y, VIEW_H, MAP_HEIGHT)] {
        let (o, e, l) = (origin.get(ctx) as u32, extent.get(ctx) as u32, limit.get(ctx) as u32);
        if o + e >= l {
            origin.set(ctx, l.wrapping_sub(e) as u16);
        }
    }
}

/// Guest `0x46a1d7`: stores the overlay position less (`x`, `y`) in [`MINIMAP_REL_X`] and
/// [`MINIMAP_REL_Y`].
#[port(0x46a1d7, abi = "eax=x:u16, edx=y:u16", check = 0x3000_841c, clobbers = "eax, eflags")]
pub fn set_relative(ctx: &mut Ctx, x: u16, y: u16) {
    MINIMAP_REL_X.set(ctx, MINIMAP_X.get(ctx).wrapping_sub(x));
    MINIMAP_REL_Y.set(ctx, MINIMAP_Y.get(ctx).wrapping_sub(y));
}

/// Guest `0x46a1f8`: writes the overlay position as two words at `x_out` and `y_out`.
#[port(0x46a1f8, abi = "eax=x_out:u32, edx=y_out:u32", check = 0xc98b_454f, clobbers = "eax, eflags")]
pub fn position(ctx: &mut Ctx, x_out: u32, y_out: u32) {
    let x = MINIMAP_X.get(ctx);
    ctx.wr16(x_out, x);
    let y = MINIMAP_Y.get(ctx);
    ctx.wr16(y_out, y);
}

/// Guest `0x46a20e`: writes the overlay size as two words at `w_out` and `h_out`.
#[port(0x46a20e, abi = "eax=w_out:u32, edx=h_out:u32", check = 0xabed_75dc, clobbers = "eax, eflags")]
pub fn size(ctx: &mut Ctx, w_out: u32, h_out: u32) {
    let w = MINIMAP_W.get(ctx);
    ctx.wr16(w_out, w);
    let h = MINIMAP_H.get(ctx);
    ctx.wr16(h_out, h);
}

/// Guest `0x46a224`: the tile (`y << 8 | x`) under the overlay point (`px`, `py`): each coordinate
/// scaled from overlay pixels to map tiles, truncated toward zero. A zero overlay size is a
/// divide error in the original, a panic here.
#[port(0x46a224, abi = "eax=px:u16, edx=py:u16 -> eax", check = 0x9d24_a63c, clobbers = "edx, eflags")]
pub fn tile_at(ctx: &mut Ctx, px: u16, py: u16) -> u32 {
    let x = (px as i32 * MAP_WIDTH.get(ctx) as i32) / MINIMAP_W.get(ctx) as i32;
    let y = (py as i32 * MAP_HEIGHT.get(ctx) as i32) / MINIMAP_H.get(ctx) as i32;
    ((y << 8) + x) as u32
}

/// Scales the overlay point `p` to the view origin that centres the view on it: the view's
/// extent in overlay pixels (`extent * size / map`, halved toward zero) is taken off, the result
/// scaled to map tiles, kept to a word.
fn centred(p: u16, extent: u16, size: u16, map: u16) -> i16 {
    let (extent, size, map) = (extent as i32, size as i32, map as i32);
    let q = extent.wrapping_mul(size) / map;
    let half = (q - (q >> 31)) >> 1;
    ((p as i32 - half).wrapping_mul(map) / size) as i16
}

/// Guest `0x46a273`: the view origin that centres the view on the overlay point (`px`, `py`),
/// written as words to `x_out` and `y_out`: 0 at the least, and no further than the map's edge
/// less the view size.
#[port(
    0x46a273,
    abi = "eax=px:u16, edx=py:u16, ebx=x_out:u32, ecx=y_out:u32",
    check = 0xf5da_f972,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn centre_on(ctx: &mut Ctx, px: u16, py: u16, x_out: u32, y_out: u32) {
    let (vw, vh) = (VIEW_W.get(ctx), VIEW_H.get(ctx));
    let (mw, mh) = (MAP_WIDTH.get(ctx), MAP_HEIGHT.get(ctx));
    let x = centred(px, vw, MINIMAP_W.get(ctx), mw);
    let y = centred(py, vh, MINIMAP_H.get(ctx), mh);
    let mut x = x.max(0) as i32;
    let mut y = y.max(0) as i32;
    if x + vw as i32 > mw as i32 {
        x = mw as i32 - vw as i32;
    }
    if vh as i32 + y > mh as i32 {
        y = mh as i32 - vh as i32;
    }
    ctx.wr16(x_out, x as u16);
    ctx.wr16(y_out, y as u16);
}

#[cfg(test)]
mod tests;
