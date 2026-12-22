//! What the mouse and the keys ask for on the map: ticks of [`super::handle`] on a
//! [`town`](crate::buildings::test_world::town), seen as the order queued for the clan and the
//! pointer, cursor mode and panel preview left behind.

use super::*;
use crate::buildings::test_world::*;
use crate::layout::map::{FOG_MAPS, PLANE_PTRS, TILE_IMAGES_PTR, VIEW_LIMIT_0, VIEW_LIMIT_1};
use crate::layout::misc::{
    CAST_SECTION, DRAG_FROM, DRAG_TO, DWORD_TABLE_PTR, GATHER_FROM, GATHER_FROM_KIND, GATHER_KIND, MOUSE_VIEW_FLAG,
    SELECTION_X0, SELECTION_X1, SELECTION_Y0, SELECTION_Y1, SLOT_FIRST, SLOT_LAST, STEAL_KIND,
};
use crate::layout::sections::IniSection;
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::trade::CLICK_RESET_BYTE;
use crate::layout::units::{UnitList, UnitStats};
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::port::Mem;
use crate::port::testing::FlatBackend;

/// The command records of the clans and the text table.
const RECORDS: u32 = 0x6f_4000;
pub(super) const TEXTS: u32 = 0x6f_6000;
/// The address of text `n` of the table.
pub(super) const fn text(n: u32) -> u32 {
    0x6f_7000 + n * 0x20
}

/// An order as queued: the code and its four values.
pub(super) type Order = [u16; 5];

pub(super) struct Game {
    pub b: FlatBackend,
}

impl Game {
    /// The town seen from its first tile (25 by 17 tiles), the pointer on the map.
    pub fn new() -> Game {
        let mut g = Game { b: town() };
        let c = &mut g.ctx();
        for (global, v) in [(VIEW_X, 0), (VIEW_Y, 0), (VIEW_W, 25), (VIEW_H, 17)] {
            global.set(c, v);
        }
        VIEW_LIMIT_0.set(c, 800);
        VIEW_LIMIT_1.set(c, 600);
        for clan in 0..5 {
            c.wr32(RECORD_PTRS + clan * 4, RECORDS + clan * 0x40);
        }
        DWORD_TABLE_PTR.set(c, TEXTS);
        for i in 0..0x100 {
            c.wr32(TEXTS + i * 4, text(i));
        }
        STEP_LIMIT.set(c, 5);
        SLOT_FIRST.set(c, 1);
        SLOT_LAST.set(c, 0);
        for clan in 0..4 {
            CLAN_BUILDING.set(c, clan, 0xffff);
        }
        g
    }

    pub fn ctx(&mut self) -> Ctx<'_> {
        self.b.ctx()
    }

    /// Puts the pointer in the middle of the map tile `tile` (the view starts at the map's corner).
    pub fn at(&mut self, tile: u16) {
        self.pointer((tile & 0xff) * 32 + 5, (tile >> 8) * 32 + 7);
    }

    pub fn pointer(&mut self, x: u16, y: u16) {
        let c = &mut self.ctx();
        SCROLL_X.set(c, x);
        SCROLL_Y.set(c, y);
    }

    /// The left button: down, and `click` when it has just been let go.
    pub fn button(&mut self, down: bool, click: bool) {
        let c = &mut self.ctx();
        SCROLL_FLAG.set(c, down as u8);
        CLICK_FLAG.set(c, click as u8);
    }

    /// A tick with these keys down (for one poll each). Returns the order queued, if any.
    pub fn tick_keys(&mut self, keys: &[u32]) -> Option<Order> {
        self.tick_held(&keys.iter().map(|&k| (k, 1)).collect::<Vec<_>>())
    }

    /// [`Game::tick_keys`] with the number of polls that find each key down.
    pub fn tick_held(&mut self, keys: &[(u32, u32)]) -> Option<Order> {
        for i in 0..5 {
            self.ctx().wr16(RECORDS + HUMAN as u32 * 0x40 + i * 2, 0);
        }
        self.b.polls_left = 100;
        self.b.keys = keys.to_vec();
        handle(&mut Resumable::enter(&mut self.b.resumable_ctx()), HUMAN);
        let c = &self.ctx();
        let order: Order = std::array::from_fn(|i| c.rd16(RECORDS + HUMAN as u32 * 0x40 + i as u32 * 2));
        (order != [0; 5]).then_some(order)
    }

    pub fn tick(&mut self) -> Option<Order> {
        self.tick_keys(&[])
    }

    /// A tick with the pointer on `tile` and no button.
    pub fn hover(&mut self, tile: u16) -> Option<Order> {
        self.at(tile);
        self.button(false, false);
        self.tick()
    }

    /// A tick with a click on `tile`.
    pub fn click(&mut self, tile: u16) -> Option<Order> {
        self.at(tile);
        self.button(true, true);
        let order = self.tick();
        self.button(false, false);
        order
    }

    /// [`Game::click`] with `key` down.
    pub fn click_holding(&mut self, tile: u16, key: u32) -> Option<Order> {
        self.at(tile);
        self.button(true, true);
        let order = self.tick_keys(&[key]);
        self.button(false, false);
        order
    }

    /// Open ground a building can stand on, around `tile`.
    pub fn level_ground(&mut self, tile: u16) {
        for dy in 0..6 {
            for dx in 0..6 {
                self.set_image(tile - 0x303 + dy * 0x100 + dx, 0x160);
            }
        }
    }

    /// The pointer's sprite, and the frame of it.
    pub fn sprite(&mut self) -> (u16, u32) {
        let c = &self.ctx();
        (POINTER_BASE.get(c), POINTER_FRAME.get(c))
    }

    pub fn mode(&mut self) -> u16 {
        CURSOR_MODE.get(&self.ctx())
    }

    pub fn set_mode(&mut self, mode: u16) {
        CURSOR_MODE.set(&mut self.ctx(), mode);
    }

    /// The units of the player's list, the first the one in front.
    pub fn selection(&mut self, units: &[u16]) {
        let c = &mut self.ctx();
        let list = UnitList::at(HUMAN as u32);
        list.set_len(c, units.len() as u16);
        for (i, &u) in (0..).zip(units) {
            c.wr16(list.addr + 2 + i * 2, u);
            crate::layout::units::unit(c, u as u32).set_list_flag(c, 1);
        }
    }

    /// A unit on `tile`.
    pub fn unit(&mut self, slot: u16, owner: u8, kind: u8, tile: u16) -> crate::layout::units::Unit {
        put(&mut self.ctx(), slot, owner, kind, tile)
    }

    /// A unit of the player's in the selection (alone), of `kind`, out of the way at the bottom.
    pub fn lead(&mut self, slot: u16, kind: u8) -> crate::layout::units::Unit {
        let u = self.unit(slot, HUMAN, kind, 0x1000 + slot);
        self.selection(&[slot]);
        u
    }

    /// A finished building of `kind` on the four tiles from `tile`.
    pub fn building(&mut self, id: u16, owner: u8, kind: u8, tile: u16) -> crate::layout::buildings::Building {
        let c = &mut self.ctx();
        let b = house(c, id, owner, kind, tile);
        crate::layout::buildings::BuildingType::at(kind as u32).set_build_time(c, 1000);
        b.set_progress(c, 1000);
        stand(c, id, tile);
        b
    }

    pub fn selected_building(&mut self, id: u16) {
        CLAN_BUILDING.set(&mut self.ctx(), HUMAN as u32, id);
    }

    /// The marker of the map arrow and its first frame.
    pub fn arrow(&mut self) -> (u16, u16) {
        let c = &self.ctx();
        (ARROW_TILE.get(c), ARROW_FRAME.get(c))
    }

    pub fn preview(&mut self) -> (u32, u16) {
        let c = &self.ctx();
        (STEP_KEY.get(c), STEP_VALUE.get(c))
    }

    pub fn set_image(&mut self, tile: u16, image: u16) {
        let c = &mut self.ctx();
        c.wr16(TILE_IMAGES_PTR.get(c) + tile as u32 * 2, image);
    }

    pub fn hide_from_fog(&mut self, tile: u16) {
        let c = &mut self.ctx();
        c.wr8(FOG_MAPS.get(c, HUMAN as u32) + tile as u32, 0x10);
    }

    /// Marks the tile as never explored by the player.
    pub fn unexplore(&mut self, tile: u16) {
        let c = &mut self.ctx();
        c.wr8(PLANE_PTRS.get(c, HUMAN as u32) + tile as u32, 0x10);
    }
}

