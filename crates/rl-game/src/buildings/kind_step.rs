//! The per-tick step of a building by its kind (giant `0x4268d4`, P3-G02), run by the building
//! pass ([`super::pass::tick_pass`]) for every building in use that is not in state 3.
//!
//! Most kinds only work while "staffed" ([`staffed`]): their group list (+0xc) holds a unit of
//! type 9 (kinds 2 and 0x15 also count any plain unit). Then:
//!
//! | kind | step |
//! |---|---|
//! | 1, 2, 0xd, 0xf, 0x10 | [`tick_step`] |
//! | 3 (storage) | its level (+0x76) climbs to 0xf while +0x75 is set, else falls to 0 (not while bit 0 of `LOOP_FLAGS` is set) |
//! | 4 | while +0x78 is at least 5 minus field 2 of the clan's type 9 entry, makes a unit of type 9 (state 0xe, AI event 0x43) and clears +0x78 |
//! | 5, 0xe | [`tick_step`] when staffed, then [`step_level`] always |
//! | 6 | [`tick_step`], then four wrapping counters (+0x7c to 500, +0x80 to 0xfa, +0x82 to 0x168, +0x7e to 0xa0) |
//! | 7 | the clan's research gets the number of workers ([`add_lab_workers`]) |
//! | 8 | [`tick_step`], [`step_level`], training of nine when idle, a trade slot |
//! | 0xa, 0xb | the turrets (catapult, cannon): [`turret`] |
//! | 0xc | the terrain scan of the building at the view origin (once per pass, on a click), then its own level cycle (0 to 0x1e) that clears or sets the tile flags at 0xf and 0 |
//! | 0x11 | +0x86 = [`tend_type_4_units`] (no staffing check) |
//! | 0x12 | train or tick when busy; then adds or removes entry 6 of the clan's list at +0x750 by the type 18 count |
//! | 0x13 | [`feed_group_units`] |
//! | 0x14 | construction and tick; a countdown in +0x80 that raises +0x82 by 0x14 up to the build time, then the clan's list at +0x820 is reset and +0x75 set |
//!
//! Kinds 9 and 0x15 (and 0 or above 0x15) do nothing.

use super::area::{
    clear_footprint_edges, count_terrain_run, occupied_centre, unit_in_turret_range, view_distance_score,
};
use super::orders::{construction_step, start_training_nine};
use super::pass::frame_effect_args;
use super::threats::{find_threat, target_near};
use super::tick::tick_step;
use super::traffic::receive_unit;
use super::training::{feed_group_units, train_step};
use super::upkeep::tend_type_4_units;
use super::{Building, at_view_origin, scan_terrain, step_level};
use crate::ai::planner::unit_event;
use crate::clan_tables::entry_field;
use crate::groups::{self, List};
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{BuildingFootprint, BuildingType, ClanList, LOOP_FLAGS, RELOAD_DELAYS, TYPE_18_COUNTS};
use crate::layout::misc::BYTE_4DFB50;
use crate::layout::trade::CLICK_FLAG;
use crate::layout::units::LIST_OWNER;
use crate::map::regions::{SavedOccupant, set_occupant};
use crate::map::tiles::{tile_flags_clear, tile_flags_set};
use crate::misc::util::direction_index;
use crate::port::{Ctx, Mem, port};
use crate::research::add_lab_workers;
use crate::rng;
use crate::sound::start_in_bank;
use crate::trade::add_slot;
use crate::units::init::spawn;
use crate::units::ops::is_active_reg;
use crate::units::records::{owner_reg, set_state, tile_7c_reg, tile_reg};
use crate::units::state::{has_free_slot, pair_word};

/// The building being stepped: its id, record, the caller's EAX (kept in EDI by the original and
/// handed to [`tick_step`] and [`receive_unit`]) and the base of the original's locals
/// (`[ebp - k]` is at `base + 0x34 - k`).
struct B {
    id: u16,
    r: Building,
    edi: u32,
    base: u32,
}

impl B {
    fn local(&self, k: u32) -> u32 {
        self.base + 0x34 - k
    }

    fn owner(&self, ctx: &Ctx) -> u8 {
        self.r.owner(ctx)
    }

