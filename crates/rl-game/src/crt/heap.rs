//! The C runtime's near heap: `malloc`, `free`, `realloc`, `_expand`, `_msize` and the miniheap
//! code under them. Guest memory only: every block lives in guest memory and every pointer is a
//! guest address, so block placement matches the original byte for byte.
//!
//! The heap is a list of *miniheaps*, each one `VirtualAlloc` block, sorted by address
//! (first at `0x4990bc`). A miniheap starts with a 0x2c-byte header:
//!
//! | off | field |
//! |---|---|
//! | +0 | length (the block's size - 4) |
//! | +4, +8 | previous, next miniheap |
//! | +0xc | rover: the free block the next search starts at |
//! | +0x10 | the largest free block before the rover |
//! | +0x14 | the largest free block (an upper bound) |
//! | +0x18, +0x1c | allocated and free block counts |
//! | +0x20 | the free list head: a free block of length 0 (+0x20 len, +0x24 last, +0x28 first) |
//!
//! Blocks follow it, each with a length word (bit 0 set: allocated); a free block also holds its
//! previous (+4) and next (+8) free blocks, in address order on a circular list through the head.
//! A length of `0xffffffff` ends the miniheap. `malloc` returns the address after the length word.
//! The locks are calls through pointers (a bare `ret` here).

use crate::port::{Ctx, Mem, Regs, port};

/// The first miniheap; the rover miniheap `malloc` starts at; the largest free block seen in the
/// miniheaps before the rover.
const HEAP_FIRST: u32 = 0x0049_90bc;
const HEAP_ROVER: u32 = 0x0049_90c0;
const LARGEST_BEFORE_ROVER: u32 = 0x0049_90c4;
/// The miniheap of the last `free`.
const FREE_ROVER: u32 = 0x0052_223c;
/// Heap lock and unlock.
pub(crate) const LOCK: u32 = 0x0049_90e8;
pub(crate) const UNLOCK: u32 = 0x0049_90f0;
/// Cleared by every `malloc` and `free` (the heap is no longer "clean"), and by `_expand`.
const HEAP_CLEAN: u32 = 0x0052_225c;
const EXPAND_CLEAN: u32 = 0x0052_225d;
/// Nonzero when the heap may grow; `0xfffffffe` at `0x49905c` forbids it too.
const GROW_ENABLED: u32 = 0x0049_9474;
const GROW_DENY: u32 = 0x0049_905c;
/// The smallest miniheap request (`_amblksiz`).
const GROW_MIN: u32 = 0x0049_9478;

/// Size of the miniheap header; the free list head inside it.
const HEADER: u32 = 0x2c;
const FREE_HEAD: u32 = 0x20;
/// The smallest block (length word and two links).
const MIN_BLOCK: u32 = 0xc;
const END: u32 = 0xffff_ffff;

fn call_ptr(ctx: &mut Ctx, global: u32) {
    let f = ctx.rd32(global);
    ctx.call(f, Regs::default(), &[]);
}

fn next(ctx: &Ctx, p: u32) -> u32 {
    ctx.rd32(p.wrapping_add(8))
}

fn prev(ctx: &Ctx, p: u32) -> u32 {
    ctx.rd32(p.wrapping_add(4))
}

/// Increments (or with `-1` decrements) the counter at `addr`.
fn bump(ctx: &mut Ctx, addr: u32, by: i32) {
    let v = ctx.rd32(addr).wrapping_add(by as u32);
    ctx.wr32(addr, v);
}

/// The miniheap holding `p`: the first that starts at or below `p` and whose successor starts
/// above it, else the last one.
fn owner(ctx: &Ctx, p: u32) -> u32 {
    let mut m = ctx.rd32(HEAP_FIRST);
    loop {
        let n = next(ctx, m);
        if n == 0 || (m <= p && p < n) {
            return m;
        }
        m = n;
    }
}

/// Guest `0x48e694`: `malloc(amt)`. Tries the miniheaps from the rover (or from the first, when
/// the request is no larger than the largest block skipped so far), then grows the heap once.
/// Null for 0 or more than `0xffffffd4` bytes.
#[port(0x48e694, frame = 0x28, abi = "eax=amt:u32 -> eax", check = 0xba9e_84c7, clobbers = "eflags")]
pub fn malloc(ctx: &mut Ctx, amt: u32) -> u32 {
    if amt == 0 || amt > 0xffff_ffd4 {
        return 0;
    }
    let size = amt.wrapping_add(3) & !3;
    let mut expanded = false;
    call_ptr(ctx, LOCK);
    let got = 'search: loop {
        let mut m = if size.max(MIN_BLOCK) > ctx.rd32(LARGEST_BEFORE_ROVER) { ctx.rd32(HEAP_ROVER) } else { 0 };
        if m == 0 {
            ctx.wr32(LARGEST_BEFORE_ROVER, 0);
            m = ctx.rd32(HEAP_FIRST);
        }
        while m != 0 {
            ctx.wr32(HEAP_ROVER, m);
            let p = mem_alloc(ctx, amt, m);
            if p != 0 {
                break 'search p;
            }
            let largest = ctx.rd32(m + 0x14);
            if largest > ctx.rd32(LARGEST_BEFORE_ROVER) {
                ctx.wr32(LARGEST_BEFORE_ROVER, largest);
            }
            m = next(ctx, m);
        }
        if !expanded && grow(ctx, amt) != 0 {
            expanded = true;
            continue;
        }
        if mem_need(ctx) == 0 {
            break 0;
        }
        expanded = false;
    };
    ctx.wr8(HEAP_CLEAN, 0);
    call_ptr(ctx, UNLOCK);
    got
}

