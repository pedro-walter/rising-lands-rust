use super::state::*;
use crate::layout::sprites::{CLAN_TYPE_BYTES, UNIT_PAIR_WORDS};
use crate::layout::units::{UNITS_PTR, UnitStats};
use crate::port::Mem;
use crate::port::testing::FlatBackend;

const TABLE: u32 = 0x0064_0000;

fn setup(b: &mut FlatBackend) {
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, TABLE);
}

fn r(slot: u32) -> u32 {
    TABLE + slot * 0x114
}

#[test]
fn turn_step_32_moves_the_short_way_when_the_counter_expires() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    ctx.wr8(u + 1, 0xc);
    ctx.wr8(u + 0x93, 2);
    ctx.wr8(u + 0x94, 4);
    ctx.wr8(u + 0xda, 8);
    turn_step_32(&mut ctx, 1);
    assert_eq!((ctx.rd8(u + 0x96), ctx.rd8(u + 0x94)), (1, 4));
    turn_step_32(&mut ctx, 1);
    assert_eq!((ctx.rd8(u + 0x96), ctx.rd8(u + 0x94)), (0, 5));
    // Target far below: wraps backwards through 1 to 0x20.
    ctx.wr8(u + 0x94, 1);
    ctx.wr8(u + 0xda, 0x1c);
    ctx.wr8(u + 0x96, 1);
    turn_step_32(&mut ctx, 1);
    assert_eq!(ctx.rd8(u + 0x94), 0x20);
    // The other way round: going up past the end wraps to 1.
    ctx.wr8(u + 0x94, 0x1c);
    ctx.wr8(u + 0xda, 2);
    ctx.wr8(u + 0x96, 1);
    turn_step_32(&mut ctx, 1);
    assert_eq!(ctx.rd8(u + 0x94), 0x1d);
    ctx.wr8(u + 0x94, 0x20);
    ctx.wr8(u + 0xda, 3);
    ctx.wr8(u + 0x96, 1);
    turn_step_32(&mut ctx, 1);
    assert_eq!(ctx.rd8(u + 0x94), 1);
    // Other types and equal facings do nothing.
    ctx.wr8(u + 1, 3);
    ctx.wr8(u + 0x96, 7);
    turn_step_32(&mut ctx, 1);
    assert_eq!(ctx.rd8(u + 0x96), 7);
}

#[test]
fn turn_step_16_derives_the_target_and_turns() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(2);
    ctx.wr8(u + 1, 0xf);
    ctx.wr8(u + 0x93, 1);
    ctx.wr8(u + 0x90, 5);
    ctx.wr8(u + 0x91, 3);
    turn_step_16(&mut ctx, 2);
    assert_eq!(ctx.rd8(u + 0xda), 9);
    assert_eq!((ctx.rd8(u + 0x91), ctx.rd8(u + 0x92)), (4, 0));
    ctx.wr8(u + 0x90, 1);
    ctx.wr8(u + 0x91, 1);
    turn_step_16(&mut ctx, 2);
    assert_eq!(ctx.rd8(u + 0x91), 1);
    ctx.wr8(u + 0x90, 12);
    ctx.wr8(u + 0x91, 1);
    turn_step_16(&mut ctx, 2);
    assert_eq!(ctx.rd8(u + 0x91), 0x10);
}

#[test]
fn table_lookups_keep_the_upper_register_bytes() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    CLAN_TYPE_BYTES.set(&mut ctx, 0x0070_0000);
    ctx.wr32(0x0070_0000 + 8, 0x0071_0100);
    ctx.wr8(0x0071_0100 + 5, 0x42);
    assert_eq!(clan_type_byte(&mut ctx, 2, 5), 0x0071_0142);
    ctx.wr8(r(3) + 0xaf, 0xe0);
    assert_eq!(unit_rank_class(&mut ctx, 3), 0x0064_0007);
    ctx.wr16(UNIT_PAIR_WORDS + 2 * 52 + 3 * 2, 0xbeef);
    assert_eq!(pair_word(&mut ctx, 2, 3), 0xbeef);
    ctx.wr16(r(3) + 0x9a, 0x1234);
    assert_eq!(word_9a(&mut ctx, 3), 0x0064_1234);
    set_word_9a(&mut ctx, 3, 9);
    assert_eq!(ctx.rd16(r(3) + 0x9a), 9);
    set_facing(&mut ctx, 3, 6);
    assert_eq!((ctx.rd8(r(3) + 0x90), ctx.rd8(r(3) + 0x91)), (6, 6));
}

