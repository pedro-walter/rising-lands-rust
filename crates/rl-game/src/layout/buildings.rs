//! The entity table (buildings), building types and related per-clan tables. `docs/re/DEBUG.md`.
//!
//! Building ids are u16 and many accessors index the table with `0xffff` ("none") unchecked;
//! that reads the zero pages after the image (F03 in `docs/FIXES.md`), which every `rl_mem`
//! backend reproduces.

use rl_mem::{Array, Global, view};

/// [`Building::owner`] while the building is under construction.
pub const OWNER_UNDER_CONSTRUCTION: u8 = 200;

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

/// Per-clan flag set to 1 by `0x41b1c6` when the clan could not pay a food unit (role *unverified*).
pub const UNAFFORDED_A: Array<u8> = Array::new(0x4dfb54, 4);
/// Per-clan flag set to 1 by `0x41b327` when the clan could not pay a food unit (role *unverified*).
pub const UNAFFORDED_B: Array<u8> = Array::new(0x4dfb58, 4);
/// Per-clan word compared with and set by `0x41b1c6` (an amount already paid; role *unverified*).
pub const PAID_WORDS: Array<u16> = Array::new(0x4dfb5c, 4);

/// Per-clan byte reset to 0 by `0x418e95`, next to [`TYPE_18_COUNTS`]. Role *unverified*.
pub const RESET_4DFB48: Array<u8> = Array::new(0x4dfb48, 4);

/// Frames between the stock payments of a building under construction (`FRAMENOVA`, `0x418c70`).
pub const NOVA_FRAMES: Global<u16> = Global::new(0x495bf2);
/// The food and stone paid at each of those payments (`COUTNOVAPATATE`, `COUTNOVAROCHE`).
pub const NOVA_COSTS: Array<u16> = Array::new(0x495bf4, 2);
/// Range in tiles at which a turret sees buildings (`RAYONTOURELLEBATIMENT`, `0x418c70`;
/// compared squared by `0x424123`).
pub const TURRET_RANGE_BUILDINGS: Global<u16> = Global::new(0x495bfe);

/// A clan byte `0x41c017` hands to the marker refund of a building that goes down (`0x41bb8a`);
/// also written by `0x41effd`. Role *unverified*.
pub const CLAN_4DFAB8: Global<u8> = Global::new(0x4dfab8);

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
        /// Charge direction flag: while set, [`Building::level`] climbs towards 7, otherwise it
        /// falls towards 0 (role of the level *unverified*). Cleared by the reset `0x41a75c`.
        level_rising: u8 @ 0x75,
        /// Charge level, 0-7. Also the count incremented by the terrain scan at `0x4193d4`.
        level: u8 @ 0x76,
        /// Link to another record (`0xffff` none). Role *unverified*.
        link: u16 @ 0x78,
        /// Training queue. Width and length *unverified*.
        queue: u8 @ 0x7a,
        /// A tag byte (`0xff` none), compared by the clan-slot checks. Role *unverified*.
        tag: u8 @ 0x7b,
        /// Cleared with the other task fields. Zero selects a horizontal scan in `0x4193d4`;
        /// nonzero a vertical one.
        field_7c: u16 @ 0x7c,
        /// Cleared with the other task fields. Role *unverified*.
        field_7e: u16 @ 0x7e,
        /// Cleared with the other task fields. Role *unverified*.
        field_80: u16 @ 0x80,
        /// Cleared with the other task fields. Role *unverified*.
        field_82: u16 @ 0x82,
        /// Word at +0x84, initialised to 200.
        field_84: u16 @ 0x84,
        /// Target id (`0xffff` none). Role *unverified*.
        target: u16 @ 0x86,
        /// Second target id (`0xffff` none). Role *unverified*.
        target2: u16 @ 0x88,
        /// Byte at +0x8a, initialised to one.
        field_8a: u8 @ 0x8a,
        /// Byte at +0x8b, initialised to one.
        field_8b: u8 @ 0x8b,
        /// Training progress (a dword; the stored widths seen so far are all 32-bit).
        training_progress: u32 @ 0x8c,
        /// Byte at +0x90.
        field_90: u8 @ 0x90,
        /// 32 words read through a tile occupant value (`0x42d4f8`). Role *unverified*.
        slots: [u16; 32] @ 0xcc,
        /// Compared with 3 by `0x4266bc`. Role *unverified*.
        field_104: u8 @ 0x104,
        /// Scaled by 100 and divided by [`BUILD_UNIT`] for a percentage. Role *unverified*.
        amount: u32 @ 0x108,
        /// Channel of the building's sound (-1 none).
        sound: u32 @ 0x100,
        /// One byte per clan: 1 while that clan's fog footprint watch of the building is on
        /// (`0x4281c7`). Role *unverified*.
        watch: [u8; 4] @ 0x110,
    }
}

