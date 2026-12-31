//! The multiplayer lobby: DirectPlay session lookups and the mapping between clans and player
//! ids ([`crate::layout::multiplayer`]). Nothing here is reached by the standard scenarios
//! (single player), so the ports are *unverified* beyond the unit tests.

use crate::layout::multiplayer::*;
use crate::layout::players::{CONTROLLER_HUMAN, player};
use crate::port::{Ctx, Mem, port};
use rl_host::dplay::SessionInfo;
use rl_mem::Array;

/// `Send`'s flag for a message that must arrive (`DPSEND_GUARANTEED`).
const SEND_GUARANTEED: u32 = 1;

/// The 16 bytes (a GUID) at `at`, as DirectPlay reads them.
fn host_guid(ctx: &Ctx, at: u32) -> [u8; 16] {
    let mut guid = [0; 16];
    guid.copy_from_slice(&ctx.host_bytes(at, 16));
    guid
}

/// The DirectPlay object a method is about to be called on. The original faults on a null one, as
/// when the session is lost in a game: the menu it goes back to released the object, and it receives
/// once more ([`commands::await_records`]).
fn object(ctx: &Ctx) -> u32 {
    let object = DPLAY_OBJECT.get(ctx);
    assert!(object != 0, "access violation: no DirectPlay object");
    object
}

/// `Open` of the DirectPlay object with the session description at `desc`.
fn open(ctx: &mut Ctx, object: u32, desc: u32, flags: u32) -> u32 {
    ctx.push_residue(&[object, desc, flags]);
    let word = |at: u32| {
        let b = ctx.host_bytes(desc.wrapping_add(at), 4);
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    };
    let session = SessionInfo {
        guid: host_guid(ctx, desc.wrapping_add(8)),
        app_guid: host_guid(ctx, desc.wrapping_add(0x18)),
        name: ctx.host_cstr(word(0x30)),
        max_players: word(0x28),
        flags: word(4),
        ..Default::default()
    };
    ctx.host().dplay.open(object, session, flags)
}

/// Guest `0x46c9a8`: returns 0 (a stub: no error).
#[port(0x46c9a8, abi = "-> eax", check = 0x20f3_6a03)]
pub fn no_error(_ctx: &mut Ctx) -> u32 {
    0
}

/// Guest `0x46cda9`: copies the 0x6a dwords of the session block to `dest` and returns 0, or
/// returns [`NO_SESSION`] when there are no remote players ([`REMOTE_COUNT`] is 0).
#[port(0x46cda9, abi = "eax=dest:u32 -> eax", check = 0x958a_b32f, clobbers = "eflags")]
pub fn copy_session(ctx: &mut Ctx, dest: u32) -> u32 {
    if REMOTE_COUNT.get(ctx) == 0 {
        return NO_SESSION;
    }
    for i in 0..0x6a {
        let v = ctx.rd32(SESSION_BLOCK + i * 4);
        ctx.wr32(dest.wrapping_add(i * 4), v);
    }
    0
}

/// The index of the first of the [`REMOTE_COUNT`] (signed) entries of `table` that is `value`.
fn find_remote(ctx: &Ctx, table: Array<u32>, value: u32) -> Option<u32> {
    let end = (REMOTE_COUNT.get(ctx) as i32).wrapping_mul(4);
    let mut at = 0i32;
    while at < end {
        let i = at as u32 / 4;
        if table.get(ctx, i) == value {
            return Some(i);
        }
        at += 4;
    }
    None
}

