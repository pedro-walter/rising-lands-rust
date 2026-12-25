//! The economy behind the bridge: its places, its unnamed bytes, and a clan past the fourth.

use super::*;
use crate::layout::economy::{FOOD, STONE, stock as entry};
use crate::misc::bits::{digits_value, set_bit_at};
use crate::port::Mem;
use crate::port::testing::FlatBackend;

#[test]
fn every_byte_goes_to_the_originals_place_and_back() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let stock: [u8; 0x80] = from_fn(|i| i as u8 + 1);
    let storage: [u8; 24] = from_fn(|i| 0xff - i as u8);
    ctx.with_memory(|ctx| {
        ctx.wr_bytes(0x4e2ea8, &stock);
        ctx.wr_bytes(0x4dfb2c, &storage);
    });
    let e = entry(2, FOOD);
    let at = |off: usize| stock[9 * 8 + off] as u16 | (stock[9 * 8 + off + 1] as u16) << 8;
    assert_eq!((e.theft_floor(&ctx), e.amount(&ctx), e.shown(&ctx)), (at(0), at(2), at(4)));
    assert_eq!(e.shown_bits(&ctx) as u16, at(6) & 0xff);
    let s = Storage::at(3);
    assert_eq!((s.count(&ctx), s.capacity(&ctx), s.fill(&ctx)), (0xeced, 0xeaeb, 0xe9));
    // One field changes, all other bytes stay.
    e.set_amount(&mut ctx, 0x1122);
    s.set_fill(&mut ctx, 7);
    ctx.with_memory(|ctx| {
        let (mut a, mut b) = ([0; 0x80], [0; 24]);
        ctx.rd_bytes(0x4e2ea8, &mut a);
        ctx.rd_bytes(0x4dfb2c, &mut b);
        let (mut stock, mut storage) = (stock, storage);
        stock[9 * 8 + 2..][..2].copy_from_slice(&[0x22, 0x11]);
        storage[3 * 6 + 4] = 7;
        assert_eq!((a, b), (stock, storage));
    });
}

/// The original does not check the clan: a fifth one's records are the memory after the tables.
#[test]
fn a_fifth_clan_has_the_bytes_after_the_tables() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let before = ctx.state().clone();
    stock::set(&mut ctx, STONE as u8, 0x102, 4);
    stock::deposit(&mut ctx, STONE as u8, 3, 4);
    Storage::at(4).set_capacity(&mut ctx, 0x506);
    assert_eq!((ctx.rd16(0x4e2f38), ctx.rd16(0x4e2f3a), ctx.rd16(0x4dfb46)), (0x102, 0x105, 0x506));
    assert_eq!(stock::available(&ctx, 4), [0, 0, 3]);
    assert_eq!(*ctx.state(), before);
}

/// The two helpers of `0x467718` that the original gives the address of a field, as their fixtures call them.
#[test]
fn a_figure_and_its_bits_are_set_by_address() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr_bytes(0x60_0000, &[4, 3, 2, 1]);
    let at = 0x4e2ea8 + 6 * 8;
    digits_value(&mut ctx, at + 4, 0x60_0000);
    set_bit_at(&mut ctx, at + 6, 3, 1);
    set_bit_at(&mut ctx, at + 6, 1, 1);
    set_bit_at(&mut ctx, at + 6, 3, 0);
    set_bit_at(&mut ctx, at + 6, 1, 2);
    let e = entry(1, STONE);
    assert_eq!((e.shown(&ctx), e.shown_bits(&ctx)), (1234, 2));
    assert_eq!((ctx.rd16(at + 4), ctx.rd8(at + 6)), (0, 0), "nothing at the old place");
}
