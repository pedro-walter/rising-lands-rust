//! Scans of the unit lists ([`UnitList`]) that answer whether the units of a clan fit a
//! condition. Each answers in AL; the rest of EAX is what the original's last step leaves
//! there. Roles of the conditions are *unverified*.

use crate::buildings;
use crate::layout::units::{UNITS_PTR, UnitList, unit};
use crate::port::{Ctx, Mem, port};
use crate::units::{self, kinds, ops, records, state};

/// The unit slots of list `clan`, in order. As in the original, the count word is read again
/// before each entry and an entry only when it is reached, so a scan that stops early reads no
/// further.
pub(super) struct Slots {
    list: UnitList,
    i: u16,
}

impl Slots {
    pub(super) fn new(clan: u8) -> Self {
        Slots { list: UnitList::at(clan as u32), i: 0 }
    }

    /// Whether the scan has stepped over an entry yet (for the registers an empty list leaves).
    pub(super) fn started(&self) -> bool {
        self.i != 0
    }

    pub(super) fn next(&mut self, ctx: &Ctx) -> Option<u16> {
        if self.i >= self.list.len(ctx) {
            return None;
        }
        let slot = ctx.rd16(self.list.addr + 2 + self.i as u32 * 2);
        self.i += 1;
        Some(slot)
    }
}

/// Guest `0x4721f9`: whether at least one unit of list `clan` is active ([`ops::is_active`]) and
/// has a word at +0x9a different from its stats word ([`records::word_9a_differs`]). The whole
/// list is counted: EAX is the count's high byte over the answer.
#[port(0x4721f9, abi = "eax=clan:u8 -> eax", check = 0x939f_7582, clobbers = "eflags")]
pub fn any_changed(ctx: &mut Ctx, clan: u8) -> u32 {
    let mut n = 0u16;
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot) && records::word_9a_differs(ctx, slot) as u8 != 0 {
            n = n.wrapping_add(1);
        }
    }
    (n as u32 & 0xff00) | (n != 0) as u32
}

