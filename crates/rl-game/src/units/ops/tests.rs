use super::*;
use crate::port::testing::FlatBackend;

const TABLE: u32 = 0x0064_0000;

fn setup(b: &mut FlatBackend) {
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, TABLE);
}

fn put(ctx: &mut Ctx, slot: u32, kind: u8, tile: u16) -> u32 {
    let r = TABLE + slot * 0x114;
    ctx.wr8(r + 1, kind);
    ctx.wr16(r + 8, tile);
    ctx.wr16(r + 0x7c, tile);
    r
}

/// Calls `in_rect_reg` with `y1` on the stack as the guest has it.
fn rect(ctx: &mut Ctx, slot: u16, x0: u16, x1: u16, y0: u16, y1: u16) -> u32 {
    let sp = ctx.sp();
    ctx.wr32(sp + 4, y1 as u32);
    in_rect_reg(ctx, slot, x0, x1, y0)
}

#[test]
fn covers_tile_single_and_extended() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    put(&mut ctx, 1, 0, 0x0505);
    put(&mut ctx, 2, 3, 0x0505);
    put(&mut ctx, 3, 0x1a, 0x0101);
    assert_eq!(covers_tile(&mut ctx, 1, 0x0505, 0) & 0xff, 1);
    assert_eq!(covers_tile(&mut ctx, 1, 0x0504, 0) & 0xff, 0);
    assert_eq!(covers_tile(&mut ctx, 2, 0x0504, 0) & 0xff, 1);
    assert_eq!(covers_tile(&mut ctx, 2, 0x0404, 0) & 0xff, 1);
    assert_eq!(covers_tile(&mut ctx, 2, 0x0506, 0) & 0xff, 0);
    assert_eq!(covers_tile(&mut ctx, 3, 0x7777, 0) & 0xff, 1);
    assert_eq!(covers_tile_first(&mut ctx, 2, 0x0404, 0) & 0xff, 1);
    assert_eq!(covers_tile_first(&mut ctx, 1, 0x0504, 0) & 0xff, 0);
    assert_eq!(covers_tile_first(&mut ctx, 3, 0x7777, 0) & 0xff, 1);
    // Mode 2 filters units whose mode byte is zero.
    assert_eq!(covers_tile(&mut ctx, 1, 0x0505, 2), (TABLE + 0x114) & !0xff);
    ctx.wr8(TABLE + 0x114 + 0xab, 0x32);
    assert_eq!(covers_tile_first(&mut ctx, 1, 0x0505, 1), (TABLE + 0x114) & !0xff);
    assert_eq!(covers_tile_first(&mut ctx, 1, 0x0505, 2) & 0xff, 1);
}

#[test]
fn rectangle_and_footprint() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    put(&mut ctx, 1, 0, 0x0a05);
    put(&mut ctx, 2, 3, 0x0a05);
    assert_eq!(rect(&mut ctx, 1, 4, 6, 9, 11) & 0xff, 1);
    assert_eq!(rect(&mut ctx, 1, 6, 7, 9, 11) & 0xff, 0);
    // The extended type is also found through its neighbour tile.
    assert_eq!(rect(&mut ctx, 2, 4, 4, 9, 9) & 0xff, 1);
    assert_eq!(rect(&mut ctx, 2, 8, 9, 9, 9) & 0xff, 0);
    put(&mut ctx, 3, 0x1a, 0);
    assert_eq!(rect(&mut ctx, 3, 0, 0, 0, 0), (3 * 0x45) & !0xff);
    assert_eq!(footprint_contains(&mut ctx, 1, 0x0a05) & 0xff, 1);
    assert_eq!(footprint_contains(&mut ctx, 1, 0x0a06) & 0xff, 1);
    assert_eq!(footprint_contains(&mut ctx, 1, 0x0a07) & 0xff, 0);
    // A single tile covers its 3 by 3 neighbourhood, the extended types a 4 by 4 block.
    let hits: Vec<u16> = (0..0x1000u16).filter(|&t| footprint_contains(&mut ctx, 1, t) & 0xff == 1).collect();
    assert_eq!(hits.len(), 9);
    let hits: Vec<u16> = (0..0x1000u16).filter(|&t| footprint_contains(&mut ctx, 2, t) & 0xff == 1).collect();
    assert_eq!(hits.len(), 16);
    assert_eq!((hits[0], hits[15]), (0x0803, 0x0b06));
    ctx.wr8(TABLE + 2 * 0x114 + 0x86, 1);
    assert_eq!(footprint_contains(&mut ctx, 2, 0x0a05), 0);
}

#[test]
fn owner_selection_and_state() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let r = put(&mut ctx, 1, 0xb, 0x0101);
    put(&mut ctx, 2, 0, 0x0202);
    ctx.wr16(r + 10, 1);
    ctx.wr8(r + 0x4c, 1);
    ctx.wr16(r + 0x10, 2);
    set_owner(&mut ctx, 1, 3);
    assert_eq!((ctx.rd8(r), ctx.rd8(TABLE + 2 * 0x114)), (3, 3));
    SELECTED_UNIT.set(&mut ctx, 2);
    SELECTION_VALUE.set(&mut ctx, 9);
    set_tile_7e(&mut ctx, 2, 0x4444);
    assert_eq!(SELECTED_UNIT.get(&ctx), 0xffff);
    assert_eq!(SELECTION_VALUE.get(&ctx), 0);
    assert_eq!(ctx.rd16(TABLE + 2 * 0x114 + 0x7e), 0x4444);
    start_state_12(&mut ctx, 2, 0x5555);
    assert_eq!((ctx.rd8(TABLE + 2 * 0x114 + 2), ctx.rd16(TABLE + 2 * 0x114 + 0xb2)), (0x12, 0x5555));
    start_state_13(&mut ctx, 2, 1);
    assert_eq!(ctx.rd8(TABLE + 2 * 0x114 + 2), 0xd);
    assert_eq!(ctx.rd16(TABLE + 2 * 0x114 + 0x7e), 0x0101);
    assert!(is_active(&mut ctx, 2));
    ctx.wr8(TABLE + 2 * 0x114 + 2, 4);
    assert!(!is_active(&mut ctx, 2));
    set_fields_80(&mut ctx, 2, 1, 0x1234, 9);
    assert_eq!(ctx.rd16(TABLE + 2 * 0x114 + 0x84), 9);
    set_pair_flag(&mut ctx, 2, 3);
    assert_eq!(ctx.rd8(KIND_PAIR_FLAGS + 2 * 26 + 3), 1);
}

