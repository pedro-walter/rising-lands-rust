//! The wait for the other players' record blocks, fed by a network of the tests.

use super::commands::await_records;
use super::fake_net::Fake;
use crate::layout::SCREEN_ID;
use crate::layout::multiplayer::*;
use crate::layout::players::{CONTROLLER_HUMAN, PLAYERS_PTR, player};
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::units::LIST_OWNER;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};
use crate::{memory, misc};
use rl_host::dplay::Event;

const BLOCKS_AT: u32 = 0x6f_0000;
const PLAYERS: u32 = 0x61_0000;
const BUFFER_SIZE: u32 = 0x20;

fn block(clan: u32) -> u32 {
    BLOCKS_AT + clan * 0x20
}

/// A network game of the humans 0 to 2, whose player ids are 50 to 52 and handles 0x500 to 0x502.
fn game(net: &Fake) -> FlatBackend {
    let mut b = FlatBackend::default();
    b.dplay = net.objects();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    misc::set_selection(c, 1);
    DPLAY_OBJECT.set(c, 1);
    PLAYERS_PTR.set(c, PLAYERS);
    REMOTE_COUNT.set(c, 3);
    for i in 0..4 {
        c.wr32(RECORD_PTRS + i * 4, block(i));
    }
    for i in 0..3 {
        player(c, i).set_controller(c, CONTROLLER_HUMAN);
        player(c, i).set_net_id(c, 50 + i);
        REMOTE_IDS.set(c, i, 50 + i);
        REMOTE_HANDLES.set(c, i, 0x500 + i);
    }
    let buffer = memory::alloc_locked(c, BUFFER_SIZE);
    INCOMING_BUFFER.set(c, buffer);
    INCOMING_SIZE.set(c, BUFFER_SIZE);
    b
}

fn data(from: u32, bytes: &[u8]) -> Option<Event> {
    Some(Event::Data { from, to: 0, data: bytes.to_vec() })
}

/// A record block of 0x10 bytes: the command, then the "present" flag at +0xc.
fn words(command: u8, present: u8) -> Vec<u8> {
    let mut d = vec![0; 16];
    d[0] = command;
    d[0xc] = present;
    d[0xb] = 0xee;
    d
}

fn read_block(c: &Ctx, clan: u32) -> Vec<u8> {
    (0..0x14).map(|i| c.rd8(block(clan) + i)).collect()
}

#[test]
fn outside_a_network_game_nothing_is_received() {
    for (selected, object) in [(0, 1), (1, 0)] {
        let net = Fake::default();
        net.0.borrow_mut().events = [data(0x501, &words(5, 1))].into();
        let mut b = game(&net);
        let mut c = b.ctx();
        misc::set_selection(&mut c, selected);
        DPLAY_OBJECT.set(&mut c, object);
        c.wr32(block(1) + 0xc, 7);
        await_records(&mut c, 1, 0);
        assert_eq!((net.0.borrow().events.len(), c.rd32(block(1) + 0xc)), (1, 7));
    }
}

#[test]
fn a_players_message_becomes_its_clans_block() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    c.wr32(block(1) + 0x10, 0x1234_5678);
    net.0.borrow_mut().events = [data(0x501, &words(5, 1))].into();
    await_records(&mut c, 1, 0);
    let mut want = words(5, 0);
    want.extend([0x78, 0x56, 0x34, 0x12]);
    // The flag is cleared, only 0x10 bytes are copied.
    want[0xb] = 0xee;
    assert_eq!(read_block(&c, 1), want);
    assert_eq!([0, 1, 2, 3].map(|k| RECORD_RECEIVED.get(&c, k)), [0, 1, 0, 0]);
}

#[test]
fn the_wait_goes_on_until_the_clan_waited_for_has_sent_its_block() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    // Clan 2's block and one of clan 1 without the flag come first.
    net.0.borrow_mut().events = [
        data(0x502, &words(9, 1)),
        None,
        data(0x501, &words(8, 0)),
        None,
        data(0x501, &words(7, 1)),
        None,
        data(0x502, &words(6, 0)),
    ]
    .into();
    ALL_RECEIVED.set(&mut c, 1);
    await_records(&mut c, 1, 0);
    assert_eq!((c.rd8(block(1)), c.rd8(block(2)), c.rd32(block(2) + 0xc) & 0xff), (7, 9, 1));
    assert_eq!(net.0.borrow().events.len(), 1, "what comes later waits");
}

