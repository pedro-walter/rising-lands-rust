//! Tests of the small building routines: a hit ([`super::damage`]), the pass over all buildings
//! ([`super::pass`]), spawning ([`super::spawn`]), the level rise ([`super::rise`]), sending units
//! out ([`super::eject`]) and the markers and refresh of [`super::status`].

use super::damage::hit;
use super::deposit::deliver;
use super::eject::eject_units;
use super::pass::{frame_effect_args, storage_ended, tick_pass};
use super::rise::rise_step;
use super::spawn::spawn_at_clan_building;
use super::status::{refresh, take_marker_share};
use super::test_world::*;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, BuildingType, CLAN_BUILDING};
use crate::layout::economy::Storage;
use crate::layout::map::{PLANE_PTRS, TILE_CLASS_PTR};
use crate::layout::misc::{BYTE_4DFB9B, BYTE_4DFB50, PERIOD_495C02};
use crate::layout::players::GrudgeEvent;
use crate::layout::sound::BANK_B;
use crate::layout::units::unit;
use crate::layout::video::SHAKE_AMOUNT;
use crate::map::scan::watch_disc;
use crate::objectives::CLAN_COUNT_B;
use crate::port::{Ctx, Mem, Regs};

const ID: u16 = 3;
const AT: u16 = 0x0a0a;

/// The key of the hit sound added to the second bank.
fn add_hit_sound(ctx: &mut Ctx, kind: u8) {
    let n = ctx.rd16(BANK_B + 4) as u32;
    let entries = ctx.rd32(BANK_B + 0xc);
    ctx.wr32(entries + n * 12, (kind as u32) << 16 | 0x100);
    ctx.wr16(BANK_B + 4, n as u16 + 1);
}

/// A building of `owner` with `taken` damage and progress `progress`, of a type with build time
/// 200 (so both compare as they are).
fn target(ctx: &mut Ctx, owner: u8, kind: u8, taken: u16, progress: u16) -> Building {
    let h = house(ctx, ID, owner, kind, 0x0505);
    BuildingType::at(kind as u32).set_build_time(ctx, 200);
    h.set_alternate_progress(ctx, taken);
    h.set_progress(ctx, progress);
    let e = GrudgeEvent::at(8);
    e.set_delta(ctx, -3);
    e.set_threshold(ctx, 1);
    h
}

#[test]
fn damage_past_the_progress_brings_the_building_down() {
    for (kind, shake, frame) in [(1, 0x14, 200), (9, 0, 200), (0xc, 0, 200), (0x14, 0x14, 0x113)] {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = target(ctx, OTHER, kind, 40, 50);
        h.set_field_84(ctx, 200);
        // Up to the progress: nothing happens.
        hit(ctx, ID, 10, AI);
        assert_eq!((h.alternate_progress(ctx), h.state(ctx), h.field_90(ctx)), (50, 4, 0));
        assert_eq!((SHAKE_AMOUNT.get(ctx), attitudes(ctx)), (0, vec![]));
        hit(ctx, ID, 1, AI);
        assert_eq!((h.alternate_progress(ctx), h.state(ctx), h.field_90(ctx)), (51, 3, 1), "kind {kind:#x}");
        assert_eq!((SHAKE_AMOUNT.get(ctx), h.field_84(ctx)), (shake, frame), "kind {kind:#x}");
        assert_eq!(attitudes(ctx), [(AI, OTHER, -3)]);
        assert_eq!(building_sound(ctx, h), None);
    }
}

#[test]
fn the_damage_word_wraps() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = target(ctx, OTHER, 1, 0xffff, 0);
    hit(ctx, ID, 3, AI);
    assert_eq!(h.alternate_progress(ctx), 2);
}

