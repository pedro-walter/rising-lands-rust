//! The AI's building sites ("ghosts"): the table of sites the map script lays out (a tile each,
//! a bit mask of clans per site, an occupant byte), the geometry of a site's footprint, and the
//! scans that decide whether a footprint is free or taken. `docs/re/AI.md`.

use crate::layout::ai;
use crate::layout::buildings::{Building, OWNER_UNDER_CONSTRUCTION};
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::{buildings, map, misc};

/// Number of records in the site table (a word).
const SITE_COUNT: u32 = ai::SITE_COUNT.addr;
/// Per record: the site's tile (`0xffff` when the record is unused), a word each.
const SITE_TILES: u32 = ai::SITE_TILES.addr;
/// Per record: a dword whose bit `n` is set when clan or kind `n` has used the site.
const SITE_MASKS: u32 = ai::SITE_MASKS.addr;
/// Per record: the occupant byte (`0xff` when the site is free).
const SITE_OCCUPANTS: u32 = ai::SITE_OCCUPANTS.addr;
/// Pointer to the map's terrain class byte per tile.
const TILE_CLASS_PTR: u32 = 0x507d74;
/// Pointer to the map's occupant word per tile.
const TILE_OCCUPANT_PTR: u32 = 0x4e0f38;
/// The terrain byte values used by the connection scans ([`TERRAIN_MARKERS`] `[0]`).
const TERRAIN_MARKERS: u32 = 0x495bf8;

fn count(ctx: &Ctx) -> u32 {
    ctx.rd16(SITE_COUNT) as u32
}

/// The tile word of record `i` (the address wraps like the original's 32-bit index).
fn tile_word(ctx: &Ctx, i: u32) -> u32 {
    ctx.rd16(SITE_TILES.wrapping_add(i.wrapping_mul(2))) as u32
}

/// The first used record from `start` whose mask has no bit `bit`, or 0xffff.
fn first_unmasked(ctx: &Ctx, start: u32, bit: u32) -> u32 {
    let mask = 1u32 << (bit & 31);
    let n = count(ctx);
    let mut i = start;
    while i < n {
        if tile_word(ctx, i) != 0xffff && ctx.rd32(SITE_MASKS.wrapping_add(i.wrapping_mul(4))) & mask == 0 {
            return i;
        }
        i = i.wrapping_add(1);
    }
    0xffff
}

/// The first used record whose tile is `tile`, and the register the original's scan leaves
/// (twice the index it stopped at).
fn find_tile(ctx: &Ctx, tile: u32) -> (Option<u32>, u32) {
    let n = count(ctx);
    for i in 0..n {
        let w = tile_word(ctx, i);
        if w != 0xffff && w == tile {
            return (Some(i), i.wrapping_mul(2));
        }
    }
    (None, n.wrapping_mul(2))
}

/// Guest `0x47b984` (claim a site): sets the occupant byte of the site at `tile` to `occupant`.
/// Returns 1 in AL, 0 when there is no such site; the rest of EAX is twice the record index.
#[port(0x47b984, abi = "eax=occupant:u8, edx=tile:u32 -> eax", check = 0x005b_773f, clobbers = "edx, eflags")]
pub fn claim(ctx: &mut Ctx, occupant: u8, tile: u32) -> u32 {
    let (i, eax) = find_tile(ctx, tile);
    match i {
        Some(i) => {
            ctx.wr8(SITE_OCCUPANTS.wrapping_add(i), occupant);
            (eax & !0xff) | 1
        }
        None => eax & !0xff,
    }
}

/// Guest `0x47b9f0`: 1 when record `i` is free (occupant byte 0xff), else 0.
#[port(0x47b9f0, abi = "eax=i:u32 -> eax", check = 0xebc4_e48a, clobbers = "eflags")]
pub fn is_free(ctx: &mut Ctx, i: u32) -> u32 {
    (ctx.rd8(SITE_OCCUPANTS.wrapping_add(i)) == 0xff) as u32
}

