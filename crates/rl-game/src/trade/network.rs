//! Fix C53: the barter of a network game, alike on every peer. In the original the opening of the screen, its
//! clicks and the steps of a barter are run by the machine of the player who looks at them, for a partner that is a
//! computer clan. Here a click in the screen is an order in the record of the player who clicks ([`order`]), run by
//! every peer in the same step ([`run`]), and every peer steps every barter, in the place of its player ([`step`]).
//!
//! The clan whose trader came to the market, the asker, has the lists of the barter (offer: what it gives; want: what
//! it asks of the other), as in the original. Both players see and change the same lists.
//!
//! Between two players (P6-79) each opens the screen for himself ([`FLAG_4E2E7C`] of his clan: 1 the messenger is
//! there, 3 he has the screen open, 4 agreed) and each agrees for himself ([`OPEN`] of his clan), at any price: the
//! screen shows each what he wins or loses ([`gain`]). A change of the lists takes both agreements back, and no clock
//! runs once both are there. What was agreed on changes hands in [`super::delivery`]. A barter with a computer clan goes
//! by the original's rules, its price and clock too.

use super::panel::agree;
use super::{countdown_of, flow, list_value, reset_pair, stock_row, swap, take_offered, take_wanted, unit_row};
use crate::layout::buildings::Building;
use crate::layout::misc::SELECTION_BYTE;
use crate::layout::players::{CONTROLLER_HUMAN, CONTROLLER_NONE, ClanState};
use crate::layout::trade::*;
use crate::layout::units::LIST_OWNER;
use crate::layout::{SCREEN_ID, TICK_COUNTER};
use crate::misc::{slots, small};
use crate::players;
use crate::port::{Ctx, Mem};
use crate::rules::Fix;
use rl_mem::Array;

/// The orders of the original that a click in the screen gives.
pub const CLOSE: u16 = 0x18;
pub const PICK: u16 = 0x1a;
pub const TAKE_OFFERED: u16 = 0x1b;
pub const TAKE_WANTED: u16 = 0x1c;
/// Orders of ours, past the original's last (0x27): the screen opened, its page changed (whose rows: 0 the asker's,
/// 1 the other's; the page, [`PANEL_STATE`]), and the click that offers the barter and then agrees to it (between two
/// players with the [`fingerprint`] of the lists he sees).
pub const OPEN_SCREEN: u16 = 0x28;
pub const PAGE: u16 = 0x29;
pub const AGREE: u16 = 0x2a;

/// "Your opponent interrupted the market", "delivered", "our trader arrived" and "an enemy trader arrived".
const INTERRUPTED: u16 = 0x259;
pub(super) const DELIVERED: u16 = 0x25b;
const OURS_ARRIVED: u16 = 0x25e;
const THEIRS_ARRIVED: u16 = 0x25d;
/// Messages of ours, past the original's last (0x25e; `rl_host::texts`): the other did not open his screen in time, the
/// other player declined.
const TIME_RAN_OUT: u16 = 0x25f;
const DECLINED: u16 = 0x260;

/// The counts of [`TIMES`] that a player waits for the other to open: as long as an offer stands in the original.
const OPENS_WITHIN: u16 = 0x11;

/// The market the asker's trader came to, as its number plus one (0 unknown): in the word of the other clan of a barter
/// between two players that is the clock of the opening for the asker.
const MARKET: Array<u16> = WORD_4E2938;
/// The building type of a market, and the building state of one that comes down.
const MARKET_TYPE: u8 = 0x10;
const COMING_DOWN: u8 = 3;

/// Whether barters run alike on every peer: in a network game with fix C53. The rules are asked first, so that
/// without the fix nothing is read that the original does not read.
pub fn on(ctx: &Ctx) -> bool {
    ctx.rules().has(Fix::C53) && SELECTION_BYTE.get(ctx) != 0
}

/// Empties what the barters played before in the same run left (the lists, their copies, the pages, the taken units),
/// for a network game that starts: each peer has its own past. The original resets the barters themselves only.
pub fn forget(ctx: &mut Ctx) {
    if !on(ctx) {
        return;
    }
    // The units taken last ([`TAKEN_UNITS_A`] and `B`), then every list and flag from the offers to the given flags.
    for at in (TAKEN_UNITS_A..TAKEN_UNITS_B + 0x10).chain(OFFER_UNITS..GIVEN_FLAGS + 4 * UNIT_TYPES) {
        ctx.wr8(at, 0);
    }
    for clan in 0..4 {
        SWAP_FLAG.set(ctx, clan, 0);
        PANEL_STATE.set(ctx, clan, 1);
    }
}

