use super::barter_world::*;
use super::flow::*;
use crate::groups::List;
use crate::layout::ai::AiClanB;
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE, stock};
use crate::layout::map::{SCROLL_X, SCROLL_Y};
use crate::layout::trade::*;
use crate::layout::units::KIND_PAIR_FLAGS;
use crate::layout::video::{RECT_X, RECT_Y};
use crate::port::{Ctx, Mem};

fn offer_units(ctx: &Ctx, clan: u8, kind: u32) -> u16 {
    ctx.rd16(OFFER_UNITS + clan as u32 * UNIT_ROW + kind * 2)
}

#[test]
fn offered_units_move_to_the_first_building_with_room() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let first = slot_house(c, AI, 0, 1);
    let second = slot_house(c, AI, 1, 2);
    // Two foreign members are half of the limit of 4: the first building is full.
    for slot in [30, 31] {
        put(c, slot, HUMAN, 4, 0x2020);
        crate::groups::add(c, List::from_address(list(first)), 1, slot);
    }
    let from = slot_house(c, HUMAN, 0, 3);
    member(c, from, 10, 4, 0x1010);
    member(c, from, 11, 7, 0x1011);
    member(c, from, 12, 4, 0x1012);
    // Three of type 4 offered, only two exist: one stays on offer. Type 9 is not there at all.
    c.wr16(OFFER_UNITS + 4 * 2, 3);
    c.wr16(OFFER_UNITS + 9 * 2, 1);
    take_offers(c, AI, HUMAN);
    assert_eq!(entries(c, list(second)), [(1, 10), (1, 12)]);
    assert_eq!(entries(c, list(from)), [(1, 11)]);
    assert_eq!(entries(c, list(first)), [(1, 30), (1, 31)]);
    assert_eq!((offer_units(c, HUMAN, 4), offer_units(c, HUMAN, 9)), (1, 1));
}

#[test]
fn a_member_of_the_owner_does_not_fill_a_building_and_no_building_takes_nothing() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let from = slot_house(c, HUMAN, 0, 3);
    member(c, from, 10, 4, 0x1010);
    c.wr16(OFFER_UNITS + 4 * 2, 1);
    // No slot building at all for the other side.
    take_offers(c, AI, HUMAN);
    assert_eq!((entries(c, list(from)), offer_units(c, HUMAN, 4)), (vec![(1, 10)], 1));
    // Its own members do not count against the limit.
    let to = slot_house(c, AI, 9, 1);
    member(c, to, 40, 5, 0x3030);
    member(c, to, 41, 5, 0x3031);
    member(c, to, 42, 5, 0x3032);
    take_offers(c, AI, HUMAN);
    assert_eq!(entries(c, list(to)).last(), Some(&(1, 10)));
    assert_eq!(offer_units(c, HUMAN, 4), 0);
}

#[test]
fn a_computer_clans_offer_of_units_stays() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let to = slot_house(c, HUMAN, 0, 1);
    let from = slot_house(c, AI, 0, 3);
    member(c, from, 10, 4, 0x1010);
    c.wr16(OFFER_UNITS + 2 * UNIT_ROW + 4 * 2, 1);
    take_offers(c, HUMAN, AI);
    assert_eq!((entries(c, list(to)), offer_units(c, AI, 4)), (vec![], 1));
}

#[test]
fn offered_stock_is_paid_by_a_human_and_added_to_the_other_side() {
    for (b_clan, paid) in [(HUMAN, true), (AI, false)] {
        let mut b = barter();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        for clan in [b_clan, OTHER] {
            for kind in [METAL_SCRAPS, FOOD, STONE] {
                stock(clan as u32, kind).set_amount(c, 100);
                stock(clan as u32, kind).set_theft_floor(c, 40);
            }
        }
        let row = OFFER_STOCK + b_clan as u32 * STOCK_ROW;
        c.wr16(row + FOOD * 2, 15);
        c.wr16(row + STONE * 2, 3);
        take_offers(c, OTHER, b_clan);
        let have = |c: &Ctx, clan: u8, k| (stock(clan as u32, k).amount(c), stock(clan as u32, k).theft_floor(c));
        assert_eq!(have(c, OTHER, FOOD), (115, 55));
        assert_eq!(have(c, OTHER, STONE), (103, 43));
        assert_eq!(have(c, OTHER, METAL_SCRAPS), (100, 40));
        assert_eq!(have(c, b_clan, FOOD), if paid { (85, 25) } else { (100, 40) });
        assert_eq!((c.rd16(row + FOOD * 2), c.rd16(row + STONE * 2)), (0, 0));
    }
}

