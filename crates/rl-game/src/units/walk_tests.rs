use super::footprint::occupy;
use super::request::ROUTE_TARGET;
use super::route::{ROUTE_DONE, ROUTE_RESULT};
use super::test_world::*;
use super::walk::*;
use crate::groups::List;
use crate::layout::ai::Squad;
use crate::layout::buildings::{Building, TYPE_8_LIMIT};
use crate::layout::map::{FOG_COUNTS, FOG_MAPS, MAP_WIDTH, TILE_FLAGS_PTR, TILE_OCCUPANT_PTR};
use crate::layout::players::clan_entry;
use crate::layout::sprites::{CLAN_TYPE_BYTES, TINT_COLOURS};
use crate::layout::units::{SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, Unit, UnitList, UnitStats, unit};
use crate::minimap::BUF_LAYER_B;
use crate::port::{Ctx, Mem};

const SLOT: u16 = 1;
const MATE: u16 = 2;
const THIRD: u16 = 3;
const HERE: u16 = 0x1010;
const NEXT: u16 = 0x1011;
const FAR: u16 = 0x3030;
const HOUSE: u16 = 3;

const SOLDIER: u8 = 0;
/// A vehicle, one that crushes walkers, and one that may drive over them but does not crush.
const TRUCK: u8 = 0xb;
const TANK: u8 = 0xc;
const HARVESTER: u8 = 0xd;
const FLYER: u8 = 0x10;
const AGENT: u8 = 0x11;

/// The volume of a sound at [`HERE`] with the view at the top left, for a unit on no list.
const LOUDNESS: u32 = 0x32;

/// A selected unit at `tile` with its place marked on the map.
fn unit_at(ctx: &mut Ctx, slot: u16, owner: u8, kind: u8, tile: u16) -> Unit {
    let u = put(ctx, slot, owner, kind, tile);
    occupy(ctx, slot as u32, tile as u32, 0, 0, 0, 0, 0);
    u
}

fn walker(ctx: &mut Ctx, kind: u8) -> Unit {
    let u = unit_at(ctx, SLOT, HUMAN, kind, HERE);
    u.set_health(ctx, 50);
    SELECTED_UNIT.set(ctx, SLOT);
    u
}

/// Takes everything off the map.
fn clear_map(ctx: &mut Ctx) {
    for t in 0..0x4000 {
        crate::map::tiles::tile_flags_clear(ctx, t, 3);
        ctx.wr16(TILE_OCCUPANT_PTR.get(ctx) + t * 2, 0);
    }
}

/// The tile one step from `tile` in the direction of `facing` (odd).
fn neighbour(tile: u16, facing: u8) -> u16 {
    let (dx, dy) = DIRECTIONS[facing as usize / 2];
    (tile as i32 + dx + dy * 0x100) as u16
}

/// The fog map and the watcher counts of `clan`, one that sees nothing, around [`HERE`] but for
/// the tiles a unit may stand on. There are planes for four clans, so what would be those of
/// clan 4 are the first clan's counts and the flags of the tiles.
fn would_be_planes(ctx: &Ctx, clan: u8) -> Vec<u8> {
    let maps = [FOG_MAPS.get(ctx, clan as u32), FOG_COUNTS.get(ctx, clan as u32)];
    let tiles = (0x0c..0x15).flat_map(|y| (0x0c..0x16).map(move |x| y << 8 | x));
    let tiles: Vec<u32> = tiles.filter(|&t| t != HERE as u32 && t != NEXT as u32).collect();
    maps.iter().flat_map(|m| tiles.iter().map(move |t| ctx.rd8(m + t))).collect()
}

/// Gives `clan`, one that sees nothing, planes where a use of them shows: every other tile is
/// clear with one watcher (taking that one off brings the fog back), the ones between are under
/// the fog with none (a new one lifts it).
fn spare_planes(ctx: &mut Ctx, clan: u8) {
    const PLANES: u32 = 0x6c_0000;
    if clan != 4 {
        FOG_MAPS.set(ctx, clan as u32, PLANES);
        FOG_COUNTS.set(ctx, clan as u32, PLANES + 0x1_0000);
    }
    let (fog, counts) = (FOG_MAPS.get(ctx, clan as u32), FOG_COUNTS.get(ctx, clan as u32));
    for t in 0..0x4000 {
        let watched = t & 1 == 0;
        ctx.wr8(fog + t, if watched { 0 } else { 0x1f });
        ctx.wr8(counts + t, watched as u8);
    }
}

/// The colour of the unit layer of the mini-map at `tile`.
fn dot(ctx: &Ctx, tile: u16) -> u8 {
    ctx.rd8(ctx.rd32(BUF_LAYER_B) + (tile as u32 >> 8) * 64 + (tile as u32 & 0xff))
}

fn flags(ctx: &Ctx, tile: u16) -> u8 {
    ctx.rd8(TILE_FLAGS_PTR.get(ctx) + tile as u32)
}

// The death of a unit.

#[test]
fn a_killed_walker_cries_out_and_leaves_its_tiles_to_others() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = walker(&mut ctx, SOLDIER);
    u.set_next_tile(&mut ctx, NEXT);
    occupy(&mut ctx, SLOT as u32, NEXT as u32, 0, 0, 0, 0, 0);
    u.set_frame(&mut ctx, 5);
    // On the player's list, which makes it twice as loud.
    u.set_list_flag(&mut ctx, 1);
    let list = UnitList::at(HUMAN as u32);
    list.set_len(&mut ctx, 1);
    ctx.wr16(list.addr + 2, SLOT);
    play(&mut ctx, u, 0x800);
    u.set_sound_flag(&mut ctx, 1);
    kill(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.frame(&ctx), u.word_c2(&ctx)), (4, 0, 0));
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (Some((0x500, 2 * LOUDNESS)), 0));
    assert_eq!((occupant(&ctx, HERE), occupant(&ctx, NEXT)), (None, None));
    assert_eq!((flags(&ctx, HERE), flags(&ctx, NEXT)), (0, 0));
    assert_eq!((SELECTED_UNIT.get(&ctx), u.list_flag(&ctx), list.len(&ctx)), (NONE, 0, 0));
    assert_eq!((u.on_map(&ctx), effects(&mut ctx)), (1, vec![]), "its last frames are still to come");
}

#[test]
fn a_death_out_of_sight_is_silent() {
    let mut b = world();
    let mut ctx = b.ctx();
    hide(&mut ctx, HERE);
    let u = walker(&mut ctx, SOLDIER);
    play(&mut ctx, u, 0x800);
    kill(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), sound_of(&ctx, u)), (4, None));
}

