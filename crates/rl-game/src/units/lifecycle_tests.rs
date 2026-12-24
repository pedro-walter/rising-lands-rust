//! Tests of taking a unit off the map, the facing check and the flight to a storage
//! ([`super::lifecycle`]).

use super::lifecycle::*;
use crate::buildings::test_world::*;
use crate::layout::units::{LIST_OWNER, UnitList};
use crate::port::{Ctx, Mem};

const HERE: u16 = 0x2020;
const U: u16 = 1;

#[test]
fn leaving_the_map_frees_both_tiles_and_stops_watching() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = put(&mut ctx, U, HUMAN, 1, HERE);
    u.set_range(&mut ctx, 3);
    teleport(&mut ctx, U, HERE);
    u.set_next_tile(&mut ctx, HERE + 1);
    ctx.wr16(crate::layout::map::TILE_OCCUPANT_PTR.get(&ctx) + (HERE + 1) as u32 * 2, 0x4000 | U << 3);
    let l = UnitList::at(HUMAN as u32);
    l.set_len(&mut ctx, 1);
    ctx.wr16(l.addr + 2, U);
    u.set_list_flag(&mut ctx, 1);
    assert_eq!((occupant(&ctx, HERE), watchers(&ctx, HUMAN, HERE)), (Some(U), 1));
    remove_from_map(&mut ctx, U);
    assert_eq!((occupant(&ctx, HERE), occupant(&ctx, HERE + 1)), (None, None));
    assert_eq!((u.on_map(&ctx), watchers(&ctx, HUMAN, HERE), l.len(&ctx)), (0, 0, 0));
}

#[test]
fn nobodys_units_leave_the_fog_alone() {
    for owner in [NOBODY, 4] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = put(&mut ctx, U, owner, 1, HERE);
        u.set_range(&mut ctx, 3);
        cover_with_fog(&mut ctx, HUMAN);
        place_on_map(&mut ctx, U);
        assert_eq!((occupant(&ctx, HERE), watchers(&ctx, HUMAN, HERE)), (Some(U), 0), "owner {owner}");
        assert_eq!(revealed_to(&ctx, HUMAN, HERE), 0);
        remove_from_map(&mut ctx, U);
        assert_eq!(occupant(&ctx, HERE), None);
    }
}

/// The facings (of `0..=max`) at which the unit faces its target.
fn facings(ctx: &mut Ctx, kind: u8, max: u8) -> Vec<u8> {
    let u = crate::layout::units::unit(ctx, U as u32);
    u.set_kind(ctx, kind);
    let mut found = vec![];
    for f in 0..=max {
        u.set_facing(ctx, f);
        u.set_byte_94(ctx, f);
        if faces_target(ctx, U, NONE) & 0xff != 0 {
            found.push(f);
        }
    }
    found
}

fn around(dx: i32, dy: i32) -> u16 {
    (HERE as i32 + dy * 0x100 + dx) as u16
}

#[test]
fn facing_eight_ways_towards_tiles_units_and_buildings() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = put(&mut ctx, U, HUMAN, 1, HERE);
    let other = put(&mut ctx, 2, OTHER, 1, HERE);
    for (i, (dx, dy)) in (0..).zip(DIRECTIONS) {
        let want = 2 * i + 1u8;
        let goal = around(dx * 5, dy * 5);
        u.set_target_mode(&mut ctx, 5);
        u.set_target(&mut ctx, goal);
        assert_eq!(facings(&mut ctx, 1, 16), [want], "tile {dx} {dy}");
        u.set_target_mode(&mut ctx, 1);
        u.set_target(&mut ctx, 2);
        other.set_next_tile(&mut ctx, goal);
        assert_eq!(facings(&mut ctx, 1, 16), [want], "unit {dx} {dy}");
        // Type 3 is drawn a quarter turn round.
        assert_eq!(facings(&mut ctx, 3, 16), [(want + 11) % 16 + 1], "type 3 {dx} {dy}");
    }
}

