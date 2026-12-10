//! AI squads ([`Squad`]): 100 records, linked per clan and kind from [`SQUAD_HEADS`]; each holds
//! a list of units linked through `Unit::squad_next`.
//!
//! The original checks the address of a squad record against 0 before using it (it never is);
//! the ports keep that check.

use crate::layout::ai::*;
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::{Ctx, Mem, port};

/// Returned by [`add_unit`] and [`remove_unit`] for a null squad address.
pub const ERR_NO_SQUAD: u32 = 0x1a1a_0010;
/// Returned by [`remove_unit`] when the unit is not in the squad.
pub const ERR_NOT_MEMBER: u32 = 0x1a1a_0012;

/// The address of squad `i`, as the original computes it (it may wrap).
pub(super) fn squad_addr(i: u32) -> u32 {
    (i << 5).wrapping_add(Squad::BASE)
}

pub(super) fn unit_rec(ctx: &Ctx, slot: u16) -> Unit {
    Unit::from_addr(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE))
}

/// The head of squad kind `kind` of `clan` in [`SQUAD_HEADS`].
pub(super) fn head_addr(clan: u32, kind: u32) -> u32 {
    SQUAD_HEADS.addr.wrapping_add(clan.wrapping_mul(SQUAD_KINDS * 4)).wrapping_add(kind.wrapping_mul(4))
}

/// Guest `0x482939`: puts unit `slot` at the front of squad `squad`; 0, or [`ERR_NO_SQUAD`].
#[port(0x482939, abi = "eax=squad:u32, edx=slot:u16 -> eax", check = 0x8730_4212, clobbers = "edx, eflags")]
pub fn add_unit(ctx: &mut Ctx, squad: u32, slot: u16) -> u32 {
    add_unit_inline(ctx, squad, slot)
}

/// The code of [`add_unit`], for the callers that make it inline (no call).
pub(super) fn add_unit_inline(ctx: &mut Ctx, squad: u32, slot: u16) -> u32 {
    let u = unit_rec(ctx, slot);
    let a = squad_addr(squad);
    if a == 0 {
        return ERR_NO_SQUAD;
    }
    let s = Squad::from_addr(a);
    let first = s.first_unit(ctx);
    u.set_squad_next(ctx, first);
    u.set_squad(ctx, squad);
    let n = s.units(ctx);
    s.set_first_unit(ctx, slot);
    s.set_units(ctx, n.wrapping_add(1));
    0
}

/// Guest `0x4832b1`: takes unit `slot` out of squad `squad`; 0, [`ERR_NO_SQUAD`] or
/// [`ERR_NOT_MEMBER`]. The unit's own link is left as it was.
#[port(0x4832b1, abi = "eax=squad:u32, edx=slot:u16 -> eax", check = 0x2589_9baf, clobbers = "edx, eflags")]
pub fn remove_unit(ctx: &mut Ctx, squad: u32, slot: u16) -> u32 {
    let a = squad_addr(squad);
    if a == 0 {
        return ERR_NO_SQUAD;
    }
    let s = Squad::from_addr(a);
    let mut prev = 0xffffu16;
    let mut cur = s.first_unit(ctx);
    while cur != 0xffff {
        if cur == slot {
            let next = unit_rec(ctx, cur).squad_next(ctx);
            if prev == 0xffff {
                s.set_first_unit(ctx, next);
            } else {
                unit_rec(ctx, prev).set_squad_next(ctx, next);
            }
            let n = s.units(ctx);
            s.set_units(ctx, n.wrapping_sub(1));
            return 0;
        }
        prev = cur;
        cur = unit_rec(ctx, cur).squad_next(ctx);
    }
    ERR_NOT_MEMBER
}

/// The first unit of the squad at `a` that `hit` accepts, as `(a & 0xffff0000) | slot` (the
/// original keeps the slot in the low word of the register that held the address), or 0xffff.
fn scan(ctx: &Ctx, a: u32, mut hit: impl FnMut(&Ctx, Unit) -> bool) -> u32 {
    let mut cur = Squad::from_addr(a).first_unit(ctx);
    while cur != 0xffff {
        let u = unit_rec(ctx, cur);
        if hit(ctx, u) {
            return (a & 0xffff_0000) | cur as u32;
        }
        cur = u.squad_next(ctx);
    }
    0xffff
}

/// The first squad of kind 0 of `clan`, or `None`.
fn first_squad(ctx: &Ctx, clan: u32) -> Option<u32> {
    let head = ctx.rd32(head_addr(clan, 0)) as i32;
    if head == -1 {
        return None;
    }
    let a = squad_addr(head as u32);
    (a != 0).then_some(a)
}

