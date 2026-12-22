//! A small synthetic map for the tests of the per-unit steps ([`super::unit_step`],
//! [`super::work`]): 64 by 64 tiles of open ground, every tile visible, three clans (0 human and
//! the list owner, 1 human, 2 AI), a mini-map of one pixel per tile, and a sound bank that knows
//! every unit sound, so that a started sound can be read back with [`sound_of`].

use crate::ai::planner::HANDLER_TABLES;
use crate::layout::ai::Squad;
use crate::layout::buildings::{Building, BuildingFootprint};
use crate::layout::economy::{Storage, stock};
use crate::layout::map::*;
use crate::layout::messages::{MSG_WRITE, Message};
use crate::layout::players::{CONTROLLER_AI, CONTROLLER_HUMAN, PLAYERS_PTR, player};
use crate::layout::sound::{BANK_C, CHANNEL_TOP, CHANNEL_TOP_EMPTY, Channel};
use crate::layout::units::{LIST_OWNER, SELECTED_UNIT, UNIT_BLOCKS_PTR, UNITS_PTR, Unit, UnitStats, unit};
use crate::layout::{RNG_SEED, TICK_COUNTER};
use crate::minimap::{BUF_LAYER_B, BUF_LAYER_C, BUF_SHOWN};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

pub const NONE: u16 = 0xffff;
pub const NO_SOUND: u32 = 0xffff_ffff;
/// The clans of the synthetic game.
pub const HUMAN: u8 = 0;
pub const OTHER: u8 = 1;
pub const AI: u8 = 2;
/// The clan number of what belongs to nobody.
pub const NOBODY: u8 = 0xc8;

/// Scratch memory for the planes, 0x2_0000 bytes each.
const PLANES: u32 = 0xa0_0000;
const UNITS: u32 = 0x64_0000;
const SOUNDS: u32 = 0x60_0000;
const PLAYERS: u32 = 0x61_0000;
const BLOCKS: u32 = 0x62_0000;
const HANDLERS: u32 = 0x63_0000;

fn plane(i: u32) -> u32 {
    PLANES + i * 0x2_0000
}

pub fn world() -> FlatBackend {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    MAP_WIDTH.set(c, 64);
    MAP_HEIGHT.set(c, 64);
    let mut next = 0..;
    let mut fresh = || plane(next.next().unwrap());
    for ptr in [TILE_CLASS_PTR, TILE_AUX_PTR, TILE_FLAGS_PTR, TILE_IMAGES_PTR, TILE_OCCUPANT_PTR] {
        ptr.set(c, fresh());
    }
    // Planes 0-3, the fog maps (4-7) and the watcher counts (8-11).
    for i in 0..12 {
        PLANE_PTRS.set(c, i, fresh());
    }
    for buf in [BUF_SHOWN, BUF_LAYER_B, BUF_LAYER_C] {
        c.wr32(buf, fresh());
    }
    MINIMAP_W.set(c, 64);
    MINIMAP_H.set(c, 64);
    UNITS_PTR.set(c, UNITS);
    UNIT_BLOCKS_PTR.set(c, BLOCKS);
    SELECTED_UNIT.set(c, NONE);
    PLAYERS_PTR.set(c, PLAYERS);
    for (clan, controller) in [(HUMAN, CONTROLLER_HUMAN), (OTHER, CONTROLLER_HUMAN), (AI, CONTROLLER_AI)] {
        player(c, clan as u32).set_controller(c, controller);
    }
    LIST_OWNER.set(c, HUMAN);
    // Not a multiple of 32 with the slots used here: no target search.
    TICK_COUNTER.set(c, 1);
    for kind in 0..UnitStats::COUNT {
        UnitStats::at(kind).set_fatigue(c, 1000);
        UnitStats::at(kind).set_reload(c, 100);
    }
    CHANNEL_TOP.set(c, CHANNEL_TOP_EMPTY);
    // The unit bank: a count at +4, at +0xc the 12-byte entries (the key first).
    let extras = [0, 0x500, 0x800, 0xc00, 0x1000];
    let mut n = 0;
    for kind in 0..UnitStats::COUNT {
        for extra in extras {
            c.wr32(SOUNDS + n * 12, kind << 16 | extra);
            n += 1;
        }
    }
    c.wr16(BANK_C + 4, n as u16);
    c.wr32(BANK_C + 0xc, SOUNDS);
    b
}

