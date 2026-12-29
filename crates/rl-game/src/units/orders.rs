//! Unit orders (P3-021): the setters that put a unit into a new state aimed at a tile, a unit or a
//! building, the reach test of an order's target and the tile-entry test. Offsets that no note
//! names are plain numbers; their roles are inferred from the callers.

use crate::buildings;
use crate::clan_tables;
use crate::layout::buildings::BuildingFootprint;
use crate::layout::units::{UNITS_PTR, Unit, unit};
use crate::map::tiles;
use crate::misc;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::sections;
use crate::units::ops::{self, deselect_if_selected, set_tile_7e_and_deselect};

/// The address of the record of unit `slot` (not range-checked).
fn rec(ctx: &Ctx, slot: u16) -> Unit {
    unit(ctx, slot as u32)
}

/// Appends `tile` to the queue of unit record `r` (count at +0xd8, at most 10 words from +0xc4).
fn queue_tile(ctx: &mut Ctx, r: Unit, tile: u16) {
    let n = r.waypoint_count(ctx);
    if n < 10 {
        r.set_waypoint_count(ctx, n + 1);
        r.set_waypoints(ctx, n as u32, tile);
    }
}

/// Guest `0x444ebd`: resets unit `slot` ([`ops::reset_to_state_2`]) and puts it into state 5
/// bound for `tile` (+0x7e and +0xb2), deselecting it and clearing +0x88, +0x89 and +0x82.
#[port(0x444ebd, frame = 0x10, abi = "eax=slot:u16, edx=tile:u16", check = 0xacd8_f3b5, clobbers = "eax, edx, eflags")]
pub fn start_state_5(ctx: &mut Ctx, slot: u16, tile: u16) {
    start_state_5_inline(ctx, slot, tile);
}

/// The code of [`start_state_5`], for the callers that make it inline (no call).
fn start_state_5_inline(ctx: &mut Ctx, slot: u16, tile: u16) {
    ops::reset_to_state_2(ctx, slot);
    let r = rec(ctx, slot);
    set_tile_7e_and_deselect(ctx, slot, tile);
    r.set_phase(ctx, 0);
    r.set_state(ctx, 5);
    r.set_dest_mode(ctx, 0);
    r.set_work_tile(ctx, tile);
}

/// Guest `0x444f48`: as [`start_state_5`] (its code inline), bound for the tile one row below
/// `tile`.
#[port(0x444f48, frame = 0x10, abi = "eax=slot:u16, edx=tile:u16", check = 0xa5d8_e8b0, clobbers = "eax, edx, eflags")]
pub fn start_state_5_below(ctx: &mut Ctx, slot: u16, tile: u16) {
    start_state_5_inline(ctx, slot, tile.wrapping_add(0x100));
}

/// Guest `0x444fdb`: resets unit `slot` and puts it into state 0xf bound for building `building`
/// (+0xc0), aimed at its occupied centre ([`buildings::area::occupied_centre`], +0x7e and +0xb2);
/// deselects it and clears +0x88 and +0x89.
#[port(
    0x444fdb,
    frame = 0x14,
    abi = "eax=slot:u16, edx=building:u16",
    check = 0x724f_adc2,
    clobbers = "eax, edx, eflags"
)]
pub fn start_state_f_building(ctx: &mut Ctx, slot: u16, building: u16) {
    ops::reset_to_state_2(ctx, slot);
    let c = buildings::area::occupied_centre(ctx, building) as u16;
    let r = rec(ctx, slot);
    set_tile_7e_and_deselect(ctx, slot, c);
    r.set_phase(ctx, 0);
    r.set_state(ctx, 0xf);
    r.set_order_target(ctx, building);
    r.set_work_tile(ctx, c);
}

/// Guest `0x445083`: resets unit `slot` and puts it into state 0xf bound for unit `other` (+0xc0),
/// aimed at that unit's tile +0x7c (+0x7e and +0xb2); deselects it and clears +0x88 and +0x89.
#[port(0x445083, frame = 0x14, abi = "eax=slot:u16, edx=other:u16", check = 0xe4a4_64b8, clobbers = "eax, edx, eflags")]
pub fn start_state_f_unit(ctx: &mut Ctx, slot: u16, other: u16) {
    ops::reset_to_state_2(ctx, slot);
    let t = rec(ctx, other).next_tile(ctx);
    let r = rec(ctx, slot);
    set_tile_7e_and_deselect(ctx, slot, t);
    r.set_phase(ctx, 0);
    r.set_state(ctx, 0xf);
    r.set_work_tile(ctx, t);
    r.set_order_target(ctx, other);
}

