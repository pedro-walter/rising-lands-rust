//! Unit events with sounds (P3-045): a unit's call sound, its move to a free tile (or the lifting
//! of markers), joining a leader's group, and the upkeep of a unit's mood bytes. Roles of some
//! fields are *unverified*.

use crate::clan_tables;
use crate::groups;
use crate::layout::units::{
    LIST_OWNER, SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, SELECTION_VALUE, UNITS_PTR, Unit,
};
use crate::map::{scan, tiles};
use crate::port::{Ctx, Mem, port};
use crate::units::footprint::{free_in_rings, occupy};
use crate::units::lifecycle::remove_from_map;
use crate::units::ops::{kind_code, reset_to_state_2, view_loudness};
use crate::{lists, minimap, rng, sound};

fn rec(ctx: &Ctx, slot: u16) -> u32 {
    UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE)
}

/// Starts the sound of `code` and the unit's type of the third bank for the unit record `u` at the volume `volume`,
/// when its channel (+0x104) is free; `words` is how many words the original had pushed (the
/// volume included) and `ecx` the mix byte it passed.
fn start_unit_sound(ctx: &mut Ctx, code: u32, u: u32, ecx: u32, volume: u32, words: u32) {
    if ctx.rd32(u.wrapping_add(0x104)) == u32::MAX {
        let key = code | (ctx.rd8(u.wrapping_add(1)) as u32) << 16;
        ctx.with_stack(4 * (words + 1), |ctx, _| {
            sound::start_in_bank(ctx, 0x50, key, u.wrapping_add(0x104), ecx, volume);
        });
    }
}