/// A unit standing at `tile`, on the map, idle (state 7), fed, with room for four pieces and no
/// order, target or sound; everything else in its record is 0, whatever the slot held before.
pub fn put(ctx: &mut Ctx, slot: u16, owner: u8, kind: u8, tile: u16) -> Unit {
    let u = unit(ctx, slot as u32);
    for i in 0..Unit::STRIDE {
        ctx.wr8(u.addr + i, 0);
    }
    u.set_owner(ctx, owner);
    u.set_kind(ctx, kind);
    u.set_state(ctx, 7);
    u.set_rations(ctx, 4);
    u.set_tile(ctx, tile);
    u.set_tile_7c(ctx, tile);
    u.set_tile_7e(ctx, tile);
    u.set_on_map(ctx, 1);
    u.set_list_slots(ctx, 4);
    u.set_dest(ctx, NONE);
    u.set_work_tile(ctx, NONE);
    u.set_target(ctx, NONE);
    u.set_order_target(ctx, NONE);
    u.set_word_c2(ctx, NONE);
    u.set_sound(ctx, NO_SOUND);
    u
}

/// Puts an AI unit in a squad whose event handlers are the port of `0x443203` (it stores the event's
/// argument in +0x7e), so that an event shows as a new +0x7e. Only event `event` has a handler.
pub fn ai_squad(ctx: &mut Ctx, u: Unit, event: u8) {
    let sq = Squad::at(0);
    sq.set_dc(ctx, -1);
    sq.set_b1b(ctx, 1);
    u.set_squad(ctx, 0);
    ctx.wr32(HANDLER_TABLES + 4, HANDLERS);
    for (e, offset) in [(0x49, 8), (0x4a, 4), (0x4b, 0x10)] {
        ctx.wr32(HANDLERS + offset, if e == event { 0x443203 } else { 0 });
    }
}

/// Seeds the random numbers so that the next one meets `want`.
pub fn next_random(ctx: &mut Ctx, want: impl Fn(u32) -> bool) {
    let seed = (1..).find(|&s| want(crate::rng::step(&mut { s }))).unwrap();
    RNG_SEED.set(ctx, seed);
}

/// The messages pushed to the player so far.
pub fn messages(ctx: &Ctx) -> Vec<(u8, u16)> {
    let n = MSG_WRITE.get(ctx) as u32;
    (0..n).map(|i| (Message::at(i).kind(ctx), Message::at(i).value(ctx))).collect()
}

/// The unit is on its way to `to`, waiting for a blocked route: one order step then only adds 1
/// to +0x8b ([`stepped`]), which nothing else in these steps does.
pub fn on_the_way(ctx: &mut Ctx, u: Unit, to: u16) {
    u.set_tile_7e(ctx, to);
    u.set_byte_88(ctx, 6);
    u.set_byte_8b(ctx, 0);
}

/// Whether the unit of [`on_the_way`] took one order step.
pub fn stepped(ctx: &Ctx, u: Unit) -> bool {
    (u.byte_88(ctx), u.byte_8b(ctx)) == (6, 1)
}

/// A finished 2 by 2 building of type `kind` that covers all four tiles from `tile` on.
pub fn build(ctx: &mut Ctx, id: u16, owner: u8, kind: u8, tile: u16) -> Building {
    let b = Building::at(id as u32);
    b.set_owner(ctx, owner);
    b.set_kind(ctx, kind);
    b.set_tile(ctx, tile);
    b.set_state(ctx, 4);
    let fp = BuildingFootprint::at(kind as u32);
    fp.set_width(ctx, 2);
    fp.set_height(ctx, 2);
    // The footprint masks (`buildings::sequence_byte_reg`).
    let mask: u32 = match kind {
        2 => 0x495c30,
        3 => 0x495c50,
        4 => 0x495cec,
        0x10 => 0x495cd4,
        _ => panic!("no footprint mask for building type {kind:#x}"),
    };
    for i in 0..4 {
        ctx.wr8(mask + i, 1);
    }
    b
}

/// From the first tile of a building of [`build`] to its [`crate::buildings::centre_tile`]. (The
/// middle of the occupied tiles, `occupied_centre`, rounds down to the first tile itself.)
pub const CENTRE: u16 = 0x101;

/// One storage building's worth of room, and `food`, `stone` and `metal` in stock.
pub fn stock_up(ctx: &mut Ctx, clan: u8, food: u16, stone: u16, metal: u16) {
    let s = Storage::at(clan as u32);
    s.set_count(ctx, 1);
    s.set_capacity(ctx, 1000);
    for (kind, v) in [metal, food, stone].into_iter().enumerate() {
        stock(clan as u32, kind as u32).set_amount(ctx, v);
    }
}

