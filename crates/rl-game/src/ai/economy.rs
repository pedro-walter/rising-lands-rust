//! The AI's per-clan building bookkeeping and economy steps (P3-040). The per-clan economy
//! record is [`AiEcon`]; roles of its fields are *unverified* beyond the notes on each port.

use super::{counter, squads, start_clan, tasks, zones};
use crate::buildings::roster;
use crate::economy::stock;
use crate::economy::storage::capacity;
use crate::layout::TICK_COUNTER;
use crate::layout::ai::{AI_BUILD_LISTS, AI_SITES, AiClan, AiClanB, AiEcon, Task};
use crate::layout::buildings::Building;
use crate::layout::economy::Storage;
use crate::layout::players::{CONTROLLER_AI, ClanState, player};
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;

/// `tasks::add` with only the first key.
fn add1(ctx: &mut Ctx, list: u32, cmd: i32, k0: u32) {
    tasks::add(ctx, list, cmd, k0, 0, 0, 0, 0, 0);
}

/// Whether a task of kind `cmd` with no keys is queued for `list`.
fn queued(ctx: &mut Ctx, list: u32, cmd: u32) -> bool {
    tasks::find_with(ctx, list, cmd, 0, [0; 6]) != -1
}

fn is_ai(ctx: &Ctx, clan: u32) -> bool {
    player(clan).controller(ctx) == CONTROLLER_AI
}

/// Guest `0x484310`: for each AI clan, counts its active buildings by type ([`AiClan::words`],
/// cleared first) and in total ([`AiClan::d6c`]), registers each type 3 building as a slot
/// ([`zones::add_slot`]), then takes two squads (kinds 10 and 11) and moves the units of its
/// first squad of kind 9 that are in state 14 or 7 into them. Returns 0.
#[port(0x484310, frame = 0x24, abi = "-> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn scan_buildings(ctx: &mut Ctx) -> u32 {
    for clan in 0..4u32 {
        if !is_ai(ctx, clan) {
            continue;
        }
        let rec = AiClan::at(clan);
        for i in 0..AiClan::WORDS_LEN {
            rec.set_words(ctx, i, 0);
        }
        rec.set_d6c(ctx, 0);
        for id in 0..0x3e8u32 {
            let id16 = id as u16;
            if crate::buildings::is_active(ctx, id16) == 0 {
                continue;
            }
            if crate::buildings::owner(ctx, id16).0 as u8 as u32 != clan {
                continue;
            }
            let kind = crate::buildings::kind(ctx, id16) as u8 as u32;
            let n = rec.words(ctx, kind).wrapping_add(1);
            rec.set_words(ctx, kind, n);
            let n = rec.d6c(ctx).wrapping_add(1);
            rec.set_d6c(ctx, n);
            if crate::buildings::kind(ctx, id16) as u8 == 3 {
                zones::add_slot(ctx, clan, id as u16);
            }
        }
        'done: {
            let a = squads::alloc(ctx, clan, 10);
            rec.set_squad_10(ctx, a);
            if a == -1 {
                break 'done;
            }
            let b = squads::alloc(ctx, clan, 11);
            rec.set_squad_11(ctx, b);
            if b == -1 {
                break 'done;
            }
            loop {
                let u = squads::find_kind(ctx, clan, 9) as u16;
                if u == 0xffff {
                    break;
                }
                squads::remove_from_clan_head(ctx, clan, u);
                match crate::units::records::state_reg(ctx, u) as u8 {
                    0xe => {
                        let s = rec.squad_10(ctx) as u32;
                        squads::add_unit(ctx, s, u);
                    }
                    7 => {
                        let s = rec.squad_11(ctx) as u32;
                        squads::add_unit(ctx, s, u);
                    }
                    _ => {}
                }
            }
        }
        rec.set_waiting(ctx, -1);
    }
    0
}