#[test]
fn only_vehicles_explode() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, explodes) in [(SOLDIER, false), (0xa, false), (TRUCK, true), (0xf, true), (AGENT, true), (0x12, false)] {
        for (even, code) in [(true, 0x12), (false, 0x13)] {
            walker(&mut ctx, kind);
            next_random(&mut ctx, |r| (r & 1 == 0) == even);
            kill(&mut ctx, SLOT);
            let want = if explodes { vec![(code, HERE, (-0x20, -0x20))] } else { vec![] };
            assert_eq!(effects_at(&mut ctx), want, "type {kind:#x}");
        }
    }
    // A flyer falls from its height.
    let u = walker(&mut ctx, FLYER);
    u.set_mode(&mut ctx, 0x32);
    kill(&mut ctx, SLOT);
    assert_eq!(effects_at(&mut ctx), [(0x22, HERE, (0, -0x32))]);
}

#[test]
fn passengers_get_out_of_a_dying_vehicle() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = walker(&mut ctx, TRUCK);
    for (slot, health) in [(MATE, 20), (THIRD, 21)] {
        let p = put(&mut ctx, slot, HUMAN, SOLDIER, HERE);
        p.set_state(&mut ctx, 0xe);
        p.set_on_map(&mut ctx, 0);
        p.set_health(&mut ctx, health);
        crate::groups::add_inline(&mut ctx, List::from_address(u.load_len_addr()), 1, slot);
    }
    kill(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.load_len(&ctx)), (4, 0));
    for (slot, health) in [(MATE, 10), (THIRD, 11)] {
        let p = unit(&ctx, slot as u32);
        assert_eq!((p.on_map(&ctx), p.health(&ctx)), (1, health), "half their health is gone");
        assert_ne!(p.tile(&ctx), HERE);
        assert_eq!(occupant(&ctx, p.tile(&ctx)), Some(slot));
    }
}

#[test]
fn a_dead_ai_unit_leaves_its_squad() {
    let mut b = world();
    let mut ctx = b.ctx();
    for flags in [0, 4] {
        let u = walker(&mut ctx, SOLDIER);
        u.set_owner(&mut ctx, AI);
        u.set_flags_dc(&mut ctx, flags);
        u.set_squad(&mut ctx, 0);
        u.set_squad_next(&mut ctx, NONE);
        let sq = Squad::at(0);
        sq.set_first_unit(&mut ctx, SLOT);
        sq.set_units(&mut ctx, 1);
        // No zone.
        sq.set_dc(&mut ctx, -1);
        kill(&mut ctx, SLOT);
        let told = flags == 0;
        assert_eq!((sq.units(&ctx), sq.first_unit(&ctx)), if told { (0, NONE) } else { (1, SLOT) });
    }
}

#[test]
fn a_timed_unit_vanishes_in_a_flash() {
    let mut b = world();
    let mut ctx = b.ctx();
    ctx.wr8(TINT_COLOURS + HUMAN as u32, 0x21);
    // (on the map, owner, a flash, the player's watch ends)
    for (on_map, owner, flash, unwatched) in
        [(1, HUMAN, true, true), (0, HUMAN, false, false), (1, NOBODY, true, false), (1, 4, true, false)]
    {
        let u = walker(&mut ctx, SOLDIER);
        u.set_owner(&mut ctx, owner);
        u.set_flags_dc(&mut ctx, 4);
        u.set_on_map(&mut ctx, on_map);
        u.set_range(&mut ctx, 3);
        u.set_sight_bonus(&mut ctx, 1);
        play(&mut ctx, u, 0x800);
        let counts = FOG_COUNTS.get(&ctx, HUMAN as u32);
        for t in 0..0x1_0000 {
            ctx.wr8(counts + t, 1);
        }
        crate::minimap::paint_tile(&mut ctx, HUMAN, 4, HERE);
        assert_eq!(dot(&ctx, HERE), 0x21);
        let sees = owner == HUMAN;
        if !sees {
            spare_planes(&mut ctx, owner);
        }
        let before = would_be_planes(&ctx, owner);
        kill(&mut ctx, SLOT);
        assert_eq!((u.state(&ctx), sound_of(&ctx, u), occupant(&ctx, HERE)), (0, None, None));
        assert_eq!(effects(&mut ctx), if flash { vec![(0x1f, HERE)] } else { vec![] }, "clan {owner}");
        assert_eq!(dot(&ctx, HERE), if flash { 0 } else { 0x21 });
        if sees {
            let seen = [HERE, HERE + 4, HERE + 5].map(|t| watchers(&ctx, HUMAN, t));
            assert_eq!(seen, if unwatched { [0, 0, 1] } else { [1, 1, 1] });
        }
        assert_eq!(would_be_planes(&ctx, owner) != before, unwatched, "clan {owner}");
    }
}

#[test]
fn the_dead_do_not_die_again() {
    let mut b = world();
    let mut ctx = b.ctx();
    for state in [0, 4] {
        let u = walker(&mut ctx, TRUCK);
        u.set_state(&mut ctx, state);
        u.set_frame(&mut ctx, 3);
        kill(&mut ctx, SLOT);
        assert_eq!((u.state(&ctx), u.frame(&ctx), occupant(&ctx, HERE)), (state, 3, Some(SLOT)));
        assert_eq!(effects(&mut ctx), []);
    }
    // A timed one still leaves the map; the state stays.
    let mut b = world();
    let mut ctx = b.ctx();
    let u = walker(&mut ctx, SOLDIER);
    u.set_state(&mut ctx, 4);
    u.set_flags_dc(&mut ctx, 4);
    kill(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), occupant(&ctx, HERE), effects(&mut ctx)), (4, None, vec![(0x1f, HERE)]));
}

// The way from one tile to the next.

#[test]
fn a_step_moves_the_offsets_along_the_facing() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (i, (dx, dy)) in DIRECTIONS.into_iter().enumerate() {
        let u = walker(&mut ctx, SOLDIER);
        u.set_facing_want(&mut ctx, 2 * i as u8 + 1);
        u.set_speed(&mut ctx, 5);
        advance_step(&mut ctx, SLOT, 2);
        advance_step(&mut ctx, SLOT, 0);
        let offsets = (u.offset_x(&ctx) as i8 as i32, u.offset_y(&ctx) as i8 as i32);
        assert_eq!((offsets, u.progress(&ctx)), ((8 * dx, 8 * dy), 8), "facing {}", 2 * i + 1);
    }
    let u = walker(&mut ctx, SOLDIER);
    u.set_facing_want(&mut ctx, 2);
    u.set_speed(&mut ctx, 5);
    advance_step(&mut ctx, SLOT, 0);
    assert_eq!((u.offset_x(&ctx), u.offset_y(&ctx), u.progress(&ctx)), (0, 0, 5));
}

