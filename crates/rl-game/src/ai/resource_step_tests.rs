//! Tests of [`super::resource_steps`]: the fields, mines and scrap piles the script has a clan
//! work, and what it sends its squads to do there.

use super::resource_steps::*;
use super::squads;
use super::steps::{NO, YES};
use crate::buildings::test_world::*;
use crate::layout::ai::*;
use crate::layout::buildings::Building;
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE, stock};
use crate::layout::map::{Footprint, TILE_AUX_PTR, TILE_OCCUPANT_PTR};
use crate::layout::players::ClanState;
use crate::layout::units::unit;
use crate::port::{Ctx, Mem};

const ECO: AiEcon = AiEcon::at(CLAN);
const STORE: u8 = 3;
const HALL: u8 = 2;

/// The settings of the searches: field, mine and scrap radius, the reach of the field value, its
/// limit, the number of field slots.
fn tune(ctx: &mut Ctx, v: [u32; 6]) {
    for (i, v) in (0..).zip(v) {
        AI_RADII.set(ctx, i, v);
    }
}

/// No field is held by the computer clan.
fn no_fields(ctx: &mut Ctx) {
    for i in 0..10 {
        ECO.set_sites(ctx, i, NO);
    }
}

fn other_ground(ctx: &mut Ctx, tile: u16) {
    ctx.wr16(TILE_OCCUPANT_PTR.get(ctx) + tile as u32 * 2, 7);
}

fn fields(ctx: &Ctx) -> [(u32, u32); 3] {
    [0, 1, 2].map(|i| (ECO.sites(ctx, 2 * i), ECO.sites(ctx, 2 * i + 1)))
}

#[test]
fn an_empty_farm_squad_is_filled_again_on_the_network_maps_only() {
    use super::squad_steps::squad_empty;
    use crate::layout::{CAMPAIGN_MISSION, misc::SELECTION_BYTE};
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    tune(c, [0, 0, 0, 0, 0, 2]);
    no_fields(c);
    script(c, claim_field, &[0x1010, 10]);
    Squad::at(11).set_units(c, 1);
    let task = Task::at(super::test_world::SCRIPT_TASK);
    // Squad 10 is empty and has a field, 11 has a unit, 12 is empty and has no field.
    let empty = |c: &mut Ctx| [10, 11, 12].map(|squad| script(c, squad_empty, &[squad]));
    task.set_kind(c, 0xb);
    for mission in [5, 0x32] {
        CAMPAIGN_MISSION.set(c, mission);
        assert_eq!(empty(c), [YES, NO, YES], "the campaign, or a map loaded by name");
    }
    CAMPAIGN_MISSION.set(c, crate::skirmish::MISSION);
    assert_eq!(empty(c), [NO, NO, YES]);
    task.set_kind(c, 0xc);
    assert_eq!(empty(c), [YES, NO, YES], "another task");
    task.set_kind(c, 0xb);
    CAMPAIGN_MISSION.set(c, 0x32);
    SELECTION_BYTE.set(c, 1);
    assert_eq!(empty(c), [NO, NO, YES], "a network game");
}

#[test]
fn fields_are_claimed_up_to_the_number_of_slots() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    tune(c, [0, 0, 0, 0, 0, 2]);
    no_fields(c);
    let claim = |c: &mut Ctx, field, squad| script(c, claim_field, &[field, squad]);
    let held = |c: &mut Ctx| script(c, field_of_squad_step, &[11]);
    let full = |c: &mut Ctx| script(c, field_limit_reached, &[]);
    assert_eq!((held(c), full(c)), (NO, NO));
    assert_eq!(claim(c, 0x1010, 10), YES);
    assert_eq!(claim(c, 0x1212, 11), YES);
    assert_eq!(fields(c), [(10, 0x1010), (11, 0x1212), (NO, NO)]);
    assert_eq!((ECO.site_count(c), held(c), full(c)), (2, 0x1212, YES));
    // A field already held is not taken twice, and there is no third slot.
    claim(c, 0x1010, 12);
    claim(c, 0x1414, 13);
    assert_eq!(fields(c), [(10, 0x1010), (11, 0x1212), (NO, NO)]);
    assert_eq!(ECO.site_count(c), 2);
    assert_eq!(field_is_worked(c, CLAN, 0x1212) & 0xff, 1);
    assert_eq!(field_is_worked(c, CLAN, 0x1414) & 0xff, 0);
    assert_eq!(field_is_worked(c, OTHER as u32, 0x1212) & 0xff, 0);
    assert_eq!(script(c, release_field, &[0x1010]), YES);
    assert_eq!(script(c, release_field, &[0x3333]), YES);
    assert_eq!(fields(c), [(NO, NO), (11, 0x1212), (NO, NO)]);
    assert_eq!((ECO.site_count(c), full(c)), (1, NO));
    // The freed slot is the first one taken again.
    claim(c, 0x1616, 14);
    assert_eq!(fields(c)[0], (14, 0x1616));
}

