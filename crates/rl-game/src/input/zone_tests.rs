//! The keys, the screen's edges, the minimap, the trade window and the slot row at the bottom: ticks
//! of [`super::handle`] with the pointer on their zones.

use super::map_tests::{Game, text};
use super::*;
use crate::buildings::test_world::*;
use crate::groups;
use crate::groups::List;
use crate::input::group_press::{DOUBLE_PRESS_TICKS, GroupKey};
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{BuildingType, CLAN_BUILDING};
use crate::layout::map::{MINIMAP_H, MINIMAP_W, MINIMAP_X, MINIMAP_Y, VIEW_LIMIT_0};
use crate::layout::messages::MSG_READ;
use crate::layout::misc::{CAST_SECTION, MOUSE_B_FLAG, POINTER_EXTRA, SLOT_FIRST, SLOT_LAST, STEAL_KIND};
use crate::layout::sections::IniSection;
use crate::layout::sound::Channel;
use crate::layout::sprites::{DEFAULT_TABLE_DIRTY, POINT_DRIFT, POINTS};
use crate::layout::trade::{FLAG_4E2E7C, PARTNER, SELF_ONLY};
use crate::layout::units::{UnitList, UnitStats};
use crate::layout::video::{FOCUS_TICK, FOCUS_TILE, RECT_H, RECT_W, RECT_X, RECT_Y};
use crate::port::Mem;

/// Where a unit's group record keeps the first entry shown, its values and its kinds.
const FIRST_SHOWN: u32 = 4;
const COUNT: u32 = 0;

impl Game {
    /// Makes zone `n` the one under the pointer, wherever it is.
    fn zone(&mut self, n: u16) {
        let c = &mut self.ctx();
        SLOT_FIRST.set(c, n);
        SLOT_LAST.set(c, n);
        crate::misc::util::set_slot(c, n, 0, 0, 800, 600);
    }

    /// Puts the pointer on slot `n` of the bottom row (0 to 3, 8 and 9 the caps).
    fn on_slot(&mut self, n: u16) {
        self.zone(0xb);
        let x = match n {
            0..=3 => 0x1f + 0x3c * n + 5,
            8 => 0x10,
            9 => 0x118,
            _ => 0x140,
        };
        self.pointer(x, 0x228);
    }

    /// A tick with a click on the slot.
    fn click_slot(&mut self, n: u16) -> Option<super::map_tests::Order> {
        self.on_slot(n);
        self.button(true, true);
        let order = self.tick();
        self.button(false, false);
        order
    }

    /// The row of building `id` (selected) of `kind`, with these entries (kind, value) in front.
    fn row(&mut self, id: u16, kind: u8, entries: &[(u8, u16)]) -> u32 {
        self.building(id, HUMAN, kind, 0x0606);
        self.selected_building(id);
        let c = &mut self.ctx();
        let list = crate::buildings::table_addr(c, kind, HUMAN);
        fill(c, list.address(), entries);
        list.address()
    }

    fn counters(&mut self) -> [u16; 4] {
        let c = &self.ctx();
        std::array::from_fn(|i| PANEL_COUNTERS.get(c, i as u32))
    }
}

fn fill(ctx: &mut Ctx, list: u32, entries: &[(u8, u16)]) {
    groups::reset(ctx, List::from_address(list), 16);
    for &(kind, value) in entries {
        groups::add(ctx, List::from_address(list), kind, value);
    }
}

#[test]
fn a_building_can_be_picked_from_the_row() {
    let mut g = Game::new();
    g.row(9, 2, &[(3, 4), (3, 0x14)]);
    let t = BuildingType::at(4);
    t.set_field_08(&mut g.ctx(), 3);
    t.set_field_0a(&mut g.ctx(), 5);
    t.set_field_0c(&mut g.ctx(), 7);
    let field = crate::buildings::type_field_13_addr(&mut g.ctx(), 4);
    g.on_slot(0);
    assert_eq!(g.tick(), None);
    assert_eq!(g.counters(), [3, 5, 7, 0]);
    assert_eq!(g.preview(), (field, 0xffff));
    assert_eq!(STEP_COUNT.get(&g.ctx()), 5, "shown at once");
    // Short of one of the three, the click does nothing.
    for short in [(2, 5, 7), (3, 4, 7), (3, 5, 6)] {
        stock_up(&mut g.ctx(), HUMAN, short.0, short.1, short.2);
        assert_eq!(g.click_slot(0), None);
        assert_eq!(g.mode(), 0, "{short:?}");
    }
    stock_up(&mut g.ctx(), HUMAN, 3, 5, 7);
    assert_eq!(g.click_slot(0), None);
    assert_eq!((g.mode(), PLACING_KIND.get(&g.ctx())), (3, 4));
    // The type 0x14 is not placed: it is ordered.
    stock_up(&mut g.ctx(), HUMAN, 100, 100, 100);
    g.set_mode(0);
    assert_eq!(g.click_slot(1), Some([0xf, 0, 0, 0, 0]));
    assert_eq!(g.mode(), 0);
}

