//! Checks of the tiles a new building would stand on (P3-015), and the site preview drawn while
//! placing one (P3-028).

use crate::buildings::{sequence_byte_reg, terrain_connection_axis};
use crate::crt::string::memset;
use crate::layout::buildings::{Building, BuildingFootprint, SITE_GRID, SITE_OK};
use crate::layout::map::{SCROLL_X, SCROLL_Y, TERRAIN_MARKERS, TILE_CLASS_PTR, TILE_OCCUPANT_PTR, VIEW_H, VIEW_W};
use crate::map::regions::{SavedOccupant, set_occupant};
use crate::map::tiles;
use crate::port::{Ctx, Mem, port};
use crate::sprites;
use crate::units::ops::covers_tile;
use crate::units::records::owner_reg;
use rl_mem::Global;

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
    frame = 0x20,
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
    frame = 0x34,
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

/// Guest `0x41b78f`: takes building `id` off the map: for each tile of its footprint (from its
/// [`Building::tile`], row by row) whose byte in the type's sequence ([`sequence_byte_reg`]) is
/// nonzero, the occupant goes back to the word saved in the next of its [`Building::slots`]
/// ([`set_occupant`] in mode 1).
#[port(0x41b78f, frame = 0x3c, abi = "eax=id:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn lift_from_map(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    let kind = b.kind(ctx);
    let fp = BuildingFootprint::at(kind as u32);
    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx));
    let mut tile = b.tile(ctx);
    let step = 0x100u32.wrapping_sub(w) as u16;
    let mut part: u8 = 0;
    let mut row: u32 = 0;
    while (row as u16) < h {
        let start = row.wrapping_mul(w);
        let end = w.wrapping_add(start) as u16;
        let mut i = start as u16;
        while i < end {
            if sequence_byte_reg(ctx, kind, i as u32) & 0xff != 0 {
                let saved = SavedOccupant::Building(b, part as u32);
                set_occupant(ctx, tile, id as u32, 1, saved, part);
                part = part.wrapping_add(1);
            }
            tile = tile.wrapping_add(1);
            i = i.wrapping_add(1);
        }
        row += 1;
        tile = tile.wrapping_add(step);
    }
}

/// Guest `0x41ba49`: puts building `id` on the map with its top-left corner on `tile`: each tile
/// of the footprint gets the next terrain image from `image` on; where the type's
/// [`BuildingFootprint::mask`] is set, the tile also gets flag 1 and the building as occupant
/// ([`set_occupant`] in mode 3, saving the old word in the next of its [`Building::slots`]);
/// then its [`TILE_CLASS_PTR`] byte is cleared.
#[port(
    0x41ba49,
    frame = 0x34,
    abi = "eax=tile:u32, edx=image:u32, ebx=id:u32",
    check = 0xd3d2_5c9e,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn stamp_on_map(ctx: &mut Ctx, tile: u32, image: u32, id: u32) {
    let b = Building::at(id & 0xffff);
    let kind = b.kind(ctx);
    let fp = BuildingFootprint::at(kind as u32);
    let (w, h) = (fp.width(ctx), fp.height(ctx));
    let mut tile = tile as u16;
    let mut image = image as u16;
    let step = 0x100u32.wrapping_sub(w as u32) as u16;
    let mut part: u8 = 0;
    let mut row: u16 = 0;
    while row < h {
        let mut col: u16 = 0;
        while col < w {
            tiles::tile_set_image(ctx, tile as u32, image);
            image = image.wrapping_add(1);
            let at = (w as u32).wrapping_mul(row as u32).wrapping_add(col as u32);
            let mask = fp.mask(ctx);
            if ctx.rd8(mask.wrapping_add(at)) != 0 {
                tiles::tile_flags_set(ctx, tile, 1);
                let saved = SavedOccupant::Building(b, part as u32);
                set_occupant(ctx, tile, id & 0xffff, 3, saved, part);
                part = part.wrapping_add(1);
            }
            col += 1;
            let class = TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32);
            ctx.wr8(class, 0);
            tile = tile.wrapping_add(1);
        }
        row += 1;
        tile = tile.wrapping_add(step);
    }
}

