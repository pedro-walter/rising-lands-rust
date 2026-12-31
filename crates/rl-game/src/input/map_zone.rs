//! The map: the tile under the pointer, the cursor modes and the selection rectangle.

use super::*;
use crate::hud::rally;
use crate::layout::TICK_COUNTER;
use crate::layout::map::TILE_OCCUPANT_PTR;
use crate::layout::misc::{
    CAST_SECTION, DRAG_FROM, DRAG_TO, GATHER_FROM, GATHER_FROM_KIND, GATHER_KIND, LEAD_SLOT, MOUSE_VIEW_FLAG,
    SELECTION_X0, SELECTION_X1, SELECTION_Y0, SELECTION_Y1, STEAL_KIND,
};
use crate::layout::sprites::DEFAULT_TABLE;
use crate::layout::trade::CLICK_RESET_BYTE;
use crate::layout::units::LIST_OWNER;
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::lists::{scan, walk};
use crate::map::tiles;
use crate::multiplayer::ahead;
use crate::units::{self, events, kinds, ops, select};
use crate::{buildings::placement, buildings::threats, sections};

/// What the pointer is on: a unit (kind 1), a building (3) or the ground (5), with its number.
#[derive(Clone, Copy)]
struct Aim {
    kind: u8,
    id: u16,
}

/// Zone 0.
pub(super) fn handle(ctx: &mut Resumable, input: &mut Input) {
    if let Some(tile) = tile_under_pointer(ctx) {
        on_tile(ctx, input, tile);
    }
    drag(ctx, input.clan);
}

/// The tile (`y << 8 | x`) under the pointer, if it is inside the part of the view that shows.
pub(crate) fn tile_under_pointer(ctx: &mut Ctx) -> Option<u16> {
    let (x, y) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
    let column = (x / 32).wrapping_add(VIEW_X.get(ctx));
    let row = (y / 32).wrapping_add(VIEW_Y.get(ctx));
    let tile = (row << 8).wrapping_add(column);
    let border = VIEW_OFFSET_BYTE.get(ctx) as i8 as i32 * 32;
    let inside = |v: u16, size: u16| (border..size as i32 * 32 - border).contains(&(v as i32));
    let (w, h) = (VIEW_W.get(ctx), VIEW_H.get(ctx));
    (inside(x, w) && inside(y, h)).then_some(tile)
}

fn on_tile(ctx: &mut Resumable, input: &mut Input, tile: u16) {
    let clan = input.clan;
    let owner = LIST_OWNER.get(ctx);
    if tiles::plane_bit10_clear(ctx, tile as u32, owner) as u8 == 0
        && CURSOR_MODE.get(ctx) != 5
        && CAST_SECTION.get(ctx) != 0
        && CURSOR_MODE.get(ctx) != 0xd
        && CURSOR_MODE.get(ctx) != rally::MODE
    {
        unexplored(ctx, clan, tile);
        return;
    }
    preview_tile(ctx, input, tile);
    let aim = aim(ctx, input, tile);
    match CURSOR_MODE.get(ctx) {
        1 => {
            animate_pointer(ctx, pointer::MOVE, 8);
            if clicked(ctx) {
                order(ctx, clan, 5, tile, 0, 0, 0);
                CURSOR_MODE.set(ctx, 0);
            }
        }
        2 => attack(ctx, clan, aim),
        3 => place_building(ctx, clan, tile),
        5 => cast(ctx, clan, tile),
        7 => demolish(ctx, clan, tile),
        9 => gather_to(ctx, clan, tile),
        0xa => {
            let f = lead_slot(ctx, clan);
            if f == 0xffff || unit_kind(ctx, f) != 0xe || walk::any_type_0e_ready(ctx, clan as u32) as u8 != 0 {
                reset_cursor(ctx);
                return;
            }
            animate_pointer_slowly(ctx, pointer::GATHER_TO, 3);
            if clicked(ctx) {
                order(ctx, clan, 0x20, tile, 0, 0, 0);
            }
        }
        0xb => steal(ctx, clan),
        0xc => {
            let u = UNIT_ALWAYS_ROW.get(ctx);
            if u == 0xffff || walk::listable_reg(ctx, u) as u8 == 0 {
                return;
            }
            animate_pointer(ctx, pointer::SELECT, 5);
            if CLICK_FLAG.get(ctx) != 0 {
                order(ctx, clan, 0x24, u, 0, 0, 0);
            }
        }
        0xd => cast_from_building(ctx, clan, tile),
        rally::MODE => rally_point::aim(ctx, clan, tile),
        _ => target::handle(ctx, clan, tile),
    }
}

