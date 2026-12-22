//! Switching screens ([`super::change::set_screen`]) and what the menu buttons do
//! ([`crate::menu::choose`]), on the game of [`Stage`].

use super::change::set_screen;
use crate::ai::test_world::{HUMAN, OTHER};
use crate::layout::map::VIEW_LIMIT_0;
use crate::layout::misc::{
    CURSOR_SHOWN, LIST_COUNT, RECORD_64, RECORD_68, SCROLL_KEPT, SELECTION_BYTE, SLOT_LAST, WIDE_MENUS,
};
use crate::layout::multiplayer::{
    COMPUTER_NAME, LIST_CURSOR as GAMES_CURSOR, LIST_FONT_ENTRY, LIST_FONT_HIGHLIGHT, LIST_FONT_TITLE, LIST_HIGHLIGHT,
    LIST_TEXTS, LIST_TITLE, LOBBY_COUNT, PANEL_BACKING, PLAYER_NAME, PROVIDER_COUNT, PROVIDER_NAME_SLOT,
    PROVIDER_NAMES, STRIP_BACKING, TITLE_BACKING,
};
use crate::layout::objectives::{DONE_TICKS, VICTORY_FLAG};
use crate::layout::players::player;
use crate::layout::research::ResearchState;
use crate::layout::sound::{CD_OPEN, CD_PLAYING, CD_TRACK_NUMBER};
use crate::layout::sprites::{DEFAULT_TABLE_DIRTY, TINT_COLOURS};
use crate::layout::units::LIST_OWNER;
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE, VIEW_OFFSET_BYTE};
use crate::layout::{CAMPAIGN_MISSION, SCREEN_ID, TICK_COUNTER};
use crate::port::{Ctx, Mem};
use crate::savefile::file_tests::put_str;
use crate::savegame::tests::TEXTS;
use crate::tick::screen_tests::Stage;

/// Where the file names of the screens' graphics are.
const MENU_CMP: u32 = 0x494ac5;
const INVENTE_CMP: u32 = 0x494a76;

/// A block file of one block of `bytes`.
fn block_file(bytes: &[u8]) -> Vec<u8> {
    let mut file = vec![1, 0, 1, 0, 1, 0];
    file.extend((bytes.len() as u32).to_le_bytes());
    file.extend(bytes);
    file
}

fn switch(s: &mut Stage, new: u8) {
    set_screen(&mut s.ctx(), HUMAN, new);
    assert_eq!(SCREEN_ID.get(&s.ctx()), new);
}

/// The entries of the menu list, as the numbers of the table texts they are.
fn texts(ctx: &Ctx) -> Vec<u32> {
    let table: Vec<u32> = (0..0x100).map(|i| ctx.rd32(TEXTS + i * 4)).collect();
    (0..LIST_COUNT.get(ctx) as u32)
        .map(|i| table.iter().position(|&t| t == ctx.rd32(LIST_TEXTS + 4 * i)).unwrap() as u32)
        .collect()
}

fn title(ctx: &Ctx) -> u32 {
    LIST_TITLE.get(ctx)
}

fn text(ctx: &Ctx, n: u32) -> u32 {
    ctx.rd32(TEXTS + n * 4)
}

#[test]
fn only_the_list_owner_switches_and_only_to_another_screen() {
    let mut s = Stage::new("owner", 2);
    LIST_COUNT.set(&mut s.ctx(), 9);
    set_screen(&mut s.ctx(), OTHER, 3);
    set_screen(&mut s.ctx(), HUMAN, 2);
    let c = &s.ctx();
    assert_eq!((SCREEN_ID.get(c), LIST_COUNT.get(c)), (2, 9));
}

#[test]
fn the_menus_build_their_lists() {
    let mut s = Stage::new("lists", 0x12);
    switch(&mut s, 2);
    let c = &s.ctx();
    assert_eq!(texts(c), [0x20, 0x21, 0x22, 0x23, 0x24]);
    assert_eq!(title(c), text(c, 0x1f));
    assert_eq!((LIST_FONT_TITLE.get(c), LIST_FONT_ENTRY.get(c), LIST_FONT_HIGHLIGHT.get(c)), (5, 1, 2));
    assert_eq!(LIST_HIGHLIGHT.get(c), 0);
    switch(&mut s, 3);
    assert_eq!(texts(&s.ctx()), [0x25, 0x26]);
    switch(&mut s, 5);
    let c = &s.ctx();
    assert_eq!((texts(c), title(c)), (vec![0x76, 0x77], 0x49_4ae3));
    switch(&mut s, 0x10);
    assert_eq!(texts(&s.ctx()), [5, 6, 0xa, 0x14, 0xb, 0xc]);
    // A screen with no list empties it.
    switch(&mut s, 1);
    let c = &s.ctx();
    assert_eq!((LIST_COUNT.get(c), title(c)), (0, 0));
}

