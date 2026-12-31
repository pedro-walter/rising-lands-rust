//! The input handler of the game screen: what the mouse and the keys ask for, once a tick.

pub mod group_press;
pub(crate) mod map_zone;
pub(crate) mod rally_point;
mod queue_row;
mod slot_row;
pub(crate) mod target;

use crate::buildings::{self, placement::CURSOR_MODE, placement::PLACING_KIND};
use crate::hud::panels::GAUGE_BUILDING;
use crate::hud::view_marks::{SLOT_HIGHLIGHT, SLOT_ROW_MODE};
use crate::input::group_press::GroupKey;
use crate::layout::TICK_COUNTER;
use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, SCROLL_FLAG, SCROLL_X, SCROLL_Y, VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::misc::{
    ANIM_TICK, ARROW_FRAME, ARROW_TILE, BYTE_4E05AA, BYTE_4E05AB, DIGIT_KEY, INFO_PANEL_ON, MINIMAP_DRAG, MOUSE_B_FLAG,
    MOUSE_C_FLAG, PANEL_COUNTERS, POINTER_BASE, POINTER_EXTRA, POINTER_OFFSET, POINTER_ZONE, SELECTING, STEP_COUNT, STEP_KEY,
    STEP_LIMIT, STEP_VALUE, WINDOW_DRAG,
};
use crate::layout::sprites::POINT_DRIFT;
use crate::layout::trade::CLICK_FLAG;
use crate::layout::units::{SHOW_ALL_ROWS, UNIT_ALWAYS_ROW};
use crate::misc::{animation, fx, slots, small, util};
use crate::port::{Ctx, Mem, Resumable, port};
use crate::units::{records, squad_orders};
use crate::{lists, map, minimap, sound, trade, video, window};
use rl_mem::Global;

/// The handler's frame: six saved registers and 0x38 bytes of locals, below the entry ESP.
const FRAME: u32 = 0x50;
/// The locals other functions write through a pointer, by their offset in the frame.
const COST_A: u32 = 0x20;
const COST_B: u32 = 0x18;
const COST_C: u32 = 0x1c;
const MAP_X: u32 = 0x10;
const MAP_Y: u32 = 0x0c;

/// The loop counter [`crate::layout::buildings::LOOP_FLAGS`], as the dword it is.
const LOOP_COUNT: Global<u32> = Global::new(crate::layout::buildings::LOOP_FLAGS.addr);
/// [`POINTER_OFFSET`] as the dword the handler writes.
const POINTER_FRAME: Global<u32> = Global::new(POINTER_OFFSET.addr);

/// The pointer's first sprite (the frames of each follow it).
mod pointer {
    pub const ARROW: u16 = 0x1dd8;
    pub const SELECT: u16 = 0x1df0;
    pub const MOVE: u16 = 0x1df5;
    pub const ATTACK: u16 = 0x1dfd;
    pub const GRAB: u16 = 0x1e0b;
    pub const DRAG: u16 = 0x1e0c;
    pub const REFUSED: u16 = 0x1e0e;
    pub const WORK: u16 = 0x1e10;
    pub const ENTER: u16 = 0x1e16;
    pub const DEMOLISH: u16 = 0x1e1c;
    pub const MEND: u16 = 0x1e3b;
    pub const GATHER_FROM: u16 = 0x1e3d;
    pub const GATHER_TO: u16 = 0x1e40;
    pub const REPAIR: u16 = 0x1e6d;
    pub const ENVOY: u16 = 0x1e6f;
    pub const CAST: u16 = 0x1e71;
    pub const CAST_FAR: u16 = 0x1e99;
    pub const STEAL: u16 = 0x1ea9;
    pub const ENTER_15: u16 = 0x1eac;
}

/// What a tick of the handler keeps.
struct Input {
    clan: u8,
    /// The lowest address of the frame.
    frame: u32,
    /// The text previewed in the panel (the address of a string or record, 0 none) and the value
    /// that goes with it.
    preview: u32,
    value: u16,
    /// A new preview is shown a step at a time, not at once.
    gradual: bool,
}

