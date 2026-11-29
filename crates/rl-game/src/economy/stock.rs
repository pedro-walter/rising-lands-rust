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

/// The entry `clan * 4 + kind`. The original does not check either; a `clan` past 3 reaches
/// whatever follows the table.
fn entry(clan: u16, kind: u8) -> StockEntry {
    StockEntry::from_addr(StockEntry::BASE.wrapping_add((clan as u32 * 4 + kind as u32) * StockEntry::STRIDE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rl_mem::Flat;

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
}
