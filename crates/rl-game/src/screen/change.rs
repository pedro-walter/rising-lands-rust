//! Switching from one screen to another (`0x4682bb`): leaving the old screen, setting up the new
//! one (its picture, graphics, music and cursor) and the menu list it shows.

use crate::layout::SCREEN_ID;
use crate::layout::map::{VIEW_LIMIT_0, VIEW_LIMIT_1};
use crate::layout::misc::{CURSOR_SHOWN, RECORD_64, RECORD_68, SCROLL_KEPT, WIDE_MENUS};
use crate::layout::multiplayer::{
    COMPUTER_NAME, GAME_DIR, LIST_COUNT, LIST_CURSOR, LIST_FONT_ENTRY, LIST_FONT_HIGHLIGHT, LIST_FONT_TITLE,
    LIST_HIGHLIGHT, LIST_TEXTS, LIST_TITLE, LOBBY_COUNT, PANEL_BACKING, PLAYER_NAME, PROVIDER_COUNT,
    PROVIDER_NAME_SLOT, PROVIDER_NAMES, STRIP_BACKING, TITLE_BACKING,
};
use crate::layout::objectives::VICTORY_FLAG;
use crate::layout::sound::MAIN_WINDOW;
use crate::layout::sprites::SCREEN_BUFFER;
use crate::layout::units::LIST_OWNER;
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE, VIEW_OFFSET_BYTE};
use crate::misc::slots::layout_slots;
use crate::misc::util::dword_table_get;
use crate::port::{Ctx, Mem, Regs, port};
use crate::{
    campaign, crt, memory, misc, multiplayer, players, research, savegame, sound, sprites, startup, text, units, video,
};
use rl_mem::Global;

/// The import thunks: `ShowCursor`, `GetUserNameA` and `GetComputerNameA`.
const SHOW_CURSOR: u32 = 0x4938f8;
const GET_USER_NAME: u32 = 0x4937f6;
const GET_COMPUTER_NAME: u32 = 0x4937f0;

/// The file names appended to [`GAME_DIR`]: the game screen picture, the two mission pages (the
/// second for missions below 7), the inventory graphics, the credits, the lobby page, the end
/// screen, the menu graphics and the title picture.
const PLATGAME: u32 = 0x494a4d;
const PAGEMIS2: u32 = 0x494a5b;
const PAGEMIS: u32 = 0x494a69;
const INVENTE_CMP: u32 = 0x494a76;
const CREDITS: u32 = 0x494a8e;
const PAGERES: u32 = 0x494a9b;
const ECRANFIN: u32 = 0x494ab7;
const MENU_CMP: u32 = 0x494ac5;
const TITRE: u32 = 0x494ad8;
/// The suffix of the research percentage, the default lobby name, the separator between the user
/// and computer names, and the title of list 5.
const PERCENT_SUFFIX: u32 = 0x494a8c;
const DEFAULT_NAME: u32 = 0x494aa8;
const NAME_SEPARATOR: u32 = 0x494ab5;
const LIST_5_TITLE: u32 = 0x494ae3;

/// The view width that makes the menus switch to the 800 by 600 mode.
const NARROW: u16 = 0x280;

/// Runs a direct call that the original makes with `n` dwords pushed (stack arguments, or a
/// `push` made before an earlier call), so the callee's frame sits where the original's did: some
/// callees read stale stack words.
fn args<R>(ctx: &mut Ctx, n: u32, f: impl FnOnce(&mut Ctx) -> R) -> R {
    ctx.with_stack(4 * n, |ctx, _| f(ctx))
}

/// Calls an import through its thunk with stack arguments; its EAX.
fn import(ctx: &mut Ctx, thunk: u32, args: &[u32]) -> u32 {
    ctx.call(thunk, Regs::default(), args).eax
}

fn show_cursor(ctx: &mut Ctx, show: u32) {
    import(ctx, SHOW_CURSOR, &[show]);
}

/// Copies the string at `src` with its NUL to `dst`.
fn copy_str(ctx: &mut Ctx, dst: u32, src: u32) {
    let mut i = 0u32;
    loop {
        let b = ctx.rd8(src.wrapping_add(i));
        ctx.wr8(dst.wrapping_add(i), b);
        if b == 0 {
            return;
        }
        i = i.wrapping_add(1);
    }
}