/// Guest `0x490042`: allocates `amt` bytes (plus the length word, rounded to 4, at least 12) in
/// miniheap `mh`, first fit from its rover (from the first free block when the request is no larger
/// than the largest block before the rover). A block with less than 12 bytes left over is taken
/// whole. Null when none fits; the miniheap's largest block is then exact.
#[port(0x490042, abi = "eax=amt:u32, ebx=mh:u32 -> eax", check = 0x60ab_2280, clobbers = "edx, ebx, eflags")]
pub fn mem_alloc(ctx: &mut Ctx, amt: u32, mh: u32) -> u32 {
    if amt == 0 {
        return 0;
    }
    let Some(size) = amt.checked_add(7) else { return 0 };
    let size = (size & !3).max(MIN_BLOCK);
    if size > ctx.rd32(mh + 0x14) {
        return 0;
    }
    let head = mh + FREE_HEAD;
    let (mut b, mut before) = (ctx.rd32(mh + 0xc), ctx.rd32(mh + 0x10));
    if size <= before {
        b = next(ctx, head);
        before = 0;
    }
    loop {
        let len = ctx.rd32(b);
        if size <= len {
            let rest = len - size;
            ctx.wr32(mh + 0x10, before);
            bump(ctx, mh + 0x18, 1);
            let n = next(ctx, b);
            if rest >= MIN_BLOCK {
                // Split: the tail stays on the free list in the block's place.
                let t = b.wrapping_add(size);
                ctx.wr32(mh + 0xc, t);
                ctx.wr32(t, rest);
                ctx.wr32(b, size);
                let p = prev(ctx, b);
                ctx.wr32(t + 4, p);
                ctx.wr32(t + 8, n);
                ctx.wr32(p + 8, t);
                ctx.wr32(n + 4, t);
            } else {
                bump(ctx, mh + 0x1c, -1);
                let p = prev(ctx, b);
                ctx.wr32(p + 8, n);
                ctx.wr32(n + 4, p);
                ctx.wr32(mh + 0xc, p);
            }
            let v = ctx.rd32(b) | 1;
            ctx.wr32(b, v);
            return b + 4;
        }
        before = before.max(len);
        b = next(ctx, b);
        if b == head {
            ctx.wr32(mh + 0x14, before);
            return 0;
        }
    }
}

/// Guest `0x4900ea`: frees the block at `ptr` in miniheap `mh`: merges it with a free neighbour or
/// puts it on the free list in address order, then raises the rover's and the miniheap's largest
/// block. Ignores null and blocks not marked allocated.
#[port(0x4900ea, abi = "eax=ptr:u32, ebx=mh:u32", check = 0x60ab_2280, clobbers = "eax, edx, eflags")]
pub fn mem_free(ctx: &mut Ctx, ptr: u32, mh: u32) {
    if ptr == 0 {
        return;
    }
    let mut b = ptr.wrapping_sub(4);
    let tag = ctx.rd32(b);
    if tag & 1 == 0 {
        return;
    }
    let len = tag & !1;
    let after = b.wrapping_add(len);
    // The free block the freed one goes before.
    let succ = if ctx.rd32(after) & 1 == 0 {
        // The next block is free: absorb it and take its place.
        if after == ctx.rd32(mh + 0xc) {
            ctx.wr32(mh + 0xc, b);
        }
        let merged = len.wrapping_add(ctx.rd32(after));
        ctx.wr32(b, merged);
        let (p, n) = (prev(ctx, after), next(ctx, after));
        ctx.wr32(p + 8, n);
        ctx.wr32(n + 4, p);
        bump(ctx, mh + 0x1c, -1);
        n
    } else {
        ctx.wr32(b, len);
        find_successor(ctx, mh, b)
    };
    let p = prev(ctx, succ);
    let mut len = ctx.rd32(b);
    if p.wrapping_add(ctx.rd32(p)) == b {
        // The previous free block ends here: grow it.
        len = len.wrapping_add(ctx.rd32(p));
        ctx.wr32(p, len);
        if b == ctx.rd32(mh + 0xc) {
            ctx.wr32(mh + 0xc, p);
        }
        b = p;
    } else {
        bump(ctx, mh + 0x1c, 1);
        ctx.wr32(b + 8, succ);
        ctx.wr32(b + 4, p);
        ctx.wr32(p + 8, b);
        ctx.wr32(succ + 4, b);
    }
    bump(ctx, mh + 0x18, -1);
    if b < ctx.rd32(mh + 0xc) && len > ctx.rd32(mh + 0x10) {
        ctx.wr32(mh + 0x10, len);
    }
    if len > ctx.rd32(mh + 0x14) {
        ctx.wr32(mh + 0x14, len);
    }
}

/// The first free block above `b` (or the list head when there is none) for [`mem_free`]: next
/// to the rover or the ends of the list when that settles it; else a walk over the allocated
/// blocks after `b` when they are few (allocated / (free + 1) below the free count), then a scan
/// of the free list from the rover or its start.
fn find_successor(ctx: &mut Ctx, mh: u32, b: u32) -> u32 {
    let head = mh + FREE_HEAD;
    let rover = ctx.rd32(mh + 0xc);
    if b < rover {
        if b > prev(ctx, rover) {
            return rover;
        }
        let first = next(ctx, head);
        if b < first {
            return first;
        }
    } else {
        let n = next(ctx, rover);
        if b < n {
            return n;
        }
        if b > prev(ctx, head) {
            return head;
        }
    }
    let (nalloc, nfree) = (ctx.rd32(mh + 0x18), ctx.rd32(mh + 0x1c));
    let ratio = nalloc / nfree.wrapping_add(1);
    if ratio < nfree {
        let mut steps = ratio.wrapping_mul(2);
        if nalloc.wrapping_sub(nfree) <= nfree {
            steps = 0;
        }
        let mut q = b.wrapping_add(ctx.rd32(b));
        loop {
            let t = ctx.rd32(q);
            if t & 1 == 0 {
                return q;
            }
            if t == END {
                break;
            }
            q = q.wrapping_add(t & !1);
            steps = steps.wrapping_sub(1);
            if steps == 0 {
                break;
            }
        }
    }
    let mut q = ctx.rd32(mh + 0xc);
    if b < q {
        q = next(ctx, head);
    }
    while b >= q {
        q = next(ctx, q);
    }
    q
}

/// Guest `0x48d7f4`: `free(ptr)`. Finds the miniheap holding `ptr` (the last one freed in first),
/// frees the block there and remembers that miniheap; one before the rover raises the largest
/// block seen before it.
/// Guest `0x49144b`: sets `_amblksiz` (the smallest miniheap request) to 0x8000.
#[port(0x49144b, abi = "", check = 0xd88d_8f6c, clobbers = "eflags")]
pub fn set_amblksiz(ctx: &mut Ctx) {
    ctx.wr32(GROW_MIN, 0x8000);
}

/// The head of a list of blocks freed by `0x48ea3f`; each block's first dword links to the next
/// (not yet named).
const FREE_LIST_HEAD: u32 = 0x0052_2248;

