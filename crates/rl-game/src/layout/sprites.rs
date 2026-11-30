//! The sprite and screen-buffer globals of the blit routines in [`crate::sprites`]. Roles are
//! inferred from the ports; *unverified* where said.

use rl_mem::Global;

/// The row stride in bytes of the screen buffer at [`SCREEN_BUFFER`] (a dword, signed multiply).
pub const SCREEN_STRIDE: Global<u32> = Global::new(0x4e17a0);
/// A pointer to the byte-per-pixel screen buffer the blits draw into.
pub const SCREEN_BUFFER: Global<u32> = Global::new(0x508f70);
/// Pointer to the table of sprite records, one dword pointer per sprite, indexed from 1.
/// A sprite record: width word at +0, height word at +2, pointer to the pixel data at +8.
/// (`inventory/globals.csv` also lists it as `record_field`.)
pub const SPRITE_TABLE: Global<u32> = Global::new(0x508f6c);
/// The screen size in pixels, two words (width, height); a width of 0x280 selects the layout of
/// the 640-wide screen in `0x45da4e`.
pub const VIEW_LIMITS: u32 = 0x49a018;
/// The clip rectangle of the map view, four words: top row, bottom row, left column, right column
/// (all inclusive).
pub const VIEW_RECT: u32 = 0x49a01c;

/// Colour remap tables (pointers to 256-byte tables) used by the `0x45f7ba` family and by
/// `0x45b074`; which palette each one is *unverified*.
pub const REMAP_A: Global<u32> = Global::new(0x4e24b4);
pub const REMAP_B: Global<u32> = Global::new(0x4e24b8);
pub const REMAP_C: Global<u32> = Global::new(0x4e24bc);
pub const REMAP_D: Global<u32> = Global::new(0x4e24c4);

/// The 120 scattered points of `0x45abd0` (rain or snow, role *unverified*): 6-byte entries,
/// x word at +0 (0..0x1fe), y word at +2 (0..0x1be), a phase byte at +4 (0..3).
pub const POINTS: u32 = 0x4e1da0;
/// Entries in [`POINTS`].
pub const POINT_COUNT: u32 = 0x78;
/// Two words and a byte read by `0x45ac31` (a mode byte at +0, two signed words at +2 and +4):
/// how [`POINTS`] drift. *Unverified*.
pub const POINT_DRIFT: u32 = 0x496d2c;

/// A pointer to an array of dword pointers (indexed by a byte, the clan *unverified*), each to a
/// byte array indexed by unit type (`0x44f98a`).
pub const CLAN_TYPE_BYTES: Global<u32> = Global::new(0x4e199c);
/// A 26 by 26 table of words indexed `[unit type][unit type]` (`0x456d92`). Role *unverified*.
pub const UNIT_PAIR_WORDS: u32 = 0x4e1a3c;

/// A byte read by `0x4581b6`. Role *unverified*.
pub const BYTE_4E1B0E: Global<u8> = Global::new(0x4e1b0e);
/// A dword counter raised by `0x45d015`. Role *unverified*.
pub const COUNTER_496D40: Global<u32> = Global::new(0x496d40);
/// The 10 six-byte entries `0x45e88f` resets to `(0x29b1, 1, 0)` (three words each).
pub const DEFAULT_TABLE: u32 = 0x4e2410;
/// Set to 1 by `0x45e88f` when it found an entry different from the default.
pub const DEFAULT_TABLE_DIRTY: Global<u8> = Global::new(0x4e05a2);
/// A table of dword pointers to 10-byte records of five words, indexed by a byte (`0x45ecd4`).
pub const RECORD_PTRS: u32 = 0x4e2458;
/// The count of the three-byte entries appended by `0x45f5ac` at [`LOG_ENTRIES`].
pub const LOG_COUNT: Global<u8> = Global::new(0x4e24e1);
/// Three-byte entries appended by `0x45f5ac`.
pub const LOG_ENTRIES: u32 = 0x4e24e4;

/// Five dword pointers to 256-byte colour tables (`0x45ff61` fills them; `0x45f850` maps bytes
/// through one). Tables 0-3 are the identity, table 4 the identity too; entries `0xa0..0xa8`
/// get the tint colours of [`TINT_SOURCE`].
pub const TINT_TABLES: u32 = 0x4e24c8;
/// The first entry of each of the [`TINT_TABLES`] at `0xa0` (one byte per table), what
/// `0x46003b` answers.
pub const TINT_COLOURS: u32 = 0x4e24dc;
/// 32 bytes copied by `0x45ff61`: four runs of eight colours for tables 1 to 3 (offset 0, 8 and
/// 0x10; the fourth run is unused).
pub const TINT_SOURCE: u32 = 0x496d4c;
/// The first of the eight tint entries in a table.
pub const TINT_FIRST: u32 = 0xa0;
