//! A unit's tiles on the map (P3-022): marking and unmarking the tiles it stands on, and the
//! searches for a free tile next to it, in rings around it, or for a unit of a clan near a tile.
//! Roles are inferred from the code and the callers.

use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_OCCUPANT_PTR};
use crate::layout::units::unit;
use crate::map::regions::{SavedOccupant, set_occupant};
use crate::map::tiles;
use crate::misc::util::dist_sq;
use crate::port::{Ctx, Mem, port};
use crate::units::orders::tile_free_reg;

/// How a unit type covers the map in [`occupy`] and [`vacate`]: one tile with an occupant word,
/// four tiles (`tile`, `tile - 1`, `tile - 0x101`, `tile - 0x100`) with one each, the same four
/// tiles with flag 2 only, or `tile` with flag 2 only. Types above 0x19 do nothing.
enum Cover {
    One,
    Four,
    FourFlag2,
    OneFlag2,
    None,
}

/// The [`Cover`] of unit type `kind` (the jump tables at `0x442c4c` and `0x442e44`).
fn cover(kind: u8) -> Cover {
    match kind {
        0x0..=0x2 | 0x4..=0xa | 0x12..=0x18 => Cover::One,
        0x3 | 0xb..=0xf | 0x19 => Cover::Four,
        0x10 => Cover::FourFlag2,
        0x11 => Cover::OneFlag2,
        _ => Cover::None,
    }
}

/// The four tiles of a large unit whose bottom-right tile is `tile`.
fn four_tiles(tile: u32) -> [u16; 4] {
    [tile as u16, tile.wrapping_sub(1) as u16, tile.wrapping_sub(0x101) as u16, tile.wrapping_sub(0x100) as u16]
}

/// The caller's registers [`occupy`] and [`vacate`] save on entry, in push order.
struct Saved {
    ebx: u32,
    ecx: u32,
    esi: u32,
    edi: u32,
    ebp: u32,
}

/// Rewrites the stack words below the return address that the original [`occupy`] and
/// [`vacate`] leave behind (later code reads some of them as uninitialised locals): the saved
/// registers, the local dword (the third tile of a four-tile cover), and the last stack argument
/// or return address of its calls at `[sp-0x1c]` and `[sp-0x20]`. `ret_occ` and `ret_flag2` are
/// the return addresses of its last occupant and last flag call (the code differs by function).
fn leave_residue(ctx: &mut Ctx, saved: &Saved, cover: &Cover, tile: u32, ret_occ: u32, ret_flag2: u32) {
    let s = ctx.sp();
    for (i, r) in [saved.ebx, saved.ecx, saved.esi, saved.edi, saved.ebp].into_iter().enumerate() {
        ctx.wr32(s.wrapping_sub(4 * (i as u32 + 1)), r);
    }
    match cover {
        Cover::One => {
            ctx.wr32(s.wrapping_sub(0x1c), 0);
            ctx.wr32(s.wrapping_sub(0x20), ret_occ);
        }
        Cover::Four => {
            ctx.wr32(s.wrapping_sub(0x18), tile.wrapping_sub(0x101) & 0xffff);
            ctx.wr32(s.wrapping_sub(0x1c), 3);
            ctx.wr32(s.wrapping_sub(0x20), ret_occ);
        }
        Cover::FourFlag2 | Cover::OneFlag2 => ctx.wr32(s.wrapping_sub(0x1c), ret_flag2),
        Cover::None => {}
    }
}

