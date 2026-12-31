//! The map with the plain cursor (or the gatherers' first click, mode 8): what a click on the
//! unit, building or ground under the pointer asks for.

use super::map_zone::{start_drag, unit_kind};
use super::*;
use crate::buildings::threats;
use crate::groups;
use crate::layout::misc::{GATHER_FROM, GATHER_FROM_KIND, GATHER_KIND, MOUSE_VIEW_FLAG};
use crate::layout::units::LIST_OWNER;
use crate::lists::{scan, walk};
use crate::map::tiles;
use crate::units::{kinds, ops, orders, state};

/// The owner of a building under construction or of a unit of nobody's.
const NOBODY: u8 = 0xc8;

pub(super) fn handle(ctx: &mut Resumable, clan: u8, tile: u16) {
    if !has_units(ctx, clan) && buildings::selected(ctx, clan) == 0xffff && SELECTING.get(ctx) == 0 && pressed(ctx) {
        start_drag(ctx, tile);
        return;
    }
    if SELECTING.get(ctx) != 0 {
        return;
    }
    if has_units(ctx, clan) && key_down(ctx, vk::E) {
        order(ctx, clan, 0x25, 0, 0, 0, 0);
    }
    if UNIT_ALWAYS_ROW.get(ctx) != 0xffff {
        unit(ctx, clan, tile);
    } else if GAUGE_BUILDING.get(ctx) != 0xffff {
        if has_units(ctx, clan) {
            building_for_units(ctx, clan, tile);
        } else {
            building_alone(ctx, clan, tile);
        }
    } else if has_units(ctx, clan) {
        ground(ctx, clan, tile);
    }
}

fn unit_owner(ctx: &mut Ctx, slot: u16) -> u8 {
    records::owner_reg(ctx, slot) as u8
}

fn building_owner(ctx: &mut Ctx, id: u16) -> u8 {
    buildings::owner(ctx, id).0 as u8
}

fn all_of_kind(ctx: &mut Ctx, clan: u8, kind: u8) -> bool {
    scan::all_of_kind(ctx, clan as u32, kind) as u8 != 0
}

/// Sends the units to `tile`, with the arrow.
fn move_to(ctx: &mut Ctx, clan: u8, tile: u16) {
    order(ctx, clan, 5, tile, 0, 0, 0);
    flash_arrow(ctx, tile);
}

/// A unit under the pointer.
fn unit(ctx: &mut Ctx, clan: u8, tile: u16) {
    if CURSOR_MODE.get(ctx) == 8 {
        return;
    }
    let u = UNIT_ALWAYS_ROW.get(ctx);
    if unit_owner(ctx, u) == clan {
        animate_pointer(ctx, pointer::SELECT, 5);
    }
    if has_units(ctx, clan)
        && scan::check_class_a(ctx, clan, 1, u) != 0
        && unit_owner(ctx, u) != clan
        && unit_owner(ctx, u) != NOBODY
    {
        attack(ctx, clan, 1, u);
        return;
    }
    if has_units(ctx, clan) && walk::admits(ctx, clan, 1, u) != 0 && orders::flag_dc_bit2(ctx, u) == 0 {
        if all_of_kind(ctx, clan, 6) {
            // The original gives the unit's type where its slot is expected.
            let kind = unit_kind(ctx, u);
            let half = records::stat_word_4(ctx, kind as u16) / 2;
            if state::word_9a(ctx, u) as u16 <= half {
                let frame = ANIM_TICK.get(ctx) & 1;
                set_pointer(ctx, pointer::REPAIR, frame);
                if clicked(ctx) {
                    order(ctx, clan, 0x14, 1, u, 0, 0);
                }
                return;
            }
        }
        animate_pointer_slowly(ctx, pointer::ENTER, 3);
        if clicked(ctx) {
            order(ctx, clan, 0x10, 1, u, 0, 0);
        }
        return;
    }
    if selected_reaches(ctx, clan, 1, u) && unit_owner(ctx, u) != clan && unit_owner(ctx, u) != NOBODY {
        attack(ctx, clan, 1, u);
        return;
    }
    if MOUSE_VIEW_FLAG.get(ctx) != 0
        && lists::first_slot_reg(ctx, clan) as u16 == u
        && orders::flag_dc_bit2(ctx, u) == 0
        && let Some((c, d)) = unit_action(ctx, u)
    {
        order(ctx, clan, 9, u, c, d, 0);
    }
    if unit_owner(ctx, u) == clan {
        animate_pointer(ctx, pointer::SELECT, 5);
        if pressed(ctx) {
            start_drag(ctx, tile);
        }
    }
}

/// The values of order 9, a double click on the lead unit `u`, by its type.
fn unit_action(ctx: &mut Ctx, u: u16) -> Option<(u16, u16)> {
    match unit_kind(ctx, u) {
        7 => Some((2, 2)),
        5 => Some((2, 1)),
        6 => Some((2, 0)),
        0xd => {
            let members = ops::member_list(ctx, u);
            if groups::count_matching(ctx, members, 2, 1) as u16 != 0 { Some((2, 1)) } else { Some((1, 0)) }
        }
        kind => (kinds::class_0b_11(ctx, kind as u32) as u8 != 0).then_some((1, 0)),
    }
}

