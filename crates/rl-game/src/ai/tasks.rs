//! The AI's tasks ([`Task`]), kept in the index-linked lists at [`TASK_LISTS`].

use crate::layout::ai::{TASK_LISTS, Task};
use crate::port::{Ctx, Mem, port};

/// Guest `0x47d98b`: the first task in list `list` of kind `kind` whose first `n` keys
/// ([`Task::keys`]) equal `k0` and the five stack arguments; its index, or -1. EDX is left as the scan left it: the
/// last kind read when it did not match, else the number of keys that matched (`kind` itself
/// when the list is empty).
#[port(
    0x47d98b,
    abi = "eax=list:u32, edx=kind:u32, ebx=n:i32, ecx=k0:u32 -> eax, edx",
    pop = 20,
    check = 0xd120_0d41,
    clobbers = "ebx, ecx, eflags"
)]
pub fn find(ctx: &mut Ctx, list: u32, kind: u32, n: i32, k0: u32) -> (i32, u32) {
    // Keys 1-5 are the five stack arguments, read only when `n` reaches them.
    let sp = ctx.sp();
    let key = |ctx: &Ctx, k: u32| if k == 0 { k0 } else { ctx.rd32(sp.wrapping_add(4 * k)) };
    let mut edx = kind;
    let mut cur = ctx.rd32(TASK_LISTS.wrapping_add(list << 4)) as i32;
    while cur != -1 {
        let rec = (cur as u32).wrapping_mul(0x60).wrapping_add(Task::BASE);
        if rec == 0 {
            return (-1, edx);
        }
        let t = Task::from_addr(rec);
        edx = t.kind(ctx) as u32;
        if edx == kind {
            edx = 0;
            for k in 0..6u32 {
                if n > k as i32 && t.keys(ctx, k) == key(ctx, k) {
                    edx += 1;
                }
            }
            if edx == n as u32 {
                return (cur, edx);
            }
        }
        cur = t.next(ctx);
    }
    (-1, edx)
}

/// Guest `0x47da54`: resets task `i` for a new use with `value`.
#[port(0x47da54, abi = "eax=i:u32, edx=value:u32", check = 0x00db_864a, clobbers = "eax, edx, eflags")]
pub fn reset(ctx: &mut Ctx, i: u32, value: u32) {
    let t = Task::from_addr(i.wrapping_mul(0x60).wrapping_add(Task::BASE));
    t.set_b5e(ctx, 0);
    t.set_b5f(ctx, 1);
    t.set_w14(ctx, 0);
    t.set_value(ctx, value);
}

/// The task pool and the header of its list of free tasks (before [`TASK_LISTS`]).
const POOL: u32 = 0x512320;
const FREE_HEADER: u32 = 0x5148a0;
/// How many tasks are in use (a dword behind the five list headers).
const IN_USE: u32 = 0x514904;
/// The task a command (below 0x40) starts, a word per command; 0 for none.
const SCRIPT_ENTRY: u32 = 0x51a720;

/// Guest `0x47d220`: sets up the lists of the 100 tasks (0x60 bytes): the list of free tasks links
/// every one, the five lists at [`TASK_LISTS`] start empty. Returns 0.
#[port(0x47d220, abi = "-> eax", check = 0xa375_a9d2, clobbers = "eflags")]
pub fn init_pool(ctx: &mut Ctx) -> u32 {
    super::lists::init(ctx, FREE_HEADER, POOL, 0x64, 0x60, 1);
    for k in 0..5 {
        super::lists::init(ctx, TASK_LISTS + 0x10 * k, POOL, 0x64, 0x60, 0);
    }
    0
}

/// Guest `0x47d7ec`: takes a free task for command `cmd` (not 0, below 0x40 when signed, with a
/// nonzero [`SCRIPT_ENTRY`]) and sets it up: the used count rises, the links are -1, the kind is
/// `cmd`, the entry is stored at +0xc and the rest cleared (+0x5d is 0xff). Returns its index,
/// or -1 when `cmd` is out of range, has no entry or no task is free.
#[port(0x47d7ec, abi = "eax=cmd:i32 -> eax", check = 0x5980_719f, clobbers = "eflags")]
pub fn alloc(ctx: &mut Ctx, cmd: i32) -> i32 {
    if cmd == 0 || cmd >= 0x40 {
        return -1;
    }
    let entry_at = SCRIPT_ENTRY.wrapping_add((cmd as u32).wrapping_mul(2));
    if ctx.rd16(entry_at) == 0 {
        return -1;
    }
    let i = super::lists::pop_front(ctx, FREE_HEADER);
    if i != -1 {
        let t = POOL.wrapping_add((i as u32).wrapping_mul(0x60));
        ctx.wr32(IN_USE, ctx.rd32(IN_USE).wrapping_add(1));
        ctx.wr32(t + 4, 0xffff_ffff);
        ctx.wr32(t + 8, 0xffff_ffff);
        ctx.wr16(t + 0x5a, cmd as u16);
        let entry = ctx.rd16(entry_at) as u32;
        ctx.wr16(t + 0x58, 0);
        ctx.wr8(t + 0x5e, 0);
        ctx.wr8(t + 0x5f, 0);
        ctx.wr32(t + 0x10, 0);
        ctx.wr8(t + 0x5d, 0xff);
        ctx.wr32(t + 0x14, 0);
        ctx.wr32(t + 0xc, entry);
    }
    i
}
