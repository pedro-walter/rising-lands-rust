//! The AI's reactions to buildings and units (P3-042): the event hook of a building, and a set of
//! handlers no code in the executable calls (they take two unit slots, or a unit and a squad
//! target). Roles are *unverified*.

use super::planner::{nearest_building, zone_add_target};
use super::{attack, control, planner, tasks, zones};
use crate::layout::ai::AiClan;
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::{Ctx, Mem, port};
use crate::units::{lifecycle, ops, records, state};
use crate::{buildings, players};

/// The first squad record; the dword at +0xc of a squad is the zone it serves (-1 for none).
const SQUADS: u32 = 0x51a9e0;
/// The dword at +0x10c of a unit: the squad it belongs to.
const UNIT_SQUAD: u32 = 0x10c;

/// Guest `0x484808`: tells the AI of the owner of building `id` (when it is a clan below 4 run by
/// the computer, controller 2) about `event`: 1 a building was added, 2 one was lost, 3 one
/// changed, 4 a unit `unit` was seen near one.
///
/// * 1: a building of kind 3 is put in the clan's slots ([`zones::add_slot`]); tasks keyed by the
///   kind are reclaimed ([`super::economy::reclaim_tasks`]).
/// * 2: the counters for the kind (words) and the clan's total (+0x6c) go down, a kind 3 building
///   leaves the slots ([`zones::remove_slot`]) and the tasks keyed by the id are reclaimed.
/// * 3: the tasks keyed by the id are reclaimed.
/// * 4: the zone around the unit's tile gets the unit as a target; when there is no zone a task
///   0x13 keyed by the building starts.
#[port(
    0x484808,
    frame = 0x14,
    abi = "eax=id:u16, edx=event:u8, ebx=unit:u16",
    check = 0x3589_01e8,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn building_event(ctx: &mut Ctx, id: u16, event: u8, unit: u16) {
    let owner = buildings::owner(ctx, id).0 & 0xff;
    if owner >= 4 {
        return;
    }
    if players::controller_reg(ctx, owner) & 0xff != 2 {
        return;
    }
    let rec = AiClan::at(owner).addr;
    let key = match event.wrapping_sub(1) {
        0 => {
            let kind = buildings::kind(ctx, id) & 0xff;
            if kind == 3 {
                zones::add_slot(ctx, owner, id);
            }
            kind
        }
        1 => {
            let kind = buildings::kind(ctx, id) & 0xff;
            let at = rec.wrapping_add(kind * 2);
            let n = ctx.rd16(at).wrapping_sub(1);
            ctx.wr16(at, n);
            let total = ctx.rd32(rec.wrapping_add(0x6c)).wrapping_sub(1);
            ctx.wr32(rec.wrapping_add(0x6c), total);
            if kind == 3 {
                zones::remove_slot(ctx, owner, id as u32);
            }
            id as u32
        }
        2 => id as u32,
        3 => {
            let tile = records::tile_7c_reg(ctx, unit) & 0xffff;
            let zone = zones::zone_at(ctx, owner, tile as i32);
            if zone == u32::MAX {
                tasks::add(ctx, owner, 0x13, id as u32, 0, 0, 0, 0, 0);
            } else {
                zone_add_target(ctx, owner, zone, unit as u32);
            }
            return;
        }
        _ => return,
    };
    super::economy::reclaim_tasks(ctx, rec, event as u32, key);
}

