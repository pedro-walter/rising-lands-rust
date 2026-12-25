use super::*;
use crate::layout::buildings::CLAN_BUILDING;
use crate::layout::map::{RECORD_FIELD, TILE_IMAGES_PTR, VIEW_H, VIEW_W};
use crate::layout::sprites::{DEFAULT_TABLE, SCREEN_BUFFER, SCREEN_STRIDE};
use crate::layout::units::{LIST_OWNER, UNITS_PTR, Unit, UnitStats};
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::port::testing::{FlatBackend, SCREEN, sprite_screen};

const UNITS: u32 = 0x0080_0000;

fn setup(ctx: &mut Ctx) {
    sprite_screen(ctx, 0x1e00..0x2b00);
    UNITS_PTR.set(ctx, UNITS);
    ctx.wr16(VIEW_LIMITS, 800);
    ctx.wr16(VIEW_LIMITS + 2, 600);
    crate::layout::video::BLOCK_B.set(ctx, 0x00a0_0000);
}

fn pixel(ctx: &Ctx, x: u32, y: u32) -> u8 {
    ctx.rd8(SCREEN + y * 800 + x)
}

#[test]
fn info_panel_draws_a_box_for_units_and_ignores_other_modes() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    crate::players::alloc_players(&mut ctx);
    setup(&mut ctx);
    VIDEO_WORD.set(&mut ctx, 3);
    VIDEO_BYTE.set(&mut ctx, 2);
    draw_info_panel(&mut ctx);
    assert_eq!(pixel(&ctx, 250, 150), 0);
    VIDEO_BYTE.set(&mut ctx, 1);
    VIDEO_WORD.set(&mut ctx, 0xffff);
    draw_info_panel(&mut ctx);
    assert_eq!(pixel(&ctx, 250, 150), 0);
    VIDEO_WORD.set(&mut ctx, 3);
    let rec = Unit::from_addr(UNITS).offset(3);
    // Every value of the byte at +2, with the owners, modes and the other switches varied.
    for t2 in 0..0x16u8 {
        for (owner, kind) in [(0u8, 4u8), (1, 0xe), (2, 1), (3, 5), (200, 4), (4, 0x10)] {
            rec.set_owner(&mut ctx, owner);
            rec.set_kind(&mut ctx, kind);
            rec.set_state(&mut ctx, t2);
            let m = t2 % 8;
            rec.set_order_state(&mut ctx, m);
            rec.set_phase(&mut ctx, t2 % 5);
            rec.set_attack_phase(&mut ctx, t2 % 5);
            rec.set_flags_dc(&mut ctx, 0xff);
            draw_info_panel(&mut ctx);
        }
    }
    // The outline of the 300 by 300 box, in colour 1.
    assert_eq!(pixel(&ctx, 250, 150), 1);
    VIDEO_BYTE.set(&mut ctx, 3);
    draw_info_panel(&mut ctx);
}

#[test]
fn step_box_waits_for_the_limit_and_restores_the_view_limits() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    draw_step_box(&mut ctx, 10, 20);
    assert_eq!(STEP_BOX_SHOWN.get(&ctx), 0);
    for (i, c) in b"KEY\0".iter().enumerate() {
        ctx.wr8(0x0090_0000 + i as u32, *c);
    }
    STEP_KEY.set(&mut ctx, 0x0090_0000);
    STEP_LIMIT.set(&mut ctx, 5);
    STEP_COUNT.set(&mut ctx, 4);
    draw_step_box(&mut ctx, 10, 20);
    assert_eq!(STEP_BOX_SHOWN.get(&ctx), 0);
    STEP_COUNT.set(&mut ctx, 5);
    STEP_VALUE.set(&mut ctx, 0xffff);
    draw_step_box(&mut ctx, 10, 20);
    assert_eq!(STEP_BOX_SHOWN.get(&ctx), 1);
    assert_eq!(ctx.rd16(VIEW_LIMITS), 800);
    STEP_VALUE.set(&mut ctx, 12);
    ctx.wr16(VIEW_LIMITS, 0x280);
    VIEW_H.set(&mut ctx, 10);
    draw_step_box(&mut ctx, 10, 400);
    assert_eq!((ctx.rd16(VIEW_LIMITS), ctx.rd16(VIEW_LIMITS + 2)), (0x280, 600));
}

