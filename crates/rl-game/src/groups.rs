//! Member lists: the 0x68-byte records at +0xa of every unit record and in the per-clan group
//! table ([`crate::layout::units::GROUP_TABLE`], [`crate::units::ops::group_record`]). Layout,
//! inferred from the ports below (role names are guesses):
//!
//! * +0x0 word: entries in use. +0x2 word: entry slots to scan. +0x4 word: cleared on reset.
//! * +0x6, 30 words: the entry values. +0x42, 30 bytes: the entry kinds (1 is a unit slot,
//!   2 and 3, 6, 7 are plain values).
//! * +0x66 word: a second counter, raised by [`add`] and lowered by [`remove`].

use crate::layout::buildings::{Building, ClanList, in_old_tables};
use crate::layout::units::{MemberList, Unit, unit};
use crate::port::{ByAddress, Ctx, FromReg, IntoReg, port};
use crate::units::table::in_old_table;

/// A member list, by whose it is. Ports take and return this; in the original's registers it is the list's address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// The members of a building.
    Building(Building),
    /// What a clan's buildings of a type can make.
    Clan(ClanList),
    /// The load of a unit.
    Unit(Unit),
    /// A record of the heap table [`crate::layout::units::GROUP_TABLE`]. From [`List::from_address`] also a unit's
    /// load: the address alone does not tell them apart, a call of a port does ([`FromReg::from_call`]).
    At(MemberList),
}

/// Whether a list from a register lies in the old places of the buildings, the clans' lists and the units, but is none
/// of theirs.
fn odd(ctx: &Ctx, l: MemberList) -> bool {
    in_old_tables(l.addr, MemberList::STRIDE) || in_old_table(ctx, l.addr, MemberList::STRIDE)
}

/// The accessors of the fields, by the names of [`MemberList`].
macro_rules! fields {
    ($($get:ident, $set:ident ($($i:ident)?) $t:ty = $b_get:ident, $b_set:ident, $u_get:ident, $u_set:ident;)*) => {$(
        pub fn $get(self, ctx: &Ctx $(, $i: u32)?) -> $t {
            match self {
                List::Building(b) => b.$b_get(ctx $(, $i)?),
                List::Clan(l) => l.$get(ctx $(, $i)?),
                List::Unit(u) => u.$u_get(ctx $(, $i)?),
                List::At(l) if odd(ctx, l) => l.$get(&ByAddress(ctx) $(, $i)?),
                List::At(l) => l.$get(ctx $(, $i)?),
            }
        }
        pub fn $set(self, ctx: &mut Ctx $(, $i: u32)?, v: $t) {
            match self {
                List::Building(b) => b.$b_set(ctx $(, $i)?, v),
                List::Clan(l) => l.$set(ctx $(, $i)?, v),
                List::Unit(u) => u.$u_set(ctx $(, $i)?, v),
                List::At(l) if odd(ctx, l) => l.$set(&mut ByAddress(ctx) $(, $i)?, v),
                List::At(l) => l.$set(ctx $(, $i)?, v),
            }
        }
    )*};
}

impl List {
    fields! {
        len, set_len() u16 = members_len, set_members_len, load_len, set_load_len;
        slots, set_slots() u16 = members_slots, set_members_slots, list_slots, set_list_slots;
        word_4, set_word_4() u16 = members_word_4, set_members_word_4, load_word_4, set_load_word_4;
        values, set_values(i) u16 = members_values, set_members_values, load_values, set_load_values;
        kinds, set_kinds(i) u8 = members_kinds, set_members_kinds, load_kinds, set_load_kinds;
        count, set_count() u16 = members_count, set_members_count, load_count, set_load_count;
    }

    /// The low byte of entry `i`, for code that reads no more of it. No such code gets a building's members.
    pub fn value_low(self, ctx: &Ctx, i: u32) -> u8 {
        match self {
            List::Building(b) => b.members_values(ctx, i) as u8,
            List::Clan(l) => l.value_bytes(ctx, i.wrapping_mul(2)),
            List::Unit(u) => u.byte(ctx, i.wrapping_mul(2).wrapping_add(0x10)),
            List::At(l) if odd(ctx, l) => l.value_bytes(&ByAddress(ctx), i.wrapping_mul(2)),
            List::At(l) => l.value_bytes(ctx, i.wrapping_mul(2)),
        }
    }

