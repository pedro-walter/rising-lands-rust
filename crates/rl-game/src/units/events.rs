//! Unit events with sounds (P3-045): a unit's call sound, its move to a free tile (or the lifting
//! of markers), joining a leader's group, and the upkeep of a unit's mood bytes. Roles of some
//! fields are *unverified*.

use crate::clan_tables;
use crate::groups;
use crate::layout::units::{
    LIST_OWNER, SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, SELECTION_VALUE, UNITS_PTR, Unit, unit,
};
use crate::map::{scan, tiles};
use crate::port::{Ctx, port};
use crate::units::footprint::{free_in_rings, occupy};
use crate::units::lifecycle::remove_from_map;
use crate::units::ops::{kind_code, reset_to_state_2, view_loudness};
use crate::{lists, minimap, rng, sound};

fn rec(ctx: &Ctx, slot: u16) -> Unit {
    unit(ctx, slot as u32)
}

/// Starts the sound of `code` and the unit's type of the third bank for the unit record `u` at the volume `volume`,
/// when its channel (+0x104) is free; `ecx` is the mix byte the original passed. Called from the
/// caller's declared frame, as the original calls from its own.
fn start_unit_sound(ctx: &mut Ctx, code: u32, u: Unit, ecx: u32, volume: u32) {
    if u.sound(ctx) == u32::MAX {
        let key = code | (u.kind(ctx) as u32) << 16;
        sound::start_in_bank(ctx, 0x50, key, u.sound_addr(), ecx, volume);
    }
}

/// Guest `0x440d5e`: when the tile of unit `slot` is visible to the clan being played (low five
/// bits of its plane clear), sets the byte at +0xf9 to the low byte of `flag` and, when the unit
/// has no channel yet, starts the sound `code` of its type in the third bank at the volume of its
/// distance to the view (0x100 for a code of 0x10).
#[port(
    0x440d5e,
    frame = 0xc,
    abi = "eax=slot:u16, edx=code:u16, ebx=flag:u32",
    check = 0x4472_6fcb,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn sound_for_unit(ctx: &mut Ctx, slot: u16, code: u16, flag: u32) {
    let u = rec(ctx, slot);
    let tile = u.tile(ctx) as u32;
    let plane = LIST_OWNER.get(ctx);
    if tiles::plane_low5_clear(ctx, tile, plane) & 0xff == 0 {
        return;
    }
    let mut volume = view_loudness(ctx, slot);
    if code == 0x10 {
        volume = 0x100;
    }
    u.set_sound_flag(ctx, flag as u8);
    start_unit_sound(ctx, (code as u32) << 8, u, flag & 0xff, volume);
}

pub(crate) fn clear_selection(ctx: &mut Ctx) {
    SELECTION_FLAG_A.set(ctx, 0);
    SELECTION_VALUE.set(ctx, 0);
    SELECTION_FLAG_B.set(ctx, 0);
    SELECTED_UNIT.set(ctx, 0xffff);
}

/// Whether a unit of type `kind` counts for the leader's check of `0x4438d8`: all types but 3,
/// 0xb to 0x11 and 0x19.
pub(crate) fn counts_as_follower(kind: u8) -> bool {
    !matches!(kind, 3 | 0xb..=0x11 | 0x19)
}

/// Clears the fog around the unit record `u` and watches a disc for its owner (an owner of 200 or
/// 4 does neither), then paints the tile `tile` on the mini-map in mode 4; the common end of the
/// unit placing code, called from the caller's declared frame.
fn rescan_and_paint(ctx: &mut Ctx, u: Unit, tile: u16) {
    let owner = u.owner(ctx);
    if owner != 0xc8 && owner != 4 {
        let (range, sight) = (u.range(ctx) as u32, u.sight_bonus(ctx) as u32);
        scan::clear_disc(ctx, tile, (range + 2 + sight) & 0xffff, owner);
        scan::watch_disc(ctx, tile, (range + sight) & 0xffff, owner);
    }
    minimap::paint_tile(ctx, owner, 4, tile);
}

