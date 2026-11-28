//! The entity table (buildings). `docs/re/DEBUG.md`.
//!
//! Building ids are u16 and many accessors index the table with `0xffff` ("none") unchecked;
//! that reads the zero pages after the image (F03 in `docs/FIXES.md`), which every `rl_mem`
//! backend reproduces.

use rl_mem::view;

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
        /// Training progress. Width *unverified*.
        training_progress: u16 @ 0x8c,
    }
}

view! {
    /// Per building type data, `0x34` bytes per type. `docs/re/DEBUG.md`.
    pub BuildingType @ 0x495d90, stride 0x34 {
        /// The [`Building::progress`] at which a building of this type is finished.
        build_time: u16 @ 0x0,
    }
}
