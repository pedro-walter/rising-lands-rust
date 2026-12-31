//! What a tick of each screen does with the keys and the mouse, and a tick of the game, on the game
//! of [`game_disk`]: a map with files of its own, the video of the host and no sounds.

use super::*;
use crate::ai::test_world::{AI, HUMAN, OTHER, messages as said, put};
use crate::layout::CAMPAIGN_MISSION;
use crate::layout::ai::{AI_TASK_PERIOD, AiClan, AiClanC, AiEcon, SITE_COUNT, SITE_MASKS, SITE_OCCUPANTS, SITE_TILES};
use crate::layout::buildings::{CLAN_BUILDING, LOOP_FLAGS};
use crate::layout::economy::stock as stock_of;
use crate::layout::map::{
    MAP_ENTRIES_PTR, MAP_ENTRY_COUNT, MAP_WIDTH, TILE_AUX_PTR, TILE_CLASS_PTR, TILE_IMAGES_PTR, VIEW_LIMIT_0,
    VIEW_RECT, map_entry,
};
use crate::layout::messages::{MSG_DELAY, Message};
use crate::layout::misc::{
    BYTE_4DFB50, INFO_PANEL_ON, LIST_COUNT, LIST_CURSOR, MAP_NAME_PREFIX, MAP_NAME_SUFFIX, PERIOD_495C02,
    PERIODIC_FLAG, RIVAL_NAME_PTRS, SCROLL_LIST_END, SCROLL_LIST_POS, SLOT_FIRST, SLOT_LAST, TIMER_DIVISOR,
};
use crate::layout::multiplayer::{
    CURSOR_NAMES, LIST_CURSOR as GAMES_CURSOR, LIST_LIMIT, LIST_TITLE, LOCAL_PLAYER_ID, PROVIDER_COUNT, PROVIDER_NAMES,
    RECORD_RECEIVED, REMOTE_COUNT, REMOTE_HANDLES, REMOTE_IDS,
};
use crate::layout::objectives::{Objective, RIVALS_IN_ZONE, VICTORY_FLAG};
use crate::layout::players::Thefts;
use crate::layout::players::{ClanState, hostile_acts, pair_flag_of, player};
use crate::layout::projectiles::Projectile;
use crate::layout::ranking::RANK_TABLE;
use crate::layout::research::{ResearchState, item};
use crate::layout::sound::{
    CD_DRIVE, CD_OPEN, CD_TRACK_NUMBER, DIRECT_SOUND, MCI_FORMAT_MS, MCI_FORMAT_TMSF, MCI_PLAY,
};
use crate::layout::sound::{Channel, MCI_STOP, MCI_TRACK_LENGTH};
use crate::layout::sprites::{BYTE_4E1B0E, COUNTER_496D40, POINTS, RECORD_PTRS};
use crate::layout::trade::{FLAG_4E2E7C, PARTNER, RATIO, WORD_4E2938};
use crate::layout::units::{HUMAN_UNITS_ALIVE, OTHER_UNITS_ALIVE};
use crate::layout::video::DD_FIRST;
use crate::layout::waves::{
    MONSTER_LOST_COUNT, MONSTER_ORDER_TOTAL, MONSTER_QUEUE_COUNT, MonsterOrder, WAVE_TIMER_COUNT, WAVES_STARTED,
    WaveTimer,
};
use crate::multiplayer::session;
use crate::port::{AiNotice, RulesAhead};
use crate::rules::{Profile, Rules};
use crate::savefile::file_tests::{Disk, put_str};
use crate::savegame::tests::{MAPS_DIR, NET_EXTENSION, PAGE_NAME, TEXTS, before_the_map, game_disk, map_file};
use rl_host::dplay::{Message as Packet, Network, SessionInfo};
use rl_host::vfs::Slots;
use std::cell::RefCell;
use std::rc::Rc;

/// The commands of the clans, and what the lobby and the game receive.
const RECORDS: u32 = 0x6f_4000;
/// Colours of the palette.
const COLOURS: u32 = 0x6f_5000;

/// The names of the pictures and graphics of the screens: files that are not there.
const PICTURES: [u32; 11] =
    [0x494a4d, 0x494a5b, 0x494a69, 0x494a76, 0x494a8e, 0x494a9b, 0x494ab7, 0x494ac5, 0x494ad8, 0x494d44, 0x4941b4];
/// The two parts of the path of the credits, on the CD.
const CREDITS_PATH: [(u32, &str); 2] = [(0x49448c, "\\NO"), (0x494495, "\\CREDITS")];
/// The names of the maps for network games.
const NET_MAPS: (u32, &str) = (0x494a3c, "\\net\\*.net");
const MOVIES: [(u32, &str); 3] = [(INTRO.0, "\\INTRO.AVI"), (ENDING.0, "\\ENDING.AVI"), (DEFEAT.0, "\\DEFEAT.AVI")];
const CD_COMMANDS: [(u32, &str); 5] = [
    (MCI_PLAY, "play cd from %d"),
    (MCI_STOP, "stop cd"),
    (MCI_FORMAT_MS, "set cd time format ms"),
    (MCI_FORMAT_TMSF, "set cd time format tmsf"),
    (MCI_TRACK_LENGTH, "status cd length track %d"),
];

pub(crate) struct Stage {
    pub(crate) d: Disk,
    /// The keys down in the next tick, and for how many polls.
    keys: Vec<(u32, u32)>,
}

impl Stage {
    /// The game on `screen`, its players all without a controller, in tick 1.
    pub(crate) fn new(tag: &str, screen: u8) -> Stage {
        let mut d = game_disk(&format!("tick-{tag}"));
        for name in ["World", "net"] {
            std::fs::create_dir(d.dir.join(name)).unwrap();
        }
        let mut ctx = d.b.ctx();
        let c = &mut ctx;
        video::create_screen(c, 1, 1);
        // The sounds do not start again after a movie.
        DIRECT_SOUND.set(c, 1);
        PALETTE_ARG.set(c, COLOURS);
        for at in PICTURES {
            put_str(c, at, "\\NO");
        }
        let texts = [CREDITS_PATH.as_slice(), &[NET_MAPS], &MOVIES, &CD_COMMANDS].concat();
        for (at, s) in texts {
            put_str(c, at, s);
        }
        for (_, mode) in [INTRO, ENDING, DEFEAT] {
            put_str(c, mode, "rb");
        }
        put_str(c, PAGE_NAME, "\\Texte\\monde00.txt");
        for clan in 0..5 {
            c.wr32(RECORD_PTRS + clan * 4, RECORDS + clan * 0x40);
        }
        for clan in 0..4 {
            player(clan).set_controller(c, 0);
            // How often its computer player builds, looks at its stock and plans.
            AiClan::at(clan).set_phase_value(c, 1000);
            AiEcon::at(clan).set_interval(c, 1000);
            AiClanC::at(clan).set_d0(c, 1000);
            CLAN_BUILDING.set(c, clan, 0xffff);
        }
        AI_TASK_PERIOD.set(c, 1000);
        LIST_OWNER.set(c, HUMAN);
        for period in [TIMER_DIVISOR, PERIOD_495C02] {
            period.set(c, 1000);
        }
        // No research is for these missions.
        for area in 0..4 {
            for i in 0..30 {
                item(area, i).set_cost(c, 100);
                item(area, i).set_mission(c, 100);
            }
        }
        SCREEN_ID.set(c, screen);
        TICK_COUNTER.set(c, 1);
        SLOT_FIRST.set(c, 1);
        SLOT_LAST.set(c, 0);
        Stage { d, keys: vec![] }
    }

    pub(crate) fn ctx(&mut self) -> Ctx<'_> {
        self.d.b.ctx()
    }

    /// A tick; the keys have to be waited for until they are up. Returns the screen after it.
    pub(crate) fn tick(&mut self) -> u8 {
        let b = &mut self.d.b;
        b.polls_left = 1000;
        b.keys = std::mem::take(&mut self.keys);
        run(&mut Resumable::enter(&mut b.resumable_ctx()), 0, 0, 0);
        assert!(b.keys.iter().all(|k| k.1 == 0), "a key still down: {:?}", b.keys);
        SCREEN_ID.get(&b.mem)
    }

    /// A tick with `key` down for three polls.
    fn press(&mut self, key: u32) -> u8 {
        self.keys = vec![(key, 3)];
        self.tick()
    }

    /// Puts the pointer on zone `n`, the button down or, for a click, let go.
    fn point(&mut self, n: u16, pressed: bool, click: bool) {
        let c = &mut self.ctx();
        SLOT_FIRST.set(c, n);
        SLOT_LAST.set(c, n);
        misc::util::set_slot(c, n, 0, 0, 800, 600);
        SCROLL_FLAG.set(c, pressed as u8);
        CLICK_FLAG.set(c, click as u8);
    }

    /// A tick with a click on zone `n`.
    fn click(&mut self, n: u16) -> u8 {
        self.point(n, true, true);
        let screen = self.tick();
        let c = &mut self.ctx();
        SCROLL_FLAG.set(c, 0);
        CLICK_FLAG.set(c, 0);
        screen
    }

    fn screen(&mut self, new: u8) {
        SCREEN_ID.set(&mut self.ctx(), new);
    }

    /// The object for network games.
    pub(crate) fn online(&mut self) {
        let c = &mut self.ctx();
        session::enum_providers(c, PROVIDER_NAMES, PROVIDER_COUNT.addr);
        assert_eq!(session::create_object(c, 0), 0);
    }

    /// Whether the last tick made a step of the game: how many steps so far.
    fn steps(&mut self) -> u32 {
        COUNTER_496D40.get(&self.ctx())
    }
}

