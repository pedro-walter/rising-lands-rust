//! Drawing the moving records: choosing the ones in view, putting them in drawing order and
//! drawing one of them. Roles are inferred and *unverified* (no standard scenario reaches them).

use crate::layout::map::{VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::projectiles::*;
use crate::layout::units::LIST_OWNER;
use crate::map::tiles::{fog_low5_clear, plane_low5_clear};
use crate::port::{Ctx, Mem, port};
use crate::sprites;

/// The record `index` of the table.
fn record(ctx: &Ctx, index: u32) -> Projectile {
    Projectile::from_addr(PROJECTILES_PTR.get(ctx).wrapping_add(index.wrapping_mul(Projectile::STRIDE)))
}

/// The tile (`y << 8 | x`, in the low 16 bits) a record stands on, and its sort key: the same
/// number with the sum not truncated.
fn tile_key(ctx: &Ctx, r: Projectile) -> u32 {
    (r.x(ctx) as u32 >> 5) + ((r.y(ctx) as u32 >> 5) << 8)
}

/// Guest `0x46fc8b`: collects into the word list at `list` the index of every active record whose
/// tile is clear of the list owner's plane and fog bits ([`plane_low5_clear`], [`fog_low5_clear`])
/// and lies in the view (from the view origin, signed, to the origin plus the size plus 2 in x and
/// plus 10 in y), then sorts the list by tile key (`y << 8 | x`, compared as words), ties
/// going to the later record. Returns how many indexes it holds.
#[port(0x46fc8b, frame = 0x24, abi = "eax=list:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn collect_visible(ctx: &mut Ctx, list: u32) -> u32 {
    let mut count: u32 = 0;
    for i in 0..PROJECTILE_COUNT {
        let r = record(ctx, i);
        if r.active(ctx) == 0 {
            continue;
        }
        let (x, y) = (r.x(ctx) as u32 >> 5, r.y(ctx) as u32 >> 5);
        let tile = tile_key(ctx, r) & 0xffff;
        let owner = LIST_OWNER.get(ctx);
        if plane_low5_clear(ctx, tile, owner) as u8 == 0 || fog_low5_clear(ctx, tile, owner) as u8 == 0 {
            continue;
        }
        // The view words are read as the tests need them.
        if (x as i32) < VIEW_X.get(ctx) as i16 as i32 || (y as i32) < VIEW_Y.get(ctx) as i16 as i32 {
            continue;
        }
        if x >= VIEW_X.get(ctx) as u32 + VIEW_W.get(ctx) as u32 + 2 {
            continue;
        }
        if y >= VIEW_Y.get(ctx) as u32 + VIEW_H.get(ctx) as u32 + 10 {
            continue;
        }
        ctx.wr16(list.wrapping_add((count as u16 as u32) * 2), i as u16);
        count += 1;
    }
    let key = |ctx: &mut Ctx, at: u32| -> u32 {
        let id = ctx.rd16(list.wrapping_add((at as u16 as u32) * 2)) as u32;
        let r = record(ctx, id);
        tile_key(ctx, r)
    };
    let mut i: u32 = 0;
    while (i as u16) < (count as u16) {
        let mut best = key(ctx, i);
        let mut best_at = i;
        let mut j = i.wrapping_add(1);
        while (j as u16) < (count as u16) {
            let k = key(ctx, j);
            if (k as u16) <= (best as u16) {
                best = k;
                best_at = j;
            }
            j = j.wrapping_add(1);
        }
        let (a, b) = (list.wrapping_add((best_at as u16 as u32) * 2), list.wrapping_add((i as u16 as u32) * 2));
        let (va, vb) = (ctx.rd16(a), ctx.rd16(b));
        ctx.wr16(b, va);
        ctx.wr16(a, vb);
        i = (i as u16 as u32) + 1;
    }
    count
}

/// How a sprite of [`draw`] is put on the screen.
#[derive(Clone, Copy)]
enum How {
    Plain,
    ShadeA,
    ShadeB,
}

