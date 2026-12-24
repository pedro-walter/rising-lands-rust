//! Unit tests for the AI's battles and the script's war steps ([`super::war`],
//! [`super::war_steps`]).

use super::squads::{self, add_unit, squad_addr, unit_rec};
use super::steps::{CLAN, NO, TASK, YES};
use super::war_steps::*;
use super::{tasks, war};
use crate::layout::ai::{AI_ZONES, AiClan, SQUAD_HEADS, Squad, TASK_LISTS, Task, UNIT_TYPE_MASKS, ai_zone};
use crate::layout::map::TILE_OCCUPANT_PTR;
use crate::layout::units::{KIND_PAIR_FLAGS, UNITS_PTR};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const ARGS: u32 = 0x60_0000;
const UNITS: u32 = 0x58_0000;
const OCCUPANTS: u32 = 0x40_0000;
/// The squad number whose record is at address 0.
const NULL: u32 = 0x7fd_72b1;
const CLAN_1: u32 = 1;

/// Runs a step for clan 1's task 99.
fn step(ctx: &mut Ctx, f: impl Fn(&mut Ctx, u32) -> u32, a: [u32; 4]) -> u32 {
    for (i, v) in a.iter().enumerate() {
        ctx.wr32(ARGS + 4 * i as u32, *v);
    }
    ctx.wr32(ARGS + CLAN, CLAN_1);
    ctx.wr32(ARGS + TASK, 99);
    f(ctx, ARGS)
}

/// The unit and occupant tables; no squads, no battles and no tasks.
fn set_up(ctx: &mut Ctx) {
    UNITS_PTR.set(ctx, UNITS);
    TILE_OCCUPANT_PTR.set(ctx, OCCUPANTS);
    for i in 0..SQUAD_HEADS.len {
        SQUAD_HEADS.set(ctx, i, -1);
    }
    for i in 0..AI_ZONES {
        ai_zone(CLAN_1, i).set_tile(ctx, u32::MAX);
    }
    for i in 0..5 {
        ctx.wr32(TASK_LISTS + 0x10 * i, u32::MAX);
    }
}

/// Puts unit `slot` of `owner` and type `kind` on `tile`.
fn unit(ctx: &mut Ctx, slot: u16, owner: u8, kind: u8, tile: u16) {
    let u = unit_rec(ctx, slot);
    ctx.wr8(u.addr, owner);
    u.set_kind(ctx, kind);
    u.set_state(ctx, 7);
    u.set_next_tile(ctx, tile);
    ctx.wr16(OCCUPANTS + 2 * tile as u32, 0x4000 | slot << 3);
}

fn new_squad(ctx: &mut Ctx, kind: u32, units: &[u16]) -> u32 {
    let s = squads::alloc(ctx, CLAN_1, kind) as u32;
    for &slot in units.iter().rev() {
        add_unit(ctx, s, slot);
    }
    s
}

fn rec(squad: u32) -> Squad {
    Squad::from_addr(squad_addr(squad))
}

fn value(ctx: &mut Ctx, kind: u32, v: u32) {
    ctx.wr32(war::UNIT_VALUES + 4 * kind, v);
}

