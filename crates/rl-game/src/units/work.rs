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
use crate::layout::units::{LIST_OWNER, UNITS_PTR, Unit, UnitStats};
use crate::map::footprint::{aux_down, aux_up, wear_down};
use crate::map::scan::{clear_disc, find_free_ground, watch_disc};
use crate::map::tiles::{
    find_class_1e_near, find_class_near, find_tile_for_class, plane_low5_clear, tile_class_is_1d_to_34,
    tile_class_wear, tile_is_class_42_or_36, tile_marker_count_down, tile_takes_class,
};
use crate::misc::util::dist_sq;
use crate::port::{Ctx, Mem, Regs, port};
use crate::research::bonus::{Field, bonus};
use crate::{buildings, clan_tables, groups, map, minimap, rng};

/// The unit being stepped: its slot, its record, the caller's EAX (the original keeps it in EDI
/// and hands it to [`buildings::centre_tile`] and [`occupy`]) and the base of the original's
/// locals.
struct W {
    slot: u16,
    r: Unit,
    edi: u32,
    base: u32,
}

impl W {
    fn tile(&self, ctx: &Ctx) -> u16 {
        self.r.tile(ctx)
    }

    /// Whether the unit stands on its target tile (+0x7e).
    fn at_target(&self, ctx: &Ctx) -> bool {
        self.r.goal(ctx) == self.r.tile(ctx)
    }

    fn mode(&self, ctx: &Ctx) -> u8 {
        self.r.dest_mode(ctx)
    }

    /// The group list (the unit's load) has room for one more entry: its second counter plus one
    /// is at most its slot count (`0x4470d2` for kind 2, inline).
    fn room(&self, ctx: &Ctx) -> bool {
        let list = self.r.load();
        list.count(ctx) < list.slots(ctx)
    }

    /// `RECHARGE` of the unit's type.
    fn reload(&self, ctx: &Ctx) -> u16 {
        UnitStats::at(self.r.kind(ctx) as u32).reload(ctx)
    }

    /// Lowers the counter at +0x8b; whether it reached 0.
    fn tick_down(&self, ctx: &mut Ctx) -> bool {
        let c = self.r.counter(ctx).wrapping_sub(1);
        self.r.set_counter(ctx, c);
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
        r.set_phase(ctx, 1);
        let kind = r.kind(ctx);
        let field = clan_tables::entry_field(ctx, r.owner(ctx), 3, kind, kind as u32 * 25);
        if clear_frame {
            r.set_frame(ctx, 0);
        }
        // Only the low byte of `RECHARGE` is read.
        let reload_lo = UnitStats::at(kind as u32).reload_low(ctx);
        r.set_counter(ctx, reload_lo.wrapping_sub(field as u8));
    }

    /// Goes to a free ground tile within 5 of the unit (`0x477ead`) and keeps it in +0xb2;
    /// false when there is none.
    fn go_free_ground(&self, ctx: &mut Ctx) -> bool {
        let t = find_free_ground(ctx, self.tile(ctx) as u32, 5, self.slot);
        if t & 0xffff == 0xffff {
            return false;
        }
        self.go(ctx, t as u16);
        self.r.set_work_tile(ctx, t as u16);
        true
    }

