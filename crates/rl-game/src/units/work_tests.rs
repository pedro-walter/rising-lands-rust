use super::work::step;
use crate::layout::units::{SELECTED_UNIT, UNITS_PTR};
use crate::port::Mem;
use crate::port::testing::FlatBackend;

const TABLE: u32 = 0x0064_0000;

fn r(slot: u32) -> u32 {
    TABLE + slot * 0x114
}

fn setup(b: &mut FlatBackend) {
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, TABLE);
    SELECTED_UNIT.set(&mut ctx, 0xffff);
}

#[test]
fn other_types_are_left_alone() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(2);
    ctx.wr8(u + 1, 8);
    ctx.wr8(u + 0x89, 1);
    ctx.wr8(u + 0x8b, 3);
    step(&mut ctx, 0xabcd_0002);
    assert_eq!((ctx.rd8(u + 0x89), ctx.rd8(u + 0x8b)), (1, 3));
}

#[test]
fn unloading_waits_for_the_counter() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    ctx.wr8(u + 1, 5);
    ctx.wr8(u + 0x89, 3);
    ctx.wr8(u + 0x8b, 3);
    step(&mut ctx, 1);
    assert_eq!((ctx.rd8(u + 0x89), ctx.rd8(u + 0x8b)), (3, 2));
    // Type 7 in an unknown mode does not even count down.
    ctx.wr8(u + 1, 7);
    ctx.wr8(u + 0x89, 4);
    step(&mut ctx, 1);
    assert_eq!(ctx.rd8(u + 0x8b), 2);
}

#[test]
fn a_carrier_far_from_its_tile_heads_for_it() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(3);
    ctx.wr8(u + 1, 5);
    ctx.wr8(u + 0x89, 2);
    ctx.wr8(u + 0x82, 1);
    ctx.wr16(u + 8, 0x0505);
    ctx.wr16(u + 0x7e, 0x0505);
    ctx.wr16(u + 0x80, 0x0a0a);
    ctx.wr8(u + 0x88, 9);
    SELECTED_UNIT.set(&mut ctx, 3);
    step(&mut ctx, 3);
    assert_eq!((ctx.rd16(u + 0x7e), ctx.rd8(u + 0x88)), (0x0a0a, 0));
    assert_eq!(SELECTED_UNIT.get(&ctx), 0xffff);
    assert_eq!(ctx.rd8(u + 0x89), 2);
}