/// A message to a window that has no procedure: a movie takes it, nothing else does.
const TO_A_MOVIE: [u32; 4] = [0x1000, 0x200, 1, 2];

#[test]
fn a_movie_is_played_if_it_is_on_the_cd() {
    for (screen, file) in [(1, "INTRO.AVI"), (0x18, "ENDING.AVI"), (0x13, "DEFEAT.AVI")] {
        let mut s = Stage::new(&format!("movie-{screen}"), screen);
        s.d.b.messages = [TO_A_MOVIE].into();
        assert_eq!(s.tick(), 2);
        assert_eq!(s.d.b.messages.len(), 1, "no file, no movie");
        let c = &mut s.ctx();
        assert_eq!(DD_FIRST.get(c) != 0, screen != 0x13, "the palette for the menu");
        assert_eq!((LIST_COUNT.get(c), LIST_TITLE.get(c)), (5, c.rd32(TEXTS + 0x1f * 4)));
        s.screen(screen);
        s.d.put(file, b"not a movie");
        assert_eq!(s.tick(), 2);
        assert_eq!(s.d.b.messages.len(), 0, "{file}");
        assert!(crate::savefile::file_tests::all_closed(&s.ctx()));
    }
}

#[test]
fn the_keys_move_through_the_menus() {
    let mut s = Stage::new("menu", 2);
    LIST_COUNT.set(&mut s.ctx(), 5);
    let cursor = |s: &mut Stage| LIST_CURSOR.get(&s.ctx());
    // Held for a while, an arrow is one step.
    assert_eq!((s.press(VK_DOWN), cursor(&mut s)), (2, 1));
    assert_eq!((s.press(VK_DOWN), cursor(&mut s)), (2, 2));
    assert_eq!((s.press(VK_UP), cursor(&mut s)), (2, 1));
    assert_eq!((s.press(VK_UP), cursor(&mut s)), (2, 0));
    // The first entry: one player. Escape goes back.
    assert_eq!(s.press(VK_RETURN), 3);
    assert_eq!(LIST_COUNT.get(&s.ctx()), 2);
    assert_eq!(s.press(VK_ESCAPE), 2);
    assert_eq!(s.press(VK_ESCAPE), 2, "nowhere to go");
    // The last one ends the program.
    LIST_CURSOR.set(&mut s.ctx(), 4);
    assert_eq!(s.press(VK_RETURN), 0x15);
    assert!(!s.d.b.notices.quit);
    assert_eq!(s.tick(), 0x15);
    assert!(s.d.b.notices.quit);
}

#[test]
fn the_pointer_chooses_in_the_menus() {
    let mut s = Stage::new("menu-click", 2);
    LIST_COUNT.set(&mut s.ctx(), 5);
    s.point(5, false, false);
    assert_eq!((s.tick(), LIST_CURSOR.get(&s.ctx())), (2, 4));
    s.point(1, true, false);
    assert_eq!((s.tick(), LIST_CURSOR.get(&s.ctx())), (2, 0), "still pressed");
    s.point(3, false, true);
    assert_eq!((s.tick(), LIST_CURSOR.get(&s.ctx())), (2, 2));
    assert_eq!(s.click(1), 3);
    s.screen(2);
    assert_eq!(s.click(3), 1);
}

#[test]
fn a_network_game_goes_on_behind_the_pause_menu() {
    let mut s = Stage::new("pause", 0x10);
    assert_eq!((s.tick(), s.steps()), (0x10, 0));
    SELECTION_BYTE.set(&mut s.ctx(), 1);
    assert_eq!((s.tick(), s.steps()), (0x10, 1));
    // Back to the game.
    assert_eq!((s.press(VK_ESCAPE), s.steps()), (GAME, 2));
    // Out of the game.
    s.screen(0x10);
    LIST_CURSOR.set(&mut s.ctx(), 3);
    assert_eq!((s.press(VK_RETURN), s.steps()), (2, 2));
    // The menu of saved games is not that menu.
    s.screen(0xc);
    assert_eq!((s.tick(), s.steps()), (0xc, 2));
    // While a movie is shown everything waits.
    s.screen(0x10);
    BYTE_4E1B0E.set(&mut s.ctx(), 1);
    assert_eq!((s.tick(), s.steps()), (0x10, 2));
}

#[test]
fn the_credits_end_with_escape_or_a_click() {
    let mut s = Stage::new("credits", CREDITS);
    assert_eq!(s.tick(), CREDITS);
    assert_eq!(s.press(VK_ESCAPE), 2);
    s.screen(CREDITS);
    assert_eq!(s.click(1), 2);
}

#[test]
fn space_and_escape_leave_two_screens_of_the_game() {
    let mut s = Stage::new("space", 0x14);
    assert_eq!(s.tick(), 0x14);
    s.keys = vec![(VK_SPACE, 1)];
    assert_eq!(s.tick(), GAME);
    // A movie over the game.
    let start = |s: &mut Stage| {
        s.screen(0x16);
        let c = &mut s.ctx();
        BYTE_4E1B0E.set(c, 1);
        c.wr32(MOVIE_RECORD, 0);
    };
    start(&mut s);
    assert_eq!((s.tick(), BYTE_4E1B0E.get(&s.ctx())), (0x16, 1));
    assert_eq!((s.press(VK_ESCAPE), BYTE_4E1B0E.get(&s.ctx())), (GAME, 0));
    start(&mut s);
    assert_eq!((s.click(1), BYTE_4E1B0E.get(&s.ctx())), (GAME, 0));
}

/// The movie shown over the game.
const MOVIE_RECORD: u32 = 0x4e1b10;

#[test]
fn the_research_page_answers_its_buttons() {
    let mut s = Stage::new("research", 0x11);
    let area = |s: &mut Stage| ResearchState::at(0).area(&s.ctx());
    for (zone, want) in [(2, 2), (3, 1), (4, 3), (1, 0)] {
        s.point(zone, true, false);
        assert_eq!((s.tick(), area(&mut s)), (0x11, want));
    }
    s.point(4, false, true);
    assert_eq!((s.tick(), area(&mut s)), (0x11, 0), "not pressed");
    // Back only when let go; the mission starts at once, or with Return.
    s.point(8, true, false);
    assert_eq!(s.tick(), 0x11);
    assert_eq!(s.click(8), 2);
    s.screen(0x11);
    s.point(5, true, false);
    // (the screen is only set: the next tick loads the mission)
    assert_eq!(s.tick(), 0);
    s.point(0, false, false);
    s.screen(0x11);
    s.keys = vec![(VK_RETURN, 1)];
    assert_eq!(s.tick(), 0);
}

#[test]
fn the_texts_scroll_a_page_every_tenth_tick() {
    for screen in [0x11, 0x17] {
        let mut s = Stage::new(&format!("scroll-{screen}"), screen);
        SCROLL_LIST_END.set(&mut s.ctx(), 40);
        let mut at = |zone, tick| {
            s.point(zone, true, false);
            TICK_COUNTER.set(&mut s.ctx(), tick);
            assert_eq!(s.tick(), screen);
            SCROLL_LIST_POS.get(&s.ctx())
        };
        assert_eq!([at(7, 19), at(7, 20), at(7, 30), at(7, 40)], [0, 18, 36, 36]);
        assert_eq!([at(6, 41), at(6, 50)], [36, 18]);
    }
}

