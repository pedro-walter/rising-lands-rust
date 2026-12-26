//! Unit orders that end at a building: entering one, following a leader, and the builder and
//! worker routines (P3-057). Roles of some fields are *unverified*.

use super::ops::{deselect_if_selected, set_tile_7e_and_deselect, view_loudness};
use super::walk::{active, effect, order_step, rec, set_state_and_deselect};
use crate::layout::TICK_COUNTER;
use crate::layout::units::{LIST_OWNER, Unit, UnitStats};
use crate::map::tiles;
use crate::port::{Ctx, Mem, port};
use crate::{buildings, diplomacy, lists, rng, sound};

/// Both fractional offsets (+0x86 and +0x87) are zero.
pub(super) fn at_rest(ctx: &Ctx, r: Unit) -> bool {
    r.offset_x(ctx) == 0 && r.offset_y(ctx) == 0
}

/// Types 9 and 0xc of the building a unit works on.
fn wall_kind(kind: u8) -> bool {
    kind == 9 || kind == 0xc
}

/// Starts the sound `code` (the high byte of the key's low word) for unit `r` when it has none
/// running and its tile is audible. Inlined code of callers whose frames do not count the return
/// address of their calls: each call reserves it here.
pub(super) fn tile_sound(ctx: &mut Ctx, slot: u16, r: Unit, code: u32) {
    let owner = LIST_OWNER.get(ctx);
    if tiles::plane_low5_clear(ctx, r.tile(ctx) as u32, owner) & 0xff == 0 {
        return;
    }
    let loudness = view_loudness(ctx, slot);
    r.set_sound_flag(ctx, 0);
    if r.sound(ctx) == 0xffff_ffff {
        let key = (r.kind(ctx) as u32) << 16 | code;
        sound::start_in_bank(ctx, 0x50, key, r.index_place(), 0, loudness);
    }
}

/// Takes the next waypoint (+0xc4) as goal and entry tile and shifts the queue (+0xd8 entries).
/// `state` is written to +2; with `clear_building` the building (+0xc0) is forgotten too and the
/// shift is the exact one; without it the original shifts one entry too many (it reads the word
/// after the queue).
fn pop_waypoint(ctx: &mut Ctx, slot: u16, r: Unit, state: u8, clear_building: bool) {
    let next = r.waypoints(ctx, 0);
    set_tile_7e_and_deselect(ctx, slot, next);
    r.set_order_state(ctx, 0);
    r.set_phase(ctx, 0);
    if clear_building {
        r.set_order_target(ctx, 0xffff);
    }
    r.set_state(ctx, state);
    r.set_work_tile(ctx, next);
    let first = if clear_building { 1u32 } else { 0 };
    let mut i = first;
    while (i as u16) < r.waypoint_count(ctx) {
        let at = (i as u16) as u32 - first;
        let v = r.waypoints(ctx, at + 1);
        r.set_waypoints(ctx, at, v);
        i += 1;
    }
    let n = r.waypoint_count(ctx).wrapping_sub(1);
    r.set_waypoint_count(ctx, n);
}

/// Guest `0x44a2ed`: a unit of type 0 to 10 or 0x19 that follows another unit (+0xb8). Away from
/// it the unit runs [`order_step`] (taking the follower's position as goal when it has none);
/// next to it, an active leader lets it join ([`super::events::join_leader`]): the unit leaves
/// the map and its list, takes the leader's tile and enters state 0xe; otherwise it goes idle (7).
#[port(0x44a2ed, abi = "eax=slot:u16", check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn follow_step(ctx: &mut Ctx, slot: u16) {
    // Five saved registers and one local.
    ctx.with_stack(0x18, |ctx, _| follow_step_body(ctx, slot));
}