#[test]
fn a_new_game_starts_over_with_the_research_and_the_players() {
    let mut s = Stage::new("new-game", 3);
    let c = &mut s.ctx();
    LIST_OWNER.set(c, 3);
    player(c, 1).set_controller(c, 0);
    set_screen(c, 3, 2);
    assert_eq!((LIST_OWNER.get(c), player(c, 0).controller(c), player(c, 1).controller(c)), (0, 1, 2));
}

#[test]
fn the_network_providers_are_listed_by_name() {
    let mut s = Stage::new("providers", 3);
    switch(&mut s, 4);
    let c = &s.ctx();
    let n = PROVIDER_COUNT.get(c) as u32;
    assert_ne!(n, 0);
    assert_eq!(LIST_COUNT.get(c) as u32, n);
    for i in 0..n {
        assert_eq!(c.rd32(LIST_TEXTS + 4 * i), PROVIDER_NAMES + PROVIDER_NAME_SLOT * i);
    }
    assert_eq!(title(c), text(c, 0x75));
}

#[test]
fn the_slot_menus_list_the_names_of_the_saved_games() {
    for screen in [0xc, 0xd, 0xe] {
        let mut s = Stage::new(&format!("slots-{screen}"), 0x12);
        switch(&mut s, screen);
        let c = &mut s.ctx();
        let n = crate::campaign::slot_count(c) as u32;
        assert_eq!(LIST_COUNT.get(c) as u32, n);
        for i in 0..n {
            let name = crate::campaign::slot_name(c, i as u8);
            assert_eq!(c.rd32(LIST_TEXTS + 4 * i), name);
        }
        assert_eq!(title(c), text(c, 0x1f));
        assert_eq!(LIST_FONT_HIGHLIGHT.get(c), 2);
    }
}

#[test]
fn the_menus_widen_the_screen_and_load_their_graphics_once() {
    let mut s = Stage::new("widen", 0x12);
    s.d.put("MENU.CMP", &block_file(b"menu"));
    let c = &mut s.ctx();
    put_str(c, MENU_CMP, "\\MENU.CMP");
    crate::screen::switch_mode(c, 1, 0);
    assert_eq!(VIEW_LIMIT_0.get(c), 0x280);
    switch(&mut s, 2);
    let c = &s.ctx();
    assert_eq!((VIEW_LIMIT_0.get(c), WIDE_MENUS.get(c)), (0x320, 1));
    let graphics = RECORD_68.get(c);
    assert_ne!(graphics, 0);
    assert_eq!(c.rd16(graphics), 1);
    // They stay for the next menu.
    switch(&mut s, 3);
    assert_eq!(RECORD_68.get(&s.ctx()), graphics);
    // And are given back when the game starts, which also leaves the wide screen.
    switch(&mut s, 0x12);
    let c = &mut s.ctx();
    assert_eq!((RECORD_68.get(c), WIDE_MENUS.get(c), VIEW_LIMIT_0.get(c)), (0, 0, 0x280));
    assert_eq!(c.host().heap.size(graphics), None);
}

#[test]
fn the_game_plays_a_track_of_the_cd_by_chance() {
    for (value, track) in [(0, 2), (1, 3), (6, 2), (7, 3)] {
        let mut s = Stage::new(&format!("track-{value}"), 2);
        for name in ["TRACK02.RAW", "TRACK03.RAW"] {
            s.d.put(name, &[0; 0x2000]);
        }
        let c = &mut s.ctx();
        CD_OPEN.set(c, 1);
        SHAKE_INDEX.set(c, 5);
        SHAKE_TABLE.set(c, 5, value);
        switch(&mut s, 0x12);
        let c = &s.ctx();
        assert_eq!((CD_TRACK_NUMBER.get(c), SHAKE_INDEX.get(c)), (track, 6), "{value}");
    }
}

