//! The AI's planner and unit events (P3-041): the once-per-period military and diplomacy
//! planner, the clan setup at the start of a mission, the hand-over of a unit's events to its
//! squad, and the zone target list. Roles of fields are *unverified* unless a port says so.

use super::{control, squads, tasks, zones};
use crate::layout::TICK_COUNTER;
use crate::layout::ai::{AiClanB, AiClanC, Squad, UNIT_TYPE_MASKS, ai_zone};
use crate::layout::research::{AGRICULTURE, RELIGION};
use crate::layout::units::UNITS_PTR;
use crate::port::{Ctx, Mem, Regs, port};
use crate::rules::Fix;

const UNIT_STRIDE: u32 = 0x114;
const BUILDINGS: u32 = 0x49a0c8;
/// The value of a unit type to the AI (a dword per type).
const UNIT_VALUES: u32 = 0x498cf4;
/// The same for a building type.
const BUILDING_VALUES: u32 = 0x498d5c;
/// Per squad kind, a pointer to a table of event handlers (guest functions).
pub(crate) const HANDLER_TABLES: u32 = 0x498e94;
/// The four clans' state, 16 bytes each ([`crate::layout::players::ClanState`]).
const CLAN_STATE: u32 = 0x51a98c;
/// The thresholds the planner compares strengths with, and the planning period; dwords after
/// the zone records of [`AiClanC`] (shared by all clans).
const BIG_ATTACK: u32 = 0x521350;
const SMALL_ATTACK: u32 = 0x521354;
const MIN_STOCK: u32 = 0x521358;
const MIN_DEFENCE: u32 = 0x521360;
const PERIOD: u32 = 0x521364;

fn unit_rec(ctx: &Ctx, slot: u32) -> u32 {
    UNITS_PTR.get(ctx).wrapping_add(slot.wrapping_mul(UNIT_STRIDE))
}

fn clan_rec(clan: u32) -> u32 {
    AiClanC::BASE.wrapping_add(clan.wrapping_mul(0x1144))
}

/// Calls `pick_unit_to_train` with its two stack arguments (the pointer of the third budget and
/// the unit type the clan last picked for the list).
fn pick(ctx: &mut Ctx, clan: u32, list: u32, a: u32, b: u32, c: u32, last: u32) -> u32 {
    ctx.with_stack(12, |ctx, sp| {
        ctx.wr32(sp.wrapping_add(4), c);
        ctx.wr32(sp.wrapping_add(8), last);
        control::pick_unit_to_train(ctx, clan, list, a, b)
    })
}

/// Guest `0x4866d7`: the planner of AI clan `clan` (below 4 for the first part). Every
/// `period * clan / 4` ticks into the period it queues a task of kind 0x27 (or, when it draws
/// 0 and the clan's counter 0x10 is above 0, 0x2a) unless one is queued already. Every period
/// of the clan's own (when its state byte at +3 is set) it picks unit types to train for the
/// three lists, sums the value of the units in its first squad, finds the clan it likes least
/// (allies count 25 higher), and queues an attack task (0x24: with parameter 5 when the clan
/// is at level 3 and the strength tops the big threshold, 6 for the small one), else a defence
/// task (0x25, 3) when the target's military value is under the threshold, else a task 0x24
/// with parameter 2 when its stock is high enough. What it did is stored at +0x18 of the
/// clan's [`AiClanC`] record. Returns 0.
#[port(0x4866d7, frame = 0x40, abi = "eax=clan:i32 -> eax", check = 0x6659_fcac, clobbers = "edx, eflags")]
pub fn plan(ctx: &mut Ctx, clan: i32) -> u32 {
    let c = clan as u32;
    let rec = clan_rec(c);
    if clan < 4 {
        let share = (ctx.rd32(PERIOD) as i32).wrapping_mul(clan) / 4;
        let period = ctx.rd32(PERIOD);
        if TICK_COUNTER.get(ctx) % period == share as u32 {
            let kind = if zones::rand(ctx, 3) == 0 {
                if super::counter(ctx, c, 0x10) == 0 {
                    return plan_second(ctx, c, rec);
                }
                0x2a
            } else {
                0x27
            };
            if tasks::find_with(ctx, c, kind, 0, [0; 6]) == -1 {
                tasks::add(ctx, c, kind as i32, 0, 0, 0, 0, 0, 0);
            }
        }
    }
    plan_second(ctx, c, rec)
}

