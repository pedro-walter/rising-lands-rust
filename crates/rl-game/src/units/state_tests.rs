use super::state::*;
use crate::layout::sprites::{CLAN_TYPE_BYTES, UNIT_PAIR_WORDS};
use crate::layout::units::{UNITS_PTR, Unit, UnitStats};
use crate::port::Mem;
use crate::port::testing::FlatBackend;

const TABLE: u32 = 0x0064_0000;

fn setup(b: &mut FlatBackend) {
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, TABLE);
}

fn r(slot: u32) -> Unit {
    Unit::from_addr(TABLE).offset(slot as i32)
}

#[test]
fn turn_step_32_moves_the_short_way_when_the_counter_expires() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    u.set_kind(&mut ctx, 0xc);
    u.set_turn_delay(&mut ctx, 2);
    u.set_byte_94(&mut ctx, 4);
    u.set_byte_da(&mut ctx, 8);
    turn_step_32(&mut ctx, 1);
    assert_eq!((u.byte_96(&ctx), u.byte_94(&ctx)), (1, 4));
    turn_step_32(&mut ctx, 1);
    assert_eq!((u.byte_96(&ctx), u.byte_94(&ctx)), (0, 5));
    // Target far below: wraps backwards through 1 to 0x20.
    u.set_byte_94(&mut ctx, 1);
    u.set_byte_da(&mut ctx, 0x1c);
    u.set_byte_96(&mut ctx, 1);
    turn_step_32(&mut ctx, 1);
    assert_eq!(u.byte_94(&ctx), 0x20);
    // The other way round: going up past the end wraps to 1.
    u.set_byte_94(&mut ctx, 0x1c);
    u.set_byte_da(&mut ctx, 2);
    u.set_byte_96(&mut ctx, 1);
    turn_step_32(&mut ctx, 1);
    assert_eq!(u.byte_94(&ctx), 0x1d);
    u.set_byte_94(&mut ctx, 0x20);
    u.set_byte_da(&mut ctx, 3);
    u.set_byte_96(&mut ctx, 1);
    turn_step_32(&mut ctx, 1);
    assert_eq!(u.byte_94(&ctx), 1);
    // Other types and equal facings do nothing.
    u.set_kind(&mut ctx, 3);
    u.set_byte_96(&mut ctx, 7);
    turn_step_32(&mut ctx, 1);
    assert_eq!(u.byte_96(&ctx), 7);
}

#[test]
fn turn_step_16_derives_the_target_and_turns() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(2);
    u.set_kind(&mut ctx, 0xf);
    u.set_turn_delay(&mut ctx, 1);
    u.set_facing_want(&mut ctx, 5);
    u.set_facing(&mut ctx, 3);
    turn_step_16(&mut ctx, 2);
    assert_eq!(u.byte_da(&ctx), 9);
    assert_eq!((u.facing(&ctx), u.turn_ticks(&ctx)), (4, 0));
    u.set_facing_want(&mut ctx, 1);
    u.set_facing(&mut ctx, 1);
    turn_step_16(&mut ctx, 2);
    assert_eq!(u.facing(&ctx), 1);
    u.set_facing_want(&mut ctx, 12);
    u.set_facing(&mut ctx, 1);
    turn_step_16(&mut ctx, 2);
    assert_eq!(u.facing(&ctx), 0x10);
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
    r(3).set_rank_value(&mut ctx, 0xe0);
    assert_eq!(unit_rank_class(&mut ctx, 3), 0x0064_0007);
    ctx.wr16(UNIT_PAIR_WORDS + 2 * 52 + 3 * 2, 0xbeef);
    assert_eq!(pair_word(&mut ctx, 2, 3), 0xbeef);
    r(3).set_health(&mut ctx, 0x1234);
    assert_eq!(word_9a(&mut ctx, 3), 0x0064_1234);
    set_word_9a(&mut ctx, 3, 9);
    assert_eq!(r(3).health(&ctx), 9);
    set_facing(&mut ctx, 3, 6);
    assert_eq!((r(3).facing_want(&ctx), r(3).facing(&ctx)), (6, 6));
}