#[test]
fn a_menu_stops_the_cd() {
    let mut s = Stage::new("cd-stop", 0x12);
    let c = &mut s.ctx();
    CD_OPEN.set(c, 1);
    CD_PLAYING.set(c, 1);
    switch(&mut s, 2);
    assert_eq!(CD_PLAYING.get(&s.ctx()), 0);
}

#[test]
fn the_scroll_of_the_game_is_put_away_in_the_menus() {
    let mut s = Stage::new("scroll", 0x12);
    VIEW_OFFSET_BYTE.set(&mut s.ctx(), 0xfe);
    switch(&mut s, 0x10);
    let c = &s.ctx();
    assert_eq!((VIEW_OFFSET_BYTE.get(c), SCROLL_KEPT.get(c)), (0, 0xfffe));
    switch(&mut s, 0x12);
    assert_eq!(VIEW_OFFSET_BYTE.get(&s.ctx()), 0xfe);
}

#[test]
fn leaving_the_lobby_frees_its_backing_stores() {
    for lobby in [6, 7] {
        let mut s = Stage::new(&format!("lobby-{lobby}"), 3);
        // Joining asks the network for the sessions.
        s.online();
        // What goes between the user's and the computer's name.
        put_str(&mut s.ctx(), 0x49_4ab5, "-");
        switch(&mut s, lobby);
        let c = &mut s.ctx();
        let blocks = [TITLE_BACKING.get(c), PANEL_BACKING.get(c), STRIP_BACKING.get(c)];
        let size = |c: &mut Ctx, p| c.host().heap.size(p);
        assert_eq!(blocks.map(|p| size(c, p)), [Some(0x1750), Some(0x4600), Some(0x560)]);
        assert_eq!(c.host_cstr(PLAYER_NAME), "player-RISING");
        assert_eq!(c.host_cstr(COMPUTER_NAME), "RISING");
        assert_eq!((GAMES_CURSOR.get(c), LOBBY_COUNT.get(c)), (0, 0));
        assert_ne!(SLOT_LAST.get(c), 0);
        switch(&mut s, 2);
        let c = &mut s.ctx();
        assert_eq!(blocks.map(|p| size(c, p)), [None; 3]);
        assert_eq!([TITLE_BACKING.get(c), PANEL_BACKING.get(c), STRIP_BACKING.get(c)], [0; 3]);
    }
}

#[test]
fn the_cursor_is_hidden_after_the_screens_that_show_it() {
    // (the host does not show whether the cursor is visible; the flag is left as it was)
    let mut s = Stage::new("cursor", 0xa);
    switch(&mut s, 2);
    SCREEN_ID.set(&mut s.ctx(), 0x12);
    CURSOR_SHOWN.set(&mut s.ctx(), 0);
    switch(&mut s, 0x10);
    assert_eq!(CURSOR_SHOWN.get(&s.ctx()), 0);
}

#[test]
fn the_research_page_restores_and_draws_the_levels_of_the_owner() {
    let mut s = Stage::new("page", 0x10);
    s.d.put("INV.CMP", &block_file(b"inv"));
    let c = &mut s.ctx();
    put_str(c, INVENTE_CMP, "\\INV.CMP");
    put_str(c, 0x49_4a8c, "%");
    for (i, d) in (0..).zip(b"0123456789") {
        c.wr8(crate::crt::string::UTOA_DIGITS + i, *d);
    }
    // The colour of the clan's bars.
    c.wr8(TINT_COLOURS, 0x77);
    VICTORY_FLAG.set(c, 1);
    let state = ResearchState::at(0);
    for (offset, level) in [(0, 2), (1, 3), (2, 25), (3, 0)] {
        state.set_level(c, offset, level);
    }
    state.set_area(c, 1);
    for i in 0..30 {
        for area in 0..4 {
            crate::layout::research::item(area, i).set_cost(c, 200);
        }
    }
    switch(&mut s, 0x17);
    let c = &mut s.ctx();
    assert_eq!(VICTORY_FLAG.get(c), 0);
    assert_ne!(RECORD_64.get(c), 0);
    // The percentage is left on the stack.
    let text = c.sp() - 0x50;
    assert_eq!(c.host_cstr(text), "0%");
    // One block of 5 by 11 per level, 15 apart upwards, at most 20; the second and third swapped.
    let screen = crate::video::lock_back(c);
    let lit = |c: &Ctx, column: u32| {
        let x = 0x1ba + 0x67 * column + 2;
        (0..28).filter(|k| c.rd8(screen + (0x1ae - 0xf * k) * 0x320 + x) == 0x77).count()
    };
    assert_eq!([0, 1, 2, 3].map(|col| lit(c, col)), [2, 20, 3, 0]);
    // The rows above and below a block are not painted.
    let at = |c: &Ctx, x: u32, y: u32| c.rd8(screen + y * 0x320 + x);
    assert_eq!(
        (at(c, 0x1ba, 0x1a9), at(c, 0x1be, 0x1b3), at(c, 0x1ba, 0x1a8), at(c, 0x1bf, 0x1a9)),
        (0x77, 0x77, 0, 0)
    );
}

