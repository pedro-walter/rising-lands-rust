//! Tests of [`super::attack_step`]: how a unit gets into position, turns, strikes or shoots, and
//! waits for the next blow.

use super::attack_step::attack_step;
use super::state::OFFSET_TABLES;
use super::test_world::*;
use crate::layout::buildings::BuildingFootprint;
use crate::layout::map::TILE_IMAGES_PTR;
use crate::layout::players::clan_entry;
use crate::layout::sections::IniSection;
use crate::layout::units::*;
use crate::port::{Ctx, Mem};

const SLOT: u16 = 1;
const ENEMY: u16 = 2;
const HOUSE: u16 = 3;
const HERE: u16 = 0x1010;
const NEXT: u16 = 0x1011;
/// In reach of a shot, not of a blow.
const NEAR: u16 = 0x1013;
const FAR: u16 = 0x1030;

const SOLDIER: u8 = 0;
const FIREKEEPER: u8 = 1;
const THIEF: u8 = 2;
const PRIEST: u8 = 4;
const TRUCK: u8 = 0xb;
const TANK: u8 = 0xc;
const MINELAYER: u8 = 0xe;
/// The other type with a turret.
const CAR: u8 = 0xf;
const FLYER: u8 = 0x10;
const AGENT: u8 = 0x11;

/// The modes of [`Unit::target_mode`].
const AT_UNIT: u8 = 1;
const AT_BUILDING: u8 = 3;
const AT_TILE: u8 = 5;

/// The phases.
const APPROACH: u8 = 0;
const ATTACK: u8 = 1;
const WAIT: u8 = 2;
const DONE: u8 = 3;

const EAST: u8 = 9;
/// East in the 32 places of a turret.
const EAST_32: u8 = 17;

const HEALTH: u16 = 100;
const RELOAD: u16 = 40;

/// The player's selected unit at [`HERE`], under orders to attack [`ENEMY`], a soldier at `at`:
/// loaded, facing east, reaching 5 tiles.
fn fighter(ctx: &mut Ctx, kind: u8, at: u16) -> Unit {
    let u = put(ctx, SLOT, HUMAN, kind, HERE);
    u.set_state(ctx, 1);
    u.set_attack_phase(ctx, APPROACH);
    u.set_target_mode(ctx, AT_UNIT);
    u.set_target(ctx, ENEMY);
    u.set_reach_sq(ctx, 25);
    u.set_ranged(ctx, 1);
    u.set_facing(ctx, EAST);
    u.set_byte_94(ctx, EAST_32);
    u.set_turn_delay(ctx, 1);
    u.set_reload_ticks(ctx, RELOAD);
    UnitStats::at(kind as u32).set_reload(ctx, RELOAD);
    SELECTED_UNIT.set(ctx, SLOT);
    enemy(ctx, at);
    u
}

fn enemy(ctx: &mut Ctx, at: u16) -> Unit {
    let e = put(ctx, ENEMY, OTHER, SOLDIER, at);
    e.set_health(ctx, HEALTH);
    e
}

fn step(ctx: &mut Ctx) {
    attack_step(ctx, SLOT, 0);
}

// The approach.

#[test]
fn a_unit_in_position_stops_and_starts_its_attack() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for kind in [SOLDIER, TANK, CAR, MINELAYER] {
        let u = fighter(&mut ctx, kind, NEAR);
        u.set_byte_da(&mut ctx, 1);
        u.set_goal(&mut ctx, NEAR);
        u.set_order_state(&mut ctx, 6);
        u.set_frame(&mut ctx, 5);
        u.set_frame_ticks(&mut ctx, 2);
        step(&mut ctx);
        assert_eq!((u.state(&ctx), u.attack_phase(&ctx)), (1, ATTACK), "type {kind:#x}");
        assert_eq!((u.goal(&ctx), u.order_state(&ctx), SELECTED_UNIT.get(&ctx)), (HERE, 0, NONE));
        assert_eq!((u.reload_ticks(&ctx), u.frame(&ctx), u.frame_ticks(&ctx)), (0, 0, 0));
    }
}