#[test]
fn a_battle_from_start_to_end() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    set_up(ctx);
    let (s, t) = (new_squad(ctx, 1, &[]), new_squad(ctx, 1, &[]));
    assert_eq!(step(ctx, start_battle, [0x2020, 3, s, 0]), NO);
    assert_eq!(step(ctx, join_battle, [0x2020, s, 0, 0]), NO);
    assert_eq!(step(ctx, new_battle, [0x4040, 2, u32::MAX, 0]), YES);
    assert_eq!(step(ctx, new_battle, [0x2020, 3, s, 0]), YES);
    assert_eq!(step(ctx, new_battle, [0x2323, 3, t, 0]), NO, "inside the first");
    assert_eq!(rec(s).dc(ctx), 1);
    assert_eq!(step(ctx, join_battle, [0x2121, t, 0, 0]), YES);
    assert_eq!(step(ctx, join_battle, [0x2121, NULL, 0, 0]), NO);
    assert_eq!(rec(t).dc(ctx), 1);
    // The task waits for it.
    assert_eq!(step(ctx, wait_battle, [t, 30, 0, 0]), YES);
    let z = ai_zone(CLAN_1, 1);
    assert_eq!((z.task(ctx), rec(t).d8(ctx)), (99, 99));
    assert_eq!((ctx.rd8(tasks::task_at(99) + 0x5e), Task::at(99).w14(ctx)), (1, 30));
    // A new leader and radius: the old squads keep their battle.
    assert_eq!(step(ctx, start_battle, [0x2020, 9, t, 0]), YES);
    assert_eq!((z.squad(ctx), z.radius(ctx), rec(s).dc(ctx)), (t, 9, 1));
    // Its end: only the leader has none after.
    assert_eq!(step(ctx, end_battle, [0x2020, 0, 0, 0]), YES);
    assert_eq!((z.tile(ctx), z.task(ctx), z.radius(ctx), z.squad(ctx)), (u32::MAX, u32::MAX, 0, t));
    assert_eq!((rec(s).dc(ctx), rec(t).dc(ctx)), (1, -1));
    assert_eq!(step(ctx, end_battle, [0x2020, 0, 0, 0]), YES, "nothing to end");
    // With no task to wake it only clears the two fields.
    war::set_wait(ctx, CLAN_1, u32::MAX, s, 5);
    assert_eq!((z.task(ctx), rec(s).d8(ctx)), (u32::MAX, -1));
}

#[test]
fn only_sixteen_battles() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    set_up(ctx);
    for i in 0..16 {
        assert_eq!(step(ctx, new_battle, [0x1000 * i + 0x10, 1, u32::MAX, 0]), YES);
    }
    assert_eq!(step(ctx, new_battle, [0x1880, 1, u32::MAX, 0]), NO);
}

#[test]
fn the_nearest_soldiers_go_first() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    set_up(ctx);
    for (slot, kind, tile) in [(1, 0, 0x1010), (2, 0, 0x1014), (3, 5, 0x1015), (4, 0, 0x1016), (5, 1, 0x1030)] {
        unit(ctx, slot, 1, kind, tile);
    }
    // Types 0 and 1 may be in a kind-9 squad; unit 4 is not active.
    UNIT_TYPE_MASKS.set(ctx, 0, 1 << 9);
    UNIT_TYPE_MASKS.set(ctx, 1, 1 << 9);
    unit_rec(ctx, 4).set_state(ctx, 4);
    value(ctx, 0, 2);
    value(ctx, 1, 4);
    value(ctx, 5, 100);
    let pool = new_squad(ctx, 0, &[1, 2, 3, 4, 5]);
    let to = new_squad(ctx, 9, &[]);
    assert_eq!(step(ctx, squad_strength, [pool, 9, 0, 0]), 2 + 2 + 4);
    assert_eq!(step(ctx, squad_strength, [to, 9, 0, 0]), 0);
    assert_eq!(step(ctx, squad_strength, [NULL, 9, 0, 0]), 0);
    assert_eq!(step(ctx, fill_with_soldiers, [pool, to, 3, 0x1016]), 4, "stops at 3 or more");
    assert_eq!((unit_rec(ctx, 2).squad(ctx), unit_rec(ctx, 1).squad(ctx)), (to, to));
    assert_eq!(step(ctx, fill_with_soldiers, [pool, to, 4, 0x1016]), 0, "strong enough");
    rec(to).set_w14(ctx, 2);
    assert_eq!(step(ctx, fill_with_soldiers, [pool, to, 100, 0x1016]), 0, "full");
    rec(to).set_w14(ctx, 3);
    assert_eq!(step(ctx, fill_with_soldiers, [pool, to, 100, 0x1016]), 4);
    rec(to).set_w14(ctx, 9);
    assert_eq!(step(ctx, fill_with_soldiers, [pool, to, 100, 0x1016]), 0, "none left that it takes");
    assert_eq!(step(ctx, fill_with_soldiers, [pool, NULL, 100, 0]), 0);
    assert_eq!(step(ctx, fill_with_soldiers, [NULL, to, 100, 0]), 0);
    assert_eq!(step(ctx, clan_strength, [1, 0, 0, 0]), 2 + 2 + 100 + 4);
    assert_eq!(step(ctx, squad_strength_in_zone, [0x1012, 2, to, 0]), 4);
    assert_eq!(step(ctx, squad_strength_in_zone, [0x1012, 1, to, 0]), 0);
    // A moving unit holds its next tile too, but counts on its own only.
    ctx.wr16(OCCUPANTS + 2 * 0x1013, 0x4000 | 2 << 3);
    assert_eq!(step(ctx, squad_strength_in_zone, [0x1012, 1, to, 0]), 0);
}

