//! Research state per clan, lab workers and the item tables. Layout in
//! [`crate::layout::research`]; `docs/re/AI.md`, `docs/re/DEBUG.md`.

use crate::layout::research::{
    DISCOVERIES_THIS_MISSION, ITEM_TABLES, ITEMS_PER_AREA, LAB_WORKERS, ResearchItem, ResearchState,
};
use crate::layout::units::LIST_OWNER;
use crate::port::{Ctx, Mem, port};
use crate::{buildings, clan_tables, messages, misc, savefile, units};

/// Guest `0x470554`: the lab discoveries of this mission for clan `i` (`DISCOVERIES_THIS_MISSION`).
#[port(0x470554, abi = "eax=i:u8 -> eax", check = 0x2f0d_bd83, clobbers = "eflags")]
pub fn discoveries(ctx: &mut Ctx, i: u8) -> u8 {
    DISCOVERIES_THIS_MISSION.get(ctx, i as u32)
}

/// Guest `0x470b37`: sets the area clan `i` is researching ([`ResearchState::area`]).
#[port(0x470b37, abi = "eax=i:u8, edx=area:u8", check = 0xe1f0_aa2e, clobbers = "eax, eflags")]
pub fn set_area(ctx: &mut Ctx, i: u8, area: u8) {
    ResearchState::at(i as u32).set_area(ctx, area);
}

/// Guest `0x470bf7`: adds `d` (wrapping) to the lab workers of clan `i`.
#[port(0x470bf7, abi = "eax=i:u8, edx=d:u16", check = 0x9b38_a71e, clobbers = "eax, eflags")]
pub fn add_lab_workers(ctx: &mut Ctx, i: u8, d: u16) {
    let v = LAB_WORKERS.get(ctx, i as u32).wrapping_add(d);
    LAB_WORKERS.set(ctx, i as u32, v);
}

/// Guest `0x470c3d`: the first dword of research item `i` of `area`. The original computes the
/// item's address from the area's table with no range check.
#[port(0x470c3d, abi = "eax=i:u16, edx=area:u16 -> eax", check = 0x68f8_4744, clobbers = "edx, eflags")]
pub fn item_word(ctx: &mut Ctx, i: u16, area: u16) -> u32 {
    let table = ITEM_TABLES[0].wrapping_add((area as u32).wrapping_mul(ITEMS_PER_AREA * ResearchItem::STRIDE));
    ctx.rd32(table.wrapping_add((i as u32).wrapping_mul(ResearchItem::STRIDE)))
}

/// Guest `0x4714f0`: copies the 64 bytes of the four [`ResearchState`] records onto the 64 bytes
/// after them, dword by dword.
#[port(0x4714f0, abi = "", check = 0xcbdb_da45, clobbers = "eax, eflags")]
pub fn copy_states(ctx: &mut Ctx) {
    let base = ResearchState::at(0).addr;
    for k in 0..16 {
        let v = ctx.rd32(base + 4 * k);
        ctx.wr32(base + 0x40 + 4 * k, v);
    }
}

/// Guest `0x4717a2`: the progress (a double) of clan `i`, pushed on the FPU stack. EAX returns
/// `i << 4`, the offset of its record.
#[port(0x4717a2, abi = "eax=i:u8 -> eax, st0", check = 0xe1f0_aa2e, clobbers = "eflags")]
pub fn progress(ctx: &mut Ctx, i: u8) -> (u32, f64) {
    ((i as u32) << 4, ResearchState::at(i as u32).progress(ctx))
}

/// Guest `0x4717b1`: the area clan `i` is researching.
#[port(0x4717b1, abi = "eax=i:u8 -> eax", check = 0xe1f0_aa2e, clobbers = "eflags")]
pub fn area(ctx: &mut Ctx, i: u8) -> u8 {
    ResearchState::at(i as u32).area(ctx)
}

/// Guest `0x4717c2`: the byte at `off` bytes into the record of clan `i` (the level bytes at
/// offset 0 and the area at 4 are the usual cases).
#[port(0x4717c2, abi = "eax=i:u8, edx=off:u16 -> eax", check = 0x8d19_2e05, clobbers = "eflags")]
pub fn record_byte(ctx: &mut Ctx, i: u8, off: u16) -> u8 {
    ctx.rd8(ResearchState::at(i as u32).addr.wrapping_add(off as u32))
}

/// Ini file path of the guest (`RISING.INI`, the path built at start-up).
const INI_FILE: u32 = 0x508f94;