/// Guest `0x4897c9`: sends unit `slot` to its storage ([`lifecycle::flee_to_storage`]); unless it
/// is then in state 0x13 it looks for the nearest building ([`nearest_building`]): when there is
/// one it saves its state, goes to state 0x13 heading for the building's centre (the building in
/// +0xc2); otherwise its word at +4 is set from +0x76 and +0x74 cleared. The result register is
/// not reproduced (no caller).
#[port(0x4897c9, abi = "eax=slot:u32", check = 0xaa6f_1619, clobbers = "eax, edx, eflags")]
pub fn flee_to_nearest_building(ctx: &mut Ctx, slot: u32) {
    let id = slot as u16;
    lifecycle::flee_to_storage(ctx, id);
    if records::state_reg(ctx, id) & 0xff == 0x13 {
        return;
    }
    let building = nearest_building(ctx, id) as u16;
    let off = slot.wrapping_mul(Unit::STRIDE);
    if building == 0xffff {
        let table = UNITS_PTR.get(ctx);
        let v = ctx.rd16(table.wrapping_add(off).wrapping_add(0x76));
        ctx.wr16(table.wrapping_add(off).wrapping_add(4), v);
        let table = UNITS_PTR.get(ctx);
        ctx.wr16(table.wrapping_add(off).wrapping_add(0x74), 0);
        return;
    }
    state::save_state(ctx, id);
    let centre = buildings::area::occupied_centre(ctx, building) as u16;
    let table = UNITS_PTR.get(ctx);
    ctx.wr16(table.wrapping_add(off).wrapping_add(0xc2), building);
    let table = UNITS_PTR.get(ctx);
    ctx.wr8(table.wrapping_add(off).wrapping_add(2), 0x13);
    ops::set_tile_7e(ctx, id, centre);
}

/// The common body of the three handlers `0x48986f`, `0x489957` and `0x489a0f` (they differ in
/// the task `cmd` only): the owner of unit `first` finds the zone of the tile of unit `second`.
/// With a zone, `second` is added as a target there (and a zone that took it has its task reset).
/// Without one, a building near the tile starts a task 0x13 keyed by it; with none either, a zone
/// of radius 5 is added and a task `cmd` starts, keyed by the owner of `second`, the tile and the
/// squad dword of `first`.
fn zone_or_task(ctx: &mut Ctx, first: u32, second: u32, cmd: i32) {
    let owner = records::owner_reg(ctx, first as u16) & 0xff;
    let tile = records::tile_7c_reg(ctx, second as u16) & 0xffff;
    let zone = zones::zone_at(ctx, owner, tile as i32);
    if zone == u32::MAX {
        let near = zones::building_near(ctx, owner, tile as i32, 5);
        if near != 0xffff {
            tasks::add(ctx, owner, 0x13, near, 0, 0, 0, 0, 0);
        } else {
            zones::add_zone(ctx, owner, tile, 5, zone);
            let squad =
                ctx.rd32(UNITS_PTR.get(ctx).wrapping_add(first.wrapping_mul(Unit::STRIDE)).wrapping_add(UNIT_SQUAD));
            let second_owner = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(second.wrapping_mul(Unit::STRIDE)));
            tasks::add(ctx, owner, cmd, second_owner as u32, tile, squad, 0, 0, 0);
        }
    } else if zone_add_target(ctx, owner, zone, second) & 0xff == 1 {
        super::control::reset_zone_task(ctx, owner, zone, u32::MAX);
    }
}

/// Guest `0x48986f`: [`zone_or_task`] with task 0x1f. No known caller; the result register is not
/// reproduced.
#[port(0x48986f, abi = "eax=first:u32, edx=second:u32", check = 0x395b_48d5, clobbers = "eax, edx, eflags")]
pub fn zone_or_task_1f(ctx: &mut Ctx, first: u32, second: u32) {
    zone_or_task(ctx, first, second, 0x1f);
}

/// Guest `0x489957`: [`zone_or_task`] with task 0x1e. No known caller.
#[port(
    0x489957,
    frame = 0x1c,
    abi = "eax=first:u32, edx=second:u32",
    check = 0x395b_48d5,
    clobbers = "eax, edx, eflags"
)]
pub fn zone_or_task_1e(ctx: &mut Ctx, first: u32, second: u32) {
    zone_or_task(ctx, first, second, 0x1e);
}

