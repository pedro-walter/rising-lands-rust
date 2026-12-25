//! Unit tests for the building site, building and research queries of the AI script
//! ([`super::ghosts`], [`super::scans`], [`super::building_steps`]): the branches the replays do
//! not take.

use super::building_steps::*;
use super::steps::{CLAN, NO, YES};
use super::{ghosts, scans};
use crate::layout::CAMPAIGN_MISSION;
use crate::layout::ai::{SITE_COUNT, SITE_MASKS, SITE_OCCUPANTS, SITE_TILES};
use crate::layout::buildings::{Building, BuildingType};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const ARGS: u32 = 0x60_0000;

fn set_args(ctx: &mut Ctx, a: [u32; 4], clan: u32) {
    for (i, v) in a.iter().enumerate() {
        ctx.wr32(ARGS + 4 * i as u32, *v);
    }
    ctx.wr32(ARGS + CLAN, clan);
}

/// A building record in use: owner, state, type.
fn building(ctx: &mut Ctx, id: u32, owner: u8, state: u8, kind: u8) {
    let b = Building::at(id);
    b.set_owner(ctx, owner);
    b.set_state(ctx, state);
    b.set_kind(ctx, kind);
}

#[test]
fn unit_types_map_to_the_building_types_they_work_from() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let mut want = |k: u32| scans::type_for_unit(&mut ctx, 0x1234_5600 | k, 0x77) & 0xff;
    let table = [(0, 1), (2, 1), (3, 0xd), (4, 0xf), (5, 2), (7, 2), (8, 1), (9, 4), (0xa, 0x10), (0xb, 5), (0xf, 5)];
    for (unit, kind) in table {
        assert_eq!(want(unit), kind, "unit {unit:#x}");
    }
    assert_eq!((want(0x10), want(0x11), want(0x19)), (0x12, 0x12, 0xd));
    // Types the table does not list give the default, and only AL changes.
    assert_eq!((want(0x12), want(0x13), want(0x18), want(0x1a)), (0x77, 0x77, 0x77, 0x77));
    assert_eq!(scans::type_for_unit(&mut ctx, 0x1234_5603, 0), 0x1234_560d);
}

#[test]
fn capacity_of_a_building_type() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for kind in [0u32, 5, 0xe, 0x13, 0x14] {
        BuildingType::at(kind).set_extent(&mut ctx, 6);
    }
    ctx.wr8(0x495be8, 2);
    let cap = |ctx: &mut Ctx, k| scans::type_capacity(ctx, k);
    assert_eq!((cap(&mut ctx, 0), cap(&mut ctx, 5), cap(&mut ctx, 0x14)), (6, 6, 6));
    assert_eq!((cap(&mut ctx, 0xe), cap(&mut ctx, 0x13)), (5, 4));
    // A capacity of 0 for type 0xe underflows, as the original.
    BuildingType::at(0xe).set_extent(&mut ctx, 0);
    assert_eq!(cap(&mut ctx, 0xe), u32::MAX);
    set_args(&mut ctx, [0x13, 0, 0, 0], 1);
    assert_eq!(building_needs_worker(&mut ctx, ARGS), YES);
    BuildingType::at(0x13).set_extent(&mut ctx, 2);
    assert_eq!(building_needs_worker(&mut ctx, ARGS), NO);
}

#[test]
fn buildings_counted_and_found_by_owner() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    building(&mut ctx, 3, 1, 5, 2);
    building(&mut ctx, 4, 1, 2, 2);
    building(&mut ctx, 5, 1, 0, 2);
    building(&mut ctx, 6, 2, 5, 2);
    assert_eq!(scans::count_of_type(&mut ctx, 2, 1), 2);
    assert_eq!(scans::count_of_type(&mut ctx, 3, 1), 0);
    // Slots whose owner byte is 0 belong to clan 0: they all count for the search.
    assert_eq!(scans::nth_of_clan(&mut ctx, 0, 1), 3);
    assert_eq!(scans::nth_of_clan(&mut ctx, 0x1_0004, 1), 0x1_0004);
    assert_eq!(scans::nth_of_clan(&mut ctx, 7, 1), 0xffff);
    assert_eq!(scans::nth_of_clan(&mut ctx, 1000, 0), 0xffff);
}

#[test]
fn the_site_table_claims_and_releases_by_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    SITE_COUNT.set(&mut ctx, 3);
    for (i, t) in (0..).zip([0x1111, 0xffff, 0x2222]) {
        SITE_TILES.set(&mut ctx, i, t);
        SITE_OCCUPANTS.set(&mut ctx, i, 0xff);
    }
    assert_eq!(ghosts::tile(&mut ctx, 2), 0x2222);
    assert_eq!(ghosts::claim(&mut ctx, 7, 0x2222), 1);
    assert_eq!(SITE_OCCUPANTS.get(&ctx, 2), 7);
    assert_eq!(ghosts::is_free(&mut ctx, 2), 0);
    assert_eq!(ghosts::is_free(&mut ctx, 0), 1);
    // A free record reads as the tile 0xffff: never matched.
    assert_eq!(ghosts::claim(&mut ctx, 7, 0xffff), 0);
    ghosts::release(&mut ctx, 0x2222);
    assert_eq!(ghosts::is_free(&mut ctx, 2), 1);
    // The masks: bit 1 of record 0 set, so the scan skips it for kind 1.
    SITE_MASKS.set(&mut ctx, 0, 2);
    assert_eq!(ghosts::nearest(&mut ctx, 0, 1), 2);
    assert_eq!(ghosts::nearest(&mut ctx, 0, 0), 0);
    assert_eq!(ghosts::nearest(&mut ctx, 3, 0), 0xffff);
}