view! {
    /// Per building type data, `0x34` bytes per type. `docs/re/DEBUG.md`.
    pub BuildingType @ 0x495d90, stride 0x34 {
        /// The [`Building::progress`] at which a building of this type is finished.
        build_time: u16 @ 0x0,
        /// Word at +0x08, copied out by `0x41aace`: the food cost (`0x41fea2` takes it).
        field_08: u16 @ 0x8,
        /// Word at +0x0a, copied out by `0x41aace`: the stone cost (`0x41fea2` takes it).
        field_0a: u16 @ 0xa,
        /// Word at +0x0c, copied out by `0x41aace`.
        field_0c: u16 @ 0xc,
        /// A per-type byte (an extent), read by `0x41f3ed`; `0x41fea2` resets the new building's
        /// group list to this many slots. Role *unverified*.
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
        /// Address of the footprint mask: one byte per tile, row by row, nonzero where the
        /// building stands on the tile (read by `0x41ba49`).
        mask: u32 @ 0x8,
    }
}

/// The reload periods in ticks of the turrets: [0] the cannon (kind 0xb, `DELAYRECHARGECANON`),
/// [1] the catapult (kind 0xa, `DELAYRECHARGECATAPULTE`). Read by `0x4268d4`.
pub const RELOAD_DELAYS: Array<u16> = Array::new(0x495bfa, 2);
/// The building of each clan slot (`0xffff` none), indexed by a byte; indices are not checked.
/// Also the last selected building of each clan.
pub const CLAN_BUILDING: Array<u16> = Array::new(0x495be0, 4);
/// A byte subtracted from the extent of type `0x13` by `0x41f3ed`.
pub const EXTENT_ADJUST: Global<u8> = Global::new(0x495be8);
/// A byte after [`EXTENT_ADJUST`]: a type 8 building admits units while its group list holds
/// fewer than half of it plus one (`0x41f552`). Role *unverified*.
pub const TYPE_8_LIMIT: Global<u8> = Global::new(0x495be9);
/// Range in tiles at which a turret sees units (`RAYONTOURELLEENGIN` of the INI, `0x418c70`;
/// compared squared by `0x423fb9`).
pub const TURRET_RANGE_UNITS: Global<u16> = Global::new(0x495c00);
/// Whether the last site checked by `0x41fc40` is fit to build on (1) or not (0).
pub const SITE_OK: Global<u8> = Global::new(0x4e05b8);
/// One byte per tile of the last site checked by `0x41fc40`, row by row: 1 fit, 0 not.
pub const SITE_GRID: u32 = 0x4e05b9;
/// The divisor of [`Building::amount`] percentages (`0x423e65`).
pub const BUILD_UNIT: Global<u16> = Global::new(0x495bf0);
/// A flag byte of the game loop; bit 0 stops the charge of some building types (`0x420d3a`).
pub const LOOP_FLAGS: Global<u8> = Global::new(0x508f80);