/// The amounts in stock: food, stone, metal scraps.
pub fn stocks(ctx: &Ctx, clan: u8) -> (u16, u16, u16) {
    let v = |kind| stock(clan as u32, kind).amount(ctx);
    (v(1), v(2), v(0))
}

/// Puts pieces (kind 2 entries) of value `v` in the unit's load.
pub fn give(ctx: &mut Ctx, u: Unit, v: u16, n: u32) {
    for _ in 0..n {
        crate::groups::add_inline(ctx, u.load_len_addr(), 2, v);
    }
}

/// The unit's load, as (kind, value).
pub fn load(ctx: &Ctx, u: Unit) -> Vec<(u8, u16)> {
    assert_eq!(u.load_len(ctx), u.load_count(ctx), "both counters of the load agree");
    (0..u.load_len(ctx) as u32).map(|i| (u.load_kinds(ctx, i), u.load_values(ctx, i))).collect()
}

/// Terrain class and marker count (or wear) of a tile.
pub fn set_class(ctx: &mut Ctx, tile: u16, class: u8, aux: u8) {
    ctx.wr8(TILE_CLASS_PTR.get(ctx) + tile as u32, class);
    ctx.wr8(TILE_AUX_PTR.get(ctx) + tile as u32, aux);
}

pub fn class(ctx: &Ctx, tile: u16) -> (u8, u8) {
    (ctx.rd8(TILE_CLASS_PTR.get(ctx) + tile as u32), ctx.rd8(TILE_AUX_PTR.get(ctx) + tile as u32))
}

/// Gives every tile of the map class `class` (with a full marker count, so nothing more fits).
pub fn fill_class(ctx: &mut Ctx, class: u8) {
    for t in 0..0x1_0000u32 {
        set_class(ctx, t as u16, class, 0x1f);
    }
}

/// The unit slot that marks the tile as its own.
pub fn occupant(ctx: &Ctx, tile: u16) -> Option<u16> {
    let v = ctx.rd16(TILE_OCCUPANT_PTR.get(ctx) + tile as u32 * 2);
    (v & 0xc000 == 0x4000).then_some((v & 0x3ff8) >> 3)
}

/// Marks the tile as taken for every unit.
pub fn block(ctx: &mut Ctx, tile: u16) {
    crate::map::tiles::tile_flags_set(ctx, tile, 1);
}

/// Hides the tile from the list owner.
pub fn hide(ctx: &mut Ctx, tile: u16) {
    ctx.wr8(PLANE_PTRS.get(ctx, HUMAN as u32) + tile as u32, 0x10);
}

/// Covers the whole map with fog for `clan` (bit 0x10 of its plane).
pub fn cover_with_fog(ctx: &mut Ctx, clan: u8) {
    for t in 0..0x1_0000 {
        ctx.wr8(PLANE_PTRS.get(ctx, clan as u32) + t, 0x10);
    }
}

/// How far to the right of `tile` the fog of `clan` is gone.
pub fn revealed_to(ctx: &Ctx, clan: u8, tile: u16) -> usize {
    let plane = PLANE_PTRS.get(ctx, clan as u32) + tile as u32;
    (0..64).take_while(|d| ctx.rd8(plane + d) & 0x10 == 0).count()
}

/// How many units of `clan` watch the tile.
pub fn watchers(ctx: &Ctx, clan: u8, tile: u16) -> u8 {
    ctx.rd8(FOG_COUNTS.get(ctx, clan as u32) + tile as u32)
}

/// Starts sound `extra` of the unit's type, barely audible (volume 1).
pub fn play(ctx: &mut Ctx, u: Unit, extra: u32) {
    crate::sound::start_in_bank(ctx, 0x50, (u.kind(ctx) as u32) << 16 | extra, u.sound_addr(), 0, 1);
    assert_eq!(sound_of(ctx, u), Some((extra, 1)));
}

/// The sound the unit's channel plays: its key without the type, and its volume. Checks that the
/// key is of the unit's type.
pub fn sound_of(ctx: &Ctx, u: Unit) -> Option<(u32, u32)> {
    let i = u.sound(ctx);
    if i == NO_SOUND {
        return None;
    }
    let ch = Channel::at(i);
    let key = ctx.rd32(ch.addr);
    assert_eq!(key >> 16, u.kind(ctx) as u32, "the sound of the unit's type");
    Some((key & 0xffff, ch.volume(ctx)))
}
