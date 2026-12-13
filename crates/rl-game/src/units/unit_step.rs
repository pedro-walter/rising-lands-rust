//! The per-unit step (giant `0x45442c`, P3-G05), run once a tick for every unit slot in use by
//! [`super::census::recount`]. A common part keeps the unit's sound, timers and counters going
//! (alive units only: states other than 0 and 4), then a jump table on the state byte (+2) runs
//! the state's handler; most of them only pick the next step function, a few are inline: the
//! walk's arrival (state 0x13), the marker pick-up (0x10), the theft (0x17, the manual's
//! "Ladrao", `docs/re/THIEF.md`) and the removal of dead units (4).
//!
//! The original keeps ECX and EBP as leftovers across the common part; they reach
//! [`attack_step`] (ECX) and the saved registers that [`occupy`] and [`vacate`] leave on the
//! stack, so the port tracks them ([`Left`]).

use super::attack_step::attack_step;
use super::building_walk::{builder_step, building_target_step, enter_tile_step, follow_step, tend_step};
use super::carrier::{carrier_step, supply_step};
use super::events::{drift_mood, group_action};
use super::footprint::{occupy, vacate};
use super::lifecycle::{flee_to_storage, remove_from_map};
use super::occupants::take_out;
use super::ops::{deselect_if_selected, init_frame, set_tile_7e_and_deselect, view_loudness};
use super::orders::{send_to, start_attack};
use super::resume::resume_order;
use super::state::{turn_step_16, turn_step_32};
use super::targets::nearest_target;
use super::walk::{active, enter_building_step, kill, order_step, rec, set_state_and_deselect, tick_timer};
use super::work;
use crate::ai::planner::unit_event;
use crate::buildings::area::{occupied_centre, touches_footprint};
use crate::buildings::deposit::deliver;
use crate::economy::stock::{available_into, can_afford_reg};
use crate::economy::storage::spend;
use crate::layout::TICK_COUNTER;
use crate::layout::players::STEAL_COUNTER;
use crate::layout::ranking::CLAN_RECORDS;
use crate::layout::units::{LIST_OWNER, UNITS_PTR, UnitStats};
use crate::map::footprint::aux_down;
use crate::map::scan::{clear_disc, find_free_tile, watch_disc};
use crate::map::tiles::{
    add_marker, plane_low5_clear, tile_class_is_42_to_44, tile_marker_count_down, tile_marker_index_reg,
};
use crate::misc::bits::{get_bit, set_bit};
use crate::port::{Ctx, Mem, port};
use crate::{buildings, clan_tables, diplomacy, lists, messages, minimap, players, research, rng, sections, sound};

/// The unit being stepped: its slot, its record and the caller's EAX (kept in EDI by the
/// original, and saved on the stack by [`occupy`] and [`vacate`]).
struct S {
    slot: u16,
    r: u32,
    edi: u32,
}

/// ECX and EBP as the original leaves them.
#[derive(Clone, Copy)]
struct Left {
    ecx: u32,
    ebp: u32,
}

impl S {
    fn clan(&self, ctx: &Ctx) -> u8 {
        ctx.rd8(self.r)
    }

    fn kind(&self, ctx: &Ctx) -> u8 {
        ctx.rd8(self.r + 1)
    }

    fn tile(&self, ctx: &Ctx) -> u16 {
        ctx.rd16(self.r + 8)
    }

    fn active(&self, ctx: &Ctx) -> bool {
        active(ctx, self.r)
    }

    /// Back to the tile in +0x7e (`0x454cbd`).
    fn resend(&self, ctx: &mut Ctx) {
        send_to(ctx, self.slot, ctx.rd16(self.r + 0x7e));
    }

    /// Drops the building target +0xc0 and walks back (`0x454d97`).
    fn drop_c0(&self, ctx: &mut Ctx) {
        self.resend(ctx);
        ctx.wr16(self.r + 0xc0, 0xffff);
    }

    /// Drops the unit target +0xb8 and walks back (`0x455492`, `0x4567b3`).
    fn drop_b8(&self, ctx: &mut Ctx) {
        self.resend(ctx);
        ctx.wr16(self.r + 0xb8, 0xffff);
    }

    /// The target is lost: a clan the AI controls hears event 0x4a, others drop it
    /// ([`S::drop_b8`]).
    fn lose_target(&self, ctx: &mut Ctx) {
        if players::controller(ctx, self.clan(ctx)) == 2 {
            unit_event(ctx, self.slot, 0x4a, 0);
        } else {
            self.drop_b8(ctx);
        }
    }

    /// Building `id` is in state 3 or not the unit's clan's.
    fn foreign_or_3(&self, ctx: &mut Ctx, id: u16) -> bool {
        buildings::is_state_3(ctx, id) != 0 || buildings::owner(ctx, id).0 as u8 != self.clan(ctx)
    }

    /// Mode 2 (+0x82) with building +0x80 in state 3 or not the clan's.
    fn mode2_foreign(&self, ctx: &mut Ctx) -> bool {
        ctx.rd8(self.r + 0x82) == 2 && self.foreign_or_3(ctx, ctx.rd16(self.r + 0x80))
    }