/// Guest `0x48453c`: every [`AiClan::phase_value`] ticks, queues a task of kind 2 (key: the
/// building) for each active building of `clan` with a nonzero alternate progress value that has
/// none yet. Then, when the clan's state byte at +2 is set, for each level 1 to 10 queues a
/// task of kind 1 (key: the type) for each type of the clan's build template (its phase) that is
/// wanted at that level, that the clan has fewer of than the level, and that it may build.
/// The first task of kind 1 queued ends the function. Returns 0.
#[port(0x48453c, frame = 0x28, abi = "eax=clan:u32 -> eax", check = 0x1f99_ed1f, clobbers = "eflags")]
#[allow(clippy::manual_is_multiple_of)] // a zero period faults in the original; `%` panics
pub fn queue_builds(ctx: &mut Ctx, clan: u32) -> u32 {
    let rec = AiClan::at(clan);
    let period = rec.phase_value(ctx);
    if TICK_COUNTER.get(ctx) % period != 0 {
        return 0;
    }
    for id in 0..0x3e8u32 {
        if crate::buildings::is_active(ctx, id as u16) == 0 {
            continue;
        }
        let b = Building::at(id);
        if b.owner(ctx) as u32 != clan || b.alternate_progress(ctx) == 0 {
            continue;
        }
        if tasks::find_with(ctx, clan, 2, 1, [id, 0, 0, 0, 0, 0]) == -1 {
            add1(ctx, clan, 2, id);
        }
    }
    if ClanState::at(clan).builds(ctx) == 0 {
        return 0;
    }
    for level in 1..=10i32 {
        let phase = rec.phase(ctx) as u32;
        // 22 pairs of bytes: a building type and how many.
        let mut t = AI_BUILD_LISTS.get(ctx, phase);
        let mut i = 0;
        while i < 0x16 {
            if (ctx.rd8(t.wrapping_add(1)) as i32) >= level {
                let ty = ctx.rd8(t) as u32;
                let have = rec.words(ctx, ty) as i32 + rec.under_way(ctx, ty) as i32;
                if have < level && roster::type_enabled(ctx, clan as u8, ty as u8) == 1 {
                    add1(ctx, clan, 1, ty);
                    return 0;
                }
            }
            t = t.wrapping_add(2);
            i += 1;
        }
    }
    0
}

/// Guest `0x48499d`: walks the tasks linked from [`AiClan`] record `rec` (head at +0x68, next
/// at +8), and takes out (resetting it, [`tasks::reset`]) each whose value at +0x10 equals
/// `key` and: for `mode` 1, whose flag byte at +0x5d has bit 1 and equals `1 << mode`; for
/// another mode, always (the value is 1 when the byte has bit `mode`, else -1). A taken task
/// has its flag byte set to 0xff.
///
/// The original takes a task out through the one looked at before it, even when that one has just
/// been taken out itself: then the second of the two stays linked, with the flag byte 0xff, and a
/// later event can wake it from whatever it does then. With fix C23 every taken task leaves, and one
/// found with the flag byte 0xff (from a saved game of the original rules, say) is only taken out.
#[port(
    0x48499d,
    frame = 0x20,
    abi = "eax=rec:u32, edx=mode:u32, ebx=key:u32",
    check = 0x3b63_a662,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn reclaim_tasks(ctx: &mut Ctx, rec: u32, mode: u32, key: u32) {
    let c23 = ctx.rules().has(Fix::C23);
    let mask = 1u32 << (mode & 31);
    let mut prev = 0xffff_ffffu32;
    let rec = AiClan::from_addr(rec);
    let mut cur = rec.waiting(ctx) as u32;
    while cur != 0xffff_ffff {
        let t = Task::at(cur);
        let next = t.next_waiting(ctx) as u32;
        let flags = t.wanted_kind(ctx) as u32;
        let value = t.wanted(ctx);
        if c23 && flags == 0xff {
            let after = t.next_waiting(ctx);
            if prev == 0xffff_ffff {
                rec.set_waiting(ctx, after);
            } else {
                Task::at(prev).set_next_waiting(ctx, after);
            }
            cur = next;
            continue;
        }
        let mut take = false;
        if mode == 1 {
            if flags & 2 != 0 && flags == mask && value == key {
                tasks::reset(ctx, cur, 1);
                take = true;
            }
        } else if value == key {
            tasks::reset(ctx, cur, if mask & flags != 0 { 1 } else { 0xffff_ffff });
            take = true;
        }
        if take {
            if cur == rec.waiting(ctx) as u32 {
                let n = t.next_waiting(ctx);
                rec.set_waiting(ctx, n);
            } else {
                let n = t.next_waiting(ctx);
                Task::at(prev).set_next_waiting(ctx, n);
            }
            t.set_wanted_kind(ctx, 0xff);
        }
        if !(take && c23) {
            prev = cur;
        }
        cur = next;
    }
}

/// Guest `0x485002`: for each AI clan, loads its economy record ([`AiEcon`]): the stock amounts
/// ([`stock::amounts_into`]) in the first three dwords and copied to +0x10, the sums at +0x20
/// cleared, +0x44 and the other list heads at +0x58.. set to -1 (+0x7c, +0x80 too, +0x84 and +0x88
/// cleared) and the words at +0x8a set to 0xffff, then takes squads of kinds 7 and 3, clearing
/// the two flag bytes at +0x9c. Returns 0, or `0x1a1a000f` when a squad is not available.
#[port(0x485002, abi = "-> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn init_economy(ctx: &mut Ctx) -> u32 {
    // Six saved registers and 0x14 bytes of locals; the amounts go to the lowest eight.
    ctx.with_stack(0x2c, init_economy_body)
}

