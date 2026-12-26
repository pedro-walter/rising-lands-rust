use super::fx::*;
use super::small::*;
use crate::groups::List;
use crate::layout::sprites::*;
use crate::port::Mem;
use crate::port::testing::FlatBackend;

#[test]
fn flags_counters_and_logs() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    BYTE_4E1B0E.set(&mut ctx, 9);
    assert_eq!(byte_4e1b0e(&mut ctx), 9);
    crate::layout::objectives::VICTORY_FLAG.set(&mut ctx, 1);
    assert_eq!(victory_flag(&mut ctx), 1);
    bump_counter(&mut ctx);
    bump_counter(&mut ctx);
    assert_eq!(COUNTER_496D40.get(&ctx), 2);
    log_append(&mut ctx, 1, 2, 3);
    log_append(&mut ctx, 4, 5, 6);
    assert_eq!(LOG_COUNT.get(&ctx), 2);
    assert_eq!((ctx.rd8(LOG_ENTRIES + 3), ctx.rd8(LOG_ENTRIES + 5)), (4, 6));
}

#[test]
fn default_table_is_reset_and_flagged() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    reset_default_table(&mut ctx);
    assert_eq!(DEFAULT_TABLE_DIRTY.get(&ctx), 1);
    assert_eq!((ctx.rd16(DEFAULT_TABLE + 54), ctx.rd16(DEFAULT_TABLE + 56)), (0x29b1, 1));
    DEFAULT_TABLE_DIRTY.set(&mut ctx, 0);
    reset_default_table(&mut ctx);
    assert_eq!(DEFAULT_TABLE_DIRTY.get(&ctx), 0);
}

#[test]
fn records_are_filled_through_the_pointer_table() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr32(RECORD_PTRS + 3 * 4, 0x60_0000);
    set_record(&mut ctx, 3, 1, 2, 3, 4, 5);
    let w: Vec<u16> = (0..5).map(|i| ctx.rd16(0x60_0000 + i * 2)).collect();
    assert_eq!(w, [1, 2, 3, 4, 5]);
}

#[test]
fn scroll_offset_moves_within_limits() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr16(0x60_0000, 10);
    ctx.wr16(0x60_0004, 2);
    scroll_offset(&mut ctx, List::from_address(0x60_0000), 1);
    assert_eq!(ctx.rd16(0x60_0004), 3);
    scroll_offset(&mut ctx, List::from_address(0x60_0000), 0xffff);
    assert_eq!(ctx.rd16(0x60_0004), 2);
    ctx.wr16(0x60_0004, 0);
    scroll_offset(&mut ctx, List::from_address(0x60_0000), 0xffff);
    assert_eq!(ctx.rd16(0x60_0004), 0);
    ctx.wr16(0x60_0004, 6);
    scroll_offset(&mut ctx, List::from_address(0x60_0000), 1);
    assert_eq!(ctx.rd16(0x60_0004), 6);
}

#[test]
fn buttons_are_found_by_position() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr16(VIEW_LIMITS, 0x280);
    assert_eq!(button_at(&mut ctx, 0x20, 0x1a4), 0);
    assert_eq!(button_at(&mut ctx, 0x1f + 0x3c * 3 + 5, 0x1a4 + 0x32), 3);
    assert_eq!(button_at(&mut ctx, 0x20, 0x1a4 + 0x33), 0xffff);
    assert_eq!(button_at(&mut ctx, 0x10, 0x1a4 + 0x34), 8);
    assert_eq!(button_at(&mut ctx, 0x120, 0x1a4), 9);
    assert_eq!(button_at(&mut ctx, 0x200, 0x1a4), 0xffff);
    ctx.wr16(VIEW_LIMITS, 0x320);
    assert_eq!(button_at(&mut ctx, 0x20, 0x224), 0);
    assert_eq!(button_at(&mut ctx, 0x20, 0x1a4), 0xffff);
}

#[test]
fn points_start_in_range_and_drift() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.state_mut().rng.seed = 12345;
    init_points(&mut ctx);
    for i in 0..POINT_COUNT {
        let e = POINTS + i * 6;
        assert!(ctx.rd16(e) < 0x1fe && ctx.rd16(e + 2) < 0x1be && ctx.rd8(e + 4) < 4);
    }
    // Mode 1, A = 0: only y moves and the phase steps.
    let before: Vec<(u16, u16, u8)> = (0..POINT_COUNT)
        .map(|i| (ctx.rd16(POINTS + i * 6), ctx.rd16(POINTS + i * 6 + 2), ctx.rd8(POINTS + i * 6 + 4)))
        .collect();
    ctx.wr8(POINT_DRIFT, 1);
    drift_points(&mut ctx);
    for (i, (x, y, p)) in before.iter().enumerate() {
        let e = POINTS + i as u32 * 6;
        assert_eq!(ctx.rd16(e), *x);
        assert_eq!(ctx.rd16(e + 2), (*y + 0x14) % 0x1be);
        assert_eq!(ctx.rd8(e + 4), (*p + 1) % 4);
    }
    // Mode 1, A > 0 and A < 0 move x by 0x14 / (5 - strength) (strength 1 here: 5).
    ctx.wr16(POINT_DRIFT + 2, 0x0001);
    let x0 = ctx.rd16(POINTS);
    drift_points(&mut ctx);
    assert_eq!(ctx.rd16(POINTS) as i32, (x0 as i32 + 5 + 0x1fe) % 0x1fe);
    ctx.wr16(POINT_DRIFT + 2, 0xffff);
    let x0 = ctx.rd16(POINTS);
    drift_points(&mut ctx);
    assert_eq!(ctx.rd16(POINTS) as i32, (x0 as i32 - 0x14 / (5 - 1) + 0x1fe) % 0x1fe);
    // Mode 2: shifted by the drift words and the view scroll; mode 0: nothing.
    ctx.wr8(POINT_DRIFT, 2);
    ctx.wr16(POINT_DRIFT + 2, 3);
    ctx.wr16(POINT_DRIFT + 4, 7);
    ctx.wr16(POINTS, 100);
    ctx.wr16(POINTS + 2, 50);
    drift_points(&mut ctx);
    assert_eq!((ctx.rd16(POINTS), ctx.rd16(POINTS + 2)), ((3 + 100 + 0x11ee) as u16 % 0x1fe, 57));
    ctx.wr8(POINT_DRIFT, 0);
    let snapshot = ctx.rd16(POINTS + 6);
    drift_points(&mut ctx);
    assert_eq!(ctx.rd16(POINTS + 6), snapshot);
}

#[test]
fn the_palette_runs_rotate_down_and_are_set() {
    use crate::layout::misc::PALETTE_ARG;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let pal = 0x60_0000;
    PALETTE_ARG.set(&mut ctx, pal);
    for i in 0..30u32 {
        ctx.wr8(pal + i, i as u8);
    }
    // Colours 1 to 3 rotate; a run from 6 to 5 leaves colour 6 where it is.
    log_append(&mut ctx, 1, 3, 0);
    log_append(&mut ctx, 6, 5, 0);
    rotate_palette(&mut ctx);
    let colour = |ctx: &crate::port::Ctx, i: u32| [0, 1, 2].map(|k| ctx.rd8(pal + i * 3 + k));
    assert_eq!(
        [0, 1, 2, 3, 4, 6].map(|i| colour(&ctx, i)),
        [[0, 1, 2], [6, 7, 8], [9, 10, 11], [3, 4, 5], [12, 13, 14], [18, 19, 20]]
    );
    // The palette was set: the first time makes the DirectDraw palette.
    assert_ne!(crate::layout::video::DD_FIRST.get(&ctx), 0);
}