#[test]
fn a_unit_is_ordered_from_the_row() {
    let mut g = Game::new();
    g.row(9, 2, &[(6, 3)]);
    let s = UnitStats::at(3);
    s.set_cost_potato(&mut g.ctx(), 4);
    s.set_cost_rock(&mut g.ctx(), 6);
    s.set_cost_piece(&mut g.ctx(), 8);
    let field = crate::units::records::stats_field_addr(&mut g.ctx(), 3);
    stock_up(&mut g.ctx(), HUMAN, 4, 6, 7);
    assert_eq!(g.click_slot(0), None, "not enough metal");
    assert_eq!(g.counters(), [4, 6, 8, 0]);
    assert_eq!(g.preview(), (field, 0xffff));
    stock_up(&mut g.ctx(), HUMAN, 4, 6, 8);
    assert_eq!(g.click_slot(0), Some([0x11, 3, 0, 0, 0]));
    // A look without a click orders nothing.
    g.on_slot(0);
    assert_eq!(g.tick(), None);
}

#[test]
fn something_to_steal_and_a_wall_set_the_cursor() {
    let mut g = Game::new();
    g.row(9, 2, &[(2, 2), (7, 9)]);
    PANEL_COUNTERS.set(&mut g.ctx(), 0, 5);
    g.on_slot(0);
    g.tick();
    assert_eq!(g.preview(), (text(0x2a), 0xffff));
    assert_eq!((g.counters(), g.mode()), ([0; 4], 0));
    g.click_slot(0);
    assert_eq!((g.mode(), STEAL_KIND.get(&g.ctx())), (0xb, 2));
    g.set_mode(0);
    g.on_slot(1);
    g.tick();
    assert_eq!((g.preview().0, g.mode()), (text(0x61), 0));
    g.click_slot(1);
    assert_eq!((g.mode(), PLACING_KIND.get(&g.ctx())), (0xa, 9));
}

#[test]
fn research_is_ordered_from_the_row() {
    let mut g = Game::new();
    g.row(9, 2, &[(4, 2)]);
    let s = IniSection::at(2);
    s.set_cost_patate(&mut g.ctx(), 2);
    s.set_cost_roche(&mut g.ctx(), 3);
    s.set_cost_piece(&mut g.ctx(), 4);
    let name = crate::sections::name_addr(&mut g.ctx(), 2);
    PANEL_COUNTERS.set(&mut g.ctx(), 3, 5);
    stock_up(&mut g.ctx(), HUMAN, 2, 3, 3);
    assert_eq!(g.click_slot(0), None);
    assert_eq!((g.counters(), g.preview().0), ([2, 3, 4, 0], name));
    stock_up(&mut g.ctx(), HUMAN, 2, 3, 4);
    assert_eq!(g.click_slot(0), Some([0x23, 2, 0, 0, 0]));
}

#[test]
fn the_building_of_kind_14_casts_its_spell_when_ready() {
    let mut g = Game::new();
    g.row(9, 0x14, &[(4, 2)]);
    let b = crate::layout::buildings::Building::at(9);
    assert_eq!(g.click_slot(0), None);
    assert_eq!((g.mode(), CAST_SECTION.get(&g.ctx())), (0, 0), "not ready");
    b.set_field_104(&mut g.ctx(), 3);
    g.on_slot(0);
    g.tick();
    assert_eq!(g.mode(), 0, "no click");
    VIEW_X.set(&mut g.ctx(), 3);
    g.click_slot(0);
    assert_eq!((g.mode(), POINTER_EXTRA.get(&g.ctx()), CAST_SECTION.get(&g.ctx())), (0xd, 8, 2));
    // The view is centred on the building (its tiles round to its corner).
    assert_eq!((VIEW_X.get(&g.ctx()), VIEW_Y.get(&g.ctx())), (0, 0));
}

