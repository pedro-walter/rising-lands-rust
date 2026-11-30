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