/// Queues order `code` with its four values in the clan's command record.
fn order(ctx: &mut Ctx, clan: u8, code: u16, b: u16, c: u16, d: u16, e: u16) {
    small::set_record(ctx, clan, code, b, c, d, e);
}

fn set_pointer(ctx: &mut Ctx, base: u16, frame: u32) {
    POINTER_BASE.set(ctx, base);
    POINTER_FRAME.set(ctx, frame);
}

/// The pointer `base` with `frames` frames that follow the loop counter.
fn animate_pointer(ctx: &mut Ctx, base: u16, frames: u32) {
    let frame = LOOP_COUNT.get(ctx) % frames;
    set_pointer(ctx, base, frame);
}

/// The same, following the panel's slower animation counter.
fn animate_pointer_slowly(ctx: &mut Ctx, base: u16, frames: u32) {
    let frame = ANIM_TICK.get(ctx) % frames;
    set_pointer(ctx, base, frame);
}

/// Whether the left button is down.
fn pressed(ctx: &Ctx) -> bool {
    SCROLL_FLAG.get(ctx) != 0
}

/// Whether the left button was pressed and let go.
fn clicked(ctx: &Ctx) -> bool {
    pressed(ctx) && CLICK_FLAG.get(ctx) != 0
}

/// Goes back to the plain cursor.
fn reset_cursor(ctx: &mut Ctx) {
    SELECTING.set(ctx, 0);
    PLACING_KIND.set(ctx, 0xff);
    CURSOR_MODE.set(ctx, 0);
    SLOT_ROW_MODE.set(ctx, 1);
}

/// Flashes the map arrow on `tile`.
fn flash_arrow(ctx: &mut Ctx, tile: u16) {
    ARROW_TILE.set(ctx, tile);
    ARROW_FRAME.set(ctx, 0x1e03);
}

fn has_units(ctx: &mut Ctx, clan: u8) -> bool {
    lists::len_flags(ctx, clan) as u8 != 0
}

/// Virtual keys.
mod vk {
    pub const RETURN: u32 = 0xd;
    pub const SHIFT: u32 = 0x10;
    pub const CONTROL: u32 = 0x11;
    pub const MENU: u32 = 0x12;
    pub const ESCAPE: u32 = 0x1b;
    pub const SPACE: u32 = 0x20;
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    pub const DELETE: u32 = 0x2e;
    pub const E: u32 = 0x45;
    pub const R: u32 = 0x52;
    pub const X: u32 = 0x58;
}

/// Whether `key` is down (a poll, which yields if it is).
fn key_down(ctx: &mut Resumable, key: u32) -> bool {
    (ctx.get_async_key_state(key) as u16 as i16) < 0
}

/// Whether `key` is down or was pressed since the last poll.
fn key_hit(ctx: &mut Resumable, key: u32) -> bool {
    ctx.get_async_key_state(key) as u16 != 0
}

