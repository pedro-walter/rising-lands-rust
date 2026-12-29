//! The per-clan unit ranking table ([`RANK_TABLE`]) and the per-clan records cleared with it.

use crate::layout::ranking::*;
use crate::layout::units::*;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::savefile;

/// Sets every entry of the rank table to the unit type `kind` and the value `value`.
fn clear_table(ctx: &mut Ctx, kind: u8, value: u8) {
    for clan in 0..CLANS {
        for i in 0..RANK_ENTRIES {
            let at = RANK_TABLE + clan * RANK_CLAN_STRIDE + i * 2;
            ctx.wr8(at + 1, value);
            ctx.wr8(at, kind);
        }
    }
}

/// Guest `0x441470`: sets every entry of the rank table to unit type 0xff and value 0.
#[port(0x441470, check = 0x1420_8a97, clobbers = "eax, eflags")]
pub fn clear(ctx: &mut Ctx) {
    clear_table(ctx, 0xff, 0);
}

/// Guest `0x4414f8`: rebuilds the rank table: every entry is cleared (type 0xff, value 0), then
/// each unit in use (state not 0 or 4) is offered to its owner's five entries. It replaces the
/// first entry with the lowest value if its own value ([`Unit::rank_value`]) is higher.
#[port(0x4414f8, check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn rebuild(ctx: &mut Ctx) {
    clear_table(ctx, 0xff, 0);
    for slot in 0..0x320u32 {
        let u = unit(ctx, slot);
        let state = u.state(ctx);
        if state == 0 || state == 4 {
            continue;
        }
        let row = RANK_TABLE.wrapping_add(u.owner(ctx) as u32 * RANK_CLAN_STRIDE);
        let mut lowest = ctx.rd8(row + 1);
        let mut best = 0u32;
        for j in 1..RANK_ENTRIES {
            let v = ctx.rd8(row + j * 2 + 1);
            if lowest > v {
                lowest = v;
                best = j;
            }
        }
        let value = u.rank_value(ctx);
        if lowest < value {
            ctx.wr8(row + best * 2 + 1, value);
            ctx.wr8(row + best * 2, u.kind(ctx));
        }
    }
}

/// Guest `0x441623`: copies the rank table to [`RANK_COPY`], word by word.
#[port(0x441623, check = 0xa5fb_3e29, clobbers = "eax, eflags")]
pub fn save(ctx: &mut Ctx) {
    for i in 0..RANK_BYTES / 2 {
        let v = ctx.rd16(RANK_TABLE + i * 2);
        ctx.wr16(RANK_COPY + i * 2, v);
    }
}

/// Fix C52, for a skirmish: takes the experience out of [`RANK_COPY`], which new units take theirs from. The original
/// clears only [`RANK_TABLE`] for a map loaded by name, so the veterans of the campaign played before stay, and get
/// into the saves. Entries without a rank give nothing and stay as they are.
pub fn forget_carried(ctx: &mut Ctx) {
    if !ctx.rules().has(Fix::C52) {
        return;
    }
    for at in (0..RANK_BYTES).step_by(2).map(|i| RANK_COPY + i) {
        if ctx.rd8(at + 1) != 0 {
            ctx.wr8(at, 0xff);
            ctx.wr8(at + 1, 0);
        }
    }
}

/// Fix C52, for a network game: zeroes [`RANK_COPY`], as in a program that has played nothing yet, so that every
/// peer has the same.
pub fn forget_all_carried(ctx: &mut Ctx) {
    if ctx.rules().has(Fix::C52) {
        for i in 0..RANK_BYTES {
            ctx.wr8(RANK_COPY + i, 0);
        }
    }
}

