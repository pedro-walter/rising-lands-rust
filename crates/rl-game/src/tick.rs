//! One tick of the game: what the screen shown does with the mouse and the keys and, on the game
//! screen, a step of everything on the map.

use crate::hud::view_marks;
use crate::layout::map::{SCROLL_FLAG, SCROLL_X, SCROLL_Y, VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::misc::{
    ANIM_TICK, GAUGE_BY_MINIMAP, MOUSE_VIEW_FLAG, PALETTE_ARG, POINTER_BASE, POINTER_ZONE, SELECTION_BYTE,
};
use crate::layout::multiplayer::{LOBBY_COUNT, PANEL_BACKING, STRIP_BACKING, TITLE_BACKING};
use crate::layout::objectives::{DONE_TICKS, OBJECTIVES_MET};
use crate::layout::sound::{CD_DRIVE, CD_PLAYING};
use crate::layout::sprites::POINT_DRIFT;
use crate::layout::trade::{CLICK_FLAG, CLICK_RESET_BYTE};
use crate::layout::units::LIST_OWNER;
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::layout::{SCREEN_ID, TICK_COUNTER};
use crate::misc::{animation, bits, fx, slots, small, util};
use crate::multiplayer::{commands, screen as lobby};
use crate::port::{AiTick, Began, Ctx, Mem, Resumable, port};
use crate::screen::change::{append_str, copy_str, set_screen};
use crate::units::{census, ranking};
use crate::{
    ai, buildings, campaign, campaign_menu, economy, input, map, memory, menu, messages, misc, movie, multiplayer,
    objectives, players, projectiles, research, rules_change, savefile, savegame, screen, skirmish, sound, trade,
    video,
};
use rl_mem::Global;

/// The frame: six saved registers and 0x10c bytes of locals.
const FRAME: u32 = 0x124;
/// Locals, by their offset in the frame: a movie's path, a byte the original never sets, the
/// screen at the start of the tick, and a loop counter.
const PATH: u32 = 0;
const UNSET: u32 = 0x100;
const OLD_SCREEN: u32 = 0x104;
const CLAN: u32 = 0x108;

/// The movies (after the drive's letter) and the mode their files are tried with.
const INTRO: (u32, u32) = (0x494444, 0x494458);
const ENDING: (u32, u32) = (0x49445b, 0x49446f);
const DEFEAT: (u32, u32) = (0x494472, 0x494486);
const CREDITS: u8 = 0xa;
const GAME: u8 = 0x12;

/// The lobby's message, sent by the host to start the game; its size; the ids of its players;
/// and its last dword, 1 to start.
const LOBBY_MESSAGE: u32 = 0x4e3acc;
const MESSAGE_SIZE: u32 = 0x48;
const MESSAGE_IDS: u32 = 0x4e3aec;
const MESSAGE_START: Global<u32> = Global::new(0x4e3b0c);
/// The list owner, kept while the commands of the clans run. Role *unverified*.
const COMMAND_OWNER: Global<u8> = Global::new(0x4e2480);

const VK_RETURN: u32 = 0xd;
const VK_ESCAPE: u32 = 0x1b;
const VK_SPACE: u32 = 0x20;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;

/// Whether `key` is down (a poll, which yields if it is).
fn key_down(ctx: &mut Resumable, key: u32) -> bool {
    (ctx.get_async_key_state(key) as u16 as i16) < 0
}

/// Waits until `key` is up.
fn wait_up(ctx: &mut Resumable, key: u32) {
    while key_down(ctx, key) {}
}

/// Whether the left button was pressed and let go.
fn clicked(ctx: &Ctx) -> bool {
    SCROLL_FLAG.get(ctx) != 0 && CLICK_FLAG.get(ctx) != 0
}

/// Switches the player to screen `new`.
fn go_to(ctx: &mut Ctx, new: u8) {
    let owner = LIST_OWNER.get(ctx);
    set_screen(ctx, owner, new);
}

/// Finds the zone under the pointer.
fn find_zone(ctx: &mut Ctx) -> u16 {
    let zone = util::slot_at_scroll(ctx, 0) as u16;
    POINTER_ZONE.set(ctx, zone);
    zone
}

/// The screen that Escape goes back to from `screen` (itself: none).
fn screen_before(screen: u8) -> u8 {
    match screen {
        3 | 4 | 0xa | 0x11 => 2,
        5 => 4,
        6..=9 => 5,
        0xc | 0xe | 0x12 | 0x17 => 0x10,
        0xd => 3,
        0x10 => 0x12,
        other => other,
    }
}

fn go_back(ctx: &mut Ctx) {
    let before = screen_before(SCREEN_ID.get(ctx));
    go_to(ctx, before);
}

/// Scrolls the text a line in direction `dir`, every tenth tick.
fn scroll_text(ctx: &mut Ctx, dir: i8) {
    if TICK_COUNTER.get(ctx).is_multiple_of(10) {
        util::scroll_list(ctx, dir);
    }
}

/// Clears what is left of the last game on the board.
pub(crate) fn clear_board(ctx: &mut Ctx) {
    map::scroll_from_limits(ctx);
    SCROLL_FLAG.set(ctx, 0);
    CLICK_FLAG.set(ctx, 0);
    map::clear_entries(ctx);
    fx::init_points(ctx);
    ctx.wr8(POINT_DRIFT, 1);
    GAUGE_BY_MINIMAP.set(ctx, 1);
    CLICK_RESET_BYTE.set(ctx, 0);
}

/// Draws the game screen, with the view at the top left, and starts the tick counters again.
pub(crate) fn show_board(ctx: &mut Ctx) {
    screen::reload_game_screen(ctx);
    let edge = |tiles: u16| (tiles << 5).wrapping_sub(1);
    let (bottom, right) = (edge(VIEW_H.get(ctx)), edge(VIEW_W.get(ctx)));
    map::set_view(ctx, 0, 0, right, bottom);
    TICK_COUNTER.set(ctx, 0);
    ctx.wr32(crate::layout::buildings::LOOP_FLAGS.addr, 0);
    ANIM_TICK.set(ctx, 0);
}

/// What a tick was called with: registers that callees leave on the stack or pass on.
struct Entry {
    ebx: u32,
    edi: u32,
    ebp: u32,
    /// The lowest address of the frame.
    frame: u32,
}

/// Guest `0x42c868`: a tick of the screen shown. The movies play to their end here; the menus
/// answer the keys and the mouse; the game screen runs the input of the clans, their commands
/// and a step of the game, up to the victory.
#[port(
    0x42c868,
    frame = 0x124,
    abi = "ebx=ebx:u32, edi=edi:u32, ebp=ebp:u32",
    check = 0x46ac_1f3c,
    clobbers = "eax, eflags",
    resumable
)]
pub fn run(ctx: &mut Resumable, ebx: u32, edi: u32, ebp: u32) {
    let entry = Entry { ebx, edi, ebp, frame: ctx.sp().wrapping_sub(FRAME) };
    let old_screen = SCREEN_ID.get(ctx);
    ctx.wr8(entry.frame + OLD_SCREEN, old_screen);
    let (x, y) = (SCROLL_X.get(ctx) as u32, SCROLL_Y.get(ctx) as u32);
    POINTER_BASE.set(ctx, 0x1dd8);
    ctx.push_residue(&[x, y]);
    ctx.host().win32.set_cursor_pos(x, y);
    match SCREEN_ID.get(ctx) {
        screen @ (0 | 0xf) => {
            if !start_mission(ctx, screen) || !game(ctx, &entry) {
                return;
            }
        }
        1 => show_movie(ctx, &entry, INTRO),
        2..=5 | 0xc..=0xe | 0x10 => {
            menu(ctx);
            if old_screen == 0x10
                && SELECTION_BYTE.get(ctx) != 0
                && matches!(SCREEN_ID.get(ctx), 0x10 | GAME)
                && !game(ctx, &entry)
            {
                return;
            }
        }
        screen @ (6 | 7) => lobby_tick(ctx, &entry, screen),
        CREDITS => {
            if key_down(ctx, VK_ESCAPE) || clicked(ctx) {
                go_to(ctx, 2);
                wait_up(ctx, VK_ESCAPE);
            }
        }
        0x11 => research_screen(ctx),
        GAME => {
            if !game(ctx, &entry) {
                return;
            }
        }
        0x13 => mission_over(ctx, &entry),
        0x14 if key_down(ctx, VK_SPACE) => go_to(ctx, GAME),
        0x15 => {
            ctx.push_residue(&[0]);
            ctx.host().win32.post_quit_message(0);
        }
        0x16 if clicked(ctx) || key_down(ctx, VK_ESCAPE) => {
            wait_up(ctx, VK_ESCAPE);
            SCREEN_ID.set(ctx, GAME);
            animation::close_movie(ctx);
        }
        0x17 => notes_screen(ctx),
        0x18 => show_movie(ctx, &entry, ENDING),
        _ => {}
    }
    MOUSE_VIEW_FLAG.set(ctx, 0);
}

