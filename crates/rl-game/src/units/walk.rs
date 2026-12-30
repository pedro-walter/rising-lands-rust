//! A unit's death, its step-by-step walk between tiles and the order state machine that drives it
//! (P3-056). Roles of some fields are *unverified*.

use super::footprint::{occupy, vacate};
use super::ops::{deselect_if_selected, view_loudness};
use super::request::{ROUTE_TARGET, request_route};
use super::route::{ROUTE_DONE, ROUTE_RESULT, plan_route};
use crate::ai::planner::unit_event;
use crate::layout::map::{TILE_AUX_PTR, TILE_CLASS_PTR};
use crate::layout::units::{LIST_OWNER, SELECTION_FLAG_A, SELECTION_FLAG_B, UNIT_BLOCKS_PTR, Unit, UnitStats, unit};
use crate::map::{scan, tiles};
use crate::port::{Ctx, Mem, Regs, port};
use crate::{buildings, lists, minimap, rng, sound};

pub(super) fn rec(ctx: &Ctx, slot: u16) -> Unit {
    unit(ctx, slot as u32)
}

/// Whether unit `slot` is in a state other than 0 and 4.
pub(super) fn active(ctx: &Ctx, r: Unit) -> bool {
    !matches!(r.state(ctx), 0 | 4)
}

/// Guest `0x46e44c` ([`crate::projectiles::spawn`]): the effect started at `tile` with kind `code`.
pub(super) fn effect(ctx: &mut Ctx, code: u32, tile: u16, ecx: u32, stack: [u32; 5]) {
    ctx.call(0x46e44c, Regs { eax: code, edx: tile as u32, ebx: tile as u32, ecx, ..Regs::default() }, &stack);
}

/// Sets the state of unit `slot` (when active) and drops the selection when it is that unit.
pub(super) fn set_state_and_deselect(ctx: &mut Ctx, slot: u16, r: Unit, state: u8) {
    if active(ctx, r) {
        r.set_state(ctx, state);
        deselect_if_selected(ctx, slot);
    }
}

/// Takes the unit off its list and its tiles (+8 and, when different, +0x7c).
fn leave_tiles(ctx: &mut Ctx, slot: u16, r: Unit) {
    lists::leave(ctx, slot);
    let tile = r.tile(ctx) as u32;
    vacate(ctx, slot as u32, tile, 0, 0, 0, 0, 0);
    let (a, b) = (r.tile(ctx), r.next_tile(ctx));
    if a != b {
        vacate(ctx, slot as u32, b as u32, 0, 0, 0, 0, 0);
    }
}

/// Guest `0x444938`: removes unit `slot` from play. An active unit whose bit 2 of the byte at
/// +0xdc is clear: tells the AI (event 0x44), frees its sound channel, stops its sound or starts
/// the death sound for the list owner, enters state 4, drops its occupants, leaves its list and
/// tiles, and a unit of type 0xb to 0x11 starts an effect at its tile. Otherwise, with that bit
/// set: frees the sound channel, leaves list and tiles, enters state 0 when active, paints the
/// tile on the mini-map (mode 5), unwatches its disc (but for owners 200 and 4) and starts effect
/// 0x1f (only when the byte at +0x72 was set).
#[port(0x444938, abi = "eax=slot:u16", check = 0x419a_22a5, clobbers = "eax, eflags")]
pub fn kill(ctx: &mut Ctx, slot: u16) {
    ctx.with_stack(0x18, |ctx, _| kill_body(ctx, slot));
}