use crate::layout::buildings::CLAN_BUILDING;

const T: u16 = 0x0405;

#[test]
fn a_click_on_open_ground_sends_the_selected_units_there() {
    let mut g = Game::new();
    assert_eq!(g.click(T), None, "nothing selected: nothing to send");
    g.button(false, false);
    g.lead(1, 0);
    LOOP_COUNT.set(&mut g.ctx(), 19);
    assert_eq!(g.hover(T), None);
    assert_eq!(g.sprite(), (pointer::MOVE, 3), "frame 19 % 8");
    assert_eq!(g.click(T), Some([5, T, 0, 0, 0]));
    assert_eq!(g.arrow(), (T, 0x1e03));
    // Outside the view nothing happens.
    assert_eq!(g.click(0x0400 + 25), None);
}

#[test]
fn e_orders_the_selection_and_needs_one() {
    let mut g = Game::new();
    g.at(T);
    assert_eq!(g.tick_keys(&[vk::E]), None);
    g.lead(1, 0);
    assert_eq!(g.tick_keys(&[vk::E]), Some([0x25, 0, 0, 0, 0]));
}

#[test]
fn ground_that_a_unit_cannot_walk_is_refused() {
    let mut g = Game::new();
    g.lead(1, 0);
    // Something stands on the tile.
    block(&mut g.ctx(), T);
    assert_eq!(g.click(T), None);
    assert_eq!(g.sprite(), (pointer::REFUSED, 0));
    // Out of sight, only the tile's picture counts.
    g.hide_from_fog(T);
    assert_eq!(g.click(T), Some([5, T, 0, 0, 0]));
    set_class(&mut g.ctx(), T, 5, 0);
    assert_eq!(g.click(T), None);
    assert_eq!(g.sprite(), (pointer::REFUSED, 0));
    // Types 0x10 and 0x11 cross anything.
    g.lead(2, 0x10);
    assert_eq!(g.click(T), Some([5, T, 0, 0, 0]));
}

#[test]
fn gatherers_work_on_what_the_ground_holds() {
    // (unit type, class of the tile, image, order code)
    for (kind, class, image, code) in
        [(5, 0x1d, 0, 7), (0xd, 0x34, 0, 7), (5, 0x43, 0, 0x12), (7, 0x44, 0, 0x12), (6, 0x42, 0, 0x12)]
    {
        let mut g = Game::new();
        g.lead(1, kind);
        // A marker of kind 0 (class 0x42) is wood: anybody's; 0x43 food, 0x44 stone.
        set_class(&mut g.ctx(), T, class, 3);
        g.set_image(T, image);
        LOOP_COUNT.set(&mut g.ctx(), 8);
        assert_eq!(g.hover(T), None);
        assert_eq!(g.sprite(), (pointer::WORK, 2), "type {kind} on class {class:#x}");
        assert_eq!(g.click(T), Some([code, T, 0, 0, 0]), "type {kind} on class {class:#x}");
        assert_eq!(g.arrow(), (T, 0x1e03));
    }
}

#[test]
fn a_quarry_picture_gets_the_order_of_the_list_owner() {
    let mut g = Game::new();
    g.lead(1, 7);
    g.set_image(T, 0x251);
    assert_eq!(g.click(T), Some([6, T, 0, 0, 0]));
}

#[test]
fn the_type_6_walks_over_ground_without_a_marker() {
    let mut g = Game::new();
    g.lead(1, 6);
    assert_eq!(g.click(T), Some([5, T, 0, 0, 0]));
    assert_eq!(g.sprite().0, pointer::MOVE);
}