/// Guest `0x442cb4`: marks unit `slot` on the map at `tile` by its type ([`cover`]): flag 1 and
/// the unit as occupant on each covered tile ([`set_occupant`] in mode 2, the old word saved in
/// the unit's slots at +0xfa), or flag 2 alone for types 0x10 and 0x11. Leaves the original's
/// stack residue ([`leave_residue`]), which needs the caller's saved registers as inputs.
#[port(
    0x442cb4,
    frame = 0x18,
    abi = "eax=slot:u32, edx=tile:u32, ebx=ebx:u32, ecx=ecx:u32, esi=esi:u32, edi=edi:u32, ebp=ebp:u32",
    check = 0xc7cb_e52e,
    clobbers = "eax, edx, eflags"
)]
#[allow(clippy::too_many_arguments)]
pub fn occupy(ctx: &mut Ctx, slot: u32, tile: u32, ebx: u32, ecx: u32, esi: u32, edi: u32, ebp: u32) {
    let u = unit(ctx, slot & 0xffff);
    let id = slot & 0xffff;
    let c = cover(u.kind(ctx));
    match c {
        Cover::One => {
            tiles::tile_flags_set(ctx, tile as u16, 1);
            set_occupant(ctx, tile as u16, id, 2, SavedOccupant::Unit(u, 0), 0);
        }
        Cover::Four => {
            for (part, t) in four_tiles(tile).into_iter().enumerate() {
                tiles::tile_flags_set(ctx, t, 1);
                set_occupant(ctx, t, id, 2, SavedOccupant::Unit(u, part as u32), part as u8);
            }
        }
        Cover::FourFlag2 => {
            for t in four_tiles(tile) {
                tiles::tile_flags_set(ctx, t, 2);
            }
        }
        Cover::OneFlag2 => tiles::tile_flags_set(ctx, tile as u16, 2),
        Cover::None => {}
    }
    leave_residue(ctx, &Saved { ebx, ecx, esi, edi, ebp }, &c, tile, 0x442d1f, 0x442d36);
}

/// Guest `0x442eac`: the reverse of [`occupy`]: clears the flags of the tiles unit `slot` covers
/// at `tile` and takes it off them as occupant ([`set_occupant`] in mode 0, restoring the saved
/// words). Leaves the original's stack residue like [`occupy`].
#[port(
    0x442eac,
    frame = 0x18,
    abi = "eax=slot:u32, edx=tile:u32, ebx=ebx:u32, ecx=ecx:u32, esi=esi:u32, edi=edi:u32, ebp=ebp:u32",
    check = 0xc7cb_e52e,
    clobbers = "eax, edx, eflags"
)]
#[allow(clippy::too_many_arguments)]
pub fn vacate(ctx: &mut Ctx, slot: u32, tile: u32, ebx: u32, ecx: u32, esi: u32, edi: u32, ebp: u32) {
    let u = unit(ctx, slot & 0xffff);
    let id = slot & 0xffff;
    let c = cover(u.kind(ctx));
    match c {
        Cover::One => {
            tiles::tile_flags_clear(ctx, tile & 0xffff, 1);
            set_occupant(ctx, tile as u16, id, 0, SavedOccupant::Unit(u, 0), 0);
        }
        Cover::Four => {
            for (part, t) in four_tiles(tile).into_iter().enumerate() {
                tiles::tile_flags_clear(ctx, t as u32, 1);
                set_occupant(ctx, t, id, 0, SavedOccupant::Unit(u, part as u32), part as u8);
            }
        }
        Cover::FourFlag2 => {
            for t in four_tiles(tile) {
                tiles::tile_flags_clear(ctx, t as u32, 2);
            }
        }
        Cover::OneFlag2 => tiles::tile_flags_clear(ctx, tile & 0xffff, 2),
        Cover::None => {}
    }
    leave_residue(ctx, &Saved { ebx, ecx, esi, edi, ebp }, &c, tile, 0x442f16, 0x442f2a);
}

/// The eight tiles around `tile` (the 3x3 block from one up and left, skipping the middle; the
/// corner is not moved off the map edge), row by row: the first inside the map that unit `slot`
/// may enter ([`tile_free_reg`] with `mask`), `y << 8 | x`, else `0xffff`.
fn free_neighbour(ctx: &mut Ctx, slot: u16, tile: u16, mask: u8) -> u32 {
    let x = (tile as u32 % 0x100).saturating_sub(1);
    let y = (tile as u32 / 0x100).saturating_sub(1);
    for i in (0..9u32).filter(|&i| i != 4) {
        let (tx, ty) = (x + i % 3, y + i / 3);
        if tx >= MAP_WIDTH.get(ctx) as u32 || ty >= MAP_HEIGHT.get(ctx) as u32 {
            continue;
        }
        let t = (ty << 8).wrapping_add(tx);
        if tile_free_reg(ctx, slot, t & 0xffff, mask, 0) & 0xff != 0 {
            return t;
        }
    }
    0xffff
}

