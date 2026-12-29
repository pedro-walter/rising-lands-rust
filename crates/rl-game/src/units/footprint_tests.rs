use super::footprint::*;
use super::resume::resume_order;
use crate::layout::buildings::{Building, BuildingFootprint};
use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_CLASS_PTR, TILE_FLAGS_PTR, TILE_IMAGES_PTR, TILE_OCCUPANT_PTR};
use crate::layout::units::{UNITS_PTR, Unit, unit};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const TABLE: u32 = 0x0064_0000;
const OCC: u32 = 0x0070_0000;
const FLAGS: u32 = 0x0072_0000;
const IMAGES: u32 = 0x0074_0000;
const CLASS: u32 = 0x0078_0000;

fn setup(ctx: &mut Ctx) {
    UNITS_PTR.set(ctx, TABLE);
    TILE_OCCUPANT_PTR.set(ctx, OCC);
    TILE_FLAGS_PTR.set(ctx, FLAGS);
    TILE_IMAGES_PTR.set(ctx, IMAGES);
    TILE_CLASS_PTR.set(ctx, CLASS);
    MAP_WIDTH.set(ctx, 0x40);
    MAP_HEIGHT.set(ctx, 0x40);
    // Building types 2 and 3: one tile, set in their sequences.
    for (kind, seq) in [(2u32, 0x495c30u32), (3, 0x495c50)] {
        BuildingFootprint::at(kind).set_width(ctx, 1);
        BuildingFootprint::at(kind).set_height(ctx, 1);
        ctx.wr8(seq, 1);
    }
}

fn r(slot: u32) -> Unit {
    Unit::in_table(TABLE, slot as u32)
}

#[test]
fn occupy_and_vacate_mark_and_unmark_the_covered_tiles() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // The callee's entry ESP: a direct call reserves the return address.
    let sp = ctx.sp() - 4;
    unit(&ctx, 1).set_kind(&mut ctx, 0);
    occupy(&mut ctx, 1, 0x0505, 0x11, 0x22, 0x33, 0x44, 0x55);
    assert_eq!(ctx.rd8(FLAGS + 0x0505), 1);
    assert_eq!(ctx.rd16(OCC + 0x0505 * 2) & 0xc000, 0x4000);
    assert_eq!((ctx.rd32(sp - 4), ctx.rd32(sp - 0x14), ctx.rd32(sp - 0x20)), (0x11, 0x55, 0x442d1f));
    vacate(&mut ctx, 1, 0x0505, 0, 0, 0, 0, 0);
    assert_eq!((ctx.rd8(FLAGS + 0x0505), ctx.rd16(OCC + 0x0505 * 2)), (0, 0));
    assert_eq!(ctx.rd32(sp - 0x20), 0x442f16);

    unit(&ctx, 2).set_kind(&mut ctx, 3);
    occupy(&mut ctx, 2, 0x0808, 0, 0, 0, 0, 0);
    for t in [0x0808u32, 0x0807, 0x0707, 0x0708] {
        assert_eq!(ctx.rd8(FLAGS + t), 1, "{t:#x}");
        assert_ne!(ctx.rd16(OCC + t * 2), 0, "{t:#x}");
    }
    assert_eq!((ctx.rd32(sp - 0x18), ctx.rd32(sp - 0x1c)), (0x0707, 3));
    vacate(&mut ctx, 2, 0x0808, 0, 0, 0, 0, 0);
    for t in [0x0808u32, 0x0807, 0x0707, 0x0708] {
        assert_eq!((ctx.rd8(FLAGS + t), ctx.rd16(OCC + t * 2)), (0, 0), "{t:#x}");
    }

    unit(&ctx, 3).set_kind(&mut ctx, 0x10);
    occupy(&mut ctx, 3, 0x0a0a, 0, 0, 0, 0, 0);
    assert_eq!((ctx.rd8(FLAGS + 0x0909), ctx.rd32(sp - 0x1c)), (2, 0x442d36));
    vacate(&mut ctx, 3, 0x0a0a, 0, 0, 0, 0, 0);
    assert_eq!((ctx.rd8(FLAGS + 0x0909), ctx.rd32(sp - 0x1c)), (0, 0x442f2a));
    unit(&ctx, 3).set_kind(&mut ctx, 0x11);
    occupy(&mut ctx, 3, 0x0a0a, 0, 0, 0, 0, 0);
    assert_eq!(ctx.rd8(FLAGS + 0x0a0a), 2);
    vacate(&mut ctx, 3, 0x0a0a, 0, 0, 0, 0, 0);
    assert_eq!(ctx.rd8(FLAGS + 0x0a0a), 0);
    unit(&ctx, 3).set_kind(&mut ctx, 0x1a);
    occupy(&mut ctx, 3, 0x0a0a, 0, 0, 0, 0, 0);
    vacate(&mut ctx, 3, 0x0a0a, 0, 0, 0, 0, 0);
    assert_eq!(ctx.rd8(FLAGS + 0x0a0a), 0);
}

