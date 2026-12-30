//! Tests of [`super::rally`] (fix C54): the orders, where new units go, and when a point ends.

use super::corner_tile;
use super::deposit::deliver;
use super::events::remove_building;
use super::kind_step::step as building_step;
use super::rally::*;
use super::test_world::*;
use super::traffic::{finish_training, receive_unit};
use crate::bridge::State;
use crate::layout::buildings::{Building, CLAN_BUILDING};
use crate::layout::map::MAP_WIDTH;
use crate::layout::players::player;
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::units::{UnitStats, unit};
use crate::misc::small::set_record;
use crate::multiplayer::commands::run_command;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};
use crate::rules::{Profile, Rules};
use crate::units::building_walk::building_target_step;

const RECORDS: u32 = 0x6f_0000;
const BARRACKS: u8 = 1;
const FARM: u8 = 4;
const AT: u16 = 0x2020;
/// The building with the point, two more of the player's, and one of another player's.
const HOME: u16 = 1;
const OTHER_FARM: u16 = 5;
const HOUSE: u16 = 6;
const THEIRS: u16 = 7;
const THERE: u16 = 0x1030;

/// Something that happens to a building.
type Change = fn(&mut Ctx, Building);

/// `kind` at [`HOME`] with `workers` colonists in slots 1.., and the other buildings.
fn world(kind: u8, workers: u16) -> FlatBackend {
    let mut b = fixed(town());
    let c = &mut b.ctx();
    for clan in 0..4 {
        c.wr32(RECORD_PTRS + clan * 4, RECORDS + clan * 0x20);
    }
    let home = house(c, HOME, HUMAN, kind, AT);
    for slot in 1..=workers {
        member(c, home, slot, 9, AT);
    }
    for (id, owner, kind, tile, slot) in [
        (OTHER_FARM, HUMAN, FARM, 0x0a0a, 20),
        (HOUSE, HUMAN, BARRACKS, 0x0a14, 21),
        (THEIRS, OTHER, BARRACKS, 0x140a, 22),
    ] {
        let h = house(c, id, owner, kind, tile);
        member(c, h, slot, 9, tile);
        stand(c, id, tile);
    }
    stand(c, HOME, AT);
    b
}

/// The order in the record of `clan`, run as the tick does.
fn order(c: &mut Ctx, clan: u8, [command, building, what, value]: [u16; 4]) {
    set_record(c, clan, command, building, what, value, 0);
    run_command(c, clan);
    assert_eq!(c.rd16(RECORDS + clan as u32 * 0x20), 0, "given once");
}

fn set(c: &mut Ctx, what: u16, value: u16) {
    order(c, HUMAN, [SET, HOME, what, value]);
}

fn points(c: &Ctx) -> Vec<Rally> {
    c.state().extra.rally.clone()
}

fn target(c: &Ctx) -> Option<Target> {
    of(c, HOME).map(|r| r.target)
}

/// Where a unit is, where it goes, and into which building.
fn way(c: &Ctx, slot: u16) -> (u16, u16, u16, u8) {
    let u = unit(c, slot as u32);
    (u.tile(c), u.goal(c), u.order_target(c), u.state(c))
}

fn corner(c: &mut Ctx, id: u16) -> u16 {
    corner_tile(c, id, 0, 0) as u16
}

/// The barracks finishes a unit of type 2.
fn train(c: &mut Ctx) {
    UnitStats::at(2).set_recruit_time(c, 3);
    let h = Building::at(HOME as u32);
    h.set_tag(c, 2);
    h.set_training_progress(c, 300);
    h.set_training_active(c, 1);
    h.set_field_7c(c, 0x2828);
    finish_training(c, HOME, 4);
}

/// The farm has the food for a colonist: he gets slot 0, the first free one.
fn grow(c: &mut Ctx) {
    unit(c, 0).set_state(c, 0);
    Building::at(HOME as u32).set_link(c, 5);
    building_step(c, HOME as u32);
    assert_eq!(unit(c, 0).kind(c), 9);
}

fn inside(c: &mut Ctx, id: u16) -> Vec<u16> {
    entries(c, list(Building::at(id as u32))).into_iter().map(|e| e.1).collect()
}

