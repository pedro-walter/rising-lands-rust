//! Scans of discs and rings of tiles (P3-037): fog watchers over a radius, the ring search for a
//! free tile, and the periodic terrain spread. Tiles are `y << 8 | x` words. The loops keep the
//! original's 16-bit counters and stale stack words, which show in a few returned tiles.

use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_CLASS_PTR};
use crate::map::{fog, tiles};
use crate::misc::util::sum_of_squares;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use rl_mem::Global;

/// The class byte of `tile` plus a signed 32-bit displacement (the original does not truncate it).
fn class_at(ctx: &Ctx, base: u32, delta: i32) -> u8 {
    ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(base).wrapping_add(delta as u32))
}

/// The squared-radius limit of a disc: `r * r`, plus one for a radius of 2 or more (low word).
fn disc_limit(r: u32) -> u16 {
    let mut l = r.wrapping_mul(r);
    if r & 0xffff >= 2 {
        l = l.wrapping_add(1);
    }
    l as u16
}

/// Guest `0x4761a9`: puts `count` markers of `kind` on `tile` (`add_marker`, one after the other).
#[port(
    0x4761a9,
    abi = "eax=tile:u16, edx=kind:u8, ebx=count:u16",
    check = 0x2d8d_593c,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn add_markers(ctx: &mut Ctx, tile: u16, kind: u8, count: u16) {
    if ctx.rules().has(Fix::C26) {
        return tiles::add_heap(ctx, tile, kind, count);
    }
    for _ in 0..count {
        tiles::add_marker(ctx, tile, kind);
    }
}

/// Guest `0x476851`: clears the edges of plane `plane` ([`fog::clear_edges`]) for every tile
/// within `radius + 1` of `tile`, a disc with squared radius `(radius + 1)^2`, plus one when the
/// radius is 1 or more; only tiles inside the map (column by the low word of the running
/// column, row by the row counter) are visited.
#[port(
    0x476851,
    frame = 0x20,
    abi = "eax=tile:u16, edx=radius:u32, ebx=plane:u8",
    check = 0x1421_ec5c,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn clear_disc(ctx: &mut Ctx, tile: u16, radius: u32, plane: u8) {
    let (x, ty) = (tile as u32 % 0x100, tile as u32 / 0x100);
    let r1 = radius.wrapping_add(1);
    let limit = disc_limit(r1);
    let bound = (r1 & 0xffff) as i32;
    let mut esi = r1.wrapping_neg();
    let mut y16 = ty.wrapping_add(esi) as u16;
    while (esi as u16 as i16 as i32) <= bound {
        let ys = y16 as i16 as i32;
        if ys >= 0 && ys < MAP_HEIGHT.get(ctx) as i32 {
            let mut dx = r1.wrapping_neg();
            let mut ecx = x.wrapping_add(dx);
            while (dx as u16 as i16 as i32) <= bound {
                let xs = ecx as u16 as i16 as i32;
                if xs >= 0 && xs < MAP_WIDTH.get(ctx) as i32 {
                    let s = sum_of_squares(ctx, esi & 0xffff, dx & 0xffff) as u16;
                    if s <= limit {
                        let t = ((y16 as u32) << 8).wrapping_add(ecx) as u16;
                        fog::clear_edges(ctx, t, plane);
                    }
                }
                ecx = ecx.wrapping_add(1);
                dx = dx.wrapping_add(1);
            }
        }
        y16 = y16.wrapping_add(1);
        esi = esi.wrapping_add(1);
    }
}