#[test]
fn a_spell_in_the_row_of_a_unit_needs_the_mana() {
    let mut g = Game::new();
    let lead = g.lead(1, 4);
    let c = &mut g.ctx();
    let list = crate::units::ops::group_record_of(c, 1);
    fill(c, list.address(), &[(4, 3)]);
    IniSection::at(3).set_mana(c, 6);
    lead.set_byte_da(c, 5);
    assert_eq!(g.click_slot(0), None);
    // The counters show the mana, the other three whatever the stack held.
    assert_eq!((g.counters()[3], g.mode()), (6, 0));
    lead.set_byte_da(&mut g.ctx(), 6);
    g.on_slot(0);
    g.tick();
    assert_eq!(g.mode(), 0, "no click");
    g.click_slot(0);
    assert_eq!((g.mode(), CAST_SECTION.get(&g.ctx())), (5, 3));
}

#[test]
fn the_row_is_of_the_building_or_the_only_unit() {
    let mut g = Game::new();
    g.unit(1, HUMAN, 4, 0x1001);
    g.unit(2, HUMAN, 4, 0x1002);
    let c = &mut g.ctx();
    let list = crate::units::ops::group_record_of(c, 1);
    fill(c, list.address(), &[(3, 4)]);
    // Two units: no row; the slot is not even lit.
    g.selection(&[1, 2]);
    g.on_slot(0);
    g.button(true, false);
    g.tick();
    assert_eq!((g.preview().0, SLOT_HIGHLIGHT.get(&g.ctx())), (0, 0xffff));
    g.selection(&[1]);
    g.on_slot(0);
    g.button(true, false);
    g.tick();
    assert_ne!(g.preview().0, 0);
    assert_eq!(SLOT_HIGHLIGHT.get(&g.ctx()), 0);
}

#[test]
fn a_slot_is_lit_while_pressed_and_other_entries_are_not_shown() {
    let mut g = Game::new();
    g.row(9, 2, &[(1, 4), (5, 4), (8, 4), (3, 4)]);
    for slot in 0..3 {
        g.on_slot(slot);
        g.button(true, false);
        g.tick();
        assert_eq!(g.preview(), (0, 0xffff), "slot {slot}");
        assert_eq!(SLOT_HIGHLIGHT.get(&g.ctx()), slot);
    }
    DEFAULT_TABLE_DIRTY.set(&mut g.ctx(), 0);
    // Between the slots and the caps. The original tests the answer "no button" (0xffff) against
    // 0xff, so it still asks for a redraw.
    g.on_slot(0xff);
    g.button(true, false);
    g.tick();
    assert_eq!((SLOT_HIGHLIGHT.get(&g.ctx()), DEFAULT_TABLE_DIRTY.get(&g.ctx())), (0xffff, 1));
    g.on_slot(3);
    g.button(false, false);
    g.tick();
    assert_ne!(g.preview().0, 0);
    assert_eq!(SLOT_HIGHLIGHT.get(&g.ctx()), 0xffff);
}

#[test]
fn the_caps_scroll_the_row() {
    let mut g = Game::new();
    let list = g.row(9, 2, &[(3, 1), (3, 2), (3, 3), (3, 4), (3, 5), (3, 6)]);
    let shown = |g: &mut Game| g.ctx().rd16(list + FIRST_SHOWN);
    g.on_slot(9);
    g.tick();
    assert_eq!(shown(&mut g), 0, "no click");
    assert_eq!(DEFAULT_TABLE_DIRTY.get(&g.ctx()), 1);
    for want in [1, 2, 2] {
        g.click_slot(9);
        assert_eq!(shown(&mut g), want);
        assert_eq!(SLOT_HIGHLIGHT.get(&g.ctx()), 9);
    }
    // The row starts at the first entry shown.
    g.on_slot(0);
    g.tick();
    let third = crate::buildings::type_field_13_addr(&mut g.ctx(), 3);
    assert_eq!(g.preview().0, third);
    for want in [1, 0, 0] {
        g.click_slot(8);
        assert_eq!(shown(&mut g), want);
    }
    assert_eq!(g.ctx().rd16(list + COUNT), 6);
}

