//! Monster waves: where a wave unit appears, and the end of a pending order. `docs/re/AI.md`.

use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_FLAGS_PTR};
use crate::layout::waves::*;
use crate::port::{Ctx, Mem, port};

/// Whether a unit of `kind` may appear on `tile` (`y << 8 | x`, only the low word is used), by
/// its [`SPAWN_TEST`] class.
fn spawn_open(ctx: &Ctx, kind: u16, tile: u32) -> bool {
    let mask = if kind == 0x10 || kind == 0x11 { 2u8 } else { 1 };
    let flags = TILE_FLAGS_PTR.get(ctx);
    let blocked = |t: u32| ctx.rd8(flags.wrapping_add(t & 0xffff)) & mask != 0;
    match SPAWN_TEST.get(ctx, kind as u32) {
        0x1 => !blocked(tile),
        0x2 | 0x3 => {
            // The tile and its neighbours to the left, up-left and up; never on row or column 0.
            tile & 0xff != 0
                && (tile & 0xffff) >> 8 != 0
                && !blocked(tile)
                && !blocked(tile.wrapping_sub(1))
                && !blocked(tile.wrapping_sub(0x101))
                && !blocked(tile.wrapping_sub(0x100))
        }
        _ => true,
    }
}

/// Guest `0x479f20`: a tile near `tile` (`y << 8 | x` in the low word) where a unit of `kind`
/// may appear ([`spawn_open`]), searched on square rings of radius 1 to 29: the top row, the
/// bottom row, then the left and right columns. 0xffff when none, or when `tile` is off the
/// map.
///
/// Kept as the original does it: a column may reach `x == map width`; the side columns test
/// the tiles one row above the counter that bounds them (from the top corner to two rows short
/// of the bottom one), and bound that counter, which starts at `x - r + 1`, by the map height.
/// The tile is carried in 32-bit stack slots whose upper words are never set: the result's
/// upper word is whatever the caller left there (read from the stack below the entry ESP).
#[port(0x479f20, abi = "eax=tile:u32, edx=kind:u16 -> eax", check = 0x7eb1_bbec, clobbers = "eflags")]
pub fn find_spawn_tile(ctx: &mut Ctx, tile: u32, kind: u16) -> u32 {
    let x = (tile & 0xff) as i32;
    let y = ((tile & 0xffff) >> 8) as i32;
    let w = MAP_WIDTH.get(ctx) as i32;
    let h = MAP_HEIGHT.get(ctx) as i32;
    if w <= x || h <= y {
        return 0xffff;
    }
    // The original's frame: 0x80 bytes of locals below five saved registers. The stale words
    // are read only where the original reads them.
    let frame = ctx.sp().wrapping_sub(0x94);
    let stale = |ctx: &Ctx, off: u32| (ctx.rd16(frame.wrapping_add(off)) as u32) << 16;
    for r in 1..0x1e_i32 {
        let ru = r as u32;
        let base = tile.wrapping_sub(ru).wrapping_sub(stale(ctx, 0x62) | ((ru & 0xff) << 8));
        let row = |ctx: &Ctx, start: u32| -> Option<u32> {
            let mut t = start;
            for c in (x - r)..=(x + r) {
                if c >= 0 && c <= w && spawn_open(ctx, kind, t) {
                    return Some(t);
                }
                t = t.wrapping_add(1);
            }
            None
        };
        let column = |ctx: &Ctx, hi: u32, start: u16| -> Option<u32> {
            let mut word = start;
            for (yy, e) in (y - r + 1..).zip((x - r + 1)..(x + r)) {
                if yy >= 0 && e < h {
                    let t = stale(ctx, hi) | word as u32;
                    if spawn_open(ctx, kind, t) {
                        return Some(t);
                    }
                }
                word = word.wrapping_add(0x100);
            }
            None
        };
        if y - r >= 0
            && let Some(t) = row(ctx, base)
        {
            return t;
        }
        if y + r < h
            && let Some(t) = row(ctx, base.wrapping_add(stale(ctx, 0x7a) | (((2 * ru) & 0xff) << 8)))
        {
            return t;
        }
        if x - r >= 0
            && let Some(t) = column(ctx, 0x5a, base as u16)
        {
            return t;
        }
        if x + r < w
            && let Some(t) = column(ctx, 0x66, base.wrapping_add(2 * ru) as u16)
        {
            return t;
        }
    }
    0xffff
}

/// Guest `0x47b6db`: ends the pending order whose entry is `order[1]` (`order` points at two
/// dwords: an end kind and the entry). Kind 1 records the entry in [`MONSTER_LOST`] (up to 16),
/// kind 0 takes the order's counter off [`MONSTER_ORDER_TOTAL`]. The last order then fills the
/// gap and the count drops by one.
#[port(0x47b6db, abi = "eax=order:u32", check = 0xee13_010a, clobbers = "eax, eflags")]
pub fn end_order(ctx: &mut Ctx, order: u32) {
    let kind = ctx.rd32(order);
    let entry = ctx.rd32(order.wrapping_add(4));
    if kind == 1 {
        let n = MONSTER_LOST_COUNT.get(ctx);
        if n < 0x10 {
            MONSTER_LOST.set(ctx, n as u32, entry);
            MONSTER_LOST_COUNT.set(ctx, n + 1);
        }
    }
    let end = (MONSTER_QUEUE_COUNT.get(ctx) << 4) as i32;
    let mut i = 0i32;
    let mut off = 0i32;
    while off < end && MonsterOrder::at(i as u32).entry(ctx) != entry {
        off += 0x10;
        i += 1;
    }
    let count = |ctx: &Ctx| MONSTER_QUEUE_COUNT.get(ctx) as i32;
    if i < count(ctx) && kind == 0 {
        let c = MonsterOrder::at(i as u32).counter(ctx);
        let t = MONSTER_ORDER_TOTAL.get(ctx);
        MONSTER_ORDER_TOTAL.set(ctx, t.wrapping_sub(c));
    }
    if i < count(ctx).wrapping_sub(1) {
        let src = MonsterOrder::at((count(ctx) as u32).wrapping_sub(1)).addr;
        let dst = MonsterOrder::at(i as u32).addr;
        for k in 0..4 {
            let v = ctx.rd32(src + k * 4);
            ctx.wr32(dst + k * 4, v);
        }
    }
    let n = count(ctx);
    if i < n {
        MONSTER_QUEUE_COUNT.set(ctx, (n - 1) as u32);
    }
}