fn follow_step_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let kind = r.kind(ctx);
    if !(kind <= 0xa || kind == 0x19) {
        return;
    }
    let leader = r.target(ctx);
    if super::ops::touches_footprint_reg(ctx, slot, leader) & 0xff == 0 {
        if r.goal(ctx) == r.tile(ctx) {
            let t = rec(ctx, leader).next_tile(ctx);
            set_tile_7e_and_deselect(ctx, slot, t);
            r.set_order_state(ctx, 0);
        }
        order_step(ctx, slot);
        return;
    }
    let leader = r.target(ctx);
    if active(ctx, rec(ctx, leader)) && super::events::join_leader(ctx, leader, slot) & 0xff != 0 {
        super::lifecycle::remove_from_map(ctx, slot);
        let leader = r.target(ctx);
        let t = rec(ctx, leader).next_tile(ctx);
        r.set_next_tile(ctx, t);
        r.set_goal(ctx, t);
        r.set_tile(ctx, t);
        r.set_state(ctx, 0xe);
        lists::leave(ctx, slot);
    } else {
        set_state_and_deselect(ctx, slot, r, 7);
    }
}

/// Guest `0x44a706`: a unit of type 0xe that enters a building tile by tile (+0x89 is its phase).
/// Phase 0: away from its goal or moving it runs [`order_step`]; at the entry tile (+0xb2) it
/// starts phase 1; otherwise it takes the next queued waypoint (+0xc4, count +0xd8) when it has
/// both a queue and the byte at +0xda, else goes idle (7). Phase 1: advances its frame, and on
/// the frame counter (+0x8b) reaching 0x14 marks the tile on the map, counts +0xda down and may
/// start the sound 0x23; when the counter runs out it takes the next waypoint (state 0x16) or
/// goes idle (7) and returns to its previous tile.
#[port(0x44a706, abi = "eax=slot:u16", check = 0x419a_22a5, clobbers = "eax, eflags")]
pub fn enter_tile_step(ctx: &mut Ctx, slot: u16) {
    // Six saved registers.
    ctx.with_stack(0x18, |ctx, _| enter_tile_step_body(ctx, slot));
}

fn enter_tile_step_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if r.kind(ctx) != 0xe {
        return;
    }
    match r.phase(ctx) {
        0 => {
            if r.tile(ctx) != r.goal(ctx) || !at_rest(ctx, r) {
                order_step(ctx, slot);
            } else if r.tile(ctx) == r.work_tile(ctx) {
                r.set_phase(ctx, 1);
                r.set_counter(ctx, 0x14);
                r.set_frame_ticks(ctx, 0);
                r.set_frame(ctx, 0);
            } else if r.waypoint_count(ctx) == 0 || r.byte_da(ctx) == 0 {
                set_state_and_deselect(ctx, slot, r, 7);
                r.set_order_state(ctx, 0);
            } else {
                pop_waypoint(ctx, slot, r, 0x16, false);
            }
        }
        1 => {
            super::ops::advance_frame_b(ctx, slot);
            if r.counter(ctx) == 0x14 {
                let owner = r.owner(ctx);
                crate::map::set_class_and_aux(ctx, owner, r.tile(ctx));
                let n = r.byte_da(ctx);
                if n != 0 {
                    r.set_byte_da(ctx, n - 1);
                }
                tile_sound(ctx, slot, r, 0x2300);
            }
            let n = r.counter(ctx).wrapping_sub(1);
            r.set_counter(ctx, n);
            if n != 0 {
                return;
            }
            if r.waypoint_count(ctx) == 0 {
                set_state_and_deselect(ctx, slot, r, 7);
                let back = r.next_tile(ctx);
                set_tile_7e_and_deselect(ctx, slot, back);
                r.set_order_state(ctx, 0);
            } else {
                pop_waypoint(ctx, slot, r, 0x16, false);
            }
        }
        _ => {}
    }
}

