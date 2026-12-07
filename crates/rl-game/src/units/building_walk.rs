//! Unit orders that end at a building: entering one, following a leader, and the builder and
//! worker routines (P3-057). Roles of some fields are *unverified*.

use super::ops::{deselect_if_selected, set_tile_7e_and_deselect, view_loudness};
use super::walk::{active, effect, order_step, rec, set_state_and_deselect};
use crate::layout::TICK_COUNTER;
use crate::layout::units::{LIST_OWNER, UnitStats};
use crate::map::tiles;
use crate::port::{Ctx, Mem, port};
use crate::{buildings, diplomacy, lists, rng, sound};

/// Both fractional offsets (+0x86 and +0x87) are zero.
pub(super) fn at_rest(ctx: &Ctx, r: u32) -> bool {
    ctx.rd8(r + 0x86) == 0 && ctx.rd8(r + 0x87) == 0
}

/// Types 9 and 0xc of the building a unit works on.
fn wall_kind(kind: u8) -> bool {
    kind == 9 || kind == 0xc
}

/// Starts the sound `code` (the high byte of the key's low word) for unit `r` when it has none
/// running and its tile is audible. Inlined code of callers whose frames do not count the return
/// address of their calls: each call reserves it here.
pub(super) fn tile_sound(ctx: &mut Ctx, slot: u16, r: u32, code: u32) {
    let owner = LIST_OWNER.get(ctx);
    if ctx.direct(|ctx| tiles::plane_low5_clear(ctx, ctx.rd16(r + 8) as u32, owner)) & 0xff == 0 {
        return;
    }
    let loudness = ctx.direct(|ctx| view_loudness(ctx, slot));
    ctx.wr8(r + 0xf9, 0);
    if ctx.rd32(r + 0x104) == 0xffff_ffff {
        let key = (ctx.rd8(r + 1) as u32) << 16 | code;
        // The loudness is pushed as the stack argument, then the return address.
        ctx.with_stack(8, |ctx, base| {
            ctx.wr32(base.wrapping_add(4), loudness);
            sound::start_in_bank(ctx, 0x50, key, r + 0x104, 0, loudness)
        });
    }
}

/// Takes the next waypoint (+0xc4) as goal and entry tile and shifts the queue (+0xd8 entries).
/// `state` is written to +2; with `clear_building` the building (+0xc0) is forgotten too and the
/// shift is the exact one; without it the original shifts one entry too many (it reads the word
/// after the queue).
fn pop_waypoint(ctx: &mut Ctx, slot: u16, r: u32, state: u8, clear_building: bool) {
    let next = ctx.rd16(r + 0xc4);
    set_tile_7e_and_deselect(ctx, slot, next);
    ctx.wr8(r + 0x88, 0);
    ctx.wr8(r + 0x89, 0);
    if clear_building {
        ctx.wr16(r + 0xc0, 0xffff);
    }
    ctx.wr8(r + 2, state);
    ctx.wr16(r + 0xb2, next);
    let first = if clear_building { 1u32 } else { 0 };
    let mut i = first;
    while (i as u16) < ctx.rd16(r + 0xd8) {
        let at = (i as u16) as u32 * 2;
        let v = ctx.rd16(r + 0xc6 + at - first * 2);
        ctx.wr16(r + 0xc4 + at - first * 2, v);
        i += 1;
    }
    let n = ctx.rd16(r + 0xd8).wrapping_sub(1);
    ctx.wr16(r + 0xd8, n);
}

/// Guest `0x44a2ed`: a unit of type 0 to 10 or 0x19 that follows another unit (+0xb8). Away from
/// it the unit runs [`order_step`] (taking the follower's position as goal when it has none);
/// next to it, an active leader lets it join ([`super::events::join_leader`]): the unit leaves
/// the map and its list, takes the leader's tile and enters state 0xe; otherwise it goes idle (7).
#[port(0x44a2ed, abi = "eax=slot:u16", check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn follow_step(ctx: &mut Ctx, slot: u16) {
    // Five saved registers and one local.
    ctx.with_stack(0x18, |ctx, _| ctx.direct(|ctx| follow_step_body(ctx, slot)));
}