/// A tile the clan has not explored, unless the cursor casts a spell: units can only move to it.
fn unexplored(ctx: &mut Ctx, clan: u8, tile: u16) {
    if !has_units(ctx, clan) {
        return;
    }
    if CURSOR_MODE.get(ctx) != 0 {
        set_pointer(ctx, pointer::REFUSED, 0);
        return;
    }
    animate_pointer(ctx, pointer::MOVE, 8);
    if clicked(ctx) {
        order(ctx, clan, 5, tile, 0, 0, 0);
    }
}

/// The panel preview of what grows or lies on `tile`.
fn preview_tile(ctx: &mut Ctx, input: &mut Input, tile: u16) {
    if tiles::tile_class_is_42_to_44(ctx, tile) as u8 != 0 {
        let index = tiles::tile_marker_index_reg(ctx, tile) as u8;
        input.preview = util::dword_table_get(ctx, index as u16 + 0x28);
        input.value = map::aux_for_class(ctx, tile) as u16;
    } else if tiles::tile_class_is_1d_to_34(ctx, tile) as u8 != 0 {
        input.preview = util::dword_table_get(ctx, 0x2c);
    } else if tiles::tile_image_is_251_or_255(ctx, tile as u32) as u8 != 0 {
        input.preview = util::dword_table_get(ctx, 0x5b);
        let footprint = map::find_footprint(ctx, tile) as u16;
        input.value = map::footprint_value(ctx, footprint);
        input.gradual = false;
    } else if tiles::tile_class_46_with_aux(ctx, tile as u32, input.clan) as u8 != 0 {
        input.preview = util::dword_table_get(ctx, 0x33);
        input.value = 0xffff;
        input.gradual = false;
    }
}

/// Finds the building and the unit on `tile` and previews them. A double click on a unit of the
/// player's plays its sound.
fn aim(ctx: &mut Ctx, input: &mut Input, tile: u16) -> Aim {
    let mut aim = Aim { kind: 5, id: tile };
    if tiles::fog_revealed(ctx, tile as u32, input.clan) as u8 == 0 {
        return aim;
    }
    let at = TILE_OCCUPANT_PTR.get(ctx).wrapping_add(tile as u32 * 2);
    let building = if ctx.rd8(at.wrapping_add(1)) & 0x80 != 0 { (ctx.rd16(at) & 0x7fe0) >> 5 } else { 0xffff };
    GAUGE_BUILDING.set(ctx, building);
    if building != 0xffff {
        aim = Aim { kind: 3, id: building };
        let kind = buildings::kind_value(ctx, building);
        input.preview = buildings::type_field_13_addr(ctx, kind);
        input.value = 0xffff;
    }
    let unit = ops::unit_on_tile_any(ctx, tile);
    UNIT_ALWAYS_ROW.set(ctx, unit);
    if unit != 0xffff {
        aim = Aim { kind: 1, id: unit };
        let kind = unit_kind(ctx, unit);
        input.preview = records::stats_field_addr(ctx, kind);
        input.value = 0xffff;
        let owner = LIST_OWNER.get(ctx);
        if lists::unit_on_list_reg(ctx, owner, unit) as u8 != 0 && MOUSE_VIEW_FLAG.get(ctx) != 0 {
            let record = crate::layout::units::unit(ctx, unit as u32);
            sound::release_channel_at_jump(ctx, record.index_place());
            events::sound_for_unit(ctx, unit, 2, 0);
        }
    }
    aim
}

pub(super) fn unit_kind(ctx: &mut Ctx, slot: u16) -> u8 {
    units::kind(ctx, slot).0 as u8
}

/// The first unit on the clan's list (0xffff none), kept in [`LEAD_SLOT`].
fn lead_slot(ctx: &mut Ctx, clan: u8) -> u16 {
    let slot = lists::first_slot_reg(ctx, clan) as u16;
    LEAD_SLOT.set(ctx, slot);
    slot
}

