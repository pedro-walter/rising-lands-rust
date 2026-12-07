//! What follows a hit on a tile: the target's reaction, effects, grudges (P3-059). Roles of some
//! fields are *unverified*.

use super::footprint::nearest_store;
use super::hit::apply_hit;
use super::ops::unit_on_tile;
use super::orders::{send_to, start_attack};
use super::walk::{effect, rec};
use crate::layout::TICK_COUNTER;
use crate::layout::sprites::CLAN_TYPE_BYTES;
use crate::layout::units::{DAMAGE_WEAPON_1D, DAMAGE_WEAPON_1E, LIST_OWNER};
use crate::layout::video::{FOCUS_TICK, FOCUS_TILE};
use crate::map::tiles;
use crate::port::{Ctx, Mem, port};
use crate::{ai, buildings, clan_tables, diplomacy, misc, players, rng, sound};

/// The unit types a target of type `t` may be sent to fight from (the first class test of
/// `0x450874`): 0 to 3, 8, 0xb, 0xc, 0xf, 0x10 and 0x12 to 0x19.
fn fights_back(t: u8) -> bool {
    matches!(t, 0..=3 | 8 | 0xb | 0xc | 0xf | 0x10 | 0x12..=0x19)
}

/// The types that show an effect when hit: everything but 3, 0xb to 0x11 and 0x19.
fn hit_effect_plain(t: u8) -> bool {
    !matches!(t, 3 | 0xb..=0x11 | 0x19)
}

/// Whether an attacker of type `attacker` may provoke a target of type `target`: types 0x10 only
/// those of type 2 or 8, types 0xa and 0x11 none.
fn may_provoke(attacker: u8, target: u8) -> bool {
    match attacker {
        0x11 | 0xa => false,
        0x10 => matches!(target, 2 | 8),
        _ => true,
    }
}

/// The alliance break that follows a hit: when `attacker` counts `victim` as an ally, both
/// grudges (events 0xa and 6, for `(victim, attacker)`) are raised and the alliance is removed both
/// ways; then one hostile act of `attacker` against `victim` is counted.
fn break_alliance(ctx: &mut Ctx, attacker: u8, victim: u8) {
    if ctx.direct(|ctx| diplomacy::allied(ctx, attacker, victim)) {
        ctx.direct(|ctx| diplomacy::grudge(ctx, victim as u32, attacker as u32, 0xa));
        ctx.direct(|ctx| diplomacy::grudge(ctx, victim as u32, attacker as u32, 6));
        ctx.direct(|ctx| diplomacy::remove_ally(ctx, attacker, victim));
        ctx.direct(|ctx| diplomacy::remove_ally(ctx, victim, attacker));
    }
    ctx.direct(|ctx| players::count_hostile_act(ctx, attacker, victim));
}

/// Guest `0x450874`: the reaction to a hit of kind `kind` (1 unit on unit, 3 building on a target,
/// 4 a weapon) by `attacker` (a unit, or a building for kind 3) on whatever stands on `tile`: the
/// building there (unless `flag`), else a unit.
///
/// * A building is damaged ([`buildings::damage::hit`]; the damage is the clan table field 5 and
///   a type byte for kind 1, a building type value for 3, half of weapon 0x1d or 0x1e for 4, else
///   2), an effect (0xf or 0x10, by the random draw) starts, and the attacker's clan breaks
///   an alliance with the building's owner.
/// * A unit: a human unit working at a store (state 5 or 0x12) is sent to the nearest store;
///   other units of some types go back to attack an attacker of another clan, or are moved one
///   step along the way to the attacker. The hit is applied ([`apply_hit`]), an effect starts for
///   some types, the alliance break follows (kind 3 by the building's owner, kinds 1 and 4 by the
///   attacker unit's) and, when a unit of the list owner was attacked by another clan and the focus
///   timer has run out, the view focuses on it and a sound plays.
///
/// The damage owner byte and the destination tile are stack locals that the original leaves
/// uninitialised for other kinds; they are read from the frame, and only then. The frame does
/// not count the return address of its calls: each direct call reserves it ([`Ctx::direct`]).
#[port(
    0x450874,
    abi = "eax=tile:u16, edx=kind:u8, ebx=attacker:u16, ecx=weapon:u8, stack0=flag:u8",
    check = 0x23ec_c98a,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn strike(ctx: &mut Ctx, tile: u16, kind: u8, attacker: u16, weapon: u8, flag: u8) {
    // Three saved registers, 0x24 bytes of locals and the saved tile.
    ctx.with_stack(0x34, |ctx, base| {
        let bld = if flag == 0 { ctx.direct(|ctx| buildings::at_tile(ctx, tile)) } else { 0xffff };
        if bld != 0xffff {
            strike_building(ctx, base, bld, tile, kind, attacker, weapon);
        } else {
            strike_unit(ctx, base, tile, kind, attacker, weapon, flag);
        }
    });
}

