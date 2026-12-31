//! Tests of [`super::queue`] (fix C56): the orders, who trains what and when, what it costs, and when a queue ends.

use super::events::{claim_clan_slot, remove_building};
use super::kind_step::step as building_step;
use super::lifecycle::collapse;
use super::queue::*;
use super::rally;
use super::test_world::*;
use super::traffic::receive_unit;
use crate::groups::{self, List};
use crate::layout::buildings::{Building, ClanList};
use crate::layout::misc::SELECTION_BYTE;
use crate::layout::players::player;
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::units::{UnitStats, unit};
use crate::misc::small::set_record;
use crate::multiplayer::commands::run_command;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};
use crate::rules::{Profile, Rules};

const RECORDS: u32 = 0x6f_0000;
const BARRACKS: u8 = 1;
const SANCTUARY: u8 = 2;
/// Two barracks of the player, his sanctuary, and a barracks of another player and of a computer clan.
const HOME: u16 = 1;
const SECOND: u16 = 5;
const HOLY: u16 = 6;
const THEIRS: u16 = 7;
const MACHINES: u16 = 8;
const AT: u16 = 0x2020;
const SOLDIER: u16 = 0;
const FIREMAN: u16 = 1;
const CAPTAIN: u16 = 2;
const DRUID: u16 = 5;

/// Something that happens to a building.
type Change = fn(&mut Ctx, Building);

/// The buildings with three colonists each and stock for all; every unit costs 10 food and takes three steps.
fn world() -> FlatBackend {
    let mut b = fixed(town());
    let c = &mut b.ctx();
    for clan in 0..4 {
        c.wr32(RECORD_PTRS + clan * 4, RECORDS + clan * 0x20);
    }
    let all = [
        (HOME, HUMAN, BARRACKS, AT),
        (SECOND, HUMAN, BARRACKS, 0x0a0a),
        (HOLY, HUMAN, SANCTUARY, 0x0a14),
        (THEIRS, OTHER, BARRACKS, 0x140a),
        (MACHINES, AI, BARRACKS, 0x1414),
    ];
    for (n, (id, owner, kind, tile)) in (0..).zip(all) {
        let h = house(c, id, owner, kind, tile);
        for slot in 1..=3 {
            member(c, h, n * 10 + slot, 9, tile);
        }
        stand(c, id, tile);
        let list = List::Clan(ClanList::of(owner, kind));
        groups::reset(c, list, 4);
        for &u in makes(kind) {
            groups::add(c, list, 6, u as u16);
        }
        stock_up(c, owner, 500, 500, 500);
    }
    for kind in 0..=8 {
        let s = UnitStats::at(kind);
        s.set_recruit_time(c, 5);
        s.set_cost_potato(c, 10);
        s.set_cost_rock(c, 0);
        s.set_cost_piece(c, 0);
    }
    b
}

/// The order in the record of `clan`, run as the tick does.
fn order(c: &mut Ctx, clan: u8, [command, x, y, z]: [u16; 4]) {
    set_record(c, clan, command, x, y, z, 0);
    run_command(c, clan);
    assert_eq!(c.rd16(RECORDS + clan as u32 * 0x20), 0, "given once");
}

fn add(c: &mut Ctx, id: u16, unit: u16) {
    order(c, HUMAN, [ADD, id, unit, 0]);
}

fn repeat(c: &mut Ctx, on: u16) {
    order(c, HUMAN, [REPEAT, BARRACKS as u16, on, 0]);
}

fn by_hand(c: &mut Ctx, id: u16, unit: u16) {
    claim_clan_slot(c, id);
    order(c, HUMAN, [0x11, unit, 0, 0]);
}

/// What waits for the player's barracks.
fn waits(c: &Ctx) -> Vec<u8> {
    of(c, HUMAN, BARRACKS).map_or(vec![], |q| q.units.clone())
}

fn trains(c: &mut Ctx) -> Vec<(u16, u8)> {
    in_training(c, HUMAN, BARRACKS)
}

fn food(c: &Ctx) -> u16 {
    stocks(c, HUMAN).0
}