/// Puts the path of the movie on the CD in the frame and returns it if the file is there.
fn find_movie(ctx: &mut Ctx, entry: &Entry, (name, mode): (u32, u32)) -> Option<u32> {
    let path = entry.frame + PATH;
    copy_str(ctx, path, CD_DRIVE.addr);
    append_str(ctx, path, name);
    (savefile::open_port(ctx, path, mode) as u8 != 0).then_some(path)
}

fn play(ctx: &mut Resumable, entry: &Entry, path: u32) {
    savefile::close_open(ctx);
    // ECX and EDX are only left on the stack.
    movie::play(ctx, path, entry.ebx, 0, 0);
}

/// Screens 1 and 0x18: plays the movie, if it is there, then goes to the main menu.
fn show_movie(ctx: &mut Resumable, entry: &Entry, movie: (u32, u32)) {
    match find_movie(ctx, entry, movie) {
        Some(path) => play(ctx, entry, path),
        None => {
            let palette = PALETTE_ARG.get(ctx);
            video::set_palette(ctx, palette);
        }
    }
    go_to(ctx, 2);
}

/// Screen 0x13, the end of a mission. Lost: the movie, then the main menu. Won: Return or a
/// click goes on to the next mission's research, or to the ending after the last one. A skirmish ends at
/// [`skirmish::SCREEN_AFTER`] either way.
fn mission_over(ctx: &mut Resumable, entry: &Entry) {
    if small::victory_flag(ctx) == 0 {
        if let Some(path) = find_movie(ctx, entry, DEFEAT) {
            play(ctx, entry, path);
        }
        let after = if skirmish::playing(ctx) { skirmish::SCREEN_AFTER } else { 2 };
        go_to(ctx, after);
    } else if key_down(ctx, VK_RETURN) || clicked(ctx) {
        wait_up(ctx, VK_RETURN);
        if skirmish::playing(ctx) {
            go_to(ctx, skirmish::SCREEN_AFTER);
        } else if savegame::next_mission_exists(ctx) as u8 == 1 {
            ai::finish_research_for_clans(ctx);
            ranking::rebuild(ctx);
            research::copy_states(ctx);
            players::save_diplomacy(ctx);
            go_to(ctx, 0x11);
        } else {
            go_to(ctx, 0x18);
        }
    }
}

