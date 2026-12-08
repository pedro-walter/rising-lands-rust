//! The route the selected unit would take to the tile under the cursor (P3-018).
//!
//! `0x42f214` follows the obstacle between the unit and the target twice, once turning one way and
//! once the other, each time leaving the obstacle as soon as a straight walk would reach the
//! target. Blocking units and buildings met on the way are listed, and the first one of each kind
//! is kept per side as a fallback target. The shorter route is smoothed and copied, reversed, to
//! the buffer [`SELECTION_VALUE`] points to.

use crate::crt::string::memset;
use crate::diplomacy::allied;
use crate::layout::buildings::Building;
use crate::layout::map::{
    FILL_MAP_PTR, MAP_HEIGHT, MAP_WIDTH, NEIGHBOUR_STEPS, REGION_IDENTITY, REGION_ONES, TILE_OCCUPANT_PTR,
};
use crate::layout::units::{SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, SELECTION_VALUE, UNITS_PTR};
use crate::map::tile_flag_test;
use crate::port::{Ctx, Mem, port};
use crate::rng;
use crate::savefile;
use crate::units::line::{PATH_FOOTPRINT, PATH_MASK, can_stand_with, facing_towards, smooth_path, step};
use rl_mem::Global;

/// A byte: nonzero skips the fallback to a blocking unit when neither side reaches the target.
pub(crate) const NO_UNIT_TARGET: Global<u8> = Global::new(0x4e0f34);
/// A byte: nonzero skips the fallback to a blocking building.
pub(crate) const NO_BUILDING_TARGET: Global<u8> = Global::new(0x4e0f35);
/// A byte: nonzero once the route for the current request is done (or refused).
pub(crate) const ROUTE_DONE: Global<u8> = Global::new(0x496302);
/// A byte: how many steps the side being traced has taken (stamped into the fallback targets).
const SIDE_STEPS: Global<u8> = Global::new(0x4e0f40);
/// A byte: the clan the blockers are compared with (allied or not).
pub(crate) const ROUTE_CLAN: Global<u8> = Global::new(0x4e0f41);
/// Start and target tiles, `y << 8 | x`.
pub(crate) const ROUTE_START: Global<u16> = Global::new(0x4e0f44);
pub(crate) const ROUTE_DEST: Global<u16> = Global::new(0x4e0f46);
/// A byte: the outcome (8 no route, 6 neither side arrived, 4 stops at a unit, 5 at a building,
/// 3 the route ran out of length). Left alone otherwise.
pub(crate) const ROUTE_RESULT: Global<u8> = Global::new(0x4e0f4c);
/// Pointer to the fallback record of the side being traced: [`TARGETS_A`] or [`TARGETS_B`].
const TARGETS_PTR: Global<u32> = Global::new(0x4e0f50);
/// Fallback records, 10 bytes each: `u16` unit, `u16` building, then a byte per kind for found,
/// hostile and the side's step count when found (unit at +4, +6, +8; building at +5, +7, +9).
const TARGETS_A: u32 = 0x4e0f54;
const TARGETS_B: u32 = 0x4e0f5e;
/// The blocker list: a count byte, then `u16` occupant words (`0x8000 | fill` for buildings).
const BLOCKER_COUNT: Global<u8> = Global::new(0x4e0f68);
const BLOCKERS: u32 = 0x4e0f6a;
/// The two traced routes: a `u16` count, then up to 255 `u16` tiles.
const ROUTE_A: u32 = 0x4e116a;
const ROUTE_B: u32 = 0x4e136a;
/// The selected unit's own occupant word (its `+0xfa`).
const OWN_OCCUPANT: Global<u16> = Global::new(0x4e1772);
/// Twelve tiles around a 2x2 footprint, `(i32 dx, i32 dy)` each, and per facing pair the ring
/// index that points towards the target.
const RING_STEPS: u32 = 0x496228;
const RING_TOWARDS: u32 = 0x496288;

fn occupant(ctx: &Ctx, tile: u32) -> u16 {
    ctx.rd16(TILE_OCCUPANT_PTR.get(ctx).wrapping_add((tile & 0xffff) * 2))
}

