use super::*;
use crate::layout::TICK_COUNTER;
use crate::port::testing::FlatBackend;
use rl_mem::Mem;

const TABLE: u32 = 0x40_8000;

#[test]
fn a_walk_reaches_the_centre_of_its_target_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    PROJECTILES_PTR.set(&mut ctx, TABLE);
    let r = record(&ctx, 1);
    // From (0x10, 0x10) to tile (3, 1): the centre is (0x70, 0x30), 0x60 right and 0x20 down.
    r.set_x(&mut ctx, 0x10);
    r.set_y(&mut ctx, 0x10);
    r.set_target(&mut ctx, 0x0103);
    r.set_has_speed(&mut ctx, 1);
    start_walk(&mut ctx, r.addr);
    assert_eq!((r.steps(&ctx), r.error(&ctx), r.speed(&ctx)), (0x60, 0x40u16.wrapping_sub(0x60), 0x3200 / 0x60));
    assert_eq!(r.pos(&ctx), 0x10 * 0x2000 + 0x10);
    for _ in 0..0x60 {
        step_walk(&mut ctx, r.addr);
    }
    assert_eq!((r.x(&ctx), r.y(&ctx), r.steps(&ctx)), (0x70, 0x30, 0));
    step_walk(&mut ctx, r.addr);
    assert_eq!(r.steps(&ctx), 0, "a finished walk stays put");
    assert_eq!(tile_of(&mut ctx, 1), 0x0103);
}

#[test]
fn walks_go_up_and_left_and_a_zero_walk_has_the_default_speed() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    PROJECTILES_PTR.set(&mut ctx, TABLE);
    let r = record(&ctx, 0);
    r.set_x(&mut ctx, 0x90);
    r.set_y(&mut ctx, 0x70);
    r.set_target(&mut ctx, 0x0101);
    start_walk(&mut ctx, r.addr);
    assert_eq!(r.steps(&ctx), 0x60);
    for _ in 0..0x60 {
        step_walk(&mut ctx, r.addr);
    }
    assert_eq!((r.x(&ctx), r.y(&ctx)), (0x30, 0x30));
    r.set_has_speed(&mut ctx, 1);
    r.set_dword_24(&mut ctx, 9);
    start_walk(&mut ctx, r.addr);
    // Already on the centre of the tile: nothing to walk, the default speed.
    assert_eq!((r.steps(&ctx), r.speed(&ctx), r.dword_24(&ctx)), (0, 0x3200, 0));
}

#[test]
fn the_frame_counter_steps_by_kind() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    PROJECTILES_PTR.set(&mut ctx, TABLE);
    TICK_COUNTER.set(&mut ctx, 0x1_0003);
    let r = record(&ctx, 0);
    // (kind, frame before, frame after)
    for (kind, before, after) in [
        (0, 5, 5),
        (3, 3, 2),
        (7, 9, 10),
        (10, 9, 9),
        (15, 0xff, 0),
        (17, 6, 1),
        (20, 6, 1),
        (30, 11, 12),
        (30, 12, 13),
        (30, 0x13, 12),
        (33, 1, 2),
        (40, 1, 1),
    ] {
        r.set_kind(&mut ctx, kind);
        r.set_frame(&mut ctx, before);
        step_frame(&mut ctx, 0);
        assert_eq!(r.frame(&ctx), after, "kind {kind}");
    }
    for i in 0..PROJECTILE_COUNT {
        record(&ctx, i).set_active(&mut ctx, 1);
    }
    clear_active(&mut ctx);
    assert_eq!(ctx.rd8(TABLE + 99 * 0x38 + 2), 0);
}