#[test]
fn a_point_is_set_changed_and_cleared_by_its_owner() {
    let mut b = world(BARRACKS, 2);
    let c = &mut b.ctx();
    set(c, TO_TILE, THERE);
    assert_eq!(points(c), [Rally { building: HOME, clan: HUMAN, target: Target::Tile(THERE) }]);
    set(c, TO_TILE, 0x0505);
    order(c, OTHER, [SET, THEIRS, TO_TILE, THERE]);
    order(c, HUMAN, [SET, OTHER_FARM, TO_TILE, THERE]);
    let all = points(c);
    assert_eq!(all.iter().map(|r| (r.building, r.clan)).collect::<Vec<_>>(), [(1, 0), (5, 0), (7, 1)], "in order");
    assert_eq!(target(c), Some(Target::Tile(0x0505)));
    // Another player's order about it does nothing.
    order(c, OTHER, [SET, HOME, TO_TILE, THERE]);
    order(c, OTHER, [CLEAR, HOME, 0, 0]);
    assert_eq!(points(c), all);
    order(c, HUMAN, [CLEAR, HOME, 0, 0]);
    order(c, HUMAN, [CLEAR, HOME, 0, 0]);
    assert_eq!(points(c), all[1..]);
    // The building itself as its target clears it too.
    order(c, HUMAN, [SET, OTHER_FARM, TO_BUILDING, OTHER_FARM]);
    assert_eq!(points(c), all[2..]);
}

#[test]
fn an_order_that_makes_no_sense_does_nothing() {
    let mut b = world(BARRACKS, 2);
    let c = &mut b.ctx();
    house(c, 8, HUMAN, 3, 0x3030);
    house(c, 9, AI, BARRACKS, 0x3034);
    house(c, 10, HUMAN, BARRACKS, 0x3434).set_state(c, 3);
    MAP_WIDTH.set(c, 64);
    let orders = [
        [SET, HOME, TO_TILE, 0x1040],
        [SET, HOME, TO_TILE, 0x4010],
        [SET, HOME, 2, THERE],
        [SET, HOME, TO_BUILDING, 1000],
        [SET, HOME, TO_BUILDING, 99],
        [SET, 1000, TO_TILE, THERE],
        [SET, 99, TO_TILE, THERE],
        [SET, 8, TO_TILE, THERE],
        [SET, 10, TO_TILE, THERE],
        [CLEAR, 0xffff, 0, 0],
    ];
    for o in orders {
        order(c, HUMAN, o);
        assert_eq!(points(c), [], "{o:x?}");
    }
    order(c, AI, [SET, 9, TO_TILE, THERE]);
    assert_eq!(points(c), [], "a computer clan");
}

/// The codes do nothing under `original`, which does not even have the words read.
#[test]
fn without_the_fix_nothing_is_set_and_nobody_goes_anywhere() {
    let mut b = world(FARM, 2);
    b.rules = Rules::from(Profile::Original);
    let c = &mut b.ctx();
    assert!(!run(c, HUMAN, SET, |_| panic!("read")));
    set(c, TO_TILE, THERE);
    assert_eq!(points(c), []);
    // Points from a game of before are kept, and mean nothing.
    c.state_mut().extra.rally = vec![Rally { building: HOME, clan: HUMAN, target: Target::Tile(THERE) }];
    grow(c);
    assert_eq!(inside(c, HOME), [1, 2, 0]);
    Building::at(HOME as u32).set_kind(c, BARRACKS);
    train(c);
    assert_eq!(way(c, 1).1, 0x2828);
}

/// Only a farm sends into a building, and only into one of its own clan.
#[test]
fn a_building_as_the_target() {
    let mut b = world(BARRACKS, 2);
    let c = &mut b.ctx();
    for id in [HOUSE, OTHER_FARM, THEIRS] {
        set(c, TO_BUILDING, id);
        let Some(Target::Tile(t)) = target(c) else { panic!("{:?}", target(c)) };
        let at = corner(c, id);
        let off = [(t & 0xff) as i32 - (at & 0xff) as i32, (t >> 8) as i32 - (at >> 8) as i32];
        assert!(t != at && off.iter().all(|d| d.abs() <= 1), "by the exit of {id}: {t:#x}");
    }
    let mut b = world(FARM, 2);
    let c = &mut b.ctx();
    set(c, TO_BUILDING, HOUSE);
    assert_eq!(target(c), Some(Target::Building { id: HOUSE, tile: 0x0a14 }));
    set(c, TO_BUILDING, THEIRS);
    assert!(matches!(target(c), Some(Target::Tile(_))), "another clan's: the ground there");
    // Nobody's: into it, unless it is being built or falls. For a barracks it is the ground there.
    let h = house(c, HOUSE, NOBODY, BARRACKS, 0x0a14);
    set(c, TO_BUILDING, HOUSE);
    assert_eq!(target(c), Some(Target::Building { id: HOUSE, tile: 0x0a14 }));
    for state in [2, 3] {
        h.set_state(c, state);
        set(c, TO_BUILDING, HOUSE);
        assert!(matches!(target(c), Some(Target::Tile(_))), "state {state}");
    }
    h.set_state(c, 5);
    Building::at(HOME as u32).set_kind(c, BARRACKS);
    set(c, TO_BUILDING, HOUSE);
    assert!(matches!(target(c), Some(Target::Tile(_))), "a barracks");
    Building::at(HOME as u32).set_kind(c, FARM);
    // Nobody goes into a wall; it has no exit either.
    house(c, 8, HUMAN, 9, 0x3030);
    c.wr8(crate::layout::map::TILE_FLAGS_PTR.get(c) + 0x2f2f, 1);
    set(c, TO_BUILDING, 8);
    assert_eq!(target(c), Some(Target::Tile(0x2f30)));
}