/// Mode 2: an attack on whatever is under the pointer, by the selected building or the units.
fn attack(ctx: &mut Ctx, clan: u8, aim: Aim) {
    let building = buildings::selected(ctx, clan);
    let lead = lead_slot(ctx, clan);
    let can = if building != 0xffff {
        threats::target_in_range(ctx, building, aim.kind, aim.id) as u8 != 0
    } else if lead == 0xffff {
        return;
    } else {
        scan::check_class_a(ctx, clan, aim.kind, aim.id) != 0 || unit_kind(ctx, aim.id) == 0xa
    };
    if !can {
        set_pointer(ctx, pointer::REFUSED, 0);
        return;
    }
    animate_pointer(ctx, pointer::ATTACK, 6);
    if clicked(ctx) {
        order(ctx, clan, 0xe, aim.kind as u16, aim.id, 0, 0);
        CURSOR_MODE.set(ctx, 0);
    }
}

/// Mode 3: the site of a building.
fn place_building(ctx: &mut Ctx, clan: u8, tile: u16) {
    let lead = lead_slot(ctx, clan);
    if lead == 0xffff || unit_kind(ctx, lead) != 7 {
        reset_cursor(ctx);
        return;
    }
    if PLACING_KIND.get(ctx) == 9 && walk::any_type_07_ready(ctx, clan as u32) as u8 != 0 {
        reset_cursor(ctx);
        return;
    }
    let lead = lists::first_slot_reg(ctx, clan) as u16;
    let kind = PLACING_KIND.get(ctx);
    if placement::check_site(ctx, kind, tile, lead) as u8 == 0 || !clicked(ctx) {
        return;
    }
    let kind = PLACING_KIND.get(ctx);
    order(ctx, clan, 4, kind as u16, tile, 0, 0);
    if PLACING_KIND.get(ctx) != 9 {
        reset_cursor(ctx);
    }
}

/// Mode 5: the target of a spell of the lead unit: a tile (sections 0 and 4), a unit that is not
/// a mage (1 to 3, each with exceptions).
fn cast(ctx: &mut Ctx, clan: u8, tile: u16) {
    let lead = lead_slot(ctx, clan);
    let able = lead != 0xffff && unit_kind(ctx, lead) == 4 && {
        let mana = ops::byte_da(ctx, lead) as u8;
        let section = CAST_SECTION.get(ctx);
        mana >= sections::mana_reg(ctx, section) as u8
    };
    if !able {
        reset_cursor(ctx);
        return;
    }
    let section = CAST_SECTION.get(ctx);
    animate_pointer(ctx, pointer::CAST + section as u16 * 8, 8);
    let u = UNIT_ALWAYS_ROW.get(ctx);
    let allowed = match section {
        0 | 4 => {
            if clicked(ctx) {
                order(ctx, clan, 0x16, section as u16, 5, tile, 0);
            }
            return;
        }
        1 => {
            u != 0xffff && unit_kind(ctx, u) != 4 && {
                let kind = unit_kind(ctx, u);
                kinds::class_0b_11(ctx, kind as u32) as u8 == 0
            }
        }
        2 => {
            u != 0xffff && unit_kind(ctx, u) != 4 && {
                let kind = unit_kind(ctx, u);
                kinds::class_a(ctx, kind) != 0 && unit_kind(ctx, u) != 0x10
            }
        }
        3 => u != 0xffff,
        _ => return,
    };
    if !allowed {
        set_pointer(ctx, pointer::REFUSED, 0);
    } else if clicked(ctx) {
        order(ctx, clan, 0x16, section as u16, 1, u, 0);
    }
}

/// Mode 7: one of the clan's own buildings to demolish.
fn demolish(ctx: &mut Ctx, clan: u8, tile: u16) {
    let building = buildings::at_tile(ctx, tile);
    GAUGE_BUILDING.set(ctx, building);
    set_pointer(ctx, pointer::REFUSED, 0);
    if building == 0xffff {
        return;
    }
    if buildings::owner(ctx, building).0 as u8 != clan || buildings::is_idle(ctx, building) as u8 == 0 {
        return;
    }
    animate_pointer(ctx, pointer::DEMOLISH, 6);
    if clicked(ctx) {
        order(ctx, clan, 0xa, building, 0, 0, 0);
        if !ahead::on(ctx) {
            buildings::clear_selected(ctx, clan);
        }
    }
}

