//! Taking an occupant out of a unit's group list (the list at +0xa of the record: a count word
//! at +2, entry words from +0x10 and their kinds from +0x4c). Roles are *unverified*.

use super::lifecycle::{place, teleport};
use super::ops::deselect_if_selected;
use crate::ai::planner::unit_event;
use crate::groups;
use crate::layout::units::{UNITS_PTR, Unit};
use crate::map::tiles;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;

/// Whether an occupant of type `kind` keeps its holder (a unit of types 0xb to 0x11) alive: not
/// types 3, 0xb to 0x11 and 0x19.
fn keeps_holder(kind: u8) -> bool {
    !matches!(kind, 3 | 0xb..=0x11 | 0x19)
}

/// Guest `0x443dfc`: takes entry `idx` out of the list of unit `slot`.
///
/// * A unit (kind 1): it leaves the list and is put on the first free tile found around the
///   holder's tile ([`footprint::free_in_rings`](super::footprint::free_in_rings)), when there is
///   one. When the holder is in state 0 or 4 and bit 2 of the byte at +0xdc of the unit is clear,
///   its word at +0x9a is first cut in half (rounded up) and it is placed as if teleported; with
///   the bit set it is only put into state 0 (when not in state 0 or 4). A type 9 unit is told to
///   the AI as event 0x42.
/// * A marker (kind 2): when a tile for class `0x42 + entry` is found near the holder's tile, the
///   entry leaves the list and becomes a marker there.
///
/// Afterwards a holder of type 0xb to 0x11 with no unit left in its list that keeps it alive
/// ([`keeps_holder`]) is reset, leaves its list and the map and is placed again as owner 200.
#[port(0x443dfc, abi = "eax=slot:u16, edx=idx:u16", check = 0xebcc_1dda, clobbers = "eax, edx, eflags")]
pub fn take_out(ctx: &mut Ctx, slot: u16, idx: u16) {
    take_out_within(ctx, slot, idx, false);
}

/// Empties the list of unit `slot`, which dies or leaves for good, entry by entry ([`take_out`]).
/// An entry that finds no place near by stays in the list, and the original tries it for ever.
/// With fix C39 it goes to the nearest tile of the map that takes it; when there is none, goods
/// are lost and a unit dies with its holder.
pub(super) fn take_out_all(ctx: &mut Ctx, slot: u16) {
    let list = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE).wrapping_add(0xa);
    loop {
        let left = ctx.rd16(list);
        if left == 0 {
            return;
        }
        take_out(ctx, slot, 0);
        if !ctx.rules().has(Fix::C39) || ctx.rd16(list) != left {
            continue;
        }
        take_out_within(ctx, slot, 0, true);
        if ctx.rd16(list) == left {
            let unit = ctx.rd8(list.wrapping_add(0x42)) == 1;
            let entry = groups::remove_at(ctx, list, 0);
            if unit {
                super::walk::kill(ctx, entry);
            }
        }
    }
}

/// The body of [`take_out`]; with `far` on the nearest tile of the whole map.
fn take_out_within(ctx: &mut Ctx, slot: u16, idx: u16, far: bool) {
    let holder = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
    let list = holder.wrapping_add(0xa);
    let tile = ctx.rd16(holder.wrapping_add(8));
    let entry = ctx.rd16(list.wrapping_add(idx as u32 * 2 + 6));
    match ctx.rd8(list.wrapping_add(0x42 + idx as u32)) {
        0 => return,
        1 => take_out_unit(ctx, slot, list, idx, tile, entry, far),
        2 => {
            let want = (entry as u8).wrapping_add(0x42);
            let found = if far {
                tiles::tile_with_room(ctx, tile, want).map_or(0xffff, |t| t as u32)
            } else {
                tiles::find_tile_for_class(ctx, tile as u32, want) & 0xffff
            };
            if found != 0xffff {
                let removed = groups::remove_at(ctx, list, idx);
                tiles::add_marker(ctx, found as u16, removed as u8);
            }
            return;
        }
        _ => return,
    }
    let holder_kind = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE) + 1);
    if !(0xb..=0x11).contains(&holder_kind) {
        return;
    }
    let mut i = 0u16;
    while i < ctx.rd16(list.wrapping_add(2)) {
        if ctx.rd8(list.wrapping_add(0x42 + i as u32)) == 1 {
            let occupant = ctx.rd16(list.wrapping_add(i as u32 * 2 + 6));
            let kind = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(occupant as u32 * Unit::STRIDE) + 1);
            if keeps_holder(kind) {
                return;
            }
        }
        i = i.wrapping_add(1);
    }
    super::ops::reset_to_state_2(ctx, slot);
    crate::lists::leave(ctx, slot);
    super::lifecycle::remove_from_map(ctx, slot);
    let r = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
    ctx.wr8(r, 0xc8);
    place(ctx, slot);
}

fn take_out_unit(ctx: &mut Ctx, slot: u16, list: u32, idx: u16, tile: u16, entry: u16, far: bool) {
    let free = if far {
        super::footprint::nearest_free(ctx, tile, entry).map_or(0xffff, |t| t as u32)
    } else {
        super::footprint::free_in_rings(ctx, tile as u32, entry) & 0xffff
    };
    if free == 0xffff {
        return;
    }
    let occupant = groups::remove_at(ctx, list, idx);
    let holder_active = !matches!(ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE) + 2), 0 | 4);
    if holder_active {
        teleport(ctx, occupant, free as u16);
    } else {
        let o = UNITS_PTR.get(ctx).wrapping_add(occupant as u32 * Unit::STRIDE);
        let flag = ctx.rd8(o + 0xdc);
        if crate::misc::bits::get_bit(ctx, flag, 2) == 0 {
            let o = UNITS_PTR.get(ctx).wrapping_add(occupant as u32 * Unit::STRIDE);
            let hp = ctx.rd16(o + 0x9a);
            ctx.wr16(o + 0x9a, hp - hp / 2);
            teleport(ctx, occupant, free as u16);
        } else {
            let o = UNITS_PTR.get(ctx).wrapping_add(occupant as u32 * Unit::STRIDE);
            if !matches!(ctx.rd8(o + 2), 0 | 4) {
                ctx.wr8(o + 2, 0);
                deselect_if_selected(ctx, occupant);
            }
        }
    }
    let o = UNITS_PTR.get(ctx).wrapping_add(occupant as u32 * Unit::STRIDE);
    if ctx.rd8(o + 1) == 9 {
        unit_event(ctx, occupant, 0x42, 0);
    }
}
