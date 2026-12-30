//! Per-clan and per-type tables of the unit subsystem: the start lists of the group table, the
//! unit-type byte rows read from the INI, and freeing the unit tables. Roles are inferred from
//! the code; the names of the INI keys are *unverified*.

use crate::groups;
use crate::layout::sprites::CLAN_TYPE_BYTES;
use crate::layout::units::{CAPTAIN_BONUS, GROUP_TABLE, UNIT_BLOCKS_PTR, UNITS_PTR, UnitStats};
use crate::memory::{alloc_locked, free_locked};
use crate::port::{Ctx, Mem, Regs, port};
use crate::units::ops::group_record_inline;
use crate::units::table::Units;

/// The INI file of the lookups (the path of the main INI, as in `0x418b97`).
const INI_FILE: u32 = 0x508f94;
/// Key and default of the lookup for a unit type; the section name is at +0xc of its stats.
const TYPE_KEY: u32 = 0x4947f5;
const TYPE_DEFAULT: u32 = 0x4947f4;
/// Section, key and default of the lookup for row 0x1a (no unit type).
const LAST_SECTION: u32 = 0x494802;
const LAST_KEY: u32 = 0x4947fc;
const LAST_DEFAULT: u32 = 0x4947fb;
/// The `sscanf` format of one value.
const INI_FORMAT: u32 = 0x494807;
/// Rows of [`CLAN_TYPE_BYTES`], and values in each.
const ROWS: u32 = 0x1b;

/// Guest `0x4411e1`: fills three group records of `clan` ([`crate::units::ops::group_record`]): type 7 gets 0x16 slots
/// and an entry of kind 3 for every building type 0-0x15 except 0x14 that is enabled for the clan
/// ([`crate::buildings::roster::type_enabled`]); type 0xe gets one slot and the entry (7, 6);
/// type 8 gets four slots and the entries (2, 0) to (2, 3). The group list code is inline, as in
/// the original.
#[port(0x4411e1, frame = 0x24, abi = "eax=clan:u8", check = 0x1862_8ddb, clobbers = "eax, eflags")]
pub fn init_group_lists(ctx: &mut Ctx, clan: u8) {
    let list = group_record_inline(ctx, clan, 7);
    groups::reset_inline(ctx, list, 0x16);
    for kind in 0..0x16u8 {
        if crate::buildings::roster::type_enabled(ctx, clan, kind) != 0 && kind != 0x14 {
            let list = group_record_inline(ctx, clan, 7);
            groups::add_inline(ctx, list, 3, kind as u16);
        }
    }
    let list = group_record_inline(ctx, clan, 0xe);
    groups::reset_inline(ctx, list, 1);
    groups::add_inline(ctx, list, 7, 6);
    let list = group_record_inline(ctx, clan, 8);
    groups::reset_inline(ctx, list, 4);
    for v in 0..4 {
        let list = group_record_inline(ctx, clan, 8);
        groups::add_inline(ctx, list, 2, v);
    }
}

/// Guest `0x441459`: fills the start group lists of the four clans ([`init_group_lists`]).
#[port(0x441459, frame = 0x4, check = 0xc95a_af5e, clobbers = "eax, eflags")]
pub fn init_all_group_lists(ctx: &mut Ctx) {
    for clan in 0..4 {
        init_group_lists(ctx, clan);
    }
}

/// Section and key of [`CAPTAIN_BONUS`] (`DIVERS`, `BONUSCAPITAINE`).
const DIVERS_SECTION: u32 = 0x494819;
const CAPTAIN_KEY: u32 = 0x49480a;
/// The key of a type's display name (`NAME`).
const NAME_KEY: u32 = 0x494872;
/// Key, default, the field of the stats and its width in bytes.
type IniInt = (u32, u32, fn(UnitStats) -> u32, u8);

