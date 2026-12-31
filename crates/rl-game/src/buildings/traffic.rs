//! Units entering and coming out of buildings, and the steps of a building's unit task (P3-047).

use crate::ai::planner::unit_event;
use crate::ai::unit_events::building_event;
use crate::buildings::area::{occupied_centre, paint_footprint, tile_sprite, view_distance_score};
use crate::buildings::deposit::deliver;
use crate::buildings::events::change_sound;
use crate::buildings::lifecycle::count_in;
use crate::buildings::roster::admits_unit;
use crate::buildings::status::refresh;
use crate::buildings::{clear_task, corner_tile};
use crate::groups::{self, List};
use crate::layout::buildings::{Building, CLAN_BUILDING};
use crate::layout::trade::FLAG_4E2E7C;
use crate::layout::units::{LIST_OWNER, UNITS_PTR};
use crate::map::scan::unwatch_disc;
use crate::players;
use crate::port::{Ctx, port};
use crate::sound::start_in_bank;
use crate::trade;
use crate::units::events::sound_for_unit;
use crate::units::init::init_unit;
use crate::units::lifecycle::teleport;
use crate::units::make_way::clear_tile;
use crate::units::ops::{byte_98, member_list};
use crate::units::orders::{send_to, tile_free_reg};
use crate::units::records::{owner as unit_owner, stat_word_0};
use crate::units::squad_orders::tick_frame;
use crate::units::state::{add_word_9a_capped, commit_word_76, take_rank};

fn bld(id: u16) -> Building {
    Building::at(id as u32)
}

/// Whether a building of kind `kind` with member list `list` holds a unit that counts as
/// occupying it: for kind 0x15 any plain unit ([`groups::has_plain_unit`]); for kind 2 that or a
/// unit of type 9; for the others a unit of type 9 only.
fn occupied(ctx: &mut Ctx, list: List, kind: u8) -> bool {
    if kind == 0x15 {
        return groups::has_plain_unit(ctx, list) & 0xff != 0;
    }
    if kind == 2 && groups::has_plain_unit(ctx, list) & 0xff != 0 {
        return true;
    }
    groups::count_matching(ctx, list, 1, 9) as u16 != 0
}

/// Clears the task fields of the building at `b`: the link, tag, task words, the two progress
/// words (but for kind 0x14), the training flag and progress. A building not in state 3 goes to
/// state 5.
fn reset_task(ctx: &mut Ctx, b: Building) {
    b.set_link(ctx, 0xffff);
    b.set_tag(ctx, 0xff);
    b.set_field_7c(ctx, 0);
    b.set_field_7e(ctx, 0);
    b.set_target(ctx, 0xffff);
    if b.kind(ctx) != 0x14 {
        b.set_field_80(ctx, 0);
        b.set_field_82(ctx, 0);
    }
    b.set_training_active(ctx, 0);
    b.set_training_progress(ctx, 0);
    if b.state(ctx) != 3 {
        b.set_state(ctx, 5);
    }
}