/// Guest `0x489a0f`: [`zone_or_task`] with task 0x20. No known caller.
#[port(
    0x489a0f,
    frame = 0x1c,
    abi = "eax=first:u32, edx=second:u32",
    check = 0x395b_48d5,
    clobbers = "eax, edx, eflags"
)]
pub fn zone_or_task_20(ctx: &mut Ctx, first: u32, second: u32) {
    zone_or_task(ctx, first, second, 0x20);
}

/// Adds `target` as a target of the zone of the squad of unit `unit` (nothing without a squad
/// record or zone), and resets the zone's task when it was added.
fn squad_target(ctx: &mut Ctx, unit: u32, target: u32) {
    let off = unit.wrapping_mul(Unit::STRIDE);
    let squad = ctx.rd32(UNITS_PTR.get(ctx).wrapping_add(off).wrapping_add(UNIT_SQUAD));
    let rec = squad.wrapping_shl(5).wrapping_add(SQUADS);
    if rec == 0 || ctx.rd32(rec.wrapping_add(0xc)) == u32::MAX {
        return;
    }
    let zone = ctx.rd32(rec.wrapping_add(0xc));
    let owner = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(off)) as u32;
    if zone_add_target(ctx, owner, zone, target) & 0xff == 1 {
        let owner = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(off)) as u32;
        let zone = ctx.rd32(rec.wrapping_add(0xc));
        super::control::reset_zone_task(ctx, owner, zone, u32::MAX);
    }
}

/// Guest `0x489ace`: when unit `other` is of one of the types in the mask `0x3f1991f`,
/// [`squad_target`] of `unit` with `other` as target. No known caller.
#[port(0x489ace, frame = 0x10, abi = "eax=unit:u32, edx=other:u32", check = 0xbf6f_3728, clobbers = "eax, edx, eflags")]
pub fn squad_target_if_type(ctx: &mut Ctx, unit: u32, other: u32) {
    let kind = crate::units::kind(ctx, other as u16).0 & 0xff;
    if (1u32 << (kind & 31)) & 0x03f1_991f != 0 {
        squad_target(ctx, unit, other);
    }
}

/// Guest `0x489b5a`: [`squad_target`] of `unit` with `target`. No known caller.
#[port(
    0x489b5a,
    frame = 0x10,
    abi = "eax=unit:u32, edx=target:u32",
    check = 0x08c7_6586,
    clobbers = "eax, edx, eflags"
)]
pub fn squad_target_unit(ctx: &mut Ctx, unit: u32, target: u32) {
    squad_target(ctx, unit, target);
}

/// Guest `0x489bc8`: a copy of [`squad_target_unit`]. No known caller.
#[port(
    0x489bc8,
    frame = 0x10,
    abi = "eax=unit:u32, edx=target:u32",
    check = 0x08c7_6586,
    clobbers = "eax, edx, eflags"
)]
pub fn squad_target_unit_copy(ctx: &mut Ctx, unit: u32, target: u32) {
    squad_target(ctx, unit, target);
}

/// Guest `0x489c36`: [`squad_target`] of `unit` with the building `building` (bit 15 set) as
/// target. No known caller.
#[port(0x489c36, abi = "eax=unit:u32, edx=building:u32", check = 0x4a4e_1c4f, clobbers = "eax, edx, eflags")]
pub fn squad_target_building(ctx: &mut Ctx, unit: u32, building: u32) {
    squad_target(ctx, unit, building | 0x8000);
}

/// The table (indexed by the word at +0x16 of a squad) of pointers to a squad's reaction rules,
/// 12 bytes each, ended by a first byte of 0xff.
const REACTION_TABLES: u32 = 0x498b38;

/// Reads the value a reaction rule names: `width` bytes (1, 2 or 4; 0 or another width gives 0)
/// at `offset` into unit record `unit`. A zero `offset` or `width` names nothing (`None`).
fn rule_value(ctx: &Ctx, unit: u32, offset: u16, width: u8) -> Option<u32> {
    if offset == 0 || width == 0 {
        return None;
    }
    let at = (offset as u32).wrapping_add(unit);
    Some(match width {
        1 => ctx.rd8(at) as u32,
        2 => ctx.rd16(at) as u32,
        4 => ctx.rd32(at),
        _ => 0,
    })
}