/// Forgets the building a unit worked on (+0xbe, +0xb2, +0xc0), clears its phase and sets state 7
/// for an active unit; the order state (+0x88) is cleared.
fn give_up(ctx: &mut Ctx, slot: u16, r: Unit) {
    r.set_site_kind(ctx, 0xff);
    r.set_work_tile(ctx, 0xffff);
    r.set_order_target(ctx, 0xffff);
    r.set_phase(ctx, 0);
    set_state_and_deselect(ctx, slot, r, 7);
    r.set_order_state(ctx, 0);
}

/// Guest `0x44ab60`: a unit of type 7 (builder) at its work site. Phase 0 in state 0xb: when it
/// stands on the work tile of a wall (type 9 or 0xc) it may move to a free neighbour; away from
/// its goal it runs [`order_step`]; at the site it founds the building (+0xbe is its type) and
/// starts phase 1 facing it, or goes idle (7), or takes the next waypoint (+0xc4) for a wall, or
/// gives up. Phase 0 in state 0xf: at the building's footprint it starts phase 1 facing its
/// centre. Phase 1: turns to its heading, then counts the frame counter (+0x8b) down; at 0 and
/// +0xa4 equal to 2 it starts an effect on the tile ahead, advances the building's construction
/// (or lowers its alternate progress) and may start the sound 0x25. A finished building frees the
/// unit: next waypoint for a wall, else idle (7) with the sound 0x12.
#[port(0x44ab60, abi = "eax=slot:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn builder_step(ctx: &mut Ctx, slot: u16) {
    // Six saved registers and one local.
    ctx.with_stack(0x1c, |ctx, _| builder_step_body(ctx, slot));
}

fn builder_step_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if r.kind(ctx) != 7 {
        return;
    }
    match r.phase(ctx) {
        0 => builder_start(ctx, slot, r),
        1 => builder_work(ctx, slot, r),
        _ => {}
    }
}

fn builder_start(ctx: &mut Ctx, slot: u16, r: Unit) {
    match r.state(ctx) {
        0xb => builder_site(ctx, slot, r),
        0xf => {
            if !at_rest(ctx, r)
                || buildings::area::touches_footprint(ctx, r.order_target(ctx), r.tile(ctx) as u32) & 0xff == 0
            {
                order_step(ctx, slot);
                return;
            }
            r.set_phase(ctx, 1);
            r.set_counter(ctx, 0x32);
            let centre = buildings::area::occupied_centre(ctx, r.order_target(ctx)) as u16;
            let dir = tiles::direction(ctx, r.tile(ctx), centre);
            r.set_facing_want(ctx, dir);
        }
        _ => {}
    }
}

