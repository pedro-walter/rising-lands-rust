use super::barter_world::*;
use super::network::*;
use super::{panel, reset_all};
use crate::layout::TICK_COUNTER;
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE, stock};
use crate::layout::misc::{SELECTION_BYTE, SLOT_FIRST, SLOT_LAST};
use crate::layout::players::player;
use crate::layout::trade::*;
use crate::layout::units::{LIST_OWNER, unit};
use crate::layout::video::RECT_H;
use crate::misc::util::set_slot;
use crate::multiplayer::commands::run_command;
use crate::port::{Ctx, Mem};
use crate::rules::Profile;

const INTERRUPTED: (u8, u16) = (0x21, 0x259);
const DELIVERED: (u8, u16) = (0x21, 0x25b);
const RAN_OUT: (u8, u16) = (0x21, 0x25c);

/// The machine of player `me` in a network game under `fixed`: 100 of each stock for everyone, no barter yet.
fn peer(me: u8) -> FlatBackend {
    let mut b = barter();
    b.rules = Profile::Fixed.into();
    let c = &mut b.ctx();
    SELECTION_BYTE.set(c, 1);
    player(OTHER as u32).set_controller(c, 1);
    LIST_OWNER.set(c, me);
    reset_all(c);
    for clan in 0..4 {
        for kind in [METAL_SCRAPS, FOOD, STONE] {
            stock(clan, kind).set_amount(c, 100);
        }
    }
    for at in 0..UNIT_TYPES {
        UNIT_PRICE.set(c, at, 10);
    }
    for at in 0..STOCK_KINDS {
        STOCK_PRICE.set(c, at, 10);
    }
    // Both clocks of a barter: a count every 10 ticks.
    c.wr32(TIMES.addr, 0x000a_000a);
    b
}

/// A step: the orders of clans 0 and 1, then the barters.
fn turn(c: &mut Ctx, orders: [[u16; 4]; 2]) {
    for (clan, [command, x, y, side]) in (0u8..).zip(orders) {
        crate::misc::small::set_record(c, clan, command, x, y, side, 0);
        run_command(c, clan);
        assert_eq!(record(c, clan)[0], 0, "the order is given once");
    }
    step(c);
    TICK_COUNTER.set(c, TICK_COUNTER.get(c) + 1);
}

const NONE_OF: [u16; 4] = [0; 4];

/// Only the order of clan 0, or only that of clan 1.
fn first(order: [u16; 4]) -> [[u16; 4]; 2] {
    [order, NONE_OF]
}

fn second(order: [u16; 4]) -> [[u16; 4]; 2] {
    [NONE_OF, order]
}

const OPENED: [u16; 4] = [OPEN_SCREEN, 0, 0, 0];
const AGREED: [u16; 4] = [AGREE, 0, 0, 0];
const CLOSED: [u16; 4] = [CLOSE, 0, 0, 0];

/// A pick of stock `kind` for the offer (`side` 0) or the want (1).
fn goods(kind: u32, side: u16) -> [u16; 4] {
    [PICK, 2, kind as u16, side]
}

fn flags(c: &Ctx) -> (u8, u8) {
    (FLAG_4E2E7C.get(c, 0), FLAG_4E2E7C.get(c, 1))
}

/// What a barter of clans 0 and 1 is made of, which both machines must have the same.
fn shared(c: &Ctx) -> Vec<u8> {
    [(OPEN.addr, 0x40), (SLOTS, 0x50), (OFFER_UNITS, 0x4e2e80 - OFFER_UNITS), (PARTNER.addr, 4), (PANEL_STATE.addr, 8)]
        .into_iter()
        .flat_map(|(at, n)| (at..at + n).map(|i| c.rd8(i)).collect::<Vec<_>>())
        .chain((0..4).flat_map(|clan| [METAL_SCRAPS, FOOD, STONE].map(|k| stock(clan, k).amount(c) as u8)))
        .collect()
}

/// Plays `play` on the machine of each of the two players: the same shared state on both.
fn on_both(play: impl Fn(&mut Ctx, u8)) {
    let state = [HUMAN, OTHER].map(|me| {
        let mut b = peer(me);
        let c = &mut b.ctx();
        play(c, me);
        shared(c)
    });
    assert!(state[0] == state[1], "the two machines differ");
}

fn amounts(c: &Ctx, clan: u8) -> [u16; 3] {
    [METAL_SCRAPS, FOOD, STONE].map(|k| stock(clan as u32, k).amount(c))
}

/// The barter of asker 0 with 1, its trader just arrived.
fn arrived(c: &mut Ctx) {
    FLAG_4E2E7C.set(c, 0, 1);
    FLAG_4E2E7C.set(c, 1, 1);
    panel::start(c, HUMAN, OTHER);
}