/// Guest `0x445307`: a unit already in state 0x16 queues `tile` (up to 10); any other is reset
/// and put into state 0x16 bound for `tile` with an empty queue, deselected, +0x88 and +0x89
/// cleared.
#[port(0x445307, frame = 0x10, abi = "eax=slot:u16, edx=tile:u16", check = 0x25e4_6f84, clobbers = "eax, edx, eflags")]
pub fn start_state_16(ctx: &mut Ctx, slot: u16, tile: u16) {
    let r = rec(ctx, slot);
    if r.state(ctx) == 0x16 {
        queue_tile(ctx, r, tile);
        return;
    }
    ops::reset_to_state_2(ctx, slot);
    set_tile_7e_and_deselect(ctx, slot, tile);
    r.set_phase(ctx, 0);
    r.set_state(ctx, 0x16);
    r.set_waypoint_count(ctx, 0);
    r.set_work_tile(ctx, tile);
}

/// Guest `0x4454ce`: orders unit `slot` to build a building of type `kind` at `tile`. A unit
/// already in state 0xb building type 9 queues the tile instead (up to 10). Otherwise the unit is
/// reset, and except for types 9 and 0xc the tile moves to the footprint's lower right
/// (half the height rounded up, less one row; half the width rounded up, less one) minus the
/// type's [`buildings::type_flags`]; then state 0xb with +0xbe = `kind`, +0xc0 = 0xffff, the tile
/// at +0x7e and +0xb2, deselected, +0x88 and +0x89 cleared, and for type 9 an empty queue.
#[port(
    0x4454ce,
    frame = 0x20,
    abi = "eax=slot:u16, edx=kind:u8, ebx=tile:u32",
    check = 0x3b63_a662,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn start_build(ctx: &mut Ctx, slot: u16, kind: u8, tile: u32) {
    let fp = BuildingFootprint::at(kind as u32);
    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
    let r = rec(ctx, slot);
    if r.state(ctx) == 0xb && r.site_kind(ctx) == 9 {
        queue_tile(ctx, r, tile as u16);
        return;
    }
    ops::reset_to_state_2(ctx, slot);
    let mut t = tile;
    if kind != 9 && kind != 0xc {
        let row = (h - h / 2) << 8;
        let col = w - w / 2 - 1;
        t = t.wrapping_add(row.wrapping_sub(0x100).wrapping_add(col));
        t = t.wrapping_sub(buildings::type_flags(ctx, kind));
    }
    let t = t as u16;
    set_tile_7e_and_deselect(ctx, slot, t);
    r.set_phase(ctx, 0);
    r.set_order_target(ctx, 0xffff);
    r.set_site_kind(ctx, kind);
    r.set_state(ctx, 0xb);
    r.set_work_tile(ctx, t);
    if kind == 9 {
        r.set_waypoint_count(ctx, 0);
    }
}

/// Guest `0x4457d3`: sends unit `slot` to `tile`. The unit is reset and deselected, +0x88
/// cleared; a type 6 unit sent to a tile of class 0x42 or 0x36
/// ([`tiles::tile_is_class_42_or_36`]) is reset again and put into state 5 with +0x89 = 1 bound
/// for the tile (+0x7e, +0xb2). Any other goes back to state 2 with the tile at +0x7e and
/// +0xb8, +0xb2, +0xc0 = 0xffff, +0xbe = 0xff.
#[port(0x4457d3, frame = 0x14, abi = "eax=slot:u16, edx=tile:u16", check = 0xe4a4_64b8, clobbers = "eax, edx, eflags")]
pub fn send_to(ctx: &mut Ctx, slot: u16, tile: u16) {
    let r = rec(ctx, slot);
    ops::reset_to_state_2(ctx, slot);
    r.set_order_state(ctx, 0);
    deselect_if_selected(ctx, slot);
    if r.kind(ctx) == 6 && tiles::tile_is_class_42_or_36(ctx, tile) as u8 != 0 {
        let r = rec(ctx, slot);
        ops::reset_to_state_2(ctx, slot);
        r.set_state(ctx, 5);
        r.set_phase(ctx, 1);
        set_tile_7e_and_deselect(ctx, slot, tile);
        r.set_work_tile(ctx, tile);
        return;
    }
    set_tile_7e_and_deselect(ctx, slot, tile);
    r.set_state(ctx, 2);
    r.set_target(ctx, 0xffff);
    r.set_work_tile(ctx, 0xffff);
    r.set_site_kind(ctx, 0xff);
    r.set_order_target(ctx, 0xffff);
}

