//! Unit tests for the squads' moves and the script's squad steps ([`super::squad_moves`],
//! [`super::squad_steps`]).

use super::squad_steps::*;
use super::squads::{self, ERR_NO_SQUAD, add_unit, head_addr, squad_addr, unit_rec};
use super::steps::{CLAN, NO, TASK, YES};
use super::{squad_moves, tasks};
use crate::layout::ai::{SQUAD_HEADS, Squad, UNIT_TYPE_MASKS};
use crate::layout::units::UNITS_PTR;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const ARGS: u32 = 0x60_0000;
const UNITS: u32 = 0x58_0000;
/// The squad number whose record is at address 0.
const NULL: u32 = 0x7fd_72b1;

fn step(ctx: &mut Ctx, f: impl Fn(&mut Ctx, u32) -> u32, a: [u32; 3]) -> u32 {
    for (i, v) in a.iter().enumerate() {
        ctx.wr32(ARGS + 4 * i as u32, *v);
    }
    ctx.wr32(ARGS + CLAN, 1);
    ctx.wr32(ARGS + TASK, 99);
    f(ctx, ARGS)
}

/// The unit table, and no squads for any clan.
fn set_up(ctx: &mut Ctx) {
    UNITS_PTR.set(ctx, UNITS);
    for i in 0..SQUAD_HEADS.len {
        SQUAD_HEADS.set(ctx, i, -1);
    }
}

/// A new squad of `kind` for clan 1 with a unit of each type (slot, type), in that order.
fn squad(ctx: &mut Ctx, kind: u32, units: &[(u16, u8)]) -> u32 {
    let s = squads::alloc(ctx, 1, kind) as u32;
    for &(slot, ty) in units.iter().rev() {
        add_unit(ctx, s, slot);
        let u = unit_rec(ctx, slot);
        u.set_kind(ctx, ty);
        u.set_state(ctx, 7);
    }
    s
}

/// The units of squad `s`, by its list.
fn members(ctx: &Ctx, s: u32) -> Vec<u16> {
    let mut v = Vec::new();
    let mut slot = Squad::from_addr(squad_addr(s)).first_unit(ctx);
    while slot != 0xffff {
        v.push(slot);
        slot = unit_rec(ctx, slot).squad_next(ctx);
    }
    assert_eq!(v.len(), Squad::from_addr(squad_addr(s)).units(ctx) as usize);
    v
}

/// The table of the squads a squad of kind `kind` takes units from.
fn sources(ctx: &mut Ctx, kind: u32, entries: &[[u8; 4]]) {
    let at = ARGS + 0x100;
    ctx.wr32(0x4988c0 + 0x10 * kind, entries.len() as u32);
    ctx.wr32(0x4988c4 + 0x10 * kind, at);
    for (i, e) in entries.iter().enumerate() {
        ctx.wr32(at + 4 * i as u32, u32::from_le_bytes(*e));
    }
}

#[test]
fn a_transfer_takes_from_the_pool_then_from_the_sources() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    let pool = squad(&mut ctx, 0, &[(3, 5), (4, 7)]);
    let small = squad(&mut ctx, 3, &[(5, 7)]);
    let big = squad(&mut ctx, 2, &[(6, 5), (7, 7)]);
    let dest = squad(&mut ctx, 6, &[]);
    // From kind 3 only with more than one unit, from kind 2 with more than one; type 9 from none.
    sources(&mut ctx, 6, &[[3, 7, 1, 0], [2, 9, 0, 0], [2, 7, 1, 0]]);
    assert_eq!(squad_moves::transfer(&mut ctx, 1, dest, 7) & 0xffff, 4);
    assert_eq!(members(&ctx, pool), [3]);
    assert_eq!(squad_moves::transfer(&mut ctx, 1, dest, 7), 7);
    assert_eq!((members(&ctx, small), members(&ctx, big)), (vec![5], vec![6]));
    assert_eq!(members(&ctx, dest), [7, 4]);
    assert_eq!(squad_moves::transfer(&mut ctx, 1, dest, 7), 0xffff);
    assert_eq!(squad_moves::transfer(&mut ctx, 1, dest, 9), 0xffff);
    assert_eq!(squad_moves::transfer(&mut ctx, 1, NULL, 5), 0xffff);
    assert_eq!((unit_rec(&ctx, 7).squad(&ctx), unit_rec(&ctx, 4).squad(&ctx)), (dest, dest));
}