// The original passes 1 as the id of the change sounds: they take the channel of building 1,
// not of the building hit.
#[test]
fn the_player_hears_the_first_hit_and_the_collapse() {
    let mut b = town();
    let ctx = &mut b.ctx();
    add_hit_sound(ctx, 1);
    let first = house(ctx, 1, HUMAN, 1, 0x3030);
    let h = target(ctx, HUMAN, 1, 0, 50);
    let keys = |ctx: &Ctx| [h, first].map(|b| building_sound(ctx, b).map(|s| s.0));
    hit(ctx, ID, 1, AI);
    assert_eq!(keys(ctx), [Some(0x1_0100), Some(0x1_0000)]);
    assert_eq!(ctx.rd8(BYTE_4DFB9B.addr), 1);
    for r in [h, first] {
        crate::sound::release_channel_at_jump(ctx, r.addr + 0x100);
        r.set_sound(ctx, NO_SOUND);
    }
    // The first hit's change sound is not heard again.
    hit(ctx, ID, 1, AI);
    assert_eq!(keys(ctx), [Some(0x1_0100), None]);
    hit(ctx, ID, 100, AI);
    assert_eq!(keys(ctx), [Some(0x1_0100), Some(0x1_0300)]);
}

#[test]
fn another_clans_collapse_is_heard_only_if_watched() {
    for (watched, sound) in [(0, None), (1, Some(0x1_0100))] {
        let mut b = town();
        let ctx = &mut b.ctx();
        let first = house(ctx, 1, HUMAN, 1, 0x3030);
        let h = target(ctx, OTHER, 1, 0, 50);
        h.set_watch(ctx, HUMAN as u32, watched);
        hit(ctx, ID, 100, AI);
        assert_eq!(building_sound(ctx, first).map(|s| s.0), sound);
    }
}

#[test]
fn a_storage_that_ended_launches_an_effect_and_is_cleared() {
    let mut b = town();
    let ctx = &mut b.ctx();
    CLAN_BUILDING.set(ctx, OTHER as u32, ID);
    let h = house(ctx, ID, OTHER, 3, AT);
    h.set_queue(ctx, 1);
    h.set_amount(ctx, 7);
    h.set_field_104(ctx, 2);
    storage_ended(ctx, OTHER, 0x1234);
    assert_eq!((shots(ctx), h.queue(ctx), h.amount(ctx)), (vec![], 1, 7));
    h.set_field_104(ctx, 3);
    storage_ended(ctx, OTHER, 0x1234);
    let shot = Shot { kind: 0x1e, from: AT, to: 0x1234, offset: (0x43, -0x22), hit: (3, ID, 0, 0) };
    assert_eq!(shots(ctx), [shot]);
    assert_eq!((h.queue(ctx), h.field_104(ctx), h.amount(ctx)), (0, 0, 1));
    CLAN_BUILDING.set(ctx, OTHER as u32, 0xffff);
    storage_ended(ctx, OTHER, 0x1234);
    assert_eq!(shots(ctx), []);
}

#[test]
fn the_frame_effects_of_the_turrets_follow_their_tables() {
    let mut b = town();
    let ctx = &mut b.ctx();
    put(ctx, 1, HUMAN, 0x10, AT);
    put(ctx, 2, HUMAN, 1, AT);
    let shot = |ctx: &mut Ctx, frame: u8, kind: u8, target: u16| {
        frame_effect_args(ctx, frame, kind, AT, 0x22, 0x5555_0007, 0x6666_fffe, target, 9);
        shots(ctx)
    };
    let effect = |kind, offset, flag| vec![Shot { kind, from: AT, to: 0x22, offset, hit: (3, 9, 0, flag) }];
    assert_eq!(shot(ctx, 1, 0xb, 1), effect(0x14, (-11, 3), 0));
    assert_eq!(shot(ctx, 32, 0xb, 1), effect(0x14, (-10, 8), 0));
    assert_eq!(shot(ctx, 1, 0xa, 1), effect(0x15, (-9, -15), 1));
    assert_eq!(shot(ctx, 32, 0xa, 2), effect(0x15, (-9, -13), 0));
    // Outside 1 to 32 the offset is what EDI and ESI hold.
    assert_eq!(shot(ctx, 0, 0xb, 1), effect(0x14, (-2, 7), 0));
    assert_eq!(shot(ctx, 33, 0xb, 1), effect(0x14, (-2, 7), 0));
    assert_eq!(shot(ctx, 1, 1, 1), []);
    // The guest entry takes target and source from the stack.
    let regs = Regs { eax: 2, edx: 0xa, ebx: AT as u32, ecx: 0x22, ..Regs::default() };
    ctx.call(0x42_5100, regs, &[1, 9]);
    assert_eq!(shots(ctx), effect(0x15, (-9, -24), 1));
}

