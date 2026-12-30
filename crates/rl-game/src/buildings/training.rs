//! What a building does with the units of its group list each tick (P3-039): sending a unit out
//! to a free tile, feeding the group's units, and the step of the building types that train a
//! unit (a charge phase, a food-paid progress phase and a hand-over phase). Roles of some
//! fields are *unverified*.

use crate::buildings::area::{free_tile_near_corner, pick_clear_tile};
use crate::buildings::corner_tile;
use crate::buildings::upkeep::{pay_food_for_target, pay_food_for_unit, progress_steps, refresh_fill};
use crate::economy::stock;
use crate::groups;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, BuildingType, EXTENT_ADJUST, UNAFFORDED_A, UNAFFORDED_B};
use crate::layout::units::Unit;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::units::{self, lifecycle, ops, orders, records, state};

/// Guest `0x41da6f`: puts a tile in front of building `id` (for type 5 the tile
/// [`pick_clear_tile`] stores at +0x7c; for the others the free tile near the corner, stored at
/// +0x7c, with the corner tile kept for later) and takes the first unit out of the group list
/// at +0xc (the entries are tried in order; the first removed one counts): the unit is
/// teleported to the corner tile (a stale stack word for type 5, as in the original), sent to
/// the free tile and returned; 0xffff when the list yields none. An entry without a unit is taken
/// off and the one that moves into its place is passed over, except with fix C32.
#[port(0x41da6f, abi = "eax=id:u16, edi=edi:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn send_group_unit(ctx: &mut Ctx, id: u16, edi: u32) -> u32 {
    // Six saved registers and 8 bytes of locals; the calls push their own return address.
    ctx.with_stack(0x20, |ctx, frame| {
        let b = Building::at(id as u32);
        let esi = id as u32;
        if b.kind(ctx) == 5 {
            pick_clear_tile(ctx, id);
        } else {
            let tile = free_tile_near_corner(ctx, id, esi, edi);
            b.set_field_7c(ctx, tile as u16);
            let corner = corner_tile(ctx, id, esi, edi);
            ctx.wr32(frame + 4, corner);
        }
        let list = b.members();
        let n = groups::len_reg(ctx, list);
        ctx.wr32(frame, n);
        let c32 = ctx.rules().has(Fix::C32);
        let mut i = 0u16;
        while i < ctx.rd16(frame) {
            // Whatever is taken off, the next entry is the first then.
            let unit = groups::remove_at(ctx, list, if c32 { 0 } else { i });
            if unit != 0xffff {
                state::commit_word_76(ctx, unit);
                let corner = ctx.rd16(frame + 4);
                lifecycle::teleport(ctx, unit, corner);
                let tile = b.field_7c(ctx);
                orders::send_to(ctx, unit, tile);
                return unit as u32;
            }
            i = i.wrapping_add(1);
        }
        0xffff
    })
}

/// Guest `0x424c2e`: every 75 ticks, for each kind-1 entry of the group list of building `id`
/// whose unit class (`class_b`) is set and whose word at +0x9a is below its first stat word:
/// the building pays food for the unit; when the word then equals the stat word (or the
/// owner's [`UNAFFORDED_B`] flag is set) the unit is taken out of the list, teleported to the
/// corner tile, sent to the free tile ([`free_tile_near_corner`], stored at +0x7c) and the
/// flag cleared. The list is walked by index without allowing for the removal.
#[port(0x424c2e, abi = "eax=id:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn feed_group_units(ctx: &mut Ctx, id: u16) {
    // Six saved registers, a local, the saved EAX and the return address of the calls.
    ctx.with_stack(0x24, |ctx, _| {
        let b = Building::at(id as u32);
        let list = b.members();
        let n = groups::len_reg(ctx, list) as u16;
        if !TICK_COUNTER.get(ctx).is_multiple_of(0x4b) {
            return;
        }
        let mut si = 0u16;
        while si < n {
            let idx = si;
            si = si.wrapping_add(1);
            if groups::kind_at(ctx, list, idx) & 0xff != 1 {
                continue;
            }
            let unit = groups::value_at(ctx, list, idx) as u16;
            let kind = units::kind(ctx, unit).0 & 0xff;
            if units::kinds::class_b(ctx, kind) & 0xff == 0 {
                continue;
            }
            let have = state::word_9a(ctx, unit) as u16;
            if have >= records::stat_word_4(ctx, unit) {
                continue;
            }
            pay_food_for_unit(ctx, id, unit);
            let have = state::word_9a(ctx, unit) as u16;
            let owner = b.owner(ctx);
            if have != records::stat_word_4(ctx, unit) && UNAFFORDED_B.get(ctx, owner as u32) == 0 {
                continue;
            }
            let removed = groups::remove_at(ctx, list, idx);
            let tile = free_tile_near_corner(ctx, id, idx as u32, list.address(ctx));
            b.set_field_7c(ctx, tile as u16);
            let corner = corner_tile(ctx, id, idx as u32, list.address(ctx)) & 0xffff;
            lifecycle::teleport(ctx, removed, corner as u16);
            let tile = b.field_7c(ctx);
            orders::send_to(ctx, removed, tile);
            UNAFFORDED_B.set(ctx, b.owner(ctx) as u32, 0);
        }
    });
}

