//! Stockpile entries ([`crate::layout::economy::StockEntry`]): an amount and a theft floor per
//! clan and kind. `docs/re/THIEF.md`.
//!
//! Deposits raise only the amount; spending lowers both, each floored at 0. What lies above the
//! floor is what came in through deposits (the part a thief can reach); the starting stock sits
//! below it until it is spent.

use crate::layout::economy::{FOOD, METAL_SCRAPS, STOCK_CAP, STONE, StockEntry, stock};
use crate::port::{Ctx, Mem, port};

/// Amount above the theft floor of each kind for `clan`, as `[metal scraps, food, stone]`,
/// wrapping (16-bit) when the floor is above the amount.
pub fn available<M: Mem + ?Sized>(m: &M, clan: u8) -> [u16; 3] {
    [METAL_SCRAPS, FOOD, STONE].map(|kind| above_floor(m, clan, kind))
}

fn above_floor<M: Mem + ?Sized>(m: &M, clan: u8, kind: u32) -> u16 {
    let e = stock(clan as u32, kind);
    e.amount(m).wrapping_sub(e.theft_floor(m))
}

/// Guest `0x46769d`: stores [`available`] for `clan` through three pointers (food at `food`,
/// stone at `stone`, metal scraps at `metal`, in that order) and then a zero word at `zero`.
/// The last store is the shared tail at `0x467666` (a fragment the original jumps into).
#[port(
    0x46769d,
    abi = "eax=food:u32, edx=stone:u32, ebx=metal:u32, ecx=zero:u32, stack0=clan:u8",
    check = 0xd91f_6ce0,
    clobbers = "eax, edx, eflags"
)]
pub fn available_into(ctx: &mut Ctx, food: u32, stone: u32, metal: u32, zero: u32, clan: u8) {
    // Each store follows its reads, as in the original (the pointers could alias the table).
    let v = above_floor(ctx, clan, FOOD);
    ctx.wr16(food, v);
    let v = above_floor(ctx, clan, STONE);
    ctx.wr16(stone, v);
    let v = above_floor(ctx, clan, METAL_SCRAPS);
    ctx.wr16(metal, v);
    ctx.wr16(zero, 0);
}

/// Guest `0x4678f2`: adds `amount` to the stock of `kind` for `clan` (16-bit wrap), then caps
/// it at [`STOCK_CAP`]. The theft floor is not touched.
#[port(
    0x4678f2,
    abi = "eax=kind:u8, edx=amount:u16, ebx=clan:u16",
    check = 0xd8a1_60ef,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn deposit(ctx: &mut Ctx, kind: u8, amount: u16, clan: u16) {
    let e = entry(clan, kind);
    let v = e.amount(ctx).wrapping_add(amount);
    e.set_amount(ctx, v);
    if v > STOCK_CAP {
        e.set_amount(ctx, STOCK_CAP);
    }
}

/// Guest `0x46792c`: takes `amount` from the stock of `kind` for `clan`, then from its theft
/// floor, each floored at 0.
#[port(0x46792c, abi = "eax=kind:u8, edx=amount:u16, ebx=clan:u16", check = 0x656a_a105, clobbers = "eax, ebx, eflags")]
pub fn take(ctx: &mut Ctx, kind: u8, amount: u16, clan: u16) {
    let e = entry(clan, kind);
    let v = e.amount(ctx);
    e.set_amount(ctx, v.saturating_sub(amount));
    let w = e.theft_floor(ctx);
    e.set_theft_floor(ctx, w.saturating_sub(amount));
}

/// Guest `0x467670`: stores the amounts (not above the theft floor) of `clan` through four
/// pointers: food at `food`, stone at `stone`, metal scraps at `metal`, then a zero word at
/// `zero` (the shared tail at `0x467666`). Each store follows its read.
#[port(
    0x467670,
    abi = "eax=food:u32, edx=stone:u32, ebx=metal:u32, ecx=zero:u32, stack0=clan:u8",
    check = 0x60e9_14e2,
    clobbers = "eax, eflags"
)]
pub fn amounts_into(ctx: &mut Ctx, food: u32, stone: u32, metal: u32, zero: u32, clan: u8) {
    let v = stock(clan as u32, FOOD).amount(ctx);
    ctx.wr16(food, v);
    let v = stock(clan as u32, STONE).amount(ctx);
    ctx.wr16(stone, v);
    let v = stock(clan as u32, METAL_SCRAPS).amount(ctx);
    ctx.wr16(metal, v);
    ctx.wr16(zero, 0);
}

/// Guest `0x4676e5`, with the register it returns: whether `clan` has at least `food`, `stone`
/// and `metal` in stock, in AL; the rest of EAX is `clan * 32` (the table offset it computed).
/// `food` is the low word of `eax`. Rust callers use [`can_afford`].
#[port(
    0x4676e5,
    abi = "eax=eax:u32, edx=stone:u16, ebx=metal:u16, stack0=clan:u8 -> eax",
    check = 0x5edf_06f3,
    clobbers = "eflags"
)]
pub fn can_afford_reg(ctx: &mut Ctx, eax: u32, stone: u16, metal: u16, clan: u8) -> u32 {
    let food = eax as u16;
    let ok = food <= stock(clan as u32, FOOD).amount(ctx)
        && stone <= stock(clan as u32, STONE).amount(ctx)
        && metal <= stock(clan as u32, METAL_SCRAPS).amount(ctx);
    ((clan as u32) << 5 & !0xff) | ok as u32
}

