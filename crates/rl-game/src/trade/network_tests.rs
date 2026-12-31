use super::barter_world::*;
use super::network::*;
use super::{panel, reset_all};
use crate::diplomacy::attitude;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::TYPE_8_LIMIT;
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
const TIME: (u8, u16) = (0x21, 0x25f);
const DECLINED: (u8, u16) = (0x21, 0x260);

/// The machine of player `me` in a network game under `fixed`: 100 of each stock for everyone, no barter yet.
fn peer(me: u8) -> FlatBackend {
    let mut b = barter();
    b.rules = Profile::Fixed.into();
    b.own_texts = true;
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

/// The click that agrees to the lists of asker 0 as they are now.
fn agrees(c: &Ctx) -> [u16; 4] {
    let [x, y, side] = fingerprint(c, HUMAN);
    [AGREE, x, y, side]
}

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

/// The same with the screens of both open.
fn begun_barter(c: &mut Ctx) {
    arrived(c);
    turn(c, [OPENED, OPENED]);
    assert_eq!(flags(c), (3, 3));
}

/// Nothing is left of the barter, and nothing has changed hands.
fn assert_over(c: &Ctx) {
    assert_eq!((flags(c), PARTNER.get(c, 0), PARTNER.get(c, 1)), ((0, 0), 0xff, 0xff));
    assert_eq!((amounts(c, HUMAN), amounts(c, OTHER)), ([100; 3], [100; 3]));
}

fn agreements(c: &Ctx) -> (u8, u8) {
    (OPEN.get(c, 0), OPEN.get(c, 1))
}

/// The order of `clan` alone.
fn by(clan: u8, order: [u16; 4]) -> [[u16; 4]; 2] {
    if clan == HUMAN { first(order) } else { second(order) }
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
fn each_player_opens_his_own_screen_and_nothing_is_picked_before_both_have() {
    for opener in [HUMAN, OTHER] {
        on_both(|c, me| {
            arrived(c);
            turn(c, by(opener, OPENED));
            assert_eq!(flags(c), if opener == HUMAN { (3, 1) } else { (1, 3) });
            assert_eq!((waiting(c, opener), layout_of(c)), (true, if me == opener { 3 } else { 1 }));
            let before = shared(c);
            for order in [goods(FOOD, 0), goods(FOOD, 1), [PAGE, 0, 2, 0], agrees(c)] {
                turn(c, [order, order]);
            }
            assert!(shared(c) == before);
            turn(c, by(1 - opener, OPENED));
            assert_eq!((flags(c), waiting(c, opener), layout_of(c)), ((3, 3), false, 3));
            turn(c, by(opener, goods(FOOD, 0)));
            assert_eq!(c.rd16(OFFER_STOCK + 2), 1);
        });
    }
}

/// What the zones of the screen are laid out for on this machine: 1 the icon at the bottom, 3 the open screen.
fn layout_of(c: &mut Ctx) -> u8 {
    let me = LIST_OWNER.get(c);
    crate::layout::video::RECT_X.set(c, 0x155);
    crate::misc::slots::layout_slots(c, 1);
    let open = crate::layout::misc::Slot::at(0x1a).a(c) == 0x155;
    assert_eq!(FLAG_4E2E7C.get(c, me as u32) == 3, open, "each sees his own state");
    if open { 3 } else { 1 }
}

#[test]
fn a_player_waits_for_the_other_only_so_long() {
    for opener in [HUMAN, OTHER] {
        on_both(|c, _| {
            arrived(c);
            // Nobody has opened it: no clock, as in the original.
            for _ in 0..500 {
                turn(c, [NONE_OF; 2]);
            }
            assert_eq!(flags(c), (1, 1));
            turn(c, by(opener, OPENED));
            let begin = TICK_COUNTER.get(c) - 1;
            while flags(c) != (0, 0) {
                assert!(TICK_COUNTER.get(c) - begin < 400, "nothing ends it");
                turn(c, [NONE_OF; 2]);
            }
            let ticks = TICK_COUNTER.get(c) - begin;
            assert!((161..=171).contains(&ticks), "17 counts of 10 ticks: {ticks}");
            assert_over(c);
            assert_eq!(messages(c).last(), Some(&TIME));
        });
    }
}

#[test]
fn the_clock_of_the_waiting_stops_when_both_are_there() {
    on_both(|c, _| {
        arrived(c);
        turn(c, first(OPENED));
        for _ in 0..150 {
            turn(c, [NONE_OF; 2]);
        }
        assert_eq!(WORD_4E2938.get(c, 0), 15);
        turn(c, second(OPENED));
        for _ in 0..500 {
            turn(c, [NONE_OF; 2]);
        }
        assert_eq!((flags(c), WORD_4E2938.get(c, 0)), ((3, 3), 0));
    });
}

#[test]
fn both_agree_and_the_goods_change_hands_everywhere() {
    for last in [HUMAN, OTHER] {
        on_both(|c, me| {
            begun_barter(c);
            turn(c, by(last, [PAGE, 0, 2, 0]));
            turn(c, by(1 - last, [PAGE, 1, 2, 0]));
            assert_eq!((PANEL_STATE.get(c, 0), PANEL_STATE.get(c, 1)), (2, 2));
            // Three metal for two stone; one more of each is taken off again.
            for _ in 0..4 {
                turn(c, by(last, goods(METAL_SCRAPS, 0)));
            }
            for _ in 0..3 {
                turn(c, by(1 - last, goods(STONE, 1)));
            }
            turn(c, by(1 - last, [TAKE_OFFERED, 0, 0, 0]));
            turn(c, by(last, [TAKE_WANTED, 0, 0, 0]));
            let agree = agrees(c);
            turn(c, by(1 - last, agree));
            // One agreement is not enough, however often it is given.
            turn(c, by(1 - last, agree));
            assert_eq!((flags(c), agreements(c)), ((3, 3), if last == HUMAN { (0, 1) } else { (1, 0) }));
            assert_eq!(agreed(c, me), Some((me != last, me == last)));
            turn(c, by(last, agree));
            // With the goods at hand it is done at once.
            assert_eq!(flags(c), (0, 0));
            assert_eq!((amounts(c, HUMAN), amounts(c, OTHER)), ([97, 100, 102], [103, 100, 98]));
            assert_eq!(messages(c).last(), Some(&DELIVERED));
        });
    }
}

#[test]
fn a_change_of_the_lists_takes_both_agreements_back() {
    let changes = [goods(FOOD, 0), goods(FOOD, 1), [TAKE_OFFERED, 0, 0, 0], [TAKE_WANTED, 0, 0, 0], [PICK, 1, 4, 0]];
    for change in changes {
        for who in [HUMAN, OTHER] {
            on_both(|c, _| {
                begun_barter(c);
                turn(c, [goods(FOOD, 0), goods(FOOD, 1)]);
                let agree = agrees(c);
                turn(c, first(agree));
                for _ in 0..50 {
                    turn(c, [NONE_OF; 2]);
                }
                assert_eq!(agreements(c), (1, 0));
                turn(c, by(who, change));
                assert_eq!(agreements(c), (0, 0), "{change:?}");
                // The other agrees to what he saw before the change: no.
                turn(c, second(agree));
                assert_eq!((agreements(c), flags(c)), ((0, 0), (3, 3)));
            });
        }
    }
}

#[test]
fn what_changes_nothing_leaves_the_agreements() {
    on_both(|c, _| {
        begun_barter(c);
        for _ in 0..8 {
            turn(c, first([PICK, 1, 4, 0]));
        }
        let agree = agrees(c);
        turn(c, first(agree));
        // A ninth unit, a row that is empty, a page.
        for order in [[PICK, 1, 4, 0], [TAKE_OFFERED, 5, 0, 0], [TAKE_WANTED, 0, 0, 0], [PAGE, 0, 2, 0]] {
            turn(c, second(order));
        }
        assert_eq!((c.rd16(OFFER_UNITS + 8), agreements(c)), (8, (1, 0)));
    });
}

#[test]
fn an_agreement_is_to_the_lists_its_player_saw() {
    for changer in [HUMAN, OTHER] {
        on_both(|c, _| {
            begun_barter(c);
            turn(c, [goods(FOOD, 0), goods(STONE, 1)]);
            let agree = agrees(c);
            turn(c, by(changer, agree));
            // He takes back what he gives in the very step the other agrees.
            let mut both = [agree; 2];
            both[changer as usize] = [TAKE_OFFERED, 0, 0, 0];
            turn(c, both);
            assert_eq!((flags(c), agreements(c), amounts(c, HUMAN)), ((3, 3), (0, 0), [100; 3]));
        });
    }
}

#[test]
fn any_price_will_do_but_not_nothing_for_nothing() {
    // The food that is offered and the stone that is asked for: even, a loss for each of the two, a gift from each.
    for (offered, asked) in [(1, 1), (3, 1), (1, 3), (2, 0), (0, 2)] {
        for last in [HUMAN, OTHER] {
            on_both(|c, _| {
                // Two who dislike each other: no matter.
                crate::diplomacy::nudge_attitude(c, HUMAN as u32, OTHER as u32, -50);
                crate::diplomacy::nudge_attitude(c, OTHER as u32, HUMAN as u32, -50);
                begun_barter(c);
                for _ in 0..offered {
                    turn(c, first(goods(FOOD, 0)));
                }
                for _ in 0..asked {
                    turn(c, first(goods(STONE, 1)));
                }
                let agree = agrees(c);
                turn(c, by(1 - last, agree));
                assert_eq!(flags(c), (3, 3));
                turn(c, by(last, agree));
                assert_eq!(flags(c), (0, 0), "{offered} for {asked}");
                assert_eq!(amounts(c, HUMAN), [100, 100 - offered, 100 + asked]);
                assert_eq!(amounts(c, OTHER), [100, 100 + offered, 100 - asked]);
            });
        }
    }
    on_both(|c, _| {
        begun_barter(c);
        for _ in 0..2 {
            let agree = agrees(c);
            turn(c, [agree, agree]);
            assert_eq!((flags(c), agreements(c)), ((3, 3), (0, 0)));
            // The same once something was on the lists and was taken off again.
            turn(c, first(goods(FOOD, 0)));
            turn(c, first([TAKE_OFFERED, 0, 0, 0]));
        }
    });
}

#[test]
fn nothing_runs_out_once_both_are_there() {
    for agreeing in [HUMAN, OTHER] {
        on_both(|c, _| {
            begun_barter(c);
            let told = messages(c).len();
            turn(c, [goods(FOOD, 0), goods(STONE, 1)]);
            // Many times what an offer stands in the original (170 steps here), without an agreement and with one.
            for order in [NONE_OF, agrees(c)] {
                turn(c, by(agreeing, order));
                for _ in 0..1000 {
                    turn(c, [NONE_OF; 2]);
                }
                assert_eq!((flags(c), messages(c).len()), ((3, 3), told));
            }
            assert_eq!(agreements(c), if agreeing == HUMAN { (1, 0) } else { (0, 1) });
            let agree = agrees(c);
            turn(c, by(1 - agreeing, agree));
            assert_eq!((flags(c), amounts(c, HUMAN)), ((0, 0), [100, 99, 101]));
        });
    }
}

#[test]
fn each_sees_what_he_wins_or_loses() {
    let mut b = peer(HUMAN);
    let c = &mut b.ctx();
    arrived(c);
    // The dearest there is, so that a small part of a large deal is seen too.
    UNIT_PRICE.set(c, 4, 255);
    let mut deal = |offer: (u16, u16), want: (u16, u16)| {
        c.wr16(OFFER_STOCK + 2, offer.0);
        c.wr16(OFFER_UNITS + 8, offer.1);
        c.wr16(WANT_STOCK + 2, want.0);
        c.wr16(WANT_UNITS + 8, want.1);
        [HUMAN, OTHER].map(|clan| gain(c, HUMAN, clan, 41))
    };
    assert_eq!(deal((0, 0), (0, 0)), [0, 0]);
    assert_eq!(deal((3, 0), (3, 0)), [0, 0]);
    // The asker gives four and gets three, or the other way round: a quarter of the dearer.
    assert_eq!(deal((4, 0), (3, 0)), [-10, 10]);
    assert_eq!(deal((3, 0), (4, 0)), [10, -10]);
    assert_eq!(deal((1, 0), (0, 0)), [-41, 41]);
    assert_eq!(deal((0, 0), (0, 1)), [41, -41]);
    assert_eq!(deal((1, 8), (0, 8)), [-1, 1]);
    assert_eq!(deal((u16::MAX, 8), (0, 0)), [-41, 41]);
}

#[test]
fn closing_and_agreeing_in_the_same_step_closes() {
    for closer in [HUMAN, OTHER] {
        on_both(|c, _| {
            begun_barter(c);
            turn(c, first(goods(FOOD, 0)));
            let agree = agrees(c);
            turn(c, by(closer, agree));
            let mut both = [agree; 2];
            both[closer as usize] = CLOSED;
            turn(c, both);
            assert_over(c);
        });
    }
}

#[test]
fn closing_declines_and_only_the_other_player_hears_so() {
    // Before the other has opened, with both open, and with one agreement.
    for stage in 0..3 {
        for closer in [HUMAN, OTHER] {
            on_both(|c, me| {
                arrived(c);
                turn(c, by(closer, OPENED));
                if stage > 0 {
                    turn(c, by(1 - closer, OPENED));
                }
                if stage > 1 {
                    turn(c, first(goods(FOOD, 0)));
                    let agree = agrees(c);
                    turn(c, by(1 - closer, agree));
                }
                let told = messages(c).len();
                turn(c, by(closer, CLOSED));
                assert_over(c);
                assert_eq!(messages(c)[told..], if me == closer { vec![] } else { vec![DECLINED] });
                // Orders that come too late find no barter.
                let before = shared(c);
                let agree = agrees(c);
                turn(c, [goods(FOOD, 0), agree]);
                assert_eq!(shared(c), before);
            });
        }
    }
}

#[test]
fn a_player_who_has_not_opened_it_cannot_close_it() {
    on_both(|c, _| {
        arrived(c);
        turn(c, first(OPENED));
        turn(c, second(CLOSED));
        assert_eq!(flags(c), (3, 1));
    });
}

#[test]
fn without_our_texts_every_end_has_the_message_of_the_original() {
    for time in [false, true] {
        let mut b = peer(HUMAN);
        b.own_texts = false;
        let c = &mut b.ctx();
        arrived(c);
        turn(c, first(OPENED));
        if time {
            for _ in 0..171 {
                turn(c, [NONE_OF; 2]);
            }
        } else {
            turn(c, second(OPENED));
            turn(c, second(CLOSED));
        }
        assert_over(c);
        assert_eq!(messages(c).last(), Some(&INTERRUPTED));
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
            assert_over(c);
            assert_eq!(messages(c).last(), Some(&INTERRUPTED));
        }
    }
}

#[test]
fn a_barter_ends_when_the_market_is_gone() {
    let gone: [fn(&mut Ctx, crate::layout::buildings::Building); 4] = [
        |c, m| crate::buildings::lifecycle::collapse(c, 20, m.owner(c)),
        |c, m| m.set_state(c, 0),
        |c, m| m.set_owner(c, 200),
        |c, m| m.set_kind(c, 1),
    ];
    for end in gone {
        for state in [(1, 1), (3, 1), (1, 3), (3, 3), (4, 4)] {
            on_both(|c, _| {
                // The trader of clan 0 comes to the market of clan 1, which has another one besides.
                let mine = slot_house(c, HUMAN, 0, 1);
                let theirs = slot_house(c, OTHER, 0, 2);
                member(c, mine, 8, 9, 0x1010);
                member(c, theirs, 9, 9, 0x1010);
                let market = house(c, 20, OTHER, 0x10, 0x2020);
                house(c, 21, OTHER, 0x10, 0x2424);
                put(c, 7, HUMAN, 0xa, 0x1f1f);
                crate::buildings::traffic::receive_unit(c, 20, 7, 0);
                assert_eq!((flags(c), PARTNER.get(c, 0)), ((1, 1), OTHER));
                FLAG_4E2E7C.set(c, 0, state.0);
                FLAG_4E2E7C.set(c, 1, state.1);
                // A unit that is still missing, for the barter that is agreed to.
                c.wr16(OFFER_UNITS + 4 * 2, 1);
                turn(c, [NONE_OF; 2]);
                assert_eq!(flags(c), state);
                end(c, market);
                let stocks = [HUMAN, OTHER].map(|clan| amounts(c, clan));
                turn(c, [NONE_OF; 2]);
                assert_eq!((flags(c), PARTNER.get(c, 0), PARTNER.get(c, 1)), ((0, 0), 0xff, 0xff));
                assert_eq!([HUMAN, OTHER].map(|clan| amounts(c, clan)), stocks);
                assert_eq!(messages(c).last(), Some(&INTERRUPTED));
            });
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

/// The units in the member list of hangar `b`.
fn inside(c: &mut Ctx, b: crate::layout::buildings::Building) -> Vec<u16> {
    entries(c, list(b)).into_iter().map(|e| e.1).collect()
}

#[test]
fn the_other_player_brings_the_units_asked_of_him() {
    on_both(|c, _| {
        let mine = slot_house(c, HUMAN, 0, 1);
        let theirs = slot_house(c, OTHER, 0, 2);
        // Each hangar has its clerk, who stays.
        member(c, mine, 8, 9, 0x1010);
        member(c, theirs, 9, 9, 0x1010);
        food_for_a_unit(c);
        turn(c, [NONE_OF; 2]);
        // Not made on the spot: waited for, and shown as missing to the one who owes it.
        assert_eq!((flags(c), inside(c, mine), inside(c, theirs)), ((4, 4), vec![8], vec![9]));
        let missing = |c: &mut Ctx| {
            [HUMAN, OTHER].map(|clan| {
                let list = crate::buildings::table_addr(c, 8, clan);
                entries(c, list)
            })
        };
        assert_eq!(missing(c), [vec![], vec![(6, 4)]]);
        member(c, theirs, 10, 4, 0x1010);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), inside(c, mine), inside(c, theirs)), ((0, 0), vec![8, 10], vec![9]));
        assert_eq!((unit(c, 10).owner(c), amounts(c, OTHER)), (HUMAN, [100, 102, 100]));
        assert_eq!(missing(c), [vec![], vec![]]);
    });
}

#[test]
fn only_the_units_agreed_on_change_hands() {
    on_both(|c, _| {
        // Room for the staff and three more.
        TYPE_8_LIMIT.set(c, 6);
        // Two hangars each: staff, units of the types agreed on and of others, colonists that are no staff.
        let (a1, a2) = (slot_house(c, HUMAN, 0, 1), slot_house(c, HUMAN, 1, 2));
        let (b1, b2) = (slot_house(c, OTHER, 0, 3), slot_house(c, OTHER, 1, 4));
        for (hangar, units) in [
            (a1, [(20, 0), (21, 9), (22, 4), (23, 0)]),
            (a2, [(24, 9), (25, 9), (26, 0), (27, 1)]),
            (b1, [(30, 9), (31, 4), (32, 4), (33, 0)]),
            (b2, [(34, 9), (35, 4), (36, 1), (37, 9)]),
        ] {
            for (slot, kind) in units {
                member(c, hangar, slot, kind, 0x1010);
            }
        }
        food_for_a_unit(c);
        // Two of type 0 and a colonist for three of type 4.
        c.wr16(OFFER_UNITS, 2);
        c.wr16(OFFER_UNITS + 9 * 2, 1);
        c.wr16(WANT_UNITS + 4 * 2, 3);
        turn(c, [NONE_OF; 2]);
        assert_eq!(flags(c), (0, 0));
        // The first in the order of the hangars; what comes goes to the first with room.
        assert_eq!((inside(c, a1), inside(c, a2)), (vec![21, 22, 31, 32], vec![24, 26, 27, 35]));
        assert_eq!((inside(c, b1), inside(c, b2)), (vec![30, 33, 20, 23], vec![34, 36, 37, 25]));
        for (clan, units) in [(HUMAN, [21, 22, 24, 26, 27, 31, 32, 35]), (OTHER, [20, 23, 25, 30, 33, 34, 36, 37])] {
            assert!(units.iter().all(|&u| unit(c, u).owner(c) == clan), "{clan}");
        }
        assert_eq!(messages(c).last(), Some(&DELIVERED));
    });
}

#[test]
fn the_staff_a_foreign_unit_and_too_few_do_not_make_a_delivery() {
    on_both(|c, _| {
        let mine = slot_house(c, HUMAN, 0, 1);
        let theirs = slot_house(c, OTHER, 0, 2);
        member(c, mine, 8, 9, 0x1010);
        member(c, theirs, 9, 9, 0x1010);
        member(c, theirs, 10, 4, 0x1010).set_owner(c, 3);
        arrived(c);
        FLAG_4E2E7C.set(c, 0, 4);
        FLAG_4E2E7C.set(c, 1, 4);
        c.wr16(OFFER_UNITS + 9 * 2, 1);
        turn(c, [NONE_OF; 2]);
        assert_eq!(flags(c), (4, 4));
        c.wr16(OFFER_UNITS + 9 * 2, 0);
        c.wr16(WANT_UNITS + 4 * 2, 1);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), inside(c, theirs)), ((4, 4), vec![9, 10]));
        // Two are asked for: one is not enough.
        unit(c, 10).set_owner(c, OTHER);
        c.wr16(WANT_UNITS + 4 * 2, 2);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), inside(c, theirs)), ((4, 4), vec![9, 10]));
        member(c, theirs, 11, 4, 0x1010);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), inside(c, theirs), inside(c, mine)), ((0, 0), vec![9], vec![8, 10, 11]));
    });
}

