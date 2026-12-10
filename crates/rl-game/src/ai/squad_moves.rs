//! Units moved between the AI's squads, and what a squad waits for: the helpers of the script's
//! squad steps ([`super::squad_steps`]). `docs/re/AI.md`.

use super::squads::{
    ERR_NO_SQUAD, add_unit_inline, find_kind, first_unit, first_unit_inline, head_addr, next_unit, remove_unit,
    squad_addr, unit_rec,
};
use super::{d6c, tasks};
use crate::layout::ai::*;
use crate::port::{Ctx, Mem, port};

/// The kind of the squad that [`return_to_reserve`] fills.
const RESERVE: u32 = 9;
/// What [`return_to_reserve`] returns when the squad still has units.
pub const UNITS_LEFT: u32 = 0x1a1a_0018;
/// Where a squad of each kind takes units from when the pool has none: 0x10 bytes per kind, a
/// count dword and the address of that many entries of four bytes: the kind of the squad to take
/// from, the unit type, and the number of units (signed) that squad must have more than.
const SQUAD_SOURCES: u32 = 0x4988c0;
/// What a unit of each type is worth, a dword per type.
const UNIT_VALUES: u32 = 0x498cf4;

/// Guest `0x482f34`: moves every unit of squad `squad` to `clan`'s first kind-0 squad, its pool
/// (the units are just dropped when there is none). EAX is not a result its caller reads.
#[port(0x482f34, frame = 0x1c, abi = "eax=clan:u32, edx=squad:u32", check = 0xc7cb_e52e, clobbers = "eax, edx, eflags")]
pub fn return_to_pool(ctx: &mut Ctx, clan: u32, squad: u32) {
    let a = squad_addr(squad);
    if a == 0 {
        return;
    }
    while Squad::from_addr(a).units(ctx) != 0 {
        let slot = first_unit_inline(ctx, squad);
        if slot == 0xffff {
            break;
        }
        move_to_pool(ctx, clan, squad, slot as u16);
    }
}

/// Takes unit `slot` out of `squad` and puts it in `clan`'s first kind-0 squad, if there is one.
fn move_to_pool(ctx: &mut Ctx, clan: u32, squad: u32, slot: u16) {
    remove_unit(ctx, squad, slot);
    let pool = ctx.rd32(head_addr(clan, 0));
    if pool as i32 != -1 {
        add_unit_inline(ctx, pool, slot);
    }
}

/// Guest `0x48300a`: moves the soldiers of squad `squad` (types with bit 9 set in
/// [`UNIT_TYPE_MASKS`]) one at a time to `clan`'s first kind-9 squad, the reserve, until that
/// has the strength it needs ([`reserve_needed`]). Returns 0 when the squad is empty at the end,
/// [`UNITS_LEFT`] when it is not, [`ERR_NO_SQUAD`] when there is no reserve.
#[port(
    0x48300a,
    frame = 0x28,
    abi = "eax=clan:u32, edx=squad:u32 -> eax",
    check = 0x6a82_d0f6,
    clobbers = "edx, eflags"
)]
pub fn return_to_reserve(ctx: &mut Ctx, clan: u32, squad: u32) -> u32 {
    let a = squad_addr(squad);
    if a == 0 {
        return ERR_NO_SQUAD;
    }
    let reserve = ctx.rd32(head_addr(clan, RESERVE));
    if reserve as i32 == -1 {
        return ERR_NO_SQUAD;
    }
    let needed = reserve_needed(ctx, clan) as i32;
    let s = Squad::from_addr(a);
    let mut moved = true;
    while moved && s.units(ctx) != 0 && (strength(ctx, reserve) as i32) < needed {
        moved = false;
        let mut cur = first_unit_inline(ctx, squad);
        while cur != 0xffff && !moved {
            let kind = unit_rec(ctx, cur as u16).kind(ctx) as u32;
            if ctx.rd8(UNIT_TYPE_MASKS.addr + 4 * kind + 1) & 2 != 0 {
                remove_unit(ctx, squad, cur as u16);
                add_unit_inline(ctx, reserve, cur as u16);
                moved = true;
            } else {
                cur = unit_rec(ctx, SQUAD_WALK_UNIT.get(ctx)).squad_next(ctx) as u32;
                SQUAD_WALK_UNIT.set(ctx, cur as u16);
            }
        }
    }
    if s.units(ctx) != 0 { UNITS_LEFT } else { 0 }
}