    fn tick(&self, ctx: &mut Ctx) {
        tick_step(ctx, self.id, self.edi);
    }

    /// The clan's list of building type `kind`.
    fn clan_list(&self, ctx: &Ctx, kind: u8) -> List {
        List::Clan(ClanList::of(self.owner(ctx), kind))
    }
}

/// Whether the building's group list (+0xc) is staffed: for kind 0x15 any plain unit
/// ([`groups::has_plain_unit`]), for kind 2 a plain unit or a unit of type 9, for the others a
/// unit of type 9.
fn staffed(ctx: &mut Ctx, r: Building) -> bool {
    let list = r.members();
    let kind = r.kind(ctx);
    if kind == 0x15 {
        return groups::has_plain_unit(ctx, list) & 0xff != 0;
    }
    if kind == 2 && groups::has_plain_unit(ctx, list) & 0xff != 0 {
        return true;
    }
    groups::count_matching(ctx, list, 1, 9) & 0xffff != 0
}

/// Guest `0x4268d4`: one tick of building `eax & 0xffff` by its kind (see the module notes).
#[port(0x4268d4, frame = 0x4c, abi = "eax=eax:u32", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn step(ctx: &mut Ctx, eax: u32) {
    // Six saved registers and 0x34 bytes of locals.
    ctx.with_stack(0x4c, |ctx, base| {
        let id = eax as u16;
        let b = B { id, r: Building::at(id as u32), edi: eax, base };
        match b.r.kind(ctx) {
            1 | 2 | 0xd | 0xf | 0x10 => {
                if staffed(ctx, b.r) {
                    b.tick(ctx);
                }
            }
            3 => storage(ctx, &b),
            4 => kind_4(ctx, &b),
            5 | 0xe => {
                if staffed(ctx, b.r) {
                    b.tick(ctx);
                }
                step_level(ctx, id);
            }
            6 => kind_6(ctx, &b),
            7 => {
                if staffed(ctx, b.r) {
                    let n = groups::count_matching(ctx, b.r.members(), 1, 9);
                    add_lab_workers(ctx, b.owner(ctx), n as u16);
                }
            }
            8 => kind_8(ctx, &b),
            0xa => turret(ctx, &b, &CATAPULT),
            0xb => turret(ctx, &b, &CANNON),
            0xc => kind_c(ctx, &b),
            0x11 => {
                let t = tend_type_4_units(ctx, id);
                b.r.set_target(ctx, t as u16);
            }
            0x12 => kind_12(ctx, &b),
            0x13 => {
                if staffed(ctx, b.r) {
                    feed_group_units(ctx, id);
                }
            }
            0x14 => kind_14(ctx, &b),
            _ => {}
        }
    });
}

fn storage(ctx: &mut Ctx, b: &B) {
    if !staffed(ctx, b.r) || b.r.kind(ctx) != 3 || LOOP_FLAGS.get(ctx) & 1 != 0 {
        return;
    }
    let level = b.r.level(ctx);
    if b.r.level_rising(ctx) != 0 {
        if level < 0xf {
            b.r.set_level(ctx, level + 1);
        }
    } else if level != 0 {
        b.r.set_level(ctx, level - 1);
    }
}

fn kind_4(ctx: &mut Ctx, b: &B) {
    ctx.wr32(b.local(0x34), b.id as u32 * 0x114);
    if !staffed(ctx, b.r) {
        return;
    }
    let field = entry_field(ctx, b.owner(ctx), 2, 9, b.id as u32) & 0xffff;
    let need = 5i32.wrapping_sub(field as i32);
    if (b.r.link(ctx) as i32) < need
        || has_free_slot(ctx) & 0xff == 0
        || groups::has_room(ctx, b.r.members(), 1, 9) & 0xff == 0
    {
        return;
    }
    b.r.set_link(ctx, 0);
    let tile = b.r.tile(ctx) as u32;
    let unit = spawn(ctx, tile, 1, 9, b.owner(ctx)) as u16;
    receive_unit(ctx, b.id as u32, unit, b.edi);
    set_state(ctx, unit, 0xe);
    unit_event(ctx, unit, 0x43, 0);
    // Fix C54.
    super::rally::send_out(ctx, b.id, unit);
}

