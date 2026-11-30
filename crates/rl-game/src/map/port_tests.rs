use super::*;
use crate::port::testing::FlatBackend;

#[test]
fn pan_steps_move_only_while_the_view_fits() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    MAP_WIDTH.set(&mut ctx, 10);
    MAP_HEIGHT.set(&mut ctx, 10);
    VIEW_W.set(&mut ctx, 4);
    VIEW_H.set(&mut ctx, 3);
    let (px, py) = (0x60_0000u32, 0x60_0002u32);
    ctx.wr16(px, 5);
    ctx.wr16(py, 0);
    pan_steps(&mut ctx, px, py, 4, 3);
    assert_eq!(ctx.rd16(px), 6, "5 + 4 < 10 moves, then 6 + 4 is not below 10");
    ctx.wr16(py, 2);
    pan_steps(&mut ctx, px, py, 7, 1);
    assert_eq!((ctx.rd16(px), ctx.rd16(py)), (5, 3), "mode 7 decrements x and increments y (2 + 3 < 10)");
    pan_steps(&mut ctx, px, py, 0, 1);
    assert_eq!((ctx.rd16(px), ctx.rd16(py)), (5, 3), "mode 0 is out of range (mode - 1 > 7): nothing");
}

#[test]
fn footprint_matches_anchor_and_its_right_down_and_diagonal_tiles() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    Footprint::at(0).set_anchor(&mut ctx, 0x0203);
    Footprint::at(0).set_value(&mut ctx, 5);
    assert_eq!(find_footprint(&mut ctx, 0x0203), 0);
    assert_eq!(find_footprint(&mut ctx, 0x0204), 0);
    assert_eq!(find_footprint(&mut ctx, 0x0303), 0);
    assert_eq!(find_footprint(&mut ctx, 0x0304), 0);
    assert_eq!(find_footprint(&mut ctx, 0x0205), 0xffff);
    assert_eq!(footprint_value(&mut ctx, 0), 5);
}

#[test]
fn tile_class_and_aux_follow_the_claim() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    TILE_CLASS_PTR.set(&mut ctx, 0x60_1000);
    TILE_AUX_PTR.set(&mut ctx, 0x60_2000);
    claim_tile(&mut ctx, 0x0102, 0x43);
    assert_eq!(ctx.rd8(0x60_1102), 0x43);
    // The result keeps the upper half of the aux pointer (0x602000 here).
    assert_eq!(aux_for_class(&mut ctx, 0x0102), 0x60_0000, "a claim clears the aux byte");
    set_class_and_aux(&mut ctx, 7, 0x0102);
    assert_eq!(ctx.rd8(0x60_1102), 0x46);
    assert_eq!(ctx.rd8(0x60_2102), 7, "the aux byte is written");
    assert_eq!(aux_for_class(&mut ctx, 0x0102), 0, "class 0x46 is outside 0x42..0x44");
    claim_tile(&mut ctx, 0x0102, 0x01);
    assert_eq!(ctx.rd8(0x60_1102), 0x46, "a classed tile keeps its class");
}

#[test]
fn resetting_the_planes_clears_and_fills_each_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let base = 0x60_0000u32;
    TILE_CLASS_PTR.set(&mut ctx, base);
    TILE_AUX_PTR.set(&mut ctx, base + 0x1_0000);
    TILE_FLAGS_PTR.set(&mut ctx, base + 0x2_0000);
    for k in 0..12 {
        PLANE_PTRS.set(&mut ctx, k, base + 0x3_0000 + k * 0x1_0000);
    }
    for tile in [0u32, 0x1234, 0xffff] {
        ctx.wr8(base + tile, 9);
        ctx.wr8(base + 0x2_0000 + tile, 9);
        ctx.wr8(base + 0x3_0000 + 8 * 0x1_0000 + tile, 9);
        ctx.wr8(base + 0x3_0000 + tile, 0);
    }
    ctx.wr16(Footprint::at(3).addr, 0x777);
    reset_planes(&mut ctx);
    for tile in [0u32, 0x1234, 0xffff] {
        assert_eq!(ctx.rd8(base + tile), 0);
        assert_eq!(ctx.rd8(base + 0x2_0000 + tile), 0);
        assert_eq!(ctx.rd8(base + 0x3_0000 + 8 * 0x1_0000 + tile), 0);
        assert_eq!(ctx.rd8(base + 0x3_0000 + tile), 0x1f);
        assert_eq!(ctx.rd8(base + 0x3_0000 + 5 * 0x1_0000 + tile), 0x1f);
        assert!(ctx.rd8(base + 0x1_0000 + tile) < 4);
    }
    assert_eq!(Footprint::at(3).anchor(&ctx), 0);
}
