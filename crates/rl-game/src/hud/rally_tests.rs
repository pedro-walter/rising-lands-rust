//! Tests of [`super::rally`] (fix C54, P6-85): the button and the mark as drawn.

use super::rally::*;
use super::view_marks::{EMPTY_SLOT, draw_slot_row, fill_slot_row_for_owner};
use crate::bridge::State;
use crate::buildings::placement::CURSOR_MODE;
use crate::buildings::rally::{SET, TO_BUILDING, TO_TILE};
use crate::buildings::test_world::*;
use crate::buildings::{self, corner_tile};
use crate::groups;
use crate::hud::panels::GAUGE_BUILDING;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, CLAN_BUILDING};
use crate::layout::map::{SCROLL_X, SCROLL_Y, VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::misc::{PANEL_COUNTERS, POINTER_ZONE, STEP_BOX_SHOWN, STEP_KEY, TEXT_BOX_Y};
use crate::layout::players::{CONTROLLER_HUMAN, player};
use crate::layout::sprites::{DEFAULT_TABLE, DEFAULT_TABLE_DIRTY, VIEW_LIMITS};
use crate::layout::units::{LIST_OWNER, UNIT_ALWAYS_ROW};
use crate::layout::video::BLOCK_B;
use crate::port::testing::{FlatBackend, clear_screen, drawn, pixel, sprite_screen};
use crate::port::{Ctx, Mem};
use crate::rules::{Profile, Rules};

const BARRACKS: u8 = 1;
const FARM: u8 = 4;
const HOME: u16 = 1;
const HOUSE: u16 = 2;
const AT: u16 = 0x0404;
const HOUSE_AT: u16 = 0x0410;
const T: u16 = 0x0b0c;
/// What a dot and the flag's pole look like.
const DOT: u8 = 160;
const POLE: u8 = 195;

/// Something that happens to the game.
type Change = fn(&mut Ctx);

fn world(kind: u8) -> FlatBackend {
    let mut b = town();
    b.rules = Rules::from(Profile::Fixed);
    b.rally_on_screen = true;
    let c = &mut b.ctx();
    sprite_screen(c, 0x23d5..0x2b40);
    player(HUMAN as u32).set_controller(c, CONTROLLER_HUMAN);
    LIST_OWNER.set(c, HUMAN);
    for (id, kind, at) in [(HOME, kind, AT), (HOUSE, BARRACKS, HOUSE_AT)] {
        house(c, id, HUMAN, kind, at);
        stand(c, id, at);
    }
    for (global, v) in [(VIEW_X, 0), (VIEW_Y, 0), (VIEW_W, 25), (VIEW_H, 17)] {
        global.set(c, v);
    }
    c.wr16(VIEW_LIMITS, 800);
    c.wr16(VIEW_LIMITS + 2, 600);
    BLOCK_B.set(c, 0x78_0000);
    for clan in 0..4 {
        CLAN_BUILDING.set(c, clan, 0xffff);
    }
    CLAN_BUILDING.set(c, HUMAN as u32, HOME);
    GAUGE_BUILDING.set(c, 0xffff);
    UNIT_ALWAYS_ROW.set(c, 0xffff);
    b
}

fn portraits(c: &mut Ctx, n: u16) {
    let list = buildings::table_addr(c, BARRACKS, HUMAN);
    groups::reset(c, list, 8);
    for i in 0..n {
        groups::add(c, list, 6, i);
    }
}

fn set(c: &mut Ctx, what: u16, value: u16) {
    buildings::rally::run(c, HUMAN, SET, |_| [HOME, what, value]);
}

fn mark(c: &mut Ctx) -> Vec<(u32, u32, u8)> {
    clear_screen(c);
    draw_mark(c);
    drawn(c)
}

/// The tile the pole stands in.
fn flag(c: &mut Ctx) -> Option<u16> {
    let poles: Vec<_> = mark(c).into_iter().filter(|p| p.2 == POLE).collect();
    let &(x, y, _) = poles.first()?;
    assert_eq!(poles.len(), 31, "a whole pole");
    Some((y / 32 * 0x100 + x / 32) as u16)
}

fn slot(c: &Ctx, i: u32) -> [u16; 3] {
    [0, 2, 4].map(|o| c.rd16(DEFAULT_TABLE + i * 6 + o))
}

#[test]
fn the_button_stands_behind_the_portraits_and_shines_while_the_player_chooses() {
    let mut b = world(BARRACKS);
    let c = &mut b.ctx();
    portraits(c, 2);
    fill_slot_row_for_owner(c);
    assert_eq!((slot(c, 2), slot(c, 3)[0]), ([BUTTON, 1, 0], EMPTY_SLOT));
    DEFAULT_TABLE_DIRTY.set(c, 0);
    fill_slot_row_for_owner(c);
    CURSOR_MODE.set(c, MODE);
    DEFAULT_TABLE_DIRTY.set(c, 0);
    fill_slot_row_for_owner(c);
    assert_eq!((slot(c, 2), DEFAULT_TABLE_DIRTY.get(c)), ([BUTTON, 1, 1], 1));
    draw_slot_row(c);
    let x = 0x1f + 2 * 0x3c;
    assert_eq!([pixel(c, x, 0x223), pixel(c, x + 2, 0x225), pixel(c, x + 20, 0x234)], [0xb7, 0x36, 0x1d]);
    CURSOR_MODE.set(c, 0);
    fill_slot_row_for_owner(c);
    clear_screen(c);
    draw_slot_row(c);
    assert_eq!([pixel(c, x, 0x223), pixel(c, x + 2, 0x225), pixel(c, x + 20, 0x234)], [0xb7, 0, 0x1d]);
}

#[test]
fn with_four_portraits_the_button_is_beside_them_but_for_the_costs() {
    let mut b = world(BARRACKS);
    let c = &mut b.ctx();
    portraits(c, 4);
    fill_slot_row_for_owner(c);
    assert!((0..4).all(|i| slot(c, i)[0] != BUTTON));
    let flag_there = |c: &mut Ctx| {
        clear_screen(c);
        super::draw_panel_counters(c);
        pixel(c, 0x12a + 18, 0x234) == 0x1d
    };
    assert!(flag_there(c));
    PANEL_COUNTERS.set(c, 0, 5);
    assert!(!flag_there(c), "the costs of a unit");
    PANEL_COUNTERS.set(c, 0, 0);
    CLAN_BUILDING.set(c, HUMAN as u32, 0xffff);
    assert!(!flag_there(c), "nothing selected");
}

#[test]
fn on_the_small_screen_the_button_beside_the_row_has_its_frame_and_its_name() {
    let mut b = world(BARRACKS);
    b.own_texts = true;
    let c = &mut b.ctx();
    portraits(c, 4);
    c.wr16(VIEW_LIMITS, 640);
    c.wr16(VIEW_LIMITS + 2, 480);
    super::draw_panel_counters(c);
    // The panel is drawn where the large screen has it, and shown 0x80 higher.
    assert_eq!([pixel(c, 0x12a, 0x223), pixel(c, 0x12b, 0x224)], [47, 248]);
    SCROLL_X.set(c, 0x130);
    SCROLL_Y.set(c, 0x230 - 0x80);
    POINTER_ZONE.set(c, 0xb);
    draw_tip(c, 0x130, 0x230 - 0x80);
    assert_eq!((STEP_BOX_SHOWN.get(c), TEXT_BOX_Y.get(c)), (1, 0x240));
    assert_eq!([c.rd16(VIEW_LIMITS), c.rd16(VIEW_LIMITS + 2)], [640, 480]);
}

#[test]
fn dots_lead_from_the_exit_to_the_flag() {
    let mut b = world(BARRACKS);
    let c = &mut b.ctx();
    assert_eq!(mark(c), [], "no point");
    set(c, TO_TILE, T);
    TICK_COUNTER.set(c, 0);
    assert_eq!(flag(c), Some(T));
    let door = corner_tile(c, HOME, 0, 0) as u16;
    let (x, y) = ((door & 0xff) as u32 * 32 + 16, (door >> 8) as u32 * 32 + 16);
    let picture = mark(c);
    assert_eq!(pixel(c, x, y), DOT, "the first at the door");
    let dots = picture.iter().filter(|p| p.2 == DOT).count();
    assert!(dots >= 9 * 5 && dots.is_multiple_of(9), "{dots}");
    // The flag waves beside the pole's top.
    let at = ((T & 0xff) as u32 * 32 + 10, (T >> 8) as u32 * 32);
    assert_eq!(pixel(c, at.0, at.1), 0x1d);
    TICK_COUNTER.set(c, 0x23);
    mark(c);
    assert_eq!(pixel(c, at.0, at.1), 0x20);
    // The view moves on: so does the mark, and out of it nothing is drawn.
    VIEW_X.set(c, 2);
    assert_eq!(flag(c), Some(T - 2));
    VIEW_X.set(c, 100);
    assert_eq!(mark(c), []);
}

#[test]
fn a_farms_flag_stands_on_the_building_it_sends_into() {
    let mut b = world(FARM);
    let c = &mut b.ctx();
    set(c, TO_BUILDING, HOUSE);
    let middle = buildings::area::occupied_centre(c, HOUSE) as u16;
    assert_eq!(flag(c), Some(middle));
}

#[test]
fn the_mark_is_only_for_the_player_who_selected_his_building() {
    let hidden: [(&str, Change); 4] = [
        ("not selected", |c| CLAN_BUILDING.set(c, HUMAN as u32, HOUSE)),
        ("nothing selected", |c| CLAN_BUILDING.set(c, HUMAN as u32, 0xffff)),
        ("nobody in it", |c| Building::at(HOME as u32).set_owner(c, 200)),
        ("seen by another player", |c| LIST_OWNER.set(c, OTHER)),
    ];
    for (why, change) in hidden {
        let mut b = world(BARRACKS);
        let c = &mut b.ctx();
        set(c, TO_TILE, T);
        assert!(!mark(c).is_empty());
        change(c);
        assert_eq!(mark(c), [], "{why}");
    }
    let mut b = world(BARRACKS);
    set(&mut b.ctx(), TO_TILE, T);
    b.rally_on_screen = false;
    assert_eq!(mark(&mut b.ctx()), [], "a recording or replay");
}

#[test]
fn while_the_player_chooses_the_flag_goes_with_the_pointer() {
    let mut b = world(BARRACKS);
    let c = &mut b.ctx();
    set(c, TO_TILE, T);
    CURSOR_MODE.set(c, MODE);
    POINTER_ZONE.set(c, 0);
    let to: u16 = 0x0d03;
    SCROLL_X.set(c, (to & 0xff) * 32 + 20);
    SCROLL_Y.set(c, (to >> 8) * 32 + 9);
    assert_eq!(flag(c), Some(to));
    // Over a building: where the units would stop. Over its own: the point would be gone.
    GAUGE_BUILDING.set(c, HOUSE);
    let exit = buildings::area::free_tile_near_corner(c, HOUSE, 0, 0) as u16;
    assert_eq!(flag(c), Some(exit));
    GAUGE_BUILDING.set(c, HOME);
    assert_eq!(mark(c), []);
    // On the panel: the point there is.
    POINTER_ZONE.set(c, 0xb);
    assert_eq!(flag(c), Some(T));
}

#[test]
fn drawing_and_choosing_change_nothing_that_is_shared() {
    let mut b = world(FARM);
    let c = &mut b.ctx();
    set(c, TO_BUILDING, HOUSE);
    let before: State = c.state().clone();
    CURSOR_MODE.set(c, MODE);
    for gauge in [0xffff, HOME, HOUSE] {
        GAUGE_BUILDING.set(c, gauge);
        fill_slot_row_for_owner(c);
        draw_slot_row(c);
        draw_mark(c);
        super::draw_panel_counters(c);
    }
    assert_eq!(c.state(), &before);
}

#[test]
fn the_name_is_a_text_of_ours() {
    let shown = |b: &mut FlatBackend, key: u32| {
        let c = &mut b.ctx();
        CURSOR_MODE.set(c, MODE);
        POINTER_ZONE.set(c, 0);
        SCROLL_X.set(c, 300);
        SCROLL_Y.set(c, 300);
        STEP_KEY.set(c, key);
        STEP_BOX_SHOWN.set(c, 0);
        draw_tip(c, 300, 300);
        STEP_BOX_SHOWN.get(c) != 0
    };
    let mut b = world(BARRACKS);
    assert!(!shown(&mut b, 0), "a network pair or a recording");
    b.own_texts = true;
    assert!(!shown(&mut b, 0x6f_7000), "the game names what is there");
    assert!(shown(&mut b, 0));
    CURSOR_MODE.set(&mut b.ctx(), 0);
}
