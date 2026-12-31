//! Tests of [`super::queue_row`] (fix C56, P6-87): the row, the big portraits and the names as drawn.

use super::queue_row::*;
use super::view_marks::{draw_slot_row, fill_slot_row_for_owner};
use crate::bridge::State;
use crate::buildings::queue::{self, ADD, REPEAT};
use crate::buildings::test_world::*;
use crate::buildings::{self, placement::CURSOR_MODE};
use crate::groups;
use crate::layout::buildings::{Building, CLAN_BUILDING};
use crate::layout::map::{VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::messages::{Message, NO_STAR, TEXT_OFFSET};
use crate::layout::misc::{POINTER_ZONE, STEP_BOX_SHOWN, STEP_KEY, TEXT_BOX_X, TEXT_BOX_Y};
use crate::layout::players::{CONTROLLER_HUMAN, player};
use crate::layout::sprites::{DEFAULT_TABLE, DEFAULT_TABLE_DIRTY, VIEW_LIMITS};
use crate::layout::units::{LIST_OWNER, UnitStats};
use crate::layout::video::{BLOCK_B, VIEW_OFFSET_BYTE};
use crate::port::testing::{FlatBackend, clear_screen, drawn, pixel, sprite_screen};
use crate::port::{Ctx, Mem};
use crate::rules::{Profile, Rules};

const BARRACKS: u8 = 1;
const HOME: u16 = 1;
const SECOND: u16 = 2;
/// The corner of the button's cell in the large view, and of the first portrait's.
const BUTTON: (u16, u16) = (0x50, 513);
const FIRST: (u16, u16) = (0x50 + 42, 513);
/// The colours of the frames and of the bar.
const BRIGHT: u8 = 247;
const GREY: u8 = 33;
const PROGRESS: u8 = 48;

/// Something that happens to the game.
type Change = fn(&mut FlatBackend);

/// Two barracks of the player with nobody inside, the first one selected, so that what is added waits.
fn world() -> FlatBackend {
    let mut b = town();
    b.rules = Rules::from(Profile::Fixed);
    b.queues_on_screen = true;
    let c = &mut b.ctx();
    sprite_screen(c, 0x1dd8..0x2b40);
    player(HUMAN as u32).set_controller(c, CONTROLLER_HUMAN);
    LIST_OWNER.set(c, HUMAN);
    for (id, at) in [(HOME, 0x0404), (SECOND, 0x0410)] {
        house(c, id, HUMAN, BARRACKS, at);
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
    let list = buildings::table_addr(c, BARRACKS, HUMAN);
    groups::reset(c, list, 8);
    for &u in queue::makes(BARRACKS) {
        groups::add(c, list, 6, u as u16);
        UnitStats::at(u as u32).set_recruit_time(c, 5);
        UnitStats::at(u as u32).set_cost_potato(c, 10);
    }
    b
}

fn add(c: &mut Ctx, units: &[u16]) {
    for &u in units {
        queue::run(c, HUMAN, ADD, |_| [HOME, u, 0]);
    }
}

fn repeat(c: &mut Ctx, on: u16) {
    queue::run(c, HUMAN, REPEAT, |_| [BARRACKS as u16, on, 0]);
}

/// Building `id` trains `unit` and has done `percent` of it.
fn trains(c: &mut Ctx, id: u16, unit: u8, percent: u32) {
    let b = Building::at(id as u32);
    b.set_training_active(c, 1);
    b.set_tag(c, unit);
    b.set_training_progress(c, 5 * percent);
}

fn row(c: &mut Ctx) -> Vec<(u32, u32, u8)> {
    clear_screen(c);
    draw(c);
    drawn(c)
}

/// The frame's colour and the portrait of the `n`-th cell of the lowest line after the button.
fn cell(c: &Ctx, n: u32) -> (u8, u8) {
    let (x, y) = (FIRST.0 as u32 + 34 * n, FIRST.1 as u32);
    (pixel(c, x, y), pixel(c, x + 2, y + 2))
}

fn slot(c: &Ctx, i: u32) -> [u16; 3] {
    [0, 2, 4].map(|o| c.rd16(DEFAULT_TABLE + i * 6 + o))
}

fn slots(c: &mut Ctx) -> [[u16; 3]; 4] {
    fill_slot_row_for_owner(c);
    [0, 1, 2, 3].map(|i| slot(c, i))
}

#[test]
fn the_row_shows_what_is_in_training_then_what_waits() {
    let mut b = world();
    let c = &mut b.ctx();
    add(c, &[1, 2, 1]);
    trains(c, HOME, 0, 50);
    trains(c, SECOND, 8, 100);
    row(c);
    let face = |unit: u8| 0xcf_u8.wrapping_add(unit);
    let cells: Vec<_> = (0..5).map(|n| cell(c, n)).collect();
    let (b, g) = (BRIGHT, GREY);
    assert_eq!(cells, [(b, face(0)), (b, face(8)), (g, face(1)), (g, face(2)), (g, face(1))]);
    assert_eq!(cell(c, 5), (0, 0), "no more");
    // The bar under each in training: half of 28 pixels, and all of them.
    let bar = |c: &Ctx, n: u32| {
        let (x, y) = (FIRST.0 as u32 + 34 * n + 2, FIRST.1 as u32 + 2 + 25);
        (0..28).filter(|dx| pixel(c, x + dx, y) == PROGRESS).count()
    };
    assert_eq!([bar(c, 0), bar(c, 1), bar(c, 2)], [14, 28, 0]);
}

#[test]
fn the_button_is_dark_with_its_lamp_out_until_the_repeat_is_on() {
    let mut b = world();
    let c = &mut b.ctx();
    let sign = |c: &mut Ctx| {
        row(c);
        let at = |dx, dy| pixel(c, BUTTON.0 as u32 + dx, BUTTON.1 as u32 + dy);
        [at(0, 0), at(3, 2), at(16, 2), at(15, 15), at(2, 14), at(12, 11)]
    };
    let dark = |v: u8| v ^ 0x80;
    assert_eq!(sign(c), [GREY, dark(0xdb), dark(0xdd), dark(0xdf), dark(0xd9), 0x3b], "off at first");
    repeat(c, 1);
    assert_eq!(sign(c), [BRIGHT, 0xdb, 0xdd, 0xdf, 0xd9, 0x3d]);
    repeat(c, 0);
    assert_eq!(sign(c)[5], 0x3b);
}

#[test]
fn what_has_no_room_stands_in_a_line_above() {
    // The large view, that with a border of three tiles, and the small one: the cells in a line.
    for (w, h, border, per_line) in [(25u16, 17u16, 0u8, 16usize), (25, 17, 3, 11), (20, 13, 0, 11)] {
        let mut b = world();
        let c = &mut b.ctx();
        VIEW_W.set(c, w);
        VIEW_H.set(c, h);
        VIEW_OFFSET_BYTE.set(c, border);
        let edge = border as u16 * 32;
        assert_eq!(height(c), 32, "the button alone");
        add(c, &[0; 30]);
        let bottom = h * 32 - edge;
        let mut found: Vec<(u16, u16, u16)> = Vec::new();
        for y in (0..h * 32).rev().step_by(32) {
            for x in 0..w * 32 {
                if let Some(Cell::Waiting { place, .. }) = at(c, HUMAN, (x, y))
                    && found.last().is_none_or(|&(p, ..)| p != place)
                {
                    found.push((place, x, bottom - 1 - y + edge));
                }
            }
        }
        assert_eq!(found.len(), queue::MOST, "all that can wait are there");
        for (n, (place, x, up)) in found.into_iter().enumerate() {
            let left = edge + FIRST.0 + 34 * (n % per_line) as u16;
            assert_eq!((place, x), (n as u16, left), "{w} {border}");
            assert_eq!((up - edge) / 32, (n / per_line) as u16, "{w} {border}: {n}");
        }
        assert_eq!(height(c), 64);
        // Drawn within the view, clear of the signs at its sides.
        for (x, y, _) in row(c) {
            assert!((edge + 0x50..w * 32 - edge - 0x70).contains(&(x as u16)), "{x}");
            assert!((bottom - 64..bottom).contains(&(y as u16)), "{y}");
        }
    }
}

#[test]
fn the_cells_leave_no_gap_to_the_map() {
    let mut b = world();
    let c = &mut b.ctx();
    add(c, &[1, 2]);
    let mut seen = Vec::new();
    for x in 0..800 {
        let there = [511, 512, 543, 544].map(|y| at(c, HUMAN, (x, y)));
        assert_eq!((there[0], there[3], there[1]), (None, None, there[2]), "{x}");
        match there[1] {
            Some(cell) if seen.last() != Some(&cell) => seen.push(cell),
            None => assert!(!(0x50..0x50 + 42 + 2 * 34).contains(&x), "{x}"),
            _ => assert!((0x50..0x50 + 42 + 2 * 34).contains(&x), "{x}"),
        }
    }
    let waiting = |place, unit| Cell::Waiting { place, unit };
    assert_eq!(seen, [Cell::Repeat(false), waiting(0, 1), waiting(1, 2)]);
}

#[test]
fn a_big_portrait_stays_in_colour_and_counts_what_waits() {
    let mut b = world();
    let c = &mut b.ctx();
    // No stock at all, and something in training.
    trains(c, HOME, 0, 40);
    let face = |unit: u16| 0x29cf + unit;
    assert_eq!(slots(c), [[face(0), 1, 0], [face(1), 1, 0], [face(2), 1, 0], [face(8), 1, 0]]);
    add(c, &[1, 8, 1]);
    DEFAULT_TABLE_DIRTY.set(c, 0);
    assert_eq!(slots(c), [[face(0), 1, 0], [face(1), 2, 2], [face(2), 1, 0], [face(8), 2, 1]]);
    assert_eq!(DEFAULT_TABLE_DIRTY.get(c), 1, "the panel is drawn again");
    clear_screen(c);
    draw_slot_row(c);
    let digit = |c: &Ctx, i: u32| pixel(c, 0x20 + 0x3c * i + 0x15 + 24, 0x246);
    assert_eq!([digit(c, 0), digit(c, 1), digit(c, 2), digit(c, 3)], [0, 0x26, 0, 0x24]);
    let shaded = |c: &Ctx, i: u32| pixel(c, 0x21 + 0x3c * i, 0x225);
    assert_eq!(shaded(c, 1), 0xd0, "in colour");
    // A full queue takes nothing more: every portrait is grey, with its count.
    add(c, &[0; 16]);
    assert_eq!(slots(c).map(|s| [s[1], s[2]]), [[2, 16], [2, 2], [1, 0], [2, 1]]);
    add(c, &[2]);
    assert_eq!(slots(c).map(|s| [s[1], s[2]]), [[FULL, 16], [FULL, 2], [FULL, 1], [FULL, 1]]);
    clear_screen(c);
    draw_slot_row(c);
    assert_eq!((shaded(c, 1), digit(c, 1)), (0xd0 ^ 0x80, 0x26));
}

#[test]
fn unit_0x19_has_the_portrait_of_0x12() {
    let mut b = world();
    let c = &mut b.ctx();
    house(c, HOME, HUMAN, 0xd, 0x0404);
    trains(c, HOME, 0x19, 0);
    UnitStats::at(0x19).set_recruit_time(c, 5);
    row(c);
    assert_eq!(cell(c, 0), (BRIGHT, 0xe1));
}

#[test]
fn only_the_player_who_selected_his_building_sees_it() {
    let hidden: [(&str, Change); 8] = [
        ("a recording or replay", |b| b.queues_on_screen = false),
        ("original", |b| b.rules = Rules::from(Profile::Original)),
        ("nothing selected", |b| CLAN_BUILDING.set(&mut b.ctx(), HUMAN as u32, 0xffff)),
        ("nobody in it", |b| Building::at(HOME as u32).set_owner(&mut b.ctx(), 200)),
        ("another player's", |b| Building::at(HOME as u32).set_owner(&mut b.ctx(), OTHER)),
        ("being built", |b| Building::at(HOME as u32).set_state(&mut b.ctx(), 2)),
        ("a store", |b| Building::at(HOME as u32).set_kind(&mut b.ctx(), 3)),
        ("seen by another player", |b| LIST_OWNER.set(&mut b.ctx(), OTHER)),
    ];
    for (why, change) in hidden {
        let mut b = world();
        add(&mut b.ctx(), &[1, 1]);
        assert!(!row(&mut b.ctx()).is_empty());
        change(&mut b);
        let c = &mut b.ctx();
        assert_eq!((row(c), height(c)), (vec![], 0), "{why}");
        let owner = LIST_OWNER.get(c);
        assert_eq!(waiting(c, owner, 1), None, "{why}");
        assert_eq!(at(c, owner, (FIRST.0 + 2, FIRST.1 + 2)), None, "{why}");
    }
    // With units selected the panel is theirs.
    let mut b = world();
    let c = &mut b.ctx();
    put(c, 7, HUMAN, 0, 0x0a0a);
    let list = crate::layout::units::UnitList::at(HUMAN as u32);
    list.set_len(c, 1);
    assert_eq!(row(c), []);
}

#[test]
fn without_a_player_the_portraits_are_the_originals() {
    let mut b = world();
    add(&mut b.ctx(), &[1, 1]);
    trains(&mut b.ctx(), HOME, 0, 40);
    b.queues_on_screen = false;
    let c = &mut b.ctx();
    assert_eq!(slots(c).map(|s| [s[1], s[2]]), [[0, 40], [0, 0], [0, 0], [0, 0]]);
}

#[test]
fn a_unit_that_no_queue_makes_keeps_its_ways() {
    let mut b = world();
    let c = &mut b.ctx();
    assert_eq!(waiting(c, HUMAN, 5), None);
    assert!(waiting(c, HUMAN, 1).is_some());
}

#[test]
fn the_names_stand_above_the_pointer() {
    let shown = |b: &mut FlatBackend, (x, y): (u16, u16), zone: u16, key: u32| {
        let c = &mut b.ctx();
        POINTER_ZONE.set(c, zone);
        STEP_KEY.set(c, key);
        STEP_BOX_SHOWN.set(c, 0);
        draw_tip(c, x, y);
        STEP_BOX_SHOWN.get(c) != 0
    };
    let mut b = world();
    add(&mut b.ctx(), &[1]);
    let (button, unit) = ((BUTTON.0 + 5, BUTTON.1 + 5), (FIRST.0 + 5, FIRST.1 + 5));
    assert!(!shown(&mut b, button, 0xb, 0), "our own text, not in a network pair or a recording");
    assert!(shown(&mut b, unit, 0xb, 0), "the game's name of the unit");
    let place = |b: &mut FlatBackend| (TEXT_BOX_X.get(&b.ctx()), TEXT_BOX_Y.get(&b.ctx()));
    assert_eq!(place(&mut b), (unit.0 + 0x18, FIRST.1 - 22));
    add(&mut b.ctx(), &[1; 19]);
    for (y, line) in [(FIRST.1 - 1, 0), (FIRST.1 + 30, 0), (FIRST.1 - 2, 1)] {
        assert!(shown(&mut b, (unit.0, y), 0xb, 0));
        assert_eq!(place(&mut b).1, FIRST.1 - 22 - 32 * line, "{y}");
    }
    b.own_texts = true;
    assert!(shown(&mut b, button, 0xb, 0));
    assert!(!shown(&mut b, button, 0xb, 0x6f_7000), "the game names something");
    assert!(!shown(&mut b, button, 0xa, 0), "the minimap lies on it");
    assert!(!shown(&mut b, (400, 300), 0xb, 0));
}

#[test]
fn drawing_changes_nothing_that_is_shared() {
    let mut b = world();
    b.own_texts = true;
    let c = &mut b.ctx();
    add(c, &[1, 2, 1]);
    repeat(c, 1);
    trains(c, HOME, 0, 50);
    let before: State = c.state().clone();
    CURSOR_MODE.set(c, 0);
    POINTER_ZONE.set(c, 0xb);
    fill_slot_row_for_owner(c);
    draw_slot_row(c);
    draw(c);
    height(c);
    for x in [BUTTON.0, FIRST.0] {
        draw_tip(c, x, BUTTON.1);
    }
    assert_eq!(c.state(), &before);
}

#[test]
fn a_message_stands_above_the_row() {
    let mut b = world();
    let c = &mut b.ctx();
    crate::messages::push(c, 1, 0);
    let m = Message::at(0);
    c.wr_bytes(m.addr + TEXT_OFFSET, b"Hi\0");
    m.set_star_at(c, NO_STAR);
    m.set_timer(c, 10);
    let top = |c: &mut Ctx| {
        clear_screen(c);
        crate::messages::draw_current(c);
        drawn(c).first().expect("the text").1
    };
    let one = top(c);
    add(c, &[0; 17]);
    let two = top(c);
    CLAN_BUILDING.set(c, HUMAN as u32, 0xffff);
    let none = top(c);
    assert_eq!([none - one, none - two], [32, 64]);
    // The host is told, for the chat.
    let mut told = Vec::new();
    for selected in [HOME, 0xffff] {
        CLAN_BUILDING.set(&mut b.ctx(), HUMAN as u32, selected);
        draw(&mut b.ctx());
        told.push(b.queue_row);
    }
    assert_eq!(told, [64, 0]);
}
