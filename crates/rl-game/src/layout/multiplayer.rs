//! The DirectPlay session state of the multiplayer lobby. Roles are inferred from the ports in
//! [`crate::multiplayer`] and are *unverified*.

use rl_mem::{Array, Global};

/// The DirectPlay object (`IDirectPlay`); `0x46d0e5` calls its method at vtable offset 0x68.
pub const DPLAY_OBJECT: Global<u32> = Global::new(0x507db4);
/// The number of the provider [`DPLAY_OBJECT`] was made for (`0x46c9d3`).
pub const PROVIDER: Global<u32> = Global::new(0x507e64);
/// The 16-byte id of the DirectPlay interface `0x46c9d3` asks for.
pub const INTERFACE_GUID: u32 = 0x49598c;
/// The id of this machine's player in the session.
pub const LOCAL_PLAYER_ID: Global<u32> = Global::new(0x507e68);
/// How many entries [`REMOTE_IDS`] and [`REMOTE_HANDLES`] hold (read as signed).
pub const REMOTE_COUNT: Global<u32> = Global::new(0x507efc);
/// A block of 0x6a dwords copied out by `0x46cda9`; empty (count 0) until a session is joined.
pub const SESSION_BLOCK: u32 = 0x507e7c;
/// Player ids of the session, parallel to [`REMOTE_HANDLES`].
pub const REMOTE_IDS: Array<u32> = Array::new(0x508004, 8);
/// The second id of each [`REMOTE_IDS`] entry (what `0x46d0e5` passes to the send call).
pub const REMOTE_HANDLES: Array<u32> = Array::new(0x508024, 8);
/// The returned error when there is no session: `0xcafe0000`.
pub const NO_SESSION: u32 = 0xcafe_0000;

/// The number of entries of [`LOBBY_IDS`].
pub const LOBBY_COUNT: Global<u32> = Global::new(0x4e39a4);
/// The ids already taken in the lobby; `0x46d75b` skips clans whose id is listed.
pub const LOBBY_IDS: Array<u32> = Array::new(0x4e3aac, 8);

/// The list cursor stepped by `0x4695d2`, and its limit (exclusive).
pub const LIST_CURSOR: Global<u16> = Global::new(0x4e5932);
pub const LIST_LIMIT: Global<u32> = Global::new(0x4e3920);

/// The session enumeration (`0x46ca5e`): the number of sessions found (set by the callback at
/// `0x46d4df`), the number of players of the session being counted (set by the callback at
/// `0x46d49c`), the 16-byte session instance ids and the records of 0x1a8 bytes it fills.
pub const SESSION_COUNT: Global<u32> = Global::new(0x507e5c);
pub const SESSION_PLAYERS: Global<u32> = Global::new(0x507e60);
pub const SESSION_GUIDS: u32 = 0x507e18;
/// The record stride of an enumerated session.
pub const SESSION_RECORD: u32 = 0x1a8;
/// The instance id of the session this machine created (`0x46cb20`), 16 bytes before
/// [`SESSION_BLOCK`].
pub const OWN_SESSION_GUID: u32 = 0x507e6c;
/// Set to 1 when this machine hosts a session (`0x46cb20`), with entry 5 of [`REMOTE_HANDLES`].
pub const HOSTING: Global<u32> = Global::new(0x507f00);
/// The 16-byte application id every session description carries.
pub const APPLICATION_GUID: u32 = 0x495a0c;
/// The guest callbacks DirectPlay is given: for sessions and for players.
pub const SESSION_CALLBACK: u32 = 0x46d4df;
pub const PLAYER_CALLBACK: u32 = 0x46d49c;
/// The `DirectPlayEnumerate` callback ([`name_callback`](crate::multiplayer::session::name_callback)).
pub const NAME_CALLBACK: u32 = 0x46d55c;

