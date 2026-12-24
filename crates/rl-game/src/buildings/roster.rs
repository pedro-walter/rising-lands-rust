//! The per-clan building and unit group tables, the damage table of the INI and the checks on
//! them (P3-014).

use crate::groups;
use crate::layout::buildings::{
    BUILDING_TABLE_4DD6E8, BUILDING_TYPE_ENABLED, Building, BuildingType, CLAN_BUILDING, EXTENT_ADJUST, TYPE_8_LIMIT,
    TYPE_10_TABLE, TYPE_11_TABLE,
};
use crate::misc;
use crate::port::{Ctx, Mem, Regs, port};
use crate::units;
use crate::units::records::kind_pair_flag;

/// The INI file read by `0x418b97` (the path of the main INI: a name in the data segment).
const INI_FILE: u32 = 0x508f94;
/// The key the damage values are stored under (`DEGAT`).
const INI_KEY: u32 = 0x494261;
/// The default of the lookup (an empty string).
const INI_DEFAULT: u32 = 0x494260;
/// The `sscanf` format of one value.
const INI_FORMAT: u32 = 0x494267;
/// Values read from the INI line: the number of comma separated entries.
const INI_VALUES: u16 = 0x1b;

/// Guest `0x418a93`: whether building type `kind` is enabled for `clan` (the byte at
/// `clan * 22 + kind` of [`BUILDING_TYPE_ENABLED`]), except that types 8 and 0xc count as
/// disabled while the selection byte is set.
#[port(0x418a93, frame = 0x4, abi = "eax=clan:u8, edx=kind:u8 -> eax", check = 0x0708_7b5e, clobbers = "edx, eflags")]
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
    // Five saved registers and 0x104 bytes of locals: the line and, at +0xfc, the value read.
    ctx.with_stack(0x118, |ctx, buf| {
        let out = buf + 0xfc;
        let section = ctx.host_cstr(BuildingType::at(kind as u32).name());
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
#[port(0x41a4c4, frame = 0x8, abi = "eax=id:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn count_group_kind_9(ctx: &mut Ctx, id: u16) -> u32 {
    groups::count_matching(ctx, Building::at(id as u32).members().addr, 1, 9)
}

/// Guest `0x41a5b8`: whether building `id` holds a unit in its group list at +0xc, in AL: for a
/// type 0x15 building any entry that is not of type 3; for type 2 the same, or else an entry of
/// kind 1 and value 9; for others only the latter. The rest of EAX is that of the last group
/// routine.
#[port(0x41a5b8, frame = 0x8, abi = "eax=id:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn has_group_unit(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    let list = b.members().addr;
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
    b.set_kind(ctx, 0x14);
    b.set_level_rising(ctx, 0);
    b.set_field_80(ctx, 0x14);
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
#[port(0x41c76c, frame = 0x14, abi = "eax=clan:u8, edx=kind:u8", check = 0x734f_af55, clobbers = "eax, edx, eflags")]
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

/// Sets a word of a type record.
type SetWord = fn(BuildingType, &mut Ctx, u16);

/// The keys of the per-type values read by `0x418c70` (`TMPSCONSTRUCTION`, `COUTPATATE`,
/// `COUTROCHE`), their defaults and where in the type record they go, then the key of the
/// display name.
const TYPE_INI_INTS: [(u32, u32, SetWord); 3] = [
    (0x49426a, 300, |t, ctx, v| t.set_build_time(ctx, v)),
    (0x49427b, 5, |t, ctx, v| t.set_field_08(ctx, v)),
    (0x494286, 5, |t, ctx, v| t.set_field_0a(ctx, v)),
];
const TYPE_INI_NAME_KEY: u32 = 0x494290;
/// The `DIVERS` values read by `0x418c70`: section, key, default and the word they go to, in the
/// order they are read (`VEGETREPOUSSE`, `COUTNOVAPATATE`, `COUTNOVAROCHE`, `DEBITTOTALNOVA`,
/// `FRAMENOVA`, `TEMPSPROPOSITION`, `TEMPSTRANSACTION`, `DELAYRECHARGECANON`,
/// `DELAYRECHARGECATAPULTE`, `RAYONTOURELLEENGIN`, `RAYONTOURELLEBATIMENT`). Each key has its own
/// copy of the section name.
const MISC_INI_INTS: [(u32, u32, u32, u32); 11] = [
    (0x4942a3, 0x494295, 0x200, 0x4973ea),
    (0x4942b9, 0x4942aa, 0x200, 0x495bf4),
    (0x4942ce, 0x4942c0, 0x200, 0x495bf6),
    (0x4942e4, 0x4942d5, 0x200, 0x495bf0),
    (0x4942f5, 0x4942eb, 0x200, 0x495bf2),
    (0x49430d, 0x4942fc, 100, 0x496f90),
    (0x494325, 0x494314, 100, 0x496f92),
    (0x49433f, 0x49432c, 0x1e, 0x495bfa),
    (0x49435d, 0x494346, 0x1e, 0x495bfc),
    (0x494377, 0x494364, 7, 0x495c00),
    (0x494394, 0x49437e, 7, 0x495bfe),
];

/// Guest `0x418c70`: loads the building values of the INI. First the damage tables of types 0xb
/// and 0xa ([`load_damage_table`]); then, for each of the 22 building types, its build time and
/// its two costs (low words of `GetPrivateProfileInt`) and its display name, read over the
/// section name in the type record (at most 29 characters, the section name being the default);
/// then the eleven words of the `DIVERS` section ([`MISC_INI_INTS`]).
#[port(0x418c70, frame = 0x18, abi = "", check = 0x9631_588b, clobbers = "eax, eflags")]
pub fn load_ini(ctx: &mut Ctx) {
    load_damage_table(ctx, 0xb);
    load_damage_table(ctx, 0xa);
    let file = ctx.host_cstr(INI_FILE);
    for kind in 0..22u32 {
        let rec = BuildingType::at(kind);
        let name = rec.name();
        for (key, default, set) in TYPE_INI_INTS {
            let (section, key) = (ctx.host_cstr(name), ctx.host_cstr(key));
            let v = ctx.host().win32.get_private_profile_int(&section, &key, default, &file);
            set(rec, ctx, v as u16);
        }
        let (section, key) = (ctx.host_cstr(name), ctx.host_cstr(TYPE_INI_NAME_KEY));
        let (_, text) = ctx.host().win32.get_private_profile_string(&section, &key, &section, 0x1e, &file);
        ctx.host_wr_bytes(name, &text);
    }
    for (section, key, default, dest) in MISC_INI_INTS {
        let (section, key) = (ctx.host_cstr(section), ctx.host_cstr(key));
        let v = ctx.host().win32.get_private_profile_int(&section, &key, default, &file);
        ctx.wr16(dest, v as u16);
    }
}

/// Guest `0x41f552`: whether building `id` can take unit `slot`, in AL (the rest of EAX is that
/// of the last test, see below).
///
/// * Type 8: while its group list holds fewer entries than half [`TYPE_8_LIMIT`] plus one.
/// * Type 0x13: a unit of type 9 whose word at +0x9a equals its stat word 4 (a full one), or any
///   other unit whose word differs, needs room for one more entry; then the kind 1 entries are
///   counted, those of type 9 that are full apart from the others. A full type 9 unit is taken
///   while the full count is below [`super::extent`] of the building; any other unit while the
///   other count is below [`EXTENT_ADJUST`].
/// * Other types: room for one more entry ([`groups::has_room`], whose EAX is returned).
#[port(
    0x41f552,
    frame = 0x24,
    abi = "eax=id:u16, edx=slot:u16, ebx=n:u16 -> eax",
    check = 0x5b64_a445,
    clobbers = "edx, eflags"
)]
pub fn admits_unit(ctx: &mut Ctx, id: u16, slot: u16, n: u16) -> u32 {
    let b = Building::at(id as u32);
    let list = b.members().addr;
    let full = |ctx: &mut Ctx, slot: u16| {
        let w = units::state::word_9a(ctx, slot);
        w as u16 == units::records::stat_word_4(ctx, slot)
    };
    let is_9 = |ctx: &mut Ctx, slot: u16| units::kind(ctx, slot).0 & 0xff == 9;
    match b.kind(ctx) {
        8 => {
            let len = groups::len_reg(ctx, list) as u16;
            let half = TYPE_8_LIMIT.get(ctx) as u32 / 2 + 1;
            ((len as u32) < half) as u32
        }
        0x13 => {
            // (the word at +0x9a is read before the kind; the kind only when the unit is full)
            if full(ctx, slot) && !is_9(ctx, slot) {
                return 0;
            }
            let ebx = units::state::word_9a(ctx, slot) as u16;
            let room = groups::has_room(ctx, list, 1, ebx);
            if room & 0xff == 0 {
                return room & !0xff;
            }
            let len = groups::len_reg(ctx, list) as u16;
            let (mut others, mut full_9s) = (0u16, 0u16);
            for i in 0..len {
                if groups::kind_at(ctx, list, i) & 0xff != 1 {
                    continue;
                }
                let unit = groups::value_at(ctx, list, i) as u16;
                if is_9(ctx, unit) && full(ctx, unit) {
                    full_9s = full_9s.wrapping_add(1);
                } else {
                    others = others.wrapping_add(1);
                }
            }
            let (count, limit) = if is_9(ctx, slot) && full(ctx, slot) {
                (full_9s, super::extent(ctx, id))
            } else {
                (others, EXTENT_ADJUST.get(ctx))
            };
            ((count as u32) < limit as u32) as u32
        }
        _ => groups::has_room(ctx, list, 1, n),
    }
}
