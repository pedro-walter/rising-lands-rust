//! Starting a route request for the selected unit (P3-019).
//!
//! `0x43b30b` stores the request ([`SELECTED_UNIT`], its terrain mask and footprint, the result
//! buffer) and picks the tile to head for: the target itself when the unit can stand there, else
//! the first standable tile on a square ring around the target, radius 1 to 29, sides in the order
//! top row, bottom row, left column, right column. A ring that reaches the start tile gives the
//! start. [`crate::units::route::plan_route`] then plans the way there.

use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH};
use crate::layout::units::{self, SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, SELECTION_VALUE};
use crate::layout::waves::SPAWN_TEST;
use crate::map::same_occupant;
use crate::port::{Ctx, Mem, port};
use crate::units::line::{PATH_FOOTPRINT, PATH_MASK, can_stand_with, facing_towards};
use crate::units::route::{
    NO_BUILDING_TARGET, NO_UNIT_TARGET, ROUTE_CLAN, ROUTE_DEST, ROUTE_DONE, ROUTE_RESULT, ROUTE_START,
};
use rl_mem::Global;

/// A word: the stand-in tile picked by the ring search, `0xffff` when there is none (also the
/// value while the target itself is used).
pub(crate) const ROUTE_TARGET: Global<u16> = Global::new(0x4e0f4a);

/// The ring search can find no tile at or beyond this radius.
const MAX_RADIUS: i32 = 0x1e;

/// Ring search around `dest` (see the module notes); `None` when no tile qualifies. The bounds
/// tests are the original's, including two slips: a row tile may sit one column past the map,
/// and a column tile is tested against the map height with its x, and lies one row above the
/// row its y test names.
fn ring_search(ctx: &mut Ctx, start: u16, dest: u16, facing: u8) -> Option<u16> {
    if dest == start {
        return Some(dest);
    }
    let width = MAP_WIDTH.get(ctx) as i32;
    let (dx, dy) = ((dest & 0xff) as i32, (dest >> 8) as i32);
    // The height is only read when the column is inside the map.
    if dx >= width || dy >= MAP_HEIGHT.get(ctx) as i32 {
        return None;
    }
    let height = MAP_HEIGHT.get(ctx) as i32;
    let (sx, sy) = ((start & 0xff) as i32, (start >> 8) as i32);
    let stand = |ctx: &mut Ctx, pos: u16| can_stand_with(ctx, pos as u32, facing, false);
    for r in 1..MAX_RADIUS {
        if (dx - sx).abs().max((dy - sy).abs()) == r {
            return Some(start);
        }
        let corner = dest.wrapping_sub(r as u16).wrapping_sub((r as u16) << 8);
        let row = |i: i32| dx + i - r < 0 || dx + i - r > width;
        let column = |j: i32| dy + j - r < 0 || dx + j - r >= height;
        if dy - r >= 0 {
            for i in 0..=2 * r {
                let pos = corner.wrapping_add(i as u16);
                if !row(i) && stand(ctx, pos) {
                    return Some(pos);
                }
            }
        }
        if dy + r < height {
            for i in 0..=2 * r {
                let pos = corner.wrapping_add(((2 * r) as u16) << 8).wrapping_add(i as u16);
                if !row(i) && stand(ctx, pos) {
                    return Some(pos);
                }
            }
        }
        if dx - r >= 0 {
            for j in 1..2 * r {
                let pos = corner.wrapping_add(((j - 1) as u16) << 8);
                if !column(j) && stand(ctx, pos) {
                    return Some(pos);
                }
            }
        }
        if dx + r < width {
            for j in 1..2 * r {
                let pos = corner.wrapping_add((2 * r) as u16).wrapping_add(((j - 1) as u16) << 8);
                if !column(j) && stand(ctx, pos) {
                    return Some(pos);
                }
            }
        }
    }
    None
}

