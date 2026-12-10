//! Queries over the building table, the unit table and the research items that the AI script's
//! steps use. `docs/re/AI.md`.

use crate::layout::buildings::Building;
use crate::layout::research::ITEM_TABLES;
use crate::port::{Ctx, Mem, port};
use crate::{campaign, groups, research, units};

/// The building type records' byte at +0xe (the extent, here the capacity) of type 0.
const TYPE_CAPACITY: u32 = 0x495d9e;
/// Subtracted from the capacity of type 0x13.
const EXTENT_ADJUST: u32 = 0x495be8;

/// Guest `0x41a513`: how many buildings in use (state not 0) of `kind` the clan `owner` has.
#[port(0x41a513, abi = "eax=kind:u8, edx=owner:u8 -> eax", check = 0xfd67_21bf, clobbers = "edx, eflags")]
pub fn count_of_type(ctx: &mut Ctx, kind: u8, owner: u8) -> u32 {
    let mut n = 0;
    for i in 0..1000 {
        let b = Building::at(i);
        if b.state(ctx) != 0 && b.owner(ctx) == owner && b.kind(ctx) == kind {
            n += 1;
        }
    }
    n
}

/// Guest `0x41aa54`: the first building from index `start` (16 bits, counting up) owned by
/// `clan`, as the full register that counted up; 0xffff when the index reaches 1000.
#[port(0x41aa54, abi = "eax=start:u32, edx=clan:u8 -> eax", check = 0x199d_4422, clobbers = "edx, eflags")]
pub fn nth_of_clan(ctx: &mut Ctx, start: u32, clan: u8) -> u32 {
    let mut at = start;
    loop {
        let i = at & 0xffff;
        if i >= 1000 {
            return 0xffff;
        }
        if Building::at(i).owner(ctx) == clan {
            return at;
        }
        at = at.wrapping_add(1);
    }
}

/// Guest `0x41cb9a`: the building type a unit type is trained in or works from: 1 for types 0-2
/// and 8, 0xd for 3 and 0x19, 0xf for 4, 2 for 5-7, 4 for 9, 0x10 for 0xa, 5 for 0xb-0xf, 0x12 for
/// 0x10-0x11, else `other` (EDX's low byte). Only AL of EAX changes.
#[port(0x41cb9a, abi = "eax=unit:u32, edx=other:u8 -> eax", check = 0x5299_a91c, clobbers = "eflags")]
pub fn type_for_unit(_ctx: &mut Ctx, unit: u32, other: u8) -> u32 {
    let r = match unit as u8 {
        0..=2 | 8 => 1,
        3 | 0x19 => 0xd,
        4 => 0xf,
        5..=7 => 2,
        9 => 4,
        0xa => 0x10,
        0xb..=0xf => 5,
        0x10 | 0x11 => 0x12,
        _ => other,
    };
    (unit & !0xff) | r as u32
}

/// Guest `0x440f9c`: the first unit slot (0-799) of `owner` and unit type `kind` that is active (a
/// state other than 0 and 4), as a full register; 0xffff when none.
#[port(0x440f9c, abi = "eax=kind:u8, edx=owner:u8 -> eax", check = 0x3a96_dca2, clobbers = "edx, eflags")]
pub fn units_find_type(ctx: &mut Ctx, kind: u8, owner: u8) -> u32 {
    for i in 0..0x320u32 {
        let u = crate::layout::units::unit(ctx, i);
        let s = u.state(ctx);
        if s != 0 && s != 4 && u.kind(ctx) == kind && u.owner(ctx) == owner {
            return i;
        }
    }
    0xffff
}

/// Guest `0x447451`: 1 when the group list at `list` (a count word, member words from +6, flag
/// bytes from +0x42) has a member with flag 1 whose word is `value`. The rest of EAX is `list`.
#[port(0x447451, abi = "eax=list:u32, edx=value:u16 -> eax", check = 0x2a92_1861, clobbers = "edx, eflags")]
pub fn bag_holds(ctx: &mut Ctx, list: u32, value: u16) -> u32 {
    let n = ctx.rd16(list);
    for i in 0..n {
        if ctx.rd8(list.wrapping_add(0x42 + i as u32)) == 1 && ctx.rd16(list.wrapping_add(6 + 2 * i as u32)) == value {
            return (list & !0xff) | 1;
        }
    }
    list & !0xff
}

/// The offset of research item `item` of `area` from the first table ([`ITEM_TABLES`] `[0]`): the
/// original keeps it in EAX and addresses the item with it.
fn item_offset(area: u32, item: u32) -> u32 {
    area.wrapping_mul(360).wrapping_add(item.wrapping_mul(12))
}

/// Guest `0x470cb0`: 1 when research item `item` of `area` has an effect (byte +6 not 0xff) and its
/// mission (+5) is at most the campaign's mission, else 0 (with the rest of EAX the item's offset in the table).
#[port(0x470cb0, frame = 8, abi = "eax=item:u16, edx=area:u16 -> eax", check = 0x68f8_4744, clobbers = "edx, eflags")]
pub fn invention_possible(ctx: &mut Ctx, item: u16, area: u16) -> u32 {
    let off = item_offset(area as u32, item as u32);
    let a = ITEM_TABLES[0].wrapping_add(off);
    if ctx.rd8(a + 6) == 0xff {
        return off & !0xff;
    }
    let mission = ctx.rd8(a + 5) as i32;
    (mission <= campaign::mission(ctx).0 as i32) as u32
}