/// Guest `0x483685`: the first unit of `clan`'s first kind-0 squad whose type has bit `bit` set
/// in [`UNIT_TYPE_MASKS`]; see [`scan`] for the value, 0xffff when none.
#[port(0x483685, abi = "eax=clan:u32, edx=bit:u8 -> eax", check = 0xc582_9185, clobbers = "edx, eflags")]
pub fn find_with_mask(ctx: &mut Ctx, clan: u32, bit: u8) -> u32 {
    let Some(a) = first_squad(ctx, clan) else { return 0xffff };
    let mask = 1u32 << (bit & 31);
    scan(ctx, a, |c, u| UNIT_TYPE_MASKS.get(c, u.kind(c) as u32) & mask != 0)
}

/// Guest `0x483747`: the first unit of type `kind` in squad `squad` ([`scan`]), or 0xffff.
#[port(0x483747, abi = "eax=kind:u32, edx=squad:u32 -> eax", check = 0xe8ac_d6ee, clobbers = "edx, eflags")]
pub fn find_kind_in(ctx: &mut Ctx, kind: u32, squad: u32) -> u32 {
    let a = squad_addr(squad);
    if a == 0 {
        return 0xffff;
    }
    scan(ctx, a, |c, u| u.kind(c) as u32 == kind)
}

/// Guest `0x483790`: the first unit of type `kind` in `clan`'s first kind-0 squad ([`scan`]),
/// or 0xffff.
#[port(0x483790, abi = "eax=clan:u32, edx=kind:u32 -> eax", check = 0x84bd_275d, clobbers = "edx, eflags")]
pub fn find_kind(ctx: &mut Ctx, clan: u32, kind: u32) -> u32 {
    let Some(a) = first_squad(ctx, clan) else { return 0xffff };
    scan(ctx, a, |c, u| u.kind(c) as u32 == kind)
}

/// Guest `0x4837f0`: starts a walk over the units of squad `squad` ([`SQUAD_WALK_REC`],
/// [`SQUAD_WALK_UNIT`]); its first unit, or 0xffff.
#[port(0x4837f0, abi = "eax=squad:u32 -> eax", check = 0x22be_2ce2, clobbers = "eflags")]
pub fn first_unit(ctx: &mut Ctx, squad: u32) -> u32 {
    first_unit_inline(ctx, squad)
}

/// The code of [`first_unit`], for the callers that make it inline (no call).
pub(super) fn first_unit_inline(ctx: &mut Ctx, squad: u32) -> u32 {
    let a = squad_addr(squad);
    SQUAD_WALK_REC.set(ctx, a);
    if a == 0 {
        return 0xffff;
    }
    let first = Squad::from_addr(a).first_unit(ctx);
    SQUAD_WALK_UNIT.set(ctx, first);
    first as u32
}

/// Guest `0x483825`: the next unit of the walk [`first_unit`] started, or 0xffff.
#[port(0x483825, abi = "-> eax", check = 0xc6d4_1fa8, clobbers = "eflags")]
pub fn next_unit(ctx: &mut Ctx) -> u32 {
    let cur = SQUAD_WALK_UNIT.get(ctx);
    let next = unit_rec(ctx, cur).squad_next(ctx);
    SQUAD_WALK_UNIT.set(ctx, next);
    next as u32
}

/// Guest `0x483867`: the first squad of kind `kind` of `clan` ([`SQUAD_HEADS`]), -1 for none.
#[port(0x483867, abi = "eax=clan:u32, edx=kind:u32 -> eax", check = 0x00db_864a, clobbers = "edx, eflags")]
pub fn head(ctx: &mut Ctx, clan: u32, kind: u32) -> i32 {
    head_inline(ctx, clan, kind)
}

/// The code of [`head`], for the callers that make it inline (no call).
pub(crate) fn head_inline(ctx: &Ctx, clan: u32, kind: u32) -> i32 {
    ctx.rd32(head_addr(clan, kind)) as i32
}