/// Guest `0x47fbfd`: when `kind` is 1, runs [`unit_state_changed`] for the unit `slot`.
#[port(0x47fbfd, abi = "eax=kind:u8, edx=slot:u16", check = 0x34e7_66cf, clobbers = "eax, edx, eflags")]
pub fn state_changed_if_kind_1(ctx: &mut Ctx, kind: u8, slot: u16) {
    if kind == 1 {
        unit_state_changed(ctx, slot);
    }
}

/// Guest `0x483ed7`: when the state (+2) or the byte at +0x89 of unit `slot` differs from what was
/// last seen (+0x10a, +0x10b), records them and, for a unit of a clan below 4 run by the computer
/// (controller 2) that belongs to a squad with a pending mask (+0x1c) and a rule table, goes
/// through the rules of the squad's table (12 bytes each): a rule matches the unit's type, state
/// and (unless 0xff) the byte at +0x89. A match sets bit `rule[4]` in a mask and may fetch a value
/// (width `rule[5]` at offset `rule[6..8]`) and a building id (`rule[9]` at `rule[10..12]`), and
/// names a unit event (`rule[3]`) and a building event (`rule[8]`). With a nonzero mask the squad's
/// pending mask is cleared, its task (+8) is reset with the fetched value when the old mask
/// shares a bit with the new one (else -1), and the two events are raised unless 0 or 0xff. The
/// building id is a stack local that the original leaves uninitialised when no rule names one.
#[port(0x483ed7, abi = "eax=slot:u16", check = 0x1062_8143, clobbers = "eax, eflags")]
pub fn unit_state_changed(ctx: &mut Ctx, slot: u16) {
    // Five saved registers, six dwords of locals, the pushed slot and the return address of each
    // call; `locals` is the pushed slot, the locals follow it.
    ctx.with_stack(0x30, |ctx, base| {
        let locals = base + 4;
        let unit = UNITS_PTR.get(ctx).wrapping_add((slot as u32).wrapping_mul(Unit::STRIDE));
        if ctx.rd8(unit + 2) == ctx.rd8(unit + 0x10a) && ctx.rd8(unit + 0x89) == ctx.rd8(unit + 0x10b) {
            return;
        }
        let v = ctx.rd8(unit + 2);
        ctx.wr8(unit + 0x10a, v);
        let v = ctx.rd8(unit + 0x89);
        ctx.wr8(unit + 0x10b, v);
        if ctx.rd8(unit) >= 4 {
            return;
        }
        let owner = ctx.rd8(unit) as u32;
        if players::controller_reg(ctx, owner) & 0xff != 2 {
            return;
        }
        let squad_index = ctx.rd32(unit + UNIT_SQUAD);
        if squad_index == u32::MAX {
            return;
        }
        let squad = squad_index.wrapping_shl(5).wrapping_add(SQUADS);
        if squad == 0 {
            return;
        }
        let pending = ctx.rd32(squad + 0x1c);
        if pending == 0 {
            return;
        }
        let table = ctx.rd16(squad + 0x16) as u32;
        if table == 0xffff {
            return;
        }
        let mut rule = ctx.rd32(REACTION_TABLES.wrapping_add(table * 4));
        if rule == 0 {
            return;
        }
        let mut value = 1u32;
        let mut mask = 0u32;
        let (mut unit_event, mut building_event_kind, mut building_id) = (None, None, None);
        while ctx.rd8(rule) != 0xff {
            let kind_ok = ctx.rd8(rule) == ctx.rd8(unit + 1) && ctx.rd8(rule + 1) == ctx.rd8(unit + 2);
            let r2 = ctx.rd8(rule + 2);
            if kind_ok && (r2 == 0xff || r2 == ctx.rd8(unit + 0x89)) {
                mask |= 1u32 << (ctx.rd8(rule + 4) & 31);
                if let Some(v) = rule_value(ctx, unit, ctx.rd16(rule + 6), ctx.rd8(rule + 5)) {
                    value = v;
                }
                unit_event = Some(ctx.rd8(rule + 3));
                building_event_kind = Some(ctx.rd8(rule + 8));
                if let Some(v) = rule_value(ctx, unit, ctx.rd16(rule + 0xa), ctx.rd8(rule + 9)) {
                    building_id = Some(v);
                }
            }
            rule = rule.wrapping_add(0xc);
        }
        if mask == 0 {
            return;
        }
        let squad_index =
            ctx.rd32(UNITS_PTR.get(ctx).wrapping_add((slot as u32).wrapping_mul(Unit::STRIDE)) + UNIT_SQUAD);
        let squad = squad_index.wrapping_shl(5).wrapping_add(SQUADS);
        if squad == 0 {
            return;
        }
        // Read before the calls, as the original does: the uninitialised local.
        let building_id = building_id.unwrap_or_else(|| ctx.rd32(locals + 8));
        ctx.wr32(squad + 0x1c, 0);
        let task = ctx.rd32(squad + 8);
        if task != u32::MAX {
            let v = if pending & mask != 0 { value } else { u32::MAX };
            tasks::reset(ctx, task, v);
        }
        if let Some(e) = unit_event.filter(|&e| e != 0 && e != 0xff) {
            planner::unit_event(ctx, slot, e, 0);
        }
        if let Some(e) = building_event_kind.filter(|&e| e != 0 && e != 0xff) {
            building_event(ctx, building_id as u16, e, 0);
        }
    });
}