/// The research area of the player, by the zone of the page.
fn choose_area(ctx: &mut Ctx, zone: u16) {
    let owner = LIST_OWNER.get(ctx);
    research::set_area(ctx, owner, [0, 2, 1, 3][zone as usize - 1]);
}

/// Screen 0x11, the research between missions: its four areas, and Return (or its button) to
/// start the mission.
fn research_screen(ctx: &mut Resumable) {
    if SCROLL_FLAG.get(ctx) != 0 {
        match find_zone(ctx) {
            zone @ 1..=4 => choose_area(ctx, zone),
            5 => SCREEN_ID.set(ctx, 0),
            6 => scroll_text(ctx, -1),
            7 => scroll_text(ctx, 1),
            8 if CLICK_FLAG.get(ctx) != 0 => go_back(ctx),
            _ => {}
        }
    }
    if key_down(ctx, VK_RETURN) {
        SCREEN_ID.set(ctx, 0);
    }
}

/// Screen 0x17, the same screen during a mission: only to read; Return or its buttons go back. In a skirmish,
/// which has no screen 0x11 before it, the area to research is chosen here.
fn notes_screen(ctx: &mut Resumable) {
    if SCROLL_FLAG.get(ctx) != 0 {
        match find_zone(ctx) {
            zone @ 1..=4 if skirmish::playing(ctx) => choose_area(ctx, zone),
            5 | 8 if CLICK_FLAG.get(ctx) != 0 => go_back(ctx),
            6 => scroll_text(ctx, -1),
            7 => scroll_text(ctx, 1),
            _ => {}
        }
    }
    if key_down(ctx, VK_RETURN) {
        go_back(ctx);
    }
}