/// Guest `0x48ea3f`: frees every block on the list at `0x522248`, reading each block's link before
/// freeing it.
#[port(0x48ea3f, frame = 0x4, abi = "", check = 0x4b3e_88d8, clobbers = "eax, eflags")]
pub fn free_list(ctx: &mut Ctx) {
    loop {
        let head = ctx.rd32(FREE_LIST_HEAD);
        if head == 0 {
            break;
        }
        let next = ctx.rd32(head);
        free(ctx, head);
        ctx.wr32(FREE_LIST_HEAD, next);
    }
}

/// The first block of the list at `0x522234`, and the two words after it, cleared by `0x48d699`
/// (not yet named).
pub(crate) const SINGLE_HEAD: u32 = 0x0052_2234;
pub(crate) const SINGLE_HEAD_TAIL: u32 = 0x0052_2238;

/// Guest `0x48d699`: frees the block at `0x522234` (if any) and clears that word and `0x522238`.
#[port(0x48d699, frame = 0x8, abi = "", check = 0x4f46_5e7c, clobbers = "eax, eflags")]
pub fn free_single_head(ctx: &mut Ctx) {
    let p = ctx.rd32(SINGLE_HEAD);
    if p != 0 {
        free(ctx, p);
        ctx.wr32(SINGLE_HEAD_TAIL, 0);
        ctx.wr32(SINGLE_HEAD, 0);
    }
}

/// The name looked up in the debug symbol table, and the address its offset is taken from.
const DEBUG_GET_PC_NAME: u32 = 0x0049_55ce;
const DEBUG_GET_PC_ADDR: u32 = 0x0048_ff7f;

/// Guest `0x48d74b`: scans the table of (offset, name offset) pairs at the start of the block at
/// `0x522234` up to the pair whose offset is -1, for the entry named `debugGetPC`, and stores the
/// difference of that routine's address and the entry's offset at `0x522238` (0 when absent).
#[port(0x48d74b, frame = 0xc, abi = "", check = 0x60b7_9f87, clobbers = "eax, eflags")]
pub fn debug_symbols_locate(ctx: &mut Ctx) {
    let mut entry = ctx.rd32(SINGLE_HEAD);
    let mut delta = 0;
    while ctx.rd32(entry) != u32::MAX {
        let name = ctx.rd32(SINGLE_HEAD).wrapping_add(ctx.rd32(entry.wrapping_add(4)));
        if super::string::strcmp(ctx, name, DEBUG_GET_PC_NAME) == 0 {
            delta = DEBUG_GET_PC_ADDR.wrapping_sub(ctx.rd32(entry));
            break;
        }
        entry = entry.wrapping_add(8);
    }
    ctx.wr32(SINGLE_HEAD_TAIL, delta);
}

/// Guest `0x48d5fd`: loads the data file `path` into the block at `0x522234` once (later calls
/// return the block): opens it (binary), takes its size from a seek to the end, reads it whole,
/// inverts every byte and locates the debug symbols ([`debug_symbols_locate`]). Returns the
/// block, or 0 when the file would not open, is empty or the block could not be allocated
/// (`edi` is passed on to `open`; `esi` is unused).
#[port(
    0x48d5fd,
    frame = 0x14,
    abi = "eax=path:u32, esi=esi:u32, edi=edi:u32 -> eax",
    check = 0x9356_eab6,
    clobbers = "eflags"
)]
pub fn load_single_head(ctx: &mut Ctx, path: u32, _esi: u32, edi: u32) -> u32 {
    let head = ctx.rd32(SINGLE_HEAD);
    if head != 0 {
        return head;
    }
    let fd = super::io::open(ctx, edi, path, 0x200);
    if (fd as i32) < 0 {
        return 0;
    }
    let size = super::io::lseek(ctx, fd, 0, 2);
    if size == 0 {
        super::stdio::close(ctx, fd);
        return 0;
    }
    let block = malloc(ctx, size);
    ctx.wr32(SINGLE_HEAD, block);
    if block == 0 {
        super::stdio::close(ctx, fd);
        return 0;
    }
    super::io::lseek(ctx, fd, 0, 0);
    let buf = ctx.rd32(SINGLE_HEAD);
    super::io::read(ctx, fd, buf, size);
    super::stdio::close(ctx, fd);
    let buf = ctx.rd32(SINGLE_HEAD);
    for i in 0..size {
        let a = buf.wrapping_add(i);
        let b = ctx.rd8(a);
        ctx.wr8(a, b ^ 0xff);
    }
    debug_symbols_locate(ctx);
    ctx.rd32(SINGLE_HEAD)
}

/// Guest `0x48d78d`: searches the string `key` for `name` followed by the fixed suffix string at
/// `0x4955db`; returns the match address or 0.
#[port(0x48d78d, abi = "eax=key:u32, edx=name:u32 -> eax", check = 0x5a87_10e8, clobbers = "edx, eflags")]
pub fn name_matches(ctx: &mut Ctx, key: u32, name: u32) -> u32 {
    let mut needle = super::string::cstr(ctx, name);
    needle.extend(super::string::cstr(ctx, 0x0049_55db));
    super::string::find(ctx, key, &needle)
}

/// Guest `0x48d6fe`: looks `name` up in the table at `0x522234` (pairs of offset, name offset,
/// ended by an offset of -1). Each entry's name is tested by the guest routine `0x48d78d`; the
/// first match returns the base at `0x522238` plus the entry's offset. Returns 0 when either
/// word is 0 or nothing matches.
#[port(0x48d6fe, frame = 0x10, abi = "eax=name:u32 -> eax", check = 0x74a7_83bc, clobbers = "eflags")]
pub fn lookup_name(ctx: &mut Ctx, name: u32) -> u32 {
    let table = ctx.rd32(SINGLE_HEAD);
    if table == 0 || ctx.rd32(SINGLE_HEAD_TAIL) == 0 {
        return 0;
    }
    let mut entry = table;
    while ctx.rd32(entry) != 0xffff_ffff {
        let key = ctx.rd32(SINGLE_HEAD).wrapping_add(ctx.rd32(entry.wrapping_add(4)));
        if name_matches(ctx, key, name) != 0 {
            return ctx.rd32(SINGLE_HEAD_TAIL).wrapping_add(ctx.rd32(entry));
        }
        entry = entry.wrapping_add(8);
    }
    0
}