#[test]
fn the_first_click_of_a_gathering_order_is_kept() {
    // (unit type, class, image, what is remembered: from kind, gather kind)
    for (unit, class, image, from_kind, kind) in
        [(5, 0x1d, 0, 1, 1), (5, 0x43, 0, 2, 1), (7, 0, 0x255, 0, 2), (7, 0x44, 0, 2, 2), (6, 0x42, 0, 2, 0)]
    {
        let mut g = Game::new();
        g.lead(1, unit);
        set_class(&mut g.ctx(), T, class, 0);
        g.set_image(T, image);
        ANIM_TICK.set(&mut g.ctx(), 7);
        // Ctrl starts it: the cursor gathers from what is clicked.
        g.at(T);
        g.button(true, true);
        assert_eq!(g.tick_keys(&[vk::CONTROL]), None, "type {unit}");
        assert_eq!(g.mode(), 9, "type {unit}");
        assert_eq!(g.sprite(), (pointer::GATHER_FROM, 1));
        let c = &g.ctx();
        assert_eq!((GATHER_FROM_KIND.get(c), GATHER_FROM.get(c), GATHER_KIND.get(c)), (from_kind, T, kind));
    }
    // With nothing to gather the pointer says no.
    let mut g = Game::new();
    g.lead(1, 5);
    g.at(T);
    g.tick_keys(&[vk::CONTROL]);
    assert_eq!((g.mode(), g.sprite()), (8, (pointer::REFUSED, 0)));
}

#[test]
fn control_gathers_only_with_gatherers_and_lets_go_with_the_key() {
    let mut g = Game::new();
    g.lead(1, 0);
    g.at(T);
    g.tick_keys(&[vk::CONTROL]);
    assert_eq!(g.mode(), 0, "not a gatherer");
    for kind in [5, 6, 7, 0xd] {
        g.set_mode(0);
        g.lead(1, kind);
        g.tick_keys(&[vk::CONTROL]);
        assert_eq!(g.mode(), 8, "type {kind}");
        g.tick();
        assert_eq!(g.mode(), 0, "released");
    }
    // The second click (mode 9) stays while the key does, and ends when the units are others.
    g.set_mode(9);
    g.tick_keys(&[vk::CONTROL]);
    assert_eq!(g.mode(), 9);
    g.tick();
    assert_eq!(g.mode(), 0);
    g.set_mode(9);
    g.lead(1, 0);
    g.tick_keys(&[vk::CONTROL]);
    assert_eq!(g.mode(), 0);
}

#[test]
fn the_keys_shift_delete_and_alt_set_the_cursor_while_held() {
    let mut g = Game::new();
    g.at(T);
    for (key, mode) in [(vk::SHIFT, 0xc), (vk::DELETE, 7), (vk::MENU, 2)] {
        g.tick_keys(&[key]);
        assert_eq!(g.mode(), mode, "key {key:#x}");
        g.tick();
        assert_eq!(g.mode(), 0, "key {key:#x} let go");
    }
    // Another mode is not taken away by a key that is up.
    g.set_mode(1);
    g.tick();
    assert_eq!(g.mode(), 1);
}

#[test]
fn the_second_gathering_click_says_where_the_goods_go() {
    for (from_kind, code) in [(0, 6), (1, 7), (2, 8), (3, 0x13)] {
        let mut g = Game::new();
        g.lead(1, 5);
        GATHER_FROM_KIND.set(&mut g.ctx(), from_kind);
        GATHER_FROM.set(&mut g.ctx(), 0x0203);
        GATHER_KIND.set(&mut g.ctx(), 1);
        g.set_mode(9);
        ANIM_TICK.set(&mut g.ctx(), 5);
        g.at(T);
        g.button(true, true);
        // The second click: Ctrl still down.
        let order = g.tick_keys(&[vk::CONTROL]);
        assert_eq!(order, Some([code, 0x0203, 1, T, 1]), "from kind {from_kind}");
        assert_eq!((g.mode(), g.arrow().0), (0, T));
        assert_eq!(g.sprite(), (pointer::GATHER_TO, 2));
    }
}

#[test]
fn goods_go_only_into_a_storage_of_the_players_that_takes_all_the_units() {
    let mut g = Game::new();
    g.lead(1, 5);
    let at = 0x0606;
    let b = g.building(7, HUMAN, 3, at);
    GATHER_FROM_KIND.set(&mut g.ctx(), 1);
    GATHER_FROM.set(&mut g.ctx(), 0x0203);
    let drop = |g: &mut Game| {
        g.set_mode(9);
        g.at(at);
        g.button(true, true);
        g.tick_keys(&[vk::CONTROL])
    };
    assert_eq!(drop(&mut g), Some([7, 0x0203, 2, 7, 0]));
    // Not a storage.
    b.set_kind(&mut g.ctx(), 2);
    assert_eq!(drop(&mut g), None);
    assert_eq!((g.sprite(), g.mode()), ((pointer::REFUSED, 0), 9));
    // Another clan's.
    b.set_kind(&mut g.ctx(), 4);
    b.set_owner(&mut g.ctx(), OTHER);
    assert_eq!(drop(&mut g), None);
    // A kind 4 takes only type 5.
    b.set_owner(&mut g.ctx(), HUMAN);
    g.lead(1, 6);
    assert_eq!(drop(&mut g), None);
    g.lead(1, 5);
    assert!(drop(&mut g).is_some());
}

#[test]
fn a_storage_of_the_players_is_where_gathering_can_start() {
    // (units, what is remembered: the kind of goods)
    for (kind, goods) in [(7, 2), (5, 1), (6, 0)] {
        let mut g = Game::new();
        g.lead(1, kind);
        g.building(9, HUMAN, 3, 0x0606);
        g.set_mode(8);
        ANIM_TICK.set(&mut g.ctx(), 4);
        g.at(0x0606);
        g.button(true, true);
        assert_eq!(g.tick_keys(&[vk::CONTROL]), None);
        assert_eq!(g.sprite(), (pointer::GATHER_FROM, 1));
        let c = &g.ctx();
        assert_eq!((GATHER_FROM_KIND.get(c), GATHER_FROM.get(c), GATHER_KIND.get(c)), (3, 9, goods));
        assert_eq!(g.mode(), 9);
    }
    // Any other building, or another clan's: the units walk there instead.
    for (owner, building) in [(HUMAN, 2), (OTHER, 3)] {
        let mut g = Game::new();
        g.lead(1, 5);
        g.building(9, owner, building, 0x0606);
        g.set_mode(8);
        g.at(0x0606);
        g.button(true, true);
        assert_eq!(g.tick_keys(&[vk::CONTROL]), Some([5, 0x0606, 0, 0, 0]));
        assert_eq!((g.sprite(), g.mode()), ((pointer::REFUSED, 0), 8));
    }
}

