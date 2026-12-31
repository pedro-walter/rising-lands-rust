//! Fix C56: production queues (P6-86). A player has one queue for each type of building that trains, and any free
//! building of the type takes the next order from it ([`step`]). A unit is paid when its training starts; until then
//! the order waits, for stock and for a building with more than one colonist inside. The queues are data of ours
//! ([`crate::savegame::extra::Extra::queues`]), changed by orders in the player's command record ([`run`]), so that
//! every peer of a network game has the same ones.
//!
//! For the screen: the orders [`ADD`], [`TAKE_OUT`] and [`REPEAT`], given with [`crate::misc::small::set_record`];
//! [`makes`] says which types have a queue, [`of`] what waits in one, [`in_training`] what is being made.

use super::orders::order_unit_in;
use super::rally::{is_empty, is_of};
use super::roster::count_group_kind_9;
use crate::groups::{self, List};
use crate::layout::buildings::{Building, CLAN_BUILDING, ClanList};
use crate::layout::players::CONTROLLER_HUMAN;
use crate::players;
use crate::port::Ctx;
use crate::rules::Fix;

/// The orders of a command record, past those of the rally points ([`super::rally`]). A unit put in the queue of a
/// building's type; at once in training there if the queue is empty and the building free (words 1 and 2: the
/// building, the unit's type).
pub const ADD: u16 = 0x2d;
/// A unit taken out of a queue (words 1 to 3: the type of building, the place from 0, the unit's type there).
pub const TAKE_OUT: u16 = 0x2e;
/// Whether an emptied queue goes on with its last unit (words 1 and 2: the type of building, 0 or 1).
pub const REPEAT: u16 = 0x2f;
/// The original's order of a unit from the building selected (word 1: the unit's type).
const BY_HAND: u16 = 0x11;

/// The most units that wait in a queue.
pub const MOST: usize = 20;
/// The kind of the entries of a building type's list that are units to train.
const TRAINED: u8 = 6;

/// The queue of `clan` for its buildings of type `kind`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Queue {
    pub clan: u8,
    pub kind: u8,
    /// The types of the units that wait, the next one first.
    pub units: Vec<u8>,
    /// The type of the last unit whose training began.
    pub last: Option<u8>,
    /// Go on with [`Queue::last`] when no unit waits.
    pub repeat: bool,
}

/// What a building of type `kind` can train; nothing if the type has no queue. Workshop, library and heliport have
/// steps of their own.
pub fn makes(kind: u8) -> &'static [u8] {
    match kind {
        1 => &[0, 1, 2, 8],
        2 => &[5, 6, 7],
        0xd => &[3, 0x19],
        0xf | 0x14 => &[4],
        0x10 => &[0xa],
        _ => &[],
    }
}

/// The type of building `id`, if `clan` has it and its type has a queue that he can use now.
pub fn usable(ctx: &mut Ctx, id: u16, clan: u8) -> Option<u8> {
    if !ctx.rules().has(Fix::C56) || id as u32 >= Building::COUNT || !is_of(ctx, id, clan) {
        return None;
    }
    Some(Building::at(id as u32).kind(ctx)).filter(|&kind| !makes(kind).is_empty())
}

impl Queue {
    fn key(&self) -> (u8, u8) {
        (self.clan, self.kind)
    }

    /// Whether it says anything. One that does not is not kept.
    pub fn is_used(&self) -> bool {
        !self.units.is_empty() || self.last.is_some() || self.repeat
    }

    /// Whether there can be such a queue.
    pub fn is_sound(&self) -> bool {
        let made = makes(self.kind);
        self.clan < 4
            && !made.is_empty()
            && self.is_used()
            && self.units.len() <= MOST
            && self.units.iter().chain(&self.last).all(|u| made.contains(u))
    }

    fn next(&self) -> Option<u8> {
        self.units.first().copied().or(self.last.filter(|_| self.repeat))
    }

    fn started(&mut self, unit: u8) {
        self.last = Some(unit);
    }
}