#[test]
fn the_notes_of_a_mission_can_only_be_closed() {
    let mut s = Stage::new("notes", 0x17);
    ResearchState::at(0).set_area(&mut s.ctx(), 1);
    for zone in [2, 5, 8] {
        s.point(zone, true, false);
        assert_eq!(s.tick(), 0x17);
    }
    assert_eq!(s.click(4), 0x17);
    assert_eq!(ResearchState::at(0).area(&s.ctx()), 1);
    for zone in [5, 8] {
        assert_eq!(s.click(zone), 0x10);
        s.screen(0x17);
    }
    s.keys = vec![(VK_RETURN, 1)];
    assert_eq!(s.tick(), 0x10);
    // In a skirmish the area is chosen there.
    s.screen(0x17);
    skirmish::pretend(&mut s.ctx(), skirmish::MISSION);
    s.point(2, true, false);
    assert_eq!((s.tick(), ResearchState::at(0).area(&s.ctx())), (0x17, 2));
}

#[test]
fn a_mission_won_leads_to_the_next_one() {
    let mut s = Stage::new("won", 0x13);
    s.d.put("World/Monde05.dat", b"");
    let c = &mut s.ctx();
    VICTORY_FLAG.set(c, 1);
    CAMPAIGN_MISSION.set(c, 4);
    // What goes along: the ranks of the units, the research and what the clans think of each other.
    put(c, 3, HUMAN, 5, 0x0505).set_rank_value(c, 9);
    ResearchState::at(1).set_level(c, 2, 1);
    player(1).set_attitude(c, 2, 33);
    // The computer clan discovers as many things as the player.
    player(AI as u32).set_controller(c, 2);
    crate::layout::research::DISCOVERIES_THIS_MISSION.set(c, 0, 1);
    ResearchState::at(0).set_level(c, 3, 1);
    ResearchState::at(AI as u32).set_area(c, 3);
    c.wr_bytes(ITEMS_IN_AREA, &[9; 4]);
    assert_eq!(s.tick(), 0x13, "until the player has seen it");
    assert_eq!(s.press(VK_RETURN), 0x11);
    let c = &mut s.ctx();
    assert_eq!(CAMPAIGN_MISSION.get(c), 5);
    assert_eq!([c.rd8(RANK_TABLE), c.rd8(RANK_TABLE + 1)], [5, 9]);
    assert_eq!(ResearchState::at(4 + 1).level(c, 2), 1);
    assert_eq!(c.state().players.saved[1].attitude[2], 33);
    assert_eq!(ResearchState::at(4 + AI as u32).level(c, 3), 1);
    // After the last mission: the ending.
    s.screen(0x13);
    VICTORY_FLAG.set(&mut s.ctx(), 1);
    assert_eq!(s.click(1), 0x18);
}

#[test]
fn a_skirmish_ends_at_the_main_menu_won_or_lost() {
    for won in [1, 0] {
        let mut s = Stage::new(&format!("skirmish-end-{won}"), 0x13);
        let c = &mut s.ctx();
        VICTORY_FLAG.set(c, won);
        skirmish::pretend(c, skirmish::MISSION);
        if won == 1 {
            assert_eq!(s.tick(), 0x13, "until the player has seen it");
            s.keys = vec![(VK_RETURN, 3)];
        }
        assert_eq!(s.tick(), skirmish::SCREEN_AFTER);
        assert_eq!(CAMPAIGN_MISSION.get(&s.ctx()), 1);
    }
}

#[test]
fn a_skirmish_starts_from_a_menu_and_again_from_the_pause_menu() {
    let mut s = Stage::new("skirmish-start", 2);
    let map = map_file();
    std::fs::write(s.d.dir.join("net/CRANE.NET"), &map).unwrap();
    let c = &mut s.ctx();
    put_str(c, MAPS_DIR, "\\");
    put_str(c, NET_EXTENSION, ".net");
    before_the_map(c);
    ClanState::at(1).set_research_weights(c, 1, 0xff);
    c.wr_bytes(ITEMS_IN_AREA, &[9; 4]);
    // How often a computer clan looks at its stock, builds and plans in its first phase.
    crate::layout::ai::AI_PHASE_B.set(c, 0, 1000);
    ai::init_phase_values(c);
    crate::layout::ai::AI_ZONE_TABLE_A.set(c, 0, 1000);
    let setup = skirmish::Setup::parse("CRANE 1 easy").unwrap();
    skirmish::request(c, setup);
    let started = |s: &mut Stage| {
        assert_eq!(s.tick(), GAME);
        let c = &mut s.ctx();
        assert_eq!((skirmish::setup(c), MAP_WIDTH.get(c), c.state().skirmish), (Some(setup), 70, None));
        assert_eq!([0, 1, 2, 3].map(|clan| player(clan).controller(c)), [1, 2, 0, 0]);
        assert_ne!(ClanState::at(1).research_weights(c, 1), 0xff, "no plan of the last campaign");
        assert_ne!(crate::layout::ai::AI_RNG_SEED.get(c), 0, "or the clans always draw the same");
        assert_eq!((VICTORY_FLAG.get(c), DONE_TICKS.get(c)), (0, 1), "the map has no unit of the player");
    };
    crate::layout::ai::AI_RNG_SEED.set(&mut s.ctx(), 0);
    started(&mut s);
    s.screen(0x10);
    LIST_COUNT.set(&mut s.ctx(), 6);
    LIST_CURSOR.set(&mut s.ctx(), 4);
    assert_eq!(s.press(VK_RETURN), 0);
    started(&mut s);
    assert_eq!(s.d.b.began, [Began::Skirmish; 2], "no mission of a campaign: no checkpoint");
}

#[test]
fn a_skirmish_whose_map_is_gone_does_not_hang() {
    let mut s = Stage::new("skirmish-gone", 2);
    let c = &mut s.ctx();
    before_the_map(c);
    skirmish::request(c, skirmish::Setup::parse("CRANE").unwrap());
    assert_eq!(s.tick(), GAME);
    let c = &mut s.ctx();
    assert_eq!((c.state().skirmish, DONE_TICKS.get(c), VICTORY_FLAG.get(c)), (None, 1, 0), "lost at once");
}

/// The player is told once that he has lost, and the end screen comes.
#[test]
fn a_defeat_is_told_where_the_texts_are_ours() {
    for (own, want) in [(true, &[412][..]), (false, &[])] {
        let mut s = Stage::new(&format!("skirmish-lost-{own}"), 2);
        s.d.b.own_texts = own;
        let c = &mut s.ctx();
        before_the_map(c);
        skirmish::request(c, skirmish::Setup::parse("CRANE").unwrap());
        assert_eq!(s.tick(), GAME);
        // The map is not there, so nobody has units.
        let c = &mut s.ctx();
        skirmish::pretend(c, skirmish::MISSION);
        (1..4).for_each(|clan| player(clan).set_controller(c, 0));
        DONE_TICKS.set(c, 0);
        for _ in 0..3 {
            assert_eq!(s.tick(), GAME);
        }
        let told: Vec<u16> = said(&s.ctx()).into_iter().map(|m| m.1).collect();
        assert_eq!(told, want);
    }
}

/// Fix C52: the first soldier trained in a skirmish is no veteran of the campaign played before.
#[test]
fn c52_a_skirmish_starts_without_the_veterans_of_a_campaign() {
    use crate::layout::ranking::{RANK_BYTES, RANK_COPY};
    use crate::rules::Profile;
    for (profile, left) in [(Profile::Original, 40), (Profile::Fixed, 0)] {
        let mut s = Stage::new(&format!("c52-start-{}", profile.name()), 2);
        s.d.b.rules = profile.into();
        std::fs::write(s.d.dir.join("net/CRANE.NET"), map_file()).unwrap();
        let c = &mut s.ctx();
        put_str(c, MAPS_DIR, "\\");
        put_str(c, NET_EXTENSION, ".net");
        before_the_map(c);
        c.wr_bytes(RANK_COPY, &[0x20; RANK_BYTES as usize]);
        c.wr_bytes(ITEMS_IN_AREA, &[9; 4]);
        // How often a computer clan looks at its stock, builds and plans in its first phase.
        crate::layout::ai::AI_PHASE_B.set(c, 0, 1000);
        ai::init_phase_values(c);
        crate::layout::ai::AI_ZONE_TABLE_A.set(c, 0, 1000);
        skirmish::request(c, skirmish::Setup::parse("CRANE 1 easy").unwrap());
        assert_eq!(s.tick(), GAME);
        let c = &s.ctx();
        assert!(skirmish::playing(c));
        let there = (0..RANK_BYTES).filter(|i| c.rd8(RANK_COPY + i) == 0x20).count();
        assert_eq!(there, left, "{}", profile.name());
    }
}