fn fill_key(ctx: &Ctx, tile: u32) -> u16 {
    0x8000 | ctx.rd8(FILL_MAP_PTR.get(ctx).wrapping_add(tile & 0xffff)) as u16
}

fn push_blocker(ctx: &mut Ctx, word: u16) {
    let n = BLOCKER_COUNT.get(ctx);
    ctx.wr16(BLOCKERS + n as u32 * 2, word);
    BLOCKER_COUNT.set(ctx, n.wrapping_add(1));
}

/// Keeps building `idx` as the side's building target when it is of kind 9 and none is kept
/// yet, or it is hostile and the kept one is not.
fn note_building(ctx: &mut Ctx, idx: u32) {
    let b = Building::at(idx);
    let owner = b.owner(ctx);
    let hostile = !allied(ctx, owner, ROUTE_CLAN.get(ctx)) as u8;
    let t = TARGETS_PTR.get(ctx);
    if (ctx.rd8(t + 5) == 0 || hostile > ctx.rd8(t + 7)) && b.kind(ctx) == 9 {
        ctx.wr8(t + 5, 1);
        ctx.wr8(t + 7, hostile);
        ctx.wr16(t + 2, idx as u16);
        let steps = SIDE_STEPS.get(ctx);
        ctx.wr8(t + 9, steps);
    }
}

/// Keeps unit `idx` as the side's unit target when none is kept yet, or it is hostile and the
/// kept one is not.
fn note_unit(ctx: &mut Ctx, idx: u32) {
    let clan = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(idx * 0x114));
    let hostile = !allied(ctx, clan, ROUTE_CLAN.get(ctx)) as u8;
    let t = TARGETS_PTR.get(ctx);
    if ctx.rd8(t + 4) == 0 || hostile > ctx.rd8(t + 6) {
        ctx.wr8(t + 4, 1);
        ctx.wr8(t + 6, hostile);
        ctx.wr16(t, idx as u16);
        let steps = SIDE_STEPS.get(ctx);
        ctx.wr8(t + 8, steps);
    }
}

/// Whether the occupant of `tile` is already in the blocker list (never for the unit itself).
/// A building is noted as a target first.
fn is_known(ctx: &mut Ctx, tile: u32) -> bool {
    let word = occupant(ctx, tile);
    if word == OWN_OCCUPANT.get(ctx) {
        return false;
    }
    let mut key = word;
    if word & 0x8000 != 0 {
        note_building(ctx, ((word & 0x7fe0) >> 5) as u32);
        key = fill_key(ctx, tile);
    }
    let n = BLOCKER_COUNT.get(ctx) as u32;
    (0..n).any(|i| ctx.rd16(BLOCKERS + i * 2) == key)
}

/// Lists occupant `word` of `tile` as a blocker: a building by its fill value, a unit (not the
/// selected one) by its word, or by its four words when bit 2 is set and they fit. The occupant
/// is noted as a target first.
fn add_blocker(ctx: &mut Ctx, tile: u32, word: u16) {
    if word == 0 || word == OWN_OCCUPANT.get(ctx) {
        return;
    }
    if word & 0x8000 != 0 {
        note_building(ctx, ((word & 0x7fe0) >> 5) as u32);
        if BLOCKER_COUNT.get(ctx) != 0xff {
            let key = fill_key(ctx, tile);
            push_blocker(ctx, key);
        }
    } else if word & 0x4000 != 0 {
        let idx = ((word & 0x3ff8) >> 3) as u32;
        if idx == SELECTED_UNIT.get(ctx) as u32 {
            return;
        }
        note_unit(ctx, idx);
        let n = BLOCKER_COUNT.get(ctx);
        if word & 4 != 0 && n < 0xfb {
            let base = word & 0xfffc;
            for k in 0..4 {
                push_blocker(ctx, base + k);
            }
        } else if n != 0xff && word & 4 == 0 {
            push_blocker(ctx, word);
        }
    } else if BLOCKER_COUNT.get(ctx) != 0xff {
        push_blocker(ctx, word);
    }
}

/// [`add_blocker`] for the occupant of `tile` unless it is already listed.
fn note_blocker(ctx: &mut Ctx, tile: u32) {
    if !is_known(ctx, tile) {
        let word = occupant(ctx, tile);
        add_blocker(ctx, tile, word);
    }
}

