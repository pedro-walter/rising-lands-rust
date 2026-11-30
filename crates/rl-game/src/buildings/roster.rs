//! The per-clan building and unit group tables, the damage table of the INI and the checks on
//! them (P3-014).

use crate::groups;
use crate::layout::buildings::{
    BUILDING_TABLE_4DD6E8, BUILDING_TYPE_ENABLED, Building, CLAN_BUILDING, TYPE_10_TABLE, TYPE_11_TABLE,
};
use crate::misc;
use crate::port::{Ctx, Mem, Regs, port};
use crate::units::records::kind_pair_flag;

/// The INI file read by `0x418b97` (the path of the main INI: a name in the data segment).
const INI_FILE: u32 = 0x508f94;
/// The key the damage values are stored under (`DEGAT`).
const INI_KEY: u32 = 0x494261;
/// The default of the lookup (an empty string).
const INI_DEFAULT: u32 = 0x494260;
/// The `sscanf` format of one value.
const INI_FORMAT: u32 = 0x494267;
/// The section names, 0x34 bytes apart, from this address (the `0x13` byte of each type record).
const SECTION_NAMES: u32 = 0x495d8c + 0x13;
/// Values read from the INI line: the number of comma separated entries.
const INI_VALUES: u16 = 0x1b;

/// Guest `0x418a93`: whether building type `kind` is enabled for `clan` (the byte at
/// `clan * 22 + kind` of [`BUILDING_TYPE_ENABLED`]), except that types 8 and 0xc count as
/// disabled while the selection byte is set.
#[port(0x418a93, abi = "eax=clan:u8, edx=kind:u8 -> eax", check = 0x0708_7b5e, clobbers = "edx, eflags")]
pub fn type_enabled(ctx: &mut Ctx, clan: u8, kind: u8) -> u8 {
    if misc::selection(ctx) != 0 && (kind == 8 || kind == 0xc) {
        return 0;
    }
    BUILDING_TYPE_ENABLED.get(ctx, clan as u32 * 22 + kind as u32)
}

/// Guest `0x418b97`: reads the `DEGAT` line of the INI section of building type `kind` (the
/// section name sits in the type record), a comma separated list of 27 numbers, into
/// [`TYPE_11_TABLE`] when `kind` is 0xb and [`TYPE_10_TABLE`] otherwise (27 bytes each, one more
/// than the tables declare). An entry that is missing leaves the value `sscanf` found last.
#[port(0x418b97, abi = "eax=kind:u8", check = 0x9831_5bb1, clobbers = "eax, eflags")]
pub fn load_damage_table(ctx: &mut Ctx, kind: u8) {
    ctx.with_stack(0x110, |ctx, buf| {
        let out = buf + 0xfc;
        let section = ctx.host_cstr(SECTION_NAMES.wrapping_add(kind as u32 * 0x34));
        let (key, default, file) = (ctx.host_cstr(INI_KEY), ctx.host_cstr(INI_DEFAULT), ctx.host_cstr(INI_FILE));
        let (_, text) = ctx.host().win32.get_private_profile_string(&section, &key, &default, 0xfa, &file);
        ctx.host_wr_bytes(buf, &text);
        let table = if kind == 0xb { TYPE_11_TABLE.addr } else { TYPE_10_TABLE.addr };
        let mut at: u16 = 0;
        for i in 0..INI_VALUES as u32 {
            ctx.call(0x48c41c, Regs::default(), &[buf.wrapping_add(at as u32), INI_FORMAT, out]);
            let v = ctx.rd8(out);
            ctx.wr8(table + i, v);
            while ctx.rd8(buf.wrapping_add(at as u32)) != 0 && ctx.rd8(buf.wrapping_add(at as u32)) != b',' {
                at = at.wrapping_add(1);
            }
            if ctx.rd8(buf.wrapping_add(at as u32)) != 0 {
                at = at.wrapping_add(1);
            }
        }
    });
}

/// Guest `0x41a4c4`: the number of entries of kind 1 and value 9 in the group list at +0xc of
/// building `id`.
#[port(0x41a4c4, abi = "eax=id:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn count_group_kind_9(ctx: &mut Ctx, id: u16) -> u32 {
    groups::count_matching(ctx, Building::at(id as u32).addr + 0xc, 1, 9)
}