/// Guest `0x43b30b`: starts a route request for unit `unit` from tile `start` (the low word of
/// EAX) to `dest`, with terrain mask `mask`, result buffer `buf` (its count word is cleared) and
/// the two fallback switches of [`crate::units::route::plan_route`]. Picks the tile to head for
/// (see the module notes), stores it in [`ROUTE_START`] / [`ROUTE_DEST`] and returns AL = 1.
/// Returns AL = 0 with [`ROUTE_DONE`] set and [`ROUTE_RESULT`] 7 when that tile does not hold the
/// same thing as the start (`map::same_occupant`), 6 when there is none; AL = 1 with the request
/// already done when it is the start itself. [`ROUTE_RESULT`] is 2 when the ring search ran, else 1.
///
/// The upper bytes of EAX are what the original leaves: those of `same_occupant` on failure,
/// those of the incoming EAX on success (with AH = 1 when the tile is the start).
#[port(
    0x43b30b,
    frame = 0x1f8,
    abi = "eax=start:u32, edx=dest:u16, ebx=unit:u16, ecx=mask:u8, stack0=buf:u32, stack1=no_unit:u8, stack2=no_building:u8 -> eax",
    check = 0xd7a8_b9d5,
    clobbers = "edx, ebx, ecx, eflags"
)]
#[allow(clippy::too_many_arguments)]
pub fn request_route(
    ctx: &mut Ctx,
    start: u32,
    dest: u16,
    unit: u16,
    mask: u8,
    buf: u32,
    no_unit: u8,
    no_building: u8,
) -> u32 {
    NO_UNIT_TARGET.set(ctx, no_unit);
    SELECTION_FLAG_B.set(ctx, 0);
    ROUTE_DONE.set(ctx, 0);
    NO_BUILDING_TARGET.set(ctx, no_building);
    SELECTION_FLAG_A.set(ctx, 1);
    SELECTION_VALUE.set(ctx, buf);
    SELECTED_UNIT.set(ctx, unit);
    PATH_MASK.set(ctx, mask);
    let record = units::unit(ctx, unit as u32);
    let kind = record.kind(ctx);
    let footprint = ctx.rd8(SPAWN_TEST.addr.wrapping_add(kind as u32));
    PATH_FOOTPRINT.set(ctx, footprint);
    let clan = record.owner(ctx);
    ROUTE_CLAN.set(ctx, clan);
    ctx.wr16(buf, 0);
    ROUTE_TARGET.set(ctx, 0xffff);
    ROUTE_RESULT.set(ctx, 1);

    let from = start as u16;
    let facing = facing_towards(ctx, from as u32, dest as u32);
    let target = if can_stand_with(ctx, dest as u32, facing, false) {
        dest
    } else {
        let found = ring_search(ctx, from, dest, facing).unwrap_or(0xffff);
        ROUTE_TARGET.set(ctx, found);
        ROUTE_RESULT.set(ctx, 2);
        found
    };

    let same = same_occupant(ctx, from as u32, target as u32);
    if same & 0xff == 0 {
        ROUTE_RESULT.set(ctx, 7);
        ROUTE_DONE.set(ctx, 1);
        return same;
    }
    if target == 0xffff {
        ROUTE_RESULT.set(ctx, 6);
        ROUTE_DONE.set(ctx, 1);
        return same & !0xff;
    }
    if from == target {
        ROUTE_DONE.set(ctx, 1);
        SELECTION_FLAG_B.set(ctx, 1);
        return (start & !0xffff) | 0x0101;
    }
    ROUTE_START.set(ctx, from);
    ROUTE_DEST.set(ctx, target);
    (start & !0xff) | 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::{TILE_CLASS_PTR, TILE_FLAGS_PTR, TILE_OCCUPANT_PTR};
    use crate::layout::units::UNITS_PTR;
    use crate::port::testing::FlatBackend;

    /// A 16x16 map where every tile blocks a one-tile walker except `free`.
    fn blocked_map(ctx: &mut Ctx, free: &[u16]) {
        MAP_WIDTH.set(ctx, 16);
        MAP_HEIGHT.set(ctx, 16);
        let (class, flags, occupant, units) = (0x60_0000, 0x61_0000, 0x62_0000, 0x64_0000);
        TILE_CLASS_PTR.set(ctx, class);
        TILE_FLAGS_PTR.set(ctx, flags);
        TILE_OCCUPANT_PTR.set(ctx, occupant);
        UNITS_PTR.set(ctx, units);
        ctx.wr8(units + 0xab, 5);
        ctx.wr16(units + 8, 0xf0f0);
        for tile in 0..0x1_0000u32 {
            let open = free.contains(&(tile as u16));
            ctx.wr8(flags + tile, if open { 0 } else { 1 });
        }
        PATH_MASK.set(ctx, 1);
        PATH_FOOTPRINT.set(ctx, 1);
    }

    #[test]
    fn ring_columns_sit_one_row_up() {
        let mut backend = FlatBackend::default();
        let mut ctx = backend.ctx();
        // (4,5) is left of the target but only (4,4) is tried in its column, and no later ring
        // passes x = 4 below the top and bottom rows.
        blocked_map(&mut ctx, &[0x0504]);
        assert_eq!(ring_search(&mut ctx, 0x0f0f, 0x0505, 1), Some(0x0f0f));
        blocked_map(&mut ctx, &[0x0503]);
        assert_eq!(ring_search(&mut ctx, 0x0f0f, 0x0505, 1), Some(0x0503));
        blocked_map(&mut ctx, &[0x0406]);
        assert_eq!(ring_search(&mut ctx, 0x0f0f, 0x0505, 1), Some(0x0406));
    }

    #[test]
    fn ring_search_gives_up() {
        let mut backend = FlatBackend::default();
        let mut ctx = backend.ctx();
        blocked_map(&mut ctx, &[]);
        assert_eq!(ring_search(&mut ctx, 0x0505, 0x0505, 1), Some(0x0505));
        assert_eq!(ring_search(&mut ctx, 0x0505, 0x0510, 1), None);
    }

    /// Runs the request for unit 0 with mask 1 and returns EAX.
    fn request(ctx: &mut Ctx, start: u32, dest: u16) -> u32 {
        request_route(ctx, start, dest, 0, 1, 0x65_0000, 2, 3)
    }

    #[test]
    fn standable_target_is_used_as_is() {
        let mut backend = FlatBackend::default();
        let mut ctx = backend.ctx();
        blocked_map(&mut ctx, &[0x0505, 0x0f0f]);
        ctx.wr8(SPAWN_TEST.addr, 1);
        ctx.wr16(0x65_0000, 9);
        units::unit(&ctx, 0).set_owner(&mut ctx, 2);
        let eax = request(&mut ctx, 0xabcd_0f0f, 0x0505);
        assert_eq!(eax, 0xabcd_0f01);
        assert_eq!((ROUTE_START.get(&ctx), ROUTE_DEST.get(&ctx)), (0x0f0f, 0x0505));
        assert_eq!((ROUTE_RESULT.get(&ctx), ROUTE_DONE.get(&ctx), ROUTE_TARGET.get(&ctx)), (1, 0, 0xffff));
        assert_eq!(ctx.rd16(0x65_0000), 0, "the result count is cleared");
        assert_eq!((SELECTED_UNIT.get(&ctx), PATH_MASK.get(&ctx), PATH_FOOTPRINT.get(&ctx)), (0, 1, 1));
        assert_eq!(
            (SELECTION_FLAG_A.get(&ctx), SELECTION_FLAG_B.get(&ctx), SELECTION_VALUE.get(&ctx)),
            (1, 0, 0x65_0000)
        );
        assert_eq!((NO_UNIT_TARGET.get(&ctx), NO_BUILDING_TARGET.get(&ctx), ROUTE_CLAN.get(&ctx)), (2, 3, 2));
    }

    #[test]
    fn blocked_target_heads_for_the_ring() {
        let mut backend = FlatBackend::default();
        let mut ctx = backend.ctx();
        blocked_map(&mut ctx, &[0x0404, 0x0f0f]);
        ctx.wr8(SPAWN_TEST.addr, 1);
        assert_eq!(request(&mut ctx, 0x0f0f, 0x0505), 0x0f01);
        assert_eq!((ROUTE_TARGET.get(&ctx), ROUTE_DEST.get(&ctx), ROUTE_RESULT.get(&ctx)), (0x0404, 0x0404, 2));
        assert_eq!(ROUTE_DONE.get(&ctx), 0);
    }

    #[test]
    fn target_that_is_the_start_finishes_at_once() {
        let mut backend = FlatBackend::default();
        let mut ctx = backend.ctx();
        blocked_map(&mut ctx, &[0x0505]);
        ctx.wr8(SPAWN_TEST.addr, 1);
        assert_eq!(request(&mut ctx, 0x1234_0505, 0x0505), 0x1234_0101);
        assert_eq!((ROUTE_DONE.get(&ctx), SELECTION_FLAG_B.get(&ctx), ROUTE_RESULT.get(&ctx)), (1, 1, 1));
    }

    #[test]
    fn different_occupants_fail_with_result_7() {
        let mut backend = FlatBackend::default();
        let mut ctx = backend.ctx();
        blocked_map(&mut ctx, &[0x0505, 0x0f0f]);
        ctx.wr8(SPAWN_TEST.addr, 1);
        let occupant = TILE_OCCUPANT_PTR.get(&ctx);
        ctx.wr16(occupant + 0x0f0f * 2, 1);
        ctx.wr16(occupant + 0x0505 * 2, 2);
        assert_eq!(request(&mut ctx, 0x0f0f, 0x0505) & 0xff, 0);
        assert_eq!((ROUTE_RESULT.get(&ctx), ROUTE_DONE.get(&ctx)), (7, 1));
    }

    #[test]
    fn no_tile_at_all_fails_with_result_6() {
        let mut backend = FlatBackend::default();
        let mut ctx = backend.ctx();
        blocked_map(&mut ctx, &[]);
        // A 256 by 256 map lets the "no tile" marker 0xffff pass the bounds test of the occupant
        // comparison, so the failure is the missing tile.
        MAP_WIDTH.set(&mut ctx, 256);
        MAP_HEIGHT.set(&mut ctx, 256);
        ctx.wr8(SPAWN_TEST.addr, 1);
        assert_eq!(request(&mut ctx, 0x5050, 0x0505), 0xff00);
        assert_eq!((ROUTE_RESULT.get(&ctx), ROUTE_DONE.get(&ctx), ROUTE_TARGET.get(&ctx)), (6, 1, 0xffff));
    }
}
