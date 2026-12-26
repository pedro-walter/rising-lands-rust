//! Tests of [`super::building_steps`]: the script's questions about buildings and sites, and what
//! it has buildings do.

use super::building_steps::*;
use super::steps::{CLAN as CLAN_ARG, NO, YES};
use crate::buildings::test_world::*;
use crate::groups::List;
use crate::layout::ai::{SITE_COUNT, SITE_MASKS, SITE_OCCUPANTS, SITE_TILES};
use crate::layout::buildings::{BUILDING_TYPE_ENABLED, Building, BuildingType, CLAN_BUILDING};
use crate::layout::map::{TILE_IMAGES_PTR, TILE_OCCUPANT_PTR};
use crate::layout::misc::SELECTION_BYTE;
use crate::layout::objectives::Zone;
use crate::layout::units::{KIND_PAIR_FLAGS, UnitStats};
use crate::port::{Ctx, Mem};

/// The guest's tables the steps read: attack modes, building states, and the unit types
/// of a worker list and of a room list.
const ATTACK_MODES: u32 = 0x49_8468;
const STATE_LISTS: u32 = 0x49_8610;
const WORKER_LIST: u32 = 0x49_8588;
const ROOM_LIST: u32 = 0x49_85cc;

/// Lays out free sites as (tile, mask); every tile of the map can be built on.
fn sites(ctx: &mut Ctx, all: &[(u16, u32)]) {
    SITE_COUNT.set(ctx, all.len() as u16);
    for (i, &(tile, mask)) in (0..).zip(all) {
        SITE_TILES.set(ctx, i, tile);
        SITE_MASKS.set(ctx, i, mask);
        SITE_OCCUPANTS.set(ctx, i, 0xff);
    }
    for t in 0..=0xffffu32 {
        ctx.wr16(TILE_IMAGES_PTR.get(ctx) + t * 2, 0x15d);
    }
}

#[test]
fn what_a_clan_knows_is_looked_up_by_its_own_flags() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let knows = |c: &mut Ctx, kind| script(c, knows_building, &[kind]);
    BUILDING_TYPE_ENABLED.set(c, CLAN * 22 + 5, 1);
    BUILDING_TYPE_ENABLED.set(c, OTHER as u32 * 22 + 6, 1);
    BUILDING_TYPE_ENABLED.set(c, CLAN * 22 + 8, 1);
    assert_eq!((knows(c, 5), knows(c, 6), knows(c, 8)), (YES, NO, YES));
    // Walls, gates and the like are closed while a selection byte is set.
    SELECTION_BYTE.set(c, 1);
    assert_eq!((knows(c, 5), knows(c, 8)), (YES, NO));
    let trains = |c: &mut Ctx, kind| script(c, knows_unit, &[kind]);
    c.wr8(KIND_PAIR_FLAGS + 26 * CLAN + 3, 1);
    c.wr8(KIND_PAIR_FLAGS + 26 * OTHER as u32 + 4, 1);
    assert_eq!((trains(c, 3), trains(c, 4)), (YES, NO));
}

#[test]
fn the_free_site_nearest_to_the_tile_is_taken() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // 2 by 2 buildings: the middle of a site is one tile down and right.
    let find = |c: &mut Ctx, from| script(c, find_free_site, &[3, from]);
    sites(c, &[]);
    assert_eq!(find(c, 0x1010), NO);
    sites(c, &[(0x1010, 0), (0x1a1a, 0), (0x1414, 0), (0x2020, 0)]);
    assert_eq!(find(c, 0x1415), 0x1515);
    SITE_OCCUPANTS.set(c, 2, AI);
    assert_eq!(find(c, 0x1415), 0x1111, "claimed");
    SITE_OCCUPANTS.set(c, 2, 0xff);
    SITE_MASKS.set(c, 2, 1 << 3);
    assert_eq!(find(c, 0x1415), 0x1111, "not for this type");
    SITE_MASKS.set(c, 2, 1 << 4);
    assert_eq!(find(c, 0x1415), 0x1515, "another type's bit does not bar it");
    // Ground that cannot be built on, on the far corner of the footprint.
    c.wr16(TILE_IMAGES_PTR.get(c) + 0x1515 * 2, 0);
    assert_eq!(find(c, 0x1415), 0x1111);
    // Of two equally far the later one wins.
    sites(c, &[(0x1010, 0), (0x1014, 0)]);
    assert_eq!(find(c, 0x1012), 0x1115);
    // A building on the site tile takes it out.
    house(c, 1, OTHER, 3, 0x1014);
    assert_eq!(find(c, 0x1012), 0x1111);
}