/// Guest `0x46ff70`: draws record `id` when it is active and its tile is clear of the list
/// owner's fog bits. Its position relative to the view origin (32 pixels per tile) is the
/// reference point; each kind (1 to 0x22, others draw nothing) puts one to three sprites at its
/// own offsets, the sprite being a per-kind base plus the animation counter (and for kinds 0x18,
/// 0x19 and 0x1b a step of the variant byte): drawn plain, shaded through the first colour table
/// (kind 0x1f, and a first copy of kinds 0x09 to 0x0d) or through the second (0x1d, 0x1e, 0x20).
/// The counter, variant and the dword at +0x24 are read only by the kinds that use them.
#[port(0x46ff70, frame = 0x20, abi = "eax=id:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw(ctx: &mut Ctx, id: u16) {
    let r = record(ctx, id as u32);
    if r.active(ctx) == 0 {
        return;
    }
    let tile = tile_key(ctx, r) & 0xffff;
    let owner = LIST_OWNER.get(ctx);
    if fog_low5_clear(ctx, tile, owner) as u8 == 0 {
        return;
    }
    let x = r.x(ctx).wrapping_sub(VIEW_X.get(ctx).wrapping_shl(5));
    let y = r.y(ctx).wrapping_sub(VIEW_Y.get(ctx).wrapping_shl(5));
    let kind = r.kind(ctx);
    // Puts sprite `base` (+ the counter, + `extra`) at the reference point less `(dx, dy)`.
    let put = |ctx: &mut Ctx, how: How, dx: u16, dy: u16, base: u16, extra: u16| {
        let sprite = base.wrapping_add(r.frame(ctx) as u16).wrapping_add(extra);
        put_at(ctx, how, x.wrapping_sub(dx), y.wrapping_sub(dy), sprite);
    };
    // The sprite row of the variant byte, in 32 frame rows of two variants each.
    let rows = |ctx: &mut Ctx| (((r.variant(ctx) as i32 - 1) / 2) << 5) as u16;
    use How::*;
    match kind {
        1 => put(ctx, Plain, 9, 7, 0x2a7c, 0),
        2..=5 => {
            let base = [0x2a80u16, 0x2a84, 0x2a88, 0x2a8c][kind as usize - 2];
            let sprite = base.wrapping_add(r.frame(ctx) as u16);
            let lift = (r.dword_24(ctx) >> 8) as u16;
            put_at(ctx, Plain, x.wrapping_sub(9), y.wrapping_sub(7).wrapping_sub(lift), sprite);
        }
        6 => put(ctx, Plain, 0, 0, 0x2075, 0),
        7 => put(ctx, Plain, 0x14, 0, 0x2095, 0),
        8 => put(ctx, Plain, 0x18, 0x10, 0x20b5, 0),
        0x09..=0x0d => {
            let sprite = (kind as u16).wrapping_add(0x2a87);
            put_at(ctx, ShadeA, x.wrapping_sub(1), y.wrapping_sub(1), sprite);
            let lift = (r.dword_24(ctx) >> 8) as u16;
            put_at(ctx, Plain, x.wrapping_sub(1), y.wrapping_sub(1).wrapping_sub(lift), sprite);
        }
        0x0e => put(ctx, Plain, 0, 0, 0x2a9a, 0),
        0x0f => put(ctx, Plain, 0, 0, 0x2aba, 0),
        0x10 => put(ctx, Plain, 0, 0, 0x2aca, 0),
        0x11 => put(ctx, Plain, 9, 7, 0x2a80, 0),
        0x12 => put(ctx, Plain, 0x25, 0x26, 0x2115, 0),
        0x13 => put(ctx, Plain, 0x21, 0x1f, 0x2135, 0),
        0x14 => put(ctx, Plain, 5, 5, 0x235d, 0),
        0x15 => put(ctx, Plain, 6, 6, 0x2355, 0),
        0x16 => put(ctx, Plain, 3, 3, 0x2365, 0),
        0x17 => put(ctx, Plain, 4, 4, 0x236d, 0),
        0x18 => {
            let extra = rows(ctx);
            put(ctx, Plain, 0x4b, 0x34, 0x2155, extra);
        }
        0x19 => {
            let extra = rows(ctx);
            put(ctx, Plain, 0x5b, 0x3b, 0x2255, extra);
        }
        0x1a => put(ctx, Plain, 0, 0, 0x2ada, 0),
        0x1b => {
            let step = (r.variant(ctx) as u16).wrapping_sub(1).wrapping_shl(3);
            put(ctx, Plain, 0x44, 0x31, 0x1eb5, step);
        }
        0x1d | 0x1e => {
            let (d, base) = if kind == 0x1d { (8, 0x2c1d) } else { (0x21, 0x2bbd) };
            let sprite = base + r.frame(ctx) as u16;
            for step in [0, 0x20, 0x40] {
                put_at(ctx, ShadeB, x.wrapping_sub(d), y.wrapping_sub(d), sprite.wrapping_add(step));
            }
        }
        0x1f | 0x20 => {
            let how = if kind == 0x1f { ShadeA } else { ShadeB };
            put(ctx, how, 0x18, 0x10, 0x20b5, 0);
            put(ctx, how, 0, 0, 0x2075, 0);
        }
        0x22 => put(ctx, Plain, 0x51, 0x36, 0x20d5, 0),
        _ => {}
    }
}

/// Draws (or shades) sprite `sprite` with its corner at `(x, y)`, clipped to the view.
fn put_at(ctx: &mut Ctx, how: How, x: u16, y: u16, sprite: u16) {
    match how {
        How::Plain => {
            sprites::draw_clipped(ctx, x, y, sprite, 1);
        }
        How::ShadeA => sprites::runs::shade_a(ctx, x, y, sprite, 1),
        How::ShadeB => sprites::runs::shade_b(ctx, x, y, sprite, 1),
    }
}

#[cfg(test)]
mod tests;