/// Guest `0x4722a5`: scans list `clan` against the type of building `building`: for a type of 3
/// every active unit must be of unit type 5, 6, 7 or 0xd, for a type of 4 of unit type 5; for
/// any other type the list must have no active unit. The scan stops at the first active unit
/// that does not fit (answer 0, EAX 0); otherwise the answer is 1 when an active unit fitted,
/// over `clan << 9` in EAX.
#[port(0x4722a5, abi = "eax=clan:u8, edx=building:u16 -> eax", check = 0x053f_f1da, clobbers = "edx, eflags")]
pub fn all_fit_building(ctx: &mut Ctx, clan: u8, building: u16) -> u32 {
    let kind = buildings::kind(ctx, building) as u8;
    let mut any = 0;
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
        if !ops::is_active(ctx, slot) {
            continue;
        }
        let fits = match kind {
            3 => matches!(unit(ctx, slot as u32).kind(ctx), 5 | 6 | 7 | 0xd),
            4 => unit(ctx, slot as u32).kind(ctx) == 5,
            _ => false,
        };
        if !fits {
            return 0;
        }
        any = 1;
    }
    (clan as u32) << 9 | any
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
    let mut it = Slots::new(clan);
    while let Some(slot) = it.next(ctx) {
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

/// Guest `0x47242e`: whether list `clan` (the low byte of `eax`) has an active unit and all of
/// its active units are of unit type `kind` (answer 0 at the first that is not). The rest of
/// EAX is what the scan leaves there: the record offset of the last active unit, 0 after an
/// inactive one, the caller's own for an empty list.
#[port(0x47242e, abi = "eax=eax:u32, edx=kind:u8 -> eax", check = 0x053f_f1da, clobbers = "edx, eflags")]
pub fn all_of_kind(ctx: &mut Ctx, eax: u32, kind: u8) -> u32 {
    let (mut reg, mut any) = (eax, 0);
    let mut it = Slots::new(eax as u8);
    while let Some(slot) = it.next(ctx) {
        if !ops::is_active(ctx, slot) {
            reg = 0;
            continue;
        }
        reg = slot as u32 * 0x114;
        if unit(ctx, slot as u32).kind(ctx) != kind {
            return reg & !0xff;
        }
        any = 1;
    }
    (reg & !0xff) | any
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
    let mut it = Slots::new(eax as u8);
    while let Some(slot) = it.next(ctx) {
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

/// Guest `0x47295e`: 1 unless an active unit of list `clan` (the low byte of `eax`) is of unit
/// type 0x10 or 0x11. The rest of EAX is 0, or the caller's own for an empty list.
#[port(0x47295e, abi = "eax=eax:u32 -> eax", check = 0xc806_9d3b, clobbers = "eflags")]
pub fn none_of_10_11(ctx: &mut Ctx, eax: u32) -> u32 {
    let mut it = Slots::new(eax as u8);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot) {
            let kind = units::kind(ctx, slot).0 as u8;
            if kinds::class_not_10_11(ctx, kind) == 0 {
                return 0;
            }
        }
    }
    if it.started() { 1 } else { (eax & !0xff) | 1 }
}

/// Guest `0x4729b4`: whether list `clan` (the low byte of `eax`) has an active unit and every active unit is of a class B
/// type ([`kinds::class_b`]); 0 at the first that is not, with the rest of
/// EAX as the test leaves it. Otherwise the rest of EAX is what the last step left: the test's
/// answer, 0 after an inactive unit, the caller's own for an empty list.
#[port(0x4729b4, abi = "eax=eax:u32 -> eax", check = 0x8687_6bdc, clobbers = "eflags")]
pub fn all_class_b(ctx: &mut Ctx, eax: u32) -> u32 {
    let (mut reg, mut any) = (eax, 0);
    let mut it = Slots::new(eax as u8);
    while let Some(slot) = it.next(ctx) {
        if !ops::is_active(ctx, slot) {
            reg = 0;
            continue;
        }
        let kind = units::kind(ctx, slot).0 & 0xff;
        reg = kinds::class_b(ctx, kind);
        if reg as u8 == 0 {
            return reg;
        }
        any = 1;
    }
    (reg & !0xff) | any
}

/// Guest `0x472a0c`: whether list `clan` (the low byte of `eax`) has an active unit and every active unit is of type
/// 0xb to 0x11 ([`kinds::class_0b_11`]); 0 at the first that is not, with the rest of
/// EAX as the test leaves it. Otherwise the rest of EAX is what the last step left: the test's
/// answer, 0 after an inactive unit, the caller's own for an empty list.
#[port(0x472a0c, abi = "eax=eax:u32 -> eax", check = 0x8687_6bdc, clobbers = "eflags")]
pub fn all_class_0b_11(ctx: &mut Ctx, eax: u32) -> u32 {
    let (mut reg, mut any) = (eax, 0);
    let mut it = Slots::new(eax as u8);
    while let Some(slot) = it.next(ctx) {
        if !ops::is_active(ctx, slot) {
            reg = 0;
            continue;
        }
        let kind = units::kind(ctx, slot).0 & 0xff;
        reg = kinds::class_0b_11(ctx, kind);
        if reg as u8 == 0 {
            return reg;
        }
        any = 1;
    }
    (reg & !0xff) | any
}

/// Guest `0x472a64`: whether an active unit of list `clan` (the low byte of `eax`) has bit 2 of
/// its byte at +0xdc set ([`units::orders::flag_dc_bit2`]). The rest of EAX is 0, or the
/// caller's own for an empty list.
#[port(0x472a64, abi = "eax=eax:u32 -> eax", check = 0xc806_9d3b, clobbers = "eflags")]
pub fn any_flag_dc_bit2(ctx: &mut Ctx, eax: u32) -> u32 {
    let mut it = Slots::new(eax as u8);
    while let Some(slot) = it.next(ctx) {
        if ops::is_active(ctx, slot) && units::orders::flag_dc_bit2(ctx, slot) != 0 {
            return 1;
        }
    }
    if it.started() { 0 } else { eax & !0xff }
}

/// Guest `0x472ab2`: 1 when every active unit of list `clan` (the low byte of `eax`) is of unit
/// type 5, 6, 7 or 0xd (an empty list answers 1); 0 at the first that is not. The type is read
/// before the activity test. The rest of EAX is 0, or the caller's own for an empty list.
#[port(0x472ab2, abi = "eax=eax:u32 -> eax", check = 0xf9db_a9df, clobbers = "eflags")]
pub fn all_of_5_6_7_0d(ctx: &mut Ctx, eax: u32) -> u32 {
    let mut it = Slots::new(eax as u8);
    while let Some(slot) = it.next(ctx) {
        let kind = units::kind(ctx, slot).0 as u8;
        if ops::is_active(ctx, slot) && !matches!(kind, 5 | 6 | 7 | 0xd) {
            return 0;
        }
    }
    if it.started() { 1 } else { (eax & !0xff) | 1 }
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
        assert_eq!(all_of_kind(&mut b.ctx(), 0, 5) as u8, 1);
        assert_eq!(all_of_kind(&mut b.ctx(), 0, 6) as u8, 0);
        let mut b = setup(&[(1, 5, 0)]);
        assert_eq!(all_of_kind(&mut b.ctx(), 0, 5) as u8, 0, "no active unit");
        let mut b = setup(&[(1, 5, 7), (2, 6, 7)]);
        assert_eq!(all_of_kind(&mut b.ctx(), 0, 5) as u8, 0);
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
