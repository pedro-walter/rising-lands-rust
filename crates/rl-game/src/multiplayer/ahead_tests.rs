//! Fix C55 in a game: a turn's exchange over a network of the tests, orders that no longer make sense, and what a click
//! leaves to its order.

use super::ahead::{Ahead, exchange, on};
use super::commands::run_command;
use super::fake_net::Fake;
use crate::buildings::test_world::*;
use crate::layout::SCREEN_ID;
use crate::layout::buildings::{Building, CLAN_BUILDING};
use crate::layout::misc::SELECTION_BYTE;
use crate::layout::multiplayer::*;
use crate::layout::players::{CONTROLLER_HUMAN, player};
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::units::{LIST_OWNER, unit};
use crate::misc::small::set_record;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};
use crate::rules::{Profile, Rules};
use crate::{lists, units};
use rl_host::dplay::Event;

const BLOCKS: u32 = 0x6f_0000;
const HOME: u16 = 1;
const THEIRS: u16 = 3;
/// The other player's handle.
const HANDLE: u32 = 0x501;

pub(super) fn block(clan: u8) -> u32 {
    BLOCKS + clan as u32 * 0x20
}

/// Two players of a network game, this one the host, with commands sent `delay` turns ahead.
pub(super) fn game(net: &Fake, delay: u8) -> FlatBackend {
    let mut b = town();
    b.rules = Rules::from(Profile::Fixed);
    b.dplay = net.objects();
    let c = &mut b.ctx();
    SELECTION_BYTE.set(c, 1);
    DPLAY_OBJECT.set(c, 1);
    LIST_OWNER.set(c, HUMAN);
    REMOTE_COUNT.set(c, 2);
    for clan in 0..4u8 {
        c.wr32(RECORD_PTRS + clan as u32 * 4, block(clan));
        player(clan as u32).set_controller(c, 0);
        CLAN_BUILDING.set(c, clan as u32, 0xffff);
    }
    for (i, clan) in (0..).zip([HUMAN, OTHER]) {
        player(clan as u32).set_controller(c, CONTROLLER_HUMAN);
        player(clan as u32).set_net_id(c, 50 + i);
        REMOTE_IDS.set(c, i, 50 + i);
        REMOTE_HANDLES.set(c, i, 0x500 + i);
    }
    c.state_mut().ahead.begin(true, delay);
    b
}

/// The other player's message: his records from turn `first` on.
pub(super) fn theirs(first: u32, orders: &[[u16; 6]]) -> Option<Event> {
    let mut data = b"RLA2\xff".to_vec();
    data.push(orders.len() as u8);
    data.extend(first.to_le_bytes());
    for order in orders {
        order.iter().for_each(|w| data.extend(w.to_le_bytes()));
        data.push(0);
    }
    Some(Event::Data { from: HANDLE, to: 0, data })
}

pub(super) fn arrives(net: &Fake, events: impl IntoIterator<Item = Option<Event>>) {
    net.0.borrow_mut().events.extend(events);
}

fn words(c: &Ctx, clan: u8) -> [u16; 6] {
    [0, 2, 4, 6, 8, 0xa].map(|at| c.rd16(block(clan) + at))
}

#[test]
fn it_is_on_in_a_network_game_with_the_fix_alone() {
    let net = Fake::default();
    let mut b = game(&net, 0);
    assert!(on(&b.ctx()));
    b.rules = Rules::default();
    assert!(!on(&b.ctx()));
    b.rules = Rules::from(Profile::Fixed);
    SELECTION_BYTE.set(&mut b.ctx(), 0);
    assert!(!on(&b.ctx()));
    SELECTION_BYTE.set(&mut b.ctx(), 1);
    b.state.ahead.end();
    assert!(!on(&b.ctx()));
    assert_eq!(b.state.ahead, Ahead::default());
}

