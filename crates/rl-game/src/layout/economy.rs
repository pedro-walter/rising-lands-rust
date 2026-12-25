//! Stockpiles and storage. `docs/re/DEBUG.md`, `docs/re/THIEF.md`. The records are owned by
//! [`crate::economy::Economy`] (P6-31, `docs/BRIDGE.md`); one of a clan past 3 is the memory after the table.

use rl_mem::view;

/// Stock kinds, the second part of a [`StockEntry`] index.
pub const METAL_SCRAPS: u32 = 0;
pub const FOOD: u32 = 1;
pub const STONE: u32 = 2;

/// The most a stock entry holds.
pub const STOCK_CAP: u16 = 9999;

view! {
    /// A stockpile entry, indexed `clan * 4 + kind` ([`stock`]). `docs/re/DEBUG.md`,
    /// `docs/re/THIEF.md` (thefts).
    pub StockEntry @ 0x4e2ea8, owned StockRecord, stride 8, count 16 {
        /// The theft floor `w`: a thief takes `floor((amount - w) / 2)` (`docs/re/THIEF.md`).
        theft_floor: u16 @ 0x0,
        /// The amount in stock, capped at [`STOCK_CAP`].
        amount: u16 @ 0x2,
        /// The figure shown, which `0x467718` steps towards [`StockEntry::amount`] a decimal
        /// digit at a time. Role inferred from that port, *unverified* in play.
        shown: u16 @ 0x4,
        /// One bit per digit of [`StockEntry::shown`] (the low four): the step `0x467718` made on
        /// it last (set after a step down, cleared after a step up).
        shown_bits: u8 @ 0x6,
    }
}

/// The stock entry of `kind` ([`FOOD`], ...) for `clan`.
pub const fn stock(clan: u32, kind: u32) -> StockEntry {
    StockEntry::at(clan * 4 + kind)
}

view! {
    /// Per-clan storage figures, 6 bytes per clan. `docs/re/THIEF.md`; field roles from
    /// `0x4235bd` (`economy::storage::spend`), which divides by `count` then by `capacity`.
    pub Storage @ 0x4dfb2c, owned StorageRecord, stride 6, count 4 {
        /// Number of storage buildings.
        count: u16 @ 0x0,
        /// What one storage holds (100 at the start).
        capacity: u16 @ 0x2,
        /// Stored food plus stone (amount minus theft floor) per storage, in sevenths of
        /// `capacity` (0-7 while within capacity):
        /// set by `0x4235bd` after spending.
        fill: u8 @ 0x4,
    }
}
