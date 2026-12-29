//! Fix C53: the barter of a network game, alike on every peer. In the original the opening of the screen, its
//! clicks and the steps of a barter are run by the machine of the player who looks at them, for a partner that is a
//! computer clan. Here a click in the screen is an order in the record of the player who clicks ([`order`]), run by
//! every peer in the same step ([`run`]), and every peer steps every barter, in the place of its player ([`step`]).
//!
//! The clan whose trader came to the market, the asker, has the lists of the barter (offer: what it gives; want: what
//! it asks of the other), as in the original. Both players see and change the same lists.

use super::panel::agree;
use super::{countdown_of, flow, reset_pair, swap, take_offered, take_wanted};
use crate::layout::SCREEN_ID;
use crate::layout::misc::SELECTION_BYTE;
use crate::layout::players::{CONTROLLER_HUMAN, CONTROLLER_NONE, ClanState};
use crate::layout::trade::*;
use crate::layout::units::LIST_OWNER;
use crate::misc::{slots, small};
use crate::players;
use crate::port::{Ctx, Mem};
use crate::rules::Fix;

/// The orders of the original that a click in the screen gives.
pub const CLOSE: u16 = 0x18;
pub const PICK: u16 = 0x1a;
pub const TAKE_OFFERED: u16 = 0x1b;
pub const TAKE_WANTED: u16 = 0x1c;
/// Orders of ours, past the original's last (0x27): the screen opened, its page changed (whose rows: 0 the asker's,
/// 1 the other's; the page, [`PANEL_STATE`]), and the click that offers the barter and then agrees to it.
pub const OPEN_SCREEN: u16 = 0x28;
pub const PAGE: u16 = 0x29;
pub const AGREE: u16 = 0x2a;

/// "Your opponent interrupted the market", "our trader arrived" and "an enemy trader arrived".
const INTERRUPTED: u16 = 0x259;
const OURS_ARRIVED: u16 = 0x25e;
const THEIRS_ARRIVED: u16 = 0x25d;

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

/// Whether the units `clan` gives have to be brought by a player, whoever he trades with: the original has the
/// units of the partner made on the spot, as those of a computer clan are.
pub(super) fn brings_units(ctx: &mut Ctx, clan: u8) -> bool {
    on(ctx) && human(ctx, clan)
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
        let left = if clan == asker { other } else { asker };
        if left == LIST_OWNER.get(ctx) {
            crate::messages::push(ctx, 0x21, INTERRUPTED);
        }
        layout(ctx, asker, other);
        return true;
    }
    if state != 3 {
        return true;
    }
    // What is asked for stands once the barter is offered.
    let fixed = OPEN.get(ctx, a) != 0;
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
        AGREE if agree(ctx, asker) => layout(ctx, asker, other),
        _ => {}
    }
    true
}

/// A step of every barter with a player in it, on every peer: the original's two steps ([`countdown_of`],
/// [`swap::tick_step_of`]) in the place of the asker, or of the asked if the asker is a computer clan. A barter whose
/// player has left the game, or whose clan is no more, ends.
pub fn step(ctx: &mut Ctx) {
    for asker in 0..4u8 {
        let other = PARTNER.get(ctx, asker as u32);
        if SELF_ONLY.get(ctx, asker as u32) != 1 || other >= 4 {
            continue;
        }
        let gone = |ctx: &mut Ctx, clan: u8| {
            players::controller(ctx, clan) == CONTROLLER_NONE || ClanState::at(clan as u32).eliminated(ctx) != 0
        };
        if gone(ctx, asker) || gone(ctx, other) {
            reset_pair(ctx, asker, other);
            tell(ctx, asker, other, INTERRUPTED);
            layout(ctx, asker, other);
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
