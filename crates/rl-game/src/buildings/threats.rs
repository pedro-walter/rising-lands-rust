//! Range checks of the defence buildings: which building is a threat to a building, and whether
//! a turret reaches a unit or building (P3-016).

use crate::buildings::area::occupied_centre;
use crate::clan_tables::entry_field;
use crate::diplomacy;
use crate::groups;
use crate::layout::buildings::{Building, TURRET_RANGE_BUILDINGS};
use crate::misc::util::dist_sq;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::units;
use crate::units::kinds::class_10_11;

/// Whether the group list of the building record at `rec` (type `kind`) holds units that count:
/// type 0x15 needs a unit of a plain type, type 2 that or a unit of type 9, any other type a
/// unit of type 9 ([`groups::has_plain_unit`], [`groups::count_matching`]).
pub(crate) fn has_group_units(ctx: &mut Ctx, rec: Building, kind: u8) -> bool {
    let list = rec.members().addr;
    if kind == 0x15 {
        return groups::has_plain_unit(ctx, list) & 0xff != 0;
    }
    if kind == 2 && groups::has_plain_unit(ctx, list) & 0xff != 0 {
        return true;
    }
    groups::count_matching(ctx, list, 1, 9) & 0xffff != 0
}

/// Splits a centre tile word into its column and row.
fn column_row(tile: u32) -> (u16, u16) {
    ((tile as u16) % 0x100, (tile as u16) / 0x100)
}

/// The range in tiles a building of this type adds to the clan's table value (`0x42436c` and
/// `0x424624`); `None` for the types that have none (the original then uses the caller's `ecx`).
fn kind_range(kind: u8) -> Option<u16> {
    Some(match kind {
        0 => 0x14,
        2 => 0xa,
        4 => 5,
        0xa | 0xb => 7,
        0x11 | 0x13 | 0x15 => 4,
        1 | 3 | 5..=8 | 0xd..=0x10 | 0x12 | 0x14 => 8,
        _ => return None,
    })
}

/// Fix C48: the tiles that clan `owner`'s research adds to the range of its towers (field 4 of entry 0xb, the
/// one [`target_in_range`] reads). The original adds them only there, when the player points at a target:
/// the tower then drops it, and never picks one so far away itself.
fn researched_range(ctx: &mut Ctx, owner: u8) -> u16 {
    if ctx.rules().has(Fix::C48) { entry_field(ctx, owner, 4, 0xb, 0) as u16 & 0xff } else { 0 }
}

/// Guest `0x424123`: the first building (id order) that has units that count
/// ([`has_group_units`]), is in use, belongs to a clan that is neither the neutral 200 nor an ally
/// of building `id`'s owner, is not of type 0x11 and whose occupied centre lies within the
/// turret range ([`TURRET_RANGE_BUILDINGS`]) of building `id`'s tile; `0xffff` for none.
#[port(0x424123, frame = 0x24, abi = "eax=id:u16 -> eax", check = 0x1862_8ddb, clobbers = "eflags")]
pub fn find_threat(ctx: &mut Ctx, id: u16) -> u32 {
    let me = Building::at(id as u32);
    let owner = me.owner(ctx);
    let (x, y) = column_row(me.tile(ctx) as u32);
    let more = researched_range(ctx, owner) as u32;
    for i in 0..Building::COUNT as u16 {
        let other = Building::at(i as u32);
        let kind = other.kind(ctx);
        if !has_group_units(ctx, other, kind) || other.state(ctx) == 0 {
            continue;
        }
        let o = other.owner(ctx);
        if o == 200 || diplomacy::allied(ctx, o, owner) || other.kind(ctx) == 0x11 {
            continue;
        }
        let (cx, _) = column_row(occupied_centre(ctx, i));
        let (_, cy) = column_row(occupied_centre(ctx, i));
        let range = TURRET_RANGE_BUILDINGS.get(ctx) as u32 + more;
        if dist_sq(ctx, x, y, cx, cy) <= range * range {
            return i as u32;
        }
    }
    0xffff
}