fn kill_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let bit2 = |ctx: &mut Ctx| crate::misc::bits::get_bit(ctx, r.flags_dc(ctx), 2);
    if active(ctx, r) && bit2(ctx) == 0 {
        unit_event(ctx, slot, 0x44, 0);
        sound::release_channel_at_jump(ctx, r.index_place());
        let owner = LIST_OWNER.get(ctx);
        if tiles::plane_low5_clear(ctx, r.tile(ctx) as u32, owner) & 0xff != 0 {
            let loudness = view_loudness(ctx, slot);
            r.set_sound_flag(ctx, 0);
            if r.sound(ctx) == 0xffff_ffff {
                let key = (r.kind(ctx) as u32) << 16 | 0x500;
                ctx.call(
                    0x48aa79,
                    Regs { eax: 0x50, edx: key, ebx: r.sound_address(ctx), ecx: 0, ..Regs::default() },
                    &[loudness],
                );
            }
        }
        set_state_and_deselect(ctx, slot, r, 4);
        super::occupants::take_out_all(ctx, slot);
        set_state_and_deselect(ctx, slot, r, 4);
        r.set_frame(ctx, 0);
        r.set_word_c2(ctx, 0);
        leave_tiles(ctx, slot, r);
        if !matches!(r.kind(ctx), 0xb..=0x11) {
            return;
        }
        if r.kind(ctx) == 0x10 {
            let v = 0u16.wrapping_sub(r.mode(ctx) as u16) as i16 as i32 as u32;
            effect(ctx, 0x22, r.tile(ctx), 0, [0, 0, 0, v, 0]);
        } else {
            let code = if rng::rand(ctx) & 1 == 0 { 0x12 } else { 0x13 };
            effect(ctx, code, r.tile(ctx), 0, [0, 0, -0x20i32 as u32, -0x20i32 as u32, 0]);
        }
        return;
    }
    if bit2(ctx) == 0 {
        return;
    }
    sound::release_channel_at_jump(ctx, r.index_place());
    let on_map = r.on_map(ctx);
    leave_tiles(ctx, slot, r);
    set_state_and_deselect(ctx, slot, r, 0);
    if on_map == 0 {
        return;
    }
    let (owner, tile) = (r.owner(ctx), r.tile(ctx));
    minimap::paint_tile(ctx, owner, 5, tile);
    if owner != 0xc8 && owner != 4 {
        let radius = r.range(ctx) as u32 + r.sight_bonus(ctx) as u32;
        scan::unwatch_disc(ctx, r.tile(ctx), radius & 0xffff, owner);
    }
    effect(ctx, 0x1f, r.tile(ctx), 0, [0; 5]);
}

/// Whether the type of `slot` is one for which `0x448704` calls `0x452cc8` (0 to 10 and 0x19).
fn kind_calls_follow_up(kind: u8) -> bool {
    matches!(kind, 0..=0xa | 0x19)
}

/// Guest `0x448704`: advances the walk of unit `slot` by `98 - amount` (byte arithmetic): the
/// fractional offsets at +0x86 and +0x87 move by that along the direction in +0x90 (odd
/// directions only), and the progress byte at +0x97 grows by it. Once the progress passes 0x1f the
/// unit arrives at its next tile (+0x7c): offsets and progress cleared, its old tile vacated and
/// the new one occupied, mini-map and fog updated, and a unit stepping onto a tile of class 0x46
/// that another owner holds (and not of type 0x10 or 0x11) starts effects there and clears the
/// tile's class and aux bytes; the unit's block counter is decremented. An active unit of type 0
/// to 10 or 0x19 then runs `0x452cc8`.
#[port(0x448704, abi = "eax=slot:u16, edx=amount:u8", check = 0xc3cb_dee2, clobbers = "eax, edx, eflags")]
pub fn advance_step(ctx: &mut Ctx, slot: u16, amount: u8) {
    ctx.with_stack(0x1c, |ctx, _| advance_step_body(ctx, slot, amount));
}