fn follow_step_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let kind = ctx.rd8(r + 1);
    if !(kind <= 0xa || kind == 0x19) {
        return;
    }
    let leader = ctx.rd16(r + 0xb8);
    if super::ops::touches_footprint_reg(ctx, slot, leader) & 0xff == 0 {
        if ctx.rd16(r + 0x7e) == ctx.rd16(r + 8) {
            let t = ctx.rd16(rec(ctx, leader) + 0x7c);
            set_tile_7e_and_deselect(ctx, slot, t);
            ctx.wr8(r + 0x88, 0);
        }
        order_step(ctx, slot);
        return;
    }
    let leader = ctx.rd16(r + 0xb8);
    if active(ctx, rec(ctx, leader)) && super::events::join_leader(ctx, leader, slot) & 0xff != 0 {
        super::lifecycle::remove_from_map(ctx, slot);
        let leader = ctx.rd16(r + 0xb8);
        let t = ctx.rd16(rec(ctx, leader) + 0x7c);
        ctx.wr16(r + 0x7c, t);
        ctx.wr16(r + 0x7e, t);
        ctx.wr16(r + 8, t);
        ctx.wr8(r + 2, 0xe);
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
    if ctx.rd8(r + 1) != 0xe {
        return;
    }
    match ctx.rd8(r + 0x89) {
        0 => {
            if ctx.rd16(r + 8) != ctx.rd16(r + 0x7e) || !at_rest(ctx, r) {
                order_step(ctx, slot);
            } else if ctx.rd16(r + 8) == ctx.rd16(r + 0xb2) {
                ctx.wr8(r + 0x89, 1);
                ctx.wr8(r + 0x8b, 0x14);
                ctx.wr8(r + 0xa9, 0);
                ctx.wr8(r + 0xa4, 0);
            } else if ctx.rd16(r + 0xd8) == 0 || ctx.rd8(r + 0xda) == 0 {
                set_state_and_deselect(ctx, slot, r, 7);
                ctx.wr8(r + 0x88, 0);
            } else {
                pop_waypoint(ctx, slot, r, 0x16, false);
            }
        }
        1 => {
            super::ops::advance_frame_b(ctx, slot);
            if ctx.rd8(r + 0x8b) == 0x14 {
                let owner = ctx.rd8(r);
                crate::map::set_class_and_aux(ctx, owner, ctx.rd16(r + 8));
                let n = ctx.rd8(r + 0xda);
                if n != 0 {
                    ctx.wr8(r + 0xda, n - 1);
                }
                tile_sound(ctx, slot, r, 0x2300);
            }
            let n = ctx.rd8(r + 0x8b).wrapping_sub(1);
            ctx.wr8(r + 0x8b, n);
            if n != 0 {
                return;
            }
            if ctx.rd16(r + 0xd8) == 0 {
                set_state_and_deselect(ctx, slot, r, 7);
                let back = ctx.rd16(r + 0x7c);
                set_tile_7e_and_deselect(ctx, slot, back);
                ctx.wr8(r + 0x88, 0);
            } else {
                pop_waypoint(ctx, slot, r, 0x16, false);
            }
        }
        _ => {}
    }
}

/// Forgets the building a unit worked on (+0xbe, +0xb2, +0xc0), clears its phase and sets state 7
/// for an active unit; the order state (+0x88) is cleared.
fn give_up(ctx: &mut Ctx, slot: u16, r: u32) {
    ctx.wr8(r + 0xbe, 0xff);
    ctx.wr16(r + 0xb2, 0xffff);
    ctx.wr16(r + 0xc0, 0xffff);
    ctx.wr8(r + 0x89, 0);
    set_state_and_deselect(ctx, slot, r, 7);
    ctx.wr8(r + 0x88, 0);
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
    if ctx.rd8(r + 1) != 7 {
        return;
    }
    match ctx.rd8(r + 0x89) {
        0 => builder_start(ctx, slot, r),
        1 => builder_work(ctx, slot, r),
        _ => {}
    }
}