fn kind_6(ctx: &mut Ctx, b: &B) {
    if !staffed(ctx, b.r) {
        return;
    }
    b.tick(ctx);
    // Each counter wraps to 0 at its limit (the last three compared as signed words).
    let next = |v: u16, at_limit: bool| if at_limit { 0 } else { v.wrapping_add(1) };
    let v = b.r.field_7c(ctx);
    b.r.set_field_7c(ctx, next(v, v == 500));
    let v = b.r.field_80(ctx);
    b.r.set_field_80(ctx, next(v, v as i16 == 0xfa));
    let v = b.r.field_82(ctx);
    b.r.set_field_82(ctx, next(v, v as i16 == 0x168));
    let v = b.r.field_7e(ctx);
    b.r.set_field_7e(ctx, next(v, v as i16 == 0xa0));
}

fn kind_8(ctx: &mut Ctx, b: &B) {
    ctx.wr32(b.local(0x34), b.id as u32 * 0x114);
    if !staffed(ctx, b.r) {
        return;
    }
    b.tick(ctx);
    step_level(ctx, b.id);
    if b.r.training_active(ctx) == 0 {
        start_training_nine(ctx, b.id);
    }
    add_slot(ctx, b.owner(ctx), b.id);
}

/// Fix C51: the gate of `clan` that a click of this tick is on.
pub(crate) fn clicked_gate(ctx: &mut Ctx, clan: u8) -> Option<u16> {
    if CLICK_FLAG.get(ctx) == 0 {
        return None;
    }
    Some(at_view_origin(ctx, clan) as u16).filter(|id| *id != 0xffff)
}

/// Fix C51: the gate `id` starts to open or to close, as by a click of its owner `clan` in [`kind_c`]; nothing if it
/// is moving, gone or not his.
pub(crate) fn turn_gate(ctx: &mut Ctx, id: u16, clan: u8) {
    if id as u32 >= Building::COUNT {
        return;
    }
    let b = Building::at(id as u32);
    if b.kind(ctx) != 0xc || b.state(ctx) == 0 || b.owner(ctx) != clan {
        return;
    }
    let tile = b.tile(ctx);
    match b.level(ctx) {
        0xf => count_terrain_run(ctx, tile, id),
        0 | 0x1f => scan_terrain(ctx, tile, id),
        _ => {}
    }
}

/// Kind 0xc. Once per pass (while [`BYTE_4DFB50`] is clear) a click scans the terrain from the
/// building at the view origin of the list owner, when its level is 0, 0xf or 0x1f (a run count
/// at 0xf, a scan otherwise). Then, when this building's level is not 0, 0xf or 0x1f, it climbs
/// by one (0x1f wraps to 0); reaching 0xf clears flag 1 of its tile (occupant mode 1), reaching 0
/// sets it (mode 3).
fn kind_c(ctx: &mut Ctx, b: &B) {
    let resting = |l: u8| l == 0 || l == 0xf || l == 0x1f;
    // Fix C51: in a network game the click comes with the player's command, to every machine ([`turn_gate`]).
    if CLICK_FLAG.get(ctx) != 0 && BYTE_4DFB50.get(ctx) == 0 && !crate::multiplayer::alike(ctx) {
        BYTE_4DFB50.set(ctx, 1);
        let other = at_view_origin(ctx, LIST_OWNER.get(ctx)) as u16;
        if other != 0xffff {
            let o = Building::at(other as u32);
            let tile = o.tile(ctx);
            ctx.wr32(b.local(0x34), other as u32 * 0x114);
            let level = o.level(ctx);
            if resting(level) {
                if level == 0xf {
                    count_terrain_run(ctx, tile, other);
                } else {
                    scan_terrain(ctx, tile, other);
                }
            }
        }
    }
    let level = b.r.level(ctx);
    if resting(level) {
        return;
    }
    let mut level = level.wrapping_add(1);
    b.r.set_level(ctx, level);
    if level >= 0x1f {
        level = 0;
        b.r.set_level(ctx, 0);
    }
    // The tile is read only on the two levels that use it.
    let (tile, mode) = match level {
        0xf => {
            let tile = b.r.tile(ctx);
            tile_flags_clear(ctx, tile as u32, 1);
            (tile, 1)
        }
        0 => {
            let tile = b.r.tile(ctx);
            tile_flags_set(ctx, tile, 1);
            (tile, 3)
        }
        _ => return,
    };
    set_occupant(ctx, tile, b.id as u32, mode, SavedOccupant::Building(b.r, 0), 0);
}

