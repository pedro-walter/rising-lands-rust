//! Fix C57: an order that is run some turns after the click (fix C55) names a unit or a building by its number, and the
//! game gives the number of a dead one to the next that is made. So every peer remembers in which turn each was made
//! ([`Extra::born`](crate::savegame::extra::Extra::born)), and a record says how long ago its order was given
//! ([`super::ahead`]): an order that names something made after the click is not run.

use super::stale::{BUILDING, TO_BUILDING, UNIT};
use crate::buildings::{queue, rally};
use crate::port::Ctx;
use crate::rules::Fix;

/// How many turns a birth is remembered: longer than an order can be on its way.
const KEEP: u32 = 0xff;

/// A unit or a building that is still young.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Born {
    /// [`UNIT`] or [`BUILDING`].
    pub what: u8,
    pub id: u16,
    /// The first turn whose click can be meant for it.
    pub turn: u32,
}

fn on(ctx: &Ctx) -> bool {
    ctx.rules().has(Fix::C57) && super::ahead::on(ctx)
}

fn note(ctx: &mut Ctx, what: u16, id: u16) {
    if !on(ctx) {
        return;
    }
    let turn = ctx.state().ahead.next_click();
    let (what, born) = (what as u8, &mut ctx.state_mut().extra.born);
    match born.binary_search_by_key(&(what, id), |b| (b.what, b.id)) {
        Ok(i) => born[i].turn = turn,
        Err(i) => born.insert(i, Born { what, id, turn }),
    }
}

/// Unit `id` has been made.
pub fn unit(ctx: &mut Ctx, id: u16) {
    note(ctx, UNIT, id);
}

/// Building `id` has been founded.
pub fn building(ctx: &mut Ctx, id: u16) {
    note(ctx, BUILDING, id);
}

/// Forgets those who are no longer young in `turn`.
pub(super) fn forget_old(ctx: &mut Ctx, turn: u32) {
    let born = &mut ctx.state_mut().extra.born;
    if !born.is_empty() {
        born.retain(|b| b.turn + KEEP > turn);
    }
}

/// The unit and the buildings that order `command` names by their numbers, with the words after it.
fn named(command: u16, [a, b, c]: [u16; 3]) -> [Option<(u16, u16)>; 2] {
    let store = (b == TO_BUILDING).then_some((BUILDING, c));
    let either = matches!(a, UNIT | BUILDING).then_some((a, b));
    match command {
        0x2 | 0xa | 0x15 | 0x21 | rally::CLEAR | queue::ADD => [Some((BUILDING, a)), None],
        0x6..=0x8 => [store, None],
        0x13 => [Some((BUILDING, a)), store],
        0x9 | 0x24 => [Some((UNIT, a)), None],
        0xe | 0x10 | 0x14 => [either, None],
        0x16 => [(b == UNIT).then_some((UNIT, c)), None],
        0x22 => [Some((BUILDING, b)), None],
        rally::SET => [Some((BUILDING, a)), (b == rally::TO_BUILDING).then_some((BUILDING, c))],
        _ => [None, None],
    }
}

fn is_newer(ctx: &Ctx, clan: u8, what: u16, id: u16) -> bool {
    let click = ctx.state().ahead.clicked(clan);
    let born = &ctx.state().extra.born;
    let at = born.binary_search_by_key(&(what as u8, id), |b| (b.what, b.id));
    at.is_ok_and(|i| born[i].turn > click)
}

/// Whether the order of `clan` that is run now names something that was made only after the click. The words after the
/// command are not even read without the fix.
pub(super) fn is_named(ctx: &Ctx, clan: u8, command: u16, words: impl Fn(&Ctx) -> [u16; 3]) -> bool {
    on(ctx) && named(command, words(ctx)).into_iter().flatten().any(|(what, id)| is_newer(ctx, clan, what, id))
}

/// The same for the gate that the player of `clan` clicked.
pub(super) fn is_gate(ctx: &Ctx, clan: u8, id: u16) -> bool {
    on(ctx) && is_newer(ctx, clan, BUILDING, id)
}

#[cfg(test)]
#[path = "newborn_tests.rs"]
mod tests;
