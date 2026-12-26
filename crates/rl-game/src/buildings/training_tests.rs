use super::area::{free_tile_near_corner, pick_clear_tile};
use super::corner_tile;
use super::test_world::*;
use super::training::{feed_group_units, send_group_unit, train_step};
use crate::groups::List;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, BuildingType, EXTENT_ADJUST, PAID_WORDS, UNAFFORDED_A, UNAFFORDED_B};
use crate::layout::economy::Storage;
use crate::layout::units::{Unit, UnitStats, unit};
use crate::port::Ctx;

const AT: u16 = 0x2020;
/// The type of the unit in training, and its most health.
const HEALTH: u16 = 50;

#[test]
fn a_building_sends_out_its_first_unit_to_the_tile_it_picked() {
    for kind in [1, 5] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = house(&mut ctx, 1, HUMAN, kind, AT);
        let u = member(&mut ctx, h, 3, 0, AT);
        u.set_full_rations(&mut ctx, 9);
        member(&mut ctx, h, 4, 0, AT);
        let (corner, to) = if kind == 5 {
            pick_clear_tile(&mut ctx, 1);
            // The corner of a type 5 is a stale word of the frame, 0 here.
            (0, h.field_7c(&ctx))
        } else {
            let corner = corner_tile(&mut ctx, 1, 1, 0) as u16;
            (corner, free_tile_near_corner(&mut ctx, 1, 1, 0) as u16)
        };
        h.set_field_7c(&mut ctx, 0);
        assert_eq!(send_group_unit(&mut ctx, 1, 0), 3);
        assert_eq!(h.field_7c(&ctx), to);
        assert_eq!((u.tile(&ctx), u.goal(&ctx), u.state(&ctx), u.rations(&ctx)), (corner, to, 2, 9));
        assert_eq!(entries(&mut ctx, list(h)), [(1, 4)]);
    }
}

#[test]
fn an_entry_without_a_unit_is_taken_off_and_the_one_after_it_skipped() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 1, AT);
    crate::groups::add(&mut ctx, List::from_address(list(h)), 2, NONE);
    member(&mut ctx, h, 4, 0, AT);
    let u = member(&mut ctx, h, 5, 0, AT);
    // The index goes on although the entries moved down.
    assert_eq!(send_group_unit(&mut ctx, 1, 0), 5);
    assert_eq!(u.state(&ctx), 2);
    assert_eq!(entries(&mut ctx, list(h)), [(1, 4)]);
}

#[test]
fn c32_the_unit_after_an_empty_entry_is_the_one_sent_out() {
    let mut b = fixed(town());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let h = house(c, 1, HUMAN, 1, AT);
    for _ in 0..2 {
        crate::groups::add(c, List::from_address(list(h)), 2, NONE);
    }
    let u = member(c, h, 4, 0, AT);
    member(c, h, 5, 0, AT);
    assert_eq!(send_group_unit(c, 1, 0), 4);
    assert_eq!(u.state(c), 2);
    assert_eq!(entries(c, list(h)), [(1, 5)]);
    // Empty entries only: they go, and nobody is sent.
    let h = house(c, 2, HUMAN, 1, AT);
    crate::groups::add(c, List::from_address(list(h)), 2, NONE);
    assert_eq!(send_group_unit(c, 2, 0), 0xffff);
    assert_eq!(entries(c, list(h)), []);
}

#[test]
fn an_empty_building_sends_nobody() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, 1, AT);
    assert_eq!(send_group_unit(&mut ctx, 1, 0), 0xffff);
}

/// A building with a unit of type `kind` whose health is `health` out of 100.
fn healing(ctx: &mut Ctx, kind: u8, health: u16) -> (Building, Unit) {
    UnitStats::at(kind as u32).set_max_health(ctx, 100);
    UnitStats::at(kind as u32).set_cost_potato(ctx, 200);
    let h = house(ctx, 1, HUMAN, 0x13, AT);
    let u = member(ctx, h, 3, kind, AT);
    u.set_health(ctx, health);
    stock_up(ctx, HUMAN, 10, 0, 0);
    TICK_COUNTER.set(ctx, 150);
    (h, u)
}