/// Guest `0x489ca2`: for unit `slot` with a squad record: when the squad has a zone (+0xc), a unit
/// whose byte +0xb7 is 3 (building target, id +0xb8 with bit 15 set) or 1 (unit target) is taken
/// out of the zone ([`control::zone_remove_target`]); the zone is then searched for another
/// target ([`attack::attack_for_zone`]), and when there is none (0xffff, as it is when the squad
/// has no zone) the unit is sent to its tile at +0x7c and its +0xb8 is set to 0xffff. Returns what
/// is left in EAX: the unit record without a squad, else the result of the search when it found a
/// target, else the unit table. No known caller.
#[port(0x489ca2, abi = "eax=slot:u32 -> eax", check = 0x8e53_0489, clobbers = "edx, eflags")]
pub fn unit_retarget(ctx: &mut Ctx, slot: u32) -> u32 {
    // Three saved registers and the return address of each call.
    ctx.with_stack(0xc, |ctx, _| {
        let unit = UNITS_PTR.get(ctx).wrapping_add(slot.wrapping_mul(Unit::STRIDE));
        let squad = ctx.rd32(unit + UNIT_SQUAD).wrapping_shl(5).wrapping_add(SQUADS);
        if squad == 0 {
            return unit;
        }
        let found = if ctx.rd32(squad + 0xc) == u32::MAX {
            0xffff
        } else {
            let kind = ctx.rd8(unit + 0xb7);
            if kind == 3 || kind == 1 {
                let mut id = ctx.rd16(unit + 0xb8) as u32;
                if kind == 3 {
                    id |= 0x8000;
                }
                let owner = ctx.rd8(unit) as u32;
                let zone = ctx.rd32(squad + 0xc);
                control::zone_remove_target(ctx, owner, zone, id);
            }
            let zone = ctx.rd32(squad + 0xc);
            attack::attack_for_zone(ctx, slot, zone) & 0xffff
        };
        if found != 0xffff {
            return found;
        }
        let table = UNITS_PTR.get(ctx);
        let rec = slot.wrapping_mul(Unit::STRIDE);
        let tile = ctx.rd16(table.wrapping_add(rec).wrapping_add(0x7c));
        crate::units::orders::send_to(ctx, slot as u16, tile);
        let table = UNITS_PTR.get(ctx);
        ctx.wr16(table.wrapping_add(rec).wrapping_add(0xb8), 0xffff);
        table
    })
}