fn init_economy_body(ctx: &mut Ctx, esp: u32) -> u32 {
    for clan in 0..4u32 {
        if !is_ai(ctx, clan) {
            continue;
        }
        let r = AiEcon::at(clan);
        // The clan is pushed.
        stock::amounts_into(ctx, esp, esp + 2, esp + 4, esp + 6, clan as u8);
        let (a, b, c) = (ctx.rd16(esp), ctx.rd16(esp + 2), ctx.rd16(esp + 4));
        for (k, v) in (0..).zip([a, b, c]) {
            r.set_stock(ctx, k, v as u32);
        }
        for k in 0..4 {
            let v = r.stock(ctx, k);
            r.set_before(ctx, k, v);
        }
        for k in 0..3 {
            r.set_taken(ctx, k, 0);
        }
        r.set_waiting(ctx, -1);
        for pair in 0..AiEcon::SITES_LEN / 2 {
            r.set_sites(ctx, 2 * pair + 1, u32::MAX);
            r.set_sites(ctx, 2 * pair, u32::MAX);
        }
        r.set_site_next(ctx, 0);
        r.set_site_count(ctx, 0);
        r.set_d80(ctx, -1);
        r.set_d7c(ctx, -1);
        for i in 0..AiClanB::SLOTS_LEN {
            AiClanB::at(clan).set_slots(ctx, i, 0xffff);
        }
        if squads::alloc(ctx, clan, 7) == -1 || squads::alloc(ctx, clan, 3) == -1 {
            return 0x1a1a_000f;
        }
        r.set_opened_4(ctx, 0);
        r.set_opened_3(ctx, 0);
    }
    0
}