fn builder_site(ctx: &mut Ctx, slot: u16, r: Unit) {
    let tile = r.tile(ctx);
    if wall_kind(r.site_kind(ctx)) && tile == r.work_tile(ctx) && at_rest(ctx, r) {
        let n = super::footprint::free_neighbour_flag1(ctx, slot, tile) as u16;
        if n != 0xffff {
            set_tile_7e_and_deselect(ctx, slot, n);
            r.set_order_state(ctx, 0);
        }
    }
    let wall = wall_kind(r.site_kind(ctx));
    if r.goal(ctx) != r.tile(ctx) && !wall {
        order_step(ctx, slot);
        return;
    }
    if wall {
        let entry = r.work_tile(ctx);
        if r.tile(ctx) == entry || super::ops::near_tile_reg(ctx, slot, entry) & 0xff == 0 {
            order_step(ctx, slot);
            return;
        }
    }
    if !at_rest(ctx, r) {
        order_step(ctx, slot);
        return;
    }
    let kind = r.site_kind(ctx);
    let arrived = r.tile(ctx) == r.work_tile(ctx)
        || (wall_kind(kind) && super::ops::near_tile_reg(ctx, slot, r.work_tile(ctx)) & 0xff != 0);
    if !arrived {
        if kind == 9 && r.waypoint_count(ctx) != 0 {
            pop_waypoint(ctx, slot, r, 0xb, true);
        } else {
            give_up(ctx, slot, r);
        }
        return;
    }
    if kind == 0xff {
        return;
    }
    let at = if wall_kind(kind) {
        r.work_tile(ctx)
    } else {
        r.tile(ctx).wrapping_add(buildings::type_flags(ctx, kind) as u16)
    };
    if buildings::placement::leaves_room_for(ctx, kind, at as u32, slot) & 0xff != 0 {
        let clan = r.owner(ctx);
        let id = buildings::founding::found(ctx, at as u32, kind, clan) as u16;
        r.set_order_target(ctx, id);
        if id != 0xffff {
            r.set_phase(ctx, 1);
            r.set_counter(ctx, 0x14);
            r.set_frame_ticks(ctx, 0);
            r.set_frame(ctx, 0);
            let dir = if kind == 0x11 {
                7
            } else if wall_kind(kind) {
                tiles::direction(ctx, r.tile(ctx), at)
            } else {
                3
            };
            r.set_facing_want(ctx, dir);
        } else {
            set_state_and_deselect(ctx, slot, r, 7);
        }
    } else if r.site_kind(ctx) == 9 {
        if r.waypoint_count(ctx) != 0 {
            pop_waypoint(ctx, slot, r, 0xb, true);
        } else {
            give_up(ctx, slot, r);
        }
    }
}

fn builder_work(ctx: &mut Ctx, slot: u16, r: Unit) {
    if r.facing_want(ctx) != r.facing(ctx) {
        super::state::turn_step_16(ctx, slot);
        return;
    }
    super::ops::advance_frame_b(ctx, slot);
    let id = r.order_target(ctx);
    if buildings::is_complete_reg(ctx, id) & 0xff != 0
        && buildings::alternate_progress_reg(ctx, r.order_target(ctx)) as u16 == 0
    {
        builder_done(ctx, slot, r);
        return;
    }
    let n = r.counter(ctx);
    if n != 0 {
        r.set_counter(ctx, n - 1);
    }
    if r.counter(ctx) != 0 || r.frame(ctx) != 2 {
        return;
    }
    let ahead = tiles::step(ctx, r.tile(ctx) as u32, r.facing(ctx));
    let code = if rng::rand(ctx) & 1 == 0 { 0xf } else { 0x10 };
    effect(ctx, code, ahead as u16, 0, [0; 5]);
    let id = r.order_target(ctx);
    if buildings::alternate_progress_reg(ctx, id) as u16 != 0 {
        buildings::events::lower_alternate_progress(ctx, r.order_target(ctx));
    } else {
        buildings::events::construct(ctx, r.order_target(ctx) as u32, r.owner(ctx), r.kind(ctx));
    }
    r.set_counter(ctx, 0x14);
    if r.owner(ctx) == LIST_OWNER.get(ctx) {
        tile_sound(ctx, slot, r, 0x2500);
    }
}

fn builder_done(ctx: &mut Ctx, slot: u16, r: Unit) {
    if r.site_kind(ctx) == 9 && r.waypoint_count(ctx) != 0 {
        pop_waypoint(ctx, slot, r, 0xb, true);
        return;
    }
    if LIST_OWNER.get(ctx) == r.owner(ctx) {
        tile_sound(ctx, slot, r, 0x1200);
    }
    r.set_site_kind(ctx, 0xff);
    r.set_work_tile(ctx, 0xffff);
    set_state_and_deselect(ctx, slot, r, 7);
    let back = r.next_tile(ctx);
    set_tile_7e_and_deselect(ctx, slot, back);
    r.set_order_state(ctx, 0);
}

