use super::area::tile_sprite;
use super::corner_tile;
use super::test_world::*;
use super::traffic::{finish_training, receive_unit, task_step};
use crate::groups::List;
use crate::layout::buildings::{Building, CLAN_BUILDING, TYPE_8_LIMIT};
use crate::layout::economy::Storage;
use crate::layout::ranking::RANK_COPY;
use crate::layout::trade::FLAG_4E2E7C;
use crate::layout::units::{LIST_OWNER, UnitStats, unit};
use crate::map::scan::watch_disc;
use crate::port::{Ctx, Mem};
use crate::trade;
use crate::units::lifecycle::remove_from_map;

const AT: u16 = 0x1010;
const BARRACKS: u8 = 1;
const TRADER: u8 = 0xa;

fn arrive(ctx: &mut Ctx, id: u16, slot: u16) -> u32 {
    receive_unit(ctx, id as u32, slot, 0) & 0xff
}

#[test]
fn a_unit_of_the_clan_is_taken_into_the_group_list() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, AT);
    put(&mut ctx, 1, HUMAN, 0, AT);
    assert_eq!(arrive(&mut ctx, 1, 1), 1);
    assert_eq!(entries(&mut ctx, list(h)), [(1, 1)]);
}

#[test]
fn an_occupied_building_admits_its_own_clan_only() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, AT);
    member(&mut ctx, h, 2, 9, AT);
    put(&mut ctx, 1, OTHER, 0, AT);
    assert_eq!(arrive(&mut ctx, 1, 1), 0);
    assert_eq!(entries(&mut ctx, list(h)), [(1, 2)]);
}

#[test]
fn a_full_building_takes_nobody() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, AT);
    crate::groups::reset(&mut ctx, List::from_address(list(h)), 1);
    member(&mut ctx, h, 2, 0, AT);
    put(&mut ctx, 1, HUMAN, 0, AT);
    assert_eq!(arrive(&mut ctx, 1, 1), 0);
    assert_eq!(entries(&mut ctx, list(h)), [(1, 2)]);
    // A type 8 takes fewer than half the limit plus one.
    let h = house(&mut ctx, 1, HUMAN, 8, AT);
    TYPE_8_LIMIT.set(&mut ctx, 0);
    assert_eq!(arrive(&mut ctx, 1, 1), 1);
    assert_eq!(arrive(&mut ctx, 1, 1), 0);
    assert_eq!(entries(&mut ctx, list(h)), [(1, 1)]);
}

/// A unit with one piece of stone and two of food.
fn carrier(ctx: &mut Ctx, slot: u16, owner: u8, kind: u8) {
    let u = put(ctx, slot, owner, kind, AT);
    give(ctx, u, 2, 1);
    give(ctx, u, 1, 2);
}

#[test]
fn what_an_arriving_unit_carries_goes_into_the_store_unless_it_is_a_type_9() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, BARRACKS, AT);
    stock_up(&mut ctx, HUMAN, 10, 20, 0);
    carrier(&mut ctx, 1, HUMAN, 0);
    carrier(&mut ctx, 2, HUMAN, 9);
    assert_eq!(arrive(&mut ctx, 1, 1), 1);
    assert_eq!(stocks(&ctx, HUMAN), (12, 21, 0));
    assert_eq!(load(&ctx, unit(&ctx, 1)), []);
    assert_eq!(arrive(&mut ctx, 1, 2), 1);
    assert_eq!(stocks(&ctx, HUMAN), (12, 21, 0));
    assert_eq!(load(&ctx, unit(&ctx, 2)), [(2, 2), (2, 1), (2, 1)]);
}

#[test]
fn a_building_under_construction_is_taken_over_by_the_first_unit() {
    for (owner, heard) in [(HUMAN, true), (OTHER, false)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = house(&mut ctx, 1, NOBODY, 3, 0x0505);
        h.set_field_84(&mut ctx, 0);
        Storage::at(owner as u32).set_capacity(&mut ctx, 1000);
        put(&mut ctx, 1, owner, 0, 0x0505);
        assert_eq!(arrive(&mut ctx, 1, 1), 1);
        assert_eq!(h.owner(&ctx), owner);
        assert_eq!(h.field_84(&ctx), 200, "refreshed");
        assert_eq!(Storage::at(owner as u32).count(&ctx), 1, "counted in");
        let want = heard.then_some((3 << 16 | 0x2700, 0x100));
        assert_eq!(building_sound(&ctx, h), want);
        assert_eq!(entries(&mut ctx, list(h)), [(1, 1)]);
    }
}