fn strike_building(ctx: &mut Ctx, base: u32, bld: u16, tile: u16, kind: u8, attacker: u16, weapon: u8) {
    let mut ecx = 2u32;
    let clan = match kind {
        1 => {
            let r = rec(ctx, attacker);
            let ty = ctx.rd8(r + 1);
            let table = ctx.rd32(CLAN_TYPE_BYTES.get(ctx).wrapping_add(ty as u32 * 4).wrapping_add(0));
            let low = ctx.rd8(table.wrapping_add(0x1a)) as u32;
            let field = ctx.direct(|ctx| clan_tables::entry_field(ctx, ctx.rd8(r), 5, ty, low));
            ecx = low.wrapping_add(field);
            let clan = ctx.rd8(r);
            ctx.direct(|ctx| ai::unit_events::building_event(ctx, bld, 4, attacker));
            clan
        }
        3 => {
            let a = ctx.direct(|ctx| buildings::kind(ctx, bld)) as u8;
            let b = ctx.direct(|ctx| buildings::kind(ctx, attacker)) & 0xff;
            ecx = ctx.direct(|ctx| buildings::type_value_reg(ctx, b, 3, a));
            ctx.direct(|ctx| buildings::owner(ctx, attacker)).0 as u8
        }
        4 => {
            let clan = ctx.rd8(rec(ctx, attacker));
            if weapon == 0x1d {
                ecx = ctx.rd16(DAMAGE_WEAPON_1D.addr) as u32 / 2;
            } else if weapon == 0x1e {
                ecx = ctx.rd16(DAMAGE_WEAPON_1E.addr) as u32 / 2;
            }
            clan
        }
        _ => ctx.rd8(base.wrapping_add(0x14)),
    };
    ctx.direct(|ctx| buildings::damage::hit(ctx, bld, ecx as u16 as u32, clan));
    let code = if ctx.direct(rng::rand) & 1 == 0 { 0xf } else { 0x10 };
    effect(ctx, code, tile, 0, [0; 5]);
    let owner = |ctx: &mut Ctx| ctx.direct(|ctx| buildings::owner(ctx, bld)).0 as u8;
    let o = owner(ctx);
    if ctx.direct(|ctx| diplomacy::allied(ctx, clan, o)) {
        let o = owner(ctx);
        ctx.direct(|ctx| diplomacy::grudge(ctx, o as u32, clan as u32, 0xa));
        let o = owner(ctx);
        ctx.direct(|ctx| diplomacy::grudge(ctx, o as u32, clan as u32, 6));
        let o = owner(ctx);
        ctx.direct(|ctx| diplomacy::remove_ally(ctx, clan, o));
        let o = owner(ctx);
        ctx.direct(|ctx| diplomacy::remove_ally(ctx, o, clan));
    }
    let o = owner(ctx);
    ctx.direct(|ctx| players::count_hostile_act(ctx, clan, o));
}