/// Guest `0x483bd8`: allocates a squad of kind `kind` for `clan` and puts it at the front of
/// that clan's list; its index, or -1 when none is free. The search starts at
/// [`SQUAD_NEXT_FREE`] and does not wrap; that hint then moves one on (back to 0 after 99),
/// wherever the squad was found.
#[port(0x483bd8, abi = "eax=clan:u32, edx=kind:u32 -> eax", check = 0xc7cb_e52e, clobbers = "edx, eflags")]
pub fn alloc(ctx: &mut Ctx, clan: u32, kind: u32) -> i32 {
    let mut i = SQUAD_NEXT_FREE.get(ctx);
    let mut off = i.wrapping_shl(5);
    while off < 0xc80 {
        let s = Squad::from_addr(Squad::BASE.wrapping_add(off as u32));
        if s.used(ctx) == 0 {
            s.set_next(ctx, -1);
            s.set_d4(ctx, -1);
            s.set_units(ctx, 0);
            s.set_w14(ctx, 0x7fff);
            s.set_d8(ctx, -1);
            s.set_dc(ctx, -1);
            s.set_first_unit(ctx, 0xffff);
            s.set_used(ctx, 1);
            s.set_kind(ctx, kind as u8);
            s.set_b1a(ctx, 0xff);
            s.set_w16(ctx, 0xffff);
            s.set_d1c(ctx, 0);
            let b = ctx.rd8(SQUAD_KIND_BYTE.wrapping_add(kind.wrapping_mul(4)));
            s.set_b1b(ctx, b);
            let hint = SQUAD_NEXT_FREE.get(ctx);
            SQUAD_NEXT_FREE.set(ctx, if hint < 99 { hint + 1 } else { 0 });
            let h = head_addr(clan, kind);
            let old = ctx.rd32(h);
            ctx.wr32(h, i as u32);
            ctx.wr32(squad_addr(i as u32), old);
            return i;
        }
        off += 0x20;
        i = i.wrapping_add(1);
    }
    -1
}

/// Guest `0x483ce7`: frees squad `squad` of `clan` (0-99, else nothing): clears its use flag,
/// lowers [`SQUAD_NEXT_FREE`] to it and unlinks it from the clan's list of its kind.
#[port(0x483ce7, abi = "eax=clan:u32, edx=squad:i32", check = 0x7432_1a19, clobbers = "eax, edx, eflags")]
pub fn free(ctx: &mut Ctx, clan: u32, squad: i32) {
    if !(0..100).contains(&squad) {
        return;
    }
    let s = Squad::from_addr(squad_addr(squad as u32));
    s.set_used(ctx, 0);
    if squad < SQUAD_NEXT_FREE.get(ctx) {
        SQUAD_NEXT_FREE.set(ctx, squad);
    }
    let h = head_addr(clan, s.kind(ctx) as u32);
    let mut prev = -1i32;
    let mut cur = ctx.rd32(h) as i32;
    while cur != -1 {
        if cur == squad {
            let next = s.next(ctx);
            if prev == -1 {
                ctx.wr32(h, next as u32);
            } else {
                Squad::from_addr(squad_addr(prev as u32)).set_next(ctx, next);
            }
            return;
        }
        prev = cur;
        cur = Squad::from_addr(squad_addr(cur as u32)).next(ctx);
    }
}

/// Guest `0x483286`: takes unit `slot` out of the first squad of `clan` (its head in
/// [`SQUAD_HEADS`]). With no squad (head -1) it returns `0x1a1a0010` and does nothing.
#[port(0x483286, frame = 0x4, abi = "eax=clan:u32, edx=slot:u16 -> eax", check = 0x00db_864a, clobbers = "edx, eflags")]
pub fn remove_from_clan_head(ctx: &mut Ctx, clan: u32, slot: u16) -> u32 {
    let head = ctx.rd32(SQUAD_HEADS.addr.wrapping_add(clan.wrapping_mul(0x60)));
    if head as i32 == -1 {
        return 0x1a1a_0010;
    }
    remove_unit(ctx, head, slot)
}

/// Guest `0x48270b`: resets every squad record (links -1, no units, +0x14 0x7fff, +0x1a and
/// +0x1b 0xff, nothing used), the next free squad and the heads of the squad lists; then for each
/// clan 0-4 that the computer controls (controller 2) the heads (the first 21 entries) are set to
/// -1 and, but for clan 4, a squad of kind 0 is allocated for it ([`alloc`]) and every active
/// unit of the clan is put in it, in slot order (each becoming the first unit). Returns 0.
#[port(0x48270b, frame = 0x24, abi = "-> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn reset_all(ctx: &mut Ctx) -> u32 {
    for i in 0..100u32 {
        let s = Squad::from_addr(Squad::BASE.wrapping_add(i * 0x20));
        s.set_next(ctx, -1);
        s.set_d4(ctx, -1);
        s.set_d8(ctx, -1);
        s.set_dc(ctx, -1);
        s.set_first_unit(ctx, 0xffff);
        s.set_units(ctx, 0);
        s.set_w14(ctx, 0x7fff);
        s.set_w16(ctx, 0xffff);
        s.set_used(ctx, 0);
        s.set_kind(ctx, 0);
        s.set_b1a(ctx, 0xff);
        s.set_b1b(ctx, 0xff);
        s.set_d1c(ctx, 0);
    }
    SQUAD_NEXT_FREE.set(ctx, 0);
    for clan in 0..5u32 {
        if crate::players::controller(ctx, clan as u8) != 2 {
            continue;
        }
        let heads = SQUAD_HEADS.addr.wrapping_add(clan * 0x60);
        for k in 0..20 {
            ctx.wr32(heads + 4 * k, 0xffff_ffff);
        }
        ctx.wr32(heads + 0x50, 0xffff_ffff);
        if clan == 4 || alloc(ctx, clan, 0) == -1 {
            continue;
        }
        for slot in 0..0x320u16 {
            if !crate::units::ops::is_active(ctx, slot) {
                continue;
            }
            let u = Unit::from_addr(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE));
            if u.owner(ctx) as u32 != clan {
                continue;
            }
            let squad = ctx.rd32(heads);
            let at = squad.wrapping_shl(5).wrapping_add(Squad::BASE);
            if at == 0 {
                continue;
            }
            let s = Squad::from_addr(at);
            u.set_squad_next(ctx, s.first_unit(ctx));
            u.set_squad(ctx, squad);
            let units = s.units(ctx);
            s.set_first_unit(ctx, slot);
            s.set_units(ctx, units.wrapping_add(1));
        }
    }
    0
}