#[test]
fn a_trader_of_another_clan_does_not_enter_a_sanctuary() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, OTHER, 2, AT);
    put(&mut ctx, 1, HUMAN, TRADER, AT);
    assert_eq!(arrive(&mut ctx, 1, 1), 1);
    assert_eq!(entries(&mut ctx, list(h)), []);
}

#[test]
fn a_trader_at_a_market_of_another_clan_starts_a_barter() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, OTHER, 0x10, AT);
    put(&mut ctx, 1, HUMAN, TRADER, AT);
    for clan in [HUMAN, OTHER] {
        trade::clear_slots(&mut ctx);
        trade::add_slot(&mut ctx, clan, 5);
        assert_eq!(receive_unit(&mut ctx, 1, 1, 0), 0xff00, "only one side has a slot");
        assert_eq!(FLAG_4E2E7C.get(&ctx, 0), 0);
    }
    trade::add_slot(&mut ctx, HUMAN, 6);
    assert_eq!(arrive(&mut ctx, 1, 1), 1);
    assert_eq!([HUMAN, OTHER].map(|c| FLAG_4E2E7C.get(&ctx, c as u32)), [1, 1]);
    assert_eq!(entries(&mut ctx, list(h)), []);
    // A second trader waits while either clan is in a barter.
    assert_eq!(arrive(&mut ctx, 1, 1), 0);
    FLAG_4E2E7C.set(&mut ctx, 0, 0);
    assert_eq!(arrive(&mut ctx, 1, 1), 0);
}

#[test]
fn the_market_owner_hears_the_barter_begin() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, OTHER, 0x10, AT);
    let zero = house(&mut ctx, 0, HUMAN, BARRACKS, AT);
    put(&mut ctx, 1, HUMAN, TRADER, AT);
    trade::clear_slots(&mut ctx);
    trade::add_slot(&mut ctx, HUMAN, 5);
    trade::add_slot(&mut ctx, OTHER, 6);
    LIST_OWNER.set(&mut ctx, OTHER);
    assert_eq!(arrive(&mut ctx, 1, 1), 1);
    // The sound goes to the channel of building 0.
    assert_eq!(building_sound(&ctx, zero), Some((0, 0x100)));
}

/// A barracks that has just trained type 2 (100 times its recruit time of 3), with a worker
/// inside, in the slot of its clan.
fn trained(ctx: &mut Ctx, kind: u8) -> Building {
    UnitStats::at(2).set_recruit_time(ctx, 3);
    UnitStats::at(2).set_max_health(ctx, 500);
    let h = house(ctx, 1, HUMAN, kind, 0x2020);
    h.set_tag(ctx, 2);
    h.set_training_progress(ctx, 300);
    h.set_training_active(ctx, 1);
    h.set_field_7c(ctx, 0x2828);
    CLAN_BUILDING.set(ctx, HUMAN as u32, 1);
    watch_disc(ctx, 0x2020, 8, HUMAN);
    h
}

#[test]
fn training_finishes_only_at_100_times_the_recruit_time() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = trained(&mut ctx, BARRACKS);
    h.set_training_progress(&mut ctx, 299);
    member(&mut ctx, h, 1, 9, 0x2020);
    finish_training(&mut ctx, 1, 4);
    assert_eq!((unit(&ctx, 1).kind(&ctx), h.tag(&ctx)), (9, 2));
}

#[test]
fn the_worker_comes_out_as_the_trained_unit_and_the_building_is_left() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = trained(&mut ctx, BARRACKS);
    member(&mut ctx, h, 1, 9, 0x2020);
    let corner = corner_tile(&mut ctx, 1, 1, h.address()) as u16;
    finish_training(&mut ctx, 1, 4);
    let u = unit(&ctx, 1);
    assert_eq!((u.kind(&ctx), u.facing(&ctx), u.health(&ctx)), (2, 4, 500), "capped health");
    assert_eq!((u.tile(&ctx), u.goal(&ctx), u.state(&ctx)), (corner, 0x2828, 2));
    assert_eq!(entries(&mut ctx, list(h)), []);
    assert_eq!((h.owner(&ctx), CLAN_BUILDING.get(&ctx, 0)), (NOBODY, NONE));
    assert_eq!((h.tag(&ctx), h.training_progress(&ctx), h.training_active(&ctx), h.state(&ctx)), (0xff, 0, 0, 5));
    assert_eq!((h.link(&ctx), h.field_7c(&ctx), h.target(&ctx)), (NONE, 0, NONE));
    remove_from_map(&mut ctx, 1);
    assert_eq!(watchers(&ctx, HUMAN, 0x2020), 0);
}

