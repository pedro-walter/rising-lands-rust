//! Research state per clan, lab workers and the item tables. Layout in
//! [`crate::layout::research`]; `docs/re/AI.md`, `docs/re/DEBUG.md`.

use crate::layout::players::CONTROLLER_AI;
use crate::layout::research::{
    CIVIL, DISCOVERIES_THIS_MISSION, ITEM_TABLES, ITEMS_PER_AREA, LAB_WORKERS, RELIGION, ResearchItem, ResearchState,
    item,
};
use crate::layout::units::LIST_OWNER;
use crate::port::{Ctx, F80, Mem, port};
use crate::rules::Fix;
use crate::{buildings, campaign, clan_tables, messages, misc, players, savefile, units};

pub mod bonus;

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
/// section name (the item number is appended to it), then the addresses of the keys `COUT`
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
#[port(0x4709f9, frame = 0x14, abi = "eax=version:u32", check = 0x6477_9d10, clobbers = "eax, eflags")]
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
    pass_dropped_all(ctx);
}

/// Guest `0x470aa9`: writes the research state to the open save file ([`load_state`] reads it),
/// then the second copy of the states and the clan tables.
#[port(0x470aa9, frame = 0x14, abi = "", check = 0x85b9_c2b1, clobbers = "eax, eflags")]
pub fn save_state(ctx: &mut Ctx) {
    transfer_states(ctx, savefile::write);
    savefile::write(ctx, ResearchState::at(0).addr + 0x40, 0x40);
    clan_tables::save(ctx);
}

/// Guest `0x470b46`: clears the second copy of the research states of the four clans (the five
/// bytes at +0 to +4 and the dwords at +8 and +0xc of each record) and the lab discoveries of
/// this mission, then resets the clan table entries.
#[port(0x470b46, frame = 0xc, abi = "", check = 0x13bb_d66d, clobbers = "eax, eflags")]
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
    frame = 0xc,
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

/// The byte of clan `st`'s level for `area` (the area is a byte, with no range check).
fn level_addr(st: ResearchState, area: u8) -> u32 {
    st.addr.wrapping_add(area as u32)
}

/// Raises the level of the area the clan researches by one (a byte) and resets its progress.
fn advance_level(ctx: &mut Ctx, st: ResearchState) {
    let at = level_addr(st, st.area(ctx));
    let v = ctx.rd8(at).wrapping_add(1);
    ctx.wr8(at, v);
    st.set_progress(ctx, 0.0);
    pass_dropped(ctx, st);
}

/// The item (of the civil area) that gives the helicopter, and the one that gives the heliport, which
/// unlocks the helicopter with it.
const HELICOPTER_ITEM: u32 = 21;
const HELIPORT_ITEM: u32 = 9;

/// Fix C48: a clan does not research the helicopter it has had since the heliport, but goes on to the next
/// item. What it has done for it already (a game saved by the original rules) counts for that one.
fn pass_dropped(ctx: &mut Ctx, st: ResearchState) {
    if !ctx.rules().has(Fix::C48) || st.level(ctx, CIVIL) as u32 != HELICOPTER_ITEM {
        return;
    }
    let gives = |ctx: &Ctx, i, what: [u8; 2]| {
        let it = item(CIVIL, i);
        it.effect(ctx) == 0 && [it.params(ctx, 0), it.params(ctx, 1)] == what
    };
    // A mod may have given either item another meaning.
    if gives(ctx, HELICOPTER_ITEM, [1, 0x10]) && gives(ctx, HELIPORT_ITEM, [3, 0x12]) {
        st.set_level(ctx, CIVIL, HELICOPTER_ITEM as u8 + 1);
    }
}

/// [`pass_dropped`] for every clan, for levels that come from a saved game or from the mission before.
fn pass_dropped_all(ctx: &mut Ctx) {
    for c in 0..4 {
        pass_dropped(ctx, ResearchState::at(c));
    }
}

