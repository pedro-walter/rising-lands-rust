use super::barter_world::*;
use super::panel::*;
use crate::layout::TICK_COUNTER;
use crate::layout::ai::AiClanB;
use crate::layout::economy::{FOOD, stock};
use crate::layout::map::{SCROLL_X, SCROLL_Y, VIEW_H, VIEW_LIMIT_0};
use crate::layout::misc::{SLOT_FIRST, SLOT_LAST};
use crate::layout::trade::*;
use crate::layout::units::LIST_OWNER;
use crate::layout::video::{RECT_H, RECT_X, RECT_Y, VIEW_OFFSET_BYTE};
use crate::misc::util::set_slot;
use crate::port::testing::{clear_screen, drawn, sprite_screen};
use crate::port::{Ctx, Mem};

const ALL_LISTS: [u32; 2] = [OFFER_UNITS, WANT_UNITS];

fn fill_lists(c: &mut Ctx, clan: u8) {
    for at in ALL_LISTS {
        c.wr16(at + clan as u32 * UNIT_ROW + 25 * 2, 2);
    }
    for at in [OFFER_STOCK, WANT_STOCK] {
        c.wr16(at + clan as u32 * STOCK_ROW + 4, 2);
    }
}

fn lists(c: &Ctx, clan: u8) -> [u16; 4] {
    [
        c.rd16(OFFER_UNITS + clan as u32 * UNIT_ROW + 25 * 2),
        c.rd16(WANT_UNITS + clan as u32 * UNIT_ROW + 25 * 2),
        c.rd16(OFFER_STOCK + clan as u32 * STOCK_ROW + 4),
        c.rd16(WANT_STOCK + clan as u32 * STOCK_ROW + 4),
    ]
}

#[test]
fn a_humans_barter_starts_empty_with_the_two_pointing_at_each_other() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for clan in [HUMAN, OTHER] {
        fill_lists(c, clan);
        OPEN.set(c, clan as u32, 1);
        SIDE.set(c, clan as u32, 0);
    }
    start(c, HUMAN, OTHER);
    for clan in [HUMAN, OTHER] {
        let k = clan as u32;
        assert_eq!(lists(c, clan), [0; 4]);
        assert_eq!((OPEN.get(c, k), PANEL_STATE.get(c, k), SIDE.get(c, k), FLAG_4E2E7C.get(c, k)), (0, 1, 0, 0));
        assert_eq!(c.rd16(GIVEN_STOCK + k * STOCK_ROW), 1, "the given lists are rebuilt");
    }
    assert_eq!((SELF_ONLY.get(c, 0), PARTNER.get(c, 0)), (1, OTHER));
    assert_eq!((SELF_ONLY.get(c, 1), PARTNER.get(c, 1)), (0, HUMAN));
    assert_eq!(messages(c), [(0x21, 0x25e)]);
}

#[test]
fn a_computers_barter_is_open_on_the_want_side_with_its_items_picked() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // The computer wants 5 food of which the other side holds 3.
    AiClanB::at(AI as u32).set_quad(c, 0, 5);
    stock(OTHER as u32, FOOD).set_amount(c, 3);
    PARTNER.set(c, AI as u32, HUMAN);
    start(c, AI, OTHER);
    for k in [AI as u32, OTHER as u32] {
        assert_eq!((FLAG_4E2E7C.get(c, k), SIDE.get(c, k), OPEN.get(c, k)), (2, 1, 1));
    }
    assert_eq!(c.rd16(WANT_STOCK + AI as u32 * STOCK_ROW + FOOD * 2), 3);
    assert_eq!(messages(c), [(0x21, 0x25d)]);
    assert_eq!((PARTNER.get(c, AI as u32), PARTNER.get(c, OTHER as u32)), (OTHER, AI));
}

fn screen(b: &mut FlatBackend, sprites: std::ops::Range<u32>) -> Ctx<'_> {
    let mut ctx = b.ctx();
    sprite_screen(&mut ctx, sprites);
    VIEW_H.set(&mut ctx, 10);
    TICK_COUNTER.set(&mut ctx, 0x25);
    ctx
}

#[test]
fn the_waiting_barter_shows_a_cycling_bar_at_the_bottom_of_the_view() {
    // Row (10 - 1) * 32 - 15, column 0x2d; the sprites are 0x2f1d + 5 and 0x20 before it.
    const TOP: u32 = 273;
    for state in [1, 2] {
        let mut b = FlatBackend::default();
        let mut c = screen(&mut b, 0x2f02..0x2f03);
        FLAG_4E2E7C.set(&mut c, 1, state);
        draw(&mut c, 1);
        assert_eq!(drawn(&c), [(0x2d, TOP, 0x02)]);
    }
    // The shade goes under the sprite of the same spot: seen when only it is there.
    let mut b = FlatBackend::default();
    let mut c = screen(&mut b, 0x2f22..0x2f23);
    FLAG_4E2E7C.set(&mut c, 1, 1);
    draw(&mut c, 1);
    assert_eq!(drawn(&c), [(0x2d, TOP, 0x80)]);
}