fn strike_unit(ctx: &mut Ctx, base: u32, tile: u16, kind: u8, attacker: u16, weapon: u8, flag: u8) {
    let uid = ctx.direct(|ctx| unit_on_tile(ctx, tile, 0xffff, flag));
    if uid == 0xffff {
        return;
    }
    let r = rec(ctx, uid);
    let t1 = ctx.rd8(r + 1);
    let o1 = ctx.rd8(r);
    let state = ctx.rd8(r + 2);
    let controller = |ctx: &mut Ctx| ctx.direct(|ctx| players::controller(ctx, o1));
    if o1 != 200 && controller(ctx) == 1 && matches!(state, 5 | 0x12) {
        // A human unit at a store: back to the nearest one.
        let at = ctx.rd16(r + 8);
        let store = ctx.direct(|ctx| nearest_store(ctx, at, o1));
        if store & 0xffff != 0xffff {
            let centre = ctx.direct(|ctx| buildings::area::occupied_centre(ctx, store as u16));
            ctx.direct(|ctx| send_to(ctx, uid, centre as u16));
        }
    } else if o1 != 200 {
        let mut handled = false;
        if fights_back(t1) {
            let bit = ctx.rd8(r + 0xdc);
            if ctx.direct(|ctx| misc::bits::get_bit(ctx, bit, 1)) == 0 && kind == 1 {
                let ra = rec(ctx, attacker);
                if may_provoke(ctx.rd8(ra + 1), t1) && ctx.rd8(ra) != o1 {
                    handled = true;
                    let late = |ctx: &mut Ctx| {
                        let since = TICK_COUNTER.get(ctx).wrapping_sub(ctx.rd32(r + 0x110));
                        ctx.rd8(r + 2) == 7 || since > 0xfa
                    };
                    if controller(ctx) == 1 {
                        if late(ctx) {
                            ctx.direct(|ctx| start_attack(ctx, uid, kind, attacker));
                        }
                    } else if controller(ctx) == 2 && ctx.rd8(r + 2) == 7 {
                        ctx.direct(|ctx| start_attack(ctx, uid, kind, attacker));
                    }
                }
            }
        }
        if !handled {
            let dest = match kind {
                3 => ctx.direct(|ctx| buildings::area::occupied_centre(ctx, attacker)) as u16,
                1 => ctx.rd16(rec(ctx, attacker) + 0x7c),
                4 => 0,
                _ => ctx.rd16(base.wrapping_add(8)),
            };
            let at = ctx.rd16(r + 0x7c) as u32;
            let dir = ctx.direct(|ctx| tiles::direction_reg(ctx, dest as u32, at)) as u8;
            let next = ctx.direct(|ctx| tiles::step(ctx, at, dir)) & 0xffff;
            if next != 0xffff {
                ctx.direct(|ctx| send_to(ctx, uid, next as u16));
            }
        }
    }
    ctx.direct(|ctx| apply_hit(ctx, uid, kind, attacker, weapon));
    if !hit_effect_plain(t1) {
        if matches!(t1, 0xb..=0x11) {
            let code = if ctx.direct(rng::rand) & 1 == 0 { 0xf } else { 0x10 };
            effect(ctx, code, tile, 0, [0, 0, 0, 0, (t1 == 0x10) as u32]);
        }
    } else {
        effect(ctx, 0xe, tile, 0, [0; 5]);
    }
    match kind {
        3 => {
            let victim_owner = ctx.rd8(rec(ctx, uid));
            let attacker_owner = ctx.direct(|ctx| buildings::owner(ctx, attacker)).0 as u8;
            break_alliance(ctx, attacker_owner, victim_owner);
        }
        1 | 4 => {
            let attacker_owner = ctx.rd8(rec(ctx, attacker));
            let victim_owner = ctx.rd8(rec(ctx, uid));
            break_alliance(ctx, attacker_owner, victim_owner);
            let vr = rec(ctx, uid);
            let owner = ctx.rd8(vr);
            if owner != attacker_owner && owner == LIST_OWNER.get(ctx) {
                let (tick, focus) = (TICK_COUNTER.get(ctx), FOCUS_TICK.get(ctx));
                if focus > tick || tick.wrapping_sub(focus) >= 0xc8 {
                    FOCUS_TICK.set(ctx, tick);
                    FOCUS_TILE.set(ctx, ctx.rd16(vr + 0x7c));
                    let key = (ctx.rd8(vr + 1) as u32) << 16 | 0x700;
                    // The volume pushed, then the return address.
                    ctx.with_stack(8, |ctx, base| {
                        ctx.wr32(base.wrapping_add(4), 0x100);
                        sound::start_in_bank(ctx, 0x50, key, 0x496ac8, 0, 0x100)
                    });
                }
            }
        }
        _ => {}
    }
}