#[test]
fn eight_units_each_way_are_the_most_and_none_is_lost() {
    on_both(|c, _| {
        TYPE_8_LIMIT.set(c, 16);
        let mine = slot_house(c, HUMAN, 0, 1);
        let theirs = slot_house(c, OTHER, 0, 2);
        member(c, mine, 8, 9, 0x1010);
        member(c, theirs, 9, 9, 0x1010);
        begun_barter(c);
        for _ in 0..10 {
            turn(c, [[PICK, 1, 4, 0], [PICK, 1, 4, 1]]);
        }
        assert_eq!((c.rd16(OFFER_UNITS + 8), c.rd16(WANT_UNITS + 8)), (8, 8));
        // Nine there: one stays. The other's hangar is full of what he keeps besides.
        (20..29).for_each(|u| _ = member(c, mine, u, 4, 0x1010));
        (30..38).for_each(|u| _ = member(c, theirs, u, 4, 0x1010));
        (40..48).for_each(|u| _ = member(c, theirs, u, 0, 0x1010));
        let agree = agrees(c);
        turn(c, [agree, agree]);
        assert_eq!(flags(c), (0, 0));
        assert_eq!(inside(c, mine), [8, 28].into_iter().chain(30..38).collect::<Vec<_>>());
        assert_eq!(inside(c, theirs), [9].into_iter().chain(40..48).chain(20..28).collect::<Vec<_>>());
    });
}