/// Guest `0x47ba04` (release a site): sets the occupant byte of the site at `tile` back to 0xff.
/// Returns 1 in AL when there was such a site; EAX is not an output a caller reads.
#[port(0x47ba04, abi = "eax=tile:u32", check = 0xbd3c_9d4f, clobbers = "eax, eflags")]
pub fn release(ctx: &mut Ctx, tile: u32) {
    if let (Some(i), _) = find_tile(ctx, tile) {
        ctx.wr8(SITE_OCCUPANTS.wrapping_add(i), 0xff);
    }
}

/// Guest `0x47ba9e`: the tile of record `i`.
#[port(0x47ba9e, abi = "eax=i:u32 -> eax", check = 0x3079_aacc, clobbers = "eflags")]
pub fn tile(ctx: &mut Ctx, i: u32) -> u32 {
    tile_word(ctx, i)
}

/// Guest `0x47baac`: the first used record from `start` whose mask lacks bit `bit` and whose
/// tile has no building on it ([`buildings::find_at_tile`]), else 0xffff.
#[port(0x47baac, frame = 0x18, abi = "eax=start:u32, edx=bit:u8 -> eax", check = 0xc7cb_e52e, clobbers = "edx, eflags")]
pub fn nearest_free(ctx: &mut Ctx, start: u32, bit: u8) -> u32 {
    let mut start = start;
    loop {
        let found = first_unmasked(ctx, start, bit as u32);
        if found == 0xffff {
            return found;
        }
        let t = tile_word(ctx, found) as u16;
        if buildings::find_at_tile(ctx, t) & 0xffff == 0xffff {
            return found;
        }
        start = found.wrapping_add(1);
    }
}

/// Guest `0x47bb5d`: the first used record from `start` whose mask lacks bit `bit`, else 0xffff.
#[port(0x47bb5d, abi = "eax=start:u32, edx=bit:u8 -> eax", check = 0xa3e9_39c8, clobbers = "edx, eflags")]
pub fn nearest(ctx: &mut Ctx, start: u32, bit: u8) -> u32 {
    first_unmasked(ctx, start, bit as u32)
}

/// A building type's footprint, (width, height) in tiles. Only the words the callee writes are
/// read: the original's dword reads leave the upper halves as stack residue nothing uses.
fn dims(ctx: &mut Ctx, width_at: u32, height_at: u32, kind: u8) -> (u32, u32) {
    buildings::type_dimensions(ctx, width_at, height_at, kind);
    (ctx.rd16(width_at) as u32, ctx.rd16(height_at) as u32)
}

/// Guest `0x47bc1c`: the tile of the middle of a building of `kind` standing on record `i`'s tile:
/// the record's tile plus half the height in rows and half the width in columns.
#[port(0x47bc1c, frame = 0x10, abi = "eax=i:u32, edx=kind:u8 -> eax", check = 0xc760_7d8b, clobbers = "edx, eflags")]
pub fn centre_tile(ctx: &mut Ctx, i: u32, kind: u8) -> u32 {
    ctx.with_stack(0x10, |ctx, sp| {
        let (w, h) = dims(ctx, sp + 4, sp, kind);
        let (hw, hh) = (w >> 1, h >> 1);
        ((hh << 8).wrapping_add(hw)).wrapping_add(tile_word(ctx, i))
    })
}

/// Guest `0x47bc6b`: the tile a site is registered at for a building of `kind` whose middle is
/// `centre`: the inverse of [`centre_tile`].
#[port(
    0x47bc6b,
    frame = 0x10,
    abi = "eax=centre:u32, edx=kind:u8 -> eax",
    check = 0xc760_7d8b,
    clobbers = "edx, eflags"
)]
pub fn from_centre_tile(ctx: &mut Ctx, centre: u32, kind: u8) -> u32 {
    ctx.with_stack(0x10, |ctx, sp| {
        let (w, h) = dims(ctx, sp, sp + 4, kind);
        let (hw, hh) = (w >> 1, h >> 1);
        centre.wrapping_sub((hh << 8).wrapping_add(hw))
    })
}

