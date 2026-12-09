//! Walks over the unit lists ([`UnitList`]) that start an order on the units of a clan, filter
//! them by owner and type, or admit one unit, and the compound scan `0x472b6c` (P3-036).
//! Roles of the conditions are *unverified*; scenario `m01-lists` runs each through the debug
//! console.

use super::scan::Slots;
use crate::buildings;
use crate::layout::units::{UNITS_PTR, UnitList, unit};
use crate::port::{Ctx, Mem, port};
use crate::units::{self, kinds, ops, orders, records};

/// Guest `0x47312c`: calls [`ops::set_fields_80`] with `a`, `b` and `c` on every active unit of
/// list `clan`.
#[port(
    0x47312c,
    abi = "eax=clan:u8, edx=a:u8, ebx=b:u16, ecx=c:u8",
    check = 0x2f56_3385,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn set_fields_all(ctx: &mut Ctx, clan: u8, a: u8, b: u16, c: u8) {
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot) {
            ops::set_fields_80(ctx, slot, a, b, c);
        }
    }
}

/// Guest `0x47348a`: for every active unit of list `clan` that belongs to `clan` and is of type
/// 0xe, starts state 0x16 towards `tile` ([`orders::start_state_16`]).
#[port(0x47348a, abi = "eax=clan:u8, edx=tile:u16", check = 0xca5f_b1ee, clobbers = "eax, edx, eflags")]
pub fn send_type_0e(ctx: &mut Ctx, clan: u8, tile: u16) {
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot)
            && unit(ctx, slot as u32).owner(ctx) == clan
            && unit(ctx, slot as u32).kind(ctx) == 0xe
        {
            orders::start_state_16(ctx, slot, tile);
        }
    }
}

/// Guest `0x4737e9`: for the first active unit of list `clan` that belongs to `clan` and is of
/// type 4, starts state 0x18 ([`orders::start_state_18`]) with `value`, `mode` and `target`, then
/// stops.
#[port(
    0x4737e9,
    abi = "eax=clan:u8, edx=value:u8, ebx=mode:u8, ecx=target:u16",
    check = 0x4f11_a76e,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn start_first_type_4(ctx: &mut Ctx, clan: u8, value: u8, mode: u8, target: u16) {
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot)
            && unit(ctx, slot as u32).owner(ctx) == clan
            && unit(ctx, slot as u32).kind(ctx) == 4
        {
            orders::start_state_18(ctx, slot, value, mode, target);
            return;
        }
    }
}

/// Guest `0x4738e0`: whether an active unit of list `clan` (the low byte of `eax`) that belongs
/// to `clan` and is of type 0xe has a word at +0xd8 of 10, or at least the byte at +0xda
/// ([`ops::byte_da`]) once one is added when its state is 0x16 ([`records::state_reg`]). The
/// answer is in AL; the rest of EAX is 0, or the caller's own for an empty list.
#[port(0x4738e0, abi = "eax=eax:u32 -> eax", check = 0xce6b_79c6, clobbers = "eflags")]
pub fn any_type_0e_ready(ctx: &mut Ctx, eax: u32) -> u32 {
    let clan = eax as u8;
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if !ops::is_active(ctx, slot)
            || unit(ctx, slot as u32).owner(ctx) != clan
            || unit(ctx, slot as u32).kind(ctx) != 0xe
        {
            continue;
        }
        let word = ctx.rd16(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * 0x114) + 0xd8) as u32;
        if word == 10 {
            return 1;
        }
        let bonus = (records::state_reg(ctx, slot) & 0xff == 0x16) as u32;
        let da = ops::byte_da(ctx, slot) & 0xff;
        if (word + bonus) as i32 >= da as i32 {
            return 1;
        }
    }
    if it.started() { 0 } else { eax & !0xff }
}

