//! Walking a straight line of tiles for the selected unit (P3-017).

use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_CLASS_PTR, TILE_FLAGS_PTR, TILE_OCCUPANT_PTR};
use crate::layout::units::{COMMAND_FLAG, SELECTED_UNIT, UNITS_PTR};
use crate::port::{Ctx, Mem, port};
use crate::units::cursor::{command_answer, command_answer_flag};
use rl_mem::Global;

/// A byte: the terrain flag mask a tile must not have set (role inferred, *unverified*).
pub(crate) const PATH_MASK: Global<u8> = Global::new(0x4e0f42);
/// A byte: how many tiles the walker occupies (0 or above 3: none checked, 1: one tile, 2 and 3:
/// a 2x2 block extending to the left and up).
pub(crate) const PATH_FOOTPRINT: Global<u8> = Global::new(0x4e0f48);

/// Step offsets per facing: `i32` dx at `+0`, `i32` dy at `+4`, 8 bytes per facing.
pub(super) const STEP_DX: u32 = 0x496308;
const STEP_DY: u32 = 0x49630c;
/// Facing tables indexed by the sign pair (bit 0 dx > 0, bit 1 dy > 0): both axes differ,
/// dx == 0, dy == 0. Facings run 0-15, the odd ones being the eight neighbours.
pub(super) const FACING_DIAGONAL: u32 = 0x496388;
const FACING_DX_ZERO: u32 = 0x49638c;
const FACING_DY_ZERO: u32 = 0x496390;

/// The facing byte that points from tile `from` towards tile `to` (`y << 8 | x`).
pub(crate) fn facing_towards(ctx: &Ctx, from: u32, to: u32) -> u8 {
    let dx = (to & 0xff) as i32 - (from & 0xff) as i32;
    let dy = ((to & 0xffff) >> 8) as i32 - ((from & 0xffff) >> 8) as i32;
    let index = (dx > 0) as u32 + if dy > 0 { 2 } else { 0 };
    let table = if dx == 0 {
        FACING_DX_ZERO
    } else if dy == 0 {
        FACING_DY_ZERO
    } else {
        FACING_DIAGONAL
    };
    ctx.rd8(table + index)
}

/// The tile one step from `from` along `facing`, 0xffff when it leaves the map. The sum is not
/// masked to 16 bits when it fits the map.
pub(crate) fn step(ctx: &Ctx, from: u32, facing: u8) -> u32 {
    let x = (from & 0xff) as i32 + ctx.rd32(STEP_DX + facing as u32 * 8) as i32;
    let y = ((from & 0xffff) >> 8) as i32 + ctx.rd32(STEP_DY + facing as u32 * 8) as i32;
    if x < 0 || x > MAP_WIDTH.get(ctx) as i32 - 1 || y < 0 || y > MAP_HEIGHT.get(ctx) as i32 - 1 {
        0xffff
    } else {
        ((y << 8) + x) as u32
    }
}

/// Whether the selected unit can stand on `pos` (and on the tiles of its footprint). A tile whose
/// terrain blocks is let through when the unit itself is on or next to it, or when the unit
/// standing there answers the command for `facing` (`units::cursor::command_answer_flag`, or
/// `command_answer` when `answer` is set).
pub(crate) fn can_stand_with(ctx: &mut Ctx, pos: u32, facing: u8, answer: bool) -> bool {
    let mask = PATH_MASK.get(ctx);
    let footprint = PATH_FOOTPRINT.get(ctx);
    let offsets: &[u32] = match footprint {
        1 => &[0],
        2 | 3 => {
            if pos & 0xff == 0 || (pos & 0xffff) >> 8 == 0 {
                return false;
            }
            &[0, 1, 0x101, 0x100]
        }
        _ => return true,
    };
    for &off in offsets {
        let tile = (pos.wrapping_sub(off) & 0xffff) as u16;
        let class = ctx.rd8(TILE_CLASS_PTR.get(ctx) + tile as u32);
        let blocked =
            if class == 0xfd { mask & 1 != 0 } else { ctx.rd8(TILE_FLAGS_PTR.get(ctx) + tile as u32) & mask != 0 };
        if !blocked {
            continue;
        }
        let unit = UNITS_PTR.get(ctx).wrapping_add((SELECTED_UNIT.get(ctx) as u32).wrapping_mul(0x114));
        let at = ctx.rd16(unit + 8);
        let mode = ctx.rd8(unit + 0xab);
        let excused = (mode == 0x32 && mask == 1) || (mode == 0 && mask == 2) || ctx.rd8(unit + 2) == 0xe;
        let near = if excused {
            false
        } else if footprint == 1 {
            at == tile
        } else {
            let at = at as u32;
            at == tile as u32
                || at.wrapping_sub(1) == tile as u32
                || at.wrapping_sub(0x101) == tile as u32
                || at.wrapping_sub(0x100) == tile as u32
        };
        if near {
            continue;
        }
        let cell = TILE_OCCUPANT_PTR.get(ctx).wrapping_add((pos & 0xffff) * 2).wrapping_sub(off * 2);
        let word = ctx.rd16(cell);
        if (word >> 8) & 0xc0 != 0x40 {
            return false;
        }
        let occupant = ((word & 0x3ff8) >> 3) as u32;
        let reply = if answer {
            command_answer(ctx, occupant, facing as u32)
        } else {
            command_answer_flag(ctx, occupant, facing as u32)
        };
        if reply.0 & 0xff == 0 {
            return false;
        }
    }
    true
}

