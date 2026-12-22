//! Tests of [`super`]: the screen slots of each layout.

use super::*;
use crate::layout::CAMPAIGN_MISSION;
use crate::layout::map::{MINIMAP_H, MINIMAP_W, MINIMAP_X, MINIMAP_Y};
use crate::layout::messages::{MSG_READ, MSG_WRITE};
use crate::layout::misc::{LIST_COUNT, SLOT_FIRST, SLOT_LAST, Slot};
use crate::layout::players::PAIR_FLAGS;
use crate::layout::video::{RECT_H, RECT_W, RECT_X, RECT_Y};
use crate::port::testing::FlatBackend;

fn slot(c: &Ctx, i: u32) -> [u32; 4] {
    let s = Slot::at(i);
    [s.a(c) as u32, s.b(c) as u32, s.c(c) as u32, s.d(c) as u32]
}

fn range(c: &Ctx) -> (u16, u16) {
    (SLOT_FIRST.get(c), SLOT_LAST.get(c))
}

const FIRST: [[u32; 4]; 3] = [[0x192, 0x1e6, 0x1e0, 0x223], [0x1fa, 0x1d9, 0x243, 0x22b], [0x26c, 0x1d7, 0x2b3, 0x234]];
const LAST: [u32; 4] = [0x42, 0x2d, 0x7e, 0x57];

/// Slots 1 to 8.
fn fixed(c: &Ctx) -> Vec<[u32; 4]> {
    (1..9).map(|i| slot(c, i)).collect()
}

fn want(four: [u32; 4], five: [u32; 4], six: [u32; 4], seven: [u32; 4]) -> Vec<[u32; 4]> {
    [FIRST.as_slice(), &[four, five, six, seven, LAST]].concat()
}

#[test]
fn layout_4_is_the_fixed_one() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    layout_slots(c, 4);
    assert_eq!(
        fixed(c),
        want(
            [0x2d7, 0x1d4, 0x308, 0x221],
            [0x121, 0x15b, 0x14f, 0x178],
            [0x10e, 0xdf, 0x121, 0xf5],
            [0x12b, 0xdf, 0x141, 0xf5]
        )
    );
    assert_eq!(range(c), (1, 8));
}

#[test]
fn the_campaign_layout_has_a_fourth_slot_from_mission_7() {
    for (mission, four) in [(1, [0, 0, 0, 1]), (6, [0, 0, 0, 1]), (7, [0x2d7, 0x1d4, 0x308, 0x221])] {
        let mut b = FlatBackend::default();
        let c = &mut b.ctx();
        CAMPAIGN_MISSION.set(c, mission);
        layout_slots(c, 2);
        assert_eq!(
            fixed(c),
            want(four, [0x122, 0x200, 0x14e, 0x21c], [0x10e, 0xa2, 0x121, 0xb6], [0x12b, 0xa2, 0x141, 0xb6]),
            "mission {mission}"
        );
        assert_eq!(range(c), (1, 8));
    }
}

#[test]
fn layout_3_is_a_column_of_one_slot_per_list_entry() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    VIEW_LIMIT_0.set(c, 0x280);
    LIST_COUNT.set(c, 3);
    layout_slots(c, 3);
    assert_eq!(
        [1, 2, 3, 4].map(|i| slot(c, i)),
        [[0, 0x11e, 0x280, 0x132], [0, 0x137, 0x280, 0x14b], [0, 0x150, 0x280, 0x164], [0; 4]]
    );
    assert_eq!(range(c), (1, 3));
}

#[test]
fn other_layouts_do_nothing() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    for mode in [0, 5, 0xffff] {
        layout_slots(c, mode);
    }
    assert_eq!((fixed(c), range(c)), (vec![[0; 4]; 8], (0, 0)));
}

