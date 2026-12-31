//! Tests of [`super::queue_row`] and of the portraits of a building with a queue (fix C56, P6-87), as ticks of the
//! handler on a town.

use super::map_tests::{Game, Order};
use super::*;
use crate::buildings::queue::{self, ADD, REPEAT, TAKE_OUT};
use crate::buildings::test_world::*;
use crate::groups;
use crate::hud::rally::MODE;
use crate::layout::misc::{MOUSE_VIEW_FLAG, SLOT_FIRST, SLOT_LAST, Slot};
use crate::layout::players::{CONTROLLER_HUMAN, player};
use crate::layout::units::UnitStats;
use crate::rules::{Profile, Rules};

const BARRACKS: u8 = 1;
const HOME: u16 = 1;
const AT: u16 = 0x0404;
/// In the button, in the first and the second portrait after it, and the ground beside the row.
const BUTTON: (u16, u16) = (0x55, 520);
const FIRST: (u16, u16) = (0x50 + 42 + 5, 520);
const SECOND: (u16, u16) = (FIRST.0 + 34, 520);
const BESIDE: (u16, u16) = (0x40, 520);

/// A town of a player, under `fixed`, with a barracks selected in which nobody is, so that what is ordered waits.
fn game() -> Game {
    let mut g = Game::new();
    g.b.rules = Rules::from(Profile::Fixed);
    g.b.queues_on_screen = true;
    g.b.rally_on_screen = true;
    let c = &mut g.ctx();
    player(HUMAN as u32).set_controller(c, CONTROLLER_HUMAN);
    let list = buildings::table_addr(c, BARRACKS, HUMAN);
    groups::reset(c, list, 8);
    for &u in queue::makes(BARRACKS) {
        groups::add(c, list, 6, u as u16);
        UnitStats::at(u as u32).set_recruit_time(c, 5);
        UnitStats::at(u as u32).set_cost_potato(c, 10);
    }
    g.building(HOME, HUMAN, BARRACKS, AT);
    g.selected_building(HOME);
    g
}

fn queued(units: &[u16]) -> Game {
    let mut g = game();
    for &u in units {
        queue::run(&mut g.ctx(), HUMAN, ADD, |_| [HOME, u, 0]);
    }
    g
}

/// Units of the player's on the tiles under the row and beside it: pressed on, they begin a selection.
fn units_below(g: &mut Game) {
    for x in 2..6 {
        g.unit(10 + x, HUMAN, 0, 0x1000 + x);
    }
}

fn right(g: &mut Game, down: bool, up: bool) {
    let c = &mut g.ctx();
    MOUSE_B_FLAG.set(c, down as u8);
    MOUSE_C_FLAG.set(c, up as u8);
}

/// A right click: a tick with the button down, then one in which it has been let go.
fn right_click(g: &mut Game, (x, y): (u16, u16)) -> [Option<Order>; 2] {
    g.pointer(x, y);
    right(g, true, false);
    let first = g.tick();
    // A cancelled press is over.
    let c = &mut g.ctx();
    MOUSE_C_FLAG.set(c, 1);
    let second = g.tick();
    right(g, false, false);
    [first, second]
}

fn left_click(g: &mut Game, (x, y): (u16, u16)) -> Option<Order> {
    g.pointer(x, y);
    g.button(true, true);
    let order = g.tick();
    g.button(false, false);
    order
}

/// Puts the panel's zone where the game has it.
fn panel_zone(g: &mut Game) {
    let c = &mut g.ctx();
    SLOT_FIRST.set(c, 0xb);
    SLOT_LAST.set(c, 0xb);
    let slot = Slot::at(0xb);
    slot.set_a(c, 0);
    slot.set_c(c, 799);
    slot.set_b(c, 0x220);
    slot.set_d(c, 599);
}

#[test]
fn a_click_on_a_portrait_adds_whatever_the_stock_and_the_training() {
    let mut g = game();
    panel_zone(&mut g);
    for (i, unit) in [0u16, 1, 2, 8].into_iter().enumerate() {
        let at = (0x24 + 0x3c * i as u16, 0x230);
        g.pointer(at.0, at.1);
        assert_eq!(g.tick(), None, "pointed at");
        assert_eq!(PANEL_COUNTERS.get(&g.ctx(), 0), 10, "what it costs shows");
        assert_eq!(left_click(&mut g, at), Some([ADD, HOME, unit, 0, 0]));
    }
    let b = buildings::selected(&mut g.ctx(), HUMAN);
    crate::layout::buildings::Building::at(b as u32).set_training_active(&mut g.ctx(), 1);
    crate::layout::buildings::Building::at(b as u32).set_training_progress(&mut g.ctx(), 5);
    assert_eq!(left_click(&mut g, (0x24, 0x230)), Some([ADD, HOME, 0, 0, 0]));
}

#[test]
fn without_the_row_a_portrait_gives_the_originals_order() {
    for original in [false, true] {
        let mut g = game();
        panel_zone(&mut g);
        if original {
            g.b.rules = Rules::from(Profile::Original);
        } else {
            g.b.queues_on_screen = false;
        }
        assert_eq!(left_click(&mut g, (0x24, 0x230)), None, "no stock");
        stock_up(&mut g.ctx(), HUMAN, 100, 100, 100);
        assert_eq!(left_click(&mut g, (0x24, 0x230)), Some([0x11, 0, 0, 0, 0]));
    }
}

