//! The DirectPlay session state of the multiplayer lobby. Roles are inferred from the ports in
//! [`crate::multiplayer`] and are *unverified*.

use rl_mem::{Array, Global};

/// The DirectPlay object (`IDirectPlay`); `0x46d0e5` calls its method at vtable offset 0x68.
pub const DPLAY_OBJECT: Global<u32> = Global::new(0x507db4);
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
