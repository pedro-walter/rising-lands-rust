//! The entity table (buildings), building types and related per-clan tables. `docs/re/DEBUG.md`.
//!
//! Building ids are u16 and many accessors index the table with `0xffff` ("none") unchecked;
//! that reads the zero pages after the image (F03 in `docs/FIXES.md`), which every `rl_mem`
//! backend reproduces.

use crate::groups::List;
use crate::sound::IndexPlace;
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

/// The building types that have a list in a clan's row of [`ClanList`].
pub const CLAN_LIST_KINDS: u32 = 22;

view! {
    /// What the buildings of a type can make: a member list ([`crate::groups`]) for each clan and type, right behind
    /// the buildings. `0x41c734` gives the address of one.
    pub ClanList @ 0x4dd6e8, owned ClanListRecord, stride 0x68, count 4 * CLAN_LIST_KINDS {
        /// As in [`crate::layout::units::MemberList`], all of them.
        len: u16 @ 0x0,
        slots: u16 @ 0x2,
        word_4: u16 @ 0x4,
        values: [u16; 30] @ 0x6,
        value_bytes: [u8; 60] @ 0x6,
        kinds: [u8; 30] @ 0x42,
        count: u16 @ 0x66,
    }
}

impl ClanList {
    /// The list of building type `kind` of `clan`; neither is checked.
    pub const fn of(clan: u8, kind: u8) -> ClanList {
        ClanList::at(clan as u32 * CLAN_LIST_KINDS + kind as u32)
    }

    /// The list whose record the original has at `addr`, if one starts there.
    pub const fn from_address(addr: u32) -> Option<ClanList> {
        match index_at(addr, Self::BASE, Self::STRIDE, Self::COUNT) {
            Some(i) => Some(ClanList::at(i)),
            None => None,
        }
    }

    /// Where the original has the record: only for what a register or the stack of the original holds.
    pub const fn address(self) -> u32 {
        Self::BASE.wrapping_add(self.index.wrapping_mul(Self::STRIDE))
    }
}

/// Whether `[addr, addr + len)` touches the old places of [`Building`] and [`ClanList`], one behind the other. An address
/// there that is no handle's is read and written by `Ctx::rd_beyond` and `wr_beyond`.
pub const fn in_old_tables(addr: u32, len: u32) -> bool {
    let end = ClanList::BASE + ClanList::COUNT * ClanList::STRIDE;
    addr < end && addr as u64 + len as u64 > Building::BASE as u64
}

/// The index of the record that starts at `addr` in a table of `count` records.
const fn index_at(addr: u32, base: u32, stride: u32, count: u32) -> Option<u32> {
    let off = addr.wrapping_sub(base);
    if off < stride * count && off.is_multiple_of(stride) { Some(off / stride) } else { None }
}

