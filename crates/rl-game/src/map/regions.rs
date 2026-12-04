//! Numbering the connected regions of the map (P3-016).

use crate::crt::string::memset;
use crate::layout::map::{
    FILL_MAP_PTR, MAP_HEIGHT, MAP_WIDTH, REGION_IDENTITY, REGION_ONES, TILE_FLAGS_PTR, TILE_OCCUPANT_PTR,
};
use crate::layout::units::{SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, SELECTION_VALUE};
use crate::map::tile_flag;
use crate::memory::{alloc_block_locked, free_locked};
use crate::port::{Ctx, Mem, port};

/// Tiles in the map arrays (256 by 256).
const TILES: u32 = 0x10000;
/// Bytes of the work stack: 0x80000 entries of one tile word.
const STACK_BYTES: u32 = 0x10_0000;

/// Guest `0x42ee1c`: clears the unit selection ([`SELECTED_UNIT`] to `0xffff`, its companions to
/// 0), the fill map and the tables [`REGION_ONES`] and [`REGION_IDENTITY`], and the occupant word
/// of every tile; then numbers the regions. A scratch copy of the tile flags (bit 0, cleared where
/// [`tile_flag`] is 0) is flooded from each tile whose occupant word is still 0, with the next
/// region number written to the occupant of every tile reached: four neighbours always, the
/// diagonals as well from a seed whose copy is 0. A tile counts as reached only when its copy
/// equals the seed's. Afterwards the tiles outside the map (columns from the map width, in the
/// rows inside it, and all the rows below) get occupant 0 and flags 1. The original leaves AL at 1
/// when fewer than 0x4000 regions were found (0 otherwise, and when the scratch copy cannot be
/// allocated); nothing reads it.
#[port(0x42ee1c, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn number_regions(ctx: &mut Ctx) {
    SELECTION_FLAG_A.set(ctx, 0);
    SELECTION_FLAG_B.set(ctx, 0);
    SELECTION_VALUE.set(ctx, 0);
    SELECTED_UNIT.set(ctx, 0xffff);
    let fill = FILL_MAP_PTR.get(ctx);
    memset(ctx, fill, 0, TILES);
    memset(ctx, REGION_ONES, 1, 0x100);
    ctx.wr8(REGION_IDENTITY.addr, 0xff);
    for i in 1..0x100u32 {
        ctx.wr8(REGION_IDENTITY.addr + i, i as u8);
    }
    let occupant = TILE_OCCUPANT_PTR.get(ctx);
    memset(ctx, occupant, 0, TILES * 2);
    let copy = alloc_block_locked(ctx, TILES);
    if copy == 0 {
        return;
    }
    let flags = TILE_FLAGS_PTR.get(ctx);
    for i in 0..TILES {
        let v = ctx.rd8(flags.wrapping_add(i)) & 1;
        ctx.wr8(copy.wrapping_add(i), v);
    }
    for i in 0..TILES {
        if tile_flag(ctx, i) & 0xff == 0 {
            ctx.wr8(copy.wrapping_add(i), 0);
        }
    }
    let mut count: u32 = 0;
    for seed in 0..TILES {
        if ctx.rd16(occupant.wrapping_add(seed * 2)) != 0 {
            continue;
        }
        count = count.wrapping_add(1);
        let region = count as u16;
        let bottom = alloc_block_locked(ctx, STACK_BYTES);
        ctx.wr16(bottom, seed as u16);
        let mut top = bottom.wrapping_add(2);
        let seed_value = ctx.rd8(copy.wrapping_add(seed));
        while top != bottom {
            top = top.wrapping_sub(2);
            let tile = ctx.rd16(top);
            let at = tile as u32;
            if ctx.rd8(copy.wrapping_add(at)) != seed_value {
                continue;
            }
            let slot = occupant.wrapping_add(at * 2);
            if ctx.rd16(slot) != 0 {
                continue;
            }
            ctx.wr16(slot, region);
            let (x, y) = (tile & 0xff, tile >> 8);
            let mut push = |ctx: &mut Ctx, v: u16| {
                ctx.wr16(top, v);
                top = top.wrapping_add(2);
            };
            if x >= 1 {
                push(ctx, tile.wrapping_sub(1));
            }
            if x <= 0xfe {
                push(ctx, tile.wrapping_add(1));
            }
            if y <= 0xfe {
                push(ctx, tile.wrapping_add(0x100));
            }
            if y >= 1 {
                push(ctx, tile.wrapping_sub(0x100));
            }
            if seed_value != 0 {
                continue;
            }
            if x >= 1 && y >= 1 {
                push(ctx, tile.wrapping_sub(0x101));
            }
            if x >= 1 && y <= 0xfe {
                push(ctx, tile.wrapping_add(0xff));
            }
            if x <= 0xfe && y >= 1 {
                push(ctx, tile.wrapping_sub(0xff));
            }
            if x <= 0xfe && y <= 0xfe {
                push(ctx, tile.wrapping_add(0x101));
            }
        }
        free_locked(ctx, bottom);
    }
    for y in 0..0x100u32 {
        let first = if y < MAP_HEIGHT.get(ctx) as u32 { MAP_WIDTH.get(ctx) as u32 } else { 0 };
        for x in first..0x100 {
            let tile = x + y * 0x100;
            ctx.wr16(occupant.wrapping_add(tile * 2), 0);
            ctx.wr8(flags.wrapping_add(tile), 1);
        }
    }
    free_locked(ctx, copy);
}