#[test]
fn an_unknown_answer_ends_the_wait_once_all_others_have_reported() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    LOBBY_COUNT.set(&mut c, 3);
    // One of the two others is missing at first; the second comes on the next look.
    net.0.borrow_mut().events = [None, data(0x502, &words(9, 1))].into();
    RECORD_RECEIVED.set(&mut c, 1, 1);
    c.wr32(block(1) + 0xc, 1);
    ALL_RECEIVED.set(&mut c, 0);
    // The message is of a clan 2 whose block is not the one waited for.
    await_records(&mut c, 1, 0);
    assert_eq!((c.rd32(block(1) + 0xc), RECORD_RECEIVED.get(&c, 2)), (0, 1));

    // Nothing to receive and all there: all received, the wait ends.
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    LOBBY_COUNT.set(&mut c, 3);
    RECORD_RECEIVED.set(&mut c, 1, 1);
    RECORD_RECEIVED.set(&mut c, 2, 1);
    c.wr32(block(0) + 0xc, 1);
    await_records(&mut c, 0, 0);
    assert_eq!((ALL_RECEIVED.get(&c), c.rd32(block(0) + 0xc)), (1, 0));
}

#[test]
fn a_player_who_left_is_given_an_empty_record() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    // The lobby knows players 50 and 52: the free human is clan 1.
    LOBBY_COUNT.set(&mut c, 2);
    LOBBY_IDS.set(&mut c, 0, 50);
    LOBBY_IDS.set(&mut c, 1, 52);
    RECORD_RECEIVED.set(&mut c, 1, 1);
    for i in 0..5 {
        c.wr16(block(1) + i * 2, 0x1111);
    }
    c.wr32(SESSION_BLOCK, 0xfeed);
    net.0.borrow_mut().events = [Some(Event::PlayerDel { id: 0x501 })].into();
    await_records(&mut c, 1, 0);
    assert_eq!(player(&c, 1).controller(&c), 0);
    assert_eq!(RECORD_RECEIVED.get(&c, 1), 0);
    assert_eq!((0..5).map(|i| c.rd16(block(1) + i * 2)).collect::<Vec<_>>(), [0; 5]);
    assert_eq!(c.rd32(block(1) + 0xc), 0, "the flag of 2 it was given ends the wait");
    assert_eq!(c.rd32(0x4e3924), 0xfeed, "the session is copied");
}

#[test]
fn a_block_that_does_not_fit_gets_a_larger_buffer() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    let old = INCOMING_BUFFER.get(&c);
    for i in 0..BUFFER_SIZE {
        c.wr8(old + i, 1 + i as u8);
    }
    let mut big = words(4, 1);
    big.resize(0x30, 0x55);
    net.0.borrow_mut().events = [data(0x501, &big)].into();
    await_records(&mut c, 1, 0);
    let new = INCOMING_BUFFER.get(&c);
    assert_eq!((INCOMING_SIZE.get(&c), c.rd8(block(1))), (0x30, 4));
    assert_ne!(new, old);
    assert_eq!(c.host().heap.size(old), None);
    assert_eq!(c.host().heap.size(new), Some(0x30));
    assert_eq!(c.rd8(new + 0x2f), 0x55);
}

#[test]
fn a_lost_session_takes_the_player_back_to_the_menu_and_ends_the_wait() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    // Already on the menu, so that no screen is drawn.
    SCREEN_ID.set(&mut c, 2);
    LIST_OWNER.set(&mut c, 0);
    c.wr32(block(1) + 0xc, 1);
    net.0.borrow_mut().events = [Some(Event::SessionLost), None, data(0x501, &words(3, 1))].into();
    await_records(&mut c, 1, 0);
    assert_eq!((c.rd32(block(1) + 0xc), net.0.borrow().events.len()), (1, 1));
    assert_eq!(c.rd8(block(1)), 0, "nothing more is received");
}

#[test]
fn other_answers_end_the_wait_when_the_block_is_there() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    c.wr32(block(1) + 0xc, 1);
    net.0.borrow_mut().events = [Some(Event::PlayerAdd { id: 0x900, name: "x".into() })].into();
    INCOMING_SIZE.set(&mut c, 0x100);
    let buffer = memory::alloc_locked(&mut c, 0x100);
    INCOMING_BUFFER.set(&mut c, buffer);
    await_records(&mut c, 1, 0);
    assert_eq!((c.rd32(block(1) + 0xc), REMOTE_COUNT.get(&c)), (0, 4));
}
