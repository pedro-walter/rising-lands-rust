//! The AI's per-clan building bookkeeping and economy steps (P3-040). The per-clan economy
//! record is 0xa8 bytes from [`ECON`]; roles of its fields are *unverified* beyond the notes on
//! each port.

use super::{counter, squads, start_clan, tasks, zones};
use crate::buildings::roster;
use crate::economy::stock;
use crate::layout::TICK_COUNTER;
use crate::layout::ai::AiClan;
use crate::layout::players::{ClanState, PLAYERS_PTR};
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;

/// The per-clan economy records (`ai_clan + 0x1f0`), 0xa8 bytes each.
pub const ECON: u32 = 0x51ba3c;
/// The AI's build templates: a pointer per phase to 22 pairs (type, level).
const BUILD_TEMPLATES: u32 = 0x498c24;
/// Per-clan stock limits: two words per clan, 6 bytes apart.
const STORAGE: u32 = 0x4dfb2c;
const BUILDINGS: u32 = 0x49a0c8;
const TASKS: u32 = 0x512320;
/// The count of the phase array that [`economy_step`] cycles its +0x84 index through (a dword of
/// the AI's second per-clan table at +0x284).
const PHASE_ARRAY: u32 = 0x51bcf0;

/// `tasks::add` with only the first key.
fn add1(ctx: &mut Ctx, list: u32, cmd: i32, k0: u32) {
    tasks::add(ctx, list, cmd, k0, 0, 0, 0, 0, 0);
}

/// Whether a task of kind `cmd` with no keys is queued for `list`.
fn queued(ctx: &mut Ctx, list: u32, cmd: u32) -> bool {
    tasks::find_with(ctx, list, cmd, 0, [0; 6]) != -1
}

fn task_rec(i: u32) -> u32 {
    i.wrapping_mul(0x60).wrapping_add(TASKS)
}

