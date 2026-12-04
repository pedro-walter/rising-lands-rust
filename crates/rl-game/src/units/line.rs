//! Walking a straight line of tiles for the selected unit (P3-017).

use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_CLASS_PTR, TILE_FLAGS_PTR, TILE_OCCUPANT_PTR};
use crate::layout::units::{COMMAND_FLAG, SELECTED_UNIT, UNITS_PTR};
use crate::port::{Ctx, Mem, port};
use crate::units::cursor::command_answer_flag;
use rl_mem::Global;

/// A byte: the terrain flag mask a tile must not have set (role inferred, *unverified*).
const PATH_MASK: Global<u8> = Global::new(0x4e0f42);
/// A byte: how many tiles the walker occupies (0 or above 3: none checked, 1: one tile, 2 and 3:
/// a 2x2 block extending to the left and up).
const PATH_FOOTPRINT: Global<u8> = Global::new(0x4e0f48);

/// Step offsets per facing: `i32` dx at `+0`, `i32` dy at `+4`, 8 bytes per facing.
const STEP_DX: u32 = 0x496308;
const STEP_DY: u32 = 0x49630c;
/// Facing tables indexed by the sign pair (bit 0 dx > 0, bit 1 dy > 0): both axes differ,
/// dx == 0, dy == 0.
const FACING_DIAGONAL: u32 = 0x496388;
const FACING_DX_ZERO: u32 = 0x49638c;
const FACING_DY_ZERO: u32 = 0x496390;

/// The facing byte that points from tile `from` towards tile `to` (`y << 8 | x`).
fn facing_towards(ctx: &Ctx, from: u32, to: u32) -> u8 {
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
fn step(ctx: &Ctx, from: u32, facing: u8) -> u32 {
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
/// standing there answers the command for `facing` (`units::cursor::command_answer_flag`).
fn can_stand(ctx: &mut Ctx, pos: u32, facing: u8) -> bool {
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
        if command_answer_flag(ctx, occupant, facing as u32).0 & 0xff == 0 {
            return false;
        }
    }
    true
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