/// Guest `0x41aff8`: 1 when the building `id` has a blocking cell (one the sequence table of its
/// type marks) on `tile`. The rest of EAX is what the original's scan leaves.
#[port(0x41aff8, frame = 0x1c, abi = "eax=id:u16, edx=tile:u16 -> eax", check = 0xb263_9a3a, clobbers = "edx, eflags")]
pub fn tile_blocked(ctx: &mut Ctx, id: u16, tile: u16) -> u32 {
    let b = Building::at(id as u32);
    let origin = b.tile(ctx) as u32;
    let kind = b.kind(ctx);
    let ty = crate::layout::buildings::BuildingFootprint::at(kind as u32);
    let (width, height) = (ty.width(ctx) as u32, ty.height(ctx) as u32);
    let mut eax = height;
    let mut cy = 0u32;
    while (cy as u16) < height as u16 {
        let mut cx = 0u32;
        while (cx as u16) < width as u16 {
            eax = tile as u32;
            if (cy << 8).wrapping_add(origin).wrapping_add(cx) == tile as u32 {
                let idx = width.wrapping_mul(cy).wrapping_add(cx) & 0xffff;
                let r = buildings::sequence_byte_reg(ctx, kind, idx);
                eax = r;
                if r & 0xff != 0 {
                    return (r & !0xff) | 1;
                }
            }
            cx += 1;
        }
        cy += 1;
    }
    eax & !0xff
}

/// Guest `0x489376` (can a footprint be built here): 1 when a building of `kind` centred on tile
/// `centre` fits on the map (the box stays inside the 256 by 256 tiles) and every tile of it
/// qualifies: for kind 0xc the terrain byte is the first marker and the connection axis is
/// 0xff; for the others the tile image is in the buildable range and no building is on it
/// with a blocking cell there. The rest of EAX is what the original's scan leaves. The box may
/// reach one column or row past the 256 (it goes on at the other side); not with fix C30.
#[port(
    0x489376,
    frame = 0x28,
    abi = "eax=kind:u32, edx=centre:u32 -> eax",
    check = 0xbbcb_d24a,
    clobbers = "edx, eflags"
)]
pub fn site_is_free(ctx: &mut Ctx, kind: u32, centre: u32) -> u32 {
    ctx.with_stack(0x28, |ctx, sp| {
        // The original pushes `kind` below its 0x10 bytes of locals.
        let (wp, hp) = (sp + 0xc, sp + 0x10);
        buildings::type_dimensions(ctx, wp, hp, kind as u8);
        let width = ctx.rd16(wp) as u32;
        let height = ctx.rd16(hp) as u32;
        let x = centre & 0xff;
        let hw = width >> 1;
        let hh = height >> 1;
        let mut ebx = centre.wrapping_sub(hw).wrapping_sub(hh << 8);
        let y = centre >> 8;
        let mut eax = hh;
        let fail = |eax: u32| eax & !0xff;
        let last = if ctx.rules().has(Fix::C30) { 0xff } else { 0x100 };
        if hw > x
            || y < hh
            || (width.wrapping_sub(1).wrapping_add(x.wrapping_sub(hw))) > last
            || (height.wrapping_sub(1).wrapping_add(y.wrapping_sub(hh))) > last
        {
            return fail(eax);
        }
        let mut rows = height;
        if kind != 0xc {
            loop {
                rows = rows.wrapping_sub(1);
                if rows as u16 == 0xffff {
                    return (eax & !0xff) | 1;
                }
                let mut col = 0;
                while col < width {
                    let tile = ebx & 0xffff;
                    let r = map::tiles::tile_image_is_15d_to_1a4(ctx, tile) & 0xff;
                    if r != 1 {
                        return 0;
                    }
                    let id = buildings::at_tile(ctx, tile as u16) as u32;
                    if id != 0xffff {
                        let blocked = tile_blocked(ctx, id as u16, tile as u16) & 0xff;
                        if blocked == 1 {
                            return 0;
                        }
                    }
                    ebx = ebx.wrapping_add(1);
                    col += 1;
                }
                eax = width;
                ebx = ebx.wrapping_add(0x100 - width);
            }
        }
        loop {
            rows = rows.wrapping_sub(1);
            if rows as u16 == 0xffff {
                return (eax & !0xff) | 1;
            }
            let mut col = 0;
            while col < width {
                let class = ctx.rd32(TILE_CLASS_PTR);
                let byte = ctx.rd8(class.wrapping_add(ebx)) as u32;
                if byte != ctx.rd8(TERRAIN_MARKERS) as u32 {
                    return width & 0xff00;
                }
                let axis = buildings::terrain_connection_axis(ctx, ebx as u16) as u32;
                if axis == 0xff {
                    return 0;
                }
                ebx = ebx.wrapping_add(1);
                col += 1;
            }
            eax = width;
            ebx = ebx.wrapping_add(0x100 - width);
        }
    })
}