fn is_ai(ctx: &Ctx, clan: u32) -> bool {
    ctx.rd8(PLAYERS_PTR.get(ctx).wrapping_add(clan * 0x14).wrapping_add(1)) == 2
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
        let rec = AiClan::at(clan).addr;
        for i in 0..0x2cu32 {
            ctx.wr16(rec.wrapping_add(2 * i), 0);
        }
        ctx.wr32(rec.wrapping_add(0x6c), 0);
        for id in 0..0x3e8u32 {
            let id16 = id as u16;
            if crate::buildings::is_active(ctx, id16) == 0 {
                continue;
            }
            if crate::buildings::owner(ctx, id16).0 as u8 as u32 != clan {
                continue;
            }
            let kind = crate::buildings::kind(ctx, id16) as u8 as u32;
            let a = rec.wrapping_add(kind * 2);
            ctx.wr16(a, ctx.rd16(a).wrapping_add(1));
            let n = ctx.rd32(rec.wrapping_add(0x6c)).wrapping_add(1);
            ctx.wr32(rec.wrapping_add(0x6c), n);
            if crate::buildings::kind(ctx, id16) as u8 == 3 {
                zones::add_slot(ctx, clan, id as u16);
            }
        }
        'done: {
            let a = squads::alloc(ctx, clan, 10);
            ctx.wr32(rec.wrapping_add(0x60), a as u32);
            if a == -1 {
                break 'done;
            }
            let b = squads::alloc(ctx, clan, 11);
            ctx.wr32(rec.wrapping_add(0x5c), b as u32);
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
                        let s = ctx.rd32(rec.wrapping_add(0x60));
                        squads::add_unit(ctx, s, u);
                    }
                    7 => {
                        let s = ctx.rd32(rec.wrapping_add(0x5c));
                        squads::add_unit(ctx, s, u);
                    }
                    _ => {}
                }
            }
        }
        ctx.wr32(rec.wrapping_add(0x68), 0xffff_ffff);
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
    let rec = AiClan::at(clan).addr;
    let period = ctx.rd32(rec.wrapping_add(0x58));
    if TICK_COUNTER.get(ctx) % period != 0 {
        return 0;
    }
    for id in 0..0x3e8u32 {
        if crate::buildings::is_active(ctx, id as u16) == 0 {
            continue;
        }
        let b = BUILDINGS.wrapping_add(id * 0x114);
        if ctx.rd8(b.wrapping_add(4)) as u32 != clan || ctx.rd16(b.wrapping_add(6)) == 0 {
            continue;
        }
        if tasks::find_with(ctx, clan, 2, 1, [id, 0, 0, 0, 0, 0]) == -1 {
            add1(ctx, clan, 2, id);
        }
    }
    if ctx.rd8(ClanState::BASE.wrapping_add(clan << 4).wrapping_add(2)) == 0 {
        return 0;
    }
    for level in 1..=10i32 {
        let phase = ctx.rd32(rec.wrapping_add(0x64));
        let mut t = ctx.rd32(BUILD_TEMPLATES.wrapping_add(phase.wrapping_mul(4)));
        let mut i = 0;
        while i < 0x16 {
            if (ctx.rd8(t.wrapping_add(1)) as i32) >= level {
                let ty = ctx.rd8(t) as u32;
                let a = rec.wrapping_add(ty * 2);
                let have = ctx.rd16(a) as i32 + ctx.rd16(a.wrapping_add(0x2c)) as i32;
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
    let mut cur = ctx.rd32(rec.wrapping_add(0x68));
    while cur != 0xffff_ffff {
        let t = task_rec(cur);
        let next = ctx.rd32(t.wrapping_add(8));
        let flags = ctx.rd8(t.wrapping_add(0x5d)) as u32;
        let value = ctx.rd32(t.wrapping_add(0x10));
        if c23 && flags == 0xff {
            unlink_waiting(ctx, rec.wrapping_add(0x68), prev, cur);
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
            if cur == ctx.rd32(rec.wrapping_add(0x68)) {
                let n = ctx.rd32(t.wrapping_add(8));
                ctx.wr32(rec.wrapping_add(0x68), n);
            } else {
                let n = ctx.rd32(t.wrapping_add(8));
                ctx.wr32(task_rec(prev).wrapping_add(8), n);
            }
            ctx.wr8(t.wrapping_add(0x5d), 0xff);
        }
        if !(take && c23) {
            prev = cur;
        }
        cur = next;
    }
}

/// Guest `0x485002`: for each AI clan, loads its economy record ([`ECON`]): the stock amounts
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
        let r = ECON.wrapping_add(clan * 0xa8);
        // The clan is pushed.
        stock::amounts_into(ctx, esp, esp + 2, esp + 4, esp + 6, clan as u8);
        let (a, b, c) = (ctx.rd16(esp), ctx.rd16(esp + 2), ctx.rd16(esp + 4));
        ctx.wr32(r, a as u32);
        ctx.wr32(r.wrapping_add(4), b as u32);
        ctx.wr32(r.wrapping_add(8), c as u32);
        for k in 0..4 {
            let v = ctx.rd32(r.wrapping_add(k * 4));
            ctx.wr32(r.wrapping_add(0x10 + k * 4), v);
        }
        ctx.wr32(r.wrapping_add(0x20), 0);
        ctx.wr32(r.wrapping_add(0x24), 0);
        ctx.wr32(r.wrapping_add(0x28), 0);
        ctx.wr32(r.wrapping_add(0x44), 0xffff_ffff);
        // Five pairs of dwords at +0x54..+0x78, 8 bytes apart.
        let mut p = r;
        loop {
            p = p.wrapping_add(8);
            ctx.wr32(p.wrapping_add(0x50), 0xffff_ffff);
            ctx.wr32(p.wrapping_add(0x4c), 0xffff_ffff);
            if p == r.wrapping_add(0x28) {
                break;
            }
        }
        ctx.wr32(r.wrapping_add(0x84), 0);
        ctx.wr32(r.wrapping_add(0x88), 0);
        ctx.wr32(r.wrapping_add(0x80), 0xffff_ffff);
        ctx.wr32(r.wrapping_add(0x7c), 0xffff_ffff);
        let end = r.wrapping_add(0x10);
        let mut p = r;
        loop {
            p = p.wrapping_add(2);
            ctx.wr16(p.wrapping_add(0x8a), 0xffff);
            if p == end {
                break;
            }
        }
        if squads::alloc(ctx, clan, 7) == -1 || squads::alloc(ctx, clan, 3) == -1 {
            return 0x1a1a_000f;
        }
        ctx.wr8(r.wrapping_add(0x9d), 0);
        ctx.wr8(r.wrapping_add(0x9c), 0);
    }
    0
}

