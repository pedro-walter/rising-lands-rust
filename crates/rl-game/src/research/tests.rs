//! Tests of [`super`]: the items of the four areas, what they do, and the clans' way through them.

use super::*;
use crate::ai::saveload_tests::{bytes_at, play, record, scribble};
use crate::groups::List;
use crate::layout::CAMPAIGN_MISSION;
use crate::layout::buildings::{BUILDING_TYPE_ENABLED, Building, ClanList};
use crate::layout::players::{clan_entry, clan_flag};
use crate::layout::research::{AGRICULTURE, CIVIL, MILITARY, RELIGION, item};
use crate::layout::units::{GROUP_TABLE, KIND_PAIR_FLAGS};
use crate::port::testing::FlatBackend;
use crate::savefile::file_tests::{Disk, put_str};
use crate::units::test_world::{HUMAN, OTHER, messages, world};

/// The unit groups of the clans: a table of pointers, then 27 lists for each clan.
const GROUPS: u32 = 0x6b_0000;

/// No item exists yet ([`define`]), the mission is 10, and every clan has one building of each type.
fn lab() -> FlatBackend {
    let mut b = world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    GROUP_TABLE.set(c, GROUPS);
    for clan in 0..4 {
        c.wr32(GROUPS + clan * 4, GROUPS + 0x100 + clan * 0xb00);
        for kind in 0..22 {
            let b = Building::at(clan * 22 + kind);
            b.set_owner(c, clan as u8);
            b.set_kind(c, kind as u8);
            b.set_state(c, 4);
        }
    }
    for area in 0..4 {
        for i in 0..ITEMS_PER_AREA {
            item(area, i).set_effect(c, 0xff);
        }
    }
    CAMPAIGN_MISSION.set(c, 10);
    b
}

/// Item `i` of `area`, known from mission 1 on, that costs 10 and has this effect and these parameters.
fn define(ctx: &mut Ctx, area: u32, i: u32, effect: u8, params: [u8; 3]) -> ResearchItem {
    let it = item(area, i);
    it.set_cost(ctx, 10);
    it.set_appears(ctx, 1);
    it.set_mission(ctx, 1);
    it.set_effect(ctx, effect);
    for (k, v) in (0..).zip(params) {
        it.set_params(ctx, k, v);
    }
    it
}

/// An item that gives unit type `kind` (effect 0, 1).
fn unit_item(ctx: &mut Ctx, area: u32, i: u32, kind: u8) -> ResearchItem {
    define(ctx, area, i, 0, [1, kind, 0])
}

/// The unit types the clan can train.
fn unit_types(ctx: &Ctx, clan: u32) -> Vec<u32> {
    (0..26).filter(|k| ctx.rd8(KIND_PAIR_FLAGS + clan * 26 + k) != 0).collect()
}

/// The building types the clan can build.
fn building_types(ctx: &Ctx, clan: u32) -> Vec<u32> {
    (0..22).filter(|k| BUILDING_TYPE_ENABLED.get(ctx, clan * 22 + k) != 0).collect()
}

fn entries(ctx: &Ctx, list: List) -> Vec<(u8, u16)> {
    (0..list.len(ctx) as u32).map(|i| (list.kinds(ctx, i), list.values(ctx, i))).collect()
}

/// What the clan's buildings of this type offer, as (kind, value).
fn offers(ctx: &Ctx, clan: u32, kind: u32) -> Vec<(u8, u16)> {
    entries(ctx, List::Clan(ClanList::of(clan as u8, kind as u8)))
}

/// The building types that the clan's builders offer.
fn builders(ctx: &Ctx, clan: u32) -> Vec<u16> {
    entries(ctx, List::from_address(GROUPS + 0x100 + clan * 0xb00 + 7 * 0x68)).into_iter().map(|e| e.1).collect()
}

fn levels(ctx: &Ctx, clan: u32) -> [u8; 4] {
    [0, 1, 2, 3].map(|a| ResearchState::at(clan).level(ctx, a))
}