#[test]
fn unit_row_draws_bars_markers_ranks_and_pips() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let rec = Unit::from_addr(UNITS).offset(3);
    for kind in 0u8..26 {
        UnitStats::at(kind as u32).set_max_health(&mut ctx, 100);
    }
    LIST_OWNER.set(&mut ctx, 1);
    // Another owner draws nothing.
    rec.set_owner(&mut ctx, 2);
    draw_unit_row(&mut ctx, 100, 100, 3);
    assert_eq!(pixel(&ctx, 100, 100), 0);
    for (owner, kind, w74, ba, tick) in
        [(1u8, 0xeu8, 50u16, 0u8, 0u32), (1, 0x10, 10, 1, 5), (1, 0x10, 10, 1, 4), (1, 0, 100, 0, 0), (1, 9, 5, 1, 3)]
    {
        crate::layout::TICK_COUNTER.set(&mut ctx, tick);
        rec.set_owner(&mut ctx, owner);
        rec.set_kind(&mut ctx, kind);
        rec.set_rations(&mut ctx, 7);
        rec.set_full_rations(&mut ctx, 7);
        rec.set_hunger(&mut ctx, w74);
        rec.set_health(&mut ctx, 40);
        rec.set_byte_ba(&mut ctx, ba);
        rec.set_rank_value(&mut ctx, 0x40);
        rec.set_byte_da(&mut ctx, 3);
        draw_unit_row(&mut ctx, 100, 100, 3);
    }
    // Owner 200 marks use the plain sprite.
    rec.set_owner(&mut ctx, 200);
    LIST_OWNER.set(&mut ctx, 200);
    rec.set_hunger(&mut ctx, 4);
    draw_unit_row(&mut ctx, 100, 100, 3);
}

#[test]
fn view_tiles_copy_the_sprite_of_each_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    SCREEN_STRIDE.set(&mut ctx, 800);
    SCREEN_BUFFER.set(&mut ctx, SCREEN);
    VIEW_W.set(&mut ctx, 4);
    VIEW_H.set(&mut ctx, 3);
    VIEW_OFFSET_BYTE.set(&mut ctx, 0);
    TILE_IMAGES_PTR.set(&mut ctx, 0x0090_0000);
    RECORD_FIELD.set(&mut ctx, 0x00a0_0000);
    for i in 0..0x400u32 {
        ctx.wr16(0x0090_0000 + i * 2, 1 + (i % 3) as u16);
    }
    for s in 0..4u32 {
        let rec = 0x00b0_0000 + s * 0x10;
        ctx.wr32(0x00a0_0000 + s * 4, rec);
        ctx.wr32(rec + 8, 0x00c0_0000 + s * 0x400);
        for i in 0..0x400 {
            ctx.wr8(0x00c0_0000 + s * 0x400 + i, 0x10 + s as u8);
        }
    }
    crate::map::view::draw_view_tiles(&mut ctx, 0, 0);
    // A 4 by 3 tile view: every one of its 32 by 32 pixels is copied from a tile sprite (the
    // sprites' pixels are 0x10-0x13), and nothing outside it.
    let d = crate::port::testing::drawn(&ctx);
    assert_eq!(d.len(), 4 * 3 * 32 * 32);
    assert!(d.iter().all(|&(x, y, v)| x < 4 * 32 && y < 3 * 32 && (0x10..=0x13).contains(&v)));
    crate::port::testing::clear_screen(&mut ctx);
    VIEW_OFFSET_BYTE.set(&mut ctx, 1);
    crate::map::view::draw_view_tiles(&mut ctx, 5, 7);
    LIST_OWNER.set(&mut ctx, 0);
}

#[test]
fn slot_row_for_owner_picks_the_group_the_building_or_clears() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    LIST_OWNER.set(&mut ctx, 0);
    CLAN_BUILDING.set(&mut ctx, 0, 0xffff);
    crate::hud::view_marks::fill_slot_row_for_owner(&mut ctx);
    assert_eq!(crate::hud::view_marks::SLOT_ROW_MODE.get(&ctx), 0xff);
    assert_eq!(ctx.rd16(DEFAULT_TABLE), 0x29b1);
    assert_eq!(ctx.rd16(DEFAULT_TABLE + 2), 1);
    CLAN_BUILDING.set(&mut ctx, 0, 5);
    crate::hud::view_marks::fill_slot_row_for_owner(&mut ctx);
    assert_eq!(crate::hud::view_marks::SLOT_ROW_MODE.get(&ctx), 1);
    // One group on the list.
    let list = crate::layout::units::UnitList::at(0).addr;
    ctx.wr16(list, 1);
    ctx.wr16(list + 2, 3);
    crate::hud::view_marks::fill_slot_row_for_owner(&mut ctx);
    assert_eq!(crate::hud::view_marks::SLOT_ROW_MODE.get(&ctx), 0);
}
