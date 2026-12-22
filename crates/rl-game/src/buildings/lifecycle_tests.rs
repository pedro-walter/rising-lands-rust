use super::lifecycle::{collapse, count_in, count_out};
use super::test_world::*;
use crate::layout::ai::AiClan;
use crate::layout::buildings::{
    BUILDING_TABLE_4DD6E8, Building, BuildingType, CLAN_4DFAB8, RESET_4DFB48, TYPE_18_COUNTS,
};
use crate::layout::economy::{Storage, stock as stock_entry};
use crate::layout::ranking::CLAN_RECORDS;
use crate::layout::sprites::UNIT_PAIR_WORDS;
use crate::layout::video::SHAKE_AMOUNT;
use crate::port::Mem;

const TILE: u16 = 0x0a0a;
const MARKED: u16 = 0x0c0c;

#[test]
fn a_storage_is_counted_in_and_its_fill_shared_over_the_storages() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, 3, TILE);
    stock_up(&mut ctx, HUMAN, 600, 400, 50);
    Storage::at(0).set_capacity(&mut ctx, 1000);
    count_in(&mut ctx, 1, HUMAN);
    let s = Storage::at(0);
    assert_eq!(s.count(&ctx), 2);
    // (600 + 400) / 2 storages = 500, half of 1000: 3 of 7.
    assert_eq!(s.fill(&ctx), 3);
}

#[test]
fn the_last_of_the_four_clans_gets_a_fill_level_too() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, 3, 3, TILE);
    stock_up(&mut ctx, 3, 600, 400, 0);
    Storage::at(3).set_capacity(&mut ctx, 1000);
    count_in(&mut ctx, 1, 3);
    assert_eq!(Storage::at(3).fill(&ctx), 3);
}

#[test]
fn a_storage_of_a_fifth_clan_is_counted_without_a_fill_level() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, 4, 3, TILE);
    Storage::at(4).set_fill(&mut ctx, 9);
    count_in(&mut ctx, 1, 4);
    assert_eq!((Storage::at(4).count(&ctx), Storage::at(4).fill(&ctx)), (1, 9));
}

#[test]
fn a_type_6_is_counted_per_clan_and_leaving_the_last_clears_its_grid_row() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, 6, TILE);
    count_in(&mut ctx, 1, HUMAN);
    count_in(&mut ctx, 1, HUMAN);
    assert_eq!(RESET_4DFB48.get(&ctx, 0), 2);
    crate::misc::grid_a_set(&mut ctx, HUMAN, 2);
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!(RESET_4DFB48.get(&ctx, 0), 1);
    assert_eq!(crate::misc::grid_a_reg(&mut ctx, HUMAN, 2) & 0xff, 1, "kept while one remains");
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!(RESET_4DFB48.get(&ctx, 0), 0);
    assert_eq!(crate::misc::grid_a_reg(&mut ctx, HUMAN, 2) & 0xff, 0);
}

fn agent_present(ctx: &mut crate::port::Ctx, clan: u32) {
    ctx.wr16(CLAN_RECORDS + clan * 8, 1);
}

fn type_18_list(clan: u32) -> u32 {
    BUILDING_TABLE_4DD6E8 + clan * 0x8f0 + 0x750
}

#[test]
fn a_type_18_past_the_owners_unit_count_lists_entry_6_until_it_leaves() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, 0x12, TILE);
    agent_present(&mut ctx, 0);
    // The owner has one unit of type 0x10.
    ctx.wr16(UNIT_PAIR_WORDS + 0x20, 1);
    count_in(&mut ctx, 1, HUMAN);
    assert_eq!(TYPE_18_COUNTS.get(&ctx, 0), 1);
    assert_eq!(entries(&mut ctx, type_18_list(0)), [], "one building, one unit: nothing to offer");
    count_in(&mut ctx, 1, HUMAN);
    assert_eq!(entries(&mut ctx, type_18_list(0)), [(6, 0x10)]);
    assert_eq!(ctx.rd16(CLAN_RECORDS), 3, "the agent is taken once per building");
    count_in(&mut ctx, 1, HUMAN);
    assert_eq!(entries(&mut ctx, type_18_list(0)), [(6, 0x10)], "no second entry");
    count_out(&mut ctx, 1, HUMAN);
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!(TYPE_18_COUNTS.get(&ctx, 0), 1);
    assert_eq!(entries(&mut ctx, type_18_list(0)), []);
    assert_eq!(ctx.rd16(CLAN_RECORDS), 2);
}

