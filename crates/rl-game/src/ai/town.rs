//! A clan's town counters in the AI ([`AiClan`]): buildings under way and built by type, and the
//! lists of tasks that wait for a building or a resource. `docs/re/AI.md`.

use super::tasks::{sleep, task_at};
use crate::layout::ai::AiClan;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;

/// The per-clan lists of waiting tasks: the head index (-1 when empty) lives in
/// [`AiClan`] at +0x68 for building waits, and at +0x14 of the clan's [`AiClanB`]-sized record at
/// [`RESOURCE_WAITS`] (stride 0xa8) for resource waits. A task links on through its dword at +8.
const BUILDING_WAITS: u32 = 0x68;
const RESOURCE_WAITS: u32 = 0x51ba80;
const RESOURCE_STRIDE: u32 = 0xa8;
/// Per clan and resource kind, the amount the clan's tasks wait for (dwords, 0xa8 apart): at
/// 0x51ba5c, in the table before [`RESOURCE_WAITS`]' record.
const RESOURCE_WANTED: u32 = 0x51ba5c;

/// Appends task `task` to the chain of waiting tasks that starts at `head_at`, ends its own
/// link with -1 and gives it its wait: kind (+0x5d), value (+0x10).
fn append_wait(ctx: &mut Ctx, head_at: u32, task: u32, kind: u32, value: u32) {
    let mut cur = ctx.rd32(head_at);
    if cur == u32::MAX {
        ctx.wr32(head_at, task);
    } else {
        loop {
            let next = ctx.rd32(task_at(cur) + 8);
            if next == u32::MAX {
                break;
            }
            cur = next;
        }
        ctx.wr32(task_at(cur) + 8, task);
    }
    ctx.wr32(task_at(task) + 8, u32::MAX);
    let t = task_at(task);
    ctx.wr32(t + 0x10, value);
    ctx.wr8(t + 0x5d, kind as u8);
}

/// Guest `0x48491f`: task `task` waits for `value` of a kind of event (`kind`, a byte) of `clan`'s
/// town: it joins the end of the clan's list of waiting tasks, takes the kind and value, and
/// sleeps without a limit.
#[port(
    0x48491f,
    frame = 0xc,
    abi = "eax=clan:u32, edx=kind:u32, ebx=value:u32, ecx=task:u32",
    check = 0x0f29_4b36,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn request(ctx: &mut Ctx, clan: u32, kind: u32, value: u32, task: u32) {
    append_wait(ctx, AiClan::at(clan).addr.wrapping_add(BUILDING_WAITS), task, kind, value);
    sleep(ctx, task, 0);
}

/// Guest `0x485a54`: as [`request`] for a wait for `amount` of resource `kind` (a dword index) in
/// `clan`'s resource table: the amount is first added to what the clan's tasks wait for.
#[port(
    0x485a54,
    frame = 0x10,
    abi = "eax=clan:u32, edx=kind:u32, ebx=amount:u32, ecx=task:u32",
    check = 0xf5da_f972,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn resource_request(ctx: &mut Ctx, clan: u32, kind: u32, amount: u32, task: u32) {
    let rec = clan.wrapping_mul(RESOURCE_STRIDE);
    let wanted = rec.wrapping_add(kind.wrapping_mul(4)).wrapping_add(RESOURCE_WANTED);
    let v = ctx.rd32(wanted).wrapping_add(amount);
    ctx.wr32(wanted, v);
    append_wait(ctx, RESOURCE_WAITS.wrapping_add(rec), task, kind, amount);
    sleep(ctx, task, 0);
}

