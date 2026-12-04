//! Resetting the building tables for a new game (P3-016).

use crate::buildings::roster;
use crate::groups;
use crate::layout::buildings::{
    BUILDING_COUNTS, BUILDING_TABLE_4DD6E8, Building, PAID_WORDS, RESET_4DFB48, TYPE_18_COUNTS, UNAFFORDED_A,
    UNAFFORDED_B,
};
use crate::layout::economy::Storage;
use crate::port::{Ctx, Mem, port};

/// Guest `0x418e95`: empties the building tables. All 88 building counts are zeroed. Each of the
/// 1000 records is set to its unused state: ids and links `0xffff`, owner and type `0xff`, the
/// progress word at +0x84 to 200, the two bytes at +0x8a and +0x8b and the byte at +0x90 to one,
/// everything else (state, training fields, the four bytes at +0x110) to zero. The 22 group lists
/// of each clan are cleared; each clan gets no storages of capacity 100, fill level 0, and its
/// per-clan bytes and word ([`RESET_4DFB48`], [`TYPE_18_COUNTS`], [`UNAFFORDED_A`],
/// [`UNAFFORDED_B`], [`PAID_WORDS`]) are zeroed. Ends by reading the INI ([`roster::load_ini`]).
#[port(0x418e95, abi = "", check = 0xd9ba_46ed, clobbers = "eax, eflags")]
pub fn reset_all(ctx: &mut Ctx) {
    for i in 0..4 * 22 {
        BUILDING_COUNTS.set(ctx, i, 0);
    }
    for id in 0..Building::COUNT {
        let a = Building::at(id).addr;
        ctx.wr8(a + 0x5, 0);
        ctx.wr16(a + 0xa, 0);
        ctx.wr16(a + 0x78, 0xffff);
        ctx.wr16(a + 0x86, 0xffff);
        ctx.wr16(a + 0x88, 0xffff);
        ctx.wr16(a + 0x6, 0);
        ctx.wr8(a + 0x90, 1);
        ctx.wr8(a, 0xff);
        ctx.wr8(a + 0x74, 0);
        ctx.wr8(a + 0x75, 0);
        ctx.wr8(a + 0x76, 0);
        ctx.wr8(a + 0x7b, 0xff);
        ctx.wr16(a + 0x82, 0);
        ctx.wr16(a + 0x7c, 0);
        ctx.wr8(a + 0x7a, 0);
        ctx.wr16(a + 0x80, 0);
        ctx.wr16(a + 0x7e, 0);
        ctx.wr16(a + 0xc4, 0);
        ctx.wr16(a + 0xc6, 0);
        ctx.wr16(a + 0xc2, 0);
        ctx.wr16(a + 0x84, 200);
        ctx.wr16(a + 0xc8, 0xffff);
        ctx.wr16(a + 0x2, 0xffff);
        ctx.wr8(a + 0x104, 0);
        ctx.wr8(a + 0x8a, 1);
        ctx.wr8(a + 0x8b, 1);
        ctx.wr32(a + 0x100, 0xffff_ffff);
        ctx.wr8(a + 0x4, 0xff);
        ctx.wr8(a + 0x8, 0xff);
        ctx.wr32(a + 0x8c, 0);
        ctx.wr32(a + 0x108, 0);
        for k in 0..4 {
            ctx.wr8(a + 0x110 + k, 0);
        }
    }
    for clan in 0..4u32 {
        for kind in 0..22u32 {
            groups::clear(ctx, BUILDING_TABLE_4DD6E8 + clan * 0x8f0 + kind * 0x68);
        }
        let s = Storage::at(clan);
        s.set_count(ctx, 0);
        s.set_capacity(ctx, 100);
        s.set_fill(ctx, 0);
        RESET_4DFB48.set(ctx, clan, 0);
        TYPE_18_COUNTS.set(ctx, clan, 0);
        UNAFFORDED_A.set(ctx, clan, 0);
        UNAFFORDED_B.set(ctx, clan, 0);
        PAID_WORDS.set(ctx, clan, 0);
    }
    roster::load_ini(ctx);
}