/// Guest `0x42436c`: for a type 0xa or 0xb building `id` (anything else gives 0), whether a
/// target lies within its range: the type's range plus the clan table value of its owner (field
/// 4 of entry 0xb). `mode` selects the target: 1 the unit `other` (refused when its owner is the
/// neutral 200, or when it is of type 0x10 or 0x11 and the building is type 0xa), 3 the building
/// `other` (refused when neutral), 5 nothing; modes 0, 2 and 4 read the target's position from
/// stack words the original never wrote, as it does. EAX is the squared distance with AL
/// replaced by the answer (or the table value with AL cleared for mode 5).
#[port(
    0x42436c,
    frame = 0x24,
    abi = "eax=id:u16, edx=mode:u8, ebx=other:u16 -> eax",
    check = 0xb359_d5ee,
    clobbers = "edx, ebx, eflags"
)]
pub fn target_in_range(ctx: &mut Ctx, id: u16, mode: u8, other: u16) -> u32 {
    // The original's locals (calls go below them): modes 0, 2 and 4 read two words of them that
    // it never wrote, and only those modes read them.
    let frame = ctx.sp().wrapping_sub(0x24);
    let b = Building::at(id as u32);
    if b.kind(ctx) != 0xb && b.kind(ctx) != 0xa {
        return 0;
    }
    if mode == 1 {
        if units::records::owner_reg(ctx, other) & 0xff == 200 {
            return 0;
        }
        let kind = units::kind(ctx, other).0 as u8;
        if class_10_11(ctx, kind) != 0 && b.kind(ctx) == 0xa {
            return 0;
        }
    } else if mode == 3 && Building::at(other as u32).owner(ctx) == 200 {
        return 0;
    }
    let (x, y) = column_row(b.tile(ctx) as u32);
    let range = kind_range(b.kind(ctx)).unwrap_or(0) as u32;
    let table = entry_field(ctx, b.owner(ctx), 4, 0xb, range);
    let reach = range.wrapping_add(table);
    let (tx, ty) = match mode {
        3 => {
            let (cx, _) = column_row(occupied_centre(ctx, other));
            let (_, cy) = column_row(occupied_centre(ctx, other));
            (cx, cy)
        }
        1 => {
            let (cx, _) = column_row(units::records::tile_7c_reg(ctx, other));
            let (_, cy) = column_row(units::records::tile_7c_reg(ctx, other));
            (cx, cy)
        }
        5 => return table & !0xff,
        _ => (ctx.rd16(frame + 0xc), ctx.rd16(frame)),
    };
    let d = dist_sq(ctx, x, y, tx, ty);
    let r = reach & 0xffff;
    (d & !0xff) | (d <= r * r) as u32
}

/// Guest `0x424624`: whether the target of building `id` (the word at +0x86, `0xffff` none; EAX
/// is then `0xff00`) is within `range` (an input of the original: it is the building type's own
/// range, which this takes in `ecx` only for the types that have none). The tag byte at +0x7b
/// selects the target kind: 1 a unit that is active, not of owner 200 and not in state 0xe,
/// within the range; 3 a building in use, not of owner 200, within 10 tiles; any other tag gives 0.
/// EAX is the squared distance with AL replaced by the answer.
#[port(0x424624, abi = "eax=id:u16, ecx=range:u16 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn target_near(ctx: &mut Ctx, id: u16, range: u16) -> u32 {
    let b = Building::at(id as u32);
    let target = b.target(ctx);
    if target == 0xffff {
        return 0xff00;
    }
    let (x, y) = column_row(b.tile(ctx) as u32);
    let owner = b.owner(ctx);
    let range = kind_range(b.kind(ctx)).unwrap_or(range) + researched_range(ctx, owner);
    match b.tag(ctx) {
        1 => {
            if units::ops::is_active_reg(ctx, target) & 0xff == 0
                || units::records::owner_reg(ctx, target) & 0xff == 200
                || units::records::state_reg(ctx, target) & 0xff == 0xe
            {
                return 0;
            }
            let (tx, _) = column_row(units::records::tile_7c_reg(ctx, target));
            let (_, ty) = column_row(units::records::tile_7c_reg(ctx, target));
            let d = dist_sq(ctx, x, y, tx, ty);
            (d & !0xff) | (d <= range as u32 * range as u32) as u32
        }
        3 => {
            let t = Building::at(target as u32);
            if t.state(ctx) == 0 || b.owner(ctx) == 200 {
                return 0;
            }
            let (tx, _) = column_row(occupied_centre(ctx, target));
            let (_, ty) = column_row(occupied_centre(ctx, target));
            let d = dist_sq(ctx, x, y, tx, ty);
            (d & !0xff) | (d <= (range as u32 * range as u32).max(100)) as u32
        }
        _ => 0,
    }
}