    /// The list whose address the original has in a register.
    pub const fn from_address(addr: u32) -> List {
        if let Some(b) = Building::with_members_at(addr) {
            List::Building(b)
        } else if let Some(l) = ClanList::from_address(addr) {
            List::Clan(l)
        } else {
            List::At(MemberList::from_addr(addr))
        }
    }

    /// Where the original has the list: only for what its registers and stack hold.
    pub fn address(self, ctx: &Ctx) -> u32 {
        match self {
            List::Building(b) => b.members_address(),
            List::Clan(l) => l.address(),
            List::Unit(u) => u.load_address(ctx),
            List::At(l) => l.addr,
        }
    }
}

impl FromReg for List {
    fn from_reg(v: u32) -> List {
        List::from_address(v)
    }

    fn from_call(ctx: &Ctx, v: u32) -> List {
        match List::from_address(v) {
            List::At(l) => Unit::with_load_at(ctx, v).map_or(List::At(l), List::Unit),
            list => list,
        }
    }
}

impl IntoReg for List {
    fn into_call(self, ctx: &Ctx) -> u32 {
        self.address(ctx)
    }
}

/// The unit type of unit `slot`.
fn unit_kind(ctx: &Ctx, slot: u16) -> u8 {
    unit(ctx, slot as u32).kind(ctx)
}

/// Guest `0x447107`: the word at the start of `list` (its entries in use), with the upper half
/// of the pointer above it.
#[port(0x447107, abi = "eax=list:List -> eax", check = 0x9026_9fde, clobbers = "eflags")]
pub fn len_reg(ctx: &mut Ctx, list: List) -> u32 {
    (list.address(ctx) & 0xffff_0000) | list.len(ctx) as u32
}

/// The number of entries in use of `list`.
pub fn len(ctx: &mut Ctx, list: List) -> u16 {
    len_reg(ctx, list) as u16
}

/// Guest `0x4470b9`: whether the word at the start of `list` is zero, in AL (AH keeps its
/// byte of that word, the rest of EAX is cleared).
#[port(0x4470b9, abi = "eax=list:List -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn is_empty_reg(ctx: &mut Ctx, list: List) -> u32 {
    let v = list.len(ctx);
    (v as u32 & 0xff00) | (v == 0) as u32
}

/// Whether `list` has no entries in use ([`is_empty_reg`]).
pub fn is_empty(ctx: &mut Ctx, list: List) -> bool {
    list.len(ctx) == 0
}

/// Guest `0x4470d2`: whether `list` has room for `n` more (1 more for kinds 1-4): its second
/// counter plus that is at most its slot count. AL is the result, AH the high byte of the
/// slot count.
#[port(0x4470d2, abi = "eax=list:List, edx=kind:u8, ebx=n:u16 -> eax", check = 0x46f0_6a9d, clobbers = "edx, eflags")]
pub fn has_room(ctx: &mut Ctx, list: List, kind: u8, n: u16) -> u32 {
    let n = if (1..=4).contains(&kind) { 1 } else { n as u32 };
    let slots = list.slots(ctx) as u32;
    let used = list.count(ctx) as u32;
    (slots & 0xff00) | (used + n <= slots) as u32
}

/// Guest `0x44710b`: empties `list`: counts and the first 30 entries and kinds are zeroed.
#[port(0x44710b, abi = "eax=list:List", check = 0x6382_10c0, clobbers = "eax, eflags")]
pub fn clear(ctx: &mut Ctx, list: List) {
    clear_inline(ctx, list);
}

/// The code of [`clear`], for the callers that make it inline (no call).
pub(crate) fn clear_inline(ctx: &mut Ctx, list: List) {
    list.set_len(ctx, 0);
    list.set_count(ctx, 0);
    list.set_word_4(ctx, 0);
    list.set_slots(ctx, 0);
    for i in 0..0x1e {
        list.set_values(ctx, i, 0);
        list.set_kinds(ctx, i, 0);
    }
}