/// Guest `0x445947`: resets unit `slot` and puts it into state 0x10 bound for `tile` (+0x7e and
/// +0xb2), deselected, +0x88 and +0x89 cleared.
#[port(0x445947, frame = 0x10, abi = "eax=slot:u16, edx=tile:u16", check = 0xacd8_f3b5, clobbers = "eax, edx, eflags")]
pub fn start_state_10(ctx: &mut Ctx, slot: u16, tile: u16) {
    ops::reset_to_state_2(ctx, slot);
    let r = rec(ctx, slot);
    set_tile_7e_and_deselect(ctx, slot, tile);
    r.set_state(ctx, 0x10);
    r.set_phase(ctx, 0);
    r.set_work_tile(ctx, tile);
}

/// Guest `0x4459c4`: resets unit `slot`; a type 4 unit stores `value` at +0xf4 and, for mode 5
/// or mode 1 aimed at another unit than itself, goes into state 0x18 with +0x8a cleared, the
/// mode at +0xb7 and `target` at +0xb8.
#[port(
    0x4459c4,
    frame = 0xc,
    abi = "eax=slot:u16, edx=value:u8, ebx=mode:u8, ecx=target:u16",
    check = 0xea25_3f60,
    clobbers = "eax, edx, eflags"
)]
pub fn start_state_18(ctx: &mut Ctx, slot: u16, value: u8, mode: u8, target: u16) {
    let r = rec(ctx, slot);
    ops::reset_to_state_2(ctx, slot);
    if r.kind(ctx) != 4 {
        return;
    }
    r.set_spell(ctx, value);
    if (mode == 1 && slot != target) || mode == 5 {
        r.set_state(ctx, 0x18);
        r.set_attack_phase(ctx, 0);
        r.set_target_mode(ctx, mode);
        r.set_target(ctx, target);
    }
}

/// Guest `0x445a36`: orders unit `slot` to attack `target` in `mode` (+0xb7, +0xb8). Nothing
/// happens when it is already in state 1 with the same order. Otherwise the unit is reset; units
/// of types 5, 6, 7, 9, 0xa and 0xd stop there. Modes 3 and 5, and mode 1 aimed at another unit
/// than itself, put it into state 1 with +0x8a cleared and the order stored.
#[port(
    0x445a36,
    frame = 0x8,
    abi = "eax=slot:u16, edx=mode:u8, ebx=target:u16",
    check = 0xdf12_eeef,
    clobbers = "eax, edx, eflags"
)]
pub fn start_attack(ctx: &mut Ctx, slot: u16, mode: u8, target: u16) {
    let r = rec(ctx, slot);
    if r.state(ctx) == 1 && r.target_mode(ctx) == mode && r.target(ctx) == target {
        return;
    }
    ops::reset_to_state_2(ctx, slot);
    if matches!(r.kind(ctx), 5 | 6 | 7 | 9 | 0xa | 0xd) {
        return;
    }
    if (mode == 1 && slot != target) || mode == 3 || mode == 5 {
        r.set_state(ctx, 1);
        r.set_attack_phase(ctx, 0);
        r.set_target_mode(ctx, mode);
        r.set_target(ctx, target);
    }
}

/// Whether a unit of type `kind` can be pushed aside by a soldier of another clan in
/// [`tile_free_reg`] (types 0-2, 4-0xa, 0x12, 0x13, 0x16 and above 0x19).
fn can_be_pushed(kind: u8) -> bool {
    !matches!(kind, 3 | 0xb..=0x11 | 0x14 | 0x15 | 0x17..=0x19)
}