/// Guest `0x46d0e5`: sends (`Send`, guaranteed) the `size` bytes at `data` from the local player to
/// the remote player with id `id`, or to everyone for id 0 or an unknown one. The result is ignored.
#[port(
    0x46d0e5,
    abi = "eax=id:u32, edx=data:u32, ebx=size:u32",
    check = 0x4e2f_dfe7,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn send(ctx: &mut Ctx, id: u32, data: u32, size: u32) {
    let handle = if id == 0 { 0 } else { find_remote(ctx, REMOTE_IDS, id).map_or(0, |i| REMOTE_HANDLES.get(ctx, i)) };
    let (local, object) = (LOCAL_PLAYER_ID.get(ctx), object(ctx));
    ctx.push_residue(&[object, local, handle, SEND_GUARANTEED, data, size]);
    let bytes = ctx.host_bytes(data, size);
    ctx.host().dplay.send(object, local, handle, SEND_GUARANTEED, &bytes);
}

/// Guest `0x46d2d5`: the id of the remote player whose handle is the local player id
/// ([`LOCAL_PLAYER_ID`]), or 0.
#[port(0x46d2d5, abi = "-> eax", check = 0x7546_d777, clobbers = "eflags")]
pub fn local_remote_id(ctx: &mut Ctx) -> u32 {
    let local = LOCAL_PLAYER_ID.get(ctx);
    find_remote(ctx, REMOTE_HANDLES, local).map_or(0, |i| REMOTE_IDS.get(ctx, i))
}

/// Guest `0x46d70c`: the first clan 0-3 that is human ([`CONTROLLER_HUMAN`]) and has the player
/// id `net_id`, in AL, or 0xff in AL for none (the rest of EAX is kept).
#[port(0x46d70c, abi = "eax=net_id:u32 -> eax", check = 0x5ec9_dd58, clobbers = "eflags")]
pub fn clan_of_net_id(ctx: &mut Ctx, net_id: u32) -> u32 {
    for clan in 0..4u32 {
        let p = player(clan);
        if p.controller(ctx) == CONTROLLER_HUMAN && net_id == p.net_id(ctx) {
            return (net_id & !0xff) | clan;
        }
    }
    (net_id & !0xff) | 0xff
}

/// Guest `0x46d75b`: the first human clan 0-3 whose player id is not in the lobby list
/// ([`LOBBY_IDS`], [`LOBBY_COUNT`] entries), in AL, or 0xff in AL for none. The rest of EAX is
/// what the original leaves: the list length with its low byte replaced.
#[port(0x46d75b, abi = "-> eax", check = 0x5b55_3001, clobbers = "eflags")]
pub fn first_free_human(ctx: &mut Ctx) -> u32 {
    let count = LOBBY_COUNT.get(ctx) as i32;
    for clan in 0..4u32 {
        let p = player(clan);
        if p.controller(ctx) != CONTROLLER_HUMAN {
            continue;
        }
        let mut taken = false;
        for i in 0..count.max(0) as u32 {
            if p.net_id(ctx) == LOBBY_IDS.get(ctx, i) {
                taken = true;
            }
        }
        if !taken {
            return (count.max(0) as u32 & !0xff) | clan;
        }
    }
    0xff
}

/// Guest `0x4695d2`: moves the list cursor ([`LIST_CURSOR`]) by `delta`: 1 raises it unless that
/// would reach [`LIST_LIMIT`], 0xff lowers it unless it is 0, anything else does nothing.
#[port(0x4695d2, abi = "eax=delta:u8", check = 0xb1d4_1ba2, clobbers = "eax, eflags")]
pub fn move_cursor(ctx: &mut Ctx, delta: u8) {
    let at = LIST_CURSOR.get(ctx);
    match delta {
        1 => {
            if at as u32 + 1 != LIST_LIMIT.get(ctx) {
                LIST_CURSOR.set(ctx, at.wrapping_add(1));
            }
        }
        0xff if at != 0 => LIST_CURSOR.set(ctx, at - 1),
        _ => {}
    }
}

/// Fix C51: whether what a player's machine alone would do to the shared state (the pictures of the tiles he
/// sees, a gate he clicks, a proposal made to him) is done alike by every machine: in a network game only.
pub fn alike(ctx: &Ctx) -> bool {
    crate::layout::misc::SELECTION_BYTE.get(ctx) != 0 && ctx.rules().has(crate::rules::Fix::C51)
}