#[test]
fn a_hurt_unit_heals_one_for_one_food_every_75_ticks() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, u) = healing(&mut ctx, 0, 50);
    TICK_COUNTER.set(&mut ctx, 151);
    feed_group_units(&mut ctx, 1);
    assert_eq!((u.health(&ctx), stocks(&ctx, HUMAN).0), (50, 10));
    TICK_COUNTER.set(&mut ctx, 150);
    feed_group_units(&mut ctx, 1);
    assert_eq!((u.health(&ctx), stocks(&ctx, HUMAN).0), (51, 9));
    assert_eq!(entries(&mut ctx, list(h)), [(1, 3)], "not yet whole");
}

#[test]
fn a_unit_that_is_whole_again_leaves() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, u) = healing(&mut ctx, 0, 99);
    UNAFFORDED_B.set(&mut ctx, 0, 0);
    feed_group_units(&mut ctx, 1);
    assert_eq!((u.health(&ctx), u.state(&ctx)), (100, 2));
    assert_eq!(u.goal(&ctx), h.field_7c(&ctx));
    assert_eq!(entries(&mut ctx, list(h)), []);
}

#[test]
fn a_unit_leaves_when_the_clan_cannot_feed_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, u) = healing(&mut ctx, 0, 50);
    stock_up(&mut ctx, HUMAN, 0, 0, 0);
    feed_group_units(&mut ctx, 1);
    assert_eq!(u.state(&ctx), 2);
    assert_eq!(entries(&mut ctx, list(h)), []);
    assert_eq!(UNAFFORDED_B.get(&ctx, 0), 0, "cleared once it is out");
}

#[test]
fn the_unit_after_one_that_leaves_waits_for_the_next_turn() {
    for is_fixed in [false, true] {
        let mut b = if is_fixed { fixed(town()) } else { town() };
        let mut ctx = b.ctx();
        let (h, _) = healing(&mut ctx, 0, 99);
        let [second, third] = [4, 5].map(|slot| {
            let u = member(&mut ctx, h, slot, 0, AT);
            u.set_health(&mut ctx, 50);
            u
        });
        feed_group_units(&mut ctx, 1);
        assert_eq!(entries(&mut ctx, list(h)), [(1, 4), (1, 5)]);
        assert_eq!((second.health(&ctx), third.health(&ctx)), (50, 51), "the second is passed over");
        feed_group_units(&mut ctx, 1);
        assert_eq!((second.health(&ctx), third.health(&ctx)), (51, 52));
    }
}

#[test]
fn whole_units_and_vehicles_are_not_fed() {
    for (kind, health) in [(0, 100), (3, 50), (0xb, 50)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, u) = healing(&mut ctx, kind, health);
        // A second entry that is no unit.
        crate::groups::add(&mut ctx, List::from_address(list(h)), 2, 1);
        feed_group_units(&mut ctx, 1);
        assert_eq!((u.health(&ctx), stocks(&ctx, HUMAN).0), (health, 10), "type {kind:#x}");
        assert_eq!(entries(&mut ctx, list(h)), [(1, 3), (2, 1)]);
    }
}

/// A type 0xe building of extent 5 (less 1) training the unit in slot 1 (of type `tag`), at
/// phase `phase`, with `workers` of type 9 inside.
fn training(ctx: &mut Ctx, tag: u8, phase: u16, workers: u16) -> (Building, Unit) {
    BuildingType::at(0xe).set_extent(ctx, 5);
    UnitStats::at(tag as u32).set_max_health(ctx, HEALTH);
    UnitStats::at(tag as u32).set_cost_potato(ctx, 400);
    let h = house(ctx, 1, HUMAN, 0xe, AT);
    h.set_tag(ctx, tag);
    h.set_field_7e(ctx, phase);
    h.set_target2(ctx, 1);
    h.set_training_active(ctx, 1);
    let u = put(ctx, 1, HUMAN, tag, AT);
    for slot in 0..workers {
        member(ctx, h, 10 + slot, 9, AT);
    }
    stock_up(ctx, HUMAN, 10, 10, 0);
    TICK_COUNTER.set(ctx, 75);
    (h, u)
}