fn unit_rec(ctx: &Ctx, unit: u16) -> Unit {
    crate::layout::units::unit(ctx, unit as u32)
}

/// The progress a training building gains from its group: the number of its kind-1 entries of
/// value 9 divided by the extent of its type (less 1 for type 0xe, less [`EXTENT_ADJUST`] for
/// type 0x13), times 10 for type 0xe and 100 otherwise, cut at the point and kept in 16 bits.
/// A division by zero gives the x87's "integer indefinite", whose low half is 0.
fn progress_gain(ctx: &mut Ctx, b: Building) -> u32 {
    let count = groups::count_matching(ctx, b.members(), 1, 9) & 0xffff;
    let kind = b.kind(ctx);
    let extent = BuildingType::at(kind as u32).extent(ctx);
    let denom = match kind {
        0xe => extent.wrapping_sub(1),
        0x13 => extent.wrapping_sub(EXTENT_ADJUST.get(ctx)),
        _ => extent,
    };
    let scale = if kind == 0xe { 10.0 } else { 100.0 };
    let v = count as f64 / denom as f64 * scale;
    let int = if v.is_nan() || v.abs() >= 2147483648.0 { i32::MIN } else { v.trunc() as i32 };
    (int as u32) & 0xffff
}

/// Adds the gain to the progress at +0x8c (and 0x12c more), then stores the progress steps for
/// the building's unit (+0x88) in the word at +0x9a of its record.
fn advance(ctx: &mut Ctx, id: u16, b: Building) {
    let gain = progress_gain(ctx, b).wrapping_add(0x12c);
    let progress = b.training_progress(ctx).wrapping_add(gain);
    b.set_training_progress(ctx, progress);
    let unit = b.target2(ctx);
    let steps = progress_steps(ctx, id, unit as u8);
    unit_rec(ctx, unit).set_health(ctx, steps as u16);
}

/// Whether 100 times the first stat word of the building's unit is above its progress.
fn short_of_target(ctx: &mut Ctx, b: Building) -> bool {
    let unit = b.target2(ctx);
    let stat = records::stat_word_4(ctx, unit) as u32;
    stat.wrapping_mul(100) > b.training_progress(ctx)
}

/// The unit's word at +0x9a set to its first stat word.
fn store_stat(ctx: &mut Ctx, b: Building) {
    let unit = b.target2(ctx);
    let stat = records::stat_word_4(ctx, unit);
    unit_rec(ctx, unit).set_health(ctx, stat);
}

/// The end of the progress phase: the unit's word +0x9a is set unless the owner could not
/// pay, the flag is cleared and the unit faces 0xd, and the building starts charging again.
fn start_handover(ctx: &mut Ctx, b: Building) {
    let owner = b.owner(ctx) as u32;
    if UNAFFORDED_A.get(ctx, owner) == 0 {
        store_stat(ctx, b);
    }
    UNAFFORDED_A.set(ctx, b.owner(ctx) as u32, 0);
    let unit = b.target2(ctx);
    state::set_facing(ctx, unit, 0xd);
    b.set_level_rising(ctx, 1);
}

