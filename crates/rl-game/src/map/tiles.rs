//! Tile class, image and flag helpers of the map: small tests on the per-tile planes, the
//! aging of the class markers, the search around a tile and the step in a direction. A tile
//! index is `y << 8 | x`.

use crate::layout::TICK_COUNTER;
use crate::layout::map::*;
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;

fn class(ctx: &Ctx, tile: u16) -> u8 {
    ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32))
}

fn aux(ctx: &Ctx, tile: u16) -> u8 {
    ctx.rd8(TILE_AUX_PTR.get(ctx).wrapping_add(tile as u32))
}

fn set_class(ctx: &mut Ctx, tile: u16, v: u8) {
    let a = TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32);
    ctx.wr8(a, v);
}

fn set_aux(ctx: &mut Ctx, tile: u16, v: u8) {
    let a = TILE_AUX_PTR.get(ctx).wrapping_add(tile as u32);
    ctx.wr8(a, v);
}

fn flags(ctx: &Ctx, tile: u16) -> u8 {
    ctx.rd8(TILE_FLAGS_PTR.get(ctx).wrapping_add(tile as u32))
}

fn image(ctx: &Ctx, tile: u16) -> u16 {
    ctx.rd16(TILE_IMAGES_PTR.get(ctx).wrapping_add(tile as u32 * 2))
}

/// Whether `tile` can take class `want`: its class is `want` (and its aux byte is not 0x1f) or empty.
fn takes_class(ctx: &Ctx, tile: u16, want: u8) -> bool {
    let have = class(ctx, tile);
    if want == have {
        return aux(ctx, tile) != 0x1f;
    }
    have == 0
}

/// Guest `0x475763`: whether a tile can take `class`: when its class is `class` the aux byte
/// must not be 0x1f; an empty tile counts too (the result keeps the tile's bits 8-15 then);
/// any other class does not.
#[port(0x475763, abi = "eax=tile:u32, edx=want:u8 -> eax", check = 0x27b9_cd82, clobbers = "edx, eflags")]
pub fn tile_takes_class(ctx: &mut Ctx, tile: u32, want: u8) -> u32 {
    let t = tile as u16;
    let ok = takes_class(ctx, t, want) as u32;
    if class(ctx, t) == 0 && want != 0 {
        return (t as u32 & 0xff00) | ok;
    }
    ok
}

/// Guest `0x476038`: for tiles of class 0x42..=0x44 the class minus 0x42, else 0xff, in AL. The
/// rest of EAX is the address of the class byte, which the original leaves behind.
#[port(0x476038, abi = "eax=tile:u16 -> eax", check = 0xd393_c8ca, clobbers = "eflags")]
pub fn tile_marker_index_reg(ctx: &mut Ctx, tile: u16) -> u32 {
    let addr = TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32);
    let c = ctx.rd8(addr);
    let al = if (0x42..=0x44).contains(&c) { c - 0x42 } else { 0xff };
    (addr & !0xff) | al as u32
}

/// The marker index of `tile` (see [`tile_marker_index_reg`]), 0xff when it has none.
pub fn tile_marker_index(ctx: &mut Ctx, tile: u16) -> u8 {
    tile_marker_index_reg(ctx, tile) as u8
}

/// Guest `0x47610f`: whether the class of `tile` is 0x42 or 0x36.
#[port(0x47610f, abi = "eax=tile:u16 -> eax", check = 0xd393_c8ca, clobbers = "eflags")]
pub fn tile_is_class_42_or_36(ctx: &mut Ctx, tile: u16) -> u32 {
    matches!(class(ctx, tile), 0x42 | 0x36) as u32
}

/// Guest `0x4761d4`: whether the flag byte of `tile` shares a bit with `mask`.
#[port(0x4761d4, abi = "eax=tile:u32, edx=mask:u8 -> eax", check = 0x0029_799c, clobbers = "eflags")]
pub fn tile_flags_any(ctx: &mut Ctx, tile: u32, mask: u8) -> u32 {
    (flags(ctx, tile as u16) & mask != 0) as u32
}

/// Guest `0x47622e`: sets the bits of `mask` in the flag byte of `tile`.
#[port(0x47622e, abi = "eax=tile:u16, edx=mask:u8", check = 0xee6c_15b9, clobbers = "eax, eflags")]
pub fn tile_flags_set(ctx: &mut Ctx, tile: u16, mask: u8) {
    let a = TILE_FLAGS_PTR.get(ctx).wrapping_add(tile as u32);
    let v = ctx.rd8(a) | mask;
    ctx.wr8(a, v);
}