/// The unit is `progress` parts of 32 on its way to the tile on the right, at 3 a tick, and has
/// its place on both tiles. Its order waits for a route (step 4), so it starts no other step.
fn stepping(ctx: &mut Ctx, kind: u8, progress: u8) -> Unit {
    let u = walker(ctx, kind);
    u.set_next_tile(ctx, NEXT);
    occupy(ctx, SLOT as u32, NEXT as u32, 0, 0, 0, 0, 0);
    u.set_goal(ctx, FAR);
    u.set_facing_want(ctx, 9);
    u.set_facing(ctx, 9);
    u.set_progress(ctx, progress);
    u.set_offset_x(ctx, progress);
    u.set_speed(ctx, 3);
    u.set_order_state(ctx, 4);
    u
}

#[test]
fn a_unit_arrives_after_32_parts_of_the_way() {
    let mut b = world();
    let mut ctx = b.ctx();
    ctx.wr8(TINT_COLOURS + HUMAN as u32, 0x21);
    let u = stepping(&mut ctx, SOLDIER, 0x1c);
    set_path(&mut ctx, SLOT, &[0x1013, 0x1012, NEXT]);
    crate::minimap::paint_tile(&mut ctx, HUMAN, 4, HERE);
    advance_step(&mut ctx, SLOT, 0);
    assert_eq!((u.tile(&ctx), u.progress(&ctx), u.offset_x(&ctx)), (HERE, 0x1f, 0x1f));
    assert_eq!(path(&ctx, SLOT).len(), 3);
    u.set_offset_y(&mut ctx, 7);
    // One part is enough.
    u.set_speed(&mut ctx, 1);
    advance_step(&mut ctx, SLOT, 0);
    assert_eq!((u.tile(&ctx), u.progress(&ctx)), (NEXT, 0));
    assert_eq!((u.offset_x(&ctx), u.offset_y(&ctx)), (0, 0));
    assert_eq!((occupant(&ctx, HERE), occupant(&ctx, NEXT)), (None, Some(SLOT)));
    assert_eq!((dot(&ctx, HERE), dot(&ctx, NEXT)), (0, 0x21));
    assert_eq!(path(&ctx, SLOT), [0x1013, 0x1012]);
    assert_eq!(u.hunger(&ctx), 2, "each tick makes it hungrier");
}

#[test]
fn an_arriving_unit_takes_its_sight_along() {
    let mut b = world();
    let mut ctx = b.ctx();
    cover_with_fog(&mut ctx, HUMAN);
    let u = stepping(&mut ctx, SOLDIER, 0x1f);
    u.set_range(&mut ctx, 3);
    u.set_sight_bonus(&mut ctx, 1);
    crate::map::scan::watch_disc(&mut ctx, HERE, 4, HUMAN);
    advance_step(&mut ctx, SLOT, 0);
    let seen = [HERE - 5, HERE - 4, HERE - 3, NEXT, NEXT + 4, NEXT + 5].map(|t| watchers(&ctx, HUMAN, t));
    assert_eq!(seen, [0, 0, 1, 1, 1, 0]);
    // The ground is uncovered two tiles further than the unit sees, and one for the soft edge.
    assert_eq!(revealed_to(&ctx, HUMAN, NEXT), 4 + 2 + 2);
}

#[test]
fn units_of_nobody_uncover_nothing() {
    let mut b = world();
    let mut ctx = b.ctx();
    for clan in [NOBODY, 4] {
        let u = stepping(&mut ctx, SOLDIER, 0x1f);
        u.set_owner(&mut ctx, clan);
        u.set_range(&mut ctx, 3);
        spare_planes(&mut ctx, clan);
        let before = would_be_planes(&ctx, clan);
        advance_step(&mut ctx, SLOT, 0);
        assert_eq!(u.tile(&ctx), NEXT);
        assert!(would_be_planes(&ctx, clan) == before, "clan {clan}");
    }
}

#[test]
fn a_mine_of_another_clan_goes_off_under_a_unit() {
    const DAMAGE: u32 = 0x6e_0000;
    let mut b = world();
    let mut ctx = b.ctx();
    CLAN_TYPE_BYTES.set(&mut ctx, DAMAGE);
    ctx.wr32(DAMAGE + 0x1a * 4, DAMAGE + 0x100);
    for kind in 0..26 {
        ctx.wr8(DAMAGE + 0x100 + kind, 5);
    }
    for (kind, layer, goes_off) in [
        (SOLDIER, OTHER, true),
        (TRUCK, OTHER, true),
        (0x12, OTHER, true),
        (SOLDIER, HUMAN, false),
        (FLYER, OTHER, false),
        (AGENT, OTHER, false),
    ] {
        for (even, code) in [(true, 6), (false, 7)] {
            set_class(&mut ctx, NEXT, 0x46, layer);
            let u = stepping(&mut ctx, kind, 0x1f);
            // The strike draws too when it hits a vehicle, before the draw for the effect.
            let draws = if kind == TRUCK { 2 } else { 1 };
            let seed = (1u32..)
                .find(|&s| {
                    let mut s = s;
                    let r = (0..draws).map(|_| crate::rng::step(&mut s)).last().unwrap();
                    (r & 1 == 0) == even
                })
                .unwrap();
            ctx.state_mut().rng.seed = seed;
            advance_step(&mut ctx, SLOT, 0);
            assert_eq!(u.tile(&ctx), NEXT);
            let blast = effects(&mut ctx).contains(&(code, NEXT));
            assert_eq!((blast, u.health(&ctx)), (goes_off, if goes_off { 45 } else { 50 }), "type {kind:#x}");
            assert_eq!(class(&ctx, NEXT), if goes_off { (0, 0) } else { (0x46, layer) });
        }
    }
    // Any other marker stays.
    set_class(&mut ctx, NEXT, 0x45, OTHER);
    stepping(&mut ctx, SOLDIER, 0x1f);
    advance_step(&mut ctx, SLOT, 0);
    assert_eq!((class(&ctx, NEXT), effects(&mut ctx)), ((0x45, OTHER), vec![]));
}

#[test]
fn only_walkers_that_live_get_hungry_on_the_way() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, state, hunger) in
        [(SOLDIER, 2, 1), (0xa, 2, 1), (0x19, 2, 1), (TRUCK, 2, 0), (0x12, 2, 0), (0x18, 2, 0), (SOLDIER, 4, 0)]
    {
        let u = stepping(&mut ctx, kind, 1);
        u.set_state(&mut ctx, state);
        advance_step(&mut ctx, SLOT, 0);
        assert_eq!(u.hunger(&ctx), hunger, "type {kind:#x} state {state}");
    }
}