/// Appends the string at `src` to the one at `dst`.
fn append_str(ctx: &mut Ctx, dst: u32, src: u32) {
    let mut end = dst;
    while ctx.rd8(end) != 0 {
        end = end.wrapping_add(1);
    }
    copy_str(ctx, end, src);
}

/// Writes [`GAME_DIR`] followed by the name at `name` to `buf`; returns `buf`.
fn game_path(ctx: &mut Ctx, buf: u32, name: u32) -> u32 {
    copy_str(ctx, buf, GAME_DIR);
    append_str(ctx, buf, name);
    buf
}

/// Loads the picture [`GAME_DIR`] + `name` onto the locked back surface.
fn picture(ctx: &mut Ctx, buf: u32, name: u32) {
    let path = game_path(ctx, buf, name);
    let dst = SCREEN_BUFFER.get(ctx);
    savegame::load_picture(ctx, path, dst);
}

/// Frees the table `g` points to (if any) and clears the pointer.
fn free_table(ctx: &mut Ctx, g: Global<u32>) {
    let t = g.get(ctx);
    if t != 0 {
        startup::free_table(ctx, t);
        g.set(ctx, 0);
    }
}

/// Frees the locked block `g` points to (if any) and clears the pointer.
fn free_block(ctx: &mut Ctx, g: Global<u32>) {
    let p = g.get(ctx);
    if p != 0 {
        memory::free_locked(ctx, p);
        g.set(ctx, 0);
    }
}

/// Switches to the 800 by 600 mode when the view is 640 wide, and remembers it in [`WIDE_MENUS`].
fn widen(ctx: &mut Ctx) {
    if VIEW_LIMIT_0.get(ctx) == NARROW {
        WIDE_MENUS.set(ctx, 1);
        let hwnd = MAIN_WINDOW.get(ctx);
        super::switch_mode(ctx, hwnd, 1);
    }
}

/// Guest `0x4682bb`: switches to screen `new` when `owner` is the list owner and `new` is not the
/// current screen. Leaving the lobby (6, 7) frees its backing stores; the system cursor is shown
/// when leaving 0xa, 1, 0x13 or 0x18 (or the game screen while it is hidden), then hidden. On the
/// locked back surface the new screen is set up ([`enter`]), [`SCREEN_ID`] is set, the scroll
/// byte is kept in [`SCROLL_KEPT`] (and cleared), and the frame is presented. Then the menu list
/// of the new screen is built ([`build_list`]); entering the game screen restores the scroll
/// byte.
#[port(0x4682bb, abi = "eax=owner:u8, edx=new:u8", check = 0xf6b0_e5d4, clobbers = "eax, edx, eflags")]
pub fn set_screen(ctx: &mut Ctx, owner: u8, new: u8) {
    // The frame: 5 saved registers and 0x138 bytes of locals. The path buffer is at +0, the
    // percentage text at +0x100 and the name size at +0x10c. Below them, the return address of
    // each call.
    ctx.with_stack(0x14c, |ctx, base| {
        ctx.with_stack(4, |ctx, _| {
            if owner != LIST_OWNER.get(ctx) || SCREEN_ID.get(ctx) == new {
                return;
            }
            let old = SCREEN_ID.get(ctx);
            if old == 6 || old == 7 {
                free_block(ctx, TITLE_BACKING);
                free_block(ctx, PANEL_BACKING);
                free_block(ctx, STRIP_BACKING);
            }
            let old = SCREEN_ID.get(ctx);
            if matches!(old, 0xa | 1 | 0x13 | 0x18) || (old == 0x12 && CURSOR_SHOWN.get(ctx) == 0) {
                show_cursor(ctx, 1);
            }
            show_cursor(ctx, 0);
            let b = video::lock_back(ctx);
            SCREEN_BUFFER.set(ctx, b);
            if new != SCREEN_ID.get(ctx) {
                enter(ctx, base, owner, new);
            }
            SCREEN_ID.set(ctx, new);
            let scroll = VIEW_OFFSET_BYTE.get(ctx);
            if scroll != 0 {
                SCROLL_KEPT.set(ctx, scroll as i8 as i16 as u16);
                VIEW_OFFSET_BYTE.set(ctx, 0);
            }
            let b = SCREEN_BUFFER.get(ctx);
            video::unlock_back(ctx, b);
            video::present(ctx, 1);
            build_list(ctx, new);
            if new == 0x12 {
                VIEW_OFFSET_BYTE.set(ctx, SCROLL_KEPT.get(ctx) as u8);
            }
        })
    });
}

