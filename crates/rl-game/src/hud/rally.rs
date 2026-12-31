//! The rally points on the screen (fix C54, P6-85): the flag button in the panel of a building that can have one, the
//! dots and the flag on the map, the button's name. Only what the player at this machine sees, and only while one
//! plays ([`crate::port::Backend::rally_on_screen`]): the panel's table and the picture are in recordings and replays.

use super::view_marks::{EMPTY_SLOT, set_slot};
use crate::buildings::area::occupied_centre;
use crate::buildings::placement::CURSOR_MODE;
use crate::buildings::rally::{self, TO_BUILDING, Target};
use crate::buildings::{self, corner_tile};
use crate::input::map_zone::tile_under_pointer;
use crate::input::rally_point::aim_at;
use crate::layout::TICK_COUNTER;
use crate::layout::map::{SCROLL_X, SCROLL_Y, VIEW_X, VIEW_Y};
use crate::layout::misc::{POINTER_ZONE, STEP_BOX_SHOWN, STEP_KEY};
use crate::layout::sprites::{VIEW_LIMITS, VIEW_RECT};
use crate::layout::units::LIST_OWNER;
use crate::misc::small::button_at;
use crate::port::{Ctx, Mem};
use crate::{lists, sprites, text};

/// The cursor mode in which the next click on the map sets the point; the original's go up to 0xd.
pub const MODE: u16 = 0xe;
/// The first of the 16 pictures of the game's waving flag. In the slot row's table it stands for the button.
pub const BUTTON: u16 = 0x2b1d;
/// The button's name, shown beside the pointer.
const NAME: &str = "PONTO DE ENCONTRO";

/// The slots of the panel's row, and its two frames: that of a portrait and that of one being pressed.
const SLOTS: u16 = 4;
const FRAME: u16 = 0x29b7;
const PRESSED: u16 = 0x2a36;
/// The room right of the row, where the costs show while the pointer is on a portrait: its corner, and its size.
const BESIDE: (u16, u16) = (0x12a, 0x223);
const BESIDE_SIZE: (u16, u16) = (56, 52);

/// Colours of the game's palette: the dots, the flag's pole and frame, and their dark edge.
const DOT: u8 = 160;
const POLE: u8 = 195;
const FRAME_LINE: u8 = 248;
const DARK: u8 = 47;
/// The way from one dot to the next, in pixels.
const DOT_STEP: i32 = 15;

/// Where the pointer would put the point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aim {
    /// The building itself: the point is cleared.
    Home,
    Building(u16),
    Ground(u16),
    /// Ground nobody can walk on.
    Closed,
}

/// Where the button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// The first slot of the row without a portrait.
    Slot(u16),
    /// All four have one: beside the row.
    Beside,
}

/// The building of `clan`'s that is selected, if he can give it a rally point now and the screen shows them.
pub fn building(ctx: &mut Ctx, clan: u8) -> Option<u16> {
    if !ctx.rally_on_screen() || lists::len_reg(ctx, clan) as u16 != 0 {
        return None;
    }
    let id = buildings::selected(ctx, clan);
    rally::settable(ctx, id, clan).then_some(id)
}

fn place(ctx: &mut Ctx, clan: u8, building: u16) -> Place {
    let kind = buildings::kind_value(ctx, building);
    let list = buildings::table_addr(ctx, kind, clan);
    // As the row shows it: from its first entry on, and an entry of kind 0 is an empty slot.
    let (first, end) = (list.word_4(ctx), list.slots(ctx));
    let full = |i: &u16| first + i < end && list.kinds(ctx, (first + i) as u32) != 0;
    let used = (0..SLOTS).rev().find(full).map_or(0, |last| last + 1);
    if used < SLOTS { Place::Slot(used) } else { Place::Beside }
}

/// How much higher the panel is on the screen than it is drawn: the smaller screen shows it below its smaller view.
fn panel_shift(ctx: &Ctx) -> u16 {
    if ctx.rd16(VIEW_LIMITS) == 0x280 { 0x80 } else { 0 }
}