#[test]
fn a_turn_sends_the_order_and_runs_the_records_of_n_turns_ago() {
    let net = Fake::default();
    let mut b = game(&net, 1);
    let c = &mut b.ctx();
    set_record(c, HUMAN, 5, 1, 2, 3, 4);
    c.wr16(block(HUMAN) + 0xa, 9);
    // What is no record of a turn passes through; a record of the original is not taken for one.
    let lobby = Some(Event::Data { from: HANDLE, to: 0, data: vec![1; 0x48] });
    let old = Some(Event::Data { from: HANDLE, to: 0, data: vec![1; 0x10] });
    let stranger = Some(Event::Data { from: 0x777, to: 0, data: vec![0; 22] });
    arrives(&net, [lobby, old, stranger, theirs(0, &[[0; 6], [6, 7, 0, 0, 0, 0]])]);
    assert!(exchange(c));
    assert_eq!((words(c, HUMAN), words(c, OTHER)), ([0; 6], [0; 6]));
    {
        let sent = &net.0.borrow().sent;
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].0, sent[0].1.len()), (0, 10 + 2 * 13));
        assert_eq!(sent[0].1[23..], [5, 0, 1, 0, 2, 0, 3, 0, 4, 0, 9, 0, 1]);
    }
    assert!(exchange(c));
    assert_eq!((words(c, HUMAN), words(c, OTHER)), ([5, 1, 2, 3, 4, 9], [6, 7, 0, 0, 0, 0]));
}

#[test]
fn the_menu_opens_at_once_and_is_not_sent() {
    let net = Fake::default();
    let mut b = game(&net, 2);
    let c = &mut b.ctx();
    SCREEN_ID.set(c, 0x12);
    set_record(c, HUMAN, 0xd, 0, 0, 0, 0);
    arrives(&net, [theirs(0, &[[0; 6]])]);
    assert!(exchange(c));
    assert_eq!(SCREEN_ID.get(c), 0x10);
    assert!(net.0.borrow().sent[0].1[10..].iter().all(|b| *b == 0));
}

#[test]
fn a_player_leaves_after_his_last_record() {
    let net = Fake::default();
    let mut b = game(&net, 0);
    let c = &mut b.ctx();
    arrives(&net, [theirs(0, &[[6, 1, 0, 0, 0, 0]]), Some(Event::PlayerDel { id: HANDLE })]);
    assert!(exchange(c));
    let other = player(OTHER as u32);
    assert_eq!((words(c, OTHER)[0], other.controller(c), REMOTE_COUNT.get(c)), (6, CONTROLLER_HUMAN, 2));
    assert!(exchange(c));
    assert_eq!((words(c, OTHER), other.controller(c), REMOTE_COUNT.get(c)), ([0; 6], 0, 1));
    // The one who stays plays on, waiting for nobody.
    assert!(exchange(c));
}

#[test]
fn a_lost_session_goes_back_to_the_menu() {
    let net = Fake::default();
    let mut b = game(&net, 0);
    let c = &mut b.ctx();
    SCREEN_ID.set(c, 0x12);
    arrives(&net, [Some(Event::SessionLost)]);
    assert!(!exchange(c));
    assert_eq!(SCREEN_ID.get(c), 2);
}

/// The other player ended the session: he has run his last turns, so they are run here too, and only then the menu opens.
#[test]
fn what_came_before_the_session_was_lost_is_still_run() {
    let end = [Some(Event::PlayerDel { id: HANDLE }), Some(Event::SessionLost)];
    for end in [&end[1..], &end[..]] {
        let net = Fake::default();
        let mut b = game(&net, 2);
        let c = &mut b.ctx();
        SCREEN_ID.set(c, 0x12);
        arrives(&net, [theirs(0, &[[0; 6], [5, 1, 0, 0, 0, 0], [5, 2, 0, 0, 0, 0]])]);
        arrives(
            &net,
            end.iter().map(|e| match e {
                Some(Event::PlayerDel { id }) => Some(Event::PlayerDel { id: *id }),
                _ => Some(Event::SessionLost),
            }),
        );
        for want in 0..3 {
            assert!(exchange(c), "turn {want}");
            assert_eq!((words(c, OTHER)[1], SCREEN_ID.get(c)), (want, 0x12));
            assert!(c.state().ahead.is_lost());
        }
        assert!(!exchange(c));
        assert_eq!(SCREEN_ID.get(c), 2);
        assert!(!c.state().ahead.is_on());
    }
}