/// The part of [`plan`] after the periodic task: the clan's own period.
fn plan_second(ctx: &mut Ctx, c: u32, rec: u32) -> u32 {
    let d0 = ctx.rd32(rec);
    // A zero period is a divide error in the original, and so here.
    #[allow(clippy::manual_is_multiple_of)]
    let off_beat = TICK_COUNTER.get(ctx) % d0 != 0;
    if off_beat {
        return 0;
    }
    if ctx.rd8(CLAN_STATE.wrapping_add(c << 4).wrapping_add(3)) == 0 {
        return 0;
    }
    let phase = ctx.with_stack(0x40, |ctx, base| plan_clan(ctx, c, rec, base));
    ctx.wr32(rec.wrapping_add(0x18), phase);
    0
}

/// The body of the clan's own period; the value for +0x18 of its record.
fn plan_clan(ctx: &mut Ctx, c: u32, rec: u32, base: u32) -> u32 {
    // The four words the stock lands in, where the original keeps them in its frame.
    let (food, stone, metal, zero) =
        (base.wrapping_add(0x1c), base.wrapping_add(0x20), base.wrapping_add(0x24), base.wrapping_add(0x28));
    // The clan is pushed, then the return address.
    crate::economy::stock::amounts_into(ctx, food, stone, metal, zero, c as u8);
    for (field, list) in [
        (0xc, crate::layout::ai::AI_ZONE_TABLE_B + 0x14),
        (0x10, 0x498cec),
        (0x14, crate::layout::ai::AI_ZONE_TABLE_B + 0x1c),
    ] {
        let last = ctx.rd32(rec.wrapping_add(field));
        let picked = pick(ctx, c, list, food, stone, metal, last);
        if picked != 0xff {
            ctx.wr32(rec.wrapping_add(field), picked);
        }
    }
    // The strength of the first squad of kind 0.
    let head = squads::head(ctx, c, 0);
    let sq = (head as u32).wrapping_shl(5).wrapping_add(Squad::BASE);
    let mut strength = 0u32;
    if sq != 0 && ctx.rd16(sq.wrapping_add(0x12)) != 0 {
        let mut u = squads::first_unit(ctx, head as u32) & 0xffff;
        while u != 0xffff {
            if crate::units::ops::is_active_reg(ctx, u as u16) & 0xff != 0 {
                let kind = ctx.rd8(unit_rec(ctx, u).wrapping_add(1)) as u32;
                strength = strength.wrapping_add(ctx.rd32(UNIT_VALUES.wrapping_add(kind * 4)));
            }
            u = squads::next_unit(ctx) & 0xffff;
        }
    }
    let strength = strength as i32;
    let level = super::d1c(ctx, c);
    // The clan liked least.
    let mut best = 0u32;
    let mut best_score = 500i32;
    for other in 0..4u32 {
        if other == c {
            continue;
        }
        let mut score = crate::diplomacy::attitude_bits(ctx, c as u8, other as u8) as i16 as i32;
        if crate::diplomacy::allied(ctx, c as u8, other as u8) {
            score += 0x19;
        }
        if score < best_score {
            best = other;
            best_score = score;
        }
    }
    if level == 3 && strength > ctx.rd32(BIG_ATTACK) as i32 {
        tasks::add(ctx, c, 0x24, 0, best, 5, 0, 0, 0);
        return 1;
    }
    if strength > ctx.rd32(SMALL_ATTACK) as i32 {
        tasks::add(ctx, c, 0x24, 0, best, 6, 0, 0, 0);
        return 6;
    }
    // The military value of the target's active units of the types in the mask.
    let mut theirs = 0u32;
    for slot in 0..0x320u32 {
        if crate::units::ops::is_active_reg(ctx, slot as u16) & 0xff == 0 {
            continue;
        }
        if crate::units::records::owner_reg(ctx, slot as u16) as u8 as u32 != best {
            continue;
        }
        let kind = crate::units::kind(ctx, slot as u16).0 as u8;
        if (1u32 << (kind & 31)) & 0x03f1_991f != 0 {
            theirs = theirs.wrapping_add(ctx.rd32(UNIT_VALUES.wrapping_add(kind as u32 * 4)));
        }
    }
    if (theirs as i32) < ctx.rd32(MIN_DEFENCE) as i32 {
        tasks::add(ctx, c, 0x25, 0, best, 3, 0, 0, 0);
        return 8;
    }
    if (super::stock_total(ctx, best as u8) as i32) < ctx.rd32(MIN_STOCK) as i32 {
        return 0;
    }
    tasks::add(ctx, c, 0x24, 1, best, 2, 0, 0, 0);
    9
}

