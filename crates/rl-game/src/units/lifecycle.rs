//! Putting a unit on the map and taking it off, a unit's facing check and a worker's flight to
//! a storage (P3-038). Roles of some fields are *unverified*.

use super::footprint::{occupy, vacate};
use super::ops::{deselect_if_selected, is_active, is_type_a};
use crate::buildings::area;
use crate::economy::stock;
use crate::layout::units::{LIST_OWNER, UNITS_PTR, Unit, UnitList, UnitStats};
use crate::map::{scan, tiles};
use crate::port::{Ctx, Mem, Regs, port};
use crate::{lists, minimap, misc};

fn rec(ctx: &Ctx, slot: u16) -> u32 {
    UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE)
}

/// Marks unit `slot` on the map ([`occupy`] at its tile), sets the byte at +0x72, and (but for
/// owners 200 and 4) clears the fog around it and watches a disc for its owner; then paints its
/// tile on the mini-map (mode 4). The registers `occupy` takes for the original's residue are
/// not known here.
pub(crate) fn place(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let tile = ctx.rd16(r + 8) as u32;
    occupy(ctx, slot as u32, tile, 0, 0, 0, 0, 0);
    ctx.wr8(r + 0x72, 1);
    let r = rec(ctx, slot);
    let (owner, tile) = (ctx.rd8(r), ctx.rd16(r + 8));
    if owner != 0xc8 && owner != 4 {
        let (range, sight) = (ctx.rd8(r + 0xbb) as u32, ctx.rd8(r + 0xf5) as u32);
        scan::clear_disc(ctx, tile, (range + 2 + sight) & 0xffff, owner);
        scan::watch_disc(ctx, tile, (range + sight) & 0xffff, owner);
    }
    minimap::paint_tile(ctx, owner, 4, tile);
}

/// Guest `0x445fbc`: moves unit `slot` to `tile`: the three tile words (+8, +0x7c, +0x7e) are
/// set, the selection is dropped when it is the selected unit, the byte at +0x88 cleared, a
/// unit in a state other than 0 and 4 is put in state 7 (idle), the target words (+0xb8, +0xc0)
/// and the bytes at +0x86 and +0x87 are cleared, and the unit is placed on the map ([`place`]).
#[port(0x445fbc, frame = 0x18, abi = "eax=slot:u16, edx=tile:u16", check = 0x0a5b_2a66, clobbers = "eax, edx, eflags")]
pub fn teleport(ctx: &mut Ctx, slot: u16, tile: u16) {
    let r = rec(ctx, slot);
    ctx.wr16(r + 0x7e, tile);
    ctx.wr16(r + 0x7c, tile);
    ctx.wr16(r + 8, tile);
    deselect_if_selected(ctx, slot);
    ctx.wr8(r + 0x88, 0);
    let state = ctx.rd8(r + 2);
    if state != 0 && state != 4 {
        ctx.wr8(r + 2, 7);
        deselect_if_selected(ctx, slot);
    }
    ctx.wr16(r + 0xc0, 0xffff);
    ctx.wr16(r + 0xb8, 0xffff);
    ctx.wr8(r + 0x87, 0);
    ctx.wr8(r + 0x86, 0);
    place(ctx, slot);
}

/// Guest `0x456fa6`: places unit `slot` on the map at its tile ([`place`]).
#[port(0x456fa6, frame = 0x14, abi = "eax=slot:u16", check = 0x4147_d7d7, clobbers = "eax, eflags")]
pub fn place_on_map(ctx: &mut Ctx, slot: u16) {
    place(ctx, slot);
}

/// Guest `0x457058`: takes unit `slot` off the map: off its list ([`lists::leave`]), its tile
/// and its second tile (+0x7c, when different) vacated, the byte at +0x72 cleared, its tile
/// painted on the mini-map (mode 5) and, but for owners 200 and 4, the fog watchers of its disc
/// taken away.
#[port(0x457058, frame = 0x10, abi = "eax=slot:u16", check = 0x4284_95e0, clobbers = "eax, eflags")]
pub fn remove_from_map(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let tile = ctx.rd16(r + 8);
    lists::leave(ctx, slot);
    vacate(ctx, slot as u32, tile as u32, 0, 0, 0, 0, 0);
    if ctx.rd16(r + 8) != ctx.rd16(r + 0x7c) {
        let second = ctx.rd16(r + 0x7c) as u32;
        vacate(ctx, slot as u32, second, 0, 0, 0, 0, 0);
    }
    ctx.wr8(r + 0x72, 0);
    let owner = ctx.rd8(r);
    minimap::paint_tile(ctx, owner, 5, tile);
    if owner != 0xc8 && owner != 4 {
        let radius = ctx.rd8(r + 0xbb) as u32 + ctx.rd8(r + 0xf5) as u32;
        scan::unwatch_disc(ctx, ctx.rd16(r + 8), radius & 0xffff, owner);
    }
}

