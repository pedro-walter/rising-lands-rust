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

/// A word read by `0x46937d`. Role *unverified*.
pub const WORD_4E2F6C: Global<u16> = Global::new(0x4e2f6c);

/// The save slot names, 0x20 bytes each (`SAVE_1`, ...), and the table of pointers to the save
/// file names (`save1.sav`, ...): `0x46b2f7` and `0x46b308`.
pub const SLOT_NAMES: u32 = 0x496fe8;
pub const SLOT_NAME_STRIDE: u32 = 0x20;
pub const SLOT_FILE_PTRS: u32 = 0x497128;
/// The number of save slots `0x46b305` reports.
pub const SLOT_COUNT: u8 = 10;
/// The guest strings `0x46c1b8` builds a mission's map name from: the prefix (`\World\Monde00`;
/// the two digits are overwritten with the mission number), the table of four rival name
/// pointers and the suffix.
pub const MAP_NAME_PREFIX: u32 = 0x494b27;
pub const RIVAL_NAME_PTRS: u32 = 0x497154;
pub const MAP_NAME_SUFFIX: u32 = 0x494b36;

/// The first and last slot ([`Slot`]) that `0x479cac` searches. Set by `0x479c9e`.
pub const SLOT_FIRST: Global<u16> = Global::new(0x50a9b4);
pub const SLOT_LAST: Global<u16> = Global::new(0x50a9b6);

/// A scroll offset that `0x47c7ca` moves in steps of 0x12, bounded by [`SCROLL_LIST_END`]. Role
/// *unverified* (a list in a panel).
pub const SCROLL_LIST_POS: Global<u16> = Global::new(0x511ff8);
/// Set to 1 by `0x47c7ca` when [`SCROLL_LIST_POS`] moved, else 0.
pub const SCROLL_LIST_MOVED: Global<u8> = Global::new(0x511ffa);
/// The bound of [`SCROLL_LIST_POS`]. Role *unverified*.
pub const SCROLL_LIST_END: Global<u16> = Global::new(0x511824);

/// The start-up probe `0x467e34` leaves here the address of its 20 MB block (freed again).
pub const PROBE_BLOCK: Global<u32> = Global::new(0x4e2f34);
/// A dword `0x467e34` clears. Role *unverified*.
pub const DWORD_4E2F38: Global<u32> = Global::new(0x4e2f38);
/// The bytes the game asked `GlobalAlloc` for through `0x467ea6`, summed (never reduced by frees).
pub const ALLOC_TOTAL: Global<u32> = Global::new(0x4e2f3c);
/// The size of the block `0x467e34` allocates and frees at start-up.
pub const PROBE_SIZE: u32 = 0x140_0000;

/// The count of entries of the list `0x469320` steps through ([`LIST_CURSOR`] stays below it).
pub const LIST_COUNT: Global<u16> = Global::new(0x4e2f40);
/// The cursor of that list.
pub const LIST_CURSOR: Global<u16> = Global::new(0x4e2f6c);

/// Set to 1 by `0x40f8aa` when it shows the step box. Role *unverified*.
pub const STEP_BOX_SHOWN: Global<u8> = Global::new(0x49a041);

/// Nonzero: the progress gauge of the panel is placed by the minimap overlay's position (read by
/// `0x471830`). Role *unverified*.
pub const GAUGE_BY_MINIMAP: Global<u8> = Global::new(0x497285);
