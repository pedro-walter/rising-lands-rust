//! Tests for the `misc` ports that no captured scenario calls (the others are difftested).

use super::*;
use crate::layout::TICK_COUNTER;
use crate::port::testing::FlatBackend;

#[test]
fn selection_byte_round_trips() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_selection(&mut ctx, 0x42);
    assert_eq!(selection(&mut ctx), 0x42);
}

#[test]
fn count_step_counts_repeats_up_to_the_limit() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    STEP_LIMIT.set(&mut ctx, 3);
    count_step(&mut ctx, 100, 1, 7);
    assert_eq!((STEP_COUNT.get(&ctx), STEP_KEY.get(&ctx), STEP_VALUE.get(&ctx)), (1, 100, 7));
    for want in [2, 3, 3] {
        count_step(&mut ctx, 100, 1, 8);
        assert_eq!(STEP_COUNT.get(&ctx), want);
    }
    count_step(&mut ctx, 101, 0, 9);
    assert_eq!((STEP_COUNT.get(&ctx), STEP_KEY.get(&ctx), STEP_VALUE.get(&ctx)), (3, 101, 9));
}

#[test]
fn the_periodic_flag_is_set_on_multiples_of_the_divisor() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    TIMER_DIVISOR.set(&mut ctx, 5);
    for (tick, want) in [(4, 0), (6, 0), (10, 1), (0, 1)] {
        PERIODIC_FLAG.set(&mut ctx, 0);
        TICK_COUNTER.set(&mut ctx, tick);
        periodic_tick(&mut ctx);
        assert_eq!(PERIODIC_FLAG.get(&ctx), want, "tick {tick}");
    }
}

#[test]
fn the_word_at_4e2f6c_is_read() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    WORD_4E2F6C.set(&mut ctx, 0xbeef);
    assert_eq!(word_4e2f6c(&mut ctx), 0xbeef);
}

#[test]
fn the_grid_is_saved_and_loaded_row_by_row() {
    use crate::ai::saveload_tests::{bytes_at, play, record};
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for i in 0..40 {
        ctx.wr8(GRID_8X5 + i, i as u8 + 1);
    }
    let bytes = record(&mut ctx, grid_save);
    // The width, then per clan its row of the first set and of the second.
    assert_eq!(bytes[..2], [5, 0]);
    assert_eq!(bytes[2..12], [1, 2, 3, 4, 5, 21, 22, 23, 24, 25]);
    assert_eq!((bytes.len(), bytes[12], bytes[41]), (42, 6, 40));
    for i in 0..40 {
        ctx.wr8(GRID_8X5 + i, 0);
    }
    play(&mut ctx, &bytes, grid_load);
    assert_eq!(bytes_at(&ctx, GRID_8X5, 40), (1..=40).collect::<Vec<u8>>());
}

#[test]
fn the_type_4_groups_follow_the_grid_rows() {
    use crate::layout::units::GROUP_TABLE;
    const ROWS: u32 = 0x60_0000;
    const RECORDS: u32 = 0x61_0000;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    GROUP_TABLE.set(&mut ctx, ROWS);
    for clan in 0..4u32 {
        ctx.wr32(ROWS + clan * 4, RECORDS + clan * 0x1000);
    }
    // Cells 1 and 3 of clan 1, cell 0 of clan 2.
    for cell in [5 + 1, 5 + 3, 10] {
        ctx.wr8(GRID_8X5 + cell, 1);
    }
    // (entries, slots, values, kinds) of the record of unit type 4.
    let record = |ctx: &Ctx, clan: u32| {
        let r = RECORDS + clan * 0x1000 + 4 * 0x68;
        let n = ctx.rd16(r) as u32;
        let entries: Vec<_> = (0..n).map(|i| (ctx.rd8(r + 0x42 + i), ctx.rd16(r + 6 + i * 2))).collect();
        (ctx.rd16(r + 2), entries)
    };
    groups_from_grid(&mut ctx, 1);
    assert_eq!(record(&ctx, 1), (5, vec![(4, 1), (4, 3)]));
    assert_eq!(record(&ctx, 2), (0, vec![]));
    groups_from_grid_all(&mut ctx);
    assert_eq!(record(&ctx, 2), (5, vec![(4, 0)]));
    assert_eq!(record(&ctx, 1), (5, vec![(4, 1), (4, 3)]), "rebuilt, not appended");
    assert_eq!(record(&ctx, 0), (5, vec![]));
}