/// Guest `0x41f76e`: unit `slot` arrives at building `id`. Returns 1 when it was taken in, else
/// 0.
///
/// A unit of type 0xa reaching a type 0x10 or 2 building of another clan does not enter: at a
/// type 0x10 one, when neither clan has a barter flag and both have a first slot, a barter starts
/// ([`trade::panel::start`]) and, for a human clan, both flags are set and the building's owner
/// (when it is the one played) hears the change sound; it counts as taken in, except at a type
/// 0x10 that is already in a barter or has no slots (0). Otherwise an occupied building (see
/// [`occupied`]) admits only a unit of its own clan, and the building must admit the unit
/// ([`admits_unit`]). Stock carried (member list entries of kind 2) is delivered into the
/// building's clan storage ([`deliver`]). A building under construction (owner 200) is taken over
/// by the unit's clan and refreshed; the clan being played hears a sound the first time the
/// building shows. The unit is added to the member list of the building. `edi` is the register
/// the original hands on to the refresh when the unit is of type 9.
/// The upper bytes of EAX are those the original leaves on each path (unverified on the path that
/// ends in the change sound, where they follow the building address).
#[port(
    0x41f76e,
    frame = 0x20,
    abi = "eax=eax:u32, edx=slot:u16, edi=edi:u32 -> eax",
    check = 0xc7cb_e52e,
    clobbers = "edx, eflags"
)]
pub fn receive_unit(ctx: &mut Ctx, eax: u32, slot: u16, edi: u32) -> u32 {
    let id = eax as u16;
    let b = bld(id);
    let bk = b.kind(ctx);
    let owner_b = |ctx: &Ctx| bld(id).owner(ctx);
    if crate::units::kind(ctx, slot).0 as u8 == 0xa && (bk == 0x10 || bk == 2) {
        let uo = unit_owner(ctx, slot);
        if owner_b(ctx) != uo {
            if bk == 0x10 {
                let bo = owner_b(ctx);
                if FLAG_4E2E7C.get(ctx, bo as u32) != 0 || FLAG_4E2E7C.get(ctx, uo as u32) != 0 {
                    return 0;
                }
                if trade::first_slot(ctx, bo) == 0xffff || trade::first_slot(ctx, uo) == 0xffff {
                    return 0xff00;
                }
                trade::panel::start(ctx, uo, bo);
                if players::controller(ctx, uo) != 2 {
                    FLAG_4E2E7C.set(ctx, bo as u32, 1);
                    FLAG_4E2E7C.set(ctx, uo as u32, 1);
                }
                trade::network::at_market(ctx, bo, id);
                if LIST_OWNER.get(ctx) == bo {
                    change_sound(ctx, 0, 0, 0);
                }
                return (b.address() & !0xff) | 1;
            }
            return 1;
        }
    }
    let list = b.members();
    if occupied(ctx, list, b.kind(ctx)) && unit_owner(ctx, slot) != b.owner(ctx) {
        return UNITS_PTR.get(ctx) & !0xff;
    }
    let ok = admits_unit(ctx, id, slot, slot);
    if ok & 0xff == 0 {
        return ok;
    }
    let mut edi = edi;
    if crate::units::kind(ctx, slot).0 as u8 != 9 {
        edi = eax;
        let carried = member_list(ctx, slot);
        while groups::count_matching(ctx, carried, 2, 2) as u16 != 0 {
            let owner = unit_owner(ctx, slot);
            deliver(ctx, 2, 1, owner, id);
            groups::remove(ctx, carried, 2, 2);
        }
        while groups::count_matching(ctx, carried, 2, 1) as u16 != 0 {
            let owner = unit_owner(ctx, slot);
            deliver(ctx, 1, 1, owner, id);
            groups::remove(ctx, carried, 2, 1);
        }
    }
    if b.owner(ctx) == 200 {
        let uo = unit_owner(ctx, slot);
        b.set_owner(ctx, uo);
        refresh(ctx, id, edi);
        paint_footprint(ctx, id, 1);
        let uo = unit_owner(ctx, slot);
        count_in(ctx, id, uo);
        if b.owner(ctx) == LIST_OWNER.get(ctx) {
            let score = view_distance_score(ctx, id);
            if b.sound(ctx) == u32::MAX {
                let key = ((b.kind(ctx) as u32) << 16) | 0x2700;
                start_in_bank(ctx, 0x42, key, b.index_place(), 0, score);
            }
        }
    }
    groups::add(ctx, list, 1, slot);
    (list.address(ctx) & !0xff) | 1
}

