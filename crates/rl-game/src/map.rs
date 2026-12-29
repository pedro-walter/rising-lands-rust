//! Map tiles: tile classes, occupant lookups, the view and the flood fill, plus the view state,
//! terrain tables and sprite positioning helpers. A tile index is `y << 8 | x`
//! ([`crate::layout::map`]).

use crate::layout::buildings::Building;
use crate::layout::map::*;
use crate::layout::units::{LIST_OWNER, UNITS_PTR, unit};
use crate::port::{Ctx, Mem, port};
use rl_mem::Global;

/// The terrain image indices that count for `0x42302d`: the inclusive range, made of the
/// consecutive ranges the original tests one after another.
pub const TERRAIN_IMAGES: std::ops::RangeInclusive<u16> = 0x2be..=0x439;

/// Guest `0x42302d`: whether the terrain image of tile `ax` lies in [`TERRAIN_IMAGES`] (the low
/// byte of EAX holds 1 or 0, the rest is kept).
#[port(0x42302d, abi = "eax=tile:u32 -> eax", check = 0x2c9e_d0e7, clobbers = "eflags")]
pub fn tile_has_terrain_image(ctx: &mut Ctx, tile: u32) -> u32 {
    let index = tile as u16 as u32;
    let image = ctx.rd16(TILE_IMAGES_PTR.get(ctx).wrapping_add(index * 2));
    (tile & !0xff) | TERRAIN_IMAGES.contains(&image) as u32
}

/// Guest `0x4265fd`: scrolls the view so that tile `pos` is in its middle, each axis clamped
/// to the map's 256 tiles. A slip of the original is kept: when the y origin is past the
/// bottom, the clamped value is stored in [`VIEW_X`] and [`VIEW_Y`] stays as it was.
#[port(0x4265fd, abi = "eax=pos:u16", check = 0x4284_95e0, clobbers = "eax, eflags")]
pub fn centre_view(ctx: &mut Ctx, pos: u16) {
    let (x, y) = ((pos & 0xff) as i32, (pos >> 8) as i32);
    let half_w = (VIEW_W.get(ctx) / 2) as i32;
    let nx = x - half_w;
    if (nx as i16) < 0 {
        VIEW_X.set(ctx, 0);
    } else if (nx as i16 as i32) > 0x100 - half_w {
        VIEW_X.set(ctx, (0x100 - half_w) as u16);
    } else {
        VIEW_X.set(ctx, nx as u16);
    }
    let half_h = (VIEW_H.get(ctx) / 2) as i32;
    let ny = y - half_h;
    if (ny as i16) < 0 {
        VIEW_Y.set(ctx, 0);
    } else if (ny as i16 as i32) > 0x100 - half_h {
        VIEW_X.set(ctx, (0x100 - half_h) as u16);
    } else {
        VIEW_Y.set(ctx, ny as u16);
    }
}

/// Guest `0x43ec0c`: whether the flag byte of tile `ax` shares a bit with `mask`; tiles of class
/// `0xfd` count only bit 0 of `mask`. The class-`0xfd` result keeps the tile's bits 8-15 above AL.
#[port(0x43ec0c, abi = "eax=tile:u16, edx=mask:u8 -> eax", check = 0x55da_e440, clobbers = "eflags")]
pub fn tile_flag_test(ctx: &mut Ctx, tile: u16, mask: u8) -> u32 {
    let class = ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32));
    if class == 0xfd {
        return (tile as u32 & 0xff00) | (mask & 1) as u32;
    }
    let flags = ctx.rd8(TILE_FLAGS_PTR.get(ctx).wrapping_add(tile as u32));
    (flags & mask != 0) as u32
}

/// Guest `0x43eb64`: whether tile `tile` is at (`same_tile`) or next to unit `id`'s tile: the
/// same one, or, when `same_tile` is 0, the tile to the left, above-left or above (in the
/// `y << 8 | x` index). Units that have mode 0x32 with `mode` 1, mode 0 with `mode` 2, or
/// state 0xe never match. The result registers are those the original leaves: EAX is 0 or 1
/// with its upper bits as computed, EBX and EDX hold partial sums, hence the three outputs.
#[port(
    0x43eb64,
    abi = "eax=id:u16, edx=tile:u32, ebx=mode:u8, ecx=same_tile:u8 -> eax, edx, ebx",
    check = 0xb96f_e929,
    clobbers = "eflags"
)]
pub fn unit_near_tile(ctx: &mut Ctx, id: u16, tile: u32, mode: u8, same_tile: u8) -> (u32, u32, u32) {
    let edx = tile;
    let u = unit(ctx, id as u32);
    let ebx = (UNITS_PTR.get(ctx) & 0xffff_0000) | u.tile(ctx) as u32;
    let unit_mode = u.mode(ctx);
    let fail_early = (unit_mode == 0x32 && mode == 1) || (unit_mode == 0 && mode == 2);
    if fail_early {
        return (u.address(ctx) & !0xff, edx, ebx);
    }
    if u.state(ctx) == 0xe {
        return (0, edx, ebx);
    }
    let (here, there) = (ebx as u16, edx as u16);
    if same_tile == 1 {
        return ((here == there) as u32, edx, ebx);
    }
    if here == there {
        return (1, edx, ebx);
    }
    let a = here as u32;
    let b = there as u32;
    let ebx = b;
    let edx = a.wrapping_sub(1);
    if edx == b {
        return ((a & !0xff) | 1, edx, ebx);
    }
    let edx = a.wrapping_sub(0x101);
    if edx == b {
        return ((a & !0xff) | 1, edx, ebx);
    }
    let a = a.wrapping_sub(0x100);
    let hit = (a == b) as u32;
    ((a & !0xff) | hit, edx, ebx)
}

