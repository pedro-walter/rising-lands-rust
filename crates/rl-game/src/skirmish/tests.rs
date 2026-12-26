//! What a skirmish chooses, sets up and ends with. Its screens are in `tick::screen_tests`.

use super::*;
use crate::layout::ai::SITE_TILES;
use crate::layout::economy::stock as stock_of;
use crate::layout::misc::SELECTION_BYTE;
use crate::layout::players::{CONTROLLER_HUMAN, player};
use crate::layout::research::ResearchState;
use crate::layout::units::UNITS_PTR;
use crate::port::testing::FlatBackend;
use std::collections::HashSet;

const CRANE: Setup = Setup { map: 3, rivals: 2, stock: (77, 55), all_known: false, monsters: false };
/// The path of a map.
const PATH: u32 = 0x40_9000;

/// The four clans, the first of them human, each with a building and two units; the path of the map `map`.
fn board(map: &str) -> FlatBackend {
    let mut b = crate::ai::test_world::ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assert_ne!(UNITS_PTR.get(c), 0);
    for i in 0..Building::COUNT {
        Building::at(i).set_state(c, 0);
    }
    for i in 0..0x320 {
        unit(c, i).set_state(c, 0);
    }
    for clan in 0..4u32 {
        player(clan).set_controller(c, if clan == 0 { CONTROLLER_HUMAN } else { CONTROLLER_AI });
        let b = Building::at(10 + clan);
        b.set_state(c, 5);
        b.set_owner(c, clan as u8);
        b.set_kind(c, 2);
        for i in [20 + clan, 30 + clan] {
            unit(c, i).set_state(c, 1);
            unit(c, i).set_owner(c, clan as u8);
        }
        CLAN_COUNT_B.set(c, clan, 1);
    }
    HUMAN_UNITS_ALIVE.set(c, 2);
    SITE_COUNT.set(c, 7);
    WAVE_TIMER_COUNT.set(c, 5);
    c.wr_bytes(PATH, format!("NET\\{map}\0").as_bytes());
    b
}

#[test]
fn a_choice_is_read_from_words_and_kept() {
    assert_eq!(Setup::parse("crane 2 77/55"), Some(CRANE));
    let plain = Setup { map: 0, rivals: 3, stock: Level::Normal.stock(), all_known: false, monsters: false };
    assert_eq!(Setup::parse("CIRQUE"), Some(plain));
    let all = Setup { all_known: true, monsters: true, stock: Level::Easy.stock(), rivals: 1, map: 4 };
    assert_eq!(Setup::parse(" ALIBABA monsters easy tech 1 "), Some(all));
    for bad in ["", "MONDE05", "CRANE 4", "CRANE 0", "CRANE 2 heavy", "CRANE 5/x"] {
        assert_eq!(Setup::parse(bad), None, "{bad}");
    }
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assert_eq!(Setup::kept(c), None, "an empty slot");
    for s in [plain, all, CRANE] {
        s.keep(c);
        CAMPAIGN_MISSION.set(c, MISSION);
        assert_eq!(map_in(c), maps().nth(s.map as usize));
        CAMPAIGN_MISSION.set(c, 3);
        assert_eq!(map_in(c), None, "a mission");
        assert_eq!(Setup::kept(c), Some(s));
    }
    // Only a skirmish has one.
    assert_eq!(setup(c), None);
    Objective::at(SETUP_SLOT).set_value(c, 0xffff);
    assert_eq!(Setup::kept(c), None, "no such map");
    let stocks = Level::ALL.map(Level::stock);
    assert!(stocks.is_sorted_by(|a, b| a.0 < b.0 && a.1 < b.1), "{stocks:?}");
}

/// The tiles of a lot.
fn tiles(size: u8, x: u8, y: u8) -> impl Iterator<Item = (u8, u8)> {
    let (w, h) = [(6, 6), (4, 6), (3, 4), (2, 3), (6, 5), (6, 6)][size as usize];
    (y..y + h).flat_map(move |y| (x..x + w).map(move |x| (x, y)))
}

