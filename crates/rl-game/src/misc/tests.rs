//! Tests for the `misc` ports that no captured scenario calls (the others are difftested).

use super::*;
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