/// What the occupant value of a tile stands for: bit 15 selects a building (`idx << 5 | k`),
/// bit 14 a unit (`idx << 3 | k`); the result is that record's word `k`, or the value itself.
/// Also returns the register `0x42d4f8` leaves from the arithmetic.
fn occupant_word(ctx: &mut Ctx, cell: u16, eax: u32) -> (u16, u32) {
    if cell & 0x8000 != 0 {
        let idx = ((cell & 0x7fe0) >> 5) as u32;
        let k = (cell & 0x1f) as u32;
        (Building::at(idx).slots(ctx, k), idx * 69)
    } else if cell & 0x4000 != 0 {
        let idx = ((cell & 0x3ff8) >> 3) as u32;
        let k = (cell & 3) as u32;
        let u = unit(ctx, idx);
        (u.saved_occupants(ctx, k), u.address(ctx))
    } else {
        (cell, eax)
    }
}

/// Guest `0x42d4f8`: whether tiles `a` and `b` (both inside the map) hold the same thing: the
/// tile occupant values ([`TILE_OCCUPANT_PTR`]) are resolved to the word of the building or unit
/// they point at, then compared. Tiles outside the map give 0. EAX keeps what the arithmetic
/// left above AL.
#[port(0x42d4f8, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0x2a7b_c6aa, clobbers = "edx, eflags")]
pub fn same_occupant(ctx: &mut Ctx, a: u32, b: u32) -> u32 {
    let width = MAP_WIDTH.get(ctx) as u32;
    let (ta, tb) = (a as u16 as u32, b as u16 as u32);
    if (a & 0xff) >= width || (b & 0xff) >= width {
        return a & !0xff;
    }
    // The height is read only once both columns are inside the map.
    let height = MAP_HEIGHT.get(ctx) as u32;
    if (ta >> 8) >= height {
        return (ta >> 8) & !0xff;
    }
    if (tb >> 8) >= height {
        return tb & !0xff;
    }
    let base = TILE_OCCUPANT_PTR.get(ctx);
    let cell_a = ctx.rd16(base.wrapping_add(ta * 2));
    let cell_b = ctx.rd16(base.wrapping_add(tb * 2));
    let (va, eax) = occupant_word(ctx, cell_a, tb);
    let (vb, eax) = occupant_word(ctx, cell_b, eax);
    (eax & !0xff) | (va == vb) as u32
}

/// Guest `0x43e464`: flood fill. Every tile joined to `start` through the four neighbours
/// ([`NEIGHBOUR_STEPS`]) that has the fill-map byte of `start` gets `value` instead; nothing
/// happens for `value` 0. The queue ([`FILL_QUEUE`]) holds up to 0x3ff tiles and the fill stops
/// when it is full. Tile `0xffff` is never queued.
#[port(0x43e464, abi = "eax=start:u16, edx=value:u8", check = 0xb7cb_cbfe, clobbers = "eax, edx, eflags")]
pub fn flood_fill(ctx: &mut Ctx, start: u16, value: u8) {
    if value == 0 {
        return;
    }
    let map = FILL_MAP_PTR.get(ctx);
    let old = ctx.rd8(map.wrapping_add(start as u32));
    FILL_QUEUE.set(ctx, 1, start);
    let mut count: u32 = 1;
    while count != 0 {
        let tile = FILL_QUEUE.get(ctx, count);
        let cell = map.wrapping_add(tile as u32);
        count -= 1;
        if ctx.rd8(cell) == old {
            ctx.wr8(cell, value);
        }
        for k in 0..4 {
            let step = NEIGHBOUR_STEPS + 0x20 * k;
            let x = (tile as i32 & 0xff).wrapping_add(ctx.rd32(step) as i32);
            let y = (tile as i32 >> 8).wrapping_add(ctx.rd32(step + 4) as i32);
            let (width, height) = (MAP_WIDTH.get(ctx) as i32, MAP_HEIGHT.get(ctx) as i32);
            let next = if x < 0 || x > width - 1 || y < 0 || y > height - 1 { 0xffff } else { ((y << 8) + x) as u16 };
            if next != 0xffff && ctx.rd8(map.wrapping_add(next as u32)) == old && count < 0x3ff {
                count += 1;
                FILL_QUEUE.set(ctx, count, next);
            }
        }
        if count == 0x3ff {
            break;
        }
    }
}

/// Guest `0x40f49b`: an empty hook used by the map setup code.
#[port(0x40f49b, abi = "", check = 0xad79_26cc, clobbers = "eflags")]
pub fn noop(_ctx: &mut Ctx) {}

