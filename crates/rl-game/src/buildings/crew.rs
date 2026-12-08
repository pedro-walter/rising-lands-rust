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
fn reset_crew(ctx: &mut Ctx, b: u32) {
    ctx.wr16(b.wrapping_add(0x78), 0xffff);
    ctx.wr8(b.wrapping_add(0x7b), 0xff);
    ctx.wr16(b.wrapping_add(0x7c), 0);
    ctx.wr16(b.wrapping_add(0x7e), 0);
    ctx.wr16(b.wrapping_add(0x86), 0xffff);
    if ctx.rd8(b.wrapping_add(8)) != 0x14 {
        ctx.wr16(b.wrapping_add(0x80), 0);
        ctx.wr16(b.wrapping_add(0x82), 0);
    }
    ctx.wr8(b.wrapping_add(0x74), 0);
    ctx.wr32(b.wrapping_add(0x8c), 0);
    if ctx.rd8(b.wrapping_add(5)) != 3 {
        ctx.wr8(b.wrapping_add(5), 5);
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
    let b = Building::at(id as u32).addr;
    let at = |o: u32| b.wrapping_add(o);
    let (bound, edge) = match ctx.rd8(at(0x7b)).wrapping_sub(0xb) {
        0 => (0x42u32, 0x78u32),
        1 => (0x52, 0x86),
        2 => (0x44, 0x74),
        3 => (0x4e, 0x7a),
        4 => (0x4a, 0x78),
        _ => (0, limit as u32),
    };
    let next = |ctx: &mut Ctx| {
        let p = ctx.rd16(at(0x7e)).wrapping_add(1);
        ctx.wr16(at(0x7e), p);
    };
    match ctx.rd16(at(0x7e)) {
        0 => {
            let tile = (ctx.rd16(at(2)) as u32).wrapping_add(0x203) & 0xffff;
            let unit = spawn(ctx, tile, 0xd, ctx.rd8(at(0x7b)), ctx.rd8(at(4)));
            ctx.wr16(at(0x86), unit as u16);
            let slot = ctx.rd16(at(0x86));
            set_facing(ctx, slot, 0xc);
            let slot = ctx.rd16(at(0x86));
            set_state(ctx, slot, 0xe);
            next(ctx);
        }
        1 => {
            let corner = corner_tile(ctx, id, b, id as u32) & 0xffff;
            let slot = ctx.rd16(at(0x86));
            if tile_free_reg(ctx, slot, corner, 1, 0) & 0xff == 0 {
                let slot = ctx.rd16(at(0x86));
                clear_tile(ctx, corner as u16, slot);
                return;
            }
            let w80 = ctx.rd16(at(0x80));
            if (w80 as i16) < bound as i16 {
                ctx.wr16(at(0x80), w80.wrapping_add(2));
                let w82 = ctx.rd16(at(0x82)).wrapping_add(2);
                ctx.wr16(at(0x82), w82);
                return;
            }
            next(ctx);
        }
        2 => {
            let w82 = ctx.rd16(at(0x82)).wrapping_add(2);
            ctx.wr16(at(0x82), w82);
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
    let b = Building::at(id as u32).addr;
    let at = |o: u32| b.wrapping_add(o);
    let corner = corner_tile(ctx, id, b, id as u32);
    let list = at(0xc);
    let member = groups::remove(ctx, list, 1, 9);
    let slot = ctx.rd16(at(0x86));
    let kind = ctx.rd8(at(0x7b));
    init_unit(ctx, slot, corner as u16, 0xd, kind);
    let member = member as u16;
    add_word_9a_capped(ctx, member, 0x3e8);
    let slot = ctx.rd16(at(0x86));
    join_leader(ctx, slot, member);
    place_on_map(ctx, slot);
    unit_event(ctx, slot, 0x45, 0);
    building_event(ctx, id, 3, 0);
    ctx.wr8(at(0x75), 0);
    let kind = ctx.rd8(at(8));
    if !occupied(ctx, b, kind, 0x10) {
        if matches!(ctx.rd8(at(8)), 1 | 2 | 5) {
            reset_crew(ctx, b);
        }
        let kind = ctx.rd8(at(8));
        if kind != 9 && kind != 0xc {
            let kind = ctx.rd8(at(8));
            let owner = ctx.rd8(at(4));
            let centre = occupied_centre(ctx, id) & 0xffff;
            unwatch_disc(ctx, centre as u16, watch_radius(kind), owner);
        }
        let owner = ctx.rd8(at(4)) as u32;
        if ctx.rd16(CLAN_BUILDING.addr.wrapping_add(owner * 2)) == id {
            ctx.wr16(CLAN_BUILDING.addr.wrapping_add(owner * 2), 0xffff);
        }
        ctx.wr8(at(4), 0xc8);
        paint_footprint(ctx, id, 1);
    }
    reset_crew(ctx, b);
}