/// Guest `0x44b5f5`: a unit of type 6 (tends another unit, +0xc0) or 7 (works on a building, +0xc0)
/// at its work site. Phase 0 in state 0xf: a type 6 unit follows its patient's tile; next to the
/// target (and at rest) it starts phase 1 facing the patient's tile or the building's centre,
/// else it runs [`order_step`]. Phase 1: turns to its heading, then advances its frame (type 6
/// units draw a random number first while +0xa4 is 2) and finishes when the building is complete
/// (and has no alternate progress) or the patient has half its maximum (+8 of the stats record)
/// or more; otherwise the counter (+0x8b) runs down and at 0 with +0xa4 equal to 2 it starts an
/// effect ahead, raises the patient's value (+0x9a, by 2, capped) or advances the building, and
/// may start the sound 0x25. Finishing frees the unit (sound 0x15 first, state 7).
#[port(0x44b5f5, abi = "eax=slot:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn tend_step(ctx: &mut Ctx, slot: u16) {
    // Six saved registers and one local.
    ctx.with_stack(0x1c, |ctx, local| tend_body(ctx, slot, local));
}

fn tend_body(ctx: &mut Ctx, slot: u16, local: u32) {
    let r = rec(ctx, slot);
    let kind = r.kind(ctx);
    match r.phase(ctx) {
        0 => tend_start(ctx, slot, r, kind, local),
        1 => tend_work(ctx, slot, r, kind),
        _ => {}
    }
}

fn tend_start(ctx: &mut Ctx, slot: u16, r: Unit, kind: u8, local: u32) {
    if r.state(ctx) != 0xf {
        return;
    }
    if kind == 6 {
        let tile = rec(ctx, r.order_target(ctx)).tile(ctx);
        if tile != r.goal(ctx) {
            r.set_goal(ctx, tile);
            deselect_if_selected(ctx, slot);
            r.set_order_state(ctx, 0);
        }
    }
    let ready = at_rest(ctx, r)
        && (kind != 7 || buildings::area::touches_footprint(ctx, r.order_target(ctx), r.tile(ctx) as u32) & 0xff != 0)
        && (kind != 6 || super::ops::touches_footprint_reg(ctx, slot, r.order_target(ctx)) & 0xff != 0);
    if !ready {
        order_step(ctx, slot);
        return;
    }
    r.set_phase(ctx, 1);
    r.set_counter(ctx, 0x32);
    // Other types read the stale word of the local.
    if kind == 6 {
        let tile = rec(ctx, r.order_target(ctx)).next_tile(ctx);
        ctx.wr16(local, tile);
    } else if kind == 7 {
        let centre = buildings::area::occupied_centre(ctx, r.order_target(ctx)) as u16;
        ctx.wr16(local, centre);
    }
    let goal = ctx.rd16(local);
    let dir = tiles::direction(ctx, r.tile(ctx), goal);
    r.set_facing_want(ctx, dir);
}