fn advance_step_body(ctx: &mut Ctx, slot: u16, amount: u8) {
    let r = rec(ctx, slot);
    let d = r.speed(ctx).wrapping_sub(amount);
    let neg = |d: u8| d.wrapping_neg();
    // The offsets (+0x86, +0x87) each move by `d`, up or down, along the odd directions.
    let (dx, dy): (Option<u8>, Option<u8>) = match r.facing_want(ctx) {
        1 => (Some(neg(d)), None),
        3 => (Some(neg(d)), Some(neg(d))),
        5 => (None, Some(neg(d))),
        7 => (Some(d), Some(neg(d))),
        9 => (Some(d), None),
        0xb => (Some(d), Some(d)),
        0xd => (None, Some(d)),
        0xf => (Some(neg(d)), Some(d)),
        _ => (None, None),
    };
    if let Some(v) = dx {
        let v = r.offset_x(ctx).wrapping_add(v);
        r.set_offset_x(ctx, v);
    }
    if let Some(v) = dy {
        let v = r.offset_y(ctx).wrapping_add(v);
        r.set_offset_y(ctx, v);
    }
    let v = r.progress(ctx).wrapping_add(d);
    r.set_progress(ctx, v);
    if r.progress(ctx) > 0x1f {
        r.set_progress(ctx, 0);
        r.set_offset_x(ctx, 0);
        r.set_offset_y(ctx, 0);
        let from = r.tile(ctx) as u32;
        vacate(ctx, slot as u32, from, 0, 0, 0, 0, 0);
        let next = r.next_tile(ctx) as u32;
        occupy(ctx, slot as u32, next, 0, 0, 0, 0, 0);
        let (owner, tile) = (r.owner(ctx), r.tile(ctx));
        minimap::paint_tile(ctx, owner, 5, tile);
        // The range (+0xbb) and sight (+0xf5) are read only for a clan that sees (not 4 or
        // 0xc8), again before each disc.
        let radius =
            |ctx: &mut Ctx, r: Unit, extra: u32| (r.range(ctx) as u32 + extra + r.sight_bonus(ctx) as u32) & 0xffff;
        if owner != 0xc8 && owner != 4 {
            let n = radius(ctx, r, 0);
            scan::unwatch_disc(ctx, tile, n, owner);
        }
        let tile = r.next_tile(ctx);
        r.set_tile(ctx, tile);
        let r = rec(ctx, slot);
        let tile = r.tile(ctx);
        let owner = r.owner(ctx);
        if owner != 0xc8 && owner != 4 {
            let n = radius(ctx, r, 2);
            scan::clear_disc(ctx, tile, n, owner);
            let n = radius(ctx, r, 0);
            let owner = r.owner(ctx);
            scan::watch_disc(ctx, tile, n, owner);
        }
        let owner = r.owner(ctx);
        minimap::paint_tile(ctx, owner, 4, tile);
        let class = ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32));
        if class == 0x46
            && owner != ctx.rd8(TILE_AUX_PTR.get(ctx).wrapping_add(tile as u32))
            && !matches!(r.kind(ctx), 0x10 | 0x11)
        {
            ctx.call(0x450874, Regs { eax: tile as u32, edx: 8, ..Regs::default() }, &[0]);
            let code = if rng::rand(ctx) & 1 == 0 { 6 } else { 7 };
            effect(ctx, code, r.tile(ctx), 8, [0; 5]);
            let t = r.tile(ctx) as u32;
            ctx.wr8(TILE_CLASS_PTR.get(ctx).wrapping_add(t), 0);
            ctx.wr8(TILE_AUX_PTR.get(ctx).wrapping_add(t), 0);
        }
        let block = ctx.rd32(UNIT_BLOCKS_PTR.get(ctx).wrapping_add(slot as u32 * 4));
        let n = ctx.rd16(block);
        if n != 0 {
            ctx.wr16(block, n - 1);
        }
    }
    if active(ctx, r) && kind_calls_follow_up(r.kind(ctx)) {
        tick_timer(ctx, slot);
    }
}

/// Whether the unit type pushes others aside while stepping (types 0xc and 0xf).
fn pushes_aside(kind: u8) -> bool {
    matches!(kind, 0xc | 0xf)
}

/// Starts the step onto `to` for unit `slot` if `tile_free_reg` allows it: removes the units in
/// the way (for the types of [`pushes_aside`]), vacates the +0x7c tile, occupies the current and
/// the new tile, and sets +0x7c to `to`. Returns whether the step was taken.
fn take_step(ctx: &mut Ctx, slot: u16, r: Unit, to: u16, out: u32) -> bool {
    let mask = (r.mode(ctx) != 0) as u8 + 1;
    for i in 0..4 {
        ctx.wr16(out + i * 2, 0xffff);
    }
    if super::orders::tile_free_reg(ctx, slot, to as u32, mask, out) & 0xff == 0 {
        return false;
    }
    if pushes_aside(rec(ctx, slot).kind(ctx)) {
        let mut j = 0u32;
        while j < 4 && ctx.rd16(out + j * 2) != 0xffff {
            let victim = ctx.rd16(out + j * 2);
            kill(ctx, victim);
            j += 1;
        }
    }
    let at7c = r.next_tile(ctx) as u32;
    vacate(ctx, slot as u32, at7c, 0, 0, 0, 0, 0);
    let here = r.tile(ctx) as u32;
    occupy(ctx, slot as u32, here, 0, 0, 0, 0, 0);
    occupy(ctx, slot as u32, to as u32, 0, 0, 0, 0, 0);
    true
}