#[test]
fn facing_a_building_by_its_near_side_or_its_centre() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = put(&mut ctx, U, HUMAN, 1, HERE);
    u.set_target_mode(&mut ctx, 3);
    u.set_target(&mut ctx, 3);
    // Four wide and two high from up and left of the unit: its first neighbouring tile is up
    // and left, its centre straight up.
    house(&mut ctx, 3, OTHER, 2, around(-1, -1));
    crate::layout::buildings::BuildingFootprint::at(2).set_width(&mut ctx, 4);
    for i in 0..8 {
        ctx.wr8(0x495c30 + i, 1);
    }
    assert_eq!(facings(&mut ctx, 1, 16), [3], "the neighbouring tile of the footprint");
    u.set_reach_sq(&mut ctx, 2);
    assert_eq!(facings(&mut ctx, 1, 16), [5], "a unit that shoots aims at the centre");
    u.set_reach_sq(&mut ctx, 0);
    house(&mut ctx, 3, OTHER, 2, around(-1, 5));
    assert_eq!(facings(&mut ctx, 1, 16), [13], "no neighbour: the centre");
}

#[test]
fn facing_in_thirty_two_steps_for_types_c_and_f() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = put(&mut ctx, U, HUMAN, 0xc, HERE);
    let other = put(&mut ctx, 2, OTHER, 1, HERE);
    house(&mut ctx, 3, OTHER, 2, around(6, 0));
    for kind in [0xc, 0xf] {
        let mut seen = vec![];
        for (mode, goal) in [(5, around(5, 0)), (1, around(0, 5)), (3, 3), (0, NONE)] {
            u.set_target_mode(&mut ctx, mode);
            u.set_target(&mut ctx, if mode == 1 { 2 } else { goal });
            other.set_next_tile(&mut ctx, goal);
            let f = facings(&mut ctx, kind, 32);
            assert_eq!(f.len(), 1, "mode {mode}");
            seen.push(f[0]);
        }
        // Right, then a quarter turn down, then right again (the building).
        assert_eq!((seen[1] + 32 - seen[0]) % 32, 8);
        assert_eq!(seen[2], seen[0]);
    }
}

/// A unit of the list owner that is hungry, at [`HERE`].
fn hungry(ctx: &mut Ctx) -> crate::layout::units::Unit {
    let u = put(ctx, U, HUMAN, 1, HERE);
    u.set_state(ctx, 5);
    u.set_goal(ctx, HERE + 7);
    u.set_order_state(ctx, 9);
    u.set_hunger(ctx, 1);
    u
}

#[test]
fn some_units_do_not_flee() {
    for (rations, state) in [(4, 5), (3, 0x13)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = hungry(&mut ctx);
        u.set_rations(&mut ctx, rations);
        u.set_state(&mut ctx, state);
        set_class(&mut ctx, HERE + 3, 0x43, 1);
        flee_to_storage(&mut ctx, U);
        assert_eq!((u.state(&ctx), u.goal(&ctx), u.order_state(&ctx)), (state, HERE + 7, 9));
    }
}

#[test]
fn a_fleeing_unit_goes_to_food_on_the_ground_first() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = hungry(&mut ctx);
    u.set_rations(&mut ctx, 2);
    set_class(&mut ctx, HERE + 3, 0x43, 1);
    flee_to_storage(&mut ctx, U);
    assert_eq!((u.state(&ctx), u.goal(&ctx), u.word_c2(&ctx)), (0x13, HERE + 3, NONE));
    assert_eq!((u.order(&ctx), u.order_tile(&ctx), u.order_state(&ctx)), (5, HERE + 7, 0));
}

#[test]
fn a_fleeing_unit_goes_to_a_storage_when_the_clan_has_food() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = hungry(&mut ctx);
    u.set_rations(&mut ctx, 2);
    house(&mut ctx, 3, HUMAN, 3, HERE + 0x10);
    // Fewer than three food in stock: it stays.
    stock_up(&mut ctx, HUMAN, 2, 0, 0);
    flee_to_storage(&mut ctx, U);
    assert_eq!((u.state(&ctx), u.goal(&ctx)), (5, HERE + 7));
    stock_up(&mut ctx, HUMAN, 3, 0, 0);
    flee_to_storage(&mut ctx, U);
    assert_eq!((u.state(&ctx), u.goal(&ctx), u.word_c2(&ctx)), (0x13, HERE + 0x10, 3));
}