#[test]
fn a_unit_waits_in_position_until_it_is_loaded() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // Field 3 of the clan's table takes ticks off the reload time.
    for (field, ticks, ready) in
        [(0, RELOAD - 1, false), (0, RELOAD, true), (10, RELOAD - 11, false), (10, RELOAD - 10, true), (50, 0, true)]
    {
        let u = fighter(&mut ctx, SOLDIER, NEAR);
        clan_entry(HUMAN as u32, SOLDIER as u32).set_w4(&mut ctx, field);
        u.set_reload_ticks(&mut ctx, ticks);
        u.set_goal(&mut ctx, NEAR);
        step(&mut ctx);
        let want = if ready { (ATTACK, 0, HERE) } else { (APPROACH, ticks, HERE) };
        assert_eq!((u.attack_phase(&ctx), u.reload_ticks(&ctx), u.goal(&ctx)), want, "{ticks} ticks, {field} off");
    }
}

#[test]
fn a_unit_turns_to_its_target_first() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (i, (dx, dy)) in (0..).zip(DIRECTIONS) {
        let at = (HERE as i32 + 3 * (dx + dy * 0x100)) as u16;
        let want = 2 * i + 1;
        for (kind, want) in [(SOLDIER, want), (3, (want + 11) % 16 + 1)] {
            let u = fighter(&mut ctx, kind, at);
            // One place short.
            u.set_facing(&mut ctx, if want == 1 { 16 } else { want - 1 });
            step(&mut ctx);
            assert_eq!((u.facing_want(&ctx), u.facing(&ctx)), (want, want), "type {kind} to {at:#x}");
            assert_eq!((u.attack_phase(&ctx), u.reload_ticks(&ctx)), (APPROACH, RELOAD), "turning takes the step");
            step(&mut ctx);
            assert_eq!(u.attack_phase(&ctx), ATTACK, "type {kind} to {at:#x}");
        }
    }
}

#[test]
fn a_turret_turns_while_the_vehicle_stands_as_it_is() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for kind in [TANK, CAR] {
        for (at, want) in [(NEAR, 17), (HERE + 0x300, 25), (HERE - 3, 1), (HERE - 0x300, 9), (HERE - 0x2fe, 12)] {
            let u = fighter(&mut ctx, kind, at);
            u.set_facing(&mut ctx, 5);
            u.set_byte_94(&mut ctx, if want == 1 { 32 } else { want - 1 });
            step(&mut ctx);
            let dirs = (u.byte_da(&ctx), u.byte_94(&ctx), u.facing(&ctx), u.facing_want(&ctx));
            assert_eq!(dirs, (want, want, 5, 0), "type {kind:#x} to {at:#x}");
            assert_eq!(u.attack_phase(&ctx), APPROACH);
            step(&mut ctx);
            assert_eq!(u.attack_phase(&ctx), ATTACK);
        }
    }
}

#[test]
fn a_turret_aims_at_buildings_and_tiles_too() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, OTHER, 8, HERE + 0x300);
    // Without a mode the direction is that of the caller's register.
    for (mode, target, want) in [(AT_BUILDING, HOUSE, 25), (AT_TILE, HERE - 0x300, 9), (0, ENEMY, 1)] {
        let u = fighter(&mut ctx, TANK, NEAR);
        u.set_target_mode(&mut ctx, mode);
        u.set_target(&mut ctx, target);
        // What the reach test finds on the stack for such an order: the unit's own tile.
        let sp = ctx.sp();
        for at in (sp - 0x200..sp).step_by(2) {
            ctx.wr16(at, HERE);
        }
        attack_step(&mut ctx, SLOT, 0xabcd_0000 | (HERE as u32 - 3));
        assert_eq!(u.byte_da(&ctx), want, "mode {mode}");
    }
}