// Starting a step.

#[test]
fn a_unit_with_a_path_takes_its_next_tile() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (i, facing) in (1..16).step_by(2).enumerate() {
        let to = neighbour(HERE, facing);
        let u = walker(&mut ctx, SOLDIER);
        u.set_order_state(&mut ctx, 5);
        set_path(&mut ctx, SLOT, &[FAR, to]);
        start_block_step(&mut ctx, SLOT);
        assert_eq!((u.tile(&ctx), u.next_tile(&ctx), u.facing_want(&ctx)), (HERE, to, facing), "step {i}");
        assert_eq!((occupant(&ctx, HERE), occupant(&ctx, to)), (Some(SLOT), Some(SLOT)));
        assert_eq!((u.order_state(&ctx), path(&ctx, SLOT)), (5, vec![FAR, to]));
        super::footprint::vacate(&mut ctx, SLOT as u32, to as u32, 0, 0, 0, 0, 0);
    }
}

#[test]
fn a_unit_at_the_end_of_its_path_or_blocked_asks_for_its_goal_again() {
    let mut b = world();
    let mut ctx = b.ctx();
    for blocked in [false, true] {
        let u = walker(&mut ctx, SOLDIER);
        u.set_order_state(&mut ctx, 5);
        u.set_counter(&mut ctx, 9);
        if blocked {
            block(&mut ctx, NEXT);
            set_path(&mut ctx, SLOT, &[NEXT]);
        } else {
            set_path(&mut ctx, SLOT, &[]);
        }
        start_block_step(&mut ctx, SLOT);
        assert_eq!((u.order_state(&ctx), u.counter(&ctx)), (0, 0));
        assert_eq!((u.next_tile(&ctx), u.facing_want(&ctx), occupant(&ctx, NEXT)), (HERE, 0, None));
    }
}

#[test]
fn a_new_step_gives_up_the_tile_the_unit_was_heading_for() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = walker(&mut ctx, SOLDIER);
    u.set_next_tile(&mut ctx, 0x0f10);
    occupy(&mut ctx, SLOT as u32, 0x0f10, 0, 0, 0, 0, 0);
    set_path(&mut ctx, SLOT, &[NEXT]);
    start_block_step(&mut ctx, SLOT);
    assert_eq!((occupant(&ctx, 0x0f10), occupant(&ctx, HERE), occupant(&ctx, NEXT)), (None, Some(SLOT), Some(SLOT)));
}

#[test]
fn a_unit_in_the_air_minds_only_the_air() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (mode, ground, air, moves) in
        [(0, true, false, false), (0, false, true, true), (0x32, true, false, true), (0x32, false, true, false)]
    {
        clear_map(&mut ctx);
        let u = put(&mut ctx, SLOT, HUMAN, FLYER, HERE);
        u.set_mode(&mut ctx, mode);
        let bits = ground as u8 | (air as u8) << 1;
        crate::map::tiles::tile_flags_set(&mut ctx, NEXT, bits);
        set_path(&mut ctx, SLOT, &[NEXT]);
        start_block_step(&mut ctx, SLOT);
        let to = if moves { NEXT } else { HERE };
        assert_eq!(u.next_tile(&ctx), to, "mode {mode:#x}, ground {ground}, air {air}");
    }
}

#[test]
fn tanks_crush_the_walkers_of_other_clans() {
    let mut b = world();
    let mut ctx = b.ctx();
    // (the vehicle, who stands there, whether it drives on, whether they die)
    for (kind, clan, victim, moves, dies) in [
        (TANK, OTHER, SOLDIER, true, true),
        (0xf, OTHER, SOLDIER, true, true),
        // The original lets these two drive on as well, over units that stay alive.
        (HARVESTER, OTHER, SOLDIER, true, false),
        (0xe, OTHER, SOLDIER, true, false),
        (TRUCK, OTHER, SOLDIER, false, false),
        (SOLDIER, OTHER, SOLDIER, false, false),
        (TANK, HUMAN, SOLDIER, false, false),
        (TANK, OTHER, 0x14, false, false),
    ] {
        clear_map(&mut ctx);
        let u = walker(&mut ctx, kind);
        // The two tiles that are new to a large vehicle one step to the right.
        let mates = [(MATE, NEXT), (THIRD, NEXT - 0x100)].map(|(s, t)| unit_at(&mut ctx, s, clan, victim, t));
        set_path(&mut ctx, SLOT, &[NEXT]);
        start_block_step(&mut ctx, SLOT);
        let what = format!("type {kind:#x} against type {victim:#x} of clan {clan}");
        assert_eq!(u.next_tile(&ctx), if moves { NEXT } else { HERE }, "{what}");
        let states = mates.map(|m| m.state(&ctx));
        assert_eq!(states, if dies { [4, 4] } else { [7, 7] }, "{what}");
    }
}

/// Starts a step of the unit at [`HERE`] towards `goal` with the tiles in the `blocked`
/// directions taken, and returns the tile it heads for.
fn goal_step(ctx: &mut Ctx, goal: u16, blocked: &[u8]) -> (Unit, u16) {
    for facing in (1..16).step_by(2) {
        let t = neighbour(HERE, facing) as u32;
        crate::map::tiles::tile_flags_clear(ctx, t, 1);
        ctx.wr16(TILE_OCCUPANT_PTR.get(ctx) + t * 2, 0);
    }
    let u = walker(ctx, SOLDIER);
    u.set_goal(ctx, goal);
    u.set_counter(ctx, 9);
    for &facing in blocked {
        block(ctx, neighbour(HERE, facing));
    }
    start_goal_step(ctx, SLOT);
    (u, u.next_tile(ctx))
}

#[test]
fn a_blocked_step_to_the_goal_tries_the_direction_before() {
    let mut b = world();
    let mut ctx = b.ctx();
    for facing in (1..16u8).step_by(2) {
        let (dx, dy) = DIRECTIONS[facing as usize / 2];
        let goal = (HERE as i32 + 5 * dx + 5 * dy * 0x100) as u16;
        let before = (facing + 14) % 16;
        let after = (facing + 2) % 16;
        let (u, to) = goal_step(&mut ctx, goal, &[]);
        assert_eq!((to, u.facing_want(&ctx), u.counter(&ctx)), (neighbour(HERE, facing), facing, 0));
        assert_eq!((occupant(&ctx, HERE), occupant(&ctx, to)), (Some(SLOT), Some(SLOT)));
        let (u, to) = goal_step(&mut ctx, goal, &[facing]);
        assert_eq!((to, u.facing_want(&ctx)), (neighbour(HERE, before), before));
        // The original's third try is meant for the other side but turns back to the first
        // direction, so the free tile there is never taken: the unit asks for a route.
        let (u, to) = goal_step(&mut ctx, goal, &[facing, before]);
        assert!(!is_blocked(&ctx, neighbour(HERE, after)));
        assert_eq!((to, u.order_state(&ctx), u.counter(&ctx)), (HERE, 3, 0));
        assert_eq!((u.goal(&ctx), SELECTED_UNIT.get(&ctx)), (goal, SLOT));
    }
}

