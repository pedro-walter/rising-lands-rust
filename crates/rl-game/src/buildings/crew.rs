//! The steps of a building sending a unit out (P3-046). Roles of some fields are *unverified*.

use crate::ai::planner::unit_event;
use crate::ai::unit_events::building_event;
use crate::buildings::area::{occupied_centre, paint_footprint};
use crate::buildings::corner_tile;
use crate::buildings::events::occupied;
use crate::groups;
use crate::layout::buildings::{Building, CLAN_BUILDING};
use crate::map::scan::unwatch_disc;
use crate::port::{Ctx, Mem, port};
use crate::units::events::join_leader;
use crate::units::init::{init_unit, spawn};
use crate::units::lifecycle::place_on_map;
use crate::units::make_way::clear_tile;
use crate::units::orders::tile_free_reg;
use crate::units::records::set_state;
use crate::units::state::{add_word_9a_capped, set_facing};

/// The radius of the disc a building of type `kind` watches, dropped by [`step`] when it gives
/// up its crew (0 for the types that never get here).
fn watch_radius(kind: u8) -> u32 {
    match kind {
        0 => 0x14,
        2 => 0xa,
        4 => 5,
        0xa | 0xb => 7,
        0x11 | 0x13 | 0x15 => 4,
        1 | 3 | 5..=8 | 0xd..=0x10 | 0x12 | 0x14 => 8,
        _ => 0,
    }
}

/// Clears the unit fields of building `b` (no unit queued, nothing to do): +0x78, +0x7b, +0x7c,
/// +0x7e, +0x86, the counters at +0x80 and +0x82 (except for type 0x14), +0x74 and +0x8c, and
/// the state at +0x5 becomes 5 unless it is 3.
fn reset_crew(ctx: &mut Ctx, b: Building) {
    b.set_link(ctx, 0xffff);
    b.set_tag(ctx, 0xff);
    b.set_field_7c(ctx, 0);
    b.set_field_7e(ctx, 0);
    b.set_target(ctx, 0xffff);
    if b.kind(ctx) != 0x14 {
        b.set_field_80(ctx, 0);
        b.set_field_82(ctx, 0);
    }
    b.set_training_active(ctx, 0);
    b.set_training_progress(ctx, 0);
    if b.state(ctx) != 3 {
        b.set_state(ctx, 5);
    }
}

/// Guest `0x422900`: one step of building `id` sending its queued unit (type at +0x7b, 0xb-0xf)
/// out, by the phase at +0x7e (a type outside 0xb-0xf keeps `limit` and an undefined bound, 0
/// here):
///
/// * 0: spawns the unit at its tile + 0x203, faces it (0xc), sets it to state 0xe, next phase.
/// * 1: while the unit's tile is free, widens the counters at +0x80 and +0x82 by 2 up to a
///   bound that depends on the type; then the next phase. When the tile is not free the unit
///   is cleared from it (the phase stays).
/// * 2: counts +0x82 up by 2 until it reaches the bound of the type (`limit` for others), then
///   the next phase.
/// * 3: takes a member out of the group list, puts the unit on the building's corner tile
///   and joins the leader; when the building is no longer occupied and has type 1, 2 or 5 its
///   crew fields are cleared ([`reset_crew`]) and, but for types 9 and 0xc, the disc it watched
///   is dropped; the clan slot is freed, the owner becomes 200 and the footprint is repainted.
///   The crew fields are cleared in the end in any case.
#[port(0x422900, frame = 0x30, abi = "eax=id:u16, edx=limit:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn step(ctx: &mut Ctx, id: u16, limit: u16) {
    let b = Building::at(id as u32);
    let (bound, edge) = match b.tag(ctx).wrapping_sub(0xb) {
        0 => (0x42u32, 0x78u32),
        1 => (0x52, 0x86),
        2 => (0x44, 0x74),
        3 => (0x4e, 0x7a),
        4 => (0x4a, 0x78),
        _ => (0, limit as u32),
    };
    let next = |ctx: &mut Ctx| {
        let p = b.field_7e(ctx).wrapping_add(1);
        b.set_field_7e(ctx, p);
    };
    match b.field_7e(ctx) {
        0 => {
            let tile = (b.tile(ctx) as u32).wrapping_add(0x203) & 0xffff;
            let unit = spawn(ctx, tile, 0xd, b.tag(ctx), b.owner(ctx));
            b.set_target(ctx, unit as u16);
            let slot = b.target(ctx);
            set_facing(ctx, slot, 0xc);
            let slot = b.target(ctx);
            set_state(ctx, slot, 0xe);
            next(ctx);
        }
        1 => {
            let corner = corner_tile(ctx, id, b.address(), id as u32) & 0xffff;
            let slot = b.target(ctx);
            if tile_free_reg(ctx, slot, corner, 1, 0) & 0xff == 0 {
                let slot = b.target(ctx);
                clear_tile(ctx, corner as u16, slot);
                return;
            }
            let w80 = b.field_80(ctx);
            if (w80 as i16) < bound as i16 {
                b.set_field_80(ctx, w80.wrapping_add(2));
                let w82 = b.field_82(ctx).wrapping_add(2);
                b.set_field_82(ctx, w82);
                return;
            }
            next(ctx);
        }
        2 => {
            let w82 = b.field_82(ctx).wrapping_add(2);
            b.set_field_82(ctx, w82);
            if edge as u16 == w82 {
                next(ctx);
            }
        }
        3 => finish(ctx, id),
        _ => {}
    }
}

/// Phase 3 of [`step`].
fn finish(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    let corner = corner_tile(ctx, id, b.address(), id as u32);
    let list = b.members();
    let member = groups::remove(ctx, list, 1, 9);
    let slot = b.target(ctx);
    let kind = b.tag(ctx);
    init_unit(ctx, slot, corner as u16, 0xd, kind);
    let member = member as u16;
    add_word_9a_capped(ctx, member, 0x3e8);
    let slot = b.target(ctx);
    join_leader(ctx, slot, member);
    place_on_map(ctx, slot);
    unit_event(ctx, slot, 0x45, 0);
    building_event(ctx, id, 3, 0);
    b.set_level_rising(ctx, 0);
    let kind = b.kind(ctx);
    if !occupied(ctx, b, kind, 0x10) {
        if matches!(b.kind(ctx), 1 | 2 | 5) {
            reset_crew(ctx, b);
        }
        let kind = b.kind(ctx);
        if kind != 9 && kind != 0xc {
            let kind = b.kind(ctx);
            let owner = b.owner(ctx);
            let centre = occupied_centre(ctx, id) & 0xffff;
            unwatch_disc(ctx, centre as u16, watch_radius(kind), owner);
        }
        let owner = b.owner(ctx) as u32;
        if ctx.rd16(CLAN_BUILDING.addr.wrapping_add(owner * 2)) == id {
            ctx.wr16(CLAN_BUILDING.addr.wrapping_add(owner * 2), 0xffff);
        }
        b.set_owner(ctx, 0xc8);
        paint_footprint(ctx, id, 1);
    }
    reset_crew(ctx, b);
}