/// Guest `0x4831a5`: moves the units squad `squad` has above its limit (+0x14) to `clan`'s pool
/// (as [`return_to_pool`]). Returns how many, 0 when the list ends early, or [`ERR_NO_SQUAD`].
#[port(
    0x4831a5,
    frame = 0x20,
    abi = "eax=clan:u32, edx=squad:u32 -> eax",
    check = 0xc3cb_dee2,
    clobbers = "edx, eflags"
)]
pub fn trim_to_pool(ctx: &mut Ctx, clan: u32, squad: u32) -> u32 {
    let a = squad_addr(squad);
    if a == 0 {
        return ERR_NO_SQUAD;
    }
    let s = Squad::from_addr(a);
    let mut n = 0;
    while s.units(ctx) > s.w14(ctx) {
        let slot = first_unit_inline(ctx, squad);
        if slot == 0xffff {
            return 0;
        }
        move_to_pool(ctx, clan, squad, slot as u16);
        n += 1;
    }
    n
}

/// The unit of type `kind` that a squad at `a` may take from `clan`'s other squads, by the table
/// at [`SQUAD_SOURCES`]: the squad that has it and its slot.
fn find_source(ctx: &Ctx, clan: u32, a: u32, kind: u32) -> Option<(u32, u16)> {
    let of_kind = |ctx: &Ctx| SQUAD_SOURCES + 0x10 * Squad::from_addr(a).kind(ctx) as u32;
    let entries = ctx.rd32(of_kind(ctx) + 4);
    if entries == 0 {
        return None;
    }
    let mut i = 0;
    while i < ctx.rd32(of_kind(ctx)) as i32 {
        let e = entries.wrapping_add(4 * i as u32);
        i += 1;
        if ctx.rd8(e + 1) as u32 != kind {
            continue;
        }
        let min = ctx.rd8(e + 2) as i8 as i32;
        let mut cur = ctx.rd32(head_addr(clan, ctx.rd8(e) as u32));
        while cur as i32 != -1 && squad_addr(cur) != 0 {
            let s = Squad::from_addr(squad_addr(cur));
            if s.units(ctx) as i32 > min {
                let mut slot = s.first_unit(ctx);
                while slot != 0xffff {
                    let u = unit_rec(ctx, slot);
                    if u.kind(ctx) as u32 == kind {
                        return Some((cur, slot));
                    }
                    slot = u.squad_next(ctx);
                }
            }
            cur = s.next(ctx) as u32;
        }
    }
    None
}

/// Guest `0x483358`: moves one unit of type `kind` to squad `squad` of `clan`: the first in the
/// clan's pool (its first kind-0 squad), else the first in the squads that the squad's kind may
/// take from ([`find_source`]). Returns its slot (with the upper half [`find_kind`] leaves), or
/// 0xffff when there is none.
#[port(
    0x483358,
    frame = 0x34,
    abi = "eax=clan:u32, edx=squad:u32, ebx=kind:u32 -> eax",
    check = 0xd3d2_5c9e,
    clobbers = "edx, ebx, eflags"
)]
pub fn transfer(ctx: &mut Ctx, clan: u32, squad: u32, kind: u32) -> u32 {
    let a = squad_addr(squad);
    if a == 0 {
        return 0xffff;
    }
    let mut found = find_kind(ctx, clan, kind);
    let from = if found & 0xffff != 0xffff {
        ctx.rd32(head_addr(clan, 0))
    } else {
        match find_source(ctx, clan, a, kind) {
            Some((from, slot)) => {
                found = slot as u32;
                from
            }
            None => return found,
        }
    };
    if remove_unit(ctx, from, found as u16) != 0 || add_unit_inline(ctx, squad, found as u16) != 0 {
        return 0xffff;
    }
    found
}

/// Guest `0x48354e`: moves units of type `kind` to squad `squad` of `clan` ([`transfer`]) until
/// it is at its limit (+0x14) or there are no more. AL is 1 when at least one was moved, else 0; the
/// rest of EAX is what the original leaves there.
#[port(
    0x48354e,
    frame = 0x18,
    abi = "eax=clan:u32, edx=squad:u32, ebx=kind:u32 -> eax",
    check = 0xdb9f_396a,
    clobbers = "edx, ebx, eflags"
)]
pub fn transfer_up_to(ctx: &mut Ctx, clan: u32, squad: u32, kind: u32) -> u32 {
    let a = squad_addr(squad);
    if a == 0 {
        return 0;
    }
    let s = Squad::from_addr(a);
    let (units, limit) = (s.units(ctx), s.w14(ctx));
    if units > limit {
        return a & !0xff;
    }
    let mut left = limit - units;
    if left == 0 {
        return units as u32 & !0xff;
    }
    let mut any = 0;
    loop {
        let slot = transfer(ctx, clan, squad, kind) & 0xffff;
        if slot != 0xffff {
            any = 1;
        }
        left -= 1;
        if left == 0 || slot == 0xffff {
            return (slot & !0xff) | any;
        }
    }
}

/// Guest `0x483881`: sets the most units squad `squad` is to have (+0x14).
#[port(0x483881, abi = "eax=squad:u32, edx=limit:u16", check = 0x54cc_5b2c, clobbers = "eax, eflags")]
pub fn set_limit(ctx: &mut Ctx, squad: u32, limit: u16) {
    let a = squad_addr(squad);
    if a != 0 {
        Squad::from_addr(a).set_w14(ctx, limit);
    }
}