    /// Unit `t` (not 0xffff) is alive (state other than 0 and 4).
    fn unit_active(&self, ctx: &Ctx, t: u16) -> bool {
        active(ctx, rec(ctx, t))
    }

    /// The "arrived" sound: for a tile the list owner sees, clears +0xf9 and, with no sound
    /// playing (+0x104 is -1), starts `(type << 16) | extra` in bank 0x50 at the unit's loudness.
    fn arrival_sound(&self, ctx: &mut Ctx, extra: u32) {
        let r = self.r;
        if plane_low5_clear(ctx, self.tile(ctx) as u32, LIST_OWNER.get(ctx)) & 0xff == 0 {
            return;
        }
        let v = view_loudness(ctx, self.slot);
        ctx.wr8(r + 0xf9, 0);
        if ctx.rd32(r + 0x104) == 0xffff_ffff {
            let key = (self.kind(ctx) as u32) << 16 | extra;
            sound::start_in_bank(ctx, 0x50, key, r + 0x104, 0, v);
        }
    }

    /// Enters its building: unless already in (+0x72), puts the unit back on the map at its
    /// tile (for type 7 with `aux` first the footprint marker of +0xb2 down) with [`occupy`]
    /// (`ebx`, `ecx`, `ebp` are what the original leaves in them for its saved registers), sets
    /// +0x72, and for a clan other than 0xc8 and 4 clears the fog (radius +0xbb + 2 + +0xf5) and
    /// watches the tiles (radius +0xbb + +0xf5), then paints its mini-map cell (mode 4). Then
    /// drops +0xc0 when `clear_c0` (`0x454ea6`), walks to +0x7e and clears the mode (+0x82) and
    /// +0x80 (`0x4550a9`).
    fn enter(&self, ctx: &mut Ctx, aux: bool, clear_c0: bool, (ebx, ecx, ebp): (u32, u32, u32)) {
        let r = self.r;
        if ctx.rd8(r + 0x72) == 0 {
            if aux && self.kind(ctx) == 7 {
                aux_down(ctx, ctx.rd16(r + 0xb2));
            }
            occupy(ctx, self.slot as u32, self.tile(ctx) as u32, ebx, ecx, r, self.edi, ebp);
            ctx.wr8(r + 0x72, 1);
            let tile = self.tile(ctx);
            let owner = self.clan(ctx);
            if owner != 0xc8 && owner != 4 {
                let radius = ctx.rd8(r + 0xbb) as u32 + 2 + ctx.rd8(r + 0xf5) as u32;
                clear_disc(ctx, tile, radius & 0xffff, owner);
                let radius = ctx.rd8(r + 0xbb) as u32 + ctx.rd8(r + 0xf5) as u32;
                watch_disc(ctx, tile, radius & 0xffff, self.clan(ctx));
            }
            minimap::paint_tile(ctx, self.clan(ctx), 4, tile);
        }
        if clear_c0 {
            ctx.wr16(r + 0xc0, 0xffff);
        }
        self.resend(ctx);
        ctx.wr8(r + 0x82, 0);
        ctx.wr16(r + 0x80, 0xffff);
    }
}

/// Guest `0x45442c`: one tick of unit `eax & 0xffff` (see the module notes). `ecx` and `ebp` are
/// only leftovers (they reach [`attack_step`] and the stack residue of [`occupy`] and
/// [`vacate`]).
#[port(
    0x45442c,
    frame = 0x7c,
    abi = "eax=eax:u32, ecx=ecx:u32, ebp=ebp:u32",
    check = 0x4ab0_a2b6,
    clobbers = "eax, eflags"
)]
pub fn step(ctx: &mut Ctx, eax: u32, ecx: u32, ebp: u32) {
    // Six saved registers and 0x64 bytes of locals.
    ctx.with_stack(0x7c, |ctx, base| {
        let slot = eax as u16;
        let s = S { slot, r: rec(ctx, slot), edi: eax };
        let mut left = Left { ecx, ebp };
        if !common(ctx, &s, &mut left) {
            return;
        }
        dispatch(ctx, &s, base, left);
    });
}

/// Record offset of the slot (`slot * 0x114`).
fn offset(s: &S) -> u32 {
    s.slot as u32 * 0x114
}

