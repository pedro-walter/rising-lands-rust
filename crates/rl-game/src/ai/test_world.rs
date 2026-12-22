//! The synthetic map of [`crate::units::test_world`] with a computer player on it, for the tests of
//! the AI: clan [`AI`] has its pool of units (squad [`POOL`], the first of kind 0), every kind of
//! task can start, and no zone, slot or waiting list is in use.

use super::{squads, tasks, zones};
use crate::layout::ai::*;
use crate::layout::map::TILE_OCCUPANT_PTR;
use crate::layout::units::{Unit, unit};
pub use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};
use crate::rules::{Profile, Rules};
pub use crate::units::test_world::*;

/// The clan number of [`AI`] as the AI's functions take it.
pub const CLAN: u32 = AI as u32;
/// The squad all units of the clan are in at first.
pub const POOL: u32 = 0;
/// The squad number whose record would be at address 0, which the original takes for "no squad".
pub const NULL_SQUAD: u32 = 0x7fd_72b1;
/// Free memory for lists and texts.
pub const SCRATCH: u32 = 0x6b_0000;
/// What a building's id is marked with among targets.
pub const BUILDING: u16 = 0x8000;
/// Where [`script`] puts the arguments of a step, and the task it runs for.
pub const ARGS: u32 = 0x6c_0000;
pub const SCRIPT_TASK: u32 = 99;

/// Runs a script step for the computer clan's task [`SCRIPT_TASK`] with these arguments.
pub fn script(ctx: &mut Ctx, step: impl FnOnce(&mut Ctx, u32) -> u32, args: &[u32]) -> u32 {
    for i in 0..4 {
        ctx.wr32(ARGS + 4 * i, args.get(i as usize).copied().unwrap_or(0));
    }
    ctx.wr32(ARGS + super::steps::CLAN, CLAN);
    ctx.wr32(ARGS + super::steps::TASK, SCRIPT_TASK);
    step(ctx, ARGS)
}

pub fn ai_world() -> FlatBackend {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for i in 0..SQUAD_HEADS.len {
        SQUAD_HEADS.set(c, i, -1);
    }
    squads::reset_all(c);
    assert_eq!(squads::head(c, CLAN, 0), POOL as i32);
    for kind in 1..0x40 {
        c.wr16(tasks::SCRIPT_ENTRY + 2 * kind, 4);
    }
    tasks::init_pool(c);
    for clan in 0..4 {
        for i in 0..AI_ZONES {
            let z = ai_zone(clan, i);
            z.set_squad(c, u32::MAX);
            z.set_tile(c, u32::MAX);
            z.set_task(c, u32::MAX);
        }
        for i in 0..AiClanB::SLOTS_LEN {
            AiClanB::at(clan).set_slots(c, i, NONE);
        }
        AiClan::at(clan).set_waiting(c, -1);
        AiEcon::at(clan).set_waiting(c, -1);
    }
    b
}

/// [`ai_world`] with the rule fixes on.
pub fn fixed_ai_world() -> FlatBackend {
    fixed(ai_world())
}

/// `b` with the rule fixes on.
pub fn fixed(mut b: FlatBackend) -> FlatBackend {
    b.rules = Rules { profile: Profile::Fixed };
    b
}

/// The tasks queued for `clan`, the first one first: the kind and the first three keys (nothing here
/// uses the others).
pub fn queued(ctx: &Ctx, clan: u32) -> Vec<(u16, [u32; 3])> {
    let mut found = vec![];
    let mut i = ListHeader::from_addr(TASK_LISTS + clan * 0x10).head(ctx);
    while i != -1 {
        let t = Task::at(i as u32);
        assert_eq!([3, 4, 5].map(|k| t.keys(ctx, k)), [0; 3]);
        found.push((t.kind(ctx), [0, 1, 2].map(|k| t.keys(ctx, k))));
        i = t.next(ctx);
    }
    found
}

/// [`queued`], leaving no task at all.
pub fn take_tasks(ctx: &mut Ctx, clan: u32) -> Vec<(u16, [u32; 3])> {
    let found = queued(ctx, clan);
    tasks::init_pool(ctx);
    found
}

/// Queues a task for the computer clan.
pub fn queue(ctx: &mut Ctx, kind: u16, key: u32) -> u32 {
    let i = tasks::add(ctx, CLAN, kind as i32, key, 0, 0, 0, 0, 0);
    assert_ne!(i, -1);
    i as u32
}

