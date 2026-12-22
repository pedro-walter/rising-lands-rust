//! Tests of the carriers ([`super::carrier`]): buying from the stock ([`supply_step`]), collecting
//! markers ([`collect_step`]) and the two by two carriers ([`carrier_step`]).

use super::carrier::{carrier_step, collect_step, supply_step};
use crate::buildings::test_world::*;
use crate::layout::buildings::Building;
use crate::layout::units::{Unit, unit};
use crate::port::Ctx;

const SLOT: u16 = 1;
/// Where the unit stands, the building (2 by 2) and a tile far from both.
const HERE: u16 = 0x1010;
const HOUSE: u16 = 0x1020;
const FAR: u16 = 0x3030;
/// The building's id.
const B: u16 = 3;
/// Goods kinds: metal scraps, food, stone. Their markers are the classes 0x42 + kind.
const METAL: u16 = 0;
const FOOD: u16 = 1;
const STONE: u16 = 2;

/// A state the units' "deselect and go idle" can change.
const BUSY: u8 = 0x11;

fn worker(ctx: &mut Ctx, kind: u8, phase: u8, goods: u16) -> Unit {
    let u = put(ctx, SLOT, HUMAN, kind, HERE);
    u.set_state(ctx, BUSY);
    u.set_phase(ctx, phase);
    u.set_action_arg(ctx, goods);
    u
}

/// The unit is bound for the building [`B`] at [`HOUSE`], by the building (mode 2).
fn to_building(ctx: &mut Ctx, u: Unit) -> Building {
    u.set_dest_mode(ctx, 2);
    u.set_dest(ctx, B);
    u.set_order_target(ctx, B);
    house(ctx, B, HUMAN, 2, HOUSE)
}

fn to_unit(ctx: &mut Ctx, u: Unit, tile: u16) {
    u.set_dest_mode(ctx, 1);
    u.set_dest(ctx, tile);
}

fn phase(ctx: &Ctx, u: Unit) -> (u8, u8) {
    (u.phase(ctx), u.byte_8b(ctx))
}

#[test]
fn supply_goes_to_its_target_until_it_touches_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, 2, 0, STONE);
    to_building(&mut ctx, u);
    on_the_way(&mut ctx, u, FAR);
    supply_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u), "still on the way and not at the building: one order step");
    assert_eq!(u.phase(&ctx), 0);

    // Stopped away from the building: sent to its centre.
    u.set_tile_7e(&mut ctx, HERE);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.tile_7e(&ctx), u.phase(&ctx)), (HOUSE, 0));

    // Next to it, on the way or not: starts buying.
    for goal in [FAR, HOUSE - 1] {
        u.set_phase(&mut ctx, 0);
        u.set_tile(&mut ctx, HOUSE - 1);
        u.set_tile_7e(&mut ctx, goal);
        supply_step(&mut ctx, SLOT);
        assert_eq!(phase(&ctx, u), (1, 10));
    }
}

#[test]
fn supply_with_a_full_load_starts_phase_one() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, 2, 0, STONE);
    to_building(&mut ctx, u);
    give(&mut ctx, u, STONE, 4);
    supply_step(&mut ctx, SLOT);
    assert_eq!(phase(&ctx, u), (1, 10));
    assert_eq!(u.tile_7e(&ctx), HERE);
}

#[test]
fn supply_buys_one_piece_every_ten_ticks_from_the_right_stock() {
    // Only the stock of the wanted kind holds anything.
    for (goods, have, left) in
        [(FOOD, (5, 0, 0), (4, 0, 0)), (STONE, (0, 5, 0), (0, 4, 0)), (METAL, (0, 0, 5), (0, 0, 4))]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        stock_up(&mut ctx, HUMAN, have.0, have.1, have.2);
        let u = worker(&mut ctx, 2, 1, goods);
        u.set_byte_8b(&mut ctx, 2);
        supply_step(&mut ctx, SLOT);
        assert_eq!((load(&ctx, u), u.byte_8b(&ctx)), (vec![], 1), "not yet");
        supply_step(&mut ctx, SLOT);
        assert_eq!(load(&ctx, u), [(2, goods)]);
        assert_eq!(u.byte_8b(&ctx), 10);
        assert_eq!(stocks(&ctx, HUMAN), left);
    }
}