/// Guest `0x473999`: whether an active unit of list `clan` (the low byte of `eax`) that belongs
/// to `clan` and is of type 7 has a word at +0xd8 of 10. The answer is in AL; the rest of EAX
/// is that word's high byte when the last unit got as far as it, else 0, or the caller's own
/// for an empty list.
#[port(0x473999, abi = "eax=eax:u32 -> eax", check = 0x8f94_0646, clobbers = "eflags")]
pub fn any_type_07_ready(ctx: &mut Ctx, eax: u32) -> u32 {
    let clan = eax as u8;
    let mut reg = eax;
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        let rec = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * 0x114);
        reg = 0;
        if !ops::is_active(ctx, slot) || ctx.rd8(rec) != clan || ctx.rd8(rec + 1) != 7 {
            continue;
        }
        reg = ctx.rd16(rec + 0xd8) as u32;
        if reg == 10 {
            return 1;
        }
    }
    reg & !0xff
}

/// Guest `0x474067`: sends every active unit of list `clan` whose word at +0x9a differs
/// ([`records::word_9a_differs`]) into building `building` ([`ops::enter_building`]).
#[port(0x474067, abi = "eax=clan:u8, edx=building:u16", check = 0xca5f_b1ee, clobbers = "eax, edx, eflags")]
pub fn enter_changed(ctx: &mut Ctx, clan: u8, building: u16) {
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot) && records::word_9a_differs(ctx, slot) as u8 != 0 {
            ops::enter_building(ctx, slot, building);
        }
    }
}

/// Guest `0x474169` with the register it returns: whether unit `slot` may be put on a list (AL):
/// not in state 0xe, not a type 0x10 in state 0xd unless its mode byte (+0xab) is 0x32, and the
/// byte at +0x72 ([`ops::byte_72`]) set. The rest of EAX is the unit's record address after the
/// state test, 0 after the mode test, else what [`ops::byte_72`] leaves.
#[port(0x474169, abi = "eax=slot:u16 -> eax", check = 0x6559_e3cc, clobbers = "eflags")]
pub fn listable_reg(ctx: &mut Ctx, slot: u16) -> u32 {
    let u = unit(ctx, slot as u32);
    let state = u.state(ctx);
    if state == 0xe {
        return UNITS_PTR.get(ctx).wrapping_add(slot as u32 * 0x114) & !0xff;
    }
    if u.kind(ctx) == 0x10 && state == 0xd && u.mode(ctx) != 0x32 {
        return 0;
    }
    let r = ops::byte_72(ctx, slot);
    (r & !0xff) | (r as u8 != 0) as u32
}

/// Whether unit `slot` may be put on a list ([`listable_reg`]).
fn listable(ctx: &mut Ctx, slot: u16) -> bool {
    listable_reg(ctx, slot) as u8 != 0
}

/// Guest `0x4741cd`: puts unit `slot` on the list of `clan` when it is active, [`listable`], owned
/// by `clan` and not already listed, and the list holds fewer than 0xff: the count grows, the
/// slot is appended and the unit's list flag (+0xbd) is set.
#[port(0x4741cd, abi = "eax=slot:u16, edx=clan:u8", check = 0x01d5_a7ed, clobbers = "eax, edx, eflags")]
pub fn add_to_list(ctx: &mut Ctx, slot: u16, clan: u8) {
    if !ops::is_active(ctx, slot) || !listable(ctx, slot) {
        return;
    }
    if records::owner(ctx, slot) != clan || unit(ctx, slot as u32).list_flag(ctx) != 0 {
        return;
    }
    let list = UnitList::at(clan as u32);
    let n = list.len(ctx) as i32;
    if n < 0xff {
        let n = (n + 1) as u16;
        ctx.wr16(list.addr, n);
        ctx.wr16(list.addr + n as u32 * 2, slot);
        unit(ctx, slot as u32).set_list_flag(ctx, 1);
    }
}

/// Whether the active units of list `clan` all pass `ok`, with at least one active unit.
fn all_active(ctx: &mut Ctx, clan: u8, mut ok: impl FnMut(&mut Ctx, u16) -> bool) -> bool {
    let mut any = false;
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot) {
            if !ok(ctx, slot) {
                return false;
            }
            any = true;
        }
    }
    any
}