#[test]
fn a_fields_value_is_the_food_around_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    tune(c, [0, 0, 0, 1, 4, 2]);
    for (tile, k) in [(0x2020, 0x1c), (0x1f1f, 0x1d), (0x2121, 0x34), (0x2021, 0x35), (0x2022, 0x30), (0x2222, 0x30)] {
        set_class(c, tile, k, 0);
    }
    assert_eq!(script(c, field_value, &[0x2020]), 1 + 0x18);
    // Rows and columns have their own reach.
    assert_eq!(field_value_around(c, 0x2020, 2, 0), 0x14);
    assert_eq!(field_value_around(c, 0x2020, 0, 2), 0);
    // Clipped to the map.
    set_class(c, 0, 0x1f, 0);
    assert_eq!(field_value_around(c, 0, 1, 1), 3);
    assert_eq!(script(c, field_worker_limit, &[9]), 2);
    assert_eq!(script(c, field_worker_limit, &[-9i32 as u32]), -2i32 as u32);
}

/// A hall at (10, 20) and storages in row 20 at the given columns.
fn farm(ctx: &mut Ctx, storages: &[u16]) {
    tune(ctx, [2, 2, 2, 1, 2, 2]);
    no_fields(ctx);
    house(ctx, 1, AI, HALL, 0x140a);
    for (id, &x) in (2..).zip(storages) {
        house(ctx, id, AI, STORE, 0x1400 | x);
    }
}

/// A free field of value 3 at `tile`.
fn field(ctx: &mut Ctx, tile: u16) {
    set_class(ctx, tile, 0x1c, 0);
    set_class(ctx, tile + 1, 0x1f, 0);
}

#[test]
fn a_free_field_near_a_storage_is_found() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    farm(c, &[0x14]);
    let find = |c: &mut Ctx| script(c, find_free_field, &[]);
    assert_eq!(find(c), NO);
    field(c, 0x1516);
    // Two tiles away: beyond the radius of 2 (only the radius 1 is searched).
    assert_eq!(find(c), NO);
    tune(c, [3, 2, 2, 1, 2, 2]);
    assert_eq!(find(c), 0x1516);
    // It has to be worth more than the limit.
    tune(c, [3, 2, 2, 1, 3, 2]);
    assert_eq!(find(c), NO);
    tune(c, [3, 2, 2, 1, 2, 2]);
    // Not one that a squad works already.
    script(c, claim_field, &[0x1516, 4]);
    assert_eq!(find(c), NO);
    script(c, release_field, &[0x1516]);
    other_ground(c, 0x1516);
    assert_eq!(find(c), NO, "other ground than the storage");
}

#[test]
fn a_clan_without_hall_or_storage_on_its_ground_has_no_field() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    farm(c, &[0x14]);
    tune(c, [3, 2, 2, 1, 2, 2]);
    field(c, 0x1516);
    let find = |c: &mut Ctx| script(c, find_free_field, &[]);
    other_ground(c, 0x1414);
    assert_eq!(find(c), NO, "the storage stands on other ground than the hall");
    // A second hall that shares that ground.
    other_ground(c, 0x1430);
    other_ground(c, 0x1516);
    other_ground(c, 0x1517);
    house(c, 9, AI, HALL, 0x1430);
    assert_eq!(find(c), 0x1516);
    Building::at(1).set_owner(c, OTHER);
    Building::at(9).set_owner(c, OTHER);
    assert_eq!(find(c), NO);
}

#[test]
fn the_storages_are_searched_in_the_originals_order() {
    // Distances 4, 9 and 25 from the hall: the original takes the last one that has a farther one
    // first, here the middle one.
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    farm(c, &[0x0c, 0x0d, 0x0f]);
    for x in [0x0c, 0x0d, 0x0f] {
        field(c, 0x1500 | x);
    }
    assert_eq!(script(c, find_free_field, &[]), 0x150d);
}