#[test]
fn an_enemy_building_is_attacked_or_visited() {
    let mut g = Game::new();
    g.lead(1, 0);
    let b = g.building(9, OTHER, 2, 0x0606);
    LOOP_COUNT.set(&mut g.ctx(), 13);
    assert_eq!(g.click(0x0606), Some([0xe, 3, 9, 0, 0]));
    assert_eq!(g.sprite(), (pointer::ATTACK, 1));
    // Envoys go into the kinds 2 and 0x10.
    g.lead(1, 0xa);
    assert_eq!(g.click(0x0606), Some([0x10, 3, 9, 0, 0]));
    assert_eq!(g.sprite(), (pointer::ENVOY, 1));
    b.set_kind(&mut g.ctx(), 0x10);
    assert_eq!(g.click(0x0606), Some([0x10, 3, 9, 0, 0]));
    // Units that cannot attack do nothing.
    b.set_kind(&mut g.ctx(), 4);
    g.lead(1, 5);
    assert_eq!(g.click(0x0606), None);
}

#[test]
fn a_builder_works_on_what_is_not_finished_or_damaged() {
    let mut g = Game::new();
    g.lead(1, 7);
    let b = g.building(9, HUMAN, 2, 0x0606);
    b.set_progress(&mut g.ctx(), 500);
    LOOP_COUNT.set(&mut g.ctx(), 14);
    assert_eq!(g.click(0x0606), Some([0x14, 3, 9, 0, 0]));
    assert_eq!((g.sprite(), g.arrow().0), ((pointer::WORK, 2), 0x0606));
    b.set_progress(&mut g.ctx(), 1000);
    b.set_alternate_progress(&mut g.ctx(), 10);
    assert_eq!(g.click(0x0606), Some([0x14, 3, 9, 0, 0]));
    // Whole again: the builder enters it like anybody of its class.
    b.set_alternate_progress(&mut g.ctx(), 0);
    assert_eq!(g.click(0x0606), Some([0x10, 3, 9, 0, 0]));
    assert_eq!(g.sprite().0, pointer::ENTER);
}

#[test]
fn hurt_units_are_mended_at_their_workshop() {
    // (units, the building kind that mends them)
    for (kind, house) in [(0, 0x13), (0xb, 0xe)] {
        let mut g = Game::new();
        let u = g.lead(1, kind);
        UnitStats::at(kind as u32).set_unknown_8(&mut g.ctx(), 100);
        u.set_word_9a(&mut g.ctx(), 60);
        let b = g.building(9, HUMAN, house, 0x0606);
        ANIM_TICK.set(&mut g.ctx(), 0);
        LOOP_COUNT.set(&mut g.ctx(), 3);
        assert_eq!(g.click(0x0606), Some([0x15, 9, 0, 0, 0]), "type {kind}");
        assert_eq!(g.sprite(), (pointer::MEND, 1));
        // Not while it is being built.
        b.set_progress(&mut g.ctx(), 999);
        assert_eq!(g.click(0x0606), None);
    }
}

#[test]
fn a_building_that_takes_the_units_is_entered() {
    let mut g = Game::new();
    g.lead(1, 0);
    let b = g.building(9, HUMAN, 8, 0x0606);
    LOOP_COUNT.set(&mut g.ctx(), 20);
    assert_eq!(g.click(0x0606), Some([0x10, 3, 9, 0, 0]));
    assert_eq!(g.sprite(), (pointer::ENTER, 2));
    // The kind 0x15 has a pointer of its own.
    b.set_kind(&mut g.ctx(), 0x15);
    crate::layout::buildings::BuildingType::at(0x15).set_build_time(&mut g.ctx(), 1000);
    assert_eq!(g.click(0x0606), Some([0x10, 3, 9, 0, 0]));
    assert_eq!(g.sprite(), (pointer::ENTER_15, 2));
    // Not finished: the units walk to the tile.
    b.set_progress(&mut g.ctx(), 1);
    assert_eq!(g.click(0x0606), Some([5, 0x0606, 0, 0, 0]));
    assert_eq!(g.sprite(), (pointer::REFUSED, 0));
}

#[test]
fn a_building_of_the_players_that_takes_no_unit_is_picked() {
    let mut g = Game::new();
    g.lead(1, 0);
    g.building(9, HUMAN, 4, 0x0606);
    LOOP_COUNT.set(&mut g.ctx(), 7);
    assert_eq!(g.hover(0x0606), None);
    assert_eq!((g.sprite(), SELECTING.get(&g.ctx())), ((pointer::SELECT, 2), 0));
    g.button(true, false);
    assert_eq!(g.tick(), None);
    assert_eq!((g.sprite().0, SELECTING.get(&g.ctx())), (pointer::DRAG, 1));
    // Another clan's: the units are not told anything, and it is not picked.
    let mut g = Game::new();
    g.lead(1, 0);
    g.building(9, OTHER, 4, 0x0606);
    g.at(0x0606);
    g.button(true, false);
    assert_eq!(g.tick(), None);
    assert_eq!(SELECTING.get(&g.ctx()), 0);
}

#[test]
fn an_own_building_without_units_is_picked_up_or_double_clicked() {
    let mut g = Game::new();
    g.building(9, HUMAN, 4, 0x0606);
    g.selected_building(9);
    LOOP_COUNT.set(&mut g.ctx(), 6);
    assert_eq!(g.hover(0x0606), None);
    assert_eq!(g.sprite(), (pointer::SELECT, 1));
    MOUSE_VIEW_FLAG.set(&mut g.ctx(), 1);
    assert_eq!(g.hover(0x0606), Some([0x21, 9, 0, 0, 0]));
}