#[test]
fn the_bar_follows_the_view_offset_when_the_view_is_800_wide() {
    for (sprite, value) in [(0x2f02, 0x02), (0x2f22, 0x80)] {
        let mut b = FlatBackend::default();
        let mut c = screen(&mut b, sprite..sprite + 1);
        FLAG_4E2E7C.set(&mut c, 0, 1);
        VIEW_OFFSET_BYTE.set(&mut c, 1);
        VIEW_LIMIT_0.set(&mut c, 0x320);
        draw(&mut c, 0);
        assert_eq!(drawn(&c), [(0x2d + 32, 273 - 32, value)]);
        // A narrow view ignores the offset.
        clear_screen(&mut c);
        VIEW_LIMIT_0.set(&mut c, 0x280);
        draw(&mut c, 0);
        assert_eq!(drawn(&c), [(0x2d, 273, value)]);
    }
}

#[test]
fn states_three_and_four_draw_the_screen_and_the_portrait() {
    let mut b = FlatBackend::default();
    let mut c = screen(&mut b, 0x2af8..0x2af9);
    RECT_X.set(&mut c, 10);
    RECT_Y.set(&mut c, 20);
    PARTNER.set(&mut c, 0, 0xff);
    draw(&mut c, 0);
    assert_eq!(drawn(&c), []);
    FLAG_4E2E7C.set(&mut c, 0, 5);
    draw(&mut c, 0);
    assert_eq!(drawn(&c), []);
    FLAG_4E2E7C.set(&mut c, 0, 3);
    draw(&mut c, 0);
    assert_eq!(drawn(&c).first(), Some(&(10, 20, 0xf8)));
    FLAG_4E2E7C.set(&mut c, 0, 4);
    VIEW_LIMIT_0.set(&mut c, 0);
    draw(&mut c, 0);
    assert_eq!(VIEW_LIMIT_0.get(&c), 0x320);
}

const RX: u16 = 100;
const RY: u16 = 100;

/// Zone `k` of the barter screen: slot 0xc + k, 10 by 10 at (300 + 20 k, 10) in the rectangle.
fn zones(c: &mut Ctx) {
    RECT_X.set(c, RX);
    RECT_Y.set(c, RY);
    RECT_H.set(c, 100);
    for k in 0..10u32 {
        let z = PANEL_ZONES + k * 0x18;
        c.wr16(z, 0xc + k as u16);
        c.wr32(z + 4, 300 + 20 * k);
        c.wr32(z + 8, 10);
        c.wr32(z + 0xc, 10);
        c.wr32(z + 0x10, 10);
    }
}

fn point(c: &mut Ctx, dx: u16, dy: u16) {
    SCROLL_X.set(c, RX + dx);
    SCROLL_Y.set(c, RY + dy);
}

/// Clicks zone `slot` of the screen of clan 0.
fn zone(c: &mut Ctx, slot: u16) {
    point(c, 305 + 20 * (slot - 0xc), 15);
    SLOT_FIRST.set(c, 0xc);
    SLOT_LAST.set(c, 0x15);
    CLICK_FLAG.set(c, 1);
    click(c, HUMAN);
    CLICK_FLAG.set(c, 0);
}

/// A barter the human started with the other human clan.
fn started(b: &mut FlatBackend) -> Ctx<'_> {
    let mut c = b.ctx();
    zones(&mut c);
    SELF_ONLY.set(&mut c, 0, 1);
    PARTNER.set(&mut c, 0, OTHER);
    PARTNER.set(&mut c, 1, HUMAN);
    c
}

#[test]
fn the_zones_switch_the_panels_and_hide_their_arrows() {
    let mut b = barter();
    let mut c = started(&mut b);
    let arrows = [ARROW_OWN_UP, ARROW_OWN_DOWN, ARROW_PARTNER_UP, ARROW_PARTNER_DOWN];
    let enable = |c: &mut Ctx| arrows.iter().for_each(|&a| c.wr8(a, 1));
    for (slot, state) in [(0xc, 1), (0xd, 2)] {
        enable(&mut c);
        zone(&mut c, slot);
        assert_eq!((PANEL_STATE.get(&c, 0), PANEL_STATE.get(&c, 1)), (state, 0));
        assert_eq!(arrows.map(|a| c.rd8(a)), [0, 0, 1, 1]);
    }
    PANEL_STATE.set(&mut c, 0, 0);
    for (slot, state) in [(0x13, 1), (0x14, 2)] {
        enable(&mut c);
        zone(&mut c, slot);
        assert_eq!((PANEL_STATE.get(&c, 0), PANEL_STATE.get(&c, 1)), (0, state));
        assert_eq!(arrows.map(|a| c.rd8(a)), [1, 1, 0, 0]);
    }
    // Every click leaves the zone slots empty.
    let slot = crate::layout::misc::Slot::at(0x15);
    assert_eq!((slot.a(&c), slot.b(&c), slot.c(&c), slot.d(&c)), (0, 0, 0, 0));
}