fn find(ctx: &Ctx, clan: u8, kind: u8) -> Result<usize, usize> {
    ctx.state().extra.queues.binary_search_by_key(&(clan, kind), Queue::key)
}

/// The queue of `clan` for its buildings of type `kind`, if one was ever used.
pub fn of<'a>(ctx: &'a Ctx<'_>, clan: u8, kind: u8) -> Option<&'a Queue> {
    if !ctx.rules().has(Fix::C56) {
        return None;
    }
    Some(&ctx.state().extra.queues[find(ctx, clan, kind).ok()?])
}

/// Changes the queue, which is there from now on if it was not; and no longer if nothing is left in it.
fn change<R>(ctx: &mut Ctx, clan: u8, kind: u8, with: impl FnOnce(&mut Queue) -> R) -> R {
    let at = find(ctx, clan, kind);
    let queues = &mut ctx.state_mut().extra.queues;
    let i = at.unwrap_or_else(|i| {
        queues.insert(i, Queue { clan, kind, units: Vec::new(), last: None, repeat: false });
        i
    });
    let r = with(&mut queues[i]);
    if !queues[i].is_used() {
        queues.remove(i);
    }
    r
}

/// The buildings of `clan` of type `kind` that are training, with the unit's type, in the order of the buildings.
pub fn in_training(ctx: &mut Ctx, clan: u8, kind: u8) -> Vec<(u16, u8)> {
    let mut found = Vec::new();
    for id in 0..Building::COUNT {
        let b = Building::at(id);
        if b.kind(ctx) == kind && b.training_active(ctx) != 0 && is_of(ctx, id as u16, clan) {
            found.push((id as u16, b.tag(ctx)));
        }
    }
    found
}

/// Whether the clan can order `unit` from its buildings of type `kind`: it is in the list that the screen shows.
fn offers(ctx: &mut Ctx, clan: u8, kind: u8, unit: u8) -> bool {
    makes(kind).contains(&unit)
        && groups::count_matching(ctx, List::Clan(ClanList::of(clan, kind)), TRAINED, unit as u16) as u16 != 0
}

/// Whether a building that `clan` may train in stands: its own, or one that nobody is in.
fn has_place(ctx: &mut Ctx, clan: u8, kind: u8) -> bool {
    (0..Building::COUNT)
        .any(|id| Building::at(id).kind(ctx) == kind && (is_of(ctx, id as u16, clan) || is_empty(ctx, id as u16)))
}

/// Building `id` of `clan` begins to train `unit`, if it is free, has at least `inside` colonists and the clan can pay.
fn start(ctx: &mut Ctx, clan: u8, id: u16, unit: u8, inside: u16) -> bool {
    count_group_kind_9(ctx, id) as u16 >= inside && order_unit_in(ctx, id, unit, clan)
}

/// Runs order `command` of `clan` with the words after it, if it is one of a queue; false if not, and without the
/// fix, when the words are not even read. An order that makes no sense (by now) does nothing.
pub fn run(ctx: &mut Ctx, clan: u8, command: u16, words: impl Fn(&Ctx) -> [u16; 3]) -> bool {
    if !matches!(command, ADD | TAKE_OUT | REPEAT | BY_HAND) || !ctx.rules().has(Fix::C56) {
        return false;
    }
    let [a, b, c] = words(ctx);
    match command {
        ADD => add(ctx, clan, a, b),
        TAKE_OUT => take_out(ctx, clan, a, b, c),
        REPEAT => repeat(ctx, clan, a, b),
        _ => return by_hand(ctx, clan, a),
    }
    true
}

