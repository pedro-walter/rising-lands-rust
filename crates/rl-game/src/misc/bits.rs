//! Word swaps, decimal digits, bit flags in a byte and the cursor of a list (P3-006).

use crate::bridge::Ref;
use crate::economy;
use crate::layout::economy::StockEntry;
use crate::layout::misc::{LIST_COUNT, LIST_CURSOR};
use crate::port::{Ctx, Mem, port};

#[cfg(test)]
mod tests;

/// Guest `0x467cc0`: swaps the words at `a` and `b`.
#[port(0x467cc0, abi = "eax=a:u32, edx=b:u32", check = 0x7f19_1b61)]
pub fn swap_words(ctx: &mut Ctx, a: u32, b: u32) {
    let vb = ctx.rd16(b);
    let va = ctx.rd16(a);
    ctx.wr16(a, vb);
    ctx.wr16(b, va);
}

/// Guest `0x467cd1`: writes the four decimal digits of `value` at `dst`, least significant first
/// (`dst[0]` the units, `dst[3]` the thousands; the thousands digit is the whole quotient, so it
/// can pass 9 for a value of 10000 or more).
#[port(0x467cd1, abi = "eax=dst:u32, edx=value:u16", check = 0xc7cb_e52e, clobbers = "eax, edx, eflags")]
pub fn digits_of(ctx: &mut Ctx, dst: u32, value: u16) {
    let mut place = 1000u32;
    let mut taken = 0u32;
    for i in 0..4u32 {
        let digit = (value as u32 - (taken as u16) as u32) / place;
        ctx.wr8(dst.wrapping_add(3 - i), digit as u8);
        taken += digit * place;
        place /= 10;
    }
}

/// The number whose decimal digits are the four bytes at `digits`, least significant first (16-bit wrap).
pub fn number_of(ctx: &Ctx, digits: u32) -> u16 {
    (0..4).fold(0, |n: u16, i| n.wrapping_add((ctx.rd8(digits.wrapping_add(i)) as u16).wrapping_mul(10u16.pow(i))))
}

/// The stock entry whose byte `off` the original has at the address `p`; none for an address outside the
/// stock. Only [`economy::stock::step_displays`] passes such addresses, always of the same field.
fn stock_entry_at(ctx: &mut Ctx, p: u32, off: u32) -> Option<StockEntry> {
    let Ref::In(_, at) = ctx.reference(p, &[economy::STOCK]) else { return None };
    assert_eq!(at % StockEntry::STRIDE, off, "{p:#x} is another field of a stock entry");
    Some(StockEntry::at(at / StockEntry::STRIDE))
}

/// Guest `0x467d3a`: stores at the word `out` the number whose decimal digits are the four bytes
/// at `digits`, least significant first, summed with a store after each digit (16-bit wrap).
/// Rust callers use [`number_of`].
#[port(0x467d3a, abi = "eax=out:u32, edx=digits:u32", check = 0x705b_b618, clobbers = "edx, eflags")]
pub fn digits_value(ctx: &mut Ctx, out: u32, digits: u32) {
    if let Some(e) = stock_entry_at(ctx, out, 4) {
        let v = number_of(ctx, digits);
        return e.set_shown(ctx, v);
    }
    let mut place = 1u32;
    ctx.wr16(out, 0);
    for i in 0..4u32 {
        let d = ctx.rd8(digits.wrapping_add(i)) as u32;
        let v = ctx.rd16(out).wrapping_add((d.wrapping_mul(place)) as u16);
        ctx.wr16(out, v);
        place = place.wrapping_mul(10);
    }
}

/// `byte` with bit `bit` set (`value` 1) or cleared (`value` 0); any other value changes nothing, nor does
/// a bit number of 8 or more (up to 31).
pub fn with_bit(byte: u8, bit: u8, value: u8) -> u8 {
    let mask = (1u32 << (bit & 31)) as u8;
    match value {
        0 => byte & !mask,
        1 => byte | mask,
        _ => byte,
    }
}

/// Guest `0x467d71`: [`with_bit`] on the byte at `at`, which may be the step bits of a stock entry.
#[port(0x467d71, abi = "eax=at:u32, edx=bit:u8, ebx=value:u8", check = 0x1f92_3516, clobbers = "edx, ebx, eflags")]
pub fn set_bit_at(ctx: &mut Ctx, at: u32, bit: u8, value: u8) {
    match stock_entry_at(ctx, at, 6) {
        Some(e) => {
            let v = with_bit(e.shown_bits(ctx), bit, value);
            e.set_shown_bits(ctx, v);
        }
        None => set_bit(ctx, at, bit, value),
    }
}

/// [`set_bit_at`] for a byte in guest memory.
pub fn set_bit(ctx: &mut Ctx, at: u32, bit: u8, value: u8) {
    if value <= 1 {
        let v = ctx.rd8(at);
        ctx.wr8(at, with_bit(v, bit, value));
    }
}

/// Guest `0x467d97`: bit `bit` of `byte`, 0 or 1 (0 for a bit number of 8 or more).
#[port(0x467d97, abi = "eax=byte:u8, edx=bit:u8 -> eax", check = 0xddf1_5d8f, clobbers = "eflags")]
pub fn get_bit(_ctx: &mut Ctx, byte: u8, bit: u8) -> u8 {
    ((byte as u32 >> (bit & 31)) & 1) as u8
}

/// Guest `0x469320`: moves the list cursor ([`LIST_CURSOR`]): `-1` one back unless it is 0, `1`
/// one on unless it is at the last entry (below [`LIST_COUNT`]); any other step does nothing.
#[port(0x469320, abi = "eax=step:i8", check = 0x07cd_2aab, clobbers = "eax, eflags")]
pub fn step_cursor(ctx: &mut Ctx, step: i8) {
    let cursor = LIST_CURSOR.get(ctx);
    if step == -1 {
        if cursor != 0 {
            LIST_CURSOR.set(ctx, cursor - 1);
        }
    } else if step == 1 && cursor as i32 != (LIST_COUNT.get(ctx) as i32).wrapping_sub(1) {
        LIST_CURSOR.set(ctx, cursor.wrapping_add(1));
    }
}

/// Guest `0x46936d`: the number of entries of the list ([`LIST_COUNT`]), in AX.
#[port(0x46936d, abi = "-> ax", check = 0x62be_6be0)]
pub fn list_count(ctx: &mut Ctx) -> u16 {
    LIST_COUNT.get(ctx)
}

/// Guest `0x469374`: sets the list cursor to `index`.
#[port(0x469374, abi = "eax=index:u8", check = 0xb7ee_f5b9, clobbers = "eax, eflags")]
pub fn set_cursor(ctx: &mut Ctx, index: u8) {
    LIST_CURSOR.set(ctx, index as u16);
}

/// Guest `0x4611e5`: does nothing.
#[port(0x4611e5, abi = "", check = 0xe2df_a264)]
pub fn noop_4611e5(_ctx: &mut Ctx) {}