#[test]
fn phase_0_winds_down_to_minus_0x50_once_charged() {
    for tag in [0xb, 0xc, 0xd, 0xe, 0xf] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, _) = training(&mut ctx, tag, 0, 0);
        h.set_level(&mut ctx, 7);
        h.set_level_rising(&mut ctx, 1);
        h.set_field_82(&mut ctx, -0x4ci16 as u16);
        train_step(&mut ctx, 1);
        assert_eq!((h.field_82(&ctx) as i16, h.field_7e(&ctx), h.level_rising(&ctx)), (-0x50, 0, 1), "tag {tag:#x}");
        train_step(&mut ctx, 1);
        assert_eq!((h.field_82(&ctx) as i16, h.field_7e(&ctx), h.level_rising(&ctx)), (-0x50, 1, 0));
    }
}

#[test]
fn phase_0_waits_for_the_charge() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, _) = training(&mut ctx, 0xb, 0, 0);
    for (level, rising) in [(6, 1), (7, 0)] {
        h.set_level(&mut ctx, level);
        h.set_level_rising(&mut ctx, rising);
        train_step(&mut ctx, 1);
        assert_eq!(h.field_82(&ctx), 0);
    }
}

#[test]
fn phase_1_gains_300_plus_the_workers_share_every_75_ticks() {
    for tag in [0xb, 0xc, 0xd, 0xe, 0xf] {
        let mut b = town();
        let mut ctx = b.ctx();
        // 3 workers of 4 (the extent less 1), times 10, cut at the point: 7.
        let (h, u) = training(&mut ctx, tag, 1, 3);
        h.set_training_progress(&mut ctx, 100);
        TICK_COUNTER.set(&mut ctx, 74);
        train_step(&mut ctx, 1);
        assert_eq!(h.training_progress(&ctx), 100);
        TICK_COUNTER.set(&mut ctx, 75);
        train_step(&mut ctx, 1);
        assert_eq!(h.training_progress(&ctx), 100 + 300 + 7, "tag {tag:#x}");
        assert_eq!(u.health(&ctx), 407 / HEALTH);
        assert_eq!(h.field_7e(&ctx), 1);
    }
}

#[test]
fn the_share_of_workers_depends_on_the_building_type() {
    // (building type, workers over the divisor times the scale)
    for (kind, share) in [(0xe, 5), (0x13, 66), (0x12, 40)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, _) = training(&mut ctx, 0xb, 1, 2);
        h.set_kind(&mut ctx, kind);
        h.set_queue(&mut ctx, 1);
        BuildingType::at(kind as u32).set_extent(&mut ctx, 5);
        EXTENT_ADJUST.set(&mut ctx, 2);
        train_step(&mut ctx, 1);
        assert_eq!(h.training_progress(&ctx), 300 + share, "type {kind:#x}");
    }
}

#[test]
fn tag_0xb_pays_food_for_the_progress_and_0xd_does_not() {
    for (tag, food, paid) in [(0xb, 9, 6), (0xd, 10, 0)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, _) = training(&mut ctx, tag, 1, 0);
        h.set_training_progress(&mut ctx, 100);
        train_step(&mut ctx, 1);
        // Half of the 400 potatoes times 400 of progress over 10000: 8.
        assert_eq!(h.training_progress(&ctx), 400);
        assert_eq!((stocks(&ctx, HUMAN).0, PAID_WORDS.get(&ctx, 0)), (food, if paid == 0 { 0 } else { 8 }));
    }
}

