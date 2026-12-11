//! Unit tests for the script's resource steps ([`super::resource_steps`]).

use super::resource_steps::*;
use super::steps::{CLAN, NO, YES};
use crate::layout::map::{Footprint, TILE_CLASS_PTR};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const ARGS: u32 = 0x60_0000;
const CLASSES: u32 = 0x40_0000;
const SLOTS: u32 = 0x51bcf0;

fn step(ctx: &mut Ctx, f: impl Fn(&mut Ctx, u32) -> u32, a: [u32; 2], clan: u32) -> u32 {
    ctx.wr32(ARGS, a[0]);
    ctx.wr32(ARGS + 4, a[1]);
    ctx.wr32(ARGS + CLAN, clan);
    f(ctx, ARGS)
}

#[test]
fn claim_release_and_limit() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    ctx.wr32(SLOTS, 2);
    // Free slots hold -1.
    for clan in 0..4u32 {
        for i in 0..2u32 {
            ctx.wr32(0x51ba6c + clan * 0xa8 + 0x24 + 8 * i, NO);
            ctx.wr32(0x51ba6c + clan * 0xa8 + 0x28 + 8 * i, NO);
        }
    }
    assert_eq!(step(ctx, field_limit_reached, [0, 0], 1), NO);
    assert_eq!(step(ctx, claim_field, [0x1234, 7], 1), YES);
    assert_eq!(step(ctx, claim_field, [0x1234, 8], 1), YES, "a field already held is left alone");
    assert_eq!(field_of_squad(ctx, 1, 7), 0x1234);
    assert_eq!(field_of_squad(ctx, 1, 8), NO);
    assert_eq!(field_is_worked(ctx, 1, 0x1234) & 0xff, 1);
    assert_eq!(field_is_worked(ctx, 2, 0x1234) & 0xff, 0);
    assert_eq!(step(ctx, field_of_squad_step, [7, 0], 1), 0x1234);
    assert_eq!(step(ctx, field_of_squad_step, [9, 0], 1), NO);
    assert_eq!(step(ctx, claim_field, [0x1235, 9], 1), YES);
    assert_eq!(step(ctx, field_limit_reached, [0, 0], 1), YES);
    assert_eq!(step(ctx, claim_field, [0x1236, 10], 1), YES, "no free slot: nothing happens");
    assert_eq!(field_is_worked(ctx, 1, 0x1236) & 0xff, 0);
    assert_eq!(step(ctx, release_field, [0x1234, 0], 1), YES);
    assert_eq!(step(ctx, field_limit_reached, [0, 0], 1), NO);
    assert_eq!(field_of_squad(ctx, 1, 7), NO);
    // A field of 0xffff is "none" to the step.
    step(ctx, claim_field, [0xffff, 11], 1);
    assert_eq!(step(ctx, field_of_squad_step, [11, 0], 1), NO);
}

#[test]
fn mine_claim_and_workers() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    assert_eq!(step(ctx, claim_mine, [0x5fb7, 7], 2), YES);
    assert_eq!(step(ctx, mine_of_squad, [7, 0], 2), 0x5fb7);
    assert_eq!(step(ctx, mine_of_squad, [8, 0], 2), NO);
    assert_eq!(step(ctx, mine_of_squad, [7, 0], 1), NO);
    assert_eq!(step(ctx, worker_production, [0, 0], 1), NO);
    assert_eq!(step(ctx, worker_production_on, [0, 0], 1), YES);
    assert_eq!(step(ctx, worker_production, [0, 0], 1), YES);
    assert_eq!(step(ctx, worker_production, [0, 0], 2), NO);
    assert_eq!(step(ctx, worker_production_off, [0, 0], 1), YES);
    assert_eq!(step(ctx, worker_production, [0, 0], 1), NO);
}

#[test]
fn field_values_and_footprints() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    TILE_CLASS_PTR.set(ctx, CLASSES);
    // Class 0x1d (worth 1) at (10, 10), 0x34 (worth 0x18) at (11, 10), 0x35 and 0x1c count for nothing.
    for (x, y, c) in [(10u32, 10u32, 0x1du8), (11, 10, 0x34), (12, 10, 0x35), (9, 10, 0x1c), (0, 0, 0x1e)] {
        ctx.wr8(CLASSES + (y << 8) + x, c);
    }
    assert_eq!(field_value_around(ctx, 10 + (10 << 8), 1, 0), 1 + 0x18);
    assert_eq!(field_value_around(ctx, 10 + (10 << 8), 0, 0), 1);
    assert_eq!(field_value_around(ctx, 10 + (10 << 8), 2, 1), 1 + 0x18);
    // The map's corner is clipped.
    assert_eq!(field_value_around(ctx, 0, 2, 2), 2);
    Footprint::at(3).set_anchor(ctx, 0x2010);
    assert_eq!(mine_at_tile(ctx, 0x2110), 3);
    assert_eq!(mine_at_tile(ctx, 0x2111), 3);
    assert_eq!(mine_at_tile(ctx, 0x2010), 0xffff);
    assert_eq!(mine_at_tile(ctx, 0x2011), 0xffff);
    assert_eq!(mine_at_tile(ctx, 0), 0xffff);
}