#[test]
fn a_squad_fills_to_its_limit_and_sends_back_what_is_above_it() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    let pool = squad(&mut ctx, 0, &[(1, 5), (2, 5), (3, 5), (4, 0)]);
    let s = squad(&mut ctx, 6, &[]);
    assert_eq!(step(&mut ctx, set_squad_limit, [s, 2, 0]), YES);
    assert_eq!(step(&mut ctx, find_open_squad, [6, 0, 0]), s);
    assert_eq!(step(&mut ctx, fill_squad, [s, 5, 0]), YES);
    assert_eq!((members(&ctx, pool), members(&ctx, s)), (vec![3, 4], vec![2, 1]));
    assert_eq!(step(&mut ctx, find_open_squad, [6, 0, 0]), NO);
    assert_eq!(step(&mut ctx, fill_squad, [s, 5, 0]), NO);
    assert_eq!(step(&mut ctx, trim_squad, [s, 0, 0]), NO);
    step(&mut ctx, set_squad_limit, [s, 0, 0]);
    // Above the limit nothing comes and AL is 0, under the record's address.
    assert_eq!(squad_moves::transfer_up_to(&mut ctx, 1, s, 5), squad_addr(s) & !0xff);
    assert_eq!(squad_moves::trim_to_pool(&mut ctx, 1, s), 2);
    assert_eq!((members(&ctx, pool), members(&ctx, s)), (vec![1, 2, 3, 4], vec![]));
    assert_eq!(squad_moves::trim_to_pool(&mut ctx, 1, NULL), ERR_NO_SQUAD);
    // A count with no list behind it.
    Squad::from_addr(squad_addr(s)).set_units(&mut ctx, 3);
    assert_eq!(squad_moves::trim_to_pool(&mut ctx, 1, s), 0);
    step(&mut ctx, set_squad_limit, [s, 4, 0]);
    Squad::from_addr(squad_addr(s)).set_units(&mut ctx, 0);
    // The units run out before the limit: AL is still 1, over the failed search's 0xff.
    assert_eq!(squad_moves::transfer_up_to(&mut ctx, 1, s, 0), 0xff01);
}

#[test]
fn a_released_squad_tops_up_the_reserve_first() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    UNIT_TYPE_MASKS.set(&mut ctx, 0, 0x200);
    ctx.wr32(0x498cf4, 2);
    let pool = squad(&mut ctx, 0, &[]);
    let reserve = squad(&mut ctx, 9, &[(1, 0)]);
    let s = squad(&mut ctx, 13, &[(2, 5), (3, 0), (4, 0), (5, 0)]);
    // Strength 2 there, 5 needed: two soldiers go, the type 5 unit is passed over.
    ctx.wr32(crate::layout::ai::AiClan::at(1).addr + 0x6c, 1);
    crate::layout::ai::AiClanC::at(1).set_d8(&mut ctx, 5);
    assert_eq!(step(&mut ctx, release_squad, [s, 0, 0]), YES);
    assert_eq!((members(&ctx, reserve), members(&ctx, pool)), (vec![4, 3, 1], vec![5, 2]));
    assert_eq!(Squad::from_addr(squad_addr(s)).used(&ctx), 0);
    assert_eq!(squad_moves::strength(&mut ctx, reserve), 6);
    assert_eq!((squad_moves::strength(&mut ctx, s), squad_moves::strength(&mut ctx, NULL)), (0, 0));
    // Without a reserve squad the units stay where they were.
    let s = squad(&mut ctx, 13, &[(6, 0)]);
    let head = head_addr(1, 9);
    ctx.wr32(head, u32::MAX);
    assert_eq!(squad_moves::return_to_reserve(&mut ctx, 1, s), ERR_NO_SQUAD);
    step(&mut ctx, release_squad, [s, 0, 0]);
    assert_eq!(unit_rec(&ctx, 6).squad(&ctx), s);
}

#[test]
fn waiting_squads_queue_up() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    squad(&mut ctx, 0, &[]);
    let (s, t) = (squad(&mut ctx, 1, &[]), squad(&mut ctx, 1, &[]));
    assert_eq!(step(&mut ctx, wait_dispatcher, [s, 3, 0]), YES);
    squad_moves::wait_for_unit(&mut ctx, 1, u32::MAX, t, 4);
    let (a, c) = (Squad::from_addr(squad_addr(s)), Squad::from_addr(squad_addr(t)));
    assert_eq!(SQUAD_HEADS.get(&ctx, 24 + 20), s as i32);
    assert_eq!((a.d4(&ctx), a.b1a(&ctx), a.d8(&ctx)), (t as i32, 3, 99));
    assert_eq!((c.d4(&ctx), c.b1a(&ctx), c.d8(&ctx)), (-1, 4, -1));
    assert_eq!(ctx.rd8(tasks::task_at(99) + 0x5e), 1);
    assert_eq!(step(&mut ctx, wait_squad_message, [t, 0x12, 0]), YES);
    assert_eq!((c.d1c(&ctx), c.d8(&ctx)), (0x12, 99));
}

#[test]
fn travel_time_follows_the_slowest_unit() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    let s = squad(&mut ctx, 1, &[(1, 0), (2, 0)]);
    assert_eq!(step(&mut ctx, squad_empty, [s, 0, 0]), NO);
    for (slot, speed) in [(1, 4), (2, 3)] {
        ctx.wr8(unit_rec(&ctx, slot).addr + 0x98, speed);
    }
    // 0x10 apart across, 5 down.
    assert_eq!(step(&mut ctx, travel_time, [s, 0x2030, 0x2540]), 0x10 * 40 / 3);
    assert_eq!(step(&mut ctx, travel_time, [s, 0x4030, 0x2540]), 0x1b * 40 / 3);
    // Tiles are signed: -1 is column -1 of row 0.
    assert_eq!(step(&mut ctx, travel_time, [s, -1i32 as u32, 2]), 40);
    assert_eq!(step(&mut ctx, travel_time, [NULL, 0, 0]), NO);
    let empty = squad(&mut ctx, 1, &[]);
    assert_eq!(step(&mut ctx, travel_time, [empty, 0, 5]), NO);
    assert_eq!(step(&mut ctx, squad_empty, [empty, 0, 0]), YES);
}

