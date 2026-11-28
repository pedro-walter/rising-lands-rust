//! Stockpiles and storage. `docs/re/DEBUG.md`, `docs/re/THIEF.md`.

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
    pub StockEntry @ 0x4e2ea8, stride 8, count 16 {
        /// The theft floor `w`: a thief takes `floor((amount - w) / 2)` (`docs/re/THIEF.md`).
        theft_floor: u16 @ 0x0,
        /// The amount in stock, capped at [`STOCK_CAP`].
        amount: u16 @ 0x2,
    }
}

/// The stock entry of `kind` ([`FOOD`], ...) for `clan`.
pub const fn stock(clan: u32, kind: u32) -> StockEntry {
    StockEntry::at(clan * 4 + kind)
}

view! {
    /// Per-clan storage figures: three words per clan, 100 at the start. `docs/re/THIEF.md`.
    pub Storage @ 0x4dfb2c, stride 6, count 4 {
        /// The words: storage count and a per-storage capacity figure (which word is which is
        /// *unverified*).
        words: [u16; 3] @ 0x0,
    }
}