/// Mode 9: where the gatherers bring what they find at the place clicked before (mode 8).
fn gather_to(ctx: &mut Ctx, clan: u8, tile: u16) {
    let building = GAUGE_BUILDING.get(ctx);
    if building != 0xffff
        && !(buildings::is_type_3_or_4(ctx, building) != 0
            && scan::all_fit_building(ctx, clan, building) as u8 != 0
            && buildings::owner(ctx, building).0 as u8 == clan)
    {
        set_pointer(ctx, pointer::REFUSED, 0);
        return;
    }
    animate_pointer_slowly(ctx, pointer::GATHER_TO, 3);
    if !clicked(ctx) {
        return;
    }
    let code = match GATHER_FROM_KIND.get(ctx) {
        0 => Some(6),
        1 => Some(7),
        2 => Some(8),
        3 => Some(0x13),
        _ => None,
    };
    if let Some(code) = code {
        let (from, kind) = (GATHER_FROM.get(ctx), GATHER_KIND.get(ctx) as u16);
        let (what, id) = if building != 0xffff { (2, building) } else { (1, tile) };
        order(ctx, clan, code, from, what, id, kind);
    }
    CURSOR_MODE.set(ctx, 0);
    flash_arrow(ctx, tile);
}

/// Mode 0xb: a theft (`docs/re/THIEF.md`): from a kind 3 the resource picked, from a kind 7 the
/// technology (3). No clan is checked here.
fn steal(ctx: &mut Ctx, clan: u8) {
    if lead_slot(ctx, clan) == 0xffff || scan::all_of_kind(ctx, clan as u32, 8) as u8 == 0 {
        reset_cursor(ctx);
        return;
    }
    set_pointer(ctx, pointer::REFUSED, 0);
    let building = GAUGE_BUILDING.get(ctx);
    let wanted = match buildings::kind_value(ctx, building) {
        3 => STEAL_KIND.get(ctx) != 3,
        7 => STEAL_KIND.get(ctx) == 3,
        _ => false,
    };
    if !wanted {
        return;
    }
    animate_pointer(ctx, pointer::STEAL, 3);
    if clicked(ctx) {
        let what = STEAL_KIND.get(ctx);
        order(ctx, clan, 0x22, 3, building, what as u16, 0);
    }
}

/// Mode 0xd: the target of a building's spell. It ends on a press, or by itself.
fn cast_from_building(ctx: &mut Ctx, clan: u8, tile: u16) {
    buildings::selected(ctx, clan);
    animate_pointer(ctx, pointer::CAST_FAR, 8);
    if ctx.rd8(TICK_COUNTER.addr) & 0x1f == 0 {
        let left = POINTER_EXTRA.get(ctx);
        POINTER_EXTRA.set(ctx, left.wrapping_sub(1));
    }
    if pressed(ctx) || POINTER_EXTRA.get(ctx) == 0 {
        order(ctx, clan, 0x27, tile, 0, 0, 0);
        CURSOR_MODE.set(ctx, 0);
        PLACING_KIND.set(ctx, 0xff);
        POINTER_EXTRA.set(ctx, 0);
        SLOT_ROW_MODE.set(ctx, 1);
    }
}

/// Starts a selection rectangle at the pointer.
pub(super) fn start_drag(ctx: &mut Ctx, tile: u16) {
    let x = SCROLL_X.get(ctx);
    SELECTION_X0.set(ctx, x);
    let y = SCROLL_Y.get(ctx);
    SELECTION_Y0.set(ctx, y);
    DRAG_FROM.set(ctx, tile);
    SELECTION_X1.set(ctx, x.wrapping_add(1));
    DRAG_TO.set(ctx, tile);
    SELECTING.set(ctx, 1);
    SELECTION_Y1.set(ctx, y.wrapping_add(1));
}