#[test]
fn a_blow_aims_at_the_nearest_wall_and_a_shot_at_the_middle() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // A long house up on the left: its last tile touches the unit's, its middle lies to the west.
    build(&mut ctx, HOUSE, OTHER, 8, HERE - 0x105);
    let fp = BuildingFootprint::at(8);
    fp.set_width(&mut ctx, 5);
    fp.set_height(&mut ctx, 1);
    for i in 0..5 {
        ctx.wr8(MASK_8 + i, 1);
    }
    for (reach_sq, bonus, want) in [(1, 20, 3), (0, 21, 3), (2, 20, 1)] {
        let u = fighter(&mut ctx, SOLDIER, FAR);
        clan_entry(HUMAN as u32, SOLDIER as u32).set_b6(&mut ctx, bonus);
        u.set_target_mode(&mut ctx, AT_BUILDING);
        u.set_target(&mut ctx, HOUSE);
        u.set_reach_sq(&mut ctx, reach_sq);
        step(&mut ctx);
        assert_eq!(u.facing_want(&ctx), want, "reach {reach_sq}");
    }
    // Not next to it: the middle, whatever the reach.
    build(&mut ctx, HOUSE, OTHER, 8, HERE - 0x300);
    let u = fighter(&mut ctx, SOLDIER, FAR);
    u.set_target_mode(&mut ctx, AT_BUILDING);
    u.set_target(&mut ctx, HOUSE);
    u.set_reach_sq(&mut ctx, 1);
    step(&mut ctx);
    assert_eq!(u.facing_want(&ctx), 5);
}

#[test]
fn a_unit_goes_for_a_target_out_of_reach() {
    for (mode, target, to) in [(AT_UNIT, ENEMY, FAR + 1), (AT_BUILDING, HOUSE, 0x2020), (AT_TILE, 0x3030, 0x3030)] {
        let mut b = battlefield();
        let mut ctx = b.ctx();
        build(&mut ctx, HOUSE, OTHER, 8, 0x2020);
        let u = fighter(&mut ctx, SOLDIER, FAR);
        // The tile it walks onto counts.
        unit(&ctx, ENEMY as u32).set_next_tile(&mut ctx, FAR + 1);
        u.set_target_mode(&mut ctx, mode);
        u.set_target(&mut ctx, target);
        step(&mut ctx);
        assert_eq!((u.goal(&ctx), u.attack_phase(&ctx)), (to, APPROACH), "mode {mode}");
        assert_eq!((SELECTED_UNIT.get(&ctx), u.reload_ticks(&ctx)), (NONE, RELOAD));
        assert_ne!(u.next_tile(&ctx), HERE, "it sets off at once");
        // On its way already: only the next step.
        let u = fighter(&mut ctx, SOLDIER, FAR);
        unit(&ctx, ENEMY as u32).set_next_tile(&mut ctx, FAR + 1);
        u.set_target_mode(&mut ctx, mode);
        u.set_target(&mut ctx, target);
        on_the_way(&mut ctx, u, to);
        step(&mut ctx);
        assert!(stepped(&ctx, u), "mode {mode}");
        assert_eq!(SELECTED_UNIT.get(&ctx), SLOT);
    }
}

#[test]
fn between_two_tiles_a_unit_only_walks() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (x, y) in [(4, 0), (0, 4)] {
        for at in [NEAR, FAR] {
            let u = fighter(&mut ctx, SOLDIER, at);
            on_the_way(&mut ctx, u, 0x3030);
            u.set_offset_x(&mut ctx, x);
            u.set_offset_y(&mut ctx, y);
            step(&mut ctx);
            assert!(stepped(&ctx, u));
            assert_eq!((u.goal(&ctx), u.attack_phase(&ctx)), (0x3030, APPROACH));
        }
    }
}

/// Puts a rock face on the tile, which stops shots.
fn cliff(ctx: &mut Ctx, tile: u16) {
    ctx.wr16(TILE_IMAGES_PTR.get(ctx) + tile as u32 * 2, 0x1dd);
}