/// Guest `0x448b9f`: starts the unit's next step along its block list (`unit_blocks_ptr`: a count,
/// then tiles). The step is the last entry: direction towards it ([`tiles::direction`]); when the
/// tile is free ([`take_step`]) the unit commits to it (+0x7c, direction at +0x90); otherwise (or
/// with an empty list) the bytes +0x88 and +0x8b are cleared.
#[port(0x448b9f, abi = "eax=slot:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn start_block_step(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let block = ctx.rd32(UNIT_BLOCKS_PTR.get(ctx).wrapping_add(slot as u32 * 4));
    let n = ctx.rd16(block);
    if n == 0 {
        r.set_order_state(ctx, 0);
        r.set_counter(ctx, 0);
        return;
    }
    ctx.with_stack(0x28, |ctx, out| {
        let to = ctx.rd16(block.wrapping_add(n as u32 * 2));
        let dir = tiles::direction(ctx, r.tile(ctx), to);
        if !take_step(ctx, slot, r, to, out) {
            r.set_order_state(ctx, 0);
            r.set_counter(ctx, 0);
            return;
        }
        r.set_next_tile(ctx, to);
        r.set_facing_want(ctx, dir);
    });
}

/// Guest `0x448d08`: starts a step towards the unit's goal tile (+0x7e): the direction towards it
/// and, failing that, the two directions to either side, in turn ([`tiles::step`] then
/// [`take_step`]). A blocked step onto the goal tile itself gives the goal up (+0x7e becomes +0x7c,
/// deselect, +0x88 cleared); with all three blocked +0x88 is 3 and +0x8b 0.
#[port(0x448d08, frame = 0x2c, abi = "eax=slot:u16", check = 0x1c62_9427, clobbers = "eax, eflags")]
pub fn start_goal_step(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let mut dir = tiles::direction(ctx, r.tile(ctx), r.goal(ctx));
    // The steps' out word lies 0x2c below the entry ESP.
    let base = ctx.sp().wrapping_sub(0x30);
    {
        let out = base + 4;
        for i in 0u8..3 {
            let to = tiles::step(ctx, r.tile(ctx) as u32, dir);
            if to & 0xffff != 0xffff {
                let to = to as u16;
                if take_step(ctx, slot, r, to, out) {
                    r.set_counter(ctx, 0);
                    r.set_next_tile(ctx, to);
                    r.set_facing_want(ctx, dir);
                    return;
                }
                if to == r.goal(ctx) {
                    let v = r.next_tile(ctx);
                    r.set_goal(ctx, v);
                    deselect_if_selected(ctx, slot);
                    r.set_order_state(ctx, 0);
                    return;
                }
            }
            match i {
                0 => {
                    let side = if dir == 1 { 0x10 } else { dir.wrapping_sub(1) };
                    dir = if side == 1 { 0x10 } else { side.wrapping_sub(1) };
                }
                1 => {
                    dir = (dir % 0x10 + 1) % 0x10 + 1;
                }
                _ => {}
            }
        }
        r.set_order_state(ctx, 3);
        r.set_counter(ctx, 0);
    }
}

/// Whether the facing `cur` is at most two places from `want` (both 1-16, as the original takes
/// them, minus one, in a circle of 16).
fn facing_close(cur: u8, want: u8) -> bool {
    let (a, b) = (cur.wrapping_sub(1), want.wrapping_sub(1));
    if a == b {
        return true;
    }
    let a = a as u32;
    [1, 2, 0xf, 0xe].iter().any(|k| (a + k) % 0x10 == b as u32)
}