/// Guest `0x40f49c`: initialises two view coordinates from the two limits, less one. EAX retains
/// the upper bits produced by its two 32-bit decrements.
#[port(0x40f49c, abi = "eax -> eax", check = 0xc57c_da75, clobbers = "eflags")]
pub fn init_view(ctx: &mut Ctx, mut eax: u32) -> u32 {
    eax = (eax & 0xffff_0000) | VIEW_LIMIT_1.get(ctx) as u32;
    eax = eax.wrapping_sub(1);
    VIEW_RECT.set_coord_1(ctx, eax as u16);
    eax = (eax & 0xffff_0000) | VIEW_LIMIT_0.get(ctx) as u32;
    eax = eax.wrapping_sub(1);
    VIEW_RECT.set_coord_3(ctx, eax as u16);
    eax
}

/// Guest `0x40f4b7`: saves the four current view coordinates in their original order.
#[port(0x40f4b7, abi = "", check = 0xb5ba_e07a, clobbers = "eax, eflags")]
pub fn save_view(ctx: &mut Ctx) {
    SAVED_VIEW_RECT.set_coord_0(ctx, VIEW_RECT.coord_2(ctx));
    SAVED_VIEW_RECT.set_coord_1(ctx, VIEW_RECT.coord_3(ctx));
    SAVED_VIEW_RECT.set_coord_2(ctx, VIEW_RECT.coord_0(ctx));
    SAVED_VIEW_RECT.set_coord_3(ctx, VIEW_RECT.coord_1(ctx));
}

/// Guest `0x40f4e8`: restores the four view coordinates saved by [`save_view`].
#[port(0x40f4e8, abi = "", check = 0x7f98_7a9e, clobbers = "eax, eflags")]
pub fn restore_view(ctx: &mut Ctx) {
    VIEW_RECT.set_coord_2(ctx, SAVED_VIEW_RECT.coord_0(ctx));
    VIEW_RECT.set_coord_3(ctx, SAVED_VIEW_RECT.coord_1(ctx));
    VIEW_RECT.set_coord_0(ctx, SAVED_VIEW_RECT.coord_2(ctx));
    VIEW_RECT.set_coord_1(ctx, SAVED_VIEW_RECT.coord_3(ctx));
}

/// Guest `0x40f519`: sets all four current view coordinates from the four argument registers.
#[port(
    0x40f519,
    abi = "eax=coord_2:u16, edx=coord_0:u16, ebx=coord_3:u16, ecx=coord_1:u16",
    check = 0x7f3b_d0a6,
    clobbers = "eflags"
)]
pub fn set_view(ctx: &mut Ctx, coord_2: u16, coord_0: u16, coord_3: u16, coord_1: u16) {
    VIEW_RECT.set_coord_2(ctx, coord_2);
    VIEW_RECT.set_coord_3(ctx, coord_3);
    VIEW_RECT.set_coord_0(ctx, coord_0);
    VIEW_RECT.set_coord_1(ctx, coord_1);
}

/// Guest `0x40fa38`: clears the word and two bytes of every entry in the map table. The counter
/// and loop index are 16-bit.
#[port(0x40fa38, abi = "", check = 0xe250_6d29, clobbers = "eax, eflags")]
pub fn clear_entries(ctx: &mut Ctx) {
    let mut index = 0u16;
    while index < MAP_ENTRY_COUNT.get(ctx) {
        let entry: MapEntry = map_entry(ctx, index as u32);
        entry.set_value(ctx, 0);
        entry.set_byte_2(ctx, 0);
        index = index.wrapping_add(1);
        entry.set_byte_3(ctx, 0);
    }
}

/// The first sprite of the fog-shaded tile cache ([`MAP_ENTRIES_PTR`]).
const FOG_CACHE_SPRITE: u32 = 0x442;
/// The first of the overlay sprites drawn over a cached tile for a fog level or an edge, and
/// what [`fog_tile_sprite`] returns for a tile whose plane bit 0x10 is set.
const FOG_OVERLAY_SPRITE: u32 = 0x439;

/// The overlay sprite for fog level or edge nibble `v`: none (`0xffff`) for 0, else
/// [`FOG_OVERLAY_SPRITE`] plus a per-value offset (0 for the values without one).
fn fog_overlay(v: u8) -> u32 {
    let offset = match v {
        0x0 => return 0xffff,
        0x1 => 4,
        0x2 => 3,
        0x3 => 7,
        0x4 => 2,
        0x6 => 6,
        0x8 => 1,
        0x9 => 8,
        0xc => 5,
        _ => 0,
    };
    FOG_OVERLAY_SPRITE + offset
}

