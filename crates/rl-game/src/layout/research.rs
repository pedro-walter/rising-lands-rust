//! Research state and item definitions. `docs/re/AI.md`, `docs/re/DEBUG.md`,
//! `docs/re/THIEF.md`.

use rl_mem::{Array, view};

/// Research areas, in table order.
pub const AGRICULTURE: u32 = 0;
pub const MILITARY: u32 = 1;
pub const CIVIL: u32 = 2;
pub const RELIGION: u32 = 3;

view! {
    /// Research state of one clan, 16 bytes; one table for clans 0-3. `docs/re/AI.md`.
    pub ResearchState @ 0x5080f4, stride 16, count 4 {
        /// Level reached per area ([`AGRICULTURE`], ...).
        level: [u8; 4] @ 0x0,
        /// The area being researched (the one a tech theft targets, `docs/re/THIEF.md`).
        area: u8 @ 0x4,
        /// Progress in the current area.
        progress: f64 @ 0x8,
    }
}

/// Items per area in each [`ITEM_TABLES`] table.
pub const ITEMS_PER_AREA: u32 = 30;

/// Item definition tables (from `RISING.INI`), one per area. `docs/re/DEBUG.md`.
pub const ITEM_TABLES: [u32; 4] = [0x50817c, 0x5082e4, 0x50844c, 0x5085b4];

view! {
    /// A research item definition, 12 bytes. `docs/re/DEBUG.md`.
    pub ResearchItem, stride 12 {
        /// `TEMPS`: the progress it takes.
        cost: u32 @ 0x0,
        /// `APPARITION`: the first mission the item can be known in; 100 announces it.
        appears: u8 @ 0x4,
        /// `MISSION`: the mission the item belongs to.
        mission: u8 @ 0x5,
        /// `EFFET`: what finishing it does (0xff: no such item).
        effect: u8 @ 0x6,
        /// `PARAM1` to `PARAM3`.
        params: [u8; 3] @ 0x7,
    }
}

/// Item `i` of `area`.
pub const fn item(area: u32, i: u32) -> ResearchItem {
    ResearchItem::from_addr(ITEM_TABLES[area as usize] + i * ResearchItem::STRIDE)
}

/// Items per area: 19, 20, 24, 18. `docs/re/AI.md`.
pub const ITEM_COUNTS: Array<u8> = Array::new(0x498464, 4);

/// Lab discoveries this mission per clan (thefts not counted). `docs/re/AI.md`.
pub const DISCOVERIES_THIS_MISSION: Array<u8> = Array::new(0x50871c, 4);

/// Lab workers per clan, a word each (`0x470bf7` adds to them). Role *unverified* beyond that.
pub const LAB_WORKERS: Array<u16> = Array::new(0x508174, 4);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_addresses_step_by_twelve_within_each_area_table() {
        assert_eq!(item(AGRICULTURE, 0).addr, 0x50817c);
        assert_eq!(item(MILITARY, 2).addr, 0x5082e4 + 24);
        assert_eq!(item(RELIGION, 29).addr, 0x5085b4 + 29 * 12);
    }
}
