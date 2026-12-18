use super::*;
use crate::layout::map::{MAP_ENTRIES_PTR, MAP_ENTRY_COUNT};
use crate::layout::misc::ALLOC_TOTAL;
use crate::port::testing::FlatBackend;

#[test]
fn map_entries_are_allocated_and_freed() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    MAP_ENTRY_COUNT.set(&mut ctx, 25);
    alloc_map_entries(&mut ctx);
    assert_ne!(MAP_ENTRIES_PTR.get(&ctx), 0);
    assert_eq!(ALLOC_TOTAL.get(&ctx), 100);
    free_map_entries(&mut ctx);
    // The pointer stays.
    assert_ne!(MAP_ENTRIES_PTR.get(&ctx), 0);
}

#[test]
fn blocks_are_freed_and_cleared() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let p = memory::alloc_locked(&mut ctx, 16);
    BLOCK_A.set(&mut ctx, p);
    release_blocks(&mut ctx);
    assert_eq!((BLOCK_A.get(&ctx), BLOCK_B.get(&ctx)), (0, 0));
    let q = memory::alloc_locked(&mut ctx, 16);
    BLOCK_B.set(&mut ctx, q);
    release_blocks(&mut ctx);
    assert_eq!(BLOCK_B.get(&ctx), 0);
}

#[test]
fn a_table_frees_its_records_and_their_blocks() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // Null does nothing.
    free_table(&mut ctx, 0);
    let table = memory::alloc_locked(&mut ctx, 8);
    let ptrs = memory::alloc_locked(&mut ctx, 12);
    ctx.wr16(table, 3);
    ctx.wr32(table + 4, ptrs);
    // Record 0 with a block, record 1 without, record 2 null.
    let rec0 = memory::alloc_locked(&mut ctx, 16);
    let block = memory::alloc_locked(&mut ctx, 16);
    ctx.wr32(rec0 + 8, block);
    let rec1 = memory::alloc_locked(&mut ctx, 16);
    ctx.wr32(ptrs, rec0);
    ctx.wr32(ptrs + 4, rec1);
    free_table(&mut ctx, table);
    assert_eq!(ctx.rd16(table), 0);
}

#[test]
fn blocks_are_allocated_and_mission_objects_restored_and_freed() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_blocks(&mut ctx, 0x100);
    assert_ne!((BLOCK_A.get(&ctx), BLOCK_B.get(&ctx)), (0, 0));
    restore_map_objects(&mut ctx, 3);
    free_mission_stub(&mut ctx);
    free_mission(&mut ctx);
    assert_eq!((BLOCK_A.get(&ctx), BLOCK_B.get(&ctx)), (0, 0));
}

#[test]
fn pair_copy_stops_on_either_terminator() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let (src, dst) = (0x60_0000, 0x60_1000);
    ctx.wr_bytes(src, b"ab\0");
    assert_eq!(copy_pairs(&mut ctx, dst, src), src + 2);
    assert_eq!(ctx.host_cstr(dst), "ab");
    ctx.wr_bytes(src, b"xyz\0");
    ctx.wr_bytes(dst, b"\0");
    assert_eq!(append_pairs(&mut ctx, dst, src), src + 4);
    assert_eq!(ctx.host_cstr(dst), "xyz");
}

#[test]
fn init_game_builds_the_paths_and_starts_on_screen_one() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let r = init_game(&mut ctx, 0x100);
    assert_eq!(r & 0xff, 1);
    assert_eq!(crate::layout::SCREEN_ID.get(&ctx), 1);
    assert_ne!(BLOCK_A.get(&ctx), 0);
}