#[test]
fn a_selected_tower_shoots_what_is_in_reach() {
    let mut g = Game::new();
    g.building(2, HUMAN, 0xa, 0x0303);
    g.selected_building(2);
    g.building(9, OTHER, 4, 0x0606);
    assert_eq!(g.click(0x0606), Some([0xe, 3, 9, 0, 0]));
    assert_eq!(g.sprite().0, pointer::ATTACK);
    // A unit likewise.
    g.unit(4, OTHER, 0, 0x0505);
    assert_eq!(g.click(0x0505), Some([0xe, 1, 4, 0, 0]));
    // Nobody's is left alone.
    let u = g.unit(4, NOBODY, 0, 0x0505);
    assert_eq!(g.click(0x0505), None);
    u.set_owner(&mut g.ctx(), OTHER);
    // A house cannot shoot at all.
    g.selected_building(9);
    assert_eq!(g.click(0x0505), None);
}

#[test]
fn an_enemy_unit_is_attacked_by_the_selection() {
    let mut g = Game::new();
    g.lead(1, 0);
    let u = g.unit(4, OTHER, 0, T);
    LOOP_COUNT.set(&mut g.ctx(), 11);
    assert_eq!(g.click(T), Some([0xe, 1, 4, 0, 0]));
    assert_eq!(g.sprite(), (pointer::ATTACK, 5));
    // Nobody's units are not attacked, nor are the player's own.
    u.set_owner(&mut g.ctx(), NOBODY);
    assert_eq!(g.click(T), None);
    u.set_owner(&mut g.ctx(), HUMAN);
    LOOP_COUNT.set(&mut g.ctx(), 11);
    assert_eq!(g.hover(T), None);
    assert_eq!(g.sprite(), (pointer::SELECT, 1));
    // A press starts a rectangle, which the same release ends.
    assert_eq!(g.click(T), Some([1, T, T, 0, 0]));
    g.lead(1, 0);
    // The gathering cursor leaves units alone.
    g.lead(1, 5);
    u.set_owner(&mut g.ctx(), OTHER);
    g.at(T);
    g.button(true, true);
    assert_eq!(g.tick_keys(&[vk::CONTROL]), None);
}

#[test]
fn a_vehicle_is_boarded_or_repaired_by_the_type_6() {
    let mut g = Game::new();
    g.lead(1, 6);
    let vehicle = g.unit(4, HUMAN, 0xb, T);
    // The original reads the stats of the slot numbered like the vehicle's type: slot 0xb.
    g.unit(0xb, HUMAN, 2, 0x0a0a);
    UnitStats::at(2).set_unknown_8(&mut g.ctx(), 100);
    vehicle.set_word_9a(&mut g.ctx(), 50);
    ANIM_TICK.set(&mut g.ctx(), 3);
    assert_eq!(g.click(T), Some([0x14, 1, 4, 0, 0]));
    assert_eq!(g.sprite(), (pointer::REPAIR, 1));
    vehicle.set_word_9a(&mut g.ctx(), 51);
    assert_eq!(g.click(T), Some([0x10, 1, 4, 0, 0]));
    assert_eq!(g.sprite(), (pointer::ENTER, 0));
    // Other units board it, hurt or not.
    g.lead(1, 0);
    vehicle.set_word_9a(&mut g.ctx(), 1);
    ANIM_TICK.set(&mut g.ctx(), 5);
    assert_eq!(g.click(T), Some([0x10, 1, 4, 0, 0]));
    assert_eq!(g.sprite(), (pointer::ENTER, 2));
}

#[test]
fn a_double_click_on_the_leader_asks_for_its_action() {
    // (leader's type, pieces of kind 2 carried, the order's values)
    for (kind, carried, values) in [
        (7, 0, Some((2, 2))),
        (5, 0, Some((2, 1))),
        (6, 0, Some((2, 0))),
        (0xd, 0, Some((1, 0))),
        (0xd, 1, Some((2, 1))),
        (0xc, 0, Some((1, 0))),
        (0, 0, None),
    ] {
        let mut g = Game::new();
        g.lead(1, kind);
        let u = g.unit(1, HUMAN, kind, T);
        g.selection(&[1]);
        if carried > 0 {
            give(&mut g.ctx(), u, 1, carried);
            let list = crate::units::ops::member_list(&mut g.ctx(), 1);
            crate::groups::add(&mut g.ctx(), list, 2, 1);
        }
        MOUSE_VIEW_FLAG.set(&mut g.ctx(), 1);
        LOOP_COUNT.set(&mut g.ctx(), 9);
        let want = values.map(|(c, d)| [9, 1, c, d, 0]);
        assert_eq!(g.hover(T), want, "type {kind} with {carried}");
        assert_eq!(g.sprite(), (pointer::SELECT, 4));
    }
}

#[test]
fn a_drag_from_the_ground_selects_the_units_inside() {
    let mut g = Game::new();
    let u = g.unit(3, HUMAN, 0, 0x0404);
    let other = g.unit(4, OTHER, 0, 0x0405);
    let far = g.unit(5, HUMAN, 0, 0x0a0a);
    g.at(0x0202);
    g.button(true, false);
    assert_eq!(g.tick(), None);
    let c = &g.ctx();
    assert_eq!((SELECTION_X0.get(c), SELECTION_Y0.get(c), DRAG_FROM.get(c)), (69, 71, 0x0202));
    assert_eq!((SELECTION_X1.get(c), SELECTION_Y1.get(c)), (69, 71));
    assert_eq!(SELECTING.get(c), 1);
    assert_eq!(g.sprite(), (pointer::DRAG, 0));
    // The rectangle follows the pointer (the sprite is drawn off by 7).
    g.pointer(0x0606 % 256 * 32 + 5, 6 * 32 + 7);
    assert_eq!(g.tick(), None);
    let c = &g.ctx();
    assert_eq!((SELECTION_X1.get(c), SELECTION_Y1.get(c), DRAG_TO.get(c)), (197, 199, 0x0606));
    assert_eq!((SCROLL_X.get(c), SCROLL_Y.get(c)), (190, 192));
    // Letting go selects.
    g.pointer(0x0606 % 256 * 32 + 5, 6 * 32 + 7);
    g.button(true, true);
    assert_eq!(g.tick(), Some([1, 0x0202, 0x0606, 0, 0]));
    assert_eq!(SELECTING.get(&g.ctx()), 0);
    let c = &g.ctx();
    assert_eq!((u.list_flag(c), other.list_flag(c), far.list_flag(c)), (1, 0, 0));
    assert_eq!(c.rd16(crate::layout::sprites::DEFAULT_TABLE + 0x44), 0);
}