/// The list of the pause menu: the three entries of a skirmish with a mission in their names.
#[test]
fn the_pause_menu_of_a_skirmish_does_not_speak_of_a_mission() {
    for (own, mission, ours) in [(true, skirmish::MISSION, true), (false, skirmish::MISSION, false), (true, 5, false)] {
        let mut s = Stage::new(&format!("skirmish-pause-{own}-{mission}"), GAME);
        s.d.b.own_texts = own;
        skirmish::pretend(&mut s.ctx(), mission);
        let c = &mut s.ctx();
        crate::screen::change::set_screen(c, HUMAN, 0x10);
        let list: Vec<_> =
            (0..6).map(|i| c.host_cstr(c.rd32(crate::layout::multiplayer::LIST_TEXTS + 4 * i))).collect();
        let want = if ours {
            ["text 0x5", "text 0x6", "OBJETIVO DO JOGO", "ABANDONAR O JOGO", "REINICIAR O JOGO", "text 0xc"]
        } else {
            ["text 0x5", "text 0x6", "text 0xa", "text 0x14", "text 0xb", "text 0xc"]
        };
        assert_eq!((LIST_COUNT.get(c), list), (6, want.map(String::from).to_vec()));
    }
}

/// The number of items in each area of the research.
const ITEMS_IN_AREA: u32 = 0x498464;

#[test]
fn a_mission_starts_with_its_map() {
    let mut s = Stage::new("start", 0);
    let map = map_file();
    std::fs::write(s.d.dir.join("World/Monde05.dat"), &map).unwrap();
    std::fs::write(s.d.dir.join("net/duel.net"), &map).unwrap();
    let c = &mut s.ctx();
    put_str(c, MAPS_DIR, "\\net\\");
    put_str(c, NET_EXTENSION, ".net");
    put_str(c, LOBBY_MESSAGE, "duel.net");
    for (network, mission) in [(0, 5), (1, 0x32)] {
        s.screen(0);
        let c = &mut s.ctx();
        before_the_map(c);
        for clan in 0..4 {
            player(clan).set_controller(c, 0);
        }
        CAMPAIGN_MISSION.set(c, 5);
        SELECTION_BYTE.set(c, network);
        MAP_WIDTH.set(c, 1);
        DONE_TICKS.set(c, 99);
        TICK_COUNTER.set(c, 77);
        ANIM_TICK.set(c, 77);
        c.wr_bytes(VIEW_RECT.addr, &[0xee; 8]);
        SCROLL_X.set(c, 3);
        c.wr8(POINT_DRIFT, 0);
        GAUGE_BY_MINIMAP.set(c, 0);
        for flag in [SCROLL_FLAG, CLICK_FLAG, CLICK_RESET_BYTE] {
            flag.set(c, 1);
        }
        MOUSE_VIEW_FLAG.set(c, 1);
        c.wr32(LOOP_FLAGS.addr, 77);
        DD_FIRST.set(c, 0);
        MAP_ENTRY_COUNT.set(c, 1);
        MAP_ENTRIES_PTR.set(c, ENTRY);
        map_entry(c, 0).set_byte_2(c, 5);
        c.wr_bytes(POINTS, &[0xff; 6]);
        let before = COUNTER_496D40.get(c);
        assert_eq!(s.tick(), GAME);
        let c = &mut s.ctx();
        assert_eq!((MAP_WIDTH.get(c), CAMPAIGN_MISSION.get(c)), (70, mission));
        // Its first step is made at once. Nobody is alive, which ends the mission, if not in a network.
        assert_eq!((COUNTER_496D40.get(c), DONE_TICKS.get(c)), (before + 1, 1 - network as u32));
        assert_eq!((TICK_COUNTER.get(c), ANIM_TICK.get(c)), (0, 0));
        assert_eq!([0, 2, 4, 6].map(|i| c.rd16(VIEW_RECT.addr + i)), VIEW);
        assert_eq!((SCROLL_X.get(c), VIEW_LIMIT_0.get(c)), (400, 800), "the pointer in the middle");
        assert_eq!((c.rd8(POINT_DRIFT), GAUGE_BY_MINIMAP.get(c)), (1, 1));
        assert_eq!([SCROLL_FLAG, CLICK_FLAG, CLICK_RESET_BYTE].map(|f| f.get(c)), [0; 3]);
        assert_ne!(SLOT_LAST.get(c), 0, "the zones of the screen");
        assert_eq!((MOUSE_VIEW_FLAG.get(c), c.rd32(LOOP_FLAGS.addr), map_entry(c, 0).byte_2(c)), (0, 0, 0));
        assert_ne!(DD_FIRST.get(c), 0, "the palette of the game");
        assert!(c.rd16(POINTS) < 0x1fe && c.rd16(POINTS + 2) < 0x1be && c.rd8(POINTS + 4) < 4);
    }
    assert_eq!(s.d.b.began, [Began::Mission], "the host is told of the campaign's mission, not of the network game");
}

/// What the player did before in the same run, the veterans his campaign carries (C52) and the remains of a barter
/// (C53), is the same on no two machines: a network game starts without it (P6-71).
#[test]
fn c52_c53_a_network_game_starts_without_the_past_of_each_player() {
    use crate::layout::ranking::{RANK_BYTES, RANK_COPY};
    use crate::layout::trade::{GIVEN_FLAGS, OFFER_UNITS};
    for (profile, clean) in [(Profile::Original, false), (Profile::Fixed, true)] {
        let left = [0u8, 0x20].map(|past| {
            let mut s = Stage::new(&format!("past-{}-{past}", profile.name()), 0);
            s.d.b.rules = profile.into();
            std::fs::write(s.d.dir.join("net/duel.net"), map_file()).unwrap();
            let c = &mut s.ctx();
            put_str(c, MAPS_DIR, "\\net\\");
            put_str(c, NET_EXTENSION, ".net");
            put_str(c, LOBBY_MESSAGE, "duel.net");
            before_the_map(c);
            for clan in 0..4 {
                player(clan).set_controller(c, 0);
            }
            SELECTION_BYTE.set(c, 1);
            c.wr_bytes(RANK_COPY, &[past; RANK_BYTES as usize]);
            c.wr_bytes(OFFER_UNITS, &[past; (GIVEN_FLAGS + 104 - OFFER_UNITS) as usize]);
            assert_eq!(s.tick(), GAME);
            let c = &s.ctx();
            let bytes = |at: u32, n: u32| (at..at + n).map(|i| c.rd8(i)).collect::<Vec<_>>();
            (bytes(RANK_COPY, RANK_BYTES), bytes(OFFER_UNITS, GIVEN_FLAGS + 104 - OFFER_UNITS))
        });
        assert_eq!((left[0].0 == left[1].0, left[0].1 == left[1].1), (clean, clean), "{}", profile.name());
    }
}

/// The host is told of a loaded game, from both lists of saved games (P6-44).
#[test]
fn a_loaded_game_is_told_to_the_host() {
    for list in [0xc, 0xd] {
        let mut s = Stage::new("told", list);
        let c = &mut s.ctx();
        before_the_map(c);
        menu::choose(c, 0, list, 3);
        assert_eq!(s.d.b.began, [], "an empty slot");
        let c = &mut s.ctx();
        savegame::save_game(c, 3);
        menu::choose(c, 0, list, 3);
        assert_eq!((SCREEN_ID.get(&s.ctx()), s.d.b.began.clone()), (GAME, vec![Began::Loaded]));
    }
}

const FIXED: Rules = Rules { profile: Profile::Fixed, c40_off: false };
const ORIGINAL: Rules = Rules { profile: Profile::Original, c40_off: false };

/// The rules of a campaign change before the map of its mission is read (P6-59), those of a skirmish or a network game never.
#[test]
fn a_mission_starts_by_the_campaigns_rules() {
    for (screen, network, change) in [(0, 0, true), (0, 1, false), (0xf, 0, false)] {
        let mut s = Stage::new("rules", screen);
        let map = map_file();
        std::fs::write(s.d.dir.join("World/Monde05.dat"), &map).unwrap();
        std::fs::write(s.d.dir.join("net/duel.net"), &map).unwrap();
        s.d.b.rules_ahead = Some(RulesAhead { made: FIXED, next: FIXED, rivals: None });
        let c = &mut s.ctx();
        put_str(c, MAPS_DIR, "\\net\\");
        put_str(c, NET_EXTENSION, ".net");
        put_str(c, LOBBY_MESSAGE, "duel.net");
        before_the_map(c);
        for clan in 0..4 {
            player(clan).set_controller(c, 0);
        }
        CAMPAIGN_MISSION.set(c, 5);
        SELECTION_BYTE.set(c, network);
        MAP_WIDTH.set(c, 1);
        s.tick();
        let set = std::mem::take(&mut s.d.b.rules_set);
        assert_eq!(set, if change { vec![(FIXED, 1)] } else { vec![] }, "screen {screen}, network {network}");
        assert_eq!(s.d.b.asked_ahead, if change { vec![None] } else { vec![] });
    }
}