#[test]
fn neighbour_searches_take_the_first_free_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    assert_eq!(free_neighbour_flag1(&mut ctx, 1, 0x0505), 0x0404);
    assert_eq!(free_neighbour_by_mode(&mut ctx, 0, 1), 0x0000);
    ctx.wr8(FLAGS + 0x0404, 1);
    r(1).set_mode(&mut ctx, 1);
    assert_eq!(free_neighbour_by_mode(&mut ctx, 0x0505, 1), 0x0404);
    r(1).set_mode(&mut ctx, 0);
    assert_eq!(free_neighbour_by_mode(&mut ctx, 0x0505, 1), 0x0405);
    // Everything blocked, and off the map past the edge.
    for t in 0..0x4000u32 {
        ctx.wr8(FLAGS + t, 1);
    }
    assert_eq!(free_neighbour_flag1(&mut ctx, 1, 0x0505), 0xffff);
    assert_eq!(free_neighbour_flag1(&mut ctx, 1, 0x3f3f), 0xffff);
}

#[test]
fn ring_search_tries_columns_then_rows() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // The callee's entry ESP: a direct call reserves the return address.
    let sp = ctx.sp() - 4;
    ctx.wr16(sp - 0x1e, 0xaaaa);
    ctx.wr16(sp - 0x1a, 0xbbbb);
    assert_eq!(free_in_rings(&mut ctx, 0x0505, 1), 0xaaaa_0404);
    // Left column blocked: the right one.
    for y in 0..0x10u32 {
        ctx.wr8(FLAGS + y * 0x100 + 4, 1);
    }
    assert_eq!(free_in_rings(&mut ctx, 0x0505, 1), 0xbbbb_0406);
    // Both columns blocked at distance 1: the top row.
    for y in 0..0x10u32 {
        ctx.wr8(FLAGS + y * 0x100 + 6, 1);
    }
    assert_eq!(free_in_rings(&mut ctx, 0x0505, 1), 0x0405);
    ctx.wr8(FLAGS + 0x0405, 1);
    assert_eq!(free_in_rings(&mut ctx, 0x0505, 1), 0x0605);
    for t in 0..0x1000u32 {
        ctx.wr8(FLAGS + t, 1);
    }
    assert_eq!(free_in_rings(&mut ctx, 0x0000, 1), 0xffff);
}

#[test]
fn clan_unit_near_finds_an_owned_occupant_in_range() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    unit(&ctx, 5).set_owner(&mut ctx, 2);
    ctx.wr16(OCC + 0x0303 * 2, 0x4000 | 5 << 3);
    assert_eq!(clan_unit_near(&mut ctx, 2, 0x0202, 2) & 0xff, 1);
    assert_eq!(clan_unit_near(&mut ctx, 1, 0x0202, 2) & 0xff, 0);
    assert_eq!(clan_unit_near(&mut ctx, 2, 0x0808, 2) & 0xff, 0);
    // A square that runs past the right edge of the 256-tile rows.
    assert_eq!(clan_unit_near(&mut ctx, 2, 0x10fe, 3) & 0xff, 0);
}