#[port(0x48d7f4, frame = 0x14, abi = "eax=ptr:u32", check = 0xabdf_8ab6, clobbers = "eax, eflags")]
pub fn free(ctx: &mut Ctx, ptr: u32) {
    if ptr == 0 {
        return;
    }
    call_ptr(ctx, LOCK);
    let r = ctx.rd32(FREE_ROVER);
    let mh = if r != 0 && r <= ptr && ptr < next(ctx, r) { r } else { owner(ctx, ptr) };
    mem_free(ctx, ptr, mh);
    ctx.wr32(FREE_ROVER, mh);
    if mh < ctx.rd32(HEAP_ROVER) {
        let largest = ctx.rd32(mh + 0x14);
        if largest > ctx.rd32(LARGEST_BEFORE_ROVER) {
            ctx.wr32(LARGEST_BEFORE_ROVER, largest);
        }
    }
    ctx.wr8(HEAP_CLEAN, 0);
    call_ptr(ctx, UNLOCK);
}

/// Guest `0x49054b`: grows the heap for a request of `amt` bytes: releases the empty miniheaps,
/// then adds one. Nonzero on success.
#[port(0x49054b, frame = 0x4, abi = "eax=amt:u32 -> eax", check = 0x8b7e_1215, clobbers = "eflags")]
pub fn grow(ctx: &mut Ctx, amt: u32) -> u32 {
    release_empty(ctx);
    new_miniheap(ctx, amt)
}

/// Guest `0x4904bb`: adds a miniheap big enough for `amt` bytes (`VirtualAlloc`), links it in and
/// frees its single block into it. 1 on success, 0 when growing is off or fails.
#[port(0x4904bb, abi = "eax=amt:u32 -> eax", check = 0x4260_9c4a, clobbers = "eflags")]
pub fn new_miniheap(ctx: &mut Ctx, amt: u32) -> u32 {
    if ctx.rd32(GROW_ENABLED) == 0 || ctx.rd32(GROW_DENY) == 0xffff_fffe {
        return 0;
    }
    // Five saved registers, then the request (a local the size helper rounds in place).
    ctx.with_stack(0x18, |ctx, local| {
        ctx.wr32(local, amt);
        if grow_size(ctx, local) == 0 {
            return 0;
        }
        let size = ctx.rd32(local);
        let mut host = ctx.host();
        let heap = &mut *host.heap;
        let m = host.win32.virtual_alloc(heap, size);
        drop(host);
        if m == 0 {
            return 0;
        }
        ctx.host_wr_bytes(m, &vec![0; rl_host::heap::Heap::block_size(size) as usize]);
        let len = size.wrapping_sub(4);
        if len > size {
            return 0;
        }
        ctx.wr32(local, len);
        if len < 0x38 {
            return 0;
        }
        ctx.wr32(m, len);
        let b = link(ctx, m);
        let blen = ctx.rd32(b);
        ctx.wr32(local, blen);
        ctx.wr32(b, blen | 1);
        ctx.wr32(m + 0x14, END);
        bump(ctx, m + 0x18, 1);
        free(ctx, b + 4);
        1
    })
}

/// Guest `0x490447`: links the new miniheap `mh` (its length set) into the list in address order
/// and sets up its header: one free block over the rest, then the end mark. Returns that block.
#[port(0x490447, abi = "eax=mh:u32 -> eax", check = 0x568d_4041, clobbers = "eflags")]
pub fn link(ctx: &mut Ctx, mh: u32) -> u32 {
    let (mut p, mut n) = (0, ctx.rd32(HEAP_FIRST));
    while n != 0 && mh >= n {
        p = n;
        n = next(ctx, n);
    }
    ctx.wr32(mh + 4, p);
    ctx.wr32(mh + 8, n);
    if p == 0 {
        ctx.wr32(HEAP_FIRST, mh);
    } else {
        ctx.wr32(p + 8, mh);
    }
    if n != 0 {
        ctx.wr32(n + 4, mh);
    }
    let head = mh + FREE_HEAD;
    let len = ctx.rd32(mh).wrapping_sub(HEADER);
    let b = mh + HEADER;
    ctx.wr32(head, 0);
    ctx.wr32(mh + 0x10, 0);
    ctx.wr32(mh + 0x18, 0);
    ctx.wr32(mh + 0x1c, 0);
    ctx.wr32(mh + 0x24, head);
    ctx.wr32(mh + 0x28, head);
    ctx.wr32(mh + 0xc, head);
    ctx.wr32(b, len);
    ctx.wr32(b.wrapping_add(len), END);
    b
}

/// Guest `0x49055c`: rounds the miniheap request at `*p` in place: to 4, plus the header and
/// end mark (0x3c), at least `_amblksiz` (made even), then up to whole pages. Nonzero when the
/// result is usable; 0 on a zero request or an overflow.
#[port(0x49055c, abi = "eax=p:u32 -> eax", check = 0x1f67_1b81, clobbers = "eflags")]
pub fn grow_size(ctx: &mut Ctx, p: u32) -> u32 {
    let v = ctx.rd32(p).wrapping_add(3) & !3;
    if v == 0 {
        return 0;
    }
    ctx.wr32(p, v);
    let mut v = v.wrapping_add(0x3c);
    if v < ctx.rd32(p) {
        return 0;
    }
    let min = ctx.rd32(GROW_MIN);
    if v < min {
        v = min & !1;
    }
    ctx.wr32(p, v);
    let pages = v.wrapping_add(0xfff);
    if pages < ctx.rd32(p) {
        return 0;
    }
    let pages = pages & !0xfff;
    ctx.wr32(p, pages);
    (pages != 0) as u32
}

/// Guest `0x4905a6`: the out-of-memory hook `malloc` asks before giving up: always 0 (no retry).
#[port(0x4905a6, abi = "-> eax", check = 0xbb13_7b8d, clobbers = "eflags")]
pub fn mem_need(_ctx: &mut Ctx) -> u32 {
    0
}

/// Guest `0x491b23`: releases every miniheap that is one free block (`0x491b8f`). Returns 0.
#[port(0x491b23, abi = "-> eax", check = 0xf904_e53b, clobbers = "eflags")]
pub fn release_empty(ctx: &mut Ctx) -> u32 {
    let mut m = ctx.rd32(HEAP_FIRST);
    while m != 0 {
        let whole = ctx.rd32(m).wrapping_sub(HEADER);
        let last = ctx.rd32(m + 0x24);
        let n = next(ctx, m);
        if whole == ctx.rd32(last) {
            unlink_release(ctx, m);
        }
        m = n;
    }
    0
}