#[test]
fn supply_takes_nothing_from_an_empty_stock() {
    let mut b = town();
    let mut ctx = b.ctx();
    stock_up(&mut ctx, HUMAN, 0, 0, 0);
    let u = worker(&mut ctx, 2, 1, STONE);
    u.set_byte_8b(&mut ctx, 1);
    supply_step(&mut ctx, SLOT);
    assert_eq!(load(&ctx, u), []);
    assert_eq!(phase(&ctx, u), (1, 0), "the counter runs out and wraps on the next tick");
}

#[test]
fn a_full_supplier_heads_for_its_building_or_unit() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, 2, 1, STONE);
    to_building(&mut ctx, u);
    give(&mut ctx, u, STONE, 4);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, HOUSE));

    u.set_phase(&mut ctx, 1);
    to_unit(&mut ctx, u, FAR);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, FAR));

    // Without a building it goes idle.
    u.set_phase(&mut ctx, 1);
    u.set_dest_mode(&mut ctx, 2);
    u.set_dest(&mut ctx, NONE);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.phase(&ctx)), (7, 1));

    // No target of either kind: nothing.
    u.set_dest_mode(&mut ctx, 0);
    u.set_tile_7e(&mut ctx, HERE);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (1, HERE));
}

#[test]
fn supplier_arrives_at_a_building_only_at_rest_and_next_to_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, 2, 2, STONE);
    to_building(&mut ctx, u);
    on_the_way(&mut ctx, u, HOUSE);
    supply_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u), "not next to it");

    u.set_tile(&mut ctx, HOUSE - 1);
    u.set_offset_x(&mut ctx, 1);
    on_the_way(&mut ctx, u, HOUSE);
    supply_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u), "next to it but between two tiles");
    assert_eq!(u.phase(&ctx), 2);

    u.set_offset_x(&mut ctx, 0);
    supply_step(&mut ctx, SLOT);
    assert_eq!(phase(&ctx, u), (3, 10));
}

#[test]
fn supplier_for_a_unit_finds_a_free_tile_for_its_goods() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, 2, 2, STONE);
    // On the way: one order step.
    to_unit(&mut ctx, u, FAR);
    on_the_way(&mut ctx, u, HERE + 1);
    supply_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u));

    // Arrived where it was sent, but more than four tiles from the goal: sent again.
    u.set_tile_7e(&mut ctx, HERE);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.tile_7e(&ctx), u.phase(&ctx)), (FAR, 2));

    // Four tiles from the goal is near enough, and the own tile (empty) takes the goods.
    to_unit(&mut ctx, u, HERE + 4);
    u.set_tile_7e(&mut ctx, HERE);
    supply_step(&mut ctx, SLOT);
    assert_eq!(phase(&ctx, u), (3, 10));

    // The own tile holds something else: a free tile by the goal.
    u.set_phase(&mut ctx, 2);
    set_class(&mut ctx, HERE, 0x1c, 1);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, HERE + 4));

    // No tile anywhere takes them: it waits.
    fill_class(&mut ctx, 0x1c);
    u.set_tile_7e(&mut ctx, HERE);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, HERE));
}

#[test]
fn supplier_hands_the_goods_to_the_building_one_by_one_then_returns() {
    let mut b = town();
    let mut ctx = b.ctx();
    stock_up(&mut ctx, HUMAN, 0, 0, 0);
    let u = worker(&mut ctx, 2, 3, STONE);
    let h = to_building(&mut ctx, u);
    h.set_state(&mut ctx, 2);
    give(&mut ctx, u, STONE, 2);
    u.set_byte_8b(&mut ctx, 2);
    supply_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u).len(), u.byte_8b(&ctx)), (2, 1), "waits");
    supply_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u), stocks(&ctx, HUMAN), u.byte_8b(&ctx)), (vec![(2, STONE)], (0, 1, 0), 10));
    u.set_byte_8b(&mut ctx, 1);
    supply_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u), stocks(&ctx, HUMAN)), (vec![], (0, 2, 0)));

    // Empty: back to its first tile as phase 0.
    u.set_work_tile(&mut ctx, FAR);
    u.set_byte_8b(&mut ctx, 1);
    supply_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.state(&ctx)), (0, FAR, BUSY));

    // Or idle when it has none.
    u.set_phase(&mut ctx, 3);
    u.set_work_tile(&mut ctx, NONE);
    u.set_byte_8b(&mut ctx, 1);
    supply_step(&mut ctx, SLOT);
    assert_eq!(u.state(&ctx), 7);
}