/// A saved game with the thefts of clan 1 at 3 (C28), 60 monsters counted though two orders have 9 together and
/// the lost squad none (C40), and a wave timer that is overdue; loaded with the host's answer `ahead`.
fn loaded(ahead: Option<RulesAhead>) -> (u8, u32, u32, Vec<Rules>) {
    let mut s = Stage::new("change", 0xd);
    let c = &mut s.ctx();
    before_the_map(c);
    Thefts::at(1).set_left(c, 3);
    MONSTER_ORDER_TOTAL.set(c, 60);
    MONSTER_QUEUE_COUNT.set(c, 2);
    MonsterOrder::at(0).set_counter(c, 5);
    MonsterOrder::at(1).set_counter(c, 4);
    MONSTER_LOST_COUNT.set(c, 0);
    TICK_COUNTER.set(c, 5000);
    WAVE_TIMER_COUNT.set(c, 1);
    WaveTimer::at(0).set_interval(c, 100);
    WaveTimer::at(0).set_last(c, 1000);
    savegame::save_game(c, 3);
    s.d.b.rules_ahead = ahead;
    menu::choose(&mut s.ctx(), 0, 0xd, 3);
    assert_eq!(s.d.b.asked_ahead, [Some(3)]);
    let set = s.d.b.rules_set.iter().map(|r| r.0).collect();
    let c = &s.ctx();
    (Thefts::at(1).left(c), MONSTER_ORDER_TOTAL.get(c), WaveTimer::at(0).last(c), set)
}

/// P6-59: a save made under other rules is loaded as `fixed` loads, and the waves are made ready when C40 goes off.
/// One made under the campaign's rules, and one without a campaign, are loaded as they always were.
#[test]
fn a_load_goes_over_to_the_campaigns_rules_and_repairs_only_after_a_change() {
    let no_c40 = Rules::new(Profile::Fixed, false);
    let ahead = |made, next| Some(RulesAhead { made, next, rivals: None });
    assert_eq!(loaded(None), (50, 60, 1000, vec![]));
    assert_eq!(loaded(ahead(ORIGINAL, ORIGINAL)), (50, 60, 1000, vec![ORIGINAL]), "as in 1998");
    assert_eq!(loaded(ahead(FIXED, FIXED)), (3, 60, 1000, vec![FIXED]));
    assert_eq!(loaded(ahead(no_c40, no_c40)), (3, 60, 1000, vec![no_c40]));
    assert_eq!(loaded(ahead(ORIGINAL, FIXED)), (3, 60, 1000, vec![FIXED, FIXED]));
    assert_eq!(loaded(ahead(no_c40, FIXED)), (3, 60, 1000, vec![FIXED, FIXED]));
    assert_eq!(loaded(ahead(ORIGINAL, no_c40)), (3, 60, 1000, vec![FIXED, no_c40]));
    assert_eq!(loaded(ahead(no_c40, ORIGINAL)), (3, 60, 1000, vec![FIXED, ORIGINAL]));
    assert_eq!(loaded(ahead(FIXED, ORIGINAL)), (3, 9, 5000, vec![FIXED, ORIGINAL]));
    assert_eq!(loaded(ahead(FIXED, no_c40)), (3, 9, 5000, vec![FIXED, no_c40]));
}

/// P6-64: a save into a campaign's slot is whole and told to the host also where one was before: the C library opens
/// the old file to truncate it, and makes one only if there is none.
#[test]
fn a_save_over_another_in_a_slot_is_told_too() {
    let mut s = Stage::new("over", 0xe);
    before_the_map(&mut s.ctx());
    let dir = s.d.dir.join("campaign");
    let slot = campaign::slot_file(&mut s.ctx(), 3);
    let name = s.ctx().host_cstr(slot);
    s.d.b.vfs.as_mut().unwrap().slots = Some(Slots { dir: dir.clone(), older_saves: false });
    let file = dir.join(&name);
    let mut lens = Vec::new();
    for tick in [7u32, 8] {
        TICK_COUNTER.set(&mut s.ctx(), tick);
        savegame::save_game(&mut s.ctx(), 3);
        assert_eq!(std::mem::take(&mut s.d.b.vfs.as_mut().unwrap().saved), std::slice::from_ref(&file), "tick {tick}");
        assert_eq!(std::fs::read(&file).unwrap()[0x25..0x29], tick.to_le_bytes());
        lens.push(std::fs::metadata(&file).unwrap().len());
        // A longer one: nothing of it may stay.
        std::fs::write(&file, vec![1; 4 << 20]).unwrap();
    }
    assert_eq!(lens[0], lens[1]);
}

/// P6-64: a saved game of `mission` with two building sites, loaded when the last mission 8 had one rival. The host
/// says `noted`, and the four maps of mission 9 have the sites `maps`. Returns the number of rivals after it.
fn rivals_after_a_load(mission: u8, noted: Option<Option<u8>>, sites: &[(u16, u32)], maps: [&[u8]; 4]) -> u8 {
    let mut s = Stage::new("rivals", 0xd);
    let c = &mut s.ctx();
    before_the_map(c);
    put_str(c, CD_DRIVE.addr, "D:");
    put_str(c, MAP_NAME_PREFIX, "\\World\\Monde00");
    put_str(c, MAP_NAME_SUFFIX, ".eta");
    for (i, name) in (0..).zip(["a", "b", "c", "d"]) {
        put_str(c, 0x6f_7000 + i * 8, name);
        c.wr32(RIVAL_NAME_PTRS + i * 4, 0x6f_7000 + i * 8);
    }
    CAMPAIGN_MISSION.set(c, mission);
    SITE_COUNT.set(c, sites.len() as u16);
    for (i, &(tile, mask)) in (0..).zip(sites) {
        SITE_TILES.set(c, i, tile);
        SITE_MASKS.set(c, i, mask);
        SITE_OCCUPANTS.set(c, i, 2);
    }
    savegame::save_game(c, 3);
    RIVALS_IN_ZONE.set(c, 1);
    let names = ["a", "b", "c", "d"].map(|n| format!("D:\\World\\Monde09{n}.eta"));
    s.d.b.game_files = names.into_iter().zip(maps.map(<[u8]>::to_vec)).collect();
    s.d.b.rules_ahead = noted.map(|rivals| RulesAhead { made: FIXED, next: FIXED, rivals });
    menu::choose(&mut s.ctx(), 0, 0xd, 3);
    assert_eq!(CAMPAIGN_MISSION.get(&s.ctx()), mission);
    RIVALS_IN_ZONE.get(&s.ctx())
}

#[test]
fn a_load_of_mission_9_sets_the_rivals_back() {
    let sites = [(0x0102, 0x0304_0506), (0x0708, 0x090a_0b0c)];
    let this: &[u8] = &[9, 9, 9, 2, 0, 2, 1, 6, 5, 4, 3, 8, 7, 0xc, 0xb, 0xa, 9, 9];
    // The same but for the last site, and one that ends before it.
    let other: &[u8] = &[9, 9, 9, 2, 0, 2, 1, 6, 5, 4, 3, 8, 7, 0xc, 0xb, 0xa, 8, 9];
    let short: &[u8] = &this[..16];
    let after = |noted, maps| rivals_after_a_load(9, noted, &sites, maps);
    // What is noted beside the save.
    for n in [0, 2, 3] {
        assert_eq!(after(Some(Some(n)), [other; 4]), n);
    }
    assert_eq!(after(Some(Some(0)), [other, other, this, other]), 0, "the note goes first");
    // Without a note, the map in the save.
    assert_eq!(after(Some(None), [this, other, short, &[]]), 0);
    assert_eq!(after(Some(None), [other, short, this, other]), 2);
    assert_eq!(after(Some(None), [other, short, other, this]), 3);
    let more: &[u8] = &[&[9, 9, 9, 3], &this[4..]].concat();
    assert_eq!(after(Some(None), [more, short, other, this]), 3, "a map with these sites and another");
    // Not known: as it always was.
    assert_eq!(after(Some(None), [other, other, short, &[]]), 1, "no map");
    assert_eq!(after(Some(None), [this, other, other, this]), 1, "two maps");
    assert_eq!(rivals_after_a_load(9, Some(None), &[], [&[0, 0], &[], &[], &[]]), 1, "a map without sites");
    // Another mission, and a run without a campaign.
    assert_eq!(rivals_after_a_load(8, Some(Some(3)), &sites, [this, other, other, other]), 1);
    assert_eq!(after(None, [this, other, other, other]), 1);
}

/// A record of the map entries.
const ENTRY: u32 = 0x6f_6000;

/// The whole view of 25 by 17 tiles, as the original stores it.
const VIEW: [u16; 4] = [0, 543, 0, 799];

