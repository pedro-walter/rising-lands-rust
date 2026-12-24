use super::map_draw::*;
use crate::layout::TICK_COUNTER;
use crate::layout::map::{VIEW_H, VIEW_W};
use crate::layout::units::{LIST_OWNER, SHOW_ALL_ROWS, UNIT_ALWAYS_ROW, UNITS_PTR, Unit, UnitStats, unit};
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::port::testing::{FlatBackend, pixel, sprite_screen};
use crate::port::{Ctx, Mem};

const UNITS: u32 = 0x0080_0000;

fn setup(ctx: &mut Ctx) {
    sprite_screen(ctx, 0x1000..0x2c00);
    UNITS_PTR.set(ctx, UNITS);
    VIEW_W.set(ctx, 20);
    VIEW_H.set(ctx, 15);
    for i in 0..256 {
        SHAKE_TABLE.set(ctx, i, 7);
    }
    for kind in 0..28 {
        UnitStats::at(kind).set_max_health(ctx, 100);
    }
    UNIT_ALWAYS_ROW.set(ctx, 0xffff);
    LIST_OWNER.set(ctx, 1);
}

/// A unit in slot 3 of clan 1 with the given type.
fn put(ctx: &mut Ctx, kind: u8) -> Unit {
    let u = unit(ctx, 3);
    ctx.wr_bytes(u.addr, &[0; Unit::STRIDE as usize]);
    u.set_owner(ctx, 1);
    u.set_kind(ctx, kind);
    u.set_facing(ctx, 3);
    u.set_frame(ctx, 1);
    u.set_frames(ctx, 2);
    u.set_attack_frames(ctx, 4);
    u.set_health(ctx, 50);
    u
}

type Draw = fn(&mut Ctx, u16, u16, u16);
const DRAWS: [Draw; 4] = [draw_unit_full, draw_unit_alt, draw_unit_group, draw_unit_target];

#[test]
fn every_type_and_mode_draws_without_faulting() {
    // no-assert: a sweep over every type and mode for arithmetic panics (overflow, division) in debug builds; positions are checked by the tests below.
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    for draw in DRAWS {
        for kind in 0..0x1c {
            for flag in [0u8, 1] {
                for mode in 0..0xe {
                    for target in 0..4 {
                        let u = put(&mut ctx, kind);
                        u.set_list_flag(&mut ctx, flag);
                        u.set_phase(&mut ctx, mode);
                        u.set_dest_mode(&mut ctx, target);
                        u.set_site_kind(&mut ctx, 9);
                        u.set_waypoint_count(&mut ctx, 2);
                        u.set_waypoints(&mut ctx, 0, 0x0203);
                        u.set_waypoints(&mut ctx, 1, 0x1f40);
                        u.set_work_tile(&mut ctx, 0x0102);
                        u.set_dest(&mut ctx, 0x0304);
                        u.set_offset_x(&mut ctx, 0);
                        draw(&mut ctx, 300, 300, 3);
                    }
                }
            }
        }
    }
}

#[test]
fn selection_ring_target_markers_and_tile_list() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // Type 1 is class 1: the small ring at the position.
    let u = put(&mut ctx, 1);
    u.set_list_flag(&mut ctx, 1);
    draw_unit_full(&mut ctx, 100, 100, 3);
    assert_eq!(pixel(&ctx, 100, 100), 0x1e);
    // Type 3 is class 2: the big ring 0x20 up and left.
    let u = put(&mut ctx, 3);
    u.set_list_flag(&mut ctx, 1);
    draw_unit_full(&mut ctx, 200, 200, 3);
    assert_eq!(pixel(&ctx, 200 - 0x20, 200 - 0x20), 0x1f);
    // Target markers of mode 1: blinking at the word +0xb2 tile, steady at the word +0x80 tile.
    let u = put(&mut ctx, 1);
    u.set_list_flag(&mut ctx, 1);
    u.set_dest_mode(&mut ctx, 1);
    u.set_work_tile(&mut ctx, 0x0203);
    u.set_dest(&mut ctx, 0x0405);
    draw_unit_full(&mut ctx, 400, 400, 3);
    assert_eq!(pixel(&ctx, 3 * 32, 2 * 32), 0x43);
    assert_eq!(pixel(&ctx, 5 * 32, 4 * 32), 0x45);
    // The tile list of a type 0xe unit, in all four draws that have one.
    let u = put(&mut ctx, 0xe);
    u.set_list_flag(&mut ctx, 1);
    u.set_waypoint_count(&mut ctx, 1);
    u.set_waypoints(&mut ctx, 0, 0x0607);
    draw_unit_full(&mut ctx, 500, 100, 3);
    assert_eq!(pixel(&ctx, 7 * 32, 6 * 32), 0xcf);
    // The same markers of type 7 with byte +0xbe 9 for the group draw, and its ring.
    let u = put(&mut ctx, 7);
    u.set_list_flag(&mut ctx, 1);
    u.set_site_kind(&mut ctx, 9);
    u.set_waypoint_count(&mut ctx, 1);
    u.set_waypoints(&mut ctx, 0, 0x0809);
    draw_unit_group(&mut ctx, 600, 100, 3);
    assert_eq!(pixel(&ctx, 9 * 32, 8 * 32), 0xcf);
    // The target draw: mode 1, then 2 (the building centre) and 3 (the same tile again).
    let u = put(&mut ctx, 5);
    u.set_list_flag(&mut ctx, 1);
    u.set_dest_mode(&mut ctx, 3);
    u.set_work_tile(&mut ctx, 0x0a0b);
    draw_unit_target(&mut ctx, 100, 500, 3);
    assert_eq!(pixel(&ctx, 0xb * 32, 0xa * 32), 0x45);
}