/// The part every tick runs before the state handler; false when the unit is done for the tick.
fn common(ctx: &mut Ctx, s: &S, left: &mut Left) -> bool {
    let r = s.r;
    let state = ctx.rd8(r + 2);
    // The clan and type locals are only set for a state other than 0 (the alive test below
    // fails before they are read otherwise).
    let (clan, kind) = if state != 0 {
        let (clan, kind) = (ctx.rd8(r), ctx.rd8(r + 1));
        if ctx.rd32(r + 0x104) != 0xffff_ffff {
            let v = view_loudness(ctx, s.slot);
            sound::set_channel_volume_jump(ctx, r + 0x104, v);
        } else {
            ctx.wr8(r + 0xf9, 0);
        }
        (clan, kind)
    } else {
        (0, 0)
    };
    if !s.active(ctx) {
        return true;
    }
    // Type 0x10 counts its frame: every +0xa7 ticks, +0xa4 steps modulo +0xa5.
    if s.kind(ctx) == 0x10 {
        let t = ctx.rd8(r + 0xa9).wrapping_add(1);
        ctx.wr8(r + 0xa9, t);
        if t == ctx.rd8(r + 0xa7) {
            let n = ctx.rd8(r + 0xa5) as u32;
            left.ecx = n;
            let f = (ctx.rd8(r + 0xa4) as u32 + 1) % n;
            ctx.wr8(r + 0xa9, 0);
            ctx.wr8(r + 0xa4, f as u8);
        }
    }
    // +0x102 counts up to RECHARGE minus field 3 of the clan's entry for the type.
    left.ecx = r;
    let k = ctx.rd8(r + 1);
    let reload = UnitStats::at(k as u32).reload(ctx) as i32;
    let field = clan_tables::entry_field(ctx, ctx.rd8(r), 3, k, r) & 0xffff;
    let lim = reload.wrapping_sub(field as i32);
    left.ebp = lim as u32;
    let c = ctx.rd16(r + 0x102);
    if (c as i32) < lim {
        ctx.wr16(r + 0x102, c.wrapping_add(1));
    }
    // Types 0xb-0xf stop their sound once they stand on their target tile.
    if (0xb..=0xf).contains(&kind)
        && ctx.rd32(r + 0x104) != 0xffff_ffff
        && ctx.rd16(r + 0x7e) == ctx.rd16(r + 8)
        && ctx.rd8(r + 0xf9) != 0
    {
        sound::release_channel_at_jump(ctx, r + 0x104);
    }
    // Type 0x10 with no sound starts its own (key | 0x800) where the list owner sees it.
    if kind == 0x10 && ctx.rd32(r + 0x104) == 0xffff_ffff {
        left.ecx = s.slot as u32;
        if plane_low5_clear(ctx, s.tile(ctx) as u32, LIST_OWNER.get(ctx)) & 0xff != 0 {
            let v = view_loudness(ctx, s.slot);
            let cur = ctx.rd32(r + 0x104);
            left.ebp = cur;
            ctx.wr8(r + 0xf9, 1);
            if cur == 0xffff_ffff {
                let key = (s.kind(ctx) as u32) << 16 | 0x800;
                left.ecx = sound::start_in_bank(ctx, 0x50, key, r + 0x104, 1, v);
            }
        }
        ctx.wr8(r + 0xf9, 1);
    }
    look_for_targets(ctx, s, clan, kind, left);
    // A timed unit (flag 2 of +0xdc) loses one of +0x9a every section-2 period; at 0 it dies.
    if get_bit(ctx, ctx.rd8(r + 0xdc), 2) != 0 {
        let d = sections::duration(ctx, 2) as u32;
        left.ecx = d;
        // A plain `%`: a zero duration is a divide error in the original too.
        #[allow(clippy::manual_is_multiple_of)]
        let due = TICK_COUNTER.get(ctx) % d == 0;
        if due {
            let w = ctx.rd16(r + 0x9a);
            left.ecx = (w as u32).wrapping_sub(1);
            let w = w.wrapping_sub(1);
            ctx.wr16(r + 0x9a, w);
            if w == 0 {
                kill(ctx, s.slot);
                return false;
            }
        }
    }
    // Walking types (0-0xa, 0x19) run their timer and flee to storage when idle in the open.
    if matches!(s.kind(ctx), 0..=0xa | 0x19) {
        left.ecx = offset(s);
        if get_bit(ctx, ctx.rd8(r + 0xdc), 2) == 0 {
            tick_timer(ctx, s.slot);
            left.ecx = r;
            if !s.active(ctx) {
                return false;
            }
            if ctx.rd16(r + 4) != 4 && s.active(ctx) {
                left.ecx = s.slot as u32;
                if ctx.rd8(r + 0x72) != 0
                    && ctx.rd16(r + 4) == 0
                    && ctx.rd32(r + 0x83) >> 24 == 0
                    && ctx.rd32(r + 0x84) >> 24 == 0
                {
                    if players::controller(ctx, ctx.rd8(r)) == 2 {
                        unit_event(ctx, s.slot, 0x4b, 0);
                    } else {
                        flee_to_storage(ctx, s.slot);
                    }
                }
            }
        }
    }
    type_11_leaves(ctx, s, left);
    // On the map: the unit marks its tiles again.
    if ctx.rd8(r + 0x72) != 0 && ctx.rd8(r + 2) != 4 {
        occupy(ctx, s.slot as u32, s.tile(ctx) as u32, s.slot as u32, left.ecx, r, s.edi, left.ebp);
    }
    // Two countdowns: +0xe4 while flag 1 of +0xdc is set (ends the tick), else +0xec while flag
    // 3 is set; each clears its flag when its low word reaches 0.
    if get_bit(ctx, ctx.rd8(r + 0xdc), 1) != 0 {
        let v = ctx.rd32(r + 0xe4).wrapping_sub(1);
        ctx.wr32(r + 0xe4, v);
        if ctx.rd16(r + 0xe4) == 0 {
            set_bit(ctx, r + 0xdc, 1, 0);
        }
        return false;
    }
    if get_bit(ctx, ctx.rd8(r + 0xdc), 3) != 0 {
        let v = ctx.rd32(r + 0xec).wrapping_sub(1);
        left.ebp = v;
        ctx.wr32(r + 0xec, v);
        if ctx.rd16(r + 0xec) == 0 {
            set_bit(ctx, r + 0xdc, 3, 0);
        }
    }
    if matches!(s.kind(ctx), 0xc | 0xf) {
        turn_step_32(ctx, s.slot);
    }
    true
}

