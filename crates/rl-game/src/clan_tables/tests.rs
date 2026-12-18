//! Tests for the clan table ports that no captured scenario calls (the others are difftested).

use super::*;
use crate::layout::players::{ClanEntry, clan_entry, clan_flag};
use crate::port::testing::FlatBackend;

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
fn set_field_on_every_entry_or_one_entry_by_field() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for k in 0..CLAN_ENTRIES {
        UnitStats::at(k).set_fatigue(&mut ctx, 100);
        UnitStats::at(k).set_reload(&mut ctx, 50);
    }
    // Field 0 on all: tenths of each type's fatigue.
    set_field(&mut ctx, 1, 0, 0x1e, 5);
    assert!((0..CLAN_ENTRIES).all(|k| clan_entry(1, k).w0(&ctx) == 50));
    // Field 1 on all: only types 0xc, 0xd and 0xf.
    set_field(&mut ctx, 1, 1, 0x1e, 9);
    assert_eq!([clan_entry(1, 0xc).bb(&ctx), clan_entry(1, 0xd).bb(&ctx), clan_entry(1, 0xf).bb(&ctx)], [9, 9, 9]);
    assert_eq!(clan_entry(1, 0).bb(&ctx), 0);
    // Field 3 on class A: 50 less 500 / 5, wrapping; the other types are left alone.
    set_field(&mut ctx, 1, 3, 0x1e, 5);
    assert_eq!((clan_entry(1, 0).w4(&ctx), clan_entry(1, 4).w4(&ctx)), (50u16.wrapping_sub(100), 0));
    // Fields 4 and 5 on class A.
    set_field(&mut ctx, 1, 4, 0x1e, 7);
    set_field(&mut ctx, 1, 5, 0x1e, 0x1234);
    assert_eq!(
        (clan_entry(1, 0).b6(&ctx), clan_entry(1, 0).w8(&ctx), clan_entry(1, 4).b6(&ctx), clan_entry(1, 4).w8(&ctx)),
        (7, 0x1234, 0, 0)
    );
    // Field 6 on all.
    set_field(&mut ctx, 1, 6, 0x1e, 3);
    assert!((0..CLAN_ENTRIES).all(|k| clan_entry(1, k).ba(&ctx) == 3));
    // Fields 2 and 4 to 11 of one entry.
    let e = clan_entry(1, 6);
    set_field(&mut ctx, 1, 2, 6, 0x21);
    set_field(&mut ctx, 1, 4, 6, 0x22);
    set_field(&mut ctx, 1, 5, 6, 0x2345);
    set_field(&mut ctx, 1, 6, 6, 0x23);
    set_field(&mut ctx, 1, 7, 6, 0x24);
    set_field(&mut ctx, 1, 8, 6, 0x25);
    set_field(&mut ctx, 1, 9, 6, 0x26);
    set_field(&mut ctx, 1, 10, 6, 0x27);
    set_field(&mut ctx, 1, 11, 6, 0x28);
    assert_eq!(
        [
            e.b2(&ctx) as u32,
            e.b6(&ctx) as u32,
            e.w8(&ctx) as u32,
            e.ba(&ctx) as u32,
            e.bb(&ctx) as u32,
            e.bd(&ctx) as u32,
            e.be(&ctx) as u32,
            e.b11(&ctx) as u32,
            e.bf(&ctx) as u32
        ],
        [0x21, 0x22, 0x2345, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28]
    );
    // Field 13 and up change nothing.
    set_field(&mut ctx, 1, 13, 6, 0x99);
    assert_eq!(e.b2(&ctx), 0x21);
}

#[test]
fn the_clan_tables_are_loaded_and_saved_through_the_save_file() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    clan_entry(0, 1).set_w0(&mut ctx, 0x77);
    save(&mut ctx);
    load(&mut ctx);
    assert_eq!(clan_entry(0, 1).w0(&ctx), 0x77);
}
