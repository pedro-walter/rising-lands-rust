//! The per tick step of a unit's attack state machine (P3-059). Roles of some fields are
//! *unverified*.

use super::footprint::clear_line;
use super::lifecycle::faces_target;
use super::ops::{advance_frame, deselect_if_selected, reset_to_state_2, set_tile_7e_and_deselect, view_loudness};
use super::orders::{in_reach_reg, send_to};
use super::state::{step_offset, turn_step_16, turn_step_32};
use super::strike::strike;
use super::walk::{order_step, rec};
use crate::buildings::area::{footprint_neighbour, occupied_centre};
use crate::clan_tables::entry_field;
use crate::layout::units::{LIST_OWNER, UnitStats};
use crate::map::tiles;
use crate::misc::util::{direction_index, dist_sq};
use crate::port::{Ctx, Mem, Regs, port};
use crate::{map, sound};

/// The effect spawner `0x46e44c` ([`crate::projectiles::spawn`]).
const SPAWN_EFFECT: u32 = 0x46e44c;

/// Types 0xc and 0xf (turrets: they turn in 32 steps, the direction at +0xda).
fn turret(t: u8) -> bool {
    matches!(t, 0xc | 0xf)
}

/// Types 0xe and 0x10.
fn type_e_or_10(t: u8) -> bool {
    matches!(t, 0xe | 0x10)
}

/// The tile of the target of unit `slot` (mode at +0xb7, id at +0xb8): the tile (+0x7c) of the
/// unit for mode 1, the footprint neighbour of the building (mode 3, byte +0xb0 0 or 1) or its
/// centre, the id itself for mode 5, else 0xffff. The register as the original leaves it (only
/// the low 16 bits are used).
fn target_tile(ctx: &mut Ctx, slot: u16) -> u32 {
    let r = rec(ctx, slot);
    let id = r.target(ctx);
    let mut eax = 0xffffu32;
    match r.target_mode(ctx) {
        1 => eax = rec(ctx, id).next_tile(ctx) as u32,
        3 => {
            if r.reach_sq(ctx) <= 1 {
                let near = r.next_tile(ctx) as u32;
                eax = footprint_neighbour(ctx, id, near);
            }
            if eax as u16 == 0xffff {
                eax = occupied_centre(ctx, id);
            }
        }
        5 => eax = id as u32,
        _ => {}
    }
    eax
}

/// The direction index from tile `from` to tile `to` in `n` steps.
fn direction(ctx: &mut Ctx, from: u16, to: u16, n: u16) -> u32 {
    direction_index(ctx, from & 0xff, from >> 8, to & 0xff, to >> 8, n)
}

/// Sets +0x7e of unit `slot` to `tile` (with the deselection and the clear of +0x88) unless it
/// is already there.
fn retarget(ctx: &mut Ctx, slot: u16, tile: u16) {
    let r = rec(ctx, slot);
    if tile != r.goal(ctx) {
        set_tile_7e_and_deselect(ctx, slot, tile);
    }
}