#[test]
fn the_state_of_a_clan_is_read_and_set_by_number() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let st = ResearchState::at(2);
    set_area(c, 2, 3);
    st.set_level(c, 1, 7);
    st.set_progress(c, 1.5);
    assert_eq!((area(c, 2), st.area(c), area(c, 1)), (3, 3, 0));
    assert_eq!(progress(c, 2), (0x20, 1.5));
    assert_eq!([0, 1, 4].map(|off| record_byte(c, 2, off)), [0, 7, 3]);
    DISCOVERIES_THIS_MISSION.set(c, 2, 9);
    assert_eq!([1, 2].map(|i| discoveries(c, i)), [0, 9]);
    LAB_WORKERS.set(c, 1, 5);
    LAB_WORKERS.set(c, 2, 0xfffe);
    add_lab_workers(c, 2, 3);
    add_lab_workers(c, 1, 0xffff);
    assert_eq!([0, 1, 2, 3].map(|i| LAB_WORKERS.get(c, i)), [0, 4, 1, 0]);
    item(CIVIL, 4).set_cost(c, 0x1_2345);
    assert_eq!((item_word(c, 4, 2), item_word(c, 64, 0), item_word(c, 4, 1)), (0x1_2345, 0x1_2345, 0));
}

/// The live states of the clans and the second copy behind them.
fn both(ctx: &Ctx) -> (Vec<u8>, Vec<u8>) {
    let live = ResearchState::BASE;
    (bytes_at(ctx, live, 0x40), bytes_at(ctx, live + 0x40, 0x40))
}

#[test]
fn the_states_are_copied_as_they_are() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    scribble(&mut ctx, ResearchState::BASE, 0x90);
    let (live, _) = both(&ctx);
    let after = bytes_at(&ctx, ResearchState::BASE + 0x80, 0x10);
    copy_states(&mut ctx);
    assert_eq!(both(&ctx), (live.clone(), live));
    assert_eq!(bytes_at(&ctx, ResearchState::BASE + 0x80, 0x10), after);
}

/// Names the four sections and the keys as the loader looks for them.
fn ini_names(ctx: &mut Ctx) {
    put_str(ctx, INI_FILE, "RISING.INI");
    for ((section, keys, _), name) in INI_AREAS.into_iter().zip(["AGRI", "MILI", "CIVIL", "RELI"]) {
        put_str(ctx, section, name);
        // (the first has room for four letters only)
        let names = ["COUT", "MISSION", "EFFET", "PARAM1", "PARAM2", "PARAM3", "APPARITION"];
        for (at, key) in keys.into_iter().zip(names) {
            put_str(ctx, at, key);
        }
    }
}

/// An item as (cost, appears, mission, effect, parameters).
fn values(ctx: &Ctx, area: u32, i: u32) -> (u32, u8, u8, u8, [u8; 3]) {
    let it = item(area, i);
    (it.cost(ctx), it.appears(ctx), it.mission(ctx), it.effect(ctx), [0, 1, 2].map(|k| it.params(ctx, k)))
}

#[test]
fn the_items_come_from_numbered_sections_of_the_ini() {
    let mut d = Disk::new("items", FlatBackend::default());
    let ini = "[AGRI0]\r\nCOUT=100000\r\nMISSION=2\r\nEFFET=1\r\nPARAM1=3\r\nPARAM2=4\r\nPARAM3=5\r\nAPPARITION=6\r\n\
               [MILI29]\r\nCOUT=7\r\n[CIVIL12]\r\nMISSION=258\r\n[RELI1]\r\nEFFET=0\r\n";
    d.put("RISING.INI", ini.as_bytes());
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    ini_names(c);
    load_ini(c);
    assert_eq!(values(c, AGRICULTURE, 0), (100000, 6, 2, 1, [3, 4, 5]));
    assert_eq!(values(c, MILITARY, 29), (7, 100, 100, 0xff, [1, 0, 0]));
    assert_eq!(values(c, CIVIL, 12), (65000, 100, 2, 0xff, [1, 0, 0]), "a byte is kept of all but the cost");
    assert_eq!(values(c, RELIGION, 1), (65000, 100, 100, 0, [2, 0, 0]));
    // The last item of an area is not the first of the next.
    assert_eq!(values(c, AGRICULTURE, 29), values(c, MILITARY, 0));
}

