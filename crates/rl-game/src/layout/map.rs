//! Map, terrain and view globals.

use rl_mem::{Array, Global, Mem, view};

/// Map width in tiles (`docs/re/DEBUG.md`).
pub const MAP_WIDTH: Global<u16> = Global::new(0x497168);
/// Map height in tiles.
pub const MAP_HEIGHT: Global<u16> = Global::new(0x49716a);
/// Pointer to one `u16` per tile (a terrain image index), indexed `y << 8 | x`.
pub const TILE_IMAGES_PTR: Global<u32> = Global::new(0x507d70);
/// Pointer to one byte per tile (a terrain class; `0xfd` is special), indexed `y << 8 | x`.
/// [`TERRAIN_MARKERS`] are the classes that count as connectable terrain.
pub const TILE_CLASS_PTR: Global<u32> = Global::new(0x507d74);
/// Pointer to one flag byte per tile.
pub const TILE_FLAGS_PTR: Global<u32> = Global::new(0x507da8);
/// Pointer to one `u16` per tile: what stands on it (bit 15 a building, bit 14 a unit).
pub const TILE_OCCUPANT_PTR: Global<u32> = Global::new(0x4e0f38);
/// Pointer to one byte per tile used by the flood fill (`0x43e464`).
pub const FILL_MAP_PTR: Global<u32> = Global::new(0x4e156c);
/// Pointer to one byte per tile, written with the class (`0x475431`, `0x475710`). Role *unverified*.
pub const TILE_AUX_PTR: Global<u32> = Global::new(0x507dac);
/// Pointer to one flag byte per terrain image index below 0x2be (`0x4752b8`). Role *unverified*.
pub const TILE_IMAGE_FLAGS_PTR: Global<u32> = Global::new(0x507db0);

/// 256 bytes set by `0x42ee1c`: entry 0 is 0xff and every other entry holds its own index.
pub const REGION_IDENTITY: Array<u8> = Array::new(0x4e1570, 256);
/// 256 bytes set to 1 by `0x42ee1c` (`memset`).
pub const REGION_ONES: u32 = 0x4e1670;

/// The two terrain class bytes that mark connectable terrain. Entry 1 is also compared with the
/// class under the view centre (`0x426799`).
pub const TERRAIN_MARKERS: Array<u8> = Array::new(0x495bf8, 2);

/// The view origin, in tiles.
pub const VIEW_X: Global<u16> = Global::new(0x508720);
pub const VIEW_Y: Global<u16> = Global::new(0x508722);
/// The view size, in tiles.
pub const VIEW_W: Global<u16> = Global::new(0x508724);
pub const VIEW_H: Global<u16> = Global::new(0x508726);
/// A scroll position in pixels (32 per tile); read with [`VIEW_X`] to find the tile under the
/// view origin.
pub const SCROLL_X: Global<u16> = Global::new(0x5099a8);
pub const SCROLL_Y: Global<u16> = Global::new(0x5099aa);
/// A byte cleared by the scroll reset `0x4717e4`. Role *unverified*.
pub const SCROLL_FLAG: Global<u8> = Global::new(0x5099ae);

/// The flood fill queue of tiles (`0x43e464`); entry 0 is unused, entry 1 the start.
pub const FILL_QUEUE: Array<u16> = Array::new(0x4e0732, 0x400);
/// The four neighbour steps of the flood fill: `(dx, dy)` as two `i32`, 0x20 bytes apart.
pub const NEIGHBOUR_STEPS: u32 = 0x496310;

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
/// Pointer to the four-byte map entries cleared by `0x40fa38`: the cache of fog-shaded tile
/// sprites of `0x40fd95` (entry `i` describes sprite `0x442 + i`).
pub const MAP_ENTRIES_PTR: Global<u32> = Global::new(0x49a050);
/// The map entry the next new fog-shaded sprite replaces (`0x40fd95`), counting round
/// [`MAP_ENTRY_COUNT`].
pub const MAP_ENTRY_NEXT: Global<u16> = Global::new(0x49a04e);

view! {
    /// A four-byte map entry: a fog-shaded tile sprite of the cache (`0x40fd95`).
    pub MapEntry, stride 4 {
        /// The tile sprite it was made from.
        value: u16 @ 0x0,
        /// The fog level drawn over it (0-0xf).
        byte_2: u8 @ 0x2,
        /// The low nibble of the tile's plane byte, the edge drawn over it.
        byte_3: u8 @ 0x3,
    }
}

/// Map entry `index` in the table at [`MAP_ENTRIES_PTR`].
pub fn map_entry<M: Mem + ?Sized>(m: &M, index: u32) -> MapEntry {
    MapEntry::from_addr(MAP_ENTRIES_PTR.get(m)).offset(index as i32)
}

/// A record field copied to [`RECORD_FIELD`] by `0x418590`.
pub const RECORD_FIELD: Global<u32> = Global::new(0x508f6c);

view! {
    /// A footprint anchor table of 20 entries, 4 bytes each (`0x47544c`, `0x475541`). An entry
    /// matches a tile that equals its anchor or lies one tile right, one row down or diagonally
    /// (tiles are `y << 8 | x`). Role *unverified*.
    pub Footprint @ 0x509954, stride 4, count 20 {
        /// The anchor tile; 0 marks an unused entry.
        anchor: u16 @ 0x0,
        /// The value returned for the entry.
        value: u16 @ 0x2,
    }
}

/// Pointers to per-tile byte planes, indexed by a `u8` (`0x4766d6`, `0x4766f0`). From entry 4 on
/// they are the fog maps (global `fog_maps` at `0x507d88`; bit 0x10 = not revealed). The number of
/// entries is *unverified*.
pub const PLANE_PTRS: Array<u32> = Array::new(0x507d78, 16);
/// Fog maps: [`PLANE_PTRS`] from entry 4.
pub const FOG_MAPS: Array<u32> = Array::new(0x507d88, 12);
/// Pointers to the per-tile watcher counts of each clan (`0x476968`, `0x476adc`): [`FOG_MAPS`]
/// entries 4 on. Role inferred from those ports.
pub const FOG_COUNTS: Array<u32> = Array::new(0x507d98, 8);
/// One byte per terrain image index below 0x2be (`0x4765f4`): the value returned for tiles of
/// that image. Role *unverified*.
pub const TERRAIN_IMAGE_VALUE: Array<u8> = Array::new(0x509694, 0x2be);

/// The mini-map overlay: its size in pixels (`0x496fe0`, `0x496fe2`), its position (`0x507d68`,
/// `0x507d6a`) and a position relative to a point (`0x507d6c`, `0x507d6e`, set by `0x46a1d7`).
/// Roles inferred from the ports in [`crate::minimap`]; *unverified*.
pub const MINIMAP_W: Global<u16> = Global::new(0x496fe0);
pub const MINIMAP_H: Global<u16> = Global::new(0x496fe2);
pub const MINIMAP_X: Global<u16> = Global::new(0x507d68);
pub const MINIMAP_Y: Global<u16> = Global::new(0x507d6a);
pub const MINIMAP_REL_X: Global<u16> = Global::new(0x507d6c);
pub const MINIMAP_REL_Y: Global<u16> = Global::new(0x507d6e);
