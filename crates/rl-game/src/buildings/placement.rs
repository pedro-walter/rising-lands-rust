//! Checks of the tiles a new building would stand on (P3-015).

use crate::buildings::terrain_connection_axis;
use crate::crt::string::memset;
use crate::layout::buildings::{Building, BuildingFootprint, SITE_GRID, SITE_OK};
use crate::layout::map::{TERRAIN_MARKERS, TILE_CLASS_PTR, TILE_OCCUPANT_PTR};
use crate::map::tiles;
use crate::port::{Ctx, Mem, port};
use crate::units::ops::covers_tile;
use crate::units::records::owner_reg;

/// Guest `0x41fb12`: whether a building of type `kind` with its far corner on `tile` leaves room
/// for unit `slot`, in AL.
///
/// Type 0xc (built on the terrain of [`TERRAIN_MARKERS`]`[0]`) checks only `tile`: it needs that
/// class and a building there whose owner is the unit's. Other types check each footprint tile
/// (counting back from `tile`, which is the bottom-right one): a tile with a flag in
/// `tile_flags_any(.., 1)` must hold the unit ([`covers_tile`] in mode 1). The rest of EAX is
/// that of the last test (the tile, `0xff00`, the unit owner routine, the cover test or the row
/// count).
#[port(
    0x41fb12,
    abi = "eax=kind:u8, edx=tile:u32, ebx=slot:u16 -> eax",
    check = 0x6995_8b98,
    clobbers = "edx, ebx, eflags"
)]
pub fn leaves_room_for(ctx: &mut Ctx, kind: u8, tile: u32, slot: u16) -> u32 {
    let fp = BuildingFootprint::at(kind as u32);
    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
    if kind == 0xc {
        let t = tile & 0xffff;
        if ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(t)) != TERRAIN_MARKERS.get(ctx, 0) {
            return t & 0xff00;
        }
        let occ = ctx.rd16(TILE_OCCUPANT_PTR.get(ctx).wrapping_add(t * 2));
        if occ & 0x8000 == 0 {
            return 0xff00;
        }
        let id = ((occ & 0x7fe0) >> 5) as u32;
        let o = owner_reg(ctx, slot);
        return (o & !0xff) | (o as u8 == Building::at(id).owner(ctx)) as u32;
    }
    let mut t = tile.wrapping_sub(w.wrapping_sub(1)).wrapping_sub(h.wrapping_sub(1) << 8);
    let mut row: u32 = 0;
    while (row as u16) < h as u16 {
        let mut col: u32 = 0;
        while (col as u16) < w as u16 {
            let tt = t & 0xffff;
            if tiles::tile_flags_any(ctx, tt, 1) & 0xff != 0 {
                let r = covers_tile(ctx, slot, tt as u16, 1);
                if r & 0xff == 0 {
                    return r;
                }
            }
            t = t.wrapping_add(1);
            col += 1;
        }
        t = t.wrapping_add(0x100u32.wrapping_sub(w));
        row += 1;
    }
    (row & !0xff) | 1
}

/// Clears the cell (`row`, `col`) of [`SITE_GRID`] (`w` cells a row) and [`SITE_OK`].
fn reject(ctx: &mut Ctx, row: u32, col: u32, w: u32) {
    ctx.wr8(SITE_GRID.wrapping_add((row & 0xffff) * w).wrapping_add(col & 0xffff), 0);
    SITE_OK.set(ctx, 0);
}

/// Guest `0x41fc40`: checks the site of a building of type `kind` centred on `tile` (half the
/// footprint to the left and above) for unit `slot`, filling [`SITE_GRID`] with one byte per
/// footprint tile (1 fit, 0 not) and [`SITE_OK`] with whether all fit, which is returned in AL.
///
/// A site off the map makes every cell 0 (the right and bottom edges are checked with `> 0x100`,
/// one tile past the map). On type 0xc a tile fits when it has the class of
/// [`TERRAIN_MARKERS`]`[0]` and `terrain_connection_axis` finds terrain on both sides; on other
/// types when its image is in 0x15d-0x1a4, the plane of the unit's owner has its low five bits
/// clear there, and it either has no flag in `tile_flags_any(.., 1)` or holds the unit.
///
/// The rest of EAX: `0x4e0500` for a site off the map; else the footprint height for types
/// other than 0xc, `0x100 - width` for 0xc (0 when the height is 0); low byte cleared.
#[port(
    0x41fc40,
    abi = "eax=kind:u8, edx=tile:u16, ebx=slot:u16 -> eax",
    check = 0xd3d2_5c9e,
    clobbers = "edx, ebx, eflags"
)]
pub fn check_site(ctx: &mut Ctx, kind: u8, tile: u16, slot: u16) -> u32 {
    let fp = BuildingFootprint::at(kind as u32);
    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
    let (col, row) = ((tile % 0x100) as i32, (tile / 0x100) as i32);
    SITE_OK.set(ctx, 1);
    memset(ctx, SITE_GRID, 1, h.wrapping_mul(w));
    let (hw, hh) = ((w >> 1) as i32, (h >> 1) as i32);
    let mut t = (tile as u32).wrapping_sub(hw as u32).wrapping_sub((hh as u32) << 8);
    if hw > col || row < hh || col - hw + w as i32 - 1 > 0x100 || h as i32 + row - hh - 1 > 0x100 {
        memset(ctx, SITE_GRID, 0, w.wrapping_mul(h));
        SITE_OK.set(ctx, 0);
        return SITE_GRID & !0xff;
    }
    let step = 0x100u32.wrapping_sub(w);
    if kind == 0xc {
        let marker = TERRAIN_MARKERS.get(ctx, 0);
        let mut r: u32 = 0;
        while (r as u16) < h as u16 {
            let mut c: u32 = 0;
            while (c as u16) < w as u16 {
                let tt = t & 0xffff;
                let axis = terrain_connection_axis(ctx, tt as u16);
                let class = ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tt));
                if class != marker || axis == 0xff {
                    reject(ctx, r, c, w);
                }
                t = t.wrapping_add(1);
                c += 1;
            }
            t = t.wrapping_add(step);
            r += 1;
        }
        let eax = if h as u16 == 0 { hh as u32 } else { step };
        return (eax & !0xff) | SITE_OK.get(ctx) as u32;
    }
    let mut r: u32 = 0;
    while (r as u16) < h as u16 {
        let mut c: u32 = 0;
        while (c as u16) < w as u16 {
            let tt = t & 0xffff;
            let fit = tiles::tile_image_is_15d_to_1a4(ctx, tt) & 0xff != 0 && {
                let owner = owner_reg(ctx, slot) as u8;
                tiles::plane_low5_clear(ctx, tt, owner) & 0xff != 0
                    && (tiles::tile_flags_any(ctx, tt, 1) & 0xff == 0
                        || covers_tile(ctx, slot, tt as u16, 1) & 0xff != 0)
            };
            if !fit {
                reject(ctx, r, c, w);
            }
            t = t.wrapping_add(1);
            c += 1;
        }
        t = t.wrapping_add(step);
        r += 1;
    }
    (r & !0xff) | SITE_OK.get(ctx) as u32
}