/// Guest `0x4438d8`: acts on the group list of unit `slot` (at +0xa) by `mode`. Mode 1: the unit
/// `target` is taken out of the list and put on a free tile near the unit's own
/// ([`free_in_rings`]; none: nothing moves, but the rest still runs) with its tile words, the
/// action byte (+0x88) and the target words reset, state 7 unless idle or free, the selection
/// dropped when it is that unit, and the unit placed on the map. Then, when the unit is of type
/// 0xb to 0x11 and none of its group is a follower ([`counts_as_follower`]) and it is not a
/// type 0x11, it is released: for the clan being played with a visible tile it plays a sound when
/// it has no channel, its state is reset, it leaves its lists and the map, its owner becomes 200
/// and it is placed again. Mode 2: removes the entries of kind 2 equal to `target` one by one,
/// adding a marker to the tile of the unit for each. Other modes do nothing.
#[port(
    0x4438d8,
    frame = 0x30,
    abi = "eax=slot:u16, edx=mode:u8, ebx=target:u16",
    check = 0x5bdc_2d12,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn group_action(ctx: &mut Ctx, slot: u16, mode: u8, target: u16) {
    let u = rec(ctx, slot);
    let list = u.load();
    let tile0 = u.tile(ctx);
    match mode {
        1 => {
            let found = free_in_rings(ctx, tile0 as u32, target);
            if found & 0xffff != 0xffff {
                let r = groups::remove(ctx, list.addr, mode, target);
                let moved = r as u16;
                let a = rec(ctx, moved);
                let to = found as u16;
                a.set_goal(ctx, to);
                a.set_next_tile(ctx, to);
                a.set_tile(ctx, to);
                if moved == SELECTED_UNIT.get(ctx) {
                    clear_selection(ctx);
                }
                a.set_order_state(ctx, 0);
                let state = a.state(ctx);
                if state != 0 && state != 4 {
                    a.set_state(ctx, 7);
                    if moved == SELECTED_UNIT.get(ctx) {
                        clear_selection(ctx);
                    }
                }
                a.set_order_target(ctx, 0xffff);
                a.set_target(ctx, 0xffff);
                a.set_offset_y(ctx, 0);
                a.set_offset_x(ctx, 0);
                let off = (moved as u32).wrapping_mul(Unit::STRIDE);
                let units = UNITS_PTR.get(ctx);
                let tile = a.tile(ctx) as u32;
                occupy(ctx, moved as u32, tile, moved as u32, units, u.addr, slot as u32, off);
                Unit::from_addr(units).offset(moved as i32).set_on_map(ctx, 1);
                let a = rec(ctx, moved);
                let tile = a.tile(ctx);
                rescan_and_paint(ctx, a, tile);
            }
            let kind = rec(ctx, slot).kind(ctx);
            if !matches!(kind, 0xb..=0x11) {
                return;
            }
            let count = list.slots(ctx);
            let mut i = 0u32;
            while (i as u16) < count {
                if list.kinds(ctx, i) == 1 {
                    let member = list.values(ctx, i);
                    let k = rec(ctx, member).kind(ctx);
                    if counts_as_follower(k) {
                        return;
                    }
                }
                i += 1;
            }
            let cu = rec(ctx, slot);
            if cu.kind(ctx) == 0x11 {
                return;
            }
            let plane = LIST_OWNER.get(ctx);
            if u.owner(ctx) == plane {
                let t = cu.tile(ctx) as u32;
                if tiles::plane_low5_clear(ctx, t, plane) & 0xff != 0 {
                    let volume = view_loudness(ctx, slot);
                    cu.set_sound_flag(ctx, 0);
                    start_unit_sound(ctx, 0x2600, cu, 0, volume);
                }
            }
            reset_to_state_2(ctx, slot);
            lists::leave(ctx, slot);
            remove_from_map(ctx, slot);
            u.set_owner(ctx, 0xc8);
            let off = (slot as u32).wrapping_mul(Unit::STRIDE);
            let units = UNITS_PTR.get(ctx);
            let tile = Unit::from_addr(units).offset(slot as i32).tile(ctx) as u32;
            occupy(ctx, slot as u32, tile, off, slot as u32, units, slot as u32, off);
            Unit::from_addr(units).offset(slot as i32).set_on_map(ctx, 1);
            let a = rec(ctx, slot);
            let tile = a.tile(ctx);
            rescan_and_paint(ctx, a, tile);
        }
        2 => {
            while groups::count_matching(ctx, list.addr, 2, target) & 0xffff != 0 {
                groups::remove(ctx, list.addr, 2, target);
                tiles::add_marker(ctx, tile0, target as u8);
            }
        }
        _ => {}
    }
}