/// Screens 6 and 7, the lobby of the host and of a player who joins ([`SELECTION_BYTE`]: in a
/// session). Every fortieth tick the list of games is made again, or the session's players;
/// when the host starts, the players of its message become the clans.
fn lobby_tick(ctx: &mut Ctx, entry: &Entry, screen: u8) {
    if screen == 7 && TICK_COUNTER.get(ctx).is_multiple_of(40) && SELECTION_BYTE.get(ctx) == 0 {
        let screen = SCREEN_ID.get(ctx);
        lobby::scan_saves_and_sessions(ctx, screen);
    }
    if TICK_COUNTER.get(ctx).is_multiple_of(40) && SELECTION_BYTE.get(ctx) != 0 {
        let screen = SCREEN_ID.get(ctx);
        lobby::sync_lobby(ctx, screen, entry.edi);
    }
    if SELECTION_BYTE.get(ctx) != 0 && MESSAGE_START.get(ctx) == 1 {
        start_network_game(ctx, entry);
    }
    if !clicked(ctx) && MOUSE_VIEW_FLAG.get(ctx) == 0 {
        return;
    }
    let joined = |ctx: &Ctx| SELECTION_BYTE.get(ctx) != 0;
    match find_zone(ctx) {
        5 if joined(ctx) => {
            if SCREEN_ID.get(ctx) == 6 && LOBBY_COUNT.get(ctx) as i32 >= 2 {
                MESSAGE_START.set(ctx, 1);
                multiplayer::send(ctx, 0, LOBBY_MESSAGE, MESSAGE_SIZE);
            }
        }
        5 => {
            let host = SCREEN_ID.get(ctx) == 6;
            if (if host { lobby::host_game(ctx) } else { lobby::join_game(ctx) }) == 1 {
                let screen = SCREEN_ID.get(ctx);
                SELECTION_BYTE.set(ctx, 1);
                lobby::sync_lobby(ctx, screen, entry.edi);
            } else {
                // The original takes the screen's owner from a local it never set: a register
                // saved by the drawing of the last frame, at the same depth, 3 in practice. No
                // player is clan 3 here, so nothing happens.
                let owner = ctx.rd8(entry.frame + UNSET);
                set_screen(ctx, owner, 4);
            }
        }
        6 if !joined(ctx) => multiplayer::move_cursor(ctx, 0xff),
        7 if !joined(ctx) => multiplayer::move_cursor(ctx, 1),
        8 => {
            go_to(ctx, 2);
            SELECTION_BYTE.set(ctx, 0);
        }
        _ => {}
    }
}