/// The asker and the other clan of the barter `clan` is in.
fn pair_of(ctx: &Ctx, clan: u8) -> Option<(u8, u8)> {
    let partner = PARTNER.get(ctx, clan as u32);
    if partner >= 4 {
        return None;
    }
    let pair = if SELF_ONLY.get(ctx, clan as u32) == 1 { (clan, partner) } else { (partner, clan) };
    (FLAG_4E2E7C.get(ctx, pair.0 as u32) != 0).then_some(pair)
}

fn human(ctx: &mut Ctx, clan: u8) -> bool {
    players::controller(ctx, clan) == CONTROLLER_HUMAN
}

/// The asker and the other clan of the barter `clan` is in, if it is one between two players of a network game.
pub(crate) fn between_players(ctx: &mut Ctx, clan: u8) -> Option<(u8, u8)> {
    if !on(ctx) {
        return None;
    }
    pair_of(ctx, clan).filter(|&(asker, other)| human(ctx, asker) && human(ctx, other))
}

/// Whether the barter between two players has begun: both have opened it.
fn begun(ctx: &Ctx, (asker, other): (u8, u8)) -> bool {
    [asker, other].iter().all(|&c| FLAG_4E2E7C.get(ctx, c as u32) == 3)
}

/// Whether `clan` has its screen open and waits for the other player to open his.
pub(super) fn waiting(ctx: &mut Ctx, clan: u8) -> bool {
    between_players(ctx, clan).is_some_and(|pair| !begun(ctx, pair))
}

/// In a barter between two players: whether `clan` has agreed, and whether the other has.
pub(super) fn agreed(ctx: &mut Ctx, clan: u8) -> Option<(bool, bool)> {
    let (asker, other) = between_players(ctx, clan)?;
    let has = |c: u8| OPEN.get(ctx, c as u32) != 0;
    Some((has(clan), has(if clan == asker { other } else { asker })))
}

/// The two players' trader has come to building `id`, the market of `other`.
pub(crate) fn at_market(ctx: &mut Ctx, other: u8, id: u16) {
    if between_players(ctx, other).is_some() {
        MARKET.set(ctx, other as u32, id.wrapping_add(1));
    }
}

/// Whether the market of `other` that the trader came to is gone.
fn market_gone(ctx: &Ctx, other: u8) -> bool {
    let Some(id) = MARKET.get(ctx, other as u32).checked_sub(1) else { return false };
    let b = Building::at(id as u32);
    b.kind(ctx) != MARKET_TYPE || b.owner(ctx) != other || matches!(b.state(ctx), 0 | COMING_DOWN)
}

/// The bytes of the lists of the barter of `asker`.
fn lists(ctx: &Ctx, asker: u8) -> Vec<u8> {
    let (units, stocks) = (unit_row(asker), stock_row(asker));
    [(OFFER_UNITS + units, UNIT_ROW), (WANT_UNITS + units, UNIT_ROW)]
        .into_iter()
        .chain([(OFFER_STOCK + stocks, STOCK_ROW), (WANT_STOCK + stocks, STOCK_ROW)])
        .flat_map(|(at, n)| (at..at + n).map(|i| ctx.rd8(i)))
        .collect()
}

/// Three words that tell the lists of `asker` from others (FNV-1a): an agreement holds for the lists its player saw.
pub(super) fn fingerprint(ctx: &Ctx, asker: u8) -> [u16; 3] {
    let hash = lists(ctx, asker)
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3));
    [hash as u16, (hash >> 16) as u16, (hash >> 32) as u16]
}

/// Whether nothing is on the lists of the barter of `asker`: the one deal between two players that is none.
pub(super) fn nothing(ctx: &Ctx, asker: u8) -> bool {
    lists(ctx, asker).iter().all(|&b| b == 0)
}

/// What `clan` gets and what it gives by the lists of the barter of `asker`, by the plain prices.
pub(super) fn gets_and_gives(ctx: &Ctx, asker: u8, clan: u8) -> (i32, i32) {
    let offer = list_value(ctx, asker, OFFER_UNITS, OFFER_STOCK);
    let want = list_value(ctx, asker, WANT_UNITS, WANT_STOCK);
    if clan == asker { (want, offer) } else { (offer, want) }
}

/// The part of the dearer list that `clan` wins (or, below zero, loses) by the barter of `asker`, in `whole` steps:
/// 0 is even, `whole` a gift. A difference too small for a step counts as one.
pub(super) fn gain(ctx: &Ctx, asker: u8, clan: u8, whole: i32) -> i32 {
    let (gets, gives) = gets_and_gives(ctx, asker, clan);
    let (won, dearer) = (gets as i64 - gives as i64, gets.max(gives) as i64);
    if won == 0 {
        return 0;
    }
    let steps = (won * whole as i64 / dearer) as i32;
    if steps == 0 { won.signum() as i32 } else { steps }
}

/// The message `ours`, or the original's of an interrupted barter where the texts are not ours.
fn why(ctx: &mut Ctx, ours: u16) -> u16 {
    if ctx.own_texts() { ours } else { INTERRUPTED }
}