/// Guest `0x40fd95`: the sprite to draw for tile sprite `sprite` on `tile` as the viewing clan
/// ([`LIST_OWNER`]) sees it. [`FOG_OVERLAY_SPRITE`] when the tile's plane bit 0x10 is set; else,
/// with the edge (the low nibble of the clan's plane byte) and the fog level (0xf for an
/// unrevealed tile, 0 when the fog byte's low five bits are clear, else its low nibble), the
/// sprite itself when both are 0, else the cached sprite ([`MAP_ENTRIES_PTR`]) made from the same
/// three values. A new one replaces entry [`MAP_ENTRY_NEXT`] (which moves round
/// [`MAP_ENTRY_COUNT`], a divide error when 0): a copy of the sprite with the fog overlay and the
/// edge overlay drawn over it. The returned sprite number keeps the upper half of `sprite`.
#[port(
    0x40fd95,
    frame = 0x1c,
    abi = "eax=sprite:u32, edx=tile:u16 -> eax",
    check = 0xb263_9a3a,
    clobbers = "edx, eflags"
)]
pub fn fog_tile_sprite(ctx: &mut Ctx, sprite: u32, tile: u16) -> u32 {
    let clan = LIST_OWNER.get(ctx);
    let t = tile as u32;
    if tiles::plane_bit10_clear(ctx, t, clan) as u8 == 0 {
        return FOG_OVERLAY_SPRITE;
    }
    let plane = PLANE_PTRS.get(ctx, clan as u32);
    let edge = ctx.rd8(plane.wrapping_add(t)) & 0xf;
    let fog = if tiles::fog_revealed(ctx, t, clan) as u8 == 0 {
        0xf
    } else if tiles::fog_low5_clear(ctx, t, clan) as u8 != 0 {
        if edge == 0 {
            return sprite;
        }
        0
    } else {
        let map = FOG_MAPS.get(ctx, LIST_OWNER.get(ctx) as u32);
        ctx.rd8(map.wrapping_add(t)) & 0xf
    };
    let count = MAP_ENTRY_COUNT.get(ctx) as u32;
    for i in 0..count {
        let e = map_entry(ctx, i);
        if e.value(ctx) == sprite as u16 && e.byte_2(ctx) == fog && e.byte_3(ctx) == edge {
            return i + FOG_CACHE_SPRITE;
        }
    }
    let slot = MAP_ENTRY_NEXT.get(ctx);
    let e = map_entry(ctx, slot as u32);
    e.set_value(ctx, sprite as u16);
    e.set_byte_2(ctx, fog);
    e.set_byte_3(ctx, edge);
    let count = MAP_ENTRY_COUNT.get(ctx) as u32;
    let next = (slot as u32 + 1).checked_rem(count).expect("divide error (as the original)");
    MAP_ENTRY_NEXT.set(ctx, next as u16);
    let out = ((sprite & 0xffff_0000) | slot as u32).wrapping_add(FOG_CACHE_SPRITE);
    let (edge_sprite, fog_sprite) = (fog_overlay(edge), fog_overlay(fog));
    crate::sprites::copy_pixels(ctx, out as u16, sprite as u16);
    if fog_sprite as u16 != 0xffff {
        crate::sprites::draw_rle_rows(ctx, out as u16, fog_sprite as u16);
    }
    if edge_sprite as u16 != 0xffff {
        crate::sprites::draw_into(ctx, out as u16, edge_sprite as u16);
    }
    out
}

/// Guest `0x410fcc`: subtracts the type-specific sprite anchor from the two 16-bit coordinates
/// pointed to by EDX and EBX. Types outside `0..=0x19` leave both coordinates alone.
#[port(0x410fcc, abi = "eax=kind:u8, edx=x:u32, ebx=y:u32", check = 0xb824_9c9e, clobbers = "eax, eflags")]
pub fn subtract_sprite_offset(ctx: &mut Ctx, kind: u8, x: u32, y: u32) {
    let offset = match kind {
        0x00 => (0x28, 0x16),
        0x01 => (0x17, 0x09),
        0x02 => (0x20, 0x10),
        0x03 | 0x19 => (0x2d, 0x38),
        0x04 => (0x28, 0x20),
        0x05 => (0x0b, 0x0b),
        0x06 => (0x10, 0x14),
        0x07 => (0x1a, 0x1a),
        0x08 => (0x20, 0x1e),
        0x09 => (0x13, 0x0e),
        0x0a => (0x18, 0x0c),
        0x0b => (0x29, 0x34),
        0x0c => (0x34, 0x30),
        0x0d => (0x37, 0x38),
        0x0e => (0x2a, 0x2d),
        0x0f => (0x31, 0x42),
        0x10 => (0x4e, 0x36),
        0x11 => (0x4f, 0xd4),
        0x12 => (0x24, 0x30),
        0x13 => (0x10, 0x10),
        0x14 => (0x2e, 0x36),
        0x15 => (0x17, 0x0f),
        0x16 => (0x36, 0x36),
        0x17 => (0x16, 0x10),
        0x18 => (0x20, 0x20),
        _ => return,
    };
    ctx.wr16(x, ctx.rd16(x).wrapping_sub(offset.0));
    ctx.wr16(y, ctx.rd16(y).wrapping_sub(offset.1));
}

/// Guest `0x418590`: copies the dword at `record + 4` to the auxiliary record global.
#[port(0x418590, abi = "eax=record:u32", check = 0xfe03_d0ca, clobbers = "eax, eflags")]
pub fn set_record_field(ctx: &mut Ctx, record: u32) {
    RECORD_FIELD.set(ctx, ctx.rd32(record.wrapping_add(4)));
}

