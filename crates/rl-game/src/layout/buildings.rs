//! The entity table (buildings). `docs/re/DEBUG.md`.
//!
//! Building ids are u16 and many accessors index the table with `0xffff` ("none") unchecked;
//! that reads the zero pages after the image (F03 in `docs/FIXES.md`), which every `rl_mem`
//! backend reproduces.

use rl_mem::{Array, Global, view};

/// [`Building::owner`] while the building is under construction.
pub const OWNER_UNDER_CONSTRUCTION: u8 = 200;

view! {
    /// A slot of the entity table: 1000 records of 0x114 bytes. `docs/re/DEBUG.md`.
    pub Building @ 0x49a0c8, stride 0x114, count 1000 {
        /// Tile, `y << 8 | x`.
        tile: u16 @ 0x2,
        /// Owning clan; [`OWNER_UNDER_CONSTRUCTION`] while being built.
        owner: u8 @ 0x4,
        /// 0 free, 2 under construction, 4/5 idle.
        state: u8 @ 0x5,
        /// Building type (2 sanctuary, 3 storage, ...). Width *unverified* (u8 assumed).
        kind: u8 @ 0x8,
        /// Build progress: counts up by 2 to [`BuildingType::build_time`]; reaching it finishes
        /// the building.
        progress: u16 @ 0xa,
        /// Training active. Width *unverified*.
        training_active: u8 @ 0x74,
        /// Training queue. Width and length *unverified*.
        queue: u8 @ 0x7a,
        /// Charge direction flag: while set, [`Building::level`] climbs towards 7, otherwise it
        /// falls towards 0 (role of the level *unverified*).
        level_rising: u8 @ 0x75,
        /// Charge level, 0-7.
        level: u8 @ 0x76,
        /// Link to another record (`0xffff` none). Role *unverified*.
        link: u16 @ 0x78,
        /// A tag byte (`0xff` none), compared by the clan-slot checks. Role *unverified*.
        tag: u8 @ 0x7b,
        /// Cleared with the other task fields. Role *unverified*.
        field_7c: u16 @ 0x7c,
        /// Cleared with the other task fields. Role *unverified*.
        field_7e: u16 @ 0x7e,
        /// Cleared with the other task fields. Role *unverified*.
        field_80: u16 @ 0x80,
        /// Cleared with the other task fields. Role *unverified*.
        field_82: u16 @ 0x82,
        /// Target id (`0xffff` none). Role *unverified*.
        target: u16 @ 0x86,
        /// Second target id (`0xffff` none). Role *unverified*.
        target2: u16 @ 0x88,
        /// Training progress (a dword; the stored widths seen so far are all 32-bit).
        training_progress: u32 @ 0x8c,
        /// 32 words read through a tile occupant value (`0x42d4f8`). Role *unverified*.
        slots: [u16; 32] @ 0xcc,
        /// Compared with 3 by `0x4266bc`. Role *unverified*.
        field_104: u8 @ 0x104,
        /// Scaled by 100 and divided by [`BUILD_UNIT`] for a percentage. Role *unverified*.
        amount: u32 @ 0x108,
    }
}

view! {
    /// Per building type data, `0x34` bytes per type. `docs/re/DEBUG.md`.
    pub BuildingType @ 0x495d90, stride 0x34 {
        /// The [`Building::progress`] at which a building of this type is finished.
        build_time: u16 @ 0x0,
        /// A per-type byte (an extent), read by `0x41f3ed`. Role *unverified*.
        extent: u8 @ 0xe,
    }
}

view! {
    /// The two words before each [`BuildingType`] record (the footprint size; the table starts
    /// one record earlier than [`BuildingType::BASE`]).
    pub BuildingFootprint @ 0x495d8c, stride 0x34 {
        /// Width in tiles.
        width: u16 @ 0x0,
        /// Height in tiles.
        height: u16 @ 0x2,
    }
}

/// The building of each clan slot (`0xffff` none), indexed by a byte; indices are not checked.
pub const CLAN_BUILDING: Array<u16> = Array::new(0x495be0, 4);
/// A byte subtracted from the extent of type `0x13` by `0x41f3ed`.
pub const EXTENT_ADJUST: Global<u8> = Global::new(0x495be8);
/// The divisor of [`Building::amount`] percentages (`0x423e65`).
pub const BUILD_UNIT: Global<u16> = Global::new(0x495bf0);
/// A terrain value compared with the map byte under the view centre (`0x426799`).
pub const TERRAIN_MARK: Global<u8> = Global::new(0x495bf9);
/// A flag byte of the game loop; bit 0 stops the charge of some building types (`0x420d3a`).
pub const LOOP_FLAGS: Global<u8> = Global::new(0x508f80);