/// Draws with the limits of the whole picture: on the smaller screen the panel is drawn outside of the screen's.
fn on_whole_picture(ctx: &mut Ctx, draw: impl FnOnce(&mut Ctx)) {
    let limits = [ctx.rd16(VIEW_LIMITS), ctx.rd16(VIEW_LIMITS + 2)];
    ctx.wr16(VIEW_LIMITS, 0x320);
    ctx.wr16(VIEW_LIMITS + 2, 0x258);
    draw(ctx);
    ctx.wr16(VIEW_LIMITS, limits[0]);
    ctx.wr16(VIEW_LIMITS + 2, limits[1]);
}

/// Whether the pointer is on the button.
pub fn on_button(ctx: &mut Ctx, clan: u8) -> bool {
    // Zone 0xb is the whole panel.
    if POINTER_ZONE.get(ctx) != 0xb {
        return false;
    }
    let Some(id) = building(ctx, clan) else { return false };
    let (x, y) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
    match place(ctx, clan, id) {
        Place::Slot(i) => button_at(ctx, x, y) as u16 == i,
        Place::Beside => {
            let ((left, top), (w, h)) = (BESIDE, BESIDE_SIZE);
            let top = top - panel_shift(ctx);
            (left..left + w).contains(&x) && (top..top + h).contains(&y)
        }
    }
}

/// The row has been filled for the selected building: puts the button behind its portraits.
pub fn fill_button(ctx: &mut Ctx) {
    let clan = LIST_OWNER.get(ctx);
    let Some(id) = building(ctx, clan) else { return };
    if let Place::Slot(i) = place(ctx, clan, id) {
        let armed = CURSOR_MODE.get(ctx) == MODE;
        set_slot(ctx, i as u32, BUTTON, 1, armed as u16);
    }
}

/// The button in slot `i` of the row; `armed` while the next click sets the point.
pub fn draw_in_row(ctx: &mut Ctx, i: u16, armed: bool) {
    let x = 0x1f + 0x3c * i;
    sprites::draw_clipped(ctx, x, 0x223, EMPTY_SLOT + i, 0);
    sprites::draw_clipped(ctx, x, 0x223, FRAME, 0);
    draw_face(ctx, x + 2, armed);
}

/// The button beside the row, on the ground that [`super::draw_panel_counters`] has just drawn, when no costs show.
pub fn draw_beside_row(ctx: &mut Ctx) {
    let clan = LIST_OWNER.get(ctx);
    let Some(id) = building(ctx, clan) else { return };
    if place(ctx, clan, id) == Place::Beside {
        let ((x, y), (w, h)) = (BESIDE, BESIDE_SIZE);
        on_whole_picture(ctx, |ctx| {
            sprites::outline_rect(ctx, x, y, x + w - 1, y + h - 1, DARK, 0);
            sprites::outline_rect(ctx, x + 1, y + 1, x + w - 2, y + h - 2, FRAME_LINE, 0);
        });
        let armed = CURSOR_MODE.get(ctx) == MODE;
        draw_face(ctx, x, armed);
    }
}

/// The flag in the middle of the button whose inside starts at `x`.
fn draw_face(ctx: &mut Ctx, x: u16, armed: bool) {
    sprites::draw_clipped(ctx, x + 18, 0x225 + 15, BUTTON, 0);
    if armed {
        sprites::draw_clipped(ctx, x, 0x225, PRESSED, 0);
    }
}

/// Where the pointer would put the point of `home`, while the player chooses and the pointer is on the map.
fn aimed(ctx: &mut Ctx, clan: u8, home: u16) -> Option<Aim> {
    if CURSOR_MODE.get(ctx) != MODE || POINTER_ZONE.get(ctx) != 0 {
        return None;
    }
    let tile = tile_under_pointer(ctx)?;
    Some(aim_at(ctx, clan, home, tile))
}