pub mod decor;
pub mod fog;
pub mod footprint;
pub mod regions;
pub mod scan;
pub mod tiles;
pub mod view;

#[cfg(test)]
mod tile_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod helper_tests;

#[cfg(test)]
mod fog_tests;

#[cfg(test)]
mod draw_tests;

#[cfg(test)]
mod search_tests;

/// Guest `0x4717e4`: clears [`SCROLL_FLAG`] and sets the scroll to half of each view limit.
#[port(0x4717e4, abi = "", check = 0x741b_a5f4, clobbers = "eax, eflags")]
pub fn scroll_from_limits(ctx: &mut Ctx) {
    SCROLL_FLAG.set(ctx, 0);
    SCROLL_X.set(ctx, VIEW_LIMIT_0.get(ctx) >> 1);
    SCROLL_Y.set(ctx, VIEW_LIMIT_1.get(ctx) >> 1);
}

/// Guest `0x472068`: `count` steps of a view pan. `mode` 1 to 8 picks the step (`mode - 1`, see
/// [`pan_step`]); other modes do nothing. `px` and `py` are the guest addresses of the x and y
/// words.
#[port(
    0x472068,
    abi = "eax=px:u32, edx=py:u32, ebx=mode:u16, ecx=count:u16",
    check = 0x6ae9_e04b,
    clobbers = "ebx, ecx, eflags"
)]
pub fn pan_steps(ctx: &mut Ctx, px: u32, py: u32, mode: u16, count: u16) {
    let step = mode.wrapping_sub(1);
    if step > 7 {
        return;
    }
    for _ in 0..count {
        pan_step(ctx, px, py, step);
    }
}

/// One pan step of [`pan_steps`]: `step` 0 decrements x and y (each if non-zero), 1 decrements
/// y, 2 increments x and decrements y, 3 increments x, 4 increments x and y, 5 increments y,
/// 6 decrements x and increments y, 7 decrements x. "Increments if it fits" means that the view's
/// far edge stays inside the map (`x + view width < map width`, likewise for y).
fn pan_step(ctx: &mut Ctx, px: u32, py: u32, step: u16) {
    match step {
        0 => {
            dec_nonzero(ctx, px);
            dec_nonzero(ctx, py);
        }
        1 => dec_nonzero(ctx, py),
        2 => {
            inc_if_fits(ctx, px, VIEW_W, MAP_WIDTH);
            dec_nonzero(ctx, py);
        }
        3 => inc_if_fits(ctx, px, VIEW_W, MAP_WIDTH),
        4 => {
            inc_if_fits(ctx, px, VIEW_W, MAP_WIDTH);
            inc_if_fits(ctx, py, VIEW_H, MAP_HEIGHT);
        }
        5 => inc_if_fits(ctx, py, VIEW_H, MAP_HEIGHT),
        6 => {
            dec_nonzero(ctx, px);
            inc_if_fits(ctx, py, VIEW_H, MAP_HEIGHT);
        }
        7 => dec_nonzero(ctx, px),
        _ => {}
    }
}

fn dec_nonzero(ctx: &mut Ctx, addr: u32) {
    let v = ctx.rd16(addr);
    if v != 0 {
        ctx.wr16(addr, v - 1);
    }
}

fn inc_if_fits(ctx: &mut Ctx, addr: u32, view: Global<u16>, map: Global<u16>) {
    let v = ctx.rd16(addr);
    let (span, limit) = (view.get(ctx) as u32, map.get(ctx) as u32);
    if v as u32 + span < limit {
        ctx.wr16(addr, v.wrapping_add(1));
    }
}

/// Guest `0x4752b8`: `1` in the low byte of EAX when tile `t` has a flagged image (image index
/// below 0x2be with a non-zero byte in the flag table) or a class from 1 to 11; `0` otherwise.
/// The upper bits of EAX are those of `t` on the first path and those of the class table pointer
/// on the second.
#[port(0x4752b8, abi = "eax=t:u32 -> eax", check = 0x37d2_2910, clobbers = "eflags")]
pub fn tile_flag(ctx: &mut Ctx, t: u32) -> u32 {
    let tile = t & 0xffff;
    let img = ctx.rd16(TILE_IMAGES_PTR.get(ctx).wrapping_add(tile * 2)) as u32;
    if img < 0x2be {
        let flags = TILE_IMAGE_FLAGS_PTR.get(ctx);
        if ctx.rd8(flags.wrapping_add(img)) != 0 {
            return (t & !0xff) | 1;
        }
    }
    let p = TILE_CLASS_PTR.get(ctx);
    let class = ctx.rd8(p.wrapping_add(tile));
    (p & !0xff) | if (1..=0xb).contains(&class) { 1 } else { 0 }
}

/// Guest `0x475402`: `1` when the image of tile `t` is 0x253 or 0x254, else `0`. The low byte
/// keeps the high byte of the image index (`(image & 0xff00) | flag`).
#[port(0x475402, abi = "eax=t:u32 -> eax", check = 0x8394_2fed, clobbers = "eflags")]
pub fn tile_image_flag(ctx: &mut Ctx, t: u32) -> u16 {
    let w = ctx.rd16(TILE_IMAGES_PTR.get(ctx).wrapping_add((t & 0xffff) * 2));
    let flag = matches!(w, 0x253 | 0x254) as u16;
    (w & 0xff00) | flag
}