#[test]
fn a_map_not_chosen_goes_back_to_the_menu() {
    let mut s = Stage::new("dialog", 0xf);
    MOUSE_VIEW_FLAG.set(&mut s.ctx(), 1);
    assert_eq!((s.tick(), s.steps()), (2, 0));
    assert_eq!(MOUSE_VIEW_FLAG.get(&s.ctx()), 1, "the tick ends there");
    assert_ne!(DD_FIRST.get(&s.ctx()), 0, "the screen is drawn again");
    assert_eq!(s.d.b.notices.sys_cursor, Some(false));
}

// The lobby.

#[test]
fn the_games_on_the_network_are_listed_every_fortieth_tick() {
    let mut s = Stage::new("games", 7);
    s.online();
    let c = &mut s.ctx();
    put_str(c, PLAYER, "Somebody");
    assert_eq!(lobby::host_game(c), 1);
    session::leave(c);
    TICK_COUNTER.set(c, 41);
    assert_eq!((s.tick(), LIST_LIMIT.get(&s.ctx())), (7, 0));
    TICK_COUNTER.set(&mut s.ctx(), 80);
    assert_eq!((s.tick(), LIST_LIMIT.get(&s.ctx())), (7, 1));
    assert_eq!(s.ctx().host_cstr(CURSOR_NAMES), "Somebody");
    // The host's screen lists maps, when it is opened.
    s.screen(6);
    LIST_LIMIT.set(&mut s.ctx(), 0);
    assert_eq!((s.tick(), LIST_LIMIT.get(&s.ctx())), (6, 0));
    // Joining it: from now on the players are listed.
    s.screen(7);
    assert_eq!((s.click(5), SELECTION_BYTE.get(&s.ctx())), (7, 1));
    let c = &mut s.ctx();
    LIST_LIMIT.set(c, 0);
    LOBBY_COUNT.set(c, 0);
    TICK_COUNTER.set(c, 81);
    assert_eq!((s.tick(), LOBBY_COUNT.get(&s.ctx())), (7, 0));
    TICK_COUNTER.set(&mut s.ctx(), 120);
    assert_eq!((s.tick(), LOBBY_COUNT.get(&s.ctx())), (7, 2));
    assert_eq!(LIST_LIMIT.get(&s.ctx()), 0);
}

/// The player's name, which is the name of the game.
const PLAYER: u32 = 0x4e03a0;

#[test]
fn the_host_starts_when_somebody_is_there() {
    let mut s = Stage::new("host", 6);
    s.online();
    LIST_OWNER.set(&mut s.ctx(), OTHER);
    let start = |s: &mut Stage| MESSAGE_START.get(&s.ctx());
    assert_eq!(s.click(5), 6);
    let c = &mut s.ctx();
    assert_eq!((SELECTION_BYTE.get(c), LIST_OWNER.get(c), LOBBY_COUNT.get(c)), (1, HUMAN, 1));
    // Alone: nothing.
    assert_eq!((s.click(5), start(&mut s)), (6, 0));
    // The start is sent to everybody.
    let sent = Sent::default();
    s.d.b.dplay.net = Box::new(Unplugged(sent.clone()));
    LOBBY_COUNT.set(&mut s.ctx(), 2);
    assert_eq!((s.click(5), start(&mut s)), (6, 1));
    let message = crate::ai::saveload_tests::bytes_at(&s.ctx(), LOBBY_MESSAGE, MESSAGE_SIZE);
    assert_eq!((message[0x40], sent.take()), (1, vec![(0, message)]));
    // A player who joined cannot.
    s.screen(7);
    MESSAGE_START.set(&mut s.ctx(), 0);
    assert_eq!((s.click(5), start(&mut s)), (7, 0));
}

#[test]
fn the_start_gives_a_clan_to_each_player() {
    let mut s = Stage::new("network-start", 7);
    let c = &mut s.ctx();
    for clan in 0..4 {
        player(clan).set_controller(c, 2);
    }
    LOBBY_COUNT.set(c, 3);
    for (i, id) in [(0, 50), (1, 60), (2, 70)] {
        c.wr32(MESSAGE_IDS + i * 4, id);
    }
    // This player is 60.
    REMOTE_COUNT.set(c, 2);
    for (i, (id, handle)) in [(0, (70, 0x700)), (1, (60, 0x600))] {
        REMOTE_IDS.set(c, i, id);
        REMOTE_HANDLES.set(c, i, handle);
    }
    LOCAL_PLAYER_ID.set(c, 0x600);
    let backings = [TITLE_BACKING, PANEL_BACKING, STRIP_BACKING];
    let blocks = backings.map(|b| {
        let block = memory::alloc_locked(c, 0x40);
        b.set(c, block);
        block
    });
    MESSAGE_START.set(c, 1);
    // Not in a session yet: whatever is there is old.
    assert_eq!(s.tick(), 7);
    SELECTION_BYTE.set(&mut s.ctx(), 1);
    MESSAGE_START.set(&mut s.ctx(), 2);
    assert_eq!(s.tick(), 7);
    MESSAGE_START.set(&mut s.ctx(), 1);
    assert_eq!(s.tick(), 0);
    let c = &mut s.ctx();
    assert_eq!([0, 1, 2, 3].map(|clan| player(clan).controller(c)), [1, 1, 1, 0]);
    assert_eq!([0, 1, 2].map(|clan| player(clan).net_id(c)), [50, 60, 70]);
    assert_eq!([0, 1, 2, 3].map(|clan| player(clan).clan(c)), [0, 1, 2, 3]);
    assert_eq!(LIST_OWNER.get(c), 1);
    assert_eq!(backings.map(|b| b.get(c)), [0; 3]);
    assert_eq!(blocks.map(|b| c.host().heap.size(b)), [None; 3], "given back");
}

#[test]
fn the_buttons_of_the_lobby() {
    let mut s = Stage::new("lobby", 7);
    LIST_LIMIT.set(&mut s.ctx(), 3);
    let cursor = |s: &mut Stage| GAMES_CURSOR.get(&s.ctx());
    for (zone, want) in [(7, 1), (7, 2), (7, 2), (6, 1)] {
        assert_eq!((s.click(zone), cursor(&mut s)), (7, want));
    }
    s.point(6, true, false);
    assert_eq!((s.tick(), cursor(&mut s)), (7, 1), "only when let go");
    MOUSE_VIEW_FLAG.set(&mut s.ctx(), 1);
    assert_eq!((s.tick(), cursor(&mut s)), (7, 0), "or with the other button");
    assert_eq!(s.click(4), 7);
    // In a session the choice is made.
    SELECTION_BYTE.set(&mut s.ctx(), 1);
    assert_eq!((s.click(7), cursor(&mut s)), (7, 0));
    GAMES_CURSOR.set(&mut s.ctx(), 2);
    assert_eq!((s.click(6), cursor(&mut s)), (7, 2));
    assert_eq!((s.click(8), SELECTION_BYTE.get(&s.ctx())), (2, 0));
}

/// A network where nothing works, though what is sent is kept: to whom and what.
struct Unplugged(Sent);

type Sent = Rc<RefCell<Vec<(u32, Vec<u8>)>>>;

impl Network for Unplugged {
    fn sessions(&self) -> Vec<SessionInfo> {
        vec![]
    }
    fn players(&self) -> Vec<(u32, String, bool)> {
        vec![]
    }
    fn send(&self, _from: u32, to: u32, data: &[u8]) {
        self.0.borrow_mut().push((to, data.to_vec()));
    }
}

/// A game that cannot be opened or joined switches the screen of the clan in a byte that the original
/// never set: only if that is the player, which does not happen in practice.
#[test]
fn a_failed_connection_leaves_the_lobby_as_it_is() {
    for screen in [6, 7] {
        let mut s = Stage::new(&format!("unplugged-{screen}"), screen);
        s.d.b.dplay.net = Box::new(Unplugged(Rc::default()));
        s.online();
        let byte = s.ctx().sp() - 4 - FRAME + UNSET;
        s.ctx().wr8(byte, 3);
        assert_eq!((s.click(5), SELECTION_BYTE.get(&s.ctx())), (screen, 0));
        LIST_OWNER.set(&mut s.ctx(), 3);
        assert_eq!((s.click(5), SELECTION_BYTE.get(&s.ctx())), (4, 0));
    }
}

// The game.

/// How often the computer's tick of each clan found nothing left of it.
fn idle(s: &mut Stage) -> [u32; 4] {
    let c = &s.ctx();
    [0, 1, 2, 3].map(|clan| ClanState::at(clan).idle_ticks(c) as u32)
}