/// The disc scan of [`watch_disc`] and [`unwatch_disc`]: every tile of the square of side
/// `2 * radius + 1` around `tile` that is on the map and whose squared distance (low word) is
/// at most `r * r` (plus one for `r >= 2`) goes to `f`, rows first.
fn for_disc(ctx: &mut Ctx, tile: u16, radius: u32, mut f: impl FnMut(&mut Ctx, u16)) {
    let (x, ty) = (tile as u32 % 0x100, tile as u32 / 0x100);
    let limit = disc_limit(radius);
    let bound = (radius & 0xffff) as i32;
    let mut dy = radius.wrapping_neg() as u16;
    let mut base = (dy as u32).wrapping_add(ty).wrapping_shl(8) as u16;
    while (dy as i16 as i32) <= bound {
        let yy = dy as i16 as i32 + ty as i32;
        if yy >= 0 && yy < MAP_HEIGHT.get(ctx) as i32 {
            let mut dx = radius.wrapping_neg();
            let mut ecx = (base as u32).wrapping_add(dx).wrapping_add(x);
            while (dx as u16 as i16 as i32) <= bound {
                let xx = dx as u16 as i16 as i32 + x as i32;
                if xx >= 0 && xx < MAP_WIDTH.get(ctx) as i32 {
                    let s = sum_of_squares(ctx, dy as u32, dx & 0xffff) as u16;
                    if s <= limit {
                        f(ctx, ecx as u16);
                    }
                }
                ecx = ecx.wrapping_add(1);
                dx = dx.wrapping_add(1);
            }
        }
        base = base.wrapping_add(0x100);
        dy = dy.wrapping_add(1);
    }
}

/// Guest `0x476cb3`: adds a watcher of `clan` ([`fog::watch`]) to every tile of the disc of
/// `radius` around `tile` (squared distance at most `radius^2`, plus one from radius 2), clipped
/// to the map.
#[port(
    0x476cb3,
    frame = 0x28,
    abi = "eax=tile:u16, edx=radius:u32, ebx=clan:u8",
    check = 0x7b99_9127,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn watch_disc(ctx: &mut Ctx, tile: u16, radius: u32, clan: u8) {
    for_disc(ctx, tile, radius, |ctx, t| fog::watch(ctx, t, clan));
}

/// Guest `0x476e82`: takes a watcher of `clan` off ([`fog::unwatch`]) every tile of the disc of
/// `radius` around `tile`, as [`watch_disc`] adds them.
#[port(
    0x476e82,
    frame = 0x28,
    abi = "eax=tile:u16, edx=radius:u32, ebx=clan:u8",
    check = 0x7a99_8f94,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn unwatch_disc(ctx: &mut Ctx, tile: u16, radius: u32, clan: u8) {
    for_disc(ctx, tile, radius, |ctx, t| fog::unwatch(ctx, t, clan));
}

/// Where the ring search keeps the stale words of its frame, and how it ends.
struct Ring {
    /// Class range a tile may have.
    lo: u8,
    hi: u8,
    /// The unit slot passed to the free test.
    slot: SlotArg,
    /// Frame offsets of the two stale words (upper halves of the left and right column tiles).
    stale_left: u32,
    stale_right: u32,
    /// The ring loop stops at `radius` (true) or after it (false).
    below_radius: bool,
}

/// Where a [`Ring`] search gets its unit slot.
#[derive(Clone, Copy)]
enum SlotArg {
    /// Passed in a register.
    Reg(u16),
    /// A stack argument at this address, read only when a tile of the class range is tested.
    Stack(u32),
}

impl Ring {
    fn takes(&self, ctx: &mut Ctx, base: u32, delta: i32, tile: u32) -> bool {
        let c = class_at(ctx, base, delta);
        if self.lo > c || c > self.hi {
            return false;
        }
        let slot = match self.slot {
            SlotArg::Reg(s) => s,
            SlotArg::Stack(at) => ctx.rd16(at),
        };
        crate::units::orders::tile_free_reg(ctx, slot, tile & 0xffff, 1, 0) & 0xff != 0
    }