/// [`can_stand_with`] answering with `command_answer_flag`.
fn can_stand(ctx: &mut Ctx, pos: u32, facing: u8) -> bool {
    can_stand_with(ctx, pos, facing, false)
}

/// Guest `0x42d674`: walks from tile `start` towards `dest` (at most 255 tiles), facing along the
/// straight direction at each step, and appends each tile left behind to `buf` as a `u16`,
/// keeping the count in the dword at `count`. First clears [`COMMAND_FLAG`] and checks the first
/// step. Returns nonzero in AL when the walk arrives (or runs out of steps) with every tile
/// standable; 0 when a tile blocks; 0xff00 when the walk would leave the map.
///
/// The result keeps the original's EAX: on arrival it is the position (or, when `start` is already
/// `dest`, `dest` with bits 8-15 cleared) with AL set to 1.
#[port(
    0x42d674,
    frame = 0xc8,
    abi = "eax=start:u32, edx=dest:u32, ebx=buf:u32, ecx=count:u32 -> eax",
    check = 0xe664_a15c,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn walk_line(ctx: &mut Ctx, start: u32, dest: u32, buf: u32, count: u32) -> u32 {
    COMMAND_FLAG.set(ctx, 0);
    let mut facing = facing_towards(ctx, start, dest);
    let first = step(ctx, start, facing);
    if !can_stand(ctx, first, facing) {
        return 0;
    }
    ctx.wr32(count, 0);
    let mut cur = start;
    let mut eax = dest & 0xffff_00ff;
    let mut left: u8 = 0xff;
    loop {
        if cur as u16 == dest as u16 {
            return (eax & !0xff) | 1;
        }
        if !can_stand(ctx, cur, facing) {
            return 0;
        }
        let n = ctx.rd32(count);
        ctx.wr32(count, n.wrapping_add(1));
        ctx.wr16(buf.wrapping_add(n.wrapping_mul(2)), cur as u16);
        facing = facing_towards(ctx, cur, dest);
        cur = step(ctx, cur, facing);
        eax = cur & 0xffff;
        if eax == 0xffff {
            return 0xff00;
        }
        left -= 1;
        if left == 0 {
            return (eax & !0xff) | 1;
        }
    }
}

/// Guest `0x42e890`: shortens the tile path at `path` in place. The path is a `u16` count followed
/// by that many `u16` tiles (`y << 8 | x`). First it drops tiles: from each tile it finds the
/// farthest later tile that is adjacent to it (at most one column and one row apart, tested in
/// byte arithmetic) and continues from there, keeping both. Then it rebuilds the path: from each
/// kept tile it tries [`walk_line`] to the farthest later kept tile, appending the walked tiles
/// when the walk succeeds, else it appends the tile itself and moves to the next one. The facing
/// table the original fills in between is never read and is not reproduced.
///
/// Failed attempts still leave the tiles `walk_line` wrote beyond the count.
#[port(0x42e890, frame = 0x33c, abi = "eax=path:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn smooth_path(ctx: &mut Ctx, path: u32) {
    let tile_at = |ctx: &Ctx, i: u32| ctx.rd16(path.wrapping_add(i.wrapping_mul(2)));
    // Phase 1: drop tiles into a local copy (`kept[0]` holds the count).
    let mut kept = vec![0u16; 0x1_0001];
    let mut n: u16 = 0;
    let mut i: i32 = 1;
    loop {
        let len = ctx.rd16(path) as i32;
        if len < i {
            break;
        }
        let first = tile_at(ctx, i as u32);
        let mut j = len;
        while j > i + 1 {
            let tile = tile_at(ctx, j as u32);
            let dx = ((tile & 0xff) as u8).wrapping_add(1).wrapping_sub((first & 0xff) as u8);
            let dy = (((tile >> 8) as i32) + 1 - (first >> 8) as i32) & 0xff;
            if dx as i32 <= 2 && dy <= 2 {
                n = n.wrapping_add(1);
                kept[n as usize] = first;
                i = j;
                break;
            }
            j -= 1;
        }
        n = n.wrapping_add(1);
        kept[n as usize] = tile_at(ctx, i as u32);
        i += 1;
    }
    // Phase 3: rebuild the path with straight walks where possible.
    ctx.wr16(path, 0);
    let mut m: i32 = 1;
    while m <= n as i32 {
        let mut found = false;
        let mut j = n as i32 - 1;
        while j > m {
            let count = ctx.rd16(path) as u32;
            let buf = path.wrapping_add(count.wrapping_mul(2)).wrapping_add(2);
            // The count word is pushed below the frame and passed by address.
            let walked = ctx.with_stack(0x340, |ctx, local| {
                let ok = walk_line(ctx, kept[m as usize] as u32, kept[j as usize] as u32, buf, local) & 0xff != 0;
                ok.then(|| ctx.rd32(local))
            });
            if let Some(added) = walked {
                let count = ctx.rd16(path);
                ctx.wr16(path, count.wrapping_add(added as u16));
                m = j;
                found = true;
                break;
            }
            j -= 1;
        }
        if !found {
            let count = ctx.rd16(path).wrapping_add(1);
            ctx.wr16(path, count);
            ctx.wr16(path.wrapping_add(count as u32 * 2), kept[m as usize]);
            m += 1;
        }
    }
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