/// Guest `0x442668`: whether unit `slot` may enter `tile`, in AL (1 or 0; the rest of EAX is that
/// of the last test). A tile counts as blocked when the unit does not already cover it
/// ([`ops::covers_tile`] with `mask`), its flags share a bit with `mask`
/// ([`tiles::tile_flags_any`]), and the unit found on it ([`ops::unit_on_tile_any`], written to
/// `out[n]` when `out` is not null) is not an enemy a unit of types 0xc-0xf may push aside
/// ([`can_be_pushed`]). Types 3, 0xb-0x10 and 0x19 test the four tiles `tile`, `tile - 1`,
/// `tile - 0x101`, `tile - 0x100` (0 on the top row and left column); types 0-0x18 otherwise the
/// tile alone; types above 0x19 always may.
#[port(
    0x442668,
    frame = 0x34,
    abi = "eax=slot:u16, edx=tile:u32, ebx=mask:u8, ecx=out:u32 -> eax",
    check = 0x2d7a_0829,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn tile_free_reg(ctx: &mut Ctx, slot: u16, tile: u32, mask: u8, out: u32) -> u32 {
    let kind = rec(ctx, slot).kind(ctx);
    let mut ok = 1u32;
    match kind {
        3 | 0xb..=0x10 | 0x19 => {
            let t = tile & 0xffff;
            if t.is_multiple_of(0x100) || t / 0x100 == 0 {
                return (t / 0x100) & !0xff;
            }
            let mut n = 0u32;
            let mut eax = 0;
            for (i, d) in [0u32, 1, 0x101, 0x100].into_iter().enumerate() {
                let t = tile.wrapping_sub(d) as u16;
                eax = ops::covers_tile(ctx, slot, t, mask);
                if eax as u8 != 0 {
                    continue;
                }
                eax = tiles::tile_flags_any(ctx, t as u32, mask);
                if eax as u8 == 0 {
                    continue;
                }
                let other = ops::unit_on_tile_any(ctx, t);
                if out != 0 {
                    ctx.wr16(out.wrapping_add(n * 2), other);
                    if i < 3 {
                        n = (n + 1) & 0xff;
                    }
                }
                let (pushed, reg) = pushes_aside(ctx, slot, other);
                eax = reg;
                if !pushed {
                    ok = 0;
                }
            }
            (eax & !0xff) | ok
        }
        0..=0x18 => {
            let t = tile as u16;
            let eax = ops::covers_tile(ctx, slot, t, mask);
            if eax as u8 != 0 {
                return (eax & !0xff) | ok;
            }
            let eax = tiles::tile_flags_any(ctx, t as u32, mask);
            if eax as u8 == 0 {
                return (eax & !0xff) | ok;
            }
            let other = ops::unit_on_tile_any(ctx, t);
            if out != 0 {
                ctx.wr16(out, other);
            }
            other as u32 & !0xff
        }
        _ => (UNITS_PTR.get(ctx) & !0xff) | ok,
    }
}

/// The blocker test of [`tile_free_reg`] for unit `other` found on a tile: whether unit `slot`
/// (of types 0xc-0xf) may push it aside, and the EAX the original is left with.
fn pushes_aside(ctx: &mut Ctx, slot: u16, other: u16) -> (bool, u32) {
    let kind = rec(ctx, slot).kind(ctx);
    if !(0xc..=0xf).contains(&kind) {
        return (false, UNITS_PTR.get(ctx) & !0xff);
    }
    if other == 0xffff {
        return (false, 0xffff);
    }
    let o = rec(ctx, other);
    if o.owner(ctx) == rec(ctx, slot).owner(ctx) {
        return (false, o.address());
    }
    let pushed = can_be_pushed(o.kind(ctx));
    (pushed, o.address())
}