#[test]
fn a_type_18_leaving_with_still_more_buildings_than_units_keeps_the_entry() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, 0x12, TILE);
    agent_present(&mut ctx, 0);
    for _ in 0..3 {
        count_in(&mut ctx, 1, HUMAN);
    }
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!(entries(&mut ctx, type_18_list(0)), [(6, 0x10)]);
}

#[test]
fn a_type_14_leaving_drops_its_queue_and_restarts_construction() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 0x14, TILE);
    h.set_queue(&mut ctx, 3);
    h.set_field_104(&mut ctx, 3);
    h.set_amount(&mut ctx, 0x55);
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!((h.queue(&ctx), h.field_104(&ctx), h.amount(&ctx)), (0, 0, 1));
}

#[test]
fn a_storage_going_down_leaves_half_a_store_as_markers_on_its_tile() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 3, TILE);
    // The share comes from the clan of `CLAN_4DFAB8`, not from the one counted out.
    CLAN_4DFAB8.set(&mut ctx, OTHER);
    stock_up(&mut ctx, HUMAN, 100, 100, 0);
    stock_up(&mut ctx, OTHER, 40, 0, 0);
    Storage::at(0).set_count(&mut ctx, 3);
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!(Storage::at(0).count(&ctx), 2);
    assert_eq!(stocks(&ctx, HUMAN), (100, 100, 0));
    // Half of the 40 in one storage of clan 1.
    assert_eq!(stocks(&ctx, OTHER), (20, 0, 0));
    assert_eq!(class(&ctx, h.tile(&ctx) + 0x202), (0x43, 20));
}

#[test]
fn stone_markers_are_half_the_share() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, 3, TILE);
    CLAN_4DFAB8.set(&mut ctx, OTHER);
    stock_up(&mut ctx, HUMAN, 0, 0, 0);
    stock_up(&mut ctx, OTHER, 0, 40, 0);
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!(stocks(&ctx, OTHER), (0, 20, 0));
    assert_eq!(class(&ctx, MARKED), (0x44, 10));
}

/// The tiles with goods (class 0x43 food, 0x44 stone) on the map, and how many.
fn goods(ctx: &crate::port::Ctx) -> Vec<(u16, (u8, u8))> {
    let all = (0..64u16).flat_map(|y| (0..64).map(move |x| y << 8 | x));
    all.map(|t| (t, class(ctx, t))).filter(|(_, c)| matches!(c.0, 0x43 | 0x44)).collect()
}

#[test]
fn c33_the_stone_of_a_store_lies_next_to_its_food() {
    for is_fixed in [false, true] {
        let mut b = if is_fixed { fixed(town()) } else { town() };
        let mut ctx = b.ctx();
        house(&mut ctx, 1, HUMAN, 3, TILE);
        CLAN_4DFAB8.set(&mut ctx, HUMAN);
        crate::layout::RNG_SEED.set(&mut ctx, 1);
        stock_up(&mut ctx, HUMAN, 40, 60, 0);
        Storage::at(0).set_count(&mut ctx, 2);
        count_out(&mut ctx, 1, HUMAN);
        assert_eq!(stocks(&ctx, HUMAN), (20, 30, 0), "the stone leaves the stock either way");
        let mut found = goods(&ctx);
        found.sort_by_key(|g| g.1.0);
        assert_eq!(found[0], (MARKED, (0x43, 20)));
        if is_fixed {
            let (tile, stone) = found[1];
            assert_eq!((found.len(), stone), (2, (0x44, 15)));
            assert!(tile.abs_diff(MARKED) & 0xff <= 5 || tile.abs_diff(MARKED) & 0xff >= 0xfb, "{tile:#x}");
            assert!((tile >> 8).abs_diff(MARKED >> 8) <= 5, "{tile:#x}");
        } else {
            assert_eq!(found.len(), 1);
        }
    }
}