/// Guest `0x451914`: one step of the attack state machine of unit `slot`, by the byte at +0x8a.
///
/// * 0 (approach): when neither of the bytes at +0x86 and +0x87 is set and the target is in reach
///   ([`in_reach_reg`]) and in line ([`clear_line`], with `ecx` as the goal for modes other than
///   1, 3 and 5), the unit stops (+0x7e is its tile, +0x88 cleared), turns towards the target
///   (types 0xc and 0xf: +0xda in 32 steps, then [`turn_step_32`]; the others: +0x90 in 8
///   steps doubled less one, mapped to 1..=16 for type 3, then [`turn_step_16`]) and once its
///   reload time less the clan table field 3 has passed (+0x102) starts attacking (+0x8a = 1;
///   types 0xe and 0x10 are sent to their tile unless they have a direction). Otherwise it
///   moves towards the target (a walk to its tile, +0x7e), except that a type 0x10 unit near a
///   unit target holds its ground, and runs [`order_step`].
/// * 1 (attack): runs the frame ([`advance_frame`]); at the end of the animation (+0xa9 and +0xa4
///   at +0x7a) a unit in state 1 plays its attack sound, turns its turret down, and fires: the
///   effect and the hit ([`strike`]) at the target's tile, or for the types 3, 0xb and 0x19 an
///   effect at its tile; state 0x18 starts a section timer and resets the unit. Counters then
///   run down (+0x8b) and the state goes back to 0.
/// * 2 (wait): counts the frame of type 0x10 (+0xa9, +0xa4 modulo +0xa5), drifts the mood of type
///   0x11, counts +0x8b down and then starts attacking again when the target is in reach and
///   faced.
/// * 3 (done): sets a live unit to state 7 and forgets its target.
///
/// `ecx` is only read through [`clear_line`] and for the target of a turret with no mode.
#[port(0x451914, abi = "eax=slot:u16, ecx=ecx:u32", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn attack_step(ctx: &mut Ctx, slot: u16, ecx: u32) {
    // Six saved registers and 0x50 bytes of locals.
    ctx.with_stack(0x68, |ctx, base| {
        let r = rec(ctx, slot);
        match r.attack_phase(ctx) {
            0 => approach(ctx, slot, ecx),
            1 => attack(ctx, base, slot),
            2 => wait(ctx, slot),
            3 => done(ctx, slot),
            _ => {}
        }
    });
}

fn approach(ctx: &mut Ctx, slot: u16, ecx: u32) {
    let r = rec(ctx, slot);
    let blocked = r.offset_x(ctx) != 0 || r.offset_y(ctx) != 0;
    if blocked {
        order_step(ctx, slot);
        return;
    }
    let (mode, target) = (r.target_mode(ctx), r.target(ctx));
    if !blocked
        && in_reach_reg(ctx, slot, mode, target) as u8 != 0
        && clear_line(ctx, slot as u32, mode, target as u32, ecx) as u8 != 0
    {
        let tile = r.next_tile(ctx);
        r.set_goal(ctx, tile);
        deselect_if_selected(ctx, slot);
        r.set_order_state(ctx, 0);
        let dest = target_tile(ctx, slot);
        let kind = r.kind(ctx);
        let unit_tile = r.tile(ctx);
        if turret(kind) {
            // Modes without a tile use the low half of ECX as it was.
            let to = match mode {
                1 => rec(ctx, target).next_tile(ctx),
                3 => occupied_centre(ctx, target) as u16,
                5 => target,
                _ => ecx as u16,
            };
            let d = direction(ctx, unit_tile, to, 0x20);
            r.set_byte_da(ctx, d as u8);
        } else {
            let d = direction(ctx, unit_tile, dest as u16, 8);
            let mut v = (d as u8).wrapping_mul(2).wrapping_sub(1);
            r.set_facing_want(ctx, v);
            if r.kind(ctx) == 3 {
                v = ((v as u32 + 0xb) % 0x10 + 1) as u8;
                r.set_facing_want(ctx, v);
            }
        }
        if !turret(r.kind(ctx)) && r.facing(ctx) != r.facing_want(ctx) {
            turn_step_16(ctx, slot);
            return;
        }
        if turret(r.kind(ctx)) && r.byte_94(ctx) != r.byte_da(ctx) {
            turn_step_32(ctx, slot);
            return;
        }
        let kind = r.kind(ctx);
        let reload = UnitStats::at(kind as u32).reload(ctx) as u32;
        let field = entry_field(ctx, r.owner(ctx), 3, kind, reload) & 0xffff;
        let ready = (r.reload_ticks(ctx) as i32) >= reload.wrapping_sub(field) as i32;
        if !ready {
            return;
        }
        r.set_reload_ticks(ctx, 0);
        r.set_attack_phase(ctx, 1);
        if r.kind(ctx) != 0x10 {
            r.set_frame(ctx, 0);
            r.set_frame_ticks(ctx, 0);
        }
        if type_e_or_10(r.kind(ctx)) && r.byte_da(ctx) == 0 {
            let tile = r.next_tile(ctx);
            send_to(ctx, slot, tile);
        }
        return;
    }
    if !blocked {
        // Not in reach, or not in line.
        if in_reach_reg(ctx, slot, mode, target) as u8 == 0 {
            let dest = target_tile(ctx, slot);
            retarget(ctx, slot, dest as u16);
        } else {
            let tr = rec(ctx, target);
            let close = mode == 1 && tr.kind(ctx) == 0x10 && {
                let (ut, t) = (r.tile(ctx), tr.next_tile(ctx));
                dist_sq(ctx, ut & 0xff, ut >> 8, t & 0xff, t >> 8) <= 4
            };
            if close {
                let dest = target_tile(ctx, slot);
                let ut = r.tile(ctx);
                let mut next = dest;
                if dest as u16 != ut {
                    for _ in 0..2 {
                        let d = tiles::direction_reg(ctx, dest & 0xffff, ut as u32) as u8;
                        next = tiles::step(ctx, ut as u32, d);
                    }
                }
                retarget(ctx, slot, next as u16);
            } else {
                if matches!(r.kind(ctx), 4 | 8 | 0xc | 0x16 | 0x17) {
                    return;
                }
                let dest = target_tile(ctx, slot);
                retarget(ctx, slot, dest as u16);
            }
        }
    }
    order_step(ctx, slot);
}