/// Guest `0x446cb5`: whether unit `slot` reaches the target of an order of `mode` (1 a unit, 3 a
/// building, 5 a tile), in AL (1 or 0; the rest of EAX is that of the last test). Units of type
/// 0x10 must stand on the target's tile. Units whose +0x78 is clear, and those of types 1, 4 and
/// 0x15, reach a target they touch ([`ops::touches_footprint_reg`],
/// [`buildings::area::touches_footprint`], [`ops::footprint_contains`]). Otherwise the squared
/// distance to the target tile must be at most the range: +0xb0 plus the clan table byte 4 of
/// the type ([`clan_tables::entry_field`]); in state 0x18 [`sections::range_sq`] of +0xf4 plus
/// that byte instead, and with no touch test. With fix C48 that byte (the research of the range) counts in
/// tiles, for the types that reach further than the next tile. Another mode reads the target tile from a stack
/// word the original never set.
#[port(
    0x446cb5,
    frame = 0x24,
    abi = "eax=slot:u16, edx=mode:u8, ebx=target:u16 -> eax",
    check = 0x7464_001d,
    clobbers = "edx, ebx, eflags"
)]
pub fn in_reach_reg(ctx: &mut Ctx, slot: u16, mode: u8, target: u16) -> u32 {
    let s = slot;
    let r = rec(ctx, s);
    let range0 = ((s as u32 * Unit::STRIDE) & 0xffff_0000) | r.reach_sq(ctx) as u32;
    let (owner, kind) = (r.owner(ctx), r.kind(ctx));
    let pos = r.tile(ctx);
    let more = clan_tables::entry_field(ctx, owner, 4, kind, r.address());
    let mut range = if ctx.rules().has(Fix::C48) && r.reach_sq(ctx) > 1 {
        let tiles = (r.reach_sq(ctx) as u32).isqrt() + (more & 0xff);
        (r.reach_sq(ctx) as u32).max(tiles * tiles)
    } else {
        range0.wrapping_add(more)
    };
    let t16 = target;
    let goal: u16 = match mode {
        1 => rec(ctx, t16).next_tile(ctx),
        3 => buildings::area::occupied_centre(ctx, t16) as u16,
        5 => r.target(ctx),
        // The word the original's frame holds there from earlier calls: it never sets it.
        _ => ctx.rd16(ctx.sp().wrapping_sub(0x1c)),
    };
    if matches!(mode, 1 | 3 | 5) {
        if r.state(ctx) == 0x18 {
            let k = r.spell(ctx);
            let sq = sections::range_sq(ctx, k) as u32;
            range = sq.wrapping_add(clan_tables::entry_field(ctx, owner, 4, kind, r.address()));
        } else if kind == 0x10 {
            return (pos == goal) as u32;
        } else if r.ranged(ctx) == 0 || matches!(kind, 0x15 | 1 | 4) {
            let eax = match mode {
                1 => ops::touches_footprint_reg(ctx, s, t16),
                3 => buildings::area::touches_footprint(ctx, t16, pos as u32),
                _ => ops::footprint_contains(ctx, s, t16),
            };
            if eax as u8 != 0 {
                return (eax & !0xff) | 1;
            }
        }
    }
    let (gx, gy) = (goal % 0x100, goal / 0x100);
    let (ux, uy) = (pos % 0x100, pos / 0x100);
    let d = misc::util::dist_sq(ctx, ux, uy, gx, gy);
    (d & !0xff) | (d <= range as u16 as u32) as u32
}

/// The byte at +0xdc of unit `slot`.
fn flags_dc(ctx: &Ctx, slot: u16) -> u8 {
    rec(ctx, slot).flags_dc(ctx)
}

/// Guest `0x44fffe`: bit 2 of the byte at +0xdc of unit `slot` (0 or 1).
#[port(0x44fffe, frame = 0x4, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn flag_dc_bit2(ctx: &mut Ctx, slot: u16) -> u8 {
    let b = flags_dc(ctx, slot);
    misc::bits::get_bit(ctx, b, 2)
}

/// Guest `0x45002e`: bit 1 of the byte at +0xdc of unit `slot` (0 or 1).
#[port(0x45002e, frame = 0x4, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn flag_dc_bit1(ctx: &mut Ctx, slot: u16) -> u8 {
    let b = flags_dc(ctx, slot);
    misc::bits::get_bit(ctx, b, 1)
}

/// Guest `0x450054`: bit 3 of the byte at +0xdc of unit `slot` (0 or 1).
#[port(0x450054, frame = 0x4, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn flag_dc_bit3(ctx: &mut Ctx, slot: u16) -> u8 {
    let b = flags_dc(ctx, slot);
    misc::bits::get_bit(ctx, b, 3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    const TABLE: u32 = 0x0064_0000;

    #[test]
    fn soldiers_push_aside_only_some_enemy_types() {
        let pushed: Vec<u8> = (0..0x1c).filter(|&k| can_be_pushed(k)).collect();
        assert_eq!(pushed, [0, 1, 2, 4, 5, 6, 7, 8, 9, 0xa, 0x12, 0x13, 0x16, 0x1a, 0x1b]);
    }

    #[test]
    fn state_16_queues_up_to_ten_tiles() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, TABLE);
        let r = Unit::in_table(TABLE, 2);
        r.set_state(&mut ctx, 0x16);
        for t in 0..12u16 {
            start_state_16(&mut ctx, 2, 0x100 + t);
        }
        assert_eq!(r.waypoint_count(&ctx), 10);
        assert_eq!(r.waypoints(&ctx, 0), 0x100);
        assert_eq!(r.waypoints(&ctx, 9), 0x109);
    }

    #[test]
    fn extended_units_never_enter_the_top_row_or_left_column() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, TABLE);
        ctx.wr8(TABLE + 1, 0xc);
        assert_eq!(tile_free_reg(&mut ctx, 0, 0x0500, 1, 0), 0);
        assert_eq!(tile_free_reg(&mut ctx, 0, 0x0005, 1, 0), 0);
        ctx.wr8(TABLE + 1, 0x1a);
        assert_eq!(tile_free_reg(&mut ctx, 0, 0x0500, 1, 0), TABLE | 1, "types above 0x19 always may");
    }
}