#[test]
fn a_blocked_goal_next_to_the_unit_is_given_up() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, to) = goal_step(&mut ctx, NEXT, &[9]);
    assert_eq!((to, u.goal(&ctx), u.order_state(&ctx)), (HERE, HERE, 0));
    assert_eq!((SELECTED_UNIT.get(&ctx), occupant(&ctx, 0x0f11)), (NONE, None));
}

#[test]
fn a_goal_step_skips_directions_off_the_map() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_at(&mut ctx, SLOT, HUMAN, SOLDIER, 0x0010);
    u.set_goal(&mut ctx, 0x0015);
    block(&mut ctx, 0x0011);
    start_goal_step(&mut ctx, SLOT);
    assert_eq!((u.next_tile(&ctx), u.order_state(&ctx)), (0x0010, 3));
}

// One tick of the movement.

#[test]
fn a_step_starts_only_from_the_middle_of_a_tile() {
    let mut b = world();
    let mut ctx = b.ctx();
    // (order step, offsets, the tile it heads for: the goal is to the right, the path goes down)
    for (order, x, y, to) in [
        (0, 0, 0, NEXT),
        (5, 0, 0, 0x1110),
        (4, 0, 0, HERE),
        (0, 1, 0, HERE),
        (0, 0, 1, HERE),
        (5, 1, 0, HERE),
        (5, 0, 1, HERE),
    ] {
        let u = walker(&mut ctx, SOLDIER);
        u.set_goal(&mut ctx, 0x1015);
        set_path(&mut ctx, SLOT, &[0x1110]);
        u.set_order_state(&mut ctx, order);
        u.set_offset_x(&mut ctx, x);
        u.set_offset_y(&mut ctx, y);
        move_tick(&mut ctx, SLOT);
        assert_eq!(u.next_tile(&ctx), to, "order step {order}, offsets {x} and {y}");
        if to != HERE {
            super::footprint::vacate(&mut ctx, SLOT as u32, to as u32, 0, 0, 0, 0, 0);
        }
    }
}

#[test]
fn a_standing_unit_does_not_move_a_limb() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = walker(&mut ctx, TRUCK);
    u.set_order_state(&mut ctx, 4);
    u.set_frame_delay(&mut ctx, 3);
    u.set_speed(&mut ctx, 3);
    u.set_turn_delay(&mut ctx, 1);
    u.set_facing(&mut ctx, 5);
    u.set_facing_want(&mut ctx, 6);
    move_tick(&mut ctx, SLOT);
    assert_eq!((u.frame_ticks(&ctx), u.facing(&ctx), u.progress(&ctx), sound_of(&ctx, u)), (0, 5, 0, None));
}

#[test]
fn walking_steps_through_the_frames() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, animated) in [(SOLDIER, true), (0xf, true), (0x12, true), (0x19, true), (FLYER, false), (0x1a, false)] {
        let u = stepping(&mut ctx, kind, 0);
        u.set_frame_delay(&mut ctx, 2);
        u.set_frames(&mut ctx, 3);
        u.set_frame(&mut ctx, 1);
        let mut seen = vec![];
        for _ in 0..4 {
            move_tick(&mut ctx, SLOT);
            seen.push((u.frame(&ctx), u.frame_ticks(&ctx)));
        }
        let want = if animated { [(1, 1), (2, 0), (2, 1), (0, 0)] } else { [(1, 0); 4] };
        assert_eq!(seen, want, "type {kind:#x}");
        assert_eq!(u.progress(&ctx), 12);
    }
    // An agent drifts its mood instead (in the raised one its frame counts up).
    let u = stepping(&mut ctx, AGENT, 0);
    u.set_byte_ae(&mut ctx, 1);
    u.set_frame(&mut ctx, 9);
    move_tick(&mut ctx, SLOT);
    assert_eq!((u.frame(&ctx), u.frame_ticks(&ctx)), (10, 0));
}

#[test]
fn a_unit_walks_only_when_it_faces_about_the_right_way() {
    let mut b = world();
    let mut ctx = b.ctx();
    for want in 1..=16u8 {
        for facing in 1..=16u8 {
            let u = stepping(&mut ctx, SOLDIER, 0);
            u.set_facing_want(&mut ctx, want);
            u.set_facing(&mut ctx, facing);
            // It never gets to turn in this one tick.
            u.set_turn_delay(&mut ctx, 5);
            move_tick(&mut ctx, SLOT);
            let apart = (want as i32 - facing as i32).rem_euclid(16);
            let apart = apart.min(16 - apart);
            assert_eq!(u.progress(&ctx), if apart <= 2 { 3 } else { 0 }, "facing {facing}, wanted {want}");
        }
    }
}

#[test]
fn a_moving_unit_turns_first() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = stepping(&mut ctx, SOLDIER, 0);
    u.set_facing(&mut ctx, 5);
    u.set_turn_delay(&mut ctx, 1);
    let mut seen = vec![];
    for _ in 0..5 {
        move_tick(&mut ctx, SLOT);
        seen.push((u.facing(&ctx), u.progress(&ctx)));
    }
    assert_eq!(seen, [(6, 0), (7, 3), (8, 6), (9, 9), (9, 12)]);
}

#[test]
fn the_player_hears_his_own_vehicles_drive() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, owner, heard) in [
        (TRUCK, HUMAN, true),
        (0xf, HUMAN, true),
        (FLYER, HUMAN, true),
        (SOLDIER, HUMAN, false),
        (0xa, HUMAN, false),
        (AGENT, HUMAN, false),
        (TRUCK, OTHER, false),
    ] {
        let u = stepping(&mut ctx, kind, 0);
        u.set_owner(&mut ctx, owner);
        // (An agent grumbles on its own when its mood changes; in this one it does not.)
        u.set_byte_ae(&mut ctx, 1);
        move_tick(&mut ctx, SLOT);
        let want = if heard { (Some((0x800, LOUDNESS)), 1) } else { (None, 0) };
        assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), want, "type {kind:#x} of clan {owner}");
    }
    // One sound at a time; the flag says it is one of movement all the same.
    let u = stepping(&mut ctx, TRUCK, 0);
    play(&mut ctx, u, 0x500);
    move_tick(&mut ctx, SLOT);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (Some((0x500, 1)), 1));
    hide(&mut ctx, HERE);
    let u = stepping(&mut ctx, TRUCK, 0);
    move_tick(&mut ctx, SLOT);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (None, 0));
}