/// Whether `clan` has at least `food`, `stone` and `metal` in stock.
pub fn can_afford(ctx: &mut Ctx, food: u16, stone: u16, metal: u16, clan: u8) -> bool {
    can_afford_reg(ctx, food as u32, stone, metal, clan) & 0xff != 0
}

/// Guest `0x46799c`: sets the stock of `kind` for `clan` to `amount`, theft floor included, and
/// clears the entry's other fields (a word at `+4` and a byte at `+6`).
#[port(
    0x46799c,
    abi = "eax=kind:u8, edx=amount:u16, ebx=clan:u16",
    check = 0xd8a1_60ef,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn set(ctx: &mut Ctx, kind: u8, amount: u16, clan: u16) {
    let e = entry(clan, kind);
    e.set_theft_floor(ctx, amount);
    e.set_amount(ctx, amount);
    ctx.wr16(e.addr + 4, 0);
    ctx.wr8(e.addr + 6, 0);
}

/// The entry `clan * 4 + kind`. The original does not check either; a `clan` past 3 reaches
/// whatever follows the table.
fn entry(clan: u16, kind: u8) -> StockEntry {
    StockEntry::from_addr(StockEntry::BASE.wrapping_add((clan as u32 * 4 + kind as u32) * StockEntry::STRIDE))
}