#[test]
fn the_pass_counts_the_buildings_and_clears_its_flags() {
    let run = |tick: u32| {
        let mut b = town();
        let ctx = &mut b.ctx();
        for (id, kind) in [(1, 1), (2, 3), (3, 9), (4, 0xc), (5, 0x11)] {
            house(ctx, id, OTHER, kind, 0x0404 + id * 0x400).set_state(ctx, 5);
        }
        house(ctx, 6, NOBODY, 1, 0x3030).set_state(ctx, 5);
        house(ctx, 7, AI, 1, 0x3004).set_state(ctx, 0);
        CLAN_COUNT_B.set(ctx, AI as u32, 5);
        PERIOD_495C02.set(ctx, 4);
        TICK_COUNTER.set(ctx, tick);
        BYTE_4DFB9B.set(ctx, 1);
        BYTE_4DFB50.set(ctx, 1);
        tick_pass(ctx);
        let counts = [0, 1, 2, 3].map(|c| CLAN_COUNT_B.get(ctx, c));
        (counts, BYTE_4DFB9B.get(ctx), BYTE_4DFB50.get(ctx))
    };
    assert_eq!(run(8), ([0, 2, 0, 0], 0, 0));
    assert_eq!(run(9), ([0, 2, 0, 0], 1, 0));
}

#[test]
fn the_pass_wrecks_the_buildings_that_are_coming_down() {
    let mut b = town();
    let ctx = &mut b.ctx();
    PERIOD_495C02.set(ctx, 4);
    let h = house(ctx, ID, OTHER, 0xc, AT);
    h.set_state(ctx, 3);
    h.set_field_84(ctx, 5);
    member(ctx, h, 1, 9, AT);
    tick_pass(ctx);
    assert_eq!(h.field_84(ctx), 0);
}

#[test]
fn the_pass_keeps_the_watches_of_the_other_clans_up_to_date() {
    let mut b = town();
    let ctx = &mut b.ctx();
    PERIOD_495C02.set(ctx, 4);
    let h = house(ctx, ID, OTHER, 1, AT);
    h.set_state(ctx, 5);
    // Clan 0 sees the ring around the building, clan 1 owns it, clans 2 and 3 do not.
    for clan in [2, 3] {
        for t in 0..0x1_0000u32 {
            ctx.wr8(PLANE_PTRS.get(ctx, 4 + clan) + t, 0x10);
        }
    }
    h.set_watch(ctx, 3, 1);
    crate::buildings::area::watch_footprint(ctx, ID, 3, 1);
    tick_pass(ctx);
    assert_eq!([0, 1, 2, 3].map(|c| h.watch(ctx, c)), [1, 0, 0, 0]);
    assert_eq!([HUMAN, OTHER, 3].map(|c| watchers(ctx, c, AT + 0x101)), [1, 0, 0]);
    // Seen already: not watched twice.
    tick_pass(ctx);
    assert_eq!(watchers(ctx, HUMAN, AT + 0x101), 1);
}

#[test]
fn the_pass_clears_the_fog_edges_of_a_building_partly_seen() {
    let mut b = town();
    let ctx = &mut b.ctx();
    PERIOD_495C02.set(ctx, 4);
    house(ctx, ID, OTHER, 1, AT).set_state(ctx, 5);
    let plane = PLANE_PTRS.get(ctx, AI as u32);
    for t in [AT as u32 - 0x101, AT as u32] {
        ctx.wr8(plane + t, 0x10);
    }
    tick_pass(ctx);
    assert_eq!([AT - 0x101, AT].map(|t| ctx.rd8(plane + t as u32) & 0x10), [0, 0]);
}