#[test]
fn c33_stone_alone_and_goods_on_a_taken_tile() {
    let mut b = fixed(town());
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, 3, TILE);
    CLAN_4DFAB8.set(&mut ctx, HUMAN);
    stock_up(&mut ctx, HUMAN, 0, 40, 0);
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!(goods(&ctx), [(MARKED, (0x44, 20))], "the last store: all of it");
    // A map with no other room: what does not fit is lost.
    fill_class(&mut ctx, 0x1c);
    stock_up(&mut ctx, HUMAN, 40, 0, 0);
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!((stocks(&ctx, HUMAN).0, goods(&ctx)), (0, vec![]));
}

#[test]
fn a_storage_under_construction_leaves_no_markers() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, 3, TILE).set_state(&mut ctx, 3);
    CLAN_4DFAB8.set(&mut ctx, HUMAN);
    stock_up(&mut ctx, HUMAN, 100, 100, 0);
    count_out(&mut ctx, 1, HUMAN);
    assert_eq!(stocks(&ctx, HUMAN), (100, 100, 0));
    assert_eq!(class(&ctx, MARKED), (0, 0));
}

fn costly(ctx: &mut crate::port::Ctx, kind: u32) {
    BuildingType::at(kind).set_field_08(ctx, 41);
    BuildingType::at(kind).set_field_0a(ctx, 20);
}

#[test]
fn collapse_marks_the_building_and_refunds_half_the_costs() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, AI, 3, TILE);
    costly(&mut ctx, 3);
    stock_up(&mut ctx, AI, 100, 100, 7);
    for kind in 0..3 {
        stock_entry(AI as u32, kind).set_theft_floor(&mut ctx, 5);
    }
    AiClan::at(AI as u32).set_words(&mut ctx, 3, 4);
    collapse(&mut ctx, 1, AI);
    assert_eq!((h.state(&ctx), h.field_90(&ctx)), (3, 1));
    assert_eq!(SHAKE_AMOUNT.get(&ctx), 0x14);
    assert_eq!(h.field_84(&ctx), 0);
    assert_eq!(stocks(&ctx, AI), (120, 110, 7));
    assert_eq!([0, 1, 2].map(|k| stock_entry(AI as u32, k).theft_floor(&ctx)), [5, 25, 15]);
    assert_eq!(AiClan::at(AI as u32).words(&ctx, 3), 3, "the computer is told of the loss");
}

#[test]
fn collapse_of_walls_does_not_shake_and_type_14_gets_its_countdown() {
    let mut b = town();
    let mut ctx = b.ctx();
    for (id, kind) in [(1, 9), (2, 0xc)] {
        house(&mut ctx, id, HUMAN, kind, TILE);
        collapse(&mut ctx, id, HUMAN);
        assert_eq!(Building::at(id as u32).state(&ctx), 3);
        assert_eq!(SHAKE_AMOUNT.get(&ctx), 0);
    }
    let h = house(&mut ctx, 3, HUMAN, 0x14, TILE);
    collapse(&mut ctx, 3, HUMAN);
    assert_eq!((h.field_84(&ctx), SHAKE_AMOUNT.get(&ctx)), (0x113, 0x14));
}

#[test]
fn collapse_of_another_clans_building_does_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 3, TILE);
    costly(&mut ctx, 3);
    stock_up(&mut ctx, OTHER, 100, 100, 7);
    collapse(&mut ctx, 1, OTHER);
    assert_eq!((h.state(&ctx), h.field_90(&ctx), SHAKE_AMOUNT.get(&ctx)), (4, 0, 0));
    assert_eq!(stocks(&ctx, OTHER), (100, 100, 7));
}
