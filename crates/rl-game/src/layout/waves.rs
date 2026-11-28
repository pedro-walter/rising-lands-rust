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