#[test]
fn a_page_of_the_research_without_a_cost_is_the_original_divide_error() {
    let mut s = Stage::new("divide", 0x10);
    let c = &mut s.ctx();
    for area in 0..4 {
        for i in 0..30 {
            crate::layout::research::item(area, i).set_cost(c, 0);
        }
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| set_screen(c, HUMAN, 0x17)));
    let e = r.unwrap_err();
    let message = e.downcast_ref::<String>().map(String::as_str).or_else(|| e.downcast_ref::<&str>().copied());
    assert_eq!(message, Some("divide error at 0x4687b2"));
}

#[test]
fn the_end_of_the_campaign_is_a_wide_screen() {
    let mut s = Stage::new("end", 0x12);
    crate::screen::switch_mode(&mut s.ctx(), 1, 0);
    switch(&mut s, 0x13);
    let c = &s.ctx();
    assert_eq!((VIEW_LIMIT_0.get(c), WIDE_MENUS.get(c), LIST_COUNT.get(c)), (0x320, 1, 0));
}

#[test]
fn the_intro_screen_sets_up_nothing() {
    let mut s = Stage::new("intro", 2);
    LIST_COUNT.set(&mut s.ctx(), 4);
    WIDE_MENUS.set(&mut s.ctx(), 0);
    switch(&mut s, 1);
    let c = &s.ctx();
    assert_eq!((RECORD_68.get(c), WIDE_MENUS.get(c), LIST_COUNT.get(c)), (0, 0, 0));
}

#[test]
fn the_credits_open_and_give_the_menu_graphics_back() {
    let mut s = Stage::new("credits-open", 2);
    s.d.put("MENU.CMP", &block_file(b"menu"));
    let c = &mut s.ctx();
    put_str(c, MENU_CMP, "\\MENU.CMP");
    set_screen(c, HUMAN, 3);
    assert_ne!(RECORD_68.get(c), 0);
    set_screen(c, HUMAN, 0xa);
    assert_eq!(RECORD_68.get(c), 0);
}

fn choose(s: &mut Stage, screen: u8, index: u16) -> u8 {
    let owner = LIST_OWNER.get(&s.ctx());
    SCREEN_ID.set(&mut s.ctx(), screen);
    crate::menu::choose(&mut s.ctx(), owner, screen, index);
    SCREEN_ID.get(&s.ctx())
}

#[test]
fn the_main_menu_leads_to_its_five_screens() {
    let mut s = Stage::new("main-menu", 2);
    for (index, screen) in [(0, 3), (1, 4), (2, 1), (3, 0xa), (4, 0x15), (5, 2)] {
        assert_eq!(choose(&mut s, 2, index), screen, "entry {index}");
    }
}

#[test]
fn one_player_starts_a_campaign_or_loads_a_game() {
    for (index, screen) in [(0, 0x11), (1, 0xd), (2, 3)] {
        let mut s = Stage::new(&format!("campaign-{index}"), 3);
        let c = &mut s.ctx();
        CAMPAIGN_MISSION.set(c, 7);
        // The second entry takes the owner the campaign set; the first the one given.
        LIST_OWNER.set(c, if index == 0 { 0 } else { 2 });
        SELECTION_BYTE.set(c, 1);
        DEFAULT_TABLE_DIRTY.set(c, 0);
        assert_eq!(choose(&mut s, 3, index), screen);
        let c = &s.ctx();
        assert_eq!(SELECTION_BYTE.get(c), 0);
        if index < 2 {
            assert_eq!((CAMPAIGN_MISSION.get(c), LIST_OWNER.get(c), DEFAULT_TABLE_DIRTY.get(c)), (1, 0, 1));
            assert_eq!([0, 1, 2, 3].map(|clan| player(c, clan).controller(c)), [1, 2, 2, 2]);
        } else {
            assert_eq!((CAMPAIGN_MISSION.get(c), LIST_OWNER.get(c)), (7, 2));
        }
    }
}

