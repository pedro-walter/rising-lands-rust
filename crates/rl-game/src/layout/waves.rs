//! Monster waves and the pending-action queue. `docs/re/AI.md`.

use rl_mem::{Array, Global, view};

view! {
    /// A wave timer (a spawn point when it has an interval, else an ambush point), up to 8 per map in
    /// the `.ETA`, in a table of 100. `docs/re/AI.md`.
    pub WaveTimer @ 0x50a9d0, stride 12, count 100 {
        /// The tile, 0xffff when the record is free.
        tile: u16 @ 0x0,
        /// A bit per level it may send.
        levels: u16 @ 0x2,
        /// Ticks between two waves, 0 for an ambush point.
        interval: u16 @ 0x4,
        /// The current level, 0xff for none.
        level: u8 @ 0x6,
        /// The tick of the last wave.
        last: u32 @ 0x8,
        /// The whole record, for a copy.
        dwords: [u32; 3] @ 0x0,
    }
}

/// The `HumanOnly` flag of `MONSTRE.INI`: squads leave the computer clans alone.
pub const HUMAN_ONLY: Global<u8> = Global::new(0x50a9bc);
/// The chances in percent of the three special targets of a squad, in the order `MONSTRE.INI` is
/// read: the player's storage, the storage of the clan drawn, an ambush point.
pub const TARGET_CHANCES: Array<u32> = Array::new(0x50a9c0, 3);
/// Set once the wave timers run (on the first tick of a map).
pub const WAVES_STARTED: Global<u8> = Global::new(0x50a9cc);
/// How many [`WaveTimer`] records are in use.
pub const WAVE_TIMER_COUNT: Global<u16> = Global::new(0x50a9ce);
/// The ambush point (a [`WaveTimer`] index) a squad was last sent to.
pub const AMBUSH_CURSOR: Global<u32> = Global::new(0x5223d4);

/// Records in [`MonsterOrder`]'s table (capped at 16 by F04, `docs/FIXES.md`). `docs/re/AI.md`.
pub const MONSTER_QUEUE_COUNT: Global<u32> = Global::new(0x50ae80);

view! {
    /// A pending-action record. The original accepts 50, but [`WAVE_UNITS`] starts at record 16
    /// (F04). `docs/re/AI.md`.
    pub MonsterOrder @ 0x50ae84, stride 16, count 16 {
        /// Counter. Width *unverified*.
        counter: u32 @ 0x0,
        /// Entry in the table at 0x51a9e0. Width *unverified*.
        entry: u32 @ 0x4,
        /// Timer. Width *unverified*.
        timer: u32 @ 0x8,
        /// The tile it is about.
        tile: u16 @ 0xc,
        /// The task kind, or 0x31 for a march.
        command: u16 @ 0xe,
        /// The whole record, for a copy.
        dwords: [u32; 4] @ 0x0,
    }
}

/// Unit counts per wave level (16), `level * 26 + unit type`; rebuilt from `MONSTRE.INI` after a load
/// (F05). `docs/re/AI.md`.
pub const WAVE_UNITS: Array<u8> = Array::new(0x50af84, 16 * 26);
/// How many units each of the 16 wave levels has.
pub const WAVE_SIZES: Array<u8> = Array::new(0x50b124, 16);
/// Two dwords set when the monsters of a map are gathered in squads. Role *unverified*.
pub const MONSTERS_GATHERED: Array<u32> = Array::new(0x50b17c, 2);

/// Monster group value to unit type. `docs/re/AI.md`.
pub const MONSTER_GROUP_KINDS: Array<u8> = Array::new(0x498400, 8);

/// How many entries of [`MONSTER_LOST`] are in use (at most 16).
pub const MONSTER_LOST_COUNT: Global<u8> = Global::new(0x50b134);
/// Entries (the [`MonsterOrder::entry`] value) whose order ended with kind 1 (`0x47b6db`).
pub const MONSTER_LOST: Array<u32> = Array::new(0x50b138, 16);
/// A running total that `0x47b6db` lowers by an order's counter when it ends with kind 0. Role
/// *unverified*.
pub const MONSTER_ORDER_TOTAL: Global<u32> = Global::new(0x50b178);

/// Per unit type, how `0x479f20` tests a spawn tile: 0 any tile, 1 the tile's flags, 2-3 the
/// tile and its three neighbours up and left, above 3 any tile.
pub const SPAWN_TEST: Array<u8> = Array::new(0x4962c8, 26);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wave_timers_are_twelve_bytes_apart() {
        assert_eq!(WaveTimer::at(7).addr, WaveTimer::at(0).addr + 7 * 12);
    }
}