/// Every 32 ticks (by slot) a unit of a clan other than 0xc8, of a fighting type, not in state
/// 0xe, 1 or 0x13, looks for the nearest target ([`nearest_target`]; types 0xe and 0x10 only
/// with +0xda set): an AI clan hears event 0x49, an idle unit (state 7) attacks it.
fn look_for_targets(ctx: &mut Ctx, s: &S, clan: u8, kind: u8, left: &mut Left) {
    let r = s.r;
    if ctx.rd8(r + 2) == 0xe {
        return;
    }
    if (s.slot as u32).wrapping_add(TICK_COUNTER.get(ctx)) & 0x1f != 0 || clan == 0xc8 {
        return;
    }
    if !matches!(s.kind(ctx), 0..=3 | 8 | 0xb | 0xc | 0xf | 0x10 | 0x12..=0x19) {
        return;
    }
    let ctrl = players::controller(ctx, clan);
    if matches!(ctx.rd8(r + 2), 1 | 0x13) {
        return;
    }
    left.ecx = (left.ecx & !0xff) | kind as u32;
    if matches!(kind, 0xe | 0x10) && ctx.rd8(r + 0xda) == 0 {
        return;
    }
    left.ecx = s.slot as u32;
    let t = nearest_target(ctx, s.slot) as u16;
    if t == 0xffff {
        return;
    }
    if ctrl == 2 {
        unit_event(ctx, s.slot, 0x49, t);
    } else if ctx.rd8(r + 2) == 7 {
        start_attack(ctx, s.slot, 1, t);
    }
}

/// Type 0x11 of a clan whose record word +0 is 0 heads for the record's tile (+6): state 0x1e;
/// once there (or with +0x7c below 0x100) it leaves the map, state 0, and the record's +4 is
/// cleared to 0xffff.
fn type_11_leaves(ctx: &mut Ctx, s: &S, left: &mut Left) {
    let r = s.r;
    if ctx.rd8(r + 1) != 0x11 {
        return;
    }
    let clan = ctx.rd8(r) as u32;
    let rec_at = CLAN_RECORDS + clan * 8;
    if ctx.rd16(rec_at) != 0 {
        return;
    }
    left.ecx = (left.ecx & !0xff) | 0x1e;
    if s.active(ctx) {
        ctx.wr8(r + 2, 0x1e);
        deselect_if_selected(ctx, s.slot);
    }
    left.ecx = s.slot as u32;
    send_to(ctx, s.slot, ctx.rd16(rec_at + 6));
    let at = ctx.rd16(r + 0x7c);
    if at != ctx.rd16(rec_at + 6) && at >> 8 != 0 {
        return;
    }
    remove_from_map(ctx, s.slot);
    left.ecx &= !0xff;
    if s.active(ctx) {
        ctx.wr8(r + 2, 0);
        if s.slot == crate::layout::units::SELECTED_UNIT.get(ctx) {
            left.ecx = 0;
        }
        deselect_if_selected(ctx, s.slot);
    }
    ctx.wr16(rec_at + 4, 0xffff);
}

