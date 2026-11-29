//! The per-clan tables of [`crate::layout::players::ClanEntry`] and
//! [`crate::layout::players::ClanFlag`]. The roles of the fields are *unverified*.

use crate::layout::players::{CLAN_ENTRIES, clan_entry, clan_flag};
use crate::port::{Ctx, port};

/// The clan number the callers pass for "nobody" or the black clan: no entry exists.
const NO_CLAN: [u8; 2] = [0xc8, 4];

/// Guest `0x428cc0`: field `field` (0-12) of entry `idx` of `clan`. Fields 0, 3 and 5 are
/// words, the others bytes; field 8 and numbers above 12 read nothing. The clans 4 and 0xc8
/// give 0. Field 8 and numbers above 12 return `ecx` as it was (so `ecx` is an input); the others
/// return the clan's table offset with its low half replaced by the value.
#[port(
    0x428cc0,
    abi = "eax=clan:u8, edx=field:u8, ebx=idx:u8, ecx=ecx:u32 -> eax",
    check = 0xf3fd_c1e9,
    clobbers = "edx, eflags"
)]
pub fn entry_field(ctx: &mut Ctx, clan: u8, field: u8, idx: u8, ecx: u32) -> u32 {
    if NO_CLAN.contains(&clan) {
        return 0;
    }
    let e = clan_entry(clan as u32, idx as u32);
    let v = match field {
        0 => e.w0(ctx) as u32,
        1 => e.bb(ctx) as u32,
        2 => e.b2(ctx) as u32,
        3 => e.w4(ctx) as u32,
        4 => e.b6(ctx) as u32,
        5 => e.w8(ctx) as u32,
        6 => e.ba(ctx) as u32,
        7 => e.bc(ctx) as u32,
        9 => e.be(ctx) as u32,
        10 => e.b11(ctx) as u32,
        11 => e.bf(ctx) as u32,
        12 => e.b10(ctx) as u32,
        _ => return ecx,
    };
    ((clan as u32 * 0x1d4) & 0xffff_0000) | v
}

/// Guest `0x428e71`: zeroes the fields that are reset (all but 0xf-0x11) of the 26 entries of
/// each of the 4 clans.
#[port(0x428e71, abi = "", check = 0x2ff9_dde6, clobbers = "eax, eflags")]
pub fn reset_entries(ctx: &mut Ctx) {
    for clan in 0..4 {
        for idx in 0..CLAN_ENTRIES {
            let e = clan_entry(clan, idx);
            e.set_w0(ctx, 0);
            e.set_b2(ctx, 0);
            e.set_w4(ctx, 0);
            e.set_bc(ctx, 0);
            e.set_b6(ctx, 0);
            e.set_bb(ctx, 0);
            e.set_w8(ctx, 0);
            e.set_ba(ctx, 0);
            e.set_bd(ctx, 0);
            e.set_be(ctx, 0);
        }
    }
}

/// Guest `0x42871a`: stores `value` for `clan` in a table chosen by `table`: 1 sets the `bb`
/// byte of entry `idx` of [`clan_entry`]s (nothing for `idx` 0x1e), 6 sets the first byte of
/// pair `idx` of [`clan_flag`]s, or of all 22 pairs for `idx` 0x1e; other values do nothing.
#[port(
    0x42871a,
    abi = "eax=clan:u8, edx=table:u8, ebx=idx:u8, ecx=value:u8",
    check = 0xdf58_45de,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn set_entry_byte(ctx: &mut Ctx, clan: u8, table: u8, idx: u8, value: u8) {
    match table {
        1 if idx != 0x1e => clan_entry(clan as u32, idx as u32).set_bb(ctx, value),
        6 if idx == 0x1e => {
            for i in 0..crate::layout::players::CLAN_FLAGS {
                clan_flag(clan as u32, i).set_a(ctx, value);
            }
        }
        6 => clan_flag(clan as u32, idx as u32).set_a(ctx, value),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