/// The answer the task was woken up with, if it was.
pub fn woken(ctx: &Ctx, task: u32) -> Option<i32> {
    let t = Task::at(task);
    (t.b5f(ctx) == 1).then(|| t.value(ctx) as i32)
}

/// Links tasks that wait for `(kind, wanted)` one after the other; the first is to be the head.
pub fn wait_in_line(ctx: &mut Ctx, wants: &[(u8, u32)]) -> Vec<u32> {
    let all: Vec<_> = wants.iter().map(|_| queue(ctx, 0x30, 0)).collect();
    for (i, &(kind, wanted)) in wants.iter().enumerate() {
        let t = Task::at(all[i]);
        t.set_wanted_kind(ctx, kind);
        t.set_wanted(ctx, wanted);
        t.set_next_waiting(ctx, all.get(i + 1).map_or(-1, |&n| n as i32));
    }
    all
}

/// The tasks waiting in the line that starts with `head`.
pub fn line(ctx: &Ctx, head: i32) -> Vec<u32> {
    let mut found = vec![];
    let mut i = head;
    while i != -1 {
        found.push(i as u32);
        i = Task::at(i as u32).next_waiting(ctx);
    }
    found
}

/// A new squad of the computer clan with these units, in this order.
pub fn squad(ctx: &mut Ctx, kind: u32, units: &[u16]) -> u32 {
    let s = squads::alloc(ctx, CLAN, kind);
    assert_ne!(s, -1);
    enlist(ctx, s as u32, units);
    s as u32
}

/// Puts the units in front of the squad, in this order.
pub fn enlist(ctx: &mut Ctx, squad: u32, units: &[u16]) {
    for &slot in units.iter().rev() {
        squads::add_unit(ctx, squad, slot);
    }
}

/// The units of the squad, in order. Checks that its count agrees.
pub fn members(ctx: &Ctx, squad: u32) -> Vec<u16> {
    let s = Squad::at(squad);
    let mut found = vec![];
    let mut slot = s.first_unit(ctx);
    while slot != NONE {
        found.push(slot);
        slot = unit(ctx, slot as u32).squad_next(ctx);
    }
    assert_eq!(s.units(ctx) as usize, found.len(), "the squad's count");
    found
}

/// A unit that shoots three tiles far, with 100 points of health, marked on its tile.
pub fn fighter(ctx: &mut Ctx, slot: u16, owner: u8, kind: u8, tile: u16) -> Unit {
    let u = put(ctx, slot, owner, kind, tile);
    u.set_ranged(ctx, 1);
    u.set_reach_sq(ctx, 9);
    u.set_word_9a(ctx, 100);
    ctx.wr16(TILE_OCCUPANT_PTR.get(ctx) + tile as u32 * 2, 0x4000 | slot << 3);
    u
}

/// The attack the unit is under orders for: the mode (1 a unit, 3 a building) and the target.
pub fn attacking(ctx: &Ctx, slot: u16) -> Option<(u8, u16)> {
    let u = unit(ctx, slot as u32);
    (u.state(ctx) == 1).then(|| (u.target_mode(ctx), u.target(ctx)))
}

/// Puts targets `(id, sent, value)` in the list of the computer clan's zone.
pub fn set_targets(ctx: &mut Ctx, zone: u32, targets: &[(u16, u16, u16)]) {
    ai_zone(CLAN, zone).set_w0e(ctx, targets.len() as u16);
    for (i, &(id, sent, value)) in (0..).zip(targets) {
        let t = zone_target(CLAN, zone, i);
        t.set_id(ctx, id);
        t.set_sent(ctx, sent);
        t.set_value(ctx, value);
    }
}

/// The targets in the list of the zone, as (id, sent, value).
pub fn targets(ctx: &Ctx, zone: u32) -> Vec<(u16, u16, u16)> {
    let all = (0..ai_zone(CLAN, zone).w0e(ctx) as u32).map(|i| zone_target(CLAN, zone, i));
    all.map(|t| (t.id(ctx), t.sent(ctx), t.value(ctx))).collect()
}

/// Seeds the AI's generator so that its next draws, below each of `below`, meet `want`; those draws.
pub fn next_draws<const N: usize>(ctx: &mut Ctx, below: [i32; N], want: impl Fn([u32; N]) -> bool) -> [u32; N] {
    for seed in 1.. {
        zones::rand(ctx, -seed);
        let drawn = below.map(|n| zones::rand(ctx, n));
        if want(drawn) {
            zones::rand(ctx, -seed);
            return drawn;
        }
    }
    unreachable!()
}