/// Fix C51: the word of a clan's command record, unused by the original (which sends it all the same), that
/// names the gate its player clicked: the building's number plus 1, 0 for none.
pub(crate) const GATE_WORD: u32 = 0xa;

/// Fix C51: puts the gate the player of `clan` clicks in this tick into the record that is about to be sent.
pub fn note_gate(ctx: &mut Ctx, clan: u8) {
    let gate = crate::buildings::kind_step::clicked_gate(ctx, clan).map_or(0, |id| id + 1);
    let record = ctx.rd32(crate::layout::sprites::RECORD_PTRS + clan as u32 * 4);
    ctx.wr16(record + GATE_WORD, gate);
}

/// Fix C51: opens or closes the gate that the record of `clan` names, on every machine in the same step.
pub fn run_gate(ctx: &mut Ctx, clan: u8) {
    let word = ctx.rd32(crate::layout::sprites::RECORD_PTRS + clan as u32 * 4) + GATE_WORD;
    let gate = ctx.rd16(word);
    ctx.wr16(word, 0);
    if gate != 0 && !newborn::is_gate(ctx, clan, gate - 1) {
        crate::buildings::kind_step::turn_gate(ctx, gate - 1, clan);
    }
}

/// Guest `0x45ec9f`: when the selection byte is set, sets word `+0xc` of the record block at
/// `RECORD_PTRS[index]` to 1 and sends that block with [`send`] (id 0, size 0x10). `index` is AL.
#[port(0x45ec9f, frame = 0x8, abi = "eax=index:u8", check = 0xddbb_ed35, clobbers = "eax, eflags")]
pub fn send_record_flag(ctx: &mut Ctx, index: u8) {
    if crate::misc::selection(ctx) != 0 {
        let record = ctx.rd32(crate::layout::sprites::RECORD_PTRS + index as u32 * 4);
        ctx.wr32(record + 0xc, 1);
        send(ctx, 0, record, 0x10);
    }
}

/// Draws centred text from a port whose frame has `frame` bytes of saved registers and locals:
/// the callee finds its arguments and return address (`ret_to`) where the original's call leaves
/// them, and its own frame below, where it reads stack words it never sets.
#[allow(clippy::too_many_arguments)]
pub(super) fn text_at(ctx: &mut Ctx, frame: u32, ret_to: u32, x0: u32, y0: u32, x1: u16, y1: u16, s: u32, font: u8) {
    ctx.with_stack(frame, |ctx, _| {
        // The return address the call leaves below its four stack arguments.
        let ret = ctx.sp().wrapping_sub(0x14);
        ctx.wr32(ret, ret_to);
        crate::text::draw_text_centred(ctx, x0, y0, x1, y1, s, font, 0, 0);
    });
}

/// Guest `0x4693e7`: draws the lobby text list: the title and then each entry (a row 0x19
/// pixels lower), the highlighted one in its own font. Nothing when the list is empty.
#[port(0x4693e7, abi = "", check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn draw_list(ctx: &mut Ctx) {
    if LIST_COUNT.get(ctx) == 0 {
        return;
    }
    let edge = (LIST_EDGE.get(ctx) >> 16) as u16;
    let (title, font) = (LIST_TITLE.get(ctx), LIST_FONT_TITLE.get(ctx));
    text_at(ctx, 24, 0x469433, 0, 0xf6, edge, 0x114, title, font);
    let mut y: u16 = 0x11e;
    let mut y1: u32 = 0x132;
    let mut i: u16 = 0;
    while i < LIST_COUNT.get(ctx) {
        let edge = (LIST_EDGE.get(ctx) >> 16) as u16;
        let highlight = LIST_HIGHLIGHT.get(ctx);
        let (entry, font) =
            if i == highlight { (highlight, LIST_FONT_HIGHLIGHT.get(ctx)) } else { (i, LIST_FONT_ENTRY.get(ctx)) };
        let s = ctx.rd32(LIST_TEXTS + entry as u32 * 4);
        text_at(ctx, 24, 0x469499, 0, y as i16 as i32 as u32, edge, y1 as u16, s, font);
        y = y.wrapping_add(0x19);
        y1 = y1.wrapping_add(0x19);
        i = i.wrapping_add(1);
    }
}