/// Guest `0x491b8f`: releases miniheap `mh` (`0x491b31`) and, when that worked, takes it out of
/// the list. 0 on success, `0xffffffff` when `VirtualFree` failed.
#[port(0x491b8f, abi = "eax=mh:u32 -> eax", check = 0x8483_430a, clobbers = "eflags")]
pub fn unlink_release(ctx: &mut Ctx, mh: u32) -> u32 {
    let (p, n) = (prev(ctx, mh), next(ctx, mh));
    let r = release(ctx, mh);
    if r == 0 {
        if p == 0 {
            ctx.wr32(HEAP_FIRST, n);
        } else {
            ctx.wr32(p + 8, n);
        }
        if n != 0 {
            ctx.wr32(n + 4, p);
        }
    }
    r
}

/// Guest `0x491b31`: gives miniheap `mh` back (`VirtualFree`) and moves the rovers off it: the
/// malloc rover to the next miniheap (or the first, forgetting the largest block before it), the
/// free rover to none. 0 on success, `0xffffffff` on failure.
#[port(0x491b31, abi = "eax=mh:u32 -> eax", check = 0xbf7e_e816, clobbers = "eflags")]
pub fn release(ctx: &mut Ctx, mh: u32) -> u32 {
    let n = next(ctx, mh);
    if ctx.host().heap.virtual_free(mh) == 0 {
        return 0xffff_ffff;
    }
    if mh == ctx.rd32(HEAP_ROVER) {
        if n != 0 {
            ctx.wr32(HEAP_ROVER, n);
        } else {
            ctx.wr32(LARGEST_BEFORE_ROVER, 0);
            let first = ctx.rd32(HEAP_FIRST);
            ctx.wr32(HEAP_ROVER, first);
        }
    }
    if mh == ctx.rd32(FREE_ROVER) {
        ctx.wr32(FREE_ROVER, 0);
    }
    0
}

/// Guest `0x491ffb`: `_msize(ptr)`, the usable size of the block (its length less the word).
#[port(0x491ffb, abi = "eax=ptr:u32 -> eax", check = 0x8713_696d, clobbers = "eflags")]
pub fn msize(ctx: &mut Ctx, ptr: u32) -> u32 {
    (ctx.rd32(ptr.wrapping_sub(4)) & !1).wrapping_sub(4)
}

/// Guest `0x492004`: `_expand(ptr, size)`: resizes the block in place (`0x49203e`); `ptr`, or
/// null when it could not grow that far.
#[port(0x492004, frame = 0x10, abi = "eax=ptr:u32, edx=size:u32 -> eax", check = 0xba61_d755, clobbers = "edx, eflags")]
pub fn expand(ctx: &mut Ctx, ptr: u32, size: u32) -> u32 {
    call_ptr(ctx, LOCK);
    // Three saved registers, then the local the helper stores the missing amount in.
    let r = ctx.with_stack(0x10, |ctx, grow| expand_in_place(ctx, ptr, size, grow, ptr));
    call_ptr(ctx, UNLOCK);
    if r != 0 { 0 } else { ptr }
}

/// Guest `0x49203e`: [`expand_in_place`]. `seg` is the pointer's segment: its only caller passes
/// the data segment, for which the original searches the owning miniheap, as the port always does.
#[port(
    0x49203e,
    abi = "eax=seg:u32, edx=ptr:u32, ebx=size:u32, ecx=grow:u32, esi=mh:u32 -> eax",
    check = 0xa946_6fc5,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn expand_in_place_reg(ctx: &mut Ctx, seg: u32, ptr: u32, size: u32, grow: u32, mh: u32) -> u32 {
    let _ = seg;
    expand_in_place(ctx, ptr, size, grow, mh)
}

/// Resizes the block at `ptr` to `size` bytes in place. Growing takes the free blocks that follow
/// (whole, or split when at least 12 bytes would be left), storing what is still missing at
/// `*grow` before each step: 0 when done, 1 when an allocated block is in the way, 2 at the end of
/// the miniheap (the block keeps what it got). Shrinking frees the tail when it is 12 bytes or more.
/// `mh` is the miniheap used when the pointer is in another segment (never here).
pub fn expand_in_place(ctx: &mut Ctx, ptr: u32, size: u32, grow: u32, mh: u32) -> u32 {
    let mut want = size.wrapping_add(7) & !3;
    if want < size {
        want = 0xffff_ffff;
    }
    let want = want.max(MIN_BLOCK);
    let hdr = ptr.wrapping_sub(4);
    let have = ctx.rd32(hdr) & !1;
    let _ = mh;
    if want <= have {
        let extra = have - want;
        if extra < MIN_BLOCK {
            return 0;
        }
        ctx.wr32(hdr, want | 1);
        let tail = hdr.wrapping_add(want);
        ctx.wr32(tail, extra | 1);
        let m = owner(ctx, ptr);
        bump(ctx, m + 0x18, 1);
        free(ctx, tail + 4);
        return 0;
    }
    let mut need = want - have;
    let mut b = hdr.wrapping_add(have);
    loop {
        ctx.wr32(grow, need);
        let len = ctx.rd32(b);
        if len == END {
            return 2;
        }
        if len & 1 != 0 {
            return 1;
        }
        let (n, p) = (next(ctx, b), prev(ctx, b));
        let m = owner(ctx, ptr);
        let rover = ctx.rd32(m + 0xc);
        if b == rover {
            let r = prev(ctx, rover);
            ctx.wr32(m + 0xc, r);
        }
        let need_now = ctx.rd32(grow);
        if len >= need_now && len - need_now >= MIN_BLOCK {
            // Split the free block: its tail stays on the list.
            let t = b.wrapping_add(need_now);
            ctx.wr32(t, len - need_now);
            ctx.wr32(t + 4, p);
            ctx.wr32(t + 8, n);
            ctx.wr32(p + 8, t);
            ctx.wr32(n + 4, t);
            let v = ctx.rd32(hdr).wrapping_add(ctx.rd32(grow));
            ctx.wr32(hdr, v);
            ctx.wr8(EXPAND_CLEAN, 0);
            return 0;
        }
        ctx.wr32(p + 8, n);
        ctx.wr32(n + 4, p);
        let v = ctx.rd32(hdr).wrapping_add(len);
        ctx.wr32(hdr, v);
        bump(ctx, m + 0x1c, -1);
        ctx.wr8(EXPAND_CLEAN, 0);
        let need_now = ctx.rd32(grow);
        if len >= need_now {
            return 0;
        }
        need = need_now - len;
        b = b.wrapping_add(len);
    }
}