/// Guest `0x475431`: marks tile `t` with class 0x46 and writes `v` to its aux byte.
#[port(0x475431, abi = "eax=v:u8, edx=t:u16", check = 0x94c8_0d14, clobbers = "edx, eflags")]
pub fn set_class_and_aux(ctx: &mut Ctx, v: u8, t: u16) {
    let t = t as u32;
    let class = TILE_CLASS_PTR.get(ctx);
    ctx.wr8(class.wrapping_add(t), 0x46);
    let aux = TILE_AUX_PTR.get(ctx);
    ctx.wr8(aux.wrapping_add(t), v);
}

/// Guest `0x475710`: if tile `t` has no class, gives it class `v` and clears its aux byte.
#[port(0x475710, abi = "eax=t:u16, edx=v:u8", check = 0x2cbd_f3a2, clobbers = "eax, edx, eflags")]
pub fn claim_tile(ctx: &mut Ctx, t: u16, v: u8) {
    let t = t as u32;
    let class = TILE_CLASS_PTR.get(ctx).wrapping_add(t);
    if ctx.rd8(class) == 0 {
        ctx.wr8(class, v);
        let aux = TILE_AUX_PTR.get(ctx);
        ctx.wr8(aux.wrapping_add(t), 0);
    }
}

/// Guest `0x475736`: the aux byte of tile `t` when its class is 0x42 to 0x44, else `0`. The
/// result keeps the high half of the aux table pointer (`(ptr & 0xffff0000) | byte`).
#[port(0x475736, abi = "eax=t:u16 -> eax", check = 0xd393_c8ca, clobbers = "eflags")]
pub fn aux_for_class(ctx: &mut Ctx, t: u16) -> u32 {
    let t = t as u32;
    let class = ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(t));
    if (0x42..=0x44).contains(&class) {
        let aux = TILE_AUX_PTR.get(ctx);
        (aux & 0xffff_0000) | ctx.rd8(aux.wrapping_add(t)) as u32
    } else {
        0
    }
}

/// Guest `0x47544c`: the index (0-19) of the footprint entry that tile `t` matches (see
/// [`Footprint`]), or `0xffff` for none. Entries with anchor 0 are skipped.
#[port(0x47544c, abi = "eax=t:u16 -> eax", check = 0x3c25_13f3, clobbers = "eflags")]
pub fn find_footprint(ctx: &mut Ctx, t: u16) -> u32 {
    let t = t as u32;
    for i in 0..Footprint::COUNT {
        let anchor = Footprint::at(i).anchor(ctx) as u32;
        if anchor == 0 {
            continue;
        }
        if t == anchor || t == anchor + 1 || t == anchor + 0x100 || t == anchor + 0x101 {
            return i;
        }
    }
    0xffff
}

/// Guest `0x475541`: the value of footprint entry `i`.
#[port(0x475541, abi = "eax=i:u16 -> eax", check = 0x25d5_c44f, clobbers = "eflags")]
pub fn footprint_value(ctx: &mut Ctx, i: u16) -> u16 {
    Footprint::at(i as u32).value(ctx)
}

#[cfg(test)]
mod port_tests;

/// Guest `0x46b315`: resets the per-tile planes of the 256 by 256 map, a tile at a time: its
/// class and flag bytes and the plane at [`PLANE_PTRS`] entry 8 to 11 to 0, the fog maps
/// ([`FOG_MAPS`] entries 0 to 3) and the planes [`PLANE_PTRS`] 0 to 3 to 0x1f, and the aux byte
/// to a random value of 0 to 3 (one RNG draw per tile). Then the 20 anchors of [`Footprint`] are
/// cleared.
#[port(0x46b315, frame = 0xc, abi = "", check = 0xd7cd_62ab, clobbers = "eax, eflags")]
pub fn reset_planes(ctx: &mut Ctx) {
    for tile in 0..0x10000u32 {
        let class = TILE_CLASS_PTR.get(ctx);
        ctx.wr8(class.wrapping_add(tile), 0);
        let aux = (crate::rng::rand(ctx) & 3) as u8;
        let ptr = TILE_AUX_PTR.get(ctx);
        ctx.wr8(ptr.wrapping_add(tile), aux);
        let ptr = TILE_FLAGS_PTR.get(ctx);
        ctx.wr8(ptr.wrapping_add(tile), 0);
        for k in 0..4 {
            let ptr = PLANE_PTRS.get(ctx, 8 + k);
            ctx.wr8(ptr.wrapping_add(tile), 0);
            let ptr = FOG_MAPS.get(ctx, k);
            ctx.wr8(ptr.wrapping_add(tile), 0x1f);
            let ptr = PLANE_PTRS.get(ctx, k);
            ctx.wr8(ptr.wrapping_add(tile), 0x1f);
        }
    }
    for i in 0..Footprint::COUNT {
        Footprint::at(i).set_anchor(ctx, 0);
    }
}