#[test]
fn far_enough_picks_by_the_ratio_of_distances() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    crate::players::alloc_players(&mut ctx);
    set_args(&mut ctx, [100, 90, 300, 0], 1);
    assert_eq!(pick_free_site(&mut ctx, ARGS), YES);
    set_args(&mut ctx, [100, 90, 150, 0], 1);
    assert_eq!(pick_free_site(&mut ctx, ARGS), NO);
    // A zero first distance leaves the ratio at 0.
    set_args(&mut ctx, [100, 100, 300, 0], 1);
    assert_eq!(pick_free_site(&mut ctx, ARGS), NO);
}

#[test]
fn state_lists_match_the_building_state() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    building(&mut ctx, 1, 1, 4, 2);
    // List 2 holds the states 3 and 4.
    ctx.wr32(0x498610 + 2 * 0x1c, 2);
    ctx.wr32(0x498610 + 2 * 0x1c + 4, 3);
    ctx.wr32(0x498610 + 2 * 0x1c + 8, 4);
    set_args(&mut ctx, [1, 2, 0, 0], 1);
    assert_eq!(building_state(&mut ctx, ARGS), YES);
    building(&mut ctx, 1, 1, 5, 2);
    assert_eq!(building_state(&mut ctx, ARGS), NO);
}

#[test]
fn research_items_are_read_at_twelve_bytes_each() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // Area 1, item 2: effect 0, code 9, type 4, mission 3; item 3 has effect 5; item 4 effect 0xff.
    let base = 0x50817c + 360 + 12 * 2;
    ctx.wr8(base + 5, 3);
    ctx.wr8(base + 6, 0);
    ctx.wr8(base + 7, 9);
    ctx.wr8(base + 8, 4);
    ctx.wr8(base + 12 + 6, 5);
    ctx.wr8(base + 24 + 6, 0xff);
    assert_eq!(scans::code_pending(&mut ctx, 2, 1) & 0xff, 9);
    assert_eq!(scans::type_pending(&mut ctx, 2, 1) & 0xff, 4);
    assert_eq!(scans::effect_pending(&mut ctx, 2, 1) & 0xff, 0);
    assert_eq!(scans::effect_pending(&mut ctx, 3, 1), 5);
    assert_eq!(scans::code_pending(&mut ctx, 3, 1) & 0xff, 0);
    assert_eq!(scans::effect_pending(&mut ctx, 4, 1) & 0xff, 0);
    CAMPAIGN_MISSION.set(&mut ctx, 3);
    assert_eq!(scans::invention_possible(&mut ctx, 2, 1), 1);
    CAMPAIGN_MISSION.set(&mut ctx, 2);
    assert_eq!(scans::invention_possible(&mut ctx, 2, 1), 0);
    assert_eq!(scans::invention_possible(&mut ctx, 4, 1) & 0xff, 0);
}

#[test]
fn the_next_research_item_needs_an_effect_and_code_and_type_zero() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // Clan 1 researches area 2 at level 4, so the next item is 5.
    ctx.wr8(0x5080f4 + 16 + 4, 2);
    ctx.wr8(0x5080f4 + 16 + 2, 4);
    let item = 0x50817c + 2 * 360 + 12 * 5;
    ctx.wr8(item + 5, 1);
    ctx.wr8(item + 6, 7);
    CAMPAIGN_MISSION.set(&mut ctx, 5);
    assert_eq!(scans::will_be_possible(&mut ctx, 1, 0, 0), 1);
    // The code and type readers answer 0 for an item with an effect: other values never match.
    assert_eq!(scans::will_be_possible(&mut ctx, 1, 3, 0), 0);
    assert_eq!(scans::will_be_possible(&mut ctx, 1, 0, 3), 0);
    set_args(&mut ctx, [4, 0, 0, 0], 1);
    ctx.wr8(0x5080f4 + 16 + 4, 2);
    assert_eq!(will_know_building(&mut ctx, ARGS), NO);
    // No effect: not possible.
    ctx.wr8(item + 6, 0);
    assert_eq!(scans::will_be_possible(&mut ctx, 1, 0, 0), 0);
    // The mission has not been reached.
    ctx.wr8(item + 6, 7);
    CAMPAIGN_MISSION.set(&mut ctx, 0);
    assert_eq!(scans::will_be_possible(&mut ctx, 1, 0, 0), 0);
}