#[test]
fn units_wait_for_a_hangar_to_go_to() {
    on_both(|c, _| {
        let theirs = slot_house(c, OTHER, 0, 2);
        member(c, theirs, 9, 9, 0x1010);
        member(c, theirs, 10, 4, 0x1010);
        food_for_a_unit(c);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), inside(c, theirs), amounts(c, OTHER)), ((4, 4), vec![9, 10], [100; 3]));
        slot_house(c, HUMAN, 0, 1);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), inside(c, theirs), amounts(c, OTHER)), ((0, 0), vec![9], [100, 102, 100]));
    });
}

#[test]
fn a_good_barter_pleases_the_other_clan_and_a_bad_one_is_no_offence() {
    // Four food for two stone, of price 10: the other clan wins 20, a fifth of which it likes. The other way round it
    // loses that, but it has agreed.
    for (offered, asked, liked) in [(4, 2, 4), (2, 4, 0), (3, 3, 0), (0, 4, 0)] {
        on_both(|c, _| {
            arrived(c);
            c.wr16(OFFER_STOCK + 2, offered);
            c.wr16(WANT_STOCK + 4, asked);
            FLAG_4E2E7C.set(c, 0, 4);
            FLAG_4E2E7C.set(c, 1, 4);
            let before = [attitude(c, OTHER, HUMAN), attitude(c, HUMAN, OTHER)];
            turn(c, [NONE_OF; 2]);
            assert_eq!(flags(c), (0, 0));
            assert_eq!([attitude(c, OTHER, HUMAN), attitude(c, HUMAN, OTHER)], [before[0] + liked, before[1]]);
        });
    }
}