#[test]
fn a_taken_site_is_one_with_a_strangers_building_on_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let find = |c: &mut Ctx, from| script(c, find_taken_site, &[3, from]);
    sites(c, &[(0x1010, 0), (0x1a1a, 0), (0x1414, 0)]);
    assert_eq!(find(c, 0x1010), NO);
    // A building one tile down and right of a site covers its far corner only.
    for (id, owner, at) in [(1, OTHER, 0x1111), (2, OTHER, 0x1b1b), (3, AI, 0x1515)] {
        house(c, id, owner, 3, at);
        stand(c, id, at);
    }
    // The clan's own building does not count; the answer is the building's own tile.
    assert_eq!(find(c, 0x1415), 0x1111);
    assert_eq!(find(c, 0x1919), 0x1b1b);
    // Claimed sites are left alone.
    SITE_OCCUPANTS.set(c, 0, AI);
    assert_eq!(find(c, 0x1415), 0x1b1b);
}

#[test]
fn a_free_tile_is_looked_for_in_growing_boxes() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let z = Zone::at(1);
    z.set_x1(c, 0x10);
    z.set_x2(c, 0x30);
    z.set_y1(c, 0x10);
    z.set_y2(c, 0x30);
    let near = |c: &mut Ctx, at| script(c, free_tile_near_zone, &[at]);
    assert_eq!(near(c, 0x2020), 0x1f1f);
    put(c, 1, AI, 0, 0x1f1f);
    c.wr16(TILE_OCCUPANT_PTR.get(c) + 0x1f1f * 2, 0x4000 | 1 << 3);
    assert_eq!(near(c, 0x2020), 0x201f, "the next of the column");
    // A centre outside the zone: the box grows until it reaches it.
    assert_eq!(near(c, 0x200d), 0x1d10);
}

#[test]
fn a_tile_near_a_site_is_free_for_the_clans_worker() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    put(c, 4, AI, 9, 0x0505);
    let at = |c: &mut Ctx| script(c, free_tile_near_site, &[0x2020]) & 0xffff;
    assert_eq!(at(c), 0x1f1f);
    crate::map::tiles::tile_flags_set(c, 0x1f1f, 1);
    assert_eq!(at(c), 0x1f21);
}

#[test]
fn a_building_that_is_not_collapsing_is_found_by_type_and_clan() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let has = |c: &mut Ctx, kind| script(c, has_building, &[kind]);
    house(c, 2, OTHER, 5, 0x1010);
    let mine = house(c, 4, AI, 5, 0x1414);
    house(c, 6, AI, 5, 0x1818);
    assert_eq!((has(c, 5), has(c, 6)), (4, NO));
    mine.set_state(c, 3);
    assert_eq!(has(c, 5), 6);
    Building::at(6).set_state(c, 3);
    assert_eq!(has(c, 5), NO);
}

#[test]
fn the_state_of_a_building_is_matched_against_the_named_list() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 2, AI, 5, 0x1010).set_state(c, 6);
    c.wr32(STATE_LISTS + 0x1c, 1);
    c.wr32(STATE_LISTS + 0x1c + 4, 6);
    assert_eq!(script(c, building_state, &[2, 1]), YES);
    assert_eq!(script(c, building_state, &[2, 0]), NO, "an empty list");
}

#[test]
fn workers_in_a_building_are_counted_against_a_minimum() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let h = house(c, 2, AI, 5, 0x1010);
    member(c, h, 1, 9, 0x1010);
    member(c, h, 2, 9, 0x1011);
    member(c, h, 3, 0, 0x1012);
    let at_least = |c: &mut Ctx, n| script(c, worker_minimum, &[2, n]);
    assert_eq!((at_least(c, 1), at_least(c, 2), at_least(c, 3)), (YES, YES, NO));
    assert_eq!(at_least(c, u32::MAX), YES, "the minimum is signed");
    assert_eq!(script(c, building_of_unit, &[2]), 2);
    assert_eq!(script(c, building_of_unit, &[7]), 0xffff);
}