#[test]
fn a_drag_over_no_unit_selects_the_building_under_the_pointer() {
    for (kind, reset) in [(0x10, 1), (4, 0)] {
        let mut g = Game::new();
        let b = g.building(9, HUMAN, kind, 0x0606);
        b.set_level_rising(&mut g.ctx(), 0);
        g.at(0x0606);
        g.button(true, false);
        g.tick();
        g.at(0x0606);
        g.button(true, true);
        assert_eq!(g.tick(), Some([2, 9, 0, 0, 0]), "kind {kind}");
        assert_eq!(CLICK_RESET_BYTE.get(&g.ctx()), reset);
        assert_eq!(SELECTING.get(&g.ctx()), 0);
    }
    // Another clan's building is only remembered for the panel.
    let mut g = Game::new();
    g.building(9, OTHER, 4, 0x0606);
    g.at(0x0606);
    g.button(true, false);
    g.tick();
    g.at(0x0606);
    g.button(true, true);
    assert_eq!(g.tick(), None);
}

#[test]
fn the_panel_previews_what_is_under_the_pointer() {
    let mut g = Game::new();
    // A marker: food (index 1) with the pieces on it.
    set_class(&mut g.ctx(), 0x0101, 0x43, 17);
    g.hover(0x0101);
    assert_eq!(g.preview(), (text(0x29), 17));
    // A wood tile.
    set_class(&mut g.ctx(), 0x0102, 0x34, 0);
    g.hover(0x0102);
    assert_eq!(g.preview(), (text(0x2c), 0xffff));
    // A quarry: its footprint's value, at once.
    g.set_image(0x0103, 0x256);
    let footprint = crate::layout::map::Footprint::at(3);
    footprint.set_anchor(&mut g.ctx(), 0x0103);
    footprint.set_value(&mut g.ctx(), 321);
    g.hover(0x0103);
    assert_eq!(g.preview(), (text(0x5b), 321));
    assert_eq!(STEP_COUNT.get(&g.ctx()), 5);
    // A marker of the player's clan.
    set_class(&mut g.ctx(), 0x0104, 0x46, HUMAN);
    g.hover(0x0104);
    assert_eq!(g.preview(), (text(0x33), 0xffff));
    set_class(&mut g.ctx(), 0x0104, 0x46, OTHER);
    g.hover(0x0104);
    assert_eq!(g.preview(), (0, 0xffff));
    // A building, then a unit over it.
    g.building(9, OTHER, 4, 0x0606);
    g.hover(0x0606);
    let field = crate::buildings::type_field_13_addr(&mut g.ctx(), 4);
    assert_eq!(g.preview(), (field, 0xffff));
    assert_eq!(GAUGE_BUILDING.get(&g.ctx()), 9);
    g.unit(4, OTHER, 0x11, 0x0606);
    g.hover(0x0606);
    let stats = crate::units::records::stats_field_addr(&mut g.ctx(), 0x11);
    assert_eq!(g.preview(), (stats, 0xffff));
    assert_eq!(UNIT_ALWAYS_ROW.get(&g.ctx()), 4);
    // Out of sight nothing but the ground is seen.
    g.hide_from_fog(0x0606);
    g.hover(0x0606);
    assert_eq!(g.preview(), (0, 0xffff));
    assert_eq!(UNIT_ALWAYS_ROW.get(&g.ctx()), 0xffff);
}

#[test]
fn a_double_click_on_a_unit_of_the_players_makes_it_answer() {
    for (double, listed, heard) in [(1, true, true), (0, true, false), (1, false, false)] {
        let mut g = Game::new();
        let u = g.unit(4, HUMAN, 3, T);
        // The bank of unit sounds gets the answer of type 3.
        let c = &mut g.ctx();
        let n = c.rd16(crate::layout::sound::BANK_C + 4) as u32;
        let at = c.rd32(crate::layout::sound::BANK_C + 0xc);
        c.wr32(at + n * 12, 3 << 16 | 0x200);
        c.wr16(crate::layout::sound::BANK_C + 4, n as u16 + 1);
        if listed {
            g.selection(&[4]);
        }
        MOUSE_VIEW_FLAG.set(&mut g.ctx(), double);
        g.hover(T);
        assert_eq!(sound_of(&g.ctx(), u).map(|s| s.0), heard.then_some(0x200), "{double} {listed}");
    }
}

#[test]
fn an_unexplored_tile_only_takes_a_move() {
    let mut g = Game::new();
    CAST_SECTION.set(&mut g.ctx(), 2);
    g.unexplore(T);
    block(&mut g.ctx(), T);
    assert_eq!(g.click(T), None, "nobody to send");
    g.lead(1, 0);
    LOOP_COUNT.set(&mut g.ctx(), 10);
    assert_eq!(g.click(T), Some([5, T, 0, 0, 0]));
    assert_eq!(g.sprite(), (pointer::MOVE, 2));
    g.set_mode(1);
    assert_eq!(g.click(T), None, "a cursor mode is refused there");
    assert_eq!(g.sprite(), (pointer::REFUSED, 0));
    // Without a spell ever cast the tile is like any other.
    g.set_mode(0);
    CAST_SECTION.set(&mut g.ctx(), 0);
    assert_eq!(g.click(T), None, "blocked ground");
}

#[test]
fn the_move_cursor_sends_once() {
    let mut g = Game::new();
    g.set_mode(1);
    LOOP_COUNT.set(&mut g.ctx(), 9);
    assert_eq!(g.hover(T), None);
    assert_eq!((g.sprite(), g.mode()), ((pointer::MOVE, 1), 1));
    assert_eq!(g.click(T), Some([5, T, 0, 0, 0]));
    assert_eq!(g.mode(), 0);
}