/// The host has started the game: frees the lobby's pictures, gives a clan to each player of
/// the session and goes to the start of the mission (screen 0).
fn start_network_game(ctx: &mut Ctx, entry: &Entry) {
    for backing in [TITLE_BACKING, PANEL_BACKING, STRIP_BACKING] {
        let block = backing.get(ctx);
        if block != 0 {
            memory::free_locked(ctx, block);
            backing.set(ctx, 0);
        }
    }
    for clan in 0..4 {
        players::init_record(ctx, clan, 0);
    }
    let mut clan = 0u8;
    ctx.wr8(entry.frame + CLAN, clan);
    while (clan as i32) < LOBBY_COUNT.get(ctx) as i32 {
        let id = MESSAGE_IDS + clan as u32 * 4;
        let net_id = ctx.rd32(id);
        players::set_net_id(ctx, clan, net_id);
        players::init_record(ctx, clan, 1);
        if multiplayer::local_remote_id(ctx) == ctx.rd32(id) {
            LIST_OWNER.set(ctx, clan);
        }
        clan = clan.wrapping_add(1);
        ctx.wr8(entry.frame + CLAN, clan);
    }
    SCREEN_ID.set(ctx, 0);
}

/// The menu screens: Return or a click chooses the entry under the cursor, the arrows move it,
/// Escape goes back. Each key is waited for until it is up. What the host's campaign screens ask for goes first.
fn menu(ctx: &mut Resumable) {
    if campaign_menu::start(ctx) {
        return;
    }
    if key_down(ctx, VK_RETURN) {
        choose(ctx);
        wait_up(ctx, VK_RETURN);
    } else if key_down(ctx, VK_UP) {
        bits::step_cursor(ctx, -1);
        wait_up(ctx, VK_UP);
    } else if key_down(ctx, VK_DOWN) {
        bits::step_cursor(ctx, 1);
        wait_up(ctx, VK_DOWN);
    } else if key_down(ctx, VK_ESCAPE) {
        go_back(ctx);
        wait_up(ctx, VK_ESCAPE);
    }
    if find_zone(ctx) != 0 {
        let entry = (POINTER_ZONE.get(ctx) as u8).wrapping_sub(1);
        bits::set_cursor(ctx, entry);
    }
    if clicked(ctx) {
        choose(ctx);
    }
}

/// Chooses the menu entry under the cursor.
fn choose(ctx: &mut Ctx) {
    let entry = misc::word_4e2f6c(ctx);
    let screen = SCREEN_ID.get(ctx);
    let owner = LIST_OWNER.get(ctx);
    menu::choose(ctx, owner, screen, entry);
}

/// Screens 0 and 0xf: loads the mission (0xf: the map the player picks in a dialog) and shows
/// the game. False when the dialog was cancelled: back to the main menu.
fn start_mission(ctx: &mut Ctx, screen: u8) -> bool {
    clear_board(ctx);
    DONE_TICKS.set(ctx, 0);
    if screen == 0xf {
        show_cursor(ctx, 1);
        if savegame::open_map_dialog(ctx) as u8 == 0 {
            screen::reload_game_screen(ctx);
            go_to(ctx, 2);
            show_cursor(ctx, 0);
            return false;
        }
        show_cursor(ctx, 0);
    } else if SELECTION_BYTE.get(ctx) == 0 {
        if skirmish::load(ctx) {
            ctx.game_began(Began::Skirmish);
        } else {
            rules_change::before_mission(ctx);
            savegame::load_mission_map(ctx);
            ctx.game_began(Began::Mission);
        }
    } else {
        savegame::load_map_file(ctx, LOBBY_MESSAGE);
        ranking::forget_all_carried(ctx);
        trade::network::forget(ctx);
    }
    show_board(ctx);
    go_to(ctx, GAME);
    slots::layout_slots(ctx, 1);
    true
}

fn show_cursor(ctx: &mut Ctx, show: u32) {
    ctx.push_residue(&[show]);
    ctx.host().win32.show_cursor(show);
}