/// Guest `0x47623e`: clears the bits of `mask` in the flag byte of `tile`.
#[port(0x47623e, abi = "eax=tile:u32, edx=mask:u8", check = 0x0029_799c, clobbers = "eax, edx, eflags")]
pub fn tile_flags_clear(ctx: &mut Ctx, tile: u32, mask: u8) {
    let a = TILE_FLAGS_PTR.get(ctx).wrapping_add(tile & 0xffff);
    let v = ctx.rd8(a) & !mask;
    ctx.wr8(a, v);
}

/// Guest `0x476251`: sets the terrain image of `tile`.
#[port(0x476251, abi = "eax=tile:u32, edx=img:u16", check = 0x40ad_3f44, clobbers = "eax, eflags")]
pub fn tile_set_image(ctx: &mut Ctx, tile: u32, img: u16) {
    let a = TILE_IMAGES_PTR.get(ctx).wrapping_add((tile & 0xffff) * 2);
    ctx.wr16(a, img);
}

/// The result register of the image range tests: 1 in AL when the image of the tile lies in
/// `first` (the rest of EAX is then the caller's `input`) or in `second` (the rest is the image's
/// bits 8-15), else 0 in AL with the image's bits 8-15 above it.
fn image_in_ranges(
    ctx: &Ctx,
    input: u32,
    first: std::ops::RangeInclusive<u16>,
    second: std::ops::RangeInclusive<u16>,
) -> u32 {
    let img = image(ctx, input as u16);
    if first.contains(&img) { (input & !0xff) | 1 } else { (img as u32 & 0xff00) | second.contains(&img) as u32 }
}

/// Guest `0x476263`: whether the image of `tile` is 0x251..=0x252 or 0x255..=0x256.
#[port(0x476263, abi = "eax=tile:u32 -> eax", check = 0x2c9e_d0e7, clobbers = "eflags")]
pub fn tile_image_is_251_or_255(ctx: &mut Ctx, tile: u32) -> u32 {
    image_in_ranges(ctx, tile, 0x251..=0x252, 0x255..=0x256)
}

/// Guest `0x47636a`: whether the image of `tile` is 0x15d..=0x1a4.
#[port(0x47636a, abi = "eax=tile:u32 -> eax", check = 0x2c9e_d0e7, clobbers = "eflags")]
pub fn tile_image_is_15d_to_1a4(ctx: &mut Ctx, tile: u32) -> u32 {
    image_in_ranges(ctx, tile, 0x15d..=0x19c, 0x19d..=0x1a4)
}

/// Guest `0x47653c`: whether the image of `tile` is 0x1dd..=0x25f.
#[port(0x47653c, abi = "eax=tile:u32 -> eax", check = 0x8394_2fed, clobbers = "eflags")]
pub fn tile_image_is_1dd_to_25f(ctx: &mut Ctx, tile: u32) -> u32 {
    let img = image(ctx, tile as u16);
    (img as u32 & 0xff00) | (0x1dd..0x260).contains(&img) as u32
}

/// Guest `0x4762b9`: whether the class of `tile` is 0x1d..=0x34.
#[port(0x4762b9, abi = "eax=tile:u16 -> eax", check = 0xd393_c8ca, clobbers = "eflags")]
pub fn tile_class_is_1d_to_34(ctx: &mut Ctx, tile: u16) -> u32 {
    (0x1d..=0x34).contains(&class(ctx, tile)) as u32
}

/// Guest `0x4766b1`: whether the class of `tile` is 0x42..=0x44.
#[port(0x4766b1, abi = "eax=tile:u16 -> eax", check = 0xd393_c8ca, clobbers = "eflags")]
pub fn tile_class_is_42_to_44(ctx: &mut Ctx, tile: u16) -> u32 {
    (0x42..=0x44).contains(&class(ctx, tile)) as u32
}

/// Guest `0x4762de`: whether `tile` has class 0x46 and the aux byte `want`; the result keeps
/// the tile's bits 8-15 above AL.
#[port(0x4762de, abi = "eax=tile:u32, edx=want:u8 -> eax", check = 0x7aac_cc68, clobbers = "edx, eflags")]
pub fn tile_class_46_with_aux(ctx: &mut Ctx, tile: u32, want: u8) -> u32 {
    let t = tile as u16;
    (t as u32 & 0xff00) | (class(ctx, t) == 0x46 && aux(ctx, t) == want) as u32
}