/// The value of target `id` (bit 15: a building) of the zone target list: what it still needs.
fn target_need(ctx: &Ctx, id: u32) -> i32 {
    if id & 0x8000 != 0 {
        let b = BUILDINGS.wrapping_add((id & 0x7fff).wrapping_mul(UNIT_STRIDE));
        ctx.rd16(b.wrapping_add(0xa)) as i32 - ctx.rd16(b.wrapping_add(6)) as i32
    } else {
        ctx.rd16(unit_rec(ctx, id & 0xffff).wrapping_add(0x9a)) as i32
    }
}

/// Guest `0x487b78`: adds `target` (a unit slot, or a building with bit 15 set) of a clan other
/// than `clan` to the target list of zone `zone` ([`ai_zone`]) of `clan`, kept in order of the
/// target's value to the AI ([`UNIT_VALUES`] or [`BUILDING_VALUES`], highest first), then attacks it
/// ([`control::zone_attack`]). A target that is listed already gets only the attack, when its
/// done-so-far word is 0, and a full list (32) takes none. Among equal values the original puts the
/// target before the last one that has more left to do, and only if one of a lesser value follows;
/// else it goes behind them all. With fix C25 it goes before the first that has more left to do.
/// AL is 1 when it was added, else 0; the rest of EAX is what the original leaves (the zone
/// record's address for an attack, the word that decided the exit otherwise).
#[port(
    0x487b78,
    frame = 0x28,
    abi = "eax=clan:u32, edx=zone:u32, ebx=target:u32 -> eax",
    check = 0x7b79_25da,
    clobbers = "edx, ebx, eflags"
)]
pub fn zone_add_target(ctx: &mut Ctx, clan: u32, zone: u32, target: u32) -> u32 {
    let building = target & 0x8000 != 0;
    let owner = if building {
        crate::buildings::owner(ctx, (target & 0x7fff) as u16).0 & 0xff
    } else {
        crate::units::records::owner_reg(ctx, target as u16) & 0xff
    };
    if owner == clan {
        return 0;
    }
    let z = ai_zone(clan, zone).addr;
    let count = ctx.rd16(z.wrapping_add(0xe)) as u32;
    if count as i32 >= 0x20 {
        return count & 0xff00;
    }
    let value = (if building {
        let kind = ctx.rd8(BUILDINGS.wrapping_add((target & 0x7fff).wrapping_mul(UNIT_STRIDE)).wrapping_add(8)) as u32;
        ctx.rd32(BUILDING_VALUES.wrapping_add(kind * 4))
    } else {
        let kind = ctx.rd8(unit_rec(ctx, target & 0xffff).wrapping_add(1)) as u32;
        ctx.rd32(UNIT_VALUES.wrapping_add(kind * 4))
    }) as u8 as u32;
    let c25 = ctx.rules().has(Fix::C25);
    // `after` is the entry the target goes before, set at the first of a lesser value; `tie` the
    // last of equal value so far that has more left to do than the target (with C25 the first).
    let (mut after, mut tie) = (-1i32, -1i32);
    let mut i = 0i32;
    let mut p = z.wrapping_add(0x10);
    while i < ctx.rd16(z.wrapping_add(0xe)) as i32 && after == -1 {
        let entry = ctx.rd16(p) as u32;
        if entry == target {
            let done = ctx.rd16(p.wrapping_add(2)) as u32;
            if done != 0 {
                return done & 0xff00;
            }
            control::zone_attack(ctx, z, i as u32);
            return z & !0xff;
        }
        let weight = ctx.rd16(p.wrapping_add(4)) as u32;
        if weight == value {
            if target_need(ctx, target) < target_need(ctx, entry) && !(c25 && tie != -1) {
                tie = i;
            }
        } else if (weight as i32) < value as i32 {
            after = if tie == after { i } else { tie };
        }
        p = p.wrapping_add(8);
        i += 1;
    }
    // The search goes on to the end of the equals, as the target may be listed among them.
    if c25 && after == -1 {
        after = tie;
    }
    let count = ctx.rd16(z.wrapping_add(0xe)) as u32;
    let at = if after == -1 {
        count
    } else {
        // Make room: move the entries from the last down to `after` one place up.
        let mut j = count as i32 - 1;
        while j >= after {
            let from = z.wrapping_add(0x10).wrapping_add((j as u32) << 3);
            let (lo, hi) = (ctx.rd32(from), ctx.rd32(from.wrapping_add(4)));
            ctx.wr32(from.wrapping_add(8), lo);
            ctx.wr32(from.wrapping_add(12), hi);
            j -= 1;
        }
        after as u32
    };
    let e = z.wrapping_add(0x10).wrapping_add(at << 3);
    ctx.wr16(e.wrapping_add(4), value as u16);
    ctx.wr16(e, target as u16);
    ctx.wr16(e.wrapping_add(2), 0);
    let n = ctx.rd16(z.wrapping_add(0xe)).wrapping_add(1);
    ctx.wr16(z.wrapping_add(0xe), n);
    control::zone_attack(ctx, z, at);
    (z & !0xff) | 1
}

