//! Tests of [`super::rally_point`] (fix C54, P6-85): the button, the key and the click, as ticks of the handler on
//! a town.

use super::map_tests::{Game, Order};
use super::*;
use crate::buildings::rally::{SET, TO_BUILDING, TO_TILE};
use crate::buildings::test_world::*;
use crate::groups;
use crate::hud::rally::MODE;
use crate::layout::misc::CAST_SECTION;
use crate::layout::players::{CONTROLLER_HUMAN, player};
use crate::layout::trade::CLICK_FLAG;
use crate::rules::{Profile, Rules};

const BARRACKS: u8 = 1;
const FARM: u8 = 4;
const HOME: u16 = 1;
const HOUSE: u16 = 2;
const THEIRS: u16 = 3;
const EMPTY: u16 = 4;
const AT: u16 = 0x0404;
const HOUSE_AT: u16 = 0x0410;
const THEIRS_AT: u16 = 0x0a04;
const EMPTY_AT: u16 = 0x0a10;
const T: u16 = 0x0709;
const NOBODY: u8 = 200;

/// A town of a player, under `fixed`, with the building [`HOME`] of `kind` selected.
fn game(kind: u8) -> Game {
    let mut g = Game::new();
    g.b.rules = Rules::from(Profile::Fixed);
    g.b.rally_on_screen = true;
    player(HUMAN as u32).set_controller(&mut g.ctx(), CONTROLLER_HUMAN);
    g.building(HOME, HUMAN, kind, AT);
    g.building(HOUSE, HUMAN, BARRACKS, HOUSE_AT);
    g.building(THEIRS, OTHER, BARRACKS, THEIRS_AT);
    g.building(EMPTY, NOBODY, BARRACKS, EMPTY_AT);
    g.selected_building(HOME);
    g
}

/// `n` units in the row of the selected building's panel.
fn portraits(g: &mut Game, kind: u8, n: u16) {
    let c = &mut g.ctx();
    let list = buildings::table_addr(c, kind, HUMAN);
    groups::reset(c, list, 8);
    for i in 0..n {
        groups::add(c, list, 6, i);
    }
}

/// A tick with the pointer at (`x`, `y`), with the panel's zone where [`crate::misc::slots::layout_slots`] puts it.
fn panel(g: &mut Game, (x, y): (u16, u16), click: bool) -> Option<Order> {
    g.pointer(x, y);
    g.button(click, click);
    let c = &mut g.ctx();
    crate::layout::misc::SLOT_FIRST.set(c, 0xb);
    crate::layout::misc::SLOT_LAST.set(c, 0xb);
    let slot = crate::layout::misc::Slot::at(0xb);
    slot.set_a(c, 0);
    slot.set_c(c, 799);
    slot.set_b(c, 0x220);
    slot.set_d(c, 599);
    let order = g.tick();
    g.button(false, false);
    order
}

fn armed(kind: u8) -> Game {
    let mut g = game(kind);
    g.at(T);
    assert_eq!(g.tick_keys(&[vk::R]), None);
    assert_eq!(g.mode(), MODE);
    g
}

#[test]
fn r_and_a_click_on_the_ground_set_the_point() {
    let mut g = armed(BARRACKS);
    LOOP_COUNT.set(&mut g.ctx(), 19);
    assert_eq!(g.hover(T), None);
    assert_eq!((g.sprite(), g.mode()), ((pointer::MOVE, 3), MODE), "waits for the click");
    assert_eq!(g.click(T), Some([SET, HOME, TO_TILE, T, 0]));
    assert_eq!(g.mode(), 0, "one click, one point");
    assert_eq!(g.click(T), None);
}

#[test]
fn a_button_held_down_is_no_click_yet() {
    let mut g = armed(BARRACKS);
    g.at(T);
    g.button(true, false);
    assert_eq!((g.tick(), g.mode()), (None, MODE));
}

#[test]
fn the_button_follows_the_portraits() {
    for (n, x) in [(0, 0x1f), (1, 0x5b), (3, 0xd3)] {
        let mut g = game(BARRACKS);
        portraits(&mut g, BARRACKS, n);
        assert_eq!(panel(&mut g, (x - 1, 0x230), true), None);
        assert_eq!(g.mode(), 0, "{n} portraits: left of it");
        assert_eq!(panel(&mut g, (x + 5, 0x230), false), None);
        assert_eq!(g.mode(), 0, "only pointed at");
        assert_eq!(panel(&mut g, (x + 5, 0x230), true), None);
        assert_eq!(g.mode(), MODE, "{n} portraits");
        assert_eq!(panel(&mut g, ((T & 0xff) * 32, (T >> 8) * 32), true), Some([SET, HOME, TO_TILE, T, 0]));
    }
}

#[test]
fn beside_a_full_row_there_is_room_for_the_button() {
    let mut g = game(BARRACKS);
    portraits(&mut g, BARRACKS, 4);
    for (x, on) in [(0x129, false), (0x12a, true), (0x161, true), (0x162, false)] {
        CURSOR_MODE.set(&mut g.ctx(), 0);
        panel(&mut g, (x, 0x230), true);
        assert_eq!(g.mode() == MODE, on, "{x:#x}");
    }
    // The smaller screen shows the panel 0x80 higher.
    for (y, on) in [(0x1a2, false), (0x1a3, true), (0x1d6, true), (0x1d7, false)] {
        CURSOR_MODE.set(&mut g.ctx(), 0);
        let c = &mut g.ctx();
        c.wr16(crate::layout::sprites::VIEW_LIMITS, 0x280);
        POINTER_ZONE.set(c, 0xb);
        SCROLL_X.set(c, 0x130);
        SCROLL_Y.set(c, y);
        assert_eq!(crate::hud::rally::on_button(c, HUMAN), on, "{y:#x}");
    }
    // With a free slot there is nothing beside the row.
    let mut g = game(BARRACKS);
    portraits(&mut g, BARRACKS, 3);
    panel(&mut g, (0x130, 0x230), true);
    assert_eq!(g.mode(), 0);
}

