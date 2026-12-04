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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::{TILE_CLASS_PTR, TILE_IMAGE_FLAGS_PTR, TILE_IMAGES_PTR};
    use crate::port::testing::FlatBackend;

    const CLASS: u32 = 0x0060_0000;
    const FLAGS: u32 = 0x0061_0000;
    const OCCUPANT: u32 = 0x0062_0000;
    const FILL: u32 = 0x0064_0000;
    const IMAGES: u32 = 0x0066_0000;
    const IMAGE_FLAGS: u32 = 0x006a_0000;

    /// A map of `width` by `height` tiles, all open, with the selection and fill map dirtied.
    fn setup(ctx: &mut Ctx, width: u16, height: u16) {
        MAP_WIDTH.set(ctx, width);
        MAP_HEIGHT.set(ctx, height);
        TILE_CLASS_PTR.set(ctx, CLASS);
        TILE_FLAGS_PTR.set(ctx, FLAGS);
        TILE_OCCUPANT_PTR.set(ctx, OCCUPANT);
        FILL_MAP_PTR.set(ctx, FILL);
        TILE_IMAGES_PTR.set(ctx, IMAGES);
        TILE_IMAGE_FLAGS_PTR.set(ctx, IMAGE_FLAGS);
        SELECTED_UNIT.set(ctx, 3);
        SELECTION_FLAG_A.set(ctx, 1);
        SELECTION_FLAG_B.set(ctx, 1);
        SELECTION_VALUE.set(ctx, 9);
        ctx.wr8(FILL + 5, 7);
        ctx.wr8(REGION_ONES + 7, 0);
        ctx.wr8(REGION_IDENTITY.addr + 7, 0);
    }

    fn occupant(ctx: &Ctx, x: u32, y: u32) -> u16 {
        ctx.rd16(OCCUPANT + (x + y * 0x100) * 2)
    }

    #[test]
    fn open_map_is_one_region_and_the_outside_is_closed() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 8, 4);
        number_regions(&mut ctx);
        // The selection and tables are reset.
        assert_eq!(SELECTED_UNIT.get(&ctx), 0xffff);
        assert_eq!((SELECTION_FLAG_A.get(&ctx), SELECTION_FLAG_B.get(&ctx), SELECTION_VALUE.get(&ctx)), (0, 0, 0));
        assert_eq!(ctx.rd8(FILL + 5), 0);
        assert_eq!(ctx.rd8(REGION_ONES + 7), 1);
        assert_eq!((ctx.rd8(REGION_IDENTITY.addr), ctx.rd8(REGION_IDENTITY.addr + 7)), (0xff, 7));
        // Everything is open, so one region (1) reaches the whole 256 by 256 grid; the tiles outside
        // the 8 by 4 map are then blanked with flag 1.
        assert_eq!([occupant(&ctx, 0, 0), occupant(&ctx, 7, 3)], [1, 1]);
        for (x, y) in [(8, 0), (255, 0), (0, 4), (255, 255)] {
            assert_eq!(occupant(&ctx, x, y), 0, "({x}, {y})");
            assert_eq!(ctx.rd8(FLAGS + x + y * 0x100), 1);
        }
        assert_eq!(ctx.rd8(FLAGS + 7 + 3 * 0x100), 0);
    }

    #[test]
    fn a_wall_splits_the_map_and_gets_its_own_number() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 6, 4);
        // A wall along x = 3: flag bit 0 and a blocking class.
        for y in 0..0x100u32 {
            ctx.wr8(FLAGS + 3 + y * 0x100, 1);
            ctx.wr8(CLASS + 3 + y * 0x100, 1);
        }
        number_regions(&mut ctx);
        assert_eq!([occupant(&ctx, 0, 0), occupant(&ctx, 2, 3)], [1, 1]);
        assert_eq!([occupant(&ctx, 3, 0), occupant(&ctx, 3, 2)], [2, 2]);
        assert_eq!([occupant(&ctx, 4, 0), occupant(&ctx, 5, 3)], [3, 3]);
    }

    #[test]
    fn image_flags_make_a_tile_block_too() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 6, 6);
        // Tile (2, 2) is flagged and shows image 5, which is marked in the image table.
        ctx.wr8(FLAGS + 2 + 2 * 0x100, 1);
        ctx.wr16(IMAGES + (2 + 2 * 0x100) * 2, 5);
        ctx.wr8(IMAGE_FLAGS + 5, 1);
        number_regions(&mut ctx);
        // The open ground is 1; the lone blocked tile is a region of its own.
        assert_eq!([occupant(&ctx, 0, 0), occupant(&ctx, 5, 5)], [1, 1]);
        assert_eq!(occupant(&ctx, 2, 2), 2);
    }
}
