//! Fix C57: the numbers of the dead, given to others while an order is on its way.

use super::*;
use crate::buildings::founding::found;
use crate::buildings::test_world::*;
use crate::layout::buildings::{Building, BuildingType, CLAN_BUILDING};
use crate::layout::map::TERRAIN_MARKERS;
use crate::layout::units::unit as unit_at;
use crate::lists;
use crate::misc::small::set_record;
use crate::multiplayer::ahead::exchange;
use crate::multiplayer::ahead_tests::{arrives, block, game, theirs};
use crate::multiplayer::commands::run_command;
use crate::multiplayer::fake_net::Fake;
use crate::multiplayer::stale::BUILDING;
use crate::multiplayer::{GATE_WORD, run_gate};
use crate::port::Mem;
use crate::port::testing::FlatBackend;
use crate::rules::{Profile, Rules};
use crate::savegame::extra::Extra;
use crate::units::init::spawn;

const MINE: u16 = 10;
const AIM: u16 = 11;
const HOUSE: u16 = 3;
const IDLE: u8 = 7;
/// A type of building that is no wall.
const KIND: u8 = 1;

/// What happens while the order is on its way.
type Between = fn(&mut Ctx);

/// The player orders in turn 0, N is 2; `between` comes after turn `when`. The town when the order has been run.
fn play(command: [u16; 5], when: u32, between: Between) -> FlatBackend {
    let net = Fake::default();
    let mut b = game(&net, 2);
    let c = &mut b.ctx();
    house(c, HOUSE, OTHER, KIND, 0x2020);
    // All the numbers below that of the target are taken.
    (0..MINE).for_each(|i| {
        put(c, i, OTHER, 1, 0x0101 + i * 0x100);
    });
    put(c, MINE, HUMAN, 1, 0x0c05);
    put(c, AIM, OTHER, 1, 0x0c0a);
    lists::walk::add_to_list(c, MINE, HUMAN);
    arrives(&net, [theirs(0, &[[0; 6]; 3])]);
    for turn in 0..3 {
        c.state_mut().ahead.open();
        if turn == 0 {
            let [a, x, y, z, w] = command;
            set_record(c, HUMAN, a, x, y, z, w);
        }
        assert!(exchange(c));
        run_command(c, HUMAN);
        if turn == when {
            between(c);
        }
    }
    b
}

fn state(b: &mut FlatBackend) -> u8 {
    unit_at(&b.ctx(), MINE as u32).state(&b.ctx())
}

/// The target dies and leaves the map at once; the next unit made gets its number.
fn another_unit(c: &mut Ctx) {
    unit_at(c, AIM as u32).set_state(c, 0);
    assert_eq!(spawn(c, 0x0c0c, 1, 1, OTHER) as u16, AIM);
}

fn another_house(c: &mut Ctx) {
    (0..HOUSE as u32).for_each(|i| Building::at(i).set_state(c, 4));
    Building::at(HOUSE as u32).set_state(c, 0);
    let t = BuildingType::at(KIND as u32);
    t.set_field_08(c, 0);
    t.set_field_0a(c, 0);
    assert_eq!(found(c, 0x2828, KIND, OTHER) as u16, HOUSE);
    Building::at(HOUSE as u32).set_owner(c, OTHER);
}

#[test]
fn an_attack_does_not_go_to_the_next_one_with_the_number() {
    let attack = [0xe, UNIT, AIM, 0, 0];
    assert_ne!(state(&mut play(attack, 0, |_| {})), IDLE, "the one that was clicked");
    for when in 0..2 {
        assert_eq!(state(&mut play(attack, when, another_unit)), IDLE, "made in turn {when}");
    }
    let attack = [0xe, BUILDING, HOUSE, 0, 0];
    assert_ne!(state(&mut play(attack, 0, |_| {})), IDLE);
    assert_eq!(state(&mut play(attack, 0, another_house)), IDLE);
}

#[test]
fn without_the_fix_and_without_a_network_game_nobody_is_remembered() {
    let net = Fake::default();
    let mut b = game(&net, 2);
    spawn(&mut b.ctx(), 0x0c0c, 1, 1, OTHER);
    assert_eq!(b.state.extra.born.len(), 1);
    b.state.extra = Extra::default();
    b.rules = Rules::default();
    spawn(&mut b.ctx(), 0x0c0d, 1, 1, OTHER);
    b.rules = Rules::from(Profile::Fixed);
    b.state.ahead.end();
    spawn(&mut b.ctx(), 0x0c0e, 1, 1, OTHER);
    assert_eq!(b.state.extra, Extra::default());
}