/// The lobby list text of `0x4693e7`: the number of entries, the pointer of each, the highlighted
/// one, the title and the fonts of the title, the entries and the highlighted one.
pub const LIST_COUNT: Global<u16> = Global::new(0x4e2f40);
pub const LIST_TEXTS: u32 = 0x4e2f44;
pub const LIST_HIGHLIGHT: Global<u16> = Global::new(0x4e2f6c);
pub const LIST_TITLE: Global<u32> = Global::new(0x4e2f70);
pub const LIST_FONT_TITLE: Global<u8> = Global::new(0x4e2f74);
pub const LIST_FONT_ENTRY: Global<u8> = Global::new(0x4e2f75);
pub const LIST_FONT_HIGHLIGHT: Global<u8> = Global::new(0x4e2f76);
/// A dword whose high word is the right edge of the list texts.
pub const LIST_EDGE: Global<u32> = Global::new(0x49a016);
/// The backing store of the lobby name panel and the player names (64 bytes each).
pub const PANEL_BACKING: Global<u32> = Global::new(0x4e1778);
pub const PLAYER_NAMES: u32 = 0x4e39ac;
/// Names for the cursor list (256 bytes each, from entry 1).
pub const CURSOR_NAMES: u32 = 0x4e3b14;
/// The byte size of a [`CURSOR_NAMES`] entry.
pub const CURSOR_NAME_SLOT: u32 = 0x100;
/// For each [`CURSOR_NAMES`] entry, the index it had before the list was sorted (a byte each;
/// `0x46cbc6` joins the session of that index).
pub const CURSOR_ORDER: u32 = 0x4e5914;
/// The directory the game runs from (a string; the `\world\net\*.net` saves are under it).
pub const GAME_DIR: u32 = 0x509494;

/// The name (a string of up to 0x3f bytes in a slot of 0x40) of each remote player, parallel to
/// [`REMOTE_IDS`] (`0x46ce8c`, `0x46cc70`).
pub const REMOTE_NAMES: u32 = 0x507f04;
/// Entry 4 on from [`REMOTE_IDS`]: `0x46ce8c` stores the index of a new player there.
pub const REMOTE_INDEXES: Array<u32> = Array::new(0x508014, 4);
/// Set to 1 once the local player exists (`0x46cc70`) and cleared when it is destroyed
/// (`0x46cdd2`): entry 6 of [`REMOTE_HANDLES`].
pub const LOCAL_CREATED: Global<u32> = Global::new(0x50803c);
/// Set to 1 once a session is open (`0x46cb20`, `0x46cbc6`) and cleared by `0x46cdd2`: entry 5
/// of [`REMOTE_HANDLES`].
pub const SESSION_OPEN: Global<u32> = Global::new(0x508038);
/// The callback `0x46cc70` gives `EnumPlayers` to list the players of its session.
pub const REMOTE_PLAYER_CALLBACK: u32 = 0x46d430;
/// The result codes `0x46ce8c` answers (`0xcafe0000` and a number): unknown message, a player
/// joined, a player left, the session was lost, the host changed, the session was closed.
pub const RECV_UNKNOWN: u32 = 0xcafe_0001;
pub const RECV_JOINED: u32 = 0xcafe_0003;
pub const RECV_LEFT: u32 = 0xcafe_0004;
pub const RECV_LOST: u32 = 0xcafe_0005;
pub const RECV_NEW_HOST: u32 = 0xcafe_0006;
pub const RECV_NO_DATA: u32 = 0xcafe_0007;

/// The number of entries of the session list `0x46d55c` fills, and its 16 byte instance ids.
pub const ENUM_COUNT: Global<u32> = Global::new(0x507e58);
pub const ENUM_GUIDS: u32 = 0x507db8;

/// The DirectPlay provider names `0x46c9ac` fills for the provider list (0x80 bytes each) and
/// their count (a dword, compared signed).
pub const PROVIDER_NAMES: u32 = 0x4e2f7c;
pub const PROVIDER_NAME_SLOT: u32 = 0x80;
pub const PROVIDER_COUNT: Global<u32> = Global::new(0x4e327c);
/// The local player's lobby name: `DEFAULT NAME`, replaced by the user name, then the separator
/// and the computer name ([`COMPUTER_NAME`]) appended (`0x4682bb`, screens 6 and 7).
pub const PLAYER_NAME: u32 = 0x4e03a0;
pub const COMPUTER_NAME: u32 = 0x4e04a0;
/// The backing stores of the lobby title bar and bottom strip (dwords; the name panel's is
/// [`PANEL_BACKING`]), allocated when the lobby is entered and freed when it is left.
pub const TITLE_BACKING: Global<u32> = Global::new(0x4e1774);
pub const STRIP_BACKING: Global<u32> = Global::new(0x4e177c);