#[test]
fn the_stock_the_worker_carried_is_paid_in_and_a_second_worker_keeps_the_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = trained(&mut ctx, BARRACKS);
    stock_up(&mut ctx, HUMAN, 0, 0, 0);
    let u = member(&mut ctx, h, 1, 9, 0x2020);
    give(&mut ctx, u, 2, 1);
    give(&mut ctx, u, 1, 1);
    member(&mut ctx, h, 2, 9, 0x2020);
    finish_training(&mut ctx, 1, 4);
    let (food, stone, _) = stocks(&ctx, HUMAN);
    assert_eq!((food > 0, stone > 0), (true, true));
    assert_eq!((h.owner(&ctx), CLAN_BUILDING.get(&ctx, 0), entries(&mut ctx, list(h))), (HUMAN, 1, vec![(1, 2)]));
    assert_eq!((h.tag(&ctx), h.state(&ctx)), (0xff, 5), "the job is over all the same");
}

#[test]
fn the_trained_unit_takes_the_next_rank_and_is_heard() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = trained(&mut ctx, BARRACKS);
    member(&mut ctx, h, 1, 9, 0x2020);
    // The first entry of the clan's rank copy: unit type 2, rank 0x40.
    ctx.wr8(RANK_COPY, 2);
    ctx.wr8(RANK_COPY + 1, 0x40);
    finish_training(&mut ctx, 1, 4);
    let u = unit(&ctx, 1);
    assert_eq!(u.rank_value(&ctx), 0x40);
    assert_eq!(sound_of(&ctx, u).map(|s| s.0), Some(0x600));
}

#[test]
fn the_computers_trained_unit_moves_to_its_new_squad() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = trained(&mut ctx, BARRACKS);
    h.set_owner(&mut ctx, AI);
    member(&mut ctx, h, 1, 9, 0x2020);
    let workers = squad(&mut ctx, 10, &[1]);
    finish_training(&mut ctx, 1, 4);
    assert_eq!(members(&ctx, workers), []);
    assert_eq!(members(&ctx, POOL), [1]);
}

#[test]
fn a_type_0x14_keeps_its_counters_after_a_job() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = trained(&mut ctx, 0x14);
    h.set_field_80(&mut ctx, 7);
    h.set_field_82(&mut ctx, 8);
    h.set_state(&mut ctx, 3);
    member(&mut ctx, h, 1, 9, 0x2020);
    finish_training(&mut ctx, 1, 4);
    assert_eq!((h.field_80(&ctx), h.field_82(&ctx), h.state(&ctx)), (7, 8, 3));
}

/// A type 8 building whose unit in slot 1 is at step `step` of its task.
fn busy(ctx: &mut Ctx, step: u16) -> Building {
    let h = house(ctx, 1, HUMAN, 8, AT);
    h.set_field_7e(ctx, step);
    h.set_target2(ctx, 1);
    member(ctx, h, 1, 0, AT);
    h
}

#[test]
fn a_task_without_a_unit_does_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 8, AT);
    h.set_field_7e(&mut ctx, 0x80);
    task_step(&mut ctx, 1);
    assert_eq!((h.level_rising(&ctx), h.field_7e(&ctx)), (0, 0x80));
}

#[test]
fn step_0x80_charges_until_level_7() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = busy(&mut ctx, 0x80);
    h.set_level(&mut ctx, 6);
    task_step(&mut ctx, 1);
    assert_eq!((h.level_rising(&ctx), h.field_7e(&ctx)), (1, 0x80));
    h.set_level(&mut ctx, 7);
    task_step(&mut ctx, 1);
    assert_eq!(h.field_7e(&ctx), 0x81);
}

#[test]
fn step_0x81_counts_up_by_the_units_speed_then_puts_it_on_the_tile() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = busy(&mut ctx, 0x81);
    let u = unit(&ctx, 1);
    u.set_speed(&mut ctx, 3);
    h.set_level(&mut ctx, 7);
    h.set_level_rising(&mut ctx, 1);
    h.set_field_82(&mut ctx, -5i16 as u16);
    let frame_ticks = u.frame_ticks(&ctx);
    task_step(&mut ctx, 1);
    assert_eq!(h.field_82(&ctx), -2i16 as u16);
    assert_ne!(u.frame_ticks(&ctx), frame_ticks, "the unit's animation runs");
    task_step(&mut ctx, 1);
    assert_eq!((h.field_82(&ctx), h.field_7e(&ctx)), (1, 0x81));
    let tile = tile_sprite(&mut ctx, 1, 1) as u16;
    task_step(&mut ctx, 1);
    assert_eq!((h.field_7e(&ctx), h.level_rising(&ctx)), (0x82, 0));
    assert_eq!(entries(&mut ctx, list(h)), []);
    assert_eq!(u.tile(&ctx), tile);
}