/// Guest `0x4765f4`: a value for `tile`: 0x1e for the classes 0x1d..=0x34 and for images from
/// 0x2be on, else the [`TERRAIN_IMAGE_VALUE`] byte of its image. The rest of EAX is the
/// caller's `tile` for 0x1e after the class test and the image's bits 8-15 otherwise.
#[port(0x4765f4, abi = "eax=tile:u32 -> eax", check = 0x8058_0427, clobbers = "eflags")]
pub fn tile_terrain_value(ctx: &mut Ctx, tile: u32) -> u32 {
    let t = tile as u16;
    if (0x1d..=0x34).contains(&class(ctx, t)) {
        return (tile & !0xff) | 0x1e;
    }
    let img = image(ctx, t);
    if img >= 0x2be {
        return (img as u32 & !0xff) | 0x1e;
    }
    (img as u32 & 0xff00) | TERRAIN_IMAGE_VALUE.get(ctx, img as u32) as u32
}

/// Guest `0x476662`: counts the aux byte of `tile` down (when not 0), returning the class minus
/// 0x42 in AL (0 when the byte was 0); when it reaches 0 the class is cleared. The rest of
/// EAX is the tile's bits 8-15.
#[port(0x476662, abi = "eax=tile:u32 -> eax", check = 0x0c44_407f, clobbers = "eflags")]
pub fn tile_marker_count_down(ctx: &mut Ctx, tile: u32) -> u32 {
    let t = tile as u16;
    let mut al = 0u8;
    let n = aux(ctx, t);
    if n != 0 {
        set_aux(ctx, t, n.wrapping_sub(1));
        al = class(ctx, t).wrapping_sub(0x42);
    }
    if aux(ctx, t) == 0 {
        set_class(ctx, t, 0);
    }
    (t as u32 & 0xff00) | al as u32
}

/// Guest `0x4766d6`: whether bit 0x10 of byte `tile` in plane `plane` ([`PLANE_PTRS`]) is clear;
/// the result keeps the tile's bits 8-15 above AL.
#[port(0x4766d6, abi = "eax=tile:u32, edx=plane:u8 -> eax", check = 0x7945_8eed, clobbers = "edx, eflags")]
pub fn plane_bit10_clear(ctx: &mut Ctx, tile: u32, plane: u8) -> u32 {
    plane_test(ctx, PLANE_PTRS.get(ctx, plane as u32), tile, 0x10)
}

/// Guest `0x4766f0`: whether the low five bits of byte `tile` in plane `plane` ([`PLANE_PTRS`])
/// are all clear.
#[port(0x4766f0, abi = "eax=tile:u32, edx=plane:u8 -> eax", check = 0x7945_8eed, clobbers = "edx, eflags")]
pub fn plane_low5_clear(ctx: &mut Ctx, tile: u32, plane: u8) -> u32 {
    plane_test(ctx, PLANE_PTRS.get(ctx, plane as u32), tile, 0x1f)
}

/// Guest `0x47693a`: like [`plane_bit10_clear`] on the fog map of clan `clan`: whether the tile
/// is revealed.
#[port(0x47693a, abi = "eax=tile:u32, edx=clan:u8 -> eax", check = 0x7945_8eed, clobbers = "edx, eflags")]
pub fn fog_revealed(ctx: &mut Ctx, tile: u32, clan: u8) -> u32 {
    plane_test(ctx, FOG_MAPS.get(ctx, clan as u32), tile, 0x10)
}

/// Guest `0x476951`: like [`plane_low5_clear`] on the fog map of clan `clan`.
#[port(0x476951, abi = "eax=tile:u32, edx=clan:u8 -> eax", check = 0x7945_8eed, clobbers = "edx, eflags")]
pub fn fog_low5_clear(ctx: &mut Ctx, tile: u32, clan: u8) -> u32 {
    plane_test(ctx, FOG_MAPS.get(ctx, clan as u32), tile, 0x1f)
}

fn plane_test(ctx: &Ctx, plane: u32, tile: u32, mask: u8) -> u32 {
    let t = tile & 0xffff;
    (t & 0xff00) | (ctx.rd8(plane.wrapping_add(t)) & mask == 0) as u32
}

/// Guest `0x477042`: the direction code (1, 3, 5, 7, 9, 0xb, 0xd, 0xf, 0 for none) from tile
/// `from` to tile `to`, by the signs of the x and y differences. The rest of EAX is the y
/// difference.
#[port(0x477042, abi = "eax=from:u32, edx=to:u32 -> eax", check = 0xbf29_cab0, clobbers = "edx, eflags")]
pub fn direction_reg(_ctx: &mut Ctx, from: u32, to: u32) -> u32 {
    let (a, b) = (from as u16 as i32, to as u16 as i32);
    let dx = b % 0x100 - a % 0x100;
    let dy = b / 0x100 - a / 0x100;
    let code = match (dx.signum(), dy.signum()) {
        (1, -1) => 7,
        (1, 0) => 9,
        (1, _) => 0xb,
        (-1, -1) => 3,
        (-1, 0) => 1,
        (-1, _) => 0xf,
        (_, -1) => 5,
        (_, 1) => 0xd,
        _ => 0,
    };
    ((dy as u32) & !0xff) | code
}