/// The training in `id` ends in this step, and what is free takes the next order.
fn finish(c: &mut Ctx, id: u16) {
    let h = Building::at(id as u32);
    assert_eq!(h.training_active(c), 1);
    h.set_training_progress(c, 500);
    building_step(c, id as u32);
    rally::step(c);
    step(c);
}

fn inside(c: &mut Ctx, id: u16) -> usize {
    entries(c, list(Building::at(id as u32))).len()
}

/// Only the last one is left in `id`.
fn leave_one(c: &mut Ctx, id: u16) {
    let l = Building::at(id as u32).members();
    while groups::len(c, l) > 1 {
        groups::remove_at(c, l, 0);
    }
}

#[test]
fn two_buildings_share_a_queue() {
    let mut b = world();
    let c = &mut b.ctx();
    // The first one starts where it was ordered; the rest waits, and the other barracks takes the next.
    for u in [SOLDIER, FIREMAN, CAPTAIN, SOLDIER] {
        add(c, SECOND, u);
    }
    assert_eq!((trains(c), waits(c)), (vec![(SECOND, 0)], vec![1, 2, 0]));
    step(c);
    assert_eq!((trains(c), waits(c)), (vec![(HOME, 1), (SECOND, 0)], vec![2, 0]));
    step(c);
    assert_eq!(waits(c), [2, 0], "both are busy");
    finish(c, SECOND);
    assert_eq!((trains(c), waits(c)), (vec![(HOME, 1), (SECOND, 2)], vec![0]));
    assert_eq!(unit(c, 11).kind(c), 0, "a soldier came out");
    // The sanctuary has its own, and so has the other player.
    add(c, HOLY, DRUID);
    add(c, HOLY, DRUID);
    order(c, OTHER, [ADD, THEIRS, FIREMAN, 0]);
    order(c, OTHER, [ADD, THEIRS, FIREMAN, 0]);
    step(c);
    assert_eq!(waits(c), [0]);
    let keys: Vec<_> = c.state().extra.queues.iter().map(|q| (q.clan, q.kind, q.units.clone())).collect();
    assert_eq!(keys, [(HUMAN, 1, vec![0]), (HUMAN, 2, vec![5]), (OTHER, 1, vec![1])], "in order");
    assert_eq!(Building::at(MACHINES as u32).training_active(c), 0);
}

#[test]
fn a_unit_is_paid_when_its_training_starts() {
    let mut b = world();
    let c = &mut b.ctx();
    for _ in 0..4 {
        add(c, HOME, SOLDIER);
    }
    assert_eq!(food(c), 490);
    step(c);
    assert_eq!((food(c), waits(c).len()), (480, 2));
    // Taken out: nothing to give back. The one in training stays.
    order(c, HUMAN, [TAKE_OUT, 1, 0, SOLDIER]);
    order(c, HUMAN, [TAKE_OUT, 1, 0, SOLDIER]);
    order(c, HUMAN, [TAKE_OUT, 1, 0, SOLDIER]);
    assert_eq!((food(c), waits(c).len(), trains(c).len()), (480, 0, 2));
    finish(c, HOME);
    finish(c, SECOND);
    assert_eq!((food(c), trains(c)), (480, vec![]));
}

#[test]
fn it_waits_for_stock_in_order() {
    let mut b = world();
    let c = &mut b.ctx();
    UnitStats::at(CAPTAIN as u32).set_cost_piece(c, 50);
    stock_up(c, HUMAN, 100, 0, 49);
    add(c, HOME, CAPTAIN);
    add(c, HOME, SOLDIER);
    step(c);
    assert_eq!((trains(c), waits(c), stocks(c, HUMAN)), (vec![], vec![2, 0], (100, 0, 49)), "nobody overtakes");
    stock_up(c, HUMAN, 100, 0, 50);
    step(c);
    assert_eq!((trains(c), waits(c), stocks(c, HUMAN)), (vec![(HOME, 2), (SECOND, 0)], vec![], (80, 0, 0)));
}