#[test]
fn step_0x81_is_done_counting_at_zero() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = busy(&mut ctx, 0x81);
    unit(&ctx, 1).set_speed(&mut ctx, 3);
    h.set_level(&mut ctx, 7);
    h.set_level_rising(&mut ctx, 1);
    task_step(&mut ctx, 1);
    assert_eq!((h.field_82(&ctx), h.field_7e(&ctx)), (0, 0x82));
}

#[test]
fn step_0x81_waits_for_the_charge() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = busy(&mut ctx, 0x81);
    h.set_field_82(&mut ctx, -5i16 as u16);
    for (level, rising) in [(6, 1), (7, 0)] {
        h.set_level(&mut ctx, level);
        h.set_level_rising(&mut ctx, rising);
        task_step(&mut ctx, 1);
        assert_eq!(h.field_82(&ctx), -5i16 as u16, "level {level}");
    }
}

#[test]
fn step_0x81_clears_the_tile_first() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = busy(&mut ctx, 0x81);
    h.set_level(&mut ctx, 7);
    h.set_level_rising(&mut ctx, 1);
    h.set_field_82(&mut ctx, -5i16 as u16);
    unit(&ctx, 1).set_speed(&mut ctx, 3);
    let tile = tile_sprite(&mut ctx, 1, 1) as u16;
    // Another unit of the clan stands there, marked on the tile.
    let other = put(&mut ctx, 5, HUMAN, 0, tile);
    crate::units::lifecycle::place_on_map(&mut ctx, 5);
    block(&mut ctx, tile);
    task_step(&mut ctx, 1);
    assert_eq!(h.field_82(&ctx), -5i16 as u16);
    assert_eq!(other.state(&ctx), 2, "told to step aside");
    assert_ne!(other.goal(&ctx), tile);
}

#[test]
fn step_0x82_ends_the_task_once_the_charge_is_gone() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = busy(&mut ctx, 0x82);
    h.set_tag(&mut ctx, 4);
    for (level, rising) in [(1, 0), (0, 1)] {
        h.set_level(&mut ctx, level);
        h.set_level_rising(&mut ctx, rising);
        task_step(&mut ctx, 1);
        assert_eq!(h.tag(&ctx), 4);
    }
    h.set_level_rising(&mut ctx, 0);
    task_step(&mut ctx, 1);
    assert_eq!((h.tag(&ctx), h.target2(&ctx), h.field_7e(&ctx), h.state(&ctx)), (0xff, NONE, 0, 5));
}

#[test]
fn a_building_left_after_training_drops_the_watchers_of_its_type() {
    for (kind, radius) in
        [(0, 0x14), (2, 10), (4, 5), (0xa, 7), (0xb, 7), (0x11, 4), (0x13, 4), (0x15, 4), (1, 8), (0xf, 8)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = trained(&mut ctx, kind);
        // In place of the radius watched by the helper.
        crate::map::scan::unwatch_disc(&mut ctx, 0x2020, 8, HUMAN);
        watch_disc(&mut ctx, 0x2020, radius, HUMAN);
        member(&mut ctx, h, 1, 9, 0x2020);
        remove_from_map(&mut ctx, 1);
        finish_training(&mut ctx, 1, 4);
        remove_from_map(&mut ctx, 1);
        assert_eq!(h.owner(&ctx), NOBODY, "kind {kind:#x}");
        let watched = (0..0x40u16).flat_map(|y| (0..0x40).map(move |x| y << 8 | x));
        assert_eq!(watched.filter(|&t| watchers(&ctx, HUMAN, t) != 0).count(), 0, "kind {kind:#x}");
    }
}

#[test]
fn a_plain_unit_keeps_a_type_2_to_its_clan() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 2, AT);
    member(&mut ctx, h, 2, 0, AT);
    put(&mut ctx, 1, OTHER, 0, AT);
    assert_eq!(arrive(&mut ctx, 1, 1), 0);
    assert_eq!(entries(&mut ctx, list(h)), [(1, 2)]);
}