#[test]
fn a_reached_target_hands_the_unit_over_with_full_health() {
    // What each tag adds to the word at +0x80.
    for (tag, shift) in [(0xb, 2), (0xc, 0), (0xd, -12i16), (0xe, 0), (0xf, 0)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, u) = training(&mut ctx, tag, 1, 0);
        h.set_training_progress(&mut ctx, HEALTH as u32 * 100);
        h.set_field_80(&mut ctx, 20);
        u.set_byte_da(&mut ctx, 5);
        TICK_COUNTER.set(&mut ctx, 1);
        train_step(&mut ctx, 1);
        assert_eq!((u.health(&ctx), u.facing(&ctx)), (HEALTH, 0xd), "tag {tag:#x}");
        assert_eq!((h.level_rising(&ctx), h.field_7e(&ctx)), (1, 2));
        assert_eq!(h.field_80(&ctx), 20u16.wrapping_add_signed(shift));
    }
}

#[test]
fn a_clan_that_could_not_pay_gets_the_unit_as_it_is() {
    for tag in [0xb, 0xc] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, u) = training(&mut ctx, tag, 1, 0);
        u.set_health(&mut ctx, 3);
        UNAFFORDED_A.set(&mut ctx, 0, 1);
        train_step(&mut ctx, 1);
        assert_eq!((u.health(&ctx), h.field_7e(&ctx), h.training_progress(&ctx)), (3, 2, 0), "tag {tag:#x}");
        assert_eq!(UNAFFORDED_A.get(&ctx, 0), 0);
    }
}

#[test]
fn phase_1_waits_until_the_charge_is_gone() {
    for tag in [0xb, 0xc] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, _) = training(&mut ctx, tag, 1, 0);
        for (level, rising) in [(1, 0), (0, 1)] {
            h.set_level(&mut ctx, level);
            h.set_level_rising(&mut ctx, rising);
            train_step(&mut ctx, 1);
            assert_eq!((h.training_progress(&ctx), h.field_7e(&ctx)), (0, 1), "tag {tag:#x}");
        }
    }
}

#[test]
fn a_type_0xe_unit_pays_two_stone_for_each_of_its_five_steps() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, u) = training(&mut ctx, 0xe, 1, 0);
    h.set_training_progress(&mut ctx, HEALTH as u32 * 100);
    u.set_byte_da(&mut ctx, 4);
    Storage::at(0).set_capacity(&mut ctx, 10);
    TICK_COUNTER.set(&mut ctx, 74);
    train_step(&mut ctx, 1);
    assert_eq!((u.byte_da(&ctx), h.field_7e(&ctx)), (4, 1));
    TICK_COUNTER.set(&mut ctx, 75);
    train_step(&mut ctx, 1);
    assert_eq!((u.byte_da(&ctx), stocks(&ctx, HUMAN)), (5, (10, 8, 0)));
    assert_eq!(Storage::at(0).fill(&ctx), 12, "18 in a store of 10");
    assert_eq!(h.field_7e(&ctx), 1);
    train_step(&mut ctx, 1);
    assert_eq!(h.field_7e(&ctx), 2);
}

#[test]
fn a_type_0xe_unit_that_cannot_pay_is_flagged() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, u) = training(&mut ctx, 0xe, 1, 0);
    h.set_training_progress(&mut ctx, HEALTH as u32 * 100);
    stock_up(&mut ctx, HUMAN, 10, 1, 0);
    train_step(&mut ctx, 1);
    assert_eq!((UNAFFORDED_A.get(&ctx, 0), u.byte_da(&ctx), h.field_7e(&ctx)), (1, 0, 1));
}

/// Phase 2 charged, the word at +0x82 at `w`.
fn handing(ctx: &mut Ctx, tag: u8, w: i16) -> (Building, Unit) {
    let (h, u) = training(ctx, tag, 2, 0);
    h.set_level(ctx, 7);
    h.set_level_rising(ctx, 1);
    h.set_field_82(ctx, w as u16);
    h.set_field_80(ctx, 3);
    (h, u)
}