/// Guest `0x44330c`: a tile next to `tile` that unit `slot` may enter ([`free_neighbour`]),
/// testing flag 2 when the unit's mode byte (+0xab) is set, else flag 1.
#[port(
    0x44330c,
    frame = 0x28,
    abi = "eax=tile:u16, edx=slot:u16 -> eax",
    check = 0x6a82_d0f6,
    clobbers = "edx, eflags"
)]
pub fn free_neighbour_by_mode(ctx: &mut Ctx, tile: u16, slot: u16) -> u32 {
    let mask = if unit(ctx, slot as u32).mode(ctx) != 0 { 2 } else { 1 };
    free_neighbour(ctx, slot, tile, mask)
}

/// Guest `0x44512e`: a tile next to `tile` that unit `slot` may enter with flag 1
/// ([`free_neighbour`]).
#[port(
    0x44512e,
    frame = 0x1c,
    abi = "eax=slot:u16, edx=tile:u16 -> eax",
    check = 0x635a_2381,
    clobbers = "edx, eflags"
)]
pub fn free_neighbour_flag1(ctx: &mut Ctx, slot: u16, tile: u16) -> u32 {
    free_neighbour(ctx, slot, tile, 1)
}

/// Guest `0x4436ab`: searches the square rings around `tile` (distance 1 to 5) for a tile unit
/// `slot` may enter with flag 1 ([`tile_free_reg`]): in each ring, step by step from one end, the
/// left and right columns, then (corners left out) the top and bottom rows, each only when on the
/// map. Returns the tile, else `0xffff`. The column hits return a dword of the original's frame
/// whose upper word it never sets: the port reads the same guest stack words.
#[port(
    0x4436ab,
    frame = 0x3c,
    abi = "eax=tile:u32, edx=slot:u16 -> eax",
    check = 0xebcc_1dda,
    clobbers = "edx, eflags"
)]
pub fn free_in_rings(ctx: &mut Ctx, tile: u32, slot: u16) -> u32 {
    // The upper words of the two frame dwords the column hits return (unset by the original).
    let frame_hi = |ctx: &Ctx, off: u32| (ctx.rd16(ctx.sp().wrapping_sub(off)) as u32) << 16;
    let x = (tile & 0xffff) as i32 % 0x100;
    let y = (tile & 0xffff) as i32 / 0x100;
    let on_map = |v: i32| (0..0x100).contains(&v);
    for d in 1..6i32 {
        let du = d as u32;
        let mut left = tile.wrapping_sub(du.wrapping_mul(0x101)) as u16;
        let mut right = tile.wrapping_sub(du << 8).wrapping_add(du) as u16;
        let below = tile.wrapping_add(du << 8);
        let above = tile.wrapping_sub(du << 8);
        let mut s = -d;
        while s <= d {
            if x - d >= 0 && on_map(y + s) && tile_free_reg(ctx, slot, left as u32, 1, 0) & 0xff != 0 {
                return frame_hi(ctx, 0x1e) | left as u32;
            }
            if x + d < 0x100 && on_map(y + s) && tile_free_reg(ctx, slot, right as u32, 1, 0) & 0xff != 0 {
                return frame_hi(ctx, 0x1a) | right as u32;
            }
            if s != -d && s != d {
                let t = above.wrapping_add(s as u32);
                if y - d >= 0 && on_map(x + s) && tile_free_reg(ctx, slot, t & 0xffff, 1, 0) & 0xff != 0 {
                    return t;
                }
                let t = below.wrapping_add(s as u32);
                if y + d < 0x100 && on_map(x + s) && tile_free_reg(ctx, slot, t & 0xffff, 1, 0) & 0xff != 0 {
                    return t;
                }
            }
            left = left.wrapping_add(0x100);
            right = right.wrapping_add(0x100);
            s += 1;
        }
    }
    0xffff
}