#[test]
fn a_building_under_the_pointer_is_the_target_and_the_order_settles_what_it_means() {
    let first = [pointer::ENTER, pointer::MOVE, pointer::ENTER];
    for (kind, sprites) in [(FARM, first), (BARRACKS, [pointer::MOVE; 3])] {
        for ((id, at), sprite) in [(HOUSE, HOUSE_AT), (THEIRS, THEIRS_AT), (EMPTY, EMPTY_AT)].into_iter().zip(sprites) {
            let mut g = armed(kind);
            g.hover(at);
            assert_eq!(g.sprite().0, sprite, "type {kind}, building {id}");
            assert_eq!(g.click(at), Some([SET, HOME, TO_BUILDING, id, 0]), "type {kind}, building {id}");
            assert_eq!(g.mode(), 0);
        }
    }
}

#[test]
fn a_click_on_the_building_itself_clears() {
    let mut g = armed(BARRACKS);
    g.hover(AT);
    assert_eq!(g.sprite().0, pointer::SELECT);
    assert_eq!(g.click(AT), Some([SET, HOME, TO_BUILDING, HOME, 0]));
    assert_eq!((g.mode(), SELECTING.get(&g.ctx())), (0, 0));
}

#[test]
fn ground_nobody_can_walk_on_is_refused_but_a_unit_on_it_is_not_in_the_way() {
    let mut g = armed(BARRACKS);
    block(&mut g.ctx(), T);
    assert_eq!(g.click(T), None);
    assert_eq!((g.sprite(), g.mode()), ((pointer::REFUSED, 0), MODE), "the player may choose again");
    g.unit(7, HUMAN, 0, T);
    assert_eq!(g.click(T), Some([SET, HOME, TO_TILE, T, 0]));
}

#[test]
fn ground_not_explored_can_be_chosen_as_for_units() {
    let mut g = armed(BARRACKS);
    g.unexplore(T);
    CAST_SECTION.set(&mut g.ctx(), 1);
    assert_eq!(g.click(T), Some([SET, HOME, TO_TILE, T, 0]));
}

#[test]
fn the_right_button_cancels_on_the_map_and_on_the_panel() {
    let mut g = armed(BARRACKS);
    MOUSE_B_FLAG.set(&mut g.ctx(), 1);
    assert_eq!(g.hover(T), None);
    assert_eq!(g.mode(), 0);
    assert_eq!(buildings::selected(&mut g.ctx(), HUMAN), 0xffff, "it deselects as everywhere");
    let mut g = armed(BARRACKS);
    MOUSE_B_FLAG.set(&mut g.ctx(), 1);
    panel(&mut g, (0x100, 0x230), false);
    assert_eq!((g.mode(), buildings::selected(&mut g.ctx(), HUMAN)), (0, HOME));
    // In a network game the deselecting comes with the next step, the cancelling at once.
    let mut g = armed(BARRACKS);
    g.b.deselect_by_command = true;
    MOUSE_B_FLAG.set(&mut g.ctx(), 1);
    assert_eq!(g.hover(T), Some([3, 0, 0, 0, 0]));
    assert_eq!(g.mode(), 0);
}

#[test]
fn a_building_that_is_lost_ends_the_choice() {
    for change in [
        |g: &mut Game| g.selected_building(0xffff),
        |g: &mut Game| crate::layout::buildings::Building::at(HOME as u32).set_owner(&mut g.ctx(), NOBODY),
        |g: &mut Game| crate::layout::buildings::Building::at(HOME as u32).set_owner(&mut g.ctx(), OTHER),
        |g: &mut Game| crate::layout::buildings::Building::at(HOME as u32).set_state(&mut g.ctx(), 3),
        |g: &mut Game| {
            g.lead(1, 0);
        },
    ] as [fn(&mut Game); 5]
    {
        let mut g = armed(BARRACKS);
        change(&mut g);
        g.at(T);
        CLICK_FLAG.set(&mut g.ctx(), 0);
        assert_eq!(g.tick(), None);
        assert_eq!(g.mode(), 0);
    }
}

#[test]
fn who_has_no_button_has_no_key_either() {
    let none = |g: &mut Game, why: &str| {
        g.at(T);
        g.button(false, false);
        g.tick_keys(&[vk::R]);
        assert_eq!(g.mode(), 0, "{why}: the key");
        panel(g, (0x24, 0x230), true);
        assert_eq!(g.mode(), 0, "{why}: the button");
    };
    let mut g = game(BARRACKS);
    g.selected_building(0xffff);
    none(&mut g, "nothing selected");
    none(&mut game(3), "a store");
    let mut g = game(BARRACKS);
    g.b.rules = Rules::from(Profile::Original);
    none(&mut g, "original");
    let mut g = game(BARRACKS);
    g.b.rally_on_screen = false;
    none(&mut g, "a recording or replay");
    let mut g = game(BARRACKS);
    crate::layout::buildings::Building::at(HOME as u32).set_state(&mut g.ctx(), 2);
    none(&mut g, "being built");
}

#[test]
fn r_leaves_another_cursor_mode_alone() {
    let mut g = game(BARRACKS);
    g.set_mode(1);
    g.at(T);
    g.tick_keys(&[vk::R]);
    assert_eq!(g.mode(), 1);
}