#[test]
fn phase_2_counts_up_to_the_limit_of_the_tag_then_puts_the_unit_out() {
    for (tag, limit) in [(0xb, -0xa), (0xc, 0), (0xd, -0xc), (0xe, 0), (0xf, 0)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, u) = handing(&mut ctx, tag, limit - 2);
        train_step(&mut ctx, 1);
        assert_eq!((h.field_82(&ctx) as i16, h.tag(&ctx)), (limit + 2, tag), "tag {tag:#x}");
        train_step(&mut ctx, 1);
        assert_eq!(u.tile(&ctx), AT + 0x402);
        assert_eq!((h.tag(&ctx), h.level_rising(&ctx), h.training_active(&ctx), h.state(&ctx)), (0xff, 0, 0, 5));
        assert_eq!((h.field_7e(&ctx), h.field_80(&ctx), h.field_82(&ctx), h.link(&ctx)), (0, 0, 0, NONE));
    }
}

#[test]
fn a_type_0x14_keeps_its_counters_after_the_hand_over() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, _) = handing(&mut ctx, 0xc, 0);
    h.set_kind(&mut ctx, 0x14);
    h.set_state(&mut ctx, 3);
    train_step(&mut ctx, 1);
    assert_eq!((h.field_80(&ctx), h.state(&ctx), h.tag(&ctx)), (3, 3, 0xff));
}

#[test]
fn phase_2_clears_the_unit_tile_while_it_cannot_hand_over() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, u) = handing(&mut ctx, 0xc, -8);
    let tile = AT + 0x402;
    let other = put(&mut ctx, 5, HUMAN, 0, tile);
    crate::units::lifecycle::place_on_map(&mut ctx, 5);
    block(&mut ctx, tile);
    train_step(&mut ctx, 1);
    assert_eq!((h.field_82(&ctx) as i16, u.tile(&ctx)), (-8, AT));
    assert_eq!(other.state(&ctx), 2);
    // Not charged: the same.
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, _) = handing(&mut ctx, 0xc, -8);
    h.set_level(&mut ctx, 6);
    train_step(&mut ctx, 1);
    assert_eq!(h.field_82(&ctx) as i16, -8);
}

#[test]
fn tag_0x10_trains_with_food_then_pays_stone_every_25_ticks() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, u) = training(&mut ctx, 0x10, 0, 0);
    h.set_training_progress(&mut ctx, HEALTH as u32 * 100 - 1);
    TICK_COUNTER.set(&mut ctx, 25);
    train_step(&mut ctx, 1);
    assert_eq!(h.training_progress(&ctx), HEALTH as u32 * 100 - 1);
    TICK_COUNTER.set(&mut ctx, 75);
    train_step(&mut ctx, 1);
    assert_eq!(h.training_progress(&ctx), HEALTH as u32 * 100 + 299);
    assert_eq!(stocks(&ctx, HUMAN).0, 9);
    TICK_COUNTER.set(&mut ctx, 24);
    train_step(&mut ctx, 1);
    assert_eq!((u.byte_da(&ctx), stocks(&ctx, HUMAN).1), (0, 10));
    TICK_COUNTER.set(&mut ctx, 25);
    train_step(&mut ctx, 1);
    assert_eq!((u.byte_da(&ctx), stocks(&ctx, HUMAN).1, h.tag(&ctx)), (1, 8, 0x10));
    stock_up(&mut ctx, HUMAN, 0, 1, 0);
    train_step(&mut ctx, 1);
    assert_eq!((u.byte_da(&ctx), stocks(&ctx, HUMAN).1), (1, 1), "it waits for stone");
    u.set_byte_da(&mut ctx, 5);
    train_step(&mut ctx, 1);
    assert_eq!((h.tag(&ctx), h.training_progress(&ctx), h.training_active(&ctx)), (0xff, 0, 0));
}

#[test]
fn other_tags_and_phases_do_nothing() {
    for (tag, phase) in [(0xa, 0), (0x11, 0), (0xb, 3), (0xc, 3), (0xd, 3)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, u) = training(&mut ctx, tag, phase, 0);
        h.set_level(&mut ctx, 7);
        h.set_level_rising(&mut ctx, 1);
        train_step(&mut ctx, 1);
        assert_eq!((h.field_82(&ctx), h.field_7e(&ctx), h.tag(&ctx)), (0, phase, tag));
        assert_eq!(unit(&ctx, 1).tile(&ctx), u.tile(&ctx));
    }
}
