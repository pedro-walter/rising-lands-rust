//! Edge bits of the per-tile planes and fog maps, and the watcher counts of the fog (P3-036).
//! A plane byte keeps one bit per edge (1 top, 2 right, 4 bottom, 8 left) that its neighbour
//! shares, and bit 0x10 for the tile itself.

use crate::layout::map::{FOG_COUNTS, FOG_MAPS, MAP_HEIGHT, MAP_WIDTH, PLANE_PTRS};
use crate::minimap;
use crate::port::{Ctx, Mem, port};

/// Clears (`set` false) or sets (`set` true) the edge bits a tile shares with its neighbours in
/// `plane` (a per-tile byte plane): bit 2 of the left neighbour, 1 of the one above, 8 of the one on
/// the right and 4 of the one below; at a map edge the tile's own bit 8, 4, 2 or 1 instead.
fn edge_bits(ctx: &mut Ctx, plane: u32, tile: u16, set: bool) {
    let t = tile as u32;
    let (x, y) = (t % 0x100, t / 0x100);
    let (width, height) = (MAP_WIDTH.get(ctx) as u32, MAP_HEIGHT.get(ctx) as u32);
    let edit = |ctx: &mut Ctx, at: u32, bit: u8| {
        let a = plane.wrapping_add(at);
        let v = ctx.rd8(a);
        ctx.wr8(a, if set { v | bit } else { v & !bit });
    };
    if x != 0 {
        edit(ctx, t - 1, 2)
    } else {
        edit(ctx, t, 8)
    }
    if y != 0 {
        edit(ctx, t - 0x100, 1)
    } else {
        edit(ctx, t, 4)
    }
    if x == width.wrapping_sub(1) {
        edit(ctx, t, 2)
    } else {
        edit(ctx, t + 1, 8)
    }
    if y == height.wrapping_sub(1) { edit(ctx, t, 1) } else { edit(ctx, t + 0x100, 4) }
}

/// Guest `0x47670a`: clears the edge bits `tile` has on plane `plane` ([`PLANE_PTRS`]): in the
/// neighbours' bytes and its own at the map's edges (bit 2 of the left neighbour, 1 of the one
/// above, 8 of the one on the right, 4 of the one below; at an edge the tile's own 8, 4, 2 or 1).
/// When the tile's byte is then not 0 it is painted on the mini-map (mode 1); at the end its bit
/// 0x10 is cleared.
#[port(0x47670a, frame = 0x10, abi = "eax=tile:u16, edx=plane:u8", check = 0x6575_16d6, clobbers = "eax, edx, eflags")]
pub fn clear_edges(ctx: &mut Ctx, tile: u16, plane: u8) {
    let ptr = ctx.rd32(PLANE_PTRS.at(plane as u32));
    edge_bits(ctx, ptr, tile, false);
    if ctx.rd8(ctx.rd32(PLANE_PTRS.at(plane as u32)).wrapping_add(tile as u32)) != 0 {
        minimap::paint_tile(ctx, plane, 1, tile);
    }
    let a = ctx.rd32(PLANE_PTRS.at(plane as u32)).wrapping_add(tile as u32);
    let v = ctx.rd8(a);
    ctx.wr8(a, v & 0xef);
}

/// Guest `0x476968`: adds a watcher of `clan` to `tile`. When its count byte ([`FOG_COUNTS`]) is
/// 0 the tile was fogged: its edge bits and bit 0x10 in the clan's fog map ([`FOG_MAPS`]) are
/// cleared as [`clear_edges`] does and the tile is painted (mode 2). Then, except for clan 200
/// and clan 4, the count is raised unless it is 0xff.
#[port(0x476968, frame = 0x14, abi = "eax=tile:u16, edx=clan:u8", check = 0x724f_adc2, clobbers = "eax, edx, eflags")]
pub fn watch(ctx: &mut Ctx, tile: u16, clan: u8) {
    let counts = ctx.rd32(FOG_COUNTS.at(clan as u32));
    if ctx.rd8(counts.wrapping_add(tile as u32)) == 0 {
        let fog = ctx.rd32(FOG_MAPS.at(clan as u32));
        edge_bits(ctx, fog, tile, false);
        let a = fog.wrapping_add(tile as u32);
        let v = ctx.rd8(a);
        ctx.wr8(a, v & 0xef);
        minimap::paint_tile(ctx, clan, 2, tile);
    }
    if clan != 200 {
        let a = ctx.rd32(FOG_COUNTS.at(clan as u32)).wrapping_add(tile as u32);
        let v = ctx.rd8(a);
        if v != 0xff && clan != 4 {
            ctx.wr8(a, v + 1);
        }
    }
}

/// Guest `0x476adc`: takes a watcher of `clan` off `tile`. When its count byte is exactly 1 the
/// tile becomes fogged: the edge bits and bit 0x10 are set in the clan's fog map and the tile is
/// painted (mode 3). Then, except for clan 200 and clan 4, a count that is not 0 is lowered.
#[port(0x476adc, frame = 0x14, abi = "eax=tile:u16, edx=clan:u8", check = 0x724f_adc2, clobbers = "eax, edx, eflags")]
pub fn unwatch(ctx: &mut Ctx, tile: u16, clan: u8) {
    let counts = ctx.rd32(FOG_COUNTS.at(clan as u32));
    if ctx.rd8(counts.wrapping_add(tile as u32)) == 1 {
        let fog = ctx.rd32(FOG_MAPS.at(clan as u32));
        edge_bits(ctx, fog, tile, true);
        let a = fog.wrapping_add(tile as u32);
        let v = ctx.rd8(a);
        ctx.wr8(a, v | 0x10);
        minimap::paint_tile(ctx, clan, 3, tile);
    }
    if clan != 200 {
        let a = ctx.rd32(FOG_COUNTS.at(clan as u32)).wrapping_add(tile as u32);
        let v = ctx.rd8(a);
        if v != 0 && clan != 4 {
            ctx.wr8(a, v - 1);
        }
    }
}