/// Runs an order of the player on a town where `set` has changed something.
fn run(command: [u16; 5], set: impl FnOnce(&mut Ctx)) -> FlatBackend {
    let mut b = game(&Fake::default(), 0);
    let c = &mut b.ctx();
    let home = house(c, HOME, HUMAN, 1, 0x1010);
    member(c, home, 20, 4, 0x1010);
    let there = house(c, THEIRS, OTHER, 1, 0x2020);
    member(c, there, 21, 4, 0x2020);
    put(c, 10, HUMAN, 1, 0x0c05);
    put(c, 11, OTHER, 1, 0x0c0a);
    lists::walk::add_to_list(c, 10, HUMAN);
    set(c);
    let [a, x, y, z, w] = command;
    set_record(c, HUMAN, a, x, y, z, w);
    run_command(c, HUMAN);
    assert_eq!(words(c, HUMAN)[..5], [0; 5], "done or not, the order is used up");
    b
}

#[test]
fn an_attack_on_what_is_gone_is_not_run() {
    let state = |set: fn(&mut Ctx)| {
        let mut b = run([0xe, 1, 11, 0, 0], set);
        unit(&b.ctx(), 10).state(&b.ctx())
    };
    let idle = 7;
    assert_ne!(state(|_| {}), idle);
    assert_eq!(state(|c| unit(c, 11).set_state(c, 0)), idle);
    let on_house = |set: fn(&mut Ctx)| {
        let mut b = run([0xe, 3, THEIRS, 0, 0], set);
        unit(&b.ctx(), 10).state(&b.ctx())
    };
    assert_ne!(on_house(|_| {}), idle);
    assert_eq!(on_house(|c| Building::at(THEIRS as u32).set_state(c, 0)), idle);
}

#[test]
fn a_building_is_given_up_once_and_let_go_on_every_peer() {
    let home = Building::at(HOME as u32);
    let mut b = run([0xa, HOME, 0, 0, 0], |c| CLAN_BUILDING.set(c, HUMAN as u32, HOME));
    let c = &mut b.ctx();
    assert_eq!((home.state(c), CLAN_BUILDING.get(c, HUMAN as u32)), (3, 0xffff));
    // The second click came before the first was run.
    home.set_field_90(c, 0);
    set_record(c, HUMAN, 0xa, HOME, 0, 0, 0);
    run_command(c, HUMAN);
    assert_eq!(home.field_90(c), 0);
    // Not another's, nor one that trains.
    let mut b = run([0xa, THEIRS, 0, 0, 0], |_| {});
    assert_ne!(Building::at(THEIRS as u32).state(&b.ctx()), 3);
    let mut b = run([0xa, HOME, 0, 0, 0], |c| home.set_training_active(c, 1));
    assert_ne!(home.state(&b.ctx()), 3);
}

#[test]
fn orders_for_a_building_that_is_no_longer_selected_do_nothing() {
    // Without the check the first would read and write past the table of buildings.
    for command in [0x11, 0x23, 0xf, 0x27] {
        for gone in [0xffff, THEIRS] {
            run([command, 1, 0, 0, 0], |c| CLAN_BUILDING.set(c, HUMAN as u32, gone));
        }
    }
    for command in [[2, 0xffff, 0, 0, 0], [0x21, 0xffff, 0, 0, 0], [2, THEIRS, 0, 0, 0], [0x21, THEIRS, 0, 0, 0]] {
        let mut b = run(command, |_| {});
        let c = &mut b.ctx();
        assert_eq!(CLAN_BUILDING.get(c, OTHER as u32), 0xffff, "{command:x?}");
        assert_eq!(Building::at(THEIRS as u32).owner(c), OTHER);
    }
}

#[test]
fn what_a_rectangle_would_select_is_known_beforehand() {
    let mut b = run([3, 0, 0, 0, 0], |_| {});
    let c = &mut b.ctx();
    for (from, to, any) in
        [(0x0c04, 0x0c06, true), (0x0d06, 0x0b04, true), (0x0c06, 0x0d08, false), (0x0c0a, 0x0c0a, false)]
    {
        let before = c.state().clone();
        assert_eq!(units::select::any_in_rect(c, HUMAN, from, to), any, "{from:x} {to:x}");
        assert!(*c.state() == before, "nothing is selected by asking");
        units::select::select_in_rect(c, HUMAN, from, to);
        assert_eq!(lists::len_reg(c, HUMAN) as u16 != 0, any);
        lists::leave_all_of(c, HUMAN);
    }
}