/// The first tile of the nearest ring around `tile` that unit `slot` may enter with flag 1, on
/// the whole map (fix C39; [`free_in_rings`] looks 5 tiles far).
pub(super) fn nearest_free(ctx: &mut Ctx, tile: u16, slot: u16) -> Option<u16> {
    let (w, h) = (MAP_WIDTH.get(ctx) as i32, MAP_HEIGHT.get(ctx) as i32);
    let (x, y) = ((tile & 0xff) as i32, (tile >> 8) as i32);
    (1..0x100).find_map(|r: i32| {
        (-r..=r)
            .flat_map(|k| [(k, -r), (k, r), (-r, k), (r, k)])
            .map(|(dx, dy)| (x + dx, y + dy))
            .filter(|(x, y)| (0..w).contains(x) && (0..h).contains(y))
            .map(|(x, y)| (y << 8 | x) as u16)
            .find(|&t| tile_free_reg(ctx, slot, t as u32, 1, 0) & 0xff != 0)
    })
}

/// Guest `0x4500e4`: whether a unit of clan `owner` stands within `radius` (squared distance at
/// most `radius²`, compared as words) of `tile`, scanning the square of side `2 * radius + 1`
/// around it clipped to the top and left map edges, in AL (the rest of EAX: the distance on a hit,
/// else the row the scan stopped at). Off-map rows (0x100 and above) still advance the tile by the
/// row step only.
#[port(
    0x4500e4,
    frame = 0x34,
    abi = "edx=owner:u8, ebx=tile:u16, ecx=radius:u32 -> eax",
    check = 0x9d76_e6e2,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn clan_unit_near(ctx: &mut Ctx, owner: u8, tile: u16, radius: u32) -> u32 {
    let (x, y) = (tile as u32 % 0x100, tile as u32 / 0x100);
    let n = radius.wrapping_add(radius).wrapping_add(1);
    let (mut cols, mut rows) = (n, n);
    let x0 = if (radius as u16) < x as u16 {
        x.wrapping_sub(radius)
    } else {
        cols = cols.wrapping_sub(radius.wrapping_sub(x));
        0
    };
    let y0 = if (radius as u16) < y as u16 {
        y.wrapping_sub(radius)
    } else {
        rows = rows.wrapping_sub(radius.wrapping_sub(y));
        0
    };
    let r2 = radius.wrapping_mul(radius) as u16;
    let mut t = (y0 << 8).wrapping_add(x0);
    let step = 0x100u32.wrapping_sub(cols);
    let mut row = y0 as u16;
    loop {
        let r = row as i16 as i32;
        if r >= (y0 as u16 as i32) + (rows as u16 as i32) {
            return (r as u32) & !0xff;
        }
        if r < 0x100 {
            let mut col = x0 as u16;
            let end = (x0 as u16 as i32) + (cols as u16 as i32);
            while (col as i16 as i32) < end {
                if (col as i16 as i32) < 0x100 {
                    let occ = ctx.rd16(TILE_OCCUPANT_PTR.get(ctx).wrapping_add((t & 0xffff) * 2));
                    let id = if occ & 0xc000 == 0x4000 { (occ & 0x3ff8) as u32 >> 3 } else { 0xffff };
                    if id != 0xffff && unit(ctx, id).owner(ctx) == owner {
                        let d = dist_sq(ctx, x as u16, y as u16, col, row);
                        if d as u16 <= r2 {
                            return (d & !0xff) | 1;
                        }
                    }
                }
                t = t.wrapping_add(1);
                col = col.wrapping_add(1);
            }
        }
        row = row.wrapping_add(1);
        t = t.wrapping_add(step);
    }
}

