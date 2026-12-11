//! Globals that belong to no larger record yet. Roles are *unverified* unless stated.

use rl_mem::{Array, Global, view};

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

/// The scroll byte (a signed shake offset, see [`VIEW_OFFSET_BYTE`]) the F8-F9 keys keep for the
/// next screen switch (`0x40f645` copies it back). Role *unverified*.
pub const VIEW_OFFSET_SAVED: Global<u8> = Global::new(0x508f91);
/// Set to 1 when `0x4682bb` switched to the 800 by 600 mode for the menus (the view limit was
/// 640); entering the game screen switches back and clears it.
pub const WIDE_MENUS: Global<u8> = Global::new(0x4e2f79);
/// The scroll byte (sign-extended to a word) `0x4682bb` keeps while the game screen is left; the
/// low byte goes back to [`VIEW_OFFSET_BYTE`] when the game screen is entered again.
pub const SCROLL_KEPT: Global<u16> = Global::new(0x4e2f7a);
/// Set to 1 when the scroll byte grows (the black bars of the large view are then filled again by
/// `0x417698`, which clears it).
pub const VIEW_REFILL: Global<u8> = Global::new(0x508f92);
/// The palette argument of `0x43ee31` (a dword; role *unverified*).
pub const PALETTE_ARG: Global<u32> = Global::new(0x4e24b0);
/// The name of the picture `0x40f645` draws behind the view (a string).
pub const PICTURE_NAME: u32 = 0x4941b4;
/// The string `0x417698` centres on screen 0x14.
pub const SCREEN_TEXT: u32 = 0x4941c1;
/// The frames `0x417698` waits (on top of one) for between two presents of the game screen; also
/// set to 1 to 4 by the keys F1-F4 (a byte of the section data at `0x497284`). Role *unverified*.
pub const DRAW_EVERY: Global<u8> = Global::new(0x497284);
/// A phase counter of the panel animations (a dword).
pub const ANIM_TICK: Global<u32> = Global::new(0x508f84);
/// Panel records (dword values) `0x417698` hands to `0x418590` before it draws the sprites of
/// the screen: the entries at 0x508f5c, 0x508f64 and 0x508f68 of the 8 by 5 panel grid.
pub const RECORD_5C: Global<u32> = Global::new(0x508f5c);
pub const RECORD_64: Global<u32> = Global::new(0x508f64);
pub const RECORD_68: Global<u32> = Global::new(0x508f68);

/// The pointer sprite: the base of its sprite index and its offset (two words), the second of
/// the pointer sprites uses a further word at [`POINTER_EXTRA`].
pub const POINTER_BASE: Global<u16> = Global::new(0x49a010);
pub const POINTER_OFFSET: Global<u16> = Global::new(0x49a014);
pub const POINTER_EXTRA: Global<u16> = Global::new(0x4e062c);
/// 1 while the system cursor is shown (the pointer left the inner map area), else 0.
pub const CURSOR_SHOWN: Global<u8> = Global::new(0x49a054);

/// The rubber band of a selection in pixels: x0, y0, x1, y1 (words), drawn while
/// [`SELECTING`] is set.
pub const SELECTION_X0: Global<u16> = Global::new(0x49a024);
pub const SELECTION_Y0: Global<u16> = Global::new(0x49a026);
pub const SELECTION_X1: Global<u16> = Global::new(0x49a028);
pub const SELECTION_Y1: Global<u16> = Global::new(0x49a02a);
/// Nonzero while a selection rectangle is being dragged.
pub const SELECTING: Global<u8> = Global::new(0x4e19b0);

/// A byte `0x417698` clears after it restored the screen under the step box.
pub const STEP_BOX_DIRTY: Global<u8> = Global::new(0x49a040);
/// The scroll position as of the last frame (two words).
pub const SCROLL_X_LAST: Global<u16> = Global::new(0x49a042);
pub const SCROLL_Y_LAST: Global<u16> = Global::new(0x49a044);
/// The rectangle of the step box: x, y, width, height (words).
pub const TEXT_BOX_X: Global<u16> = Global::new(0x49a046);
pub const TEXT_BOX_Y: Global<u16> = Global::new(0x49a048);
pub const TEXT_BOX_W: Global<u16> = Global::new(0x49a04a);
pub const TEXT_BOX_H: Global<u16> = Global::new(0x49a04c);