#[test]
fn shake_moves_a_unit_that_is_walking() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let u = put(&mut ctx, 1);
    u.set_tile(&mut ctx, 5);
    u.set_offset_x(&mut ctx, 1);
    u.set_offset_y(&mut ctx, 1);
    u.set_shake(&mut ctx, 4);
    draw_unit_full(&mut ctx, 100, 100, 3);
    assert_eq!(SHAKE_INDEX.get(&ctx), 1);
    // Animation byte 5 shakes sideways.
    u.set_facing(&mut ctx, 5);
    draw_unit_full(&mut ctx, 100, 100, 3);
    assert_eq!(SHAKE_INDEX.get(&ctx), 2);
    // A unit standing on its tile does not.
    u.set_goal(&mut ctx, 5);
    draw_unit_full(&mut ctx, 100, 100, 3);
    assert_eq!(SHAKE_INDEX.get(&ctx), 2);
}

#[test]
fn health_and_rank_markers_of_other_clans_units() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    TICK_COUNTER.set(&mut ctx, 10);
    for (n, draw) in DRAWS.into_iter().enumerate() {
        // The group draws only know types 6 and 7.
        let u = put(&mut ctx, [0, 0, 7, 7][n]);
        u.set_owner(&mut ctx, 2);
        // Hurt and below 100 on an even fifth: the marker 8 left and 2 up of the row position.
        u.set_rations(&mut ctx, 9);
        u.set_full_rations(&mut ctx, 9);
        u.set_hunger(&mut ctx, 10);
        let x = 100 + 50 * n as u16;
        draw(&mut ctx, x, 100, 3);
        // The row position is the unit 9 above (type 0 draws a shadowed frame).
        let (mx, my) = (x as u32 - 8, 100 - 9 - 2);
        assert_eq!(pixel(&ctx, mx, my), 0x34, "draw {n}");
        // Ranked on a fifth tick: byte +0xaf over 0x20, drawn over the marker.
        u.set_byte_ba(&mut ctx, 1);
        u.set_rank_value(&mut ctx, 0x40);
        draw(&mut ctx, x, 100, 3);
        assert_eq!(pixel(&ctx, mx, my), 0x48, "draw {n}");
    }
    // A tinted marker for a unit of clan 4 with nothing under it, and a plain one for 0xc8.
    let u = put(&mut ctx, 0);
    u.set_owner(&mut ctx, 0xc8);
    u.set_rations(&mut ctx, 9);
    u.set_full_rations(&mut ctx, 9);
    u.set_hunger(&mut ctx, 10);
    draw_unit_alt(&mut ctx, 400, 300, 3);
    assert_eq!(pixel(&ctx, 400 - 8, 300 - 9 - 2), 0x34);
}

#[test]
fn group_row_for_the_viewing_clan_the_focus_and_the_show_all_flag() {
    use crate::port::testing::{clear_screen, drawn};
    // The group row is a block of pixels of value 2 (the one-pixel sprites of `setup`) beside the unit.
    let row = |ctx: &Ctx| drawn(ctx).iter().filter(|p| p.2 == 2).count() >= 16;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    for (n, draw) in DRAWS.into_iter().enumerate() {
        // The full and alternate draws give the row; the group and target draws never do.
        let rows = n < 2;
        // Own unit in a list: the row, so no health marker even when hurt.
        let u = put(&mut ctx, 0);
        u.set_list_flag(&mut ctx, 1);
        u.set_rations(&mut ctx, 9);
        u.set_full_rations(&mut ctx, 9);
        u.set_hunger(&mut ctx, 10);
        clear_screen(&mut ctx);
        draw(&mut ctx, 100, 100 + 50 * n as u16, 3);
        assert_eq!(row(&ctx), rows, "draw {n}: own unit in a list");
        assert!(!drawn(&ctx).is_empty(), "draw {n}");
        // The focused unit of another clan, not in a list.
        let u = put(&mut ctx, 0);
        u.set_owner(&mut ctx, 2);
        UNIT_ALWAYS_ROW.set(&mut ctx, 3);
        clear_screen(&mut ctx);
        draw(&mut ctx, 100, 100, 3);
        assert!(!row(&ctx), "draw {n}: focused unit of another clan");
        // The show-all flag gives the row to the viewing clan's unit outside a list.
        UNIT_ALWAYS_ROW.set(&mut ctx, 0xffff);
        SHOW_ALL_ROWS.set(&mut ctx, 1);
        u.set_owner(&mut ctx, 1);
        clear_screen(&mut ctx);
        draw(&mut ctx, 100, 100, 3);
        assert_eq!(row(&ctx), rows, "draw {n}: show-all flag");
        SHOW_ALL_ROWS.set(&mut ctx, 0);
    }
}

#[test]
fn the_dispatch_draws_by_action_state_without_faulting() {
    // no-assert: a sweep over every action state for arithmetic panics in debug builds.
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    for state in 0..0x20u8 {
        for kind in [1u8, 0x10] {
            for alt in [0u8, 1, 2, 4] {
                let u = put(&mut ctx, kind);
                u.set_state(&mut ctx, state);
                u.set_attack_phase(&mut ctx, alt);
                draw_unit_map(&mut ctx, 300, 300, 3);
            }
        }
    }
}