/// Guest `0x4860a3`: the building of the clan owning unit `slot` that the unit is nearest to,
/// from the clan's eight slots ([`AiClanB::slots`]): the one whose centre is closest to the
/// unit's second tile copy, within a squared distance of 0x400; 0xffff when none, or when the
/// owner is not one of clans 0-3.
#[port(0x4860a3, abi = "eax=slot:u16 -> eax", check = 0x409a_2112, clobbers = "eflags")]
pub fn nearest_building(ctx: &mut Ctx, slot: u16) -> u32 {
    let owner = crate::units::records::owner_reg(ctx, slot) as u8 as u32;
    if owner >= 4 {
        return 0xffff;
    }
    let slots = AiClanB::at(owner).addr.wrapping_add(0x5c);
    let (mut best, mut found) = (0x01ff_ffffu32, 0xffffu32);
    for k in 0..8u32 {
        let id = ctx.rd16(slots.wrapping_add(k * 2));
        if id == 0xffff {
            continue;
        }
        let at = crate::units::records::tile_7c_reg(ctx, slot) & 0xffff;
        let centre = crate::buildings::area::occupied_centre(ctx, id) & 0xffff;
        let d = control::tile_dist_sq(ctx, centre, at);
        if d < best && d < 0x400 {
            best = d;
            found = id as u32;
        }
    }
    found
}