fn tend_work(ctx: &mut Ctx, slot: u16, r: Unit, kind: u8) {
    if r.facing_want(ctx) != r.facing(ctx) {
        super::state::turn_step_16(ctx, slot);
        return;
    }
    if kind == 6 {
        let tile = rec(ctx, r.order_target(ctx)).tile(ctx);
        if tile != r.goal(ctx) {
            r.set_goal(ctx, tile);
            deselect_if_selected(ctx, slot);
            r.set_order_state(ctx, 0);
            r.set_phase(ctx, 0);
            return;
        }
    }
    if r.frame(ctx) != 2 || rng::rand(ctx).is_multiple_of(5) {
        super::ops::advance_frame_b(ctx, slot);
    }
    let done = match kind {
        7 => {
            buildings::is_complete_reg(ctx, r.order_target(ctx)) & 0xff != 0
                && buildings::alternate_progress_reg(ctx, r.order_target(ctx)) as u16 == 0
        }
        6 => {
            let patient = rec(ctx, r.order_target(ctx));
            let limit = UnitStats::at(patient.kind(ctx) as u32).max_health(ctx);
            (limit / 2) as u32 <= patient.health(ctx) as u32
        }
        _ => true,
    };
    if done {
        tend_finish(ctx, slot, r);
        return;
    }
    let n = r.counter(ctx);
    if n != 0 {
        r.set_counter(ctx, n - 1);
    }
    if r.counter(ctx) == 0 && r.frame(ctx) == 2 {
        let ahead = tiles::step(ctx, r.tile(ctx) as u32, r.facing(ctx));
        let code = if rng::rand(ctx) & 1 == 0 { 0xf } else { 0x10 };
        effect(ctx, code, ahead as u16, 0, [0; 5]);
        if kind == 6 {
            let patient = rec(ctx, r.order_target(ctx));
            let value = patient.health(ctx).wrapping_add(2);
            patient.set_health(ctx, value);
            let limit = UnitStats::at(patient.kind(ctx) as u32).max_health(ctx);
            if limit < value {
                patient.set_health(ctx, limit);
            }
        } else if kind == 7 {
            if buildings::alternate_progress_reg(ctx, r.order_target(ctx)) as u16 != 0 {
                buildings::events::lower_alternate_progress(ctx, r.order_target(ctx));
            } else {
                buildings::events::construct(ctx, r.order_target(ctx) as u32, r.owner(ctx), r.kind(ctx));
            }
        }
        r.set_counter(ctx, 0x14);
    }
    if LIST_OWNER.get(ctx) == r.owner(ctx) {
        tile_sound(ctx, slot, r, 0x2500);
    }
}

fn tend_finish(ctx: &mut Ctx, slot: u16, r: Unit) {
    if LIST_OWNER.get(ctx) == r.owner(ctx) {
        sound::release_channel_at_jump(ctx, r.index_place());
        tile_sound(ctx, slot, r, 0x1500);
    }
    r.set_site_kind(ctx, 0xff);
    r.set_work_tile(ctx, 0xffff);
    set_state_and_deselect(ctx, slot, r, 7);
    let back = r.next_tile(ctx);
    set_tile_7e_and_deselect(ctx, slot, back);
}

/// Advances the animation of unit `slot` by one tick: types 0 to 0xf and 0x12 to 0x19 count the
/// frame byte (+0xa9) to the limit (+0xa7), then step the cycle (+0xa4) modulo +0xa5 (a zero
/// divisor is a divide error, as in the original); type 0x11 drifts its mood instead.
fn animate(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    match r.kind(ctx) {
        0x11 => super::events::drift_mood(ctx, slot),
        0..=0xf | 0x12..=0x19 => {
            let frame = r.frame_ticks(ctx).wrapping_add(1);
            r.set_frame_ticks(ctx, frame);
            if frame == r.frame_delay(ctx) {
                let next = r.frame(ctx) as u32 + 1;
                let modulus = r.frames(ctx) as u32;
                assert!(modulus != 0, "divide error in the animation cycle");
                r.set_frame_ticks(ctx, 0);
                r.set_frame(ctx, (next % modulus) as u8);
            }
        }
        _ => {}
    }
}

/// Whether the tick counter is even.
fn even_tick(ctx: &Ctx) -> bool {
    TICK_COUNTER.get(ctx) & 1 == 0
}

/// Guest `0x449716`: a unit with a building (+0xc0, 0xffff for none) as its target, by type.
/// Types 0 to 10 and 0x19 walk to it: a type 8 unit of the building's own clan at a type 8
/// building takes its entry tile and state 0x15; others reaching the footprint are received
/// ([`buildings::traffic::receive_unit`]): they leave the map and the list, a trader (type 10)
/// at a barter building, or a type 10 at a type 2 building of another clan, toggles the alliance
/// and goes idle (0), other types take state 0xe at the building's centre (types other than 9 at
/// buildings other than 0x13 and 0x15 tell the AI, event 0x47, and become type 9 units); when
/// refused the unit goes idle (7). Type 0x10 units walk to the centre of the building plus one
/// tile and wait there, animating and starting the building's unit; without a building, or when
/// told to wait, they only animate. Other types enter the building like [`super::walk::enter_building_step`]
/// but start its unit directly.
#[port(0x449716, abi = "eax=eax:u32", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn building_target_step(ctx: &mut Ctx, eax: u32) {
    // Six saved registers and 0x1c bytes of locals.
    ctx.with_stack(0x34, |ctx, _| building_target_body(ctx, eax));
}