#[test]
fn the_research_is_saved_clan_by_clan() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    scribble(c, ResearchState::BASE, 0x80);
    scribble(c, DISCOVERIES_THIS_MISSION.addr, 4);
    scribble(c, clan_entry(0, 0).addr, 4 * 26 * 0x12);
    scribble(c, clan_flag(0, 0).addr, 4 * 22 * 2);
    let (live, copy) = both(c);
    let found = bytes_at(c, DISCOVERIES_THIS_MISSION.addr, 4);
    let tables = record(c, clan_tables::save);
    let mut want = vec![];
    for clan in live.chunks(0x10) {
        // Not the three bytes behind the area; the discoveries of all four come with each clan.
        want.extend([&clan[..5], &clan[8..], &found].concat());
    }
    let before_copy = want.len();
    want.extend(&copy);
    want.extend(&tables);
    let file = record(c, save_state);
    assert_eq!(file, want);

    // Files before version 4 have no second copy; the number is signed.
    let old = [&want[..before_copy], &tables].concat();
    for (version, file) in [(4, &file), (6, &file), (3, &old), (u32::MAX, &old)] {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        play(c, file, |c| load_state(c, version));
        let mut live = live.clone();
        live.chunks_mut(0x10).for_each(|clan| clan[5..8].fill(0));
        let copy = if file == &old { live.clone() } else { copy.clone() };
        assert_eq!(both(c), (live, copy), "version {version}");
        assert_eq!(bytes_at(c, DISCOVERIES_THIS_MISSION.addr, 4), found);
        assert_eq!(record(c, clan_tables::save), tables);
    }
}

#[test]
fn a_new_game_clears_the_copy_only() {
    // Without an INI the items get its defaults, if they are loaded.
    for (reset, cost) in [(reset_copy as fn(&mut Ctx), 1), (reset_saved, 65000)] {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        scribble(c, ResearchState::BASE, 0x80);
        let (live, copy) = both(c);
        for clan in 0..4 {
            DISCOVERIES_THIS_MISSION.set(c, clan, 1);
            clan_entry(clan, 25).set_w8(c, 7);
        }
        item(RELIGION, 29).set_cost(c, 1);
        reset(c);
        let mut want = vec![0; 0x40];
        for at in [5, 6, 7].into_iter().flat_map(|o| (0..4).map(move |clan| clan * 0x10 + o)) {
            // Padding, which nothing reads.
            want[at] = copy[at];
        }
        assert_eq!(both(c), (live, want));
        assert_eq!([0, 1, 2, 3].map(|i| (discoveries(c, i as u8), clan_entry(i, 25).w8(c))), [(0, 0); 4]);
        assert_eq!(item(RELIGION, 29).cost(c), cost);
    }
}

#[test]
fn an_item_can_give_a_unit_type() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Not one of the engines' types: nothing to build comes with it.
    unit_item(c, MILITARY, 3, 2);
    apply_item(c, OTHER, 3, 1, 0);
    assert_eq!((unit_types(c, 1), unit_types(c, 0)), (vec![2], vec![]));
    assert_eq!(offers(c, 1, 1), [(6, 2)], "the buildings offer it");
    assert_eq!((building_types(c, 1), builders(c, 1)), (vec![], vec![]));
    for kind in [0xb, 0xd, 0xf] {
        let mut b = lab();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        unit_item(c, MILITARY, 3, kind);
        apply_item(c, OTHER, 3, 1, 0);
        assert_eq!((unit_types(c, 1), offers(c, 1, 5)), (vec![kind as u32], vec![(6, kind as u16)]));
        assert_eq!((building_types(c, 1), builders(c, 1)), (vec![5], vec![5]), "with the building for it");
        assert_eq!((building_types(c, 0), builders(c, 0)), (vec![], vec![]));
    }
}