/// Guest `0x441b6c`: resets the four per-clan records at [`CLAN_RECORDS`]: the word at +0 and
/// the byte at +2 to 0, the words at +4 and +6 to 0xffff.
#[port(0x441b6c, check = 0xc8d3_c3ae, clobbers = "eax, eflags")]
pub fn reset_clan_records(ctx: &mut Ctx) {
    for clan in 0..CLANS {
        let r = CLAN_RECORDS + clan * 8;
        ctx.wr16(r + 4, 0xffff);
        ctx.wr16(r + 6, 0xffff);
        ctx.wr16(r, 0);
        ctx.wr8(r + 2, 0);
    }
}

/// Guest `0x4414ad`: reads the rank copy from the open save file, and the rank table too when
/// the file's `version` is 4 or more (signed).
#[port(0x4414ad, frame = 0x8, abi = "eax=version:u32", check = 0x20bf_3c4a, clobbers = "eax, eflags")]
pub fn load_tables(ctx: &mut Ctx, version: u32) {
    savefile::read(ctx, RANK_COPY, RANK_BYTES);
    if version as i32 >= 4 {
        savefile::read(ctx, RANK_TABLE, RANK_BYTES);
    }
}

/// Guest `0x4414d7`: writes the rank copy and the rank table to the open save file.
#[port(0x4414d7, frame = 0x4, abi = "", check = 0x9ade_de79, clobbers = "eax, eflags")]
pub fn save_tables(ctx: &mut Ctx) {
    savefile::write(ctx, RANK_COPY, RANK_BYTES);
    savefile::write(ctx, RANK_TABLE, RANK_BYTES);
}

/// Guest `0x441fdd`: reads the four [`CLAN_RECORDS`] (0x20 bytes) from the open save file.
#[port(0x441fdd, frame = 0x4, abi = "", check = 0x6aed_0ca1, clobbers = "eax, eflags")]
pub fn load_clan_records(ctx: &mut Ctx) {
    savefile::read(ctx, CLAN_RECORDS, CLANS * 8);
}

/// Guest `0x441fef`: writes the four [`CLAN_RECORDS`] to the open save file.
#[port(0x441fef, frame = 0x4, abi = "", check = 0x6aed_0ca1, clobbers = "eax, eflags")]
pub fn save_clan_records(ctx: &mut Ctx) {
    savefile::write(ctx, CLAN_RECORDS, CLANS * 8);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn rebuild_keeps_the_top_five_per_owner() {
        let mut b = FlatBackend::default();
        UNITS_PTR.set(&mut b.mem, 0x0100_0000);
        let mut ctx = b.ctx();
        // Eight units of owner 1 with values 10..17; unit 8 is idle (state 4).
        for i in 1..=8u32 {
            let u = unit(&ctx, i);
            u.set_owner(&mut ctx, 1);
            u.set_kind(&mut ctx, i as u8);
            u.set_state(&mut ctx, if i == 8 { 4 } else { 7 });
            u.set_rank_value(&mut ctx, 9 + i as u8);
        }
        rebuild(&mut ctx);
        let row = RANK_TABLE + RANK_CLAN_STRIDE;
        let mut kept: Vec<u8> = (0..5).map(|j| ctx.rd8(row + j * 2)).collect();
        kept.sort();
        assert_eq!(kept, [3, 4, 5, 6, 7]);
        assert_eq!(ctx.rd8(RANK_TABLE), 0xff);
        save(&mut ctx);
        assert_eq!(ctx.rd16(RANK_COPY + 10), ctx.rd16(RANK_TABLE + 10));
        clear(&mut ctx);
        assert_eq!((ctx.rd8(row), ctx.rd8(row + 1)), (0xff, 0));
    }

    #[test]
    fn clan_records_reset() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        ctx.wr16(CLAN_RECORDS + 8, 5);
        reset_clan_records(&mut ctx);
        assert_eq!(
            (ctx.rd16(CLAN_RECORDS + 8), ctx.rd16(CLAN_RECORDS + 12), ctx.rd16(CLAN_RECORDS + 30)),
            (0, 0xffff, 0xffff)
        );
    }
}
