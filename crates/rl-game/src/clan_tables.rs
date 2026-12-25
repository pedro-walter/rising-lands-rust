//! The per-clan tables of [`crate::layout::players::ClanEntry`] and
//! [`crate::layout::players::ClanFlag`]. The roles of the fields are *unverified*.

use crate::layout::players::{CLAN_ENTRIES, clan_entry, clan_flag};
use crate::layout::units::UnitStats;
use crate::port::{Ctx, port};
use crate::research::bonus::{Field, bonus};
use crate::rules::Fix;
use crate::savefile;

/// The clan number the callers pass for "nobody" or the black clan: no entry exists.
const NO_CLAN: [u8; 2] = [0xc8, 4];

/// The unit type of the builder.
const BUILDER: u8 = 7;

/// Guest `0x428cc0`: field `field` (0-12) of entry `idx` of `clan`. Fields 0, 3 and 5 are
/// words, the others bytes; field 8 and numbers above 12 read nothing. The clans 4 and 0xc8
/// give 0. Field 8 and numbers above 12 return `ecx` as it was (so `ecx` is an input); the others
/// return the clan's table offset with its low half replaced by the value.
///
/// Field 7 is set by nobody ([`set_field`] 7 writes the byte of field 1), and the builders' field 3 is no
/// better after the second improvement than after the first. With fix C48 both come from the clan's
/// research ([`crate::research::bonus`]).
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
        3 if idx == BUILDER && ctx.rules().has(Fix::C48) => match bonus(ctx, clan, Field::Work, idx) {
            Some(tenths) => reload_less(ctx, idx as u32, tenths as u16) as u32,
            None => e.w4(ctx) as u32,
        },
        7 if ctx.rules().has(Fix::C48) => bonus(ctx, clan, Field::Harvest, idx).unwrap_or(0) as u32,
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

/// The value field 0 of [`set_field`] stores for unit type `kind`: `value` tenths of its
/// `FATIGUE`, with the guest's 32-bit signed product and division.
fn tenths_of_fatigue(ctx: &Ctx, kind: u32, value: u16) -> u16 {
    let f = UnitStats::at(kind).fatigue(ctx) as u32;
    ((value as u32).wrapping_mul(f) as i32 / 10) as u16
}

/// The value field 3 of [`set_field`] stores for unit type `kind`: its `RECHARGE` less ten times
/// `RECHARGE` divided by `value` (a divide error for 0, as in the original).
fn reload_less(ctx: &Ctx, kind: u32, value: u16) -> u16 {
    let r = UnitStats::at(kind).reload(ctx) as i32;
    let q = (r * 10).checked_div(value as i32).expect("divide error at 0x428a67");
    (r - q) as u16
}

/// Guest `0x428878`: sets field `field` of entry `idx` of `clan` ([`clan_entry`]) from `value`;
/// `idx` 0x1e stands for every entry (or a subset, below) for the fields marked so:
///
/// * 0 (all): `w0` = `value` tenths of the type's `FATIGUE` ([`UnitStats`]).
/// * 1 (all: only types 0xc, 0xd and 0xf): `bb`, then the clan's list slots are refreshed
///   ([`crate::units::clan_stats::set_list_slots`]).
/// * 3 (all of class A, [`crate::units::kinds::class_a`]): `w4` = `RECHARGE` less ten times
///   `RECHARGE` / `value`.
/// * 4, 5 (all of class A): `b6`, `w8`. 6 (all): `ba`.
/// * 2, 7, 8, 9, 10, 11: `b2`, `bb`, `bd`, `be`, `b11`, `bf` of entry `idx` alone.
/// * 12: `b10` = `value` - 10, of entry `idx` alone.
///
/// Field numbers above 12 do nothing.
#[port(
    0x428878,
    frame = 0x14,
    abi = "eax=clan:u8, edx=field:u8, ebx=idx:u8, ecx=value:u16",
    check = 0xc2cf_cbc9,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn set_field(ctx: &mut Ctx, clan: u8, field: u8, idx: u8, value: u16) {
    let c = clan as u32;
    let e = |i: u32| clan_entry(c, i);
    let all = idx == 0x1e;
    let (b, i) = (value as u8, idx as u32);
    match field {
        0 if all => {
            for k in 0..CLAN_ENTRIES {
                let v = tenths_of_fatigue(ctx, k, value);
                e(k).set_w0(ctx, v);
            }
        }
        0 => {
            let v = tenths_of_fatigue(ctx, i, value);
            e(i).set_w0(ctx, v);
        }
        1 => {
            if all {
                for k in [0xc, 0xd, 0xf] {
                    e(k).set_bb(ctx, b);
                }
            } else {
                e(i).set_bb(ctx, b);
            }
            crate::units::clan_stats::set_list_slots(ctx, clan);
        }
        2 => e(i).set_b2(ctx, b),
        3 if all => {
            for k in 0..CLAN_ENTRIES {
                if crate::units::kinds::class_a(ctx, k as u8) != 0 {
                    let v = reload_less(ctx, k, value);
                    e(k).set_w4(ctx, v);
                }
            }
        }
        3 => {
            let v = reload_less(ctx, i, value);
            e(i).set_w4(ctx, v);
        }
        4 | 5 if all => {
            for k in 0..CLAN_ENTRIES {
                if crate::units::kinds::class_a(ctx, k as u8) != 0 {
                    if field == 4 {
                        e(k).set_b6(ctx, b);
                    } else {
                        e(k).set_w8(ctx, value);
                    }
                }
            }
        }
        4 => e(i).set_b6(ctx, b),
        5 => e(i).set_w8(ctx, value),
        6 if all => {
            for k in 0..CLAN_ENTRIES {
                e(k).set_ba(ctx, b);
            }
        }
        6 => e(i).set_ba(ctx, b),
        7 => e(i).set_bb(ctx, b),
        8 => e(i).set_bd(ctx, b),
        9 => e(i).set_be(ctx, b),
        10 => e(i).set_b11(ctx, b),
        11 => e(i).set_bf(ctx, b),
        12 => e(i).set_b10(ctx, ((value as i32 * 10 / 10) - 10) as u8),
        _ => {}
    }
}

/// Bytes of one clan's [`clan_entry`]s and of its [`clan_flag`]s.
const ENTRIES_BYTES: u32 = 0x1d4;
const FLAGS_BYTES: u32 = 0x2c;

/// Guest `0x4286a0`: reads the four clans' entries and flags from the open save file, clan by
/// clan.
#[port(0x4286a0, frame = 0xc, abi = "", check = 0x8f4b_2501, clobbers = "eax, eflags")]
pub fn load(ctx: &mut Ctx) {
    for clan in 0..4 {
        savefile::read(ctx, clan_entry(clan, 0).addr, ENTRIES_BYTES);
        savefile::read(ctx, clan_flag(clan, 0).addr, FLAGS_BYTES);
    }
}

/// Guest `0x4286dd`: writes the four clans' entries and flags to the open save file ([`load`]
/// reads them back).
#[port(0x4286dd, frame = 0xc, abi = "", check = 0x8f4b_2501, clobbers = "eax, eflags")]
pub fn save(ctx: &mut Ctx) {
    for clan in 0..4 {
        savefile::write(ctx, clan_entry(clan, 0).addr, ENTRIES_BYTES);
        savefile::write(ctx, clan_flag(clan, 0).addr, FLAGS_BYTES);
    }
}

#[cfg(test)]
mod tests;