#[test]
fn a_gate_is_not_removed_by_a_worker_leaving() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let gate = house(c, 2, AI, 0xc, 0x1010);
    assert_eq!(script(c, worker_leaves, &[2]), NO);
    assert_eq!((gate.state(c), gate.owner(c)), (4, AI));
}

#[test]
fn a_training_order_is_given_and_the_selection_dropped() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let barracks = house(c, 2, AI, 1, 0x1010);
    member(c, barracks, 1, 9, 0x1010);
    stock_up(c, AI, 100, 100, 100);
    let s = UnitStats::at(2);
    s.set_cost_potato(c, 7);
    s.set_cost_piece(c, 11);
    s.set_cost_rock(c, 13);
    CLAN_BUILDING.set(c, CLAN, 0x55);
    assert_eq!(script(c, train_unit, &[2, 2]), YES);
    assert_eq!((barracks.training_active(c), barracks.tag(c)), (1, 2));
    let left = stocks(c, AI);
    assert_eq!([100 - left.0, 100 - left.1, 100 - left.2].iter().sum::<u16>(), 31);
    assert_eq!(CLAN_BUILDING.get(c, CLAN), NONE);
}

#[test]
fn the_building_the_script_prefers_is_the_first_listed_type_with_enough_workers() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for (i, v) in [2u32, 5, 1].iter().enumerate() {
        c.wr32(WORKER_LIST + 4 * i as u32, *v);
    }
    let pick = |c: &mut Ctx, n| script(c, occupied_building, &[n]);
    for (id, owner, kind, workers) in [(2, AI, 1, 2), (3, AI, 5, 1), (4, AI, 5, 1), (5, OTHER, 5, 3), (6, AI, 1, 0)] {
        let h = house(c, id, owner, kind, 0x1010 + 4 * id);
        for k in 0..workers {
            member(c, h, id * 10 + k, 9, 0x1010);
        }
    }
    // Type 5 comes first in the list; of two of a type the last one is kept.
    assert_eq!(pick(c, 1), 4);
    assert_eq!(pick(c, 2), 2, "only the other type has two");
    assert_eq!(pick(c, 3), NO, "the clan's own only");
}

#[test]
fn the_building_with_room_is_the_one_with_the_fewest_foot_soldiers() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for (i, v) in [2u32, 5, 1].iter().enumerate() {
        c.wr32(ROOM_LIST + 4 * i as u32, *v);
    }
    let pick = |c: &mut Ctx| script(c, building_with_room, &[]);
    assert_eq!(pick(c), NO);
    // Type 1 (second in the list) has no soldiers; type 5 ones have 2, 1 and 1, the clan's own.
    house(c, 1, AI, 1, 0x1010);
    for (id, soldiers) in [(3, 2), (4, 1), (5, 1)] {
        let h = house(c, id, AI, 5, 0x1010 + 4 * id);
        for k in 0..soldiers {
            member(c, h, id * 10 + k, 0, 0x1010);
        }
        // A catapult does not count.
        member(c, h, id * 10 + 5, 0xb, 0x1010);
    }
    assert_eq!(pick(c), 4, "the first of equals");
    // Without room the building is passed over.
    for id in [4, 5] {
        crate::groups::reset(c, List::from_address(list(Building::at(id))), 2);
        member(c, Building::at(id), id as u16 * 10, 0, 0x1010);
        member(c, Building::at(id), id as u16 * 10 + 1, 0, 0x1010);
    }
    assert_eq!(pick(c), 3);
    crate::groups::reset(c, List::from_address(list(Building::at(3))), 0);
    assert_eq!(pick(c), 1, "the next type of the list");
}

#[test]
fn building_tile_and_building_at_a_tile() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 7, AI, 1, 0x1020);
    assert_eq!(script(c, building_tile, &[7]), 0x1020);
    assert_eq!(script(c, building_at_tile, &[0x1121]), 7);
    assert_eq!(script(c, building_at_tile, &[0x1122]), NO);
    assert_eq!(script(c, |c, a| building_type_for_unit(c, a, 0x12), &[5]), 2);
    assert_eq!(script(c, |c, a| building_type_for_unit(c, a, 0x12), &[0x19]), 0xd);
    assert_eq!(script(c, |c, a| building_type_for_unit(c, a, 0x12), &[0x14]), 0x12);
}