#[test]
fn a_trained_unit_goes_to_the_point() {
    let mut b = world(BARRACKS, 2);
    let c = &mut b.ctx();
    train(c);
    assert_eq!(way(c, 1).1, 0x2828, "no point: beside the building");
    set(c, TO_TILE, THERE);
    train(c);
    let door = corner(c, HOME);
    assert_eq!(way(c, 2), (door, THERE, NONE, 2));
    // He was the last one: the building is nobody's, and the point waits.
    assert_eq!(Building::at(HOME as u32).owner(c), NOBODY);
    step(c);
    assert_eq!((points(c).len(), target(c)), (1, None));
}

/// The barracks is empty: its point does nothing, cannot be changed, and counts again for the same clan alone.
#[test]
fn an_empty_building_keeps_its_point_for_its_clan() {
    let empty = || {
        let mut b = world(BARRACKS, 1);
        set(&mut b.ctx(), TO_TILE, THERE);
        train(&mut b.ctx());
        step(&mut b.ctx());
        b
    };
    let kept = [Rally { building: HOME, clan: HUMAN, target: Target::Tile(THERE) }];
    let enter = |c: &mut Ctx, slot: u16, owner: u8| {
        put(c, slot, owner, 9, AT);
        receive_unit(c, HOME as u32, slot, 0);
        assert_eq!(Building::at(HOME as u32).owner(c), owner);
    };
    let mut b = empty();
    let c = &mut b.ctx();
    set(c, TO_TILE, 0x0505);
    order(c, HUMAN, [CLEAR, HOME, 0, 0]);
    order(c, OTHER, [SET, HOME, TO_TILE, 0x0505]);
    step(c);
    assert_eq!((points(c), target(c)), (kept.to_vec(), None));
    enter(c, 11, HUMAN);
    step(c);
    assert_eq!(target(c), Some(Target::Tile(THERE)));
    train(c);
    assert_eq!(way(c, 11).1, THERE, "as before");

    let ends: [(&str, Change); 5] = [
        ("another player's", |c, h| h.set_owner(c, OTHER)),
        ("a computer clan's", |c, h| h.set_owner(c, AI)),
        ("falls", |c, h| h.set_state(c, 3)),
        ("gone", |c, h| h.set_state(c, 0)),
        ("its player left", |c, _| player(HUMAN as u32).set_controller(c, 0)),
    ];
    for (what, change) in ends {
        let mut b = empty();
        let c = &mut b.ctx();
        assert_eq!(points(c), kept);
        change(c, Building::at(HOME as u32));
        step(c);
        assert_eq!(points(c), [], "{what}");
    }
    // The other clan leaves it again: the point does not come back.
    let mut b = empty();
    let c = &mut b.ctx();
    enter(c, 11, OTHER);
    step(c);
    remove_building(c, HOME as u32);
    enter(c, 12, HUMAN);
    step(c);
    assert_eq!(points(c), []);
}

