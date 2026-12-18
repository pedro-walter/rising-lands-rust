//! Monster waves and the pending-action queue. `docs/re/AI.md`.

use rl_mem::{Array, Global, view};

view! {
    /// A wave timer (spawn point when it has an interval), 8 per map, loaded from the `.ETA`:
    /// tile, level mask, interval, current level, last time, in that order (offsets and widths
    /// *unverified*). `docs/re/AI.md`.
    pub WaveTimer @ 0x50a9d0, stride 12, count 8 {
        raw: [u8; 12] @ 0x0,
    }
}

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
        /// `tile | command << 16`.
        tile_command: u32 @ 0xc,
    }
}

/// Unit counts per wave level, `level * 26 + unit type`; rebuilt from `MONSTRE.INI` after a load
/// (F05). The length is *unverified*. `docs/re/AI.md`.
pub const WAVE_UNITS: Array<u8> = Array::new(0x50af84, 26);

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
    use crate::port::testing::FlatBackend;

    #[test]
    fn wave_timers_and_orders_are_strided_records() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let w = WaveTimer::at(3);
        assert_eq!(w.addr, 0x50a9d0 + 3 * 12);
        let o = MonsterOrder::at(15);
        assert_eq!(o.addr, 0x50ae84 + 15 * 16);
        o.set_counter(&mut ctx, 1);
        o.set_entry(&mut ctx, 2);
        o.set_timer(&mut ctx, 3);
        o.set_tile_command(&mut ctx, 4);
        assert_eq!((o.counter(&ctx), o.entry(&ctx), o.timer(&ctx), o.tile_command(&ctx)), (1, 2, 3, 4));
    }
}