// The steps of an order.

/// A selected unit at [`HERE`] on its way to `goal`, in order step `order`.
fn ordered(ctx: &mut Ctx, order: u8, goal: u16) -> Unit {
    let u = walker(ctx, SOLDIER);
    u.set_state(ctx, 2);
    u.set_goal(ctx, goal);
    u.set_order_state(ctx, order);
    u
}

#[test]
fn an_order_walks_round_an_obstacle_to_its_goal() {
    let mut b = world();
    let mut ctx = b.ctx();
    let at = TILE_OCCUPANT_PTR.get(&ctx);
    for t in 0..0x4000 {
        ctx.wr16(at + t * 2, 1);
    }
    for y in 0x0e..=0x13 {
        block(&mut ctx, y << 8 | 0x11);
        ctx.wr16(at + (y as u32) * 0x200 + 0x22, 2);
    }
    let u = ordered(&mut ctx, 0, 0x1014);
    u.set_speed(&mut ctx, 32);
    u.set_turn_delay(&mut ctx, 1);
    let mut way = vec![HERE];
    for _ in 0..200 {
        order_step(&mut ctx, SLOT);
        if u.tile(&ctx) != *way.last().unwrap() {
            way.push(u.tile(&ctx));
        }
    }
    // Straight on and to the upper right there is rock, so it asks for a route.
    assert_eq!(way, [HERE, 0x0f10, 0x0e10, 0x0d11, 0x0e12, 0x0f13, 0x1014]);
    assert_eq!((u.order_state(&ctx), occupant(&ctx, 0x1014), occupant(&ctx, 0x0f13)), (0, Some(SLOT), None));
}

#[test]
fn order_step_1_starts_over_and_unknown_ones_wait() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (order, after) in [(1, 0), (2, 2), (7, 7)] {
        let u = ordered(&mut ctx, order, 0x1015);
        order_step(&mut ctx, SLOT);
        assert_eq!((u.order_state(&ctx), u.next_tile(&ctx)), (after, HERE));
    }
}

#[test]
fn a_route_is_asked_for_when_no_other_is_pending() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = ordered(&mut ctx, 3, 0x1015);
    SELECTION_FLAG_A.set(&mut ctx, 1);
    order_step(&mut ctx, SLOT);
    assert_eq!((u.order_state(&ctx), path(&ctx, SLOT)), (3, vec![]), "another unit waits for its route");
    SELECTION_FLAG_A.set(&mut ctx, 0);
    SELECTED_UNIT.set(&mut ctx, NONE);
    order_step(&mut ctx, SLOT);
    assert_eq!((u.order_state(&ctx), SELECTED_UNIT.get(&ctx), ROUTE_DONE.get(&ctx)), (4, SLOT, 1));
    assert!(!path(&ctx, SLOT).is_empty());
    // Between two tiles it first walks on.
    for (x, y) in [(3, 0), (0, 3)] {
        let u = stepping(&mut ctx, SOLDIER, 3);
        u.set_offset_x(&mut ctx, x);
        u.set_offset_y(&mut ctx, y);
        u.set_order_state(&mut ctx, 3);
        SELECTION_FLAG_A.set(&mut ctx, 0);
        order_step(&mut ctx, SLOT);
        assert_eq!((u.order_state(&ctx), u.progress(&ctx)), (3, 6), "offsets {x} and {y}");
    }
}

#[test]
fn a_route_for_a_unit_in_the_air_ignores_the_ground() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (mode, mask) in [(0, 1), (0x32, 2)] {
        let u = ordered(&mut ctx, 3, 0x1015);
        u.set_mode(&mut ctx, mode);
        SELECTION_FLAG_A.set(&mut ctx, 0);
        order_step(&mut ctx, SLOT);
        assert_eq!(super::line::PATH_MASK.get(&ctx), mask);
    }
}

/// The unit waits for its route, which came out as `result` (`found` or not).
fn route_ready(ctx: &mut Ctx, found: u8, result: u8) -> Unit {
    let u = ordered(ctx, 4, 0x1015);
    ROUTE_DONE.set(ctx, 1);
    SELECTION_FLAG_A.set(ctx, 1);
    SELECTION_FLAG_B.set(ctx, found);
    ROUTE_RESULT.set(ctx, result);
    ROUTE_TARGET.set(ctx, 0x1014);
    u
}

#[test]
fn a_unit_with_its_route_sets_off() {
    let mut b = world();
    let mut ctx = b.ctx();
    // Only a plain walk (state 2) settles for the stand-in tile of a blocked goal (result 2).
    for (state, result, goal) in [(2, 1, 0x1015), (2, 2, 0x1014), (0xb, 2, 0x1015)] {
        let u = route_ready(&mut ctx, 1, result);
        u.set_state(&mut ctx, state);
        order_step(&mut ctx, SLOT);
        assert_eq!((u.order_state(&ctx), u.goal(&ctx)), (5, goal), "state {state}, result {result}");
        // The way is free for the next request.
        assert_eq!((SELECTED_UNIT.get(&ctx), SELECTION_FLAG_A.get(&ctx)), (NONE, 0));
    }
}

#[test]
fn a_unit_whose_route_is_still_planned_waits() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = ordered(&mut ctx, 3, 0x1015);
    order_step(&mut ctx, SLOT);
    set_path(&mut ctx, SLOT, &[]);
    ROUTE_DONE.set(&mut ctx, 0);
    SELECTION_FLAG_B.set(&mut ctx, 0);
    order_step(&mut ctx, SLOT);
    assert_eq!((u.order_state(&ctx), ROUTE_DONE.get(&ctx)), (4, 1), "planned now");
    assert!(!path(&ctx, SLOT).is_empty());
}

#[test]
fn a_unit_without_a_route_clears_the_way_or_gives_up() {
    let mut b = world();
    let mut ctx = b.ctx();
    // Walled in: it tries again later.
    let u = route_ready(&mut ctx, 0, 8);
    u.set_counter(&mut ctx, 7);
    order_step(&mut ctx, SLOT);
    assert_eq!((u.order_state(&ctx), u.counter(&ctx), u.goal(&ctx)), (6, 0, 0x1015));
    assert_eq!(SELECTED_UNIT.get(&ctx), NONE);
    // Nobody in the way it could send off.
    let u = route_ready(&mut ctx, 0, 6);
    order_step(&mut ctx, SLOT);
    assert_eq!((u.order_state(&ctx), u.goal(&ctx), SELECTED_UNIT.get(&ctx)), (0, HERE, NONE));
    // An idle unit of its clan ahead makes way.
    let u = route_ready(&mut ctx, 0, 6);
    let mate = unit_at(&mut ctx, MATE, HUMAN, SOLDIER, NEXT);
    order_step(&mut ctx, SLOT);
    assert_eq!((u.order_state(&ctx), u.goal(&ctx), SELECTED_UNIT.get(&ctx)), (0, 0x1015, NONE));
    assert_ne!(mate.goal(&ctx), NEXT);
}