/// Guest `0x447148`: like [`clear`], then sets the slot count (+0x2) to `slots`.
#[port(0x447148, abi = "eax=list:List, edx=slots:u16", check = 0xba61_d755, clobbers = "eax, edx, eflags")]
pub fn reset(ctx: &mut Ctx, list: List, slots: u16) {
    reset_inline(ctx, list, slots);
}

/// The code of [`reset`], for the callers that make it inline (no call).
pub(crate) fn reset_inline(ctx: &mut Ctx, list: List, slots: u16) {
    clear_inline(ctx, list);
    list.set_slots(ctx, slots);
}

/// Guest `0x4471b8`: scans the entries of kind `kind`: for kind 1 counts those that are units
/// of type `val`, for kind 2 those equal to `val`, and for kinds 3, 6 and 7 returns 1 at the
/// first one equal to `val`; other kinds count nothing.
#[port(
    0x4471b8,
    abi = "eax=list:List, edx=kind:u8, ebx=val:u16 -> eax",
    check = 0xdc9f_3afd,
    clobbers = "edx, ebx, eflags"
)]
pub fn count_matching(ctx: &mut Ctx, list: List, kind: u8, val: u16) -> u32 {
    let mut count = 0;
    let mut i = 0u32;
    while (i as u16) < list.slots(ctx) {
        let idx = i & 0xffff;
        if list.kinds(ctx, idx) == kind {
            let entry = list.values(ctx, idx);
            match kind {
                1 if unit_kind(ctx, entry) as u16 == val => count += 1,
                2 if entry == val => count += 1,
                3 | 6 | 7 if entry == val => return 1,
                _ => {}
            }
        }
        i += 1;
    }
    count
}

/// Whether a unit of this type passes the test of `0x44724a`: all types but
/// 3, 0xb-0x10 and 0x19.
fn counts_for_any(kind: u8) -> bool {
    !matches!(kind, 3 | 0xb..=0x10 | 0x19)
}

/// Guest `0x44724a`: whether any entry of kind 1 (a unit slot) is a unit of a type other than
/// 3, 0xb-0x10 and 0x19. AL is the result; the rest of EAX is what the scan left there.
#[port(0x44724a, abi = "eax=list:List -> eax", check = 0xea59_222b, clobbers = "eflags")]
pub fn has_plain_unit(ctx: &mut Ctx, list: List) -> u32 {
    let mut eax = list.address(ctx);
    let mut i = 0u32;
    while (i as u16) < list.slots(ctx) {
        let idx = i & 0xffff;
        let k = list.kinds(ctx, idx);
        eax = k as u32;
        if k == 1 {
            let slot = list.values(ctx, idx);
            let off = slot as u32 * Unit::STRIDE;
            let kind = unit_kind(ctx, slot);
            let ah = counts_for_any(kind) as u32;
            eax = (off & 0xffff_0000) | (ah << 8) | kind as u32;
            if ah != 0 {
                return (eax & !0xff) | 1;
            }
        }
        i += 1;
    }
    eax & !0xff
}

/// Guest `0x4472d3`: the kind byte of entry `idx` of `list`, with the rest of the pointer above AL.
#[port(0x4472d3, abi = "eax=list:List, edx=idx:u16 -> eax", check = 0x5011_411e, clobbers = "edx, eflags")]
pub fn kind_at(ctx: &mut Ctx, list: List, idx: u16) -> u32 {
    (list.address(ctx) & !0xff) | list.kinds(ctx, idx as u32) as u32
}

/// Guest `0x4472de`: the value of entry `idx` of `list`, with the upper half of the pointer above it.
#[port(0x4472de, abi = "eax=list:List, edx=idx:u16 -> eax", check = 0xc2b7_b6eb, clobbers = "edx, eflags")]
pub fn value_at(ctx: &mut Ctx, list: List, idx: u16) -> u32 {
    (list.address(ctx) & 0xffff_0000) | list.values(ctx, idx as u32) as u32
}