/// Guest `0x485183`: the AI's economy tick for `clan`, every [`AiEcon::interval`] ticks: reloads the
/// stock amounts, then either runs the opening (start the clan's phase once the clan has
/// built two key buildings) or the steady plan (farmers, stone, population: tasks of kinds 0xb,
/// 0x15, 0xa, 8, 4, 6, 3 and 1, set by the amounts against thresholds) and releases the tasks
/// whose cost is covered. Returns 0.
///
/// Those tasks are taken out as in [`reclaim_tasks`], with the same slip: the second of two
/// neighbours can stay linked with the kind 0xff, which a later step takes for a stock at +0x3fc of
/// the record (a zone of clan 0's [`crate::layout::ai::AiClanC`]) and may subtract from. With fix C23
/// every served task leaves, and one found with the kind 0xff is only taken out.
#[port(0x485183, frame = 0x50, abi = "eax=clan:u32 -> eax", check = 0x1f99_ed1f, clobbers = "eflags")]
#[allow(clippy::manual_is_multiple_of)] // a zero interval faults in the original; `%` panics
pub fn economy_step(ctx: &mut Ctx, clan: u32) -> u32 {
    let r = AiEcon::at(clan);
    let interval = r.interval(ctx);
    if TICK_COUNTER.get(ctx) % interval != 0 {
        return 0;
    }
    for k in 0..4 {
        let v = r.stock(ctx, k);
        r.set_before(ctx, k, v);
    }
    let (a, b, c) = ctx.with_stack(0x50, |ctx, esp| {
        stock::amounts_into(ctx, esp, esp + 2, esp + 4, esp + 6, clan as u8);
        (ctx.rd16(esp), ctx.rd16(esp + 2), ctx.rd16(esp + 4))
    });
    for (k, v) in (0..).zip([a, b, c]) {
        r.set_stock(ctx, k, v as u32);
    }
    let state = ClanState::at(clan);
    if super::clan_state_byte_reg(ctx, clan) as u8 == 0 {
        if counter(ctx, clan, 3) >= 1 && r.opened_3(ctx) == 0 {
            r.set_opened_3(ctx, 1);
            add1(ctx, clan, 0xb, 0);
            add1(ctx, clan, 0xc, 0);
        }
        if counter(ctx, clan, 4) >= 1 && r.opened_4(ctx) == 0 {
            r.set_opened_4(ctx, 1);
            add1(ctx, clan, 0x15, 0);
        }
        if r.opened_3(ctx) != 0 && r.opened_4(ctx) != 0 {
            state.set_plans(ctx, 1);
            start_clan(ctx, clan);
        }
    } else {
        if r.site_count(ctx) != 0 {
            loop {
                let idx = r.site_next(ctx);
                if r.sites(ctx, idx.wrapping_mul(2).wrapping_add(1)) == u32::MAX {
                    let n = idx.wrapping_add(1);
                    r.set_site_next(ctx, n);
                    if (n as i32) >= AI_SITES.get(ctx) as i32 {
                        r.set_site_next(ctx, 0);
                    }
                    continue;
                }
                let k0 = r.sites(ctx, idx.wrapping_mul(2));
                add1(ctx, clan, 0xd, k0);
                let n = r.site_next(ctx).wrapping_add(1);
                r.set_site_next(ctx, n);
                if (n as i32) >= AI_SITES.get(ctx) as i32 {
                    r.set_site_next(ctx, 0);
                }
                break;
            }
        }
        let food = r.stock(ctx, 0) as i32;
        let before = r.before(ctx, 0) as i32;
        let growth = r.food_growth(ctx) as i32;
        let wanted = r.food_wanted(ctx) as i32;
        if food.wrapping_sub(before) > growth {
            if food <= wanted {
                r.set_standing(ctx, 1);
            } else {
                if !queued(ctx, clan, 0x15) {
                    add1(ctx, clan, 0x15, 0);
                }
                state.set_builds(ctx, 1);
                state.set_plans(ctx, 1);
                r.set_standing(ctx, 0);
            }
        } else if food > wanted {
            if !queued(ctx, clan, 0xb) {
                add1(ctx, clan, 0xb, 0);
            }
            r.set_standing(ctx, 2);
        } else {
            let mut other = true;
            if state.b1(ctx) == 1 && !queued(ctx, clan, 0xa) {
                other = false;
                if !(tasks::find_with(ctx, clan, 3, 1, [5, 0, 0, 0, 0, 0]) == -1) {
                    other = true;
                } else if !queued(ctx, clan, 8) {
                    add1(ctx, clan, 8, 0);
                }
            }
            if other {
                if state.builds(ctx) == 1 {
                    state.set_builds(ctx, 0);
                } else if state.plans(ctx) == 1 {
                    state.set_plans(ctx, 0);
                } else {
                    r.set_standing(ctx, 3);
                }
            }
        }
        if !queued(ctx, clan, 4) {
            add1(ctx, clan, 4, 0);
        }
        if counter(ctx, clan, 5) >= 1 && !queued(ctx, clan, 6) {
            add1(ctx, clan, 6, 0);
        }
        let (food, stone) = ctx.with_stack(0x50, |ctx, esp| {
            stock::available_into(ctx, esp, esp + 4, esp + 8, esp + 12, clan as u8);
            (ctx.rd16(esp) as i32, ctx.rd16(esp + 4) as i32)
        });
        let s = Storage::at(clan);
        let cap = (capacity(ctx, clan as u8) as u32).wrapping_mul(s.count(ctx) as u32) as i32;
        if cap.wrapping_sub(0xf) < food + stone && tasks::find_with(ctx, clan, 1, 1, [3, 0, 0, 0, 0, 0]) == -1 {
            add1(ctx, clan, 1, 3);
        }
    }
    // Takes out the tasks (linked from +0x44) that the amounts cover.
    let c23 = ctx.rules().has(Fix::C23);
    let mut prev = 0xffff_ffffu32;
    let mut cur = r.waiting(ctx) as u32;
    while cur != 0xffff_ffff {
        let t = Task::at(cur);
        let next = t.next_waiting(ctx) as u32;
        if c23 && t.wanted_kind(ctx) == 0xff {
            let after = t.next_waiting(ctx);
            if prev == 0xffff_ffff {
                r.set_waiting(ctx, after);
            } else {
                Task::at(prev).set_next_waiting(ctx, after);
            }
            cur = next;
            continue;
        }
        // Not range checked: 0xff is a dword far behind the record.
        let kind = t.wanted_kind(ctx) as u32;
        let cost = t.wanted(ctx);
        let have = r.stock(ctx, kind);
        let take = (cost as i32) <= (have as i32);
        if take {
            r.set_stock(ctx, kind, have.wrapping_sub(cost));
            let v = r.taken(ctx, kind).wrapping_sub(cost);
            r.set_taken(ctx, kind, v);
            tasks::reset(ctx, cur, 1);
            if cur == r.waiting(ctx) as u32 {
                let n = t.next_waiting(ctx);
                r.set_waiting(ctx, n);
            } else {
                let n = t.next_waiting(ctx);
                Task::at(prev).set_next_waiting(ctx, n);
            }
            t.set_wanted_kind(ctx, 0xff);
        }
        if !(take && c23) {
            prev = cur;
        }
        cur = next;
    }
    0
}