/// The first terrain image of each building type for [`mark_on_map`] (types 9 and 0xc, and
/// types past 0x15, keep the caller's EDX).
fn first_image(kind: u8) -> Option<u32> {
    Some(match kind {
        0x00 => 0x2fa,
        0x01 => 0x2be,
        0x02 => 0x2dc,
        0x03 => 0x306,
        0x04 => 0x393,
        0x05 => 0x333,
        0x06 => 0x415,
        0x07 => 0x3d7,
        0x08 => 0x39f,
        0x0a => 0x403,
        0x0b => 0x433,
        0x0d => 0x31f,
        0x0e => 0x357,
        0x0f | 0x14 => 0x3c3,
        0x10 => 0x36f,
        0x11 => 0x38f,
        0x12 => 0x3ef,
        0x13 => 0x383,
        0x15 => 0x409,
        _ => return None,
    })
}

/// Guest `0x41c4ac`: puts building `id` on the map at its tile. Most types are stamped with
/// their terrain images ([`stamp_on_map`], from [`first_image`] on; an unknown type uses the
/// low word of `edx`). Type 9 (on the first terrain marker) stores its neighbour mask
/// ([`adjacency_mask_reg`](crate::buildings::adjacency_mask_reg)) at +0x7c; type 0xc (the
/// second marker) stores its [`terrain_connection_axis`] there and clears +0x86, or does nothing
/// when the tile has no axis. Both then set the marker as the tile's class, flag 1 and the
/// building as occupant ([`set_occupant`] in mode 3, saving into its first slot).
#[port(0x41c4ac, frame = 0x14, abi = "eax=id:u32, edx=edx:u32", check = 0x6c79_e83f, clobbers = "eax, eflags")]
pub fn mark_on_map(ctx: &mut Ctx, id: u32, edx: u32) {
    let id = id & 0xffff;
    let b = Building::at(id);
    let kind = b.kind(ctx);
    let tile = b.tile(ctx);
    let image = first_image(kind).unwrap_or(edx);
    match kind {
        9 => {
            let mask = crate::buildings::adjacency_mask_reg(ctx, tile as u32) as u8;
            b.set_field_7c(ctx, mask as u16);
            let marker = TERRAIN_MARKERS.get(ctx, 0);
            ctx.wr8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32), marker);
        }
        0xc => {
            let axis = terrain_connection_axis(ctx, tile);
            if axis == 0xff {
                return;
            }
            b.set_field_7c(ctx, axis as u16);
            let marker = TERRAIN_MARKERS.get(ctx, 1);
            ctx.wr8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32), marker);
            b.set_target(ctx, 0);
        }
        _ => {
            stamp_on_map(ctx, tile as u32, image & 0xffff, id);
            return;
        }
    }
    tiles::tile_flags_set(ctx, tile, 1);
    set_occupant(ctx, tile, id, 3, SavedOccupant::Building(b, 0), 0);
}

/// The cursor mode: 3 while a building site is being placed (`0x41721f`). Other values *unverified*.
pub const CURSOR_MODE: Global<u16> = Global::new(0x4e05ae);
/// The building type of the site being placed (`0x41721f`).
pub const PLACING_KIND: Global<u8> = Global::new(0x496207);

/// The colours of the site outline and of a cell unfit to build on.
const SITE_OUTLINE: u8 = 0x1f;
const SITE_UNFIT: u8 = 0x94;