fn dispatch(ctx: &mut Ctx, s: &S, base: u32, left: Left) {
    let r = s.r;
    match ctx.rd8(r + 2) {
        1 | 0x18 => fight(ctx, s, left),
        2 => {
            if ctx.rd16(r + 0x7e) != s.tile(ctx) {
                return order_step(ctx, s.slot);
            }
            if ctx.rd8(r + 0x91) != ctx.rd8(r + 0x90) {
                return turn_step_16(ctx, s.slot);
            }
            if init_frame(ctx, s.slot) & 0xff == 0 {
                let f = (ctx.rd8(r + 0xa4) as u32 + 1) % ctx.rd8(r + 0xa5) as u32;
                ctx.wr8(r + 0xa4, f as u8);
            } else {
                set_state_and_deselect(ctx, s.slot, r, 7);
            }
        }
        3 => {
            if ctx.rd8(r + 0x90) != ctx.rd8(r + 0x91) {
                turn_step_16(ctx, s.slot);
            } else {
                set_state_and_deselect(ctx, s.slot, r, 7);
            }
        }
        4 => dead(ctx, s, left),
        5 => {
            if s.mode2_foreign(ctx) {
                s.enter(ctx, true, false, (UNITS_PTR.get(ctx), s.slot as u32, offset(s)));
            } else {
                work::step(ctx, s.slot as u32);
            }
        }
        6 => set_state_and_deselect(ctx, s.slot, r, 7),
        7 => idle(ctx, s),
        0xb => {
            if ctx.rd8(r + 0x89) != 0 && buildings::is_state_3(ctx, ctx.rd16(r + 0xc0)) != 0 {
                s.resend(ctx);
            } else {
                builder_step(ctx, s.slot);
            }
        }
        0xd => to_building(ctx, s),
        0xf => {
            if s.kind(ctx) == 6 && !s.unit_active(ctx, ctx.rd16(r + 0xc0)) {
                return s.drop_c0(ctx);
            }
            if s.kind(ctx) == 7 && buildings::is_state_3(ctx, ctx.rd16(r + 0xc0)) != 0 {
                return s.drop_c0(ctx);
            }
            tend_step(ctx, s.slot);
        }
        0x10 | 0x11 => pick(ctx, s),
        0x12 => {
            if s.mode2_foreign(ctx) {
                s.enter(ctx, false, false, (r, offset(s), s.slot as u32));
            } else {
                carrier_step(ctx, s.slot);
            }
        }
        0x13 => order(ctx, s),
        0x14 => {
            let b = ctx.rd16(r + 0xc0);
            if s.foreign_or_3(ctx, b) || s.mode2_foreign(ctx) {
                s.enter(ctx, false, true, (r, s.slot as u32, offset(s)));
            } else {
                supply_step(ctx, s.slot);
            }
        }
        0x15 => {
            let b = ctx.rd16(r + 0xc0);
            if b == 0xffff {
                return;
            }
            if buildings::is_state_3(ctx, b) != 0 {
                s.resend(ctx);
            } else {
                enter_building_step(ctx, s.slot);
            }
        }
        0x16 => enter_tile_step(ctx, s.slot),
        0x17 => steal(ctx, s, base),
        _ => {}
    }
}

/// States 1 and 0x18 (`0x456886`): with a unit target (+0xb7 = 1) or a building target (3)
/// that is gone, the target is lost ([`S::lose_target`]); otherwise [`attack_step`].
fn fight(ctx: &mut Ctx, s: &S, left: Left) {
    let r = s.r;
    let lost = match ctx.rd8(r + 0xb7) {
        1 => !unit_target_alive(ctx, s),
        3 => {
            let t = ctx.rd16(r + 0xb8);
            t == 0xffff || buildings::is_state_3(ctx, t) != 0 || buildings::owner(ctx, t).0 as u8 == 0xc8
        }
        _ => false,
    };
    if lost {
        s.lose_target(ctx);
    } else {
        attack_step(ctx, s.slot, left.ecx);
    }
}

/// The unit target +0xb8 is set, alive, of a clan other than 0xc8 and on the map (+0x72).
fn unit_target_alive(ctx: &mut Ctx, s: &S) -> bool {
    let t = ctx.rd16(s.r + 0xb8);
    if t == 0xffff || !s.unit_active(ctx, t) {
        return false;
    }
    let u = rec(ctx, t);
    ctx.rd8(u) != 0xc8 && ctx.rd8(u + 0x72) != 0
}

/// State 4 (`0x456ae5`): a dead unit. Types 0xb-0x11 drop `COUTPIECE` markers of kind 0 on
/// their tile (unless timed, flag 2 of +0xdc), empty their list and leave at once. Others play
/// out their death frames first (+0xa4 up to +0xdb - 1, after taking themselves off the list and
/// their tiles at frame 0), and leave once +0xc2 reaches 0x14a. Leaving: the list emptied
/// ([`take_out`]), off the map, +0x9a and the state cleared.
fn dead(ctx: &mut Ctx, s: &S, left: Left) {
    let r = s.r;
    if s.kind(ctx).wrapping_sub(0xb) <= 6 {
        if get_bit(ctx, ctx.rd8(r + 0xdc), 2) == 0 {
            let k = UnitStats::at(ctx.rd8(r + 1) as u32);
            // The potato and rock costs are read and dropped.
            let _ = (k.cost_potato(ctx), k.cost_rock(ctx));
            let n = k.cost_piece(ctx);
            for _ in 0..n {
                add_marker(ctx, s.tile(ctx), 0);
            }
        }
        leave(ctx, s);
        return;
    }
    if ctx.rd8(r + 0xa4) == 0 {
        lists::leave(ctx, s.slot);
        let slot = s.slot as u32;
        vacate(ctx, slot, s.tile(ctx) as u32, slot, left.ecx, r, s.edi, left.ebp);
        let at = ctx.rd16(r + 0x7c);
        if s.tile(ctx) != at {
            let ecx = (left.ecx & !0xffff) | at as u32;
            vacate(ctx, slot, at as u32, slot, ecx, r, s.edi, left.ebp);
        }
    }
    let n = ctx.rd8(r + 0xdb) as i32;
    let f = ctx.rd8(r + 0xa4) as i32;
    if f != n - 1 {
        ctx.wr8(r + 0xa4, ((f + 1) % n) as u8);
    }
    let c = ctx.rd16(r + 0xc2).wrapping_add(1);
    ctx.wr16(r + 0xc2, c);
    if (c as i32) < 0x14a {
        return;
    }
    leave(ctx, s);
}