#[test]
fn enemies_around() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    set_up(ctx);
    value(ctx, 0, 3);
    value(ctx, 9, 1);
    // The monsters (clan 4) are everyone's enemies.
    unit(ctx, 1, 4, 9, 0x0101);
    unit(ctx, 2, 1, 0, 0x0100);
    let at = [0x0000, 1, 0, 0];
    assert_eq!(step(ctx, enemy_strength_in_zone, at), 1);
    assert_eq!(step(ctx, unit_in_danger, at), NO, "a worker is no danger");
    unit(ctx, 3, 4, 0, 0x0000);
    assert_eq!(step(ctx, enemy_strength_in_zone, at), 4);
    assert_eq!(step(ctx, unit_in_danger, at), YES);
    // A negative tile is in row 0, left of the map.
    assert_eq!(step(ctx, enemy_strength_in_zone, [-1i32 as u32, 1, 0, 0]), 3);
    assert_eq!(step(ctx, enemy_strength_in_zone, [0x8080, 0xff, 0, 0]), 4);
}

#[test]
fn nothing_to_find() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    set_up(ctx);
    unit(ctx, 1, 2, 0, 0x2020);
    unit(ctx, 2, 2, 5, 0x2828);
    assert_eq!(step(ctx, nearest_civilian, [2, 0x2020, 0, 0]), 0x2828);
    assert_eq!(step(ctx, nearest_civilian, [3, 0x2020, 0, 0]), NO);
    assert_eq!(step(ctx, building_in_zone, [0x2020, 3, 0, 0]), NO);
    assert_eq!(step(ctx, building_in_zone, [0x2020, u32::MAX, 0, 0]), NO);
    // The halfway tile, with the column or row of 0 when the two share it.
    let way = |ctx: &mut Ctx, a, b| step(ctx, find_waypoint, [a, b, 1, 0]);
    assert_eq!(way(ctx, 0x2020, 0x3020), 0x2800);
    assert_eq!(way(ctx, 0x2020, 0x2020), 0);
    // Off the map (below it) nothing is looked at.
    assert_eq!(way(ctx, 0x20_0010, 0x20_0020), 0x18);
    assert_eq!(way(ctx, 0x20_0020, 0x20_0410), 0x20_0218);
}

#[test]
fn a_defence_is_ordered_once_per_type() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ctx = &mut ctx;
    set_up(ctx);
    for (at, list) in [(0x498cec, &[3, 0xd, 0xff][..]), (0x498ce0, &[2, 1, 1, 1, 0xff]), (0x498cd8, &[0xff])] {
        for (i, v) in list.iter().enumerate() {
            ctx.wr8(at + i as u32, *v);
        }
    }
    value(ctx, 1, 4);
    value(ctx, 3, 8);
    let order = |ctx: &mut Ctx, strength| step(ctx, order_defence, [strength, 0, 0, 0]);
    assert_eq!(order(ctx, 100), NO);
    // Type 1, then type 3 too.
    ctx.wr8(KIND_PAIR_FLAGS + 26 + 1, 1);
    AiClan::at(CLAN_1).set_words(ctx, 1, 2);
    assert_eq!(order(ctx, 0), NO, "strong enough: the result is none");
    tasks::init_pool(ctx);
    // The script has a command 3.
    ctx.wr16(0x51a720 + 2 * 3, 1);
    assert_eq!(order(ctx, 100), 1);
    let head = ctx.rd32(TASK_LISTS + 0x10);
    let task = Task::at(head);
    assert_eq!((task.kind(ctx), task.keys(ctx, 0)), (3, 1));
    assert_eq!(order(ctx, 100), 1);
    assert_eq!(task.next(ctx), -1, "no second task for it");
    ctx.wr8(KIND_PAIR_FLAGS + 26 + 3, 1);
    AiClan::at(CLAN_1).set_words(ctx, 0xd, 1);
    assert_eq!(order(ctx, 8), 3, "enough with the first list");
    assert_ne!(task.next(ctx), -1);
}