/// Guest `0x467718`: for each of the four stock entries of the list owner, steps the figure shown
/// ([`StockEntry::shown`]) towards the amount one decimal digit at a time, comparing the
/// digits of the two numbers: a shown digit below the amount's is raised when its bit in
/// [`StockEntry::shown_bits`] is set and that bit is cleared, otherwise the bit is set; a digit
/// above is lowered when the bit is clear and the bit set, otherwise the bit is cleared; an
/// equal digit clears a set bit. Any change (and a cleared equal bit) raises the default table
/// dirty flag. The digits are written back as the new shown figure.
#[port(0x467718, frame = 0x28, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn step_displays(ctx: &mut Ctx) {
    use crate::layout::sprites::DEFAULT_TABLE_DIRTY;
    use crate::layout::units::LIST_OWNER;
    use crate::misc::bits::{digits_of, digits_value, get_bit, set_bit};
    ctx.with_stack(0x28, |ctx, esp| {
        for kind in 0..4u32 {
            let entry = StockEntry::at(LIST_OWNER.get(ctx) as u32 * 4 + kind);
            let shown = entry.shown(ctx);
            digits_of(ctx, esp, shown);
            let amount = entry.amount(ctx);
            digits_of(ctx, esp + 4, amount);
            let bits = entry.addr + 6;
            for digit in 0..4u32 {
                let shown_digit = ctx.rd8(esp + digit);
                let amount_digit = ctx.rd8(esp + 4 + digit);
                let bit = get_bit(ctx, ctx.rd8(bits), digit as u8);
                if shown_digit < amount_digit {
                    DEFAULT_TABLE_DIRTY.set(ctx, 1);
                    if bit == 1 {
                        ctx.wr8(esp + digit, shown_digit.wrapping_add(1));
                        set_bit(ctx, bits, digit as u8, 0);
                    } else {
                        set_bit(ctx, bits, digit as u8, 1);
                    }
                } else if amount_digit < shown_digit {
                    DEFAULT_TABLE_DIRTY.set(ctx, 1);
                    if bit == 0 {
                        ctx.wr8(esp + digit, shown_digit.wrapping_sub(1));
                        set_bit(ctx, bits, digit as u8, 1);
                    } else {
                        set_bit(ctx, bits, digit as u8, 0);
                    }
                } else if bit == 1 {
                    set_bit(ctx, bits, digit as u8, 0);
                    DEFAULT_TABLE_DIRTY.set(ctx, 1);
                }
            }
            digits_value(ctx, entry.addr + 4, esp);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rl_mem::Flat;

    #[test]
    fn step_displays_moves_the_shown_figure_a_digit_at_a_time() {
        let mut b = crate::port::testing::FlatBackend::default();
        let mut ctx = b.ctx();
        crate::layout::units::LIST_OWNER.set(&mut ctx, 1);
        let e = StockEntry::at(4);
        e.set_amount(&mut ctx, 25);
        e.set_shown(&mut ctx, 15);
        step_displays(&mut ctx);
        // The tens digit is below its target: the first step only sets its bit.
        assert_eq!((e.shown(&ctx), e.shown_bits(&ctx)), (15, 0b10));
        assert_eq!(crate::layout::sprites::DEFAULT_TABLE_DIRTY.get(&ctx), 1);
        step_displays(&mut ctx);
        assert_eq!((e.shown(&ctx), e.shown_bits(&ctx)), (25, 0));
        // Reaching the amount leaves everything alone.
        crate::layout::sprites::DEFAULT_TABLE_DIRTY.set(&mut ctx, 0);
        step_displays(&mut ctx);
        assert_eq!((e.shown(&ctx), crate::layout::sprites::DEFAULT_TABLE_DIRTY.get(&ctx)), (25, 0));
        // A shown figure above the amount counts down once its bit was set.
        e.set_amount(&mut ctx, 20);
        step_displays(&mut ctx);
        assert_eq!((e.shown(&ctx), e.shown_bits(&ctx)), (24, 0b1));
        step_displays(&mut ctx);
        assert_eq!((e.shown(&ctx), e.shown_bits(&ctx)), (24, 0));
        // An equal digit clears a set bit and raises the dirty flag.
        e.set_amount(&mut ctx, 25);
        e.set_shown(&mut ctx, 25);
        e.set_shown_bits(&mut ctx, 0b100);
        crate::layout::sprites::DEFAULT_TABLE_DIRTY.set(&mut ctx, 0);
        step_displays(&mut ctx);
        assert_eq!((e.shown(&ctx), e.shown_bits(&ctx)), (25, 0));
        assert_eq!(crate::layout::sprites::DEFAULT_TABLE_DIRTY.get(&ctx), 1);
    }

    #[test]
    fn take_floors_amount_and_theft_floor_separately() {
        let mut m = Flat::new();
        let e = stock(2, FOOD);
        e.set_amount(&mut m, 40);
        e.set_theft_floor(&mut m, 30);
        let mut b = crate::port::testing::FlatBackend::new(m);
        let mut ctx = b.ctx();
        take(&mut ctx, FOOD as u8, 35, 2);
        assert_eq!((e.amount(&ctx), e.theft_floor(&ctx)), (5, 0));
        deposit(&mut ctx, FOOD as u8, 9998, 2);
        assert_eq!(e.amount(&ctx), STOCK_CAP);
        deposit(&mut ctx, FOOD as u8, 0xffff, 2);
        assert_eq!(e.amount(&ctx), 9998, "the sum wraps at 16 bits before the cap");
        assert_eq!(available(&ctx, 2), [0, 9998, 0]);
    }

    #[test]
    fn available_into_stores_food_stone_metal_then_zero() {
        let mut b = crate::port::testing::FlatBackend::default();
        let mut ctx = b.ctx();
        for (kind, amount, floor) in [(FOOD, 50u16, 20u16), (STONE, 30, 5), (METAL_SCRAPS, 9, 9)] {
            let e = stock(1, kind);
            e.set_amount(&mut ctx, amount);
            e.set_theft_floor(&mut ctx, floor);
        }
        for addr in [0x60_0000u32, 0x60_0002, 0x60_0004, 0x60_0006] {
            ctx.wr16(addr, 0xffff);
        }
        available_into(&mut ctx, 0x60_0000, 0x60_0002, 0x60_0004, 0x60_0006, 1);
        assert_eq!([0x60_0000u32, 0x60_0002, 0x60_0004, 0x60_0006].map(|a| ctx.rd16(a)), [30, 25, 0, 0]);
    }

    #[test]
    fn amounts_afford_and_set() {
        let mut b = crate::port::testing::FlatBackend::default();
        let mut ctx = b.ctx();
        for (kind, amount, floor) in [(FOOD, 50u16, 20u16), (STONE, 30, 5), (METAL_SCRAPS, 9, 9)] {
            let e = stock(3, kind);
            e.set_amount(&mut ctx, amount);
            e.set_theft_floor(&mut ctx, floor);
        }
        amounts_into(&mut ctx, 0x60_0000, 0x60_0002, 0x60_0004, 0x60_0006, 3);
        assert_eq!([0x60_0000u32, 0x60_0002, 0x60_0004, 0x60_0006].map(|a| ctx.rd16(a)), [50, 30, 9, 0]);
        assert!(can_afford(&mut ctx, 50, 30, 9, 3));
        assert!(!can_afford(&mut ctx, 51, 0, 0, 3));
        assert!(!can_afford(&mut ctx, 0, 31, 0, 3));
        assert!(!can_afford(&mut ctx, 0, 0, 10, 3));
        assert_eq!(can_afford_reg(&mut ctx, 0xffff_0000, 0, 0, 3), 1);
        assert_eq!(can_afford_reg(&mut ctx, 1, 40, 0, 3), 0);
        assert_eq!(can_afford_reg(&mut ctx, 1, 0, 0, 8), 0x100, "the table offset above the low byte stays");
        assert_eq!(can_afford_reg(&mut ctx, 0, 0, 0, 8), 0x101);
        set(&mut ctx, FOOD as u8, 77, 2);
        ctx.wr16(stock(2, FOOD).addr + 4, 5);
        set(&mut ctx, FOOD as u8, 78, 2);
        let e = stock(2, FOOD);
        assert_eq!((e.theft_floor(&ctx), e.amount(&ctx), ctx.rd16(e.addr + 4), ctx.rd8(e.addr + 6)), (78, 78, 0, 0));
    }
}