/// Whether the building is fully charged (level 7 and charging up).
fn charged(ctx: &Ctx, b: Building) -> bool {
    b.level(ctx) == 7 && b.level_rising(ctx) != 0
}

/// Whether the building has run down (level 0 and not charging).
fn drained(ctx: &Ctx, b: Building) -> bool {
    b.level(ctx) == 0 && b.level_rising(ctx) == 0
}

/// Phase 0: once charged, the word at +0x82 falls by 4 per tick until it reaches -0x50; then
/// the charging flag clears and the phase moves on.
fn phase_charge(ctx: &mut Ctx, b: Building) {
    if !charged(ctx, b) {
        return;
    }
    if (b.field_82(ctx) as i16) <= -0x50 {
        b.set_level_rising(ctx, 0);
        let phase = b.field_7e(ctx).wrapping_add(1);
        b.set_field_7e(ctx, phase);
    } else {
        let v = b.field_82(ctx).wrapping_sub(4);
        b.set_field_82(ctx, v);
    }
}

/// Phase 1 of the two simple types (0xb and 0xd): the progress phase. `pay` says whether the
/// owner pays food for the step; `shift` is what the finished phase adds to the word at +0x80.
fn phase_progress_simple(ctx: &mut Ctx, id: u16, b: Building, pay: bool, shift: u16) {
    if !drained(ctx, b) {
        return;
    }
    let owner = b.owner(ctx) as u32;
    if UNAFFORDED_A.get(ctx, owner) == 0 && short_of_target(ctx, b) {
        if !TICK_COUNTER.get(ctx).is_multiple_of(0x4b) {
            return;
        }
        advance(ctx, id, b);
        if pay {
            pay_food_for_target(ctx, id);
        }
        return;
    }
    start_handover(ctx, b);
    let phase = b.field_7e(ctx).wrapping_add(1);
    b.set_field_7e(ctx, phase);
    let v = b.field_80(ctx).wrapping_add(shift);
    b.set_field_80(ctx, v);
}

/// Pays two stone for one more step of the unit's byte at +0xda and refreshes the owner's
/// storage fill level, when `every` ticks have passed.
fn pay_step(ctx: &mut Ctx, b: Building, every: u32) {
    if !TICK_COUNTER.get(ctx).is_multiple_of(every) {
        return;
    }
    let unit = b.target2(ctx);
    ops::inc_byte_da(ctx, unit);
    let owner = b.owner(ctx);
    stock::take(ctx, 2, 2, owner as u16);
    refresh_fill(ctx, owner);
}

/// Phase 1 of the types 0xc, 0xe and 0xf: like [`phase_progress_simple`] without the payment per
/// step, but a type 0xe unit whose byte at +0xda is not yet 5 first costs two stone per step.
fn phase_progress_stone(ctx: &mut Ctx, id: u16, b: Building) {
    if !drained(ctx, b) {
        return;
    }
    let owner = b.owner(ctx);
    if UNAFFORDED_A.get(ctx, owner as u32) == 0 && short_of_target(ctx, b) {
        if !TICK_COUNTER.get(ctx).is_multiple_of(0x4b) {
            return;
        }
        advance(ctx, id, b);
        return;
    }
    if UNAFFORDED_A.get(ctx, b.owner(ctx) as u32) == 0 {
        let unit = b.target2(ctx);
        if units::kind(ctx, unit).0 & 0xff == 0xe && ops::byte_da_is_5(ctx, unit) & 0xff == 0 {
            if stock::can_afford(ctx, 0, 2, 0, owner) {
                pay_step(ctx, b, 0x4b);
            } else {
                UNAFFORDED_A.set(ctx, b.owner(ctx) as u32, 1);
            }
            return;
        }
    }
    start_handover(ctx, b);
    let phase = b.field_7e(ctx).wrapping_add(1);
    b.set_field_7e(ctx, phase);
}