#[test]
fn it_waits_while_only_one_is_inside() {
    let mut b = world();
    let c = &mut b.ctx();
    for id in [HOME, SECOND] {
        leave_one(c, id);
    }
    add(c, HOME, SOLDIER);
    assert_eq!(trains(c), [(HOME, 0)], "on an empty queue the last one will do");
    add(c, HOME, FIREMAN);
    step(c);
    assert_eq!((trains(c), waits(c)), (vec![(HOME, 0)], vec![1]), "not for one that waits");
    finish(c, HOME);
    let h = Building::at(HOME as u32);
    assert_eq!((h.owner(c), waits(c)), (NOBODY, vec![1]));
    // One comes in, and another.
    put(c, 31, HUMAN, 9, 0x0a0a);
    receive_unit(c, SECOND as u32, 31, 0);
    step(c);
    assert_eq!((trains(c), waits(c)), (vec![(SECOND, 1)], vec![]));
    // While they wait, an order by hand does not jump the queue, nor take the last one.
    let mut b = world();
    let c = &mut b.ctx();
    stock_up(c, HUMAN, 0, 0, 0);
    add(c, HOME, SOLDIER);
    leave_one(c, HOME);
    leave_one(c, SECOND);
    stock_up(c, HUMAN, 100, 0, 0);
    by_hand(c, HOME, CAPTAIN);
    add(c, HOME, FIREMAN);
    step(c);
    assert_eq!((trains(c), waits(c), food(c)), (vec![], vec![0, 2, 1], 100));
}

/// Healed in a sanctuary: units inside that cannot be trained.
#[test]
fn only_colonists_count() {
    let mut b = world();
    let c = &mut b.ctx();
    let h = Building::at(HOLY as u32);
    leave_one(c, HOLY);
    let l = h.members();
    groups::remove_at(c, l, 0);
    member(c, h, 40, 2, 0x0a14);
    member(c, h, 41, 2, 0x0a14);
    add(c, HOLY, DRUID);
    step(c);
    assert_eq!((h.training_active(c), of(c, HUMAN, SANCTUARY).unwrap().units.len()), (0, 1));
    member(c, h, 42, 9, 0x0a14);
    step(c);
    assert_eq!(h.training_active(c), 0);
    member(c, h, 43, 9, 0x0a14);
    step(c);
    assert_eq!(h.training_active(c), 1);
}

#[test]
fn without_a_queue_an_order_by_hand_is_the_originals() {
    let mut b = world();
    let c = &mut b.ctx();
    leave_one(c, HOME);
    by_hand(c, HOME, SOLDIER);
    by_hand(c, SECOND, SOLDIER);
    by_hand(c, SECOND, SOLDIER);
    assert_eq!((trains(c).len(), food(c)), (2, 480), "refused while it trains");
    assert_eq!(c.state().extra.queues, []);
    // On an empty queue too, and it is the last unit from then on.
    finish(c, SECOND);
    add(c, SECOND, SOLDIER);
    finish(c, SECOND);
    assert_eq!((of(c, HUMAN, BARRACKS).unwrap().last, inside(c, SECOND)), (Some(0), 1));
    by_hand(c, SECOND, CAPTAIN);
    assert_eq!(trains(c), [(HOME, 0), (SECOND, 2)]);
    by_hand(c, SECOND, FIREMAN);
    assert_eq!((waits(c), of(c, HUMAN, BARRACKS).unwrap().last), (vec![], Some(2)));
}

/// In a network game an order runs some turns after the click (fix C55), and another building may be selected by then.
#[test]
fn a_late_order_by_hand_trains_only_what_the_building_offers() {
    let mut b = world();
    let c = &mut b.ctx();
    // The sanctuary has a queue that is used and empty: the order is the queue's to run.
    add(c, HOLY, DRUID);
    finish(c, HOLY);
    assert!(of(c, HUMAN, SANCTUARY).is_some_and(|q| q.units.is_empty()));
    SELECTION_BYTE.set(c, 1);
    c.state_mut().ahead.begin(true, 3);
    assert!(crate::multiplayer::ahead::on(c));
    let before = food(c);
    by_hand(c, HOLY, SOLDIER);
    assert_eq!((in_training(c, HUMAN, SANCTUARY), food(c)), (vec![], before));
    by_hand(c, HOLY, DRUID);
    assert_eq!(in_training(c, HUMAN, SANCTUARY), [(HOLY, DRUID as u8)]);
}