/// Those inside leave but for the last one, when the farm gets a point and when that is changed.
#[test]
fn a_farm_that_gets_a_point_sends_out_all_but_one() {
    let mut b = world(FARM, 4);
    let c = &mut b.ctx();
    // Somebody in it who is no colonist stays, and does not count as the one who keeps the farm.
    let home = Building::at(HOME as u32);
    member(c, home, 10, 2, AT);
    set(c, TO_TILE, THERE);
    let door = corner(c, HOME);
    for slot in 1..4 {
        assert_eq!((way(c, slot), unit(c, slot as u32).on_map(c)), ((door, THERE, NONE, 2), 1), "{slot}");
    }
    assert_eq!((inside(c, HOME), home.owner(c)), (vec![4, 10], HUMAN));
    // Changed: nobody is left to go, and those on their way do not turn.
    set(c, TO_BUILDING, HOUSE);
    assert_eq!((inside(c, HOME), way(c, 1).1, way(c, 4).2), (vec![4, 10], THERE, NONE));
    // Those who came in since then go as well, but for the last (the owner's answer).
    member(c, home, 11, 9, AT);
    member(c, home, 12, 9, AT);
    set(c, TO_TILE, 0x0505);
    assert_eq!((inside(c, HOME), way(c, 4).1, way(c, 11).1), (vec![10, 12], 0x0505, 0x0505));
    order(c, HUMAN, [CLEAR, HOME, 0, 0]);
    assert_eq!(inside(c, HOME), [10, 12]);

    // One inside: he stays.
    let mut b = world(FARM, 1);
    let c = &mut b.ctx();
    set(c, TO_TILE, THERE);
    assert_eq!((inside(c, HOME), points(c).len()), (vec![1], 1));

    // Into a building, all of them.
    let mut b = world(FARM, 3);
    let c = &mut b.ctx();
    set(c, TO_BUILDING, HOUSE);
    assert_eq!((inside(c, HOME), way(c, 1).2, way(c, 2).2), (vec![3], HOUSE, HOUSE));

    // An order that sets nothing sends nobody out, and only a farm does.
    let mut b = world(FARM, 3);
    let c = &mut b.ctx();
    set(c, TO_BUILDING, 99);
    order(c, OTHER, [SET, HOME, TO_TILE, THERE]);
    assert_eq!(inside(c, HOME), [1, 2, 3]);
    let mut b = world(BARRACKS, 3);
    let c = &mut b.ctx();
    set(c, TO_TILE, THERE);
    assert_eq!(inside(c, HOME), [1, 2, 3]);
}

#[test]
fn a_farm_with_a_point_sends_each_new_colonist_there_at_once() {
    let mut b = world(FARM, 2);
    let c = &mut b.ctx();
    grow(c);
    assert_eq!(inside(c, HOME), [1, 2, 0], "no point: he stays inside");
    let mut b = world(FARM, 2);
    let c = &mut b.ctx();
    set(c, TO_TILE, THERE);
    grow(c);
    let door = corner(c, HOME);
    assert_eq!((inside(c, HOME), way(c, 0)), (vec![2], (door, THERE, NONE, 2)), "he, not one from before");
    assert_eq!(unit(c, 0).on_map(c), 1);
    set(c, TO_BUILDING, HOUSE);
    grow(c);
    assert_eq!((inside(c, HOME), way(c, 0).2, way(c, 0).3), (vec![2], HOUSE, 0xd));
}

/// The one a full farm sends out for a delivery goes there; the one called out by a double click does not.
#[test]
fn a_full_farm_sends_there_and_a_double_click_does_not() {
    let mut b = world(FARM, 1);
    let c = &mut b.ctx();
    set(c, TO_TILE, THERE);
    // The others came in by hand.
    for slot in 2..=8 {
        member(c, Building::at(HOME as u32), slot, 9, AT);
    }
    deliver(c, 1, 1, HUMAN, HOME);
    assert_eq!((inside(c, HOME).len(), way(c, 1).1), (7, THERE));
    order(c, HUMAN, [0x21, HOME, 0, 0]);
    assert_eq!(inside(c, HOME).len(), 6);
    assert_eq!(way(c, 2).1, Building::at(HOME as u32).field_7c(c));
    assert_ne!(way(c, 2).1, THERE);
    remove_building(c, HOME as u32);
    assert_ne!(way(c, 3).1, THERE);
}

/// The new colonist on his way into [`HOUSE`], put before its door, and what becomes of him there.
fn arrive(c: &mut Ctx) -> u8 {
    grow(c);
    assert_eq!(way(c, 0).2, HOUSE);
    let u = unit(c, 0);
    u.set_tile(c, 0x0a14);
    u.set_next_tile(c, 0x0a14);
    building_target_step(c, 0);
    u.state(c)
}