fn kind_12(ctx: &mut Ctx, b: &B) {
    if !staffed(ctx, b.r) {
        return;
    }
    if b.r.training_active(ctx) != 0 {
        if b.r.queue(ctx) != 0 {
            train_step(ctx, b.id);
        } else {
            b.tick(ctx);
        }
    }
    let count = TYPE_18_COUNTS.get(ctx, b.owner(ctx) as u32) as u32;
    let list = b.clan_list(ctx, 0x12);
    if count > pair_word(ctx, b.owner(ctx), 0x10) as u32 {
        if groups::count_matching(ctx, list, 6, 0x10) & 0xffff != 0 {
            return;
        }
        groups::reset(ctx, list, 1);
        groups::add(ctx, list, 6, 0x10);
    } else {
        // The pair word is read a second time.
        if count > pair_word(ctx, b.owner(ctx), 0x10) as u32 {
            return;
        }
        groups::reset(ctx, list, 1);
        groups::remove(ctx, list, 6, 0x10);
    }
}

fn kind_14(ctx: &mut Ctx, b: &B) {
    if !staffed(ctx, b.r) {
        return;
    }
    if b.r.level_rising(ctx) != 0 && b.r.field_104(ctx) == 0 {
        b.r.set_amount(ctx, 1);
        b.r.set_field_104(ctx, 1);
    }
    construction_step(ctx, b.id);
    b.tick(ctx);
    let countdown = b.r.field_80(ctx);
    if countdown as i16 > 0 {
        b.r.set_field_80(ctx, countdown - 1);
        return;
    }
    let build_time = BuildingType::at(b.r.kind(ctx) as u32).build_time(ctx) as i32;
    let done = b.r.field_82(ctx);
    if (done as i16 as i32) < build_time {
        b.r.set_field_80(ctx, 0x14);
        b.r.set_field_82(ctx, done.wrapping_add(0x14));
        return;
    }
    let list = b.clan_list(ctx, 0x14);
    groups::reset(ctx, list, 2);
    groups::add(ctx, list, 6, 4);
    groups::add(ctx, list, 4, 4);
    b.r.set_level_rising(ctx, 1);
}

/// What differs between the catapult (kind 0xa) and the cannon (kind 0xb).
struct Turret {
    /// Index into [`RELOAD_DELAYS`].
    reload: u32,
    /// The catapult aims from the tile one row above its own.
    row_up: bool,
    /// The local the search result is kept in.
    found_local: u32,
    /// The locals of the aim (`[ebp - k]`): target column, own row, the divisor 0x100, for an
    /// aim at a unit and at a building; then the four halved footprint locals of the aim at a
    /// building (width, height, width, height).
    unit_locals: [u32; 3],
    building_locals: [u32; 3],
    size_locals: [u32; 4],
    /// The catapult also runs its level (+0x76) and clears it when the target is lost.
    catapult: bool,
}

const CATAPULT: Turret = Turret {
    reload: 1,
    row_up: true,
    found_local: 0x14,
    unit_locals: [0x2c, 0x34, 0x30],
    building_locals: [0x30, 0x34, 0x2c],
    size_locals: [0x10, 0x4, 0x18, 0x24],
    catapult: true,
};

const CANNON: Turret = Turret {
    reload: 0,
    row_up: false,
    found_local: 0x28,
    unit_locals: [0x30, 0x34, 0x2c],
    building_locals: [0x30, 0x2c, 0x34],
    size_locals: [0x20, 0x8, 0x1c, 0xc],
    catapult: false,
};

