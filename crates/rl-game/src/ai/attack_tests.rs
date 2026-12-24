//! Tests of [`super::attack`]: which target of its zone a unit attacks, and where the first one
//! comes from.

use super::attack::attack_for_zone;
use super::test_world::*;
use crate::layout::ai::*;
use crate::layout::buildings::OWNER_UNDER_CONSTRUCTION;
use crate::layout::players::player;
use crate::layout::units::unit;
use crate::port::Ctx;

const ZONE: u32 = 2;
const ME: u16 = 1;
const SOLDIER: u8 = 8;
/// Enemy types, worth 10 and 20.
const CHEAP: u8 = 0;
const DEAR: u8 = 1;
/// A building type worth 15.
const HOUSE: u8 = 3;
/// The centre of the zone, two tiles wide on each side, and the unit's tile next to it.
const CENTRE_TILE: u16 = 0x1010;
const HERE: u16 = 0x1011;
const FAR: u16 = 0x3030;

/// A soldier of the computer on a zone without targets; it does 10 points of damage to
/// [`CHEAP`], 20 to [`DEAR`], 30 to buildings.
fn on_duty(ctx: &mut Ctx) {
    let z = ai_zone(CLAN, ZONE);
    z.set_tile(ctx, CENTRE_TILE as u32);
    z.set_radius(ctx, 2);
    for (kind, value, damage) in [(CHEAP, 10, 10), (DEAR, 20, 20)] {
        AI_UNIT_VALUES.set(ctx, kind as u32, value);
        set_damage(ctx, SOLDIER, kind, damage);
    }
    AI_BUILDING_VALUES.set(ctx, HOUSE as u32, 15);
    set_damage(ctx, SOLDIER, TO_BUILDINGS, 30);
    fighter(ctx, ME, AI, SOLDIER, HERE);
}

/// Lets the soldier attack for its zone; the target, checked against its orders.
fn attack(ctx: &mut Ctx) -> u16 {
    let r = attack_for_zone(ctx, ME as u32, ZONE);
    let id = r as u16;
    let want = if id & BUILDING != 0 { (3, id & !BUILDING) } else { (1, id) };
    assert_eq!(attacking(ctx, ME), (id != NONE).then_some(want));
    if id != NONE {
        assert_eq!(r >> 16, zone_target(CLAN, ZONE, 0).addr >> 16, "above it the entry's address");
    }
    id
}

/// [`attack`] on a zone that has forgotten its targets, by a soldier that has too.
fn look_again(ctx: &mut Ctx) -> u16 {
    set_targets(ctx, ZONE, &[]);
    unit(ctx, ME as u32).set_state(ctx, 7);
    attack(ctx)
}

fn house(ctx: &mut Ctx, id: u16, owner: u8, tile: u16) {
    build(ctx, id, owner, HOUSE, tile).set_progress(ctx, 100);
    stand(ctx, id, tile);
}

#[test]
fn an_empty_zone_or_no_unit_gives_no_target() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_duty(c);
    assert_eq!(attack(c), NONE);
    assert_eq!(attack_for_zone(c, 0xffff, ZONE), 0xffff);
    assert_eq!(targets(c, ZONE), []);
}

#[test]
fn the_enemy_worth_most_becomes_the_target() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_duty(c);
    fighter(c, 2, OTHER, CHEAP, 0x0f0f);
    assert_eq!(attack(c), 2);
    assert_eq!(targets(c, ZONE), [(2, 10, 10)]);
    house(c, 5, OTHER, 0x1111);
    assert_eq!(look_again(c), BUILDING | 5);
    assert_eq!(targets(c, ZONE), [(BUILDING | 5, 30, 15)]);
    fighter(c, 3, OTHER, DEAR, 0x1210);
    fighter(c, 4, OTHER, DEAR, 0x1211);
    assert_eq!(look_again(c), 3, "the first of the dearest");
    assert_eq!(targets(c, ZONE), [(3, 20, 20)]);
}