#[test]
fn supplier_puts_the_goods_down_for_a_unit() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, 2, 3, STONE);
    to_unit(&mut ctx, u, FAR);
    give(&mut ctx, u, STONE, 3);
    u.set_byte_8b(&mut ctx, 1);
    supply_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u), class(&ctx, HERE)), (vec![], (0x42 + STONE as u8, 3)));

    // A target of no kind keeps the load.
    u.set_dest_mode(&mut ctx, 0);
    give(&mut ctx, u, STONE, 1);
    u.set_byte_8b(&mut ctx, 1);
    supply_step(&mut ctx, SLOT);
    assert_eq!(load(&ctx, u), [(2, STONE)]);
}

#[test]
fn unknown_phases_do_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, 0xb, 9, STONE);
    for step in [supply_step, collect_step, carrier_step] {
        step(&mut ctx, SLOT);
        assert_eq!((u.phase(&ctx), u.state(&ctx), u.tile_7e(&ctx)), (9, BUSY, HERE));
    }
}

/// A collector of `kind` whose first tile is [`HERE`], with its aim at [`HERE`] too.
fn collector(ctx: &mut Ctx, kind: u8, phase: u8, goods: u16) -> Unit {
    let u = worker(ctx, kind, phase, goods);
    u.set_work_tile(ctx, HERE);
    u.set_frame(ctx, 5);
    u
}

#[test]
fn collector_starts_on_a_tile_with_its_markers() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 2, 0, STONE);
    on_the_way(&mut ctx, u, FAR);
    collect_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u), "not there yet");

    u.set_tile_7e(&mut ctx, HERE);
    set_class(&mut ctx, HERE, 0x42 + STONE as u8, 3);
    collect_step(&mut ctx, SLOT);
    assert_eq!((phase(&ctx, u), u.frame(&ctx)), ((1, 10), 0));

    // A full one starts too, wherever it is.
    u.set_phase(&mut ctx, 0);
    u.set_frame(&mut ctx, 5);
    u.set_tile_7e(&mut ctx, FAR);
    give(&mut ctx, u, STONE, 4);
    collect_step(&mut ctx, SLOT);
    assert_eq!((phase(&ctx, u), u.frame(&ctx)), ((1, 10), 0));
}

#[test]
fn collector_without_markers_looks_near_its_first_tile_or_goes_back() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 2, 0, STONE);
    set_class(&mut ctx, HERE + 3, 0x42 + STONE as u8, 2);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.tile_7e(&ctx), u.phase(&ctx), u.state(&ctx)), (HERE + 3, 0, BUSY));

    // None within five tiles: sent to the tile it came from.
    set_class(&mut ctx, HERE + 3, 0, 0);
    u.set_tile_7e(&mut ctx, HERE);
    u.set_tile_7c(&mut ctx, FAR);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx)), (2, FAR));
}

/// Markers of `goods` on the tiles up to five away from `tile`.
fn field(ctx: &mut Ctx, tile: u16, goods: u16) {
    for y in -5i32..=5 {
        for x in -5i32..=5 {
            set_class(ctx, (tile as i32 + y * 0x100 + x) as u16, 0x42 + goods as u8, 4);
        }
    }
}

#[test]
fn collector_takes_a_marker_every_ten_ticks_and_moves_on() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 2, 1, STONE);
    field(&mut ctx, HERE, STONE);
    u.set_byte_8b(&mut ctx, 2);
    collect_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u), u.byte_8b(&ctx)), (vec![], 1));
    collect_step(&mut ctx, SLOT);
    assert_eq!(load(&ctx, u), [(2, STONE)]);
    assert_eq!(class(&ctx, HERE), (0x42 + STONE as u8, 3), "one marker less on the tile");
    assert_eq!((u.phase(&ctx), u.frame(&ctx)), (0, 0));
    // A scattered tile near by to continue on.
    let (x, y) = (u.tile_7e(&ctx) % 0x100, u.tile_7e(&ctx) / 0x100);
    assert!((HERE % 0x100).abs_diff(x) <= 7 && (HERE / 0x100).abs_diff(y) <= 7);
    assert_eq!(class(&ctx, u.tile_7e(&ctx)).0, 0x42 + STONE as u8);
}