#[test]
fn the_places_of_a_map_do_not_touch_and_are_enough() {
    for (name, p) in &places::PLACES {
        let mut taken = HashSet::new();
        for (clan, sites) in p.sites.iter().enumerate() {
            assert_eq!((sites[0].0, sites.iter().filter(|s| s.0 == 4).count()), (4, 1), "{name} {clan}");
            for &(size, x, y) in *sites {
                // One tile of way around each lot at least.
                for (x, y) in tiles(size, x, y) {
                    assert!(taken.insert((x, y)), "{name} {clan}: {x} {y}");
                }
            }
            // Every type that a clan starts to build with has a place.
            for kind in [1, 2, 3, 4, 7] {
                assert!(sites.iter().any(|s| forbidden(s.0) & 1 << kind == 0), "{name} {clan}: type {kind}");
            }
            assert!(p.waiting[clan].len() >= 3, "{name} {clan}");
        }
        for &(x, y) in p.waiting.iter().copied().flatten() {
            assert!((0..3).all(|i| (0..3).all(|j| !taken.contains(&(x + i, y + j)))), "{name}: {x} {y}");
        }
        assert!(p.sites.iter().map(|s| s.len()).sum::<usize>() <= SITE_TILES.len as usize);
        assert!(p.waiting.iter().map(|s| s.len()).sum::<usize>() <= 400);
        assert_eq!(p.waves.len(), WAVE_SECONDS.len());
    }
    assert_eq!(forbidden(4), 0x3f_ffff & !4);
}

#[test]
fn a_skirmish_furnishes_the_map_for_its_rivals_and_empties_the_other_seats() {
    let mut b = board("crane.net");
    let mut ctx = b.ctx();
    let c = &mut ctx;
    player(3).set_controller(c, CONTROLLER_NONE);
    let human = stock_of(0, FOOD).amount(c);
    c.state_mut().skirmish = Some(CRANE);
    furnish(c, PATH);
    assert_eq!(c.state().skirmish, None, "taken");
    let p = &places::PLACES[3].1;
    assert_eq!(SITE_COUNT.get(c) as usize, p.sites[1].len() + p.sites[2].len());
    let (size, x, y) = p.sites[1][1];
    assert_eq!((SITE_TILES.get(c, 1), SITE_MASKS.get(c, 1)), ((y as u16) << 8 | x as u16, forbidden(size)));
    assert_eq!(SITE_OCCUPANTS.get(c, 1), 0xff);
    let (z, (x, y)) = (Zone::at(p.waiting[1].len() as u32), p.waiting[2][0]);
    assert_eq!([z.x1(c), z.y1(c), z.x2(c), z.y2(c)], [x, y, x + 2, y + 2].map(u16::from));
    // The stock of the rivals only.
    let stock = |c: &Ctx, clan| (stock_of(clan, FOOD).amount(c), stock_of(clan, STONE).amount(c));
    assert_eq!([1, 2].map(|clan| stock(c, clan)), [CRANE.stock; 2]);
    assert_eq!(stock_of(0, FOOD).amount(c), human);
    // Nobody is left on the empty seat.
    let there = |c: &Ctx, clan: u32| (Building::at(10 + clan).state(c), unit(c, 20 + clan).state(c));
    assert_eq!([0, 1, 2, 3].map(|clan| there(c, clan)), [(5, 1), (5, 1), (5, 1), (0, 0)]);
    assert_eq!([2, 3].map(|clan| ClanState::at(clan).eliminated(c)), [0, 1]);
    assert_eq!((WAVE_TIMER_COUNT.get(c), Objective::at(0).kind(c)), (0, 5));
    assert!(playing(c));
    assert_eq!(setup(c), Some(CRANE));
    assert_eq!(ResearchState::at(4 + 1).level(c, 1), 0, "research is made in play");
}

#[test]
fn monsters_and_technologies_come_when_asked_for() {
    let mut b = board("CRANE.NET");
    let mut ctx = b.ctx();
    let c = &mut ctx;
    crate::layout::research::item(1, 0).set_effect(c, 5);
    c.state_mut().skirmish = Some(Setup { all_known: true, monsters: true, ..CRANE });
    furnish(c, PATH);
    assert_eq!(WAVE_TIMER_COUNT.get(c), 4);
    let (w, (x, y)) = (WaveTimer::at(0), places::PLACES[3].1.waves[0]);
    assert_eq!((w.tile(c), w.interval(c), w.level(c)), ((y as u16) << 8 | x as u16, 480 * 30, 0));
    assert!(ResearchState::at(4 + 1).level(c, 1) > 0, "in the copy that the map's load applies");
}