/// Guest `0x429278`: handles the mouse and the keys on the game screen for `clan`, once a tick:
/// scrolls the view, picks the pointer sprite, the cursor mode and the panel preview for what is
/// under the pointer, and queues the orders given.
#[port(0x429278, frame = 0x50, abi = "eax=clan:u8", check = 0x1f99_ed1f, clobbers = "eax, eflags", resumable)]
pub fn handle(ctx: &mut Resumable, clan: u8) {
    let frame = ctx.sp().wrapping_sub(FRAME);
    let mut input = Input { clan, frame, preview: 0, value: 0xffff, gradual: true };
    POINTER_BASE.set(ctx, pointer::ARROW);
    for i in 0..4 {
        PANEL_COUNTERS.set(ctx, i, 0);
    }
    POINTER_FRAME.set(ctx, 0);
    SHOW_ALL_ROWS.set(ctx, 0);
    INFO_PANEL_ON.set(ctx, 0);
    SLOT_HIGHLIGHT.set(ctx, 0xffff);
    UNIT_ALWAYS_ROW.set(ctx, 0xffff);
    GAUGE_BUILDING.set(ctx, 0xffff);
    if key_down(ctx, vk::ESCAPE) {
        if small::byte_4e1b0e(ctx) == 0 {
            order(ctx, clan, 0xd, 0, 0, 0, 0);
            while key_down(ctx, vk::ESCAPE) {}
            // A file name read later, when a saved game is loaded, has this word in its tail.
            ctx.call_residue(0, 0x42_933a);
            sound::release_all_channels_jump(ctx, 0, 0, 0);
            return;
        }
        animation::close_movie(ctx);
    }
    if pressed(ctx) {
        let base = POINTER_BASE.get(ctx);
        POINTER_BASE.set(ctx, base.wrapping_add(8));
    }
    find_zone(ctx);
    let queued = queue_row::find(ctx, clan);
    if DIGIT_KEY.get(ctx) != 0 {
        digit(ctx, clan);
    }
    mode_keys(ctx, clan);
    view_keys(ctx);
    if CURSOR_MODE.get(ctx) == 0xd {
        let id = buildings::selected(ctx, clan);
        buildings::events::change_sound(ctx, id, 2, 0);
    }
    let on_button = rally_point::handle(ctx, clan);
    match POINTER_ZONE.get(ctx) {
        _ if on_button => {}
        0xb if let Some(cell) = queued => queue_row::handle(ctx, &mut input, cell),
        0 => map_zone::handle(ctx, &mut input),
        zone @ 1..=8 => edge_zone(ctx, zone),
        0xa => minimap_zone(ctx, &input),
        0xb => slot_row::handle(ctx, &mut input),
        0x1a => window_zone(ctx, clan),
        0x1b if clicked(ctx) => squad_orders::message_movie(ctx),
        zone @ 0x1c..=0x1f if clicked(ctx) => order(ctx, clan, 0x26, clan as u16, zone - 0x1c, 0, 0),
        _ => {}
    }
    step_preview(ctx, &input);
}

/// Counts the steps of the panel preview and keeps it, then drifts the points.
fn step_preview(ctx: &mut Ctx, input: &Input) {
    if STEP_KEY.get(ctx) != input.preview {
        let count = if input.gradual { 1 } else { STEP_LIMIT.get(ctx) };
        STEP_COUNT.set(ctx, count);
    } else {
        let count = STEP_COUNT.get(ctx);
        if count < STEP_LIMIT.get(ctx) {
            STEP_COUNT.set(ctx, count + 1);
        }
    }
    STEP_KEY.set(ctx, input.preview);
    STEP_VALUE.set(ctx, input.value);
    if ctx.rd8(POINT_DRIFT) != 0 {
        fx::drift_points(ctx);
    }
}

/// Finds the zone under the pointer. A drag keeps the zone it started in.
fn find_zone(ctx: &mut Ctx) {
    if pressed(ctx) && SELECTING.get(ctx) != 0 {
        POINTER_ZONE.set(ctx, 0);
    } else if MINIMAP_DRAG.get(ctx) != 0 {
        if MOUSE_B_FLAG.get(ctx) != 0 {
            POINTER_ZONE.set(ctx, 0xa);
        } else {
            MINIMAP_DRAG.set(ctx, 0);
        }
    } else if MOUSE_B_FLAG.get(ctx) != 0 && (WINDOW_DRAG.get(ctx) != 0 || BYTE_4E05AA.get(ctx) != 0) {
        POINTER_ZONE.set(ctx, 0x1a);
    } else {
        SELECTING.set(ctx, 0);
        let zone = util::slot_at_scroll(ctx, 0);
        POINTER_ZONE.set(ctx, zone as u16);
    }
}