#[test]
fn a_cliff_in_the_line_makes_a_unit_come_closer() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    cliff(&mut ctx, NEXT);
    let u = fighter(&mut ctx, SOLDIER, NEAR);
    on_the_way(&mut ctx, u, NEAR);
    step(&mut ctx);
    assert!(stepped(&ctx, u), "on to the enemy");
    // Some shoot over it.
    for kind in 0..=0x19 {
        if kind == FLYER {
            continue;
        }
        let u = fighter(&mut ctx, kind, NEAR);
        u.set_facing(&mut ctx, if kind == 3 { 5 } else { EAST });
        u.set_byte_da(&mut ctx, 1);
        step(&mut ctx);
        let over = matches!(kind, 4 | 8 | 0xc | 0x16 | 0x17);
        assert_eq!(u.attack_phase(&ctx), if over { ATTACK } else { APPROACH }, "type {kind:#x}");
    }
}

#[test]
fn a_unit_backs_off_from_a_flyer_behind_a_cliff() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // (the flyer's tile, where the unit goes): away from it up to two tiles, else towards it.
    for (at, to) in
        [(HERE + 2, HERE - 1), (HERE - 0x200, HERE + 0x100), (HERE + 0x201, HERE + 0x201), (HERE + 3, HERE + 3)]
    {
        let u = fighter(&mut ctx, SOLDIER, at);
        unit(&ctx, ENEMY as u32).set_kind(&mut ctx, FLYER);
        for (dx, dy) in DIRECTIONS {
            cliff(&mut ctx, (HERE as i32 + dx + dy * 0x100) as u16);
        }
        // The order waits for its route where the tile stays the same.
        on_the_way(&mut ctx, u, to);
        step(&mut ctx);
        assert!(stepped(&ctx, u), "a flyer at {at:#x}");
        on_the_way(&mut ctx, u, 0x3030);
        SELECTED_UNIT.set(&mut ctx, SLOT);
        step(&mut ctx);
        assert_eq!(SELECTED_UNIT.get(&ctx), NONE, "a new destination");
    }
    // Any other unit there is approached.
    let u = fighter(&mut ctx, SOLDIER, HERE + 2);
    on_the_way(&mut ctx, u, HERE + 2);
    step(&mut ctx);
    assert!(stepped(&ctx, u));
}

#[test]
fn a_bomber_or_minelayer_out_of_bombs_gives_up_its_attack() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, bombs, goes) in
        [(FLYER, 0, false), (MINELAYER, 0, false), (FLYER, 2, true), (MINELAYER, 2, true), (SOLDIER, 0, true)]
    {
        // A flyer strikes what is under it.
        let u = fighter(&mut ctx, kind, if kind == FLYER { HERE } else { NEAR });
        u.set_byte_da(&mut ctx, bombs);
        u.set_frame(&mut ctx, 5);
        step(&mut ctx);
        assert_eq!(u.attack_phase(&ctx), ATTACK);
        let want = if goes { (1, ENEMY) } else { (2, NONE) };
        assert_eq!((u.state(&ctx), u.target(&ctx)), want, "type {kind:#x} with {bombs}");
        assert_eq!(u.frame(&ctx), if kind == FLYER { 5 } else { 0 });
    }
}

// The attack.

/// A [`fighter`] in the middle of its attack, one tick before the frame of the blow (2 of 6).
fn striking(ctx: &mut Ctx, kind: u8, at: u16) -> Unit {
    let u = fighter(ctx, kind, at);
    u.set_attack_phase(ctx, ATTACK);
    u.set_attack_frames(ctx, 6);
    u.set_attack_frame_delay(ctx, 3);
    u.set_fire_frame(ctx, 2);
    // Those that show no frames of an attack stand at the right one.
    let animated = matches!(kind, 0..=4 | 8 | 0xb | 0xe | 0xf | 0x12..=0x19);
    u.set_frame(ctx, if animated { 1 } else { 2 });
    u.set_frame_ticks(ctx, if animated { 2 } else { 0 });
    u.set_shot_kind(ctx, 5);
    set_damage(ctx, kind, SOLDIER, 20);
    u
}

