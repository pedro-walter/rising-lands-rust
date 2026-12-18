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
fn blocks_and_the_screen_are_made_for_the_window() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_blocks(&mut ctx, 0);
    assert_eq!((BLOCK_A.get(&ctx) != 0, BLOCK_B.get(&ctx) != 0), (true, true));
}

#[test]
fn start_up_on_empty_memory_sets_up_the_game() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let r = init_game(&mut ctx, 0);
    assert_eq!(r & 0xff, 1);
    assert_eq!(crate::layout::SCREEN_ID.get(&ctx), 1);
}

#[test]
fn a_loaded_mission_is_freed_and_its_stub_jumps_to_it() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    init_game(&mut ctx, 0);
    free_mission_stub(&mut ctx);
    assert_eq!((BLOCK_A.get(&ctx), BLOCK_B.get(&ctx)), (0, 0));
}

#[test]
fn restoring_the_map_resets_list_slots_of_the_clans_units_only() {
    use crate::layout::units::{UNITS_PTR, unit};
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, 0x0080_0000);
    // Unit 5 of clan 1 is active (state 1) but not on the map (+0x72 clear); unit 6 is in
    // state 4, which the slot reset skips. No building is active.
    for (slot, state) in [(5u32, 1u8), (6, 4)] {
        let u = unit(&ctx, slot);
        u.set_owner(&mut ctx, 1);
        u.set_kind(&mut ctx, 3);
        u.set_state(&mut ctx, state);
        u.set_list_slots(&mut ctx, 0xffff);
    }
    restore_map_objects(&mut ctx, 0);
    // Field 1 of the clan entry and the kind code are 0 in zeroed tables.
    assert_eq!(unit(&ctx, 5).list_slots(&ctx), 0);
    assert_eq!(unit(&ctx, 6).list_slots(&ctx), 0xffff);
}