/// The direction code from `from` to `to` (see [`direction_reg`]).
pub fn direction(ctx: &mut Ctx, from: u16, to: u16) -> u8 {
    direction_reg(ctx, from as u32, to as u32) as u8
}

/// Guest `0x4770ee`: the tile one step from `tile` in direction `dir` (1, 3, 5, 7, 9, 0xb, 0xd,
/// 0xf: left, up-left, up, up-right, right, down-right, down, down-left), or 0xffff when the
/// step leaves the map. Other directions return `tile` unchanged. The arithmetic is on the full
/// 32 bits of `tile`.
#[port(0x4770ee, abi = "eax=tile:u32, edx=dir:u8 -> eax", check = 0x6910_6ea0, clobbers = "edx, eflags")]
pub fn step(ctx: &mut Ctx, tile: u32, dir: u8) -> u32 {
    let t = tile & 0xffff;
    let (x, y) = (t % 0x100, t / 0x100);
    // The map size is read only by the directions that need it, as in the original.
    let last_x = |ctx: &Ctx| (MAP_WIDTH.get(ctx) as u32).wrapping_sub(1);
    let last_y = |ctx: &Ctx| (MAP_HEIGHT.get(ctx) as u32).wrapping_sub(1);
    let off = 0xffff;
    match dir {
        1 if x == 0 => off,
        1 => tile.wrapping_sub(1),
        3 if x == 0 || y == 0 => off,
        3 => tile.wrapping_sub(0x101),
        5 if y == 0 => off,
        5 => tile.wrapping_sub(0x100),
        7 if y == 0 || x == last_x(ctx) => off,
        7 => tile.wrapping_sub(0xff),
        9 if x == last_x(ctx) => off,
        9 => tile.wrapping_add(1),
        0xb if x == last_x(ctx) || y == last_y(ctx) => off,
        0xb => tile.wrapping_add(0x101),
        0xd if y == last_y(ctx) => off,
        0xd => (tile & !0xff00) | (((tile >> 8).wrapping_add(1) & 0xff) << 8),
        0xf if x == 0 || y == last_y(ctx) => off,
        0xf => tile.wrapping_add(0xff),
        _ => tile,
    }
}

/// The aging of one tile's class marker (the body of the loops of `0x4772ec` and `0x4774fa`).
/// Marker classes count their aux byte up and are cleared or replaced when it reaches a limit:
/// 1..=0xb advance (`& 3`) on a random fraction of every fourth tick, 0x17..=0x1a (`& 0xf`) every
/// second tick, 0x1b and 0x37 are cleared at 0x10, 0x38..=0x3d at 0x40 (replaced by the class
/// minus one unless 0x38 or 0x3b), 0x3e..=0x41 at 0x20. `alike`: with a chance that is the same on every
/// peer of a network game (fix C51), not the next of the shake table.
fn age_tile(ctx: &mut Ctx, t: u16, alike: bool) {
    let c = class(ctx, t);
    if c == 0 {
        return;
    }
    // The tick counter is read only by the classes that use it.
    let tick = |ctx: &Ctx| ctx.rd8(TICK_COUNTER.addr);
    let bump = |ctx: &mut Ctx| {
        let v = aux(ctx, t).wrapping_add(1);
        set_aux(ctx, t, v);
    };
    match c {
        1..=0xb => {
            if tick(ctx) & 3 == 0 {
                let chance = if alike {
                    super::tile_chance(ctx, t) as u8
                } else {
                    let i = SHAKE_INDEX.get(ctx);
                    SHAKE_INDEX.set(ctx, i.wrapping_add(1));
                    SHAKE_TABLE.get(ctx, i as u32)
                };
                if chance & 3 == 0 {
                    let v = aux(ctx, t).wrapping_add(1) & 3;
                    set_aux(ctx, t, v);
                }
            }
        }
        0x17..=0x1a => {
            if tick(ctx) & 1 == 0 {
                let v = aux(ctx, t).wrapping_add(1) & 0xf;
                set_aux(ctx, t, v);
            }
        }
        0x1b | 0x37 => {
            if tick(ctx) & 1 == 0 {
                bump(ctx);
            }
            if aux(ctx, t) == 0x10 {
                set_class(ctx, t, 0);
                set_aux(ctx, t, 0);
            }
        }
        0x38..=0x3d => {
            if tick(ctx) & 1 == 0 {
                bump(ctx);
            }
            if aux(ctx, t) == 0x40 {
                set_class(ctx, t, 0);
                set_aux(ctx, t, 0);
                if c != 0x3b && c != 0x38 {
                    set_class(ctx, t, c - 1);
                }
            }
        }
        0x3e..=0x41 => {
            bump(ctx);
            if aux(ctx, t) == 0x20 {
                set_class(ctx, t, 0);
                set_aux(ctx, t, 0);
            }
        }
        _ => {}
    }
}