    /// The search for a free tile of the class range around `tile32`: the tile, then rings of radius
    /// 1, 2, ...; per ring, row by row: the left and right tiles, then the top and bottom ones
    /// (not on the first or last row). The returned left and right tiles carry stale upper words.
    fn search(&self, ctx: &mut Ctx, tile32: u32, radius: u32, frame: u32) -> u32 {
        let tile = tile32 as u16 as u32;
        let (tx, ty) = (tile as i32 % 0x100, tile as i32 / 0x100);
        if self.takes(ctx, tile, 0, tile) {
            return tile;
        }
        let bound = (radius & 0xffff) as i32;
        let mut r = 1u32;
        loop {
            let ri = r as u16 as i16 as i32;
            if if self.below_radius { ri >= bound } else { ri > bound } {
                return 0xffff;
            }
            let mut esi = r.wrapping_neg();
            let rows = esi << 8;
            let mut left = tile32.wrapping_add(rows).wrapping_add(esi) as u16;
            let mut right = tile32.wrapping_add(rows).wrapping_add(r) as u16;
            let below = tile32.wrapping_add(r << 8);
            let above = tile32.wrapping_sub(r << 8);
            while (esi as u16 as i16) <= ri as i16 {
                let dy = esi as u16 as i16 as i32;
                let yy = ty + dy;
                // The map size is read where the original reads it (the difftest tracks reads).
                let w = |ctx: &Ctx| MAP_WIDTH.get(ctx) as i32;
                let h = |ctx: &Ctx| MAP_HEIGHT.get(ctx) as i32;
                let row = (dy << 8).wrapping_add(tile as i32);
                // The left column.
                if tx - ri >= 0 && yy >= 0 && yy < h(ctx) && self.takes(ctx, 0, row.wrapping_sub(ri), left as u32) {
                    return left as u32 | (ctx.rd16(frame.wrapping_add(self.stale_left)) as u32) << 16;
                }
                // The right column.
                if tx + ri < w(ctx) && yy >= 0 && yy < h(ctx) && self.takes(ctx, 0, row.wrapping_add(ri), right as u32)
                {
                    return right as u32 | (ctx.rd16(frame.wrapping_add(self.stale_right)) as u32) << 16;
                }
                if dy != -ri && esi as u16 != r as u16 {
                    // The top row.
                    if ty - ri >= 0 && tx + dy >= 0 && tx + dy < w(ctx) {
                        let a = (tile as i32).wrapping_sub(ri << 8).wrapping_add(dy);
                        let t = above.wrapping_add(esi);
                        if self.takes(ctx, 0, a, t) {
                            return t;
                        }
                    }
                    // The bottom row.
                    if ty + ri < h(ctx) && tx + dy >= 0 && tx + dy < w(ctx) {
                        let a = (tile as i32).wrapping_add(ri << 8).wrapping_add(dy);
                        let t = below.wrapping_add(esi);
                        if self.takes(ctx, 0, a, t) {
                            return t;
                        }
                    }
                }
                left = left.wrapping_add(0x100);
                right = right.wrapping_add(0x100);
                esi = esi.wrapping_add(1);
            }
            r = r.wrapping_add(1);
        }
    }
}

/// Guest `0x477b74`: the nearest tile to `tile` (searched on rings of radius up to `radius`
/// inclusive) whose class is within `lo..=hi` and which the unit in the stack argument may enter
/// ([`crate::units::orders::tile_free_reg`]); `0xffff` when there is none. The tile itself comes
/// first. The unit slot is read only when a tile of the class range is tested. A tile found on a
/// left or right column carries stale stack words in its upper half; one found on a top or
/// bottom row carries the upper half of `tile` (plus the row step).
#[port(
    0x477b74,
    abi = "eax=tile:u32, edx=radius:u32, ebx=lo:u8, ecx=hi:u8 -> eax",
    pop = 4,
    check = 0xe6c4_6fe8,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn find_free_tile_port(ctx: &mut Ctx, tile: u32, radius: u32, lo: u8, hi: u8) -> u32 {
    // Three saved registers, 0x28 bytes of locals and two pushed registers below the return address.
    let frame = ctx.sp().wrapping_sub(0x3c);
    let slot = SlotArg::Stack(ctx.sp().wrapping_add(4));
    let ring = Ring { lo, hi, slot, stale_left: 0x12, stale_right: 0xe, below_radius: false };
    ring.search(ctx, tile, radius, frame)
}

/// [`find_free_tile_port`] for unit `slot`, called as the original's callers do: the slot pushed
/// as its stack argument below the caller's frame.
pub fn find_free_tile(ctx: &mut Ctx, tile: u32, radius: u32, lo: u8, hi: u8, slot: u16) -> u32 {
    ctx.push_call(8, |ctx, base| {
        ctx.wr32(base.wrapping_add(4), slot as u32);
        __port_entry_find_free_tile_port(ctx, tile, radius, lo, hi)
    })
}