/// The tile the flag stands on: that of the point the player is choosing, else that of the point there is.
fn flag_tile(ctx: &mut Ctx, clan: u8, home: u16) -> Option<u16> {
    let target = match aimed(ctx, clan, home) {
        Some(Aim::Home | Aim::Closed) => return None,
        Some(Aim::Ground(tile)) => Target::Tile(tile),
        Some(Aim::Building(b)) => {
            let kind = buildings::kind_value(ctx, home);
            rally::target_of(ctx, kind, clan, TO_BUILDING, b)?
        }
        None => rally::of(ctx, home)?.target,
    };
    Some(match target {
        Target::Tile(tile) => tile,
        Target::Building { id, .. } => occupied_centre(ctx, id) as u16,
    })
}

/// The corner of `tile` on the screen.
fn corner(ctx: &Ctx, tile: u16) -> (i32, i32) {
    let at = |v: u16, origin: u16| (v as i32 - origin as i32) * 32;
    (at(tile & 0xff, VIEW_X.get(ctx)), at(tile >> 8, VIEW_Y.get(ctx)))
}

/// A filled rectangle of the map view, `w` by `h`.
fn fill(ctx: &mut Ctx, (x, y): (i32, i32), (w, h): (i32, i32), colour: u8) {
    sprites::fill_span_bytes(ctx, x as u16, y as u16, (x + w - 1) as u16, (y + h - 1) as u16, colour, 1);
}

/// The mark of the selected building's point: dots from its exit to the flag.
pub fn draw_mark(ctx: &mut Ctx) {
    let clan = LIST_OWNER.get(ctx);
    let Some(home) = building(ctx, clan) else { return };
    let Some(tile) = flag_tile(ctx, clan, home) else { return };
    let door = corner_tile(ctx, home, 0, 0) as u16;
    let ((x0, y0), (x, y)) = (corner(ctx, door), corner(ctx, tile));
    let (x0, y0) = (x0 + 16, y0 + 16);
    // The pole's foot, near the bottom of the tile: the whole flag stands in it.
    let (dx, dy) = (x + 8 - x0, y + 30 - y0);
    let n = (dx * dx + dy * dy).isqrt() / DOT_STEP;
    for i in 0..n {
        let (px, py) = (x0 + dx * i / n, y0 + dy * i / n);
        fill(ctx, (px, py), (4, 4), DARK);
        fill(ctx, (px, py), (3, 3), DOT);
    }
    fill(ctx, (x + 7, y), (3, 31), DARK);
    fill(ctx, (x + 8, y), (1, 31), POLE);
    // The original's clipping of a sprite holds for its first row only at the top.
    if y >= ctx.rd16(VIEW_RECT) as i32 {
        let frame = (TICK_COUNTER.get(ctx) & 0xf) as u16;
        sprites::draw_clipped(ctx, (x + 10) as u16, y as u16, BUTTON + frame, 1);
    }
}

/// The name beside the pointer at (`x`, `y`): on the button, and on the ground while the player chooses. The text is
/// ours, so it is only in a player's run, and it is in no memory that the machines of a network game share.
pub fn draw_tip(ctx: &mut Ctx, x: u16, y: u16) {
    if STEP_KEY.get(ctx) != 0 || !ctx.own_texts() {
        return;
    }
    let clan = LIST_OWNER.get(ctx);
    let Some(home) = building(ctx, clan) else { return };
    let on_button = on_button(ctx, clan);
    if !on_button && !matches!(aimed(ctx, clan, home), Some(Aim::Ground(_))) {
        return;
    }
    STEP_BOX_SHOWN.set(ctx, 1);
    ctx.with_stack(0x20, |ctx, buf| {
        ctx.wr_bytes(buf, NAME.as_bytes());
        ctx.wr8(buf + NAME.len() as u32, 0);
        let y = if on_button { y + panel_shift(ctx) } else { y };
        on_whole_picture(ctx, |ctx| text::draw_text_box(ctx, x.wrapping_add(0x18), y.wrapping_add(0x10), buf, 1));
    });
}
