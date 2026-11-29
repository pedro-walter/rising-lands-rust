//! View and terrain state used by the map and building helpers.

use rl_mem::{Array, Global, Mem, view};

/// The limits used when initialising [`VIEW_RECT`].
pub const VIEW_LIMIT_0: Global<u16> = Global::new(0x49a018);
pub const VIEW_LIMIT_1: Global<u16> = Global::new(0x49a01a);

view! {
    /// Four coordinates describing the current map view.
    pub ViewRect @ 0x49a01c, stride 8 {
        coord_0: u16 @ 0x0,
        coord_1: u16 @ 0x2,
        coord_2: u16 @ 0x4,
        coord_3: u16 @ 0x6,
    }
}

/// Saved copy of [`VIEW_RECT`].
pub const SAVED_VIEW_RECT: ViewRect = ViewRect::from_addr(0x49a02c);
/// The current view rectangle.
pub const VIEW_RECT: ViewRect = ViewRect::from_addr(0x49a01c);

/// Number of entries in the table at [`MAP_ENTRIES_PTR`].
pub const MAP_ENTRY_COUNT: Global<u16> = Global::new(0x495bc4);
/// Pointer to the four-byte map entries cleared by `0x40fa38`.
pub const MAP_ENTRIES_PTR: Global<u32> = Global::new(0x49a050);

view! {
    /// A four-byte map entry. The three writes are known; the field roles are not.
    pub MapEntry, stride 4 {
        value: u16 @ 0x0,
        byte_2: u8 @ 0x2,
        byte_3: u8 @ 0x3,
    }
}

/// Map entry `index` in the table at [`MAP_ENTRIES_PTR`].
pub fn map_entry<M: Mem + ?Sized>(m: &M, index: u32) -> MapEntry {
    MapEntry::from_addr(MAP_ENTRIES_PTR.get(m)).offset(index as i32)
}

/// The two byte values that mark connectable terrain.
pub const TERRAIN_MARKERS: Array<u8> = Array::new(0x495bf8, 2);
/// Pointer to the byte terrain map, indexed by `y << 8 | x`.
pub const TERRAIN_MAP_PTR: Global<u32> = Global::new(0x507d74);
/// Pointer to the word map from which a building id is decoded.
pub const TILE_BUILDINGS_PTR: Global<u32> = Global::new(0x4e0f38);

/// A record field copied to [`RECORD_FIELD`] by `0x418590`.
pub const RECORD_FIELD: Global<u32> = Global::new(0x508f6c);