/// Guest `0x42f200`: frees the flood-fill map ([`FILL_MAP_PTR`]), then the tile occupant table
/// ([`TILE_OCCUPANT_PTR`]).
#[port(0x42f200, abi = "", check = 0xf695_0dae, clobbers = "eax, eflags")]
pub fn free_fill_and_occupant(ctx: &mut Ctx) {
    let fill = FILL_MAP_PTR.get(ctx);
    crate::memory::free_locked(ctx, fill);
    let occupant = TILE_OCCUPANT_PTR.get(ctx);
    crate::memory::free_locked(ctx, occupant);
}

/// Guest `0x42f1e1`: allocates the tile occupant table (0x20000 bytes) and the flood-fill map
/// (0x10000 bytes). The counterpart of [`free_fill_and_occupant`].
#[port(0x42f1e1, abi = "", check = 0xbf93_9cf8, clobbers = "eax, eflags")]
pub fn alloc_fill_and_occupant(ctx: &mut Ctx) {
    let occupant = crate::memory::alloc_locked(ctx, 0x20000);
    TILE_OCCUPANT_PTR.set(ctx, occupant);
    let fill = crate::memory::alloc_locked(ctx, 0x10000);
    FILL_MAP_PTR.set(ctx, fill);
}

/// The three block pointers at `0x507d5c`, `0x507d60` and `0x507d64` (not yet named), freed by
/// `0x469ffd`.
const PTRS_507D: [u32; 3] = [0x507d64, 0x507d60, 0x507d5c];

/// Guest `0x469ffd`: frees the blocks behind the pointers at `0x507d64`, `0x507d60` and `0x507d5c`,
/// in that order.
#[port(0x469ffd, abi = "", check = 0xba87_cf7f, clobbers = "eax, eflags")]
pub fn free_507d_ptrs(ctx: &mut Ctx) {
    for addr in PTRS_507D {
        let p = ctx.rd32(addr);
        crate::memory::free_locked(ctx, p);
    }
}

/// Guest `0x46b38f`: allocates the per-tile tables: class (0x10000 bytes), images (0x20000),
/// flags (0x10000), aux (0x10000) and the image flags (0x2be), then four rounds of the three
/// planes ([`PLANE_PTRS`] 8 to 11, the fog maps, [`PLANE_PTRS`] 0 to 3, 0x10000 bytes each) and
/// clears the 20 [`Footprint`] anchors. When the images, aux, class and flags tables were all
/// allocated, the planes are reset ([`reset_planes`]). The original leaves 1 or 0 in AL for
/// that; its caller ignores it.
#[port(0x46b38f, frame = 0x8, abi = "", check = 0x22f6_466b, clobbers = "eax, eflags")]
pub fn alloc_tile_tables(ctx: &mut Ctx) {
    let p = crate::memory::alloc_locked(ctx, 0x10000);
    TILE_CLASS_PTR.set(ctx, p);
    let p = crate::memory::alloc_locked(ctx, 0x20000);
    TILE_IMAGES_PTR.set(ctx, p);
    let p = crate::memory::alloc_locked(ctx, 0x10000);
    TILE_FLAGS_PTR.set(ctx, p);
    let p = crate::memory::alloc_locked(ctx, 0x10000);
    TILE_AUX_PTR.set(ctx, p);
    let p = crate::memory::alloc_locked(ctx, 0x2be);
    TILE_IMAGE_FLAGS_PTR.set(ctx, p);
    for k in 0..4 {
        let p = crate::memory::alloc_locked(ctx, 0x10000);
        PLANE_PTRS.set(ctx, 8 + k, p);
        let p = crate::memory::alloc_locked(ctx, 0x10000);
        FOG_MAPS.set(ctx, k, p);
        let p = crate::memory::alloc_locked(ctx, 0x10000);
        PLANE_PTRS.set(ctx, k, p);
    }
    for i in 0..Footprint::COUNT {
        Footprint::at(i).set_anchor(ctx, 0);
    }
    if TILE_IMAGES_PTR.get(ctx) != 0
        && TILE_AUX_PTR.get(ctx) != 0
        && TILE_CLASS_PTR.get(ctx) != 0
        && TILE_FLAGS_PTR.get(ctx) != 0
    {
        reset_planes(ctx);
    }
}

/// Guest `0x46b45c`: frees the per-tile tables of [`alloc_tile_tables`] that are set: for each
/// of four rounds the planes 0 to 3, the fog map and the plane 8 to 11 of the round, then the
/// image flags, the flags, the images, the class and the aux table.
#[port(0x46b45c, frame = 0x18, abi = "", check = 0x1dc3_952e, clobbers = "eax, eflags")]
pub fn free_tile_tables(ctx: &mut Ctx) {
    for k in 0..4 {
        for p in [PLANE_PTRS.get(ctx, k), FOG_MAPS.get(ctx, k), PLANE_PTRS.get(ctx, 8 + k)] {
            if p != 0 {
                crate::memory::free_locked(ctx, p);
            }
        }
    }
    for p in [TILE_IMAGE_FLAGS_PTR, TILE_FLAGS_PTR, TILE_IMAGES_PTR, TILE_CLASS_PTR, TILE_AUX_PTR] {
        let p = p.get(ctx);
        if p != 0 {
            crate::memory::free_locked(ctx, p);
        }
    }
}