#[test]
fn a_site_is_claimed_and_released_by_the_middle_of_its_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    sites(c, &[(0x1010, 0)]);
    assert_eq!(script(c, claim_site, &[0x1111, 3]), YES);
    assert_eq!(SITE_OCCUPANTS.get(c, 0), AI);
    assert_eq!(script(c, release_site, &[0x1111, 3]), YES);
    assert_eq!(SITE_OCCUPANTS.get(c, 0), 0xff);
    assert_eq!(script(c, claim_site, &[0x1212, 3]), NO);
}

#[test]
fn the_town_is_the_first_hall_else_the_first_unmarked_site() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let town_at = |c: &mut Ctx| script(c, town_tile, &[]);
    sites(c, &[]);
    assert_eq!(town_at(c), NO);
    sites(c, &[(0x3030, 1 << 2), (0x3434, 0)]);
    assert_eq!(town_at(c), 0x3434);
    house(c, 3, OTHER, 2, 0x1010);
    house(c, 5, AI, 2, 0x2020);
    assert_eq!(town_at(c), 0x2020);
}

#[test]
fn the_nearest_building_holding_the_same_ground_is_picked() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let near = |c: &mut Ctx, from| script(c, nearest_building, &[from, 5]);
    assert_eq!(near(c, 0x1010), NO);
    for (id, owner, at) in [(1, AI, 0x1030), (2, AI, 0x1012), (3, AI, 0x100e), (4, OTHER, 0x1011)] {
        house(c, id, owner, 5, at);
    }
    assert_eq!(near(c, 0x1010), 3, "of equals the later one");
    // Other ground: the tile holds something else.
    c.wr16(TILE_OCCUPANT_PTR.get(c) + 0x100e * 2, 7);
    assert_eq!(near(c, 0x1010), 2);
}

#[test]
fn a_clans_building_nearest_to_a_tile_is_the_trading_one() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let trade = |c: &mut Ctx, from| script(c, trade_building, &[OTHER as u32, 0x10, from]);
    assert_eq!(trade(c, 0x1010), NO);
    for (id, owner, kind, at) in [(1, OTHER, 0x10, 0x1030), (2, OTHER, 0x10, 0x1012), (3, AI, 0x10, 0x1011)] {
        house(c, id, owner, kind, at);
    }
    house(c, 4, OTHER, 0x10, 0x100e);
    assert_eq!(trade(c, 0x1010), 4, "of equals the later one");
    assert_eq!(trade(c, 0x1031), 1);
}

/// The groups of the attack mode 0: group 1 first, then group 0 (which ends the list).
fn attack_groups(ctx: &mut Ctx, first: &[u32], last: &[u32]) {
    // A seed of 0 would draw the same number for ever.
    ctx.state_mut().rng.seed = 1;
    ctx.wr32(ATTACK_MODES, 1);
    ctx.wr32(ATTACK_MODES + 4, 0);
    for (g, kinds) in [(1u32, first), (0, last)] {
        let at = 0x4984f8 + g * 0x18;
        ctx.wr32(at, kinds.len() as u32);
        for (i, &k) in (1..).zip(kinds) {
            ctx.wr32(at + 4 * i, k);
        }
    }
}

fn pick(ctx: &mut Ctx, from: u32) -> u32 {
    script(ctx, pick_target_building, &[OTHER as u32, 0, from])
}

#[test]
fn a_target_is_a_building_of_the_first_group_the_enemy_has() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    attack_groups(c, &[5], &[2]);
    assert_eq!(pick(c, 0x1010), NO);
    house(c, 1, OTHER, 2, 0x1010);
    house(c, 2, AI, 5, 0x1010);
    assert_eq!(pick(c, 0x1010), 1, "the clan's own do not count");
    house(c, 3, OTHER, 5, 0x3030);
    house(c, 4, OTHER, 5, 0x2020);
    house(c, 5, OTHER, 5, 0x2024);
    assert_eq!(pick(c, 0x2022), 5, "of equals the later one");
    assert_eq!(pick(c, 0x2f30), 3);
}