    /// The "nothing left here" sound: for a unit of the list owner on a tile it sees, clears
    /// +0xf9 and, with no sound playing (+0x104 is -1), starts sound `(type << 16) | 0x1000` in
    /// bank 0x50 at volume 0x100. `ecx` is what the original leaves in ECX for the call.
    fn alert(&self, ctx: &mut Ctx, ecx: u32) {
        let u = rec(ctx, self.slot);
        let owner = LIST_OWNER.get(ctx);
        if u.owner(ctx) != owner || plane_low5_clear(ctx, u.tile(ctx) as u32, owner) & 0xff == 0 {
            return;
        }
        // The loudness is computed and dropped: the volume is always 0x100.
        view_loudness(ctx, self.slot);
        u.set_sound_flag(ctx, 0);
        if u.sound(ctx) == 0xffff_ffff {
            let key = (u.kind(ctx) as u32) << 16 | 0x1000;
            ctx.call(
                0x48aa79,
                Regs { eax: 0x50, edx: key, ebx: u.sound_address(ctx), ecx, ..Regs::default() },
                &[0x100],
            );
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
        occupy(ctx, self.slot as u32, u.tile(ctx) as u32, units, ecx, self.r.address(ctx), self.edi, self.slot as u32);
        u.set_on_map(ctx, 1);
        let u = rec(ctx, self.slot);
        let tile = u.tile(ctx);
        let owner = u.owner(ctx);
        if owner != 0xc8 && owner != 4 {
            let radius = u.range(ctx) as u32 + 2 + u.sight_bonus(ctx) as u32;
            clear_disc(ctx, tile, radius & 0xffff, owner);
            let radius = u.range(ctx) as u32 + u.sight_bonus(ctx) as u32;
            watch_disc(ctx, tile, radius & 0xffff, u.owner(ctx));
        }
        minimap::paint_tile(ctx, u.owner(ctx), 4, tile);
    }

    /// Picks where to unload (mode `m`, not 0): mode 1 the tile in +0x80, moved to a tile of
    /// class 0x44 within 10 (else any class-0 tile within 10) when it does not take class 2;
    /// mode 2 the centre tile of the building in +0x80 (also kept in +0xc0). Found: state 3 and
    /// go there. Not found: stop. Other modes reuse the original's uninitialised local.
    fn seek_store(&self, ctx: &mut Ctx, m: u8) {
        let (r, local) = (self.r, self.base + 0x24);
        match m {
            1 => {
                let t = r.dest(ctx) as u32;
                ctx.wr32(local, t);
                if tile_takes_class(ctx, t, 2) & 0xff == 0 {
                    let mut v = find_class_near(ctx, t, 0xa, 0x44, 0x44);
                    ctx.wr32(local, v);
                    if v & 0xffff == 0xffff {
                        v = find_class_near(ctx, r.dest(ctx) as u32, 0xa, 0, 0);
                        ctx.wr32(local, v);
                    }
                    r.set_dest(ctx, v as u16);
                }
            }
            2 => {
                let order_target = r.dest(ctx);
                r.set_order_target(ctx, order_target);
                let v = buildings::centre_tile(ctx, r.dest(ctx), self.edi);
                ctx.wr32(local, v);
            }
            _ => {}
        }
        let v = ctx.rd32(local);
        if v & 0xffff != 0xffff {
            r.set_phase(ctx, 3);
            self.go(ctx, v as u16);
        } else {
            self.stop(ctx);
        }
    }

    /// Mode 1 or 2 before a stop: a tile of class 0x43 near +0x80 (any class-0 tile within 10
    /// when none), unless +0x80 takes class `want`; found: state 2 and go there, else false.
    fn seek_43(&self, ctx: &mut Ctx, want: u8) -> bool {
        let r = self.r;
        let b = r.dest(ctx);
        let mut t = b as u32;
        if tile_takes_class(ctx, b as u32, want) & 0xff == 0 {
            t = find_class_near(ctx, b as u32, 0xa, 0x43, 0x43);
            if t & 0xffff == 0xffff {
                t = find_class_near(ctx, r.dest(ctx) as u32, 0xa, 0, 0);
            }
            r.set_dest(ctx, t as u16);
        }
        if t & 0xffff == 0xffff {
            return false;
        }
        r.set_phase(ctx, 2);
        self.go(ctx, t as u16);
        true
    }

    /// Fractional offsets +0x86 and +0x87 both 0 and the unit's tile touching the footprint of
    /// building +0xc0.
    fn at_building(&self, ctx: &mut Ctx) -> bool {
        let r = self.r;
        r.offset_x(ctx) == 0
            && r.offset_y(ctx) == 0
            && touches_footprint(ctx, r.order_target(ctx), r.tile(ctx) as u32) & 0xff != 0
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
        let t = occupied_centre(ctx, self.r.dest(ctx));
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
            return self.go(ctx, r.dest(ctx));
        }
        let want = r.action_marker(ctx).wrapping_add(0x42);
        if tile_takes_class(ctx, self.tile(ctx) as u32, want) & 0xff != 0 {
            return arrive(self, ctx);
        }
        let t = find_tile_for_class(ctx, r.dest(ctx) as u32, want);
        if t & 0xffff != 0xffff {
            self.go(ctx, t as u16);
        }
    }

    /// Squared distance between the unit's tile and +0x80 (low byte x, high byte y).
    fn dist_to_80(&self, ctx: &mut Ctx) -> u32 {
        let (b, t) = (self.r.dest(ctx), self.tile(ctx));
        dist_sq(ctx, t & 0xff, t >> 8, b & 0xff, b >> 8)
    }