/// The step of the direction index `0x4796cb` from the tile `to` towards the unit's own tile.
fn direction(ctx: &mut Ctx, to: u16, from: u16, n: u16) -> u32 {
    misc::util::direction_index(ctx, from % 0x100, from / 0x100, to % 0x100, to / 0x100, n)
}

/// Guest `0x451464`: whether unit `slot` faces its target: the direction from its tile to the
/// target's tile (for the types 0xc and 0xf `edi` stands in for a target type without a tile) in 32 steps for those two unit types, else in 8 steps, doubled less one (and mapped
/// to 1..=16 for type 3), equals the byte at +0x94 respectively +0x91. The register keeps the
/// direction index's upper bits.
#[port(0x451464, abi = "eax=slot:u16, edi=edi:u16 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn faces_target(ctx: &mut Ctx, slot: u16, edi: u16) -> u32 {
    let r = rec(ctx, slot);
    let kind = ctx.rd8(r + 1);
    let own = ctx.rd16(r + 8);
    if kind == 0xf || kind == 0xc {
        let to = match ctx.rd8(r + 0xb7) {
            1 => ctx.rd16(UNITS_PTR.get(ctx).wrapping_add(ctx.rd16(r + 0xb8) as u32 * Unit::STRIDE) + 0x7c),
            3 => area::occupied_centre(ctx, ctx.rd16(r + 0xb8)) as u16,
            5 => ctx.rd16(r + 0xb8),
            _ => edi,
        };
        let d = direction(ctx, to, own, 0x20);
        return d & !0xff | (d as u8 == ctx.rd8(r + 0x94)) as u32;
    }
    let mut to = 0xffffu32;
    match ctx.rd8(r + 0xb7) {
        1 => to = ctx.rd16(UNITS_PTR.get(ctx).wrapping_add(ctx.rd16(r + 0xb8) as u32 * Unit::STRIDE) + 0x7c) as u32,
        3 => {
            let id = ctx.rd16(r + 0xb8);
            if ctx.rd8(r + 0xb0) <= 1 {
                let near = ctx.rd16(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE) + 0x7c);
                to = area::footprint_neighbour(ctx, id, near as u32) & 0xffff;
            }
            if to == 0xffff {
                to = area::occupied_centre(ctx, id) & 0xffff;
            }
        }
        5 => to = ctx.rd16(r + 0xb8) as u32,
        _ => {}
    }
    let d = direction(ctx, to as u16, own, 8);
    let mut v = (d as u8).wrapping_mul(2).wrapping_sub(1);
    if kind == 3 {
        v = ((v as u32 + 0xb) % 0x10 + 1) as u8;
        return (v == ctx.rd8(r + 0x91)) as u32;
    }
    d & !0xff | (v == ctx.rd8(r + 0x91)) as u32
}

/// Guest `0x453b84`: sends unit `slot` (unless its word at +4 is 4 or it is in state 0x13) into
/// state 0x13: the old state and +0x7e are kept in +0xa0 and +0xa2, and the unit goes to a free
/// tile of class 0x43 near it (ring search to 0x14); without one, if its owner can pay
/// ([`stock::can_afford`]) to the centre of the nearest storage within 0x28 (the building is
/// kept in +0xc2); with none, a unit of the list owner in state 1 of +0x74 on a tile whose plane
/// bits are clear starts the sound `0x48aa79` (a loudness from [`view_loudness`](super::ops::view_loudness)).
/// The selection is dropped when the unit moved on.
#[port(0x453b84, abi = "eax=slot:u16", check = 0xaa75_6cdc, clobbers = "eax, eflags")]
pub fn flee_to_storage(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if ctx.rd16(r + 4) == 4 || ctx.rd8(r + 2) == 0x13 {
        return;
    }
    ctx.wr16(r + 0xa0, ctx.rd8(r + 2) as u16);
    ctx.wr16(r + 0xa2, ctx.rd16(r + 0x7e));
    let found = scan::find_free_tile(ctx, ctx.rd16(r + 8) as u32, 0x14, 0x43, 0x43, slot) as u16;
    let (to, building) = if found != 0xffff {
        (found, 0xffff)
    } else {
        let owner = ctx.rd8(r);
        if !stock::can_afford(ctx, 3, 0, 0, owner) {
            return;
        }
        let tile = ctx.rd16(r + 8);
        let b = super::footprint::nearest_building_in_range(ctx, tile, 0x28, 3, owner) as u16;
        if b == 0xffff {
            let list_owner = LIST_OWNER.get(ctx);
            if owner != list_owner || ctx.rd16(r + 0x74) != 1 {
                return;
            }
            if tiles::plane_low5_clear(ctx, ctx.rd16(r + 8) as u32, list_owner) & 0xff == 0 {
                return;
            }
            let loudness = super::ops::view_loudness(ctx, slot);
            ctx.wr8(r + 0xf9, 0);
            if ctx.rd32(r + 0x104) != 0xffff_ffff {
                return;
            }
            let regs =
                Regs { eax: 0x50, edx: (ctx.rd8(r + 1) as u32) << 16 | 0xc00, ebx: r + 0x104, ..Regs::default() };
            ctx.call(0x48aa79, regs, &[loudness]);
            return;
        }
        (area::occupied_centre(ctx, b) as u16, b)
    };
    ctx.wr16(r + 0xc2, building);
    ctx.wr8(r + 2, 0x13);
    ctx.wr16(r + 0x7e, to);
    deselect_if_selected(ctx, slot);
    ctx.wr8(r + 0x88, 0);
}