/// Whether the selected building can shoot at target `id` of kind `kind`.
fn selected_reaches(ctx: &mut Ctx, clan: u8, kind: u8, id: u16) -> bool {
    if buildings::selected(ctx, clan) == 0xffff {
        return false;
    }
    let building = buildings::selected(ctx, clan);
    threats::target_in_range(ctx, building, kind, id) as u8 != 0
}

/// An attack on target `id` (a unit, kind 1, or a building, 3).
fn attack(ctx: &mut Ctx, clan: u8, kind: u8, id: u16) {
    animate_pointer(ctx, pointer::ATTACK, 6);
    if clicked(ctx) {
        order(ctx, clan, 0xe, kind as u16, id, 0, 0);
    }
}

/// A building under the pointer, with units selected.
fn building_for_units(ctx: &mut Ctx, clan: u8, tile: u16) {
    let b = GAUGE_BUILDING.get(ctx);
    if CURSOR_MODE.get(ctx) == 8 {
        gather_from_building(ctx, clan, tile, b);
        return;
    }
    if buildings::is_enemy(ctx, b, clan) != 0 && buildings::is_under_construction(ctx, b) == 0 {
        if matches!(buildings::kind_value(ctx, b), 0x10 | 2) && all_of_kind(ctx, clan, 0xa) {
            animate_pointer(ctx, pointer::ENVOY, 2);
            if clicked(ctx) {
                order(ctx, clan, 0x10, 3, b, 0, 0);
            }
        } else if scan::check_class_a(ctx, clan, 3, b) != 0 {
            attack(ctx, clan, 3, b);
        }
        return;
    }
    animate_pointer(ctx, pointer::SELECT, 5);
    let lead = lists::first_slot_reg(ctx, clan) as u16;
    if unit_kind(ctx, lead) == 7
        && (buildings::is_complete_reg(ctx, b) as u8 == 0 || buildings::alternate_progress_reg(ctx, b) as u16 != 0)
    {
        animate_pointer(ctx, pointer::WORK, 6);
        if clicked(ctx) {
            order(ctx, clan, 0x14, 3, b, 0, 0);
            flash_arrow(ctx, tile);
        }
        return;
    }
    if mends_at(ctx, clan, b) {
        if buildings::is_complete_reg(ctx, b) as u8 != 0 {
            animate_pointer(ctx, pointer::MEND, 2);
            if clicked(ctx) {
                order(ctx, clan, 0x15, b, 0, 0, 0);
            }
        }
        return;
    }
    if walk::admits(ctx, clan, 3, b) != 0 && scan::any_flag_dc_bit2(ctx, clan as u32) as u8 == 0 {
        if buildings::is_complete_reg(ctx, b) as u8 != 0 {
            animate_pointer(ctx, pointer::ENTER, 6);
            if buildings::kind_value(ctx, b) == 0x15 {
                animate_pointer(ctx, pointer::ENTER_15, 9);
            }
            if clicked(ctx) {
                order(ctx, clan, 0x10, 3, b, 0, 0);
            }
        } else {
            set_pointer(ctx, pointer::REFUSED, 0);
            if clicked(ctx) {
                move_to(ctx, clan, tile);
            }
        }
        return;
    }
    own_building(ctx, clan, tile, b);
}

/// Whether there are hurt units, all of the class that building `b` of the clan's mends (kind 0x13
/// class B, kind 0xe the vehicles).
fn mends_at(ctx: &mut Ctx, clan: u8, b: u16) -> bool {
    let list = clan as u32;
    if scan::any_changed(ctx, clan) as u8 == 0 || building_owner(ctx, b) != clan {
        return false;
    }
    let fits = scan::all_class_b(ctx, list) as u8 != 0 && buildings::kind_value(ctx, b) == 0x13
        || scan::all_class_0b_11(ctx, list) as u8 != 0 && buildings::kind_value(ctx, b) == 0xe;
    fits && scan::any_flag_dc_bit2(ctx, list) as u8 == 0
}

/// Mode 8 on a building: the gatherers can start from a storage of the clan's.
fn gather_from_building(ctx: &mut Ctx, clan: u8, tile: u16, b: u16) {
    if building_owner(ctx, b) == clan
        && buildings::kind_value(ctx, b) == 3
        && (all_of_kind(ctx, clan, 5) || all_of_kind(ctx, clan, 7) || all_of_kind(ctx, clan, 6))
    {
        animate_pointer_slowly(ctx, pointer::GATHER_FROM, 3);
        if clicked(ctx) {
            let kind = if all_of_kind(ctx, clan, 7) {
                2
            } else if all_of_kind(ctx, clan, 5) {
                1
            } else {
                0
            };
            gather_from(ctx, 3, b, kind);
        }
        return;
    }
    set_pointer(ctx, pointer::REFUSED, 0);
    if clicked(ctx) {
        move_to(ctx, clan, tile);
    }
}