/// Guest `0x447694`: makes unit `a` (type 0xb to 0x11, with room in its list: the word at +0xc
/// above the one at +0xa) the follower of unit `b` when `a` has no owner yet (200) or the same
/// owner as `b`. `a` takes the owner of `b` (with the fog and the mini-map redone, and a sound for
/// the clan being played), its word at +0xc gets the type's code plus a table field, and `b` joins
/// its list (entry kind 1) and takes state 0xe. Returns 1 when it did. The other bytes of
/// EAX are what the original leaves: the high bytes of the record of `b` when `a` is of another type, the
/// byte above the low one of the list word when it has no room, 0 for another owner, and the
/// high bytes of the record of `b` after it joined.
#[port(0x447694, frame = 0x24, abi = "eax=a:u16, edx=b:u16 -> eax", check = 0xbbcb_d24a, clobbers = "edx, eflags")]
pub fn join_leader(ctx: &mut Ctx, a: u16, b: u16) -> u32 {
    let ua = rec(ctx, a);
    let ub = rec(ctx, b);
    let kind = ua.kind(ctx);
    if kind.wrapping_sub(0xb) > 6 {
        return ub.addr & !0xff;
    }
    let room = ua.list_slots(ctx);
    if room <= ua.load_len(ctx) {
        return room as u32 & 0xff00;
    }
    let owner = ua.owner(ctx);
    if owner != 0xc8 && owner != ub.owner(ctx) {
        return 0;
    }
    if owner == 0xc8 {
        let new_owner = ub.owner(ctx);
        ua.set_owner(ctx, new_owner);
        let tile = ua.tile(ctx);
        rescan_and_paint(ctx, ua, tile);
        let plane = LIST_OWNER.get(ctx);
        if plane == ua.owner(ctx) {
            let t = ua.tile(ctx) as u32;
            if tiles::plane_low5_clear(ctx, t, plane) & 0xff != 0 {
                let volume = view_loudness(ctx, a);
                ua.set_sound_flag(ctx, 0);
                start_unit_sound(ctx, 0x2700, ua, 0, volume);
            }
        }
        let kind = ua.kind(ctx);
        let code = kind_code(ctx, kind);
        let owner = ua.owner(ctx);
        let field = clan_tables::entry_field(ctx, owner, 1, kind, code);
        ua.set_list_slots(ctx, code.wrapping_add(field) as u16);
    }
    let list = ua.load();
    let counter = ua.load_count(ctx).wrapping_add(1);
    let n = list.len(ctx) as u32;
    list.set_count(ctx, counter);
    list.set_kinds(ctx, n, 1);
    list.set_values(ctx, n, b);
    let n = list.len(ctx).wrapping_add(1);
    list.set_len(ctx, n);
    ub.set_state(ctx, 0xe);
    (ub.addr & !0xff) | 1
}

/// Guest `0x447b2f`: moves the mood bytes of unit `slot` one step (random draws decide): the
/// byte at +0x94 follows the level (+0xab) up or down, +0x95 and +0x96 swing between 0 and 0x10,
/// and the level itself drifts down (up while the flag at +0xae is set, which also counts +0xa4).
/// A unit that reaches the bottom with both quiet sets the flag, clears +0xa4 and, for the clan
/// being played with a visible tile and no channel, plays the sound 8; one that reaches 0x32
/// clears the flag.
#[port(0x447b2f, frame = 0x10, abi = "eax=slot:u16", check = 0x5525_3b4e, clobbers = "eax, eflags")]
pub fn drift_mood(ctx: &mut Ctx, slot: u16) {
    let b = rec(ctx, slot);
    if b.byte_ae(ctx) == 0 && rng::rand(ctx).is_multiple_of(0x28) {
        if b.mode(ctx) as i32 > 0x28 {
            let v = b.byte_94(ctx);
            if v == 0 || v == 2 {
                b.set_byte_94(ctx, 1);
            } else {
                let step = ((rng::rand(ctx) % 3) as u8).wrapping_sub(1);
                let v = b.byte_94(ctx);
                b.set_byte_94(ctx, v.wrapping_add(step));
            }
        } else {
            let v = b.byte_94(ctx);
            if v != 0 {
                b.set_byte_94(ctx, v - 1);
            }
        }
    }
    if b.byte_ae(ctx) == 0 && rng::rand(ctx).is_multiple_of(10) {
        if b.mode(ctx) as i32 <= 0x28 {
            b.set_byte_95(ctx, 0);
        }
        let low = b.byte_96(ctx);
        if b.byte_95(ctx) == 0 && low != 0 {
            b.set_byte_96(ctx, low - 1);
        } else if (low as i32) < 0x10 {
            b.set_byte_96(ctx, low + 1);
        }
        if b.byte_96(ctx) == 0 {
            b.set_byte_95(ctx, 1);
        }
        if b.byte_96(ctx) == 0xf {
            b.set_byte_95(ctx, 0);
        }
    }
    if b.byte_ae(ctx) != 0 {
        if rng::rand(ctx).is_multiple_of(5) {
            let v = b.mode(ctx);
            b.set_mode(ctx, v.wrapping_add(1));
        }
        let v = b.frame(ctx);
        b.set_frame(ctx, v.wrapping_add(1));
    } else if rng::rand(ctx).is_multiple_of(10) {
        let v = b.mode(ctx);
        b.set_mode(ctx, v.wrapping_sub(1));
    }
    if b.byte_ae(ctx) == 0 && (b.mode(ctx) as i32) < 0x28 && b.byte_96(ctx) == 0 && b.byte_94(ctx) == 0 {
        b.set_byte_ae(ctx, 1);
        b.set_frame(ctx, 0);
        let plane = LIST_OWNER.get(ctx);
        let t = b.tile(ctx) as u32;
        if tiles::plane_low5_clear(ctx, t, plane) & 0xff != 0 {
            let volume = view_loudness(ctx, slot);
            b.set_sound_flag(ctx, 0);
            start_unit_sound(ctx, 0x800, b, 0, volume);
        }
    } else if b.mode(ctx) == 0x32 {
        b.set_byte_ae(ctx, 0);
    }
}
