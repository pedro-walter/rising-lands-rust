//! The lobby screen. *Unverified*: single-player scenarios never open it.

use super::session::{create_local_player, join, leave, receive};
use super::{copy_session, draw_cursor_list, draw_lobby_names, open_session, send, text_at};
use crate::layout::multiplayer::{
    CURSOR_NAME_SLOT, CURSOR_NAMES, CURSOR_ORDER, GAME_DIR, LIST_CURSOR, LIST_LIMIT, LOBBY_COUNT, SESSION_RECORD,
};
use crate::layout::sprites::SCREEN_BUFFER;
use crate::layout::units::LIST_OWNER;
use crate::players;
use crate::port::{Ctx, Mem, port};
use crate::{sprites, video};

/// Where the lobby title text is kept.
const TITLE_TEXT: u32 = 0x4e03a0;
/// The backing store of the strip at the bottom (a dword at `0x4e177c`).
const STRIP_BACKING: u32 = 0x4e177c;
/// The backing store of the title bar (a dword at `0x4e1774`).
const TITLE_BACKING: u32 = 0x4e1774;

/// Guest `0x4697bc`: draws the lobby screen on the back surface (locked and unlocked around
/// it) and presents it: the title bar from its backing store, the title text, the cursor list
/// and the player names, the strip at the bottom, and four columns of twenty small filled
/// spans (colour 0 of the tint table), each span 15 pixels higher than the one before, the
/// columns 0x67 pixels apart.
#[port(0x4697bc, frame = 0x30, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw(ctx: &mut Ctx) {
    let back = video::lock_back(ctx);
    SCREEN_BUFFER.set(ctx, back);
    let buf = ctx.rd32(TITLE_BACKING);
    sprites::put_rect(ctx, 0x24, 0x91, 0x12a, 0x14, buf);
    // The frame of this function: 6 saved registers and 0x18 bytes of locals.
    text_at(ctx, 0x30, 0x469813, 0x24, 0x91, 0x14e, 0xa5, TITLE_TEXT, 1);
    draw_cursor_list(ctx);
    draw_lobby_names(ctx);
    let buf = ctx.rd32(STRIP_BACKING);
    sprites::put_rect(ctx, 0x2e, 0x22d, 0x113, 5, buf);
    let colour = sprites::tint_colour(ctx, 0);
    for column in 0..4u32 {
        let x0 = (column * 0x67 + 0x1ba) as u16;
        let x1 = (column * 0x67 + 0x1be) as u16;
        let (mut y0, mut y1) = (0x1a9u16, 0x1b3u16);
        for _ in 0..0x14 {
            sprites::fill_span_bytes(ctx, x0, y0, x1, y1, colour, 0);
            y0 = y0.wrapping_sub(0xf);
            y1 = y1.wrapping_sub(0xf);
        }
    }
    let back = SCREEN_BUFFER.get(ctx);
    video::unlock_back(ctx, back);
    video::present(ctx, 1);
}

/// The block of the lobby that `0x467f16` fills from the session (0x6a dwords, the last 0x48
/// bytes being the [`LOBBY_MESSAGE`]).
const SESSION_COPY: u32 = 0x4e3924;
/// The lobby's message (0x48 bytes, 0x20 bytes on from the lobby ids): the text of the host's
/// name and the ids of the players, sent and received by `0x467f16`.
const LOBBY_MESSAGE: u32 = 0x4e3acc;
/// The first of the four ids the message carries (the ids of the lobby, 0x20 on from [`LOBBY_IDS`]'s
/// copy): cleared, then filled from the lobby ids before sending.
const MESSAGE_IDS: u32 = 0x4e3aec;
/// The dword after the message's ids, cleared before sending.
const MESSAGE_END: u32 = 0x4e3b0c;
/// The size of the message.
const MESSAGE_SIZE: u32 = 0x48;
/// The lobby ids ([`crate::layout::multiplayer::LOBBY_IDS`]) the message is built from.
const LOBBY_ID_TABLE: u32 = 0x4e3aac;