/// Guest `0x469613`: draws the three-row window of the cursor list: the frame (two filled
/// spans) and, for each of three rows from the cursor on, the name of its entry (256 bytes
/// from [`CURSOR_NAMES`], the entry 0 having none) while the entry does not pass
/// [`LIST_LIMIT`] (signed).
#[port(0x469613, abi = "", check = 0x0062_6813, clobbers = "eax, eflags")]
pub fn draw_cursor_list(ctx: &mut Ctx) {
    crate::sprites::fill_span_bytes(ctx, 0x37, 0x112, 0x136, 0x13f, 0x2a, 0);
    crate::sprites::fill_span_bytes(ctx, 0x37, 0x121, 0x136, 0x130, 0x37, 0);
    let mut cursor = LIST_CURSOR.get(ctx) as u32;
    let mut y: u16 = 0x112;
    let mut y1: u32 = 0x121;
    let mut row: u16 = 0;
    while row < 3 {
        let entry = cursor as u16 as u32;
        if entry as i32 > LIST_LIMIT.get(ctx) as i32 {
            break;
        }
        if entry != 0 {
            let s = CURSOR_NAMES.wrapping_add(entry << 8).wrapping_sub(0x100);
            text_at(ctx, 28, 0x4696d4, 0x37, y as i16 as i32 as u32, 0x136, y1 as u16, s, 1);
        }
        y1 = y1.wrapping_add(0xf);
        row += 1;
        y = y.wrapping_add(0xf);
        cursor = cursor.wrapping_add(1);
    }
}

/// Guest `0x4696de`: draws the lobby name panel: the backing store at [`PANEL_BACKING`], then
/// up to four names (64 bytes each from [`PLAYER_NAMES`], the list owner's first, the others in
/// order after it) for the first [`LOBBY_COUNT`] entries, 0xf pixels apart.
#[port(0x4696de, abi = "", check = 0x0062_6813, clobbers = "eax, eflags")]
pub fn draw_lobby_names(ctx: &mut Ctx) {
    let backing = PANEL_BACKING.get(ctx);
    crate::sprites::put_rect(ctx, 0x1d, 0x1aa, 0x100, 0x46, backing);
    let mut y1: u32 = 0x1b9;
    let mut y0: u32 = 0x1aa;
    let mut i: u32 = 0;
    while (i as u16) < 4 && ((i as u16) as i32) < LOBBY_COUNT.get(ctx) as i32 {
        let owner = crate::layout::units::LIST_OWNER.get(ctx) as u32;
        let at = i as u16 as u32;
        let name = if at == owner {
            PLAYER_NAMES
        } else if at < owner {
            PLAYER_NAMES + (at << 6) + 0x40
        } else {
            PLAYER_NAMES + (at << 6)
        };
        text_at(ctx, 28, 0x46974d, 0x1d, y0 as i16 as i32 as u32, 0x11d, y1 as u16, name, 1);
        y1 = y1.wrapping_add(0xf);
        y0 = y0.wrapping_add(0xf);
        i += 1;
    }
}