/// The setup of screen `new` on the locked back surface (`buf`: the frame's path buffer).
fn enter(ctx: &mut Ctx, buf: u32, owner: u8, new: u8) {
    match new {
        0x12 => enter_game(ctx, buf),
        0x11 | 0x17 => enter_research(ctx, buf, owner, new),
        0xa => {
            free_table(ctx, RECORD_68);
            picture(ctx, buf, CREDITS);
            misc::animation::open_credits(ctx);
        }
        6 | 7 => enter_lobby(ctx, buf, new),
        0x13 => {
            widen(ctx);
            picture(ctx, buf, ECRANFIN);
            let s = dword_table_get(ctx, 0x74);
            args(ctx, 4, |ctx| text::draw_text_centred(ctx, 0, 0x91, 0x1c2, 0xd7, s, 3, 0, 0));
        }
        1 => {}
        _ => {
            show_cursor(ctx, 1);
            video::close_credits(ctx);
            free_table(ctx, RECORD_64);
            if RECORD_68.get(ctx) == 0 {
                let path = game_path(ctx, buf, MENU_CMP);
                let t = savegame::load_block_file(ctx, path);
                RECORD_68.set(ctx, t);
            }
            widen(ctx);
            picture(ctx, buf, TITRE);
            sound::cd_stop(ctx);
        }
    }
}

/// Screen 0x12, the game: frees the menu and inventory graphics, shows the system cursor if the
/// game had it shown, blanks the view, leaves the 800 by 600 mode of the menus, draws the game
/// picture, lays the slots out (1) and plays CD track 2 or 3 (by the low bit of the next byte of
/// [`SHAKE_TABLE`]).
fn enter_game(ctx: &mut Ctx, buf: u32) {
    free_table(ctx, RECORD_64);
    free_table(ctx, RECORD_68);
    if CURSOR_SHOWN.get(ctx) != 0 {
        show_cursor(ctx, 1);
    }
    let x1 = VIEW_LIMIT_0.get(ctx).wrapping_sub(1);
    let y1 = VIEW_LIMIT_1.get(ctx).wrapping_sub(1);
    args(ctx, 2, |ctx| sprites::fill_span_bytes(ctx, 0, 0, x1, y1, 2, 0));
    if WIDE_MENUS.get(ctx) != 0 {
        WIDE_MENUS.set(ctx, 0);
        let hwnd = MAIN_WINDOW.get(ctx);
        super::switch_mode(ctx, hwnd, 0);
    }
    picture(ctx, buf, PLATGAME);
    layout_slots(ctx, 1);
    let i = SHAKE_INDEX.get(ctx);
    let track = 2 + (SHAKE_TABLE.get(ctx, i as u32) & 1) as u32;
    SHAKE_INDEX.set(ctx, i.wrapping_add(1));
    sound::cd_play(ctx, track, 0);
}