/// Who is made in a turn after the orders is seen by the next click; who is made before them, by a computer clan, too.
#[test]
fn a_click_is_for_what_the_player_could_see() {
    let net = Fake::default();
    let mut b = game(&net, 0);
    let c = &mut b.ctx();
    let attack = |c: &mut Ctx, turn: u32| {
        set_record(c, HUMAN, 0xe, UNIT, AIM, 0, 0);
        arrives(&net, [theirs(turn, &[[0; 6]])]);
        assert!(exchange(c));
        is_named(c, HUMAN, 0xe, |_| [UNIT, AIM, 0])
    };
    c.state_mut().ahead.open();
    unit(c, AIM);
    assert!(attack(c, 0), "made by a computer clan in the turn of the click");
    unit(c, AIM);
    c.state_mut().ahead.open();
    assert!(!attack(c, 1), "made in the turn before the click");
}

#[test]
fn the_young_are_forgotten_and_a_number_is_there_once() {
    let net = Fake::default();
    let mut b = game(&net, 0);
    let c = &mut b.ctx();
    for id in [7, 3, 7] {
        unit(c, id);
        building(c, id);
    }
    let of = |c: &Ctx| c.state().extra.born.iter().map(|b| (b.what as u16, b.id)).collect::<Vec<_>>();
    assert_eq!(of(c), [(UNIT, 3), (UNIT, 7), (BUILDING, 3), (BUILDING, 7)]);
    forget_old(c, KEEP - 1);
    assert_eq!(of(c).len(), 4);
    forget_old(c, KEEP);
    assert_eq!(of(c), []);
}

#[test]
fn every_order_that_names_something_is_known() {
    let (u, b) = (|id| Some((UNIT, id)), |id| Some((BUILDING, id)));
    let cases = [
        (0x1, [1, 2, 3], [None, None]),
        (0x2, [5, 0, 0], [b(5), None]),
        (0x5, [5, 0, 0], [None, None]),
        (0x6, [5, 1, 6], [None, None]),
        (0x8, [5, 2, 6], [b(6), None]),
        (0x9, [5, 1, 2], [u(5), None]),
        (0xa, [5, 0, 0], [b(5), None]),
        (0xe, [1, 5, 0], [u(5), None]),
        (0xe, [3, 5, 0], [b(5), None]),
        (0x10, [2, 5, 0], [None, None]),
        (0x13, [5, 2, 6], [b(5), b(6)]),
        (0x14, [3, 5, 0], [b(5), None]),
        (0x15, [5, 0, 0], [b(5), None]),
        (0x16, [9, 1, 5], [u(5), None]),
        (0x16, [9, 5, 5], [None, None]),
        (0x21, [5, 0, 0], [b(5), None]),
        (0x22, [3, 5, 1], [b(5), None]),
        (0x24, [5, 0, 0], [u(5), None]),
        (rally::SET, [5, rally::TO_TILE, 6], [b(5), None]),
        (rally::SET, [5, rally::TO_BUILDING, 6], [b(5), b(6)]),
        (rally::CLEAR, [5, 0, 0], [b(5), None]),
        (queue::ADD, [5, 1, 0], [b(5), None]),
        (queue::REPEAT, [5, 1, 0], [None, None]),
    ];
    for (command, words, want) in cases {
        assert_eq!(named(command, words), want, "{command:#x} {words:?}");
    }
}

#[test]
fn a_click_on_a_gate_is_not_for_the_next_building() {
    let net = Fake::default();
    let mut b = game(&net, 0);
    let c = &mut b.ctx();
    CLAN_BUILDING.set(c, HUMAN as u32, 0xffff);
    house(c, HOUSE, HUMAN, 0xc, 0x2020);
    TERRAIN_MARKERS.set(c, 1, 0x33);
    set_class(c, 0x2020, 0x33, 0);
    stand(c, HOUSE, 0x2020);
    let turned = |c: &mut Ctx, turn: u32| {
        let before = c.state().clone();
        c.wr16(block(HUMAN) + GATE_WORD, HOUSE + 1);
        arrives(&net, [theirs(turn, &[[0; 6]])]);
        c.state_mut().ahead.open();
        if turn == 0 {
            building(c, HOUSE);
        }
        assert!(exchange(c));
        let at = c.state().ahead.clone();
        run_gate(c, HUMAN);
        assert_eq!(c.state().ahead, at);
        c.state().buildings != before.buildings
    };
    assert!(!turned(c, 0));
    assert!(turned(c, 1));
}
