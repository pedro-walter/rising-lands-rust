//! The mini-map overlay and the scrolling view: conversions between mini-map pixels and map
//! tiles, and keeping the overlay and the view inside their limits. Roles are inferred from the
//! ports and *unverified* ([`crate::layout::map`]).

use crate::layout::map::*;
use crate::layout::sprites::{REMAP_A, SCREEN_BUFFER};
use crate::layout::units::LIST_OWNER;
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

/// The three mini-map buffers (one byte per overlay pixel, a row of 0x80 bytes): what is shown,
/// and two layers.
pub(crate) const BUF_SHOWN: u32 = 0x507d5c;
pub(crate) const BUF_LAYER_B: u32 = 0x507d60;
pub(crate) const BUF_LAYER_C: u32 = 0x507d64;

/// Guest `0x469f00`: sets the shown buffer ([`BUF_SHOWN`]) to 2 and the two layers to 0, each
/// `minimap_w * minimap_h` bytes (the code of the fragment at `0x469f36` runs inline).
#[port(0x469f00, frame = 0x8, abi = "", check = 0x9df3_f194, clobbers = "eax, eflags")]
pub fn clear_buffers(ctx: &mut Ctx) {
    let n = MINIMAP_H.get(ctx) as u32 * MINIMAP_W.get(ctx) as u32;
    let p = ctx.rd32(BUF_SHOWN);
    crate::crt::string::memset(ctx, p, 2, n);
    clear_layers(ctx);
}

/// Clears the two layer buffers (the fragment `0x469f36`).
fn clear_layers(ctx: &mut Ctx) {
    let n = MINIMAP_W.get(ctx) as u32 * MINIMAP_H.get(ctx) as u32;
    let p = ctx.rd32(BUF_LAYER_B);
    crate::crt::string::memset(ctx, p, 0, n);
    let n = MINIMAP_W.get(ctx) as u32 * MINIMAP_H.get(ctx) as u32;
    let p = ctx.rd32(BUF_LAYER_C);
    crate::crt::string::memset(ctx, p, 0, n);
}

/// Guest `0x469f68`: allocates the three mini-map buffers (`w * h` bytes each), then sets the
/// shown one to 2 and clears the layers.
#[port(0x469f68, frame = 0x8, abi = "", check = 0x320c_281a, clobbers = "eax, eflags")]
pub fn alloc_buffers(ctx: &mut Ctx) {
    for buf in [BUF_SHOWN, BUF_LAYER_B, BUF_LAYER_C] {
        let n = MINIMAP_W.get(ctx) as u32 * MINIMAP_H.get(ctx) as u32;
        let p = crate::memory::alloc_locked(ctx, n);
        ctx.wr32(buf, p);
    }
    let n = MINIMAP_W.get(ctx) as u32 * MINIMAP_H.get(ctx) as u32;
    let p = ctx.rd32(BUF_SHOWN);
    crate::crt::string::memset(ctx, p, 2, n);
    clear_layers(ctx);
}

/// Guest `0x46a19e`: sets the overlay position to (`x`, `y`) plus the relative position
/// ([`MINIMAP_REL_X`], [`MINIMAP_REL_Y`]), a negative coordinate (as a signed word) becoming 0,
/// then clamps it ([`clamp`]).
#[port(0x46a19e, abi = "eax=x:u16, edx=y:u16", check = 0xe928_17ae, clobbers = "eax, edx, eflags")]
pub fn place(ctx: &mut Ctx, x: u16, y: u16) {
    let x = x.wrapping_add(MINIMAP_REL_X.get(ctx));
    let y = y.wrapping_add(MINIMAP_REL_Y.get(ctx));
    MINIMAP_X.set(ctx, if (x as i16) < 0 { 0 } else { x });
    MINIMAP_Y.set(ctx, if (y as i16) < 0 { 0 } else { y });
    clamp(ctx);
}

