//! Fix C54: rally points (P6-77). A building of a player sends its new units to a place he chose, instead of a tile
//! beside it. The points are data of ours ([`crate::savegame::extra::Extra::rally`]), set and cleared by orders in the
//! player's command record ([`run`]), so that every peer of a network game has the same ones.
//!
//! A farm sends its colonists out at once, also into another building of the clan or one that nobody is in; those
//! inside when it gets its point go too, but for the last one, who keeps the farm (P6-80). The other buildings that
//! train send the trained units to a tile: inside a building they would become colonists again.
//!
//! A building that nobody is in keeps its point, which counts again when the clan comes back ([`step`]).

use super::area::free_tile_near_corner;
use super::corner_tile;
use crate::ai::planner::unit_event;
use crate::groups;
use crate::layout::buildings::Building;
use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH};
use crate::layout::players::CONTROLLER_HUMAN;
use crate::map::tiles;
use crate::players;
use crate::port::Ctx;
use crate::rules::Fix;
use crate::units::{self, lifecycle, ops, orders, state};

/// The orders of a command record, past those of the barter ([`crate::trade::network`]): the point of a building set
/// (words 1 to 3: the building, [`TO_TILE`] or [`TO_BUILDING`], the tile or building) and cleared (word 1).
pub const SET: u16 = 0x2b;
pub const CLEAR: u16 = 0x2c;
pub const TO_TILE: u16 = 0;
pub const TO_BUILDING: u16 = 1;

const FARM: u8 = 4;
/// One tile each, and nobody goes in.
const WALL: u8 = 9;
const GATE: u8 = 0xc;
/// The state of a building that is being built, and of one that falls.
const UNBUILT: u8 = 2;
const FALLING: u8 = 3;
/// The owner of a building that nobody is in.
const NOBODY: u8 = 200;
/// The type of a unit that works in buildings.
const COLONIST: u8 = 9;

/// Where the new units of a building go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Tile(u16),
    /// Building `id`, which stands at `tile`: another one that takes its place in the table is not meant.
    Building {
        id: u16,
        tile: u16,
    },
}

/// The rally point of `building`, set by `clan`, which had it then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rally {
    pub building: u16,
    pub clan: u8,
    pub target: Target,
}

/// Whether a building of type `kind` can have a rally point: the farm, and those whose units are trained by
/// [`super::traffic::finish_training`]. Workshop, library and heliport have steps of their own.
pub fn can_have(kind: u8) -> bool {
    matches!(kind, FARM | 1 | 2 | 0xd | 0xf | 0x10 | 0x14)
}

/// The place of the point of `building` in the list, which is in the order of the buildings.
fn find(ctx: &Ctx, building: u16) -> Result<usize, usize> {
    ctx.state().extra.rally.binary_search_by_key(&building, |r| r.building)
}

/// The point of `building`, if it has one that counts: not while nobody is in the building.
pub fn of(ctx: &Ctx, building: u16) -> Option<Rally> {
    if !ctx.rules().has(Fix::C54) {
        return None;
    }
    let r = ctx.state().extra.rally[find(ctx, building).ok()?];
    (Building::at(building as u32).owner(ctx) == r.clan).then_some(r)
}

fn clear(ctx: &mut Ctx, building: u16) {
    if let Ok(i) = find(ctx, building) {
        ctx.state_mut().extra.rally.remove(i);
    }
}

fn stands(ctx: &Ctx, b: Building) -> bool {
    !matches!(b.state(ctx), 0 | UNBUILT | FALLING)
}

/// Whether `building` stands and is `clan`'s, and `clan` a player's.
pub(super) fn is_of(ctx: &mut Ctx, building: u16, clan: u8) -> bool {
    let b = Building::at(building as u32);
    stands(ctx, b) && b.owner(ctx) == clan && players::controller(ctx, clan) == CONTROLLER_HUMAN
}

/// Whether `building` stands and nobody is in it.
pub(super) fn is_empty(ctx: &Ctx, building: u16) -> bool {
    let b = Building::at(building as u32);
    stands(ctx, b) && b.owner(ctx) == NOBODY
}

/// Runs order `command` of `clan` with the words after it, if it is one of a rally point; false if not, and without
/// the fix, when the words are not even read. An order that makes no sense (by now) does nothing.
pub fn run(ctx: &mut Ctx, clan: u8, command: u16, words: impl Fn(&Ctx) -> [u16; 3]) -> bool {
    if !matches!(command, SET | CLEAR) || !ctx.rules().has(Fix::C54) {
        return false;
    }
    let [building, what, value] = words(ctx);
    if building as u32 >= Building::COUNT || !is_of(ctx, building, clan) {
        return true;
    }
    if command == CLEAR || (what == TO_BUILDING && value == building) {
        clear(ctx, building);
        return true;
    }
    let kind = Building::at(building as u32).kind(ctx);
    if can_have(kind)
        && let Some(target) = target_of(ctx, kind, clan, what, value)
    {
        let at = find(ctx, building);
        let points = &mut ctx.state_mut().extra.rally;
        let new = Rally { building, clan, target };
        match at {
            Ok(i) => points[i] = new,
            Err(i) => points.insert(i, new),
        }
        if kind == FARM {
            send_all_but_one(ctx, building);
        }
    }
    true
}

/// Whether `clan` can give `building` a rally point now: it is his, stands, and is of a type that can have one.
pub fn settable(ctx: &mut Ctx, building: u16, clan: u8) -> bool {
    ctx.rules().has(Fix::C54)
        && (building as u32) < Building::COUNT
        && is_of(ctx, building, clan)
        && can_have(Building::at(building as u32).kind(ctx))
}