view! {
    /// A slot of the entity table: 1000 records of 0x114 bytes, owned by [`crate::buildings::table::Buildings`]
    /// (P6-63). `docs/re/DEBUG.md`.
    pub Building @ 0x49a0c8, owned BuildingRecord, stride 0x114, count 1000 {
        /// First byte, initialised to `0xff`.
        slot_flag: u8 @ 0x0,
        /// Tile, `y << 8 | x`.
        tile: u16 @ 0x2,
        /// Owning clan; [`OWNER_UNDER_CONSTRUCTION`] while being built.
        owner: u8 @ 0x4,
        /// 0 free, 2 under construction, 3 coming down, 4 at work, 5 idle.
        state: u8 @ 0x5,
        /// The damage taken, on the scale of [`Building::progress`] (`0x41a2c1` adds to it, repairs take
        /// it off). Also read as a progress by `0x41a940` and `0x41a976`, hence the name.
        alternate_progress: u16 @ 0x6,
        /// Building type (2 sanctuary, 3 storage, ...).
        kind: u8 @ 0x8,
        /// Build progress: counts up by 2 to [`BuildingType::build_time`]; reaching it finishes
        /// the building.
        progress: u16 @ 0xa,
        /// The building's members, a group list ([`crate::groups`]) that starts here: read and written
        /// through [`Building::members`] and [`List`].
        members_len: u16 @ 0xc,
        members_slots: u16 @ 0xe,
        members_word_4: u16 @ 0x10,
        members_values: [u16; 30] @ 0x12,
        members_kinds: [u8; 30] @ 0x4e,
        members_count: u16 @ 0x72,
        /// Training active.
        training_active: u8 @ 0x74,
        /// Charge direction flag: while set, [`Building::level`] climbs towards 7, otherwise it
        /// falls towards 0 (role of the level *unverified*). Cleared by the reset `0x41a75c`.
        level_rising: u8 @ 0x75,
        /// Charge level, 0-7. Also the count incremented by the terrain scan at `0x4193d4`.
        level: u8 @ 0x76,
        /// A counter by type: the ticks a turret holds after a shot (`0x4268d4`), the deliveries to a type
        /// 4 (`0x42340f`). `0xffff` when the building has no job. The name is older. Role *unverified*.
        link: u16 @ 0x78,
        /// Set with the training of a unit that is there already (`0x425516`), cleared with an order for a
        /// new one (`0x4283e2`). The name is older. Role *unverified*.
        queue: u8 @ 0x7a,
        /// What the building works on (`0xff` nothing): a unit type, a type 6's research section; for a
        /// turret what [`Building::target`] is (1 a unit, 3 a building).
        tag: u8 @ 0x7b,
        /// Cleared with the other task fields. Zero selects a horizontal scan in `0x4193d4`;
        /// nonzero a vertical one. By type: the tile a unit that comes out is sent to, the neighbour mask of
        /// a type 9, the axis of a type 0xc, a counter of a type 6.
        field_7c: u16 @ 0x7c,
        /// Cleared with the other task fields. The phase of the current job; a counter of a type 6.
        field_7e: u16 @ 0x7e,
        /// Cleared with the other task fields. Role *unverified*.
        field_80: u16 @ 0x80,
        /// Cleared with the other task fields. Role *unverified*.
        field_82: u16 @ 0x82,
        /// Word at +0x84, initialised to 200: counts down while the building comes down (`0x41effd`).
        field_84: u16 @ 0x84,
        /// Target id (`0xffff` none): what a turret aims at ([`Building::tag`]), or the unit made by the
        /// job. Role *unverified* for other types.
        target: u16 @ 0x86,
        /// Second target id (`0xffff` none): the unit being trained or repaired inside. Role *unverified*.
        target2: u16 @ 0x88,
        /// Byte at +0x8a, initialised to one: a turret's current facing, 1-32 (`0x4268d4`).
        field_8a: u8 @ 0x8a,
        /// Byte at +0x8b, initialised to one: the facing a turret turns to.
        field_8b: u8 @ 0x8b,
        /// Training progress (a dword; the stored widths seen so far are all 32-bit).
        training_progress: u32 @ 0x8c,
        /// Byte at +0x90: set when the building starts to come down, until its footprint is cleared
        /// (`0x41effd`).
        field_90: u8 @ 0x90,
        /// Set by `0x418e95` only, as far as known. Roles unknown.
        word_c2: u16 @ 0xc2,
        word_c4: u16 @ 0xc4,
        word_c6: u16 @ 0xc6,
        word_c8: u16 @ 0xc8,
        /// The occupant words that the building's own have replaced on its tiles, put back when it leaves
        /// (`0x41b78f`), read through a tile occupant value of five bits (`0x42d4f8`). The last six lie
        /// over the fields from [`Building::sound`] on.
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

/// The offsets of [`Building::members`], [`Building::sound`] and [`Building::slots`], and how many of the last there are.
const MEMBERS_AT: u32 = 0xc;
const SOUND_AT: u32 = 0x100;
const SLOTS_AT: u32 = 0xcc;
const SLOTS: u32 = 32;

impl Building {
    /// The building's members as a group list.
    pub const fn members(self) -> List {
        List::Building(self)
    }

    /// Where the index of the building's sound channel is.
    pub const fn index_place(self) -> IndexPlace {
        IndexPlace::Building(self)
    }

    /// Where the original has the record: for what a register or the stack of the original holds, and for the
    /// host's file calls (within `Ctx::with_memory`). No port reads or writes a field by it.
    pub const fn address(self) -> u32 {
        Self::BASE.wrapping_add(self.index.wrapping_mul(Self::STRIDE))
    }

    /// [`Building::address`] of the member list.
    pub const fn members_address(self) -> u32 {
        self.address().wrapping_add(MEMBERS_AT)
    }

    /// [`Building::address`] of [`Building::sound`].
    pub const fn sound_address(self) -> u32 {
        self.address().wrapping_add(SOUND_AT)
    }

    /// The building whose member list the original has at `addr`, if it is one of the table's.
    pub const fn with_members_at(addr: u32) -> Option<Building> {
        Self::with_field_at(addr, Self::BASE + MEMBERS_AT)
    }

    /// The building whose [`Building::sound`] the original has at `addr`, if it is one of the table's.
    pub const fn with_sound_at(addr: u32) -> Option<Building> {
        Self::with_field_at(addr, Self::BASE + SOUND_AT)
    }

    /// The building and the index of the word of its [`Building::slots`] that the original has at `addr`, if it is
    /// one of the table's.
    pub const fn with_slot_at(addr: u32) -> Option<(Building, u32)> {
        let off = addr.wrapping_sub(Self::BASE + SLOTS_AT);
        let (id, at) = (off / Self::STRIDE, off % Self::STRIDE);
        if id < Self::COUNT && at < 2 * SLOTS && at.is_multiple_of(2) { Some((Building::at(id), at / 2)) } else { None }
    }

    /// [`Building::address`] of word `i` of [`Building::slots`].
    pub const fn slot_address(self, i: u32) -> u32 {
        self.address().wrapping_add(SLOTS_AT).wrapping_add(i.wrapping_mul(2))
    }

    const fn with_field_at(addr: u32, first: u32) -> Option<Building> {
        match index_at(addr, first, Self::STRIDE, Self::COUNT) {
            Some(id) => Some(Building::at(id)),
            None => None,
        }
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

impl BuildingType {
    /// Address of the type's name (30 bytes, also the INI section).
    pub const fn name(self) -> u32 {
        self.addr.wrapping_add(0xf)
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