/// What [`join_kind_squad`] returns when it put the unit in a squad it found.
pub const JOINED_KIND_SQUAD: u32 = 0x1a1a_0017;
/// What [`join_kind_squad`] returns when it put the unit in the fallback squad.
pub const JOINED_FALLBACK: u32 = 0x1a1a_0016;

/// Guest `0x4838d1`: puts unit `slot` in a squad of its owner's kind-20 list ([`SQUAD_HEADS`])
/// whose byte at +0x1a equals the unit's type: the unit is added ([`add_unit`]), the squad's
/// task (+8) is reset when it has one ([`super::tasks::reset`], value 1), the squad is taken out
/// of the list (linked through +4) and its byte at +0x1a cleared; the result is [`JOINED_KIND_SQUAD`]. With no such
/// squad the unit is added to `fallback` instead and the result is [`JOINED_FALLBACK`].
#[port(
    0x4838d1,
    frame = 0x18,
    abi = "eax=slot:u32, edx=fallback:u32 -> eax",
    check = 0xc7cb_e52e,
    clobbers = "edx, eflags"
)]
pub fn join_kind_squad(ctx: &mut Ctx, slot: u32, fallback: u32) -> u32 {
    let (owner, kind) = {
        let u = unit_rec(ctx, slot as u16);
        (u.owner(ctx), u.kind(ctx))
    };
    let head = head_addr(owner as u32, 20);
    let mut prev = -1i32;
    let mut cur = ctx.rd32(head) as i32;
    while cur != -1 {
        let s = Squad::from_addr(squad_addr(cur as u32));
        if s.b1a(ctx) == kind {
            add_unit_inline(ctx, cur as u32, slot as u16);
            let task = s.d8(ctx);
            if task != -1 {
                super::tasks::reset(ctx, task as u32, 1);
            }
            let next = s.d4(ctx);
            if prev == -1 {
                ctx.wr32(head, next as u32);
            } else {
                Squad::from_addr(squad_addr(prev as u32)).set_d4(ctx, next);
            }
            s.set_b1a(ctx, 0xff);
            return JOINED_KIND_SQUAD;
        }
        prev = cur;
        cur = s.d4(ctx);
    }
    add_unit_inline(ctx, fallback, slot as u16);
    JOINED_FALLBACK
}

/// Guest `0x483d95`: breaks up the squads of `clan` of kinds 1-19: each squad's units are taken
/// out one by one and added to the clan's first kind-0 squad (just dropped from the squad when
/// there is none), then the squad is freed ([`free`]). [`first_unit`] and [`add_unit`] are
/// inline, as in the original.
#[port(0x483d95, frame = 0x3c, abi = "eax=clan:u32", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn disband(ctx: &mut Ctx, clan: u32) {
    for kind in 1..20 {
        loop {
            let squad = ctx.rd32(head_addr(clan, kind)) as i32;
            if squad == -1 {
                break;
            }
            let at = squad_addr(squad as u32);
            if at != 0 {
                while Squad::from_addr(at).units(ctx) != 0 {
                    let unit = first_unit_inline(ctx, squad as u32);
                    if unit == 0xffff {
                        break;
                    }
                    remove_unit(ctx, squad as u32, unit as u16);
                    let target = ctx.rd32(head_addr(clan, 0)) as i32;
                    if target != -1 {
                        add_unit_inline(ctx, target as u32, unit as u16);
                    }
                }
            }
            free(ctx, clan, squad);
        }
    }
}