/// Guest `0x467f16`: copies the session block to [`SESSION_COPY`] ([`copy_session`]), then with
/// `mode` 6 receives a message into a stack buffer (the result is ignored), builds the lobby
/// message (the four ids at [`MESSAGE_IDS`] cleared, then the first [`LOBBY_COUNT`] lobby ids
/// copied in, the end dword cleared) and sends it to everyone (`send`, size 0x48); with 7
/// receives a message and, when that worked and its size is 0x48, stores it as the
/// [`LOBBY_MESSAGE`]. Any other mode does nothing more. `edi` is only passed to the receive call
/// as its default result.
#[port(0x467f16, abi = "eax=mode:u8, edi=edi:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn sync_lobby(ctx: &mut Ctx, mode: u8, edi: u32) {
    // The frame: 6 saved registers and 0x108 bytes of locals (a 0x100 byte buffer, then its size
    // and a spare word).
    ctx.with_stack(0x120, |ctx, esp| {
        ctx.wr32(esp + 0x100, 0x100);
        copy_session(ctx, SESSION_COPY);
        match mode {
            6 => {
                ctx.wr32(esp + 0x100, 0x100);
                receive(ctx, esp, esp + 0x100, esp + 0x104, edi);
                for i in 0..4 {
                    ctx.wr32(MESSAGE_IDS + i * 4, 0);
                }
                let end = (LOBBY_COUNT.get(ctx) as i32).wrapping_mul(4);
                let mut at = 0i32;
                while at < end {
                    at = at.wrapping_add(4);
                    let id = ctx.rd32(LOBBY_ID_TABLE.wrapping_add(at as u32).wrapping_sub(4));
                    ctx.wr32(MESSAGE_IDS.wrapping_add(at as u32).wrapping_sub(4), id);
                }
                ctx.wr32(esp + 0x100, MESSAGE_SIZE);
                ctx.wr32(MESSAGE_END, 0);
                send(ctx, 0, LOBBY_MESSAGE, MESSAGE_SIZE);
            }
            7 => {
                ctx.wr32(esp + 0x100, 0x100);
                let r = receive(ctx, esp, esp + 0x100, esp + 0x104, edi);
                if r == 0 && ctx.rd32(esp + 0x100) == MESSAGE_SIZE {
                    for i in 0..MESSAGE_SIZE {
                        let b = ctx.rd8(esp + i);
                        ctx.wr8(LOBBY_MESSAGE + i, b);
                    }
                }
            }
            _ => {}
        }
    });
}

/// Copies the string at `from` (with its NUL) to `to`.
fn copy_string(ctx: &mut Ctx, from: u32, to: u32) {
    let mut i = 0;
    loop {
        let c = ctx.rd8(from.wrapping_add(i));
        ctx.wr8(to.wrapping_add(i), c);
        if c == 0 {
            return;
        }
        i += 1;
    }
}

/// The address of the end (the NUL) of the string at `s`.
fn string_end(ctx: &Ctx, s: u32) -> u32 {
    let mut at = s;
    while ctx.rd8(at) != 0 {
        at = at.wrapping_add(1);
    }
    at
}

/// The text the lobby message starts with (the title of the host's session).
const HOST_PREFIX: u32 = 0x494ae5;

/// Guest `0x4694d4`: starts hosting: leaves the session, opens one named with the lobby title
/// ([`TITLE_TEXT`]) and creates the local player; 0 in AL when either fails. Then the list owner
/// is clan 0, clan 0 is a human ([`players::init_record`] controller 1) and clans 1 to 3 have no
/// controller, and the lobby message becomes the host text followed by the name of the list
/// cursor ([`CURSOR_NAMES`], 0x100 bytes each). Answers 1.
#[port(0x4694d4, frame = 0x10, abi = "-> al", check = 0x0220_632a)]
pub fn host_game(ctx: &mut Ctx) -> u8 {
    leave(ctx);
    if open_session(ctx, TITLE_TEXT) != 0 || create_local_player(ctx, TITLE_TEXT) != 0 {
        return 0;
    }
    LIST_OWNER.set(ctx, 0);
    players::init_record(ctx, 0, 1);
    for clan in 1..4 {
        players::init_record(ctx, clan, 0);
    }
    copy_string(ctx, HOST_PREFIX, LOBBY_MESSAGE);
    let end = string_end(ctx, LOBBY_MESSAGE);
    let name = CURSOR_NAMES.wrapping_add((LIST_CURSOR.get(ctx) as u32) << 8);
    copy_string(ctx, name, end);
    1
}

/// The session list `0x469597` joins from: the records of the sessions found, the instance id
/// index of each being the signed high byte of a dword at 0x4e5911 along the list cursor.
const SESSION_TABLE: u32 = 0x4e3280;
/// Where the session index of the cursor is stored: its high byte, the cursor being a byte offset.
const CURSOR_SESSION: u32 = 0x4e5911;

/// Guest `0x469597`: joins a game: leaves the session, joins the session whose index is the
/// signed top byte of the dword at [`CURSOR_SESSION`] plus the list cursor and creates the local
/// player (named with the lobby title). 1 in AL, or 0 when either fails.
#[port(0x469597, frame = 4, abi = "-> al", check = 0x8938_7b03, clobbers = "eflags")]
pub fn join_game(ctx: &mut Ctx) -> u8 {
    leave(ctx);
    let word = ctx.rd32(CURSOR_SESSION.wrapping_add(LIST_CURSOR.get(ctx) as u32));
    if join(ctx, SESSION_TABLE, ((word as i32) >> 24) as u32) != 0 || create_local_player(ctx, TITLE_TEXT) != 0 {
        return 0;
    }
    1
}