/// The receive buffer of the command loop `0x45ea7c`: entry 4 of
/// [`crate::layout::sprites::RECORD_PTRS`] (allocated with the other record blocks), replaced by a
/// larger block when a message does not fit.
pub const INCOMING_BUFFER: Global<u32> = Global::new(0x4e2468);
/// The size of [`INCOMING_BUFFER`]: entry 4 of the record sizes at `RECORD_PTRS + 0x14`.
pub const INCOMING_SIZE: Global<u32> = Global::new(0x4e247c);
/// Set to 1 for a clan when `0x45ea7c` received its record block, cleared when its player left.
pub const RECORD_RECEIVED: Array<u32> = Array::new(0x4e2484, 4);
/// Set to 1 by `0x45ea7c` once every other lobby player's record block arrived (never cleared
/// there).
pub const ALL_RECEIVED: Global<u32> = Global::new(0x4e24ac);

/// Memory of the image that is local to each peer of a network game by design: `len` bytes at
/// `addr`, then at `addr + stride`, ... `count` times. Left out of the shared-state hash of the
/// two-copy harness (`rl_hybrid::mp`, MP-01), and to be left out of a resync (MP-02). Found by
/// comparing the memory of a host and a joiner step by step (`batches/MP-01.md`, Result).
#[derive(Clone, Copy, Debug)]
pub struct Local {
    pub addr: u32,
    pub len: u32,
    pub stride: u32,
    pub count: u32,
    pub what: &'static str,
}

const fn one(addr: u32, len: u32, what: &'static str) -> Local {
    Local { addr, len, stride: 0, count: 1, what }
}

