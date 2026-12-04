//! Allocation and release of the map tables and the lists of the main loop's set-up and
//! shutdown (P3-014).

use crate::layout::map::{MAP_ENTRIES_PTR, MAP_ENTRY_COUNT};
use crate::layout::video::{BLOCK_A, BLOCK_B};
use crate::memory;
use crate::port::{Ctx, Mem, port};
use crate::video;

/// Guest `0x40f558`: allocates the two locked blocks [`BLOCK_A`] (0x400 bytes) and [`BLOCK_B`]
/// (0x1770 bytes), then creates the 800x600 screen for window `hwnd` ([`video::create_screen`];
/// its result is dropped).
#[port(0x40f558, abi = "eax=hwnd:u32", check = 0xfe11_76d4, clobbers = "eax, eflags")]
pub fn alloc_blocks(ctx: &mut Ctx, hwnd: u32) {
    let a = memory::alloc_locked(ctx, 0x400);
    BLOCK_A.set(ctx, a);
    let b = memory::alloc_locked(ctx, 0x1770);
    BLOCK_B.set(ctx, b);
    // The original's two saved registers and the return address lie between the frames: the
    // screen code puts its surface description at the same place in the stack.
    ctx.with_stack(0xc, |ctx, _| video::create_screen(ctx, hwnd, 1));
}

/// Guest `0x40f589`: frees the two locked blocks at [`BLOCK_A`] and [`BLOCK_B`] (clearing each
/// pointer) and releases the DirectDraw objects.
#[port(0x40f589, check = 0x05f1_f0cd, clobbers = "eax, eflags")]
pub fn release_blocks(ctx: &mut Ctx) {
    for block in [BLOCK_A, BLOCK_B] {
        let p = block.get(ctx);
        if p != 0 {
            memory::free_locked(ctx, p);
            block.set(ctx, 0);
        }
    }
    video::release_all(ctx);
}

/// Guest `0x40fa18`: allocates the table of four-byte map entries, [`MAP_ENTRY_COUNT`] of them.
#[port(0x40fa18, check = 0x61c2_97c9, clobbers = "eax, eflags")]
pub fn alloc_map_entries(ctx: &mut Ctx) {
    let size = (MAP_ENTRY_COUNT.get(ctx) as u32) << 2;
    let p = memory::alloc_locked(ctx, size);
    MAP_ENTRIES_PTR.set(ctx, p);
}

/// Guest `0x40fa2e`: frees the table of map entries ([`MAP_ENTRIES_PTR`]; the pointer is kept).
#[port(0x40fa2e, check = 0xf8d2_cebb, clobbers = "eax, eflags")]
pub fn free_map_entries(ctx: &mut Ctx) {
    let p = MAP_ENTRIES_PTR.get(ctx);
    memory::free_locked(ctx, p);
}

/// Guest `0x418a12`: frees a table record: a word count at +0 and a pointer at +4 to that many
/// pointers to records, each owning a block at +8. Each owned block, each record, the pointer
/// table and the table record itself are freed; a null `table` does nothing. (A table of `n`
/// entries is cleared to 0 before its pointer array goes.)
#[port(0x418a12, abi = "eax=table:u32", check = 0xd87a_9243, clobbers = "eax, eflags")]
pub fn free_table(ctx: &mut Ctx, table: u32) {
    if table == 0 {
        return;
    }
    let count = ctx.rd16(table);
    let mut i: u32 = 0;
    while (i as u16) < count {
        let ptr = ctx.rd32(table.wrapping_add(4));
        let rec = ctx.rd32(ptr.wrapping_add((i & 0xffff).wrapping_mul(4)));
        if rec != 0 {
            let block = ctx.rd32(rec.wrapping_add(8));
            if block != 0 {
                memory::free_locked(ctx, block);
            }
            memory::free_locked(ctx, rec);
        }
        i += 1;
    }
    ctx.wr16(table, 0);
    let ptrs = ctx.rd32(table.wrapping_add(4));
    if ptrs != 0 {
        memory::free_locked(ctx, ptrs);
    }
    memory::free_locked(ctx, table);
}

#[cfg(test)]
mod tests;