/// Distance between two facings on a circle of `n` positions.
fn turn_distance(a: u8, b: u8, n: i32) -> i32 {
    let mut d = a as i32 - b as i32;
    if d < -n / 2 {
        d += n;
    }
    if d > n / 2 {
        d -= n;
    }
    d.abs()
}

/// Looks at the tiles around the start (the eight neighbours, or the ring around a 2x2
/// footprint) and returns the blocked one that points closest to the target (0xffff for none),
/// listing the blockers met. Also returns whether no tile was free.
fn survey_start(ctx: &mut Ctx) -> (u32, bool) {
    let start = ROUTE_START.get(ctx) as u32;
    let dest = ROUTE_DEST.get(ctx) as u32;
    let towards = facing_towards(ctx, start, dest);
    let mut wall = 0xffff;
    let mut best = 1;
    let mut all_blocked = true;
    let ring = PATH_FOOTPRINT.get(ctx) != 1;
    let (count, target) = if ring { (12, ctx.rd8(RING_TOWARDS + (towards >> 1) as u32)) } else { (8, towards) };
    for i in 0..count {
        let facing = if ring { i } else { i * 2 + 1 };
        let tile = if ring {
            let x = (start & 0xff) as i32 + ctx.rd32(RING_STEPS + i as u32 * 8) as i32;
            let y = (start >> 8) as i32 + ctx.rd32(RING_STEPS + i as u32 * 8 + 4) as i32;
            if x < 0 || x > MAP_WIDTH.get(ctx) as i32 - 1 || y < 0 || y > MAP_HEIGHT.get(ctx) as i32 - 1 {
                0xffff
            } else {
                ((y << 8) + x) as u32
            }
        } else {
            step(ctx, start, facing)
        };
        if tile & 0xffff == 0xffff {
            continue;
        }
        if can_stand_with(ctx, tile, facing, true) {
            all_blocked = false;
            continue;
        }
        let d = turn_distance(facing, target, if ring { 12 } else { 16 });
        if wall & 0xffff == 0xffff || d < best {
            best = d;
            wall = tile;
        }
        note_blocker(ctx, tile);
    }
    (wall, all_blocked)
}

/// Turns around `cur` from the facing towards `wall`, two facings at a time (down for side 0, up
/// for side 1), until a tile can be stood on: returns it and the last blocked tile looked at (the
/// first tile itself when it is free). Gives 0xffff after ten turns or on coming back to `wall`.
fn turn(ctx: &mut Ctx, cur: u32, wall: u32, side: u8) -> (u32, u32) {
    let mut facing = facing_towards(ctx, cur, wall);
    let mut probe = step(ctx, cur, facing);
    let mut last = probe;
    let mut left: u8 = 10;
    loop {
        if can_stand_with(ctx, probe, facing, false) {
            return (probe, last);
        }
        last = probe;
        facing = if side == 0 { facing.wrapping_sub(2) } else { facing.wrapping_add(2) } & 0xf;
        probe = step(ctx, cur, facing);
        if probe as u16 == wall as u16 {
            return (0xffff, last);
        }
        left -= 1;
        if left == 0 {
            return (0xffff, last);
        }
    }
}

/// The tile whose occupant blocked the turn: `wall` for a one-tile unit; for a 2x2 one the first
/// blocked tile of `wall`, `wall` + neighbour steps 0, 2 and 4 that is not under `next`'s
/// footprint.
fn wall_occupant(ctx: &mut Ctx, next: u32, wall: u32) -> Option<u32> {
    match PATH_FOOTPRINT.get(ctx) {
        1 => Some(wall),
        2 | 3 => {
            let mask = PATH_MASK.get(ctx);
            let candidates = [None, Some(0u8), Some(2), Some(4)];
            for c in candidates {
                let tile = match c {
                    None => wall & 0xffff,
                    Some(k) => {
                        let x = (wall & 0xff) as i32 + ctx.rd32(NEIGHBOUR_STEPS + k as u32 * 8) as i32;
                        let y = ((wall & 0xffff) >> 8) as i32 + ctx.rd32(NEIGHBOUR_STEPS + k as u32 * 8 + 4) as i32;
                        if x < 0 || x > MAP_WIDTH.get(ctx) as i32 - 1 || y < 0 || y > MAP_HEIGHT.get(ctx) as i32 - 1 {
                            0xffff
                        } else {
                            ((y << 8) + x) as u32 & 0xffff
                        }
                    }
                };
                if tile_flag_test(ctx, tile as u16, mask) & 0xff == 0 {
                    continue;
                }
                let d = (next & 0xffff) as i32 - tile as i32;
                if matches!(d, 0 | 0x100 | 1 | 0x101) {
                    continue;
                }
                return Some(tile);
            }
            None
        }
        _ => None,
    }
}