#[test]
fn a_building_without_a_row_is_quiet() {
    let mut g = Game::new();
    g.building(9, HUMAN, 2, 0x0606);
    g.selected_building(9);
    // The unit's row is at a null record.
    g.selected_building(0xffff);
    g.on_slot(0);
    g.button(true, false);
    g.tick();
    assert_eq!(SLOT_HIGHLIGHT.get(&g.ctx()), 0xffff);
}

#[test]
fn the_digit_keys_give_their_groups_orders() {
    let mut g = Game::new();
    DIGIT_KEY.set(&mut g.ctx(), 3);
    g.at(0x0101);
    assert_eq!(g.tick_keys(&[vk::CONTROL]), Some([0xb, 3, 0, 0, 0]));
    assert_eq!(DIGIT_KEY.get(&g.ctx()), 0);
    assert_eq!(g.tick(), None, "once");
    DIGIT_KEY.set(&mut g.ctx(), 2);
    assert_eq!(g.tick(), Some([0xc, 2, 0, 0, 0]));
}

#[test]
fn shift_and_a_digit_take_the_view_to_the_group() {
    for (tile, want) in [(0x1e32, (38, 22)), (0x0101, (0, 0)), (0x3f3f, (39, 47))] {
        let mut g = Game::new();
        let u = g.unit(1, HUMAN, 0, tile);
        u.set_filter_byte(&mut g.ctx(), 4);
        DIGIT_KEY.set(&mut g.ctx(), 4);
        assert_eq!(g.tick_keys(&[vk::SHIFT]), Some([0xc, 4, 0, 0, 0]));
        assert_eq!((VIEW_X.get(&g.ctx()), VIEW_Y.get(&g.ctx())), want, "unit at {tile:#x}");
    }
}

/// A tick `later` passes after the last one in which the window got `digit` pressed (the key
/// released again unless `held`), with `keys` down. Answers the view's corner.
fn press(g: &mut Game, digit: u8, later: u32, held: bool, keys: &[u32]) -> (u16, u16) {
    let c = &mut g.ctx();
    TICK_COUNTER.set(c, TICK_COUNTER.get(c) + later);
    VIEW_X.set(c, 0);
    VIEW_Y.set(c, 0);
    c.group_key(GroupKey::Down(digit));
    if !held {
        c.group_key(GroupKey::Up(digit));
    }
    DIGIT_KEY.set(c, digit);
    let code = if keys.contains(&vk::CONTROL) { 0xb } else { 0xc };
    assert_eq!(g.tick_keys(keys), Some([code, digit as u16, 0, 0, 0]), "the order as ever");
    (VIEW_X.get(&g.ctx()), VIEW_Y.get(&g.ctx()))
}

#[test]
fn a_double_press_of_a_digit_takes_the_view_to_the_group() {
    let mut g = Game::new();
    g.b.group_press = Some(Default::default());
    let u = g.unit(1, HUMAN, 0, 0x1e32);
    u.set_filter_byte(&mut g.ctx(), 4);
    let (there, here) = ((38, 22), (0, 0));
    assert_eq!(press(&mut g, 4, 1, false, &[]), here, "one press");
    assert_eq!(press(&mut g, 4, DOUBLE_PRESS_TICKS, false, &[]), there, "the second");
    assert_eq!(press(&mut g, 4, 40, false, &[]), here);
    assert_eq!(press(&mut g, 4, DOUBLE_PRESS_TICKS + 1, false, &[]), here, "too slow");
    assert_eq!(press(&mut g, 2, 40, false, &[]), here);
    assert_eq!(press(&mut g, 4, 1, false, &[]), here, "another digit");
    // Group 2 is empty: as Shift + 2, the view stays about its middle.
    assert_eq!(press(&mut g, 2, 40, false, &[]), here);
    assert_eq!(press(&mut g, 2, 1, false, &[]), press(&mut g, 2, 40, false, &[vk::SHIFT]));
    // Ctrl and Shift are no half of a double press; Shift moves the view as before.
    assert_eq!(press(&mut g, 4, 40, false, &[vk::CONTROL]), here);
    assert_eq!(press(&mut g, 4, 1, false, &[]), here, "after Ctrl");
    assert_eq!(press(&mut g, 4, 1, false, &[vk::CONTROL]), here);
    assert_eq!(press(&mut g, 4, 40, false, &[vk::SHIFT]), there);
    assert_eq!(press(&mut g, 4, 1, false, &[]), here, "after Shift");
    // A held key repeats.
    for i in 0..5 {
        assert_eq!(press(&mut g, 4, if i == 0 { 40 } else { 1 }, true, &[]), here, "repeat {i}");
    }
}