/// Whether the units of a building of type `kind` of `clan`'s go into building `to`, if that is its point: only
/// those of a farm, and only into a building of the clan or one that nobody is in.
pub fn enters(ctx: &mut Ctx, kind: u8, clan: u8, to: u16) -> bool {
    kind == FARM
        && !matches!(Building::at(to as u32).kind(ctx), WALL | GATE)
        && (is_of(ctx, to, clan) || is_empty(ctx, to))
}

/// The colonists in farm `id` leave it for the rally point, in the order they came in; the last one stays, so that
/// the farm remains his clan's.
fn send_all_but_one(ctx: &mut Ctx, id: u16) {
    let list = Building::at(id as u32).members();
    let mut inside = Vec::new();
    for i in 0..groups::len(ctx, list) {
        let slot = groups::value_at(ctx, list, i) as u16;
        if groups::kind_at(ctx, list, i) as u8 == 1 && units::kind(ctx, slot).0 as u8 == COLONIST {
            inside.push(slot);
        }
    }
    inside.pop();
    for slot in inside {
        send_out(ctx, id, slot);
    }
}

/// What the point of a building of type `kind` is when `clan` asks for `value`: a building that is not one to enter
/// ([`enters`]) stands for the ground at its exit. It only reads: the screen asks it where a click would put the point.
pub fn target_of(ctx: &mut Ctx, kind: u8, clan: u8, what: u16, value: u16) -> Option<Target> {
    match what {
        TO_TILE => {
            let (x, y) = (value & 0xff, value >> 8);
            (x < MAP_WIDTH.get(ctx) && y < MAP_HEIGHT.get(ctx)).then_some(Target::Tile(value))
        }
        TO_BUILDING if (value as u32) < Building::COUNT => {
            let b = Building::at(value as u32);
            let tile = b.tile(ctx);
            if b.state(ctx) == 0 {
                return None;
            }
            if enters(ctx, kind, clan, value) {
                return Some(Target::Building { id: value, tile });
            }
            Some(Target::Tile(exit_of(ctx, value)))
        }
        _ => None,
    }
}

/// The ground at the exit of building `id`: the free tile by its corner where its own units go; for a type that has
/// no corner the first free tile around its own.
fn exit_of(ctx: &mut Ctx, id: u16) -> u16 {
    let b = Building::at(id as u32);
    if super::corner_shape(b.kind(ctx)).is_some() {
        return free_tile_near_corner(ctx, id, 0, 0) as u16;
    }
    let tile = b.tile(ctx);
    let (x, y) = ((tile & 0xff) as i32, (tile >> 8) as i32);
    let (w, h) = (MAP_WIDTH.get(ctx) as i32, MAP_HEIGHT.get(ctx) as i32);
    let around = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (x + dx, y + dy)));
    let on_map = around.filter(|&(x, y)| (0..w).contains(&x) && (0..h).contains(&y));
    let mut tiles_there = on_map.map(|(x, y)| (y << 8 | x) as u16);
    tiles_there.find(|&t| tiles::tile_flags_any(ctx, t as u32, 1) & 0xff == 0).unwrap_or(tile)
}

/// The points of buildings that fell or are another clan's, and those of a player who left, are gone. A building that
/// nobody is in keeps its point. Every step, on every peer.
pub fn step(ctx: &mut Ctx) {
    let mut i = 0;
    while let Some(&r) = ctx.state().extra.rally.get(i) {
        let here = players::controller(ctx, r.clan) == CONTROLLER_HUMAN;
        if here && (is_of(ctx, r.building, r.clan) || is_empty(ctx, r.building)) {
            i += 1;
        } else {
            ctx.state_mut().extra.rally.remove(i);
        }
    }
}

/// Unit `slot` of building `id` stands beside it, sent to the tile there: it goes on to the rally point, if there is
/// one. A target building that is gone or another clan's ends the point, and the unit stays. One that nobody is in
/// is entered and so taken over; at a full one the unit waits at the door ([`super::traffic::receive_unit`]).
pub fn go(ctx: &mut Ctx, id: u16, slot: u16) {
    let Some(r) = of(ctx, id) else { return };
    match r.target {
        Target::Tile(tile) => orders::send_to(ctx, slot, tile),
        Target::Building { id: to, tile } => {
            let b = Building::at(to as u32);
            if stands(ctx, b) && b.tile(ctx) == tile && [r.clan, NOBODY].contains(&b.owner(ctx)) {
                ops::enter_building(ctx, slot, to);
            } else {
                clear(ctx, id);
            }
        }
    }
}

/// The colonist `slot`, who is in farm `id`, leaves it at once if the farm has a rally point: as
/// [`super::eject::eject_units`] sends one out, but this one.
pub fn send_out(ctx: &mut Ctx, id: u16, slot: u16) {
    if of(ctx, id).is_none() {
        return;
    }
    let b = Building::at(id as u32);
    let list = b.members();
    let len = groups::len(ctx, list);
    let place =
        (0..len).find(|&i| groups::kind_at(ctx, list, i) as u8 == 1 && groups::value_at(ctx, list, i) as u16 == slot);
    let Some(place) = place else { return };
    groups::remove_at(ctx, list, place);
    let beside = free_tile_near_corner(ctx, id, 0, 0) as u16;
    b.set_field_7c(ctx, beside);
    let door = corner_tile(ctx, id, 0, 0) as u16;
    state::commit_word_76(ctx, slot);
    lifecycle::teleport(ctx, slot, door);
    unit_event(ctx, slot, 0x42, 0);
    orders::send_to(ctx, slot, beside);
    go(ctx, id, slot);
}