/// Guest `0x448f50`: one tick of unit `slot`'s movement. With the offsets at +0x86 and +0x87 both
/// zero it starts a step when +0x88 is 0 ([`start_goal_step`]) or 5 ([`start_block_step`]). A unit
/// not yet at its next tile (+0x7c) then advances its animation (for the types that have one: the
/// frame counter +0xa9 reaching +0xa7 moves the frame +0xa4 on, modulo +0xa5; type 0x11 drifts its
/// mood instead), turns towards its wanted facing (+0x91), starts the movement sound for the
/// list owner's units of types 0xb to 0x10 and, when its facing is within two places of the wanted
/// one, runs [`advance_step`] with 0.
#[port(0x448f50, abi = "eax=slot:u16", check = 0x0074_c10d, clobbers = "eax, eflags")]
pub fn move_tick(ctx: &mut Ctx, slot: u16) {
    ctx.with_stack(0x14, |ctx, _| move_tick_body(ctx, slot));
}

fn move_tick_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if r.offset_x(ctx) == 0 && r.offset_y(ctx) == 0 {
        match r.order_state(ctx) {
            0 => start_goal_step(ctx, slot),
            5 => start_block_step(ctx, slot),
            _ => {}
        }
    }
    if r.next_tile(ctx) == r.tile(ctx) {
        return;
    }
    let kind = r.kind(ctx);
    let animate = match kind {
        0x11 => {
            super::events::drift_mood(ctx, slot);
            false
        }
        0x10 => false,
        0..=0xf | 0x12..=0x19 => true,
        _ => false,
    };
    if animate {
        let frame = r.frame_ticks(ctx).wrapping_add(1);
        r.set_frame_ticks(ctx, frame);
        if frame == r.frame_delay(ctx) {
            let (cur, modulus) = (r.frame(ctx) as u32 + 1, r.frames(ctx) as u32);
            assert!(modulus != 0, "divide error in 0x448f50");
            r.set_frame_ticks(ctx, 0);
            r.set_frame(ctx, (cur % modulus) as u8);
        }
    }
    if r.facing(ctx) != r.facing_want(ctx) {
        super::state::turn_step_16(ctx, slot);
    }
    let owner = LIST_OWNER.get(ctx);
    if owner == r.owner(ctx)
        && matches!(r.kind(ctx), 0xb..=0x10)
        && tiles::plane_low5_clear(ctx, r.tile(ctx) as u32, owner) & 0xff != 0
    {
        let loudness = view_loudness(ctx, slot);
        r.set_sound_flag(ctx, 1);
        if r.sound(ctx) == 0xffff_ffff {
            let key = (r.kind(ctx) as u32) << 16 | 0x800;
            ctx.call(
                0x48aa79,
                Regs { eax: 0x50, edx: key, ebx: r.sound_address(ctx), ecx: 1, ..Regs::default() },
                &[loudness],
            );
        }
    }
    if facing_close(r.facing_want(ctx), r.facing(ctx)) {
        advance_step(ctx, slot, 0);
    }
}

/// Guest `0x44930c`: runs unit `slot`'s order state at +0x88. 1: back to 0. 3: with no offsets,
/// requests a route to the goal (+0x7e) unless the route request is busy (`SELECTION_FLAG_A`),
/// plans it and enters 4; otherwise ticks ([`move_tick`]). 0 and 5: [`move_tick`]. 4: waits for
/// the route plan; when done, a finished request for a unit in state 2 whose result is 2 takes
/// the stand-in tile as goal, then goes to 5; without the flag a result of 8 goes to state 6 and
/// else the unit is cleared ahead ([`super::make_way::clear_ahead`]) or gives up its goal; the
/// selection is dropped when it is this unit. 6: counts +0x8b to 0x14, then back to 3.
#[port(0x44930c, abi = "eax=slot:u16", check = 0xfc81_86b4, clobbers = "eax, eflags")]
pub fn order_step(ctx: &mut Ctx, slot: u16) {
    ctx.with_stack(0x14, |ctx, _| order_step_body(ctx, slot));
}