#[test]
fn the_attack_cursor_takes_units_that_can_or_the_selected_tower() {
    let mut g = Game::new();
    let attack = |g: &mut Game, tile| g.click_holding(tile, vk::MENU);
    g.unit(4, OTHER, 0, T);
    assert_eq!(attack(&mut g, T), None, "no unit, no building");
    assert_eq!(g.mode(), 2);
    g.lead(1, 0);
    LOOP_COUNT.set(&mut g.ctx(), 13);
    assert_eq!(attack(&mut g, T), Some([0xe, 1, 4, 0, 0]));
    assert_eq!((g.mode(), g.sprite()), (0, (pointer::ATTACK, 1)));
    // A leader that cannot attack.
    g.lead(1, 5);
    assert_eq!(attack(&mut g, T), None);
    assert_eq!((g.mode(), g.sprite()), (2, (pointer::REFUSED, 0)));
    // A selected tower attacks, whatever the units could.
    g.building(2, HUMAN, 0xa, 0x0303);
    g.selected_building(2);
    g.unit(5, OTHER, 0, 0x0506);
    assert_eq!(attack(&mut g, 0x0506), Some([0xe, 1, 5, 0, 0]));
}

#[test]
fn a_building_is_placed_by_a_builder_on_a_free_site() {
    let mut g = Game::new();
    g.level_ground(0x0808);
    let place = |g: &mut Game, kind: u8| {
        g.set_mode(3);
        PLACING_KIND.set(&mut g.ctx(), kind);
    };
    place(&mut g, 2);
    assert_eq!(g.click(0x0808), None);
    assert_eq!(g.mode(), 0, "nobody to build");
    assert_eq!(PLACING_KIND.get(&g.ctx()), 0xff);
    g.lead(1, 0);
    place(&mut g, 2);
    assert_eq!(g.click(0x0808), None);
    assert_eq!(g.mode(), 0, "not a builder");
    g.lead(1, 7);
    place(&mut g, 2);
    assert_eq!(g.hover(0x0808), None);
    assert_eq!(g.mode(), 3);
    assert_eq!(g.click(0x0808), Some([4, 2, 0x0808, 0, 0]));
    assert_eq!((g.mode(), PLACING_KIND.get(&g.ctx())), (0, 0xff));
    // A taken site.
    place(&mut g, 2);
    block(&mut g.ctx(), 0x0808);
    assert_eq!(g.click(0x0808), None);
    assert_eq!(g.mode(), 3);
}

#[test]
fn a_wall_goes_on_being_placed_until_the_builder_is_full() {
    let mut g = Game::new();
    g.level_ground(0x0808);
    g.level_ground(0x0909);
    let lead = g.lead(1, 7);
    g.set_mode(3);
    PLACING_KIND.set(&mut g.ctx(), 9);
    assert_eq!(g.click(0x0808), Some([4, 9, 0x0808, 0, 0]));
    assert_eq!((g.mode(), PLACING_KIND.get(&g.ctx())), (3, 9), "the next piece");
    // With ten waypoints no more.
    lead.set_waypoint_count(&mut g.ctx(), 10);
    assert_eq!(g.click(0x0909), None);
    assert_eq!((g.mode(), PLACING_KIND.get(&g.ctx())), (0, 0xff));
}

#[test]
fn a_spell_needs_the_leading_mage_and_its_mana() {
    let mut g = Game::new();
    CAST_SECTION.set(&mut g.ctx(), 1);
    IniSection::at(1).set_mana(&mut g.ctx(), 20);
    let cast = |g: &mut Game| {
        g.set_mode(5);
        g.click(T)
    };
    g.unit(4, OTHER, 0, T);
    assert_eq!(cast(&mut g), None);
    assert_eq!(g.mode(), 0, "nobody");
    let u = g.lead(1, 0);
    u.set_byte_da(&mut g.ctx(), 30);
    assert_eq!((cast(&mut g), g.mode()), (None, 0), "not a mage");
    let u = g.lead(1, 4);
    u.set_byte_da(&mut g.ctx(), 19);
    assert_eq!((cast(&mut g), g.mode()), (None, 0), "not enough");
    u.set_byte_da(&mut g.ctx(), 20);
    assert_eq!(cast(&mut g), Some([0x16, 1, 1, 4, 0]));
}

#[test]
fn each_spell_has_its_own_targets() {
    // (section, type of the unit on the tile, whether it can be the target)
    let cases = [
        (1, 0, true),
        (1, 4, false),
        (1, 0xb, false),
        (1, 0x11, false),
        (2, 0, true),
        (2, 4, false),
        (2, 5, false),
        (2, 0x10, false),
        (2, 0x12, true),
        (3, 4, true),
        (3, 0x12, true),
    ];
    for (section, kind, allowed) in cases {
        let mut g = Game::new();
        let u = g.lead(1, 4);
        u.set_byte_da(&mut g.ctx(), 5);
        CAST_SECTION.set(&mut g.ctx(), section);
        g.unit(4, OTHER, kind, T);
        g.set_mode(5);
        LOOP_COUNT.set(&mut g.ctx(), 10);
        let order = g.click(T);
        let want = allowed.then_some([0x16, section as u16, 1, 4, 0]);
        assert_eq!(order, want, "section {section} on type {kind:#x}");
        let base = if allowed { pointer::CAST + section as u16 * 8 } else { pointer::REFUSED };
        assert_eq!(g.sprite(), (base, if allowed { 2 } else { 0 }), "section {section} on type {kind:#x}");
    }
}

#[test]
fn a_spell_on_the_ground_needs_no_unit_and_others_do() {
    for (section, want) in [(0, Some([0x16, 0, 5, T, 0])), (4, Some([0x16, 4, 5, T, 0])), (1, None), (3, None)] {
        let mut g = Game::new();
        let u = g.lead(1, 4);
        u.set_byte_da(&mut g.ctx(), 5);
        CAST_SECTION.set(&mut g.ctx(), section);
        g.set_mode(5);
        assert_eq!(g.click(T), want, "section {section}");
    }
    // A section beyond the spells does nothing, not even refusing.
    let mut g = Game::new();
    let u = g.lead(1, 4);
    u.set_byte_da(&mut g.ctx(), 5);
    CAST_SECTION.set(&mut g.ctx(), 7);
    g.set_mode(5);
    assert_eq!(g.click(T), None);
    assert_eq!(g.sprite(), (pointer::CAST + 7 * 8, 0));
}

