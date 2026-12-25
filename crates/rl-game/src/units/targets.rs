//! The nearest-target search of an attacking unit (P3-023). Roles are inferred from the code.

use crate::diplomacy::allied;
use crate::layout::map::TILE_OCCUPANT_PTR;
use crate::layout::units::unit;
use crate::misc::util::dist_sq;
use crate::port::{Ctx, Mem, port};
use crate::units::footprint::first_target_in_range;

/// Whether unit type `kind` may target the units of type 0x10 (and searches all units first).
fn long_reach(kind: u8) -> bool {
    matches!(kind, 2 | 8)
}

/// The start and length of the range `centre - range ..= centre + range` along one axis,
/// clipped at 0 (not at the map's far edge).
fn span(centre: u32, range: u32) -> (u32, u32) {
    let len = 2 * range + 1;
    if centre > range { (centre - range, len) } else { (0, len - (range - centre)) }
}

/// Guest `0x453f74`: the target of unit `slot`. Types 2 and 8 first take the
/// [`first_target_in_range`] of all units. Otherwise (or when that finds none) it scans the map
/// square of side `2 * range + 1` around the unit (its byte at +0xbb, clipped at the top and left
/// edges and at 256) for the nearest unit occupant that is not under construction, not an ally of
/// the unit's clan, not of type 0xa or 0x11 (type 0x10 only for types 2 and 8), within the squared
/// range. The squared distances are compared as words. Returns its slot, or `0xffff`.
#[port(0x453f74, frame = 0x50, abi = "eax=slot:u16 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn nearest_target(ctx: &mut Ctx, slot: u16) -> u32 {
    let me = unit(ctx, slot as u32);
    let kind = me.kind(ctx);
    if long_reach(kind) {
        let r = first_target_in_range(ctx, slot);
        if r as u16 != 0xffff {
            return r;
        }
    }
    let tile = me.tile(ctx) as u32;
    let (x, y) = (tile % 0x100, tile / 0x100);
    let range = me.range(ctx) as u32;
    let (x0, w) = span(x, range);
    let (y0, h) = span(y, range);
    let mut found = None;
    let mut best: u16 = 0xffff;
    let mut idx = y0 * 0x100 + x0;
    let mut row = y0 as u16;
    while (row as i16 as i32) < (y0 & 0xffff) as i32 + (h & 0xffff) as i32 {
        if (row as i16 as i32) < 0x100 {
            let mut col = x0 as u16;
            while (col as i16 as i32) < (x0 & 0xffff) as i32 + (w & 0xffff) as i32 {
                if (col as i16 as i32) < 0x100 {
                    let at = TILE_OCCUPANT_PTR.get(ctx).wrapping_add((idx & 0xffff) * 2);
                    let occ = ctx.rd16(at);
                    if occ & 0xc000 == 0x4000 {
                        let id = ((occ & 0x3ff8) >> 3) as u32;
                        if let Some(d) = target_distance(ctx, &me, kind, id, x, y, col, row)
                            && d <= ((range * range) & 0xffff) as u16
                            && d < best
                        {
                            best = d;
                            found = Some(id);
                        }
                    }
                }
                idx = idx.wrapping_add(1);
                col = col.wrapping_add(1);
            }
        }
        idx = idx.wrapping_add(0x100u32.wrapping_sub(w));
        row = row.wrapping_add(1);
    }
    found.unwrap_or(0xffff)
}

/// The squared distance (as a word) from (`x`, `y`) to (`col`, `row`) when unit `id` is a target
/// for `me` (of type `kind`), else `None`.
#[allow(clippy::too_many_arguments)]
fn target_distance(
    ctx: &mut Ctx,
    me: &crate::layout::units::Unit,
    kind: u8,
    id: u32,
    x: u32,
    y: u32,
    col: u16,
    row: u16,
) -> Option<u16> {
    let o = unit(ctx, id);
    let owner = o.owner(ctx);
    if owner == 0xc8 || allied(ctx, owner, me.owner(ctx)) {
        return None;
    }
    match o.kind(ctx) {
        0xa | 0x11 => return None,
        0x10 if !long_reach(kind) => return None,
        _ => {}
    }
    Some(dist_sq(ctx, x as u16, y as u16, col, row) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::units::UNITS_PTR;
    use crate::port::testing::FlatBackend;

    const OCC: u32 = 0x70_0000;

    fn put(ctx: &mut Ctx, slot: u32, owner: u8, kind: u8, tile: u16) {
        let u = unit(ctx, slot);
        u.set_owner(ctx, owner);
        u.set_kind(ctx, kind);
        u.set_tile(ctx, tile);
        ctx.wr16(OCC + tile as u32 * 2, 0x4000 | (slot as u16) << 3);
    }

    #[test]
    fn the_nearest_hostile_unit_in_the_square_is_the_target() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        crate::players::alloc_players(&mut ctx);
        UNITS_PTR.set(&mut ctx, 0x64_0000);
        TILE_OCCUPANT_PTR.set(&mut ctx, OCC);
        put(&mut ctx, 1, 0, 0, 0x0202);
        unit(&ctx, 1).set_range(&mut ctx, 3);
        assert_eq!(nearest_target(&mut ctx, 1), 0xffff);
        put(&mut ctx, 2, 1, 0, 0x0404);
        put(&mut ctx, 3, 1, 0, 0x0303);
        put(&mut ctx, 4, 1, 0x11, 0x0203);
        put(&mut ctx, 5, 1, 0x10, 0x0201);
        assert_eq!(nearest_target(&mut ctx, 1), 3);
        unit(&ctx, 1).set_kind(&mut ctx, 2);
        assert_eq!(nearest_target(&mut ctx, 1), 5);
    }

    #[test]
    fn the_square_is_clipped_at_zero() {
        assert_eq!((span(5, 3), span(1, 3), span(0, 0)), ((2, 7), (0, 5), (0, 1)));
    }
}
