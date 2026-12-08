//! Scans of the unit lists ([`UnitList`]) that answer whether the units of a clan fit a
//! condition. Each answers in AL (the callers only read AL); the rest of EAX is left to the
//! wrapper. Roles of the conditions are *unverified*.

use crate::buildings;
use crate::layout::units::{UNITS_PTR, UnitList, unit};
use crate::port::{Ctx, Mem, port};
use crate::units::{self, kinds, ops, records, state};

/// The unit slots of list `clan`, in order (the list is read as it stands when called).
pub(super) fn slots(ctx: &Ctx, clan: u8) -> Vec<u16> {
    let list = UnitList::at(clan as u32);
    (0..list.len(ctx)).map(|i| ctx.rd16(list.addr + 2 + i as u32 * 2)).collect()
}

/// Guest `0x4721f9`: whether at least one unit of list `clan` is active ([`ops::is_active`]) and
/// has a word at +0x9a different from its stats word ([`records::word_9a_differs`]).
#[port(0x4721f9, abi = "eax=clan:u8 -> al", check = 0x939f_7582)]
pub fn any_changed(ctx: &mut Ctx, clan: u8) -> u8 {
    let mut found = false;
    for slot in slots(ctx, clan) {
        if ops::is_active(ctx, slot) && records::word_9a_differs(ctx, slot) as u8 != 0 {
            found = true;
        }
    }
    found as u8
}

/// Guest `0x4722a5`: scans list `clan` against the type of building `building`: for a type of 3
/// every active unit must be of unit type 5, 6, 7 or 0xd, for a type of 4 of unit type 5; for
/// any other type the list must have no active unit. The scan stops at the first active unit
/// that does not fit (answer 0); otherwise the answer is 1 when an active unit fitted.
#[port(0x4722a5, abi = "eax=clan:u8, edx=building:u16 -> al", check = 0x053f_f1da, clobbers = "edx, eflags")]
pub fn all_fit_building(ctx: &mut Ctx, clan: u8, building: u16) -> u8 {
    let kind = buildings::kind(ctx, building) as u8;
    let mut any = 0;
    for slot in slots(ctx, clan) {
        if !ops::is_active(ctx, slot) {
            continue;
        }
        let unit_kind = unit(ctx, slot as u32).kind(ctx);
        let fits = match kind {
            3 => matches!(unit_kind, 5 | 6 | 7 | 0xd),
            4 => unit_kind == 5,
            _ => false,
        };
        if !fits {
            return 0;
        }
        any = 1;
    }
    any
}

/// Guest `0x472355`: whether list `clan` has no active unit of a class A type
/// ([`kinds::class_a`]) that is wrong: with `mode` 1 and a unit `unit` of type 0x11 the answer is
/// 0 at once; with 1, any such unit must also be compatible with the type of `unit`
/// ([`state::type_compat_reg`]); a unit of class [`kinds::class_0e_10`] whose byte at +0xda is 0
/// answers 0. A unit that is not of class A answers 0. Mode 5 answers 1 at once.
#[port(
    0x472355,
    frame = 0x18,
    abi = "eax=clan:u8, edx=mode:u8, ebx=unit_slot:u16 -> al",
    check = 0x2337_68e1,
    clobbers = "edx, ebx, eflags"
)]
pub fn check_class_a(ctx: &mut Ctx, clan: u8, mode: u8, unit_slot: u16) -> u8 {
    let mut kind = 0u8;
    match mode {
        5 => return 1,
        1 => {
            kind = units::kind(ctx, unit_slot).0 as u8;
            if kind == 0x11 {
                return 0;
            }
        }
        _ => {}
    }
    for slot in slots(ctx, clan) {
        if !ops::is_active(ctx, slot) {
            continue;
        }
        let k = units::kind(ctx, slot).0 as u8;
        if kinds::class_a(ctx, k) == 0 {
            return 0;
        }
        if mode == 1 && state::type_compat_reg(ctx, k as u32, kind) as u8 == 0 {
            return 0;
        }
        if kinds::class_0e_10(ctx, k) != 0 && ops::byte_da(ctx, slot) as u8 == 0 {
            return 0;
        }
    }
    1
}

/// Guest `0x47242e`: whether list `clan` has an active unit and all of its active units are of
/// unit type `kind` (answer 0 at the first that is not).
#[port(0x47242e, abi = "eax=clan:u8, edx=kind:u8 -> al", check = 0x053f_f1da, clobbers = "edx, eflags")]
pub fn all_of_kind(ctx: &mut Ctx, clan: u8, kind: u8) -> u8 {
    let mut any = 0;
    for slot in slots(ctx, clan) {
        if !ops::is_active(ctx, slot) {
            continue;
        }
        if unit(ctx, slot as u32).kind(ctx) != kind {
            return 0;
        }
        any = 1;
    }
    any
}

/// Guest `0x47248f`, with the register it returns: scans list `clan` (the low byte of `eax`) by
/// `mode`: for each active unit, mode 0 needs a unit of type 6, mode 1 of type 5 or 0xd, mode 2
/// of type 7; any other unit type answers 0 at once. Any other mode never answers 0 early and
/// counts no unit. The answer in AL is 1 when a unit fitted; the rest of EAX is what the scan
/// leaves there (the units table address after a unit of the three modes, else 0 or 1, or the
/// caller's own when the list is empty).
#[port(0x47248f, frame = 0xc, abi = "eax=eax:u32, edx=mode:u8 -> eax", check = 0x053f_f1da, clobbers = "edx, eflags")]
pub fn mode_fit_reg(ctx: &mut Ctx, eax: u32, mode: u8) -> u32 {
    let table = UNITS_PTR.get(ctx);
    let mut reg = eax;
    let mut found = 0;
    for slot in slots(ctx, eax as u8) {
        if !ops::is_active(ctx, slot) {
            reg = 0;
            continue;
        }
        reg = 1;
        let want = match mode {
            0 => &[6][..],
            1 => &[0xd, 5],
            2 => &[7],
            _ => continue,
        };
        reg = table;
        if !want.contains(&unit(ctx, slot as u32).kind(ctx)) {
            return table & !0xff;
        }
        found = 1;
    }
    (reg & !0xff) | found
}

