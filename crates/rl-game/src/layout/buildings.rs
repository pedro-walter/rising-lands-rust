//! The entity table (buildings), building types and related per-clan tables. `docs/re/DEBUG.md`.
//!
//! Building ids are u16 and many accessors index the table with `0xffff` ("none") unchecked;
//! that reads the zero pages after the image (F03 in `docs/FIXES.md`), which every `rl_mem`
//! backend reproduces.

use rl_mem::{Array, Global, view};

/// [`Building::owner`] while the building is under construction.
pub const OWNER_UNDER_CONSTRUCTION: u8 = 200;

/// The last selected building for each clan, or `0xffff`.
pub const SELECTED_BUILDING: Array<u16> = Array::new(0x495be0, 4);
/// Building counts, indexed `clan * 22 + type`.
pub const BUILDING_COUNTS: Array<u8> = Array::new(0x49a070, 4 * 22);
/// Per-clan/type bytes set to one by `0x418ad3`.
pub const BUILDING_TYPE_ENABLED: Array<u8> = Array::new(0x4dfad4, 4 * 22);
/// Per-clan counts of type `0x12`, copied from [`BUILDING_COUNTS`] by `0x419112`.
pub const TYPE_18_COUNTS: Array<u8> = Array::new(0x4dfb4c, 4);

/// Byte table consulted for type `0x0a` by `0x418b8a`.
pub const TYPE_10_TABLE: Array<u8> = Array::new(0x4dfb80, 26);
/// Byte table consulted for type `0x0b` by `0x418b8a`.
pub const TYPE_11_TABLE: Array<u8> = Array::new(0x4dfb64, 26);
/// Single type `0x0a` value consulted by `0x418b8a`.
pub const TYPE_10_VALUE: Global<u8> = Global::new(0x4dfb9a);
/// Single type `0x0b` value consulted by `0x418b8a`.
pub const TYPE_11_VALUE: Global<u8> = Global::new(0x4dfb7e);

/// Base of the two-dimensional table whose address is returned by `0x41c734`.
pub const BUILDING_TABLE_4DD6E8: u32 = 0x4dd6e8;

view! {
    /// A slot of the entity table: 1000 records of 0x114 bytes. `docs/re/DEBUG.md`.
    pub Building @ 0x49a0c8, stride 0x114, count 1000 {
        /// First byte, initialised to `0xff`.
        slot_flag: u8 @ 0x0,
        /// Tile, `y << 8 | x`.
        tile: u16 @ 0x2,
        /// Owning clan; [`OWNER_UNDER_CONSTRUCTION`] while being built.
        owner: u8 @ 0x4,
        /// 0 free, 2 under construction, 4/5 idle.
        state: u8 @ 0x5,
        /// Alternate progress value used by `0x41a940` and `0x41a976`.
        alternate_progress: u16 @ 0x6,
        /// Building type (2 sanctuary, 3 storage, ...).
        kind: u8 @ 0x8,
        /// Build progress: counts up by 2 to [`BuildingType::build_time`]; reaching it finishes
        /// the building.
        progress: u16 @ 0xa,
        /// Training active.
        training_active: u8 @ 0x74,
        /// Byte at +0x75; its role is not yet known.
        flag_75: u8 @ 0x75,
        /// Count incremented by the terrain scan at `0x4193d4`.
        scan_count: u8 @ 0x76,
        /// Word at +0x78, initialised to `0xffff`.
        field_78: u16 @ 0x78,
        /// Training queue. Width and length *unverified*.
        queue: u8 @ 0x7a,
        /// Byte at +0x7b, initialised to `0xff`.
        field_7b: u8 @ 0x7b,
        /// Zero selects a horizontal scan in `0x4193d4`; nonzero selects a vertical scan.
        scan_axis: u16 @ 0x7c,
        /// Word at +0x7e.
        field_7e: u16 @ 0x7e,
        /// Word at +0x80.
        field_80: u16 @ 0x80,
        /// Word at +0x82.
        field_82: u16 @ 0x82,
        /// Word at +0x84, initialised to 200.
        field_84: u16 @ 0x84,
        /// Word at +0x86, initialised to `0xffff`.
        field_86: u16 @ 0x86,
        /// Byte at +0x8a, initialised to one.
        field_8a: u8 @ 0x8a,
        /// Byte at +0x8b, initialised to one.
        field_8b: u8 @ 0x8b,
        /// Training progress.
        training_progress: u16 @ 0x8c,
        /// Four bytes at +0x8c cleared together when a slot is reset.
        training_progress_block: u32 @ 0x8c,
        /// Byte at +0x90.
        field_90: u8 @ 0x90,
    }
}

view! {
    /// Per building type data, `0x34` bytes per type. `docs/re/DEBUG.md`.
    pub BuildingType @ 0x495d8c, stride 0x34 {
        /// First dimension used by the footprint scan.
        width: u16 @ 0x0,
        /// Second dimension used by the footprint scan.
        height: u16 @ 0x2,
        /// The [`Building::progress`] at which a building of this type is finished.
        build_time: u16 @ 0x4,
        /// Word at +0x0c.
        field_0c: u16 @ 0xc,
        /// Word at +0x0e.
        field_0e: u16 @ 0xe,
        /// Word at +0x10.
        field_10: u16 @ 0x10,
    }
}