/// Pushes message `value` about the barter of `a` and `b`; with the fix only to the two.
pub(super) fn tell(ctx: &mut Ctx, a: u8, b: u8, value: u16) {
    let me = LIST_OWNER.get(ctx);
    if !on(ctx) || me == a || me == b {
        crate::messages::push(ctx, 0x21, value);
    }
}

/// Tells the players of a barter that `asker`'s trader has come to `other`'s market.
pub(super) fn tell_start(ctx: &mut Ctx, asker: u8, other: u8) {
    let me = LIST_OWNER.get(ctx);
    if me == asker {
        crate::messages::push(ctx, 0x21, OURS_ARRIVED);
    } else if me == other {
        crate::messages::push(ctx, 0x21, THEIRS_ARRIVED);
    }
}

/// Gives order `command` of a click in the barter of `asker`: with the fix in the record of the player who clicks,
/// and with the side of the lists he points at (each player has his own [`SIDE`]).
pub(super) fn order(ctx: &mut Ctx, asker: u8, command: u16, x: u16, y: u16) {
    if on(ctx) {
        let side = SIDE.get(ctx, asker as u32) as u16;
        small::set_record(ctx, LIST_OWNER.get(ctx), command, x, y, side, 0);
    } else {
        small::set_record(ctx, asker, command, x, y, 0, 0);
    }
}

/// Gives the order of a click that agrees to the barter of `asker`, as this player sees it.
pub(super) fn order_agree(ctx: &mut Ctx, asker: u8) {
    let me = LIST_OWNER.get(ctx);
    if between_players(ctx, asker).is_some() {
        let [x, y, side] = fingerprint(ctx, asker);
        small::set_record(ctx, me, AGREE, x, y, side, 0);
    } else {
        order(ctx, asker, AGREE, 0, 0);
    }
}

/// Lays out the zones of the game's screen again, if this is the machine of one of the two.
fn layout(ctx: &mut Ctx, a: u8, b: u8) {
    let me = LIST_OWNER.get(ctx);
    if (me == a || me == b) && SCREEN_ID.get(ctx) == crate::layout::SCREEN_IN_GAME {
        slots::layout_slots(ctx, 1);
    }
}

/// Runs order `command` of `clan` with the words `x`, `y` and `side`, if it is one of a barter; false if not.
/// An order that came too late (the barter closed or agreed to by the other player's order of the same step) does
/// nothing, but a barter agreed to and closed in the same step is closed, whoever comes first.
pub fn run(ctx: &mut Ctx, clan: u8, command: u16, [x, y, side]: [u16; 3]) -> bool {
    if !matches!(command, CLOSE | PICK..=TAKE_WANTED | OPEN_SCREEN..=AGREE) {
        return false;
    }
    let Some((asker, other)) = pair_of(ctx, clan) else { return true };
    if human(ctx, asker) && human(ctx, other) {
        run_between_players(ctx, (asker, other), clan, command, [x, y, side]);
        return true;
    }
    let a = asker as u32;
    let state = FLAG_4E2E7C.get(ctx, a);
    if command == OPEN_SCREEN {
        if state == 1 || state == 2 {
            FLAG_4E2E7C.set(ctx, a, 3);
            if human(ctx, other) {
                FLAG_4E2E7C.set(ctx, other as u32, 3);
            }
            layout(ctx, asker, other);
        }
        return true;
    }
    if command == CLOSE && (state == 3 || state == 4) {
        reset_pair(ctx, asker, other);
        layout(ctx, asker, other);
        return true;
    }
    if state != 3 {
        return true;
    }
    match command {
        AGREE if agree(ctx, asker) => layout(ctx, asker, other),
        AGREE => {}
        // What is asked for stands once the barter is offered.
        _ => change(ctx, (asker, other), command, [x, y, side], OPEN.get(ctx, a) != 0),
    }
    true
}

/// Runs an order that changes the lists of a barter, or a page of the screen; with `fixed` what is asked for stands.
fn change(ctx: &mut Ctx, (asker, other): (u8, u8), command: u16, [x, y, side]: [u16; 3], fixed: bool) {
    let a = asker as u32;
    match command {
        PICK if side == 0 || !fixed => {
            let items = if x == 1 { UNIT_TYPES } else { STOCK_KINDS };
            if (y as u32) < items {
                let own = SIDE.get(ctx, a);
                SIDE.set(ctx, a, side as u8);
                flow::pick_add(ctx, asker, x as u8, y as u8);
                SIDE.set(ctx, a, own);
            }
        }
        TAKE_OFFERED => take_offered(ctx, asker, x as u8),
        TAKE_WANTED if !fixed => take_wanted(ctx, asker, x as u8),
        PAGE => {
            let (whose, arrows) = if x == 0 {
                (asker, [ARROW_OWN_UP, ARROW_OWN_DOWN])
            } else {
                (other, [ARROW_PARTNER_UP, ARROW_PARTNER_DOWN])
            };
            PANEL_STATE.set(ctx, whose as u32, y);
            for at in arrows {
                ctx.wr8(at, 0);
            }
        }
        _ => {}
    }
}