/// Guest `0x440d5e`: when the tile of unit `slot` is visible to the clan being played (low five
/// bits of its plane clear), sets the byte at +0xf9 to the low byte of `flag` and, when the unit
/// has no channel yet, starts the sound `code` of its type in the third bank at the volume of its
/// distance to the view (0x100 for a code of 0x10).
#[port(
    0x440d5e,
    abi = "eax=slot:u16, edx=code:u16, ebx=flag:u32",
    check = 0x4472_6fcb,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn sound_for_unit(ctx: &mut Ctx, slot: u16, code: u16, flag: u32) {
    let u = rec(ctx, slot);
    let tile = ctx.rd16(u.wrapping_add(8)) as u32;
    let plane = LIST_OWNER.get(ctx);
    if tiles::plane_low5_clear(ctx, tile, plane) & 0xff == 0 {
        return;
    }
    let mut volume = ctx.with_stack(0x10, |ctx, _| view_loudness(ctx, slot));
    if code == 0x10 {
        volume = 0x100;
    }
    ctx.wr8(u.wrapping_add(0xf9), flag as u8);
    start_unit_sound(ctx, (code as u32) << 8, u, flag & 0xff, volume, 4);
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
/// unit placing code. `words` is how many words the original had pushed.
fn rescan_and_paint(ctx: &mut Ctx, u: u32, tile: u16, words: u32) {
    let owner = ctx.rd8(u);
    ctx.with_stack(4 * (words + 1), |ctx, _| {
        if owner != 0xc8 && owner != 4 {
            let (range, sight) = (ctx.rd8(u.wrapping_add(0xbb)) as u32, ctx.rd8(u.wrapping_add(0xf5)) as u32);
            scan::clear_disc(ctx, tile, (range + 2 + sight) & 0xffff, owner);
            scan::watch_disc(ctx, tile, (range + sight) & 0xffff, owner);
        }
        minimap::paint_tile(ctx, owner, 4, tile);
    });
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
    abi = "eax=slot:u16, edx=mode:u8, ebx=target:u16",
    check = 0x5bdc_2d12,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn group_action(ctx: &mut Ctx, slot: u16, mode: u8, target: u16) {
    // Four saved registers and 0x20 bytes of locals.
    ctx.with_stack(0x30, |ctx, _| {
        let u = rec(ctx, slot);
        let list = u.wrapping_add(0xa);
        let tile0 = ctx.rd16(u.wrapping_add(8));
        match mode {
            1 => {
                let found = ctx.with_stack(4, |ctx, _| free_in_rings(ctx, tile0 as u32, target));
                if found & 0xffff != 0xffff {
                    let r = ctx.with_stack(4, |ctx, _| groups::remove(ctx, list, mode, target));
                    let moved = r as u16;
                    let a = rec(ctx, moved);
                    let to = found as u16;
                    ctx.wr16(a.wrapping_add(0x7e), to);
                    ctx.wr16(a.wrapping_add(0x7c), to);
                    ctx.wr16(a.wrapping_add(8), to);
                    if moved == SELECTED_UNIT.get(ctx) {
                        clear_selection(ctx);
                    }
                    ctx.wr8(a.wrapping_add(0x88), 0);
                    let state = ctx.rd8(a.wrapping_add(2));
                    if state != 0 && state != 4 {
                        ctx.wr8(a.wrapping_add(2), 7);
                        if moved == SELECTED_UNIT.get(ctx) {
                            clear_selection(ctx);
                        }
                    }
                    ctx.wr16(a.wrapping_add(0xc0), 0xffff);
                    ctx.wr16(a.wrapping_add(0xb8), 0xffff);
                    ctx.wr8(a.wrapping_add(0x87), 0);
                    ctx.wr8(a.wrapping_add(0x86), 0);
                    let off = (moved as u32).wrapping_mul(Unit::STRIDE);
                    let units = UNITS_PTR.get(ctx);
                    let tile = ctx.rd16(a.wrapping_add(8)) as u32;
                    ctx.with_stack(4, |ctx, _| {
                        occupy(ctx, moved as u32, tile, moved as u32, units, u, slot as u32, off);
                    });
                    ctx.wr8(units.wrapping_add(off).wrapping_add(0x72), 1);
                    let a = rec(ctx, moved);
                    let tile = ctx.rd16(a.wrapping_add(8));
                    rescan_and_paint(ctx, a, tile, 0);
                }
                let kind = ctx.rd8(rec(ctx, slot).wrapping_add(1));
                if !matches!(kind, 0xb..=0x11) {
                    return;
                }
                let count = ctx.rd16(list.wrapping_add(2));
                let mut i = 0u32;
                while (i as u16) < count {
                    if ctx.rd8(list.wrapping_add(0x42).wrapping_add(i)) == 1 {
                        let member = ctx.rd16(list.wrapping_add(6).wrapping_add(i * 2));
                        let k = ctx.rd8(rec(ctx, member).wrapping_add(1));
                        if counts_as_follower(k) {
                            return;
                        }
                    }
                    i += 1;
                }
                let cu = rec(ctx, slot);
                if ctx.rd8(cu.wrapping_add(1)) == 0x11 {
                    return;
                }
                let plane = LIST_OWNER.get(ctx);
                if ctx.rd8(u) == plane {
                    let t = ctx.rd16(cu.wrapping_add(8)) as u32;
                    if tiles::plane_low5_clear(ctx, t, plane) & 0xff != 0 {
                        let volume = ctx.with_stack(4, |ctx, _| view_loudness(ctx, slot));
                        ctx.wr8(cu.wrapping_add(0xf9), 0);
                        start_unit_sound(ctx, 0x2600, cu, 0, volume, 1);
                    }
                }
                ctx.with_stack(4, |ctx, _| reset_to_state_2(ctx, slot));
                ctx.with_stack(4, |ctx, _| lists::leave(ctx, slot));
                ctx.with_stack(4, |ctx, _| remove_from_map(ctx, slot));
                ctx.wr8(u, 0xc8);
                let off = (slot as u32).wrapping_mul(Unit::STRIDE);
                let units = UNITS_PTR.get(ctx);
                let tile = ctx.rd16(units.wrapping_add(off).wrapping_add(8)) as u32;
                ctx.with_stack(4, |ctx, _| {
                    occupy(ctx, slot as u32, tile, off, slot as u32, units, slot as u32, off);
                });
                ctx.wr8(units.wrapping_add(off).wrapping_add(0x72), 1);
                let a = rec(ctx, slot);
                let tile = ctx.rd16(a.wrapping_add(8));
                rescan_and_paint(ctx, a, tile, 0);
            }
            2 => {
                while ctx.with_stack(4, |ctx, _| groups::count_matching(ctx, list, 2, target)) & 0xffff != 0 {
                    ctx.with_stack(4, |ctx, _| groups::remove(ctx, list, 2, target));
                    ctx.with_stack(4, |ctx, _| tiles::add_marker(ctx, tile0, target as u8));
                }
            }
            _ => {}
        }
    })
}

/// Guest `0x447694`: makes unit `a` (type 0xb to 0x11, with room in its list: the word at +0xc
/// above the one at +0xa) the follower of unit `b` when `a` has no owner yet (200) or the same
/// owner as `b`. `a` takes the owner of `b` (with the fog and the mini-map redone, and a sound for
/// the clan being played), its word at +0xc gets the type's code plus a table field, and `b` joins
/// its list (entry kind 1) and takes state 0xe. Returns 1 when it did. The other bytes of
/// EAX are what the original leaves: the high bytes of the record of `b` when `a` is of another type, the
/// byte above the low one of the list word when it has no room, 0 for another owner, and the
/// high bytes of the record of `b` after it joined.
#[port(0x447694, abi = "eax=a:u16, edx=b:u16 -> eax", check = 0xbbcb_d24a, clobbers = "edx, eflags")]
pub fn join_leader(ctx: &mut Ctx, a: u16, b: u16) -> u32 {
    // Five saved registers and 0x10 bytes of locals.
    ctx.with_stack(0x24, |ctx, _| {
        let ua = rec(ctx, a);
        let ub = rec(ctx, b);
        let kind = ctx.rd8(ua.wrapping_add(1));
        if kind.wrapping_sub(0xb) > 6 {
            return ub & !0xff;
        }
        let room = ctx.rd16(ua.wrapping_add(0xc));
        if room <= ctx.rd16(ua.wrapping_add(0xa)) {
            return room as u32 & 0xff00;
        }
        let owner = ctx.rd8(ua);
        if owner != 0xc8 && owner != ctx.rd8(ub) {
            return 0;
        }
        if owner == 0xc8 {
            let new_owner = ctx.rd8(ub);
            ctx.wr8(ua, new_owner);
            let tile = ctx.rd16(ua.wrapping_add(8));
            rescan_and_paint(ctx, ua, tile, 0);
            let plane = LIST_OWNER.get(ctx);
            if plane == ctx.rd8(ua) {
                let t = ctx.rd16(ua.wrapping_add(8)) as u32;
                if tiles::plane_low5_clear(ctx, t, plane) & 0xff != 0 {
                    let volume = ctx.with_stack(4, |ctx, _| view_loudness(ctx, a));
                    ctx.wr8(ua.wrapping_add(0xf9), 0);
                    start_unit_sound(ctx, 0x2700, ua, 0, volume, 1);
                }
            }
            let kind = ctx.rd8(ua.wrapping_add(1));
            let code = ctx.with_stack(4, |ctx, _| kind_code(ctx, kind));
            let owner = ctx.rd8(ua);
            let field = clan_tables::entry_field(ctx, owner, 1, kind, code);
            ctx.wr16(ua.wrapping_add(0xc), code.wrapping_add(field) as u16);
        }
        let list = ua.wrapping_add(0xa);
        let counter = ctx.rd16(ua.wrapping_add(0x70)).wrapping_add(1);
        let n = ctx.rd16(list) as u32;
        ctx.wr16(list.wrapping_add(0x66), counter);
        ctx.wr8(list.wrapping_add(0x42).wrapping_add(n), 1);
        ctx.wr16(list.wrapping_add(6).wrapping_add(n * 2), b);
        let n = ctx.rd16(list).wrapping_add(1);
        ctx.wr16(list, n);
        ctx.wr8(ub.wrapping_add(2), 0xe);
        (ub & !0xff) | 1
    })
}

/// Guest `0x447b2f`: moves the mood bytes of unit `slot` one step (random draws decide): the
/// byte at +0x94 follows the level (+0xab) up or down, +0x95 and +0x96 swing between 0 and 0x10,
/// and the level itself drifts down (up while the flag at +0xae is set, which also counts +0xa4).
/// A unit that reaches the bottom with both quiet sets the flag, clears +0xa4 and, for the clan
/// being played with a visible tile and no channel, plays the sound 8; one that reaches 0x32
/// clears the flag.
#[port(0x447b2f, abi = "eax=slot:u16", check = 0x5525_3b4e, clobbers = "eax, eflags")]
pub fn drift_mood(ctx: &mut Ctx, slot: u16) {
    let b = rec(ctx, slot);
    let at = |o: u32| b.wrapping_add(o);
    if ctx.rd8(at(0xae)) == 0 && rng::rand(ctx).is_multiple_of(0x28) {
        if ctx.rd8(at(0xab)) as i32 > 0x28 {
            let v = ctx.rd8(at(0x94));
            if v == 0 || v == 2 {
                ctx.wr8(at(0x94), 1);
            } else {
                let step = ((rng::rand(ctx) % 3) as u8).wrapping_sub(1);
                let v = ctx.rd8(at(0x94));
                ctx.wr8(at(0x94), v.wrapping_add(step));
            }
        } else {
            let v = ctx.rd8(at(0x94));
            if v != 0 {
                ctx.wr8(at(0x94), v - 1);
            }
        }
    }
    if ctx.rd8(at(0xae)) == 0 && rng::rand(ctx).is_multiple_of(10) {
        if ctx.rd8(at(0xab)) as i32 <= 0x28 {
            ctx.wr8(at(0x95), 0);
        }
        let low = ctx.rd8(at(0x96));
        if ctx.rd8(at(0x95)) == 0 && low != 0 {
            ctx.wr8(at(0x96), low - 1);
        } else if (low as i32) < 0x10 {
            ctx.wr8(at(0x96), low + 1);
        }
        if ctx.rd8(at(0x96)) == 0 {
            ctx.wr8(at(0x95), 1);
        }
        if ctx.rd8(at(0x96)) == 0xf {
            ctx.wr8(at(0x95), 0);
        }
    }
    if ctx.rd8(at(0xae)) != 0 {
        if rng::rand(ctx).is_multiple_of(5) {
            let v = ctx.rd8(at(0xab));
            ctx.wr8(at(0xab), v.wrapping_add(1));
        }
        let v = ctx.rd8(at(0xa4));
        ctx.wr8(at(0xa4), v.wrapping_add(1));
    } else if rng::rand(ctx).is_multiple_of(10) {
        let v = ctx.rd8(at(0xab));
        ctx.wr8(at(0xab), v.wrapping_sub(1));
    }
    if ctx.rd8(at(0xae)) == 0 && (ctx.rd8(at(0xab)) as i32) < 0x28 && ctx.rd8(at(0x96)) == 0 && ctx.rd8(at(0x94)) == 0 {
        ctx.wr8(at(0xae), 1);
        ctx.wr8(at(0xa4), 0);
        let plane = LIST_OWNER.get(ctx);
        let t = ctx.rd16(at(8)) as u32;
        if tiles::plane_low5_clear(ctx, t, plane) & 0xff != 0 {
            // Four saved registers and the return address of the call.
            let volume = ctx.with_stack(0x14, |ctx, _| view_loudness(ctx, slot));
            ctx.wr8(at(0xf9), 0);
            start_unit_sound(ctx, 0x800, b, 0, volume, 5);
        }
    } else if ctx.rd8(at(0xab)) == 0x32 {
        ctx.wr8(at(0xae), 0);
    }
}
