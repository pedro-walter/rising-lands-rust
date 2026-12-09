//! The work step of the gathering unit types 5, 6, 7 and 0xd (giant `0x44bc74`, P3-G04): a state
//! machine on the byte at +0x89, one table per type. The unit walks to a resource tile, works it
//! (its load is the group list at +0xa: kind 2 entries), walks to the building or tile in +0x80
//! (by the mode byte at +0x82: 1 a tile, 2 a building) and unloads there. What each type gathers
//! is *unverified*; the class numbers are those of the map's tile class plane.
//!
//! Shared moves: "go to `t`" sets the target tile +0x7e, drops the selection when this is the
//! selected unit and clears +0x88 ([`set_tile_7e_and_deselect`]); "stop" puts an active unit in
//! state 7 and drops the selection ([`set_state_and_deselect`]).

use super::events::group_action;
use super::footprint::occupy;
use super::lifecycle::remove_from_map;
use super::ops::{advance_frame_c, set_tile_7e_and_deselect, view_loudness};
use super::orders::{send_to, tile_free_reg};
use super::state::turn_step_16;
use super::walk::{order_step, rec, set_state_and_deselect};
use crate::buildings::area::{occupied_centre, touches_footprint};
use crate::buildings::deposit::deliver;
use crate::layout::TICK_COUNTER;
use crate::layout::units::{LIST_OWNER, UNITS_PTR, UnitStats};
use crate::map::footprint::{aux_down, aux_up, wear_down};
use crate::map::scan::{clear_disc, find_free_ground, watch_disc};
use crate::map::tiles::{
    find_class_1e_near, find_class_near, find_tile_for_class, plane_low5_clear, tile_class_is_1d_to_34,
    tile_class_wear, tile_is_class_42_or_36, tile_marker_count_down, tile_takes_class,
};
use crate::misc::util::dist_sq;
use crate::port::{Ctx, Mem, Regs, port};
use crate::{buildings, clan_tables, groups, map, minimap, rng};

/// The unit being stepped: its slot, its record, the caller's EAX (the original keeps it in EDI
/// and hands it to [`buildings::centre_tile`] and [`occupy`]) and the base of the original's
/// locals.
struct W {
    slot: u16,
    r: u32,
    edi: u32,
    base: u32,
}

impl W {
    fn tile(&self, ctx: &Ctx) -> u16 {
        ctx.rd16(self.r + 8)
    }

    /// Whether the unit stands on its target tile (+0x7e).
    fn at_target(&self, ctx: &Ctx) -> bool {
        ctx.rd16(self.r + 0x7e) == ctx.rd16(self.r + 8)
    }

    fn mode(&self, ctx: &Ctx) -> u8 {
        ctx.rd8(self.r + 0x82)
    }

    /// The group list (the unit's load) has room for one more entry: its second counter plus one
    /// is at most its slot count (`0x4470d2` for kind 2, inline).
    fn room(&self, ctx: &Ctx) -> bool {
        let list = self.r + 0xa;
        ctx.rd16(list + 0x66) < ctx.rd16(list + 2)
    }

    /// `RECHARGE` of the unit's type.
    fn reload(&self, ctx: &Ctx) -> u16 {
        UnitStats::at(ctx.rd8(self.r + 1) as u32).reload(ctx)
    }

    /// Lowers the counter at +0x8b; whether it reached 0.
    fn tick_down(&self, ctx: &mut Ctx) -> bool {
        let c = ctx.rd8(self.r + 0x8b).wrapping_sub(1);
        ctx.wr8(self.r + 0x8b, c);
        c == 0
    }

    fn go(&self, ctx: &mut Ctx, tile: u16) {
        set_tile_7e_and_deselect(ctx, self.slot, tile);
    }

    fn stop(&self, ctx: &mut Ctx) {
        let r = rec(ctx, self.slot);
        set_state_and_deselect(ctx, self.slot, r, 7);
    }