#[test]
fn repeat_goes_on_with_the_last_unit() {
    let mut b = world();
    let c = &mut b.ctx();
    add(c, HOME, SOLDIER);
    add(c, HOME, CAPTAIN);
    step(c);
    finish(c, HOME);
    assert_eq!(trains(c), [(SECOND, 2)], "off at first");
    repeat(c, 1);
    step(c);
    assert_eq!((trains(c), waits(c), food(c)), (vec![(HOME, 2), (SECOND, 2)], vec![], 470));
    repeat(c, 2);
    assert!(of(c, HUMAN, BARRACKS).unwrap().repeat, "neither on nor off");
    // What is ordered comes first, and is the last unit then.
    add(c, HOME, FIREMAN);
    finish(c, SECOND);
    assert_eq!(trains(c), [(HOME, 2), (SECOND, 1)]);
    // It leaves the last colonist alone too: one was trained in the first, and two in the other.
    finish(c, SECOND);
    assert_eq!((trains(c), inside(c, SECOND)), (vec![(HOME, 2)], 1));
    // No stock: it waits.
    member(c, Building::at(SECOND as u32), 31, 9, 0x0a0a);
    stock_up(c, HUMAN, 9, 0, 0);
    step(c);
    assert_eq!(trains(c).len(), 1);
    stock_up(c, HUMAN, 10, 0, 0);
    step(c);
    assert_eq!(trains(c), [(HOME, 2), (SECOND, 1)]);
    stock_up(c, HUMAN, 100, 0, 0);
    repeat(c, 0);
    finish(c, HOME);
    member(c, Building::at(HOME as u32), 32, 9, AT);
    member(c, Building::at(HOME as u32), 33, 9, AT);
    step(c);
    assert_eq!((trains(c), food(c)), (vec![(SECOND, 1)], 100));
}

/// Nothing was queued yet: what is in training is the last unit. And with nothing at all it waits for an order.
#[test]
fn repeat_on_before_there_is_a_queue() {
    let mut b = world();
    let c = &mut b.ctx();
    by_hand(c, HOME, CAPTAIN);
    repeat(c, 1);
    step(c);
    assert_eq!(trains(c), [(HOME, 2), (SECOND, 2)]);

    let mut b = world();
    let c = &mut b.ctx();
    repeat(c, 1);
    step(c);
    assert_eq!((trains(c), of(c, HUMAN, BARRACKS).unwrap().repeat), (vec![], true));
    repeat(c, 0);
    assert_eq!(c.state().extra.queues, [], "nothing to keep");
}

#[test]
fn a_unit_is_taken_out_where_it_is_by_now() {
    let take = |place: u16, unit: u16| {
        let mut b = world();
        let c = &mut b.ctx();
        stock_up(c, HUMAN, 0, 0, 0);
        for u in [SOLDIER, FIREMAN, SOLDIER, CAPTAIN] {
            add(c, HOME, u);
        }
        order(c, OTHER, [TAKE_OUT, 1, 0, SOLDIER]);
        order(c, HUMAN, [TAKE_OUT, 1, place, unit]);
        waits(c)
    };
    assert_eq!(take(0, SOLDIER), [1, 0, 2]);
    assert_eq!(take(2, SOLDIER), [0, 1, 2]);
    // The queue moved on by one or two since the click.
    assert_eq!(take(3, SOLDIER), [0, 1, 2]);
    assert_eq!(take(0xffff, CAPTAIN), [0, 1, 0]);
    // It is in training by now.
    assert_eq!(take(0, FIREMAN), [0, 1, 0, 2]);
    assert_eq!(take(2, CAPTAIN), [0, 1, 0, 2]);
    assert_eq!(take(3, 0x100), [0, 1, 0, 2]);
}