#[test]
fn an_item_can_give_a_building_type_and_its_units() {
    // The building type, the unit types that come with it, and what is then on offer where.
    type Offer = (u32, (u8, u16));
    let all: [(u8, &[u32], Option<Offer>); 5] = [
        (8, &[], None),
        (0xd, &[3], Some((0xd, (6, 3)))),
        (0x10, &[0xa], Some((0x10, (6, 0xa)))),
        (0x12, &[0x10, 0x11], Some((0x12, (6, 0x10)))),
        // No unit type and not on the builders' list, but the buildings are gone over.
        (0x14, &[], Some((0xf, (3, 0x14)))),
    ];
    for (kind, units, offer) in all {
        let mut b = lab();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        define(c, CIVIL, 0, 0, [3, kind, 0]);
        apply_item(c, OTHER, 0, 2, 0);
        assert_eq!((building_types(c, 1), unit_types(c, 1)), (vec![kind as u32], units.to_vec()));
        assert_eq!(builders(c, 1), if kind == 0x14 { vec![] } else { vec![kind as u16] });
        if let Some((at, entry)) = offer {
            assert_eq!(offers(c, 1, at), [entry], "type {kind:#x}");
        } else {
            assert_eq!(offers(c, 1, 0x14), [], "the buildings are not gone over");
        }
    }
}

#[test]
fn an_item_can_give_a_spell() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    define(c, RELIGION, 0, 0, [4, 3, 0]);
    apply_item(c, OTHER, 0, 3, 0);
    assert_eq!([2, 3].map(|cell| misc::grid_b_reg(c, 1, cell) & 0xff), [0, 1]);
    assert_eq!((offers(c, 1, 6), offers(c, 0, 6)), (vec![(4, 3)], vec![]));
}

#[test]
fn an_item_can_improve_units_and_buildings() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Fields of the unit types, up to number 12: 10 is the byte at +0x11, 12 the one at +0x10, less 10.
    define(c, MILITARY, 0, 1, [10, 5, 77]);
    define(c, MILITARY, 1, 1, [12, 5, 30]);
    define(c, MILITARY, 2, 1, [13, 5, 77]);
    define(c, MILITARY, 3, 2, [1, 6, 33]);
    define(c, MILITARY, 4, 2, [6, 7, 44]);
    define(c, MILITARY, 5, 2, [2, 8, 55]);
    let entries = |c: &Ctx| bytes_at(c, clan_entry(0, 0).addr, 4 * 26 * 0x12);
    let flags = |c: &Ctx| bytes_at(c, clan_flag(0, 0).addr, 4 * 22 * 2);
    for i in 0..5 {
        apply_item(c, OTHER, i, 1, 0);
    }
    let e = clan_entry(1, 5);
    assert_eq!((e.b11(c), e.b10(c), clan_entry(1, 6).bb(c), clan_flag(1, 7).a(c)), (77, 20, 33, 44));
    let set = |v: Vec<u8>| v.iter().filter(|&&b| b != 0).count();
    assert_eq!((set(entries(c)), set(flags(c))), (3, 1), "and nothing else, of any clan");
    apply_item(c, OTHER, 5, 1, 0);
    assert_eq!((set(entries(c)), set(flags(c))), (3, 1));
}

#[test]
fn an_item_without_a_known_effect_does_nothing() {
    for (effect, param1) in [(0, 0), (0, 2), (0, 5), (3, 1), (0xfe, 1), (0xff, 1)] {
        let mut b = lab();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        define(c, CIVIL, 0, effect, [param1, 2, 7]);
        apply_item(c, OTHER, 0, 2, 0);
        assert_eq!((unit_types(c, 1), building_types(c, 1)), (vec![], vec![]), "effect {effect}, {param1}");
        assert_eq!(misc::grid_b_reg(c, 1, 2) & 0xff, 0);
        assert!(bytes_at(c, clan_entry(0, 0).addr, 4 * 26 * 0x12).iter().all(|&b| b == 0));
        assert_eq!(messages(c), []);
    }
}

#[test]
fn the_player_hears_of_items_that_do_nothing_or_always_appear() {
    // The clan, whether to announce, the effect, the mission it appears in, and the message.
    let all = [
        (HUMAN, 1, 0xff, 1, Some(207)),
        (HUMAN, 1, 0, 100, Some(207)),
        (HUMAN, 1, 0, 1, None),
        (HUMAN, 0, 0xff, 1, None),
        (HUMAN, 2, 0xff, 1, None),
        (OTHER, 1, 0xff, 100, None),
    ];
    for (clan, announce, effect, appears, value) in all {
        let mut b = lab();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        define(c, CIVIL, 7, effect, [2, 0, 0]).set_appears(c, appears);
        apply_item(c, clan, 7, 2, announce);
        let want: Vec<_> = value.into_iter().map(|v| (0xa, v)).collect();
        assert_eq!(messages(c), want, "{clan} {announce} {effect} {appears}");
    }
}