    /// State 1 with the work counter at `RECHARGE` minus field 3 of the clan table entry of the
    /// type (low bytes); `clear_frame` also clears the frame byte +0xa4.
    fn start_work(&self, ctx: &mut Ctx, clear_frame: bool) {
        let r = self.r;
        ctx.wr8(r + 0x89, 1);
        let kind = ctx.rd8(r + 1);
        let field = clan_tables::entry_field(ctx, ctx.rd8(r), 3, kind, kind as u32 * 25);
        if clear_frame {
            ctx.wr8(r + 0xa4, 0);
        }
        // Only the low byte of `RECHARGE` is read.
        let reload_lo = ctx.rd8(UnitStats::at(kind as u32).addr + 0x30);
        ctx.wr8(r + 0x8b, reload_lo.wrapping_sub(field as u8));
    }

    /// Goes to a free ground tile within 5 of the unit (`0x477ead`) and keeps it in +0xb2;
    /// false when there is none.
    fn go_free_ground(&self, ctx: &mut Ctx) -> bool {
        let t = find_free_ground(ctx, self.tile(ctx) as u32, 5, self.slot);
        if t & 0xffff == 0xffff {
            return false;
        }
        self.go(ctx, t as u16);
        ctx.wr16(self.r + 0xb2, t as u16);
        true
    }

    /// The "nothing left here" sound: for a unit of the list owner on a tile it sees, clears
    /// +0xf9 and, with no sound playing (+0x104 is -1), starts sound `(type << 16) | 0x1000` in
    /// bank 0x50 at volume 0x100. `ecx` is what the original leaves in ECX for the call.
    fn alert(&self, ctx: &mut Ctx, ecx: u32) {
        let u = rec(ctx, self.slot);
        let owner = LIST_OWNER.get(ctx);
        if ctx.rd8(u) != owner || plane_low5_clear(ctx, ctx.rd16(u + 8) as u32, owner) & 0xff == 0 {
            return;
        }
        // The loudness is computed and dropped: the volume is always 0x100.
        view_loudness(ctx, self.slot);
        ctx.wr8(u + 0xf9, 0);
        if ctx.rd32(u + 0x104) == 0xffff_ffff {
            let key = (ctx.rd8(u + 1) as u32) << 16 | 0x1000;
            ctx.call(0x48aa79, Regs { eax: 0x50, edx: key, ebx: u + 0x104, ecx, ..Regs::default() }, &[0x100]);
        }
    }

    /// Puts the unit back on the map at its tile: footprint marker down, occupant marks
    /// ([`occupy`], with the original's EBX = units table and ECX = `ecx` for its residue),
    /// +0x72 set, and for a clan other than 0xc8 and 4 the fog cleared (radius +0xbb + 2 + +0xf5)
    /// and the tiles watched (radius +0xbb + +0xf5); then its mini-map cell is painted (mode 4).
    fn land(&self, ctx: &mut Ctx, ecx: u32) {
        aux_down(ctx, self.tile(ctx));
        let u = rec(ctx, self.slot);
        let units = UNITS_PTR.get(ctx);
        occupy(ctx, self.slot as u32, ctx.rd16(u + 8) as u32, units, ecx, self.r, self.edi, self.slot as u32);
        ctx.wr8(u + 0x72, 1);
        let u = rec(ctx, self.slot);
        let tile = ctx.rd16(u + 8);
        let owner = ctx.rd8(u);
        if owner != 0xc8 && owner != 4 {
            let radius = ctx.rd8(u + 0xbb) as u32 + 2 + ctx.rd8(u + 0xf5) as u32;
            clear_disc(ctx, tile, radius & 0xffff, owner);
            let radius = ctx.rd8(u + 0xbb) as u32 + ctx.rd8(u + 0xf5) as u32;
            watch_disc(ctx, tile, radius & 0xffff, ctx.rd8(u));
        }
        minimap::paint_tile(ctx, ctx.rd8(u), 4, tile);
    }