/// The game: the input and the AI of the clans, their commands, then a step of everything.
/// False, and nothing done, while a movie plays.
fn game(ctx: &mut Resumable, entry: &Entry) -> bool {
    players::stub(ctx);
    if small::byte_4e1b0e(ctx) != 0 {
        return false;
    }
    if CD_PLAYING.get(ctx) == 0 {
        let i = SHAKE_INDEX.get(ctx);
        let track = 2 + (SHAKE_TABLE.get(ctx, i as u32) & 1) as u32;
        SHAKE_INDEX.set(ctx, i.wrapping_add(1));
        sound::cd_play(ctx, track, 0);
    }
    // Fix C55: every record is sent ahead, and the ones of this turn are waited for together, below.
    let ahead = multiplayer::ahead::on(ctx);
    if ahead {
        ctx.state_mut().ahead.open();
    }
    for clan in 0..=4u8 {
        if clan == 4 && SELECTION_BYTE.get(ctx) != 0 {
            break;
        }
        match players::controller_reg(ctx, clan as u32) as u8 {
            1 if clan == LIST_OWNER.get(ctx) => {
                input::handle(ctx, clan);
                if multiplayer::alike(ctx) {
                    multiplayer::note_gate(ctx, clan);
                }
                if !ahead {
                    multiplayer::send_record_flag(ctx, clan);
                }
            }
            1 if ahead => {}
            1 => {
                let screen = SCREEN_ID.get(ctx);
                commands::await_records(ctx, clan, entry.edi);
                // Fix C15: the session was lost and the screen left the game (the players are
                // reset): the rest of the tick has no game to run.
                if SCREEN_ID.get(ctx) != screen {
                    return true;
                }
            }
            2 => {
                campaign::mission(ctx);
                // Fix C20: in a network game with computer clans only the host runs them; the
                // other peers write what the host's tick changed.
                match ctx.ai_tick_begin(clan) {
                    AiTick::Run => {
                        ai::clan_tick_done(ctx, clan);
                    }
                    AiTick::Record => {
                        ai::clan_tick_done(ctx, clan);
                        ctx.ai_tick_end(clan);
                    }
                    AiTick::Applied => {
                        for n in ctx.ai_notices() {
                            if n.clan == LIST_OWNER.get(ctx) {
                                messages::push(ctx, n.kind, n.value);
                                if n.slots {
                                    misc::slots::layout_slots(ctx, 1);
                                }
                            }
                        }
                    }
                }
                if clan == LIST_OWNER.get(ctx) {
                    input::handle(ctx, clan);
                }
            }
            _ => {}
        }
    }
    // The session was lost: as with fix C15 above.
    if ahead && !multiplayer::ahead::exchange(ctx) {
        return true;
    }
    let owner = LIST_OWNER.get(ctx);
    COMMAND_OWNER.set(ctx, owner);
    for clan in 0..4 {
        commands::run_command(ctx, clan);
        if multiplayer::alike(ctx) {
            multiplayer::run_gate(ctx, clan);
        }
    }
    let screen = SCREEN_ID.get(ctx);
    if screen == GAME || (screen == 0x10 && SELECTION_BYTE.get(ctx) != 0) {
        step(ctx, entry);
    }
    true
}