/// The ini sections of the four research areas ([`ITEM_TABLES`] order): the guest address of the
/// section name (the item number is appended to it), then the addresses of the keys `TEMPS`
/// (the first dword), `MISSION`, `EFFET`, `PARAM1`, `PARAM2`, `PARAM3` and `APPARITION`, and the
/// default of `PARAM1`.
const INI_AREAS: [(u32, [u32; 7], u32); 4] = [
    (0x494bbc, [0x494bc8, 0x494bcd, 0x494bd5, 0x494bdb, 0x494be2, 0x494be9, 0x494bf0], 1),
    (0x494bfb, [0x494c05, 0x494c0a, 0x494c12, 0x494c18, 0x494c1f, 0x494c26, 0x494c2d], 1),
    (0x494c38, [0x494c43, 0x494c48, 0x494c50, 0x494c56, 0x494c5d, 0x494c64, 0x494c6b], 1),
    (0x494c76, [0x494c80, 0x494c85, 0x494c8d, 0x494c93, 0x494c9a, 0x494ca1, 0x494ca8], 2),
];

/// Guest `0x470560`: loads the 30 research items of each of the four areas from the ini, in table
/// order (agriculture, military, civil, religion). The section of an item is the area's name with
/// the item number appended; the keys are read in this order: the first dword (default 65000),
/// `MISSION` (+5, default 100), `EFFET` (+6, 0xff), `PARAM1` (+7, 1 or 2 for religion), `PARAM2`
/// (+8, 0), `PARAM3` (+9, 0) and `APPARITION` (+4, 100). Each is stored as a byte except the first.
#[port(0x470560, abi = "", check = 0x1c62_9427, clobbers = "eax, eflags")]
pub fn load_ini(ctx: &mut Ctx) {
    let file = ctx.host_cstr(INI_FILE);
    for (area, (name, keys, param1)) in INI_AREAS.into_iter().enumerate() {
        let prefix = ctx.host_cstr(name);
        let keys = keys.map(|k| ctx.host_cstr(k));
        for i in 0..ITEMS_PER_AREA {
            let section = format!("{prefix}{i}");
            let rec = ITEM_TABLES[area] + i * ResearchItem::STRIDE;
            let defaults = [65000, 100, 0xff, param1, 0, 0, 100];
            let mut values = [0u32; 7];
            for (v, (key, default)) in values.iter_mut().zip(keys.iter().zip(defaults)) {
                *v = ctx.host().win32.get_private_profile_int(&section, key, default, &file);
            }
            ctx.wr32(rec, values[0]);
            for (off, v) in [(5, values[1]), (6, values[2]), (7, values[3]), (8, values[4]), (9, values[5])] {
                ctx.wr8(rec + off, v as u8);
            }
            ctx.wr8(rec + 4, values[6] as u8);
        }
    }
}

/// Reads or writes the research state of the four clans in the save-file order: per clan its
/// four level bytes, the area byte, the progress (8 bytes), then four bytes at
/// [`DISCOVERIES_THIS_MISSION`] (the same address for every clan, as the original does).
fn transfer_states(ctx: &mut Ctx, io: fn(&mut Ctx, u32, u32) -> u32) {
    for clan in 0..4u32 {
        let record = ResearchState::at(clan).addr;
        for level in 0..4 {
            io(ctx, record + level, 1);
        }
        io(ctx, record + 4, 1);
        io(ctx, record + 8, 8);
        io(ctx, DISCOVERIES_THIS_MISSION.addr, 4);
    }
}

/// Guest `0x4709f9`: reads the research state from the open save file ([`transfer_states`]), then
/// the second copy of the states (0x40 bytes after the first): from the file when `version` is 4
/// or more (signed compare), else copied from the first. Then the clan tables are read.
#[port(0x4709f9, abi = "eax=version:u32", check = 0x6477_9d10, clobbers = "eax, eflags")]
pub fn load_state(ctx: &mut Ctx, version: u32) {
    transfer_states(ctx, savefile::read);
    let copy = ResearchState::at(0).addr + 0x40;
    if (version as i32) < 4 {
        for k in 0..16 {
            let v = ctx.rd32(copy - 0x40 + 4 * k);
            ctx.wr32(copy + 4 * k, v);
        }
    } else {
        savefile::read(ctx, copy, 0x40);
    }
    clan_tables::load(ctx);
}

/// Guest `0x470aa9`: writes the research state to the open save file ([`load_state`] reads it),
/// then the second copy of the states and the clan tables.
#[port(0x470aa9, abi = "", check = 0x85b9_c2b1, clobbers = "eax, eflags")]
pub fn save_state(ctx: &mut Ctx) {
    transfer_states(ctx, savefile::write);
    savefile::write(ctx, ResearchState::at(0).addr + 0x40, 0x40);
    clan_tables::save(ctx);
}

