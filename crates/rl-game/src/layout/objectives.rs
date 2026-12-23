//! Mission objectives and zones. `docs/re/OBJECTIVES.md`.

use rl_mem::{Array, Global, view};

view! {
    /// An objective slot, 10 bytes; 10 slots (unused ones start with 0xff). `docs/re/OBJECTIVES.md`.
    pub Objective @ 0x4e1d20, stride 10, count 10 {
        /// Objective type (0 = food stock >= value, ...); 0xff in an unused slot. Read as a byte
        /// here; the note gives no width.
        kind: u8 @ 0x0,
        /// The value. Offset *unverified* (the note lists type, u16 value, u16 zones[3]).
        value: u16 @ 0x2,
        /// Zone ids ([`Zone`]). Offset *unverified*.
        zones: [u16; 3] @ 0x4,
    }
}

/// Per objective slot: done. `docs/re/OBJECTIVES.md`.
pub const OBJECTIVE_DONE: Array<u8> = Array::new(0x4e1d88, 10);

/// Set on victory. `docs/re/OBJECTIVES.md`.
pub const VICTORY_FLAG: Global<u8> = Global::new(0x4e1d84);

/// Rivals in the zone (missions 8 and 13); picks the mission 9 variant. `docs/re/OBJECTIVES.md`.
pub const RIVALS_IN_ZONE: Global<u8> = Global::new(0x4e1d85);

/// Ticks on which the objectives held; 100 leads to the end screen. Width *unverified*.
/// `docs/re/OBJECTIVES.md`.
pub const OBJECTIVE_DONE_TICKS: Global<u16> = Global::new(0x4e061c);

/// [`OBJECTIVE_DONE_TICKS`] as the dword the game tick counts.
pub const DONE_TICKS: Global<u32> = Global::new(OBJECTIVE_DONE_TICKS.addr);

/// Whether the objectives are met, or the game is lost (`objectives::check`).
pub const OBJECTIVES_MET: Global<u8> = Global::new(0x4e05a0);

/// The locked block of objective graphics loaded by `0x45a4c1` and freed by `0x45a5f8`; 0 when
/// none is loaded.
pub const OBJECTIVE_GFX: Global<u32> = Global::new(0x4e1d9c);

view! {
    /// A zone: a rectangle of cells, inclusive; up to 400. `docs/re/OBJECTIVES.md`.
    pub Zone @ 0x50c614, stride 10, count 400 {
        x1: u16 @ 0x0,
        y1: u16 @ 0x2,
        x2: u16 @ 0x4,
        y2: u16 @ 0x6,
        spare: u16 @ 0x8,
    }
}

view! {
    /// A record of the second table of zones, right behind the first ([`Zone`]). Roles *unverified*.
    pub ZoneB @ 0x50d5b4, stride 10, count 100 {
        /// 200 in a free record.
        kind: u8 @ 0x0,
        b1: u8 @ 0x1,
        w2: u16 @ 0x2,
        b4: u8 @ 0x4,
        b5: u8 @ 0x5,
        w6: u16 @ 0x6,
        b8: u8 @ 0x8,
        b9: u8 @ 0x9,
    }
}
/// The dword behind the [`ZoneB`] table, cleared when it is loaded.
pub const ZONE_B_COUNTER: Global<u32> = Global::new(0x50d99c);