/// The integer keys of a unit type section, in the order they are read: key, default, and the
/// field and its width (bytes) in the type's [`UnitStats`] record. `PORTEE` is stored squared.
const TYPE_INI_INTS: [IniInt; 9] = [
    (0x494820, 5, UnitStats::armour_addr, 1),          // BLINDAGE
    (0x494829, 5, UnitStats::radius_addr, 2),          // RAYON
    (0x49482f, 1, UnitStats::range_sq_addr, 0),        // PORTEE (squared)
    (0x494836, 0xbb8, UnitStats::fatigue_addr, 2),     // FATIGUE
    (0x49483e, 0x64, UnitStats::reload_addr, 2),       // RECHARGE
    (0x494847, 0x78, UnitStats::recruit_time_addr, 2), // TMPSRECRUTE
    (0x494853, 1, UnitStats::cost_potato_addr, 2),     // COUTPATATE
    (0x49485e, 1, UnitStats::cost_rock_addr, 2),       // COUTROCHE
    (0x494868, 1, UnitStats::cost_piece_addr, 2),      // COUTPIECE
];

/// Guest `0x44188b`: loads the unit values of the INI: [`CAPTAIN_BONUS`] (default 2), the type
/// byte row 0x1a ([`load_type_row`]), then for each of the 26 unit types its byte row and the
/// integers of [`TYPE_INI_INTS`] from the section named in its stats (low words; `PORTEE` is
/// stored squared), and its display name, read over the section name (at most 29 characters,
/// the section name being the default).
#[port(0x44188b, frame = 0x1c, check = 0x1f99_ed1f, clobbers = "eax, eflags")]
pub fn load_ini(ctx: &mut Ctx) {
    let file = ctx.host_cstr(INI_FILE);
    let (section, key) = (ctx.host_cstr(DIVERS_SECTION), ctx.host_cstr(CAPTAIN_KEY));
    let v = ctx.host().win32.get_private_profile_int(&section, &key, 2, &file);
    CAPTAIN_BONUS.set(ctx, v as u16);
    load_type_row(ctx, 0x1a);
    for kind in 0..0x1au32 {
        let rec = UnitStats::at(kind);
        let name = rec.name();
        load_type_row(ctx, kind as u8);
        for (key, default, place, width) in TYPE_INI_INTS {
            let (section, key) = (ctx.host_cstr(name), ctx.host_cstr(key));
            let v = ctx.host().win32.get_private_profile_int(&section, &key, default, &file);
            let at = place(rec);
            match width {
                1 => ctx.wr8(at, v as u8),
                2 => ctx.wr16(at, v as u16),
                _ => {
                    ctx.wr16(at, v as u16);
                    ctx.wr16(at, v.wrapping_mul(v) as u16);
                }
            }
        }
        let (section, key) = (ctx.host_cstr(name), ctx.host_cstr(NAME_KEY));
        let (_, text) = ctx.host().win32.get_private_profile_string(&section, &key, &section, 0x1e, &file);
        ctx.host_wr_bytes(name, &text);
    }
}