#[test]
fn a_unit_appears_at_the_first_building_of_the_clan() {
    for (kind, leader) in [(1, false), (0xb, true), (0x11, true), (0x12, false)] {
        let mut b = town();
        let ctx = &mut b.ctx();
        for i in 0..40u32 {
            ctx.wr16(crate::layout::trade::SLOTS + i * 2, 0xffff);
        }
        let h = house(ctx, ID, OTHER, 1, AT);
        ctx.wr16(crate::layout::trade::SLOTS + 0x14 + 4, ID);
        spawn_at_clan_building(ctx, kind, OTHER);
        let (n, value) = {
            let e = entries(ctx, list(h));
            (e.len(), e[0].1)
        };
        assert_eq!(n, 1, "kind {kind:#x}");
        let u = unit(ctx, value as u32);
        assert_eq!((u.kind(ctx), u.state(ctx)), (kind, 0xe));
        // A unit that joins its leader takes the leader's owner.
        assert_eq!(u.owner(ctx), OTHER, "kind {kind:#x}");
        if leader {
            let l = (0..8).map(|i| unit(ctx, i)).find(|l| l.kind(ctx) == 9 && l.owner(ctx) == OTHER).unwrap();
            assert_eq!(l.state(ctx), 0xe);
        }
    }
}

#[test]
fn nothing_appears_for_a_clan_without_buildings() {
    let mut b = town();
    let ctx = &mut b.ctx();
    for i in 0..40u32 {
        ctx.wr16(crate::layout::trade::SLOTS + i * 2, 0xffff);
    }
    spawn_at_clan_building(ctx, 1, OTHER);
    assert_eq!(unit(ctx, 0).state(ctx), 0);
}

/// A building whose level rise is driven by unit 1 of type `kind`.
fn rising(ctx: &mut Ctx, kind: u8) -> Building {
    let h = house(ctx, ID, HUMAN, 1, AT);
    let u = put(ctx, 1, HUMAN, kind, AT);
    ctx.wr8(u.addr + 0x98, 3);
    ctx.wr8(u.addr + 0xa5, 4);
    ctx.wr8(u.addr + 0xa7, 2);
    h.set_target2(ctx, 1);
    h
}

#[test]
fn a_rise_step_waits_for_the_level_then_counts_down() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = rising(ctx, 1);
    h.set_level(ctx, 6);
    rise_step(ctx, ID, 0);
    assert_eq!((h.level_rising(ctx), h.field_7e(ctx)), (1, 0));
    h.set_level(ctx, 7);
    rise_step(ctx, ID, 0);
    assert_eq!(h.field_7e(ctx), 1);
    // Step 1: the counter loses the unit's byte and the unit ticks.
    h.set_field_82(ctx, 0);
    rise_step(ctx, ID, 0);
    assert_eq!((h.field_82(ctx), ctx.rd8(unit(ctx, 1).addr + 0xa9)), (0xfffd, 1));
    // It does nothing off level 7 or without the flag.
    for (level, flag) in [(6, 1), (7, 0)] {
        h.set_level(ctx, level);
        h.set_level_rising(ctx, flag);
        rise_step(ctx, ID, 0);
        assert_eq!((h.field_82(ctx), h.field_7e(ctx)), (0xfffd, 1));
    }
}

#[test]
fn the_rise_counts_further_down_for_the_big_units() {
    for (kind, stops) in [(1, -52i16), (3, -85), (0xb, -85), (0x11, -85), (0x12, -52)] {
        let step = |at: i16| {
            let mut b = town();
            let ctx = &mut b.ctx();
            let h = rising(ctx, kind);
            h.set_level(ctx, 7);
            h.set_level_rising(ctx, 1);
            h.set_field_7e(ctx, 1);
            h.set_field_82(ctx, at as u16);
            rise_step(ctx, ID, 0);
            (h.field_7e(ctx), h.level_rising(ctx))
        };
        assert_eq!(step(stops + 1), (1, 1), "kind {kind:#x}");
        assert_eq!(step(stops), (2, 0), "kind {kind:#x}");
    }
}

#[test]
fn the_last_rise_step_takes_the_unit_in_once_the_level_is_gone() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = rising(ctx, 1);
    h.set_field_7e(ctx, 2);
    for (level, flag) in [(1, 0), (0, 1)] {
        h.set_level(ctx, level);
        h.set_level_rising(ctx, flag);
        rise_step(ctx, ID, 0);
        assert_eq!((h.target2(ctx), entries(ctx, list(h))), (1, vec![]));
    }
    h.set_level(ctx, 0);
    h.set_level_rising(ctx, 0);
    rise_step(ctx, ID, 0);
    assert_eq!((h.target2(ctx), h.field_7e(ctx), entries(ctx, list(h))), (NONE, 0, vec![(1, 1)]));
}