#[test]
fn each_clan_is_moved_by_its_controller() {
    let mut s = Stage::new("controllers", GAME);
    // Nobody but the monsters.
    INFO_PANEL_ON.set(&mut s.ctx(), 1);
    assert_eq!((s.tick(), s.steps()), (GAME, 1));
    assert_eq!((idle(&mut s), INFO_PANEL_ON.get(&s.ctx())), ([0; 4], 1));
    let c = &mut s.ctx();
    assert_eq!((WAVES_STARTED.get(c), COMMAND_OWNER.get(c)), (1, HUMAN));
    // The player's own input, and two computer clans.
    player(HUMAN as u32).set_controller(c, 1);
    player(AI as u32).set_controller(c, 2);
    player(3).set_controller(c, 2);
    assert_eq!((s.tick(), s.steps()), (GAME, 2));
    assert_eq!((idle(&mut s), INFO_PANEL_ON.get(&s.ctx())), ([0, 0, 1, 1], 0));
    // Another person: no input, and nothing to wait for without a session.
    let c = &mut s.ctx();
    INFO_PANEL_ON.set(c, 1);
    LIST_OWNER.set(c, OTHER);
    s.tick();
    let c = &mut s.ctx();
    assert_eq!((INFO_PANEL_ON.get(c), COMMAND_OWNER.get(c)), (1, OTHER));
    // The player watches a computer clan.
    LIST_OWNER.set(c, AI);
    s.tick();
    assert_eq!((idle(&mut s), INFO_PANEL_ON.get(&s.ctx())), ([0, 0, 3, 3], 0));
}

#[test]
fn a_network_game_has_no_monsters_and_sends_the_players_command() {
    let mut s = Stage::new("network", GAME);
    s.online();
    let c = &mut s.ctx();
    assert_eq!(lobby::host_game(c), 1);
    SELECTION_BYTE.set(c, 1);
    let ready = |s: &mut Stage| s.ctx().rd32(RECORDS + 0xc);
    s.tick();
    assert_eq!((WAVES_STARTED.get(&s.ctx()), s.steps(), ready(&mut s)), (0, 1, 1));
    // Another clan's command comes over the network, and is awaited.
    let c = &mut s.ctx();
    player(1).set_controller(c, 1);
    player(1).set_net_id(c, 70);
    REMOTE_COUNT.set(c, 2);
    REMOTE_IDS.set(c, 1, 70);
    REMOTE_HANDLES.set(c, 1, 0x700);
    let mut data = vec![0; 16];
    data[0xc] = 1;
    data[0xa] = 0x55;
    s.d.b.dplay.queue.push_back(Packet { from: 0x700, to: 0, data });
    room_for_messages(&mut s);
    assert_eq!((s.tick(), s.steps()), (GAME, 2));
    let c = &mut s.ctx();
    assert_eq!((RECORD_RECEIVED.get(c, 1), c.rd8(RECORDS + 0x4a)), (1, 0x55));
    // The session is lost: back to the menu, and no more of the game (fix C15).
    s.d.b.dplay.queue.push_back(Packet::session_lost());
    assert_eq!((s.tick(), s.steps()), (2, 2));
}

/// Fix C51: the gate a player clicks is named in the record sent, and turned by whoever gets the record.
#[test]
fn a_gate_is_clicked_over_the_network() {
    use crate::layout::buildings::Building;
    use crate::layout::map::{TERRAIN_MARKERS, TILE_CLASS_PTR, TILE_OCCUPANT_PTR};
    const GATE: u32 = 7;
    let game = |profile: Profile| {
        let mut s = Stage::new("gate", GAME);
        s.d.b.rules = profile.into();
        s.online();
        let c = &mut s.ctx();
        assert_eq!(lobby::host_game(c), 1);
        SELECTION_BYTE.set(c, 1);
        TERRAIN_MARKERS.set(c, 1, 0xfd);
        let gate = Building::at(GATE);
        // `at_view_origin` looks at the state of the building numbered as the clan.
        Building::at(HUMAN as u32).set_state(c, 5);
        gate.set_state(c, 5);
        gate.set_kind(c, 0xc);
        gate.set_owner(c, HUMAN);
        gate.set_tile(c, 0x0808);
        c.wr8(TILE_CLASS_PTR.get(c) + 0x0808, 0xfd);
        c.wr16(TILE_OCCUPANT_PTR.get(c) + 0x0808 * 2, 0x8000 | (GATE as u16) << 5);
        s
    };
    // Here: the click goes into the record.
    let mut s = game(Profile::Fixed);
    let c = &mut s.ctx();
    for (at, v) in [(VIEW_X, 8), (VIEW_Y, 8), (SCROLL_X, 3), (SCROLL_Y, 3)] {
        at.set(c, v);
    }
    CLICK_FLAG.set(c, 1);
    multiplayer::note_gate(c, HUMAN);
    assert_eq!(c.rd16(RECORDS + 0xa), GATE as u16 + 1);
    CLICK_FLAG.set(c, 0);
    multiplayer::note_gate(c, HUMAN);
    assert_eq!(c.rd16(RECORDS + 0xa), 0);
    // There: the record turns the gate, once.
    c.wr16(RECORDS + 0xa, GATE as u16 + 1);
    multiplayer::run_gate(c, HUMAN);
    multiplayer::run_gate(c, HUMAN);
    assert_eq!((Building::at(GATE).level(c), c.rd16(RECORDS + 0xa)), (1, 0));
    // A tick of the game does so for every clan, under the original rules for none.
    for (profile, word) in [(Profile::Fixed, 0), (Profile::Original, GATE as u16 + 1)] {
        let mut s = game(profile);
        for clan in 0..4 {
            s.ctx().wr16(RECORDS + clan * 0x40 + 0xa, GATE as u16 + 1);
        }
        s.tick();
        let words = [0, 1, 2, 3].map(|clan| s.ctx().rd16(RECORDS + clan * 0x40 + 0xa));
        assert_eq!(words, [word; 4], "{profile:?}");
    }
}

/// Fix C54: a step of the game ends the rally points of buildings that are gone, and only those.
#[test]
fn a_step_ends_the_rally_points_of_buildings_that_are_gone() {
    use crate::buildings::rally::{Rally, Target};
    use crate::layout::buildings::Building;
    let mut s = Stage::new("rally", GAME);
    let c = &mut s.ctx();
    let b = Building::at(7);
    b.set_state(c, 5);
    b.set_kind(c, 1);
    b.set_owner(c, OTHER);
    // A player elsewhere: the one here would need a map to click on.
    player(OTHER as u32).set_controller(c, 1);
    b.set_tile(c, 0x0808);
    let point = |building| Rally { building, clan: OTHER, target: Target::Tile(0x0a0a) };
    c.state_mut().extra.rally = vec![point(6), point(7), point(8)];
    s.tick();
    assert_eq!(s.ctx().state().extra.rally, [point(7)]);
    // Nobody in it: the point stays (P6-80).
    b.set_owner(&mut s.ctx(), 200);
    s.tick();
    assert_eq!(s.ctx().state().extra.rally, [point(7)]);
}

/// Fix C56: a step of the game has a free building take the next order of its queue.
#[test]
fn a_step_starts_what_waits_in_a_queue() {
    use crate::buildings::queue::Queue;
    use crate::layout::buildings::Building;
    let mut s = Stage::new("queue", GAME);
    s.d.b.rules = Profile::Fixed.into();
    let c = &mut s.ctx();
    player(OTHER as u32).set_controller(c, 1);
    let b = Building::at(7);
    b.set_state(c, 5);
    b.set_kind(c, 1);
    b.set_owner(c, OTHER);
    b.set_tile(c, 0x0808);
    // Another clan's: the queue goes.
    let queue = |clan| Queue { clan, kind: 1, units: vec![2], last: None, repeat: false };
    c.state_mut().extra.queues = vec![queue(OTHER), queue(3)];
    s.tick();
    assert_eq!(s.ctx().state().extra.queues, [queue(OTHER)], "nobody inside: it waits");
}

/// Room for what arrives.
fn room_for_messages(s: &mut Stage) {
    use crate::layout::multiplayer::{INCOMING_BUFFER, INCOMING_SIZE};
    let c = &mut s.ctx();
    let block = memory::alloc_locked(c, 0x200);
    INCOMING_BUFFER.set(c, block);
    INCOMING_SIZE.set(c, 0x200);
}