fn pick(c: &Ctx) -> [u8; 9] {
    [
        PICK_KIND.get(c),
        PICK_INDEX.get(c),
        PICK_SIDE.get(c),
        PICK_FLAG_A.get(c),
        PICK_FLAG_B.get(c),
        PICK_SIDE_B.get(c),
        PICK_KIND_B.get(c),
        PICK_ZERO.get(c),
        PICK_INDEX_B.get(c),
    ]
}

#[test]
fn picking_a_unit_counts_it_on_the_clans_side_up_to_eight() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    PICK_ZERO.set(c, 9);
    PICK_FLAG_B.set(c, 9);
    pick_add(c, OTHER, 1, 3);
    assert_eq!(offer_units(c, OTHER, 3), 1);
    assert_eq!(pick(c), [1, 3, 0, 1, 0, 0, 1, 0, 3]);
    // Seven on offer and then the eighth; a ninth is refused, and records nothing.
    c.wr16(OFFER_UNITS + UNIT_ROW + 5 * 2, 6);
    pick_add(c, OTHER, 1, 3);
    assert_eq!(offer_units(c, OTHER, 3), 2);
    PICK_INDEX.set(c, 0x33);
    pick_add(c, OTHER, 1, 4);
    assert_eq!((offer_units(c, OTHER, 4), PICK_INDEX.get(c)), (0, 0x33));
    // The want side is separate and follows SIDE.
    SIDE.set(c, OTHER as u32, 1);
    pick_add(c, OTHER, 1, 4);
    assert_eq!(c.rd16(WANT_UNITS + UNIT_ROW + 4 * 2), 1);
    assert_eq!(pick(c)[2], 1);
    // Any other mode does nothing.
    PICK_INDEX.set(c, 0x33);
    pick_add(c, OTHER, 0, 6);
    pick_add(c, OTHER, 3, 6);
    assert_eq!((PICK_INDEX.get(c), offer_units(c, OTHER, 6), c.rd16(WANT_UNITS + UNIT_ROW + 6 * 2)), (0x33, 0, 0));
}

#[test]
fn a_human_picks_stock_without_limit() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for _ in 0..3 {
        pick_add(c, HUMAN, 2, 2);
    }
    assert_eq!(c.rd16(OFFER_STOCK + 2 * 2), 3);
    assert_eq!(pick(c), [2, 2, 0, 1, 0, 0, 2, 0, 2]);
    // On the want side it is the partner who has to be human.
    SIDE.set(c, AI as u32, 1);
    PARTNER.set(c, AI as u32, HUMAN);
    pick_add(c, AI, 2, 1);
    assert_eq!(c.rd16(WANT_STOCK + AI as u32 * STOCK_ROW + 2), 1);
}

#[test]
fn a_computer_picks_stock_up_to_a_fifth_of_what_it_holds() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Items 0, 1 and 2 are metal, food and stone.
    for (kind, have) in [(METAL_SCRAPS, 5u16), (FOOD, 14), (STONE, 26)] {
        stock(AI as u32, kind).set_amount(c, have);
    }
    for item in [0u8, 1, 2] {
        for _ in 0..8 {
            pick_add(c, AI, 2, item);
        }
    }
    let row = OFFER_STOCK + AI as u32 * STOCK_ROW;
    assert_eq!([0, 2, 4].map(|at| c.rd16(row + at)), [1, 2, 5]);
    // The pick is recorded even when nothing was added.
    PICK_INDEX.set(c, 9);
    pick_add(c, AI, 2, 0);
    assert_eq!(PICK_INDEX.get(c), 0);
}