#[test]
fn a_rise_without_a_unit_does_nothing() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, ID, HUMAN, 1, AT);
    h.set_level(ctx, 7);
    rise_step(ctx, ID, 0);
    assert_eq!((h.field_7e(ctx), h.level_rising(ctx)), (0, 0));
}

#[test]
fn a_type_8_sends_every_unit_out() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, ID, HUMAN, 8, AT);
    member(ctx, h, 1, 1, 0x3030);
    member(ctx, h, 2, 2, 0x3030);
    assert_eq!(eject_units(ctx, ID, 0, 0), 2);
    assert_eq!(entries(ctx, list(h)), []);
    for slot in [1, 2] {
        let t = unit(ctx, slot).tile(ctx);
        assert!((t & 0xff).abs_diff(AT & 0xff) <= 4 && (t >> 8).abs_diff(AT >> 8) <= 4, "{t:#x}");
    }
}

#[test]
fn other_types_send_the_first_leader_to_a_tile_beside_them() {
    for kind in [1, 5] {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, ID, HUMAN, kind, AT);
        member(ctx, h, 1, 1, 0x3030);
        member(ctx, h, 2, 9, 0x3030);
        member(ctx, h, 3, 9, 0x3030);
        assert_eq!(eject_units(ctx, ID, 0, 0) & 0xffff, 2);
        assert_eq!(entries(ctx, list(h)), [(1, 1), (1, 3)], "kind {kind}");
        assert_ne!(unit(ctx, 2).tile(ctx), 0x3030);
        assert_eq!(unit(ctx, 2).tile_7e(ctx), h.field_7c(ctx));
        assert_ne!(h.field_7c(ctx), 0);
    }
}

#[test]
fn without_a_leader_nothing_leaves() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, ID, HUMAN, 1, AT);
    member(ctx, h, 1, 1, 0x3030);
    assert_eq!(eject_units(ctx, ID, 0, 0), 0xffff);
    assert_eq!((entries(ctx, list(h)).len(), unit(ctx, 1).tile(ctx)), (1, 0x3030));
}

/// The fog counts of the row through `centre` for the human clan.
fn row(ctx: &Ctx, centre: u16) -> Vec<u8> {
    (0..64).map(|x| watchers(ctx, HUMAN, (centre & 0xff00) | x)).collect()
}

#[test]
fn refreshing_watches_as_far_as_the_type_sees() {
    let radii = [
        (0, 0x14),
        (1, 8),
        (2, 10),
        (3, 8),
        (4, 5),
        (5, 8),
        (8, 8),
        (0xa, 7),
        (0xb, 7),
        (0xd, 8),
        (0x10, 8),
        (0x12, 8),
        (0x13, 4),
        (0x14, 8),
        (0x15, 4),
    ];
    for (kind, radius) in radii {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, ID, HUMAN, kind, 0x2020);
        h.set_link(ctx, 5);
        h.set_field_84(ctx, 1);
        refresh(ctx, ID, 0);
        let centre = crate::buildings::area::occupied_centre(ctx, ID) as u16;
        let got = row(ctx, centre);
        let mut expected = town();
        let ctx2 = &mut expected.ctx();
        watch_disc(ctx2, centre, radius, HUMAN);
        assert_eq!(got, row(ctx2, centre), "kind {kind:#x}");
        assert_eq!((h.field_84(ctx), h.link(ctx)), (200, if kind == 4 { 0 } else { 5 }), "kind {kind:#x}");
    }
}

#[test]
fn walls_gates_and_type_0x11_are_refreshed_without_watching() {
    for kind in [9, 0xc, 0x11] {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, ID, HUMAN, kind, 0x2020);
        refresh(ctx, ID, 0);
        assert_eq!((row(ctx, 0x2020), h.field_84(ctx)), (vec![0; 64], 200), "kind {kind:#x}");
    }
}