fn building_target_body(ctx: &mut Ctx, edi: u32) {
    let slot = edi as u16;
    let r = rec(ctx, slot);
    match r.kind(ctx) {
        0..=0xa | 0x19 => walk_in(ctx, slot, r, edi),
        0x10 => porter(ctx, slot, r),
        _ => enter_directly(ctx, slot, r),
    }
}

/// Types 0 to 10 and 0x19.
fn walk_in(ctx: &mut Ctx, slot: u16, r: Unit, edi: u32) {
    let bld = r.order_target(ctx);
    if bld == 0xffff {
        return;
    }
    if buildings::kind(ctx, bld) & 0xff == 8 {
        let owner = buildings::owner(ctx, bld).0 as u8;
        if owner == r.owner(ctx) {
            let sprite = buildings::area::tile_sprite(ctx, bld, slot) as u16;
            r.set_work_tile(ctx, sprite);
            r.set_goal(ctx, sprite);
            deselect_if_selected(ctx, slot);
            r.set_order_state(ctx, 0);
            set_state_and_deselect(ctx, slot, r, 0x15);
            return;
        }
    }
    if !(at_rest(ctx, r) && buildings::area::touches_footprint(ctx, bld, r.tile(ctx) as u32) & 0xff != 0) {
        if r.goal(ctx) == r.tile(ctx) {
            let centre = buildings::area::occupied_centre(ctx, bld) as u16;
            set_tile_7e_and_deselect(ctx, slot, centre);
            r.set_order_state(ctx, 0);
        }
        order_step(ctx, slot);
        return;
    }
    if buildings::traffic::receive_unit(ctx, bld as u32, slot, edi) & 0xff == 0 {
        set_state_and_deselect(ctx, slot, r, 7);
        return;
    }
    let centre = buildings::area::occupied_centre(ctx, bld) as u16;
    super::lifecycle::remove_from_map(ctx, slot);
    let kind = r.kind(ctx);
    if kind == 0xa && buildings::kind(ctx, bld) & 0xff == 0x10 {
        r.set_next_tile(ctx, centre);
        r.set_tile(ctx, centre);
        lists::leave(ctx, slot);
        crate::ai::planner::unit_event(ctx, slot, 0x44, 0);
        set_state_and_deselect(ctx, slot, r, 0);
        return;
    }
    if r.kind(ctx) == 0xa && buildings::kind(ctx, bld) & 0xff == 2 {
        let theirs = buildings::owner(ctx, bld).0 as u8;
        if theirs != r.owner(ctx) {
            diplomacy::toggle_alliance(ctx, r.owner(ctx), theirs);
            r.set_next_tile(ctx, centre);
            r.set_tile(ctx, centre);
            lists::leave(ctx, slot);
            crate::ai::planner::unit_event(ctx, slot, 0x44, 0);
            set_state_and_deselect(ctx, slot, r, 0);
            return;
        }
    }
    if r.kind(ctx) != 9 && buildings::kind(ctx, bld) & 0xff != 0x13 && buildings::kind(ctx, bld) & 0xff != 0x15 {
        crate::ai::planner::unit_event(ctx, slot, 0x47, 0);
        super::state::init_type_9(ctx, slot);
    }
    r.set_next_tile(ctx, centre);
    r.set_tile(ctx, centre);
    lists::leave(ctx, slot);
    r.set_state(ctx, 0xe);
}