/// Screens 0x11 and 0x17, the research page between missions: clears the victory flag, shows the
/// cursor, loads the scroll text of the mission and its page, lays the slots out (2), swaps the
/// menu graphics for the inventory ones, restores the research state (0x11 only), then draws the
/// four level bars of the list owner and its progress in the current item as a percentage.
fn enter_research(ctx: &mut Ctx, buf: u32, owner: u8, new: u8) {
    VICTORY_FLAG.set(ctx, 0);
    show_cursor(ctx, 1);
    let (m, _) = campaign::mission(ctx);
    savegame::load_scroll_text(ctx, m as u8);
    let (m, _) = campaign::mission(ctx);
    picture(ctx, buf, if (m as i32) < 7 { PAGEMIS2 } else { PAGEMIS });
    layout_slots(ctx, 2);
    free_table(ctx, RECORD_68);
    if RECORD_64.get(ctx) == 0 {
        let path = game_path(ctx, buf, INVENTE_CMP);
        let t = savegame::load_block_file(ctx, path);
        RECORD_64.set(ctx, t);
    }
    if new == 0x11 {
        research::restore_and_apply(ctx);
    }
    // The bars: one column per level byte (the second and third swapped), one 5 by 11 block per
    // level, 15 pixels apart upwards, at most 20.
    for row in 0..4u16 {
        let off = match row {
            1 => 2,
            2 => 1,
            r => r,
        };
        let count = research::record_byte(ctx, owner, off) as u16;
        let x0 = 0x1ba + 0x67 * row;
        let x1 = 0x1be + 0x67 * row;
        let mut k: u16 = 0;
        while k < count && k < 0x14 {
            let fill = args(ctx, 1, |ctx| sprites::tint_colour(ctx, owner));
            args(ctx, 2, |ctx| sprites::fill_span_bytes(ctx, x0, 0x1a9 - 0xf * k, x1, 0x1b3 - 0xf * k, fill, 0));
            k += 1;
        }
    }
    let (_, progress) = research::progress(ctx, owner);
    let done = fistp(progress.trunc()) as u16 as i32;
    let area = research::area(ctx, owner) as u16;
    let item = research::record_byte(ctx, owner, area) as u16;
    let total = research::item_word(ctx, item, area) & 0xffff;
    // A zero total is a divide error in the original.
    let percent = (done * 100).checked_div(total as i32).expect("divide error at 0x4687b2");
    let text = buf + 0x100;
    crt::string::itoa(ctx, percent as u16 as u32, text, 10);
    append_str(ctx, text, PERCENT_SUFFIX);
    args(ctx, 4, |ctx| text::draw_text_centred(ctx, 0x2a8, 0x33, 0x2df, 0x57, text, 1, 0, 0));
}

/// `fistp dword` of an already truncated value: the integer, or the "indefinite" value
/// 0x80000000 when it does not fit.
fn fistp(t: f64) -> u32 {
    if t.is_nan() || t >= 2147483648.0 || t < -2147483648.0 { 0x8000_0000 } else { t as i32 as u32 }
}

/// Screens 6 and 7, the lobby: shows the cursor, frees the menu graphics, draws the lobby page,
/// resets the list cursor and the selection, allocates and grabs the backing stores of the title
/// bar, the name panel and the bottom strip, builds the player's name from the user and computer
/// names (the default name stays when `GetUserNameA` fails), lists the saves (6) or sessions (7)
/// and lays the slots out (4).
fn enter_lobby(ctx: &mut Ctx, buf: u32, new: u8) {
    show_cursor(ctx, 1);
    free_table(ctx, RECORD_68);
    picture(ctx, buf, PAGERES);
    LIST_CURSOR.set(ctx, 0);
    misc::set_selection(ctx, 0);
    let p = memory::alloc_locked(ctx, 0x1748);
    TITLE_BACKING.set(ctx, p);
    let p = memory::alloc_locked(ctx, 0x4600);
    PANEL_BACKING.set(ctx, p);
    let p = memory::alloc_locked(ctx, 0x55f);
    STRIP_BACKING.set(ctx, p);
    let p = TITLE_BACKING.get(ctx);
    args(ctx, 1, |ctx| sprites::get_rect(ctx, 0x24, 0x91, 0x12a, 0x14, p));
    let p = PANEL_BACKING.get(ctx);
    args(ctx, 1, |ctx| sprites::get_rect(ctx, 0x1d, 0x1aa, 0x100, 0x46, p));
    let p = STRIP_BACKING.get(ctx);
    args(ctx, 1, |ctx| sprites::get_rect(ctx, 0x2e, 0x22d, 0x113, 5, p));
    LOBBY_COUNT.set(ctx, 0);
    copy_str(ctx, PLAYER_NAME, DEFAULT_NAME);
    let size = buf + 0x10c;
    ctx.wr32(size, 0xf);
    import(ctx, GET_USER_NAME, &[PLAYER_NAME, size]);
    ctx.wr32(size, 0x10);
    import(ctx, GET_COMPUTER_NAME, &[COMPUTER_NAME, size]);
    append_str(ctx, PLAYER_NAME, NAME_SEPARATOR);
    append_str(ctx, PLAYER_NAME, COMPUTER_NAME);
    multiplayer::screen::scan_saves_and_sessions(ctx, new);
    layout_slots(ctx, 4);
}