#[test]
fn a_type_beyond_the_table_watches_as_far_as_edi_says() {
    let mut b = town();
    let ctx = &mut b.ctx();
    // A type past the table has no solid tiles, which puts its centre 0x80 rows below its tile.
    let h = house(ctx, ID, HUMAN, 0x16, 0xa020);
    let fp = crate::layout::buildings::BuildingFootprint::at(0x16);
    fp.set_width(ctx, 1);
    fp.set_height(ctx, 1);
    refresh(ctx, ID, 3);
    let centre = crate::buildings::area::occupied_centre(ctx, ID) as u16;
    let mut expected = town();
    let ctx2 = &mut expected.ctx();
    watch_disc(ctx2, centre, 3, HUMAN);
    assert_eq!(centre, 0x2020);
    assert_eq!(row(ctx, centre), row(ctx2, centre));
    assert!(row(ctx, centre).iter().any(|&c| c != 0));
    assert_eq!(h.field_84(ctx), 200);
}

#[test]
fn a_refreshed_storage_gets_its_fill_level() {
    let mut b = town();
    let ctx = &mut b.ctx();
    house(ctx, ID, HUMAN, 3, 0x2020);
    stock_up(ctx, HUMAN, 600, 0, 0);
    for kind in 0..3 {
        crate::layout::economy::stock(HUMAN as u32, kind).set_theft_floor(ctx, 0);
    }
    refresh(ctx, ID, 0);
    assert_eq!(Storage::at(HUMAN as u32).fill(ctx), 4);
}

/// The amounts left and the marker count put on `AT` by `take_marker_share`.
fn markers(
    fix: bool,
    storages: u16,
    stock: (u16, u16),
    mode: u8,
    half: u8,
    occupied: Option<u8>,
) -> ((u16, u16), u16, u8) {
    let mut b = town();
    if fix {
        b = fixed(b);
    }
    let ctx = &mut b.ctx();
    house(ctx, ID, HUMAN, 3, 0x2020);
    let t = BuildingType::at(3);
    t.set_field_08(ctx, 10);
    t.set_field_0a(ctx, 12);
    stock_up(ctx, HUMAN, stock.0, stock.1, 0);
    for kind in 0..3 {
        let e = crate::layout::economy::stock(HUMAN as u32, kind);
        e.set_theft_floor(ctx, 0);
    }
    Storage::at(HUMAN as u32).set_count(ctx, storages);
    if let Some(class) = occupied {
        set_class(ctx, AT, class, 1);
    }
    take_marker_share(ctx, HUMAN, ID, AT, mode, half);
    let (food, stone, _) = stocks(ctx, HUMAN);
    let mut total = 0;
    for t in 0..0x1_0000u32 {
        let c = ctx.rd8(TILE_CLASS_PTR.get(ctx) + t);
        if c == 0x43 || c == 0x44 {
            total += class(ctx, t as u16).1 as u16;
        }
    }
    ((food, stone), total, class(ctx, AT).0)
}

#[test]
fn a_fallen_storage_leaves_half_a_store_as_markers() {
    // Two storages: a quarter of the stock, and no other mode takes anything.
    assert_eq!(markers(false, 2, (40, 40), 0, 0, None), ((30, 40), 10, 0x43));
    assert_eq!(markers(false, 2, (40, 40), 2, 0, None), ((40, 40), 0, 0));
    assert_eq!(markers(false, 1, (20, 0), 0, 1, None), ((10, 0), 15, 0x43));
    // Nothing stored: only the half cost.
    assert_eq!(markers(false, 1, (0, 0), 0, 1, None), ((0, 0), 5, 0x43));
    assert_eq!(markers(false, 1, (0, 0), 1, 1, None), ((0, 0), 3, 0x44));
    // Without storages the whole stock goes.
    assert_eq!(markers(false, 0, (12, 0), 0, 0, None), ((0, 0), 12, 0x43));
}

#[test]
fn c33_goods_that_the_tile_does_not_take_go_beside_it() {
    let wood = 0x44;
    // The original loses the food on a tile that holds stone.
    let original = markers(false, 1, (20, 0), 0, 0, Some(wood));
    assert_eq!((original.0, original.1, original.2), ((10, 0), 1, wood));
    let fixed = markers(true, 1, (20, 0), 0, 0, Some(wood));
    assert_eq!((fixed.0, fixed.1, fixed.2), ((10, 0), 11, wood));
}

#[test]
fn a_type_4_counts_up_to_five_deliveries_while_it_has_room() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, ID, HUMAN, 4, AT);
    let word_78 = |ctx: &Ctx| ctx.rd16(h.addr + 0x78);
    ctx.wr16(h.addr + 0x78, 4);
    deliver(ctx, 1, 10, HUMAN, ID);
    assert_eq!(word_78(ctx), 5);
    deliver(ctx, 1, 10, HUMAN, ID);
    assert_eq!((word_78(ctx), h.state(ctx)), (5, 4));
}

