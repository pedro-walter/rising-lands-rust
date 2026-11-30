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