/// Whether a straight walk from `cur` reaches the target: the first step must not be blocked by
/// a unit (those are listed), and no tile on the way may hold a listed blocker. A walk that
/// leaves the map fails; one that lasts 255 tiles counts as arriving.
fn reaches_dest(ctx: &mut Ctx, cur: u32) -> bool {
    let dest = ROUTE_DEST.get(ctx);
    let one = PATH_FOOTPRINT.get(ctx) == 1;
    let mut facing = facing_towards(ctx, cur, dest as u32);
    let probe = step(ctx, cur, facing);
    if !can_stand_with(ctx, probe, facing, false) {
        let mut units = false;
        for tile in footprint_tiles(probe, one) {
            let word = occupant(ctx, tile);
            if word & 0xc000 == 0x4000 {
                add_blocker(ctx, tile, word);
                units = true;
            }
        }
        if units {
            return false;
        }
    }
    let mut pos = cur;
    let mut left: u8 = 0xff;
    loop {
        if pos as u16 == dest {
            return true;
        }
        if !can_stand_with(ctx, pos, facing, false) {
            for tile in footprint_tiles(pos, one) {
                if is_known(ctx, tile) {
                    return false;
                }
            }
        }
        facing = facing_towards(ctx, pos, dest as u32);
        pos = step(ctx, pos, facing);
        if pos & 0xffff == 0xffff {
            return false;
        }
        left -= 1;
        if left == 0 {
            return true;
        }
    }
}

/// `pos` and, unless `one`, the tiles to its left, above and above-left, each where it exists.
fn footprint_tiles(pos: u32, one: bool) -> Vec<u32> {
    let p = pos & 0xffff;
    let mut v = vec![p];
    if one {
        return v;
    }
    let x = p & 0xff != 0;
    if x {
        v.push(p - 1);
    }
    if p >= 0x100 {
        v.push(p - 0x100);
    }
    if x && p > 0x100 {
        v.push(p - 0x101);
    }
    v
}

/// One side's trace: follows the obstacle from the start, appending each tile to `route`, until
/// a straight walk reaches the target, the turn fails (steps 0xffff), the route holds 255 tiles
/// or the next tile is the target. Then appends the first step of the straight walk when it is
/// free. Returns the step count (0xffff when the turn failed).
fn trace(ctx: &mut Ctx, side: u8, wall0: u32, route: u32) -> u32 {
    let dest = ROUTE_DEST.get(ctx);
    let mut cur = ROUTE_START.get(ctx) as u32;
    let mut wall = wall0;
    let mut steps: u32 = 0;
    loop {
        let (next, new_wall) = turn(ctx, cur, wall, side);
        if next & 0xffff == 0xffff || new_wall & 0xffff == 0xffff {
            steps = 0xffff;
        } else {
            // With no blocked tile the original records occupant word 0, which lists nothing.
            if let Some(tile) = wall_occupant(ctx, next, new_wall) {
                note_blocker(ctx, tile);
            }
            wall = new_wall;
            cur = next;
            SIDE_STEPS.set(ctx, SIDE_STEPS.get(ctx).wrapping_add(1));
            steps = steps.wrapping_add(1);
            let n = ctx.rd16(route).wrapping_add(1);
            ctx.wr16(route, n);
            ctx.wr16(route + n as u32 * 2, next as u16);
        }
        if reaches_dest(ctx, cur) || steps & 0xffff == 0xffff || ctx.rd16(route) >= 0xff || next as u16 == dest {
            break;
        }
    }
    if cur as u16 != dest {
        let facing = facing_towards(ctx, cur, dest as u32);
        let probe = step(ctx, cur, facing);
        if can_stand_with(ctx, probe, facing, false)
            && steps & 0xffff != 0xffff
            && ctx.rd16(route) < 0xff
            && probe as u16 != dest
        {
            let n = ctx.rd16(route).wrapping_add(1);
            ctx.wr16(route, n);
            ctx.wr16(route + n as u32 * 2, probe as u16);
            SIDE_STEPS.set(ctx, SIDE_STEPS.get(ctx).wrapping_add(1));
        }
    }
    steps
}