/// Appends `text` to the menu list and resets its highlighted entry.
fn push_text(ctx: &mut Ctx, text: u32) {
    let n = LIST_COUNT.get(ctx);
    LIST_COUNT.set(ctx, n.wrapping_add(1));
    ctx.wr32(LIST_TEXTS + 4 * n as u32, text);
    LIST_HIGHLIGHT.set(ctx, 0);
}

/// Empties the menu list and gives it the title text 0x1f.
fn start_list(ctx: &mut Ctx) {
    LIST_TITLE.set(ctx, 0);
    LIST_COUNT.set(ctx, 0);
    let t = dword_table_get(ctx, 0x1f);
    LIST_TITLE.set(ctx, t);
}

/// Pushes the table texts `ids` in order.
fn push_table_texts(ctx: &mut Ctx, ids: &[u16]) {
    for &id in ids {
        let t = dword_table_get(ctx, id);
        push_text(ctx, t);
    }
}

/// The list fonts (title 5, entries 1, highlighted 2), then the slot layout 3.
fn finish_list(ctx: &mut Ctx) {
    LIST_FONT_TITLE.set(ctx, 5);
    LIST_FONT_ENTRY.set(ctx, 1);
    LIST_FONT_HIGHLIGHT.set(ctx, 2);
    LIST_HIGHLIGHT.set(ctx, 0);
    layout_slots(ctx, 3);
}

/// The save slots: their names (read first), one entry each. The slot count is asked before every
/// entry and once more at the end.
fn slot_list(ctx: &mut Ctx) {
    LIST_TITLE.set(ctx, 0);
    LIST_COUNT.set(ctx, 0);
    savegame::read_slot_names(ctx);
    let t = dword_table_get(ctx, 0x1f);
    LIST_TITLE.set(ctx, t);
    let mut i: u16 = 0;
    while (i as u32) < campaign::slot_count(ctx) as u32 {
        let name = campaign::slot_name(ctx, i as u8);
        push_text(ctx, name);
        i = i.wrapping_add(1);
    }
    LIST_FONT_TITLE.set(ctx, 5);
    LIST_FONT_ENTRY.set(ctx, 1);
    LIST_FONT_HIGHLIGHT.set(ctx, 2);
    campaign::slot_count(ctx);
    layout_slots(ctx, 3);
}

/// The menu list of screen `id`: 2 the new game menu (also resets the DirectPlay object, the
/// research copy, the ranks and the players), 3 and 5 two-entry menus, 4 the DirectPlay
/// providers, 0xc to 0xe the save slots, 0x10 the main menu; any other screen has none.
fn build_list(ctx: &mut Ctx, id: u8) {
    match id {
        2 => {
            multiplayer::session::release(ctx);
            start_list(ctx);
            push_table_texts(ctx, &[0x20, 0x21, 0x22, 0x23, 0x24]);
            finish_list(ctx);
            research::reset_copy(ctx);
            units::ranking::clear(ctx);
            players::init_new_game(ctx);
        }
        3 => {
            start_list(ctx);
            push_table_texts(ctx, &[0x25, 0x26]);
            finish_list(ctx);
        }
        4 => {
            multiplayer::session::release(ctx);
            LIST_TITLE.set(ctx, 0);
            LIST_COUNT.set(ctx, 0);
            let t = dword_table_get(ctx, 0x75);
            LIST_TITLE.set(ctx, t);
            multiplayer::session::enum_providers(ctx, PROVIDER_NAMES, PROVIDER_COUNT.addr);
            let mut i: u16 = 0;
            while (i as i32) < PROVIDER_COUNT.get(ctx) as i32 {
                push_text(ctx, PROVIDER_NAMES + PROVIDER_NAME_SLOT * i as u32);
                i = i.wrapping_add(1);
            }
            finish_list(ctx);
        }
        5 => {
            LIST_COUNT.set(ctx, 0);
            LIST_TITLE.set(ctx, LIST_5_TITLE);
            push_table_texts(ctx, &[0x76, 0x77]);
            finish_list(ctx);
        }
        0xc..=0xe => slot_list(ctx),
        0x10 => {
            start_list(ctx);
            push_table_texts(ctx, &[5, 6, 0xa, 0x14, 0xb, 0xc]);
            finish_list(ctx);
        }
        _ => {
            LIST_TITLE.set(ctx, 0);
            LIST_COUNT.set(ctx, 0);
        }
    }
}