/// Whether the item at `rec` is defined (its effect byte is not 0xff) and the mission number
/// stored at `+off` is not above the campaign mission.
fn available(ctx: &mut Ctx, rec: u32, off: u32) -> bool {
    ctx.rd8(rec + 6) != 0xff && (ctx.rd8(rec + off) as i32) <= campaign::mission(ctx).0 as i32
}

/// Whether clan `c` made the two discoveries that a mission allows. A skirmish has no next mission and no
/// such limit.
fn full(ctx: &mut Ctx, c: u32) -> bool {
    DISCOVERIES_THIS_MISSION.get(ctx, c) >= 2 && !crate::skirmish::playing(ctx)
}

/// P6-43: the percentage clan `clan`'s research item is at, computed as the page between missions
/// does ([`crate::screen`], `enter_research`). `None` when nothing is being researched: two
/// discoveries were made this mission, the item is not defined or of a later mission (in each case
/// [`lab_tick`] adds nothing to it), or its cost is 0 (a divide error in the original).
pub fn shown_percent(ctx: &mut Ctx, clan: u8) -> Option<u16> {
    let c = clan as u32;
    if full(ctx, c) {
        return None;
    }
    let st = ResearchState::at(c);
    let area = st.area(ctx);
    let level = ctx.rd8(level_addr(st, area));
    let rec = item_addr(area as u16, level as u16);
    if !available(ctx, rec, 5) {
        return None;
    }
    let done = st.progress(ctx) as u16 as u32;
    let total = ctx.rd32(rec) & 0xffff;
    (done * 100).checked_div(total).map(|p| p as u16)
}

/// Guest `0x470b9c`: clears the saved research records of the four clans (the 16 bytes after
/// each live record, [`copy_states`]) and their discoveries of this mission, resets the clan
/// tables and reloads the items from the ini.
#[port(0x470b9c, frame = 0xc, abi = "", check = 0x13bb_d66d, clobbers = "eax, eflags")]
pub fn reset_saved(ctx: &mut Ctx) {
    for c in 0..4u32 {
        let saved = ResearchState::at(c).addr + 0x40;
        ctx.wr32(saved, 0);
        ctx.wr8(saved + 4, 0);
        ctx.wr32(saved + 8, 0);
        ctx.wr32(saved + 0xc, 0);
        DISCOVERIES_THIS_MISSION.set(ctx, c, 0);
    }
    clan_tables::reset_entries(ctx);
    load_ini(ctx);
}

/// Guest `0x47125c`: one research step for each clan with fewer than two discoveries this
/// mission. When the item of the clan's area and level is defined and its `MISSION` is not above
/// the campaign mission, the lab workers add `2 - 1/workers` to the progress (0 for no workers)
/// and are cleared; when the item's cost (a dword) is not above the progress, the item is
/// discovered ([`finish_item_of`]). An undefined item moves the clan on to the next area; an item
/// of a later mission whose `APPARITION` is not 100 is skipped (level up, progress reset). With
/// fix C22 a computer clan does not go on to religion before mission 7, whose items it could not
/// research yet, but to the area after it.
#[port(0x47125c, frame = 0x2c, abi = "", check = 0x1062_8143, clobbers = "eax, eflags")]
pub fn lab_tick(ctx: &mut Ctx) {
    pass_dropped_all(ctx);
    for c in 0..4u32 {
        if full(ctx, c) {
            continue;
        }
        let st = ResearchState::at(c);
        let area = st.area(ctx);
        let level = ctx.rd8(level_addr(st, area));
        let rec = item_addr(area as u16, level as u16);
        if available(ctx, rec, 5) {
            let workers = LAB_WORKERS.get(ctx, c);
            let add = if workers == 0 { 0.0 } else { 2.0 - 1.0 / workers as f64 };
            let progress = st.progress(ctx) + add;
            st.set_progress(ctx, progress);
            LAB_WORKERS.set(ctx, c, 0);
            let area = st.area(ctx);
            let level = ctx.rd8(level_addr(st, area));
            let cost = ctx.rd32(item_addr(area as u16, level as u16)) as f64;
            let rel = F80::from_f64(cost).compare(F80::from_f64(progress));
            let mut f = ctx.fpu();
            f.set_cc(rel.cc());
            ctx.set_fpu(&f);
            if !matches!(rel, rl_mem::x87::Rel::Greater) {
                let n = DISCOVERIES_THIS_MISSION.get(ctx, c).wrapping_add(1);
                DISCOVERIES_THIS_MISSION.set(ctx, c, n);
                apply_item(ctx, c as u8, level as u16, area as u16, 1);
                advance_level(ctx, st);
            }
        } else if ctx.rd8(rec + 6) == 0xff {
            let mut next = (area as u32 + 1) % 4;
            if next == RELIGION
                && ctx.rules().has(Fix::C22)
                && players::controller(ctx, c as u8) == CONTROLLER_AI
                && (campaign::mission(ctx).0 as u32) < 7
            {
                next = 0;
            }
            st.set_area(ctx, next as u8);
        } else if ctx.rd8(rec + 4) != 0x64 {
            advance_level(ctx, st);
        }
    }
}

