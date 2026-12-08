//! Start-up memory probe and the `GlobalAlloc` / `GlobalFree` wrappers the game's allocators use.
//! The blocks are cleared as the import shims clear them ([`rl_host::heap::Heap::block_size`]).

use crate::layout::misc::*;
use crate::port::{Ctx, Mem, port};
use rl_host::heap::Heap;

/// Guest `0x467e34`: asks for the memory status, compacts the global heap by the physical memory
/// found, allocates a 20 MB block, locks and unlocks it, frees it again and clears the counters
/// [`DWORD_4E2F38`] and [`ALLOC_TOTAL`]. The address of the block stays in [`PROBE_BLOCK`].
#[port(0x467e34, abi = "", check = 0x3465_518b, clobbers = "eax, eflags")]
pub fn probe(ctx: &mut Ctx) {
    let status = ctx.host().win32.global_memory_status();
    ctx.host().win32.global_compact(status[2]);
    let block = alloc_zeroed(ctx, PROBE_SIZE);
    let p = ctx.host().win32.global_lock(block);
    PROBE_BLOCK.set(ctx, p);
    let handle = ctx.host().win32.global_handle(p);
    ctx.host().win32.global_unlock(handle);
    let p = PROBE_BLOCK.get(ctx);
    let handle = ctx.host().win32.global_handle(p);
    free_block(ctx, handle);
    DWORD_4E2F38.set(ctx, 0);
    ALLOC_TOTAL.set(ctx, 0);
}

/// `GlobalAlloc(0, size)` as the import shim does it: the block is cleared. 0 on failure.
fn alloc_zeroed(ctx: &mut Ctx, size: u32) -> u32 {
    let mut host = ctx.host();
    let heap = &mut *host.heap;
    let m = host.win32.global_alloc(heap, 0, size);
    drop(host);
    if m != 0 {
        ctx.host_wr_bytes(m, &vec![0; Heap::block_size(size) as usize]);
    }
    m
}

fn free_block(ctx: &mut Ctx, handle: u32) -> u32 {
    let mut host = ctx.host();
    let heap = &mut *host.heap;
    host.win32.global_free(heap, handle)
}

/// Guest `0x467ea6`: adds `size` to [`ALLOC_TOTAL`], allocates a cleared block of that size and
/// locks it: its address, 0 when the allocation failed.
#[port(0x467ea6, abi = "eax=size:u32 -> eax", check = 0x4279_3e79, clobbers = "eflags")]
pub fn alloc_locked(ctx: &mut Ctx, size: u32) -> u32 {
    ALLOC_TOTAL.set(ctx, ALLOC_TOTAL.get(ctx).wrapping_add(size));
    let block = alloc_zeroed(ctx, size);
    ctx.host().win32.global_lock(block)
}

/// `GlobalAlloc(0, size)` then `GlobalLock`, as the game's own callers do it without the counter
/// of [`alloc_locked`]: the address of the cleared block, 0 when the allocation failed.
pub(crate) fn alloc_block_locked(ctx: &mut Ctx, size: u32) -> u32 {
    let block = alloc_zeroed(ctx, size);
    ctx.host().win32.global_lock(block)
}

/// Guest `0x467ecb`: unlocks and frees the block at `p`.
#[port(0x467ecb, abi = "eax=p:u32", check = 0x2098_24f8, clobbers = "eax, eflags")]
pub fn free_locked(ctx: &mut Ctx, p: u32) {
    free_locked_inline(ctx, p);
}

/// The code of [`free_locked`], for the callers that make it inline (no call).
pub(crate) fn free_locked_inline(ctx: &mut Ctx, p: u32) {
    let handle = ctx.host().win32.global_handle(p);
    ctx.host().win32.global_unlock(handle);
    let handle = ctx.host().win32.global_handle(p);
    free_block(ctx, handle);
}

/// Guest `0x467ef3`: does nothing.
#[port(0x467ef3, abi = "", check = 0x9f33_3fe2)]
pub fn noop_467ef3(_ctx: &mut Ctx) {}

/// Guest `0x45aaeb`: closes the file whose handle is at `p + 0x80`, then unlocks and frees the
/// blocks the record holds: the two pointed to by the block at `p + 0x84` (its second dword
/// first), that block, and the record itself. Role of the record (a stream of some kind)
/// *unverified*.
#[port(0x45aaeb, frame = 0x18, abi = "eax=p:u32", check = 0x3d9a_1c59, clobbers = "eax, eflags")]
pub fn close_and_free(ctx: &mut Ctx, p: u32) {
    let fd = ctx.rd32(p + 0x80);
    crate::crt::stdio::close(ctx, fd);
    let inner = |ctx: &mut Ctx, k: u32| {
        let at = ctx.rd32(p + 0x84);
        if k == 2 { at } else { ctx.rd32(at.wrapping_add(4 - 4 * k)) }
    };
    for k in 0..3 {
        let block = inner(ctx, k);
        let handle = ctx.host().win32.global_handle(block);
        ctx.host().win32.global_unlock(handle);
        let block = inner(ctx, k);
        let handle = ctx.host().win32.global_handle(block);
        free_block(ctx, handle);
    }
    free_locked_inline(ctx, p);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn blocks_are_counted_locked_and_freed() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let p = alloc_locked(&mut ctx, 100);
        assert_ne!(p, 0);
        let q = alloc_locked(&mut ctx, 20);
        assert_eq!(ALLOC_TOTAL.get(&ctx), 120);
        assert_ne!(p, q);
        free_locked(&mut ctx, p);
        free_locked(&mut ctx, q);
        noop_467ef3(&mut ctx);
    }

    #[test]
    fn the_probe_leaves_its_block_and_clears_the_counters() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        ALLOC_TOTAL.set(&mut ctx, 5);
        DWORD_4E2F38.set(&mut ctx, 5);
        probe(&mut ctx);
        assert_eq!((ALLOC_TOTAL.get(&ctx), DWORD_4E2F38.get(&ctx)), (0, 0));
        assert_eq!(PROBE_BLOCK.get(&ctx), rl_host::heap::HEAP_BASE);
    }
}