    /// Picks where to unload (mode `m`, not 0): mode 1 the tile in +0x80, moved to a tile of
    /// class 0x44 within 10 (else any class-0 tile within 10) when it does not take class 2;
    /// mode 2 the centre tile of the building in +0x80 (also kept in +0xc0). Found: state 3 and
    /// go there. Not found: stop. Other modes reuse the original's uninitialised local.
    fn seek_store(&self, ctx: &mut Ctx, m: u8) {
        let (r, local) = (self.r, self.base + 0x24);
        match m {
            1 => {
                let t = ctx.rd16(r + 0x80) as u32;
                ctx.wr32(local, t);
                if tile_takes_class(ctx, t, 2) & 0xff == 0 {
                    let mut v = find_class_near(ctx, t, 0xa, 0x44, 0x44);
                    ctx.wr32(local, v);
                    if v & 0xffff == 0xffff {
                        v = find_class_near(ctx, ctx.rd16(r + 0x80) as u32, 0xa, 0, 0);
                        ctx.wr32(local, v);
                    }
                    ctx.wr16(r + 0x80, v as u16);
                }
            }
            2 => {
                ctx.wr16(r + 0xc0, ctx.rd16(r + 0x80));
                let v = buildings::centre_tile(ctx, ctx.rd16(r + 0x80), self.edi);
                ctx.wr32(local, v);
            }
            _ => {}
        }
        let v = ctx.rd32(local);
        if v & 0xffff != 0xffff {
            ctx.wr8(r + 0x89, 3);
            self.go(ctx, v as u16);
        } else {
            self.stop(ctx);
        }
    }

    /// Mode 1 or 2 before a stop: a tile of class 0x43 near +0x80 (any class-0 tile within 10
    /// when none), unless +0x80 takes class `want`; found: state 2 and go there, else false.
    fn seek_43(&self, ctx: &mut Ctx, want: u8) -> bool {
        let r = self.r;
        let b = ctx.rd16(r + 0x80);
        let mut t = b as u32;
        if tile_takes_class(ctx, b as u32, want) & 0xff == 0 {
            t = find_class_near(ctx, b as u32, 0xa, 0x43, 0x43);
            if t & 0xffff == 0xffff {
                t = find_class_near(ctx, ctx.rd16(r + 0x80) as u32, 0xa, 0, 0);
            }
            ctx.wr16(r + 0x80, t as u16);
        }
        if t & 0xffff == 0xffff {
            return false;
        }
        ctx.wr8(r + 0x89, 2);
        self.go(ctx, t as u16);
        true
    }

    /// Fractional offsets +0x86 and +0x87 both 0 and the unit's tile touching the footprint of
    /// building +0xc0.
    fn at_building(&self, ctx: &mut Ctx) -> bool {
        let r = self.r;
        ctx.rd8(r + 0x86) == 0
            && ctx.rd8(r + 0x87) == 0
            && touches_footprint(ctx, ctx.rd16(r + 0xc0), ctx.rd16(r + 8) as u32) & 0xff != 0
    }

    /// Mode 2 walk to building +0xc0: arrived (`arrive`), or on its way (order step), or go to
    /// the occupied centre of building +0x80.
    fn walk_to_building(&self, ctx: &mut Ctx, arrive: fn(&W, &mut Ctx)) {
        if self.at_building(ctx) {
            return arrive(self, ctx);
        }
        if !self.at_target(ctx) {
            return order_step(ctx, self.slot);
        }
        let t = occupied_centre(ctx, ctx.rd16(self.r + 0x80));
        self.go(ctx, t as u16);
    }

    /// Mode 1 walk to tile +0x80: once within squared distance 0x10 of it, a tile taking class
    /// +0x84 + 0x42 under the unit is the end (`arrive`), else go to such a tile near +0x80.
    /// Further away: go to +0x80.
    fn walk_to_tile(&self, ctx: &mut Ctx, arrive: fn(&W, &mut Ctx)) {
        let r = self.r;
        if !self.at_target(ctx) {
            return order_step(ctx, self.slot);
        }
        if self.dist_to_80(ctx) >= 0x10 {
            return self.go(ctx, ctx.rd16(r + 0x80));
        }
        let want = ctx.rd8(r + 0x84).wrapping_add(0x42);
        if tile_takes_class(ctx, self.tile(ctx) as u32, want) & 0xff != 0 {
            return arrive(self, ctx);
        }
        let t = find_tile_for_class(ctx, ctx.rd16(r + 0x80) as u32, want);
        if t & 0xffff != 0xffff {
            self.go(ctx, t as u16);
        }
    }