/// The end of a job: the building forgets its unit and target and goes back to waiting.
fn finish_job(ctx: &mut Ctx, b: Building) {
    b.set_link(ctx, 0xffff);
    b.set_tag(ctx, 0xff);
    b.set_field_7c(ctx, 0);
    b.set_field_7e(ctx, 0);
    let kind = b.kind(ctx);
    b.set_target(ctx, 0xffff);
    if kind != 0x14 {
        b.set_field_80(ctx, 0);
        b.set_field_82(ctx, 0);
    }
    b.set_training_active(ctx, 0);
    b.set_training_progress(ctx, 0);
    if b.state(ctx) != 3 {
        b.set_state(ctx, 5);
    }
}

/// Phase 2: while the tile in front is free for the unit and the building is charged, the word
/// at +0x82 climbs by 4 per tick until it reaches `limit`; then the unit is teleported there
/// and the job ends. Otherwise the unit's tile is cleared.
fn phase_handover(ctx: &mut Ctx, b: Building, limit: i16) {
    let unit = b.target2(ctx);
    let tile = b.tile(ctx).wrapping_add(0x402);
    let free = orders::tile_free_reg(ctx, unit, tile as u32, 1, 0) & 0xff != 0;
    if free && charged(ctx, b) {
        if (b.field_82(ctx) as i16) < limit {
            let v = b.field_82(ctx).wrapping_add(4);
            b.set_field_82(ctx, v);
            return;
        }
        b.set_level_rising(ctx, 0);
        lifecycle::teleport(ctx, unit, tile);
        finish_job(ctx, b);
    } else {
        crate::units::make_way::clear_tile(ctx, tile, unit);
    }
}

/// The step of the type 0x10: the progress phase and, once the target is reached, the payment of
/// two stone every 25 ticks for the unit's steps, then the end of the job.
fn step_type_10(ctx: &mut Ctx, id: u16, b: Building) {
    if short_of_target(ctx, b) {
        if !TICK_COUNTER.get(ctx).is_multiple_of(0x4b) {
            return;
        }
        advance(ctx, id, b);
        pay_food_for_target(ctx, id);
        return;
    }
    let unit = b.target2(ctx);
    if ops::byte_da_is_5(ctx, unit) & 0xff == 0 {
        let owner = b.owner(ctx);
        if stock::can_afford(ctx, 0, 2, 0, owner) {
            pay_step(ctx, b, 0x19);
        }
        return;
    }
    finish_job(ctx, b);
}

/// Guest `0x42195c`: one tick of a building whose job tag (+0x7b) is 0xb-0x10 (a unit being
/// trained, +0x88): the tag picks the kind of job and the word at +0x7e the phase (0 charging
/// down, 1 progress paid with food or stone, 2 handing the unit over). Types 0xb and 0xd pay
/// food or just advance; 0xc, 0xe and 0xf may charge stone for type 0xe units; 0x10 has no
/// phases. The game's x87 code (progress gain) is computed in `f64`.
#[port(0x42195c, abi = "eax=id:u16", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn train_step(ctx: &mut Ctx, id: u16) {
    // Six saved registers, 0x98 bytes of locals and the return address of the calls.
    ctx.with_stack(0xb4, |ctx, _| {
        let b = Building::at(id as u32);
        // The phase is read only by the tags that have phases.
        let phase = |ctx: &Ctx| b.field_7e(ctx);
        match b.tag(ctx).wrapping_sub(0xb) {
            0 => match phase(ctx) {
                0 => phase_charge(ctx, b),
                1 => phase_progress_simple(ctx, id, b, true, 2),
                2 => phase_handover(ctx, b, -0xa),
                _ => {}
            },
            2 => match phase(ctx) {
                0 => phase_charge(ctx, b),
                1 => phase_progress_simple(ctx, id, b, false, 0u16.wrapping_sub(0xc)),
                2 => phase_handover(ctx, b, -0xc),
                _ => {}
            },
            1 | 3 | 4 => match phase(ctx) {
                0 => phase_charge(ctx, b),
                1 => phase_progress_stone(ctx, id, b),
                2 => phase_handover(ctx, b, 0),
                _ => {}
            },
            5 => step_type_10(ctx, id, b),
            _ => {}
        }
    });
}