/// Guest `0x441792`: reads row `row` of [`CLAN_TYPE_BYTES`] from the INI: a comma separated list
/// of 27 numbers under a key of the section of unit type `row` (whose name is in its stats), or of
/// a fixed section for row 0x1a and above. An entry that is missing leaves the value `sscanf`
/// found last.
#[port(0x441792, abi = "eax=row:u8", check = 0x9831_5bb1, clobbers = "eax, eflags")]
pub fn load_type_row(ctx: &mut Ctx, row: u8) {
    // Five saved registers and 0x104 bytes of locals: the line and, at +0xfc, the value read.
    ctx.with_stack(0x118, |ctx, buf| {
        let out = buf + 0xfc;
        let (section, key, default) = if (row as u32) < 0x1a {
            (UnitStats::at(row as u32).name(), TYPE_KEY, TYPE_DEFAULT)
        } else {
            (LAST_SECTION, LAST_KEY, LAST_DEFAULT)
        };
        let (section, key) = (ctx.host_cstr(section), ctx.host_cstr(key));
        let (default, file) = (ctx.host_cstr(default), ctx.host_cstr(INI_FILE));
        let (_, text) = ctx.host().win32.get_private_profile_string(&section, &key, &default, 0xfa, &file);
        ctx.host_wr_bytes(buf, &text);
        let mut at: u16 = 0;
        for i in 0..ROWS {
            ctx.call(0x48c41c, Regs::default(), &[buf.wrapping_add(at as u32), INI_FORMAT, out]);
            let dst = ctx.rd32(CLAN_TYPE_BYTES.get(ctx).wrapping_add(row as u32 * 4)).wrapping_add(i);
            let v = ctx.rd8(out);
            ctx.wr8(dst, v);
            while ctx.rd8(buf.wrapping_add(at as u32)) != 0 && ctx.rd8(buf.wrapping_add(at as u32)) != b',' {
                at = at.wrapping_add(1);
            }
            if ctx.rd8(buf.wrapping_add(at as u32)) != 0 {
                at = at.wrapping_add(1);
            }
        }
    });
}

/// Guest `0x441ade`: frees the unit tables: the four rows of [`GROUP_TABLE`] and the table, the 27
/// rows of [`CLAN_TYPE_BYTES`], the 0x320 blocks of [`UNIT_BLOCKS_PTR`] and that table, then
/// [`CLAN_TYPE_BYTES`] and [`UNITS_PTR`] themselves.
#[port(0x441ade, frame = 0x8, abi = "", check = 0x82d8_6dc1, clobbers = "eax, eflags")]
pub fn free_tables(ctx: &mut Ctx) {
    // The units go back first: the next user of the block may find them there. Whoever still asks for a unit finds it as
    // it was, as in the original.
    let records = ctx.state().units.records.clone();
    ctx.with_memory(free_blocks);
    *ctx.state_mut().units.own_mut() = Units { records, freed: true };
}

fn free_blocks(ctx: &mut Ctx) {
    for i in 0..4u32 {
        let p = ctx.rd32(GROUP_TABLE.get(ctx).wrapping_add(i * 4));
        free_locked(ctx, p);
    }
    let p = GROUP_TABLE.get(ctx);
    free_locked(ctx, p);
    for i in 0..ROWS {
        let p = ctx.rd32(CLAN_TYPE_BYTES.get(ctx).wrapping_add(i * 4));
        free_locked(ctx, p);
    }
    for i in 0..0x320u32 {
        let p = ctx.rd32(UNIT_BLOCKS_PTR.get(ctx).wrapping_add(i * 4));
        free_locked(ctx, p);
    }
    for p in [UNIT_BLOCKS_PTR.get(ctx), CLAN_TYPE_BYTES.get(ctx), UNITS_PTR.get(ctx)] {
        free_locked(ctx, p);
    }
}

/// Guest `0x441a1b`: allocates the unit tables ([`UNITS_PTR`], [`CLAN_TYPE_BYTES`] and its 27
/// rows, [`UNIT_BLOCKS_PTR`] and its 0x320 blocks of 0x200 bytes, [`GROUP_TABLE`] and its four
/// clan rows of 26 group records), then loads the INI values ([`load_ini`]) and resets the groups
/// and units.
#[port(0x441a1b, frame = 0xc, abi = "", check = 0xca61_2f1e, clobbers = "eax, eflags")]
pub fn alloc_tables(ctx: &mut Ctx) {
    alloc_units(ctx);
    let p = alloc_locked(ctx, 0x6c);
    CLAN_TYPE_BYTES.set(ctx, p);
    let p = alloc_locked(ctx, 0xc80);
    UNIT_BLOCKS_PTR.set(ctx, p);
    for i in 0..0x320u32 {
        let p = alloc_locked(ctx, 0x200);
        let at = UNIT_BLOCKS_PTR.get(ctx).wrapping_add(i * 4);
        ctx.wr32(at, p);
    }
    for i in 0..ROWS {
        let p = alloc_locked(ctx, 0x1b);
        let at = CLAN_TYPE_BYTES.get(ctx).wrapping_add(i * 4);
        ctx.wr32(at, p);
    }
    let p = alloc_locked(ctx, 0x10);
    GROUP_TABLE.set(ctx, p);
    for i in 0..4u32 {
        let p = alloc_locked(ctx, 0xa90);
        let at = GROUP_TABLE.get(ctx).wrapping_add(i * 4);
        ctx.wr32(at, p);
    }
    load_ini(ctx);
    crate::units::records::reset_groups_and_units(ctx);
}