    /// Squared distance between the unit's tile and +0x80 (low byte x, high byte y).
    fn dist_to_80(&self, ctx: &mut Ctx) -> u32 {
        let (b, t) = (ctx.rd16(self.r + 0x80), self.tile(ctx));
        dist_sq(ctx, t & 0xff, t >> 8, b & 0xff, b >> 8)
    }

    /// Load the work tile gave one more piece of (kind 2, value `v`).
    fn load(&self, ctx: &mut Ctx, v: u16) {
        groups::add_inline(ctx, self.r + 0xa, 2, v);
    }

    /// A random tile near the unit: x + rand % 5 - 2, y + rand % 5 - 2 (16-bit).
    fn random_near(&self, ctx: &mut Ctx) -> u32 {
        let x = rng::rand(ctx) % 5;
        let y = rng::rand(ctx) % 5;
        (self.tile(ctx) as u32 + x).wrapping_sub(2).wrapping_add((y << 8).wrapping_sub(0x200)) & 0xffff
    }

    /// The end of a work state: the next work tile `t` (none: 0xffff), taken when the load still
    /// has room (frame cleared, go there, state 0, kept in +0xb2). False when the unit must go
    /// unload.
    fn next_work_tile(&self, ctx: &mut Ctx, t: u32) -> bool {
        if t & 0xffff == 0xffff || !self.room(ctx) {
            return false;
        }
        ctx.wr8(self.r + 0xa4, 0);
        self.go(ctx, t as u16);
        ctx.wr8(self.r + 0x89, 0);
        ctx.wr16(self.r + 0xb2, t as u16);
        true
    }

    /// Back to work tile +0xb2 (state 0) when there is one, else stop.
    fn back_to_b2_or_stop(&self, ctx: &mut Ctx) {
        let b2 = ctx.rd16(self.r + 0xb2);
        if b2 != 0xffff {
            ctx.wr8(self.r + 0x89, 0);
            self.go(ctx, b2);
        } else {
            self.stop(ctx);
        }
    }
}

/// Guest `0x44bc74`: one work step of unit `eax & 0xffff` by its type and state (+0x89); other
/// types do nothing. Types 5 and 0xd gather by tile classes 0x1e-0x35 (type 5) and 0x1d-0x34
/// (type 0xd, also via building training), type 7 by footprints, type 6 by marker tiles
/// (classes 0x42 and 0x36); see the per-state functions.
#[port(0x44bc74, frame = 0x70, abi = "eax=eax:u32", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn step(ctx: &mut Ctx, eax: u32) {
    ctx.with_stack(0x70, |ctx, base| {
        let slot = eax as u16;
        let w = W { slot, r: rec(ctx, slot), edi: eax, base };
        let state = |ctx: &Ctx| ctx.rd8(w.r + 0x89);
        match ctx.rd8(w.r + 1) {
            5 => match state(ctx) {
                0 => k5_find(&w, ctx),
                1 => k5_work(&w, ctx),
                2 => k5_carry(&w, ctx),
                3 => k5_unload(&w, ctx),
                _ => {}
            },
            6 => match state(ctx) {
                1 => k6_pick(&w, ctx),
                2 => k6_return(&w, ctx),
                _ => {}
            },
            7 => match state(ctx) {
                0 => k7_find(&w, ctx),
                1 => k7_work(&w, ctx),
                2 => k7_leave(&w, ctx),
                3 => k7_carry(&w, ctx),
                4 => k7_unload(&w, ctx),
                5 => k7_back(&w, ctx),
                _ => {}
            },
            0xd => match state(ctx) {
                0 => kd_find(&w, ctx),
                1 => kd_work(&w, ctx),
                2 => kd_carry(&w, ctx),
                3 => kd_turn(&w, ctx),
                4 => kd_unload(&w, ctx),
                _ => {}
            },
            _ => {}
        }
    });
}