fn attack(ctx: &mut Ctx, base: u32, slot: u16) {
    let r = rec(ctx, slot);
    advance_frame(ctx, slot);
    let finished = r.frame_ticks(ctx) == 0 && r.frame(ctx) == r.fire_frame(ctx);
    if finished {
        let dest = target_tile(ctx, slot);
        match r.state(ctx) {
            0 => {}
            1 => fire(ctx, base, slot, dest),
            0x18 => {
                let (k, target) = (r.spell(ctx), r.target(ctx));
                super::spells::cast(ctx, slot, k, target);
                reset_to_state_2(ctx, slot);
            }
            _ => {}
        }
    }
    if r.frame_ticks(ctx) != 0 || r.frame(ctx) != 0 {
        return;
    }
    let left = r.counter(ctx);
    if left == 0 {
        r.set_attack_phase(ctx, 0);
        if r.kind(ctx) != 0x10 {
            r.set_frame(ctx, 0);
        }
        r.set_reload_ticks(ctx, 0);
    } else {
        r.set_counter(ctx, left.wrapping_sub(1));
        match r.kind(ctx) {
            3 => r.set_frame(ctx, 5),
            0xb => r.set_frame(ctx, 0),
            _ => {}
        }
    }
}

/// The firing of state 1 at the end of the animation: the attack sound, the turret kick, and the
/// effects and the hit.
fn fire(ctx: &mut Ctx, base: u32, slot: u16, dest: u32) {
    let r = rec(ctx, slot);
    let ut = r.tile(ctx);
    let owner = LIST_OWNER.get(ctx);
    if tiles::plane_low5_clear(ctx, ut as u32, owner) as u8 != 0 {
        let loud = view_loudness(ctx, slot);
        let chan = r.sound(ctx);
        r.set_sound_flag(ctx, 0);
        if chan == u32::MAX {
            let key = (r.kind(ctx) as u32) << 16 | 0x2300;
            // The loudness is pushed, then the return address.
            sound::start_in_bank(ctx, 0x50, key, r.index_place(), 0, loud);
        }
    }
    if type_e_or_10(r.kind(ctx)) {
        let k = r.byte_da(ctx);
        if k != 0 {
            r.set_byte_da(ctx, k - 1);
        }
    }
    let (l20, l34) = (base.wrapping_add(0x20), base.wrapping_add(0x34));
    if r.ranged(ctx) != 0 {
        ctx.wr16(l20, 0);
        ctx.wr16(l34, 0);
        let kind = r.kind(ctx);
        if !matches!(kind, 1 | 0x15 | 0xb) {
            let dir = if turret(kind) { r.byte_94(ctx) } else { r.facing(ctx) };
            step_offset(ctx, kind, dir, l20, l34);
            map::subtract_sprite_offset(ctx, kind, l20, l34);
        }
        let mut dir = r.facing(ctx);
        if r.kind(ctx) == 0xb {
            let ut = r.tile(ctx);
            dir = direction(ctx, ut, dest as u16, 0x20) as u8;
        }
        let kind = r.kind(ctx);
        let dest16 = dest as u16 as u32;
        if kind != 3 && kind != 0x19 {
            let mut near = 0u32;
            if r.target_mode(ctx) == 1 {
                let target = r.target(ctx);
                if matches!(rec(ctx, target).kind(ctx), 0x10 | 0x11) {
                    near = 1;
                }
            }
            let stack =
                [slot as u32, dir as u32, ctx.rd16(l20) as i16 as i32 as u32, ctx.rd16(l34) as i16 as i32 as u32, near];
            let regs =
                Regs { eax: r.shot_kind(ctx) as u32, edx: r.tile(ctx) as u32, ebx: dest16, ecx: 1, ..Regs::default() };
            ctx.call(SPAWN_EFFECT, regs, &stack);
        }
        let kind = r.kind(ctx);
        let code = match kind {
            0xb | 3 => Some(0x1a),
            0x19 => Some(0x21),
            _ => None,
        };
        if let Some(code) = code {
            let regs = Regs { eax: code, edx: dest16, ebx: dest16, ecx: 1, ..Regs::default() };
            ctx.call(SPAWN_EFFECT, regs, &[slot as u32, dir as u32, 0, 0, 0]);
        }
    } else {
        let kind = r.kind(ctx);
        let two = matches!(kind, 3 | 0xb..=0x10 | 0x19);
        // Types above 0x19 leave both words as the stack had them.
        let (w1, w2) = if kind > 0x19 {
            (ctx.rd16(base.wrapping_add(0xc)), ctx.rd16(base.wrapping_add(0x28)))
        } else if two {
            (2, 2)
        } else {
            (1, 1)
        };
        let local = if w1 == 2 && w2 == 2 {
            target_tile(ctx, slot)
        } else {
            let (ut, dir) = (r.tile(ctx), r.facing(ctx));
            tiles::step(ctx, ut as u32, dir)
        };
        if r.kind(ctx) == 0x10 {
            let t = local as u16 as u32;
            let regs = Regs { eax: 8, edx: t, ebx: t, ecx: 1, ..Regs::default() };
            ctx.call(SPAWN_EFFECT, regs, &[slot as u32, 0, 0, 0, 0]);
        }
        strike(ctx, local as u16, 1, slot, 0, 0);
    }
}