#[test]
fn collector_that_fills_up_or_finds_no_more_heads_for_its_target() {
    for (kept, full) in [(3u32, true), (0, false)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = collector(&mut ctx, 2, 1, STONE);
        to_building(&mut ctx, u);
        if full {
            field(&mut ctx, HERE, STONE);
        } else {
            set_class(&mut ctx, HERE, 0x42 + STONE as u8, 1);
        }
        give(&mut ctx, u, STONE, kept);
        u.set_byte_8b(&mut ctx, 1);
        u.set_order_target(&mut ctx, NONE);
        collect_step(&mut ctx, SLOT);
        assert_eq!(load(&ctx, u).len() as u32, kept + 1);
        assert_eq!((u.phase(&ctx), u.order_target(&ctx), u.tile_7e(&ctx)), (2, B, HOUSE));
    }
}

#[test]
fn a_full_collector_heads_for_its_target() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 2, 1, STONE);
    give(&mut ctx, u, STONE, 4);
    to_unit(&mut ctx, u, FAR);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, FAR));

    // A building target that is none: sent to tile 0.
    u.set_phase(&mut ctx, 1);
    u.set_dest_mode(&mut ctx, 2);
    u.set_dest(&mut ctx, NONE);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx), u.order_target(&ctx)), (2, 0, NONE));

    u.set_phase(&mut ctx, 1);
    u.set_dest_mode(&mut ctx, 0);
    u.set_tile_7e(&mut ctx, HERE);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (1, HERE));
}

#[test]
fn collector_leaves_a_building_in_state_three() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 2, 2, STONE);
    let h = to_building(&mut ctx, u);
    h.set_state(&mut ctx, 3);
    u.set_tile_7e(&mut ctx, FAR);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx)), (2, FAR));

    // In phase 3 too, but the counter still runs.
    u.set_state(&mut ctx, BUSY);
    u.set_phase(&mut ctx, 3);
    u.set_byte_8b(&mut ctx, 5);
    u.set_order_target(&mut ctx, B);
    u.set_tile_7e(&mut ctx, FAR);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.byte_8b(&ctx)), (2, 4));
}

#[test]
fn collector_arrives_at_a_building_at_rest() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 2, 2, STONE);
    to_building(&mut ctx, u);
    on_the_way(&mut ctx, u, HOUSE);
    collect_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u));
    u.set_tile(&mut ctx, HOUSE - 1);
    u.set_offset_y(&mut ctx, 1);
    on_the_way(&mut ctx, u, HOUSE);
    collect_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u), "between two tiles");
    u.set_offset_y(&mut ctx, 0);
    collect_step(&mut ctx, SLOT);
    assert_eq!(phase(&ctx, u), (3, 10));
}

#[test]
fn collector_for_a_unit_finds_a_free_tile_for_its_goods() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 2, 2, STONE);
    to_unit(&mut ctx, u, FAR);
    on_the_way(&mut ctx, u, HERE + 1);
    collect_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u));
    u.set_tile_7e(&mut ctx, HERE);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.tile_7e(&ctx), u.phase(&ctx)), (FAR, 2));
    to_unit(&mut ctx, u, HERE + 4);
    u.set_tile_7e(&mut ctx, HERE);
    collect_step(&mut ctx, SLOT);
    assert_eq!(phase(&ctx, u), (3, 10));
    u.set_phase(&mut ctx, 2);
    set_class(&mut ctx, HERE, 0x1c, 1);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, HERE + 4));
    fill_class(&mut ctx, 0x1c);
    u.set_tile_7e(&mut ctx, HERE);
    collect_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, HERE));
}

#[test]
fn collector_hands_the_goods_over() {
    let mut b = town();
    let mut ctx = b.ctx();
    stock_up(&mut ctx, HUMAN, 0, 0, 0);
    let u = collector(&mut ctx, 2, 3, STONE);
    let h = to_building(&mut ctx, u);
    h.set_state(&mut ctx, 2);
    give(&mut ctx, u, STONE, 2);
    u.set_byte_8b(&mut ctx, 2);
    collect_step(&mut ctx, SLOT);
    assert_eq!(load(&ctx, u).len(), 2);
    collect_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u), stocks(&ctx, HUMAN), u.byte_8b(&ctx)), (vec![(2, STONE)], (0, 1, 0), 10));

    to_unit(&mut ctx, u, FAR);
    u.set_byte_8b(&mut ctx, 1);
    collect_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u), class(&ctx, HERE), u.byte_8b(&ctx)), (vec![], (0x42 + STONE as u8, 1), 10));

    give(&mut ctx, u, STONE, 1);
    u.set_dest_mode(&mut ctx, 0);
    u.set_byte_8b(&mut ctx, 1);
    collect_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u), u.byte_8b(&ctx)), (vec![(2, STONE)], 10), "no target: keeps the load");
}