/// The tile (`y << 8 | x`, 0xffff none) of the arrow that flashes on the map, and its animation
/// frame (a sprite index, counting 0x1e03 to 0x1e0a).
pub const ARROW_TILE: Global<u16> = Global::new(0x496204);
pub const ARROW_FRAME: Global<u16> = Global::new(0x4e05ac);
/// Nonzero: the info panel is drawn.
pub const INFO_PANEL_ON: Global<u8> = Global::new(0x4e17ac);

/// A byte the window procedure sets to the low byte of the activation flag (or clears).
pub const ACTIVE_FLAG: Global<u8> = Global::new(0x49a058);
/// Set, ends the main loop (nothing in the game sets it).
pub const QUIT_FLAG: Global<u8> = Global::new(0x49a059);
/// The digit (1 to 9) of the last digit key pressed on the game screen.
pub const DIGIT_KEY: Global<u8> = Global::new(0x49a05a);
/// Mouse button flags set by the window procedure: the left button down inside the view, and the
/// second and third button.
pub const MOUSE_VIEW_FLAG: Global<u8> = Global::new(0x5099b0);
pub const MOUSE_B_FLAG: Global<u8> = Global::new(0x5099b1);
pub const MOUSE_C_FLAG: Global<u8> = Global::new(0x5099b2);

/// A byte `0x4281c7` clears at its start of every tick (role *unverified*).
pub const BYTE_4DFB50: Global<u8> = Global::new(0x4dfb50);
/// A byte `0x4281c7` clears every [`PERIOD_495C02`] ticks (role *unverified*).
pub const BYTE_4DFB9B: Global<u8> = Global::new(0x4dfb9b);
pub const PERIOD_495C02: Global<u16> = Global::new(0x495c02);

/// The zone of the game screen under the pointer, as the input handler `0x429278` found it: 0 the
/// map, 1 to 8 the screen edges, 0xa the minimap, 0xb the slot row, 0x1a the trade window.
pub const POINTER_ZONE: Global<u16> = Global::new(0x5099ac);
/// The minimap (then the trade window) is being dragged with the right button.
pub const MINIMAP_DRAG: Global<u8> = Global::new(0x4e05a8);
pub const WINDOW_DRAG: Global<u8> = Global::new(0x4e05a9);
/// A byte that makes the right button act on the trade window (role *unverified*).
pub const BYTE_4E05AA: Global<u8> = Global::new(0x4e05aa);
/// A byte the right button clears (role *unverified*).
pub const BYTE_4E05AB: Global<u8> = Global::new(0x4e05ab);
/// The spell section being cast (cursor mode 5) and what the thief is to steal (mode 0xb: a resource 0 to 2, 3
/// technology; `docs/re/THIEF.md`).
pub const CAST_SECTION: Global<u8> = Global::new(0x496208);
pub const STEAL_KIND: Global<u8> = Global::new(0x496209);
/// The first click of a gathering order (cursor mode 8), kept for the second (mode 9): what was
/// clicked (0 a footprint, 1 a food tile, 2 another tile, 3 a storage), its tile or building, and
/// the kind of the gatherers (0 type 6, 1 type 5, 2 type 7).
pub const GATHER_FROM_KIND: Global<u16> = Global::new(0x4e05b0);
pub const GATHER_FROM: Global<u16> = Global::new(0x4e05b2);
pub const GATHER_KIND: Global<u8> = Global::new(0x4e05b4);
/// The first slot of the clan's unit list, as the input handler last read it.
pub const LEAD_SLOT: Global<u16> = Global::new(0x4e0628);
/// The tiles of the two corners of a dragged selection.
pub const DRAG_FROM: Global<u16> = Global::new(0x4e19b2);
pub const DRAG_TO: Global<u16> = Global::new(0x4e19b4);
/// Four counters of the panel drawn by `0x40f758` (cost preview; three resources and mana).
pub const PANEL_COUNTERS: Array<u16> = Array::new(0x4e0612, 4);