/// Guest `0x4472ea`: removes the first entry of kind `kind` that is a unit of type `val` (kind 1)
/// or equal to `val` (other kinds): lowers the second counter, shifts the later entries down,
/// empties the last and lowers the count. Returns the removed entry's value (0xffff for none; the
/// upper half is 0xffff when the second counter was 0). An entry whose value is 0xffff does not
/// stop the search, and each one found lowers the counter again.
#[port(
    0x4472ea,
    abi = "eax=list:List, edx=kind:u8, ebx=val:u16 -> eax",
    check = 0x3496_cb29,
    clobbers = "edx, ebx, eflags"
)]
pub fn remove(ctx: &mut Ctx, list: List, kind: u8, val: u16) -> u32 {
    let mut esi = 0xffffu32;
    let mut found_at = None;
    let mut i = 0u32;
    while (i as u16) < list.len(ctx) && esi & 0xffff == 0xffff {
        let idx = i & 0xffff;
        let k = list.kinds(ctx, idx);
        if k == kind {
            let entry = list.values(ctx, idx);
            let hit = if k == 1 { unit_kind(ctx, entry) as u16 == val } else { entry == val };
            if hit {
                if k == 1 {
                    esi = (esi & 0xffff_0000) | list.count(ctx) as u32;
                    esi = esi.wrapping_sub(1);
                    list.set_count(ctx, esi as u16);
                } else {
                    let v = list.count(ctx).wrapping_sub(1);
                    list.set_count(ctx, v);
                }
                found_at = Some(i);
                esi = (esi & 0xffff_0000) | entry as u32;
            }
        }
        i += 1;
    }
    if let Some(mut at) = found_at {
        let last = list.len(ctx) as i32 - 1;
        while ((at & 0xffff) as i32) < last {
            let c = at & 0xffff;
            let k = list.kinds(ctx, c + 1);
            list.set_kinds(ctx, c, k);
            let v = list.values(ctx, c + 1);
            at += 1;
            list.set_values(ctx, c, v);
        }
        let c = at & 0xffff;
        list.set_kinds(ctx, c, 0);
        list.set_values(ctx, c, 0);
        let n = list.len(ctx).wrapping_sub(1);
        list.set_len(ctx, n);
    }
    esi
}

/// Guest `0x4473cf`: removes entry `idx` of `list`: lowers the second counter, shifts the later
/// entries down, empties the last one and lowers the count. Returns the removed entry's value.
#[port(0x4473cf, abi = "eax=list:List, edx=idx:u16 -> eax", check = 0xca50_384a, clobbers = "edx, eflags")]
pub fn remove_at(ctx: &mut Ctx, list: List, idx: u16) -> u16 {
    let b = list.count(ctx).wrapping_sub(1);
    list.set_count(ctx, b);
    let removed = list.values(ctx, idx as u32);
    let mut i = idx as u32;
    while (i as i32) < list.len(ctx) as i32 - 1 {
        let k = list.kinds(ctx, i + 1);
        list.set_kinds(ctx, i, k);
        let v = list.values(ctx, i + 1);
        list.set_values(ctx, i, v);
        i = (i + 1) & 0xffff;
    }
    list.set_kinds(ctx, i, 0);
    list.set_values(ctx, i, 0);
    let n = list.len(ctx).wrapping_sub(1);
    list.set_len(ctx, n);
    removed
}

/// Guest `0x447483`: appends an entry of kind `kind` and value `val` to `list` (no bounds
/// check), raising the second counter and the count.
#[port(0x447483, abi = "eax=list:List, edx=kind:u8, ebx=val:u16", check = 0xbe88_d871, clobbers = "edx, ebx, eflags")]
pub fn add(ctx: &mut Ctx, list: List, kind: u8, val: u16) {
    add_inline(ctx, list, kind, val);
}

/// The code of [`add`], for the callers that make it inline (no call).
pub(crate) fn add_inline(ctx: &mut Ctx, list: List, kind: u8, val: u16) {
    let b = list.count(ctx).wrapping_add(1);
    list.set_count(ctx, b);
    let n = list.len(ctx) as u32;
    list.set_kinds(ctx, n, kind);
    list.set_values(ctx, n, val);
    let n = list.len(ctx).wrapping_add(1);
    list.set_len(ctx, n);
}

#[cfg(test)]
mod tests;
