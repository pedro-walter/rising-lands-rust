//! The per-clan tables of the unit ranking (`0x4414f8`) and the per-clan records cleared by
//! `0x441b6c`. Roles are inferred from the ports in [`crate::units::ranking`].

/// Bytes per clan in the rank table.
pub const RANK_CLAN_STRIDE: u32 = 10;
/// Entries per clan in the rank table.
pub const RANK_ENTRIES: u32 = 5;
/// The rank table: 4 clans x 5 entries of two bytes (unit type at +0, rank value at +1).
pub const RANK_TABLE: u32 = 0x4e19ec;
/// The copy of [`RANK_TABLE`] made by `0x441623` (it starts 0x28 bytes below the table).
pub const RANK_COPY: u32 = 0x4e19c4;
/// Bytes of the rank table.
pub const RANK_BYTES: u32 = 40;

/// The per-clan records of `0x441b6c`: 8 bytes each (word at +0, byte at +2, words at +4 and +6).
pub const CLAN_RECORDS: u32 = 0x4e1a14;
/// Clans.
pub const CLANS: u32 = 4;