/// Type 7, state 0 (`0x44bcd5`): with room in the load, walks to its work tile +0xb2; there, a
/// footprint tile (image flag) takes the unit off the map into state 1 (work counter set), else
/// every 32 ticks it plays the alert and heads for +0x80 (mode 1) or the occupied centre of
/// building +0x80 (mode 2). A full load sends it to unload ([`W::seek_store`]).
fn k7_find(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if !w.room(ctx) {
        let m = w.mode(ctx);
        if m != 0 {
            w.seek_store(ctx, m);
        }
        return;
    }
    if !w.at_target(ctx) {
        return order_step(ctx, w.slot);
    }
    let tile = w.tile(ctx);
    let b2 = ctx.rd16(r + 0xb2);
    if tile != b2 {
        return w.go(ctx, b2);
    }
    if map::tile_image_flag(ctx, tile as u32) & 0xff != 0 {
        aux_up(ctx, w.tile(ctx));
        remove_from_map(ctx, w.slot);
        return w.start_work(ctx, false);
    }
    if TICK_COUNTER.get(ctx) & 0x1f != 0 {
        return;
    }
    w.alert(ctx, 0);
    match w.mode(ctx) {
        1 => w.go(ctx, ctx.rd16(r + 0x80)),
        2 => {
            let t = occupied_centre(ctx, ctx.rd16(r + 0x80));
            w.go(ctx, t as u16);
        }
        _ => {}
    }
}

/// Type 7, state 1 (`0x44c0e3`): animates; when the counter runs out and the load has room, wears
/// the footprint under the unit: a piece loaded (kind 2, value 2) and the counter at 0x32, or
/// with the footprint used up the unit lands back on the map, aims at its tile and stops. A full
/// load: state 2.
fn k7_work(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    advance_frame_c(ctx, w.slot);
    if !w.tick_down(ctx) {
        return;
    }
    if !w.room(ctx) {
        ctx.wr8(r + 0x89, 2);
        return;
    }
    let ebx = 1 + ctx.rd16(r + 0x70) as u32;
    if wear_down(ctx, w.tile(ctx), ebx) & 0xffff != 0 {
        w.load(ctx, 2);
        ctx.wr8(r + 0x8b, 0x32);
        return;
    }
    w.land(ctx, w.slot as u32 * 0x114);
    w.go(ctx, w.tile(ctx));
    w.stop(ctx);
}

/// Type 7, state 2 (`0x44c33b`): once its tile is free, lands back on the map and goes to unload
/// (mode 0: stops).
fn k7_leave(w: &W, ctx: &mut Ctx) {
    if tile_free_reg(ctx, w.slot, w.tile(ctx) as u32, 1, 0) & 0xff == 0 {
        return;
    }
    w.land(ctx, w.slot as u32 * 0x45);
    match w.mode(ctx) {
        0 => w.stop(ctx),
        m => w.seek_store(ctx, m),
    }
}

/// Type 7, state 3 (`0x44c660`): carries the load; at the building (mode 2) or the tile (mode
/// 1) enters state 4.
fn k7_carry(w: &W, ctx: &mut Ctx) {
    match w.mode(ctx) {
        2 => w.walk_to_building(ctx, |w, ctx| {
            ctx.wr8(w.r + 0x89, 4);
            ctx.wr8(w.r + 0x8b, 0x32);
        }),
        1 => w.walk_to_tile(ctx, |w, ctx| {
            ctx.wr8(w.r + 0x89, 4);
            ctx.wr8(w.r + 0x8b, 0xa);
            ctx.wr16(w.r + 0x80, w.tile(ctx));
        }),
        _ => {}
    }
}

/// Type 7, state 4 (`0x44c8c0`): unloads a piece (kind 2, value 2) each time the counter runs
/// out: into building +0x80 (mode 2: delivered as resource 2) or onto the tile (mode 1, group
/// action 2). Empty: state 5.
fn k7_unload(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    let m = w.mode(ctx);
    if (m != 1 && m != 2) || !w.tick_down(ctx) {
        return;
    }
    if groups::count_matching(ctx, r + 0xa, 2, 2) & 0xffff == 0 {
        ctx.wr8(r + 0x89, 5);
        return;
    }
    if m == 2 {
        groups::remove(ctx, r + 0xa, 2, 2);
        deliver(ctx, 2, 1, ctx.rd8(r), ctx.rd16(r + 0x80));
        ctx.wr8(r + 0x8b, (w.reload(ctx) >> 1) as u8);
    } else {
        group_action(ctx, w.slot, 2, 2);
        ctx.wr8(r + 0x8b, 0xa);
    }
}