/// The turrets. When staffed: with no target near ([`target_near`]) the target (+0x86) is
/// dropped and, every 32 ticks (by id), a unit in range ([`unit_in_turret_range`], mode 1 in
/// +0x7b) or a threatening building ([`find_threat`], mode 3) is taken. With a target the turret
/// aims (+0x8b = the direction to it, 1 to 32) and, on a reload tick with the aim reached,
/// fires: +0x78 = 100, +0x76 = 1, an effect ([`super::pass::frame_effect`]), the footprint edges of the
/// target's clan cleared, a sound for the list owner. A target that is gone is dropped. Idle,
/// one tick in 100 picks a random aim. Every other tick the turret turns +0x8a one step towards
/// the aim (the short way round 32). The catapult also counts its level (+0x76) up from 1 to 4
/// every 5 ticks and back to 0 at 4.
fn turret(ctx: &mut Ctx, b: &B, t: &Turret) {
    if staffed(ctx, b.r) {
        turret_staffed(ctx, b, t);
    }
    if t.catapult && b.r.level(ctx) == 4 {
        b.r.set_level(ctx, 0);
    }
}

// `%` rather than `is_multiple_of`: a zero reload period divides by zero, as in the original.
#[allow(clippy::manual_is_multiple_of)]
fn turret_staffed(ctx: &mut Ctx, b: &B, t: &Turret) {
    let id = b.id;
    if target_near(ctx, id, b.edi as u16) & 0xff == 0 {
        b.r.set_level(ctx, 0);
        b.r.set_training_active(ctx, 0);
        b.r.set_link(ctx, 0);
        b.r.set_target(ctx, 0xffff);
        let target = if (id as u32).wrapping_add(TICK_COUNTER.get(ctx)) & 0x1f != 0 {
            0xffff
        } else {
            let found = unit_in_turret_range(ctx, id);
            ctx.wr32(b.local(t.found_local), found);
            if found & 0xffff != 0xffff {
                b.r.set_target2(ctx, 0);
                b.r.set_tag(ctx, 1);
                found
            } else {
                let found = find_threat(ctx, id);
                ctx.wr32(b.local(t.found_local), found);
                if found & 0xffff != 0xffff {
                    b.r.set_target2(ctx, 0);
                    b.r.set_tag(ctx, 3);
                }
                found
            }
        };
        b.r.set_target(ctx, target as u16);
    }
    if b.r.target(ctx) == 0xffff {
        if t.catapult {
            level_up(ctx, b);
        }
        if rng::rand(ctx) % 100 == 0 && b.r.field_8b(ctx) == b.r.field_8a(ctx) {
            let aim = (rng::rand(ctx) as u8 & 0x1f) + 1;
            b.r.set_field_8b(ctx, aim);
        }
    } else {
        let mode = b.r.tag(ctx);
        b.r.set_training_active(ctx, 1);
        if mode == 1 || mode == 3 {
            aim(ctx, b, t, mode);
        }
        let reload = RELOAD_DELAYS.get(ctx, t.reload) as u32;
        if TICK_COUNTER.get(ctx) % reload == 0 && b.r.field_8b(ctx) == b.r.field_8a(ctx) {
            b.r.set_link(ctx, 0x64);
            let mode = b.r.tag(ctx);
            if (mode == 1 || mode == 3) && b.r.training_active(ctx) != 0 && b.r.field_8b(ctx) == b.r.field_8a(ctx) {
                fire(ctx, b, mode);
            }
        } else {
            let w = b.r.link(ctx);
            if w != 0 && w != 0xffff {
                if !t.catapult {
                    b.r.set_level(ctx, 0);
                }
                b.r.set_link(ctx, w - 1);
            }
            if t.catapult {
                level_up(ctx, b);
            }
        }
        let target = b.r.target(ctx);
        let alive = match b.r.tag(ctx) {
            1 => is_active_reg(ctx, target) & 0xff != 0,
            3 => Building::at(target as u32).state(ctx) != 0,
            _ => true,
        };
        if !alive {
            b.r.set_target(ctx, 0xffff);
            b.r.set_tag(ctx, 0xff);
            if t.catapult {
                b.r.set_level(ctx, 0);
            }
            b.r.set_training_active(ctx, 0);
        }
    }
    turn(ctx, b);
}

/// The catapult's level (+0x76): from 1, 2 or 3 one up every 5 ticks.
fn level_up(ctx: &mut Ctx, b: &B) {
    let level = b.r.level(ctx);
    if (1..=3).contains(&level) && TICK_COUNTER.get(ctx).is_multiple_of(5) {
        b.r.set_level(ctx, level + 1);
    }
}