/// The squad `squads::head(owner, kind)` of unit `slot`'s owner (inline, as in the original).
fn owner_head(ctx: &mut Ctx, slot: u32, kind: u32) -> i32 {
    let owner = ctx.rd8(unit_rec(ctx, slot)) as u32;
    squads::head_inline(ctx, owner, kind)
}

/// Puts unit `slot` at the front of the squad `head` (the one it had been taken out of is not
/// touched): its next link, its squad and the squad's first unit and count are set. Nothing
/// when the squad address comes out as 0.
fn push_unit(ctx: &mut Ctx, slot: u32, head: u32) {
    let sq = head.wrapping_shl(5).wrapping_add(Squad::BASE);
    if sq == 0 {
        return;
    }
    let u = unit_rec(ctx, slot);
    let first = ctx.rd16(sq.wrapping_add(0x10));
    ctx.wr16(u.wrapping_add(0x108), first);
    ctx.wr32(u.wrapping_add(0x10c), head);
    let n = ctx.rd16(sq.wrapping_add(0x12));
    ctx.wr16(sq.wrapping_add(0x10), slot as u16);
    ctx.wr16(sq.wrapping_add(0x12), n.wrapping_add(1));
}

/// A task of kind `cmd` for the owner of unit `slot` with the unit as its first key.
fn unit_task(ctx: &mut Ctx, slot: u32, cmd: i32) {
    // The four stack arguments of `add` are pushed below the frame (0x2c, counted from the
    // entry ESP) before the owner is looked up.
    let owner = ctx.with_stack(0x2c + 0x10, |ctx, _| crate::units::records::owner_reg(ctx, slot as u16)) & 0xff;
    tasks::add(ctx, owner, cmd, slot, 0, 0, 0, 0, 0);
}

/// Joins unit `slot` to its owner's squad of kind 0, and when its type's mask has bit 9 asks
/// for a task of kind 0x10.
fn join_kind_0(ctx: &mut Ctx, slot: u32) {
    let fallback = owner_head(ctx, slot, 0) as u32;
    squads::join_kind_squad(ctx, slot, fallback);
    let kind = crate::units::kind(ctx, slot as u16).0 as u8 as u32;
    if ctx.rd8(UNIT_TYPE_MASKS.addr.wrapping_add(kind * 4).wrapping_add(1)) & 2 != 0 {
        unit_task(ctx, slot, 0x10);
    }
}