#[test]
fn the_given_lists_hold_the_paired_types_outside_the_trade_exclusions() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let clan = OTHER;
    for kind in [2u32, 0xf, 0x10, 0x18, 0x19] {
        c.wr8(KIND_PAIR_FLAGS + clan as u32 * 26 + kind, 1);
    }
    let row = GIVEN_UNITS + clan as u32 * UNIT_ROW;
    let flags = GIVEN_FLAGS + clan as u32 * 26;
    // Old entries are cleared.
    c.wr16(row + 5 * 2, 7);
    c.wr8(flags + 5, 1);
    reset_given(c, clan);
    let given: Vec<_> = (0..26).filter(|k| c.rd16(row + k * 2) != 0).collect();
    let flagged: Vec<_> = (0..26).filter(|k| c.rd8(flags + k) != 0).collect();
    assert_eq!((given, flagged), (vec![2, 0xf], vec![2, 0xf]));
    assert_eq!(c.rd16(row + 4), 1);
    let stocks = GIVEN_STOCK + clan as u32 * STOCK_ROW;
    assert_eq!([0, 2, 4].map(|at| c.rd16(stocks + at)), [1, 1, 1]);
}

#[test]
fn a_self_trading_computer_gives_only_the_stock_it_has_enough_of() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    SELF_ONLY.set(c, AI as u32, 1);
    // The AI wants 10 food, 20 stone and 30 metal scraps.
    for (k, v) in [10, 20, 30].into_iter().enumerate() {
        AiClanB::at(AI as u32).set_quad(c, k as u32, v);
    }
    for (kind, have) in [(METAL_SCRAPS, 30), (FOOD, 9), (STONE, 21)] {
        stock(AI as u32, kind).set_amount(c, have);
    }
    reset_given(c, AI);
    let stocks = GIVEN_STOCK + AI as u32 * STOCK_ROW;
    assert_eq!([0, 2, 4].map(|at| c.rd16(stocks + at)), [1, 0, 1]);
    // A human who trades alone gives all three.
    SELF_ONLY.set(c, HUMAN as u32, 1);
    reset_given(c, HUMAN);
    assert_eq!([0, 2, 4].map(|at| c.rd16(GIVEN_STOCK + at)), [1, 1, 1]);
}

/// The corner of the rectangle the click tests of the item rows are measured from.
const RECT: (u16, u16) = (100, 200);

fn point(c: &mut Ctx, dx: i32, dy: i32) {
    SCROLL_X.set(c, (RECT.0 as i32 + dx) as u16);
    SCROLL_Y.set(c, (RECT.1 as i32 + dy) as u16);
}

fn rect(c: &mut Ctx) {
    RECT_X.set(c, RECT.0);
    RECT_Y.set(c, RECT.1);
    CLICK_FLAG.set(c, 1);
}

fn clicked(c: &mut Ctx, click: fn(&mut Ctx, u8, u8), dx: i32, dy: i32) -> [u16; 5] {
    for i in 0..5 {
        c.wr16(BLOCKS_AT + i * 2, 0);
    }
    point(c, dx, dy);
    click(c, HUMAN, 10);
    record(c, HUMAN)
}

/// Marks types as given by `clan`, with stock to give.
fn gives(c: &mut Ctx, clan: u8, kinds: &[u32]) {
    for &k in kinds {
        c.wr8(GIVEN_FLAGS + clan as u32 * 26 + k, 1);
        c.wr16(GIVEN_UNITS + clan as u32 * UNIT_ROW + k * 2, 1);
    }
}