#[test]
fn set_mode_byte_by_mode() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    ctx.wr16(UnitStats::at(4).addr + 0x2e, 250);
    ctx.wr8(u + 1, 4);
    set_mode_byte(&mut ctx, 1, 1);
    assert_eq!(ctx.rd8(u + 0xf8), 2);
    set_mode_byte(&mut ctx, 1, 4);
    assert_eq!(ctx.rd8(u + 0xf8), 5);
    ctx.wr16(UnitStats::at(0).addr + 0x2e, 250);
    ctx.wr8(u + 1, 0);
    set_mode_byte(&mut ctx, 1, 1);
    assert_eq!(ctx.rd8(u + 0xf7), 1);
    set_mode_byte(&mut ctx, 1, 4);
    assert_eq!(ctx.rd8(u + 0xf8), 2);
    set_mode_byte(&mut ctx, 1, 2);
    set_mode_byte(&mut ctx, 1, 3);
    set_mode_byte(&mut ctx, 1, 9);
    assert_eq!((ctx.rd8(u + 0xf6), ctx.rd8(u + 0xf5)), (1, 1));
}

#[test]
fn step_offset_reads_the_per_type_table() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr16(0x4e2000, 0xffff);
    ctx.wr16(0x4e2002, 0xffff);
    ctx.wr16(0x496af0 + 4, 3);
    ctx.wr16(0x496af0 + 6, 0xfffe);
    ctx.wr16(0x496c50 + 3 * 4, 7);
    ctx.wr16(0x496c50 + 3 * 4 + 2, 8);
    step_offset(&mut ctx, 2, 4, 0x4e2000, 0x4e2002);
    assert_eq!((ctx.rd16(0x4e2000), ctx.rd16(0x4e2002)), (3, 0xfffe));
    step_offset(&mut ctx, 0xc, 4, 0x4e2000, 0x4e2002);
    assert_eq!((ctx.rd16(0x4e2000), ctx.rd16(0x4e2002)), (7, 8));
    step_offset(&mut ctx, 2, 0, 0x4e2000, 0x4e2002);
    assert_eq!(ctx.rd16(0x4e2000), 0);
    step_offset(&mut ctx, 5, 4, 0x4e2000, 0x4e2002);
    assert_eq!((ctx.rd16(0x4e2000), ctx.rd16(0x4e2002)), (0, 0));
}

#[test]
fn record_words_and_the_free_slot_scan() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    ctx.wr16(u + 0x74, 5);
    ctx.wr16(u + 0x76, 6);
    commit_word_76(&mut ctx, 1);
    assert_eq!((ctx.rd16(u + 0x74), ctx.rd16(u + 4)), (0, 6));
    ctx.wr8(u + 2, 0x17);
    ctx.wr16(u + 0x7e, 0x0102);
    save_state(&mut ctx, 1);
    assert_eq!((ctx.rd16(u + 0xa0), ctx.rd16(u + 0xa2)), (0x17, 0x0102));
    assert_eq!(type_compat_reg(&mut ctx, 0x1234_5602, 0x10), 0x1234_5601);
    assert_eq!(type_compat_reg(&mut ctx, 0x1234_5603, 0x10), 0x1234_5600);
    assert_eq!(type_compat_reg(&mut ctx, 0x1234_5603, 0x11), 0x1234_5600);
    assert_eq!(type_compat_reg(&mut ctx, 0x1234_5603, 0x3), 0x1234_5601);
    // Slot 0 is free in the empty table.
    assert_eq!(has_free_slot(&mut ctx), 1);
    for s in 0..0x320 {
        ctx.wr8(r(s) + 2, 1);
    }
    assert_eq!(has_free_slot(&mut ctx), 0x300);
    ctx.wr8(r(0x100) + 2, 0);
    assert_eq!(has_free_slot(&mut ctx), 0x101);
}

#[test]
fn word_9a_is_capped_by_the_type_limit() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    ctx.wr8(u + 1, 3);
    ctx.wr16(UnitStats::at(3).addr + 8, 0x1234);
    ctx.wr16(u + 0x9a, 0x1000);
    assert_eq!(add_word_9a_capped(&mut ctx, 1, 0x100), 0x1200);
    assert_eq!(ctx.rd16(u + 0x9a), 0x1100);
    assert_eq!(add_word_9a_capped(&mut ctx, 1, 0x200), 0x1201);
    assert_eq!(ctx.rd16(u + 0x9a), 0x1234);
}

#[test]
fn init_type_9_presets_the_record() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    ctx.wr16(UnitStats::at(9).addr + 8, 10);
    ctx.wr16(u + 0x9a, 99);
    ctx.wr8(u + 0x4c + 29, 7);
    ctx.wr16(u + 0x10 + 58, 7);
    init_type_9(&mut ctx, 1);
    assert_eq!((ctx.rd8(u + 1), ctx.rd8(u + 0x93), ctx.rd8(u + 0xbb), ctx.rd8(u + 0x9d)), (9, 1, 5, 0xff));
    assert_eq!((ctx.rd8(u + 0x4c + 29), ctx.rd16(u + 0x10 + 58), ctx.rd16(u + 0x9a)), (0, 0, 10));
    ctx.wr16(u + 0x9a, 3);
    init_type_9(&mut ctx, 1);
    assert_eq!(ctx.rd16(u + 0x9a), 3);
}
