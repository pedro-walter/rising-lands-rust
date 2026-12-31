//! The row of the production queue above the panel (fix C56, P6-87): the button of the repeat, and a right click that
//! takes out a unit that waits. What the orders do is settled in [`buildings::queue`].

use super::*;
use crate::buildings::queue::{REPEAT, TAKE_OUT};
use crate::hud::queue_row::{self, Cell};

/// The pointer's zone has just been found: what of the row it is on, if that lies on the map and nothing lies on it.
/// The zone is then the panel's, so nothing there is for the map, and the right button does not deselect.
pub(super) fn find(ctx: &mut Ctx, clan: u8) -> Option<Cell> {
    // A selection being drawn on the map goes on over the row.
    if POINTER_ZONE.get(ctx) != 0 || SELECTING.get(ctx) != 0 {
        return None;
    }
    let pointer = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
    let cell = queue_row::at(ctx, clan, pointer)?;
    POINTER_ZONE.set(ctx, 0xb);
    // While the player chooses something on the map the right button cancels that, and does no more.
    if CURSOR_MODE.get(ctx) != 0 && MOUSE_B_FLAG.get(ctx) != 0 {
        reset_cursor(ctx);
        POINTER_EXTRA.set(ctx, 0);
        MOUSE_B_FLAG.set(ctx, 0);
    }
    Some(cell)
}

pub(super) fn handle(ctx: &mut Ctx, input: &mut Input, cell: Cell) {
    let clan = input.clan;
    let (Cell::Training { unit, .. } | Cell::Waiting { unit, .. }) = cell else {
        if let (Cell::Repeat(on), true, Some(kind)) = (cell, clicked(ctx), queue_row::shown(ctx, clan)) {
            order(ctx, clan, REPEAT, kind as u16, !on as u16, 0, 0);
        }
        return;
    };
    input.preview = records::stats_field_addr(ctx, unit);
    // The right button let go: once for each press.
    let taken = MOUSE_B_FLAG.get(ctx) != 0 && MOUSE_C_FLAG.get(ctx) != 0;
    if let (Cell::Waiting { place, .. }, true, Some(kind)) = (cell, taken, queue_row::shown(ctx, clan)) {
        order(ctx, clan, TAKE_OUT, kind as u16, place, unit as u16, 0);
    }
}