#[test]
fn a_double_press_does_nothing_without_a_player() {
    let mut g = Game::new();
    let u = g.unit(1, HUMAN, 0, 0x1e32);
    u.set_filter_byte(&mut g.ctx(), 4);
    assert_eq!(press(&mut g, 4, 1, false, &[]), (0, 0));
    assert_eq!(press(&mut g, 4, 1, false, &[]), (0, 0));
}

#[test]
fn space_shows_all_rows_and_the_arrows_scroll() {
    let mut g = Game::new();
    g.tick_keys(&[vk::SPACE]);
    assert_eq!(SHOW_ALL_ROWS.get(&g.ctx()), 1);
    g.tick();
    assert_eq!(SHOW_ALL_ROWS.get(&g.ctx()), 0);
    let view = |g: &mut Game| (VIEW_X.get(&g.ctx()), VIEW_Y.get(&g.ctx()));
    let at = |g: &mut Game, keys: &[u32]| {
        VIEW_X.set(&mut g.ctx(), 10);
        VIEW_Y.set(&mut g.ctx(), 10);
        g.tick_keys(keys);
        view(g)
    };
    assert_eq!(at(&mut g, &[vk::UP]), (10, 9));
    assert_eq!(at(&mut g, &[vk::DOWN]), (10, 11));
    assert_eq!(at(&mut g, &[vk::LEFT]), (9, 10));
    assert_eq!(at(&mut g, &[vk::RIGHT]), (11, 10));
    assert_eq!(at(&mut g, &[vk::UP, vk::DOWN, vk::RIGHT, vk::LEFT]), (11, 9), "one of each pair");
    assert_eq!(at(&mut g, &[]), (10, 10));
}

#[test]
fn return_and_x_centre_the_view_on_the_focus() {
    for key in [vk::RETURN, vk::X] {
        let mut g = Game::new();
        FOCUS_TILE.set(&mut g.ctx(), 0x2030);
        FOCUS_TICK.set(&mut g.ctx(), 0);
        g.tick_keys(&[key]);
        assert_eq!((VIEW_X.get(&g.ctx()), VIEW_Y.get(&g.ctx())), (36, 24), "key {key:#x}");
    }
}

#[test]
fn the_edges_scroll_faster_with_the_button_down() {
    // Zones 1 to 8: up-left, up, up-right, right, down-right, down, down-left, left.
    let steps = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];
    for (zone, (dx, dy)) in (1..).zip(steps) {
        for (down, n) in [(false, 1), (true, 2)] {
            let mut g = Game::new();
            VIEW_X.set(&mut g.ctx(), 10);
            VIEW_Y.set(&mut g.ctx(), 10);
            g.zone(zone);
            g.button(down, false);
            g.tick();
            let want = ((10 + dx * n) as u16, (10 + dy * n) as u16);
            assert_eq!((VIEW_X.get(&g.ctx()), VIEW_Y.get(&g.ctx())), want, "zone {zone} {down}");
            let base = if down { 0x1ddf } else { 0x1dd7 };
            assert_eq!(g.sprite(), (base + zone, 0));
        }
    }
}

#[test]
fn escape_opens_the_menu_and_waits_to_be_let_go() {
    let mut g = Game::new();
    g.zone(1);
    VIEW_X.set(&mut g.ctx(), 10);
    crate::layout::sound::CHANNEL_TOP.set(&mut g.ctx(), 0);
    Channel::at(0).set_volume(&mut g.ctx(), 9);
    assert_eq!(g.tick_held(&[(vk::ESCAPE, 4)]), Some([0xd, 0, 0, 0, 0]));
    assert!(g.b.keys.iter().all(|k| k.1 == 0), "polled until let go");
    assert_eq!(VIEW_X.get(&g.ctx()), 10, "nothing else is done that tick");
}

#[test]
fn escape_during_a_movie_closes_it_instead() {
    let mut g = Game::new();
    let c = &mut g.ctx();
    c.wr8(crate::layout::sprites::BYTE_4E1B0E.addr, 1);
    assert_eq!(g.tick_keys(&[vk::ESCAPE]), None);
    assert_eq!(crate::layout::sprites::BYTE_4E1B0E.get(&g.ctx()), 0);
}