/// Guest `0x470e6a`: the effect byte (+6) of item `item` of `area` when it is not 0xff, else 0; the
/// rest of EAX is three times the item number.
#[port(0x470e6a, abi = "edx=item:u16, ebx=area:u16 -> eax", check = 0x16ee_5706, clobbers = "edx, ebx, eflags")]
pub fn effect_pending(ctx: &mut Ctx, item: u16, area: u16) -> u32 {
    let off = item_offset(area as u32, item as u32);
    let a = ITEM_TABLES[0].wrapping_add(off);
    let effect = ctx.rd8(a + 6);
    if effect == 0xff {
        return 0;
    }
    ((item as u32 * 3) & !0xff) | effect as u32
}

/// The shared part of the two pending readers: byte `at` of the item when its effect byte is 0, else 0.
fn pending_byte(ctx: &mut Ctx, item: u16, area: u16, at: u32) -> u32 {
    let off = item_offset(area as u32, item as u32);
    let a = ITEM_TABLES[0].wrapping_add(off);
    if ctx.rd8(a + 6) == 0 { (off & !0xff) | ctx.rd8(a + at) as u32 } else { off & !0xff }
}

/// Guest `0x470ed8`: byte +7 (the code) of item `item` of `area` when its effect byte is 0, else 0.
#[port(0x470ed8, abi = "edx=item:u16, ebx=area:u16 -> eax", check = 0x5cd7_1c82, clobbers = "edx, ebx, eflags")]
pub fn code_pending(ctx: &mut Ctx, item: u16, area: u16) -> u32 {
    pending_byte(ctx, item, area, 7)
}

/// Guest `0x470f1d`: byte +8 (the type) of item `item` of `area` when its effect byte is 0, else 0.
#[port(0x470f1d, abi = "edx=item:u16, ebx=area:u16 -> eax", check = 0x5cd7_1c82, clobbers = "edx, ebx, eflags")]
pub fn type_pending(ctx: &mut Ctx, item: u16, area: u16) -> u32 {
    pending_byte(ctx, item, area, 8)
}

/// Guest `0x488fa4`: 1 when the next item of the area `clan` researches (the one after its level
/// there) has an effect byte that is neither 0 nor 0xff, [`code_pending`] and [`type_pending`]
/// equal `code` and `kind`, and [`invention_possible`]; else 0. Those two readers answer 0 for an
/// item with an effect, so only `code` and `kind` 0 can pass (the script's `0x48001e` passes 3: always
/// 0, an original quirk).
#[port(
    0x488fa4,
    frame = 0x14,
    abi = "eax=clan:u8, edx=code:u32, ebx=kind:u32 -> eax",
    check = 0x1381_7c7e,
    clobbers = "edx, ebx, eflags"
)]
pub fn will_be_possible(ctx: &mut Ctx, clan: u8, code: u32, kind: u32) -> u32 {
    let area = research::area(ctx, clan) as u32;
    let level = research::record_byte(ctx, clan, area as u16) as u32;
    let item = (level + 1) & 0xff;
    if effect_pending(ctx, item as u16, area as u16) & 0xff == 0 {
        return 0;
    }
    if code_pending(ctx, item as u16, area as u16) & 0xff != code {
        return 0;
    }
    if type_pending(ctx, item as u16, area as u16) & 0xff != kind {
        return 0;
    }
    (invention_possible(ctx, item as u16, area as u16) & 0xff == 1) as u32
}

/// Guest `0x488e2c`: how many of the members of building `id`'s group (flag 1) are units of a kind
/// that [`units::kinds::class_b`] accepts (a foot soldier's).
#[port(0x488e2c, frame = 0x14, abi = "eax=id:u32 -> eax", check = 0x0c80_0ce4, clobbers = "eflags")]
pub fn foot_unit_count(ctx: &mut Ctx, id: u32) -> u32 {
    let list = Building::at(id).addr.wrapping_add(0xc);
    let n = ctx.rd16(list + 2) as u32;
    let mut count = 0;
    for i in 0..n {
        if ctx.rd8(list.wrapping_add(0x42 + i)) == 1 {
            let slot = ctx.rd16(list.wrapping_add(6 + 2 * i));
            let kind = units::kind(ctx, slot).0 & 0xff;
            let c = units::kinds::class_b(ctx, kind) & 0xff;
            if c == 1 {
                count += c;
            }
        }
    }
    count
}

/// Guest `0x48927f`: [`groups::has_room`] for the group list of building `id`, with `n` as both
/// the kind and the count.
#[port(0x48927f, frame = 4, abi = "eax=id:u32, edx=n:u8 -> eax", check = 0x5445_3277, clobbers = "edx, eflags")]
pub fn has_room(ctx: &mut Ctx, id: u32, n: u8) -> u32 {
    let list = Building::at(id).addr.wrapping_add(0xc);
    groups::has_room(ctx, list, n, n as u16)
}

/// Guest `0x4892a4`: how many workers a building of type `kind` takes: the type's capacity byte,
/// less 1 for type 0xe (0xffffffff for a capacity of 0) and less [`EXTENT_ADJUST`] for type 0x13.
#[port(0x4892a4, abi = "eax=kind:u32 -> eax", check = 0x0adb_1555, clobbers = "eflags")]
pub fn type_capacity(ctx: &mut Ctx, kind: u32) -> u32 {
    let byte = ctx.rd8(TYPE_CAPACITY.wrapping_add(kind.wrapping_mul(52))) as u32;
    if kind == 0xe {
        byte.wrapping_sub(1)
    } else if kind == 0x13 {
        byte.wrapping_sub(ctx.rd8(EXTENT_ADJUST) as u32)
    } else {
        byte
    }
}