/// [`run`] in a barter between two players.
fn run_between_players(ctx: &mut Ctx, pair: (u8, u8), clan: u8, command: u16, words: [u16; 3]) {
    let (asker, other) = pair;
    let (a, c) = (asker as u32, clan as u32);
    let state = FLAG_4E2E7C.get(ctx, c);
    match command {
        // For himself alone; the clock starts for the other player, and stops when both are there.
        OPEN_SCREEN if state == 1 => {
            FLAG_4E2E7C.set(ctx, c, 3);
            WORD_4E2938.set(ctx, a, 0);
            layout(ctx, asker, other);
        }
        CLOSE if state == 3 || state == 4 => {
            reset_pair(ctx, asker, other);
            let left = if clan == asker { other } else { asker };
            if left == LIST_OWNER.get(ctx) {
                let value = why(ctx, DECLINED);
                crate::messages::push(ctx, 0x21, value);
            }
            layout(ctx, asker, other);
        }
        OPEN_SCREEN | CLOSE => {}
        _ if !begun(ctx, pair) => {}
        AGREE => {
            // Not to lists that the other player has just changed, nor to nothing for nothing. Any price will do.
            if words != fingerprint(ctx, asker) || nothing(ctx, asker) {
                return;
            }
            OPEN.set(ctx, c, 1);
        }
        _ => {
            let before = lists(ctx, asker);
            change(ctx, pair, command, words, false);
            if lists(ctx, asker) != before {
                OPEN.set(ctx, a, 0);
                OPEN.set(ctx, other as u32, 0);
            }
        }
    }
}

/// A step of every barter with a player in it, on every peer: the original's two steps ([`countdown_of`],
/// [`swap::tick_step_of`]) in the place of the asker, or of the asked if the asker is a computer clan. A barter whose
/// player has left the game, or whose clan is no more, ends; between two players also one whose market is gone.
pub fn step(ctx: &mut Ctx) {
    for asker in 0..4u8 {
        let other = PARTNER.get(ctx, asker as u32);
        if SELF_ONLY.get(ctx, asker as u32) != 1 || other >= 4 {
            continue;
        }
        let gone = |ctx: &mut Ctx, clan: u8| {
            players::controller(ctx, clan) == CONTROLLER_NONE || ClanState::at(clan as u32).eliminated(ctx) != 0
        };
        let between = between_players(ctx, asker).is_some();
        if gone(ctx, asker) || gone(ctx, other) || (between && market_gone(ctx, other)) {
            reset_pair(ctx, asker, other);
            tell(ctx, asker, other, INTERRUPTED);
            layout(ctx, asker, other);
            continue;
        }
        if between {
            step_between_players(ctx, (asker, other));
            continue;
        }
        let player = if human(ctx, asker) {
            asker
        } else if human(ctx, other) {
            other
        } else {
            continue;
        };
        countdown_of(ctx, asker);
        if PARTNER.get(ctx, asker as u32) == other {
            swap::tick_step_of(ctx, player, player);
        }
    }
}

/// A step of a barter between two players: it ends when one waits too long for the other to open his screen. Once both
/// have, they may take their time. When both have agreed, after the orders of a step, so that a change in the same step takes
/// it back whoever gives it, the deal is made; the time to deliver is the original's.
fn step_between_players(ctx: &mut Ctx, pair: (u8, u8)) {
    let (asker, other) = pair;
    let a = asker as u32;
    if begun(ctx, pair) && agreed(ctx, asker) == Some((true, true)) {
        FLAG_4E2E7C.set(ctx, a, 4);
        FLAG_4E2E7C.set(ctx, other as u32, 4);
        layout(ctx, asker, other);
    }
    let state = [asker, other].map(|c| FLAG_4E2E7C.get(ctx, c as u32));
    if state == [4, 4] {
        swap::tick_step_of(ctx, asker, asker);
        return;
    }
    if !state.contains(&3) || begun(ctx, pair) {
        return;
    }
    if TICK_COUNTER.get(ctx).is_multiple_of(TIMES.get(ctx) as u32) {
        let v = WORD_4E2938.get(ctx, a);
        WORD_4E2938.set(ctx, a, v.wrapping_add(1));
    }
    if WORD_4E2938.get(ctx, a) >= OPENS_WITHIN {
        reset_pair(ctx, asker, other);
        let value = why(ctx, TIME_RAN_OUT);
        tell(ctx, asker, other, value);
        layout(ctx, asker, other);
    }
}