/// Guest `0x41721f`: the preview of the building site under the cursor while placing one
/// ([`CURSOR_MODE`] 3), when the scroll position lies within the view (32 pixels per tile): the
/// footprint of [`PLACING_KIND`] around the tile corner under it, outlined and darkened, then each
/// of its cells marked unfit in [`SITE_GRID`] (row by row) outlined in its own colour.
#[port(0x41721f, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw_site_preview(ctx: &mut Ctx) {
    let sx = SCROLL_X.get(ctx) as u32;
    if sx > (VIEW_W.get(ctx) as u32) << 5 {
        return;
    }
    let sy = SCROLL_Y.get(ctx) as u32;
    if sy > (VIEW_H.get(ctx) as u32) << 5 {
        return;
    }
    let (left, top) = (sx & !0x1f, sy & !0x1f);
    if CURSOR_MODE.get(ctx) != 3 {
        return;
    }
    // Six saved registers and 0x1c bytes of locals; the type's size is written to +0x14, +0x18.
    ctx.with_stack(0x34, |ctx, esp| {
        let (w_at, h_at) = (esp + 0x14, esp + 0x18);
        let kind = PLACING_KIND.get(ctx);
        crate::buildings::type_dimensions(ctx, w_at, h_at, kind);
        let (w, h) = (ctx.rd16(w_at) as u32, ctx.rd16(h_at) as u32);
        let x0 = left.wrapping_sub((w / 2) << 5);
        let y0 = top.wrapping_sub((h / 2) << 5);
        let (x1, y1) = (x0.wrapping_add(w << 5), y0.wrapping_add(h << 5));
        sprites::outline_rect(ctx, x0 as u16, y0 as u16, x1 as u16, y1 as u16, SITE_OUTLINE, 1);
        sprites::fill_span_clipped_d(ctx, x0 as u16, y0 as u16, x1 as u16, y1 as u16, 1);
        let mut cell: u16 = 0;
        for row in 0..h {
            for col in 0..w {
                if ctx.rd8(SITE_GRID + cell as u32) == 0 {
                    let dx = (w / 2).wrapping_sub(col) << 5;
                    let dy = (h / 2).wrapping_sub(row) << 5;
                    let (cx, cy) = (left.wrapping_sub(dx), top.wrapping_sub(dy));
                    let (cx1, cy1) = (cx.wrapping_add(0x20), cy.wrapping_add(0x20));
                    sprites::outline_rect(ctx, cx as u16, cy as u16, cx1 as u16, cy1 as u16, SITE_UNFIT, 1);
                }
                cell = cell.wrapping_add(1);
            }
        }
    })
}

#[cfg(test)]
mod mark_tests {
    use super::*;
    use crate::layout::map::TILE_FLAGS_PTR;
    use crate::port::testing::FlatBackend;

    const CLASS: u32 = 0x60_0000;
    const OCC: u32 = 0x61_0000;
    const FLAGS: u32 = 0x62_0000;

    #[test]
    fn marker_types_take_their_marker_and_the_occupant() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        TILE_CLASS_PTR.set(&mut ctx, CLASS);
        TILE_OCCUPANT_PTR.set(&mut ctx, OCC);
        TILE_FLAGS_PTR.set(&mut ctx, FLAGS);
        TERRAIN_MARKERS.set(&mut ctx, 0, 0x40);
        TERRAIN_MARKERS.set(&mut ctx, 1, 0x42);
        let wall = Building::at(1);
        wall.set_kind(&mut ctx, 9);
        wall.set_tile(&mut ctx, 0x0505);
        ctx.wr8(CLASS + 0x0504, 0x40);
        let mask = crate::buildings::adjacency_mask_reg(&mut ctx, 0x0505) as u8 as u16;
        mark_on_map(&mut ctx, 1, 0);
        assert_eq!((wall.field_7c(&ctx), ctx.rd8(CLASS + 0x0505), ctx.rd8(FLAGS + 0x0505)), (mask, 0x40, 1));
        assert_ne!(ctx.rd16(OCC + 0x0505 * 2), 0);
        // Type 0xc with no axis leaves the map alone; with one it takes the second marker.
        let road = Building::at(2);
        road.set_kind(&mut ctx, 0xc);
        road.set_tile(&mut ctx, 0x0909);
        road.set_target(&mut ctx, 7);
        mark_on_map(&mut ctx, 2, 0);
        assert_eq!((road.target(&ctx), ctx.rd8(FLAGS + 0x0909)), (7, 0));
        ctx.wr8(CLASS + 0x0908, 0x42);
        ctx.wr8(CLASS + 0x090a, 0x42);
        mark_on_map(&mut ctx, 2, 0);
        assert_eq!((road.target(&ctx), road.field_7c(&ctx), ctx.rd8(CLASS + 0x0909)), (0, 0, 0x42));
        assert_eq!((first_image(0x14), first_image(9), first_image(0x16)), (Some(0x3c3), None, None));
    }
}