/// Type 7, state 5 (`0x44c9bb`): back to the work tile +0xb2 (state 0); in mode 2 only once its
/// tile is free, building +0xc0 forgotten, and only while the footprint at +0xb2 has something
/// left. Otherwise stops and clears the mode.
fn k7_back(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if w.mode(ctx) == 2 {
        if tile_free_reg(ctx, w.slot, w.tile(ctx) as u32, 1, 0) & 0xff == 0 {
            return;
        }
        ctx.wr16(r + 0xc0, 0xffff);
        if ctx.rd16(r + 0xb2) != 0xffff {
            let fp = map::find_footprint(ctx, ctx.rd16(r + 0xb2));
            if map::footprint_value(ctx, fp as u16) != 0 {
                ctx.wr8(r + 0x89, 0);
                return w.go(ctx, ctx.rd16(r + 0xb2));
            }
        }
    } else if ctx.rd16(r + 0xb2) != 0xffff {
        ctx.wr8(r + 0x89, 0);
        return w.go(ctx, ctx.rd16(r + 0xb2));
    }
    w.stop(ctx);
    ctx.wr8(r + 0x82, 0);
}

/// Type 6, state 1 (`0x44cc3d`): walks; on a marker tile (class 0x42 or 0x36) takes one marker
/// (loaded as kind 2, value 0) and stops.
fn k6_pick(w: &W, ctx: &mut Ctx) {
    order_step(ctx, w.slot);
    if tile_is_class_42_or_36(ctx, w.tile(ctx)) & 0xff == 0 {
        return;
    }
    tile_marker_count_down(ctx, w.tile(ctx) as u32);
    w.load(ctx, 0);
    w.stop(ctx);
}

/// Type 6, state 2 (`0x44cd22`): walks; at its target stops and clears +4 and +0xb2.
fn k6_return(w: &W, ctx: &mut Ctx) {
    order_step(ctx, w.slot);
    if !w.at_target(ctx) {
        return;
    }
    w.stop(ctx);
    ctx.wr16(w.r + 4, 0);
    ctx.wr16(w.r + 0xb2, 0xffff);
}

/// Type 0xd, state 0 (`0x44ce05`): walks to its target; there, a tile of class 0x1d-0x34 starts
/// the work (state 1), else it looks for free ground within 5, and with none plays the alert
/// and stops.
fn kd_find(w: &W, ctx: &mut Ctx) {
    if !w.at_target(ctx) {
        return order_step(ctx, w.slot);
    }
    if tile_class_is_1d_to_34(ctx, w.tile(ctx)) & 0xff != 0 {
        return w.start_work(ctx, true);
    }
    if w.go_free_ground(ctx) {
        return;
    }
    w.alert(ctx, 0x100);
    w.stop(ctx);
}

/// Type 0xd, state 1 (`0x44d01d`): animates; when the counter runs out wears the tile, loads a
/// piece (kind 2, value 1) and moves to free ground near a random tile around it. A full load
/// (or no such tile) sends it to unload: mode 2 trains at building +0x80 (state 2, to its
/// centre - 0xfe), mode 1 heads for a class 0x43 tile (state 2); otherwise it stops and aims
/// at +0x7c.
fn kd_work(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if w.room(ctx) {
        advance_frame_c(ctx, w.slot);
        if !w.tick_down(ctx) {
            return;
        }
        tile_class_wear(ctx, w.tile(ctx));
        w.load(ctx, 1);
        let pos = w.random_near(ctx);
        let t = find_free_ground(ctx, pos, 5, w.slot);
        if w.next_work_tile(ctx, t) {
            return;
        }
    }
    match w.mode(ctx) {
        2 => {
            ctx.wr16(r + 0xc0, ctx.rd16(r + 0x80));
            buildings::start_training(ctx, ctx.rd16(r + 0xc0));
            let c = buildings::centre_tile(ctx, ctx.rd16(r + 0xc0), w.edi);
            ctx.wr8(r + 0x89, 2);
            w.go(ctx, c.wrapping_sub(0xfe) as u16);
        }
        1 if w.seek_43(ctx, 1) => {}
        _ => {
            w.stop(ctx);
            w.go(ctx, ctx.rd16(r + 0x7c));
        }
    }
}