/// The clan's workers, progress, discoveries, area and levels after a step of the labs.
fn step(ctx: &mut Ctx, clan: u32) -> (u16, f64, u8, u8, [u8; 4]) {
    lab_tick(ctx);
    let st = ResearchState::at(clan);
    let found = DISCOVERIES_THIS_MISSION.get(ctx, clan);
    (LAB_WORKERS.get(ctx, clan), st.progress(ctx), found, st.area(ctx), levels(ctx, clan))
}

#[test]
fn the_shown_percentage_is_the_research_pages_and_none_with_nothing_researched() {
    for area in 0..4u32 {
        let mut b = lab();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let st = ResearchState::at(HUMAN as u32);
        st.set_area(c, area as u8);
        let level = c.rd8(st.addr + area);
        let rec = item(area, level as u32);
        rec.set_effect(c, 1);
        rec.set_mission(c, 3);
        rec.set_cost(c, 200);
        for (progress, percent) in [(0.0, 0), (1.9, 0), (27.0, 13), (199.99, 99), (200.0, 100)] {
            st.set_progress(c, progress);
            assert_eq!(shown_percent(c, HUMAN), Some(percent), "area {area}, {progress}");
        }
        // Two discoveries were made, the item is of a later mission, costs nothing or is not defined.
        DISCOVERIES_THIS_MISSION.set(c, HUMAN as u32, 2);
        assert_eq!(shown_percent(c, HUMAN), None);
        DISCOVERIES_THIS_MISSION.set(c, HUMAN as u32, 1);
        rec.set_mission(c, 11);
        assert_eq!(shown_percent(c, HUMAN), None);
        rec.set_mission(c, 10);
        rec.set_cost(c, 0x1_0000);
        assert_eq!(shown_percent(c, HUMAN), None);
        rec.set_cost(c, 200);
        rec.set_effect(c, 0xff);
        assert_eq!(shown_percent(c, HUMAN), None);
    }
}

#[test]
fn more_workers_bring_less_and_less() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    unit_item(c, CIVIL, 0, 2);
    set_area(c, 1, 2);
    let mut total = 0.0;
    for (workers, add) in [(0, 0.0), (1, 1.0), (2, 1.5), (4, 1.75), (1000, 1.999)] {
        LAB_WORKERS.set(c, 1, workers);
        total += add;
        // The workers are counted anew for the next step.
        assert_eq!(step(c, 1), (0, total, 0, 2, [0; 4]), "{workers} workers");
    }
}

#[test]
fn a_clan_that_has_worked_enough_knows_the_item() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    unit_item(c, CIVIL, 0, 7);
    unit_item(c, CIVIL, 1, 2).set_cost(c, 2);
    set_area(c, 1, 2);
    ResearchState::at(1).set_progress(c, 8.0);
    LAB_WORKERS.set(c, 1, 1);
    assert_eq!(step(c, 1), (0, 9.0, 0, 2, [0; 4]), "one short");
    assert_eq!(unit_types(c, 1), []);
    LAB_WORKERS.set(c, 1, 1);
    assert_eq!(step(c, 1), (0, 0.0, 1, 2, [0, 0, 1, 0]), "exactly the cost is enough");
    assert_eq!(unit_types(c, 1), [7]);
    ResearchState::at(1).set_progress(c, 2.5);
    assert_eq!(step(c, 1), (0, 0.0, 2, 2, [0, 0, 2, 0]));
    assert_eq!(unit_types(c, 1), [2, 7]);
    // Two in a mission are all there is, even with more to find.
    unit_item(c, CIVIL, 2, 5);
    LAB_WORKERS.set(c, 1, 3);
    assert_eq!(step(c, 1), (3, 0.0, 2, 2, [0, 0, 2, 0]));
    // The other clans went on by themselves, with nothing in agriculture to find.
    assert_eq!([0, 2, 3].map(|i| levels(c, i)), [[0; 4]; 3]);
}

