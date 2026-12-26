//! What the buttons of the menu screens do.

use crate::layout::misc::SELECTION_BYTE;
use crate::layout::objectives::DONE_TICKS;
use crate::layout::sprites::DEFAULT_TABLE_DIRTY;
use crate::layout::units::LIST_OWNER;
use crate::misc::slots::layout_slots;
use crate::port::{Began, Ctx, Mem, port};
use crate::screen::change::set_screen;
use crate::{campaign, multiplayer, players, rules_change, savefile, savegame, skirmish, tick};

/// Switches to screen `new`, with the sprites to be drawn again.
pub(crate) fn set_screen_afresh(ctx: &mut Ctx, owner: u8, new: u8) {
    set_screen(ctx, owner, new);
    DEFAULT_TABLE_DIRTY.set(ctx, 1);
}

/// Starts the campaign: the player is clan 0, the others are the computer's.
pub(crate) fn start_campaign(ctx: &mut Ctx) {
    campaign::start_campaign(ctx);
    LIST_OWNER.set(ctx, 0);
    players::init_record(ctx, 0, 1);
    for clan in 1..4 {
        players::init_record(ctx, clan, 2);
    }
}

/// Whether the game saved in `slot` exists.
fn saved(ctx: &mut Ctx, slot: u8) -> bool {
    let path = campaign::slot_file(ctx, slot);
    savefile::exists(ctx, path) as u8 != 0
}

/// Loads the game saved in `slot`, if there is one, from the menu.
pub(crate) fn load_from_menu(ctx: &mut Ctx, owner: u8, slot: u8) {
    if saved(ctx, slot) {
        tick::clear_board(ctx);
        tick::show_board(ctx);
        rules_change::load_game(ctx, slot);
        ctx.game_began(Began::Loaded);
        DONE_TICKS.set(ctx, 0);
        set_screen_afresh(ctx, owner, 0x12);
        layout_slots(ctx, 1);
    }
}

/// Guest `0x42c3e4`: entry `index` of the menu of screen `screen` was chosen by `owner`:
///
/// * 2, the main menu: to screens 3, 4, 0xa (the credits), 1 (the intro) and 0x15 (quit);
/// * 3, one player: a new campaign, or the list of saved games;
/// * 4, the network provider: opens it, then the choice of game;
/// * 5, host (the lobby 6) or join (7);
/// * 0xc and 0xd, load the saved game, from the game and from the menu;
/// * 0xe, save it;
/// * 0x10, the pause menu: load, save, 0x17, quit, 0x11 (none but quit in a multiplayer game; a skirmish
///   starts again at once), and back to the game;
/// * 0xa and 0xf, back to the main menu.
#[port(
    0x42c3e4,
    frame = 0xc,
    abi = "eax=owner:u8, edx=screen:u8, ebx=index:u16",
    check = 0xb642_0b95,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn choose(ctx: &mut Ctx, owner: u8, screen: u8, index: u16) {
    let at = ctx.sp().wrapping_sub(0xc);
    ctx.wr8(at, owner);
    let slot = index as u8;
    match (screen, index) {
        (2, 0..=4) => set_screen(ctx, owner, [3, 4, 1, 0xa, 0x15][index as usize]),
        // The host has screens of its own for these entries ([`crate::campaign_menu`]).
        (3, 0..crate::campaign_menu::ENTRIES) if ctx.campaign_screens() => ctx.campaign_chosen(slot),
        (3, _) => {
            SELECTION_BYTE.set(ctx, 0);
            match index {
                0 => {
                    start_campaign(ctx);
                    set_screen_afresh(ctx, owner, 0x11);
                }
                1 => {
                    start_campaign(ctx);
                    let owner = LIST_OWNER.get(ctx);
                    set_screen_afresh(ctx, owner, 0xd);
                }
                _ => {}
            }
        }
        (4, _) => {
            if multiplayer::session::create_object(ctx, index as u32) == 0 {
                SELECTION_BYTE.set(ctx, 1);
                set_screen(ctx, owner, 5);
            }
        }
        (5, 0) => set_screen(ctx, owner, 6),
        (5, 1) => set_screen(ctx, owner, 7),
        (0xa | 0xf, _) => set_screen(ctx, owner, 2),
        (0xc, _) => {
            if saved(ctx, slot) {
                rules_change::load_game(ctx, slot);
                ctx.game_began(Began::Loaded);
                set_screen_afresh(ctx, owner, 0x12);
            }
        }
        (0xd, _) => load_from_menu(ctx, owner, slot),
        (0xe, _) => {
            savegame::save_game(ctx, slot);
            set_screen_afresh(ctx, owner, 0x12);
        }
        (0x10, 3) => set_screen(ctx, owner, 2),
        (0x10, 0..=4) => {
            if index == 4
                && let Some(again) = skirmish::setup(ctx)
            {
                skirmish::request(ctx, again);
            } else if SELECTION_BYTE.get(ctx) == 0 {
                set_screen(ctx, owner, [0xc, 0xe, 0x17, 2, 0x11][index as usize]);
            }
        }
        (0x10, _) => set_screen_afresh(ctx, owner, 0x12),
        _ => {}
    }
}