    /// Load the work tile gave one more piece of (kind 2, value `v`).
    fn load(&self, ctx: &mut Ctx, v: u16) {
        groups::add_inline(ctx, self.r.load(), 2, v);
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
        self.r.set_frame(ctx, 0);
        self.go(ctx, t as u16);
        self.r.set_phase(ctx, 0);
        self.r.set_work_tile(ctx, t as u16);
        true
    }

    /// Back to work tile +0xb2 (state 0) when there is one, else stop.
    fn back_to_b2_or_stop(&self, ctx: &mut Ctx) {
        let b2 = self.r.work_tile(ctx);
        if b2 != 0xffff {
            self.r.set_phase(ctx, 0);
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
        let state = |ctx: &Ctx| w.r.phase(ctx);
        match w.r.kind(ctx) {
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
    let b2 = r.work_tile(ctx);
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
        1 => w.go(ctx, r.dest(ctx)),
        2 => {
            let t = occupied_centre(ctx, r.dest(ctx));
            w.go(ctx, t as u16);
        }
        _ => {}
    }
}

/// The ticks a miner takes for each piece after the first.
const NEXT_PIECE: u32 = 0x32;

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
        r.set_phase(ctx, 2);
        return;
    }
    let ebx = 1 + r.load_count(ctx) as u32;
    if wear_down(ctx, w.tile(ctx), ebx) & 0xffff != 0 {
        w.load(ctx, 2);
        // The clan's research shortens only the wait for the first piece, with fix C48 this one too.
        let tenths = bonus(ctx, r.owner(ctx), Field::Work, r.kind(ctx)).unwrap_or(10).max(10);
        r.set_counter(ctx, (NEXT_PIECE * 10 / tenths as u32) as u8);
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
            w.r.set_phase(ctx, 4);
            w.r.set_counter(ctx, 0x32);
        }),
        1 => w.walk_to_tile(ctx, |w, ctx| {
            w.r.set_phase(ctx, 4);
            w.r.set_counter(ctx, 0xa);
            let dest = w.tile(ctx);
            w.r.set_dest(ctx, dest);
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
    if groups::count_matching(ctx, r.load(), 2, 2) & 0xffff == 0 {
        r.set_phase(ctx, 5);
        return;
    }
    if m == 2 {
        groups::remove(ctx, r.load(), 2, 2);
        deliver(ctx, 2, 1, r.owner(ctx), r.dest(ctx));
        let counter = (w.reload(ctx) >> 1) as u8;
        r.set_counter(ctx, counter);
    } else {
        group_action(ctx, w.slot, 2, 2);
        r.set_counter(ctx, 0xa);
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
        r.set_order_target(ctx, 0xffff);
        if r.work_tile(ctx) != 0xffff {
            let fp = map::find_footprint(ctx, r.work_tile(ctx));
            if map::footprint_value(ctx, fp as u16) != 0 {
                r.set_phase(ctx, 0);
                return w.go(ctx, r.work_tile(ctx));
            }
        }
    } else if r.work_tile(ctx) != 0xffff {
        r.set_phase(ctx, 0);
        return w.go(ctx, r.work_tile(ctx));
    }
    w.stop(ctx);
    r.set_dest_mode(ctx, 0);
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
    w.r.set_rations(ctx, 0);
    w.r.set_work_tile(ctx, 0xffff);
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
            let order_target = r.dest(ctx);
            r.set_order_target(ctx, order_target);
            buildings::start_training(ctx, r.order_target(ctx));
            let c = buildings::centre_tile(ctx, r.order_target(ctx), w.edi);
            r.set_phase(ctx, 2);
            w.go(ctx, c.wrapping_sub(0xfe) as u16);
        }
        1 if w.seek_43(ctx, 1) => {}
        _ => {
            w.stop(ctx);
            w.go(ctx, r.next_tile(ctx));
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
            let c = buildings::centre_tile(ctx, r.order_target(ctx), w.edi) & 0xffff;
            if tile as u32 == c.wrapping_sub(0xfe) {
                r.set_phase(ctx, 3);
                r.set_facing_want(ctx, 9);
                let value = (w.reload(ctx) >> 1) as u8;
                r.set_counter(ctx, value);
            } else {
                let c = buildings::centre_tile(ctx, r.order_target(ctx), w.edi);
                w.go(ctx, c.wrapping_sub(0xfe) as u16);
            }
        }
        1 => {
            let b = r.dest(ctx);
            if b != tile {
                if tile_free_reg(ctx, w.slot, b as u32, 1, 0) & 0xff != 0 {
                    return w.go(ctx, r.dest(ctx));
                }
                if w.dist_to_80(ctx) >= 0x10 {
                    return;
                }
                let dest = w.tile(ctx);
                r.set_dest(ctx, dest);
            }
            r.set_phase(ctx, 4);
            let counter = (w.reload(ctx) / 10) as u8;
            r.set_counter(ctx, counter);
        }
        _ => {}
    }
}

