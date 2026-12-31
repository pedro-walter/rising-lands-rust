//! The rally point of the selected building, set by hand (fix C54, P6-85): the flag button of the panel or R, then a
//! click on the map. What the click means is for the order to settle ([`buildings::rally::run`]).

use super::target::closed;
use super::*;
use crate::buildings::rally::{SET, TO_BUILDING, TO_TILE};
use crate::hud::rally::{self, Aim, MODE};

/// The key and the button, before the pointer's zone is looked at. True when the pointer is on the button: the zone
/// under it has nothing to do then.
pub(super) fn handle(ctx: &mut Resumable, clan: u8) -> bool {
    if rally::building(ctx, clan).is_none() {
        // Fallen, taken, emptied or no longer selected while the player was choosing.
        if CURSOR_MODE.get(ctx) == MODE {
            CURSOR_MODE.set(ctx, 0);
        }
        return false;
    }
    if CURSOR_MODE.get(ctx) == 0 && key_down(ctx, vk::R) {
        CURSOR_MODE.set(ctx, MODE);
    }
    let on_button = rally::on_button(ctx, clan);
    if on_button && clicked(ctx) {
        reset_cursor(ctx);
        POINTER_EXTRA.set(ctx, 0);
        CURSOR_MODE.set(ctx, MODE);
    }
    // On the panel too, where the right button does not deselect.
    if CURSOR_MODE.get(ctx) == MODE && MOUSE_B_FLAG.get(ctx) != 0 {
        CURSOR_MODE.set(ctx, 0);
    }
    on_button
}

/// Where the point would go with the pointer on `tile`: on the building under it, or on the ground.
pub(crate) fn aim_at(ctx: &mut Ctx, clan: u8, home: u16, tile: u16) -> Aim {
    let b = GAUGE_BUILDING.get(ctx);
    if b == home {
        Aim::Home
    } else if b != 0xffff {
        Aim::Building(b)
    } else if UNIT_ALWAYS_ROW.get(ctx) == 0xffff && closed(ctx, clan, tile) {
        Aim::Closed
    } else {
        Aim::Ground(tile)
    }
}

/// The cursor mode [`MODE`]: a click sets the point, on the building itself it clears it.
pub(super) fn aim(ctx: &mut Ctx, clan: u8, tile: u16) {
    let Some(home) = rally::building(ctx, clan) else { return };
    let (what, value) = match aim_at(ctx, clan, home, tile) {
        Aim::Closed => {
            set_pointer(ctx, pointer::REFUSED, 0);
            return;
        }
        Aim::Home => {
            animate_pointer(ctx, pointer::SELECT, 5);
            (TO_BUILDING, home)
        }
        Aim::Building(b) => {
            let kind = buildings::kind_value(ctx, home);
            if buildings::rally::enters(ctx, kind, clan, b) {
                animate_pointer(ctx, pointer::ENTER, 6);
            } else {
                animate_pointer(ctx, pointer::MOVE, 8);
            }
            (TO_BUILDING, b)
        }
        Aim::Ground(tile) => {
            animate_pointer(ctx, pointer::MOVE, 8);
            (TO_TILE, tile)
        }
    };
    if clicked(ctx) {
        order(ctx, clan, SET, home, what, value, 0);
        CURSOR_MODE.set(ctx, 0);
    }
}
