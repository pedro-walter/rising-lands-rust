//! Tests for the clan table ports that no captured scenario calls (the others are difftested).

use super::*;
use crate::layout::players::{ClanEntry, clan_entry, clan_flag};
use crate::port::testing::FlatBackend;
use rl_mem::Mem;

#[test]
fn set_entry_byte_picks_the_table() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_entry_byte(&mut ctx, 2, 1, 5, 0x77);
    assert_eq!(clan_entry(2, 5).bb(&ctx), 0x77);
    set_entry_byte(&mut ctx, 2, 1, 0x1e, 0x66);
    assert_eq!(clan_entry(2, 0x1e).bb(&ctx), 0, "index 0x1e does nothing for table 1");
    set_entry_byte(&mut ctx, 3, 6, 4, 9);
    assert_eq!(clan_flag(3, 4).a(&ctx), 9);
    set_entry_byte(&mut ctx, 1, 6, 0x1e, 5);
    assert!((0..22).all(|i| clan_flag(1, i).a(&ctx) == 5));
    assert_eq!(clan_flag(1, 22).a(&ctx), 0);
    set_entry_byte(&mut ctx, 0, 2, 0, 1);
    assert_eq!(ClanEntry::at(0).bb(&ctx), 0);
}

#[test]
fn entry_field_reads_each_field() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let e = clan_entry(2, 7);
    e.set_w0(&mut ctx, 0x1111);
    e.set_bb(&mut ctx, 0x22);
    e.set_b2(&mut ctx, 0x33);
    e.set_w4(&mut ctx, 0x4444);
    e.set_b6(&mut ctx, 0x55);
    e.set_w8(&mut ctx, 0x6666);
    e.set_ba(&mut ctx, 0x77);
    e.set_bc(&mut ctx, 0x88);
    e.set_be(&mut ctx, 0x99);
    e.set_b11(&mut ctx, 0xaa);
    e.set_bf(&mut ctx, 0xbb);
    e.set_b10(&mut ctx, 0xcc);
    let high = (2u32 * 0x1d4) & 0xffff_0000;
    let want = [0x1111, 0x22, 0x33, 0x4444, 0x55, 0x6666, 0x77, 0x88, 0, 0x99, 0xaa, 0xbb, 0xcc];
    for (field, v) in want.iter().enumerate() {
        let got = entry_field(&mut ctx, 2, field as u8, 7, 0xdead_beef);
        if field == 8 {
            assert_eq!(got, 0xdead_beef, "field 8 reads nothing");
        } else {
            assert_eq!(got, high | v, "field {field}");
        }
    }
    assert_eq!(entry_field(&mut ctx, 2, 13, 7, 0x1234), 0x1234);
    // Clans 4 and 0xc8 have no entries.
    assert_eq!(entry_field(&mut ctx, 4, 0, 7, 0x1234), 0);
    assert_eq!(entry_field(&mut ctx, 0xc8, 1, 7, 0x1234), 0);
    // A large clan number keeps its table offset in the upper half.
    assert_eq!(entry_field(&mut ctx, 0xff, 8, 0, 9), 9);
}

#[test]
fn reset_entries_zeroes_all_but_three_fields() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for clan in 0..4 {
        for idx in 0..CLAN_ENTRIES {
            let e = clan_entry(clan, idx);
            e.set_w0(&mut ctx, 1);
            e.set_b2(&mut ctx, 2);
            e.set_w4(&mut ctx, 3);
            e.set_b6(&mut ctx, 4);
            e.set_w8(&mut ctx, 5);
            e.set_ba(&mut ctx, 6);
            e.set_bb(&mut ctx, 7);
            e.set_bc(&mut ctx, 8);
            e.set_bd(&mut ctx, 9);
            e.set_be(&mut ctx, 10);
            e.set_bf(&mut ctx, 11);
            e.set_b10(&mut ctx, 12);
            e.set_b11(&mut ctx, 13);
        }
    }
    reset_entries(&mut ctx);
    for clan in 0..4 {
        for idx in 0..CLAN_ENTRIES {
            let e = clan_entry(clan, idx);
            assert_eq!([e.w0(&ctx), e.w4(&ctx), e.w8(&ctx)], [0, 0, 0], "clan {clan} idx {idx}");
            assert_eq!([e.b2(&ctx), e.b6(&ctx), e.ba(&ctx), e.bb(&ctx), e.bc(&ctx), e.bd(&ctx), e.be(&ctx)], [0; 7]);
            assert_eq!([e.bf(&ctx), e.b10(&ctx), e.b11(&ctx)], [11, 12, 13]);
        }
    }
}