#[test]
fn clear_line_walks_to_the_goal_or_stops_on_a_blocking_image() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    unit(&ctx, 1).set_next_tile(&mut ctx, 0x0202);
    unit(&ctx, 2).set_next_tile(&mut ctx, 0x0206);
    assert_eq!(clear_line(&mut ctx, 1, 5, 0x0505, 0) & 0xff, 1);
    assert_eq!(clear_line(&mut ctx, 1, 1, 2, 0) & 0xff, 1);
    assert_eq!(clear_line(&mut ctx, 1, 0, 0, 0x0602) & 0xff, 1);
    ctx.wr16(IMAGES + 0x0204 * 2, 0x1dd);
    assert_eq!(clear_line(&mut ctx, 1, 1, 2, 0) & 0xff, 0);
}

#[test]
fn building_searches_take_the_nearest_of_a_clan() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    for (id, kind, tile) in [(0u32, 2u8, 0x0808u16), (1, 3, 0x2020), (2, 2, 0x0404)] {
        let bl = Building::at(id);
        bl.set_kind(&mut ctx, kind);
        bl.set_tile(&mut ctx, tile);
        bl.set_state(&mut ctx, 5);
        bl.set_owner(&mut ctx, 1);
    }
    assert_eq!(nearest_building_in_range(&mut ctx, 0x0303, 0x20, 2, 1), 2);
    assert_eq!(nearest_building_in_range(&mut ctx, 0x0303, 1, 2, 1), 0xffff);
    assert_eq!(nearest_building_in_range(&mut ctx, 0x0303, 0x20, 2, 0), 0xffff);
    assert_eq!(nearest_store(&mut ctx, 0x0303, 1), 1);
    Building::at(1).set_state(&mut ctx, 0);
    assert_eq!(nearest_store(&mut ctx, 0x0303, 1), 2);
    assert_eq!(nearest_store(&mut ctx, 0x0303, 3), 0xffff);
}

#[test]
fn first_target_skips_friends_and_far_units() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let me = unit(&ctx, 0);
    me.set_owner(&mut ctx, 0);
    me.set_kind(&mut ctx, 1);
    me.set_tile(&mut ctx, 0x0505);
    me.set_range(&mut ctx, 3);
    for (slot, owner, kind, tile) in
        [(1u32, 0u8, 1u8, 0x0506u16), (2, 4, 0xa, 0x0506), (3, 4, 0x10, 0x0506), (4, 4, 1, 0x2020), (5, 4, 1, 0x0507)]
    {
        let u = unit(&ctx, slot);
        u.set_owner(&mut ctx, owner);
        u.set_kind(&mut ctx, kind);
        u.set_tile(&mut ctx, tile);
        u.set_state(&mut ctx, 7);
        u.set_on_map(&mut ctx, 1);
    }
    assert_eq!(first_target_in_range(&mut ctx, 0), 5);
    me.set_kind(&mut ctx, 2);
    assert_eq!(first_target_in_range(&mut ctx, 0), 3);
    me.set_range(&mut ctx, 0);
    assert_eq!(first_target_in_range(&mut ctx, 0), 0xffff);
}

