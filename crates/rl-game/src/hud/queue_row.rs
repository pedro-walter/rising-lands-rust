//! The production queues on the screen (fix C56, P6-87): the row of small portraits above the panel (what is in
//! training first, then what waits, the next one first), the button of the repeat before it, and what the big
//! portraits show. Only what the player at this machine sees, and only while one plays
//! ([`crate::port::Backend::queues_on_screen`]). The rules are in [`crate::buildings::queue`].

use super::view_marks::portrait;
use crate::buildings::{self, queue, upkeep};
use crate::layout::map::{VIEW_H, VIEW_W};
use crate::layout::misc::{POINTER_ZONE, STEP_BOX_SHOWN, STEP_KEY};
use crate::layout::units::LIST_OWNER;
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::port::{Ctx, Mem};
use crate::units::records;
use crate::{lists, sprites, text};

/// The mode of an entry of the slot row that shows a count on a shaded portrait: the queue is full, a click adds
/// nothing. The original's modes are 0 to 2.
pub const FULL: u16 = 3;

/// A small portrait, half of a big one, and its cell: with its frame, and the way to the next one.
const FACE: (u16, u16) = (28, 26);
const CELL: (u16, u16) = (FACE.0 + 4, FACE.1 + 4);
const PITCH: (u16, u16) = (34, 32);
/// The room left of the row, for the signs of a message and of the trade window, and right of it, for the clans'.
const LEFT: u16 = 0x50;
const RIGHT: u16 = 0x70;
/// Between the button and the first portrait.
const GAP: u16 = 8;

/// Colours of the game's palette: the ground of a cell, the frames, the bar of the progress.
const BLACK: u8 = 2;
const BRIGHT: u8 = 247;
const GREY: u8 = 33;
const PROGRESS: u8 = 48;

/// The button's sign, from the game's pointers for the edges of the map: arrows that go round, with their corners in
/// the cell. Between them its small lamp, out and lit.
const ARROWS: [(u16, u16, u16); 4] = [(0x1ddb, 3, 2), (0x1ddd, 16, 2), (0x1ddf, 15, 15), (0x1dd9, 2, 14)];
const LAMP: [u16; 2] = [0x2a3b, 0x2a3d];

/// How far above its line of the row a name stands.
const NAME_ABOVE: u16 = 22;

/// The names of the button, shown beside the pointer.
const NAME_ON: &str = "REPETIR: LIGADO";
const NAME_OFF: &str = "REPETIR: DESLIGADO";

/// A thing in the row that the pointer can be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    /// The button of the repeat, and whether that is on.
    Repeat(bool),
    /// What a building has in training.
    Training { building: u16, unit: u8 },
    /// What waits, with its place in the queue from 0.
    Waiting { place: u16, unit: u8 },
}

/// What waits of a unit that a big portrait shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waits {
    pub count: u16,
    /// Whether no more can be added to the queue, of any unit.
    pub full: bool,
}

impl Waits {
    /// The mode and the value of its entry in the slot row.
    pub(super) fn in_slot(self) -> (u16, u16) {
        match self {
            Waits { full: true, count } => (FULL, count),
            Waits { count: 0, .. } => (1, 0),
            Waits { count, .. } => (2, count),
        }
    }
}

/// The type of the building of `clan`'s that is selected, if the player sees its queue.
pub fn shown(ctx: &mut Ctx, clan: u8) -> Option<u8> {
    if !ctx.queues_on_screen() || lists::len_reg(ctx, clan) as u16 != 0 {
        return None;
    }
    let id = buildings::selected(ctx, clan);
    queue::usable(ctx, id, clan)
}

/// For the big portrait of `unit`: what waits of it. None: it is not one of a queue that the player sees.
pub fn waiting(ctx: &mut Ctx, clan: u8, unit: u8) -> Option<Waits> {
    let kind = shown(ctx, clan).filter(|&k| queue::makes(k).contains(&unit))?;
    let units = queue::of(ctx, clan, kind).map_or(&[][..], |q| &q.units);
    let count = units.iter().filter(|&&u| u == unit).count() as u16;
    Some(Waits { count, full: units.len() >= queue::MOST })
}

/// The row of `clan`'s queue for the buildings of type `kind`: the button, then the portraits.
fn cells(ctx: &mut Ctx, clan: u8, kind: u8) -> Vec<Cell> {
    let training = queue::in_training(ctx, clan, kind);
    let queue = queue::of(ctx, clan, kind);
    let mut cells = vec![Cell::Repeat(queue.is_some_and(|q| q.repeat))];
    cells.extend(training.into_iter().map(|(building, unit)| Cell::Training { building, unit }));
    let units = queue.map_or(&[][..], |q| &q.units);
    cells.extend((0..).zip(units).map(|(place, &unit)| Cell::Waiting { place, unit }));
    cells
}

/// Where the row is: the corner of the button's cell, and how many portraits stand beside it. What has no room there
/// stands in lines above.
fn place(ctx: &Ctx) -> ((u16, u16), u16) {
    let border = VIEW_OFFSET_BYTE.get(ctx) as i8 as i16 as u16;
    let (w, h) = (VIEW_W.get(ctx), VIEW_H.get(ctx));
    let x = border * 32 + LEFT;
    let right = (w - border) * 32 - RIGHT;
    ((x, (h - border) * 32 - PITCH.1 + 1), (right - x - PITCH.0 - GAP) / PITCH.0)
}

/// The corner of cell `i` of the row (0 is the button).
fn corner(ctx: &Ctx, i: u16) -> (u16, u16) {
    let ((x, y), per_line) = place(ctx);
    match i.checked_sub(1) {
        None => (x, y),
        Some(n) => (x + PITCH.0 + GAP + n % per_line * PITCH.0, y - n / per_line * PITCH.1),
    }
}