#[test]
fn set_field_scales_the_stats_and_fills_all_entries() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    UnitStats::at(3).set_fatigue(&mut ctx, 0xbb8);
    UnitStats::at(3).set_reload(&mut ctx, 100);
    set_field(&mut ctx, 1, 0, 3, 5);
    assert_eq!(clan_entry(1, 3).w0(&ctx), 1500, "5 tenths of 3000");
    set_field(&mut ctx, 1, 3, 3, 4);
    assert_eq!(clan_entry(1, 3).w4(&ctx), 100u16.wrapping_sub(250));
    set_field(&mut ctx, 2, 6, 0x1e, 7);
    assert!((0..CLAN_ENTRIES).all(|k| clan_entry(2, k).ba(&ctx) == 7));
    set_field(&mut ctx, 0, 12, 2, 3);
    assert_eq!(clan_entry(0, 2).b10(&ctx), 0xf9, "value less 10, as a byte");
    set_field(&mut ctx, 0, 13, 2, 3);
}

#[test]
#[should_panic(expected = "divide error")]
fn set_field_3_by_zero_is_a_divide_error() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_field(&mut ctx, 0, 3, 1, 0);
}

#[test]
fn set_field_handles_all_entries_and_each_single_field() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for k in 0..CLAN_ENTRIES {
        UnitStats::at(k).set_fatigue(&mut ctx, 100);
        UnitStats::at(k).set_reload(&mut ctx, 50);
    }
    set_field(&mut ctx, 1, 0, 0x1e, 5);
    assert_eq!(clan_entry(1, 0).w0(&ctx), 50);
    set_field(&mut ctx, 1, 1, 0x1e, 9);
    assert_eq!((clan_entry(1, 0xc).bb(&ctx), clan_entry(1, 0xd).bb(&ctx), clan_entry(1, 0xf).bb(&ctx)), (9, 9, 9));
    set_field(&mut ctx, 1, 1, 2, 4);
    assert_eq!(clan_entry(1, 2).bb(&ctx), 4);
    set_field(&mut ctx, 1, 2, 2, 6);
    assert_eq!(clan_entry(1, 2).b2(&ctx), 6);
    set_field(&mut ctx, 1, 3, 0x1e, 10);
    assert_eq!(clan_entry(1, 0).w4(&ctx), 0u16.wrapping_sub(0u16));
    set_field(&mut ctx, 1, 4, 0x1e, 5);
    assert_eq!(clan_entry(1, 0).b6(&ctx), 5);
    set_field(&mut ctx, 1, 5, 0x1e, 7);
    assert_eq!(clan_entry(1, 0).w8(&ctx), 7);
    set_field(&mut ctx, 1, 4, 3, 8);
    assert_eq!(clan_entry(1, 3).b6(&ctx), 8);
    set_field(&mut ctx, 1, 5, 3, 9);
    assert_eq!(clan_entry(1, 3).w8(&ctx), 9);
    set_field(&mut ctx, 1, 6, 3, 10);
    assert_eq!(clan_entry(1, 3).ba(&ctx), 10);
    set_field(&mut ctx, 1, 7, 3, 11);
    set_field(&mut ctx, 1, 8, 3, 12);
    set_field(&mut ctx, 1, 9, 3, 13);
    set_field(&mut ctx, 1, 10, 3, 14);
    set_field(&mut ctx, 1, 11, 3, 15);
    let e = clan_entry(1, 3);
    assert_eq!([e.bb(&ctx), e.bd(&ctx), e.be(&ctx), e.b11(&ctx), e.bf(&ctx)], [11, 12, 13, 14, 15]);
}

#[test]
fn clan_tables_save_and_load_through_the_open_file() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    const F: u32 = 0x54_0000;
    for p in [0x0049_90d0u32, 0x0049_90d4, 0x0049_90e0, 0x0049_90e4] {
        ctx.wr32(p, 0x0048_e7cc);
    }
    ctx.wr32(0x0049_90cc, 0x0048_e7c7);
    ctx.wr32(0x0052_2244, 0x56_0000);
    crate::savefile::OPEN_FILE.set(&mut ctx, F);
    ctx.wr8(F + 8, 0);
    load(&mut ctx);
    save(&mut ctx);
}