/// An 800 by 600 view of 25 by 18 tiles, scrolled by one tile.
fn view(c: &mut Ctx) {
    VIEW_LIMIT_0.set(c, 800);
    VIEW_LIMIT_1.set(c, 600);
    VIEW_W.set(c, 25);
    VIEW_H.set(c, 18);
    VIEW_OFFSET_BYTE.set(c, 1);
}

#[test]
fn the_view_layout_frames_the_view_with_nine_slots() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    view(c);
    layout_slots(c, 1);
    assert_eq!(
        (1..10).map(|i| slot(c, i)).collect::<Vec<_>>(),
        [
            [0, 0, 1, 1],
            [2, 0, 797, 1],
            [798, 0, 799, 1],
            [798, 2, 799, 597],
            [798, 598, 799, 599],
            [2, 598, 797, 599],
            [0, 598, 1, 599],
            [0, 2, 2, 597],
            [0, 0, 0, 0]
        ]
    );
    assert_eq!(slot(c, 0xb), [0, 576, 800, 600]);
    assert_eq!(range(c), (1, 0x1f));
    // Nothing to show: the gauge, the trade bar, the message bar and the clan slots are hidden.
    for i in [0xa, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f] {
        assert_eq!(slot(c, i), [0, 0, 1, 1], "slot {i:#x}");
    }
}

#[test]
fn the_gauge_follows_the_mini_map() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    view(c);
    GAUGE_BY_MINIMAP.set(c, 1);
    MINIMAP_X.set(c, 10);
    MINIMAP_Y.set(c, 20);
    MINIMAP_W.set(c, 30);
    MINIMAP_H.set(c, 40);
    layout_slots(c, 1);
    assert_eq!(slot(c, 0xa), [10, 20, 40, 60]);
}

/// Slot 0x1a with the trade flag `flag`, the view width `width` and the scroll byte `scroll`.
fn trade_slot(flag: u8, width: u16, scroll: u8) -> [u32; 4] {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    view(c);
    VIEW_LIMIT_0.set(c, width);
    VIEW_OFFSET_BYTE.set(c, scroll);
    c.wr8(FLAG_4E2E7C.addr, flag);
    RECT_X.set(c, 100);
    RECT_Y.set(c, 110);
    RECT_W.set(c, 7);
    RECT_H.set(c, 9);
    layout_slots(c, 1);
    slot(c, 0x1a)
}

#[test]
fn the_trade_slot_is_a_bar_or_the_window() {
    for flag in [1, 2] {
        assert_eq!(trade_slot(flag, 800, 1), [77, 512, 108, 543]);
        assert_eq!(trade_slot(flag, 800, 0xff), [13, 576, 44, 607], "a signed scroll");
        assert_eq!(trade_slot(flag, 0x280, 1), [45, 544, 76, 575], "no scroll at 640 wide");
    }
    assert_eq!(trade_slot(3, 800, 1), [100, 110, 107, 119]);
    assert_eq!(trade_slot(4, 800, 1), [0, 0, 1, 1]);
}

#[test]
fn a_queued_message_shows_its_bar() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    view(c);
    MSG_WRITE.set(c, 1);
    MSG_READ.set(c, 0);
    layout_slots(c, 1);
    assert_eq!(slot(c, 0x1b), [32, 512, 77, 544]);
}

#[test]
fn each_other_clan_with_a_pair_flag_gets_a_slot() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    view(c);
    LIST_OWNER.set(c, 0);
    // Flags of the list owner with itself and with clans 1 and 3.
    for clan in [0, 1, 3] {
        c.wr32(PAIR_FLAGS + clan * 4, 5);
    }
    layout_slots(c, 1);
    assert_eq!(slot(c, 0x1c), [0, 0, 1, 1], "not the owner's own");
    assert_eq!(slot(c, 0x1d), [676, 512, 695, 543]);
    assert_eq!(slot(c, 0x1e), [0, 0, 1, 1]);
    assert_eq!(slot(c, 0x1f), [716, 512, 735, 543]);
}