/// Guest `0x483890`: `clan`'s first squad of kind `kind` with fewer units than its limit
/// (+0x14), -1 when none.
#[port(0x483890, abi = "eax=clan:u32, edx=kind:u32 -> eax", check = 0x00db_864a, clobbers = "edx, eflags")]
pub fn find_open(ctx: &mut Ctx, clan: u32, kind: u32) -> u32 {
    let mut cur = ctx.rd32(head_addr(clan, kind));
    while cur as i32 != -1 {
        let a = squad_addr(cur);
        if a == 0 {
            return u32::MAX;
        }
        let s = Squad::from_addr(a);
        if s.units(ctx) < s.w14(ctx) {
            break;
        }
        cur = s.next(ctx) as u32;
    }
    cur
}

/// Guest `0x483ad0`: squad `squad` waits for a unit of type `kind`: it goes to the end of
/// `clan`'s kind-20 list (linked through +4; [`super::squads::join_kind_squad`] takes it out), and
/// task `task`, unless -1, sleeps until then ([`tasks::sleep`]).
#[port(
    0x483ad0,
    frame = 0xc,
    abi = "eax=clan:u32, edx=task:u32, ebx=squad:u32, ecx=kind:u8",
    check = 0x8aff_2d63,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn wait_for_unit(ctx: &mut Ctx, clan: u32, task: u32, squad: u32, kind: u8) {
    let a = squad_addr(squad);
    if a == 0 {
        return;
    }
    let mut link = head_addr(clan, 20);
    loop {
        let next = ctx.rd32(link);
        if next as i32 == -1 {
            break;
        }
        link = squad_addr(next).wrapping_add(4);
    }
    ctx.wr32(link, squad);
    let s = Squad::from_addr(a);
    s.set_d4(ctx, -1);
    s.set_b1a(ctx, kind);
    s.set_d8(ctx, task as i32);
    if task as i32 != -1 {
        tasks::sleep(ctx, task, 0);
    }
}

/// Guest `0x483ec8`: sets which table of event handlers squad `squad` uses (+0x16,
/// [`super::unit_events`]).
#[port(0x483ec8, abi = "eax=squad:u32, edx=handlers:u16", check = 0x54cc_5b2c, clobbers = "eax, eflags")]
pub fn set_handlers(ctx: &mut Ctx, squad: u32, handlers: u16) {
    let a = squad_addr(squad);
    if a != 0 {
        Squad::from_addr(a).set_w16(ctx, handlers);
    }
}

/// Guest `0x4841f4`: task `task` sleeps ([`tasks::sleep`]) until squad `squad` has had the
/// messages `messages` (+0x1c, the task at +8).
#[port(
    0x4841f4,
    frame = 4,
    abi = "eax=task:u32, edx=squad:u32, ebx=messages:u32",
    check = 0x0309_948d,
    clobbers = "eax, edx, eflags"
)]
pub fn wait_message(ctx: &mut Ctx, task: u32, squad: u32, messages: u32) {
    let a = squad_addr(squad);
    if a == 0 {
        return;
    }
    let s = Squad::from_addr(a);
    s.set_d1c(ctx, messages);
    s.set_d8(ctx, task as i32);
    tasks::sleep(ctx, task, 0);
}

/// Guest `0x487508`: the worth of squad `squad`'s active units, summed by type
/// ([`UNIT_VALUES`]).
#[port(0x487508, frame = 8, abi = "eax=squad:u32 -> eax", check = 0xec41_fe76, clobbers = "eflags")]
pub fn strength(ctx: &mut Ctx, squad: u32) -> u32 {
    let a = squad_addr(squad);
    if a == 0 || Squad::from_addr(a).units(ctx) == 0 {
        return 0;
    }
    let mut sum = 0u32;
    let mut slot = first_unit(ctx, squad) as u16;
    while slot != 0xffff {
        if crate::units::ops::is_active(ctx, slot) {
            let kind = unit_rec(ctx, slot).kind(ctx) as u32;
            sum = sum.wrapping_add(ctx.rd32(UNIT_VALUES + 4 * kind));
        }
        slot = next_unit(ctx) as u16;
    }
    sum
}

/// Guest `0x487570`: the strength `clan`'s reserve is to have: its counter at +0x6c
/// ([`d6c`]) times the dword at +8 of its [`AiClanC`].
#[port(0x487570, frame = 8, abi = "eax=clan:u32 -> eax", check = 0xc786_bc4a, clobbers = "eflags")]
pub fn reserve_needed(ctx: &mut Ctx, clan: u32) -> u32 {
    let n = d6c(ctx, clan);
    n.wrapping_mul(AiClanC::at(clan).d8(ctx))
}