/// How high the row is that the player sees, in pixels. The game's messages stand above it.
pub fn height(ctx: &mut Ctx) -> u16 {
    if !ctx.queues_on_screen() {
        return 0;
    }
    let clan = LIST_OWNER.get(ctx);
    let Some(kind) = shown(ctx, clan) else { return 0 };
    let portraits = cells(ctx, clan, kind).len() as u16 - 1;
    let (_, per_line) = place(ctx);
    portraits.div_ceil(per_line).max(1) * PITCH.1
}

/// What of the row the pointer at (`x`, `y`) is on. The gap after a cell is the cell's, so that nothing between two
/// of them is the map's.
pub fn at(ctx: &mut Ctx, clan: u8, (x, y): (u16, u16)) -> Option<Cell> {
    let kind = shown(ctx, clan)?;
    let cells = cells(ctx, clan, kind);
    (0..).zip(cells).find_map(|(i, cell)| {
        let (left, top) = corner(ctx, i);
        let w = if i == 0 { PITCH.0 + GAP } else { PITCH.0 };
        ((left..left + w).contains(&x) && (top - 1..top - 1 + PITCH.1).contains(&y)).then_some(cell)
    })
}

/// Draws the row on the map view.
pub fn draw(ctx: &mut Ctx) {
    let height = height(ctx);
    ctx.queue_row_drawn(height);
    let clan = LIST_OWNER.get(ctx);
    let Some(kind) = shown(ctx, clan) else { return };
    for (i, cell) in (0..).zip(cells(ctx, clan, kind)) {
        let at = corner(ctx, i);
        match cell {
            Cell::Repeat(on) => draw_button(ctx, at, on),
            Cell::Training { building, unit } => {
                draw_face(ctx, at, unit, BRIGHT);
                let done = upkeep::progress_steps(ctx, building, unit).min(100) as u16;
                draw_progress(ctx, at, done);
            }
            Cell::Waiting { unit, .. } => draw_face(ctx, at, unit, GREY),
        }
    }
}

/// A filled rectangle from (`x`, `y`), `w` by `h`.
fn fill(ctx: &mut Ctx, (x, y): (u16, u16), (w, h): (u16, u16), colour: u8) {
    sprites::fill_span_bytes(ctx, x, y, x + w - 1, y + h - 1, colour, 1);
}

/// The ground and the frame of a cell.
fn draw_frame(ctx: &mut Ctx, (x, y): (u16, u16), line: u8) {
    fill(ctx, (x, y), CELL, BLACK);
    sprites::outline_rect(ctx, x, y, x + CELL.0 - 1, y + CELL.1 - 1, line, 1);
}

/// The button: dark, with its lamp out, until the repeat is on.
fn draw_button(ctx: &mut Ctx, (x, y): (u16, u16), on: bool) {
    draw_frame(ctx, (x, y), if on { BRIGHT } else { GREY });
    for (sprite, dx, dy) in ARROWS {
        sprites::draw_clipped(ctx, x + dx, y + dy, sprite, 0);
    }
    if !on {
        sprites::fill_span_clipped(ctx, x + 2, y + 2, x + CELL.0 - 3, y + CELL.1 - 3, 1);
    }
    sprites::draw_clipped(ctx, x + 12, y + 11, LAMP[on as usize], 0);
}

fn draw_face(ctx: &mut Ctx, (x, y): (u16, u16), unit: u8, line: u8) {
    draw_frame(ctx, (x, y), line);
    sprites::draw_half_plain(ctx, x + 2, y + 2, portrait(unit));
}

/// The bar at the bottom of a portrait, `done` percent of it.
fn draw_progress(ctx: &mut Ctx, (x, y): (u16, u16), done: u16) {
    let at = (x + 2, y + 2 + FACE.1 - 4);
    fill(ctx, at, (FACE.0, 4), BLACK);
    let w = FACE.0 * done / 100;
    if w != 0 {
        fill(ctx, (at.0, at.1 + 1), (w, 3), PROGRESS);
    }
}

/// The name of what the pointer at (`x`, `y`) is on, above its line of the row: below there is the panel. That of the button is a text of
/// ours, so it is only in a player's run.
pub fn draw_tip(ctx: &mut Ctx, x: u16, y: u16) {
    // The switch first: without it nothing is read that the original does not read.
    if !ctx.queues_on_screen() || POINTER_ZONE.get(ctx) != 0xb || STEP_KEY.get(ctx) != 0 {
        return;
    }
    let clan = LIST_OWNER.get(ctx);
    let show = |ctx: &mut Ctx, name| {
        let ((_, lowest), _) = place(ctx);
        let line = (lowest + PITCH.1 - 2 - y) / PITCH.1;
        STEP_BOX_SHOWN.set(ctx, 1);
        text::draw_text_box(ctx, x.wrapping_add(0x18), lowest - line * PITCH.1 - NAME_ABOVE, name, 1);
    };
    match at(ctx, clan, (x, y)) {
        Some(Cell::Repeat(on)) if ctx.own_texts() => {
            let name = if on { NAME_ON } else { NAME_OFF };
            ctx.with_stack(0x20, |ctx, buf| {
                ctx.wr_bytes(buf, name.as_bytes());
                ctx.wr8(buf + name.len() as u32, 0);
                show(ctx, buf);
            });
        }
        Some(Cell::Training { unit, .. } | Cell::Waiting { unit, .. }) => {
            let name = records::stats_field_addr(ctx, unit);
            show(ctx, name);
        }
        _ => {}
    }
}