#[test]
fn a_colonist_goes_in_waits_at_a_full_one_and_takes_an_empty_one_over() {
    let mut b = world(FARM, 2);
    let c = &mut b.ctx();
    set(c, TO_BUILDING, HOUSE);
    assert_eq!((arrive(c), inside(c, HOUSE)), (0xe, vec![21, 0]));

    let mut b = world(FARM, 2);
    let c = &mut b.ctx();
    set(c, TO_BUILDING, HOUSE);
    let h = Building::at(HOUSE as u32);
    for slot in 30..37 {
        member(c, h, slot, 9, 0x0a14);
    }
    assert_eq!((arrive(c), inside(c, HOUSE).len()), (7, 8), "he waits");
    assert_eq!((unit(c, 0).on_map(c), points(c).len()), (1, 1), "and the point stays");

    let mut b = world(FARM, 2);
    let c = &mut b.ctx();
    set(c, TO_BUILDING, HOUSE);
    let h = house(c, HOUSE, NOBODY, BARRACKS, 0x0a14);
    assert_eq!((arrive(c), h.owner(c), inside(c, HOUSE)), (0xe, HUMAN, vec![0]));

    // Nobody's already when it becomes the target.
    let mut b = world(FARM, 1);
    let c = &mut b.ctx();
    let h = house(c, HOUSE, NOBODY, BARRACKS, 0x0a14);
    set(c, TO_BUILDING, HOUSE);
    assert_eq!((arrive(c), h.owner(c), inside(c, HOUSE)), (0xe, HUMAN, vec![0]));
}

#[test]
fn a_target_that_is_gone_or_another_clans_ends_the_point() {
    let changes: [(&str, Change); 6] = [
        ("gone", |c, h| h.set_state(c, 0)),
        ("falling", |c, h| h.set_state(c, 3)),
        ("being built again", |c, h| h.set_state(c, 2)),
        ("another in its place", |c, h| h.set_tile(c, 0x0b14)),
        ("another player's", |c, h| h.set_owner(c, OTHER)),
        ("a computer clan's", |c, h| h.set_owner(c, AI)),
    ];
    for (what, change) in changes {
        let mut b = world(FARM, 2);
        let c = &mut b.ctx();
        set(c, TO_BUILDING, HOUSE);
        change(c, Building::at(HOUSE as u32));
        step(c);
        assert_eq!(points(c).len(), 1, "{what}: seen when a unit comes out");
        grow(c);
        let beside = Building::at(HOME as u32).field_7c(c);
        let door = corner(c, HOME);
        assert_eq!((way(c, 0), inside(c, HOME)), ((door, beside, NONE, 2), vec![2]), "{what}");
        assert_eq!(points(c), [], "{what}");
        grow(c);
        assert_eq!(inside(c, HOME), [2, 0], "{what}: from then on as without a point");
    }
}

#[test]
fn a_building_that_falls_or_changes_hands_loses_its_point() {
    let changes: [(&str, Change); 5] = [
        ("collapse", |c, _| super::lifecycle::collapse(c, HOME, HUMAN)),
        ("gone", |c, h| h.set_state(c, 0)),
        ("another player's", |c, h| h.set_owner(c, OTHER)),
        ("a computer clan's", |c, h| h.set_owner(c, AI)),
        ("its player left", |c, _| player(HUMAN as u32).set_controller(c, 0)),
    ];
    for (what, change) in changes {
        let mut b = world(BARRACKS, 1);
        let c = &mut b.ctx();
        CLAN_BUILDING.set(c, HUMAN as u32, HOME);
        set(c, TO_TILE, THERE);
        order(c, OTHER, [SET, THEIRS, TO_TILE, THERE]);
        step(c);
        assert_eq!(points(c).len(), 2, "{what}");
        change(c, Building::at(HOME as u32));
        step(c);
        assert_eq!(points(c).iter().map(|r| r.building).collect::<Vec<_>>(), [THEIRS], "{what}");
    }
}

/// With the fix on and no point, a game is the one of before.
#[test]
fn no_point_no_difference() {
    let play = |profile: Profile| -> State {
        let mut b = world(FARM, 2);
        b.rules = profile.into();
        let c = &mut b.ctx();
        grow(c);
        for _ in 0..7 {
            deliver(c, 1, 1, HUMAN, HOME);
        }
        Building::at(HOME as u32).set_kind(c, BARRACKS);
        train(c);
        step(c);
        c.state().clone()
    };
    assert!(play(Profile::Fixed) == play(Profile::Original));
}