#[test]
fn set_mode_byte_by_mode() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    UnitStats::at(4).set_fatigue(&mut ctx, 250);
    u.set_kind(&mut ctx, 4);
    set_mode_byte(&mut ctx, 1, 1);
    assert_eq!(u.hunger_bonus(&ctx), 2);
    set_mode_byte(&mut ctx, 1, 4);
    assert_eq!(u.hunger_bonus(&ctx), 5);
    UnitStats::at(0).set_fatigue(&mut ctx, 250);
    u.set_kind(&mut ctx, 0);
    set_mode_byte(&mut ctx, 1, 1);
    assert_eq!(u.damage_bonus(&ctx), 1);
    set_mode_byte(&mut ctx, 1, 4);
    assert_eq!(u.hunger_bonus(&ctx), 2);
    set_mode_byte(&mut ctx, 1, 2);
    set_mode_byte(&mut ctx, 1, 3);
    set_mode_byte(&mut ctx, 1, 9);
    assert_eq!((u.armour_bonus(&ctx), u.sight_bonus(&ctx)), (1, 1));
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
    u.set_hunger(&mut ctx, 5);
    u.set_full_rations(&mut ctx, 6);
    commit_word_76(&mut ctx, 1);
    assert_eq!((u.hunger(&ctx), u.rations(&ctx)), (0, 6));
    u.set_state(&mut ctx, 0x17);
    u.set_goal(&mut ctx, 0x0102);
    save_state(&mut ctx, 1);
    assert_eq!((u.order(&ctx), u.order_tile(&ctx)), (0x17, 0x0102));
    assert_eq!(type_compat_reg(&mut ctx, 0x1234_5602, 0x10), 0x1234_5601);
    assert_eq!(type_compat_reg(&mut ctx, 0x1234_5603, 0x10), 0x1234_5600);
    assert_eq!(type_compat_reg(&mut ctx, 0x1234_5603, 0x11), 0x1234_5600);
    assert_eq!(type_compat_reg(&mut ctx, 0x1234_5603, 0x3), 0x1234_5601);
    // Slot 0 is free in the empty table.
    assert_eq!(has_free_slot(&mut ctx), 1);
    for s in 0..0x320 {
        r(s).set_state(&mut ctx, 1);
    }
    assert_eq!(has_free_slot(&mut ctx), 0x300);
    r(0x100).set_state(&mut ctx, 0);
    assert_eq!(has_free_slot(&mut ctx), 0x101);
}

#[test]
fn word_9a_is_capped_by_the_type_limit() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    u.set_kind(&mut ctx, 3);
    UnitStats::at(3).set_max_health(&mut ctx, 0x1234);
    u.set_health(&mut ctx, 0x1000);
    assert_eq!(add_word_9a_capped(&mut ctx, 1, 0x100), 0x1200);
    assert_eq!(u.health(&ctx), 0x1100);
    assert_eq!(add_word_9a_capped(&mut ctx, 1, 0x200), 0x1201);
    assert_eq!(u.health(&ctx), 0x1234);
}

#[test]
fn init_type_9_presets_the_record() {
    let mut b = FlatBackend::default();
    setup(&mut b);
    let mut ctx = b.ctx();
    let u = r(1);
    UnitStats::at(9).set_max_health(&mut ctx, 10);
    u.set_health(&mut ctx, 99);
    u.set_load_kinds(&mut ctx, 29, 7);
    u.set_load_values(&mut ctx, 29, 7);
    init_type_9(&mut ctx, 1);
    assert_eq!((u.kind(&ctx), u.turn_delay(&ctx), u.range(&ctx), u.byte_9d(&ctx)), (9, 1, 5, 0xff));
    assert_eq!((u.load_kinds(&ctx, 29), u.load_values(&ctx, 29), u.health(&ctx)), (0, 0, 10));
    u.set_health(&mut ctx, 3);
    init_type_9(&mut ctx, 1);
    assert_eq!(u.health(&ctx), 3);
}