fn builder_start(ctx: &mut Ctx, slot: u16, r: u32) {
    match ctx.rd8(r + 2) {
        0xb => builder_site(ctx, slot, r),
        0xf => {
            if !at_rest(ctx, r)
                || ctx.direct(|ctx| buildings::area::touches_footprint(ctx, ctx.rd16(r + 0xc0), ctx.rd16(r + 8) as u32))
                    & 0xff
                    == 0
            {
                ctx.direct(|ctx| order_step(ctx, slot));
                return;
            }
            ctx.wr8(r + 0x89, 1);
            ctx.wr8(r + 0x8b, 0x32);
            let centre = ctx.direct(|ctx| buildings::area::occupied_centre(ctx, ctx.rd16(r + 0xc0))) as u16;
            let dir = ctx.direct(|ctx| tiles::direction(ctx, ctx.rd16(r + 8), centre));
            ctx.wr8(r + 0x90, dir);
        }
        _ => {}
    }
}

fn builder_site(ctx: &mut Ctx, slot: u16, r: u32) {
    let tile = ctx.rd16(r + 8);
    if wall_kind(ctx.rd8(r + 0xbe)) && tile == ctx.rd16(r + 0xb2) && at_rest(ctx, r) {
        let n = ctx.direct(|ctx| super::footprint::free_neighbour_flag1(ctx, slot, tile)) as u16;
        if n != 0xffff {
            set_tile_7e_and_deselect(ctx, slot, n);
            ctx.wr8(r + 0x88, 0);
        }
    }
    let wall = wall_kind(ctx.rd8(r + 0xbe));
    if ctx.rd16(r + 0x7e) != ctx.rd16(r + 8) && !wall {
        ctx.direct(|ctx| order_step(ctx, slot));
        return;
    }
    if wall {
        let entry = ctx.rd16(r + 0xb2);
        if ctx.rd16(r + 8) == entry || ctx.direct(|ctx| super::ops::near_tile_reg(ctx, slot, entry)) & 0xff == 0 {
            ctx.direct(|ctx| order_step(ctx, slot));
            return;
        }
    }
    if !at_rest(ctx, r) {
        ctx.direct(|ctx| order_step(ctx, slot));
        return;
    }
    let kind = ctx.rd8(r + 0xbe);
    let arrived = ctx.rd16(r + 8) == ctx.rd16(r + 0xb2)
        || (wall_kind(kind) && ctx.direct(|ctx| super::ops::near_tile_reg(ctx, slot, ctx.rd16(r + 0xb2))) & 0xff != 0);
    if !arrived {
        if kind == 9 && ctx.rd16(r + 0xd8) != 0 {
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
        ctx.rd16(r + 0xb2)
    } else {
        ctx.rd16(r + 8).wrapping_add(ctx.direct(|ctx| buildings::type_flags(ctx, kind)) as u16)
    };
    if ctx.direct(|ctx| buildings::placement::leaves_room_for(ctx, kind, at as u32, slot)) & 0xff != 0 {
        let clan = ctx.rd8(r);
        let id = ctx.direct(|ctx| buildings::founding::found(ctx, at as u32, kind, clan)) as u16;
        ctx.wr16(r + 0xc0, id);
        if id != 0xffff {
            ctx.wr8(r + 0x89, 1);
            ctx.wr8(r + 0x8b, 0x14);
            ctx.wr8(r + 0xa9, 0);
            ctx.wr8(r + 0xa4, 0);
            let dir = if kind == 0x11 {
                7
            } else if wall_kind(kind) {
                ctx.direct(|ctx| tiles::direction(ctx, ctx.rd16(r + 8), at))
            } else {
                3
            };
            ctx.wr8(r + 0x90, dir);
        } else {
            set_state_and_deselect(ctx, slot, r, 7);
        }
    } else if ctx.rd8(r + 0xbe) == 9 {
        if ctx.rd16(r + 0xd8) != 0 {
            pop_waypoint(ctx, slot, r, 0xb, true);
        } else {
            give_up(ctx, slot, r);
        }
    }
}

fn builder_work(ctx: &mut Ctx, slot: u16, r: u32) {
    if ctx.rd8(r + 0x90) != ctx.rd8(r + 0x91) {
        ctx.direct(|ctx| super::state::turn_step_16(ctx, slot));
        return;
    }
    ctx.direct(|ctx| super::ops::advance_frame_b(ctx, slot));
    let id = ctx.rd16(r + 0xc0);
    if ctx.direct(|ctx| buildings::is_complete_reg(ctx, id)) & 0xff != 0
        && ctx.direct(|ctx| buildings::alternate_progress_reg(ctx, ctx.rd16(r + 0xc0))) as u16 == 0
    {
        builder_done(ctx, slot, r);
        return;
    }
    let n = ctx.rd8(r + 0x8b);
    if n != 0 {
        ctx.wr8(r + 0x8b, n - 1);
    }
    if ctx.rd8(r + 0x8b) != 0 || ctx.rd8(r + 0xa4) != 2 {
        return;
    }
    let ahead = ctx.direct(|ctx| tiles::step(ctx, ctx.rd16(r + 8) as u32, ctx.rd8(r + 0x91)));
    let code = if ctx.direct(|ctx| rng::rand(ctx)) & 1 == 0 { 0xf } else { 0x10 };
    effect(ctx, code, ahead as u16, 0, [0; 5]);
    let id = ctx.rd16(r + 0xc0);
    if ctx.direct(|ctx| buildings::alternate_progress_reg(ctx, id)) as u16 != 0 {
        ctx.direct(|ctx| buildings::events::lower_alternate_progress(ctx, ctx.rd16(r + 0xc0)));
    } else {
        ctx.direct(|ctx| buildings::events::advance_construction(ctx, ctx.rd16(r + 0xc0) as u32));
    }
    ctx.wr8(r + 0x8b, 0x14);
    if ctx.rd8(r) == LIST_OWNER.get(ctx) {
        tile_sound(ctx, slot, r, 0x2500);
    }
}

fn builder_done(ctx: &mut Ctx, slot: u16, r: u32) {
    if ctx.rd8(r + 0xbe) == 9 && ctx.rd16(r + 0xd8) != 0 {
        pop_waypoint(ctx, slot, r, 0xb, true);
        return;
    }
    if LIST_OWNER.get(ctx) == ctx.rd8(r) {
        tile_sound(ctx, slot, r, 0x1200);
    }
    ctx.wr8(r + 0xbe, 0xff);
    ctx.wr16(r + 0xb2, 0xffff);
    set_state_and_deselect(ctx, slot, r, 7);
    let back = ctx.rd16(r + 0x7c);
    set_tile_7e_and_deselect(ctx, slot, back);
    ctx.wr8(r + 0x88, 0);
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
    let kind = ctx.rd8(r + 1);
    match ctx.rd8(r + 0x89) {
        0 => tend_start(ctx, slot, r, kind, local),
        1 => tend_work(ctx, slot, r, kind),
        _ => {}
    }
}

fn tend_start(ctx: &mut Ctx, slot: u16, r: u32, kind: u8, local: u32) {
    if ctx.rd8(r + 2) != 0xf {
        return;
    }
    if kind == 6 {
        let tile = ctx.rd16(rec(ctx, ctx.rd16(r + 0xc0)) + 8);
        if tile != ctx.rd16(r + 0x7e) {
            ctx.wr16(r + 0x7e, tile);
            deselect_if_selected(ctx, slot);
            ctx.wr8(r + 0x88, 0);
        }
    }
    let ready = at_rest(ctx, r)
        && (kind != 7
            || ctx.direct(|ctx| buildings::area::touches_footprint(ctx, ctx.rd16(r + 0xc0), ctx.rd16(r + 8) as u32))
                & 0xff
                != 0)
        && (kind != 6
            || ctx.direct(|ctx| super::ops::touches_footprint_reg(ctx, slot, ctx.rd16(r + 0xc0))) & 0xff != 0);
    if !ready {
        ctx.direct(|ctx| order_step(ctx, slot));
        return;
    }
    ctx.wr8(r + 0x89, 1);
    ctx.wr8(r + 0x8b, 0x32);
    // Other types read the stale word of the local.
    if kind == 6 {
        let tile = ctx.rd16(rec(ctx, ctx.rd16(r + 0xc0)) + 0x7c);
        ctx.wr16(local, tile);
    } else if kind == 7 {
        let centre = ctx.direct(|ctx| buildings::area::occupied_centre(ctx, ctx.rd16(r + 0xc0))) as u16;
        ctx.wr16(local, centre);
    }
    let goal = ctx.rd16(local);
    let dir = ctx.direct(|ctx| tiles::direction(ctx, ctx.rd16(r + 8), goal));
    ctx.wr8(r + 0x90, dir);
}

fn tend_work(ctx: &mut Ctx, slot: u16, r: u32, kind: u8) {
    if ctx.rd8(r + 0x90) != ctx.rd8(r + 0x91) {
        ctx.direct(|ctx| super::state::turn_step_16(ctx, slot));
        return;
    }
    if kind == 6 {
        let tile = ctx.rd16(rec(ctx, ctx.rd16(r + 0xc0)) + 8);
        if tile != ctx.rd16(r + 0x7e) {
            ctx.wr16(r + 0x7e, tile);
            deselect_if_selected(ctx, slot);
            ctx.wr8(r + 0x88, 0);
            ctx.wr8(r + 0x89, 0);
            return;
        }
    }
    if ctx.rd8(r + 0xa4) != 2 || ctx.direct(|ctx| rng::rand(ctx)).is_multiple_of(5) {
        ctx.direct(|ctx| super::ops::advance_frame_b(ctx, slot));
    }
    let done = match kind {
        7 => {
            ctx.direct(|ctx| buildings::is_complete_reg(ctx, ctx.rd16(r + 0xc0))) & 0xff != 0
                && ctx.direct(|ctx| buildings::alternate_progress_reg(ctx, ctx.rd16(r + 0xc0))) as u16 == 0
        }
        6 => {
            let patient = rec(ctx, ctx.rd16(r + 0xc0));
            let limit = UnitStats::at(ctx.rd8(patient + 1) as u32).unknown_8(ctx);
            (limit / 2) as u32 <= ctx.rd16(patient + 0x9a) as u32
        }
        _ => true,
    };
    if done {
        tend_finish(ctx, slot, r);
        return;
    }
    let n = ctx.rd8(r + 0x8b);
    if n != 0 {
        ctx.wr8(r + 0x8b, n - 1);
    }
    if ctx.rd8(r + 0x8b) == 0 && ctx.rd8(r + 0xa4) == 2 {
        let ahead = ctx.direct(|ctx| tiles::step(ctx, ctx.rd16(r + 8) as u32, ctx.rd8(r + 0x91)));
        let code = if ctx.direct(|ctx| rng::rand(ctx)) & 1 == 0 { 0xf } else { 0x10 };
        effect(ctx, code, ahead as u16, 0, [0; 5]);
        if kind == 6 {
            let patient = rec(ctx, ctx.rd16(r + 0xc0));
            let value = ctx.rd16(patient + 0x9a).wrapping_add(2);
            ctx.wr16(patient + 0x9a, value);
            let limit = UnitStats::at(ctx.rd8(patient + 1) as u32).unknown_8(ctx);
            if limit < value {
                ctx.wr16(patient + 0x9a, limit);
            }
        } else if kind == 7 {
            if ctx.direct(|ctx| buildings::alternate_progress_reg(ctx, ctx.rd16(r + 0xc0))) as u16 != 0 {
                ctx.direct(|ctx| buildings::events::lower_alternate_progress(ctx, ctx.rd16(r + 0xc0)));
            } else {
                ctx.direct(|ctx| buildings::events::advance_construction(ctx, ctx.rd16(r + 0xc0) as u32));
            }
        }
        ctx.wr8(r + 0x8b, 0x14);
    }
    if LIST_OWNER.get(ctx) == ctx.rd8(r) {
        tile_sound(ctx, slot, r, 0x2500);
    }
}

fn tend_finish(ctx: &mut Ctx, slot: u16, r: u32) {
    if LIST_OWNER.get(ctx) == ctx.rd8(r) {
        ctx.direct(|ctx| sound::release_channel_at_jump(ctx, r + 0x104));
        tile_sound(ctx, slot, r, 0x1500);
    }
    ctx.wr8(r + 0xbe, 0xff);
    ctx.wr16(r + 0xb2, 0xffff);
    set_state_and_deselect(ctx, slot, r, 7);
    let back = ctx.rd16(r + 0x7c);
    set_tile_7e_and_deselect(ctx, slot, back);
}

/// Advances the animation of unit `slot` by one tick: types 0 to 0xf and 0x12 to 0x19 count the
/// frame byte (+0xa9) to the limit (+0xa7), then step the cycle (+0xa4) modulo +0xa5 (a zero
/// divisor is a divide error, as in the original); type 0x11 drifts its mood instead.
fn animate(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    match ctx.rd8(r + 1) {
        0x11 => super::events::drift_mood(ctx, slot),
        0..=0xf | 0x12..=0x19 => {
            let frame = ctx.rd8(r + 0xa9).wrapping_add(1);
            ctx.wr8(r + 0xa9, frame);
            if frame == ctx.rd8(r + 0xa7) {
                let next = ctx.rd8(r + 0xa4) as u32 + 1;
                let modulus = ctx.rd8(r + 0xa5) as u32;
                assert!(modulus != 0, "divide error in the animation cycle");
                ctx.wr8(r + 0xa9, 0);
                ctx.wr8(r + 0xa4, (next % modulus) as u8);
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
    ctx.with_stack(0x34, |ctx, _| ctx.direct(|ctx| building_target_body(ctx, eax)));
}

fn building_target_body(ctx: &mut Ctx, edi: u32) {
    let slot = edi as u16;
    let r = rec(ctx, slot);
    match ctx.rd8(r + 1) {
        0..=0xa | 0x19 => walk_in(ctx, slot, r, edi),
        0x10 => porter(ctx, slot, r),
        _ => enter_directly(ctx, slot, r),
    }
}

/// Types 0 to 10 and 0x19.
fn walk_in(ctx: &mut Ctx, slot: u16, r: u32, edi: u32) {
    let bld = ctx.rd16(r + 0xc0);
    if bld == 0xffff {
        return;
    }
    if buildings::kind(ctx, bld) & 0xff == 8 {
        let owner = buildings::owner(ctx, bld).0 as u8;
        if owner == ctx.rd8(r) {
            let sprite = buildings::area::tile_sprite(ctx, bld, slot) as u16;
            ctx.wr16(r + 0xb2, sprite);
            ctx.wr16(r + 0x7e, sprite);
            deselect_if_selected(ctx, slot);
            ctx.wr8(r + 0x88, 0);
            set_state_and_deselect(ctx, slot, r, 0x15);
            return;
        }
    }
    if !(at_rest(ctx, r) && buildings::area::touches_footprint(ctx, bld, ctx.rd16(r + 8) as u32) & 0xff != 0) {
        if ctx.rd16(r + 0x7e) == ctx.rd16(r + 8) {
            let centre = buildings::area::occupied_centre(ctx, bld) as u16;
            set_tile_7e_and_deselect(ctx, slot, centre);
            ctx.wr8(r + 0x88, 0);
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
    let kind = ctx.rd8(r + 1);
    if kind == 0xa && buildings::kind(ctx, bld) & 0xff == 0x10 {
        ctx.wr16(r + 0x7c, centre);
        ctx.wr16(r + 8, centre);
        lists::leave(ctx, slot);
        crate::ai::planner::unit_event(ctx, slot, 0x44, 0);
        set_state_and_deselect(ctx, slot, r, 0);
        return;
    }
    if ctx.rd8(r + 1) == 0xa && buildings::kind(ctx, bld) & 0xff == 2 {
        let theirs = buildings::owner(ctx, bld).0 as u8;
        if theirs != ctx.rd8(r) {
            diplomacy::toggle_alliance(ctx, ctx.rd8(r), theirs);
            ctx.wr16(r + 0x7c, centre);
            ctx.wr16(r + 8, centre);
            lists::leave(ctx, slot);
            crate::ai::planner::unit_event(ctx, slot, 0x44, 0);
            set_state_and_deselect(ctx, slot, r, 0);
            return;
        }
    }
    if ctx.rd8(r + 1) != 9 && buildings::kind(ctx, bld) & 0xff != 0x13 && buildings::kind(ctx, bld) & 0xff != 0x15 {
        crate::ai::planner::unit_event(ctx, slot, 0x47, 0);
        super::state::init_type_9(ctx, slot);
    }
    ctx.wr16(r + 0x7c, centre);
    ctx.wr16(r + 8, centre);
    lists::leave(ctx, slot);
    ctx.wr8(r + 2, 0xe);
}

/// Without a building, or waiting: leaves the list, counts the waiting time (+0xab, 0x32 makes the
/// unit idle) and animates.
fn idle_in_place(ctx: &mut Ctx, slot: u16, r: u32) {
    lists::leave(ctx, slot);
    let wait = ctx.rd8(r + 0xab);
    if wait == 0x32 {
        set_state_and_deselect(ctx, slot, r, 7);
    } else if even_tick(ctx) {
        ctx.wr8(r + 0xab, wait.wrapping_add(1));
    }
    animate(ctx, slot);
}

/// Type 0x10.
fn porter(ctx: &mut Ctx, slot: u16, r: u32) {
    let bld = ctx.rd16(r + 0xc0);
    if bld == 0xffff {
        idle_in_place(ctx, slot, r);
        return;
    }
    let spot = (buildings::area::occupied_centre(ctx, bld) as u16).wrapping_add(1);
    let goal = ctx.rd16(r + 0x7e);
    if goal != ctx.rd16(r + 8) {
        order_step(ctx, slot);
        return;
    }
    if goal != spot {
        if super::orders::tile_free_reg(ctx, slot, spot as u32, 2, 0) & 0xff != 0 {
            set_tile_7e_and_deselect(ctx, slot, spot);
            ctx.wr8(r + 0x88, 0);
        }
        return;
    }
    let kind = ctx.rd8(r + 1) as u32;
    let waits = ctx.rd8(r + 0xda) == 5 && ctx.rd16(r + 0x9a) == UnitStats::at(kind).unknown_8(ctx);
    if waits || buildings::owner(ctx, bld).0 as u8 != ctx.rd8(r) {
        idle_in_place(ctx, slot, r);
        return;
    }
    ctx.wr8(r + 0x90, 5);
    super::state::turn_step_16(ctx, slot);
    if ctx.rd8(r + 0x90) != ctx.rd8(r + 0x91) {
        return;
    }
    lists::leave(ctx, slot);
    if even_tick(ctx) && ctx.rd8(r + 0xab) != 1 {
        let v = ctx.rd8(r + 0xab).wrapping_sub(1);
        ctx.wr8(r + 0xab, v);
    }
    animate(ctx, slot);
    if ctx.rd8(r + 0xab) == 1 {
        let id = ctx.rd16(r + 0xc0);
        if buildings::training_flag(ctx, id) & 0xff == 0 {
            buildings::orders::start_building_unit(ctx, ctx.rd16(r + 0xc0), slot);
        }
    }
}

/// The other types (0xb to 0xf, 0x11 to 0x18, above 0x19).
fn enter_directly(ctx: &mut Ctx, slot: u16, r: u32) {
    let bld = ctx.rd16(r + 0xc0);
    if bld == 0xffff {
        return;
    }
    if ctx.rd16(r + 8) != ctx.rd16(r + 0x7e) {
        order_step(ctx, slot);
        return;
    }
    let goal = ctx.rd16(r + 0x7e);
    let entry = ctx.rd16(r + 0xb2);
    if goal != entry {
        if super::orders::tile_free_reg(ctx, slot, entry as u32, 1, 0) & 0xff != 0 {
            set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0xb2));
            ctx.wr8(r + 0x88, 0);
        }
        return;
    }
    ctx.wr8(r + 0x90, 5);
    super::state::turn_step_16(ctx, slot);
    if ctx.rd8(r + 0x90) != ctx.rd8(r + 0x91) {
        return;
    }
    buildings::set_flag_75(ctx, ctx.rd16(r + 0xc0), 1);
    if buildings::charged_at_7(ctx, ctx.rd16(r + 0xc0)) & 0xff == 0 {
        return;
    }
    if buildings::orders::start_building_unit(ctx, ctx.rd16(r + 0xc0), slot) & 0xff != 0 {
        super::lifecycle::remove_from_map(ctx, slot);
        let centre = buildings::area::occupied_centre(ctx, ctx.rd16(r + 0xc0)) as u16;
        ctx.wr16(r + 0x7c, centre);
        ctx.wr16(r + 8, centre);
        ctx.wr8(r + 2, 0xe);
        lists::leave(ctx, slot);
    } else {
        set_state_and_deselect(ctx, slot, r, 7);
    }
}
