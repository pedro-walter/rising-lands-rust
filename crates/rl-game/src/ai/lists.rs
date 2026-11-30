//! Index-linked lists over a table of fixed-size records ([`ListHeader`]): each record starts
//! with the index of the next one, -1 at the end. The AI keeps its task pool this way.

use crate::layout::ai::ListHeader;
use crate::port::{Ctx, Mem, port};

/// The address of record `i` of the list at `h`.
fn rec<M: Mem + ?Sized>(m: &M, h: ListHeader, i: i32) -> u32 {
    (h.stride(m).wrapping_mul(i) as u32).wrapping_add(h.base(m))
}

/// Guest `0x47cfd0`: sets up the list at `header` over `count` records of `stride` bytes at
/// `base`. With `fill` set, every record is linked in order (the last one ends the list);
/// otherwise the list is empty.
#[port(
    0x47cfd0,
    abi = "eax=header:u32, edx=base:u32, ebx=count:i32, ecx=stride:i32, stack0=fill:u32",
    check = 0xcaea_b718,
    clobbers = "edx, ebx, eflags"
)]
pub fn init(ctx: &mut Ctx, header: u32, base: u32, count: i32, stride: i32, fill: u32) {
    let h = ListHeader::from_addr(header);
    h.set_len(ctx, count);
    h.set_stride(ctx, stride);
    h.set_base(ctx, base);
    if fill == 0 {
        h.set_head(ctx, -1);
        return;
    }
    h.set_head(ctx, 0);
    let mut p = base;
    let mut i = 0i32;
    while i < count.wrapping_sub(1) {
        i += 1;
        ctx.wr32(p, i as u32);
        p = p.wrapping_add(stride as u32);
    }
    ctx.wr32(p, u32::MAX);
}

/// Guest `0x47d012`: takes the first record off the list at `header`; its index, or -1 when the
/// list is empty. The record's link is set to -1.
#[port(0x47d012, abi = "eax=header:u32 -> eax", check = 0x50cc_4914, clobbers = "eflags")]
pub fn pop_front(ctx: &mut Ctx, header: u32) -> i32 {
    let h = ListHeader::from_addr(header);
    let first = h.head(ctx);
    if first != -1 {
        let r = rec(ctx, h, first);
        let next = ctx.rd32(r) as i32;
        h.set_head(ctx, next);
        ctx.wr32(r, u32::MAX);
        let n = h.len(ctx);
        h.set_len(ctx, n.wrapping_sub(1));
    }
    first
}

/// Guest `0x47d03a`: puts record `i` at the front of the list at `header`; returns `i`.
#[port(0x47d03a, abi = "eax=header:u32, edx=i:i32 -> eax", check = 0x2e78_9f32, clobbers = "eflags")]
pub fn push_front(ctx: &mut Ctx, header: u32, i: i32) -> i32 {
    let h = ListHeader::from_addr(header);
    let r = rec(ctx, h, i);
    let head = h.head(ctx);
    ctx.wr32(r, head as u32);
    let n = h.len(ctx);
    h.set_head(ctx, i);
    h.set_len(ctx, n.wrapping_add(1));
    i
}

/// Guest `0x47d07a`: appends record `i` to the list at `header` (nothing for -1); returns `i`.
#[port(0x47d07a, abi = "eax=header:u32, edx=i:i32 -> eax", check = 0x21e4_6938, clobbers = "edx, eflags")]
pub fn push_back(ctx: &mut Ctx, header: u32, i: i32) -> i32 {
    if i == -1 {
        return i;
    }
    let h = ListHeader::from_addr(header);
    let mut last = h.head(ctx);
    if last != -1 {
        loop {
            let next = ctx.rd32(rec(ctx, h, last)) as i32;
            if next == -1 {
                break;
            }
            last = next;
        }
    }
    if last == -1 {
        h.set_head(ctx, i);
    } else {
        let r = rec(ctx, h, last);
        ctx.wr32(r, i as u32);
    }
    let r = rec(ctx, h, i);
    ctx.wr32(r, u32::MAX);
    let n = h.len(ctx);
    h.set_len(ctx, n.wrapping_add(1));
    i
}

/// Guest `0x47d11a`: unlinks record `i` from the list at `header`; returns `i`, or -1 when it
/// is not in the list. The record's own link is left as it was.
#[port(0x47d11a, abi = "eax=header:u32, edx=i:i32 -> eax", check = 0x6b53_1757, clobbers = "edx, eflags")]
pub fn remove(ctx: &mut Ctx, header: u32, i: i32) -> i32 {
    let h = ListHeader::from_addr(header);
    let target = rec(ctx, h, i);
    let mut prev = -1i32;
    let mut cur = h.head(ctx);
    while cur != -1 {
        if cur == i {
            let next = ctx.rd32(target);
            if prev == -1 {
                h.set_head(ctx, next as i32);
            } else {
                let r = rec(ctx, h, prev);
                ctx.wr32(r, next);
            }
            let n = h.len(ctx);
            h.set_len(ctx, n.wrapping_sub(1));
            return cur;
        }
        prev = cur;
        cur = ctx.rd32(rec(ctx, h, cur)) as i32;
    }
    -1
}