/// Type 0xd, state 2 (`0x44d481`): carries the load. Mode 2: at the building's centre - 0xfe
/// enters state 3 (facing 9), else goes there. Mode 1: at +0x80 (or within squared distance 0x10
/// of it when +0x80 is not free) enters state 4 there; else goes to +0x80 when free.
fn kd_carry(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if !w.at_target(ctx) {
        return order_step(ctx, w.slot);
    }
    let tile = w.tile(ctx);
    match w.mode(ctx) {
        2 => {
            let c = buildings::centre_tile(ctx, ctx.rd16(r + 0xc0), w.edi) & 0xffff;
            if tile as u32 == c.wrapping_sub(0xfe) {
                ctx.wr8(r + 0x89, 3);
                ctx.wr8(r + 0x90, 9);
                ctx.wr8(r + 0x8b, (w.reload(ctx) >> 1) as u8);
            } else {
                let c = buildings::centre_tile(ctx, ctx.rd16(r + 0xc0), w.edi);
                w.go(ctx, c.wrapping_sub(0xfe) as u16);
            }
        }
        1 => {
            let b = ctx.rd16(r + 0x80);
            if b != tile {
                if tile_free_reg(ctx, w.slot, b as u32, 1, 0) & 0xff != 0 {
                    return w.go(ctx, ctx.rd16(r + 0x80));
                }
                if w.dist_to_80(ctx) >= 0x10 {
                    return;
                }
                ctx.wr16(r + 0x80, w.tile(ctx));
            }
            ctx.wr8(r + 0x89, 4);
            ctx.wr8(r + 0x8b, (w.reload(ctx) / 10) as u8);
        }
        _ => {}
    }
}

/// Type 0xd, state 3 (`0x44d64c`): turns until the facing +0x90 matches +0x91, then sets flag
/// 0x75 of building +0xc0; once the building is charged enters state 4.
fn kd_turn(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if ctx.rd8(r + 0x90) != ctx.rd8(r + 0x91) {
        return turn_step_16(ctx, w.slot);
    }
    buildings::set_flag_75(ctx, ctx.rd16(r + 0xc0), 1);
    if buildings::charged_at_0xf(ctx, ctx.rd16(r + 0xc0)) & 0xff == 0 {
        return;
    }
    ctx.wr8(r + 0x89, 4);
    ctx.wr8(r + 0x8b, (w.reload(ctx) >> 1) as u8);
}

/// Type 0xd, state 4 (`0x44d6ac`): unloads a piece (kind 2, value 1) each time the counter runs
/// out: into building +0x80 (mode 2, resource 1) or onto the tile (mode 1, group action 2).
/// Empty: mode 2 releases the building (flag 0x75 cleared, training stopped, +0xc0 forgotten),
/// then back to work tile +0xb2 or stop.
fn kd_unload(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if groups::count_matching(ctx, r + 0xa, 2, 1) & 0xffff != 0 {
        if !w.tick_down(ctx) {
            return;
        }
        match w.mode(ctx) {
            2 => {
                groups::remove(ctx, r + 0xa, 2, 1);
                deliver(ctx, 1, 1, ctx.rd8(r), ctx.rd16(r + 0x80));
                ctx.wr8(r + 0x8b, (w.reload(ctx) >> 1) as u8);
            }
            1 => group_action(ctx, w.slot, 2, 1),
            _ => {}
        }
        return;
    }
    if w.mode(ctx) == 2 {
        buildings::set_flag_75(ctx, ctx.rd16(r + 0xc0), 0);
        buildings::stop_training(ctx, ctx.rd16(r + 0xc0));
        ctx.wr16(r + 0xc0, 0xffff);
    }
    w.back_to_b2_or_stop(ctx);
}