#[test]
fn a_right_click_takes_out_what_waits_once() {
    let mut g = queued(&[1, 2]);
    assert_eq!(right_click(&mut g, SECOND), [None, Some([TAKE_OUT, BARRACKS as u16, 1, 2, 0])]);
    assert_eq!(right_click(&mut g, FIRST), [None, Some([TAKE_OUT, BARRACKS as u16, 0, 1, 0])]);
    assert_eq!(buildings::selected(&mut g.ctx(), HUMAN), HOME, "it does not deselect there");
    // Held down it does nothing yet, and let go of with no press before it nothing at all.
    g.pointer(FIRST.0, FIRST.1);
    right(&mut g, true, false);
    assert_eq!([g.tick(), g.tick()], [None; 2]);
    right(&mut g, false, true);
    assert_eq!(g.tick(), None);
}

#[test]
fn what_is_in_training_cannot_be_taken_out() {
    let mut g = queued(&[1]);
    let b = crate::layout::buildings::Building::at(HOME as u32);
    b.set_training_active(&mut g.ctx(), 1);
    b.set_tag(&mut g.ctx(), 2);
    assert_eq!(right_click(&mut g, FIRST), [None; 2]);
    assert_eq!(buildings::selected(&mut g.ctx(), HUMAN), HOME);
    assert_eq!(right_click(&mut g, SECOND)[1], Some([TAKE_OUT, BARRACKS as u16, 0, 1, 0]), "the first that waits");
}

#[test]
fn the_button_switches_the_repeat() {
    let mut g = game();
    g.pointer(BUTTON.0, BUTTON.1);
    g.button(true, false);
    assert_eq!(g.tick(), None, "not let go yet");
    assert_eq!(left_click(&mut g, BUTTON), Some([REPEAT, BARRACKS as u16, 1, 0, 0]));
    queue::run(&mut g.ctx(), HUMAN, REPEAT, |_| [BARRACKS as u16, 1, 0]);
    assert_eq!(left_click(&mut g, BUTTON), Some([REPEAT, BARRACKS as u16, 0, 0, 0]));
    assert_eq!(right_click(&mut g, BUTTON), [None; 2]);
    assert_eq!(buildings::selected(&mut g.ctx(), HUMAN), HOME);
}

#[test]
fn a_click_on_the_row_does_not_reach_the_map() {
    let mut g = queued(&[1, 2]);
    units_below(&mut g);
    for at in [BUTTON, FIRST, SECOND, (FIRST.0 + 28, 512)] {
        g.pointer(at.0, at.1);
        g.button(true, false);
        g.tick();
        let c = &g.ctx();
        assert_eq!((SELECTING.get(c), POINTER_ZONE.get(c)), (0, 0xb), "{at:?}: no selection starts");
        assert_eq!(GAUGE_BUILDING.get(c), 0xffff);
        MOUSE_VIEW_FLAG.set(&mut g.ctx(), 1);
        g.button(true, true);
        g.tick();
        assert_eq!(buildings::selected(&mut g.ctx(), HUMAN), HOME, "{at:?}");
    }
    assert_eq!(left_click(&mut g, FIRST), None, "the left button does nothing to a portrait");
    // Beside it is the map.
    g.pointer(BESIDE.0, BESIDE.1);
    g.button(true, false);
    g.tick();
    assert_eq!((SELECTING.get(&g.ctx()), POINTER_ZONE.get(&g.ctx())), (1, 0));
    // A selection begun there goes on over the row, and ends there.
    g.pointer(FIRST.0, FIRST.1);
    g.tick();
    assert_eq!((SELECTING.get(&g.ctx()), POINTER_ZONE.get(&g.ctx())), (1, 0));
}

#[test]
fn beside_the_row_the_right_button_deselects() {
    let mut g = queued(&[1]);
    right_click(&mut g, BESIDE);
    assert_eq!(buildings::selected(&mut g.ctx(), HUMAN), 0xffff);
}

#[test]
fn what_lies_on_the_row_takes_the_click() {
    let mut g = queued(&[1]);
    let c = &mut g.ctx();
    SLOT_FIRST.set(c, 0x1b);
    SLOT_LAST.set(c, 0x1b);
    let slot = Slot::at(0x1b);
    slot.set_a(c, 0);
    slot.set_c(c, 400);
    slot.set_b(c, 400);
    slot.set_d(c, 599);
    assert_eq!(right_click(&mut g, FIRST)[1], None);
    assert_eq!(POINTER_ZONE.get(&g.ctx()), 0x1b);
}

#[test]
fn while_a_rally_point_is_chosen_the_row_is_not_the_ground() {
    let mut g = queued(&[1]);
    g.set_mode(MODE);
    assert_eq!(left_click(&mut g, FIRST), None);
    assert_eq!(g.mode(), MODE, "no point is set there");
    // The right button ends the choice and takes nothing out.
    assert_eq!(right_click(&mut g, FIRST), [None; 2]);
    assert_eq!((g.mode(), buildings::selected(&mut g.ctx(), HUMAN)), (0, HOME));
    // Also when it is let go within the tick.
    g.set_mode(MODE);
    g.pointer(FIRST.0, FIRST.1);
    right(&mut g, true, true);
    assert_eq!((g.tick(), g.mode()), (None, 0));
    right(&mut g, true, true);
    assert_eq!(g.tick(), Some([TAKE_OUT, BARRACKS as u16, 0, 1, 0]), "the next one does");
}

#[test]
fn a_recording_or_replay_has_no_row() {
    let mut g = queued(&[1]);
    units_below(&mut g);
    g.b.queues_on_screen = false;
    g.pointer(FIRST.0, FIRST.1);
    g.button(true, false);
    g.tick();
    assert_eq!((SELECTING.get(&g.ctx()), POINTER_ZONE.get(&g.ctx())), (1, 0));
}