/// Guest `0x4829c8`: tells the squad of unit `slot` what happened to it, for units of AI clans
/// (any other controller does nothing). `event`:
/// 0x41 the unit leaves its squad and joins the owner's squad of kind 10;
/// 0x42 it leaves that squad and joins one of kind 11 ([`squads::join_kind_squad`]);
/// 0x43 it joins the squad of kind 10, and its owner gets task 0x17 when it has a squad of kind
/// 20 for the unit's type, else 9;
/// 0x44 it leaves its squad, which lets go of its zone (and the zone's task) and its own task;
/// 0x45 and 0x46 (which first leaves the squad of kind 10) it joins the squad of kind 0, and
/// when its type's mask has bit 9, task 0x10 is asked for;
/// 0x48 to 0x4c call the squad kind's handlers 0, 8, 4, 0x10 and 0xc ([`HANDLER_TABLES`]) with
/// the slot and `arg`; 0x4a also and 0x4b instead (for a squad of no kind) reset the zone's
/// task and send the unit to storage.
#[port(
    0x4829c8,
    frame = 0x2c,
    abi = "eax=slot:u16, edx=event:u8, ebx=arg:u16",
    check = 0x703c_b06b,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn unit_event(ctx: &mut Ctx, slot: u16, event: u8, arg: u16) {
    let s = slot as u32;
    let owner = ctx.rd8(unit_rec(ctx, s)) as u32;
    if crate::players::controller(ctx, owner as u8) != 2 {
        return;
    }
    let idx = ctx.rd32(unit_rec(ctx, s).wrapping_add(0x10c));
    let mut sq = if idx == u32::MAX { 0 } else { idx.wrapping_shl(5).wrapping_add(Squad::BASE) };
    if event.wrapping_sub(0x41) > 0xb {
        return;
    }
    match event {
        0x41 => {
            if sq == 0 {
                return;
            }
            squads::remove_unit(ctx, idx, slot);
            let head = owner_head(ctx, s, 10);
            push_unit(ctx, s, head as u32);
        }
        0x42 => {
            let head = owner_head(ctx, s, 10);
            squads::remove_unit(ctx, head as u32, slot);
            let fallback = owner_head(ctx, s, 11);
            squads::join_kind_squad(ctx, s, fallback as u32);
        }
        0x43 => {
            let head = owner_head(ctx, s, 10);
            push_unit(ctx, s, head as u32);
            let (owner, ty) = {
                let u = unit_rec(ctx, s);
                (ctx.rd8(u) as u32, ctx.rd8(u.wrapping_add(1)) as u32)
            };
            let mut p = squads::head_inline(ctx, owner, 20);
            while p != -1 {
                let q = (p as u32).wrapping_shl(5).wrapping_add(Squad::BASE);
                if ctx.rd8(q.wrapping_add(0x1a)) as u32 == ty {
                    break;
                }
                p = ctx.rd32(q.wrapping_add(4)) as i32;
            }
            unit_task(ctx, s, if p == -1 { 9 } else { 0x17 });
        }
        0x44 => {
            if sq == 0 {
                return;
            }
            let zone = ctx.rd32(sq.wrapping_add(0xc));
            if zone != u32::MAX {
                control::zone_unit_leaves(ctx, s, zone);
                let zone = ctx.rd32(sq.wrapping_add(0xc));
                control::reset_zone_task(ctx, owner, zone, u32::MAX);
            }
            squads::remove_unit(ctx, idx, slot);
            if ctx.rd32(sq.wrapping_add(0x1c)) != 0 && ctx.rd32(sq.wrapping_add(8)) != u32::MAX {
                let value = if ctx.rd8(sq.wrapping_add(0x1c)) & 1 != 0 { 1 } else { u32::MAX };
                let task = ctx.rd32(sq.wrapping_add(8));
                tasks::reset(ctx, task, value);
            }
        }
        0x45 => join_kind_0(ctx, s),
        0x46 => {
            let head = owner_head(ctx, s, 10);
            squads::remove_unit(ctx, head as u32, slot);
            join_kind_0(ctx, s);
        }
        0x48 | 0x49 | 0x4c => {
            let off = match event {
                0x48 => 0,
                0x49 => 8,
                _ => 0xc,
            };
            if let Some(handler) = handler(ctx, sq, off) {
                call_handler(ctx, handler, sq, s, arg as u32);
            }
        }
        0x4a => {
            if sq == 0 {
                return;
            }
            if let Some(handler) = handler(ctx, sq, 4) {
                sq = call_handler(ctx, handler, sq, s, 0).ecx;
            }
            let zone = ctx.rd32(sq.wrapping_add(0xc));
            if zone != u32::MAX {
                control::reset_zone_task(ctx, owner, zone, 1);
            }
        }
        0x4b => {
            if sq == 0 {
                return;
            }
            if ctx.rd8(sq.wrapping_add(0x1b)) == 0xff {
                crate::units::lifecycle::flee_to_storage(ctx, slot);
            } else if let Some(handler) = handler(ctx, sq, 0x10) {
                call_handler(ctx, handler, sq, s, 0);
            }
        }
        _ => {}
    }
}

/// Handler `off` of the squad `sq`'s kind, when it has a kind (0xff: none) and the handler is set.
/// 0 for no squad.
fn handler(ctx: &mut Ctx, sq: u32, off: u32) -> Option<u32> {
    if sq == 0 {
        return None;
    }
    let kind = ctx.rd8(sq.wrapping_add(0x1b)) as u32;
    if kind == 0xff {
        return None;
    }
    let table = ctx.rd32(HANDLER_TABLES.wrapping_add(kind * 4));
    let h = ctx.rd32(table.wrapping_add(off));
    (h != 0).then_some(h)
}