#[test]
fn an_order_that_makes_no_sense_does_nothing() {
    let mut b = world();
    let c = &mut b.ctx();
    house(c, 9, HUMAN, 5, 0x3030);
    house(c, 10, HUMAN, BARRACKS, 0x3034).set_state(c, 3);
    house(c, 11, NOBODY, BARRACKS, 0x3434);
    // The clan does not know the captain yet.
    let l = List::Clan(ClanList::of(HUMAN, BARRACKS));
    groups::reset(c, l, 4);
    [SOLDIER, FIREMAN].iter().for_each(|&u| groups::add(c, l, 6, u));
    let orders = [
        [ADD, HOME, CAPTAIN, 0],
        [ADD, HOME, DRUID, 0],
        [ADD, HOME, 9, 0],
        [ADD, HOME, 0x100, 0],
        [ADD, HOME, 0xffff, 0],
        [ADD, THEIRS, SOLDIER, 0],
        [ADD, MACHINES, SOLDIER, 0],
        [ADD, 9, 0xb, 0],
        [ADD, 10, SOLDIER, 0],
        [ADD, 11, SOLDIER, 0],
        [ADD, 99, SOLDIER, 0],
        [ADD, 1000, SOLDIER, 0],
        [ADD, 0xffff, SOLDIER, 0],
        [TAKE_OUT, 1, 0, 0],
        [TAKE_OUT, 0xffff, 0, 0],
        [REPEAT, 1, 2, 0],
        [REPEAT, 5, 1, 0],
        [REPEAT, 0x10, 1, 0],
        [REPEAT, 0x101, 1, 0],
        [REPEAT, 0xffff, 1, 0],
    ];
    for o in orders {
        order(c, HUMAN, o);
        assert_eq!(c.state().extra.queues, [], "{o:x?}");
    }
    order(c, AI, [ADD, MACHINES, SOLDIER, 0]);
    order(c, AI, [REPEAT, 1, 1, 0]);
    assert_eq!(c.state().extra.queues, [], "a computer clan");
    assert_eq!((trains(c), food(c)), (vec![], 500));
}

#[test]
fn a_queue_has_an_end() {
    let mut b = world();
    let c = &mut b.ctx();
    stock_up(c, HUMAN, 0, 0, 0);
    for i in 0..MOST as u16 + 5 {
        add(c, HOME, i % 2);
    }
    by_hand(c, HOME, CAPTAIN);
    assert_eq!((waits(c).len(), waits(c)[MOST - 1]), (MOST, 1));
    order(c, HUMAN, [TAKE_OUT, 1, 0, SOLDIER]);
    add(c, HOME, CAPTAIN);
    assert_eq!((waits(c).len(), waits(c)[MOST - 1]), (MOST, 2));
}

/// A building that falls takes with it what it trained; the queue goes on in the other, and goes with the last one.
#[test]
fn a_building_that_falls_or_changes_hands() {
    let changes: [(&str, Change); 5] = [
        ("collapse", |c, b| collapse(c, b.index as u16, HUMAN)),
        ("gone", |c, b| b.set_state(c, 0)),
        ("being built anew", |c, b| b.set_state(c, 2)),
        ("another player's", |c, b| b.set_owner(c, OTHER)),
        ("a computer clan's", |c, b| b.set_owner(c, AI)),
    ];
    for (what, change) in changes {
        let mut b = world();
        let c = &mut b.ctx();
        for u in [SOLDIER, FIREMAN, CAPTAIN] {
            add(c, HOME, u);
        }
        step(c);
        change(c, Building::at(HOME as u32));
        step(c);
        assert_eq!((trains(c), waits(c)), (vec![(SECOND, 1)], vec![2]), "{what}");
        finish(c, SECOND);
        assert_eq!((trains(c), waits(c)), (vec![(SECOND, 2)], vec![]), "{what}");
        add(c, SECOND, SOLDIER);
        add(c, HOLY, DRUID);
        change(c, Building::at(SECOND as u32));
        step(c);
        assert!(of(c, HUMAN, BARRACKS).is_none(), "{what}");
        assert!(of(c, HUMAN, SANCTUARY).is_some(), "{what}");
    }
}