#[test]
fn small_getters_and_frames() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let r = put(&mut ctx, 1, 0, 0x0101);
    ctx.wr8(r + 0xda, 4);
    assert_eq!(byte_da(&mut ctx, 1), (TABLE & !0xff) | 4);
    inc_byte_da(&mut ctx, 1);
    inc_byte_da(&mut ctx, 1);
    assert_eq!(ctx.rd8(r + 0xda), 5);
    assert_eq!(byte_da_is_5(&mut ctx, 1), 1);
    sub_byte_da(&mut ctx, 1, 2);
    assert_eq!(byte_da_is_5(&mut ctx, 1), 0);
    assert_eq!(member_list(&mut ctx, 1), r + 0xa);
    assert_eq!(init_frame(&mut ctx, 1) & 0xff, 1);
    assert_eq!(ctx.rd8(r + 0xa4), 2);
    ctx.wr8(r + 1, 0x1a);
    assert_eq!(init_frame(&mut ctx, 1), r & !0xff);
    assert_eq!(kind_code(&mut ctx, 0xd), 5);
    assert!(is_type_a(&mut ctx, 0x19));
    assert!(!is_type_a(&mut ctx, 0x1a));
    assert_eq!(is_type_a_reg(&mut ctx, 0x1234_561a), 0x1234_5600);
    // Frame advance of a type 0 unit: it wraps after two steps.
    ctx.wr8(r + 1, 0);
    ctx.wr8(r + 0xa7, 2);
    ctx.wr8(r + 0xa5, 3);
    ctx.wr8(r + 0xa4, 2);
    advance_frame(&mut ctx, 1);
    assert_eq!((ctx.rd8(r + 0xa9), ctx.rd8(r + 0xa4)), (1, 2));
    advance_frame(&mut ctx, 1);
    assert_eq!((ctx.rd8(r + 0xa9), ctx.rd8(r + 0xa4)), (0, 0));
    ctx.wr8(r + 1, 6);
    ctx.wr8(r + 0x89, 1);
    ctx.wr8(r + 0xa4, 3);
    advance_frame_b(&mut ctx, 1);
    advance_frame_b(&mut ctx, 1);
    assert_eq!(ctx.rd8(r + 0xa4), 0);
    ctx.wr8(r + 1, 5);
    ctx.wr8(r + 0xa4, 0);
    advance_frame_c(&mut ctx, 1);
    advance_frame_c(&mut ctx, 1);
    assert_eq!(ctx.rd8(r + 0xa4), 1);
}

#[test]
fn group_records_and_enemies() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    GROUP_TABLE.set(&mut ctx, 0x0065_0000);
    ctx.wr32(0x0065_0000 + 4, 0x0066_0000);
    assert_eq!(group_record(&mut ctx, 1, 2), 0x0066_0000 + 0xd0);
    let r = put(&mut ctx, 1, 2, 0x0101);
    ctx.wr8(r, 1);
    assert_eq!(group_record_of(&mut ctx, 1), 0x0066_0000 + 0xd0);
    assert_eq!(byte_98(&mut ctx, 1) & 0xff, 0);
    assert_eq!(byte_72(&mut ctx, 1) & 0xff, 0);
    // Clan 4 is everybody's enemy; equal clans and clan 200 are not.
    assert_eq!(is_enemy_of(&mut ctx, 1, 4) & 0xff, 1);
    assert_eq!(is_enemy_of(&mut ctx, 1, 1), 0);
    assert_eq!(is_enemy_of(&mut ctx, 1, 200), 0);
    ctx.wr8(r, 4);
    assert_eq!(is_enemy_of(&mut ctx, 1, 2), 1);
}

#[test]
fn near_tile_checks_the_nine_tiles_on_the_map() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let r = put(&mut ctx, 3, 1, 0x0000);
    ctx.wr8(r + 2, 7);
    // The corner tile: its neighbours off the map are skipped, the tile itself matches.
    assert_eq!(near_tile_reg(&mut ctx, 3, 0x0101) & 0xff, 1);
    assert_eq!(near_tile_reg(&mut ctx, 3, 0x0000) & 0xff, 1);
    assert_eq!(near_tile_reg(&mut ctx, 3, 0x0202), 0);
}

#[test]
fn start_theft_sets_the_target_and_deselects() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let r = put(&mut ctx, 4, 0x12, 0x0505);
    ctx.wr8(r + 2, 7);
    ctx.wr8(r + 0x88, 9);
    SELECTED_UNIT.set(&mut ctx, 4);
    start_theft(&mut ctx, 4, 3, 2);
    assert_eq!(ctx.rd8(r + 2), 0x17);
    assert_eq!((ctx.rd16(r + 0xc4), ctx.rd16(r + 0xc0), ctx.rd8(r + 0x88)), (2, 3, 0));
    assert_eq!(SELECTED_UNIT.get(&ctx), 0xffff);
}