#[test]
fn an_emptied_collector_goes_back_to_work_or_idle() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 2, 3, STONE);
    let again = |ctx: &mut Ctx, u: Unit, work: u16| {
        u.set_phase(ctx, 3);
        u.set_state(ctx, BUSY);
        u.set_work_tile(ctx, work);
        u.set_tile_7e(ctx, HERE);
        u.set_byte_8b(ctx, 1);
        collect_step(ctx, SLOT);
    };
    set_class(&mut ctx, HERE + 2, 0x42 + STONE as u8, 1);
    u.set_dest(&mut ctx, FAR);
    again(&mut ctx, u, HERE);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.state(&ctx)), (0, HERE + 2, BUSY));

    // The only marker is the goal itself: it waits.
    u.set_dest(&mut ctx, HERE + 2);
    again(&mut ctx, u, HERE);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.state(&ctx)), (3, HERE, BUSY));

    set_class(&mut ctx, HERE + 2, 0, 0);
    again(&mut ctx, u, HERE);
    assert_eq!(u.state(&ctx), 7, "nothing left near");
    again(&mut ctx, u, NONE);
    assert_eq!(u.state(&ctx), 7, "no first tile");
}

/// A two by two carrier of type 0xb bound for a building.
fn big(ctx: &mut Ctx, phase: u8) -> (Unit, Building) {
    let u = collector(ctx, 0xb, phase, STONE);
    let h = to_building(ctx, u);
    u.set_order_target(ctx, B);
    (u, h)
}

#[test]
fn small_types_and_carriers_bound_for_a_unit_collect() {
    for (kind, mode) in [(2u8, 2u8), (0xb, 1), (0x11, 1), (0x12, 2)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = collector(&mut ctx, kind, 0, STONE);
        u.set_dest_mode(&mut ctx, mode);
        set_class(&mut ctx, HERE + 8, 0x42 + STONE as u8, 1);
        u.set_tile_7c(&mut ctx, FAR);
        carrier_step(&mut ctx, SLOT);
        assert_eq!((u.state(&ctx), u.tile_7e(&ctx)), (2, FAR), "five tiles only, then back");
    }
}

#[test]
fn big_carrier_looks_ten_tiles_and_starts_on_its_markers() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (u, _) = big(&mut ctx, 0);
    on_the_way(&mut ctx, u, FAR);
    carrier_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u));

    u.set_tile_7e(&mut ctx, HERE);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.tile_7e(&ctx), u.state(&ctx)), (HERE, BUSY), "nothing anywhere: it stays");
    set_class(&mut ctx, HERE + 8, 0x42 + STONE as u8, 1);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.tile_7e(&ctx), u.phase(&ctx)), (HERE + 8, 0));

    u.set_tile_7e(&mut ctx, HERE);
    set_class(&mut ctx, HERE, 0x42 + STONE as u8, 1);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((phase(&ctx, u), u.frame(&ctx)), ((1, 10), 0));
}

#[test]
fn big_carrier_takes_markers_then_starts_the_buildings_training() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (u, h) = big(&mut ctx, 1);
    field(&mut ctx, HERE, STONE);
    u.set_byte_8b(&mut ctx, 2);
    carrier_step(&mut ctx, SLOT);
    assert_eq!(load(&ctx, u), []);
    carrier_step(&mut ctx, SLOT);
    assert_eq!(load(&ctx, u), [(2, STONE)]);
    assert_eq!((u.phase(&ctx), u.frame(&ctx)), (0, 0));
    assert_eq!(class(&ctx, u.tile_7e(&ctx)).0, 0x42 + STONE as u8);
    assert_eq!(h.training_active(&ctx), 0);

    // Full.
    u.set_phase(&mut ctx, 1);
    give(&mut ctx, u, STONE, 3);
    u.set_order_target(&mut ctx, NONE);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.order_target(&ctx), h.training_active(&ctx)), (2, B, 1));
    // Two columns right and a row above the centre of the building.
    assert_eq!(u.tile_7e(&ctx), HOUSE + 0x101 - 0xfe);
}