/// Guest `0x47149d`: clan `clan` finishes the item it researches: its lab workers are cleared,
/// the item is applied (announced) and its level raised ([`advance_level`]).
#[port(0x47149d, abi = "eax=clan:u8", check = 0xbcff_4ba5, clobbers = "eax, eflags")]
pub fn finish_item(ctx: &mut Ctx, clan: u8) {
    let st = ResearchState::at(clan as u32);
    LAB_WORKERS.set(ctx, clan as u32, 0);
    let area = st.area(ctx);
    let level = ctx.rd8(level_addr(st, area));
    apply_item(ctx, clan, level as u16, area as u16, 1);
    advance_level(ctx, st);
}

/// Guest `0x47150f`: restores the research state of the four clans from the saved records, then
/// applies (silently) each defined item below the clan's level in every area, clears the
/// discoveries of this mission and, per area, finishes the items from the clan's level on while
/// they are defined and their `MISSION` is not above the campaign mission (an item whose
/// `APPARITION` is above it is only skipped).
#[port(0x47150f, frame = 0x20, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn restore_and_apply(ctx: &mut Ctx) {
    misc::reset_type_flags(ctx);
    clan_tables::reset_entries(ctx);
    for c in 0..4u32 {
        let rec = ResearchState::at(c).addr;
        for k in 0..4 {
            let v = ctx.rd32(rec + 0x40 + 4 * k);
            ctx.wr32(rec + 4 * k, v);
        }
    }
    for c in 0..4u32 {
        for area in 0..4u16 {
            let mut k: i32 = 0;
            while k < ctx.rd8(ResearchState::at(c).addr + area as u32) as i32 {
                if ctx.rd8(item_addr(area, k as u16) + 6) != 0xff {
                    apply_item(ctx, c as u8, k as u16, area, 0);
                }
                k += 1;
            }
        }
    }
    for c in 0..4u32 {
        DISCOVERIES_THIS_MISSION.set(ctx, c, 0);
        let st = ResearchState::at(c);
        for area in 0..4u16 {
            let mut k: u16 = 0;
            while available(ctx, item_addr(area, k), 5) {
                let at = st.addr + area as u32;
                if ctx.rd8(at) as i32 <= k as i32 && available(ctx, item_addr(area, k), 4) {
                    apply_item(ctx, c as u8, k, area, 1);
                    ctx.wr8(at, (k as u8).wrapping_add(1));
                }
                k = k.wrapping_add(1);
            }
        }
    }
    pass_dropped_all(ctx);
}

/// Guest `0x4716fe`: applies (silently) every defined item of the 30 of each area for each clan
/// and sets its level of that area to the item's index plus one.
#[port(0x4716fe, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn unlock_all(ctx: &mut Ctx) {
    for c in 0..4u32 {
        for area in 0..4u16 {
            for k in 0..ITEMS_PER_AREA as u16 {
                if ctx.rd8(item_addr(area, k) + 6) != 0xff {
                    apply_item(ctx, c as u8, k, area, 0);
                    ctx.wr8(ResearchState::at(c).addr + area as u32, k as u8 + 1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod bonus_tests;