/// A step of the game.
fn step(ctx: &mut Ctx, entry: &Entry) {
    messages::age(ctx);
    small::bump_counter(ctx);
    view_marks::fill_slot_row_for_owner(ctx);
    projectiles::tick_all(ctx);
    census::recount(ctx, entry.ebp);
    buildings::pass::tick_pass(ctx);
    buildings::rally::step(ctx);
    buildings::queue::step(ctx);
    research::lab_tick(ctx);
    players::pair_flags_tick(ctx);
    misc::periodic_tick(ctx);
    map::scan::spread_row(ctx);
    economy::stock::step_displays(ctx);
    if trade::network::on(ctx) {
        trade::network::step(ctx);
    } else {
        let owner = LIST_OWNER.get(ctx);
        trade::countdown(ctx, owner);
        let owner = LIST_OWNER.get(ctx);
        trade::swap::tick_step(ctx, owner);
    }
    if multiplayer::alike(ctx) {
        map::animate_all_tiles(ctx);
    } else {
        let (x, y) = (VIEW_X.get(ctx) as u32, VIEW_Y.get(ctx) as u32);
        map::animate_view_tiles(ctx, x, y);
    }
    if SELECTION_BYTE.get(ctx) != 0 {
        map::tiles::age_all_tiles(ctx);
    } else {
        let (x, y) = (VIEW_X.get(ctx) as u32, VIEW_Y.get(ctx) as u32);
        map::tiles::age_view_tiles(ctx, x, y);
    }
    players::quiet_grudges(ctx);
    if SELECTION_BYTE.get(ctx) != 0 {
        return;
    }
    let owner = LIST_OWNER.get(ctx);
    let met = if skirmish::playing(ctx) { skirmish::check(ctx) as u8 } else { objectives::check(ctx, owner) as u8 };
    OBJECTIVES_MET.set(ctx, met);
    if met == 0 {
        return;
    }
    // Mission 6 is announced as won.
    if campaign::mission(ctx).0 == 6 && DONE_TICKS.get(ctx) == 0 {
        messages::push(ctx, 0xa, 0x1f4);
    }
    if DONE_TICKS.get(ctx) == 0 {
        skirmish::texts::tell_defeat(ctx);
    }
    let ticks = DONE_TICKS.get(ctx).wrapping_add(1);
    DONE_TICKS.set(ctx, ticks);
    if ticks as i32 >= 100 {
        // EBX, ECX and EDX are only left on the stack (EDX as the tiles' aging left it).
        sound::release_all_channels_jump(ctx, 4, ticks, 0);
        go_to(ctx, 0x13);
    }
}

#[cfg(test)]
pub(crate) mod screen_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::misc::{SLOT_FIRST, SLOT_LAST};
    use crate::port::testing::FlatBackend;

    /// Runs a tick of screen `screen` that may poll `polls` keys (all up), with no zones.
    fn tick(screen: u8, polls: u32, set: impl FnOnce(&mut Ctx)) -> FlatBackend {
        let mut b = FlatBackend::default();
        b.polls_left = polls;
        let mut ctx = b.resumable_ctx();
        SCREEN_ID.set(&mut ctx, screen);
        MOUSE_VIEW_FLAG.set(&mut ctx, 1);
        SLOT_FIRST.set(&mut ctx, 1);
        set(&mut ctx);
        run(&mut Resumable::enter(&mut ctx), 0, 0, 0);
        assert_eq!(b.polls_left, 0);
        b
    }

    #[test]
    fn every_tick_puts_the_pointer_back() {
        let b = tick(8, 0, |ctx| {
            SCROLL_X.set(ctx, 300);
            SCROLL_Y.set(ctx, 0xfff0);
        });
        assert_eq!(b.cursor, (300, 0xfff0));
        assert_eq!((POINTER_BASE.get(&b.mem), MOUSE_VIEW_FLAG.get(&b.mem)), (0x1dd8, 0));
    }

    #[test]
    fn a_movie_shown_skips_the_game_and_keeps_the_mouse_flag() {
        let b = tick(GAME, 0, |ctx| ctx.wr8(0x4e1b0e, 1));
        assert_eq!(MOUSE_VIEW_FLAG.get(&b.mem), 1);
    }

    #[test]
    fn a_button_still_down_does_not_end_the_credits() {
        let b = tick(CREDITS, 1, |ctx| SCROLL_FLAG.set(ctx, 1));
        assert_eq!(SCREEN_ID.get(&b.mem), CREDITS);
    }

    #[test]
    fn the_menus_poll_four_keys_and_follow_the_zones() {
        let b = tick(3, 4, |ctx| {
            // One zone, over the whole screen.
            SLOT_LAST.set(ctx, 1);
            misc::util::set_slot(ctx, 1, 0, 0, 800, 600);
        });
        assert_eq!(POINTER_ZONE.get(&b.mem), 1);
    }

    #[test]
    fn escape_goes_back_one_screen() {
        assert_eq!(
            [2, 3, 4, 5, 6, 9, 0xc, 0xd, 0xe, 0x10, 0x11, 0x17].map(screen_before),
            [2, 2, 2, 4, 5, 5, 0x10, 3, 0x10, 0x12, 2, 0x10]
        );
    }
}
