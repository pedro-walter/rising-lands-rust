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