#[test]
fn only_an_idle_building_of_the_players_is_demolished() {
    let mut g = Game::new();
    let b = g.building(9, HUMAN, 4, 0x0606);
    g.selected_building(9);
    let demolish = |g: &mut Game, tile| g.click_holding(tile, vk::DELETE);
    assert_eq!(demolish(&mut g, T), None);
    assert_eq!(g.sprite(), (pointer::REFUSED, 0));
    b.set_training_active(&mut g.ctx(), 1);
    assert_eq!(demolish(&mut g, 0x0606), None, "busy");
    b.set_training_active(&mut g.ctx(), 0);
    b.set_owner(&mut g.ctx(), OTHER);
    assert_eq!(demolish(&mut g, 0x0606), None, "not ours");
    b.set_owner(&mut g.ctx(), HUMAN);
    LOOP_COUNT.set(&mut g.ctx(), 8);
    assert_eq!(demolish(&mut g, 0x0606), Some([0xa, 9, 0, 0, 0]));
    assert_eq!(g.sprite(), (pointer::DEMOLISH, 2));
    assert_eq!(CLAN_BUILDING.get(&g.ctx(), HUMAN as u32), 0xffff);
}

#[test]
fn the_type_14_unit_places_its_goal_until_it_has_enough() {
    let mut g = Game::new();
    let set = |g: &mut Game| g.set_mode(0xa);
    set(&mut g);
    assert_eq!(g.click(T), None);
    assert_eq!(g.mode(), 0, "nobody");
    set(&mut g);
    g.lead(1, 0);
    assert_eq!((g.click(T), g.mode()), (None, 0), "not a type 0xe");
    let u = g.lead(1, 0xe);
    u.set_byte_da(&mut g.ctx(), 5);
    set(&mut g);
    ANIM_TICK.set(&mut g.ctx(), 4);
    assert_eq!(g.hover(T), None);
    assert_eq!((g.sprite(), g.mode()), ((pointer::GATHER_TO, 1), 0xa));
    assert_eq!(g.click(T), Some([0x20, T, 0, 0, 0]));
    u.set_waypoint_count(&mut g.ctx(), 5);
    assert_eq!((g.click(T), g.mode()), (None, 0));
}

#[test]
fn a_thief_takes_from_a_storage_or_a_school() {
    let mut g = Game::new();
    let thief = |g: &mut Game, kind: u8, steal: u8| {
        g.set_mode(0xb);
        STEAL_KIND.set(&mut g.ctx(), steal);
        g.lead(1, kind);
    };
    g.building(9, OTHER, 3, 0x0606);
    thief(&mut g, 0, 1);
    assert_eq!(g.click(0x0606), None);
    assert_eq!(g.mode(), 0, "not a thief");
    LOOP_COUNT.set(&mut g.ctx(), 4);
    thief(&mut g, 8, 1);
    assert_eq!(g.click(0x0606), Some([0x22, 3, 9, 1, 0]));
    assert_eq!(g.sprite(), (pointer::STEAL, 1));
    thief(&mut g, 8, 3);
    assert_eq!(g.click(0x0606), None, "a technology is not in a storage");
    assert_eq!(g.sprite(), (pointer::REFUSED, 0));
    g.building(9, OTHER, 7, 0x0606);
    assert_eq!(g.click(0x0606), Some([0x22, 3, 9, 3, 0]));
    thief(&mut g, 8, 1);
    assert_eq!(g.click(0x0606), None);
    g.building(9, OTHER, 4, 0x0606);
    assert_eq!(g.click(0x0606), None, "nothing to take there");
    assert_eq!(g.click(T), None);
}

#[test]
fn shift_takes_a_unit_out_of_the_selection() {
    let mut g = Game::new();
    let u = g.unit(4, HUMAN, 0, T);
    let shift = |g: &mut Game| {
        g.at(T);
        g.button(false, true);
        LOOP_COUNT.set(&mut g.ctx(), 8);
        g.tick_keys(&[vk::SHIFT])
    };
    assert_eq!(shift(&mut g), Some([0x24, 4, 0, 0, 0]));
    assert_eq!(g.sprite(), (pointer::SELECT, 3));
    // Not a unit that cannot be listed.
    u.set_on_map(&mut g.ctx(), 0);
    assert_eq!(shift(&mut g), None);
    u.set_on_map(&mut g.ctx(), 1);
    u.set_state(&mut g.ctx(), 0xe);
    assert_eq!(shift(&mut g), None);
    // Nor anything on empty ground.
    g.at(0x0101);
    assert_eq!(g.tick_keys(&[vk::SHIFT]), None);
}

#[test]
fn the_spell_of_a_building_falls_where_pressed_or_when_time_is_up() {
    let mut g = Game::new();
    let cast = |g: &mut Game, extra: u16, tick: u32, press: bool| {
        g.set_mode(0xd);
        PLACING_KIND.set(&mut g.ctx(), 3);
        POINTER_EXTRA.set(&mut g.ctx(), extra);
        crate::layout::TICK_COUNTER.set(&mut g.ctx(), tick);
        SLOT_ROW_MODE.set(&mut g.ctx(), 2);
        LOOP_COUNT.set(&mut g.ctx(), 17);
        g.at(T);
        g.button(press, false);
        g.tick()
    };
    assert_eq!(cast(&mut g, 8, 1, false), None);
    assert_eq!((g.mode(), POINTER_EXTRA.get(&g.ctx())), (0xd, 8));
    assert_eq!(g.sprite(), (pointer::CAST_FAR, 1));
    assert_eq!(cast(&mut g, 8, 32, false), None);
    assert_eq!(POINTER_EXTRA.get(&g.ctx()), 7, "every 32nd tick counts down");
    assert_eq!(cast(&mut g, 1, 64, false), Some([0x27, T, 0, 0, 0]));
    assert_eq!((g.mode(), PLACING_KIND.get(&g.ctx()), POINTER_EXTRA.get(&g.ctx())), (0, 0xff, 0));
    assert_eq!(SLOT_ROW_MODE.get(&g.ctx()), 1);
    assert_eq!(cast(&mut g, 8, 1, true), Some([0x27, T, 0, 0, 0]));
}

#[test]
fn a_building_that_is_not_explored_is_not_shot_at_from_the_map() {
    // Nothing is asked of a tile past the view's border.
    let mut g = Game::new();
    VIEW_OFFSET_BYTE.set(&mut g.ctx(), 1);
    g.lead(1, 0);
    g.at(0x0001);
    g.button(true, true);
    assert_eq!(g.tick(), None);
    assert_eq!(g.click(T), Some([5, T, 0, 0, 0]));
}
