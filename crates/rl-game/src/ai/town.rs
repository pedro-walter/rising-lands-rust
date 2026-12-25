//! A clan's town counters in the AI ([`AiClan`]): buildings under way and built by type, and the
//! lists of tasks that wait for a building or a resource. `docs/re/AI.md`.

use super::tasks::sleep;
use crate::layout::ai::{AiClan, AiEcon, Task};
use crate::port::{Ctx, port};
use crate::rules::Fix;

/// Appends task `task` to the chain of waiting tasks whose first is `head` (-1 for an empty one; a task
/// links on through [`Task::next_waiting`]), ends its own link with -1 and gives it its wait: `kind` and
/// `value`. `set_head` stores a new first one.
fn append_wait(ctx: &mut Ctx, head: i32, set_head: impl FnOnce(&mut Ctx, i32), task: u32, kind: u32, value: u32) {
    if head == -1 {
        set_head(ctx, task as i32);
    } else {
        let mut last = Task::at(head as u32);
        loop {
            let next = last.next_waiting(ctx);
            if next == -1 {
                break;
            }
            last = Task::at(next as u32);
        }
        last.set_next_waiting(ctx, task as i32);
    }
    let t = Task::at(task);
    t.set_next_waiting(ctx, -1);
    t.set_wanted(ctx, value);
    t.set_wanted_kind(ctx, kind as u8);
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
    let rec = AiClan::at(clan);
    let head = rec.waiting(ctx);
    append_wait(ctx, head, |ctx, i| rec.set_waiting(ctx, i), task, kind, value);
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
    let rec = AiEcon::at(clan);
    let v = rec.taken(ctx, kind).wrapping_add(amount);
    rec.set_taken(ctx, kind, v);
    let head = rec.waiting(ctx);
    append_wait(ctx, head, |ctx, i| rec.set_waiting(ctx, i), task, kind, amount);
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
    let rec = AiClan::at(clan);
    let mut prev = u32::MAX;
    let mut cur = rec.waiting(ctx) as u32;
    while cur != u32::MAX {
        let t = Task::at(cur);
        let next = t.next_waiting(ctx) as u32;
        let wait_kind = t.wanted_kind(ctx);
        let value = t.wanted(ctx);
        let mut removed = false;
        if wait_kind & 2 != 0 && value == kind {
            super::tasks::reset(ctx, cur, u32::MAX);
            removed = true;
        }
        if removed {
            if cur == rec.waiting(ctx) as u32 {
                let next = t.next_waiting(ctx);
                rec.set_waiting(ctx, next);
            } else {
                let next = t.next_waiting(ctx);
                Task::at(prev).set_next_waiting(ctx, next);
            }
            t.set_wanted_kind(ctx, 0xff);
        }
        if !(removed && c23) {
            prev = cur;
        }
        cur = next;
    }
}

/// Guest `0x484b21`: one more building of type `kind` under way for `clan` (a word, wrapping).
#[port(0x484b21, abi = "eax=clan:u32, edx=kind:u32", check = 0xfbdb_7e6b, clobbers = "eax, edx, eflags")]
pub fn add_under_way(ctx: &mut Ctx, clan: u32, kind: u32) {
    let rec = AiClan::at(clan);
    let v = rec.under_way(ctx, kind).wrapping_add(1);
    rec.set_under_way(ctx, kind, v);
}

/// Guest `0x484b3c`: one fewer building of type `kind` under way for `clan` (a word, wrapping).
#[port(0x484b3c, abi = "eax=clan:u32, edx=kind:u32", check = 0xfbdb_7e6b, clobbers = "eax, edx, eflags")]
pub fn drop_under_way(ctx: &mut Ctx, clan: u32, kind: u32) {
    let rec = AiClan::at(clan);
    let v = rec.under_way(ctx, kind).wrapping_sub(1);
    rec.set_under_way(ctx, kind, v);
}

/// Guest `0x484b57`: one more building of type `kind` built for `clan` ([`AiClan::words`]) and
/// one more in its total ([`AiClan::d6c`]).
#[port(0x484b57, abi = "eax=clan:u32, edx=kind:u32", check = 0xfbdb_7e6b, clobbers = "eax, edx, eflags")]
pub fn add_built(ctx: &mut Ctx, clan: u32, kind: u32) {
    let rec = AiClan::at(clan);
    let v = rec.words(ctx, kind).wrapping_add(1);
    rec.set_words(ctx, kind, v);
    let v = rec.d6c(ctx).wrapping_add(1);
    rec.set_d6c(ctx, v);
}

/// Guest `0x484ba7`: how many buildings of type `kind` `clan` has under way.
#[port(0x484ba7, abi = "eax=clan:u32, edx=kind:u32 -> eax", check = 0xfbdb_7e6b, clobbers = "edx, eflags")]
pub fn under_way_count(ctx: &mut Ctx, clan: u32, kind: u32) -> u32 {
    AiClan::at(clan).under_way(ctx, kind) as u32
}