#[test]
fn the_blow_falls_at_its_frame() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let u = striking(&mut ctx, SOLDIER, NEXT);
    u.set_ranged(&mut ctx, 0);
    u.set_frame(&mut ctx, 0);
    u.set_frame_ticks(&mut ctx, 0);
    let mut hits = vec![];
    let mut health = HEALTH;
    for tick in 1..=18 {
        step(&mut ctx);
        let now = unit(&ctx, ENEMY as u32).health(&ctx);
        if now != health {
            hits.push((tick, health - now));
            health = now;
        }
        assert_eq!(u.attack_phase(&ctx), if tick < 18 { ATTACK } else { APPROACH }, "tick {tick}");
    }
    assert_eq!(hits, [(6, 20)], "once, with frame 2");
    assert_eq!((u.frame(&ctx), u.reload_ticks(&ctx)), (0, 0));
}

#[test]
fn a_blow_hits_whoever_stands_in_front() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // The unit fights on foot: the tile it faces is struck, not the target's.
    for (kind, facing, at, hit) in [
        (SOLDIER, EAST, NEXT, true),
        (SOLDIER, 5, HERE - 0x100, true),
        (SOLDIER, 5, NEXT, false),
        (SOLDIER, EAST, NEAR, false),
        // Large ones strike where the target is.
        (3, 5, NEAR, true),
        (MINELAYER, 5, NEAR, true),
        (CAR, 5, NEAR, true),
        (0x19, 5, NEAR, true),
        (0x18, 5, NEAR, false),
    ] {
        let u = striking(&mut ctx, kind, at);
        u.set_ranged(&mut ctx, 0);
        u.set_facing(&mut ctx, facing);
        u.set_byte_da(&mut ctx, 1);
        step(&mut ctx);
        let taken = HEALTH - unit(&ctx, ENEMY as u32).health(&ctx);
        assert_eq!(taken, if hit { 20 } else { 0 }, "type {kind:#x} facing {facing} an enemy at {at:#x}");
    }
}

#[test]
fn a_flyer_drops_a_bomb_on_its_target() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let u = striking(&mut ctx, FLYER, HERE);
    u.set_ranged(&mut ctx, 0);
    u.set_byte_da(&mut ctx, 3);
    step(&mut ctx);
    assert_eq!(unit(&ctx, ENEMY as u32).health(&ctx), HEALTH - 20);
    let bomb = Shot { kind: 8, from: HERE, to: HERE, offset: (0, 0), hit: (1, SLOT, 0, 0) };
    assert_eq!(in_flight(&ctx)[0], bomb);
    assert_eq!(effects(&mut ctx), [(8, HERE), (0xe, HERE)], "and the blood of the enemy");
    assert_eq!(u.byte_da(&ctx), 2, "one bomb less");
}

#[test]
fn only_bombers_and_minelayers_count_their_bombs() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, before, after) in [(FLYER, 3, 2), (MINELAYER, 1, 0), (FLYER, 0, 0), (SOLDIER, 3, 3), (CAR, 3, 3)] {
        let u = striking(&mut ctx, kind, HERE);
        u.set_byte_da(&mut ctx, before);
        step(&mut ctx);
        assert_eq!(u.byte_da(&ctx), after, "type {kind:#x}");
    }
}

#[test]
fn the_shot_is_heard_where_the_player_sees_the_unit() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let u = striking(&mut ctx, SOLDIER, NEAR);
    u.set_sound_flag(&mut ctx, 1);
    step(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (Some((0x2300, 0x32)), 0));
    // What it says already goes on.
    let u = striking(&mut ctx, SOLDIER, NEAR);
    play(&mut ctx, u, 0x800);
    u.set_sound_flag(&mut ctx, 1);
    step(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (Some((0x800, 1)), 0));
    hide(&mut ctx, HERE);
    let u = striking(&mut ctx, SOLDIER, NEAR);
    u.set_sound_flag(&mut ctx, 1);
    step(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (None, 1));
}

