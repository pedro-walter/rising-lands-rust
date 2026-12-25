//! Storage buildings ([`crate::layout::economy::Storage`]). `docs/re/THIEF.md`.

use crate::economy::stock;
use crate::layout::economy::Storage;
use crate::port::{Ctx, port};
use crate::research::bonus::{Field, tenths_of};
use crate::rules::Fix;

/// Sets the fill level of `clan`'s storages ([`Storage::fill`]) from the 16-bit `sum` of its food and
/// stone above the theft floor: `sum / count * 7 / capacity`, both divisions truncating (a zero count
/// or capacity is a divide error in the original; here it panics).
///
/// Only the low byte is stored, so stores that hold more than they can show anything from empty to a
/// picture of another building (`0x1bdf` plus the level). With fix C43 they are full (7).
///
/// What a store holds is [`capacity`].
pub(crate) fn set_fill(ctx: &mut Ctx, clan: u8, sum: u16) {
    let s = Storage::at(clan as u32);
    let per_store = sum / s.count(ctx);
    let capacity = capacity(ctx, clan);
    let level = (per_store as u32 * 7).checked_div(capacity as u32).expect("divide error (as the original)");
    let level = if ctx.rules().has(Fix::C43) { level.min(7) } else { level };
    s.set_fill(ctx, level as u8);
}

/// What one store of `clan` holds: [`Storage::capacity`], and with fix C48 what the clan's research adds.
pub(crate) fn capacity(ctx: &Ctx, clan: u8) -> u16 {
    tenths_of(ctx, clan, Field::StoreRoom, STORE, Storage::at(clan as u32).capacity(ctx))
}

/// The building type of the store.
const STORE: u8 = 3;

/// Guest `0x4235bd`: spends `amount` of `kind` for `clan` ([`stock::take`]), then, if the clan
/// has storages, sets their fill level ([`set_fill`]) from the stored food and stone (the sum wraps
/// at 16 bits).
///
/// A theft takes the goods through here (`docs/re/THIEF.md`).
#[port(
    0x4235bd,
    frame = 0x18,
    abi = "eax=kind:u8, edx=amount:u16, ebx=clan:u8",
    check = 0x6a28_8bcf,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn spend(ctx: &mut Ctx, kind: u8, amount: u16, clan: u8) {
    stock::take(ctx, kind, amount, clan as u16);
    if Storage::at(clan as u32).count(ctx) == 0 {
        return;
    }
    let [_, food, stone] = stock::available(ctx, clan);
    set_fill(ctx, clan, food.wrapping_add(stone));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::economy::{FOOD, STONE, stock as entry};
    use crate::port::testing::FlatBackend;

    #[test]
    fn spending_updates_the_fill_level() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let s = Storage::at(1);
        s.set_count(&mut ctx, 2);
        s.set_capacity(&mut ctx, 100);
        entry(1, FOOD).set_amount(&mut ctx, 130);
        entry(1, FOOD).set_theft_floor(&mut ctx, 30);
        entry(1, STONE).set_amount(&mut ctx, 60);
        spend(&mut ctx, FOOD as u8, 10, 1);
        // food 120 - floor 20 = 100, stone 60: 160 / 2 storages = 80, 80 * 7 / 100 = 5.
        assert_eq!(s.fill(&ctx), 5);
        s.set_count(&mut ctx, 0);
        s.set_fill(&mut ctx, 0xee);
        spend(&mut ctx, STONE as u8, 1, 1);
        assert_eq!((s.fill(&ctx), entry(1, STONE).amount(&ctx)), (0xee, 59), "no storages: fill untouched");
    }
}