/// Whether list `clan` fits `mode` ([`mode_fit_reg`]).
pub fn mode_fit(ctx: &mut Ctx, clan: u8, mode: u8) -> u8 {
    mode_fit_reg(ctx, clan as u32, mode) as u8
}

/// Guest `0x47295e`: 1 unless an active unit of list `clan` is of unit type 0x10 or 0x11.
#[port(0x47295e, abi = "eax=clan:u8 -> al", check = 0xc806_9d3b)]
pub fn none_of_10_11(ctx: &mut Ctx, clan: u8) -> u8 {
    for slot in slots(ctx, clan) {
        if ops::is_active(ctx, slot) {
            let kind = units::kind(ctx, slot).0 as u8;
            if kinds::class_not_10_11(ctx, kind) == 0 {
                return 0;
            }
        }
    }
    1
}

/// Guest `0x4729b4`: whether list `clan` has an active unit and every active unit is of a class B
/// type ([`kinds::class_b`]); 0 at the first that is not.
#[port(0x4729b4, abi = "eax=clan:u8 -> al", check = 0x8687_6bdc)]
pub fn all_class_b(ctx: &mut Ctx, clan: u8) -> u8 {
    let mut any = 0;
    for slot in slots(ctx, clan) {
        if ops::is_active(ctx, slot) {
            let kind = units::kind(ctx, slot).0 as u8;
            if kinds::class_b(ctx, kind as u32) as u8 == 0 {
                return 0;
            }
            any = 1;
        }
    }
    any
}

/// Guest `0x472a0c`: whether list `clan` has an active unit and every active unit is of type
/// 0xb to 0x11 ([`kinds::class_0b_11`]); 0 at the first that is not.
#[port(0x472a0c, abi = "eax=clan:u8 -> al", check = 0x8687_6bdc)]
pub fn all_class_0b_11(ctx: &mut Ctx, clan: u8) -> u8 {
    let mut any = 0;
    for slot in slots(ctx, clan) {
        if ops::is_active(ctx, slot) {
            let kind = units::kind(ctx, slot).0 as u8;
            if kinds::class_0b_11(ctx, kind as u32) as u8 == 0 {
                return 0;
            }
            any = 1;
        }
    }
    any
}

/// Guest `0x472a64`: whether an active unit of list `clan` has bit 2 of its byte at +0xdc set
/// ([`units::orders::flag_dc_bit2`]).
#[port(0x472a64, abi = "eax=clan:u8 -> al", check = 0xc806_9d3b)]
pub fn any_flag_dc_bit2(ctx: &mut Ctx, clan: u8) -> u8 {
    for slot in slots(ctx, clan) {
        if ops::is_active(ctx, slot) && units::orders::flag_dc_bit2(ctx, slot) != 0 {
            return 1;
        }
    }
    0
}

/// Guest `0x472ab2`: 1 when every active unit of list `clan` is of unit type 5, 6, 7 or 0xd (an
/// empty list answers 1); 0 at the first that is not.
#[port(0x472ab2, abi = "eax=clan:u8 -> al", check = 0xf9db_a9df)]
pub fn all_of_5_6_7_0d(ctx: &mut Ctx, clan: u8) -> u8 {
    for slot in slots(ctx, clan) {
        let kind = units::kind(ctx, slot).0 as u8;
        if ops::is_active(ctx, slot) && !matches!(kind, 5 | 6 | 7 | 0xd) {
            return 0;
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::units::UNITS_PTR;
    use crate::port::testing::FlatBackend;

    /// Puts units `(slot, kind, state)` on list 0 of a flat memory.
    fn setup(units: &[(u16, u8, u8)]) -> FlatBackend {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, 0x40_5000);
        let list = UnitList::at(0);
        list.set_len(&mut ctx, units.len() as u16);
        for (i, &(slot, kind, state)) in units.iter().enumerate() {
            ctx.wr16(list.addr + 2 + 2 * i as u32, slot);
            unit(&ctx, slot as u32).set_kind(&mut ctx, kind);
            unit(&ctx, slot as u32).set_state(&mut ctx, state);
        }
        drop(ctx);
        b
    }

    #[test]
    fn all_of_kind_needs_an_active_unit_and_only_that_kind() {
        let mut b = setup(&[(1, 5, 7), (2, 5, 0)]);
        assert_eq!(all_of_kind(&mut b.ctx(), 0, 5), 1);
        assert_eq!(all_of_kind(&mut b.ctx(), 0, 6), 0);
        let mut b = setup(&[(1, 5, 0)]);
        assert_eq!(all_of_kind(&mut b.ctx(), 0, 5), 0, "no active unit");
        let mut b = setup(&[(1, 5, 7), (2, 6, 7)]);
        assert_eq!(all_of_kind(&mut b.ctx(), 0, 5), 0);
    }

    #[test]
    fn check_class_a_mode_5_is_always_true() {
        let mut b = setup(&[(1, 0x11, 7)]);
        assert_eq!(check_class_a(&mut b.ctx(), 0, 5, 0), 1);
    }

    #[test]
    fn any_changed_is_false_for_an_empty_list() {
        let mut b = setup(&[]);
        assert_eq!(any_changed(&mut b.ctx(), 0), 0);
    }
}