#[test]
fn a_shot_leaves_from_the_muzzle() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, table) in OFFSET_TABLES {
        let u = striking(&mut ctx, kind, NEAR);
        if kind == TANK {
            // No frames of its own.
            u.set_frame_ticks(&mut ctx, 0);
        }
        // The muzzle by the facing (of 8), or by that of the turret (of 32).
        let turret = matches!(kind, TANK | CAR);
        let place = if turret { EAST_32 as u32 - 1 } else { 4 };
        ctx.wr16(table + place * 4, 100);
        ctx.wr16(table + place * 4 + 2, 200);
        step(&mut ctx);
        // The sprite's own corner comes off (`map::subtract_sprite_offset`).
        let offset = match kind {
            THIEF => (100 - 0x20, 200 - 0x10),
            8 => (100 - 0x20, 200 - 0x1e),
            TANK => (100 - 0x34, 200 - 0x30),
            CAR => (100 - 0x31, 200 - 0x42),
            0x12 => (100 - 0x24, 200 - 0x30),
            // This one's leaves from the corner of the tile.
            0x15 => (0, 0),
            0x16 => (100 - 0x36, 200 - 0x36),
            0x17 => (100 - 0x16, 200 - 0x10),
            0x18 => (100 - 0x20, 200 - 0x20),
            _ => panic!("type {kind:#x} has a table"),
        };
        let shot = Shot { kind: 5, from: HERE, to: NEAR, offset, hit: (1, SLOT, EAST, 0) };
        assert_eq!(shots(&mut ctx), [shot], "type {kind:#x}");
        ctx.wr32(table + place * 4, 0);
    }
    // The firekeeper's as well.
    striking(&mut ctx, FIREKEEPER, NEAR);
    step(&mut ctx);
    let shot = Shot { kind: 5, from: HERE, to: NEAR, offset: (0, 0), hit: (1, SLOT, EAST, 0) };
    assert_eq!(shots(&mut ctx), [shot]);
}

#[test]
fn a_shot_at_something_in_the_air_is_marked_so() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, mode, target, air) in [
        (FLYER, AT_UNIT, ENEMY, 1),
        (AGENT, AT_UNIT, ENEMY, 1),
        (CAR, AT_UNIT, ENEMY, 0),
        (0x12, AT_UNIT, ENEMY, 0),
        // The tile (or building) with the number of a flyer.
        (FLYER, AT_TILE, ENEMY, 0),
    ] {
        let u = striking(&mut ctx, FIREKEEPER, NEAR);
        unit(&ctx, ENEMY as u32).set_kind(&mut ctx, kind);
        u.set_target_mode(&mut ctx, mode);
        u.set_target(&mut ctx, target);
        step(&mut ctx);
        let seen: Vec<_> = shots(&mut ctx).iter().map(|s| (s.to, s.hit)).collect();
        let to = if mode == AT_UNIT { NEAR } else { ENEMY };
        assert_eq!(seen, [(to, (1, SLOT, EAST, air))], "type {kind:#x}, mode {mode}");
    }
}

#[test]
fn guns_hit_at_once() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // (type, the effects: kind, from, to and the direction they carry, does the target suffer)
    let gun_truck = vec![(5, HERE, NEAR, EAST_32), (0x1a, NEAR, NEAR, EAST_32)];
    for (kind, want, hits) in [
        (TRUCK, gun_truck, true),
        (3, vec![(0x1a, NEAR, NEAR, 6)], true),
        // This effect strikes later.
        (0x19, vec![(0x21, NEAR, NEAR, 6)], false),
    ] {
        let u = striking(&mut ctx, kind, NEAR);
        u.set_facing(&mut ctx, 6);
        step(&mut ctx);
        let e = unit(&ctx, ENEMY as u32);
        assert_eq!(e.health(&ctx), if hits { HEALTH - 20 } else { HEALTH }, "type {kind:#x}");
        let all = shots(&mut ctx);
        let seen: Vec<_> = all.iter().filter(|s| s.kind != 0xe).collect();
        assert!(seen.iter().all(|s| (s.offset, s.hit.0, s.hit.1, s.hit.3) == ((0, 0), 1, SLOT, 0)), "type {kind:#x}");
        let seen: Vec<_> = seen.iter().map(|s| (s.kind, s.from, s.to, s.hit.2)).collect();
        assert_eq!(seen, want, "type {kind:#x}");
    }
}

