//! Map and view globals.

use rl_mem::{Array, Global};

/// Map width in tiles (`docs/re/DEBUG.md`).
pub const MAP_WIDTH: Global<u16> = Global::new(0x497168);
/// Map height in tiles.
pub const MAP_HEIGHT: Global<u16> = Global::new(0x49716a);
/// Pointer to one `u16` per tile (a terrain image index), indexed `y << 8 | x`.
pub const TILE_IMAGES_PTR: Global<u32> = Global::new(0x507d70);
/// Pointer to one byte per tile (a terrain class; `0xfd` is special), indexed `y << 8 | x`.
pub const TILE_CLASS_PTR: Global<u32> = Global::new(0x507d74);
/// Pointer to one flag byte per tile.
pub const TILE_FLAGS_PTR: Global<u32> = Global::new(0x507da8);
/// Pointer to one `u16` per tile: what stands on it (bit 15 a building, bit 14 a unit).
pub const TILE_OCCUPANT_PTR: Global<u32> = Global::new(0x4e0f38);
/// Pointer to one byte per tile used by the flood fill (`0x43e464`).
pub const FILL_MAP_PTR: Global<u32> = Global::new(0x4e156c);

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

/// The flood fill queue of tiles (`0x43e464`); entry 0 is unused, entry 1 the start.
pub const FILL_QUEUE: Array<u16> = Array::new(0x4e0732, 0x400);
/// The four neighbour steps of the flood fill: `(dx, dy)` as two `i32`, 0x20 bytes apart.
pub const NEIGHBOUR_STEPS: u32 = 0x496310;