#[test]
fn the_player_is_told_what_the_lab_found() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let it = unit_item(c, MILITARY, 0, 2);
    it.set_appears(c, 100);
    it.set_cost(c, 0);
    set_area(c, HUMAN, 1);
    lab_tick(c);
    assert_eq!((messages(c), unit_types(c, 0)), (vec![(0xa, 100)], vec![2]));
}

#[test]
fn a_skirmish_does_not_end_the_research_after_two_discoveries() {
    for (mission, workers) in [(10, 5), (crate::skirmish::MISSION, 0)] {
        let mut b = lab();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        crate::skirmish::pretend(c, mission);
        unit_item(c, CIVIL, 0, 2);
        set_area(c, 1, CIVIL as u8);
        LAB_WORKERS.set(c, 1, 5);
        DISCOVERIES_THIS_MISSION.set(c, 1, 2);
        assert_eq!(step(c, 1).0, workers, "mission {mission}");
        assert_eq!(shown_percent(c, 1).is_some(), workers == 0);
    }
}

#[test]
fn a_finished_area_leads_to_the_next() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    unit_item(c, CIVIL, 0, 2);
    set_area(c, 1, 3);
    ResearchState::at(1).set_progress(c, 4.0);
    LAB_WORKERS.set(c, 1, 5);
    // Religion, agriculture, military, then civil, where there is something to find. The workers and
    // what was done so far are kept.
    for area in [0, 1, 2] {
        assert_eq!(step(c, 1), (5, 4.0, 0, area, [0; 4]));
    }
    assert_eq!(step(c, 1), (0, 4.0 + 2.0 - 1.0 / 5.0, 0, 2, [0; 4]));
}

#[test]
fn c22_a_computer_clan_goes_on_to_religion_from_mission_7_on() {
    // (the fix, the clan, the mission) and the area after a finished civil one.
    let cases = [(true, 1, 6, 0), (true, 1, 7, RELIGION), (true, HUMAN as u32, 6, RELIGION), (false, 1, 6, RELIGION)];
    for (fixed, clan, mission, next) in cases {
        let mut b = lab();
        if fixed {
            b = crate::ai::test_world::fixed(b);
        }
        let mut ctx = b.ctx();
        let c = &mut ctx;
        CAMPAIGN_MISSION.set(c, mission);
        crate::players::init_record(c, 0, 1);
        crate::players::init_record(c, 1, CONTROLLER_AI);
        set_area(c, clan as u8, CIVIL as u8);
        assert_eq!(step(c, clan).3 as u32, next, "{fixed} {clan} {mission}");
        // The other steps are as ever.
        set_area(c, clan as u8, AGRICULTURE as u8);
        assert_eq!(step(c, clan).3 as u32, MILITARY);
    }
}

#[test]
fn an_item_of_a_later_mission_is_skipped_unless_it_always_appears() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    unit_item(c, CIVIL, 0, 2).set_mission(c, 11);
    let always = unit_item(c, CIVIL, 1, 2);
    always.set_mission(c, 11);
    always.set_appears(c, 100);
    set_area(c, 1, 2);
    ResearchState::at(1).set_progress(c, 4.0);
    LAB_WORKERS.set(c, 1, 5);
    assert_eq!(step(c, 1), (5, 0.0, 0, 2, [0, 0, 1, 0]));
    assert_eq!(unit_types(c, 1), [], "skipped, not found");
    // The next one is waited for.
    ResearchState::at(1).set_progress(c, 4.0);
    assert_eq!(step(c, 1), (5, 4.0, 0, 2, [0, 0, 1, 0]));
    CAMPAIGN_MISSION.set(c, 11);
    assert_eq!(step(c, 1), (0, 4.0 + 2.0 - 1.0 / 5.0, 0, 2, [0, 0, 1, 0]), "it is its own mission now");
}