#[test]
fn the_host_runs_the_computer_clans_for_all() {
    let mut s = Stage::new("computers", GAME);
    let c = &mut s.ctx();
    SELECTION_BYTE.set(c, 1);
    player(3).set_controller(c, 2);
    s.d.b.ai_tick = Some(AiTick::Record);
    s.tick();
    assert_eq!((idle(&mut s), &s.d.b.ai_ended[..]), ([0, 0, 0, 1], &[3][..]));
    // Another machine only shows what is meant for its player.
    s.d.b.ai_tick = Some(AiTick::Applied);
    let notice = |clan, kind, slots| AiNotice { clan, kind, value: 0x100 + kind as u16, slots };
    s.d.b.ai_notices = vec![notice(OTHER, 1, true), notice(HUMAN, 2, false)];
    SLOT_LAST.set(&mut s.ctx(), 0);
    s.tick();
    assert_eq!((idle(&mut s), &s.d.b.ai_ended[..]), ([0, 0, 0, 1], &[3][..]));
    let c = &mut s.ctx();
    assert_eq!((said(c), SLOT_LAST.get(c)), (vec![(2, 0x102)], 0));
    s.d.b.ai_notices = vec![notice(HUMAN, 3, true)];
    s.tick();
    let c = &mut s.ctx();
    assert_eq!(said(c), [(2, 0x102), (3, 0x103)]);
    assert_ne!(SLOT_LAST.get(c), 0, "the zones are made again");
}

#[test]
fn escape_pauses_the_game() {
    let mut s = Stage::new("escape", GAME);
    player(0).set_controller(&mut s.ctx(), 1);
    assert_eq!((s.press(VK_ESCAPE), s.steps()), (0x10, 0));
}

#[test]
fn one_of_two_tracks_plays_during_the_game() {
    let mut s = Stage::new("music", GAME);
    for name in ["TRACK02.RAW", "TRACK03.RAW"] {
        s.d.put(name, &[0; 0x2000]);
    }
    let c = &mut s.ctx();
    CD_OPEN.set(c, 1);
    SHAKE_INDEX.set(c, 7);
    SHAKE_TABLE.set(c, 7, 4);
    SHAKE_TABLE.set(c, 8, 5);
    s.tick();
    let c = &mut s.ctx();
    assert_eq!((CD_PLAYING.get(c), CD_TRACK_NUMBER.get(c), SHAKE_INDEX.get(c)), (1, 2, 8));
    s.tick();
    assert_eq!(CD_TRACK_NUMBER.get(&s.ctx()), 2, "to its end");
    let c = &mut s.ctx();
    CD_PLAYING.set(c, 0);
    s.tick();
    assert_eq!(CD_TRACK_NUMBER.get(&s.ctx()), 3);
}

/// Something in every part of the game that a step changes. The state of these parts.
#[test]
fn a_step_moves_everything_on() {
    let mut s = Stage::new("step", GAME);
    let c = &mut s.ctx();
    TICK_COUNTER.set(c, 2000);
    messages::push(c, 1, 1);
    let view = |c: &Ctx| (VIEW_X.get(c) + 2) as u32 | (VIEW_Y.get(c) as u32 + 3) << 8;
    VIEW_X.set(c, 5);
    VIEW_Y.set(c, 6);
    let (inside, outside) = (view(c), 0x3030);
    c.wr16(TILE_IMAGES_PTR.get(c) + inside * 2, 0x255);
    for tile in [inside, outside] {
        // Something that burns: its picture goes on with every other tick.
        c.wr8(TILE_CLASS_PTR.get(c) + tile, 0x17);
    }
    Projectile::at(0).set_byte_1(c, 1);
    put(c, 3, HUMAN, 5, 0x0505);
    put(c, 4, AI, 5, 0x0506);
    item(0, 0).set_effect(c, 0xff);
    BYTE_4DFB50.set(c, 1);
    pair_flag_of(1, 2).set_ticks(c, 5);
    hostile_acts(1, 2).set_count(c, 1);
    stock_of(0, 0).set_amount(c, 1000);
    // A barter with clan 1 that is ready to be made.
    PARTNER.set(c, 0, 1);
    FLAG_4E2E7C.set(c, 1, 3);
    WORD_4E2938.set(c, 1, 0x11);
    RATIO.set(c, 1, 100);
    c.wr16(BARTER_PERIOD, 1000);
    crate::hud::view_marks::SLOT_ROW_MODE.set(c, 7);
    assert_eq!((s.tick(), s.steps()), (GAME, 1));
    let c = &mut s.ctx();
    assert_eq!(Message::at(0).timer(c), MSG_DELAY - 1);
    assert_eq!(crate::hud::view_marks::SLOT_ROW_MODE.get(c), 0xff, "nothing is selected");
    assert_eq!(Projectile::at(0).byte_1(c), 0);
    assert_eq!((HUMAN_UNITS_ALIVE.get(c), OTHER_UNITS_ALIVE.get(c)), (1, 1));
    assert_eq!(BYTE_4DFB50.get(c), 0, "the buildings");
    assert_eq!(ResearchState::at(0).area(c), 1, "an area without items is left");
    assert_eq!((pair_flag_of(1, 2).ticks(c), hostile_acts(1, 2).count(c)), (4, 0));
    assert_eq!((PERIODIC_FLAG.get(c), c.rd16(SPREAD_ROW)), (1, 1), "the row after 0");
    assert_ne!(stock_of(0, 0).shown_bits(c), 0, "the digits of the stock start to turn");
    assert_eq!((said(c)[1], FLAG_4E2E7C.get(c, 1)), ((0x21, 0x25a), 0), "the barter is agreed, then made");
    assert_eq!(c.rd16(TILE_IMAGES_PTR.get(c) + inside * 2), 0x251);
    let burning = |c: &Ctx| [inside, outside].map(|t| c.rd8(TILE_AUX_PTR.get(c) + t));
    assert_eq!(burning(c), [1, 0], "what is seen");
    // On the network all machines have to agree.
    SELECTION_BYTE.set(c, 1);
    s.tick();
    assert_eq!(burning(&s.ctx()), [2, 1]);
    // With fix C51 on the pictures of all tiles too, not only of those a player looks at.
    let edges = |s: &mut Stage| {
        let c = &mut s.ctx();
        for t in [inside, outside] {
            c.wr16(TILE_IMAGES_PTR.get(c) + t * 2, 0x255);
        }
        s.tick();
        let c = &s.ctx();
        [inside, outside].map(|t| c.rd16(TILE_IMAGES_PTR.get(c) + t * 2))
    };
    assert_eq!(edges(&mut s), [0x251, 0x255]);
    s.d.b.rules = Profile::Fixed.into();
    assert_eq!(edges(&mut s), [0x251, 0x251]);
    SELECTION_BYTE.set(&mut s.ctx(), 0);
    assert_eq!(edges(&mut s), [0x251, 0x255], "alone it is as in the original");
}

const BARTER_PERIOD: u32 = 0x496f92;
/// The next row of the map where plants spread.
const SPREAD_ROW: u32 = 0x4973e8;

#[test]
fn a_mission_is_won_a_hundred_ticks_after_its_objectives() {
    let mut s = Stage::new("objectives", GAME);
    let c = &mut s.ctx();
    CAMPAIGN_MISSION.set(c, 5);
    // (without a human unit any mission is over)
    put(c, 3, HUMAN, 5, 0x0505);
    for i in 1..10 {
        Objective::at(i).set_kind(c, 0xff);
    }
    let o = Objective::at(0);
    o.set_kind(c, 0);
    o.set_value(c, 50);
    for kind in 0..4 {
        stock_of(0, kind).set_amount(c, 49);
    }
    s.tick();
    let c = &mut s.ctx();
    assert_eq!((OBJECTIVES_MET.get(c), DONE_TICKS.get(c), said(c)), (0, 0, vec![]));
    for kind in 0..4 {
        stock_of(0, kind).set_amount(c, 50);
    }
    // A network game has no objectives.
    SELECTION_BYTE.set(c, 1);
    s.tick();
    assert_eq!(DONE_TICKS.get(&s.ctx()), 0);
    SELECTION_BYTE.set(&mut s.ctx(), 0);
    s.tick();
    let c = &mut s.ctx();
    assert_eq!((OBJECTIVES_MET.get(c), DONE_TICKS.get(c), said(c)), (1, 1, vec![]));
    // Mission 6 alone is announced, once.
    CAMPAIGN_MISSION.set(c, 6);
    DONE_TICKS.set(c, 0);
    s.tick();
    s.tick();
    let c = &mut s.ctx();
    assert_eq!((OBJECTIVES_MET.get(c), DONE_TICKS.get(c), said(c)), (1, 2, vec![(0xa, 0x1f4)]));
    DONE_TICKS.set(c, 98);
    // A sound that goes on until then.
    let (channel, slot) = (Channel::at(0), RECORDS + 0x200);
    channel.set_used(c, 3);
    channel.set_index_ptr(c, slot);
    c.wr32(slot, 5);
    assert_eq!((s.tick(), s.ctx().rd32(slot)), (GAME, 5));
    assert_eq!((s.tick(), s.ctx().rd32(slot)), (0x13, u32::MAX));
}