/// The digit key that was pressed: an order for that group; with Shift the view goes to it too.
fn digit(ctx: &mut Resumable, clan: u8) {
    if key_down(ctx, vk::CONTROL) {
        ctx.group_key(GroupKey::Modified);
        let digit = DIGIT_KEY.get(ctx);
        order(ctx, clan, 0xb, digit as u16, 0, 0, 0);
    } else {
        let shift = key_down(ctx, vk::SHIFT);
        let digit = DIGIT_KEY.get(ctx);
        order(ctx, clan, 0xc, digit as u16, 0, 0, 0);
        // P6-42: the second press of a double press moves the view too.
        // Read as the host does: the original reads no counter here, and the difftest counts reads.
        let tick = ctx.host_bytes(TICK_COUNTER.addr, 4);
        let tick = u32::from_le_bytes([tick[0], tick[1], tick[2], tick[3]]);
        let double = ctx.group_key(if shift { GroupKey::Modified } else { GroupKey::Plain { digit, tick } });
        if shift || double {
            let digit = DIGIT_KEY.get(ctx);
            records::focus_point(ctx, clan, VIEW_X.addr, VIEW_Y.addr, digit);
            centre_axis(ctx, VIEW_X, VIEW_W);
            centre_axis(ctx, VIEW_Y, VIEW_H);
            keep_in_map(ctx, VIEW_X, VIEW_W, MAP_WIDTH);
            keep_in_map(ctx, VIEW_Y, VIEW_H, MAP_HEIGHT);
        }
    }
    DIGIT_KEY.set(ctx, 0);
}

/// Moves the view's `origin` from the tile in the centre to the first one (at least 0).
fn centre_axis(ctx: &mut Ctx, origin: Global<u16>, size: Global<u16>) {
    let half = size.get(ctx) / 2;
    let v = origin.get(ctx).saturating_sub(half);
    origin.set(ctx, v);
}

/// Moves the view's `origin` back where the view would end past the map.
fn keep_in_map(ctx: &mut Ctx, origin: Global<u16>, size: Global<u16>, map_size: Global<u16>) {
    let end = origin.get(ctx) as u32 + size.get(ctx) as u32;
    let limit = map_size.get(ctx) as u32;
    if end >= limit {
        let v = origin.get(ctx).wrapping_sub((end - limit) as u16);
        origin.set(ctx, v);
    }
}

/// The keys (and the right button) that set the cursor mode.
fn mode_keys(ctx: &mut Resumable, clan: u8) {
    mode_key(ctx, vk::SHIFT, 0xc);
    if MOUSE_B_FLAG.get(ctx) != 0 && POINTER_EXTRA.get(ctx) != 0 {
        POINTER_EXTRA.set(ctx, 0);
        CURSOR_MODE.set(ctx, 0);
    }
    if MOUSE_B_FLAG.get(ctx) != 0 && POINTER_ZONE.get(ctx) != 0xb {
        if ctx.deselect_by_command() {
            // C17: the selection is part of the shared state, so every copy deselects through
            // command 0x3 when it comes round (the local copy included), not at once.
            order(ctx, clan, 0x3, 0, 0, 0, 0);
        } else {
            lists::leave_all_of(ctx, clan);
            buildings::clear_selected(ctx, clan);
        }
        BYTE_4E05AB.set(ctx, 0);
        reset_cursor(ctx);
    }
    if key_down(ctx, vk::CONTROL) {
        let gatherers = has_units(ctx, clan) && lists::scan::all_of_5_6_7_0d(ctx, clan as u32) as u8 != 0;
        if CURSOR_MODE.get(ctx) != 9 {
            if gatherers {
                CURSOR_MODE.set(ctx, 8);
            }
        } else if !gatherers {
            CURSOR_MODE.set(ctx, 0);
        }
    } else if matches!(CURSOR_MODE.get(ctx), 8 | 9) {
        CURSOR_MODE.set(ctx, 0);
    }
    mode_key(ctx, vk::DELETE, 7);
    mode_key(ctx, vk::MENU, 2);
}