#[test]
fn only_enemies_in_the_square_count() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_duty(c);
    // Just outside on each side; a clan's own things; an ally's; the dead; one drawn on a tile it
    // has left; a building that falls down, one that is gone and one that is nobody's yet.
    for (slot, tile) in [(2, 0x0d10), (3, 0x1310), (4, 0x100d), (5, 0x1013)] {
        fighter(c, slot, OTHER, DEAR, tile);
    }
    fighter(c, 6, AI, DEAR, 0x0e0e);
    fighter(c, 7, HUMAN, DEAR, 0x0e0f);
    fighter(c, 8, OTHER, DEAR, 0x0e10).set_state(c, 4);
    fighter(c, 9, OTHER, DEAR, 0x0e11).set_next_tile(c, 0x0e12);
    for clan in [AI, HUMAN] {
        player(c, clan as u32).set_ally_mask(c, 1 << AI | 1 << HUMAN);
    }
    for (id, owner, tile, state) in [
        (1, AI, 0x0f0e, 4),
        (2, HUMAN, 0x0f10, 4),
        (3, OTHER, 0x110e, 3),
        (4, OTHER, 0x1110, 0),
        (5, OWNER_UNDER_CONSTRUCTION, 0x0f12, 4),
    ] {
        house(c, id, owner, tile);
        crate::layout::buildings::Building::at(id as u32).set_state(c, state);
    }
    assert_eq!(attack(c), NONE);
    // The corners of the square are part of it.
    for (slot, tile) in [(10, 0x0e0e), (11, 0x1212), (12, 0x0e12), (13, 0x120e)] {
        fighter(c, slot, OTHER, CHEAP, tile);
        assert_eq!(look_again(c), slot);
        unit(c, slot as u32).set_state(c, 0);
    }
}

#[test]
fn the_square_ends_at_the_edge_of_the_map() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_duty(c);
    // Without the cut the square of the first corner would go round to the end of the row above,
    // that of the other to the start of the row below, and both to the other end of the map.
    for (centre, corner, beyond, end) in [(0x0101, 0x0000, 0x00ff, 0xfe01), (0xfefe, 0xffff, 0xff00, 0x00fd)] {
        ai_zone(CLAN, ZONE).set_tile(c, centre);
        fighter(c, 3, OTHER, DEAR, beyond);
        house(c, 5, OTHER, end);
        fighter(c, 2, OTHER, CHEAP, corner);
        assert_eq!(look_again(c), 2);
    }
}

/// Two enemies in reach, the first of 25 points, and a building out of it.
fn choice(ctx: &mut Ctx, sent: [u16; 3]) {
    on_duty(ctx);
    fighter(ctx, 2, OTHER, CHEAP, 0x1012).set_health(ctx, 25);
    fighter(ctx, 3, OTHER, DEAR, 0x1013);
    house(ctx, 5, OTHER, FAR);
    set_targets(ctx, ZONE, &[(BUILDING | 5, sent[0], 3), (2, sent[1], 2), (3, sent[2], 1)]);
}

fn sent(ctx: &Ctx) -> Vec<u16> {
    targets(ctx, ZONE).into_iter().map(|t| t.1).collect()
}

#[test]
fn the_first_target_in_reach_that_needs_more_is_attacked() {
    // (sent before, target, sent after)
    let cases = [
        ([0, 0, 0], 2, [0, 10, 0]),
        ([0, 24, 0], 2, [0, 34, 0]),
        ([0, 25, 0], 3, [0, 25, 20]),
        // Nothing in reach needs more: the first anywhere.
        ([99, 25, 100], BUILDING | 5, [129, 25, 100]),
        // No target needs more: the first of all.
        ([100, 25, 100], BUILDING | 5, [130, 25, 100]),
    ];
    for (before, target, after) in cases {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        choice(&mut ctx, before);
        assert_eq!((attack(&mut ctx), sent(&ctx)), (target, after.to_vec()));
    }
}

#[test]
fn a_target_the_unit_cannot_hurt_is_passed_over() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    choice(c, [0; 3]);
    set_damage(c, SOLDIER, CHEAP, 0);
    assert_eq!((attack(c), sent(c)), (3, vec![0, 0, 20]));
}

#[test]
fn a_target_that_needs_no_more_is_still_attacked_when_it_is_the_only_one() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_duty(c);
    fighter(c, 2, OTHER, CHEAP, 0x1012);
    set_targets(c, ZONE, &[(2, 100, 1)]);
    assert_eq!((attack(c), sent(c)), (2, vec![110]));
}

#[test]
fn a_building_in_reach_needs_what_is_left_of_it() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_duty(c);
    house(c, 5, OTHER, 0x1013);
    house(c, 6, OTHER, 0x1213);
    crate::layout::buildings::Building::at(5).set_alternate_progress(c, 60);
    set_targets(c, ZONE, &[(BUILDING | 5, 39, 2), (BUILDING | 6, 0, 2)]);
    assert_eq!((attack(c), sent(c)), (BUILDING | 5, vec![69, 0]));
    assert_eq!((attack(c), sent(c)), (BUILDING | 6, vec![69, 30]));
}