/// Type 5, state 0 (`0x44d880`): a full load starts the work state at once; otherwise walks to
/// its target, where a tile of class 0x1d-0x34 starts the work (state 1), else it looks for free
/// ground within 5, and with none plays the alert and walks to +0x80 (mode 1) or the centre of
/// building +0x80 (mode 2).
fn k5_find(w: &W, ctx: &mut Ctx) {
    if !w.room(ctx) {
        return w.start_work(ctx, true);
    }
    if !w.at_target(ctx) {
        return order_step(ctx, w.slot);
    }
    if tile_class_is_1d_to_34(ctx, w.tile(ctx)) & 0xff != 0 {
        return w.start_work(ctx, true);
    }
    if w.go_free_ground(ctx) {
        return;
    }
    w.alert(ctx, 0);
    let r = w.r;
    match w.mode(ctx) {
        2 => {
            let c = buildings::centre_tile(ctx, ctx.rd16(r + 0x80), w.edi);
            send_to(ctx, w.slot, c as u16);
        }
        1 => send_to(ctx, w.slot, ctx.rd16(r + 0x80)),
        _ => {}
    }
}

/// Type 5, state 1 (`0x44da5d`): animates; when the counter runs out wears the tile and loads a
/// piece (kind 2, value 1; a second one when there is room and field 7 of the clan table entry
/// is set), then moves to a tile of class 0x1e-0x35 near a random tile around it. A full load
/// (or no such tile) sends it to unload: mode 2 to the occupied centre of building +0x80 (state
/// 2), mode 1 to a class 0x43 tile (state 2); otherwise it stops.
fn k5_work(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if w.room(ctx) {
        advance_frame_c(ctx, w.slot);
        if !w.tick_down(ctx) {
            return;
        }
        tile_class_wear(ctx, w.tile(ctx));
        w.load(ctx, 1);
        if w.room(ctx) && clan_tables::entry_field(ctx, ctx.rd8(r), 7, ctx.rd8(r + 1), r + 0xa) & 0xffff != 0 {
            w.load(ctx, 1);
        }
        let pos = w.random_near(ctx);
        let t = find_class_1e_near(ctx, pos, 5);
        if w.next_work_tile(ctx, t) {
            return;
        }
    }
    match w.mode(ctx) {
        2 => {
            ctx.wr16(r + 0xc0, ctx.rd16(r + 0x80));
            let b = ctx.rd16(r + 0xc0);
            if b == 0xffff {
                return w.stop(ctx);
            }
            let c = occupied_centre(ctx, b);
            ctx.wr8(r + 0x89, 2);
            w.go(ctx, c as u16);
        }
        1 if w.seek_43(ctx, 0x43) => {}
        _ => w.stop(ctx),
    }
}

/// Type 5, state 2 (`0x44df0c`): carries the load; at the building (mode 2, counter
/// `RECHARGE / 5`) or the tile (mode 1, counter `RECHARGE / 10`) enters state 3.
fn k5_carry(w: &W, ctx: &mut Ctx) {
    match w.mode(ctx) {
        2 => w.walk_to_building(ctx, |w, ctx| {
            ctx.wr8(w.r + 0x89, 3);
            ctx.wr8(w.r + 0x8b, (w.reload(ctx) / 5) as u8);
        }),
        1 => w.walk_to_tile(ctx, |w, ctx| {
            ctx.wr16(w.r + 0x80, w.tile(ctx));
            ctx.wr8(w.r + 0x89, 3);
            ctx.wr8(w.r + 0x8b, (w.reload(ctx) / 10) as u8);
        }),
        _ => {}
    }
}

/// Type 5, state 3 (`0x44e186`): each time the counter runs out unloads a piece (kind 2, value
/// 1): into building +0x80 (mode 2, resource 1, counter 0x32) or onto the tile (mode 1, group
/// action 2, counter `RECHARGE / 10`). Empty: back to work tile +0xb2 or stop.
fn k5_unload(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if !w.tick_down(ctx) {
        return;
    }
    if groups::count_matching(ctx, r + 0xa, 2, 1) & 0xffff == 0 {
        return w.back_to_b2_or_stop(ctx);
    }
    match w.mode(ctx) {
        2 => {
            deliver(ctx, 1, 1, ctx.rd8(r), ctx.rd16(r + 0x80));
            groups::remove(ctx, r + 0xa, 2, 1);
            ctx.wr8(r + 0x8b, 0x32);
        }
        1 => {
            group_action(ctx, w.slot, 2, 1);
            ctx.wr8(r + 0x8b, (w.reload(ctx) / 10) as u8);
        }
        _ => {}
    }
}