/// Guest `0x477700`: animates the tiles of the view, `VIEW_H` rows of `VIEW_W` tiles from the
/// tile `x + y * 0x100` (a 16-bit index). Per tile image: 0x5d and 0x94 become 0x95 when the
/// next shake-table byte is a multiple of 0x40; 0x95-0x9c step up by one on even ticks, and on
/// reaching 0x9d go back to 0x5d or 0x94 by the parity of the next shake byte; 0x251/0x252 step
/// up by 4 where the aux byte is set; 0x255/0x256 step down by 4; any other tile draws `rand`
/// and, on a multiple of 0x400, marks a tile image 0x8b-0x92 or 0x6d with class 0x1b when its
/// class is 0.
#[port(0x477700, frame = 0x1c, abi = "eax=x:u32, edx=y:u32", check = 0xc3cb_dee2, clobbers = "eax, edx, eflags")]
pub fn animate_view_tiles(ctx: &mut Ctx, x: u32, y: u32) {
    use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
    let next_shake = |ctx: &mut Ctx| {
        let c = SHAKE_INDEX.get(ctx);
        let v = SHAKE_TABLE.get(ctx, c as u32);
        SHAKE_INDEX.set(ctx, c.wrapping_add(1));
        v
    };
    let mut i = x.wrapping_add(y << 8) as u16;
    let mut row = 0u16;
    while row < VIEW_H.get(ctx) {
        let mut col = 0u16;
        while col < VIEW_W.get(ctx) {
            animate_tile(ctx, i, next_shake, crate::sound::crt_rand);
            i = i.wrapping_add(1);
            col += 1;
        }
        i = i.wrapping_add(0x100).wrapping_sub(VIEW_W.get(ctx));
        row += 1;
    }
}

/// Fix C51, in a network game: [`animate_view_tiles`] for the whole map, by chances that are the same on
/// every peer. The original animates what a peer looks at, by the shake table (whose entries its drawing
/// uses up too) and the C library's `rand`, so the images and classes of the tiles soon differ.
pub fn animate_all_tiles(ctx: &mut Ctx) {
    for i in 0..=0xffffu16 {
        let chance = |ctx: &mut Ctx| tile_chance(ctx, i);
        animate_tile(ctx, i, |ctx| chance(ctx) as u8, |ctx| chance(ctx) & 0x7fff);
    }
}

/// A number that looks random, made of the tick and `tile` alone (fix C51).
pub(crate) fn tile_chance(ctx: &Ctx, tile: u16) -> u32 {
    let mut h = crate::layout::TICK_COUNTER.get(ctx).wrapping_mul(0x9e37_79b9) ^ tile as u32;
    for m in [0x85eb_ca6b, 0xc2b2_ae35] {
        h = (h ^ h >> 15).wrapping_mul(m);
    }
    h ^ h >> 16
}

/// One tile of [`animate_view_tiles`], with its two sources of chance: a byte, and 15 bits.
fn animate_tile(ctx: &mut Ctx, i: u16, shake: impl Fn(&mut Ctx) -> u8, rand: impl Fn(&mut Ctx) -> u32) {
    use crate::layout::TICK_COUNTER;
    let images = |ctx: &Ctx, i: u16| TILE_IMAGES_PTR.get(ctx).wrapping_add(i as u32 * 2);
    let p = images(ctx, i);
    let t = ctx.rd16(p);
    if t == 0x5d || t == 0x94 {
        if shake(ctx).is_multiple_of(0x40) {
            ctx.wr16(images(ctx, i), 0x95);
        }
    } else if (0x95..=0x9c).contains(&t) && TICK_COUNTER.get(ctx) & 1 == 0 {
        ctx.wr16(p, t + 1);
        let p = images(ctx, i);
        if ctx.rd16(p) == 0x9d {
            let v = if shake(ctx).is_multiple_of(2) { 0x5d } else { 0x94 };
            ctx.wr16(p, v);
        }
    } else {
        match ctx.rd16(images(ctx, i)) {
            0x251 | 0x252 => {
                if ctx.rd8(TILE_AUX_PTR.get(ctx).wrapping_add(i as u32)) != 0 {
                    let p = images(ctx, i);
                    ctx.wr16(p, ctx.rd16(p).wrapping_add(4));
                }
            }
            0x255 | 0x256 => {
                let p = images(ctx, i);
                ctx.wr16(p, ctx.rd16(p).wrapping_sub(4));
            }
            _ => {
                if rand(ctx) as i32 % 0x400 == 0 {
                    let t = ctx.rd16(images(ctx, i));
                    if (0x8b..0x93).contains(&t) || ctx.rd16(images(ctx, i)) == 0x6d {
                        let c = TILE_CLASS_PTR.get(ctx).wrapping_add(i as u32);
                        if ctx.rd8(c) == 0 {
                            ctx.wr8(c, 0x1b);
                        }
                    }
                }
            }
        }
    }
}
