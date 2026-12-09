use super::unit_step::step;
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
fn an_empty_slot_is_left_alone() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(2);
    ctx.wr8(u + 1, 0x10);
    ctx.wr8(u + 0xa9, 4);
    ctx.wr16(u + 0x102, 7);
    step(&mut ctx, 2, 0, 0);
    assert_eq!((ctx.rd8(u + 2), ctx.rd8(u + 0xa9), ctx.rd16(u + 0x102)), (0, 4, 7));
}

#[test]
fn a_turned_unit_goes_idle_and_drops_the_selection() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    ctx.wr8(u + 1, 0x14);
    ctx.wr8(u + 2, 3);
    ctx.wr32(u + 0x104, 0xffff_ffff);
    ctx.wr8(u + 0x90, 5);
    ctx.wr8(u + 0x91, 5);
    SELECTED_UNIT.set(&mut ctx, 1);
    step(&mut ctx, 1, 0, 0);
    assert_eq!(ctx.rd8(u + 2), 7);
    assert_eq!(SELECTED_UNIT.get(&ctx), 0xffff);
    // RECHARGE is 0 here, so +0x102 stays put.
    assert_eq!(ctx.rd16(u + 0x102), 0);
}
