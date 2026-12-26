//! Fix C48 (P6-65): what a clan's finished research is worth to it, for the items whose effect the original
//! never uses, or uses wrongly.
//!
//! Nothing is stored for it: the answer comes from the clan's levels ([`ResearchState`]) and the items of the
//! ini each time. So a saved game of any age has the bonuses of what its clans had researched, a change of
//! rules leaves nothing behind, and the state of the game is what the original's would be.

use crate::layout::research::{ITEMS_PER_AREA, ResearchState, item};
use crate::port::{Ctx, Mem};
use crate::rng;
use crate::rules::Fix;

/// What an item is about: its `EFFET` and `PARAM1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// The price of a unit type, in tenths of a tenfold cut (15: 1.5 times cheaper).
    Price,
    /// The speed of a unit type's work, in tenths.
    Work,
    /// A better harvest: not 0 for twice the food.
    Harvest,
    /// The speed of building, in tenths.
    Construction,
    /// The damage of the druids' spells, in points more.
    SpellDamage,
    /// The damage of spells that the clan's units are spared, in percent (the items name the druid, who has
    /// the shield up).
    SpellShield,
    /// What a store holds, in tenths.
    StoreRoom,
    /// What a building withstands, in tenths.
    Toughness,
}

impl Field {
    fn key(self) -> (u8, u8) {
        match self {
            Field::Price => (1, 2),
            Field::Work => (1, 3),
            Field::Harvest => (1, 7),
            Field::Construction => (1, 8),
            Field::SpellDamage => (1, 10),
            Field::SpellShield => (1, 11),
            Field::StoreRoom => (2, 1),
            Field::Toughness => (2, 6),
        }
    }
}

/// The unit type of the druid.
const DRUID: u8 = 4;

/// `PARAM2` of an item for every type.
const ALL: u8 = 0x1e;

/// The second improvement of the builders' mining (area, item) is meant to be twofold, but the ini repeats
/// the 15 tenths of the first.
const SECOND_MINING: (u32, u32) = (2, 18);

/// The value (`PARAM3`) of the last item for `field` and type `kind` that clan `clan` has finished, if any.
/// Always `None` without fix C48, and for the clans that research nothing (the black clan, nobody).
pub fn bonus(ctx: &Ctx, clan: u8, field: Field, kind: u8) -> Option<u8> {
    if clan > 3 || !ctx.rules().has(Fix::C48) {
        return None;
    }
    let levels = ResearchState::at(clan as u32).addr;
    let key = field.key();
    for area in 0..4 {
        let level = (ctx.rd8(levels + area) as u32).min(ITEMS_PER_AREA);
        for i in (0..level).rev() {
            let item = item(area, i);
            let [param1, of, value] = [0, 1, 2].map(|k| item.params(ctx, k));
            if (item.effect(ctx), param1) != key || (of != kind && of != ALL) {
                continue;
            }
            let repeated = field == Field::Work && (area, i) == SECOND_MINING && value == 15;
            return Some(if repeated { 20 } else { value });
        }
    }
    None
}

/// `value` times the tenths of `field`, or `value` without the research.
pub fn tenths_of(ctx: &Ctx, clan: u8, field: Field, kind: u8, value: u16) -> u16 {
    match bonus(ctx, clan, field, kind) {
        Some(t) if t >= 10 => (value as u32 * t as u32 / 10) as u16,
        _ => value,
    }
}

/// One resource of the price of a unit of type `kind` for clan `clan`, rounded to the nearest (never to
/// nothing).
pub fn price(ctx: &Ctx, clan: u8, kind: u8, full: u16) -> u16 {
    match bonus(ctx, clan, Field::Price, kind) {
        // Below 10 it is the food a settler of the farm costs less.
        Some(t) if t >= 10 && full != 0 => {
            let t = t as u32;
            (((full as u32 * 10 + t / 2) / t) as u16).max(1)
        }
        _ => full,
    }
}

/// The damage of a druid's nova, `base` by the ini, for a druid of clan `clan`: its research adds points.
pub fn nova_damage(ctx: &Ctx, clan: u8, base: u16) -> u16 {
    base + bonus(ctx, clan, Field::SpellDamage, DRUID).unwrap_or(0) as u16
}

/// What the research of the druids' magic adds to an ordinary blow of theirs: the points of its first item, for
/// their only spell that does damage, the nova, comes much later (the owner's choice, P6-68). The second item, for
/// the nova, adds no more to it.
pub fn blow_points(ctx: &Ctx, clan: u8, kind: u8) -> u8 {
    const FIRST: u8 = 2;
    if kind != DRUID { 0 } else { bonus(ctx, clan, Field::SpellDamage, DRUID).unwrap_or(0).min(FIRST) }
}

/// What a spell that does `damage` takes from a unit of clan `clan`, of whatever type: less by the percentage of
/// the clan's shield, rounded to the nearest, but never nothing.
pub fn shielded(ctx: &Ctx, clan: u8, damage: u8) -> u8 {
    match bonus(ctx, clan, Field::SpellShield, DRUID) {
        Some(percent) if damage != 0 => {
            let left = 100 - percent.min(100) as u32;
            ((damage as u32 * left + 50) / 100).max(1) as u8
        }
        _ => damage,
    }
}

/// What a hit of `damage` does to a building of type `kind` of clan `clan`: divided by its toughness, the
/// rest drawn, so that many small hits come to the right sum.
pub fn building_damage(ctx: &mut Ctx, clan: u8, kind: u8, damage: u16) -> u16 {
    match bonus(ctx, clan, Field::Toughness, kind) {
        Some(t) if t > 10 => {
            let (all, t) = (damage as u32 * 10, t as u32);
            let rest = all % t;
            (all / t + (rest != 0 && rng::rand(ctx) % t < rest) as u32) as u16
        }
        _ => damage,
    }
}