#[test]
fn a_full_type_4_is_removed_and_leaves_a_marker_below_it() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, ID, HUMAN, 4, AT);
    for slot in 1..=8 {
        member(ctx, h, slot, 1, AT);
    }
    deliver(ctx, 1, 10, HUMAN, ID);
    // Removed: nobody owns it any more.
    assert_eq!(h.owner(ctx), NOBODY);
    assert_eq!(class(ctx, AT + 0x200), (0x43, 1));
}

#[test]
fn without_storages_a_delivery_becomes_markers_beside_the_building() {
    // (type, resource, where the markers go)
    let cases = [(3, 1, Some(AT + 0x202)), (3, 2, Some(AT + 3)), (2, 1, Some(AT + 0x303)), (1, 1, None)];
    for (kind, resource, at) in cases {
        let mut b = town();
        let ctx = &mut b.ctx();
        house(ctx, ID, HUMAN, kind, AT);
        Storage::at(HUMAN as u32).set_count(ctx, 0);
        deliver(ctx, resource, 7, HUMAN, ID);
        let marked: Vec<u16> = [AT + 0x202, AT + 3, AT + 0x303].into_iter().filter(|&t| class(ctx, t).1 != 0).collect();
        assert_eq!(marked, at.into_iter().collect::<Vec<_>>(), "type {kind}");
        if let Some(t) = at {
            assert_eq!(class(ctx, t), (0x42 + resource, 7), "type {kind}");
        }
    }
}

#[test]
fn a_store_over_its_limit_is_full_under_c43() {
    use crate::buildings::{founding::found, lifecycle::count_in, upkeep::refresh_all};
    use crate::economy::storage::spend;
    use crate::layout::economy::{FOOD, STONE, stock};
    // The ways the fill level is worked out, but for a delivery, which never gives more than 7.
    type Way = fn(&mut Ctx);
    let ways: [(&str, Way); 6] = [
        ("refresh", |c| refresh(c, ID, 0)),
        ("a load", refresh_all),
        ("a theft", |c| spend(c, FOOD as u8, 0, HUMAN)),
        ("a building begun", |c| assert_ne!(found(c, 0x3030, 1, HUMAN), 0xffff)),
        ("a store that arrives", |c| {
            Storage::at(HUMAN as u32).set_count(c, 0);
            count_in(c, ID, HUMAN);
        }),
        ("a store given up", |c| take_marker_share(c, HUMAN, ID, 0x4040, 0, 0)),
    ];
    let level = |fixed: bool, food: u16, way: fn(&mut Ctx)| {
        let mut b = town();
        if fixed {
            b.rules = crate::rules::Profile::Fixed.into();
        }
        let ctx = &mut b.ctx();
        house(ctx, ID, HUMAN, 3, 0x2020);
        // One store.
        stock_up(ctx, HUMAN, food, 0, 0);
        let s = Storage::at(HUMAN as u32);
        s.set_capacity(ctx, 100);
        // A bad level, as an older save has it.
        s.set_fill(ctx, 0xbb);
        let t = BuildingType::at(1);
        t.set_field_08(ctx, 0);
        t.set_field_0a(ctx, 0);
        for kind in [FOOD, STONE] {
            stock(HUMAN as u32, kind).set_theft_floor(ctx, 0);
        }
        way(ctx);
        s.fill(ctx)
    };
    for (name, way) in ways {
        // Giving up takes half of the stock out first (and 9999 would freeze the original, C26).
        let gives_up = name == "a store given up";
        let over: &[(u16, u8)] = if gives_up { &[(230, 8)] } else { &[(115, 8), (9999, 0xbb)] };
        for fixed in [false, true] {
            assert_eq!(level(fixed, 50, way), if gives_up { 1 } else { 3 }, "{name}: half full");
        }
        for &(food, want) in over {
            assert_eq!(level(false, food, way), want, "{name}: {food}, original");
            assert_eq!(level(true, food, way), 7, "{name}: {food}, fixed");
        }
    }
}