/// Guest `0x49138d`: `realloc(ptr, size)`: `malloc` for a null pointer, `free` for size 0; else
/// resizes in place (`_expand`), or moves the block (new block, copy of the old size, free), or,
/// when no memory is left, undoes the growth and returns null.
#[port(0x49138d, frame = 0x14, abi = "eax=ptr:u32, edx=size:u32 -> eax", check = 0xe4a4_64b8, clobbers = "edx, eflags")]
pub fn realloc(ctx: &mut Ctx, ptr: u32, size: u32) -> u32 {
    if ptr == 0 {
        return malloc(ctx, size);
    }
    if size == 0 {
        free(ctx, ptr);
        return 0;
    }
    let old = msize(ctx, ptr);
    if expand(ctx, ptr, size) != 0 {
        return ptr;
    }
    let p = malloc(ctx, size);
    if p == 0 {
        expand(ctx, ptr, old);
        return 0;
    }
    let mut buf = vec![0u8; old as usize];
    ctx.rd_bytes(ptr, &mut buf);
    ctx.wr_bytes(p, &buf);
    free(ctx, ptr);
    p
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use rl_mem::HEAP_BASE;

    /// Lets the heap grow in 64 KiB miniheaps, with the bare-`ret` locks.
    pub(crate) fn enable(ctx: &mut Ctx) {
        ctx.wr32(LOCK, 0x48e7cc);
        ctx.wr32(UNLOCK, 0x48e7cc);
        ctx.wr32(GROW_ENABLED, 1);
        ctx.wr32(GROW_MIN, 0x1_0000);
    }

    /// The free list of `mh` as (block, length) pairs, checking the back links.
    fn free_list(ctx: &Ctx, mh: u32) -> Vec<(u32, u32)> {
        let head = mh + FREE_HEAD;
        let (mut v, mut b) = (Vec::new(), next(ctx, head));
        let mut last = head;
        while b != head {
            assert_eq!(prev(ctx, b), last);
            v.push((b, ctx.rd32(b)));
            last = b;
            b = next(ctx, b);
        }
        assert_eq!(prev(ctx, head), last);
        v
    }

    #[test]
    fn malloc_grows_splits_and_free_merges() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        assert_eq!(malloc(&mut ctx, 10), 0, "no growing allowed yet");
        enable(&mut ctx);
        assert_eq!((malloc(&mut ctx, 0), malloc(&mut ctx, 0xffff_ffd5)), (0, 0));
        let m = HEAP_BASE;
        let a = malloc(&mut ctx, 10);
        // One 64 KiB miniheap (the minimum replaces the request): header, then the blocks.
        assert_eq!(ctx.rd32(HEAP_FIRST), m);
        assert_eq!(ctx.rd32(m), 0xfffc);
        assert_eq!(a, m + HEADER + 4);
        assert_eq!(ctx.rd32(a - 4), 16 | 1);
        assert_eq!(msize(&mut ctx, a), 12);
        let b = malloc(&mut ctx, 1);
        assert_eq!((b, ctx.rd32(b - 4)), (a + 16, 12 | 1));
        let c = malloc(&mut ctx, 100);
        assert_eq!(c, b + 12);
        let whole = 0xfffc - HEADER;
        assert_eq!(free_list(&ctx, m), [(c - 4 + 104, whole - 16 - 12 - 104)]);
        assert_eq!(ctx.rd32(m + 0x18), 3);
        // Freeing b leaves a hole; freeing a merges with it; c merges with the tail.
        free(&mut ctx, b);
        assert_eq!(free_list(&ctx, m).len(), 2);
        free(&mut ctx, a);
        assert_eq!(free_list(&ctx, m)[0], (a - 4, 28));
        assert_eq!(ctx.rd32(FREE_ROVER), m);
        free(&mut ctx, 0);
        free(&mut ctx, c);
        assert_eq!(free_list(&ctx, m), [(a - 4, whole)]);
        assert_eq!((ctx.rd32(m + 0x18), ctx.rd32(m + 0x1c)), (0, 1));
        // Freeing again is ignored (the block is no longer marked allocated).
        free(&mut ctx, c);
        assert_eq!(free_list(&ctx, m), [(a - 4, whole)]);
        // An empty miniheap is given back before a new one is made.
        assert_eq!(release_empty(&mut ctx), 0);
        assert_eq!((ctx.rd32(HEAP_FIRST), ctx.rd32(FREE_ROVER)), (0, 0));
        assert_eq!(mem_need(&mut ctx), 0);
    }

    #[test]
    fn small_remainders_are_taken_whole_and_big_requests_get_a_new_miniheap() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        enable(&mut ctx);
        let a = malloc(&mut ctx, 0x1_0f00);
        let m = HEAP_BASE;
        // 0xffc - 0x2c - 0x1_0f04 = 0xcc left: still split.
        assert_eq!(free_list(&ctx, m).len(), 1);
        let rest = free_list(&ctx, m)[0].1;
        let b = malloc(&mut ctx, rest - 8);
        assert_eq!(ctx.rd32(b - 4), rest | 1, "a 4-byte remainder stays in the block");
        assert!(free_list(&ctx, m).is_empty());
        // No room: a second miniheap, linked after the first.
        let c = malloc(&mut ctx, 0x2_0000);
        let m2 = c - 4 - HEADER;
        assert_eq!((next(&ctx, m), prev(&ctx, m2)), (m2, m));
        assert_eq!(ctx.rd32(m2), 0x2_0ffc);
        assert_eq!(ctx.rd32(m + 0x14), 0, "the failed search left the exact largest block");
        // Freeing in the middle of allocated blocks walks to the next free block.
        free(&mut ctx, a);
        assert_eq!(free_list(&ctx, m), [(a - 4, 0x1_0f04)]);
        assert_eq!(ctx.rd32(LARGEST_BEFORE_ROVER), 0x1_0f04);
        free(&mut ctx, b);
        free(&mut ctx, c);
        assert_eq!(free_list(&ctx, m2).len(), 1);
    }

    #[test]
    fn realloc_expands_in_place_moves_and_shrinks() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        enable(&mut ctx);
        let m = HEAP_BASE;
        let a = realloc(&mut ctx, 0, 8);
        ctx.wr_bytes(a, b"abcdefgh");
        // Grows into the free block after it.
        assert_eq!(realloc(&mut ctx, a, 40), a);
        assert_eq!(ctx.rd32(a - 4), 44 | 1);
        // Shrinks: the tail goes back to the free list (merged with the rest).
        assert_eq!(realloc(&mut ctx, a, 9), a);
        assert_eq!(ctx.rd32(a - 4), 16 | 1);
        assert_eq!(free_list(&ctx, m).len(), 1);
        // A shrink by less than 12 bytes keeps the block.
        assert_eq!(expand(&mut ctx, a, 5), a);
        assert_eq!(ctx.rd32(a - 4), 16 | 1);
        // Blocked by an allocated block: moved, the contents copied, the old block freed.
        let b = malloc(&mut ctx, 4);
        assert_eq!(expand(&mut ctx, a, 64), 0);
        let c = realloc(&mut ctx, a, 64);
        assert_ne!(c, a);
        let mut s = [0u8; 8];
        ctx.rd_bytes(c, &mut s);
        assert_eq!(&s, b"abcdefgh");
        assert_eq!(ctx.rd32(a - 4) & 1, 0);
        // Taking a free block whole, then hitting an allocated one, keeps what was taken.
        let d = malloc(&mut ctx, 4);
        assert_eq!(expand_in_place_reg(&mut ctx, 0x10, b, 0x100, STACK, b), 1);
        assert_eq!(ctx.rd32(b - 4) & 1, 1);
        assert_eq!(realloc(&mut ctx, d, 0), 0);
        // Growing past the end of the miniheap.
        let big = free_list(&ctx, m).last().unwrap().1;
        assert_eq!(expand_in_place(&mut ctx, c, 64 + big + 0x100, STACK, c), 2);
        // No memory anywhere: null, and the block is put back to its size.
        ctx.wr32(GROW_ENABLED, 0);
        let size = msize(&mut ctx, c);
        assert_eq!(realloc(&mut ctx, c, 0x10_0000), 0);
        assert_eq!(msize(&mut ctx, c), size);
    }

    const STACK: u32 = rl_mem::STACK_TOP - 0x1000;

    #[test]
    fn grow_size_rounds_to_pages_and_refuses_overflow() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        for (amt, min, want) in [(1, 0, (1, 0x1000)), (0x1000, 0x3001, (1, 0x3000)), (0, 0, (0, 0))] {
            ctx.wr32(GROW_MIN, min);
            ctx.wr32(STACK, amt);
            assert_eq!((grow_size(&mut ctx, STACK), ctx.rd32(STACK)), want);
        }
        for amt in [0xffff_ffd0, 0xffff_f000] {
            ctx.wr32(STACK, amt);
            assert_eq!(grow_size(&mut ctx, STACK), 0);
        }
        ctx.wr32(GROW_ENABLED, 1);
        ctx.wr32(GROW_DENY, 0xffff_fffe);
        assert_eq!(new_miniheap(&mut ctx, 8), 0);
    }

    #[test]
    fn free_lists_and_single_head_are_freed() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        enable(&mut ctx);
        let (a, b) = (malloc(&mut ctx, 8), malloc(&mut ctx, 8));
        ctx.wr32(a, b);
        ctx.wr32(b, 0);
        ctx.wr32(FREE_LIST_HEAD, a);
        super::free_list(&mut ctx);
        assert_eq!((ctx.rd32(FREE_LIST_HEAD), free_list(&ctx, HEAP_BASE)[0]), (0, (a - 4, 0xffd0)));
        // Single head empty stays empty; set frees the block and clears both words.
        ctx.wr32(SINGLE_HEAD, 0);
        ctx.wr32(SINGLE_HEAD_TAIL, 7);
        free_single_head(&mut ctx);
        assert_eq!((ctx.rd32(SINGLE_HEAD), ctx.rd32(SINGLE_HEAD_TAIL)), (0, 7));
        let c = malloc(&mut ctx, 8);
        ctx.wr32(SINGLE_HEAD, c);
        ctx.wr32(SINGLE_HEAD_TAIL, 0x1234);
        free_single_head(&mut ctx);
        assert_eq!((ctx.rd32(SINGLE_HEAD), ctx.rd32(SINGLE_HEAD_TAIL), ctx.rd32(c - 4) & 1), (0, 0, 0));
        assert_eq!(mem_alloc(&mut ctx, 0, HEAP_BASE), 0);
    }

    #[test]
    fn debug_symbols_and_name_lookup() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        let base = 0x80_0000u32;
        let table = base + 0x100;
        ctx.wr32(SINGLE_HEAD, table);
        ctx.wr_bytes(table + 0x40, b"other\0");
        ctx.wr_bytes(table + 0x50, b"debugGetPC\0");
        ctx.wr32(table, 0x111);
        ctx.wr32(table + 4, 0x40);
        ctx.wr32(table + 8, 0x222);
        ctx.wr32(table + 12, 0x50);
        ctx.wr32(table + 16, 0xffff_ffff);
        ctx.wr_bytes(DEBUG_GET_PC_NAME, b"debugGetPC\0");
        debug_symbols_locate(&mut ctx);
        assert_eq!(ctx.rd32(SINGLE_HEAD_TAIL), DEBUG_GET_PC_ADDR.wrapping_sub(0x222));
        ctx.wr32(table, 0xffff_ffff);
        debug_symbols_locate(&mut ctx);
        assert_eq!(ctx.rd32(SINGLE_HEAD_TAIL), 0, "no matching entry");
        // name_matches: the name followed by the suffix at 0x4955db.
        ctx.wr_bytes(0x0049_55db, b"(x)\0");
        ctx.wr_bytes(base + 0x40, b"foo debugGetPC(x) bar\0");
        ctx.wr_bytes(base + 0x60, b"debugGetPC\0");
        ctx.wr_bytes(base + 0x70, b"missing\0");
        assert_eq!(name_matches(&mut ctx, base + 0x40, base + 0x60), base + 0x44);
        assert_eq!(name_matches(&mut ctx, base + 0x40, base + 0x70), 0);
        // lookup_name returns base plus the entry offset.
        let tail = table;
        ctx.wr32(SINGLE_HEAD, tail);
        ctx.wr32(SINGLE_HEAD_TAIL, 0x1000);
        ctx.wr_bytes(tail + 0x40, b"debugGetPC(x)\0");
        ctx.wr32(tail, 0x40);
        ctx.wr32(tail + 4, 0x40);
        ctx.wr32(tail + 8, 0xffff_ffff);
        assert_eq!(lookup_name(&mut ctx, base + 0x60), 0x1040);
        ctx.wr32(tail, 0xffff_ffff);
        assert_eq!(lookup_name(&mut ctx, base + 0x60), 0);
        ctx.wr32(SINGLE_HEAD, 0);
        assert_eq!(lookup_name(&mut ctx, base + 0x60), 0);
    }

    #[test]
    fn link_inserts_between_miniheaps_and_load_returns_the_existing_head() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        enable(&mut ctx);
        let (low, high) = (0x70_0000u32, 0x80_0000u32);
        ctx.wr32(low, 0x1000);
        ctx.wr32(high, 0x1000);
        ctx.wr32(HEAP_FIRST, high);
        let b = link(&mut ctx, low);
        assert_eq!((ctx.rd32(HEAP_FIRST), ctx.rd32(low + 8), ctx.rd32(high + 4)), (low, high, low));
        assert_eq!((b, ctx.rd32(low + 0xc), ctx.rd32(b)), (low + HEADER, low + FREE_HEAD, 0x1000 - HEADER));
        // load_single_head returns an existing block at once.
        ctx.wr32(SINGLE_HEAD, 0x1234);
        assert_eq!(load_single_head(&mut ctx, 0, 0, 0), 0x1234);
        ctx.wr32(SINGLE_HEAD, 0);
        // release moves the rovers off the released miniheap.
        let (m1, m2) = (0x90_0000u32, 0x91_0000u32);
        ctx.wr32(m1 + 8, m2);
        ctx.wr32(m2 + 8, 0);
        ctx.wr32(HEAP_FIRST, m1);
        ctx.wr32(HEAP_ROVER, m1);
        ctx.wr32(FREE_ROVER, m1);
        assert_eq!(unlink_release(&mut ctx, m1), 0);
        assert_eq!(ctx.rd32(HEAP_FIRST), m2);
        assert_eq!((ctx.rd32(HEAP_ROVER), ctx.rd32(FREE_ROVER)), (m2, 0));
    }

    #[test]
    fn successors_come_from_rover_ends_scan_and_fallback() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        let mh = 0x60_0000u32;
        let head = mh + FREE_HEAD;
        let (r, p, f, n, l) = (mh + 0x200, mh + 0x100, mh + 0x40, mh + 0x280, mh + 0x150);
        // b below the rover but above its predecessor -> the rover.
        ctx.wr32(mh + 0xc, r);
        ctx.wr32(r + 4, p);
        assert_eq!(find_successor(&mut ctx, mh, p + 8), r);
        // b before the first free block -> the first one.
        ctx.wr32(head + 8, f);
        assert_eq!(find_successor(&mut ctx, mh, mh + 0x30), f);
        // b at or above the rover: the next free block if b is below it.
        ctx.wr32(r + 8, n);
        assert_eq!(find_successor(&mut ctx, mh, r + 4), n);
        // past the last free block -> the head.
        ctx.wr32(head + 4, l);
        assert_eq!(find_successor(&mut ctx, mh, n + 4), head);
        // Complex: walk over allocated blocks from b to the next free one.
        ctx.wr32(mh + 0xc, mh + 0x180);
        ctx.wr32(mh + 0x184, mh + 0x200);
        ctx.wr32(head + 8, mh + 0x40);
        ctx.wr32(mh + 0x60, 0x10);
        ctx.wr32(mh + 0x70, 0x11);
        ctx.wr32(mh + 0x80, 0x20);
        ctx.wr32(mh + 0x18, 11);
        ctx.wr32(mh + 0x1c, 3);
        assert_eq!(find_successor(&mut ctx, mh, mh + 0x60), mh + 0x80);
        // Walk hits END, then the free-list scan finds the next free block.
        ctx.wr32(mh + 0x70, END);
        ctx.wr32(mh + 0x40 + 8, mh + 0x100);
        assert_eq!(find_successor(&mut ctx, mh, mh + 0x60), mh + 0x100);
        // Walk uses its step budget, then the list scan finds a later free block.
        ctx.wr32(mh + 0x70, 0x11);
        for i in 2..=4u32 {
            ctx.wr32(mh + 0x60 + i * 0x10, 0x11);
        }
        ctx.wr32(mh + 0xb0, 0x20);
        ctx.wr32(mh + 0x40 + 8, mh + 0x90);
        ctx.wr32(mh + 0x18, 11);
        ctx.wr32(mh + 0x1c, 3);
        assert_eq!(find_successor(&mut ctx, mh, mh + 0x60), mh + 0x90);
    }

    #[test]
    fn expand_overflow_and_whole_free_block() {
        let mut fb = FlatBackend::default();
        let mut ctx = fb.ctx();
        enable(&mut ctx);
        let a = malloc(&mut ctx, 8);
        let b = malloc(&mut ctx, 8);
        let _c = malloc(&mut ctx, 8);
        let grow = 0x85_0000u32;
        // A size whose rounding overflows takes the largest request and stops at the block.
        assert_eq!(expand_in_place(&mut ctx, a, 0xffff_fffa, grow, a), 1);
        assert_eq!(ctx.rd32(grow), 0xffff_ffff - 12);
        // Free b (12 bytes), then expand a by exactly those 12 bytes: taken whole.
        free(&mut ctx, b);
        assert_eq!(expand_in_place(&mut ctx, a, 18, grow, a), 0);
        assert_eq!(msize(&mut ctx, a), 20);
        // mem_free ignores null and unallocated blocks.
        let before = free_list(&ctx, HEAP_BASE);
        mem_free(&mut ctx, 0, HEAP_BASE);
        mem_free(&mut ctx, b, HEAP_BASE);
        assert_eq!(free_list(&ctx, HEAP_BASE), before);
    }
}