/// Leaves for good: off the list, the list emptied, off the map, +0x9a and the state cleared.
fn leave(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    lists::leave(ctx, s.slot);
    while ctx.rd16(r + 0xa) != 0 {
        take_out(ctx, s.slot, 0);
    }
    remove_from_map(ctx, s.edi as u16);
    ctx.wr16(r + 0x9a, 0);
    ctx.wr8(r + 2, 0);
}

/// State 7 (`0x456966`): type 0x11 drifts its mood; types 0-0xa and 0x12-0x19 once in 200
/// draws turn to a new random direction (+0x91 modulo 16, plus 1, into +0x90 and +0x91).
fn idle(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    match ctx.rd8(r + 1) {
        0x11 => drift_mood(ctx, s.slot),
        0..=0xa | 0x12..=0x19 => {
            if !rng::rand(ctx).is_multiple_of(0xc8) {
                return;
            }
            let d = (ctx.rd8(r + 0x91) as i32 % 0x10 + 1) as u8;
            ctx.wr8(r + 0x90, d);
            ctx.wr8(r + 0x91, d);
        }
        _ => {}
    }
}

/// State 0xd (`0x4558e4`): with a building target (+0xc0), [`building_target_step`] unless it
/// is in state 3 or not a building the type may use (then [`S::drop_c0`]): type 0xa uses a
/// building other than 0xc8's and its own type-0x10 ones; type 9 also 0xc8's; others only their
/// clan's. With a unit target (+0xb8), [`follow_step`] while it is alive and of the clan or 0xc8.
fn to_building(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    let b = ctx.rd16(r + 0xc0);
    if b != 0xffff {
        if buildings::is_state_3(ctx, b) != 0 {
            return s.drop_c0(ctx);
        }
        let ok = if s.kind(ctx) == 0xa {
            if buildings::owner(ctx, b).0 as u8 == 0xc8 {
                false
            } else {
                buildings::owner(ctx, b).0 as u8 != s.clan(ctx) || buildings::kind(ctx, b) & 0xff != 0x10
            }
        } else if buildings::owner(ctx, b).0 as u8 == s.clan(ctx) {
            true
        } else {
            buildings::owner(ctx, b).0 as u8 == 0xc8 && s.kind(ctx) == 9
        };
        if ok {
            building_target_step(ctx, s.slot as u32);
        } else {
            s.drop_c0(ctx);
        }
        return;
    }
    let t = ctx.rd16(r + 0xb8);
    if t == 0xffff {
        return;
    }
    if s.unit_active(ctx, t) {
        let owner = ctx.rd8(rec(ctx, t));
        if owner == s.clan(ctx) || owner == 0xc8 {
            return follow_step(ctx, s.slot);
        }
    }
    s.drop_b8(ctx);
}

/// States 0x10 and 0x11 (`0x455e32`), at the target tile only (else [`order_step`]). 0x10
/// picks up a marker: on a tile of class 0x42-0x44 with room in the load, a marker of index 2
/// (type 7), 1 (type 5) or 0 (type 6) is counted down and its count added to the load (kind 2
/// entry); otherwise the unit stops. 0x11 runs its group action and walks to +0x7c. Both then
/// clear +0xb2.
fn pick(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    if s.tile(ctx) != ctx.rd16(r + 0x7e) {
        return order_step(ctx, s.slot);
    }
    match ctx.rd8(r + 2) {
        0x10 => {
            let m = tile_marker_index_reg(ctx, s.tile(ctx)) as u8;
            if tile_class_is_42_to_44(ctx, s.tile(ctx)) & 0xff != 0
                && (ctx.rd16(r + 0x70) as i32 + 1) <= ctx.rd16(r + 0xc) as i32
                && ((s.kind(ctx) == 7 && m == 2) || (s.kind(ctx) == 5 && m == 1) || (s.kind(ctx) == 6 && m == 0))
            {
                let v = tile_marker_count_down(ctx, s.tile(ctx) as u32) as u8;
                let list = r + 0xa;
                ctx.wr16(list + 0x66, ctx.rd16(r + 0x70).wrapping_add(1));
                let n = ctx.rd16(list) as u32;
                ctx.wr8(list + 0x42 + n, 2);
                ctx.wr16(list + 6 + n * 2, v as u16);
                ctx.wr16(list, ctx.rd16(list).wrapping_add(1));
                return;
            }
            set_state_and_deselect(ctx, s.slot, r, 7);
        }
        0x11 => {
            group_action(ctx, s.slot, ctx.rd8(r + 0x82), ctx.rd16(r + 0x84));
            send_to(ctx, s.slot, ctx.rd16(r + 0x7c));
            ctx.wr8(r + 0x82, 0);
        }
        _ => return,
    }
    ctx.wr16(r + 0xb2, 0xffff);
}