#[test]
fn a_priest_casts_its_spell_once() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    IniSection::at(3).set_mana(&mut ctx, 4);
    IniSection::at(3).set_duration(&mut ctx, 70);
    let u = striking(&mut ctx, PRIEST, NEAR);
    u.set_state(&mut ctx, 0x18);
    u.set_spell(&mut ctx, 3);
    u.set_byte_da(&mut ctx, 9);
    step(&mut ctx);
    let e = unit(&ctx, ENEMY as u32);
    assert_eq!((e.flags_dc(&ctx), e.countdown_ec(&ctx), e.health(&ctx)), (1 << 3, 70, HEALTH));
    assert_eq!((u.state(&ctx), u.byte_da(&ctx), u.frame(&ctx)), (2, 5, 0));
    assert_eq!(sound_of(&ctx, u), Some((0x2100, 0x32)), "the spell's sound, not that of a shot");
}

#[test]
fn a_unit_in_another_state_strikes_nobody() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for state in [0, 2, 7] {
        let u = striking(&mut ctx, SOLDIER, NEAR);
        u.set_state(&mut ctx, state);
        step(&mut ctx);
        assert_eq!((u.frame(&ctx), u.attack_phase(&ctx), u.state(&ctx)), (2, ATTACK, state));
        assert_eq!((shots(&mut ctx), sound_of(&ctx, u)), (vec![], None));
    }
}

#[test]
fn a_burst_repeats_the_end_of_the_attack() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // (type, the frame the next shot of the burst starts from)
    for (kind, frame) in [(3, 5), (TRUCK, 0), (SOLDIER, 0)] {
        let u = striking(&mut ctx, kind, NEAR);
        // The last tick of the last frame.
        u.set_frame(&mut ctx, 5);
        u.set_reload_ticks(&mut ctx, 7);
        u.set_counter(&mut ctx, 1);
        step(&mut ctx);
        assert_eq!((u.attack_phase(&ctx), u.counter(&ctx)), (ATTACK, 0), "type {kind:#x}");
        assert_eq!((u.frame(&ctx), u.reload_ticks(&ctx)), (frame, 7), "type {kind:#x}");
        u.set_frame(&mut ctx, 5);
        u.set_frame_ticks(&mut ctx, 2);
        step(&mut ctx);
        assert_eq!((u.attack_phase(&ctx), u.reload_ticks(&ctx), u.frame(&ctx)), (APPROACH, 0, 0), "type {kind:#x}");
    }
}

// The wait.

#[test]
fn after_the_wait_a_unit_attacks_again_if_it_can() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (at, facing, phase) in [(NEAR, EAST, ATTACK), (NEAR, 7, APPROACH), (FAR, EAST, APPROACH)] {
        let u = fighter(&mut ctx, SOLDIER, at);
        u.set_attack_phase(&mut ctx, WAIT);
        u.set_facing(&mut ctx, facing);
        u.set_counter(&mut ctx, 3);
        u.set_frame(&mut ctx, 4);
        u.set_frame_ticks(&mut ctx, 1);
        for left in [2, 1] {
            step(&mut ctx);
            assert_eq!((u.attack_phase(&ctx), u.counter(&ctx)), (WAIT, left));
            assert_eq!((u.frame(&ctx), u.frame_ticks(&ctx)), (4, 1));
        }
        step(&mut ctx);
        assert_eq!((u.attack_phase(&ctx), u.counter(&ctx)), (phase, 0), "{at:#x}, facing {facing}");
        assert_eq!((u.frame(&ctx), u.frame_ticks(&ctx)), (0, 0));
        assert_eq!((u.state(&ctx), u.target(&ctx)), (1, ENEMY));
    }
}

