//! The unit lists at 0x508728, one per area: a count word, then unit slot words
//! ([`crate::layout::units::UnitList`]). A unit on a list has the flag at +0xbd
//! ([`crate::layout::units::Unit::list_flag`]). Role inferred from these ports, *unverified*.

use crate::layout::units::{UNITS_PTR, Unit, UnitList, unit};
use crate::port::{Ctx, Mem, port};
use crate::units;

/// Guest `0x472174`: `1` in AL when unit `slot` is on a list (flag set) and its owner is `owner`,
/// else `0`. EAX keeps the unit's address above the low byte.
#[port(0x472174, abi = "eax=owner:u8, edx=slot:u16 -> eax", check = 0xf25c_ecd2, clobbers = "edx, eflags")]
pub fn unit_on_list_reg(ctx: &mut Ctx, owner: u8, slot: u16) -> u32 {
    let p = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
    let u = Unit::from_addr(p);
    let hit = u.list_flag(ctx) != 0 && u.owner(ctx) == owner;
    (p & !0xff) | hit as u32
}

/// Guest `0x4721a8`: the first slot of list `i`, or `0xffff` when the list is empty. The upper
/// half of EAX holds `i << 9` above 16 bits, as the original leaves it.
#[port(0x4721a8, abi = "eax=i:u8 -> eax", check = 0x6351_4c4e, clobbers = "eflags")]
pub fn first_slot_reg(ctx: &mut Ctx, i: u8) -> u32 {
    let list = UnitList::at(i as u32);
    let off = (i as u32) << 9;
    if list.len(ctx) != 0 { (off & 0xffff_0000) | ctx.rd16(list.addr + 2) as u32 } else { 0xffff }
}

/// Guest `0x4721ce`: the count word of list `i`, with the upper half of EAX as in
/// [`first_slot_reg`].
#[port(0x4721ce, abi = "eax=i:u8 -> eax", check = 0xdef0_a575, clobbers = "eflags")]
pub fn len_reg(ctx: &mut Ctx, i: u8) -> u32 {
    let off = (i as u32) << 9;
    (off & 0xffff_0000) | UnitList::at(i as u32).len(ctx) as u32
}

/// Guest `0x47253d`: list `i`'s count word, reduced to its high byte and a non-zero flag in the
/// low byte (`(count & 0xff00) | (count != 0)`).
#[port(0x47253d, abi = "eax=i:u8 -> eax", check = 0xdef0_a575, clobbers = "eflags")]
pub fn len_flags(ctx: &mut Ctx, i: u8) -> u16 {
    let v = UnitList::at(i as u32).len(ctx);
    (v & 0xff00) | (v != 0) as u16
}

/// Guest `0x472555`: sets the count of all four lists to zero.
#[port(0x472555, abi = "", check = 0x11f0_aec7, clobbers = "eflags")]
pub fn clear_lens(ctx: &mut Ctx) {
    for i in 0..4 {
        UnitList::at(i).set_len(ctx, 0);
    }
}

/// Guest `0x472576`: removes the first entry equal to `value` from list `i` and shifts the
/// entries after it down by one. Each entry it passes before the match clears the list flag of
/// unit `value` (the original clears it on every such pass, so the effect is the same).
#[port(0x472576, abi = "eax=value:u16, edx=i:u8", check = 0x724f_adc2, clobbers = "eax, edx, eflags")]
pub fn remove(ctx: &mut Ctx, value: u16, i: u8) {
    let list = UnitList::at(i as u32);
    let base = list.addr;
    let count = list.len(ctx);
    let mut found = false;
    let mut j: u16 = 1;
    while j <= count {
        let at = base.wrapping_add(2 * j as u32);
        if found {
            let v = ctx.rd16(at);
            ctx.wr16(at.wrapping_sub(2), v);
        } else {
            if ctx.rd16(at) == value {
                found = true;
            }
            unit(ctx, value as u32).set_list_flag(ctx, 0);
        }
        j = j.wrapping_add(1);
    }
    if found {
        list.set_len(ctx, count.wrapping_sub(1));
    }
}

/// Takes unit `slot` off its list when its flag is set: clears the flag and removes it from the
/// list of its owner ([`remove`]).
fn leave_list(ctx: &mut Ctx, slot: u16) {
    if unit(ctx, slot as u32).list_flag(ctx) != 0 {
        unit(ctx, slot as u32).set_list_flag(ctx, 0);
        let owner = units::records::owner(ctx, slot);
        remove(ctx, slot, owner);
    }
}

/// Guest `0x472648`: takes unit `slot` off its list when it is on one ([`leave_list`]).
#[port(0x472648, abi = "eax=slot:u16", check = 0x37b7_79d5, clobbers = "eax, eflags")]
pub fn leave(ctx: &mut Ctx, slot: u16) {
    leave_list(ctx, slot);
}

/// Guest `0x47268b`: takes every active unit of owner `owner` that is on a list off it, for the
/// 800 unit slots in turn ([`leave_list`]).
#[port(0x47268b, frame = 0x10, abi = "eax=owner:u8", check = 0x939f_7582, clobbers = "eax, eflags")]
pub fn leave_all_of(ctx: &mut Ctx, owner: u8) {
    for slot in 0..0x320u16 {
        if units::ops::is_active(ctx, slot)
            && unit(ctx, slot as u32).list_flag(ctx) != 0
            && unit(ctx, slot as u32).owner(ctx) == owner
        {
            leave_list(ctx, slot);
        }
    }
}

/// Guest `0x4726f7`: for every active unit of owner `owner`: clears its filter byte (+0xbc) when
/// it equals `value`, then sets it to `value` when the unit is on a list.
#[port(0x4726f7, abi = "eax=owner:u8, edx=value:u8", check = 0x4396_eacd, clobbers = "eax, edx, eflags")]
pub fn tag_listed_units(ctx: &mut Ctx, owner: u8, value: u8) {
    for slot in 0..0x320u16 {
        if !units::ops::is_active(ctx, slot) || units::records::owner(ctx, slot) != owner {
            continue;
        }
        let u = unit(ctx, slot as u32);
        if u.filter_byte(ctx) == value {
            u.set_filter_byte(ctx, 0);
        }
        if u.list_flag(ctx) != 0 {
            u.set_filter_byte(ctx, value);
        }
    }
}

pub mod scan;
pub mod walk;

#[cfg(test)]
mod scan_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod walk_tests;