/// Guest `0x46ca5e`: enumerates the DirectPlay sessions into `dest` and stores their number at
/// `out`. A session description (0x50 bytes, the application id at +0x18) is given to
/// `EnumSessions` (vtable +0x34, no timeout, flags 1, callback [`SESSION_CALLBACK`], context
/// `dest`); when that worked, each session found has its players enumerated (+0x30, flags 0x80,
/// callback [`PLAYER_CALLBACK`], context the record of 0x1a8 bytes from `dest + 0x88`) and the
/// player count the callback left stored at record +0x80 of `dest`. Stops at the first failing
/// call, leaving `out` alone. Both enumerations go through [`dplay_calls`] (the callbacks run
/// without leaving the native call), as the stubs answer them.
#[port(0x46ca5e, abi = "eax=dest:u32, edx=out:u32", check = 0x77cb_673e, clobbers = "eax, edx, eflags")]
pub fn enum_sessions(ctx: &mut Ctx, dest: u32, out: u32) {
    let failed = ctx.with_stack(0x54, |ctx, esp| {
        crate::crt::string::memset(ctx, esp, 0, 0x50);
        ctx.wr32(esp, 0x50);
        for i in 0..4 {
            let v = ctx.rd32(APPLICATION_GUID + i * 4);
            ctx.wr32(esp + 0x18 + i * 4, v);
        }
        SESSION_COUNT.set(ctx, 0);
        dplay_calls::enum_sessions(ctx, esp, SESSION_CALLBACK, dest) != 0
    });
    if failed {
        return;
    }
    let (mut record, mut guid, mut i) = (dest, SESSION_GUIDS, 0i32);
    loop {
        let count = SESSION_COUNT.get(ctx);
        if i >= count as i32 {
            ctx.wr32(out, count);
            return;
        }
        SESSION_PLAYERS.set(ctx, 0);
        let context = record.wrapping_add(0x88);
        if dplay_calls::enum_players(ctx, guid, PLAYER_CALLBACK, context, 0x80) != 0 {
            return;
        }
        let players = SESSION_PLAYERS.get(ctx);
        ctx.wr32(record.wrapping_add(0x80), players);
        record = record.wrapping_add(SESSION_RECORD);
        guid = guid.wrapping_add(0x10);
        i += 1;
    }
}

/// Guest `0x46cb20`: creates a session named `name`: a session description (0x50 bytes with
/// the flags 0x44, at most 4 players, the application id and the name) is given to `Open`
/// (vtable +0x60, flags 2). The error code is answered when it fails. Otherwise the session
/// instance id is kept at [`OWN_SESSION_GUID`], the session block is cleared and filled with
/// the name (at most 0x7f bytes) and [`HOSTING`] and the sixth remote handle are set to 1; 0 is
/// answered.
#[port(0x46cb20, abi = "eax=name:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn open_session(ctx: &mut Ctx, name: u32) -> u32 {
    let object = object(ctx);
    ctx.with_stack(0x50, |ctx, esp| {
        crate::crt::string::memset(ctx, esp, 0, 0x50);
        ctx.wr32(esp, 0x50);
        ctx.wr32(esp + 4, 0x44);
        for i in 0..4 {
            let v = ctx.rd32(APPLICATION_GUID + i * 4);
            ctx.wr32(esp + 0x18 + i * 4, v);
        }
        ctx.wr32(esp + 0x28, 4);
        ctx.wr32(esp + 0x30, name);
        let r = open(ctx, object, esp, rl_host::dplay::OPEN_CREATE);
        if r != 0 {
            return r;
        }
        for i in 0..4 {
            let v = ctx.rd32(esp + 8 + i * 4);
            ctx.wr32(OWN_SESSION_GUID + i * 4, v);
        }
        crate::crt::string::memset(ctx, SESSION_BLOCK, 0, 0x1a8);
        crate::crt::string::strncpy(ctx, SESSION_BLOCK, name, 0x7f);
        HOSTING.set(ctx, 1);
        REMOTE_HANDLES.set(ctx, 5, 1);
        0
    })
}

pub mod ahead;
pub mod commands;
pub mod dplay_calls;
pub(crate) mod newborn;
pub(crate) mod screen;
pub(crate) mod session;
mod stale;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ahead_tests;

#[cfg(test)]
mod commands_tests;

#[cfg(test)]
mod await_tests;

#[cfg(test)]
mod fake_net;

#[cfg(test)]
mod lobby_tests;