#[test]
fn the_fastest_accepted_unit_moves() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    UNIT_TYPE_MASKS.set(&mut ctx, 2, 1 << 7);
    let from = squad(&mut ctx, 0, &[(1, 2), (2, 2), (3, 2), (4, 1)]);
    for (slot, speed) in [(1, 2), (2, 200), (3, 200), (4, 250)] {
        ctx.wr8(unit_rec(&ctx, slot).addr + 0x98, speed);
    }
    let to = squad(&mut ctx, 7, &[]);
    // The first of the two equals; unit 4's type is not accepted.
    assert_eq!(step(&mut ctx, transfer_fastest, [to, from, 0]), YES);
    assert_eq!((members(&ctx, to), members(&ctx, from)), (vec![2], vec![1, 3, 4]));
    for slot in [1, 3] {
        ctx.wr8(unit_rec(&ctx, slot).addr + 0x98, 0);
    }
    assert_eq!(step(&mut ctx, transfer_fastest, [to, from, 0]), NO);
    assert_eq!(step(&mut ctx, transfer_fastest, [NULL, from, 0]), NO);
    assert_eq!(step(&mut ctx, transfer_fastest, [to, NULL, 0]), NO);
}

#[test]
fn squads_are_fed_and_looked_up() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    let s = squad(&mut ctx, 1, &[(1, 8), (2, 3)]);
    for slot in [1, 2] {
        let u = unit_rec(&ctx, slot);
        ctx.wr16(u.addr + 0x76, 40);
        ctx.wr16(u.addr + 0x74, 500);
        u.set_next_tile(&mut ctx, 0x1230 + slot);
    }
    // An inactive unit is not fed.
    unit_rec(&ctx, 2).set_state(&mut ctx, 0);
    assert_eq!(step(&mut ctx, feed_everyone, [s, 0, 0]), YES);
    let food = |ctx: &Ctx, slot| (ctx.rd16(unit_rec(ctx, slot).addr + 4), ctx.rd16(unit_rec(ctx, slot).addr + 0x74));
    assert_eq!((food(&ctx, 1), food(&ctx, 2)), ((40, 0), (0, 500)));
    assert_eq!(step(&mut ctx, squad_tile, [s, 0, 0]), 0x1231);
    assert_eq!(step(&mut ctx, squad_has_unit, [s, 3, 0]), 2);
    assert_eq!(step(&mut ctx, squad_has_unit, [s, 4, 0]), NO);
    assert_eq!(step(&mut ctx, own_squad, [1, 0, 0]), s);
    assert_eq!(step(&mut ctx, own_squad, [2, 0, 0]), NO);
    assert_eq!(step(&mut ctx, new_squad, [2, 0, 0]), s + 1);
    assert_eq!(step(&mut ctx, free_empty_squad, [s + 1, 0, 0]), YES);
    assert_eq!(step(&mut ctx, own_squad, [2, 0, 0]), NO);
    assert_eq!(step(&mut ctx, squad_tile, [NULL, 0, 0]), NO);
}

#[test]
fn no_worker_when_the_unit_table_is_full() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    for slot in 0..0x320 {
        unit_rec(&ctx, slot).set_state(&mut ctx, 7);
    }
    assert_eq!(step(&mut ctx, |ctx, a| grant_workers(ctx, a, 0), [0, 0, 0]), NO);
    // A free slot, but no room in the building.
    unit_rec(&ctx, 5).set_state(&mut ctx, 0);
    assert_eq!(step(&mut ctx, |ctx, a| grant_workers(ctx, a, 0), [0, 0, 0]), NO);
}

#[test]
fn the_reserve_takes_no_more_than_it_needs_and_a_full_squad_nothing() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_up(&mut ctx);
    UNIT_TYPE_MASKS.set(&mut ctx, 0, 0x200);
    crate::layout::ai::AI_UNIT_VALUES.set(&mut ctx, 0, 2);
    squad(&mut ctx, 0, &[]);
    let reserve = squad(&mut ctx, 9, &[(1, 0)]);
    let s = squad(&mut ctx, 13, &[(2, 0), (3, 0)]);
    // Strength 2 there and 4 needed: one soldier is enough.
    ctx.wr32(crate::layout::ai::AiClan::at(1).addr + 0x6c, 1);
    crate::layout::ai::AiClanC::at(1).set_d8(&mut ctx, 4);
    squad_moves::return_to_reserve(&mut ctx, 1, s);
    assert_eq!((members(&ctx, reserve).len(), members(&ctx, s).len()), (2, 1));
    step(&mut ctx, set_squad_limit, [s, 1, 0]);
    assert_eq!(squad_moves::transfer_up_to(&mut ctx, 1, s, 5), 0);
}