/// How many active units of list `clan` pass `ok`.
fn count_active(ctx: &mut Ctx, clan: u8, mut ok: impl FnMut(&mut Ctx, u16) -> bool) -> u32 {
    let mut n = 0u32;
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot) && ok(ctx, slot) {
            n += 1;
        }
    }
    n
}

fn kind_of(ctx: &Ctx, slot: u16) -> u8 {
    unit(ctx, slot as u32).kind(ctx)
}

/// Guest `0x472b6c`: whether unit or building `id` may join the list of `clan` for `mode` (AL; the
/// rest of EAX is not modelled). Any active unit of the list with bit 2 at +0xdc ([`orders::flag_dc_bit2`])
/// answers 0. Mode 1 takes unit `id`: not of type 0x10, of class 0b-11, every active unit of the
/// list of class B; a unit of type 0x11 also needs no active unit of type 8. Mode 3 takes building
/// `id` by its type and owner: see the code. Any other mode answers 0.
#[port(
    0x472b6c,
    frame = 0x20,
    abi = "eax=clan:u8, edx=mode:u8, ebx=id:u16 -> al",
    check = 0xdc42_78b9,
    clobbers = "edx, ebx, eflags"
)]
pub fn admits(ctx: &mut Ctx, clan: u8, mode: u8, id: u16) -> u8 {
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot) && orders::flag_dc_bit2(ctx, slot) != 0 {
            return 0;
        }
    }
    match mode {
        1 => {
            let k = units::kind(ctx, id).0 as u8;
            if k == 0x10 || kinds::class_0b_11(ctx, k as u32) as u8 == 0 {
                return 0;
            }
            if !all_active(ctx, clan, |ctx, s| kinds::class_b(ctx, kind_of(ctx, s) as u32) as u8 != 0) {
                return 0;
            }
            if k != 0x11 {
                return 1;
            }
            (count_active(ctx, clan, |ctx, s| kind_of(ctx, s) == 8) == 0) as u8
        }
        3 => admits_building(ctx, clan, id),
        _ => 0,
    }
}

/// The building half of [`admits`] (mode 3).
fn admits_building(ctx: &mut Ctx, clan: u8, id: u16) -> u8 {
    let bk = buildings::kind(ctx, id) as u8;
    let own = buildings::owner(ctx, id).0 as u8;
    if own == clan || own == 200 {
        let all9 = all_active(ctx, clan, |ctx, s| kind_of(ctx, s) == 9);
        if all9 && bk != 9 {
            return 1;
        }
    }
    if own != clan {
        if bk != 0x10 {
            return 0;
        }
        return all_active(ctx, clan, |ctx, s| kind_of(ctx, s) == 0xa) as u8;
    }
    if bk == 0x15 && (count_active(ctx, clan, |ctx, s| kinds::class_not_3_0b_11(ctx, kind_of(ctx, s)) == 0) == 0) {
        return 1;
    }
    if all_active(ctx, clan, |ctx, s| kinds::class_b(ctx, kind_of(ctx, s) as u32) as u8 != 0) {
        if bk == 2 {
            return 1;
        }
        if bk == 0x13 && (count_active(ctx, clan, |ctx, s| records::word_9a_differs(ctx, s) as u8 != 0) as u16) != 0 {
            return 1;
        }
    }
    if bk == 0xe && all_active(ctx, clan, |ctx, s| kinds::class_0b_11(ctx, kind_of(ctx, s) as u32) as u8 != 0) {
        if count_active(ctx, clan, |ctx, s| records::word_9a_differs(ctx, s) as u8 != 0) as u16 != 0 {
            return 1;
        }
        if count_active(ctx, clan, |ctx, s| ops::byte_da_is_5(ctx, s) as u8 == 0) as u16 != 0 {
            return 1;
        }
    }
    if bk == 0x12 && all_active(ctx, clan, |ctx, s| kind_of(ctx, s) == 0x10) {
        return 1;
    }
    (bk == 8) as u8
}