/// State 0x13 (`0x4554db`), a walk under the order in +0xa0: some orders end here (their
/// target is gone, or the unit enters its building), the others fall through to [`walk`].
fn order(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    let regs_b = (r, s.slot as u32, offset(s));
    match ctx.rd16(r + 0xa0) {
        1 | 0x18 => match ctx.rd8(r + 0xb7) {
            1 => {
                if !unit_target_alive(ctx, s) {
                    s.lose_target(ctx);
                }
            }
            3 => {
                let t = ctx.rd16(r + 0xb8);
                if t == 0xffff || buildings::is_state_3(ctx, t) != 0 || buildings::owner(ctx, t).0 as u8 == 0xc8 {
                    s.lose_target(ctx);
                }
            }
            _ => {}
        },
        5 => {
            if s.mode2_foreign(ctx) {
                return s.enter(ctx, true, false, (UNITS_PTR.get(ctx), s.slot as u32, offset(s)));
            }
        }
        0xb | 0x15 => {
            let b = ctx.rd16(r + 0xc0);
            if b != 0xffff && buildings::is_state_3(ctx, b) != 0 {
                return s.resend(ctx);
            }
        }
        0xd => {
            let b = ctx.rd16(r + 0xc0);
            if b != 0xffff {
                if buildings::is_state_3(ctx, b) != 0 {
                    return s.drop_c0(ctx);
                }
                let drop = if s.kind(ctx) == 0xa {
                    buildings::owner(ctx, b).0 as u8 == 0xc8 || buildings::owner(ctx, b).0 as u8 == s.clan(ctx)
                } else if buildings::owner(ctx, b).0 as u8 == s.clan(ctx) {
                    false
                } else {
                    buildings::owner(ctx, b).0 as u8 != 0xc8 || s.kind(ctx) != 9
                };
                if drop {
                    return s.drop_c0(ctx);
                }
            } else {
                let t = ctx.rd16(r + 0xb8);
                if t != 0xffff {
                    if !s.unit_active(ctx, t) {
                        return s.drop_b8(ctx);
                    }
                    let owner = ctx.rd8(rec(ctx, t));
                    if owner != s.clan(ctx) && owner != 0xc8 {
                        return s.drop_b8(ctx);
                    }
                }
            }
        }
        0xf => {
            if s.kind(ctx) == 6 && !s.unit_active(ctx, ctx.rd16(r + 0xc0)) {
                return s.drop_c0(ctx);
            }
            if s.kind(ctx) == 7 && buildings::is_state_3(ctx, ctx.rd16(r + 0xc0)) != 0 {
                return s.drop_c0(ctx);
            }
        }
        0x12 => {
            if s.mode2_foreign(ctx) {
                return s.enter(ctx, false, false, regs_b);
            }
        }
        0x14 => {
            let b = ctx.rd16(r + 0xc0);
            if s.foreign_or_3(ctx, b) || s.mode2_foreign(ctx) {
                return s.enter(ctx, false, true, regs_b);
            }
        }
        0x17 => {
            let b = ctx.rd16(r + 0xc0);
            if buildings::is_state_3(ctx, b) != 0
                || buildings::owner(ctx, b).0 as u8 == 0xc8
                || buildings::owner(ctx, b).0 as u8 == s.clan(ctx)
            {
                return s.drop_c0(ctx);
            }
        }
        _ => {}
    }
    walk(ctx, s);
}

/// The walk of state 0x13 (`0x455554`). Until the unit is at its target (+0x7e, or touching
/// building +0xc2) with +0x86 and +0x87 clear, [`order_step`]. There: a marker tile (index 1)
/// is counted down, or at its own store (building type 3) it pays one food; either way +4 takes
/// +0x76, +0x74 is cleared, the arrival sound plays and the order resumes ([`resume_order`]).
/// Otherwise it looks for a free tile of class 0x43 within +0xbb of +0x7c and walks there
/// (state 0x13 again); with none, a unit of the list owner with +0x74 = 1 plays the "no room"
/// sound (key | 0xc00) and the order resumes.
fn walk(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    let c2 = ctx.rd16(r + 0xc2);
    let there = if c2 == 0xffff {
        s.tile(ctx) == ctx.rd16(r + 0x7e)
    } else {
        touches_footprint(ctx, c2, s.tile(ctx) as u32) & 0xff != 0
    };
    if !there || ctx.rd32(r + 0x83) >> 24 != 0 || ctx.rd32(r + 0x84) >> 24 != 0 {
        return order_step(ctx, s.slot);
    }
    let c2 = ctx.rd16(r + 0xc2);
    let done = if c2 == 0xffff && tile_marker_index_reg(ctx, ctx.rd16(r + 0x7e)) & 0xff == 1 {
        tile_marker_count_down(ctx, ctx.rd16(r + 0x7e) as u32);
        true
    } else if c2 != 0xffff
        && buildings::kind(ctx, c2) & 0xff == 3
        && buildings::owner(ctx, ctx.rd16(r + 0xc2)).0 as u8 == s.clan(ctx)
        && can_afford_reg(ctx, 1, 0, 0, s.clan(ctx)) & 0xff != 0
    {
        spend(ctx, 1, 1, s.clan(ctx));
        true
    } else {
        false
    };
    if done {
        ctx.wr16(r + 4, ctx.rd16(r + 0x76));
        ctx.wr16(r + 0x74, 0);
        s.arrival_sound(ctx, 0);
        return resume_order(ctx, s.slot);
    }
    let t = find_free_tile(ctx, ctx.rd16(r + 0x7c) as u32, ctx.rd8(r + 0xbb) as u32, 0x43, 0x43, s.slot);
    if t & 0xffff != 0xffff {
        ctx.wr8(r + 2, 0x13);
        set_tile_7e_and_deselect(ctx, s.slot, t as u16);
        s.arrival_sound(ctx, 0);
        return;
    }
    if s.clan(ctx) == LIST_OWNER.get(ctx) && ctx.rd16(r + 0x74) == 1 {
        s.arrival_sound(ctx, 0xc00);
    }
    resume_order(ctx, s.slot);
}