/// Guest `0x46a388`: paints the overlay cell of map tile `tile` (`y << 8 | x`) for clan `clan`
/// in the buffers, for the cell mode `mode` (1 to 7, anything else paints nothing). The cell is
/// the tile scaled to the overlay: its corner `(x * w / map_w, y * h / map_h)` and a size of
/// `w / map_w` by `h / map_h` pixels (at least 1), in a buffer of rows 0x80 apart. The index of
/// a pixel multiplies the row by the overlay height (not its width), as in the original.
///
/// * 1 and 3: the terrain value through the remap table, for the list owner clan only.
/// * 2: the first non-zero of layer B, layer C, else the plain terrain value, for the owner.
/// * 4: layer B gets the clan's tint colour, and so does the shown pixel when the tile is clear
///   of fog.
/// * 5: layer B cleared; when the owner's plane is clear, the shown pixel gets layer C, the
///   terrain when that is empty and the tile is clear of fog, or the remapped terrain when it
///   is fogged.
/// * 6: layer C gets the tint colour plus 2; when clear of fog the shown pixel gets layer B,
///   else layer C.
/// * 7: layer C cleared; the same as 5 with the layers swapped.
#[port(
    0x46a388,
    frame = 0x38,
    abi = "eax=clan:u8, edx=mode:u8, ebx=tile:u16",
    check = 0x9cf0_1b1d,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn paint_tile(ctx: &mut Ctx, clan: u8, mode: u8, tile: u16) {
    use crate::map::tiles::{fog_low5_clear, plane_low5_clear, tile_terrain_value};
    let (x, y) = ((tile & 0xff) as u32, (tile >> 8) as u32);
    let (mw, mh) = (MINIMAP_W.get(ctx) as u32, MINIMAP_H.get(ctx) as u32);
    let (map_w, map_h) = (MAP_WIDTH.get(ctx) as u32, MAP_HEIGHT.get(ctx) as u32);
    let px = x * mw / map_w;
    let py = y * mh / map_h;
    let mut cw = mw / map_w;
    let mut ch = mh / map_h;
    if cw as u16 == 0 {
        cw = 1;
    }
    if ch as u16 == 0 {
        ch = 1;
    }
    let mut ebx = (py & 0xffff_0000) | (py as u16).wrapping_mul(mh as u16) as u32;
    ebx = ebx.wrapping_add(px);
    let row_advance = 0x80u32.wrapping_sub(cw);
    let mode = mode.wrapping_sub(1);
    let mut row: u32 = 0;
    while (row as u16) < ch as u16 {
        let mut col: u32 = 0;
        while (col as u16) < cw as u16 {
            let idx = ebx as u16 as u32;
            // Each buffer pointer is read when the original does, so that only what it reads is.
            let pa = |ctx: &Ctx| ctx.rd32(BUF_SHOWN).wrapping_add(idx);
            let pb = |ctx: &Ctx| ctx.rd32(BUF_LAYER_B).wrapping_add(idx);
            let pc = |ctx: &Ctx| ctx.rd32(BUF_LAYER_C).wrapping_add(idx);
            let list_owner = |ctx: &Ctx| LIST_OWNER.get(ctx);
            let terrain = |ctx: &mut Ctx| tile_terrain_value(ctx, tile as u32) as u8;
            let remapped = |ctx: &mut Ctx| {
                let t = tile_terrain_value(ctx, tile as u32) as u8;
                ctx.rd8(REMAP_A.get(ctx).wrapping_add(t as u32))
            };
            let fog_clear = |ctx: &mut Ctx| {
                let owner = list_owner(ctx);
                fog_low5_clear(ctx, tile as u32, owner) as u8 != 0
            };
            let plane_clear = |ctx: &mut Ctx| {
                let owner = list_owner(ctx);
                plane_low5_clear(ctx, tile as u32, owner) as u8 != 0
            };
            match mode {
                0 | 2 => {
                    if clan == list_owner(ctx) {
                        let v = remapped(ctx);
                        ctx.wr8(pa(ctx), v);
                    }
                }
                1 => {
                    if clan == list_owner(ctx) {
                        let vb = ctx.rd8(pb(ctx));
                        let v = if vb != 0 {
                            vb
                        } else {
                            let vc = ctx.rd8(pc(ctx));
                            if vc != 0 { vc } else { terrain(ctx) }
                        };
                        ctx.wr8(pa(ctx), v);
                    }
                }
                3 => {
                    let t = crate::sprites::tint_colour(ctx, clan);
                    ctx.wr8(pb(ctx), t);
                    if fog_clear(ctx) {
                        let t = crate::sprites::tint_colour(ctx, clan);
                        ctx.wr8(pa(ctx), t);
                    }
                }
                4 => {
                    ctx.wr8(pb(ctx), 0);
                    if plane_clear(ctx) {
                        let v = if fog_clear(ctx) {
                            let vc = ctx.rd8(pc(ctx));
                            if vc == 0 { terrain(ctx) } else { vc }
                        } else {
                            remapped(ctx)
                        };
                        ctx.wr8(pa(ctx), v);
                    }
                }
                5 => {
                    let t = crate::sprites::tint_colour(ctx, clan).wrapping_add(2);
                    ctx.wr8(pc(ctx), t);
                    if fog_clear(ctx) {
                        let vb = ctx.rd8(pb(ctx));
                        let v = if vb != 0 { vb } else { ctx.rd8(pc(ctx)) };
                        ctx.wr8(pa(ctx), v);
                    }
                }
                6 => {
                    ctx.wr8(pc(ctx), 0);
                    if plane_clear(ctx) {
                        let v = if fog_clear(ctx) {
                            let vb = ctx.rd8(pb(ctx));
                            if vb != 0 { vb } else { terrain(ctx) }
                        } else {
                            remapped(ctx)
                        };
                        ctx.wr8(pa(ctx), v);
                    }
                }
                _ => {}
            }
            col += 1;
            ebx = ebx.wrapping_add(1);
        }
        row += 1;
        ebx = ebx.wrapping_add(row_advance);
    }
}