/// Keeps the first click of a gathering order; the next one says where to (mode 9).
fn gather_from(ctx: &mut Ctx, from_kind: u16, from: u16, kind: u8) {
    CURSOR_MODE.set(ctx, 9);
    GATHER_FROM_KIND.set(ctx, from_kind);
    GATHER_FROM.set(ctx, from);
    GATHER_KIND.set(ctx, kind);
}

/// A building under the pointer, with no unit selected.
fn building_alone(ctx: &mut Ctx, clan: u8, tile: u16) {
    let b = GAUGE_BUILDING.get(ctx);
    if buildings::selected(ctx, clan) == b && MOUSE_VIEW_FLAG.get(ctx) != 0 {
        order(ctx, clan, 0x21, b, 0, 0, 0);
        return;
    }
    if selected_reaches(ctx, clan, 3, b) && building_owner(ctx, b) != clan && building_owner(ctx, b) != NOBODY {
        attack(ctx, clan, 3, b);
        return;
    }
    own_building(ctx, clan, tile, b);
}

/// Nothing to do with building `b` but to select it, if it is the clan's.
fn own_building(ctx: &mut Ctx, clan: u8, tile: u16, b: u16) {
    if building_owner(ctx, b) == clan {
        animate_pointer(ctx, pointer::SELECT, 5);
        if pressed(ctx) {
            start_drag(ctx, tile);
        }
    }
}

/// The ground, with units selected: something to gather there, or a place to go to. The original
/// also looks here for a storage under the pointer, but there is no building when it gets here.
fn ground(ctx: &mut Ctx, clan: u8, tile: u16) {
    let list = clan as u32;
    let marker = |ctx: &mut Ctx| tiles::tile_marker_index_reg(ctx, tile) as u8;
    let food = tiles::tile_class_is_1d_to_34(ctx, tile) as u8 != 0 || marker(ctx) == 1;
    if food && scan::mode_fit_reg(ctx, list, 1) as u8 != 0 {
        gather_on_ground(ctx, clan, tile, 1);
        return;
    }
    let stone = tiles::tile_image_is_251_or_255(ctx, tile as u32) as u8 != 0 || marker(ctx) == 2;
    if stone && scan::mode_fit_reg(ctx, list, 2) as u8 != 0 {
        gather_on_ground(ctx, clan, tile, 2);
        return;
    }
    if marker(ctx) == 0 && scan::mode_fit_reg(ctx, list, 0) as u8 != 0 {
        gather_on_ground(ctx, clan, tile, 0);
        return;
    }
    if CURSOR_MODE.get(ctx) == 8 {
        set_pointer(ctx, pointer::REFUSED, 0);
        return;
    }
    if closed(ctx, clan, tile) && scan::none_of_10_11(ctx, list) as u8 != 0 {
        set_pointer(ctx, pointer::REFUSED, 0);
        return;
    }
    animate_pointer(ctx, pointer::MOVE, 8);
    if clicked(ctx) {
        move_to(ctx, clan, tile);
    }
}

/// Whether `tile` is closed to those who walk, as far as `clan` sees or remembers it.
pub(crate) fn closed(ctx: &mut Ctx, clan: u8, tile: u16) -> bool {
    let t = tile as u32;
    if tiles::fog_revealed(ctx, t, clan) as u8 != 0 {
        tiles::tile_flags_any(ctx, t, 1) as u8 != 0
    } else {
        map::tile_flag(ctx, t) as u8 != 0
    }
}

/// Something on `tile` that gatherers of `kind` (0 type 6, 1 type 5, 2 type 7) can take.
fn gather_on_ground(ctx: &mut Ctx, clan: u8, tile: u16, kind: u8) {
    if CURSOR_MODE.get(ctx) == 8 {
        animate_pointer_slowly(ctx, pointer::GATHER_FROM, 3);
        if clicked(ctx) {
            let from_kind = match kind {
                1 if tiles::tile_class_is_1d_to_34(ctx, tile) as u8 != 0 => 1,
                2 if tiles::tile_image_is_251_or_255(ctx, tile as u32) as u8 != 0 => 0,
                _ => 2,
            };
            gather_from(ctx, from_kind, tile, kind);
        }
        return;
    }
    animate_pointer(ctx, pointer::WORK, 6);
    if !clicked(ctx) {
        return;
    }
    match kind {
        1 => {
            let code = if tiles::tile_class_is_1d_to_34(ctx, tile) as u8 != 0 { 7 } else { 0x12 };
            order(ctx, clan, code, tile, 0, 0, 0);
        }
        2 => {
            if tiles::tile_class_is_42_to_44(ctx, tile) as u8 != 0 {
                order(ctx, clan, 0x12, tile, 0, 0, 0);
            } else {
                let owner = LIST_OWNER.get(ctx);
                order(ctx, owner, 6, tile, 0, 0, 0);
            }
        }
        _ => {
            if tiles::tile_class_is_42_to_44(ctx, tile) as u8 == 0 {
                return;
            }
            order(ctx, clan, 0x12, tile, 0, 0, 0);
        }
    }
    flash_arrow(ctx, tile);
}