#[test]
fn a_network_game_gets_the_places_for_its_computer_clans_only() {
    let mut b = board("ALIBABA.NET");
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let before = |c: &Ctx| (SITE_COUNT.get(c), WAVE_TIMER_COUNT.get(c), stock_of(1, FOOD).amount(c));
    let untouched = before(c);
    // In single player, and with nobody but humans and empty seats, nothing changes.
    furnish(c, PATH);
    assert_eq!(before(c), untouched);
    SELECTION_BYTE.set(c, 1);
    for clan in 1..4 {
        player(clan).set_controller(c, if clan == 1 { CONTROLLER_HUMAN } else { CONTROLLER_NONE });
    }
    furnish(c, PATH);
    assert_eq!(before(c), untouched);
    assert!(!on_network_map(c));
    player(2).set_controller(c, CONTROLLER_AI);
    furnish(c, PATH);
    assert_eq!(before(c), (places::PLACES[4].1.sites[2].len() as u16, untouched.1, untouched.2));
    assert_eq!(stock_of(2, FOOD).amount(c), Level::Normal.stock().0);
    assert_eq!((Building::at(13).state(c), playing(c)), (5, false), "no skirmish");
    assert!(on_network_map(c));
    // A map of somebody else's has its own places, or none.
    c.wr_bytes(PATH, b"NET\\OTHER.NET\0");
    SITE_COUNT.set(c, 7);
    furnish(c, PATH);
    assert_eq!(SITE_COUNT.get(c), 7);
}

#[test]
fn a_rival_without_buildings_is_out_and_the_last_one_ends_it() {
    let mut b = board("CRANE.NET");
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // An alliance does not count as a victory.
    player(0).set_ally_mask(c, 0b1111);
    assert!(!check(c));
    CLAN_COUNT_B.set(c, 1, 0);
    assert!(!check(c));
    let out = |c: &Ctx| [1, 2, 3].map(|clan| ClanState::at(clan).eliminated(c));
    assert_eq!((out(c), OBJECTIVE_DONE.get(c, 0)), ([1, 0, 0], 0));
    let alive = |c: &mut Ctx, i| units::ops::is_active(c, i);
    assert_eq!([20, 21, 31, 22, 32].map(|i| alive(c, i)), [true, false, false, true, true], "its units die");
    assert_eq!([0, 2, 3].map(|a| diplomacy::attitude(c, a, 1)), [50; 3], "nobody's target");
    // A building that comes after all does not bring it back.
    CLAN_COUNT_B.set(c, 1, 1);
    CLAN_COUNT_B.set(c, 2, 0);
    CLAN_COUNT_B.set(c, 3, 0);
    assert!(check(c));
    assert_eq!((out(c), OBJECTIVE_DONE.get(c, 0), VICTORY_FLAG.get(c)), ([1; 3], 1, 1));
}

#[test]
fn a_player_without_units_has_lost() {
    let mut b = board("CRANE.NET");
    let mut ctx = b.ctx();
    let c = &mut ctx;
    VICTORY_FLAG.set(c, 1);
    CLAN_COUNT_B.set(c, 0, 0);
    assert!(!check(c), "without buildings he can build again");
    HUMAN_UNITS_ALIVE.set(c, 0);
    assert!(check(c));
    assert_eq!(VICTORY_FLAG.get(c), 0);
    // Also if the last rival goes at the same time.
    (1..4).for_each(|clan| CLAN_COUNT_B.set(c, clan, 0));
    assert!(check(c));
    assert_eq!(VICTORY_FLAG.get(c), 0);
}

#[test]
fn the_menu_forgets_the_clans_of_a_skirmish_only() {
    let mut b = board("CRANE.NET");
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for (mission, kept) in [(5, 0xff), (MISSION, 0)] {
        pretend(c, mission);
        ClanState::at(2).set_research_weights(c, 1, 0xff);
        leave(c);
        assert_eq!(ClanState::at(2).research_weights(c, 1), kept);
    }
    assert!(!playing(c) && setup(c).is_none());
}

/// A beaten rival is told by the game's own message for its colour, once, where the texts are ours.
#[test]
fn a_beaten_rival_is_told() {
    for own in [true, false] {
        let mut b = board("CRANE.NET");
        b.own_texts = own;
        let mut ctx = b.ctx();
        let c = &mut ctx;
        pretend(c, MISSION);
        for clan in [3, 1, 2] {
            CLAN_COUNT_B.set(c, clan, 0);
            check(c);
            check(c);
        }
        let told: Vec<u16> = crate::ai::test_world::messages(c).into_iter().map(|m| m.1).collect();
        assert_eq!(told, if own { vec![411, 409, 410] } else { vec![] });
    }
}

#[test]
fn the_end_of_a_skirmish_says_who_has_won() {
    let mut b = board("CRANE.NET");
    b.own_texts = true;
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let end = |c: &mut Ctx, won: u8| {
        VICTORY_FLAG.set(c, won);
        texts::end(c, 0x40_a000).map(|at| c.host_cstr(at))
    };
    assert_eq!(end(c, 1), None, "a campaign's mission");
    pretend(c, MISSION);
    assert_eq!([1, 0].map(|won| end(c, won).unwrap()), ["Vit\u{f3}ria", "Derrota"]);
}