/// Guest `0x42f214`: plans the selected unit's route from [`ROUTE_START`] to [`ROUTE_DEST`] when
/// a request is pending (`SELECTION_FLAG_A` set, `SELECTION_FLAG_B` and [`ROUTE_DONE`] clear).
/// See the module notes. Writes the result to the buffer at [`SELECTION_VALUE`] (a `u16` count,
/// then the tiles from the far end back) and sets both flags; [`ROUTE_RESULT`] reports why it
/// stopped short.
#[port(0x42f214, frame = 0x464, check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn plan_route(ctx: &mut Ctx) {
    if SELECTION_FLAG_A.get(ctx) == 0 || SELECTION_FLAG_B.get(ctx) != 0 || ROUTE_DONE.get(ctx) != 0 {
        return;
    }
    let unit = UNITS_PTR.get(ctx).wrapping_add((SELECTED_UNIT.get(ctx) as u32).wrapping_mul(0x114));
    let own = ctx.rd16(unit + 0xfa);
    OWN_OCCUPANT.set(ctx, own);
    ctx.wr16(ROUTE_A, 0);
    ctx.wr16(ROUTE_B, 0);
    SIDE_STEPS.set(ctx, 0);
    TARGETS_PTR.set(ctx, TARGETS_A);
    memset(ctx, TARGETS_A, 0, 10);
    BLOCKER_COUNT.set(ctx, 0);
    let (wall, all_blocked) = survey_start(ctx);
    let listed = BLOCKER_COUNT.get(ctx);
    if all_blocked {
        let buf = SELECTION_VALUE.get(ctx);
        ctx.wr16(buf, 0);
        SELECTION_FLAG_B.set(ctx, 0);
        ROUTE_DONE.set(ctx, 1);
        ROUTE_RESULT.set(ctx, 8);
        return;
    }
    let steps_a = trace(ctx, 0, wall, ROUTE_A);
    BLOCKER_COUNT.set(ctx, listed);
    SIDE_STEPS.set(ctx, 0);
    TARGETS_PTR.set(ctx, TARGETS_B);
    memset(ctx, TARGETS_B, 0, 10);
    let steps_b = trace(ctx, 1, wall, ROUTE_B);
    finish(ctx, steps_a & 0xffff, steps_b & 0xffff);
}