fn wait(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let kind = r.kind(ctx);
    if kind == 0x10 {
        let c = r.frame_ticks(ctx).wrapping_add(1);
        r.set_frame_ticks(ctx, c);
        if c == r.frame_delay(ctx) {
            let n = r.frames(ctx) as u32;
            let v = r.frame(ctx) as u32 + 1;
            r.set_frame_ticks(ctx, 0);
            r.set_frame(ctx, (v % n) as u8);
        }
    } else if kind == 0x11 {
        crate::units::events::drift_mood(ctx, slot);
    }
    if r.counter(ctx) == 1 && r.kind(ctx) != 0x10 {
        r.set_frame(ctx, 0);
        r.set_frame_ticks(ctx, 0);
    }
    let left = r.counter(ctx).wrapping_sub(1);
    r.set_counter(ctx, left);
    if left != 0 {
        return;
    }
    r.set_attack_phase(ctx, 1);
    let kind = r.kind(ctx);
    if kind != 0x10 {
        r.set_frame(ctx, 0);
        r.set_frame_ticks(ctx, 0);
    }
    if type_e_or_10(r.kind(ctx)) {
        if r.byte_da(ctx) == 0 {
            let tile = r.next_tile(ctx);
            send_to(ctx, slot, tile);
        }
        return;
    }
    let (mode, target) = (r.target_mode(ctx), r.target(ctx));
    if in_reach_reg(ctx, slot, mode, target) as u8 != 0 && faces_target(ctx, slot, slot) as u8 != 0 {
        return;
    }
    r.set_attack_phase(ctx, 0);
}

fn done(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if !matches!(r.state(ctx), 0 | 4) {
        r.set_state(ctx, 7);
        deselect_if_selected(ctx, slot);
    }
    r.set_target(ctx, 0xffff);
    r.set_frame(ctx, 0);
    r.set_frame_ticks(ctx, 0);
}