#[test]
fn a_click_on_an_own_item_box_adds_that_type() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    rect(c);
    // 0x12 is excluded from the rows, so type 2, 5, 7 and 8 are the four given.
    gives(c, HUMAN, &[2, 5, 7, 8, 0x12]);
    // The box j spans from 0x21 to 0x59 past (j * 0x38 + (j + 1) * 6), 0x30 high from y_add.
    let added = |k: u16| [0x1a, 1, k, 0, 0];
    for (j, kind) in [2, 5, 7].into_iter().enumerate() {
        let left = j as i32 * 0x38 + (j as i32 + 1) * 6;
        assert_eq!(clicked(c, click_own, left + 0x22, 11), added(kind));
        assert_eq!(clicked(c, click_own, left + 0x58, 10 + 0x2f), added(kind));
    }
    assert_eq!(clicked(c, click_own, 6 + 0x21, 11), [0; 5]);
    assert_eq!(clicked(c, click_own, 6 + 0x59, 10), [0; 5]);
    assert_eq!(clicked(c, click_own, 6 + 0x30, 10), [0; 5]);
    assert_eq!(clicked(c, click_own, 6 + 0x30, 10 + 0x30), [0; 5]);
    // Only three boxes: the fourth type is out of reach.
    assert_eq!(clicked(c, click_own, 3 * 0x38 + 4 * 6 + 0x30, 20), [0; 5]);
    // Scrolled one down, the first box holds type 5.
    FIRST_SHOWN_OWN.set(c, 1);
    assert_eq!(clicked(c, click_own, 6 + 0x30, 20), added(5));
    assert_eq!(clicked(c, click_own, 2 * 0x38 + 3 * 6 + 0x30, 20), added(8));
    // No button, no click.
    CLICK_FLAG.set(c, 0);
    assert_eq!(clicked(c, click_own, 6 + 0x30, 20), [0; 5]);
}

#[test]
fn a_full_offer_takes_no_new_type() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    rect(c);
    gives(c, HUMAN, &[2]);
    c.wr16(GIVEN_UNITS + 4, 0);
    for k in 0..6 {
        c.wr16(OFFER_UNITS + (10 + k) * 2, 1);
    }
    assert_eq!(clicked(c, click_own, 6 + 0x30, 20), [0; 5]);
    c.wr16(OFFER_UNITS + 20, 0);
    assert_eq!(clicked(c, click_own, 6 + 0x30, 20), [0x1a, 1, 2, 0, 0]);
}

#[test]
fn a_click_on_the_stock_bar_of_each_side_records_its_column() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    rect(c);
    PARTNER.set(c, HUMAN as u32, OTHER);
    // The own bar is rows 0x70 to 0x86, columns from 0x29 in steps of 0x1e.
    assert_eq!(clicked(c, click_own, 0x29, 0x70), [0x1b, 0, 0, 0, 0]);
    assert_eq!(clicked(c, click_own, 0x28 + 0x1e, 0x86), [0x1b, 1, 0, 0, 0]);
    assert_eq!(clicked(c, click_own, 0xdb, 0x78), [0x1b, 5, 0, 0, 0]);
    for (x, y) in [(0x28, 0x78), (0xdc, 0x78), (0x40, 0x6f), (0x40, 0x87)] {
        assert_eq!(clicked(c, click_own, x, y), [0; 5], "{x:#x} {y:#x}");
    }
    // The partner's bar lies lower and counts its columns from 0x31.
    assert_eq!(clicked(c, click_partner, 0x31 + 0x1e * 2, 0xb4), [0x1c, 2, 0, 0, 0]);
    assert_eq!(clicked(c, click_partner, 0x31 + 0x1e * 2 - 1, 0xca), [0x1c, 1, 0, 0, 0]);
    for (x, y) in [(0x28, 0xbc), (0xdc, 0xbc), (0x40, 0xb3), (0x40, 0xcb)] {
        assert_eq!(clicked(c, click_partner, x, y), [0; 5], "{x:#x} {y:#x}");
    }
    CLICK_FLAG.set(c, 0);
    assert_eq!(clicked(c, click_own, 0x40, 0x78), [0; 5]);
    assert_eq!(clicked(c, click_partner, 0x40, 0xbc), [0; 5]);
}

#[test]
fn the_partners_boxes_show_the_partners_types_from_its_own_first() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    rect(c);
    PARTNER.set(c, HUMAN as u32, OTHER);
    gives(c, HUMAN, &[1]);
    gives(c, OTHER, &[3, 4]);
    assert_eq!(clicked(c, click_partner, 6 + 0x30, 20), [0x1a, 1, 3, 0, 0]);
    FIRST_SHOWN_PARTNER.set(c, 1);
    assert_eq!(clicked(c, click_partner, 6 + 0x30, 20), [0x1a, 1, 4, 0, 0]);
}