/// Calls a squad kind's handler. The original keeps the squad in ECX across the call, so the
/// handler is entered with it and ECX is read back after it.
fn call_handler(ctx: &mut Ctx, handler: u32, sq: u32, slot: u32, arg: u32) -> Regs {
    ctx.call(handler, Regs { eax: slot, edx: arg, ecx: sq, ..Regs::default() }, &[])
}

/// The clan state byte offsets of [`init_clans`]: 0 and 1 phases, 2 and 3 flags, 4 set when the
/// clan has no unit, 5 to 8 the cumulative weights of the four research areas (the top bytes of
/// the dwords the original reads) and 9.
const WEIGHTS: u32 = 5;

/// A signed weight byte of the clan state at `p`.
fn weight(ctx: &Ctx, p: u32, i: u32) -> i32 {
    ctx.rd8(p.wrapping_add(WEIGHTS + i)) as i8 as i32
}

/// Guest `0x47f36e`: sets the AI clans up at the start or load of a mission. For every AI clan:
/// when its four cumulative research weights are all 0, they are drawn (a share of 100 for one
/// area, the rest shared out, the area picked by clan: 0 for clan 3, 1 for clan 1, else drawn;
/// the first three are stored, the fourth is 100); when they are not all -1 the areas whose
/// items are all researched are set to -1, one area is drawn from the weights (again while it
/// is the last and the mission is below 7) and made the clan's research area (with fix C22
/// [`open_area`] picks it); then the clan is marked without units (+4 = 1) when it has no unit,
/// else its phases and zone parameters are reset. Then the task pool, squads, buildings, economy and zones are set up and the waves
/// form their squads: the first failing step's code, else 0.
#[port(0x47f36e, frame = 0x34, abi = "-> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn init_clans(ctx: &mut Ctx) -> u32 {
    let mut p = CLAN_STATE;
    for clan in 0..4u32 {
        if crate::players::controller_reg(ctx, clan) & 0xff == 2 {
            init_clan(ctx, clan, p);
        }
        p = p.wrapping_add(0x10);
    }
    let err = tasks::init_pool(ctx);
    if err != 0 {
        return err;
    }
    let err = squads::reset_all(ctx);
    if err != 0 {
        return err;
    }
    let err = super::economy::scan_buildings(ctx);
    if err != 0 {
        return err;
    }
    super::clear_clan_state_tail(ctx);
    let err = super::economy::init_economy(ctx);
    if err != 0 {
        return err;
    }
    let err = control::init_zones(ctx);
    if err != 0 {
        return err;
    }
    super::waves::form_squads(ctx);
    0
}