/// Guest `0x4894f7` (is a footprint on a site taken): scans the footprint of a building of
/// `kind` centred on `centre` row by row and returns the first tile that holds a building of
/// another clan than `clan` or one under construction (kind 0xc: the first tile whose terrain
/// byte is not the first marker or whose connection axis is 0xff); 0xffff when none does.
#[port(
    0x4894f7,
    frame = 0x14,
    abi = "eax=kind:u32, edx=centre:u32, ebx=clan:u32 -> eax",
    check = 0xf4f2_378a,
    clobbers = "edx, ebx, eflags"
)]
pub fn site_taken_by_type(ctx: &mut Ctx, kind: u32, centre: u32, clan: u32) -> u32 {
    ctx.with_stack(0x14, |ctx, sp| {
        buildings::type_dimensions(ctx, sp + 4, sp, kind as u8);
        let width = ctx.rd16(sp + 4) as u32;
        let height = ctx.rd16(sp) as u32;
        let mut edx = centre.wrapping_sub(width >> 1).wrapping_sub((height >> 1) << 8);
        let mut rows = height;
        loop {
            rows = rows.wrapping_sub(1);
            if rows as u16 == 0xffff {
                return 0xffff;
            }
            for _ in 0..width {
                if kind != 0xc {
                    let id = buildings::at_tile(ctx, edx as u16) as u32;
                    if id != 0xffff {
                        let owner = buildings::owner(ctx, id as u16).0 & 0xff;
                        if owner != clan {
                            return edx;
                        }
                        let owner = buildings::owner(ctx, id as u16).0 & 0xff;
                        if owner == OWNER_UNDER_CONSTRUCTION as u32 {
                            return edx;
                        }
                    }
                } else {
                    let class = ctx.rd32(TILE_CLASS_PTR);
                    if ctx.rd8(class.wrapping_add(edx)) != ctx.rd8(TERRAIN_MARKERS) {
                        return edx;
                    }
                    if buildings::terrain_connection_axis(ctx, edx as u16) == 0xff {
                        return edx;
                    }
                }
                edx = edx.wrapping_add(1);
            }
            edx = edx.wrapping_add(0x100 - width);
        }
    })
}

/// Guest `0x489628` (a free tile in a zone box): scans the box of `rx` columns either side and
/// `ry` rows either side of `centre` (columns outermost, rows inside) and returns the first tile
/// on the map, in a zone other than 0xff, that no unit stands on, else 0xffff.
#[port(
    0x489628,
    frame = 0x2c,
    abi = "eax=centre:u32, edx=rx:u32, ebx=ry:u32 -> eax",
    check = 0xd36f_2306,
    clobbers = "edx, ebx, eflags"
)]
pub fn zone_free_tile(ctx: &mut Ctx, centre: u32, rx: u32, ry: u32) -> u32 {
    let (x0, y0) = ((centre & 0xff) as i32, (centre >> 8) as i32);
    let (rx, ry) = (rx as i32, ry as i32);
    let mut x = x0.wrapping_sub(rx);
    while x <= x0.wrapping_add(rx) {
        let mut y = y0.wrapping_sub(ry);
        while y <= y0.wrapping_add(ry) {
            if (0..0x100).contains(&x) && (0..0x100).contains(&y) {
                let tile = ((y << 8) + x) as u32;
                if misc::util::zone_at(ctx, tile as u16) & 0xffff != 0xff {
                    let at = ctx.rd32(TILE_OCCUPANT_PTR).wrapping_add((tile & 0xffff) * 2);
                    let w = ctx.rd16(at) as u32;
                    let unit = if w & 0xc000 == 0x4000 { (w & 0x3ff8) >> 3 } else { 0xffff };
                    if unit == 0xffff {
                        return tile;
                    }
                }
            }
            y += 1;
        }
        x += 1;
    }
    0xffff
}