/// Guest `0x4772ec`: ages the class markers of the tiles of the view rectangle with its
/// top-left tile at (`x`, `y`) and the size [`VIEW_W`] by [`VIEW_H`], row by row (see
/// [`age_tile`]).
#[port(0x4772ec, abi = "eax=x:u32, edx=y:u32", check = 0xc3cb_dee2, clobbers = "eax, edx, eflags")]
pub fn age_view_tiles(ctx: &mut Ctx, x: u32, y: u32) {
    let mut tile = x.wrapping_add(y << 8);
    for _ in 0..VIEW_H.get(ctx) {
        for _ in 0..VIEW_W.get(ctx) {
            age_tile(ctx, tile as u16, false);
            tile = tile.wrapping_add(1);
        }
        tile = tile.wrapping_add(0x100).wrapping_sub(VIEW_W.get(ctx) as u32);
    }
}

/// Guest `0x4774fa`: ages the class markers of all 65536 tiles (see [`age_tile`]). Only a network
/// game does.
#[port(0x4774fa, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn age_all_tiles(ctx: &mut Ctx) {
    let alike = ctx.rules().has(Fix::C51);
    for t in 0..=0xffffu16 {
        age_tile(ctx, t, alike);
    }
}

fn sext16(v: i32) -> i32 {
    v as i16 as i32
}

/// Guest `0x47790d`: searches the square rings of radius 1 up to `radius` around tile `pos` for
/// a tile whose class lies in `lo..=hi`, and returns the tile (the full 32-bit `pos` is the
/// reference of the offsets, so a `pos` above 0xffff yields a matching high part) or 0xffff.
/// The tile itself is tested first. Within a ring the left column, the right column, then the
/// top and bottom rows (without the corners) are tested for each offset from `-r` to `r`.
#[port(
    0x47790d,
    abi = "eax=pos:u32, edx=radius:u16, ebx=lo:u8, ecx=hi:u8 -> eax",
    check = 0xaa74_1e01,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn find_class_near(ctx: &mut Ctx, pos: u32, radius: u16, lo: u8, hi: u8) -> u32 {
    let p = pos & 0xffff;
    let (x, y) = ((p % 0x100) as i32, (p / 0x100) as i32);
    let cls = TILE_CLASS_PTR.get(ctx);
    let hit = |ctx: &Ctx, off: i32| {
        let c = ctx.rd8(cls.wrapping_add(off as u32));
        lo <= c && c <= hi
    };
    if hit(ctx, p as i32) {
        return pos;
    }
    let mut r: i32 = 1;
    while sext16(r) <= radius as i32 {
        let rr = sext16(r);
        let mut n: i32 = -r;
        while sext16(n) <= rr {
            let k = sext16(n);
            let row = k << 8;
            if x - rr >= 0 && y + k >= 0 && y + k < MAP_HEIGHT.get(ctx) as i32 && hit(ctx, (p as i32 + row) - rr) {
                return ((n << 8) as u32).wrapping_add(pos).wrapping_sub(r as u32);
            }
            if x + rr < MAP_WIDTH.get(ctx) as i32
                && y + k >= 0
                && y + k < MAP_HEIGHT.get(ctx) as i32
                && hit(ctx, p as i32 + row + rr)
            {
                return ((n << 8) as u32).wrapping_add(pos).wrapping_add(r as u32);
            }
            if k != -rr && (n as u16) != (r as u16) {
                if y - rr >= 0 && x + k >= 0 && x + k < MAP_WIDTH.get(ctx) as i32 && hit(ctx, p as i32 + k - (rr << 8))
                {
                    return (n as u32).wrapping_add(pos).wrapping_sub((r as u32) << 8);
                }
                if y + rr < MAP_HEIGHT.get(ctx) as i32
                    && x + k >= 0
                    && x + k < MAP_WIDTH.get(ctx) as i32
                    && hit(ctx, p as i32 + k + (rr << 8))
                {
                    return (n as u32).wrapping_add(pos).wrapping_add((r as u32) << 8);
                }
            }
            n += 1;
        }
        r += 1;
    }
    0xffff
}

/// Guest `0x4781cc`: [`find_class_near`] for the classes 0x1e..=0x35 (the tail jumps into the
/// retired fragment `0x477ea5`, which calls it).
#[port(
    0x4781cc,
    frame = 0x8,
    abi = "eax=pos:u32, edx=radius:u32 -> eax",
    check = 0x99fe_4034,
    clobbers = "edx, eflags"
)]
pub fn find_class_1e_near(ctx: &mut Ctx, pos: u32, radius: u32) -> u32 {
    find_class_near(ctx, pos & 0xffff, radius as u16, 0x1e, 0x35)
}