/// Guest `0x46a70c`: draws the overlay on the screen buffer: its frame (the rectangle one pixel
/// out on each side, colour 0x14), the shown buffer row by row (0x320 bytes a screen row, from
/// one pixel in), then the outline (colour 1) of the part of it the view covers.
#[port(0x46a70c, frame = 0x34, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw(ctx: &mut Ctx) {
    let (mx, my) = (MINIMAP_X.get(ctx), MINIMAP_Y.get(ctx));
    let (w, h) = (MINIMAP_W.get(ctx), MINIMAP_H.get(ctx));
    let mut dst = SCREEN_BUFFER.get(ctx).wrapping_add((my as u32 + 1) * 0x320 + (mx as u32 + 1));
    crate::sprites::outline_rect(
        ctx,
        mx,
        my,
        mx.wrapping_add(w).wrapping_add(1),
        my.wrapping_add(h).wrapping_add(1),
        0x14,
        1,
    );
    let mut src = ctx.rd32(BUF_SHOWN);
    let mut row: u32 = 0;
    while (row as u16) < MINIMAP_H.get(ctx) {
        let w = MINIMAP_W.get(ctx) as u32;
        let mut line = vec![0u8; w as usize];
        ctx.rd_bytes(src, &mut line);
        ctx.wr_bytes(dst, &line);
        row += 1;
        dst = dst.wrapping_add(0x320);
        src = src.wrapping_add(MINIMAP_W.get(ctx) as u32);
    }
    let (vx, vy) = (VIEW_X.get(ctx) as u32, VIEW_Y.get(ctx) as u32);
    let (vw, vh) = (VIEW_W.get(ctx) as u32, VIEW_H.get(ctx) as u32);
    let (w, h) = (MINIMAP_W.get(ctx) as u32, MINIMAP_H.get(ctx) as u32);
    let (map_w, map_h) = (MAP_WIDTH.get(ctx) as u32, MAP_HEIGHT.get(ctx) as u32);
    let a = vx * w / map_w;
    let b = vy * h / map_h;
    let c = (vw + vx) * w / map_w;
    let d = (vh + vy) * h / map_h;
    let (mx1, my1) = (mx.wrapping_add(1), my.wrapping_add(1));
    crate::sprites::outline_rect(
        ctx,
        mx1.wrapping_add(a as u16),
        my1.wrapping_add(b as u16),
        mx1.wrapping_add(c as u16),
        my1.wrapping_add(d as u16),
        1,
        1,
    );
}

#[cfg(test)]
mod tests;