/// Whether unit type `kind` is one of 0-3, 8, 0xb, 0xc, 0xf, 0x10, 0x12 or 0x13-0x19.
fn kind_class_rank(kind: u8) -> bool {
    matches!(kind, 0..=3 | 8 | 0xb | 0xc | 0xf | 0x10 | 0x12..=0x19)
}

/// Guest `0x44fb20`: gives unit `slot` the rank `level` (0-4; others change nothing): the top
/// three bits of the byte at +0xaf become `level`, then by level: 1 sets the byte at +0xf7 for
/// the types of [`kind_class_rank`] and else the byte at +0xf8 to the type's fatigue word
/// divided by 100; 2 sets the byte at +0xf6; 3 puts a unit that is on the map back on it with
/// its sight byte (+0xf5) set to 1 ([`place`]) and one that is not just sets that byte; 4 is
/// level 1 with the fatigue doubled for the other types.
#[port(0x44fb20, abi = "eax=slot:u16, edx=level:u8", check = 0xca50_384a, clobbers = "eax, edx, eflags")]
pub fn set_rank(ctx: &mut Ctx, slot: u16, level: u8) {
    if level >= 5 {
        return;
    }
    // Four saved registers, a local and the return address of the calls.
    ctx.with_stack(0x18, |ctx, _| {
        let r = rec(ctx, slot);
        let v = ctx.rd8(r + 0xaf);
        ctx.wr8(r + 0xaf, (v & 0x1f) | (level << 5));
        let fatigue = |ctx: &Ctx, double: bool| {
            let f = UnitStats::at(ctx.rd8(r + 1) as u32).fatigue(ctx) as u32;
            ((if double { f * 2 } else { f }) / 100) as u8
        };
        match level {
            1 => {
                if kind_class_rank(ctx.rd8(r + 1)) {
                    ctx.wr8(r + 0xf7, 1);
                } else {
                    let v = fatigue(ctx, false);
                    ctx.wr8(r + 0xf8, v);
                }
            }
            2 => ctx.wr8(r + 0xf6, 1),
            3 => {
                if ctx.rd8(r + 0x72) == 0 {
                    ctx.wr8(r + 0xf5, 1);
                } else {
                    remove_from_map(ctx, slot);
                    ctx.wr8(r + 0xf5, 1);
                    place(ctx, slot);
                }
            }
            4 => {
                let double = !kind_class_rank(ctx.rd8(r + 1));
                let v = fatigue(ctx, double);
                ctx.wr8(r + 0xf8, v);
            }
            _ => {}
        }
    });
}

/// Guest `0x473cc5`: every active unit of `clan` in the clan's unit list ([`UnitList`]) whose
/// type is one of 0-10 or 0x19 flees to a storage ([`flee_to_storage`]). The list's length is
/// read again after each unit.
#[port(0x473cc5, abi = "eax=clan:u8", check = 0x8f94_0646, clobbers = "eax, eflags")]
pub fn flee_clan_workers(ctx: &mut Ctx, clan: u8) {
    // Four saved registers and the return address of the calls.
    ctx.with_stack(0x14, |ctx, _| {
        let list = UnitList::at(clan as u32);
        let mut i = 0u16;
        while i < list.len(ctx) {
            let slot = ctx.rd16(list.addr + 2 + i as u32 * 2);
            i = i.wrapping_add(1);
            if !is_active(ctx, slot) {
                continue;
            }
            let u = rec(ctx, slot);
            if ctx.rd8(u) != clan {
                continue;
            }
            if is_type_a(ctx, ctx.rd8(u + 1)) {
                flee_to_storage(ctx, slot);
            }
        }
    });
}
