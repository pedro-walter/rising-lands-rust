use super::*;
use crate::port::testing::FlatBackend;

const TABLE: u32 = 0x0064_0000;

fn setup(b: &mut FlatBackend) {
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, TABLE);
}

fn put(ctx: &mut Ctx, slot: u32, kind: u8, tile: u16) -> Unit {
    let r = Unit::from_addr(TABLE).offset(slot as i32);
    r.set_kind(ctx, kind);
    r.set_tile(ctx, tile);
    r.set_next_tile(ctx, tile);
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
    assert_eq!(covers_tile(&mut ctx, 1, 0x0505, 2), Unit::from_addr(TABLE).offset(1).addr & !0xff);
    Unit::from_addr(TABLE).offset(1).set_mode(&mut ctx, 0x32);
    assert_eq!(covers_tile_first(&mut ctx, 1, 0x0505, 1), Unit::from_addr(TABLE).offset(1).addr & !0xff);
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
    Unit::from_addr(TABLE).offset(2).set_offset_x(&mut ctx, 1);
    assert_eq!(footprint_contains(&mut ctx, 2, 0x0a05), 0);
}

#[test]
fn owner_selection_and_state() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let r = put(&mut ctx, 1, 0xb, 0x0101);
    put(&mut ctx, 2, 0, 0x0202);
    r.set_load_len(&mut ctx, 1);
    r.set_load_kinds(&mut ctx, 0, 1);
    r.set_load_values(&mut ctx, 0, 2);
    set_owner(&mut ctx, 1, 3);
    assert_eq!((r.owner(&ctx), Unit::from_addr(TABLE).offset(2).owner(&ctx)), (3, 3));
    SELECTED_UNIT.set(&mut ctx, 2);
    SELECTION_VALUE.set(&mut ctx, 9);
    set_tile_7e(&mut ctx, 2, 0x4444);
    assert_eq!(SELECTED_UNIT.get(&ctx), 0xffff);
    assert_eq!(SELECTION_VALUE.get(&ctx), 0);
    assert_eq!(Unit::from_addr(TABLE).offset(2).goal(&ctx), 0x4444);
    start_state_12(&mut ctx, 2, 0x5555);
    assert_eq!(
        (Unit::from_addr(TABLE).offset(2).state(&ctx), Unit::from_addr(TABLE).offset(2).work_tile(&ctx)),
        (0x12, 0x5555)
    );
    start_state_13(&mut ctx, 2, 1);
    assert_eq!(Unit::from_addr(TABLE).offset(2).state(&ctx), 0xd);
    assert_eq!(Unit::from_addr(TABLE).offset(2).goal(&ctx), 0x0101);
    assert!(is_active(&mut ctx, 2));
    Unit::from_addr(TABLE).offset(2).set_state(&mut ctx, 4);
    assert!(!is_active(&mut ctx, 2));
    set_fields_80(&mut ctx, 2, 1, 0x1234, 9);
    assert_eq!(Unit::from_addr(TABLE).offset(2).action_arg(&ctx), 9);
    set_pair_flag(&mut ctx, 2, 3);
    assert_eq!(ctx.rd8(KIND_PAIR_FLAGS + 2 * 26 + 3), 1);
}

#[test]
fn small_getters_and_frames() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let r = put(&mut ctx, 1, 0, 0x0101);
    r.set_byte_da(&mut ctx, 4);
    assert_eq!(byte_da(&mut ctx, 1), (TABLE & !0xff) | 4);
    inc_byte_da(&mut ctx, 1);
    inc_byte_da(&mut ctx, 1);
    assert_eq!(r.byte_da(&ctx), 5);
    assert_eq!(byte_da_is_5(&mut ctx, 1), 1);
    sub_byte_da(&mut ctx, 1, 2);
    assert_eq!(byte_da_is_5(&mut ctx, 1), 0);
    assert_eq!(member_list(&mut ctx, 1), r.load());
    assert_eq!(init_frame(&mut ctx, 1) & 0xff, 1);
    assert_eq!(r.frame(&ctx), 2);
    r.set_kind(&mut ctx, 0x1a);
    assert_eq!(init_frame(&mut ctx, 1), r.addr & !0xff);
    assert_eq!(kind_code(&mut ctx, 0xd), 5);
    assert!(is_type_a(&mut ctx, 0x19));
    assert!(!is_type_a(&mut ctx, 0x1a));
    assert_eq!(is_type_a_reg(&mut ctx, 0x1234_561a), 0x1234_5600);
    // Frame advance of a type 0 unit: it wraps after two steps.
    r.set_kind(&mut ctx, 0);
    r.set_frame_delay(&mut ctx, 2);
    r.set_frames(&mut ctx, 3);
    r.set_frame(&mut ctx, 2);
    advance_frame(&mut ctx, 1);
    assert_eq!((r.frame_ticks(&ctx), r.frame(&ctx)), (1, 2));
    advance_frame(&mut ctx, 1);
    assert_eq!((r.frame_ticks(&ctx), r.frame(&ctx)), (0, 0));
    r.set_kind(&mut ctx, 6);
    r.set_phase(&mut ctx, 1);
    r.set_frame(&mut ctx, 3);
    advance_frame_b(&mut ctx, 1);
    advance_frame_b(&mut ctx, 1);
    assert_eq!(r.frame(&ctx), 0);
    r.set_kind(&mut ctx, 5);
    r.set_frame(&mut ctx, 0);
    advance_frame_c(&mut ctx, 1);
    advance_frame_c(&mut ctx, 1);
    assert_eq!(r.frame(&ctx), 1);
}

#[test]
fn group_records_and_enemies() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    GROUP_TABLE.set(&mut ctx, 0x0065_0000);
    ctx.wr32(0x0065_0000 + 4, 0x0066_0000);
    assert_eq!(group_record(&mut ctx, 1, 2).address(), 0x0066_0000 + 0xd0);
    let r = put(&mut ctx, 1, 2, 0x0101);
    r.set_owner(&mut ctx, 1);
    assert_eq!(group_record_of(&mut ctx, 1).address(), 0x0066_0000 + 0xd0);
    assert_eq!(byte_98(&mut ctx, 1) & 0xff, 0);
    assert_eq!(byte_72(&mut ctx, 1) & 0xff, 0);
    // Clan 4 is everybody's enemy; equal clans and clan 200 are not.
    assert_eq!(is_enemy_of(&mut ctx, 1, 4) & 0xff, 1);
    assert_eq!(is_enemy_of(&mut ctx, 1, 1), 0);
    assert_eq!(is_enemy_of(&mut ctx, 1, 200), 0);
    r.set_owner(&mut ctx, 4);
    assert_eq!(is_enemy_of(&mut ctx, 1, 2), 1);
}

#[test]
fn near_tile_checks_the_nine_tiles_on_the_map() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let r = put(&mut ctx, 3, 1, 0x0000);
    r.set_state(&mut ctx, 7);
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
    r.set_state(&mut ctx, 7);
    r.set_order_state(&mut ctx, 9);
    SELECTED_UNIT.set(&mut ctx, 4);
    start_theft(&mut ctx, 4, 3, 2);
    assert_eq!(r.state(&ctx), 0x17);
    assert_eq!((r.waypoints(&ctx, 0), r.order_target(&ctx), r.order_state(&ctx)), (2, 3, 0));
    assert_eq!(SELECTED_UNIT.get(&ctx), 0xffff);
}