#[test]
fn the_storage_nearest_to_the_work_is_chosen() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let near = |c: &mut Ctx, f: fn(&mut Ctx, u32) -> u32| script(c, f, &[0x1410]);
    assert_eq!(near(c, storage_for_field), NO);
    house(c, 2, AI, STORE, 0x1430);
    house(c, 3, AI, STORE, 0x1414);
    house(c, 4, AI, STORE, 0x140c);
    house(c, 5, OTHER, STORE, 0x1410);
    for f in [storage_for_field, storage_for_mine, storage_for_scrap] {
        assert_eq!(near(c, f), 4, "of equals the later one");
    }
}

#[test]
fn a_mine_near_a_storage_is_found_unless_barred() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    tune(c, [2, 4, 2, 1, 2, 2]);
    house(c, 2, AI, STORE, 0x1414);
    let find = |c: &mut Ctx| script(c, find_mine, &[]);
    assert_eq!(find(c), NO);
    // The mine covers two by two from its anchor; its lower row is searched for.
    let f = Footprint::at(3);
    f.set_anchor(c, 0x1216);
    assert_eq!(mine_at_tile(c, 0x1316), 3);
    assert_eq!(mine_at_tile(c, 0x1317), 3);
    assert_eq!(mine_at_tile(c, 0x1216), 0xffff);
    assert_eq!(find(c), NO, "nothing left in it");
    f.set_value(c, 40);
    assert_eq!(find(c), 0x1216);
    assert_eq!(script(c, mine_value, &[0x1217]), 40);
    assert_eq!(script(c, bar_mine_tile, &[0x1317]), YES);
    assert_eq!((CLAN_STATE_TAIL.get(c, 3), find(c)), (1, NO));
    assert_eq!(script(c, restore_mine_tile, &[0x1316]), YES);
    assert_eq!((CLAN_STATE_TAIL.get(c, 3), find(c)), (0, 0x1216));
    other_ground(c, 0x1316);
    other_ground(c, 0x1317);
    assert_eq!(find(c), NO);
}

#[test]
fn a_scrap_pile_of_the_first_marker_near_a_storage_is_found() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    tune(c, [2, 2, 3, 1, 2, 2]);
    let find = |c: &mut Ctx| script(c, find_scrap, &[]);
    assert_eq!(find(c), NO);
    house(c, 2, AI, STORE, 0x1414);
    set_class(c, 0x1216, 0x43, 5);
    assert_eq!(find(c), NO, "another marker");
    set_class(c, 0x1216, 0x42, 9);
    assert_eq!(find(c), 0x1216);
    let left = |c: &mut Ctx, t| (script(c, scrap_value, &[t]), script(c, scrap_left, &[t]));
    assert_eq!((left(c, 0x1216), left(c, 0x1217)), ((9, YES), (0, NO)));
    c.wr8(TILE_AUX_PTR.get(c) + 0x1216, 0);
    assert_eq!(left(c, 0x1216), (0, NO));
    other_ground(c, 0x1216);
    assert_eq!(find(c), NO);
}

#[test]
fn the_production_switch_is_the_clans_own() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let state = ClanState::at(CLAN);
    let other = ClanState::at(OTHER as u32);
    assert_eq!(script(c, worker_production, &[]), NO);
    assert_eq!(script(c, worker_production_on, &[]), YES);
    assert_eq!((state.b1(c), other.b1(c)), (1, 0));
    assert_eq!(script(c, worker_production, &[]), YES);
    assert_eq!(script(c, worker_production_off, &[]), YES);
    assert_eq!((state.b1(c), script(c, worker_production, &[])), (0, NO));
    state.set_b1(c, 2);
    assert_eq!(script(c, worker_production, &[]), NO, "only 1 counts");
}

#[test]
fn the_mine_is_remembered_with_its_squad() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assert_eq!(script(c, claim_mine, &[0x1234, 7]), YES);
    assert_eq!((ECO.d80(c), ECO.d7c(c)), (0x1234, 7));
    assert_eq!(script(c, mine_of_squad, &[7]), 0x1234);
    assert_eq!(script(c, mine_of_squad, &[8]), NO);
}