#[test]
fn a_trader_who_arrives_is_ours_for_one_player_and_an_enemy_for_the_other() {
    for (me, heard) in [(HUMAN, vec![(0x21, 0x25e)]), (OTHER, vec![(0x21, 0x25d)]), (3, vec![])] {
        let mut b = peer(me);
        let c = &mut b.ctx();
        arrived(c);
        assert_eq!(messages(c), heard);
    }
}

#[test]
fn either_player_opens_picks_and_agrees_and_the_goods_change_hands_everywhere() {
    for opener in [HUMAN, OTHER] {
        on_both(|c, _| {
            arrived(c);
            let by = |order| if opener == HUMAN { first(order) } else { second(order) };
            let by_other = |order| if opener == HUMAN { second(order) } else { first(order) };
            turn(c, by(OPENED));
            assert_eq!(flags(c), (3, 3));
            turn(c, by([PAGE, 0, 2, 0]));
            turn(c, by_other([PAGE, 1, 2, 0]));
            assert_eq!((PANEL_STATE.get(c, 0), PANEL_STATE.get(c, 1)), (2, 2));
            // Three metal for two stone; one more of each is taken off again.
            for _ in 0..4 {
                turn(c, by(goods(METAL_SCRAPS, 0)));
            }
            for _ in 0..3 {
                turn(c, by_other(goods(STONE, 1)));
            }
            turn(c, by_other([TAKE_OFFERED, 0, 0, 0]));
            turn(c, by([TAKE_WANTED, 0, 0, 0]));
            turn(c, by(AGREED));
            assert_eq!((OPEN.get(c, 0), flags(c)), (1, (3, 3)));
            RATIO.set(c, 0, 100);
            turn(c, by_other(AGREED));
            // With the goods at hand it is done at once.
            assert_eq!(flags(c), (0, 0));
            assert_eq!((amounts(c, HUMAN), amounts(c, OTHER)), ([97, 100, 102], [103, 100, 98]));
            assert_eq!(messages(c).last(), Some(&DELIVERED));
        });
    }
}

#[test]
fn what_is_asked_for_stands_once_the_barter_is_offered() {
    on_both(|c, _| {
        arrived(c);
        turn(c, second(OPENED));
        turn(c, first(goods(FOOD, 1)));
        turn(c, first(AGREED));
        turn(c, second(goods(FOOD, 1)));
        turn(c, second([TAKE_WANTED, 0, 0, 0]));
        SIDE.set(c, 0, 1);
        turn(c, second(goods(FOOD, 0)));
        assert_eq!(SIDE.get(c, 0), 1, "where this player points is his own");
        assert_eq!((c.rd16(WANT_STOCK + 2), c.rd16(OFFER_STOCK + 2)), (1, 1));
    });
}

#[test]
fn a_barter_worth_too_little_is_not_agreed_to() {
    on_both(|c, _| {
        arrived(c);
        turn(c, second(OPENED));
        turn(c, first(goods(FOOD, 1)));
        turn(c, first(AGREED));
        RATIO.set(c, 0, 99);
        turn(c, second(AGREED));
        assert_eq!(flags(c), (3, 3));
    });
}

#[test]
fn orders_of_both_players_in_the_same_step_run_one_after_the_other() {
    on_both(|c, _| {
        arrived(c);
        turn(c, [OPENED, OPENED]);
        assert_eq!(flags(c), (3, 3));
        turn(c, [goods(FOOD, 0), goods(FOOD, 0)]);
        assert_eq!(c.rd16(OFFER_STOCK + 2), 2);
        // Closed by one, agreed to by the other: closed, whoever is first.
        OPEN.set(c, 0, 1);
        RATIO.set(c, 0, 100);
        turn(c, [CLOSED, AGREED]);
        assert_eq!((flags(c), PARTNER.get(c, 0), amounts(c, HUMAN)), ((0, 0), 0xff, [100; 3]));
        arrived(c);
        turn(c, first(OPENED));
        OPEN.set(c, 0, 1);
        RATIO.set(c, 0, 100);
        c.wr16(OFFER_STOCK + 2, 1);
        turn(c, [AGREED, CLOSED]);
        assert_eq!((flags(c), PARTNER.get(c, 0), amounts(c, HUMAN)), ((0, 0), 0xff, [100; 3]));
    });
}