/// Guest `0x477ead`: as [`find_free_tile`] for the class range `0x1e..=0x35` and unit `slot`,
/// stopping before ring `radius` instead of after it.
#[port(
    0x477ead,
    frame = 0x44,
    abi = "eax=tile:u32, edx=radius:u32, ebx=slot:u16 -> eax",
    check = 0x64ef_c2f5,
    clobbers = "edx, ebx, eflags"
)]
pub fn find_free_ground(ctx: &mut Ctx, tile: u32, radius: u32, slot: u16) -> u32 {
    // Four saved registers, 0x28 bytes of locals and three pushed registers.
    let frame = ctx.sp().wrapping_sub(0x44);
    let ring =
        Ring { lo: 0x1e, hi: 0x35, slot: SlotArg::Reg(slot), stale_left: 0x1a, stale_right: 0x1e, below_radius: true };
    ring.search(ctx, tile, radius, frame)
}

/// The row of the periodic spread (`0x4973e8`): the next row to process, 1 to 255.
const SPREAD_ROW: Global<u16> = Global::new(0x4973e8);
/// Set by the periodic tick; the spread then runs one row per call until the last one.
const PERIODIC_FLAG: Global<u8> = Global::new(0x509952);

/// Guest `0x478806`: when the periodic flag is set (or the row is past 1), processes row
/// [`SPREAD_ROW`] of the map for columns 1 to 254: a class-0x1c tile may get a neighbour marker
/// (one in 5); a tile of class 0x1d to 0x34 changes one time in 10: classes outside
/// 0x1d..0x27 and 0x29..0x33 are cleared and spawn a marker beside them, the others
/// raise their class (one in 5) or spawn a marker beside them. Then the row advances;
/// past 255 the flag is cleared and the row starts again at 1.
#[port(0x478806, frame = 0x10, abi = "", check = 0x9589_8a0f, clobbers = "eax, eflags")]
pub fn spread_row(ctx: &mut Ctx) {
    if PERIODIC_FLAG.get(ctx) == 0 && SPREAD_ROW.get(ctx) <= 1 {
        return;
    }
    let mut col = 1u32;
    while col & 0xffff < 0xff {
        let row = SPREAD_ROW.get(ctx) as u32;
        let tile = (row << 8).wrapping_add(col) as u16;
        if class_at(ctx, row << 8, col as i32) == 0x1c && crate::rng::rand(ctx).is_multiple_of(5) {
            tiles::spawn_marker_next_to(ctx, tile as u32);
        }
        let row = SPREAD_ROW.get(ctx) as u32;
        let t = (row << 8).wrapping_add(col) as u16 as u32;
        let c = class_at(ctx, t, 0);
        if (0x1d..=0x34).contains(&c) && crate::rng::rand(ctx).is_multiple_of(10) {
            let c = class_at(ctx, t, 0);
            let grows = (0x1d..0x28).contains(&c) || (0x29..0x34).contains(&c);
            if !grows {
                ctx.wr8(TILE_CLASS_PTR.get(ctx).wrapping_add(t), 0);
                tiles::spawn_marker_next_to(ctx, t);
            } else {
                let c = class_at(ctx, t, 0);
                let step = (c > 0x23 && c < 0x28) || (c > 0x2f && c < 0x34);
                if !step || crate::rng::rand(ctx).is_multiple_of(5) {
                    let a = TILE_CLASS_PTR.get(ctx).wrapping_add(t);
                    let v = ctx.rd8(a);
                    ctx.wr8(a, v.wrapping_add(1));
                } else {
                    tiles::spawn_marker_next_to(ctx, t);
                }
            }
        }
        col = col.wrapping_add(1);
    }
    let next = SPREAD_ROW.get(ctx).wrapping_add(1);
    SPREAD_ROW.set(ctx, next);
    if next > 0xff {
        PERIODIC_FLAG.set(ctx, 0);
        SPREAD_ROW.set(ctx, 1);
    }
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