/// Guest `0x4517a2`: whether unit `slot` has a clear line to the goal of an order in `mode`, in
/// AL. Types 4, 8, 0xc, 0x16 and 0x17 always do (AL = 1 over `slot`'s upper word and `mode` in
/// AH). Otherwise the goal is the [`next_tile`](crate::layout::units::Unit::next_tile) of unit
/// `target` (mode 1), the centre of building `target` (3), `target` itself (5) or `goal` (other
/// modes); the line walks from the unit's `next_tile` one step at a time towards it
/// ([`tiles::direction_reg`], [`tiles::step`]) and stops on a tile whose image is in
/// `0x1dd..=0x25f` or on the goal: 1 when it reached the goal. The rest of EAX is that of the
/// last image test.
#[port(
    0x4517a2,
    frame = 0xc,
    abi = "eax=slot:u32, edx=mode:u8, ebx=target:u32, ecx=goal:u32 -> eax",
    check = 0xab7c_22da,
    clobbers = "edx, ebx, eflags"
)]
pub fn clear_line(ctx: &mut Ctx, slot: u32, mode: u8, target: u32, goal: u32) -> u32 {
    let u = unit(ctx, slot & 0xffff);
    if matches!(u.kind(ctx), 4 | 8 | 0xc | 0x16 | 0x17) {
        return (slot & 0xffff_0000) | (mode as u32) << 8 | 1;
    }
    let goal = match mode {
        1 => (goal & 0xffff_0000) | unit(ctx, target & 0xffff).next_tile(ctx) as u32,
        3 => crate::buildings::area::occupied_centre(ctx, target as u16),
        5 => target,
        _ => goal,
    };
    let goal = goal as u16;
    let mut at = u.next_tile(ctx);
    loop {
        let dir = tiles::direction_reg(ctx, at as u32, goal as u32) as u8;
        at = tiles::step(ctx, at as u32, dir) as u16;
        let eax = tiles::tile_image_is_1dd_to_25f(ctx, at as u32);
        if eax & 0xff != 0 || at == goal {
            return (eax & !0xff) | (at == goal) as u32;
        }
    }
}

/// The squared distance from `tile` to the centre of building `id`
/// ([`occupied_centre`](crate::buildings::area::occupied_centre)).
fn dist_to_building(ctx: &mut Ctx, tile: u16, id: u16) -> u32 {
    let c = crate::buildings::area::occupied_centre(ctx, id) as u16;
    dist_sq(ctx, tile % 0x100, tile / 0x100, c % 0x100, c / 0x100)
}

/// Whether building `id` is active and belongs to `owner`.
fn active_of(ctx: &mut Ctx, id: u16, owner: u8) -> bool {
    crate::buildings::is_active(ctx, id) != 0 && crate::buildings::owner(ctx, id).0 as u8 == owner
}

/// Guest `0x4538fa`: the active building of type `kind` and clan `owner` whose centre is nearest
/// to `tile` and closer than `range` (squared distances, strictly below `range²`; the first of
/// equals), else `0xffff`.
#[port(
    0x4538fa,
    frame = 0x24,
    abi = "eax=tile:u16, edx=range:u16, ebx=kind:u8, ecx=owner:u8 -> eax",
    check = 0x9ad0_4140,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn nearest_building_in_range(ctx: &mut Ctx, tile: u16, range: u16, kind: u8, owner: u8) -> u32 {
    let (mut best, mut best_id) = (u32::MAX, 0xffffu32);
    let limit = (range as u32).wrapping_mul(range as u32);
    for id in 0..1000u16 {
        if !active_of(ctx, id, owner) || crate::buildings::kind(ctx, id) as u8 != kind {
            continue;
        }
        let d = dist_to_building(ctx, tile, id);
        if d < limit && d < best {
            best = d;
            best_id = id as u32;
        }
    }
    best_id
}