/// The search pattern appended to [`GAME_DIR`]: `\world\net\*.net`.
const NET_SAVES: u32 = 0x494a3c;

/// Copies the string at `src`, with its NUL, to `dst`, a byte at a time.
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

/// Guest `0x468018`: fills the lobby's cursor list ([`CURSOR_NAMES`], [`LIST_LIMIT`] entries)
/// and sorts it. Mode 6 lists the files matching [`GAME_DIR`] plus `\world\net\*.net`; mode 7
/// enumerates the DirectPlay sessions into [`SESSION_TABLE`] and takes their names; any other
/// mode keeps the list as it is. Each entry's index is stored in [`CURSOR_ORDER`], then the
/// names are sorted with `strcmp` (a selection-style exchange of every pair `i < j` that is out
/// of order), carrying the indexes along.
///
/// The file names are copied with no bound: past 30 entries they run into [`CURSOR_ORDER`].
#[port(0x468018, abi = "eax=mode:u8", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn scan_saves_and_sessions(ctx: &mut Ctx, mode: u8) {
    // The frame: 0x350 bytes of locals below six saved registers. The find record is at +0,
    // the search pattern at +0x140, the exchange buffer at +0x240.
    ctx.with_stack(0x368, |ctx, esp| {
        let (record, pattern, swap) = (esp, esp + 0x140, esp + 0x240);
        if mode == 6 {
            copy_str(ctx, pattern, GAME_DIR);
            let mut end = pattern;
            while ctx.rd8(end) != 0 {
                end = end.wrapping_add(1);
            }
            copy_str(ctx, end, NET_SAVES);
            LIST_LIMIT.set(ctx, 0);
            let pat = ctx.host_cstr(pattern);
            let (handle, data) = ctx.host().win32.find_first_file(&pat);
            if !data.is_empty() {
                ctx.host_wr_bytes(record, &data);
            }
            let mut more = 1u8;
            while handle != rl_host::win32::INVALID && more != 0 {
                let n = LIST_LIMIT.get(ctx);
                copy_str(ctx, CURSOR_NAMES.wrapping_add(n << 8), record + 0x2c);
                let (r, data) = ctx.host().win32.find_next_file(handle);
                if !data.is_empty() {
                    ctx.host_wr_bytes(record, &data);
                }
                more = r as u8;
                ctx.wr8(CURSOR_ORDER.wrapping_add(n), n as u8);
                LIST_LIMIT.set(ctx, n.wrapping_add(1));
            }
            ctx.host().win32.find_close(handle);
        } else if mode == 7 {
            super::enum_sessions(ctx, SESSION_TABLE, LIST_LIMIT.addr);
            let mut i: u16 = 0;
            while (i as i32) < LIST_LIMIT.get(ctx) as i32 {
                let src = SESSION_TABLE.wrapping_add(i as u32 * SESSION_RECORD);
                copy_str(ctx, CURSOR_NAMES.wrapping_add((i as u32) << 8), src);
                ctx.wr8(CURSOR_ORDER + i as u32, i as u8);
                i = i.wrapping_add(1);
            }
        }
        sort_cursor_list(ctx, swap);
    });
}

/// The exchange sort of [`scan_saves_and_sessions`], with `swap` as the buffer of a name.
fn sort_cursor_list(ctx: &mut Ctx, swap: u32) {
    let name = |k: u32| CURSOR_NAMES.wrapping_add(k.wrapping_mul(CURSOR_NAME_SLOT));
    let mut i: u16 = 0;
    while (i as i32) < LIST_LIMIT.get(ctx) as i32 {
        let mut j = i as u32 + 1;
        while ((j & 0xffff) as i32) < LIST_LIMIT.get(ctx) as i32 {
            let k = j & 0xffff;
            let (a, b) = (name(i as u32), name(k));
            if crate::crt::string::strcmp(ctx, a, b) > 0 {
                copy_str(ctx, swap, a);
                let order_i = ctx.rd8(CURSOR_ORDER + i as u32);
                copy_str(ctx, a, b);
                let order_k = ctx.rd8(CURSOR_ORDER + k);
                ctx.wr8(CURSOR_ORDER + i as u32, order_k);
                copy_str(ctx, b, swap);
                ctx.wr8(CURSOR_ORDER + k, order_i);
            }
            j = j.wrapping_add(1);
        }
        i = i.wrapping_add(1);
    }
}