/// Guest `0x4781e8`: for a tile of class 0x1d..=0x34, clears the class when it is below 0x33 and
/// lowers it by 10 otherwise.
#[port(0x4781e8, abi = "eax=tile:u16", check = 0xcada_eef6, clobbers = "eax, eflags")]
pub fn tile_class_wear(ctx: &mut Ctx, tile: u16) {
    let c = class(ctx, tile);
    if (0x1d..=0x34).contains(&c) {
        set_class(ctx, tile, if c < 0x33 { 0 } else { c - 10 });
    }
}

/// Whether the image of `tile` is 0x9d..=0xdc or 0x84..=0x86.
fn image_is_open_ground(ctx: &Ctx, tile: u16) -> bool {
    let img = image(ctx, tile);
    (0x9d..0xdd).contains(&img) || (0x84..0x87).contains(&img)
}

/// Guest `0x478319`: tries the tiles left, right, above and below `tile`, in that order, and
/// puts a new class marker on the first one that is empty, has bit 0 of its flags clear and a
/// ground image (see [`image_is_open_ground`]): class 0x1d or 0x29 by the parity of a random
/// number.
#[port(0x478319, frame = 0x10, abi = "eax=tile:u32", check = 0x6289_7a26, clobbers = "eax, eflags")]
pub fn spawn_marker_next_to(ctx: &mut Ctx, tile: u32) {
    for (i, delta) in [0xffff_ffffu32, 1, 0xffff_ff00, 0x100].into_iter().enumerate() {
        let n = tile.wrapping_add(delta) as u16;
        let c = class(ctx, n);
        if (0x1d..=0x34).contains(&c) || !image_is_open_ground(ctx, n) {
            continue;
        }
        // The first neighbour reads the flags only for an empty tile, the others always.
        let flag_clear = (i == 0 && c != 0) || flags(ctx, n) & 1 == 0;
        if c == 0 && flag_clear {
            let r = crate::rng::rand(ctx);
            set_class(ctx, n, if r & 1 == 0 { 0x1d } else { 0x29 });
            return;
        }
    }
}

/// Guest `0x4757af`: finds a tile that can take class `want` (see [`tile_takes_class`]): `tile`
/// itself, else one random usable tile of the first of the rings of radius 1 to 5 around it that
/// has one, or 0xffff. Per ring one random number picks the n-th usable candidate, counted from
/// 1 over the offsets `-r..=r` (left column, right column, then top and bottom rows without the
/// corners); a ring with fewer candidates than the number fails. The rings are limited to the
/// 256 by 256 grid, not to the map size.
#[port(0x4757af, abi = "eax=tile:u32, edx=want:u8 -> eax", check = 0xa7cb_b2ce, clobbers = "edx, eflags")]
pub fn find_tile_for_class(ctx: &mut Ctx, tile: u32, want: u8) -> u32 {
    if takes_class(ctx, tile as u16, want) {
        return tile;
    }
    let p = tile & 0xffff;
    let (x, y) = ((p % 0x100) as i32, (p / 0x100) as i32);
    let grid = 0..0x100;
    for r in 1i32..6 {
        let target = crate::rng::rand(ctx) % (r as u32 * 8);
        let mut count = 0u16;
        let mut pick = |ctx: &Ctx, off: i32| {
            if !takes_class(ctx, (p as i32 + off) as u16, want) {
                return false;
            }
            count = count.wrapping_add(1);
            count == target as u16
        };
        for k in -r..=r {
            if x - r >= 0 && grid.contains(&(y + k)) && pick(ctx, (k << 8) - r) {
                return tile.wrapping_add(((k << 8) - r) as u32);
            }
            if x + r < 0x100 && grid.contains(&(y + k)) && pick(ctx, (k << 8) + r) {
                return tile.wrapping_add(((k << 8) + r) as u32);
            }
            if k == -r || k == r {
                continue;
            }
            if y - r >= 0 && grid.contains(&(x + k)) && pick(ctx, k - (r << 8)) {
                return tile.wrapping_add((k - (r << 8)) as u32);
            }
            if y + r < 0x100 && grid.contains(&(x + k)) && pick(ctx, k + (r << 8)) {
                return tile.wrapping_add((k + (r << 8)) as u32);
            }
        }
    }
    0xffff
}

