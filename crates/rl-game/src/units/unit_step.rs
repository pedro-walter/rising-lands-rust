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
use super::occupants::take_out_all;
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
use crate::layout::players::Thefts;
use crate::layout::ranking::CLAN_RECORDS;
use crate::layout::units::{LIST_OWNER, UNITS_PTR, Unit, UnitStats};
use crate::map::footprint::aux_down;
use crate::map::scan::{clear_disc, find_free_tile, watch_disc};
use crate::map::tiles::{
    add_marker, plane_low5_clear, tile_class_is_42_to_44, tile_marker_count_down, tile_marker_index_reg,
};
use crate::misc::bits::{get_bit, with_bit};
use crate::port::{Ctx, Mem, port};
use crate::{buildings, clan_tables, diplomacy, lists, messages, minimap, players, research, rng, sections, sound};

/// The unit being stepped: its slot, its record and the caller's EAX (kept in EDI by the
/// original, and saved on the stack by [`occupy`] and [`vacate`]).
struct S {
    slot: u16,
    r: Unit,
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
        self.r.owner(ctx)
    }

    fn kind(&self, ctx: &Ctx) -> u8 {
        self.r.kind(ctx)
    }

    fn tile(&self, ctx: &Ctx) -> u16 {
        self.r.tile(ctx)
    }

    fn active(&self, ctx: &Ctx) -> bool {
        active(ctx, self.r)
    }

    /// Back to the tile in +0x7e (`0x454cbd`).
    fn resend(&self, ctx: &mut Ctx) {
        send_to(ctx, self.slot, self.r.goal(ctx));
    }

    /// Drops the building target +0xc0 and walks back (`0x454d97`).
    fn drop_c0(&self, ctx: &mut Ctx) {
        self.resend(ctx);
        self.r.set_order_target(ctx, 0xffff);
    }

    /// Drops the unit target +0xb8 and walks back (`0x455492`, `0x4567b3`).
    fn drop_b8(&self, ctx: &mut Ctx) {
        self.resend(ctx);
        self.r.set_target(ctx, 0xffff);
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
        self.r.dest_mode(ctx) == 2 && self.foreign_or_3(ctx, self.r.dest(ctx))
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
        r.set_sound_flag(ctx, 0);
        if r.sound(ctx) == 0xffff_ffff {
            let key = (self.kind(ctx) as u32) << 16 | extra;
            sound::start_in_bank(ctx, 0x50, key, r.index_place(), 0, v);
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
        if r.on_map(ctx) == 0 {
            if aux && self.kind(ctx) == 7 {
                aux_down(ctx, r.work_tile(ctx));
            }
            occupy(ctx, self.slot as u32, self.tile(ctx) as u32, ebx, ecx, r.address(ctx), self.edi, ebp);
            r.set_on_map(ctx, 1);
            let tile = self.tile(ctx);
            let owner = self.clan(ctx);
            if owner != 0xc8 && owner != 4 {
                let radius = r.range(ctx) as u32 + 2 + r.sight_bonus(ctx) as u32;
                clear_disc(ctx, tile, radius & 0xffff, owner);
                let radius = r.range(ctx) as u32 + r.sight_bonus(ctx) as u32;
                watch_disc(ctx, tile, radius & 0xffff, self.clan(ctx));
            }
            minimap::paint_tile(ctx, self.clan(ctx), 4, tile);
        }
        if clear_c0 {
            r.set_order_target(ctx, 0xffff);
        }
        self.resend(ctx);
        r.set_dest_mode(ctx, 0);
        r.set_dest(ctx, 0xffff);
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
    let state = r.state(ctx);
    // The clan and type locals are only set for a state other than 0 (the alive test below
    // fails before they are read otherwise).
    let (clan, kind) = if state != 0 {
        let (clan, kind) = (r.owner(ctx), r.kind(ctx));
        if r.sound(ctx) != 0xffff_ffff {
            let v = view_loudness(ctx, s.slot);
            sound::set_channel_volume_jump(ctx, r.index_place(), v);
        } else {
            r.set_sound_flag(ctx, 0);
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
        let t = r.frame_ticks(ctx).wrapping_add(1);
        r.set_frame_ticks(ctx, t);
        if t == r.frame_delay(ctx) {
            let n = r.frames(ctx) as u32;
            left.ecx = n;
            let f = (r.frame(ctx) as u32 + 1) % n;
            r.set_frame_ticks(ctx, 0);
            r.set_frame(ctx, f as u8);
        }
    }
    // +0x102 counts up to RECHARGE minus field 3 of the clan's entry for the type.
    left.ecx = r.address(ctx);
    let k = r.kind(ctx);
    let reload = UnitStats::at(k as u32).reload(ctx) as i32;
    let field = clan_tables::entry_field(ctx, r.owner(ctx), 3, k, r.address(ctx)) & 0xffff;
    let lim = reload.wrapping_sub(field as i32);
    left.ebp = lim as u32;
    let c = r.reload_ticks(ctx);
    if (c as i32) < lim {
        r.set_reload_ticks(ctx, c.wrapping_add(1));
    }
    // Types 0xb-0xf stop their sound once they stand on their target tile.
    if (0xb..=0xf).contains(&kind)
        && r.sound(ctx) != 0xffff_ffff
        && r.goal(ctx) == r.tile(ctx)
        && r.sound_flag(ctx) != 0
    {
        sound::release_channel_at_jump(ctx, r.index_place());
    }
    // Type 0x10 with no sound starts its own (key | 0x800) where the list owner sees it.
    if kind == 0x10 && r.sound(ctx) == 0xffff_ffff {
        left.ecx = s.slot as u32;
        if plane_low5_clear(ctx, s.tile(ctx) as u32, LIST_OWNER.get(ctx)) & 0xff != 0 {
            let v = view_loudness(ctx, s.slot);
            let cur = r.sound(ctx);
            left.ebp = cur;
            r.set_sound_flag(ctx, 1);
            if cur == 0xffff_ffff {
                let key = (s.kind(ctx) as u32) << 16 | 0x800;
                left.ecx = sound::start_in_bank(ctx, 0x50, key, r.index_place(), 1, v);
            }
        }
        r.set_sound_flag(ctx, 1);
    }
    look_for_targets(ctx, s, clan, kind, left);
    // A timed unit (flag 2 of +0xdc) loses one of +0x9a every section-2 period; at 0 it dies.
    if get_bit(ctx, r.flags_dc(ctx), 2) != 0 {
        let d = sections::duration(ctx, 2) as u32;
        left.ecx = d;
        // A plain `%`: a zero duration is a divide error in the original too.
        #[allow(clippy::manual_is_multiple_of)]
        let due = TICK_COUNTER.get(ctx) % d == 0;
        if due {
            let w = r.health(ctx);
            left.ecx = (w as u32).wrapping_sub(1);
            let w = w.wrapping_sub(1);
            r.set_health(ctx, w);
            if w == 0 {
                kill(ctx, s.slot);
                return false;
            }
        }
    }
    // Walking types (0-0xa, 0x19) run their timer and flee to storage when idle in the open.
    if matches!(s.kind(ctx), 0..=0xa | 0x19) {
        left.ecx = offset(s);
        if get_bit(ctx, r.flags_dc(ctx), 2) == 0 {
            tick_timer(ctx, s.slot);
            left.ecx = r.address(ctx);
            if !s.active(ctx) {
                return false;
            }
            if r.rations(ctx) != 4 && s.active(ctx) {
                left.ecx = s.slot as u32;
                if r.on_map(ctx) != 0 && r.rations(ctx) == 0 && r.dword_83(ctx) >> 24 == 0 && r.dword_84(ctx) >> 24 == 0
                {
                    if players::controller(ctx, r.owner(ctx)) == 2 {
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
    if r.on_map(ctx) != 0 && r.state(ctx) != 4 {
        occupy(ctx, s.slot as u32, s.tile(ctx) as u32, s.slot as u32, left.ecx, r.address(ctx), s.edi, left.ebp);
    }
    // Two countdowns: +0xe4 while flag 1 of +0xdc is set (ends the tick), else +0xec while flag
    // 3 is set; each clears its flag when its low word reaches 0.
    if get_bit(ctx, r.flags_dc(ctx), 1) != 0 {
        let v = r.countdown_e4(ctx).wrapping_sub(1);
        r.set_countdown_e4(ctx, v);
        if r.countdown_e4_low(ctx) == 0 {
            let flags = with_bit(r.flags_dc(ctx), 1, 0);
            r.set_flags_dc(ctx, flags);
        }
        return false;
    }
    if get_bit(ctx, r.flags_dc(ctx), 3) != 0 {
        let v = r.countdown_ec(ctx).wrapping_sub(1);
        left.ebp = v;
        r.set_countdown_ec(ctx, v);
        if r.countdown_ec_low(ctx) == 0 {
            let flags = with_bit(r.flags_dc(ctx), 3, 0);
            r.set_flags_dc(ctx, flags);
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
    if r.state(ctx) == 0xe {
        return;
    }
    if (s.slot as u32).wrapping_add(TICK_COUNTER.get(ctx)) & 0x1f != 0 || clan == 0xc8 {
        return;
    }
    if !matches!(s.kind(ctx), 0..=3 | 8 | 0xb | 0xc | 0xf | 0x10 | 0x12..=0x19) {
        return;
    }
    let ctrl = players::controller(ctx, clan);
    if matches!(r.state(ctx), 1 | 0x13) {
        return;
    }
    left.ecx = (left.ecx & !0xff) | kind as u32;
    if matches!(kind, 0xe | 0x10) && r.byte_da(ctx) == 0 {
        return;
    }
    left.ecx = s.slot as u32;
    let t = nearest_target(ctx, s.slot) as u16;
    if t == 0xffff {
        return;
    }
    if ctrl == 2 {
        unit_event(ctx, s.slot, 0x49, t);
    } else if r.state(ctx) == 7 {
        start_attack(ctx, s.slot, 1, t);
    }
}

/// Type 0x11 of a clan whose record word +0 is 0 heads for the record's tile (+6): state 0x1e;
/// once there (or with +0x7c below 0x100) it leaves the map, state 0, and the record's +4 is
/// cleared to 0xffff.
fn type_11_leaves(ctx: &mut Ctx, s: &S, left: &mut Left) {
    let r = s.r;
    if r.kind(ctx) != 0x11 {
        return;
    }
    let clan = r.owner(ctx) as u32;
    let rec_at = CLAN_RECORDS + clan * 8;
    if ctx.rd16(rec_at) != 0 {
        return;
    }
    left.ecx = (left.ecx & !0xff) | 0x1e;
    if s.active(ctx) {
        r.set_state(ctx, 0x1e);
        deselect_if_selected(ctx, s.slot);
    }
    left.ecx = s.slot as u32;
    send_to(ctx, s.slot, ctx.rd16(rec_at + 6));
    let at = r.next_tile(ctx);
    if at != ctx.rd16(rec_at + 6) && at >> 8 != 0 {
        return;
    }
    remove_from_map(ctx, s.slot);
    left.ecx &= !0xff;
    if s.active(ctx) {
        r.set_state(ctx, 0);
        if s.slot == crate::layout::units::SELECTED_UNIT.get(ctx) {
            left.ecx = 0;
        }
        deselect_if_selected(ctx, s.slot);
    }
    ctx.wr16(rec_at + 4, 0xffff);
}

fn dispatch(ctx: &mut Ctx, s: &S, base: u32, left: Left) {
    let r = s.r;
    match r.state(ctx) {
        1 | 0x18 => fight(ctx, s, left),
        2 => {
            if r.goal(ctx) != s.tile(ctx) {
                return order_step(ctx, s.slot);
            }
            if r.facing(ctx) != r.facing_want(ctx) {
                return turn_step_16(ctx, s.slot);
            }
            if init_frame(ctx, s.slot) & 0xff == 0 {
                let f = (r.frame(ctx) as u32 + 1) % r.frames(ctx) as u32;
                r.set_frame(ctx, f as u8);
            } else {
                set_state_and_deselect(ctx, s.slot, r, 7);
            }
        }
        3 => {
            if r.facing_want(ctx) != r.facing(ctx) {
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
            if r.phase(ctx) != 0 && buildings::is_state_3(ctx, r.order_target(ctx)) != 0 {
                s.resend(ctx);
            } else {
                builder_step(ctx, s.slot);
            }
        }
        0xd => to_building(ctx, s),
        0xf => {
            if s.kind(ctx) == 6 && !s.unit_active(ctx, r.order_target(ctx)) {
                return s.drop_c0(ctx);
            }
            if s.kind(ctx) == 7 && buildings::is_state_3(ctx, r.order_target(ctx)) != 0 {
                return s.drop_c0(ctx);
            }
            tend_step(ctx, s.slot);
        }
        0x10 | 0x11 => pick(ctx, s),
        0x12 => {
            if s.mode2_foreign(ctx) {
                s.enter(ctx, false, false, (r.address(ctx), offset(s), s.slot as u32));
            } else {
                carrier_step(ctx, s.slot);
            }
        }
        0x13 => order(ctx, s),
        0x14 => {
            let b = r.order_target(ctx);
            if s.foreign_or_3(ctx, b) || s.mode2_foreign(ctx) {
                s.enter(ctx, false, true, (r.address(ctx), s.slot as u32, offset(s)));
            } else {
                supply_step(ctx, s.slot);
            }
        }
        0x15 => {
            let b = r.order_target(ctx);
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
    let lost = match r.target_mode(ctx) {
        1 => !unit_target_alive(ctx, s),
        3 => {
            let t = r.target(ctx);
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
    let t = s.r.target(ctx);
    if t == 0xffff || !s.unit_active(ctx, t) {
        return false;
    }
    let u = rec(ctx, t);
    u.owner(ctx) != 0xc8 && u.on_map(ctx) != 0
}

/// State 4 (`0x456ae5`): a dead unit. Types 0xb-0x11 drop `COUTPIECE` markers of kind 0 on
/// their tile (unless timed, flag 2 of +0xdc), empty their list and leave at once. Others play
/// out their death frames first (+0xa4 up to +0xdb - 1, after taking themselves off the list and
/// their tiles at frame 0), and leave once +0xc2 reaches 0x14a. Leaving: the list emptied
/// ([`take_out_all`]), off the map, +0x9a and the state cleared.
fn dead(ctx: &mut Ctx, s: &S, left: Left) {
    let r = s.r;
    if s.kind(ctx).wrapping_sub(0xb) <= 6 {
        if get_bit(ctx, r.flags_dc(ctx), 2) == 0 {
            let k = UnitStats::at(r.kind(ctx) as u32);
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
    if r.frame(ctx) == 0 {
        lists::leave(ctx, s.slot);
        let slot = s.slot as u32;
        vacate(ctx, slot, s.tile(ctx) as u32, slot, left.ecx, r.address(ctx), s.edi, left.ebp);
        let at = r.next_tile(ctx);
        if s.tile(ctx) != at {
            let ecx = (left.ecx & !0xffff) | at as u32;
            vacate(ctx, slot, at as u32, slot, ecx, r.address(ctx), s.edi, left.ebp);
        }
    }
    let n = r.death_frames(ctx) as i32;
    let f = r.frame(ctx) as i32;
    if f != n - 1 {
        r.set_frame(ctx, ((f + 1) % n) as u8);
    }
    let c = r.word_c2(ctx).wrapping_add(1);
    r.set_word_c2(ctx, c);
    if (c as i32) < 0x14a {
        return;
    }
    leave(ctx, s);
}

/// Leaves for good: off the list, the list emptied, off the map, +0x9a and the state cleared.
fn leave(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    lists::leave(ctx, s.slot);
    take_out_all(ctx, s.slot);
    remove_from_map(ctx, s.edi as u16);
    r.set_health(ctx, 0);
    r.set_state(ctx, 0);
}

/// State 7 (`0x456966`): type 0x11 drifts its mood; types 0-0xa and 0x12-0x19 once in 200
/// draws turn to a new random direction (+0x91 modulo 16, plus 1, into +0x90 and +0x91).
fn idle(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    match r.kind(ctx) {
        0x11 => drift_mood(ctx, s.slot),
        0..=0xa | 0x12..=0x19 => {
            if !rng::rand(ctx).is_multiple_of(0xc8) {
                return;
            }
            let d = (r.facing(ctx) as i32 % 0x10 + 1) as u8;
            r.set_facing_want(ctx, d);
            r.set_facing(ctx, d);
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
    let b = r.order_target(ctx);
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
    let t = r.target(ctx);
    if t == 0xffff {
        return;
    }
    if s.unit_active(ctx, t) {
        let owner = rec(ctx, t).owner(ctx);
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
    if s.tile(ctx) != r.goal(ctx) {
        return order_step(ctx, s.slot);
    }
    match r.state(ctx) {
        0x10 => {
            let m = tile_marker_index_reg(ctx, s.tile(ctx)) as u8;
            if tile_class_is_42_to_44(ctx, s.tile(ctx)) & 0xff != 0
                && (r.load_count(ctx) as i32 + 1) <= r.list_slots(ctx) as i32
                && ((s.kind(ctx) == 7 && m == 2) || (s.kind(ctx) == 5 && m == 1) || (s.kind(ctx) == 6 && m == 0))
            {
                let v = tile_marker_count_down(ctx, s.tile(ctx) as u32) as u8;
                let list = r.load();
                let count = r.load_count(ctx).wrapping_add(1);
                list.set_count(ctx, count);
                let n = list.len(ctx) as u32;
                list.set_kinds(ctx, n, 2);
                list.set_values(ctx, n, v as u16);
                let len = list.len(ctx).wrapping_add(1);
                list.set_len(ctx, len);
                return;
            }
            set_state_and_deselect(ctx, s.slot, r, 7);
        }
        0x11 => {
            group_action(ctx, s.slot, r.dest_mode(ctx), r.action_arg(ctx));
            send_to(ctx, s.slot, r.next_tile(ctx));
            r.set_dest_mode(ctx, 0);
        }
        _ => return,
    }
    r.set_work_tile(ctx, 0xffff);
}

/// State 0x13 (`0x4554db`), a walk under the order in +0xa0: some orders end here (their
/// target is gone, or the unit enters its building), the others fall through to [`walk`].
fn order(ctx: &mut Ctx, s: &S) {
    let r = s.r;
    let regs_b = (r.address(ctx), s.slot as u32, offset(s));
    match r.order(ctx) {
        1 | 0x18 => match r.target_mode(ctx) {
            1 => {
                if !unit_target_alive(ctx, s) {
                    s.lose_target(ctx);
                }
            }
            3 => {
                let t = r.target(ctx);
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
            let b = r.order_target(ctx);
            if b != 0xffff && buildings::is_state_3(ctx, b) != 0 {
                return s.resend(ctx);
            }
        }
        0xd => {
            let b = r.order_target(ctx);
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
                let t = r.target(ctx);
                if t != 0xffff {
                    if !s.unit_active(ctx, t) {
                        return s.drop_b8(ctx);
                    }
                    let owner = rec(ctx, t).owner(ctx);
                    if owner != s.clan(ctx) && owner != 0xc8 {
                        return s.drop_b8(ctx);
                    }
                }
            }
        }
        0xf => {
            if s.kind(ctx) == 6 && !s.unit_active(ctx, r.order_target(ctx)) {
                return s.drop_c0(ctx);
            }
            if s.kind(ctx) == 7 && buildings::is_state_3(ctx, r.order_target(ctx)) != 0 {
                return s.drop_c0(ctx);
            }
        }
        0x12 => {
            if s.mode2_foreign(ctx) {
                return s.enter(ctx, false, false, regs_b);
            }
        }
        0x14 => {
            let b = r.order_target(ctx);
            if s.foreign_or_3(ctx, b) || s.mode2_foreign(ctx) {
                return s.enter(ctx, false, true, regs_b);
            }
        }
        0x17 => {
            let b = r.order_target(ctx);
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
    let c2 = r.word_c2(ctx);
    let there = if c2 == 0xffff {
        s.tile(ctx) == r.goal(ctx)
    } else {
        touches_footprint(ctx, c2, s.tile(ctx) as u32) & 0xff != 0
    };
    if !there || r.dword_83(ctx) >> 24 != 0 || r.dword_84(ctx) >> 24 != 0 {
        return order_step(ctx, s.slot);
    }
    let c2 = r.word_c2(ctx);
    let done = if c2 == 0xffff && tile_marker_index_reg(ctx, r.goal(ctx)) & 0xff == 1 {
        tile_marker_count_down(ctx, r.goal(ctx) as u32);
        true
    } else if c2 != 0xffff
        && buildings::kind(ctx, c2) & 0xff == 3
        && buildings::owner(ctx, r.word_c2(ctx)).0 as u8 == s.clan(ctx)
        && can_afford_reg(ctx, 1, 0, 0, s.clan(ctx)) & 0xff != 0
    {
        spend(ctx, 1, 1, s.clan(ctx));
        true
    } else {
        false
    };
    if done {
        let rations = r.full_rations(ctx);
        r.set_rations(ctx, rations);
        r.set_hunger(ctx, 0);
        s.arrival_sound(ctx, 0);
        return resume_order(ctx, s.slot);
    }
    let t = find_free_tile(ctx, r.next_tile(ctx) as u32, r.range(ctx) as u32, 0x43, 0x43, s.slot);
    if t & 0xffff != 0xffff {
        r.set_state(ctx, 0x13);
        set_tile_7e_and_deselect(ctx, s.slot, t as u16);
        s.arrival_sound(ctx, 0);
        return;
    }
    if s.clan(ctx) == LIST_OWNER.get(ctx) && r.hunger(ctx) == 1 {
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
    let b = r.order_target(ctx);
    if buildings::is_state_3(ctx, b) != 0
        || buildings::owner(ctx, b).0 as u8 == 0xc8
        || buildings::owner(ctx, b).0 as u8 == s.clan(ctx)
    {
        return s.drop_c0(ctx);
    }
    if touches_footprint(ctx, r.order_target(ctx), s.tile(ctx) as u32) & 0xff == 0 {
        if r.goal(ctx) != s.tile(ctx) {
            return order_step(ctx, s.slot);
        }
        let t = occupied_centre(ctx, r.order_target(ctx));
        set_tile_7e_and_deselect(ctx, s.slot, t as u16);
        return order_step(ctx, s.slot);
    }
    let victim = buildings::owner(ctx, r.order_target(ctx)).0 as u8;
    let clan = s.clan(ctx);
    let counter = Thefts::at(clan as u32).left(ctx);
    if rng::rand(ctx) % 100 > counter as u32 {
        // Caught: the counter drops by 5 (not below 0).
        let c = Thefts::at(clan as u32).left(ctx);
        Thefts::at(clan as u32).set_left(ctx, c.saturating_sub(5));
        gone(ctx, s);
        if clan == LIST_OWNER.get(ctx) {
            messages::push(ctx, 0xa, 0x1f6);
        }
        return;
    }
    let mut stolen = false;
    if r.waypoints(ctx, 0) != 3 {
        // Half the victim's stock of one resource (+0xc4 modulo 3) goes to the thief's store.
        diplomacy::grudge(ctx, victim as u32, clan as u32, 3);
        available_into(ctx, base + 2, base + 4, base, base + 0x18, victim);
        let store = buildings::find_active(ctx, clan, 3);
        let k = (r.steal_kind_low(ctx) % 3) as u32;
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
        let c = Thefts::at(clan as u32).left(ctx);
        Thefts::at(clan as u32).set_left(ctx, c >> 1);
    }
    gone(ctx, s);
}

/// The thief leaves: off the map, state 0 and deselected.
fn gone(ctx: &mut Ctx, s: &S) {
    remove_from_map(ctx, s.slot);
    if s.active(ctx) {
        s.r.set_state(ctx, 0);
        deselect_if_selected(ctx, s.slot);
    }
}