/// Sets a word of a unit.
type SetWord = fn(Unit, &mut Ctx, u16);
/// Unit type, order word, fields poked (field, word) and the state expected (0xff: not checked).
type Case = (u8, u16, &'static [(SetWord, u16)], u8);

#[test]
fn resume_order_restores_each_saved_order() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let bl = Building::at(0);
    bl.set_kind(&mut ctx, 2);
    bl.set_tile(&mut ctx, 0x0808);
    unit(&ctx, 9).set_next_tile(&mut ctx, 0x0909);
    unit(&ctx, 9).set_tile(&mut ctx, 0x0909);
    let cases: [Case; 15] = [
        (0, 2, &[(|u, c, v| u.set_order_tile(c, v), 0x0303)], 2),
        (0, 5, &[(|u, c, v| u.set_work_tile(c, v), 0x0404), (|u, c, v| u.set_dest(c, v), 0x55)], 5),
        (7, 0xb, &[(|u, c, v| u.set_order_target(c, v), 0)], 0xf),
        (
            7,
            0xf,
            &[
                (|u, c, v| u.set_order_target(c, v), 0xffff),
                (|u, c, v| u.set_site_kind(c, v as u8), 2),
                (|u, c, v| u.set_work_tile(c, v), 0x1010),
            ],
            0xb,
        ),
        (6, 0xb, &[(|u, c, v| u.set_order_target(c, v), 9)], 0xf),
        (5, 0xb, &[], 0),
        (0, 1, &[(|u, c, v| u.set_target_mode(c, v as u8), 1), (|u, c, v| u.set_target(c, v), 9)], 0xff),
        (0, 0x11, &[(|u, c, v| u.set_action_arg(c, v), 7)], 0),
        (0, 0x12, &[(|u, c, v| u.set_work_tile(c, v), 0x0606)], 0x12),
        (0, 0x14, &[(|u, c, v| u.set_order_target(c, v), 0)], 0x14),
        (0, 0xd, &[(|u, c, v| u.set_order_target(c, v), 0xffff), (|u, c, v| u.set_target(c, v), 9)], 0xd),
        (0, 0xd, &[(|u, c, v| u.set_order_target(c, v), 0xffff), (|u, c, v| u.set_target(c, v), 0xffff)], 0),
        (0, 0x10, &[(|u, c, v| u.set_work_tile(c, v), 0x0707)], 0x10),
        (4, 0x18, &[(|u, c, v| u.set_target_mode(c, v as u8), 5), (|u, c, v| u.set_target(c, v), 9)], 0x18),
        (0, 0x13, &[(|u, c, v| u.set_next_tile(c, v), 0x0202)], 0xff),
    ];
    for (kind, order, fields, state) in cases {
        let u = r(1);
        u.wipe(&mut ctx);
        u.set_kind(&mut ctx, kind);
        for &(set, v) in fields {
            set(u, &mut ctx, v);
        }
        u.set_order(&mut ctx, order);
        resume_order(&mut ctx, 1);
        if state != 0xff {
            assert_eq!(u.state(&ctx), state, "order {order:#x}");
        }
    }
    let u = r(1);
    assert_eq!(u.action_arg(&ctx), 0);
    // A type 4 unit whose target is itself, and another type: back in state 2.
    for (kind, mode, target) in [(4u8, 1u16, 1u16), (3, 5, 9)] {
        u.wipe(&mut ctx);
        u.set_kind(&mut ctx, kind);
        u.set_target_mode(&mut ctx, mode as u8);
        u.set_target(&mut ctx, target);
        u.set_order(&mut ctx, 0x18);
        resume_order(&mut ctx, 1);
        assert_eq!(u.state(&ctx), 2);
    }
}

#[test]
fn buildings_are_stamped_on_and_lifted_off_the_map() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let fp = BuildingFootprint::at(2);
    fp.set_width(&mut ctx, 2);
    fp.set_height(&mut ctx, 2);
    fp.set_mask(&mut ctx, 0x0068_0000);
    ctx.wr_bytes(0x0068_0000, &[1, 0, 0, 1]);
    let bl = Building::at(3);
    bl.set_kind(&mut ctx, 2);
    bl.set_tile(&mut ctx, 0x0505);
    ctx.wr8(CLASS + 0x0606, 9);
    crate::buildings::placement::stamp_on_map(&mut ctx, 0x0505, 0x100, 3);
    assert_eq!((ctx.rd16(IMAGES + 0x0505 * 2), ctx.rd16(IMAGES + 0x0606 * 2)), (0x100, 0x103));
    assert_eq!((ctx.rd8(FLAGS + 0x0505), ctx.rd8(FLAGS + 0x0506), ctx.rd8(CLASS + 0x0606)), (1, 0, 0));
    crate::buildings::placement::lift_from_map(&mut ctx, 3);
}