/// Guest `0x484a7e`: wakes the tasks of `clan`'s list of building waits that wait (bit 1 of the kind byte) for
/// building type `kind`: each is reset with -1 as its result, unlinked and its kind byte set to
/// 0xff. When one is unlinked the previous link is the one just visited, as the original
/// leaves it (an unlinked task is its own successor's predecessor): of two neighbours unlinked in
/// one go behind one that stays, the second stays in the list. With fix C23 all of them leave.
#[port(0x484a7e, frame = 0x18, abi = "eax=clan:u32, edx=kind:u32", check = 0xa950_0457, clobbers = "eax, edx, eflags")]
pub fn abort_waits(ctx: &mut Ctx, clan: u32, kind: u32) {
    let c23 = ctx.rules().has(Fix::C23);
    let head_at = AiClan::at(clan).addr.wrapping_add(BUILDING_WAITS);
    let mut prev = u32::MAX;
    let mut cur = ctx.rd32(head_at);
    while cur != u32::MAX {
        let t = task_at(cur);
        let next = ctx.rd32(t + 8);
        let wait_kind = ctx.rd8(t + 0x5d);
        let value = ctx.rd32(t + 0x10);
        let mut removed = false;
        if wait_kind & 2 != 0 && value == kind {
            super::tasks::reset(ctx, cur, u32::MAX);
            removed = true;
        }
        if removed {
            if cur == ctx.rd32(head_at) {
                let next = ctx.rd32(t + 8);
                ctx.wr32(head_at, next);
            } else {
                let next = ctx.rd32(t + 8);
                ctx.wr32(task_at(prev) + 8, next);
            }
            ctx.wr8(t + 0x5d, 0xff);
        }
        if !(removed && c23) {
            prev = cur;
        }
        cur = next;
    }
}

/// The word of `clan`'s counters for building type `kind`, at `off` into the clan's record (an
/// index past the table reads on).
fn counter_at(clan: u32, kind: u32, off: u32) -> u32 {
    AiClan::at(clan).addr.wrapping_add(off).wrapping_add(kind.wrapping_mul(2))
}

/// Guest `0x484b21`: one more building of type `kind` under way for `clan` (a word, wrapping).
#[port(0x484b21, abi = "eax=clan:u32, edx=kind:u32", check = 0xfbdb_7e6b, clobbers = "eax, edx, eflags")]
pub fn add_under_way(ctx: &mut Ctx, clan: u32, kind: u32) {
    let at = counter_at(clan, kind, 0x2c);
    let v = ctx.rd16(at).wrapping_add(1);
    ctx.wr16(at, v);
}

/// Guest `0x484b3c`: one fewer building of type `kind` under way for `clan` (a word, wrapping).
#[port(0x484b3c, abi = "eax=clan:u32, edx=kind:u32", check = 0xfbdb_7e6b, clobbers = "eax, edx, eflags")]
pub fn drop_under_way(ctx: &mut Ctx, clan: u32, kind: u32) {
    let at = counter_at(clan, kind, 0x2c);
    let v = ctx.rd16(at).wrapping_sub(1);
    ctx.wr16(at, v);
}

/// Guest `0x484b57`: one more building of type `kind` built for `clan` ([`AiClan::words`]) and
/// one more in its total ([`AiClan::d6c`]).
#[port(0x484b57, abi = "eax=clan:u32, edx=kind:u32", check = 0xfbdb_7e6b, clobbers = "eax, edx, eflags")]
pub fn add_built(ctx: &mut Ctx, clan: u32, kind: u32) {
    let at = counter_at(clan, kind, 0);
    let v = ctx.rd16(at).wrapping_add(1);
    ctx.wr16(at, v);
    let total = AiClan::at(clan).addr.wrapping_add(0x6c);
    let v = ctx.rd32(total).wrapping_add(1);
    ctx.wr32(total, v);
}

/// Guest `0x484ba7`: how many buildings of type `kind` `clan` has under way.
#[port(0x484ba7, abi = "eax=clan:u32, edx=kind:u32 -> eax", check = 0xfbdb_7e6b, clobbers = "edx, eflags")]
pub fn under_way_count(ctx: &mut Ctx, clan: u32, kind: u32) -> u32 {
    ctx.rd16(counter_at(clan, kind, 0x2c)) as u32
}