#[test]
fn without_the_button_a_zone_does_nothing() {
    let mut b = barter();
    let mut c = started(&mut b);
    point(&mut c, 305, 15);
    SLOT_FIRST.set(&mut c, 0xc);
    SLOT_LAST.set(&mut c, 0x15);
    click(&mut c, HUMAN);
    assert_eq!(PANEL_STATE.get(&c, 0), 0);
}

#[test]
fn zone_e_asks_to_leave_the_barter() {
    let mut b = barter();
    let mut c = started(&mut b);
    CLICK_RESET_BYTE.set(&mut c, 1);
    zone(&mut c, 0xe);
    assert_eq!((record(&c, HUMAN)[0], CLICK_RESET_BYTE.get(&c)), (0x18, 0));
}

#[test]
fn the_enabled_arrows_scroll_the_rows_within_their_items() {
    let mut b = barter();
    let mut c = started(&mut b);
    // Five types of clan 0 and four of clan 1 are shown; 0x12 is not.
    for k in [0, 1, 2, 3, 4, 0x12] {
        c.wr8(GIVEN_FLAGS + k, 1);
    }
    for k in [0, 1, 2, 3, 0x12] {
        c.wr8(GIVEN_FLAGS + 26 + k, 1);
    }
    for (up, down, up_zone, down_zone, first, limit) in [
        (ARROW_OWN_UP, ARROW_OWN_DOWN, 0xf, 0x10, FIRST_SHOWN_OWN, 2),
        (ARROW_PARTNER_UP, ARROW_PARTNER_DOWN, 0x11, 0x12, FIRST_SHOWN_PARTNER, 1),
    ] {
        // Disabled: nothing.
        first.set(&mut c, 1);
        zone(&mut c, up_zone);
        zone(&mut c, down_zone);
        assert_eq!((first.get(&c), c.rd8(up + 1), c.rd8(down + 1)), (1, 0, 0));
        c.wr8(up, 1);
        c.wr8(down, 1);
        zone(&mut c, up_zone);
        assert_eq!((first.get(&c), c.rd8(up + 1)), (0, 1));
        zone(&mut c, up_zone);
        assert_eq!(first.get(&c), 0);
        for _ in 0..4 {
            zone(&mut c, down_zone);
        }
        assert_eq!((first.get(&c), c.rd8(down + 1)), (limit, 1));
    }
}

#[test]
fn the_open_zone_opens_and_then_agrees_at_a_good_enough_ratio() {
    let mut b = barter();
    let mut c = started(&mut b);
    zone(&mut c, 0x15);
    assert_eq!((OPEN.get(&c, 0), FLAG_4E2E7C.get(&c, 0)), (1, 0));
    c.wr16(OFFER_UNITS + 2, 3);
    c.wr16(WANT_UNITS + 4, 4);
    c.wr16(OFFER_UNITS + 0xd0 - 2, 5);
    c.wr16(WANT_UNITS + 0xd0 - 2, 6);
    RATIO.set(&mut c, 0, 99);
    zone(&mut c, 0x15);
    assert_eq!((FLAG_4E2E7C.get(&c, 0), c.rd16(WANT_UNITS + 0xd0 + 2)), (0, 0));
    RATIO.set(&mut c, 0, 100);
    zone(&mut c, 0x15);
    assert_eq!((FLAG_4E2E7C.get(&c, 0), FLAG_4E2E7C.get(&c, 1)), (4, 4));
    // The two lists of 0xd0 bytes are copied behind the want lists.
    assert_eq!((c.rd16(WANT_UNITS + 0xd0 + 2), c.rd16(WANT_UNITS + 0x1a0 + 4)), (3, 4));
    assert_eq!((c.rd16(WANT_UNITS + 0x1a0 - 2), c.rd16(WANT_UNITS + 0x270 - 2)), (5, 6));
}