/// Guest `0x41a5b8`: whether building `id` holds a unit in its group list at +0xc, in AL: for a
/// type 0x15 building any entry that is not of type 3; for type 2 the same, or else an entry of
/// kind 1 and value 9; for others only the latter. The rest of EAX is that of the last group
/// routine.
#[port(0x41a5b8, abi = "eax=id:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn has_group_unit(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    let list = b.addr + 0xc;
    let kind = b.kind(ctx);
    let r = if kind == 0x15 {
        groups::has_plain_unit(ctx, list)
    } else {
        let plain = if kind == 2 { Some(groups::has_plain_unit(ctx, list)) } else { None };
        match plain {
            Some(r) if r & 0xff != 0 => r,
            _ => groups::count_matching(ctx, list, 1, 9),
        }
    };
    (r & 0xffff_ff00) | (r & 0xff != 0) as u32
}

/// Guest `0x41a860`: when the building of `clan` ([`CLAN_BUILDING`]) is of type 0xf, removes the
/// entry of kind 3 and value 0x14 from the clan's group list of that type and turns the
/// building into type 0x14 (clearing the flag at +0x75 and setting the word at +0x80 to 0x14).
#[port(0x41a860, abi = "eax=clan:u8", check = 0x9c36_f99c, clobbers = "eax, eflags")]
pub fn demote_building(ctx: &mut Ctx, clan: u8) {
    let id = CLAN_BUILDING.get(ctx, clan as u32);
    let b = Building::at(id as u32);
    let kind = b.kind(ctx);
    if kind != 0xf {
        return;
    }
    let list = group_list(clan, kind);
    groups::remove(ctx, list, 3, 0x14);
    ctx.wr8(b.addr + 8, 0x14);
    ctx.wr8(b.addr + 0x75, 0);
    ctx.wr16(b.addr + 0x80, 0x14);
}

/// The group list of building type `kind` for `clan`: 0x68 bytes per type, 0x8f0 per clan from
/// [`BUILDING_TABLE_4DD6E8`].
fn group_list(clan: u8, kind: u8) -> u32 {
    BUILDING_TABLE_4DD6E8.wrapping_add(clan as u32 * 0x8f0).wrapping_add(kind as u32 * 0x68)
}

/// Guest `0x41c76c`: rebuilds the group list of building type `kind` for `clan` (clan 0 to 3; no
/// effect otherwise): resets it to a number of slots by type and adds entries (value 6 and the
/// unit type) for each unit type the clan can train (`kind_pair_flag`); type 6 adds value 4
/// entries for the grid cells (`grid_b` set, `grid_a` clear); types 0xf and 0x14 add one more
/// entry when the building type is enabled.
#[port(0x41c76c, abi = "eax=clan:u8, edx=kind:u8", check = 0x734f_af55, clobbers = "eax, edx, eflags")]
pub fn rebuild_group_list(ctx: &mut Ctx, clan: u8, kind: u8) {
    if clan >= 4 {
        return;
    }
    let list = group_list(clan, kind);
    // (units of a type the clan can train, in order; each added with value 6 and that type)
    let trained = |ctx: &mut Ctx, types: &[u8]| {
        for &t in types {
            if kind_pair_flag(ctx, clan, t) != 0 {
                groups::add(ctx, list, 6, t as u16);
            }
        }
    };
    match kind {
        1 => {
            groups::reset(ctx, list, 4);
            trained(ctx, &[0, 1, 2, 8]);
        }
        2 => {
            groups::reset(ctx, list, 4);
            trained(ctx, &[5, 6, 7]);
        }
        3 => groups::reset(ctx, list, 3),
        5 => {
            groups::reset(ctx, list, 5);
            trained(ctx, &[0xb, 0xc, 0xd, 0xe, 0xf]);
        }
        6 => {
            groups::reset(ctx, list, 5);
            for cell in 0..5u16 {
                if misc::grid_b_reg(ctx, clan, cell) & 0xff != 0 && misc::grid_a_reg(ctx, clan, cell) & 0xff == 0 {
                    groups::add(ctx, list, 4, cell);
                }
            }
        }
        0xd => {
            groups::reset(ctx, list, 2);
            trained(ctx, &[3, 0x19]);
        }
        0xf => {
            groups::reset(ctx, list, 2);
            trained(ctx, &[4]);
            misc::selection(ctx);
            if BUILDING_TYPE_ENABLED.get(ctx, clan as u32 * 22 + 0x14) != 0 {
                groups::add(ctx, list, 3, 0x14);
            }
        }
        0x10 => {
            groups::reset(ctx, list, 1);
            trained(ctx, &[0xa]);
        }
        0x12 => {
            groups::reset(ctx, list, 1);
            trained(ctx, &[0x10]);
        }
        0x14 => {
            groups::reset(ctx, list, 2);
            trained(ctx, &[4]);
            groups::add(ctx, list, 4, 5);
        }
        _ => {}
    }
}