fn order_step_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    match r.order_state(ctx) {
        1 => r.set_order_state(ctx, 0),
        3 => {
            if r.offset_x(ctx) == 0 && r.offset_y(ctx) == 0 {
                if SELECTION_FLAG_A.get(ctx) != 0 {
                    return;
                }
                let mask = (r.mode(ctx) != 0) as u8 + 1;
                let block = ctx.rd32(UNIT_BLOCKS_PTR.get(ctx).wrapping_add(slot as u32 * 4));
                let (from, to) = (r.tile(ctx) as u32, r.goal(ctx));
                request_route(ctx, from, to, slot, mask, block, 0, 0);
                plan_route(ctx);
                r.set_order_state(ctx, 4);
            } else {
                move_tick(ctx, slot);
            }
        }
        0 | 5 => move_tick(ctx, slot),
        4 => {
            if ROUTE_DONE.get(ctx) == 0 {
                plan_route(ctx);
                return;
            }
            if SELECTION_FLAG_B.get(ctx) != 0 {
                if r.state(ctx) == 2 && ROUTE_RESULT.get(ctx) == 2 {
                    let t = ROUTE_TARGET.get(ctx);
                    r.set_goal(ctx, t);
                    deselect_if_selected(ctx, slot);
                    r.set_order_state(ctx, 0);
                }
                r.set_order_state(ctx, 5);
            } else if ROUTE_RESULT.get(ctx) == 8 {
                r.set_order_state(ctx, 6);
                r.set_counter(ctx, 0);
            } else if super::make_way::clear_ahead(ctx, slot) & 0xff != 0 {
                r.set_order_state(ctx, 0);
            } else {
                let v = r.next_tile(ctx);
                r.set_goal(ctx, v);
                deselect_if_selected(ctx, slot);
                r.set_order_state(ctx, 0);
            }
            deselect_if_selected(ctx, slot);
        }
        6 => {
            let n = r.counter(ctx).wrapping_add(1);
            r.set_counter(ctx, n);
            if n == 0x14 {
                r.set_counter(ctx, 0);
                r.set_order_state(ctx, 3);
            }
        }
        _ => {}
    }
}

/// Guest `0x449530`: a unit heading for a building (+0xc0, not 0xffff). Away from its goal tile
/// (+0x7e) it runs [`order_step`]. At the goal: if that is not the building's entry tile (+0xb2) it
/// is sent there when free; at the entry tile it turns to face direction 5 and, once it does,
/// unless the building is training, flags the building (+0x75), and when it is charged starts the
/// training: on success the unit leaves the map, takes the building's centre and enters state 0xe,
/// else an active unit goes idle (7) and is deselected.
#[port(0x449530, abi = "eax=slot:u16", check = 0x8075_2abe, clobbers = "eax, eflags")]
pub fn enter_building_step(ctx: &mut Ctx, slot: u16) {
    ctx.with_stack(0x20, |ctx, _| enter_building_step_body(ctx, slot));
}

fn enter_building_step_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let building = r.order_target(ctx);
    if building == 0xffff {
        return;
    }
    let goal = r.goal(ctx);
    if r.tile(ctx) != goal {
        order_step(ctx, slot);
        return;
    }
    let entry = r.work_tile(ctx);
    if goal != entry {
        if super::orders::tile_free_reg(ctx, slot, entry as u32, 1, 0) & 0xff != 0 {
            r.set_goal(ctx, entry);
            deselect_if_selected(ctx, slot);
            r.set_order_state(ctx, 0);
        }
        return;
    }
    r.set_facing_want(ctx, 5);
    super::state::turn_step_16(ctx, slot);
    if r.facing_want(ctx) != r.facing(ctx) {
        return;
    }
    let building = r.order_target(ctx);
    if buildings::training_flag(ctx, building) & 0xff != 0 {
        return;
    }
    buildings::set_flag_75(ctx, building, 1);
    let building = r.order_target(ctx);
    if buildings::charged_at_7(ctx, building) & 0xff == 0 {
        return;
    }
    let building = r.order_target(ctx);
    if buildings::orders::start_training(ctx, building, slot) & 0xff == 0 {
        set_state_and_deselect(ctx, slot, r, 7);
    } else {
        super::lifecycle::remove_from_map(ctx, slot);
        let centre = buildings::area::occupied_centre(ctx, r.order_target(ctx)) as u16;
        r.set_next_tile(ctx, centre);
        r.set_tile(ctx, centre);
        r.set_state(ctx, 0xe);
        lists::leave(ctx, slot);
    }
}