#[test]
fn the_points_drift_only_when_asked() {
    let mut g = Game::new();
    g.ctx().wr8(POINT_DRIFT, 0);
    g.ctx().wr16(POINT_DRIFT + 2, 3);
    g.tick();
    assert_eq!(g.ctx().rd16(POINTS), 0);
    g.ctx().wr8(POINT_DRIFT, 1);
    g.tick();
    assert_ne!(g.ctx().rd16(POINTS), 0);
}

#[test]
fn the_right_button_deselects_and_takes_the_cursor_back() {
    let mut g = Game::new();
    g.lead(1, 0);
    g.building(9, HUMAN, 4, 0x0606);
    g.selected_building(9);
    g.set_mode(3);
    PLACING_KIND.set(&mut g.ctx(), 4);
    MOUSE_B_FLAG.set(&mut g.ctx(), 1);
    g.at(0x0101);
    assert_eq!(g.tick(), None);
    let c = &g.ctx();
    assert_eq!((UnitList::at(0).len(c), CLAN_BUILDING.get(c, 0)), (0, 0xffff));
    assert_eq!((g.mode(), PLACING_KIND.get(&g.ctx()), SLOT_ROW_MODE.get(&g.ctx())), (0, 0xff, 1));
    // Not over the row at the bottom.
    g.lead(1, 0);
    g.zone(0xb);
    g.tick();
    assert_eq!(UnitList::at(0).len(&g.ctx()), 1);
}

#[test]
fn a_right_click_is_a_command_in_a_network_game() {
    let mut g = Game::new();
    g.b.deselect_by_command = true;
    g.lead(1, 0);
    g.selected_building(9);
    MOUSE_B_FLAG.set(&mut g.ctx(), 1);
    g.at(0x0101);
    assert_eq!(g.tick(), Some([0x3, 0, 0, 0, 0]));
    let c = &g.ctx();
    assert_eq!((UnitList::at(0).len(c), CLAN_BUILDING.get(c, 0)), (1, 9), "left until it comes back");
}

#[test]
fn the_right_button_ends_a_building_spell_without_casting() {
    let mut g = Game::new();
    g.set_mode(0xd);
    POINTER_EXTRA.set(&mut g.ctx(), 5);
    MOUSE_B_FLAG.set(&mut g.ctx(), 1);
    g.zone(0x40);
    assert_eq!(g.tick(), None);
    assert_eq!((g.mode(), POINTER_EXTRA.get(&g.ctx())), (0, 0));
}

#[test]
fn a_building_spell_keeps_making_its_building_sound() {
    let mut g = Game::new();
    let b = g.building(9, HUMAN, 0x14, 0x0606);
    g.selected_building(9);
    g.set_mode(0xd);
    POINTER_EXTRA.set(&mut g.ctx(), 5);
    g.zone(0x40);
    g.tick();
    assert_eq!(building_sound(&g.ctx(), b).map(|s| s.0 & 0xff_ffff), Some(0x2_0000));
}

#[test]
fn the_minimap_sends_the_units_or_moves_the_view() {
    let mut g = Game::new();
    let c = &mut g.ctx();
    for (global, v) in [(MINIMAP_X, 100), (MINIMAP_Y, 200), (MINIMAP_W, 128), (MINIMAP_H, 128)] {
        global.set(c, v);
    }
    g.zone(0xa);
    g.pointer(148, 264);
    // A look: nothing moves.
    assert_eq!(g.tick(), None);
    assert_eq!(VIEW_X.get(&g.ctx()), 0);
    g.button(true, false);
    assert_eq!(g.tick(), None);
    // (48, 64) on a map of 64 tiles and a mini-map of 128; the view (25 by 17) is 50 by 34 pixels there.
    assert_eq!((VIEW_X.get(&g.ctx()), VIEW_Y.get(&g.ctx())), (11, 23));
    g.lead(1, 0);
    LOOP_COUNT.set(&mut g.ctx(), 11);
    VIEW_X.set(&mut g.ctx(), 0);
    assert_eq!(g.tick(), Some([5, 0x2018, 0, 0, 0]));
    assert_eq!(VIEW_X.get(&g.ctx()), 0, "the view stays");
    assert_eq!(g.sprite(), (pointer::MOVE, 3));
}