/// Sets the aim (+0x8b) to the direction from the turret to its target: the target unit's tile
/// (mode 1) or the middle of the target building's footprint (mode 3).
fn aim(ctx: &mut Ctx, b: &B, t: &Turret, mode: u8) {
    let target = b.r.target(ctx);
    let (x2, y2, locals) = if mode == 1 {
        // The direction's stack argument is pushed before the two tile reads.
        let (x2, y2) = ctx.with_stack(4, |ctx, sp| {
            ctx.wr32(sp, 0x20);
            let y2 = tile_reg(ctx, target) as u16 >> 8;
            let x2 = tile_reg(ctx, target) as u16 & 0xff;
            (x2, y2)
        });
        (x2, y2, t.unit_locals)
    } else {
        let tb = Building::at(target as u32);
        let kind = tb.kind(ctx) as u32;
        let fp = BuildingFootprint::at(kind);
        let (w, h) = (fp.width(ctx) >> 1, fp.height(ctx) >> 1);
        for (k, v) in t.size_locals.iter().zip([w, h, w, h]) {
            ctx.wr32(b.local(*k), v as u32);
        }
        let c = (h << 8).wrapping_add(w).wrapping_add(tb.tile(ctx));
        (c & 0xff, c >> 8, t.building_locals)
    };
    let own = b.r.tile(ctx) as i32 - if t.row_up { 0x100 } else { 0 };
    let (x1, y1) = ((own % 0x100) as u16, (own / 0x100) as u16);
    ctx.wr32(b.local(locals[0]), x2 as u32);
    ctx.wr32(b.local(locals[1]), y1 as u32);
    ctx.wr32(b.local(locals[2]), 0x100);
    let dir = direction_index(ctx, x1, y1, x2, y2, 0x20);
    b.r.set_field_8b(ctx, dir as u8);
}

/// Fires at the target: level 1, the effect at the aim frame (+0x8a) towards the target unit's
/// word +0x7c (mode 1) or the target building's centre (mode 3), the footprint edges of the
/// target's clan cleared, and for the list owner's turret with no sound playing (+0x100 is -1)
/// sound `kind << 16 | 0x2300` in bank 0x42 at the turret's view loudness.
fn fire(ctx: &mut Ctx, b: &B, mode: u8) {
    let (id, r) = (b.id, b.r);
    b.r.set_level(ctx, 1);
    let target = b.r.target(ctx);
    // The effect's two stack arguments are pushed before the read of the value.
    let value = ctx.with_stack(8, |ctx, sp| {
        ctx.wr32(sp + 4, id as u32);
        ctx.wr32(sp, target as u32);
        if mode == 1 { tile_7c_reg(ctx, target) } else { occupied_centre(ctx, target) }
    }) as u16;
    let (frame, kind, tile) = (b.r.field_8a(ctx), b.r.kind(ctx), b.r.tile(ctx));
    frame_effect_args(ctx, frame, kind, tile, value, r.address(), id as u32, target, id);
    let plane = if mode == 1 { owner_reg(ctx, target) as u8 } else { Building::at(target as u32).owner(ctx) };
    clear_footprint_edges(ctx, id, plane);
    if b.owner(ctx) != LIST_OWNER.get(ctx) {
        return;
    }
    let volume = view_distance_score(ctx, id);
    if r.sound(ctx) == 0xffff_ffff {
        let kind = b.r.kind(ctx);
        let key = (kind as u32) << 16 | 0x2300;
        start_in_bank(ctx, 0x42, key, r.index_place(), 0, volume);
    }
}

/// Every other tick, turns +0x8a one step towards +0x8b on the circle of 32 directions (1 to
/// 32): up when +0x8b is ahead by less than 16, or behind by more than 16; down otherwise.
fn turn(ctx: &mut Ctx, b: &B) {
    let (want, at) = (b.r.field_8b(ctx) as i32, b.r.field_8a(ctx) as i32);
    if want == at || TICK_COUNTER.get(ctx) & 1 != 0 {
        return;
    }
    let up = (want > at && want - at < 0x10) || (at > want && at - want > 0x10);
    let next = if up {
        at % 0x20 + 1
    } else if at == 1 {
        0x20
    } else {
        at - 1
    };
    b.r.set_field_8a(ctx, next as u8);
}