/// Guest `0x489147`: a random tile of class 0x1c, column by column from the left (0xffff when
/// there is none; the game RNG is drawn only when there is one). The original keeps up to 200
/// tiles in a stack array whose 201st slot is its own column limit: the 200th tile found
/// overwrites the limit, which the column step then increments, so a full array can pick that
/// tile + 1.
#[port(0x489147, frame = 0x338, abi = "-> eax", check = 0x091a_85fd, clobbers = "eflags")]
pub fn random_class_1c_tile(ctx: &mut Ctx) -> u32 {
    // Slots 0..200 of the array and slot 200 as the limit.
    let mut slots = [0u32; 201];
    slots[200] = 0x1_0000;
    let mut last: i32 = -1;
    let mut col: u32 = 0;
    while col < 0x100 && last < 200 {
        let limit = slots[200];
        let mut k = last.wrapping_shl(2);
        let mut t = col;
        while t < limit && k < 0x320 {
            if ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(t)) == 0x1c {
                last += 1;
                slots[((k + 4) / 4) as usize] = t;
                k += 4;
            }
            t = t.wrapping_add(0x100);
        }
        slots[200] = slots[200].wrapping_add(1);
        col += 1;
    }
    if last == -1 {
        return 0xffff;
    }
    let n = (last + 1) as u32;
    let r = crate::rng::rand_with_flags(ctx).0;
    slots[(r % n) as usize]
}

/// Guest `0x475bfe`: like [`find_tile_for_class`] but the tile must also be one unit `slot` may
/// enter ([`crate::units::orders::tile_free_reg`], flag 1), and the search is by rings of radius 1
/// to 5, left and right columns first then the top and bottom rows (corners left out), each side
/// only when on the 256 by 256 grid. The first hit is returned; none gives 0xffff. Each ring
/// draws one random number that is not used. The column hits return a dword of the original's
/// frame whose upper word it never sets: the port reads the same guest stack words.
#[port(
    0x475bfe,
    abi = "eax=tile:u32, edx=want:u8, ebx=slot:u16 -> eax",
    check = 0x9ca9_6399,
    clobbers = "edx, ebx, eflags"
)]
pub fn find_free_tile_for_class(ctx: &mut Ctx, tile: u32, want: u8, slot: u16) -> u32 {
    let usable = |ctx: &mut Ctx, t: u16| {
        takes_class(ctx, t, want) && crate::units::orders::tile_free_reg(ctx, slot, t as u32, 1, 0) & 0xff != 0
    };
    if usable(ctx, tile as u16) {
        return tile;
    }
    let p = (tile & 0xffff) as i32;
    let (x, y) = (p % 0x100, p / 0x100);
    let on_map = |v: i32| (0..0x100).contains(&v);
    // The upper words of the two frame dwords the column hits return (unset by the original).
    let frame_hi = |ctx: &Ctx, off: u32| (ctx.rd16(ctx.sp().wrapping_sub(off)) as u32) << 16;
    for d in 1..6i32 {
        crate::rng::rand(ctx);
        let du = d as u32;
        let mut left = tile.wrapping_sub(du.wrapping_mul(0x101)) as u16;
        let mut right = tile.wrapping_sub(du << 8).wrapping_add(du) as u16;
        let above = tile.wrapping_sub(du << 8);
        let below = tile.wrapping_add(du << 8);
        for s in -d..=d {
            if x - d >= 0 && on_map(y + s) && usable(ctx, left) {
                return frame_hi(ctx, 0x16) | left as u32;
            }
            if x + d < 0x100 && on_map(y + s) && usable(ctx, right) {
                return frame_hi(ctx, 0x22) | right as u32;
            }
            if s != -d && s != d {
                let t = above.wrapping_add(s as u32);
                if y - d >= 0 && on_map(x + s) && usable(ctx, t as u16) {
                    return t;
                }
                let t = below.wrapping_add(s as u32);
                if y + d < 0x100 && on_map(x + s) && usable(ctx, t as u16) {
                    return t;
                }
            }
            left = left.wrapping_add(0x100);
            right = right.wrapping_add(0x100);
        }
    }
    0xffff
}