#[test]
fn without_a_storage_the_hungry_player_unit_complains_once() {
    let run = |change: fn(&mut Ctx)| {
        let mut b = town();
        let mut ctx = b.ctx();
        stock_up(&mut ctx, HUMAN, 9, 0, 0);
        let u = hungry(&mut ctx);
        u.set_rations(&mut ctx, 2);
        u.set_sound_flag(&mut ctx, 1);
        change(&mut ctx);
        flee_to_storage(&mut ctx, U);
        assert_eq!((u.state(&ctx), u.order_state(&ctx)), (5, 9), "it does not move");
        sound_of(&ctx, u).map(|s| s.0)
    };
    assert_eq!(run(|_| {}), Some(0xc00));
    assert_eq!(run(|c| LIST_OWNER.set(c, OTHER)), None, "not the clan being played");
    assert_eq!(run(|c| crate::layout::units::unit(c, U as u32).set_hunger(c, 2)), None);
    assert_eq!(run(|c| hide(c, HERE)), None, "out of sight");
    let busy = run(|c| {
        let u = crate::layout::units::unit(c, U as u32);
        play(c, u, 0x100);
    });
    assert_eq!(busy, Some(0x100), "its channel is taken");
}

/// The rank byte and the four bonus bytes (+0xf5 to +0xf8).
fn bonuses(ctx: &Ctx) -> (u8, [u8; 4]) {
    let u = crate::layout::units::unit(ctx, U as u32);
    (u.rank_value(ctx), [u.sight_bonus(ctx), u.armour_bonus(ctx), u.damage_bonus(ctx), u.hunger_bonus(ctx)])
}

#[test]
fn a_rank_gives_its_bonus_by_type() {
    for (kind, level, bytes) in [
        (1u8, 0u8, [0u8, 0, 0, 0]),
        (1, 1, [0, 0, 1, 0]),
        (5, 1, [0, 0, 0, 10]),
        (1, 2, [0, 1, 0, 0]),
        (1, 4, [0, 0, 0, 10]),
        (5, 4, [0, 0, 0, 20]),
    ] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = put(&mut ctx, U, HUMAN, kind, HERE);
        u.set_rank_value(&mut ctx, 0xe3);
        set_rank(&mut ctx, U, level);
        assert_eq!(bonuses(&ctx), (level << 5 | 3, bytes), "type {kind} level {level}");
    }
    let mut b = town();
    let mut ctx = b.ctx();
    put(&mut ctx, U, HUMAN, 1, HERE).set_rank_value(&mut ctx, 3);
    set_rank(&mut ctx, U, 5);
    assert_eq!(bonuses(&ctx), (3, [0; 4]), "no such level");
}

#[test]
fn the_third_rank_widens_the_sight_of_a_unit_on_the_map() {
    for on_map in [true, false] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = put(&mut ctx, U, HUMAN, 1, HERE);
        u.set_range(&mut ctx, 3);
        u.set_on_map(&mut ctx, 0);
        if on_map {
            place_on_map(&mut ctx, U);
        }
        set_rank(&mut ctx, U, 3);
        assert_eq!(bonuses(&ctx), (0x60, [1, 0, 0, 0]));
        // Four tiles away is within the sight of 4 but not of 3.
        assert_eq!(watchers(&ctx, HUMAN, HERE + 4), on_map as u8);
        assert_eq!(u.on_map(&ctx), on_map as u8);
    }
}

#[test]
fn a_clans_workers_flee_together() {
    let mut b = town();
    let mut ctx = b.ctx();
    let workers =
        [(1u16, HUMAN, 1u8, 7u8), (2, HUMAN, 0xb, 7), (3, OTHER, 1, 7), (4, HUMAN, 0x19, 7), (5, HUMAN, 1, 0)];
    for (slot, owner, kind, state) in workers {
        let u = put(&mut ctx, slot, owner, kind, HERE + 0x300 * slot);
        u.set_state(&mut ctx, state);
        u.set_rations(&mut ctx, 0);
        set_class(&mut ctx, HERE + 0x300 * slot + 1, 0x43, 1);
    }
    let l = UnitList::at(HUMAN as u32);
    l.set_len(&mut ctx, 5);
    for i in 0..5u16 {
        ctx.wr16(l.addr + 2 + i as u32 * 2, i + 1);
    }
    flee_clan_workers(&mut ctx, HUMAN);
    let states: Vec<u8> = (1..=5).map(|s| crate::layout::units::unit(&ctx, s).state(&ctx)).collect();
    assert_eq!(states, [0x13, 7, 7, 0x13, 0]);
}