/// State 0x17 (`0x455fe2`), the theft (`docs/re/THIEF.md`): building +0xc0 must be a live
/// building of another clan than 0xc8 and the thief's (else [`S::drop_c0`]); the thief walks
/// until it touches its footprint, then rolls once against the clan's steal counter and leaves
/// the map either way. A technology theft with nothing to steal tells the player (fix F06).
fn steal(ctx: &mut Ctx, s: &S, base: u32) {
    let r = s.r;
    let b = ctx.rd16(r + 0xc0);
    if buildings::is_state_3(ctx, b) != 0
        || buildings::owner(ctx, b).0 as u8 == 0xc8
        || buildings::owner(ctx, b).0 as u8 == s.clan(ctx)
    {
        return s.drop_c0(ctx);
    }
    if touches_footprint(ctx, ctx.rd16(r + 0xc0), s.tile(ctx) as u32) & 0xff == 0 {
        if ctx.rd16(r + 0x7e) != s.tile(ctx) {
            return order_step(ctx, s.slot);
        }
        let t = occupied_centre(ctx, ctx.rd16(r + 0xc0));
        set_tile_7e_and_deselect(ctx, s.slot, t as u16);
        return order_step(ctx, s.slot);
    }
    let victim = buildings::owner(ctx, ctx.rd16(r + 0xc0)).0 as u8;
    let clan = s.clan(ctx);
    let counter = STEAL_COUNTER.get(ctx, clan as u32);
    if rng::rand(ctx) % 100 > counter as u32 {
        // Caught: the counter drops by 5 (not below 0).
        let c = STEAL_COUNTER.get(ctx, clan as u32);
        STEAL_COUNTER.set(ctx, clan as u32, c.saturating_sub(5));
        gone(ctx, s);
        if clan == LIST_OWNER.get(ctx) {
            messages::push(ctx, 0xa, 0x1f6);
        }
        return;
    }
    let mut stolen = false;
    if ctx.rd16(r + 0xc4) != 3 {
        // Half the victim's stock of one resource (+0xc4 modulo 3) goes to the thief's store.
        diplomacy::grudge(ctx, victim as u32, clan as u32, 3);
        available_into(ctx, base + 2, base + 4, base, base + 0x18, victim);
        let store = buildings::find_active(ctx, clan, 3);
        let k = (ctx.rd8(r + 0xc4) % 3) as u32;
        let half = ctx.rd16(base + k * 2) >> 1;
        spend(ctx, k as u8, half, victim);
        deliver(ctx, k as u8, ctx.rd16(base + k * 2) >> 1, clan, store as u16);
        stolen = true;
        if clan == LIST_OWNER.get(ctx) {
            messages::push(ctx, 0xa, 0x1f5);
        }
    } else {
        // A technology: the next item of the victim's research area, when the victim is ahead.
        diplomacy::grudge(ctx, victim as u32, clan as u32, 4);
        let area = research::area(ctx, victim);
        let mine = research::record_byte(ctx, clan, area as u16);
        let theirs = research::record_byte(ctx, victim, area as u16);
        if (mine as u16) < theirs as u16 {
            if clan == LIST_OWNER.get(ctx) {
                messages::push(ctx, 0xa, 0x1f5);
            }
            research::finish_item(ctx, clan);
            stolen = true;
        } else if clan == LIST_OWNER.get(ctx) {
            // Fix F06 (`docs/FIXES.md`): nothing to steal, and the player is told (message 503).
            messages::push(ctx, 0xa, 0x1f7);
        }
    }
    if stolen {
        let c = STEAL_COUNTER.get(ctx, clan as u32);
        STEAL_COUNTER.set(ctx, clan as u32, c >> 1);
    }
    gone(ctx, s);
}

/// The thief leaves: off the map, state 0 and deselected.
fn gone(ctx: &mut Ctx, s: &S) {
    remove_from_map(ctx, s.slot);
    if s.active(ctx) {
        ctx.wr8(s.r + 2, 0);
        deselect_if_selected(ctx, s.slot);
    }
}