/// Type 0xd, state 3 (`0x44d64c`): turns until the facing +0x90 matches +0x91, then sets flag
/// 0x75 of building +0xc0; once the building is charged enters state 4.
fn kd_turn(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if r.facing_want(ctx) != r.facing(ctx) {
        return turn_step_16(ctx, w.slot);
    }
    buildings::set_flag_75(ctx, r.order_target(ctx), 1);
    if buildings::charged_at_0xf(ctx, r.order_target(ctx)) & 0xff == 0 {
        return;
    }
    r.set_phase(ctx, 4);
    let counter = (w.reload(ctx) >> 1) as u8;
    r.set_counter(ctx, counter);
}

/// Type 0xd, state 4 (`0x44d6ac`): unloads a piece (kind 2, value 1) each time the counter runs
/// out: into building +0x80 (mode 2, resource 1) or onto the tile (mode 1, group action 2).
/// Empty: mode 2 releases the building (flag 0x75 cleared, training stopped, +0xc0 forgotten),
/// then back to work tile +0xb2 or stop.
fn kd_unload(w: &W, ctx: &mut Ctx) {
    let r = w.r;
    if groups::count_matching(ctx, r.load(), 2, 1) & 0xffff != 0 {
        if !w.tick_down(ctx) {
            return;
        }
        match w.mode(ctx) {
            2 => {
                groups::remove(ctx, r.load(), 2, 1);
                deliver(ctx, 1, 1, r.owner(ctx), r.dest(ctx));
                let counter = (w.reload(ctx) >> 1) as u8;
                r.set_counter(ctx, counter);
            }
            1 => group_action(ctx, w.slot, 2, 1),
            _ => {}
        }
        return;
    }
    if w.mode(ctx) == 2 {
        buildings::set_flag_75(ctx, r.order_target(ctx), 0);
        buildings::stop_training(ctx, r.order_target(ctx));
        r.set_order_target(ctx, 0xffff);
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
            let c = buildings::centre_tile(ctx, r.dest(ctx), w.edi);
            send_to(ctx, w.slot, c as u16);
        }
        1 => send_to(ctx, w.slot, r.dest(ctx)),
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
        if w.room(ctx)
            && clan_tables::entry_field(ctx, r.owner(ctx), 7, r.kind(ctx), r.load().address(ctx)) & 0xffff != 0
        {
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
            let order_target = r.dest(ctx);
            r.set_order_target(ctx, order_target);
            let b = r.order_target(ctx);
            if b == 0xffff {
                return w.stop(ctx);
            }
            let c = occupied_centre(ctx, b);
            r.set_phase(ctx, 2);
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
            w.r.set_phase(ctx, 3);
            let value = (w.reload(ctx) / 5) as u8;
            w.r.set_counter(ctx, value);
        }),
        1 => w.walk_to_tile(ctx, |w, ctx| {
            let dest = w.tile(ctx);
            w.r.set_dest(ctx, dest);
            w.r.set_phase(ctx, 3);
            let counter = (w.reload(ctx) / 10) as u8;
            w.r.set_counter(ctx, counter);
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
    if groups::count_matching(ctx, r.load(), 2, 1) & 0xffff == 0 {
        return w.back_to_b2_or_stop(ctx);
    }
    match w.mode(ctx) {
        2 => {
            deliver(ctx, 1, 1, r.owner(ctx), r.dest(ctx));
            groups::remove(ctx, r.load(), 2, 1);
            r.set_counter(ctx, 0x32);
        }
        1 => {
            group_action(ctx, w.slot, 2, 1);
            let counter = (w.reload(ctx) / 10) as u8;
            r.set_counter(ctx, counter);
        }
        _ => {}
    }
}