#[test]
fn a_walled_in_unit_asks_again_after_20_ticks() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = ordered(&mut ctx, 6, 0x1015);
    u.set_counter(&mut ctx, 0x12);
    order_step(&mut ctx, SLOT);
    assert_eq!((u.order_state(&ctx), u.counter(&ctx)), (6, 0x13));
    order_step(&mut ctx, SLOT);
    assert_eq!((u.order_state(&ctx), u.counter(&ctx)), (3, 0));
}

// Entering a building.

const ENTRY: u16 = HERE;

/// A unit that stands on the entry tile of a charged building and faces it.
fn at_the_door(ctx: &mut Ctx) -> (Unit, Building) {
    let h = build(ctx, HOUSE, HUMAN, 3, 0x2020);
    h.set_level(ctx, 7);
    h.set_level_rising(ctx, 0);
    h.set_training_active(ctx, 0);
    h.set_target2(ctx, NONE);
    TYPE_8_LIMIT.set(ctx, 0);
    let u = walker(ctx, SOLDIER);
    u.set_order_target(ctx, HOUSE);
    u.set_work_tile(ctx, ENTRY);
    u.set_facing(ctx, 5);
    (u, h)
}

#[test]
fn a_unit_walks_to_the_door_of_its_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, _) = at_the_door(&mut ctx);
    on_the_way(&mut ctx, u, FAR);
    enter_building_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u));
    u.set_order_target(&mut ctx, NONE);
    enter_building_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u), "no building, no step");
    // At its goal, which is not the door yet.
    for blocked in [true, false] {
        let (u, h) = at_the_door(&mut ctx);
        u.set_work_tile(&mut ctx, 0x1015);
        u.set_order_state(&mut ctx, 4);
        if blocked {
            block(&mut ctx, 0x1015);
        } else {
            crate::map::tiles::tile_flags_clear(&mut ctx, 0x1015, 1);
        }
        enter_building_step(&mut ctx, SLOT);
        let want = if blocked { (HERE, 4, SLOT) } else { (0x1015, 0, NONE) };
        assert_eq!((u.goal(&ctx), u.order_state(&ctx), SELECTED_UNIT.get(&ctx)), want);
        assert_eq!((h.level_rising(&ctx), u.facing_want(&ctx)), (0, 0));
    }
}

#[test]
fn a_unit_at_the_door_faces_it_then_opens_it() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, h) = at_the_door(&mut ctx);
    h.set_level(&mut ctx, 6);
    u.set_facing(&mut ctx, 7);
    u.set_turn_delay(&mut ctx, 1);
    enter_building_step(&mut ctx, SLOT);
    assert_eq!((u.facing_want(&ctx), u.facing(&ctx), h.level_rising(&ctx)), (5, 6, 0));
    // Busy with another one.
    h.set_training_active(&mut ctx, 1);
    enter_building_step(&mut ctx, SLOT);
    assert_eq!((u.facing(&ctx), h.level_rising(&ctx)), (5, 0));
    h.set_training_active(&mut ctx, 0);
    enter_building_step(&mut ctx, SLOT);
    assert_eq!((h.level_rising(&ctx), u.state(&ctx), h.training_active(&ctx)), (1, 7, 0), "the door is not open yet");
}

#[test]
fn a_unit_goes_in_through_the_open_door() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, h) = at_the_door(&mut ctx);
    u.set_list_flag(&mut ctx, 1);
    enter_building_step(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.on_map(&ctx), u.list_flag(&ctx)), (0xe, 0, 0));
    let centre = 0x2020;
    assert_eq!((u.tile(&ctx), u.next_tile(&ctx), occupant(&ctx, HERE)), (centre, centre, None));
    assert_eq!((h.training_active(&ctx), h.target2(&ctx), h.tag(&ctx)), (1, SLOT, SOLDIER));
    // A building with no room sends it off.
    let (u, h) = at_the_door(&mut ctx);
    h.members().set_len(&mut ctx, 1);
    enter_building_step(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.on_map(&ctx), u.tile(&ctx)), (7, 1, HERE));
    assert_eq!((SELECTED_UNIT.get(&ctx), h.training_active(&ctx)), (NONE, 0));
}

// Hunger.

/// A unit with nothing left to eat but its load, one tick before its time.
fn starving(ctx: &mut Ctx, kind: u8) -> Unit {
    UnitStats::at(kind as u32).set_fatigue(ctx, 100);
    let u = walker(ctx, kind);
    u.set_rations(ctx, 0);
    u.set_full_rations(ctx, 6);
    u.set_hunger(ctx, 99);
    u
}

#[test]
fn a_unit_eats_a_ration_when_its_time_is_up() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = starving(&mut ctx, SOLDIER);
    u.set_rations(&mut ctx, 2);
    u.set_hunger(&mut ctx, 98);
    tick_timer(&mut ctx, SLOT);
    assert_eq!((u.hunger(&ctx), u.rations(&ctx)), (99, 2));
    tick_timer(&mut ctx, SLOT);
    assert_eq!((u.hunger(&ctx), u.rations(&ctx)), (0, 1));
    assert_eq!((u.health(&ctx), sound_of(&ctx, u)), (50, None));
}

#[test]
fn research_and_the_unit_itself_stretch_the_time_between_meals() {
    let mut b = world();
    let mut ctx = b.ctx();
    clan_entry(HUMAN as u32, SOLDIER as u32).set_w0(&mut ctx, 20);
    for (hunger, after) in [(103, (104, 1)), (124, (0, 0))] {
        let u = starving(&mut ctx, SOLDIER);
        u.set_hunger_bonus(&mut ctx, 5);
        u.set_rations(&mut ctx, 1);
        u.set_hunger(&mut ctx, hunger);
        tick_timer(&mut ctx, SLOT);
        assert_eq!((u.hunger(&ctx), u.rations(&ctx)), after, "limit 100 + 5 + 20");
    }
}

#[test]
fn vehicles_and_units_inside_do_not_eat() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, on_map, hunger) in
        [(TRUCK, 1, 99), (AGENT, 1, 99), (SOLDIER, 0, 99), (0x12, 0, 99), (0xa, 1, 50), (0x12, 1, 50)]
    {
        let u = starving(&mut ctx, kind);
        u.set_on_map(&mut ctx, on_map);
        tick_timer(&mut ctx, SLOT);
        assert_eq!(u.hunger(&ctx), hunger, "type {kind:#x}");
    }
}