#[test]
fn stone_above_the_clans_share_of_its_stores_is_too_much() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let at = 0x4dfb2c + CLAN * 6;
    c.wr16(at, 3);
    c.wr16(at + 2, 100);
    // The shares are 2 of 5 (stone) of 300.
    AI_WEIGHTS.set(c, 0, 3);
    AI_WEIGHTS.set(c, 1, 2);
    let e = stock(CLAN, STONE);
    e.set_amount(c, 130);
    e.set_theft_floor(c, 10);
    assert_eq!(script(c, stone_limit_reached, &[]), NO, "120 above the floor");
    e.set_amount(c, 131);
    assert_eq!(script(c, stone_limit_reached, &[]), YES);
    stock(CLAN, FOOD).set_amount(c, 900);
    stock(CLAN, METAL_SCRAPS).set_amount(c, 900);
    e.set_theft_floor(c, 0);
    e.set_amount(c, 0);
    assert_eq!(script(c, stone_limit_reached, &[]), NO, "only stone counts");
}

/// A squad of workers: 1 idle, 2 already at work (state 5), 3 dead, 4 idle.
fn workers(ctx: &mut Ctx) -> u32 {
    for (slot, state) in [(1, 7), (2, 5), (3, 4), (4, 7)] {
        let u = put(ctx, slot, AI, 9, 0x1010 + slot);
        u.set_state(ctx, state);
    }
    let s = squads::alloc(ctx, CLAN, 3) as u32;
    enlist(ctx, s, &[1, 2, 3, 4]);
    s
}

/// (state, work tile, dest mode, dest, extra) of the unit.
fn order(ctx: &Ctx, slot: u16) -> (u8, u16, u8, u16, u16) {
    let u = unit(ctx, slot as u32);
    (u.state(ctx), u.work_tile(ctx), u.dest_mode(ctx), u.dest(ctx), u.action_arg(ctx))
}

fn handlers(ctx: &Ctx, squad: u32) -> u16 {
    Squad::at(squad).w16(ctx)
}

#[test]
fn workers_are_sent_to_a_field_with_its_storage() {
    for (step, mode, below, extra) in
        [(harvest as fn(&mut Ctx, u32) -> u32, 2, 0, 1), (pick_field, 1, 0, 1), (work_mine, 2, 0x100, 2)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let s = workers(c);
        let (before2, before3) = (order(c, 2), order(c, 3));
        assert_eq!(script(c, step, &[0x2020, 6, s]), YES);
        let want = (5, 0x2020 + below, mode, 6, extra);
        assert_eq!((order(c, 1), order(c, 4)), (want, want));
        assert_eq!((order(c, 2), order(c, 3)), (before2, before3), "at work already, and dead");
        assert_eq!(handlers(c, s), 0xffff);
    }
}

#[test]
fn every_living_unit_shuttles_to_a_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = workers(c);
    house(c, 3, AI, STORE, 0x2020);
    let before = order(c, 3);
    assert_eq!(script(c, shuttle_to_field, &[3, 8, s]), YES);
    for slot in [1, 2, 4] {
        assert_eq!(order(c, slot), (0x14, 0x2020, 2, 8, 1), "unit {slot}");
        assert_eq!(unit(c, slot as u32).order_target(c), 3);
    }
    assert_eq!(order(c, 3), before);
}

#[test]
fn scrap_is_worked_taken_and_dropped() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = workers(c);
    let before = order(c, 2);
    assert_eq!(script(c, work_scrap, &[0x2020, 6, s]), YES);
    assert_eq!((order(c, 1), order(c, 4)), ((0x12, 0x2020, 2, 6, 0), (0x12, 0x2020, 2, 6, 0)));
    assert_eq!((order(c, 2), handlers(c, s)), (before, 5));
    assert_eq!(script(c, take_scrap, &[0x2121, s]), YES);
    for slot in [1, 2, 4] {
        let u = unit(c, slot);
        assert_eq!((u.state(c), u.work_tile(c), u.tile_7e(c)), (0x10, 0x2121, 0x2121), "unit {slot}");
    }
    assert_eq!((unit(c, 3).state(c), handlers(c, s)), (4, 6));
    // With nothing to drop it on nearby, they only stop.
    fill_class(c, 1);
    assert_eq!(script(c, drop_scrap, &[s]), YES);
    assert_eq!([1, 2, 3, 4].map(|i| unit(c, i).state(c)), [2, 2, 4, 2]);
    assert_eq!(handlers(c, s), 7);
}