/// Guest `0x470b46`: clears the second copy of the research states of the four clans (the five
/// bytes at +0 to +4 and the dwords at +8 and +0xc of each record) and the lab discoveries of
/// this mission, then resets the clan table entries.
#[port(0x470b46, abi = "", check = 0x13bb_d66d, clobbers = "eax, eflags")]
pub fn reset_copy(ctx: &mut Ctx) {
    for clan in 0..4u32 {
        let record = ResearchState::at(clan).addr + 0x40;
        for off in 0..5 {
            ctx.wr8(record + off, 0);
        }
        ctx.wr32(record + 8, 0);
        ctx.wr32(record + 0xc, 0);
        DISCOVERIES_THIS_MISSION.set(ctx, clan, 0);
    }
    clan_tables::reset_entries(ctx);
}

/// The item record `i` of `area` (no range check, like the original).
fn item_addr(area: u16, i: u16) -> u32 {
    ITEM_TABLES[0]
        .wrapping_add(area as u32 * ITEMS_PER_AREA * ResearchItem::STRIDE)
        .wrapping_add(i as u32 * ResearchItem::STRIDE)
}

/// Guest `0x470f98`: applies the effect of research item `item` of `area` to clan `clan`.
/// `announce` 1 posts the message 10 (area * 100 + item) when the clan is the player's and the
/// item has no effect (0xff) or an appearance chance of 100. The item's `EFFET` byte (+6) then
/// selects:
///
/// * 0, by `PARAM1` (+7): 1, flag the pair (clan, `PARAM2`) as available and refresh the
///   buildings, then for `PARAM2` 0xb, 0xd or 0xf enable building type 5 and rebuild the clan's
///   unit group lists; 3, enable the building type `PARAM2` and rebuild the group lists, then by
///   `PARAM2`: 0xd flags pair 3, 0x10 pair 0xa, 0x12 pairs 0x10 and 0x11, each with a building
///   refresh, 0x14 a refresh alone; 4, set grid cell `PARAM2` for the clan and rebuild the
///   group list of type 6.
/// * 1, with `PARAM1` up to 0xc: set field `PARAM1` of the clan tables ([`clan_tables::set_field`]).
/// * 2, with `PARAM1` 1 or 6: set the entry byte table `PARAM1` ([`clan_tables::set_entry_byte`]).
///
/// `PARAM2` and `PARAM3` are the entry and the value the last two take.
#[port(
    0x470f98,
    abi = "eax=clan:u8, edx=item:u16, ebx=area:u16, ecx=announce:u8",
    check = 0xc887_22b1,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn apply_item(ctx: &mut Ctx, clan: u8, item: u16, area: u16, announce: u8) {
    let rec = item_addr(area, item);
    let effect = ctx.rd8(rec + 6);
    if (effect == 0xff || ctx.rd8(rec + 4) == 0x64) && announce == 1 && clan == LIST_OWNER.get(ctx) {
        messages::push(ctx, 0xa, (area as u32 * 100).wrapping_add(item as u32) as u16);
    }
    if !matches!(effect, 0..=2) {
        return;
    }
    let param1 = ctx.rd8(rec + 7);
    let param2 = match (effect, param1) {
        (0, 1 | 3 | 4) | (1, 0..=0xc) | (2, 1 | 6) => ctx.rd8(rec + 8),
        _ => return,
    };
    let param3 = if effect == 0 { 0 } else { ctx.rd8(rec + 9) };
    match effect {
        0 => match param1 {
            1 => {
                units::ops::set_pair_flag(ctx, clan, param2);
                buildings::upkeep::refresh_all(ctx);
                if matches!(param2, 0xb | 0xd | 0xf) {
                    buildings::enable_type(ctx, clan, 5);
                    units::tables::init_group_lists(ctx, clan);
                }
            }
            3 => {
                buildings::enable_type(ctx, clan, param2);
                units::tables::init_group_lists(ctx, clan);
                match param2 {
                    0xd => {
                        units::ops::set_pair_flag(ctx, clan, 3);
                        buildings::upkeep::refresh_all(ctx);
                    }
                    0x10 => {
                        units::ops::set_pair_flag(ctx, clan, 0xa);
                        buildings::upkeep::refresh_all(ctx);
                    }
                    0x12 => {
                        units::ops::set_pair_flag(ctx, clan, 0x10);
                        units::ops::set_pair_flag(ctx, clan, 0x11);
                        buildings::upkeep::refresh_all(ctx);
                    }
                    0x14 => buildings::upkeep::refresh_all(ctx),
                    _ => {}
                }
            }
            4 => {
                misc::grid_b_set(ctx, clan, param2 as u16);
                buildings::roster::rebuild_group_list(ctx, clan, 6);
            }
            _ => {}
        },
        1 if param1 <= 0xc => clan_tables::set_field(ctx, clan, param1, param2, param3 as u16),
        2 if matches!(param1, 1 | 6) => clan_tables::set_entry_byte(ctx, clan, param1, param2, param3),
        _ => {}
    }
}