#[test]
fn the_pointer_below_the_middle_takes_the_partners_row() {
    let mut b = barter();
    let mut c = started(&mut b);
    // The own stock bar at 0x31 + 0x3e.., the partner's lower (click_own/partner_stock).
    CLICK_FLAG.set(&mut c, 1);
    let at = |c: &mut Ctx, dy: u16| {
        for i in 0..5 {
            c.wr16(BLOCKS_AT + i * 2, 0);
        }
        point(c, 0x40, dy);
        click(c, HUMAN);
        (SIDE.get(c, 0), record(c, HUMAN))
    };
    PANEL_STATE.set(&mut c, 0, 1);
    PANEL_STATE.set(&mut c, 1, 1);
    assert_eq!(at(&mut c, 50), (0, [0; 5]));
    assert_eq!(at(&mut c, 0x78), (1, [0; 5]), "the partner's row is shut while open is clear");
    // The own bar of unit panels records 0x1b; the partner's 0x1c.
    RECT_H.set(&mut c, 0x100);
    assert_eq!(at(&mut c, 0x78), (0, [0x1b, 0, 0, 0, 0]));
    RECT_H.set(&mut c, 100);
    assert_eq!(at(&mut c, 0xbc), (1, [0x1c, 0, 0, 0, 0]));
    // The stock panels have their own tests of the pointer.
    PANEL_STATE.set(&mut c, 0, 2);
    PANEL_STATE.set(&mut c, 1, 2);
    RECT_H.set(&mut c, 0x100);
    assert_eq!(at(&mut c, 0x78), (0, [0x1b, 0, 0, 0, 0]));
    RECT_H.set(&mut c, 100);
    assert_eq!(at(&mut c, 0xbc), (1, [0x1c, 0, 0, 0, 0]));
    // Open, or nobody there: the partner's row is left alone.
    PARTNER.set(&mut c, 0, 0xff);
    assert_eq!(at(&mut c, 0xbc).1, [0; 5]);
    PARTNER.set(&mut c, 0, OTHER);
    OPEN.set(&mut c, 0, 1);
    assert_eq!(at(&mut c, 0xbc).1, [0; 5]);
}

#[test]
fn the_screen_of_the_clan_that_was_asked_is_the_askers() {
    let mut b = barter();
    let mut c = started(&mut b);
    // Clan 1 is not self-only: it acts on clan 0, its partner.
    PANEL_STATE.set(&mut c, 0, 0);
    point(&mut c, 305, 15);
    SLOT_FIRST.set(&mut c, 0xc);
    SLOT_LAST.set(&mut c, 0x15);
    CLICK_FLAG.set(&mut c, 1);
    click(&mut c, OTHER);
    assert_eq!((PANEL_STATE.get(&c, 0), PANEL_STATE.get(&c, 1)), (1, 0));
}

#[test]
fn a_click_on_the_bar_opens_the_screen_for_both() {
    for (clan, acted) in [(HUMAN, HUMAN), (OTHER, HUMAN)] {
        for state in [1, 2] {
            let mut b = barter();
            let mut c = started(&mut b);
            LIST_OWNER.set(&mut c, clan);
            FLAG_4E2E7C.set(&mut c, acted as u32, state);
            let press = |c: &mut Ctx, button: u8, x: u16| {
                SLOT_FIRST.set(c, 0x1a);
                SLOT_LAST.set(c, 0x1a);
                set_slot(c, 0x1a, 0, 0, 50, 50);
                SCROLL_X.set(c, x);
                SCROLL_Y.set(c, 5);
                CLICK_FLAG.set(c, button);
                click_state(c, clan);
                (FLAG_4E2E7C.get(c, 0), FLAG_4E2E7C.get(c, 1), CLICK_RESET_BYTE.get(c))
            };
            let before = (state, 0, 0);
            assert_eq!(press(&mut c, 0, 5), before);
            assert_eq!(press(&mut c, 1, 51), before);
            let flags = press(&mut c, 1, 5);
            assert_eq!((flags.0, flags.2), (3, 1));
            assert_eq!(FLAG_4E2E7C.get(&c, clan as u32), 3);
        }
    }
}

#[test]
fn state_three_hands_the_click_to_the_screen_and_others_ignore_it() {
    let mut b = barter();
    let mut c = started(&mut b);
    CLICK_FLAG.set(&mut c, 1);
    point(&mut c, 305, 15);
    for (state, panel) in [(0, 0), (4, 0), (3, 1)] {
        FLAG_4E2E7C.set(&mut c, 0, state);
        SLOT_FIRST.set(&mut c, 0xc);
        SLOT_LAST.set(&mut c, 0x15);
        click_state(&mut c, HUMAN);
        assert_eq!((PANEL_STATE.get(&c, 0), FLAG_4E2E7C.get(&c, 0)), (panel, state));
    }
}