#[test]
fn units_wait_for_the_goods_too() {
    on_both(|c, _| {
        slot_house(c, HUMAN, 0, 1);
        let theirs = slot_house(c, OTHER, 0, 2);
        member(c, theirs, 9, 9, 0x1010);
        member(c, theirs, 10, 4, 0x1010);
        food_for_a_unit(c);
        // Spent before it is given.
        stock(HUMAN as u32, FOOD).set_amount(c, 1);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), inside(c, theirs), amounts(c, OTHER)), ((4, 4), vec![9, 10], [100; 3]));
        stock(HUMAN as u32, FOOD).set_amount(c, 2);
        turn(c, [NONE_OF; 2]);
        assert_eq!((flags(c), inside(c, theirs), amounts(c, OTHER)), ((0, 0), vec![9], [100, 102, 100]));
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
        assert_over(c);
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
    // While he waits only the leaving is taken.
    for (zone, command) in [(0xcu32, 0), (0x15, 0), (0xe, CLOSE)] {
        crate::layout::map::SCROLL_X.set(c, 305 + 20 * (zone as u16 - 0xc));
        crate::layout::map::SCROLL_Y.set(c, 15);
        panel::click_state(c, OTHER);
        assert_eq!(record(c, OTHER)[0], command, "zone {zone:#x}");
    }
    turn(c, first(OPENED));
    let agree = agrees(c);
    let before = shared(c);
    for (zone, order) in [
        (0xc, [PAGE, 0, 1]),
        (0xd, [PAGE, 0, 2]),
        (0xe, [CLOSE, 0, 0]),
        (0x13, [PAGE, 1, 1]),
        (0x14, [PAGE, 1, 2]),
        (0x15, [agree[0], agree[1], agree[2]]),
    ] {
        crate::layout::map::SCROLL_X.set(c, 305 + 20 * (zone - 0xc));
        crate::layout::map::SCROLL_Y.set(c, 15);
        panel::click_state(c, OTHER);
        assert_eq!(record(c, OTHER)[..3], order, "zone {zone:#x}");
        assert_eq!(record(c, OTHER)[3], if zone == 0x15 { agree[3] } else { record(c, OTHER)[3] });
        assert!(shared(c) == before && record(c, HUMAN)[0] == 0);
    }
}

