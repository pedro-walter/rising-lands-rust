//! Globals that belong to no larger record yet. Roles are *unverified* unless stated.

use rl_mem::{Global, view};

/// A byte read and written by `0x42c3b0` / `0x42c3b6`.
pub const SELECTION_BYTE: Global<u8> = Global::new(0x4e0730);

/// The last key of the step counter of `0x428ef1`.
pub const STEP_KEY: Global<u32> = Global::new(0x4e060c);
/// The step counter of `0x428ef1`: counts up to [`STEP_LIMIT`] while the key repeats.
pub const STEP_COUNT: Global<u16> = Global::new(0x4e0610);
/// The cap of [`STEP_COUNT`].
pub const STEP_LIMIT: Global<u16> = Global::new(0x49620a);
/// The last value stored with the step key by `0x428ef1`.
pub const STEP_VALUE: Global<u16> = Global::new(0x49620c);

/// The divisor of the periodic tick flag `0x475328` (a word, read as unsigned).
pub const TIMER_DIVISOR: Global<u16> = Global::new(0x4973ea);
/// Set to 1 by `0x475328` when the tick counter is a multiple of [`TIMER_DIVISOR`].
pub const PERIODIC_FLAG: Global<u8> = Global::new(0x509952);
/// The base of an 8 by 5 byte grid of flags: row `r` is at `GRID_8X5 + 5 * r`, rows 0-3 and
/// 4-7 are the two sets read by `0x474958` and `0x474991`. Role *unverified*.
pub const GRID_8X5: u32 = 0x508f30;

/// The 4096-byte ring buffer of the decompressor `0x47947f`; the first 0xfee bytes start as spaces.
pub const LZ_RING: u32 = 0x4973ee;

/// A pointer to a table of dwords indexed by a `u16`, read by `0x478a3b`. Role *unverified*.
pub const DWORD_TABLE_PTR: Global<u32> = Global::new(0x5099a4);

view! {
    /// A 16-byte slot written by `0x479c50` (four values that callers pass in); the highest slot
    /// index used is kept in [`SLOT_MAX`]. Roles *unverified*.
    pub Slot @ 0x5099b4, stride 0x10 {
        a: u32 @ 0x0,
        b: u32 @ 0x4,
        c: u32 @ 0x8,
        d: u32 @ 0xc,
    }
}
/// The highest slot index stored by `0x479c50`.
pub const SLOT_MAX: Global<u16> = Global::new(0x50a9b8);