pub const LOCAL_STATE: &[Local] = &[
    one(0x496204, 0xa, "input: map arrow, site kind, spell section, theft kind, key repeat cap and value"),
    one(0x496394, 4, "fps text (clock)"),
    one(0x4963c0, 2, "info panel unit"),
    one(0x496ac2, 4, "view: group row drawn, panel gauge building"),
    // P6-69: with the focus tick below, set where the player hears that one of his units is hit.
    one(0x496ac8, 4, "sound: channel of the alarm"),
    one(0x496acc, 2, "view: focus tile"),
    one(0x496d48, 4, "slot row mode and highlight"),
    one(0x496fdc, 4, "CD track number (drawn from the shake table, below, when the last one ends by the clock)"),
    // P6-88: the rest of what a player's keys, pointer and screens leave behind.
    one(0x497284, 2, "frames between two pictures (F1 to F4); gauge by the minimap (Tab)"),
    one(0x498f14, 0x58, "sound: volumes, pair stack tops, channel top"),
    one(0x499162, 8, "C runtime: where the last stream read stopped"),
    one(
        0x49a010,
        0x4c,
        "pointer, view rectangles, rubber band, text box, last scroll, fog sprite cache, cursor, digit key",
    ),
    Local { addr: 0x49a1c8, len: 4, stride: 0x114, count: 1000, what: "buildings: sound channel (+0x100)" },
    // P6-88: read by the row and what draws it alone; an order says what was chosen, not where in the row.
    Local { addr: 0x4dd6ec, len: 2, stride: 0x68, count: 88, what: "what a building offers: first entry shown (+4)" },
    one(0x4dfb44, 1, "strength of the screen shake (ages as frames are shown)"),
    one(0x4dfb9b, 1, "sound: the player has heard that a building of his is hit"),
    one(0x4e05a2, 1, "slot row: dirty"),
    one(0x4e05a8, 8, "input: minimap and window drags, map arrow frame, cursor mode"),
    one(0x4e05b0, 5, "input: first click of a gathering order"),
    // P6-87: the costs too, or pointing at a portrait of the panel is a drift.
    one(0x4e060c, 0xe, "input: key repeat key and count; the costs shown of what the pointer is on"),
    one(0x4e0628, 6, "input: first unit of the list as last read; second pointer sprite"),
    one(0x4e1774, 0xc, "lobby: screen bytes saved under the texts"),
    one(0x4e1788, 0x25, "video: DirectDraw objects, stride and locks (made anew with F11); info panel"),
    one(0x4e17ae, 0xb, "frame count, fps and last tick (clock); info panel mode"),
    one(0x4e19b0, 6, "input: rubber band dragged, from and to tiles"),
    one(0x4e19c0, 4, "view: focus tick"),
    // P6-69: counted from the local player's side each step; read by the objectives only, not in a network game.
    one(0x4e1a38, 4, "units alive: of other clans, of the own"),
    one(
        0x4e1b0c,
        0x10c,
        "movie of a message: counter, playing, record, flag, path (the local player's only; the game does not step while it plays)",
    ),
    one(0x4e2410, 0x3c, "slot row of the bottom panel"),
    one(0x4e2480, 1, "command owner (the list owner)"),
    one(0x4e2484, 0x10, "record received, per clan (the own clan's never is)"),
    // MP-02: set by the first empty receive after every record arrived, so by step 2 or 3 as the
    // messages come in (the intermittent step-2 drift of MP-01); only the waiting reads it.
    one(0x4e24ac, 4, "all records received once (when: message timing)"),
    // Stockpile entries [clan * 4 + kind]: +4 the figure shown, +6 its step bits.
    Local { addr: 0x4e2eac, len: 4, stride: 8, count: 16, what: "stockpile: figure shown and step bits" },
    one(0x4e2f28, 0xc, "CD: playing, open, repeat, track count, end of the track (clock)"),
    one(0x4e2f3c, 4, "bytes asked for on the heap, summed"),
    one(0x4e2f40, 0x2e, "menu list: count, texts, highlight"),
    one(0x4e2f70, 7, "menu list: title and fonts"),
    // A player with the menu of Escape open is on another screen, and the game goes on.
    one(0x4e2f78, 4, "screen, whether it was widened, frame kept while it is left"),
    one(0x4e3280, 0x6a0, "lobby: sessions found (joiner)"),
    one(0x4e3920, 4, "lobby: list limit"),
    one(0x4e39a8, 4, "session copy: 1 on the host"),
    one(0x4e3ac0, 4, "lobby ids [5]: 1 on the host"),
    one(0x4e3b14, 0x1e20, "lobby: cursor names, order and cursor"),
    one(0x4e7754, 0x20604, "message queue and its write index: texts from the local player's view"),
    one(0x507d58, 2, "message queue: full"),
    one(0x507d68, 8, "minimap: place, and where it was taken"),
    one(0x507e18, 0x64, "DirectPlay: session ids, counts, provider, own player id, own session"),
    one(0x507f00, 4, "DirectPlay: hosting"),
    one(0x508004, 0x40, "DirectPlay: remote ids, indexes, handles; the list owner (0x508041)"),
    one(0x508720, 8, "view x, y and size"),
    one(0x508f64, 8, "pictures of the research screen and of the menu"),
    one(0x508f70, 4, "screen buffer (while it is locked)"),
    one(0x508f8f, 4, "view: every group row shown (Space), frame round it (plus and minus)"),
    one(0x5099a8, 0xb, "input: scroll, pointer zone, button flags"),
    one(0x5099b4, 0x1006, "screen click zones (slot table) and the last one used"),
    one(0x52137c, 0xeb4, "sound: channels, music, banks, pair stacks, variant counter, DirectSound, scratch block"),
    one(0x5223d8, 0x10, "sound: channels of sounds beside a building's own (C34)"),
];