#[test]
fn closing_ends_it_for_both_and_the_other_player_hears_so() {
    for closer in [HUMAN, OTHER] {
        on_both(|c, me| {
            arrived(c);
            turn(c, first(OPENED));
            turn(c, if closer == HUMAN { first(CLOSED) } else { second(CLOSED) });
            assert_eq!((flags(c), PARTNER.get(c, 0), PARTNER.get(c, 1)), ((0, 0), 0xff, 0xff));
            assert_eq!(messages(c).last() == Some(&INTERRUPTED), me != closer);
            // Orders that come too late find no barter.
            let before = shared(c);
            turn(c, [goods(FOOD, 0), AGREED]);
            assert_eq!(shared(c), before);
        });
    }
}

#[test]
fn a_barter_ends_when_a_player_leaves_or_his_clan_is_no_more() {
    for (clan, dead) in [(0u8, false), (1, false), (0, true), (1, true)] {
        for state in [1, 3, 4] {
            let mut b = peer(1 - clan);
            let c = &mut b.ctx();
            arrived(c);
            FLAG_4E2E7C.set(c, 0, state);
            FLAG_4E2E7C.set(c, 1, state);
            if dead {
                crate::layout::players::ClanState::at(clan as u32).set_eliminated(c, 1);
            } else {
                player(clan as u32).set_controller(c, 0);
            }
            step(c);
            assert_eq!((flags(c), PARTNER.get(c, 0), PARTNER.get(c, 1)), ((0, 0), 0xff, 0xff));
            assert_eq!(messages(c).last(), Some(&INTERRUPTED));
        }
    }
}

/// An agreed barter of two food for a unit of type 4 of clan 1.
fn food_for_a_unit(c: &mut Ctx) {
    arrived(c);
    c.wr16(OFFER_STOCK + 2, 2);
    c.wr16(WANT_UNITS + 4 * 2, 1);
    FLAG_4E2E7C.set(c, 0, 4);
    FLAG_4E2E7C.set(c, 1, 4);
}

#[test]
fn the_other_player_brings_the_units_asked_of_him() {
    on_both(|c, _| {
        let mine = slot_house(c, HUMAN, 0, 1);
        let theirs = slot_house(c, OTHER, 0, 2);
        // Each barracks has its clerk, who stays.
        member(c, mine, 8, 9, 0x1010);
        member(c, theirs, 9, 9, 0x1010);
        food_for_a_unit(c);
        turn(c, [NONE_OF; 2]);
        // Not made on the spot: waited for, and shown as missing to the one who owes it.
        let members = |c: &mut Ctx| (entries(c, list(mine)), entries(c, list(theirs)));
        assert_eq!((flags(c), members(c)), ((4, 4), (vec![(1, 8)], vec![(1, 9)])));
        let wait = crate::buildings::table_addr(c, 8, OTHER);
        assert_eq!(entries(c, wait.address()), [(6, 4)]);
        member(c, theirs, 10, 4, 0x1010);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), members(c)), ((0, 0), (vec![(1, 8), (1, 10)], vec![(1, 9)])));
        assert_eq!((unit(c, 10).owner(c), amounts(c, OTHER)), (HUMAN, [100, 102, 100]));
    });
}

#[test]
fn goods_that_do_not_come_end_the_barter_with_nothing_done() {
    on_both(|c, _| {
        slot_house(c, HUMAN, 0, 1);
        food_for_a_unit(c);
        for _ in 0..0x20 * 10 {
            turn(c, [NONE_OF; 2]);
        }
        assert_eq!(flags(c), (4, 4));
        for _ in 0..10 {
            turn(c, [NONE_OF; 2]);
        }
        assert_eq!((flags(c), amounts(c, HUMAN), amounts(c, OTHER)), ((0, 0), [100; 3], [100; 3]));
        assert_eq!(messages(c).last(), Some(&RAN_OUT));
    });
}

#[test]
fn the_barter_of_a_computer_clan_is_run_by_every_machine() {
    let state = [HUMAN, OTHER, 3].map(|me| {
        let mut b = peer(me);
        let c = &mut b.ctx();
        FLAG_4E2E7C.set(c, HUMAN as u32, 1);
        panel::start(c, HUMAN, AI);
        turn(c, first(OPENED));
        // The computer's own flag stays: nobody looks at the screen for it.
        assert_eq!((FLAG_4E2E7C.get(c, 0), FLAG_4E2E7C.get(c, AI as u32)), (3, 0));
        turn(c, first(goods(FOOD, 0)));
        turn(c, first(goods(STONE, 1)));
        turn(c, first(AGREED));
        RATIO.set(c, 0, 100);
        turn(c, first(AGREED));
        assert_eq!((flags(c).0, amounts(c, HUMAN)), (0, [100, 99, 101]));
        assert_eq!(messages(c).contains(&DELIVERED), me == HUMAN);
        shared(c)
    });
    assert!(state[0] == state[1] && state[1] == state[2]);
}