/// Guest `0x47605d`: puts a marker of class `kind + 0x42` on `tile`. A tile of another class that
/// is not empty is left alone; an empty one takes the class with aux 1; one of the class has its
/// aux byte raised, and past 0x1f it is lowered again and the marker moves to the tile
/// [`find_tile_for_class`] finds, where the same is tried. When that finds none it answers
/// 0xffff, which the original takes for a tile, the last of the 256 by 256: the marker goes there
/// (or is lost when it is of another class), and once that corner is full too the search never
/// ends. With fix C26 ([`add_heap`]) the marker goes to the nearest tile of the map
/// that takes it, and is lost only when the whole map has none.
#[port(0x47605d, abi = "eax=tile:u16, edx=kind:u8", check = 0xfd9e_2091, clobbers = "eax, edx, eflags")]
pub fn add_marker(ctx: &mut Ctx, tile: u16, kind: u8) {
    if ctx.rules().has(Fix::C26) {
        return add_heap(ctx, tile, kind, 1);
    }
    let want = kind.wrapping_add(0x42);
    let mut tile = tile;
    loop {
        let have = class(ctx, tile);
        if want != have && have != 0 {
            return;
        }
        if have == 0 {
            set_aux(ctx, tile, 1);
            set_class(ctx, tile, want);
            return;
        }
        let a = aux(ctx, tile).wrapping_add(1);
        set_aux(ctx, tile, a);
        if a <= 0x1f {
            return;
        }
        set_aux(ctx, tile, a - 1);
        tile = find_tile_for_class(ctx, tile as u32, want) as u16;
    }
}

/// Whether [`add_marker`] can put a marker of class `want` on `tile`. Unlike [`takes_class`] it
/// refuses a byte above 0x1f too (a footprint's counter may raise a full tile's), on which the
/// original's loop goes round for ever when no other tile near by has room.
fn has_room(ctx: &Ctx, tile: u16, want: u8) -> bool {
    let have = class(ctx, tile);
    have == 0 || have == want && aux(ctx, tile) < 0x1f
}

/// Fix C26: puts `count` markers of `kind` on `tile` or, once it is full, near it
/// ([`tile_with_room`]). A tile found far off is filled before the next is looked for, from its
/// ring on (the nearer ones are full): the search may cross the whole map, and a heap may have
/// thousands of pieces.
pub(crate) fn add_heap(ctx: &mut Ctx, tile: u16, kind: u8, count: u16) {
    let want = kind.wrapping_add(0x42);
    let mut far: Option<(i32, u16)> = None;
    for _ in 0..count {
        let have = class(ctx, tile);
        if have != 0 && have != want {
            return;
        }
        let to = match far {
            Some((_, t)) if has_room(ctx, t, want) => t,
            None if has_room(ctx, tile, want) => tile,
            _ => {
                let near = if far.is_none() { near_room(ctx, tile, want) } else { None };
                match near {
                    Some(t) => t,
                    None => {
                        far = nearest_room(ctx, tile, want, far.map_or(0, |f| f.0));
                        let Some((_, t)) = far else { return };
                        t
                    }
                }
            }
        };
        let n = if class(ctx, to) == 0 { 1 } else { aux(ctx, to) + 1 };
        set_aux(ctx, to, n);
        set_class(ctx, to, want);
    }
}

/// Whether the map has a column `x` and a row `y`.
fn on_map(ctx: &Ctx, x: i32, y: i32) -> bool {
    (0..MAP_WIDTH.get(ctx) as i32).contains(&x) && (0..MAP_HEIGHT.get(ctx) as i32).contains(&y)
}

/// A tile of the map with room for a marker of class `want`: the one [`find_tile_for_class`]
/// finds, else (that draws at random and may miss, and looks 5 tiles far, over the map's edge too)
/// the [`nearest_room`]. None when the map has none.
pub(crate) fn tile_with_room(ctx: &mut Ctx, tile: u16, want: u8) -> Option<u16> {
    near_room(ctx, tile, want).or_else(|| nearest_room(ctx, tile, want, 0).map(|f| f.1))
}

/// The tile [`find_tile_for_class`] finds, when it is one of the map and has room.
fn near_room(ctx: &mut Ctx, tile: u16, want: u8) -> Option<u16> {
    let found = find_tile_for_class(ctx, tile as u32, want) as u16;
    // 0xffff is "none"; on a map of the full size it may be the last tile too, which the rings reach.
    (found != 0xffff && on_map(ctx, (found & 0xff) as i32, (found >> 8) as i32) && has_room(ctx, found, want))
        .then_some(found)
}

/// The closest tile with room of the nearest ring around `tile`, from ring `first` on, that has
/// any; and which ring.
fn nearest_room(ctx: &Ctx, tile: u16, want: u8, first: i32) -> Option<(i32, u16)> {
    let (x, y) = ((tile & 0xff) as i32, (tile >> 8) as i32);
    (first..0x100).find_map(|r: i32| {
        (-r..=r)
            .flat_map(|k| [(k, -r), (k, r), (-r, k), (r, k)])
            .filter(|&(dx, dy)| on_map(ctx, x + dx, y + dy))
            .map(|(dx, dy)| (dx * dx + dy * dy, ((y + dy) << 8 | (x + dx)) as u16))
            .filter(|&(_, t)| has_room(ctx, t, want))
            .min()
            .map(|(_, t)| (r, t))
    })
}
