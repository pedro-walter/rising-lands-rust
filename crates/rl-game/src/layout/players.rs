//! Player (clan) records, thefts and grudges. `docs/re/AI.md`, `docs/re/THIEF.md`.

use rl_mem::{Array, Global, Mem, view};

/// Pointer to the live player records ([`Player`]). `docs/re/AI.md`.
pub const PLAYERS_PTR: Global<u32> = Global::new(0x5080a8);

/// [`Player::controller`] values.
pub const CONTROLLER_NONE: u8 = 0;
pub const CONTROLLER_HUMAN: u8 = 1;
pub const CONTROLLER_AI: u8 = 2;

view! {
    /// A player record, 0x14 bytes, in the table at [`PLAYERS_PTR`] ([`player`]). It is reset only
    /// when a new game starts. `docs/re/AI.md`.
    pub Player, stride 0x14 {
        /// [`CONTROLLER_NONE`], [`CONTROLLER_HUMAN`] or [`CONTROLLER_AI`].
        controller: u8 @ 0x1,
        /// Bit per allied clan. Width *unverified*.
        ally_mask: u8 @ 0x6,
        /// `attitude[b]`: how much this clan likes clan `b`.
        attitude: [i16; 4] @ 0xc,
    }
}

/// Player record of `clan`.
pub fn player<M: Mem + ?Sized>(m: &M, clan: u32) -> Player {
    Player::from_addr(PLAYERS_PTR.get(m)).offset(clan as i32)
}

/// Thefts left per clan: 50 at map load; saved. `docs/re/THIEF.md`.
pub const STEAL_COUNTER: Array<u8> = Array::new(0x4e19bc, 4);

view! {
    /// Attitude events, 22 records of 16 bytes: delta, applies-to-everyone flag, counter,
    /// threshold (offsets and widths *unverified*). `docs/re/AI.md`.
    pub GrudgeEvent @ 0x497288, stride 16, count 22 {
        raw: [u8; 16] @ 0x0,
    }
}