/// [`init_clans`] for the AI clan `clan` whose state is at `p`.
fn init_clan(ctx: &mut Ctx, clan: u32, p: u32) {
    // The original reads the weights one at a time and stops at the first that differs.
    let is_all = |ctx: &Ctx, v: i32| {
        let mut ok = true;
        for i in 0..4 {
            if weight(ctx, p, i) != v {
                ok = false;
                break;
            }
        }
        ok
    };
    if is_all(ctx, 0) {
        let favoured = if clan == 3 {
            0
        } else if clan == 1 {
            1
        } else {
            zones::rand(ctx, 4)
        };
        let v = zones::rand(ctx, 20) as i32 + 0x1e;
        let share = (100 - v) / 3;
        let mut acc = 0i32;
        for k in 0..3u32 {
            acc = acc.wrapping_add(if k == favoured { v } else { share });
            ctx.wr8(p.wrapping_add(WEIGHTS + k), acc as u8);
        }
        ctx.wr8(p.wrapping_add(8), 100);
    }
    let c22 = ctx.rules().has(Fix::C22);
    // With C22 a clan that has finished every area is looked at too: a saved game of the original
    // rules may have left it with an area that does not exist.
    if c22 || !is_all(ctx, -1) {
        for i in 0..4u32 {
            let items = crate::layout::research::ITEM_COUNTS.get(ctx, i) as i32;
            let done = crate::research::record_byte(ctx, clan as u8, i as u16) as i32;
            if done >= items {
                ctx.wr8(p.wrapping_add(WEIGHTS + i), 0xff);
            }
        }
        let area = if c22 { open_area(ctx, clan, p) } else { drawn_area(ctx, p) };
        crate::research::set_area(ctx, clan as u8, area as u8);
    }
    let mut has_unit = false;
    for slot in 0..0x320u32 {
        if crate::units::ops::is_active_reg(ctx, slot as u16) & 0xff != 0 && ctx.rd8(unit_rec(ctx, slot)) as u32 == clan
        {
            has_unit = true;
            break;
        }
    }
    if !has_unit {
        ctx.wr8(p.wrapping_add(4), 1);
    } else {
        ctx.wr8(p.wrapping_add(4), 0);
        ctx.wr8(p, 0);
        super::set_phase_a(ctx, clan, 0);
        super::set_phase_b(ctx, clan, 0);
        zones::set_params(ctx, clan, 0);
        ctx.wr8(p.wrapping_add(1), 0);
        ctx.wr8(p.wrapping_add(2), 1);
        ctx.wr8(p.wrapping_add(3), 0);
        ctx.wr8(p.wrapping_add(9), 0);
    }
}

/// The research area the original draws for the clan whose state is at `p`. A draw past the last
/// unfinished area gives 4, which does not exist (it reads one byte past the weights), and with only
/// religion left before mission 7 it never ends.
fn drawn_area(ctx: &mut Ctx, p: u32) -> i32 {
    loop {
        let r = zones::rand(ctx, 100) as i32;
        let mut j = 0u32;
        while j < 4 && r >= weight(ctx, p, j) {
            j += 1;
        }
        let mut area = j as i32;
        if weight(ctx, p, j) == -1 {
            area = -1;
            let mut k = 0u32;
            while k < 4 && area == -1 {
                if weight(ctx, p, k) != -1 {
                    area = k as i32;
                }
                k += 1;
            }
        }
        if !(area == 3 && (crate::campaign::mission(ctx).0 as u32) < 7) {
            break area;
        }
    }
}

/// Fix C22: the research area of the clan whose state is at `p`, drawn as by [`drawn_area`] but only
/// among the areas that are open: not finished, and religion ([`RELIGION`]) from mission 7 on. A
/// draw that gives no open area is made again, as the original does for religion; if no draw can
/// give one, the first open area is taken. Without any open area nothing is drawn and the clan
/// keeps its area, as the original leaves a clan that has finished them all: a finished area gets
/// no more discoveries. If the one it has does not exist or is a religion it may not have yet, it is
/// given agriculture, which is finished then.
fn open_area(ctx: &mut Ctx, clan: u32, p: u32) -> i32 {
    let last = if (crate::campaign::mission(ctx).0 as u32) < 7 { RELIGION } else { RELIGION + 1 };
    // A finished area's weight is -1, which no draw is below.
    let drawn = |ctx: &Ctx, r: i32| (0..4).find(|&k| r < weight(ctx, p, k)).filter(|&k| k < last);
    let Some(first) = (0..last).find(|&k| weight(ctx, p, k) != -1) else {
        let area = crate::research::area(ctx, clan as u8) as u32;
        return if area < last { area as i32 } else { AGRICULTURE as i32 };
    };
    if !(0..100).any(|r| drawn(ctx, r).is_some()) {
        return first as i32;
    }
    loop {
        let r = zones::rand(ctx, 100) as i32;
        if let Some(area) = drawn(ctx, r) {
            return area as i32;
        }
    }
}