/// Guest `0x420e4c`: finishes the training of a unit at building `id` once its progress has
/// reached 100 times the stat word of the kind being trained (nothing happens before). The unit
/// of type 9 held in the building is taken out of its list; the stock it carries is paid into the
/// owner's storage ([`deliver`]) and the unit is made a new one of the trained kind (tag at
/// +0x7b) at a corner tile of the building, with side `side`, thousand points on its word at
/// +0x9a, sent to the building's rally tile (+0x7c), and heard by the clan being played (sound
/// 6). When the building then holds no occupant (see [`occupied`]), the building is reset where
/// its type needs it (types 1, 2 and 5), the fog watchers around it are taken off (all but types
/// 9 and 0xc), its clan is cleared from [`CLAN_BUILDING`] and its owner becomes 200, painting
/// its footprint. Then the task fields are reset and the AI hears of the unit (0x46) and the
/// building (3).
#[port(0x420e4c, frame = 0x24, abi = "eax=id:u16, edx=side:u8", check = 0xbfcb_d896, clobbers = "eax, edx, eflags")]
pub fn finish_training(ctx: &mut Ctx, id: u16, side: u8) {
    let b = bld(id);
    let need = stat_word_0(ctx, b.tag(ctx)) as u32 * 100;
    if need > b.training_progress(ctx) {
        return;
    }
    let list = b.members();
    let removed = groups::remove(ctx, list, 1, 9);
    let slot = removed as u16;
    let carried = member_list(ctx, slot);
    while groups::count_matching(ctx, carried, 2, 2) as u16 != 0 {
        let owner = b.owner(ctx);
        let amount = groups::remove(ctx, carried, 2, 2) as u16;
        deliver(ctx, 2, amount, owner, id);
    }
    while groups::count_matching(ctx, carried, 2, 1) as u16 != 0 {
        let owner = b.owner(ctx);
        let amount = groups::remove(ctx, carried, 2, 1) as u16;
        deliver(ctx, 1, amount, owner, id);
    }
    let tile = corner_tile(ctx, id, slot as u32, b.address()) as u16;
    let tag = b.tag(ctx);
    init_unit(ctx, slot, tile, side, tag);
    add_word_9a_capped(ctx, slot, 1000);
    commit_word_76(ctx, slot);
    take_rank(ctx, slot);
    teleport(ctx, slot, tile);
    send_to(ctx, slot, b.field_7c(ctx));
    // Fix C54.
    super::rally::go(ctx, id, slot);
    if b.owner(ctx) == LIST_OWNER.get(ctx) {
        sound_for_unit(ctx, slot, 6, 0);
    }
    let kind = b.kind(ctx);
    if !occupied(ctx, list, kind) {
        if matches!(kind, 1 | 2 | 5) {
            reset_task(ctx, b);
        }
        let kind = b.kind(ctx);
        if kind != 9 && kind != 0xc {
            // The radius of the fog discs by building type (0x15 and below).
            let radius: u32 = match kind {
                0 => 0x14,
                2 => 10,
                4 => 5,
                10 | 11 => 7,
                0x11 | 0x13 | 0x15 => 4,
                _ => 8,
            };
            let centre = occupied_centre(ctx, id) as u16;
            let owner = b.owner(ctx);
            unwatch_disc(ctx, centre, radius, owner);
        }
        let owner = b.owner(ctx);
        if CLAN_BUILDING.get(ctx, owner as u32) == id {
            CLAN_BUILDING.set(ctx, owner as u32, 0xffff);
        }
        b.set_owner(ctx, 0xc8);
        paint_footprint(ctx, id, 1);
    }
    reset_task(ctx, b);
    unit_event(ctx, slot, 0x46, 0);
    building_event(ctx, id, 3, 0);
}

/// Guest `0x4215fb`: one step of the unit task of building `id` (the step in the word at +0x7e),
/// when a unit is set at +0x88.
///
/// * 0x80: sets the charge to rise and, when the level is 7, goes to step 0x81.
/// * 0x81: when the unit cannot stand on the building's tile ([`tile_free_reg`]) it is cleared off
///   it ([`clear_tile`]). Otherwise, once the level is 7 and rising: with a negative word at +0x82
///   it adds the unit's byte 0x98 to that word and ticks the unit's frame ([`tick_frame`]); else it
///   stops the rise, goes to step 0x82, takes the unit out of the member list, moves it to the
///   building's tile and tells the AI (0x45).
/// * 0x82: at level 0 and not rising, clears the task ([`clear_task`]).
#[port(0x4215fb, abi = "eax=id:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn task_step(ctx: &mut Ctx, id: u16) {
    let b = bld(id);
    let target = b.target2(ctx);
    if target == 0xffff {
        return;
    }
    let step = b.field_7e(ctx);
    match step {
        0x80 => {
            let level = b.level(ctx);
            b.set_level_rising(ctx, 1);
            if level == 7 {
                b.set_field_7e(ctx, step.wrapping_add(1));
            }
        }
        0x81 => {
            let tile = tile_sprite(ctx, id, target) as u16;
            if tile_free_reg(ctx, target, tile as u32, 1, 0) & 0xff == 0 {
                let tile = tile_sprite(ctx, id, target) as u16;
                clear_tile(ctx, tile, target);
                return;
            }
            if !(b.level(ctx) == 7 && b.level_rising(ctx) != 0) {
                return;
            }
            if (b.field_82(ctx) as i16) < 0 {
                let add = byte_98(ctx, target) as u8 as u16;
                let v = b.field_82(ctx).wrapping_add(add);
                b.set_field_82(ctx, v);
                tick_frame(ctx, target);
            } else {
                b.set_level_rising(ctx, 0);
                let target = b.target2(ctx);
                b.set_field_7e(ctx, step.wrapping_add(1));
                let list = b.members();
                let n = groups::len(ctx, list);
                let mut i: u16 = 0;
                while i < n {
                    if groups::value_at(ctx, list, i) as u16 == target {
                        let removed = groups::remove_at(ctx, list, i);
                        let tile = tile_sprite(ctx, id, target) as u16;
                        teleport(ctx, removed, tile);
                        unit_event(ctx, target, 0x45, 0);
                    }
                    i = i.wrapping_add(1);
                }
            }
        }
        0x82 if b.level(ctx) == 0 && b.level_rising(ctx) == 0 => clear_task(ctx, id),
        _ => {}
    }
}