/// The block of the units. What is in it is theirs.
fn alloc_units(ctx: &mut Ctx) {
    if ctx.state().units.freed {
        *ctx.state_mut().units.own_mut() = Units::default();
    }
    ctx.with_memory(|ctx| {
        let p = alloc_locked(ctx, 0x35e80);
        UNITS_PTR.set(ctx, p);
    });
}

#[cfg(test)]
mod tests {
    //! The model test of `docs/UNIT_TESTS.md`: synthetic memory, accessors only, one behaviour per test.
    use super::*;
    use crate::layout::units::Unit;
    use crate::port::testing::FlatBackend;

    /// Allocates a table of `rows` pointers, each to a block of `row_size` bytes; returns the table
    /// and its rows.
    fn table_with_rows(ctx: &mut Ctx, rows: u32, row_size: u32) -> (u32, Vec<u32>) {
        let table = alloc_locked(ctx, rows * 4);
        let blocks: Vec<u32> = (0..rows).map(|_| alloc_locked(ctx, row_size)).collect();
        for (i, &b) in blocks.iter().enumerate() {
            ctx.wr32(table + i as u32 * 4, b);
        }
        (table, blocks)
    }

    #[test]
    fn free_tables_releases_every_table_row_and_block() {
        let mut backend = FlatBackend::default();
        let mut ctx = backend.ctx();
        let units = UNITS_PTR.get(&ctx);
        let (groups, group_rows) = table_with_rows(&mut ctx, 4, 0x20);
        GROUP_TABLE.set(&mut ctx, groups);
        let (type_bytes, type_rows) = table_with_rows(&mut ctx, ROWS, 0x1b);
        CLAN_TYPE_BYTES.set(&mut ctx, type_bytes);
        let (blocks, block_rows) = table_with_rows(&mut ctx, 0x320, 0x10);
        UNIT_BLOCKS_PTR.set(&mut ctx, blocks);
        let everything: Vec<u32> =
            [vec![units, groups, type_bytes, blocks], group_rows, type_rows, block_rows].concat();
        for &p in &everything {
            assert!(ctx.host().heap.size(p).is_some(), "{p:#x} is allocated before the call");
        }

        Unit::at(3).set_tile(&mut ctx, 0x1234);
        free_tables(&mut ctx);

        for &p in &everything {
            assert_eq!(ctx.host().heap.size(p), None, "{p:#x} is freed");
        }
        assert_eq!(ctx.rd16(units + 3 * 0x114 + 8), 0x1234, "the units are in their block for whoever gets it next");
        let u = Unit::at(3);
        assert_eq!(u.tile(&ctx), 0x1234, "and are still found");
        ctx.with_memory(|_| ());
        u.set_tile(&mut ctx, 0x4321);
        assert_eq!(u.tile(&ctx), 0x4321);

        alloc_units(&mut ctx);

        assert_ne!(UNITS_PTR.get(&ctx), units);
        assert_eq!((u.tile(&ctx), Unit::at(799).tile(&ctx)), (0, 0), "a new block");
        u.set_tile(&mut ctx, 5);
        assert_eq!(ctx.with_memory(|ctx| ctx.rd16(u.address(ctx) + 8)), 5);
    }
}