#[test]
fn a_provider_that_opens_leads_to_host_or_join() {
    let mut s = Stage::new("choose-net", 4);
    switch(&mut s, 2);
    switch(&mut s, 4);
    assert_eq!(choose(&mut s, 4, 9), 4, "no such provider");
    assert_eq!(SELECTION_BYTE.get(&s.ctx()), 0);
    assert_eq!(choose(&mut s, 4, 0), 5);
    assert_eq!(SELECTION_BYTE.get(&s.ctx()), 1);
    assert_eq!(choose(&mut s, 5, 0), 6);
    assert_eq!(choose(&mut s, 5, 1), 7);
    assert_eq!(choose(&mut s, 5, 2), 5);
}

#[test]
fn two_screens_lead_back_to_the_main_menu_from_any_button() {
    let mut s = Stage::new("back", 0xa);
    for (screen, index) in [(0xa, 0), (0xa, 3), (0xf, 0), (0xf, 7)] {
        assert_eq!(choose(&mut s, screen, index), 2, "{screen:#x} {index}");
    }
    assert_eq!(choose(&mut s, 0x12, 0), 0x12, "a screen without buttons");
}

#[test]
fn the_pause_menu_does_only_quit_in_a_network_game() {
    let entries = [(0, 0xc), (1, 0xe), (2, 0x17), (4, 0x11)];
    for (network, keeps) in [(0, false), (1, true)] {
        let mut s = Stage::new(&format!("pause-{network}"), 0x10);
        let c = &mut s.ctx();
        ResearchState::at(0).set_area(c, 0);
        for area in 0..4 {
            for i in 0..30 {
                crate::layout::research::item(area, i).set_cost(c, 100);
            }
        }
        for (index, screen) in entries {
            SELECTION_BYTE.set(&mut s.ctx(), network);
            assert_eq!(choose(&mut s, 0x10, index), if keeps { 0x10 } else { screen }, "{index}");
        }
        SELECTION_BYTE.set(&mut s.ctx(), network);
        assert_eq!(choose(&mut s, 0x10, 3), 2, "quitting always works");
        DEFAULT_TABLE_DIRTY.set(&mut s.ctx(), 0);
        assert_eq!(choose(&mut s, 0x10, 5), 0x12);
        assert_eq!(DEFAULT_TABLE_DIRTY.get(&s.ctx()), 1);
    }
}

#[test]
fn a_game_is_saved_and_loaded_from_the_slots() {
    let mut s = Stage::new("save-load", 0xe);
    TICK_COUNTER.set(&mut s.ctx(), 100);
    // Nothing saved yet: the slot does nothing.
    for screen in [0xc, 0xd] {
        assert_eq!(choose(&mut s, screen, 0), screen);
    }
    assert_eq!(TICK_COUNTER.get(&s.ctx()), 100);
    DEFAULT_TABLE_DIRTY.set(&mut s.ctx(), 0);
    assert_eq!(choose(&mut s, 0xe, 0), 0x12);
    assert_eq!(DEFAULT_TABLE_DIRTY.get(&s.ctx()), 1);
    for screen in [0xc, 0xd] {
        TICK_COUNTER.set(&mut s.ctx(), 555);
        DONE_TICKS.set(&mut s.ctx(), 9);
        DEFAULT_TABLE_DIRTY.set(&mut s.ctx(), 0);
        assert_eq!(choose(&mut s, screen, 0), 0x12);
        let c = &s.ctx();
        assert_eq!(TICK_COUNTER.get(c), 100, "screen {screen:#x}");
        assert_eq!(DEFAULT_TABLE_DIRTY.get(c), 1);
        // From the menu the mission starts afresh.
        assert_eq!(DONE_TICKS.get(c), if screen == 0xd { 0 } else { 9 });
    }
}