/// Called out by a double click: nobody is in the barracks, and its clan comes back.
#[test]
fn a_queue_outlives_empty_buildings() {
    let mut b = world();
    let c = &mut b.ctx();
    Building::at(SECOND as u32).set_state(c, 0);
    stock_up(c, HUMAN, 0, 0, 0);
    add(c, HOME, FIREMAN);
    (0..3).for_each(|_| _ = remove_building(c, HOME as u32));
    let h = Building::at(HOME as u32);
    assert_eq!(h.owner(c), NOBODY);
    stock_up(c, HUMAN, 100, 0, 0);
    step(c);
    assert_eq!((waits(c), trains(c)), (vec![1], vec![]));
    // It can still be changed.
    repeat(c, 1);
    assert!(of(c, HUMAN, BARRACKS).unwrap().repeat);
    for slot in [31, 32] {
        put(c, slot, HUMAN, 9, AT);
        receive_unit(c, HOME as u32, slot, 0);
    }
    step(c);
    assert_eq!((waits(c), trains(c)), (vec![], vec![(HOME, 1)]));
}

#[test]
fn a_player_who_leaves_takes_his_queues_along() {
    let mut b = world();
    let c = &mut b.ctx();
    for clan in [HUMAN, OTHER] {
        let id = if clan == HUMAN { HOME } else { THEIRS };
        (0..4).for_each(|_| order(c, clan, [ADD, id, SOLDIER, 0]));
    }
    player(OTHER as u32).set_controller(c, 0);
    step(c);
    assert_eq!(c.state().extra.queues.iter().map(|q| q.clan).collect::<Vec<_>>(), [HUMAN]);
    let before = stocks(c, OTHER);
    let h = Building::at(THEIRS as u32);
    h.set_training_progress(c, 500);
    building_step(c, THEIRS as u32);
    step(c);
    assert_eq!((h.training_active(c), stocks(c, OTHER)), (0, before));
    // An empty building does not keep it.
    Building::at(HOME as u32).set_owner(c, NOBODY);
    player(HUMAN as u32).set_controller(c, 0);
    step(c);
    assert_eq!(c.state().extra.queues, []);
}

#[test]
fn a_queued_unit_goes_to_the_rally_point() {
    let mut b = world();
    let c = &mut b.ctx();
    order(c, HUMAN, [rally::SET, SECOND, rally::TO_TILE, 0x1030]);
    add(c, HOME, SOLDIER);
    add(c, HOME, SOLDIER);
    step(c);
    finish(c, HOME);
    finish(c, SECOND);
    assert_ne!(unit(c, 1).goal(c), 0x1030);
    assert_eq!((unit(c, 11).kind(c), unit(c, 11).goal(c)), (0, 0x1030));
}

/// The codes do nothing under `original`, which does not even have the words read.
#[test]
fn without_the_fix_there_is_no_queue() {
    let mut b = world();
    b.rules = Rules::from(Profile::Original);
    let c = &mut b.ctx();
    for command in [ADD, TAKE_OUT, REPEAT, 0x11] {
        assert!(!run(c, HUMAN, command, |_| panic!("read")));
    }
    add(c, HOME, SOLDIER);
    // One from a game of before is kept, and means nothing.
    let q = Queue { clan: HUMAN, kind: BARRACKS, units: vec![0], last: Some(1), repeat: true };
    c.state_mut().extra.queues = vec![q.clone()];
    step(c);
    assert!(of(c, HUMAN, BARRACKS).is_none());
    assert_eq!((trains(c), &c.state().extra.queues), (vec![], &vec![q]));
    by_hand(c, HOME, CAPTAIN);
    assert_eq!(trains(c), [(HOME, 2)]);
    [HOME, SECOND].iter().for_each(|&id| Building::at(id as u32).set_state(c, 0));
    step(c);
    assert_eq!(c.state().extra.queues.len(), 1);
}

/// With the fix on and no queue, a game is the one of before.
#[test]
fn no_queue_no_difference() {
    let play = |profile: Profile| {
        let mut b = world();
        b.rules = profile.into();
        let c = &mut b.ctx();
        for u in [SOLDIER, CAPTAIN, FIREMAN] {
            by_hand(c, HOME, u);
            step(c);
            finish(c, HOME);
        }
        assert_eq!(Building::at(HOME as u32).owner(c), NOBODY);
        by_hand(c, HOME, SOLDIER);
        c.state().clone()
    };
    assert!(play(Profile::Fixed) == play(Profile::Original));
}