fn add(ctx: &mut Ctx, clan: u8, id: u16, unit: u16) {
    let Ok(unit) = u8::try_from(unit) else { return };
    if id as u32 >= Building::COUNT || !is_of(ctx, id, clan) {
        return;
    }
    let kind = Building::at(id as u32).kind(ctx);
    if !offers(ctx, clan, kind, unit) {
        return;
    }
    let none_waits = of(ctx, clan, kind).is_none_or(|q| q.units.is_empty());
    // On an empty queue it is an order as the original's: the last colonist will do.
    let started = none_waits && start(ctx, clan, id, unit, 1);
    change(ctx, clan, kind, |q| {
        if started {
            q.started(unit);
        } else if q.units.len() < MOST {
            q.units.push(unit);
        }
    });
}

/// The original's order, from the screen as it is without a look of the queues: it goes behind the units that wait. On
/// an empty queue it stays what it is. False: the original's way.
fn by_hand(ctx: &mut Ctx, clan: u8, unit: u16) -> bool {
    let id = CLAN_BUILDING.get(ctx, clan as u32);
    if id as u32 >= Building::COUNT || !is_of(ctx, id, clan) {
        return false;
    }
    let kind = Building::at(id as u32).kind(ctx);
    // The original looks at the low byte alone.
    let unit = unit as u8;
    match of(ctx, clan, kind) {
        Some(q) if !q.units.is_empty() => add(ctx, clan, id, unit as u16),
        Some(_) => {
            if order_unit_in(ctx, id, unit, clan) && makes(kind).contains(&unit) {
                change(ctx, clan, kind, |q| q.started(unit));
            }
        }
        None => return false,
    }
    true
}

/// The unit is named with its place, since the queue may have moved on since the click: then it is nearer.
fn take_out(ctx: &mut Ctx, clan: u8, kind: u16, place: u16, unit: u16) {
    let Ok(kind) = u8::try_from(kind) else { return };
    if find(ctx, clan, kind).is_err() {
        return;
    }
    change(ctx, clan, kind, |q| {
        let near = q.units.len().min(place as usize + 1);
        if let Some(i) = q.units[..near].iter().rposition(|&u| u as u16 == unit) {
            q.units.remove(i);
        }
    });
}

fn repeat(ctx: &mut Ctx, clan: u8, kind: u16, on: u16) {
    let Ok(kind) = u8::try_from(kind) else { return };
    let human = clan < 4 && players::controller(ctx, clan) == CONTROLLER_HUMAN;
    if on > 1 || !human || makes(kind).is_empty() || !has_place(ctx, clan, kind) {
        return;
    }
    // What was ordered before there was a queue is the last unit too.
    let made = in_training(ctx, clan, kind).first().map(|&(_, unit)| unit).filter(|u| makes(kind).contains(u));
    change(ctx, clan, kind, |q| {
        q.repeat = on == 1;
        if q.repeat {
            q.last = q.last.or(made);
        }
    });
}

/// Every free building takes the next unit of its type's queue, in the order of the buildings, while the clan can pay
/// it. A queue whose last building is gone, or whose player left, is gone; one whose buildings are only empty waits.
/// Every step, on every peer.
pub fn step(ctx: &mut Ctx) {
    if ctx.state().extra.queues.is_empty() || !ctx.rules().has(Fix::C56) {
        return;
    }
    let keys: Vec<_> = ctx.state().extra.queues.iter().map(Queue::key).collect();
    for (clan, kind) in keys {
        if players::controller(ctx, clan) != CONTROLLER_HUMAN || !has_place(ctx, clan, kind) {
            let Ok(i) = find(ctx, clan, kind) else { continue };
            ctx.state_mut().extra.queues.remove(i);
            continue;
        }
        for id in 0..Building::COUNT as u16 {
            let b = Building::at(id as u32);
            if b.kind(ctx) != kind || b.training_active(ctx) != 0 || !is_of(ctx, id, clan) {
                continue;
            }
            let Some(unit) = of(ctx, clan, kind).and_then(Queue::next) else { break };
            // The last one to leave would make the building nobody's.
            if start(ctx, clan, id, unit, 2) {
                change(ctx, clan, kind, |q| {
                    if !q.units.is_empty() {
                        q.units.remove(0);
                    }
                    q.started(unit);
                });
            }
        }
    }
}