/// Heap blocks local to each peer, found from a pointer in the image (see [`LOCAL_STATE`]).
#[derive(Clone, Copy, Debug)]
pub enum LocalHeap {
    /// The block the dword at `.0` points into.
    Block(u32, &'static str),
    /// The block the dword at `.0` points into is a table of pointers to records, each with a
    /// pointer at +8 (sprites): the table, the records and what they point at.
    Table(u32, &'static str),
    /// The block the dword at `.0` points into has such a table at the pointer at +4: a block file's pictures.
    Pictures(u32, &'static str),
    /// For each of `count` dwords from `at`: `len` bytes at the pointer plus `off`.
    Field { at: u32, count: u32, off: u32, len: u32, what: &'static str },
    /// The blocks the dwords at `at`, `at + stride`, ... (`count` of them) point into.
    Pointed { at: u32, count: u32, stride: u32, what: &'static str },
    /// The block the dword at `at` points into holds `size`-byte records: `len` bytes at `off` of each.
    Records { at: u32, size: u32, off: u32, len: u32, what: &'static str },
    /// The block the dword at `at` points into holds pointers to blocks of such records.
    RecordTables { at: u32, size: u32, off: u32, len: u32, what: &'static str },
}

pub const LOCAL_HEAP: &[LocalHeap] = &[
    LocalHeap::Block(0x49a050, "fog-shaded tile sprite cache"),
    LocalHeap::Block(0x507d5c, "minimap pixels shown"),
    LocalHeap::Block(0x49a03c, "screen bytes saved under the text box"),
    LocalHeap::Table(0x508f6c, "sprite cache (loaded as drawn)"),
    // P6-88.
    LocalHeap::Block(0x4990bc, "heap of the C runtime (buffers of files)"),
    LocalHeap::Block(0x4e24b0, "palette (its moving colours go round as pictures are shown)"),
    LocalHeap::Pictures(0x508f64, "pictures of the research screen"),
    LocalHeap::Pictures(0x508f68, "pictures of the menu (loaded with Escape)"),
    LocalHeap::Block(0x4e1774, "lobby: title backing"),
    LocalHeap::Block(0x4e1778, "lobby: panel backing"),
    LocalHeap::Block(0x4e177c, "lobby: strip backing"),
    LocalHeap::Field { at: 0x4e2458, count: 4, off: 0xc, len: 4, what: "record blocks: present flag" },
    // Clan 4's block: the local input puts a selection there too; no network game runs it.
    LocalHeap::Field { at: 0x4e2468, count: 1, off: 0, len: 0x10, what: "record block of clan 4" },
    LocalHeap::Block(0x52222c, "sound: scratch block"),
    LocalHeap::Block(0x521fb4, "sound: buffer holder of the music and speech channel"),
    LocalHeap::Pointed { at: 0x52211c, count: 40, stride: 4, what: "sound: pair stack entries" },
    LocalHeap::Records { at: 0x4e19a0, size: 0x114, off: 0x104, len: 4, what: "units: sound channel" },
    // P6-69: written where the local player sees or owns the unit; read to stop a sound only.
    LocalHeap::Records { at: 0x4e19a0, size: 0x114, off: 0xf9, len: 1, what: "units: sound flag" },
    LocalHeap::RecordTables { at: 0x4e19b8, size: 0x68, off: 4, len: 2, what: "what a unit offers: first entry shown" },
];

/// Local as well with fix C51, without which the pictures of the tiles depend on it: the next entry of the
/// shake table ([`crate::layout::video::SHAKE_INDEX`]), used up by what a peer draws.
pub const LOCAL_WITH_C51: Local = one(0x4e1d18, 1, "next entry of the shake table");

/// Local as well with fix C53, without which what a player does in the barter screen depends on them: what his own
/// screen shows of a barter. The lists, pages and states of the barters are shared.
pub const LOCAL_WITH_C53: &[Local] = &[
    one(0x496ed4, 2, "barter screen: the asker's arrow up (as drawn)"),
    one(0x496eec, 2, "barter screen: the asker's arrow down"),
    one(0x496f04, 2, "barter screen: the other's arrow up"),
    one(0x496f1c, 2, "barter screen: the other's arrow down"),
    one(0x496f80, 5, "barter screen: y; the last pick (forgotten when drawn)"),
    one(0x496f88, 4, "barter screen: the side pointed at, per clan"),
    one(0x496fd8, 1, "click taken by the barter screen or a market"),
    one(0x4e2906, 0x10, "barter screen: x, drag, first rows shown, the number shown at a pick (counts frames)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_local_state_entry_is_one_record() {
        let l = one(0x1000, 4, "x");
        assert_eq!((l.addr, l.len, l.stride, l.count, l.what), (0x1000, 4, 0, 1, "x"));
    }
}