/// Guest `0x4539f3`: the active building of clan `owner` nearest to `tile` among those of type
/// 3, else among those of type 2 (the first of equals), else `0xffff`.
#[port(
    0x4539f3,
    frame = 0x2c,
    abi = "eax=tile:u16, edx=owner:u8 -> eax",
    check = 0xb7cb_cbfe,
    clobbers = "edx, eflags"
)]
pub fn nearest_store(ctx: &mut Ctx, tile: u16, owner: u8) -> u32 {
    let mut best = [(u32::MAX, 0xffffu32); 2];
    for id in 0..1000u16 {
        let kind = crate::buildings::kind(ctx, id) as u8;
        if !active_of(ctx, id, owner) || !matches!(kind, 2 | 3) {
            continue;
        }
        let d = dist_to_building(ctx, tile, id);
        let b = &mut best[(kind - 2) as usize];
        if d < b.0 {
            *b = (d, id as u32);
        }
    }
    if best[1].1 != 0xffff { best[1].1 } else { best[0].1 }
}

/// Guest `0x453da2`: the first unit (of the 0x320 slots) that unit `slot` sees as a target: in
/// use (state neither 0 nor 4) with the byte at +0x72 set, hostile ([`hostile`]), not under
/// construction (owner 200), not of type 0xa or 0x11 (type 0x10 only for a unit of type 2 or 8),
/// and within the squared range of `slot`'s byte at +0xbb. Else `0xffff`.
#[port(0x453da2, frame = 0x2c, abi = "eax=slot:u16 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn first_target_in_range(ctx: &mut Ctx, slot: u16) -> u32 {
    let me = unit(ctx, slot as u32);
    let (owner, kind) = (me.owner(ctx), me.kind(ctx));
    let tile = me.tile(ctx);
    for i in 0..0x320u32 {
        let o = unit(ctx, i);
        let state = o.state(ctx);
        if state == 0 || state == 4 || o.on_map(ctx) == 0 {
            continue;
        }
        if !hostile(ctx, owner, o.owner(ctx)) || o.owner(ctx) == 200 {
            continue;
        }
        match o.kind(ctx) {
            0xa | 0x11 => continue,
            0x10 if !matches!(kind, 2 | 8) => continue,
            _ => {}
        }
        let t = o.tile(ctx);
        let range = (me.range(ctx) as u32 * me.range(ctx) as u32) & 0xffff;
        if dist_sq(ctx, tile % 0x100, tile / 0x100, t % 0x100, t / 0x100) <= range {
            return i;
        }
    }
    0xffff
}

/// Whether clan `a` treats clan `b` as an enemy: clan 4 against anyone else always; otherwise not
/// when either is 200 (under construction), the clans are the same or `a` counts `b` as an ally.
fn hostile(ctx: &mut Ctx, a: u8, b: u8) -> bool {
    if a != b && (a == 4 || b == 4) {
        return true;
    }
    !(a == 200 || b == 200 || a == b || crate::diplomacy::allied(ctx, a, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::units::UNITS_PTR;
    use crate::port::testing::FlatBackend;

    #[test]
    fn cover_follows_the_jump_tables() {
        assert!(matches!(cover(0), Cover::One));
        assert!(matches!(cover(0x18), Cover::One));
        assert!(matches!(cover(3), Cover::Four));
        assert!(matches!(cover(0x19), Cover::Four));
        assert!(matches!(cover(0x10), Cover::FourFlag2));
        assert!(matches!(cover(0x11), Cover::OneFlag2));
        assert!(matches!(cover(0x1a), Cover::None));
        assert_eq!(four_tiles(0x0500), [0x0500, 0x04ff, 0x03ff, 0x0400]);
    }

    #[test]
    fn clear_line_is_immediate_for_the_unblocked_types() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, 0x40_5000);
        unit(&ctx, 3).set_kind(&mut ctx, 0x16);
        assert_eq!(clear_line(&mut ctx, 0x0007_0003, 5, 0, 0), 0x0007_0501);
    }
}
