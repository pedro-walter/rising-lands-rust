//! Fix C55: whether an order still makes sense when it is run, some turns after the click. The conditions are the click's
//! own ([`crate::input`]), looked at again by every peer in the same step.

use crate::buildings::{self, placement};
use crate::economy::stock;
use crate::layout::buildings::{Building, BuildingFootprint, SITE_GRID, SITE_OK};
use crate::lists::{self, walk};
use crate::port::{Ctx, Mem};
use crate::sections;
use crate::units::{self, ops, orders};

const NONE: u16 = 0xffff;
const UNITS: u16 = 800;
/// What an order is aimed at.
pub(super) const UNIT: u16 = 1;
pub(super) const BUILDING: u16 = 3;
/// Where gatherers bring what they find is a building.
pub(super) const TO_BUILDING: u16 = 2;
const BUILDER: u8 = 7;
const MAGE: u8 = 4;
const WALL: u16 = 9;
/// The state of a building that is coming down.
const FALLING: u8 = 3;
/// What an entry of a building's list is: a section, a unit.
const SECTION: u8 = 4;
const TRAINED: u8 = 6;

fn unit_lives(ctx: &mut Ctx, slot: u16) -> bool {
    slot < UNITS && ops::is_active(ctx, slot)
}

fn stands(ctx: &Ctx, id: u16) -> bool {
    (id as u32) < Building::COUNT && Building::at(id as u32).state(ctx) != 0
}

fn stands_for(ctx: &Ctx, id: u16, clan: u8) -> bool {
    stands(ctx, id) && Building::at(id as u32).owner(ctx) == clan
}

fn target_there(ctx: &mut Ctx, kind: u16, id: u16) -> bool {
    match kind {
        UNIT => unit_lives(ctx, id),
        BUILDING => stands(ctx, id),
        _ => true,
    }
}

/// The building that `clan` has selected, if it stands and is the clan's.
fn selected(ctx: &mut Ctx, clan: u8) -> Option<u16> {
    let id = buildings::selected(ctx, clan);
    stands_for(ctx, id, clan).then_some(id)
}

/// The first unit that `clan` has selected, if it is of type `kind`.
fn lead(ctx: &mut Ctx, clan: u8, kind: u8) -> Option<u16> {
    let slot = lists::first_slot_reg(ctx, clan) as u16;
    (slot != NONE && units::kind(ctx, slot).0 as u8 == kind).then_some(slot)
}

/// Whether the selected building of `clan` has `value` of `kind` to choose.
fn offers(ctx: &mut Ctx, clan: u8, kind: u8, value: u16) -> bool {
    let Some(id) = selected(ctx, clan) else { return false };
    let of = buildings::kind_value(ctx, id);
    let list = buildings::table_addr(ctx, of, clan);
    (0..list.slots(ctx)).any(|i| list.kinds(ctx, i as u32) == kind && list.values(ctx, i as u32) == value)
}

fn can_pay_section(ctx: &mut Ctx, clan: u8, section: u8) -> bool {
    let [food, stone, metal] = ctx.with_stack(0x10, |ctx, at| {
        sections::costs(ctx, section, at, at + 4, at + 8);
        [at, at + 4, at + 8].map(|a| ctx.rd16(a))
    });
    stock::can_afford(ctx, food, stone, metal, clan)
}

/// [`placement::check_site`], leaving the picture of the site as it is: it is what a player who chooses one sees.
fn site_is_free(ctx: &mut Ctx, kind: u8, tile: u16, slot: u16) -> bool {
    let fp = BuildingFootprint::at(kind as u32);
    let size = fp.width(ctx) as u32 * fp.height(ctx) as u32;
    let ok = SITE_OK.get(ctx);
    let grid: Vec<u8> = (0..size).map(|i| ctx.rd8(SITE_GRID + i)).collect();
    let free = placement::check_site(ctx, kind, tile, slot) as u8 != 0;
    SITE_OK.set(ctx, ok);
    (0..).zip(grid).for_each(|(i, b)| ctx.wr8(SITE_GRID + i, b));
    free
}

/// Whether order `command` of `clan`, with the four words after it, is to be run.
pub(super) fn holds(ctx: &mut Ctx, clan: u8, command: u16, [a, b, c, _]: [u16; 4]) -> bool {
    match command {
        // Selects a building.
        0x2 => (a as u32) < Building::COUNT && Building::at(a as u32).owner(ctx) == clan,
        // Builds.
        0x4 => {
            let full = a == WALL && walk::any_type_07_ready(ctx, clan as u32) as u8 != 0;
            !full && lead(ctx, clan, BUILDER).is_some_and(|slot| site_is_free(ctx, a as u8, b, slot))
        }
        // Gathers, and brings it somewhere.
        0x6..=0x8 => b != TO_BUILDING || stands(ctx, c),
        0x13 => stands(ctx, a) && (b != TO_BUILDING || stands(ctx, c)),
        // The lead unit's own action.
        0x9 => unit_lives(ctx, a) && units::records::owner(ctx, a) == clan && orders::flag_dc_bit2(ctx, a) == 0,
        // Demolishes.
        0xa => {
            stands_for(ctx, a, clan)
                && buildings::is_idle(ctx, a) as u8 != 0
                && Building::at(a as u32).state(ctx) != FALLING
        }
        // Attacks, by the units or the building selected.
        0xe => {
            let by_building = buildings::selected(ctx, clan) != NONE;
            target_there(ctx, a, b) && (!by_building || selected(ctx, clan).is_some())
        }
        // A building becomes another, casts its spell.
        0xf | 0x27 => selected(ctx, clan).is_some(),
        // Enters, mends, repairs.
        0x10 | 0x14 => target_there(ctx, a, b),
        0x15 => stands(ctx, a),
        // Trains, researches.
        0x11 => offers(ctx, clan, TRAINED, a),
        0x23 => offers(ctx, clan, SECTION, a) && can_pay_section(ctx, clan, a as u8),
        // Casts, on a unit or a tile.
        0x16 => {
            (b != UNIT || unit_lives(ctx, c))
                && lead(ctx, clan, MAGE)
                    .is_some_and(|slot| ops::byte_da(ctx, slot) as u8 >= sections::mana_reg(ctx, a as u8) as u8)
        }
        // One place too many.
        0x20 => walk::any_type_0e_ready(ctx, clan as u32) as u8 == 0,
        // Empties a building.
        0x21 => stands_for(ctx, a, clan),
        // Steals.
        0x22 => stands(ctx, b),
        // The rest is about what is selected, or looks for itself: 0x24, rally points, the barter.
        _ => true,
    }
}
