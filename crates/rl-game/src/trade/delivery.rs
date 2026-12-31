//! Fix C53, P6-79: what two players of a network game have agreed on changes hands. The original empties the hangars
//! (building type 8, the rows of [`SLOTS`]) as soon as all that was promised is there, and puts what it took in every
//! hangar of the other clan. Here of each unit type as many go as the lists say, the first in the order of the hangars
//! and of their members; the others stay, and so does the colonist who staffs each hangar.

use super::exchange::cannot_afford;
use super::{network, reset_pair, settle, unit_row};
use crate::layout::buildings::{Building, TYPE_8_LIMIT};
use crate::layout::trade::*;
use crate::layout::units::unit;
use crate::port::{Ctx, Mem};
use crate::{ai, buildings, diplomacy, groups, units};

/// The kinds of the entries of a member list that are units, and of a clan's list of units that are missing.
const UNIT_ENTRY: u8 = 1;
const MISSING_ENTRY: u8 = 6;
/// The type of building that a hangar is, and the unit type of a colonist.
const HANGAR: u8 = 8;
const COLONIST: u8 = 9;

/// The hangars of `clan`, in their order.
fn hangars(ctx: &Ctx, clan: u8) -> Vec<u16> {
    let row = SLOTS + clan as u32 * SLOT_ROW;
    (0..SLOT_COUNT).map(|i| ctx.rd16(row + i * 2)).filter(|&id| id != SLOT_EMPTY).collect()
}

/// The units of type `kind` that `clan` has ready in its hangars, each with its hangar: all but the staff.
fn ready(ctx: &mut Ctx, clan: u8, kind: u8) -> Vec<(u16, u16)> {
    let mut found = Vec::new();
    for id in hangars(ctx, clan) {
        let list = Building::at(id as u32).members();
        let mut staffed = false;
        for i in 0..groups::len(ctx, list) {
            if groups::kind_at(ctx, list, i) as u8 != UNIT_ENTRY {
                continue;
            }
            let slot = groups::value_at(ctx, list, i) as u16;
            let u = unit(ctx, slot as u32);
            if u.kind(ctx) == COLONIST && !staffed {
                staffed = true;
            } else if u.kind(ctx) == kind && u.owner(ctx) == clan {
                found.push((id, slot));
            }
        }
    }
    found
}

/// How many units of type `kind` the list at `units` of the barter of `asker` has.
fn count(ctx: &Ctx, units: u32, asker: u8, kind: u8) -> usize {
    ctx.rd16(units + unit_row(asker) + kind as u32 * 2) as usize
}

/// Takes the units that `clan` owes by the list at `units` of the barter of `asker` out of its hangars.
fn take(ctx: &mut Ctx, clan: u8, units: u32, asker: u8) -> Vec<u16> {
    let mut taken = Vec::new();
    for kind in 0..UNIT_TYPES as u8 {
        let n = count(ctx, units, asker, kind);
        for (id, slot) in ready(ctx, clan, kind).into_iter().take(n) {
            let list = Building::at(id as u32).members();
            let at = (0..groups::len(ctx, list)).find(|&i| {
                groups::kind_at(ctx, list, i) as u8 == UNIT_ENTRY && groups::value_at(ctx, list, i) as u16 == slot
            });
            groups::remove_at(ctx, list, at.expect("a member found just now"));
            let squad = unit(ctx, slot as u32).squad(ctx);
            if squad != 0xffff_ffff {
                ai::squads::remove_unit(ctx, squad, slot);
            }
            taken.push(slot);
        }
    }
    taken
}

/// Gives the units `slots` to `clan`: each goes to the first hangar with room, or to the first of all when none has
/// any (its list holds more than it admits, and it lets them out one by one).
fn give(ctx: &mut Ctx, clan: u8, slots: Vec<u16>) {
    let hangars = hangars(ctx, clan);
    let admits = TYPE_8_LIMIT.get(ctx) as u16 / 2 + 1;
    for slot in slots {
        let room = hangars.iter().find(|&&id| groups::len(ctx, Building::at(id as u32).members()) < admits);
        let id = *room.unwrap_or(&hangars[0]);
        units::ops::set_owner(ctx, slot, clan);
        groups::add(ctx, Building::at(id as u32).members(), UNIT_ENTRY, slot);
    }
}

/// Tries to complete the barter between the players `asker` and `other`: when both have all that they owe, the units
/// and the goods change hands and it ends. What is missing is listed for the player who owes it, as in the original.
pub(super) fn attempt(ctx: &mut Ctx, asker: u8, other: u8) {
    let owes = [(asker, OFFER_UNITS, other), (other, WANT_UNITS, asker)];
    let mut ok = cannot_afford(ctx, asker) & 0xff == 0;
    for (clan, units, to) in owes {
        let missing = buildings::table_addr(ctx, HANGAR, clan);
        groups::reset(ctx, missing, 6);
        for kind in 0..UNIT_TYPES as u8 {
            let n = count(ctx, units, asker, kind);
            if n == 0 {
                continue;
            }
            if ready(ctx, clan, kind).len() < n {
                groups::add(ctx, missing, MISSING_ENTRY, kind as u16);
                ok = false;
            }
            // A clan whose hangars are gone cannot take them in: they stay where they are.
            ok &= !hangars(ctx, to).is_empty();
        }
    }
    if !ok {
        return;
    }
    // As in the original the other clan likes a good deal, by a fifth of what it wins; one it has agreed to is no offence.
    let (gets, gives) = network::gets_and_gives(ctx, asker, other);
    diplomacy::nudge_attitude(ctx, other as u32, asker as u32, (gets.saturating_sub(gives) / 5).max(0));
    let [given, got] = owes.map(|(clan, units, _)| take(ctx, clan, units, asker));
    give(ctx, other, given);
    give(ctx, asker, got);
    settle(ctx, asker, other);
    reset_pair(ctx, asker, other);
    network::tell(ctx, asker, other, network::DELIVERED);
}