/// Cursor mode `mode` while `key` is down.
fn mode_key(ctx: &mut Resumable, key: u32, mode: u16) {
    if key_down(ctx, key) {
        CURSOR_MODE.set(ctx, mode);
    } else if CURSOR_MODE.get(ctx) == mode {
        CURSOR_MODE.set(ctx, 0);
    }
}

/// The keys of the view: Space shows every group row, the arrows scroll, Enter and X centre.
fn view_keys(ctx: &mut Resumable) {
    if key_down(ctx, vk::SPACE) {
        SHOW_ALL_ROWS.set(ctx, 1);
    }
    for [(key_a, a), (key_b, b)] in [[(vk::UP, 2), (vk::DOWN, 6)], [(vk::RIGHT, 4), (vk::LEFT, 8)]] {
        let direction = if key_down(ctx, key_a) {
            a
        } else if key_down(ctx, key_b) {
            b
        } else {
            continue;
        };
        map::pan_steps(ctx, VIEW_X.addr, VIEW_Y.addr, direction, 1);
    }
    if key_hit(ctx, vk::RETURN) || key_hit(ctx, vk::X) {
        video::centre_view(ctx, VIEW_X.addr, VIEW_Y.addr);
    }
}

/// The screen's edges: scrolls the view, faster with the button down.
fn edge_zone(ctx: &mut Ctx, zone: u16) {
    let held = pressed(ctx);
    let base = if held { 0x1ddf } else { 0x1dd7 };
    set_pointer(ctx, base + zone, 0);
    map::pan_steps(ctx, VIEW_X.addr, VIEW_Y.addr, zone, if held { 2 } else { 1 });
}

/// The minimap: a click sends the units there, or moves the view; the right button drags it.
fn minimap_zone(ctx: &mut Ctx, input: &Input) {
    if has_units(ctx, input.clan) {
        animate_pointer(ctx, pointer::MOVE, 8);
    }
    if MOUSE_B_FLAG.get(ctx) != 0 {
        POINTER_BASE.set(ctx, pointer::GRAB);
        if MINIMAP_DRAG.get(ctx) == 0 {
            MINIMAP_DRAG.set(ctx, 1);
            let (x, y) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
            minimap::set_relative(ctx, x, y);
        } else {
            let (x, y) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
            minimap::place(ctx, x, y);
            slots::layout_slots(ctx, 1);
        }
    } else {
        MINIMAP_DRAG.set(ctx, 0);
    }
    if !pressed(ctx) {
        return;
    }
    minimap::position(ctx, input.frame + MAP_X, input.frame + MAP_Y);
    let units = has_units(ctx, input.clan);
    let x = SCROLL_X.get(ctx).wrapping_sub(ctx.rd16(input.frame + MAP_X));
    let y = SCROLL_Y.get(ctx).wrapping_sub(ctx.rd16(input.frame + MAP_Y));
    if units {
        let tile = minimap::tile_at(ctx, x, y) as u16;
        order(ctx, input.clan, 5, tile, 0, 0, 0);
    } else {
        minimap::centre_on(ctx, x, y, VIEW_X.addr, VIEW_Y.addr);
    }
}

/// The trade window: the right button drags it, the left clicks in it.
fn window_zone(ctx: &mut Ctx, clan: u8) {
    if MOUSE_B_FLAG.get(ctx) != 0 {
        POINTER_BASE.set(ctx, pointer::GRAB);
        if WINDOW_DRAG.get(ctx) == 0 {
            WINDOW_DRAG.set(ctx, 1);
            let (x, y) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
            window::rect_offset(ctx, x, y);
        } else {
            let (x, y) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
            window::place_rect(ctx, x, y);
            slots::layout_slots(ctx, 1);
        }
    } else {
        WINDOW_DRAG.set(ctx, 0);
    }
    trade::panel::click_state(ctx, clan);
}

