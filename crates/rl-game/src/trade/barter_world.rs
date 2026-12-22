//! The town of [`crate::buildings::test_world`] set up for a barter: empty slot rows, a type 8 limit
//! of 4 and a record block for each clan.

pub use crate::buildings::test_world::*;
use crate::layout::buildings::{Building, TYPE_8_LIMIT};
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::trade::{SLOT_ROW, SLOTS};
pub use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

use super::clear_slots;

/// The record block of each clan, 0x20 bytes apart.
pub const BLOCKS_AT: u32 = 0x6f_0000;

pub fn barter() -> FlatBackend {
    let mut b = town();
    let mut ctx = b.ctx();
    clear_slots(&mut ctx);
    TYPE_8_LIMIT.set(&mut ctx, 4);
    records(&mut ctx);
    b
}

/// Points the clans' record blocks at [`BLOCKS_AT`].
pub fn records(ctx: &mut Ctx) {
    for clan in 0..4 {
        ctx.wr32(RECORD_PTRS + clan * 4, BLOCKS_AT + clan * 0x20);
    }
}

/// The five words of the record block of `clan`.
pub fn record(ctx: &Ctx, clan: u8) -> [u16; 5] {
    [0, 2, 4, 6, 8].map(|at| ctx.rd16(BLOCKS_AT + clan as u32 * 0x20 + at))
}

/// A house of `clan` in slot `i` of its row, with id `id`.
pub fn slot_house(ctx: &mut Ctx, clan: u8, i: u32, id: u16) -> Building {
    ctx.wr16(SLOTS + clan as u32 * SLOT_ROW + i * 2, id);
    house(ctx, id, clan, 1, 0x0505 + id * 0x0404)
}