#[test]
fn big_carrier_with_no_more_markers_leaves_for_its_target() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (u, h) = big(&mut ctx, 1);
    set_class(&mut ctx, HERE, 0x42 + STONE as u8, 1);
    u.set_byte_8b(&mut ctx, 1);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), load(&ctx, u).len(), h.training_active(&ctx)), (2, 1, 1));

    // No building: back to where it came from, still in phase 1.
    u.set_phase(&mut ctx, 1);
    u.set_dest(&mut ctx, NONE);
    u.set_tile_7c(&mut ctx, FAR);
    u.set_byte_8b(&mut ctx, 1);
    give(&mut ctx, u, STONE, 3);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.order_target(&ctx)), (1, FAR, NONE));

    // For a unit, its tile.
    u.set_dest_mode(&mut ctx, 1);
    u.set_dest(&mut ctx, FAR);
    u.set_phase(&mut ctx, 1);
    // Mode 1 goes through the collecting step.
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, FAR));

    u.set_dest_mode(&mut ctx, 0);
    u.set_phase(&mut ctx, 1);
    u.set_tile_7e(&mut ctx, HERE);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (1, HERE));
}

#[test]
fn big_carrier_waits_at_the_building_until_it_is_charged() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (u, h) = big(&mut ctx, 2);
    on_the_way(&mut ctx, u, FAR);
    carrier_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u));
    u.set_tile_7e(&mut ctx, HERE);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((phase(&ctx, u), u.facing_want(&ctx)), ((3, 10), 9));

    u.set_facing(&mut ctx, 1);
    u.set_turn_delay(&mut ctx, 2);
    for _ in 0..200 {
        if u.facing(&ctx) != 9 {
            carrier_step(&mut ctx, SLOT);
        }
    }
    assert_eq!((u.facing(&ctx), u.phase(&ctx)), (9, 3), "turns round first");
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), h.level_rising(&ctx)), (3, 1), "not charged yet");
    h.set_level(&mut ctx, 0xf);
    carrier_step(&mut ctx, SLOT);
    assert_eq!(phase(&ctx, u), (4, 0x32));
}

#[test]
fn big_carrier_hands_over_to_the_building_and_goes_back() {
    let mut b = town();
    let mut ctx = b.ctx();
    stock_up(&mut ctx, HUMAN, 0, 0, 0);
    let (u, h) = big(&mut ctx, 4);
    h.set_state(&mut ctx, 2);
    h.set_training_active(&mut ctx, 1);
    h.set_level_rising(&mut ctx, 1);
    u.set_work_tile(&mut ctx, FAR);
    give(&mut ctx, u, STONE, 1);
    u.set_byte_8b(&mut ctx, 2);
    carrier_step(&mut ctx, SLOT);
    assert_eq!(load(&ctx, u).len(), 1);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((load(&ctx, u), stocks(&ctx, HUMAN), u.byte_8b(&ctx)), (vec![], (0, 1, 0), 0x32));
    assert_eq!(h.training_active(&ctx), 1);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((h.training_active(&ctx), h.level_rising(&ctx)), (0, 0));
    assert_eq!((u.phase(&ctx), u.order_target(&ctx), u.tile_7e(&ctx)), (0, NONE, FAR));
}

#[test]
fn big_carrier_of_a_unit_target_turns_and_hands_over_at_once() {
    // Modes other than 1 and 2 run the carrier's own phases without a building.
    let mut b = town();
    let mut ctx = b.ctx();
    let u = collector(&mut ctx, 0xb, 2, STONE);
    u.set_dest_mode(&mut ctx, 0);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((phase(&ctx, u), u.facing_want(&ctx)), ((3, 10), 0));
    carrier_step(&mut ctx, SLOT);
    assert_eq!(phase(&ctx, u), (4, 10));
    give(&mut ctx, u, STONE, 2);
    u.set_byte_8b(&mut ctx, 1);
    carrier_step(&mut ctx, SLOT);
    // One piece is taken off and the group action puts the rest down: the first one is gone.
    assert_eq!((load(&ctx, u), class(&ctx, HERE), u.byte_8b(&ctx)), (vec![], (0x42 + STONE as u8, 1), 10));
    u.set_work_tile(&mut ctx, FAR);
    carrier_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (0, FAR));
    assert_eq!(unit(&ctx, SLOT as u32).order_target(&ctx), NONE);
}