#[test]
fn finishing_an_item_takes_no_time() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    unit_item(c, MILITARY, 0, 5).set_mission(c, 99);
    unit_item(c, MILITARY, 1, 2).set_appears(c, 100);
    for clan in [HUMAN, OTHER] {
        set_area(c, clan, 1);
        LAB_WORKERS.set(c, clan as u32, 3);
        ResearchState::at(clan as u32).set_level(c, 1, 1);
        ResearchState::at(clan as u32).set_progress(c, 3.0);
    }
    finish_item(c, HUMAN);
    let st = ResearchState::at(0);
    assert_eq!((levels(c, 0), st.progress(c), LAB_WORKERS.get(c, 0)), ([0, 2, 0, 0], 0.0, 0));
    assert_eq!((unit_types(c, 0), messages(c)), (vec![2], vec![(0xa, 101)]));
    assert_eq!(discoveries(c, HUMAN), 0, "it does not count as one of the mission's");
    assert_eq!((levels(c, 1), LAB_WORKERS.get(c, 1)), ([0, 1, 0, 0], 3));
}

#[test]
fn a_mission_starts_with_what_was_known_and_what_it_brings() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Known already, whatever the mission; a gap; one that is not below the level.
    unit_item(c, AGRICULTURE, 0, 0).set_mission(c, 99);
    unit_item(c, AGRICULTURE, 2, 1).set_mission(c, 99);
    unit_item(c, AGRICULTURE, 3, 4).set_mission(c, 99);
    // Missions 1 and 10 bring these; the second only appears later, the fourth is of mission 11.
    unit_item(c, MILITARY, 0, 5);
    unit_item(c, MILITARY, 1, 6).set_appears(c, 11);
    let third = unit_item(c, MILITARY, 2, 7);
    third.set_mission(c, 10);
    third.set_appears(c, 10);
    unit_item(c, MILITARY, 3, 8).set_mission(c, 11);
    unit_item(c, MILITARY, 4, 9);
    // The saved states: clan 1 knows three of agriculture, clan 2 the first two of military.
    ResearchState::at(4 + 1).set_level(c, 0, 3);
    ResearchState::at(4 + 1).set_area(c, 3);
    ResearchState::at(4 + 1).set_progress(c, 2.5);
    ResearchState::at(4 + 2).set_level(c, 1, 2);
    // What the last mission left is gone.
    ResearchState::at(1).set_level(c, 2, 9);
    DISCOVERIES_THIS_MISSION.set(c, 3, 2);
    clan_entry(1, 3).set_w0(c, 7);
    misc::grid_b_set(c, 1, 2);
    BUILDING_TYPE_ENABLED.set(c, 22 + 9, 1);
    units::ops::set_pair_flag(c, 1, 0x19);
    restore_and_apply(c);
    assert_eq!([0, 1, 2, 3].map(|i| levels(c, i)), [[0, 3, 0, 0], [3, 3, 0, 0], [0, 3, 0, 0], [0, 3, 0, 0]]);
    assert_eq!((area(c, 1), progress(c, 1).1), (3, 2.5));
    assert_eq!(unit_types(c, 0), [5, 7]);
    assert_eq!(unit_types(c, 1), [0, 1, 5, 7]);
    // Below the level everything counts, also what has not appeared yet.
    assert_eq!(unit_types(c, 2), [5, 6, 7]);
    assert_eq!([0, 1, 2, 3].map(|i| discoveries(c, i)), [0; 4]);
    assert_eq!((clan_entry(1, 3).w0(c), misc::grid_b_reg(c, 1, 2) & 0xff, building_types(c, 1)), (0, 0, vec![]));
}

#[test]
fn only_what_a_mission_brings_is_announced() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    CAMPAIGN_MISSION.set(c, 100);
    for i in 0..3 {
        unit_item(c, MILITARY, i, 2).set_appears(c, 100);
    }
    ResearchState::at(4).set_level(c, 1, 1);
    restore_and_apply(c);
    assert_eq!(messages(c), [(0xa, 101), (0xa, 102)]);
}

#[test]
fn everything_can_be_known_at_once() {
    let mut b = lab();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    unit_item(c, AGRICULTURE, 0, 0).set_mission(c, 99);
    unit_item(c, MILITARY, 4, 5).set_appears(c, 100);
    unit_item(c, RELIGION, 29, 0x19);
    unlock_all(c);
    for clan in 0..4 {
        assert_eq!((unit_types(c, clan), levels(c, clan)), (vec![0, 5, 0x19], [1, 5, 0, 30]));
    }
    assert_eq!(messages(c), [], "silently");
}