/// Guest `0x485183`: the AI's economy tick for `clan`, every [`ECON`] +0x40 ticks: reloads the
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
    let r = ECON.wrapping_add(clan.wrapping_mul(0xa8));
    let interval = ctx.rd32(r.wrapping_add(0x40));
    if TICK_COUNTER.get(ctx) % interval != 0 {
        return 0;
    }
    for k in 0..4 {
        let v = ctx.rd32(r.wrapping_add(k * 4));
        ctx.wr32(r.wrapping_add(0x10 + k * 4), v);
    }
    let (a, b, c) = ctx.with_stack(0x50, |ctx, esp| {
        stock::amounts_into(ctx, esp, esp + 2, esp + 4, esp + 6, clan as u8);
        (ctx.rd16(esp), ctx.rd16(esp + 2), ctx.rd16(esp + 4))
    });
    ctx.wr32(r, a as u32);
    ctx.wr32(r.wrapping_add(4), b as u32);
    ctx.wr32(r.wrapping_add(8), c as u32);
    let cs = ClanState::BASE.wrapping_add(clan << 4);
    if super::clan_state_byte_reg(ctx, clan) as u8 == 0 {
        if counter(ctx, clan, 3) >= 1 && ctx.rd8(r.wrapping_add(0x9c)) == 0 {
            ctx.wr8(r.wrapping_add(0x9c), 1);
            add1(ctx, clan, 0xb, 0);
            add1(ctx, clan, 0xc, 0);
        }
        if counter(ctx, clan, 4) >= 1 && ctx.rd8(r.wrapping_add(0x9d)) == 0 {
            ctx.wr8(r.wrapping_add(0x9d), 1);
            add1(ctx, clan, 0x15, 0);
        }
        if ctx.rd8(r.wrapping_add(0x9c)) != 0 && ctx.rd8(r.wrapping_add(0x9d)) != 0 {
            ctx.wr8(cs.wrapping_add(3), 1);
            start_clan(ctx, clan);
        }
    } else {
        if ctx.rd32(r.wrapping_add(0x88)) != 0 {
            loop {
                let idx = ctx.rd32(r.wrapping_add(0x84));
                let e = idx.wrapping_shl(3).wrapping_add(r);
                if ctx.rd32(e.wrapping_add(0x58)) as i32 == -1 {
                    let n = idx.wrapping_add(1);
                    ctx.wr32(r.wrapping_add(0x84), n);
                    if (n as i32) >= ctx.rd32(PHASE_ARRAY) as i32 {
                        ctx.wr32(r.wrapping_add(0x84), 0);
                    }
                    continue;
                }
                let k0 = ctx.rd32(e.wrapping_add(0x54));
                add1(ctx, clan, 0xd, k0);
                let n = ctx.rd32(r.wrapping_add(0x84)).wrapping_add(1);
                ctx.wr32(r.wrapping_add(0x84), n);
                if (n as i32) >= ctx.rd32(PHASE_ARRAY) as i32 {
                    ctx.wr32(r.wrapping_add(0x84), 0);
                }
                break;
            }
        }
        let r0 = ctx.rd32(r) as i32;
        let r10 = ctx.rd32(r.wrapping_add(0x10)) as i32;
        let r48 = ctx.rd32(r.wrapping_add(0x48)) as i32;
        let r30 = ctx.rd32(r.wrapping_add(0x30)) as i32;
        let b1 = cs.wrapping_add(1);
        if r0.wrapping_sub(r10) > r48 {
            if r0 <= r30 {
                ctx.wr32(r.wrapping_add(0x4c), 1);
            } else {
                if !queued(ctx, clan, 0x15) {
                    add1(ctx, clan, 0x15, 0);
                }
                ctx.wr8(b1.wrapping_add(1), 1);
                ctx.wr8(b1.wrapping_add(2), 1);
                ctx.wr32(r.wrapping_add(0x4c), 0);
            }
        } else if r0 > r30 {
            if !queued(ctx, clan, 0xb) {
                add1(ctx, clan, 0xb, 0);
            }
            ctx.wr32(r.wrapping_add(0x4c), 2);
        } else {
            let mut other = true;
            if ctx.rd8(b1) == 1 && !queued(ctx, clan, 0xa) {
                other = false;
                if !(tasks::find_with(ctx, clan, 3, 1, [5, 0, 0, 0, 0, 0]) == -1) {
                    other = true;
                } else if !queued(ctx, clan, 8) {
                    add1(ctx, clan, 8, 0);
                }
            }
            if other {
                if ctx.rd8(b1.wrapping_add(1)) == 1 {
                    ctx.wr8(b1.wrapping_add(1), 0);
                } else if ctx.rd8(b1.wrapping_add(2)) == 1 {
                    ctx.wr8(b1.wrapping_add(2), 0);
                } else {
                    ctx.wr32(r.wrapping_add(0x4c), 3);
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
        let s = STORAGE.wrapping_add(clan.wrapping_mul(6));
        let cap = (ctx.rd16(s.wrapping_add(2)) as u32).wrapping_mul(ctx.rd16(s) as u32) as i32;
        if cap.wrapping_sub(0xf) < food + stone && tasks::find_with(ctx, clan, 1, 1, [3, 0, 0, 0, 0, 0]) == -1 {
            add1(ctx, clan, 1, 3);
        }
    }
    // Takes out the tasks (linked from +0x44) that the amounts cover.
    let c23 = ctx.rules().has(Fix::C23);
    let mut prev = 0xffff_ffffu32;
    let mut cur = ctx.rd32(r.wrapping_add(0x44));
    while cur != 0xffff_ffff {
        let t = task_rec(cur);
        let next = ctx.rd32(t.wrapping_add(8));
        if c23 && ctx.rd8(t.wrapping_add(0x5d)) == 0xff {
            unlink_waiting(ctx, r.wrapping_add(0x44), prev, cur);
            cur = next;
            continue;
        }
        let slot = r.wrapping_add((ctx.rd8(t.wrapping_add(0x5d)) as u32) << 2);
        let cost = ctx.rd32(t.wrapping_add(0x10));
        let have = ctx.rd32(slot);
        let take = (cost as i32) <= (have as i32);
        if take {
            ctx.wr32(slot, have.wrapping_sub(cost));
            let v = ctx.rd32(slot.wrapping_add(0x20)).wrapping_sub(cost);
            ctx.wr32(slot.wrapping_add(0x20), v);
            tasks::reset(ctx, cur, 1);
            if cur == ctx.rd32(r.wrapping_add(0x44)) {
                ctx.wr32(r.wrapping_add(0x44), next_link(ctx, t));
            } else {
                let n = next_link(ctx, t);
                ctx.wr32(task_rec(prev).wrapping_add(8), n);
            }
            ctx.wr8(t.wrapping_add(0x5d), 0xff);
        }
        if !(take && c23) {
            prev = cur;
        }
        cur = next;
    }
    0
}

/// Takes task `cur`, which was woken already, out of the waiting line whose head is at `head_at`;
/// `prev` is the one before it, -1 for none.
fn unlink_waiting(ctx: &mut Ctx, head_at: u32, prev: u32, cur: u32) {
    let next = next_link(ctx, task_rec(cur));
    let link = if prev == 0xffff_ffff { head_at } else { task_rec(prev).wrapping_add(8) };
    ctx.wr32(link, next);
}

fn next_link(ctx: &Ctx, t: u32) -> u32 {
    ctx.rd32(t.wrapping_add(8))
}