#[cfg(test)]
mod map_tests;
#[cfg(test)]
mod queue_row_tests;
#[cfg(test)]
mod rally_point_tests;
#[cfg(test)]
mod zone_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    fn with_ctx(f: impl FnOnce(&mut Ctx)) {
        f(&mut FlatBackend::default().ctx());
    }

    #[test]
    fn no_key_is_polled_twice_and_the_start_values_are_set() {
        let mut b = FlatBackend::default();
        b.polls_left = 12;
        let mut ctx = b.resumable_ctx();
        // A zone that is none.
        ctx.wr16(crate::layout::misc::SLOT_FIRST.addr, 9);
        ctx.wr16(crate::layout::misc::SLOT_LAST.addr, 9);
        POINTER_FRAME.set(&mut ctx, 0x1_0005);
        SCROLL_FLAG.set(&mut ctx, 1);
        handle(&mut Resumable::enter(&mut ctx), 0);
        assert_eq!(POINTER_ZONE.get(&ctx), 9);
        assert_eq!((POINTER_BASE.get(&ctx), POINTER_FRAME.get(&ctx)), (0x1de0, 0));
        assert_eq!((UNIT_ALWAYS_ROW.get(&ctx), GAUGE_BUILDING.get(&ctx)), (0xffff, 0xffff));
        assert_eq!(STEP_VALUE.get(&ctx), 0xffff);
        assert_eq!(b.polls_left, 0);
    }

    #[test]
    fn a_drag_keeps_the_zone_it_started_in() {
        with_ctx(|ctx| {
            let mut zone = |flags: [u8; 4]| {
                POINTER_ZONE.set(ctx, 0x77);
                SCROLL_FLAG.set(ctx, flags[0]);
                SELECTING.set(ctx, flags[0]);
                MOUSE_B_FLAG.set(ctx, flags[1]);
                MINIMAP_DRAG.set(ctx, flags[2]);
                WINDOW_DRAG.set(ctx, flags[3]);
                find_zone(ctx);
                (POINTER_ZONE.get(ctx), MINIMAP_DRAG.get(ctx))
            };
            assert_eq!(zone([1, 1, 1, 1]), (0, 1), "a selection");
            assert_eq!(zone([0, 1, 1, 1]), (0xa, 1), "the minimap");
            assert_eq!(zone([0, 1, 0, 1]), (0x1a, 0), "the trade window");
            assert_eq!(zone([0, 0, 1, 0]), (0x77, 0), "the minimap let go: the zone is left for a tick");
        });
    }

    #[test]
    fn the_view_is_centred_and_kept_on_the_map() {
        with_ctx(|ctx| {
            let mut centred = |tile: u16| {
                VIEW_X.set(ctx, tile);
                VIEW_W.set(ctx, 25);
                MAP_WIDTH.set(ctx, 64);
                centre_axis(ctx, VIEW_X, VIEW_W);
                keep_in_map(ctx, VIEW_X, VIEW_W, MAP_WIDTH);
                VIEW_X.get(ctx)
            };
            assert_eq!([centred(5), centred(30), centred(62)], [0, 18, 39]);
        });
    }

    #[test]
    fn the_preview_steps_up_to_its_limit() {
        with_ctx(|ctx| {
            STEP_LIMIT.set(ctx, 3);
            let mut step = |preview, gradual| {
                step_preview(ctx, &Input { clan: 0, frame: 0, preview, value: 7, gradual });
                STEP_COUNT.get(ctx)
            };
            assert_eq!([step(0x10, true), step(0x10, true), step(0x10, true), step(0x10, true)], [1, 2, 3, 3]);
            assert_eq!(step(0x20, false), 3, "at once");
            assert_eq!((STEP_KEY.get(ctx), STEP_VALUE.get(ctx)), (0x20, 7));
        });
    }
}