#[test]
fn the_minimap_is_dragged_with_the_right_button() {
    let mut g = Game::new();
    let c = &mut g.ctx();
    for (global, v) in [(MINIMAP_X, 100), (MINIMAP_Y, 200), (MINIMAP_W, 64), (MINIMAP_H, 64)] {
        global.set(c, v);
    }
    g.zone(0xa);
    g.pointer(110, 220);
    MOUSE_B_FLAG.set(&mut g.ctx(), 1);
    g.tick();
    let at = |g: &mut Game| (MINIMAP_X.get(&g.ctx()), MINIMAP_Y.get(&g.ctx()), MINIMAP_DRAG.get(&g.ctx()));
    assert_eq!(at(&mut g), (100, 200, 1), "taken where it is");
    assert_eq!(g.sprite().0, pointer::GRAB);
    // It moves with the pointer, even off the minimap.
    g.zone(1);
    g.pointer(150, 250);
    g.tick();
    assert_eq!(at(&mut g), (140, 230, 1));
    MOUSE_B_FLAG.set(&mut g.ctx(), 0);
    g.pointer(300, 300);
    g.tick();
    assert_eq!(at(&mut g), (140, 230, 0), "let go");
}

#[test]
fn the_trade_window_is_dragged_and_clicked() {
    let mut g = Game::new();
    let c = &mut g.ctx();
    for (global, v) in [(RECT_X, 100), (RECT_Y, 120), (RECT_W, 50), (RECT_H, 60)] {
        global.set(c, v);
    }
    g.zone(0x1a);
    g.pointer(110, 130);
    MOUSE_B_FLAG.set(&mut g.ctx(), 1);
    g.tick();
    let at = |g: &mut Game| (RECT_X.get(&g.ctx()), RECT_Y.get(&g.ctx()), WINDOW_DRAG.get(&g.ctx()));
    assert_eq!(at(&mut g), (100, 120, 1));
    assert_eq!(g.sprite().0, pointer::GRAB);
    g.pointer(140, 150);
    g.tick();
    assert_eq!(at(&mut g), (130, 140, 1));
    MOUSE_B_FLAG.set(&mut g.ctx(), 0);
    // (the drag laid the slots out anew)
    g.zone(0x1a);
    g.tick();
    assert_eq!(at(&mut g), (130, 140, 0));
    // A click in it accepts what the partner offers.
    let c = &mut g.ctx();
    PARTNER.set(c, HUMAN as u32, OTHER);
    SELF_ONLY.set(c, HUMAN as u32, 0);
    FLAG_4E2E7C.set(c, OTHER as u32, 1);
    g.button(true, true);
    g.tick();
    assert_eq!((FLAG_4E2E7C.get(&g.ctx(), 1), FLAG_4E2E7C.get(&g.ctx(), 0)), (3, 3));
}

#[test]
fn a_click_on_the_message_shows_its_movie_and_the_clan_marks_ally() {
    let mut g = Game::new();
    MSG_READ.set(&mut g.ctx(), 1);
    let record = 0x4e_7754 + 0x206;
    let c = &mut g.ctx();
    c.wr8(record, 0xa);
    c.wr_bytes(record + 0x106, b"seen\0");
    let path = |g: &mut Game| g.ctx().host_cstr(0x4e_1b18);
    g.zone(0x1b);
    g.tick();
    assert_eq!(path(&mut g), "", "no click");
    g.button(true, true);
    assert_eq!(g.tick(), None);
    assert_eq!(path(&mut g), "seen");
    for (zone, clan) in [(0x1c, 0), (0x1d, 1), (0x1f, 3)] {
        g.zone(zone);
        g.button(false, false);
        assert_eq!(g.tick(), None);
        g.button(true, true);
        assert_eq!(g.tick(), Some([0x26, HUMAN as u16, clan, 0, 0]));
    }
    g.zone(0x20);
    g.button(true, true);
    assert_eq!(g.tick(), None);
}

#[test]
fn a_drag_that_started_on_the_map_goes_on_over_the_edges() {
    let mut g = Game::new();
    g.at(0x0202);
    g.button(true, false);
    g.tick();
    VIEW_X.set(&mut g.ctx(), 10);
    g.zone(4);
    g.tick();
    assert_eq!(VIEW_X.get(&g.ctx()), 10, "the edge does not scroll");
    assert_eq!(VIEW_LIMIT_0.get(&g.ctx()), 800);
}