#[test]
fn a_computer_clan_that_asks_gets_what_the_player_gives() {
    let state = [HUMAN, OTHER].map(|me| {
        let mut b = peer(me);
        let c = &mut b.ctx();
        panel::start(c, AI, HUMAN);
        assert_eq!(messages(c), if me == HUMAN { vec![(0x21, 0x25d)] } else { vec![] });
        turn(c, first(OPENED));
        assert_eq!((FLAG_4E2E7C.get(c, 0), FLAG_4E2E7C.get(c, AI as u32)), (3, 3));
        // It asks for two food; the player asks a metal of it.
        c.wr16(WANT_STOCK + AI as u32 * STOCK_ROW + 2, 2);
        turn(c, first(goods(METAL_SCRAPS, 0)));
        RATIO.set(c, AI as u32, 100);
        turn(c, first(AGREED));
        assert_eq!((flags(c).0, amounts(c, HUMAN)), (0, [101, 98, 100]));
        shared(c)
    });
    assert!(state[0] == state[1], "the two machines differ");
}

#[test]
fn only_a_network_game_with_the_fix_takes_the_orders() {
    for (network, profile) in [(0, Profile::Fixed), (1, Profile::Original)] {
        let mut b = peer(HUMAN);
        b.rules = profile.into();
        let c = &mut b.ctx();
        SELECTION_BYTE.set(c, network);
        assert!(!on(c));
        arrived(c);
        assert_eq!(messages(c), [(0x21, 0x25e)]);
        let before = shared(c);
        for order in [OPENED, [PAGE, 0, 2, 0], AGREED] {
            crate::misc::small::set_record(c, HUMAN, order[0], order[1], order[2], 0, 0);
            run_command(c, HUMAN);
        }
        assert_eq!(shared(c), before);
        // The click acts on this machine alone, as in the original.
        order(c, HUMAN, PICK, 2, 1);
        assert_eq!(record(c, HUMAN), [PICK, 2, 1, 0, 0]);
    }
}

#[test]
fn a_click_is_an_order_in_the_players_own_record() {
    let mut b = peer(OTHER);
    let c = &mut b.ctx();
    arrived(c);
    SLOT_FIRST.set(c, 0x1a);
    SLOT_LAST.set(c, 0x1a);
    set_slot(c, 0x1a, 0, 0, 50, 50);
    crate::layout::map::SCROLL_X.set(c, 5);
    crate::layout::map::SCROLL_Y.set(c, 5);
    CLICK_FLAG.set(c, 1);
    let before = shared(c);
    panel::click_state(c, OTHER);
    assert_eq!((record(c, OTHER)[0], record(c, HUMAN)[0]), (OPEN_SCREEN, 0));
    assert!(shared(c) == before, "nothing changes before the order runs");
    // The zones of the screen: the pages, the leaving and the offer.
    turn(c, second(OPENED));
    RECT_H.set(c, 100);
    for k in 0..10u32 {
        let z = PANEL_ZONES + k * 0x18;
        c.wr16(z, 0xc + k as u16);
        for (at, v) in [(4, 300 + 20 * k), (8, 10), (0xc, 10), (0x10, 10)] {
            c.wr32(z + at, v);
        }
    }
    SLOT_FIRST.set(c, 0xc);
    SLOT_LAST.set(c, 0x15);
    let before = shared(c);
    for (zone, order) in [
        (0xc, [PAGE, 0, 1]),
        (0xd, [PAGE, 0, 2]),
        (0xe, [CLOSE, 0, 0]),
        (0x13, [PAGE, 1, 1]),
        (0x14, [PAGE, 1, 2]),
        (0x15, [AGREE, 0, 0]),
    ] {
        crate::layout::map::SCROLL_X.set(c, 305 + 20 * (zone - 0xc));
        crate::layout::map::SCROLL_Y.set(c, 15);
        panel::click_state(c, OTHER);
        assert_eq!(record(c, OTHER)[..3], order, "zone {zone:#x}");
        assert!(shared(c) == before && record(c, HUMAN)[0] == 0);
    }
}

#[test]
fn a_network_game_starts_without_the_barters_of_the_one_before() {
    for (profile, network, clean) in
        [(Profile::Fixed, 1, true), (Profile::Fixed, 0, false), (Profile::Original, 1, false)]
    {
        let state = [0u8, 9].map(|left| {
            let mut b = peer(HUMAN);
            b.rules = profile.into();
            let c = &mut b.ctx();
            SELECTION_BYTE.set(c, network);
            for at in (0x4e2948..0x4e296c).chain(0x4e29bc..0x4e2e7c).chain(PANEL_STATE.addr..PANEL_STATE.addr + 8) {
                c.wr8(at, left);
            }
            forget(c);
            shared(c)
        });
        assert_eq!(state[0] == state[1], clean);
    }
}