/// Picks the route to keep and hands it over.
fn finish(ctx: &mut Ctx, steps_a: u32, steps_b: u32) {
    if steps_a == 0xffff && steps_b == 0xffff {
        let buf = SELECTION_VALUE.get(ctx);
        ctx.wr16(buf, 0);
        ROUTE_DONE.set(ctx, 1);
        SELECTION_FLAG_B.set(ctx, 0);
        let code = if ctx.rd16(ROUTE_A) != 0 || ctx.rd16(ROUTE_B) != 0 { 6 } else { 8 };
        ROUTE_RESULT.set(ctx, code);
        return;
    }
    if steps_a == 0xffff {
        ctx.wr16(ROUTE_A, 0xff);
    }
    if steps_b == 0xffff {
        ctx.wr16(ROUTE_B, 0xff);
    }
    let mut chosen = None;
    if ctx.rd16(ROUTE_A) == 0xff && ctx.rd16(ROUTE_B) == 0xff {
        // Fall back to the first blocking unit, then building, met by a side. When both sides
        // have one, the original compares a value with itself and always takes side A, and it
        // then truncates route B's count instead of A's (kept as is).
        let a_ok = steps_a != 0xffff;
        let b_ok = steps_b != 0xffff;
        for (skip, found, step, code) in [(NO_UNIT_TARGET, 4u32, 8u32, 4u8), (NO_BUILDING_TARGET, 5, 9, 5)] {
            if skip.get(ctx) != 0 {
                continue;
            }
            let fa = a_ok && ctx.rd8(TARGETS_A + found) != 0;
            let fb = b_ok && ctx.rd8(TARGETS_B + found) != 0;
            if fa {
                let n = ctx.rd8(TARGETS_A + step) as u16;
                ROUTE_RESULT.set(ctx, code);
                ctx.wr16(ROUTE_B, n);
                chosen = Some(ROUTE_A);
                break;
            }
            if fb {
                let n = ctx.rd8(TARGETS_B + step) as u16;
                ROUTE_RESULT.set(ctx, code);
                ctx.wr16(ROUTE_B, n);
                chosen = Some(ROUTE_B);
                break;
            }
        }
    }
    let route = match chosen {
        Some(r) => r,
        None => {
            let a_first = if steps_b as u16 == steps_a as u16 {
                rng::rand(ctx) & 3 == 0
            } else {
                steps_b as u16 > steps_a as u16
            };
            let r = if a_first { ROUTE_A } else { ROUTE_B };
            if ctx.rd16(r) == 0xff {
                ROUTE_RESULT.set(ctx, 3);
            }
            r
        }
    };
    ROUTE_DONE.set(ctx, 1);
    SELECTION_FLAG_B.set(ctx, 1);
    smooth_path(ctx, route);
    let n = ctx.rd16(route) as u32;
    let buf = SELECTION_VALUE.get(ctx);
    ctx.wr16(buf, n as u16);
    for i in 1..=n {
        let tile = ctx.rd16(route + (n + 1 - i) * 2);
        let buf = SELECTION_VALUE.get(ctx);
        ctx.wr16(buf + i * 2, tile);
    }
}

/// Guest `0x43e38f`: writes the route state to the open save file: the tile occupant map
/// (0x20000 bytes) and the fill map (0x10000), the two region tables, the route flags and
/// tiles, and the selection (the selected unit twice).
#[port(0x43e38f, frame = 0x4, abi = "", check = 0x684b_a1a6, clobbers = "eax, eflags")]
pub fn save_state(ctx: &mut Ctx) {
    let occupants = TILE_OCCUPANT_PTR.get(ctx);
    savefile::write(ctx, occupants, 0x20000);
    let fill = FILL_MAP_PTR.get(ctx);
    savefile::write(ctx, fill, 0x10000);
    for (at, n) in [
        (REGION_IDENTITY.at(0), 0x100),
        (REGION_ONES, 0x100),
        (NO_UNIT_TARGET.addr, 1),
        (NO_BUILDING_TARGET.addr, 1),
        (SELECTED_UNIT.addr, 2),
        (SELECTION_FLAG_A.addr, 1),
        (SELECTION_FLAG_B.addr, 1),
        (ROUTE_DONE.addr, 1),
        (SELECTED_UNIT.addr, 2),
        (ROUTE_START.addr, 2),
        (ROUTE_DEST.addr, 2),
        (crate::units::request::ROUTE_TARGET.addr, 4),
    ] {
        savefile::write(ctx, at, n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_distance_wraps() {
        assert_eq!(turn_distance(1, 15, 16), 2);
        assert_eq!(turn_distance(15, 1, 16), 2);
        assert_eq!(turn_distance(0, 8, 16), 8);
        assert_eq!(turn_distance(11, 0, 12), 1);
        assert_eq!(turn_distance(3, 9, 12), 6);
    }

    #[test]
    fn footprint_tiles_skip_the_map_edge() {
        assert_eq!(footprint_tiles(0x0505, true), vec![0x0505]);
        assert_eq!(footprint_tiles(0x0505, false), vec![0x0505, 0x0504, 0x0405, 0x0404]);
        assert_eq!(footprint_tiles(0x0500, false), vec![0x0500, 0x0400]);
        assert_eq!(footprint_tiles(0x0005, false), vec![0x0005, 0x0004]);
        assert_eq!(footprint_tiles(0x0100, false), vec![0x0100, 0x0000]);
    }
}