#[test]
fn the_last_stores_are_spared_while_there_is_something_else() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    attack_groups(c, &[3, 5], &[2]);
    for id in 1..4 {
        house(c, id, OTHER, 3, 0x1010 + 4 * id);
    }
    // Stores only, three or more: they are the target all the same.
    assert_eq!(pick(c, 0x1014), 1);
    house(c, 7, OTHER, 5, 0x3030);
    for seed in 1..40 {
        c.state_mut().rng.seed = seed;
        assert_eq!(pick(c, 0x1014), 7, "seed {seed}");
    }
    // With two, they are fair game.
    Building::at(3).set_state(c, 0);
    Building::at(3).set_owner(c, NOBODY);
    let mut picked = std::collections::BTreeSet::new();
    for seed in 1..40 {
        c.state_mut().rng.seed = seed;
        picked.insert(pick(c, 0x1014));
    }
    assert_eq!(picked.into_iter().collect::<Vec<_>>(), [1, 7]);
}

/// Without the fix the first group is drawn from for ever.
#[test]
fn c27_a_group_with_nothing_but_spared_stores_is_passed_over() {
    let mut b = fixed(town());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    attack_groups(c, &[3, 5], &[2]);
    for id in 1..4 {
        house(c, id, OTHER, 3, 0x1010 + 4 * id);
    }
    assert_eq!(pick(c, 0x1014), 1, "stores only: they are the target");
    house(c, 7, OTHER, 2, 0x3030);
    assert_eq!(pick(c, 0x1014), 7);
    // As without the fix: another type of the group, and stores that are not spared.
    house(c, 8, OTHER, 5, 0x3030);
    assert_eq!(pick(c, 0x1014), 8);
    for id in [3, 8] {
        Building::at(id).set_state(c, 0);
        Building::at(id).set_owner(c, NOBODY);
    }
    assert_eq!(pick(c, 0x1014), 1);
    attack_groups(c, &[5], &[4]);
    assert_eq!(pick(c, 0x1014), NO);
}

#[test]
fn a_type_that_takes_no_workers() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    BuildingType::at(4).set_extent(c, 3);
    assert_eq!(script(c, building_needs_worker, &[4]), YES);
    assert_eq!(script(c, building_needs_worker, &[5]), NO);
    assert_eq!(c.rd32(ARGS + CLAN_ARG), CLAN);
}

#[test]
fn the_building_after_a_collapsing_one_counts() {
    let mut b = crate::buildings::test_world::town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    crate::buildings::test_world::house(c, 7, super::test_world::AI, 5, 0x1010).set_state(c, 3);
    crate::buildings::test_world::house(c, 8, super::test_world::AI, 5, 0x2020);
    assert_eq!(super::test_world::script(c, super::building_steps::has_building, &[5]), 8);
}

#[test]
fn a_building_that_is_gone_counts_only_without_fix_c41() {
    for (mut b, first, none) in [(town(), 4, 4), (fixed(town()), 6, NO)] {
        let mut ctx = b.ctx();
        let c = &mut ctx;
        house(c, 4, AI, 5, 0x1414).set_state(c, 0);
        house(c, 5, AI, 5, 0x1818).set_state(c, 3);
        let standing = house(c, 6, AI, 5, 0x1c1c);
        assert_eq!(script(c, has_building, &[5]), first);
        standing.set_state(c, 0);
        assert_eq!(script(c, has_building, &[5]), none);
    }
}

#[test]
fn a_worker_who_comes_too_late_makes_a_gone_building_the_clans_again() {
    for (mut b, found) in [(town(), 4), (fixed(town()), NO)] {
        let mut ctx = b.ctx();
        let c = &mut ctx;
        // Gone, and nobody's: the last one out left it so.
        let gone = house(c, 4, 200, 1, 0x1414);
        gone.set_state(c, 0);
        assert_eq!(script(c, has_building, &[1]), NO);
        put(c, 7, AI, 9, 0x1313);
        crate::buildings::traffic::receive_unit(c, 4, 7, 0);
        assert_eq!((gone.owner(c), gone.state(c)), (AI, 0));
        assert_eq!(script(c, has_building, &[1]), found);
    }
}