/// Without a building, or waiting: leaves the list, counts the waiting time (+0xab, 0x32 makes the
/// unit idle) and animates.
fn idle_in_place(ctx: &mut Ctx, slot: u16, r: Unit) {
    lists::leave(ctx, slot);
    let wait = r.mode(ctx);
    if wait == 0x32 {
        set_state_and_deselect(ctx, slot, r, 7);
    } else if even_tick(ctx) {
        r.set_mode(ctx, wait.wrapping_add(1));
    }
    animate(ctx, slot);
}

/// Type 0x10.
fn porter(ctx: &mut Ctx, slot: u16, r: Unit) {
    let bld = r.order_target(ctx);
    if bld == 0xffff {
        idle_in_place(ctx, slot, r);
        return;
    }
    let spot = (buildings::area::occupied_centre(ctx, bld) as u16).wrapping_add(1);
    let goal = r.goal(ctx);
    if goal != r.tile(ctx) {
        order_step(ctx, slot);
        return;
    }
    if goal != spot {
        if super::orders::tile_free_reg(ctx, slot, spot as u32, 2, 0) & 0xff != 0 {
            set_tile_7e_and_deselect(ctx, slot, spot);
            r.set_order_state(ctx, 0);
        }
        return;
    }
    let kind = r.kind(ctx) as u32;
    let waits = r.byte_da(ctx) == 5 && r.health(ctx) == UnitStats::at(kind).max_health(ctx);
    if waits || buildings::owner(ctx, bld).0 as u8 != r.owner(ctx) {
        idle_in_place(ctx, slot, r);
        return;
    }
    r.set_facing_want(ctx, 5);
    super::state::turn_step_16(ctx, slot);
    if r.facing_want(ctx) != r.facing(ctx) {
        return;
    }
    lists::leave(ctx, slot);
    if even_tick(ctx) && r.mode(ctx) != 1 {
        let v = r.mode(ctx).wrapping_sub(1);
        r.set_mode(ctx, v);
    }
    animate(ctx, slot);
    if r.mode(ctx) == 1 {
        let id = r.order_target(ctx);
        if buildings::training_flag(ctx, id) & 0xff == 0 {
            buildings::orders::start_building_unit(ctx, r.order_target(ctx), slot);
        }
    }
}

/// The other types (0xb to 0xf, 0x11 to 0x18, above 0x19).
fn enter_directly(ctx: &mut Ctx, slot: u16, r: Unit) {
    let bld = r.order_target(ctx);
    if bld == 0xffff {
        return;
    }
    if r.tile(ctx) != r.goal(ctx) {
        order_step(ctx, slot);
        return;
    }
    let goal = r.goal(ctx);
    let entry = r.work_tile(ctx);
    if goal != entry {
        if super::orders::tile_free_reg(ctx, slot, entry as u32, 1, 0) & 0xff != 0 {
            set_tile_7e_and_deselect(ctx, slot, r.work_tile(ctx));
            r.set_order_state(ctx, 0);
        }
        return;
    }
    r.set_facing_want(ctx, 5);
    super::state::turn_step_16(ctx, slot);
    if r.facing_want(ctx) != r.facing(ctx) {
        return;
    }
    buildings::set_flag_75(ctx, r.order_target(ctx), 1);
    if buildings::charged_at_7(ctx, r.order_target(ctx)) & 0xff == 0 {
        return;
    }
    if buildings::orders::start_building_unit(ctx, r.order_target(ctx), slot) & 0xff != 0 {
        super::lifecycle::remove_from_map(ctx, slot);
        let centre = buildings::area::occupied_centre(ctx, r.order_target(ctx)) as u16;
        r.set_next_tile(ctx, centre);
        r.set_tile(ctx, centre);
        r.set_state(ctx, 0xe);
        lists::leave(ctx, slot);
    } else {
        set_state_and_deselect(ctx, slot, r, 7);
    }
}