#[test]
fn a_wait_of_none_lasts_256_ticks() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let u = fighter(&mut ctx, SOLDIER, NEAR);
    u.set_attack_phase(&mut ctx, WAIT);
    u.set_counter(&mut ctx, 0);
    let ticks = (1..).find(|_| {
        step(&mut ctx);
        u.attack_phase(&ctx) != WAIT
    });
    assert_eq!(ticks, Some(256));
}

#[test]
fn the_wait_of_a_flyer_keeps_its_rotor_turning() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let u = fighter(&mut ctx, FLYER, FAR);
    u.set_attack_phase(&mut ctx, WAIT);
    u.set_counter(&mut ctx, 5);
    u.set_byte_da(&mut ctx, 1);
    u.set_frames(&mut ctx, 8);
    u.set_frame_delay(&mut ctx, 2);
    u.set_frame(&mut ctx, 6);
    let mut frames = vec![];
    for _ in 0..5 {
        step(&mut ctx);
        frames.push((u.frame(&ctx), u.frame_ticks(&ctx)));
    }
    assert_eq!(frames, [(6, 1), (7, 0), (7, 1), (0, 0), (0, 1)]);
    assert_eq!((u.attack_phase(&ctx), u.state(&ctx)), (ATTACK, 1), "with a bomb left it needs no reach");
}

#[test]
fn an_agent_changes_its_mood_while_it_waits() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, frame) in [(AGENT, 5), (SOLDIER, 4)] {
        let u = fighter(&mut ctx, kind, NEAR);
        u.set_attack_phase(&mut ctx, WAIT);
        u.set_counter(&mut ctx, 9);
        // In its raised mood it shows the next frame each tick.
        u.set_byte_ae(&mut ctx, 1);
        u.set_frame(&mut ctx, 4);
        step(&mut ctx);
        assert_eq!((u.frame(&ctx), u.counter(&ctx)), (frame, 8), "type {kind:#x}");
    }
}

#[test]
fn without_bombs_the_wait_ends_the_attack() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for kind in [FLYER, MINELAYER] {
        for (bombs, want) in [(0, (2, NONE)), (1, (1, ENEMY))] {
            // Out of reach, which does not matter to them.
            let u = fighter(&mut ctx, kind, FAR);
            u.set_attack_phase(&mut ctx, WAIT);
            u.set_counter(&mut ctx, 1);
            u.set_byte_da(&mut ctx, bombs);
            u.set_frames(&mut ctx, 8);
            step(&mut ctx);
            assert_eq!(u.attack_phase(&ctx), ATTACK, "type {kind:#x} with {bombs}");
            assert_eq!((u.state(&ctx), u.target(&ctx)), want, "type {kind:#x} with {bombs}");
        }
    }
}

// The end.

#[test]
fn a_unit_done_with_its_attack_is_idle() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (state, after, selected) in [(1, 7, NONE), (0x18, 7, NONE), (0, 0, SLOT), (4, 4, SLOT)] {
        let u = fighter(&mut ctx, SOLDIER, NEAR);
        u.set_state(&mut ctx, state);
        u.set_attack_phase(&mut ctx, DONE);
        u.set_frame(&mut ctx, 4);
        u.set_frame_ticks(&mut ctx, 1);
        step(&mut ctx);
        assert_eq!((u.state(&ctx), SELECTED_UNIT.get(&ctx)), (after, selected));
        assert_eq!((u.target(&ctx), u.frame(&ctx), u.frame_ticks(&ctx)), (NONE, 0, 0));
    }
}

#[test]
fn no_other_phase_does_anything() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let u = fighter(&mut ctx, SOLDIER, NEAR);
    u.set_attack_phase(&mut ctx, 4);
    let record = |ctx: &Ctx| {
        let mut bytes = [0; Unit::STRIDE as usize];
        ctx.rd_bytes(u.address(), &mut bytes);
        bytes
    };
    let before = record(&ctx);
    step(&mut ctx);
    assert_eq!(record(&ctx), before);
}