/// Whether `0x452cc8` makes a sound for a unit of type `kind`: types 1, 2, 4 to 9 and every
/// type above 10 but 0x19.
fn kind_makes_sound(kind: u8) -> bool {
    !matches!(kind, 0 | 3 | 0xa | 0x19)
}

/// Guest `0x452cc8`: counts down a unit's timer (+0x74, in ticks of one call) that is on the map
/// (+0x72 set), except for types 0xb to 0x11. The limit is the type's word at +0x2e of the
/// stats, plus the byte at +0xf8 and the clan's table field 0 for the type. Before the limit
/// nothing else happens; at it, a unit with a nonzero word at +4 loses one of it and restarts the
/// timer. Otherwise a list owner's unit of a type that makes a sound ([`kind_makes_sound`]) on a
/// tile whose plane bits are clear starts the sound `0x48aa79` (id 0xc00), and then: with a
/// kind-2 entry in its list, one is removed, the timer restarts and +4 takes the word at +0x76;
/// with none, the word at +0x9a (at most 0x14: cleared and the unit is killed with [`kill`];
/// else lowered by 0x14) and the timer set to half the type's stats word.
#[port(0x452cc8, abi = "eax=slot:u16", check = 0x0074_c10d, clobbers = "eax, eflags")]
pub fn tick_timer(ctx: &mut Ctx, slot: u16) {
    ctx.with_stack(0x14, |ctx, _| tick_timer_body(ctx, slot));
}

fn tick_timer_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if r.on_map(ctx) == 0 || matches!(r.kind(ctx), 0xb..=0x11) {
        return;
    }
    let kind = r.kind(ctx);
    let stat = UnitStats::at(kind as u32).fatigue(ctx);
    let base = stat.wrapping_add(r.hunger_bonus(ctx) as u16);
    let field = crate::clan_tables::entry_field(ctx, r.owner(ctx), 0, kind, base as u32);
    let limit = base.wrapping_add(field as u16);
    let timer = r.hunger(ctx).wrapping_add(1);
    r.set_hunger(ctx, timer);
    if limit > timer {
        return;
    }
    let spare = r.rations(ctx);
    if spare != 0 {
        r.set_hunger(ctx, 0);
        r.set_rations(ctx, spare.wrapping_sub(1));
        return;
    }
    let owner = LIST_OWNER.get(ctx);
    if r.owner(ctx) == owner && kind_makes_sound(r.kind(ctx)) && limit == r.hunger(ctx) {
        let tile = r.tile(ctx) as u32;
        if tiles::plane_low5_clear(ctx, tile, owner) & 0xff != 0 {
            let loudness = view_loudness(ctx, slot);
            r.set_sound_flag(ctx, 0);
            if r.sound(ctx) == 0xffff_ffff {
                let key = (r.kind(ctx) as u32) << 16 | 0xc00;
                ctx.call(
                    0x48aa79,
                    Regs { eax: 0x50, edx: key, ebx: r.sound_address(ctx), ..Regs::default() },
                    &[loudness],
                );
            }
        }
    }
    if crate::groups::count_matching(ctx, r.load(), 2, 1) & 0xffff != 0 {
        crate::groups::remove(ctx, r.load(), 2, 1);
        r.set_hunger(ctx, 0);
        let v = r.full_rations(ctx);
        r.set_rations(ctx, v);
        return;
    }
    let hp = r.health(ctx) as u32;
    if hp <= 0x14 {
        r.set_health(ctx, 0);
        kill(ctx, slot);
    } else {
        r.set_health(ctx, (hp - 0x14) as u16);
        let hunger = UnitStats::at(r.kind(ctx) as u32).fatigue(ctx) / 2;
        r.set_hunger(ctx, hunger);
    }
}