#[test]
fn a_hungry_unit_eats_from_its_load() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = starving(&mut ctx, SOLDIER);
    give(&mut ctx, u, 2, 1);
    give(&mut ctx, u, 1, 2);
    tick_timer(&mut ctx, SLOT);
    assert_eq!((u.hunger(&ctx), u.rations(&ctx), u.health(&ctx)), (0, 6, 50));
    assert_eq!(load(&ctx, u), [(2, 2), (2, 1)], "only pieces of food (value 1)");
}

#[test]
fn a_starving_unit_loses_health_until_it_dies() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = starving(&mut ctx, SOLDIER);
    give(&mut ctx, u, 2, 1);
    u.set_health(&mut ctx, 0x29);
    tick_timer(&mut ctx, SLOT);
    assert_eq!((u.health(&ctx), u.hunger(&ctx), u.state(&ctx)), (0x15, 50, 7), "the next time comes twice as fast");
    u.set_hunger(&mut ctx, 99);
    tick_timer(&mut ctx, SLOT);
    assert_eq!((u.health(&ctx), u.state(&ctx)), (1, 7));
    u.set_health(&mut ctx, 0x14);
    u.set_hunger(&mut ctx, 99);
    tick_timer(&mut ctx, SLOT);
    assert_eq!((u.health(&ctx), u.state(&ctx)), (0, 4));
}

#[test]
fn the_player_hears_his_units_complain_of_hunger() {
    let mut b = world();
    let mut ctx = b.ctx();
    // (type, owner, hunger before, heard)
    for (kind, owner, hunger, heard) in [
        (1, HUMAN, 99, true),
        (2, HUMAN, 99, true),
        (9, HUMAN, 99, true),
        (0x12, HUMAN, 99, true),
        (SOLDIER, HUMAN, 99, false),
        (3, HUMAN, 99, false),
        (0xa, HUMAN, 99, false),
        (0x19, HUMAN, 99, false),
        (1, OTHER, 99, false),
        // Only when the time runs out, not after.
        (1, HUMAN, 100, false),
    ] {
        let u = starving(&mut ctx, kind);
        u.set_owner(&mut ctx, owner);
        u.set_hunger(&mut ctx, hunger);
        u.set_sound_flag(&mut ctx, 1);
        tick_timer(&mut ctx, SLOT);
        let want = if heard { (Some((0xc00, LOUDNESS)), 0) } else { (None, 1) };
        assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), want, "type {kind:#x} of clan {owner} at {hunger}");
        assert_eq!(u.health(&ctx), 30);
    }
    hide(&mut ctx, HERE);
    let u = starving(&mut ctx, 1);
    tick_timer(&mut ctx, SLOT);
    assert_eq!(sound_of(&ctx, u), None);
}

// Fix C39: what a dying unit carries finds a place on the whole map.

use crate::ai::test_world::fixed;

/// Goods of class 0x43 (food), the only ones used here, and a class that takes none.
const FOOD: u16 = 1;
const ROCK: u8 = 0x1c;

/// The truck at [`HERE`], with nothing on the map that is free for a unit but `free`.
fn hemmed_in_truck(ctx: &mut Ctx, free: Option<u16>) -> Unit {
    let u = put(ctx, SLOT, HUMAN, TRUCK, HERE);
    for t in 0..=0xffffu16 {
        if Some(t) != free {
            block(ctx, t);
        }
    }
    u
}

/// Puts the unit `slot` into the load of `u`.
fn board(ctx: &mut Ctx, u: Unit, slot: u16) -> Unit {
    let mate = put(ctx, slot, HUMAN, SOLDIER, HERE);
    crate::groups::add_inline(ctx, List::from_address(u.load_len_addr()), 1, slot);
    mate
}

#[test]
fn c39_the_load_of_a_dead_truck_goes_to_the_nearest_tile_with_room() {
    let mut b = fixed(world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    fill_class(c, ROCK);
    set_class(c, FAR, 0, 0);
    let u = walker(c, TRUCK);
    give(c, u, FOOD, 2);
    kill(c, SLOT);
    assert_eq!((load(c, u), class(c, FAR), u.state(c)), (vec![], (0x43, 2), 4));
}

#[test]
fn c39_a_load_that_fits_nowhere_is_lost() {
    let mut b = fixed(world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    fill_class(c, ROCK);
    let u = walker(c, TRUCK);
    // Pieces of stone: their number is that of a unit, who has nothing to do with it.
    let mate = put(c, MATE, HUMAN, SOLDIER, NEXT);
    let before = mate.state(c);
    give(c, u, MATE, 2);
    kill(c, SLOT);
    assert_eq!((load(c, u), u.state(c), mate.state(c)), (vec![], 4, before));
    assert_ne!(before, 4);
    assert!((0..=0xffffu16).all(|t| class(c, t).0 == ROCK));
}

#[test]
fn c39_a_passenger_gets_out_where_there_is_a_free_tile() {
    let mut b = fixed(world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = hemmed_in_truck(c, Some(FAR));
    let mate = board(c, u, MATE);
    kill(c, SLOT);
    assert_eq!((load(c, u), mate.tile(c), occupant(c, FAR)), (vec![], FAR, Some(MATE)));
    assert_ne!(mate.state(c), 4);
}

#[test]
fn c39_a_passenger_without_any_free_tile_dies_too() {
    let mut b = fixed(world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = hemmed_in_truck(c, None);
    let mate = board(c, u, MATE);
    kill(c, SLOT);
    assert_eq!((load(c, u), mate.state(c), u.state(c)), (vec![], 4, 4));
}

#[test]
fn c39_unloading_by_order_still_looks_near_by_only() {
    let mut b = fixed(world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    fill_class(c, ROCK);
    set_class(c, FAR, 0, 0);
    let u = walker(c, TRUCK);
    give(c, u, FOOD, 1);
    crate::units::occupants::take_out(c, SLOT, 0);
    assert_eq!((load(c, u), class(c, FAR)), (vec![(2, FOOD)], (0, 0)));
}

#[test]
fn c39_a_passenger_does_not_get_out_off_the_map() {
    let mut b = fixed(world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let off = MAP_WIDTH.get(c);
    assert!(off < 0x100, "the test map ends before the grid does");
    let u = hemmed_in_truck(c, Some(HERE & 0xff00 | off));
    let mate = board(c, u, MATE);
    kill(c, SLOT);
    assert_eq!((load(c, u), mate.state(c)), (vec![], 4));
}