#[test]
fn the_rows_are_clicked_once_both_are_there_and_also_after_an_agreement() {
    let mut b = peer(OTHER);
    let c = &mut b.ctx();
    arrived(c);
    RECT_H.set(c, 0x140);
    CLICK_FLAG.set(c, 1);
    let rows = |c: &mut Ctx| {
        [0x7a, 0xbe].map(|y| {
            crate::layout::map::SCROLL_X.set(c, 0x40);
            crate::layout::map::SCROLL_Y.set(c, y);
            turn(c, [NONE_OF; 2]);
            panel::click_state(c, OTHER);
            record(c, OTHER)[0]
        })
    };
    turn(c, second(OPENED));
    assert_eq!(rows(c), [0, 0]);
    turn(c, first(OPENED));
    assert_eq!(rows(c), [TAKE_OFFERED, TAKE_WANTED]);
    turn(c, first(goods(FOOD, 0)));
    let agree = agrees(c);
    turn(c, first(agree));
    assert_eq!(agreements(c), (1, 0));
    assert_eq!(rows(c), [TAKE_OFFERED, TAKE_WANTED]);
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

#[test]
fn the_screen_shows_who_waits_and_who_has_agreed() {
    use crate::layout::video::{RECT_X, RECT_Y};
    use crate::port::testing::{clear_screen, pixel, sprite_screen};
    // The strip's signs, the other's and one's own; the button; the messenger's hat.
    const AT: [(u32, u32); 4] = [(0x36, 0x90), (0x6a, 0x90), (0x102, 0x12c), (0x71, 0x35)];
    // In the place of the hat is else a box with no unit.
    let (ok, offer, hat, none) = (0x12, 0x11, 0xfd, 0x2a);
    for me in [HUMAN, OTHER] {
        let mut b = peer(me);
        let c = &mut b.ctx();
        sprite_screen(c, 0x2900..0x2f20);
        RECT_X.set(c, 0);
        RECT_Y.set(c, 0);
        c.wr16(MARKER_X, 0x102);
        c.wr16(MARKER_Y, 0x12c);
        let seen = |c: &mut Ctx| {
            clear_screen(c);
            panel::draw(c, me);
            AT.map(|(x, y)| pixel(c, x, y))
        };
        let you = 1 - me;
        arrived(c);
        turn(c, by(me, OPENED));
        WORD_4E2938.set(c, 0, 4);
        TICK_COUNTER.set(c, 0x40);
        assert_eq!(seen(c), [0, 0, 4, hat], "the time that is left, and the messenger");
        turn(c, by(you, OPENED));
        assert_eq!(seen(c), [0, 0, 0, none], "nothing to offer yet");
        turn(c, first(goods(FOOD, 0)));
        assert_eq!(seen(c), [0, 0, offer, none]);
        let agree = agrees(c);
        turn(c, by(you, agree));
        // No clock on the button, whatever its count.
        WORD_4E2938.set(c, 0, 5);
        assert_eq!(seen(c), [ok, 0, ok, none], "he has agreed, and this player may");
        turn(c, first(goods(FOOD, 1)));
        assert_eq!(seen(c), [0, 0, offer, none], "taken back");
        let agree = agrees(c);
        turn(c, by(me, agree));
        assert_eq!(seen(c), [0, ok, 0, none], "this player waits for the other");
    }
}

#[test]
fn the_bar_shows_each_player_his_own_side_of_the_deal() {
    use crate::layout::video::{RECT_X, RECT_Y};
    use crate::port::testing::{clear_screen, pixel, sprite_screen};
    let (good, even, bad) = (0x30, 0xb4, 0x91);
    // How many rows of each colour the bar has for `me`, and whether the good and the bad lie on their own sides.
    let bars = |offered: u32, asked: u32| {
        [HUMAN, OTHER].map(|me| {
            let mut b = peer(me);
            let c = &mut b.ctx();
            sprite_screen(c, 0x2900..0x2f20);
            RECT_X.set(c, 0);
            RECT_Y.set(c, 0);
            begun_barter(c);
            for _ in 0..offered {
                turn(c, first(goods(FOOD, 0)));
            }
            for _ in 0..asked {
                turn(c, first(goods(FOOD, 1)));
            }
            clear_screen(c);
            panel::draw(c, me);
            let rows: Vec<u8> = (0xc8 - 0x54..=0xc8).map(|y| pixel(c, 0x100, y)).collect();
            assert!(rows[..41].iter().all(|&p| p != bad && p != even) && rows[44..].iter().all(|&p| p != good));
            [good, even, bad].map(|colour| rows.iter().filter(|&&p| p == colour).count())
        })
    };
    // With no agreement: it is there as soon as something is on the lists.
    assert_eq!(bars(0, 0), [[0, 0, 0], [0, 0, 0]]);
    assert_eq!(bars(2, 2), [[0, 3, 0], [0, 3, 0]]);
    assert_eq!(bars(4, 3), [[0, 3, 10], [10, 3, 0]]);
    assert_eq!(bars(3, 4), [[10, 3, 0], [0, 3, 10]]);
    assert_eq!(bars(1, 0), [[0, 3, 41], [41, 3, 0]]);
}