/// The selection rectangle follows the pointer while the button is down; when it is let go, the
/// units inside are selected, or else the building under the pointer.
fn drag(ctx: &mut Ctx, clan: u8) {
    if SELECTING.get(ctx) == 0 || !pressed(ctx) {
        return;
    }
    let follow = |v: u16, size: u16| {
        let size = size as u32 * 32;
        if (v as u32) < size { v } else { (size as u16).wrapping_sub(1) }
    };
    let (x, w) = (SCROLL_X.get(ctx), VIEW_W.get(ctx));
    SELECTION_X1.set(ctx, follow(x, w));
    let (y, h) = (SCROLL_Y.get(ctx), VIEW_H.get(ctx));
    SELECTION_Y1.set(ctx, follow(y, h));
    let row = (SELECTION_Y1.get(ctx) as i16 / 32).wrapping_add(VIEW_Y.get(ctx) as i16);
    let column = (SELECTION_X1.get(ctx) as i16 / 32).wrapping_add(VIEW_X.get(ctx) as i16);
    DRAG_TO.set(ctx, (row << 8).wrapping_add(column) as u16);
    if CLICK_FLAG.get(ctx) != 0 {
        let (from, to) = (DRAG_FROM.get(ctx), DRAG_TO.get(ctx));
        // Fix C55: what is selected is shared, and changes when the order runs, on every peer.
        let units = if ahead::on(ctx) {
            select::any_in_rect(ctx, clan, from, to)
        } else {
            lists::leave_all_of(ctx, clan);
            select::select_in_rect(ctx, clan, from, to);
            has_units(ctx, clan)
        };
        if units {
            units_selected(ctx, clan);
        } else {
            building_selected(ctx, clan);
        }
        SELECTING.set(ctx, 0);
    }
    let (x, y) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
    set_pointer(ctx, pointer::DRAG, 0);
    SCROLL_X.set(ctx, x.wrapping_sub(7));
    SCROLL_Y.set(ctx, y.wrapping_sub(7));
}

fn units_selected(ctx: &mut Ctx, clan: u8) {
    if !ahead::on(ctx) {
        buildings::clear_selected(ctx, clan);
    }
    let (from, to) = (DRAG_FROM.get(ctx), DRAG_TO.get(ctx));
    order(ctx, clan, 1, from, to, 0, 0);
    let unit = UNIT_ALWAYS_ROW.get(ctx);
    video::set_video_params(ctx, 1, unit);
    ctx.wr16(DEFAULT_TABLE + 0x44, 0);
}

fn building_selected(ctx: &mut Ctx, clan: u8) {
    let building = GAUGE_BUILDING.get(ctx);
    video::set_video_params(ctx, 3, building);
    let building = GAUGE_BUILDING.get(ctx);
    if building == 0xffff || buildings::owner(ctx, building).0 as u8 != clan {
        return;
    }
    order(ctx, clan, 2, building, 0, 0, 0);
    if !ahead::on(ctx) {
        buildings::events::claim_clan_slot(ctx, building);
    }
    ctx.wr16(DEFAULT_TABLE + 0x3c, 0);
    ctx.wr16(DEFAULT_TABLE + 0x3e, 0);
    if buildings::kind_value(ctx, building) == 0x10 {
        CLICK_RESET_BYTE.set(ctx, 1);
        slots::layout_slots(ctx, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    fn view(ctx: &mut Ctx) {
        for (g, v) in [(VIEW_X, 4), (VIEW_Y, 6), (VIEW_W, 25), (VIEW_H, 17)] {
            g.set(ctx, v);
        }
    }

    #[test]
    fn the_tile_under_the_pointer_is_inside_the_border() {
        let mut b = FlatBackend::default();
        let ctx = &mut b.ctx();
        view(ctx);
        let mut at = |x, y, border| {
            SCROLL_X.set(ctx, x);
            SCROLL_Y.set(ctx, y);
            VIEW_OFFSET_BYTE.set(ctx, border);
            tile_under_pointer(ctx)
        };
        assert_eq!(at(0, 0, 0), Some(0x0604));
        assert_eq!(at(799, 543, 0), Some(0x161c));
        assert_eq!(at(799, 544, 0), None);
        assert_eq!(at(31, 40, 1), None);
        assert_eq!(at(32, 32, 1), Some(0x0705));
        assert_eq!(at(768, 32, 1), None);
    }

    #[test]
    fn a_drag_follows_the_pointer_inside_the_view() {
        let mut b = FlatBackend::default();
        let ctx = &mut b.ctx();
        view(ctx);
        SELECTING.set(ctx, 1);
        SCROLL_FLAG.set(ctx, 1);
        SCROLL_X.set(ctx, 810);
        SCROLL_Y.set(ctx, 100);
        drag(ctx, 0);
        assert_eq!((SELECTION_X1.get(ctx), SELECTION_Y1.get(ctx)), (799, 100));
        assert_eq!(DRAG_TO.get(ctx), 0x091c);
        assert_eq!((SCROLL_X.get(ctx), SCROLL_Y.get(ctx)), (803, 93), "the pointer sprite's centre");
        assert_eq!(POINTER_BASE.get(ctx), pointer::DRAG);
    }
}
