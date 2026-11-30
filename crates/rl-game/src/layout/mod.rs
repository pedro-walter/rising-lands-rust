//! Where the game keeps its state in guest memory: every record layout and global, defined
//! once, mirroring `inventory/globals.csv` (seeded from it in P2-04).
//!
//! Each item names the `docs/re/` note it comes from. A field whose offset or width the notes do
//! not state is marked *unverified*; check it (difftest) before relying on it, then drop the
//! mark. Ports add fields here as they need them, rather than using raw addresses.
//!
//! Clans (players) are numbered 0-3 throughout.

pub mod ai;
pub mod buildings;
pub mod economy;
pub mod map;
pub mod messages;
pub mod misc;
pub mod multiplayer;
pub mod objectives;
pub mod players;
pub mod projectiles;
pub mod ranking;
pub mod research;
pub mod sections;
pub mod sound;
pub mod sprites;
pub mod trade;
pub mod units;
pub mod video;
pub mod waves;

pub use rl_mem::{Array, Global};

/// The RNG seed: Park-Miller 16807 mod 2^31-1 (`0x4704dc`, [`crate::rng`]); not saved (C11 in
/// `docs/FIXES.md`). `docs/re/THIEF.md`.
pub const RNG_SEED: Global<u32> = Global::new(0x497164);

/// Game ticks, 30 per second at normal speed. `docs/re/DEBUG.md`, `docs/re/AI.md`.
pub const TICK_COUNTER: Global<u32> = Global::new(0x508f7c);

/// The campaign mission number, 1-based during play (`--mission` sets it to N-1 before winning
/// mission 1). `docs/re/DEBUG.md`, `docs/re/AI.md`.
pub const CAMPAIGN_MISSION: Global<u8> = Global::new(0x496fe4);

/// The current screen: 0x12 in game, 0x13 at the end of a mission. `docs/re/DEBUG.md`.
pub const SCREEN_ID: Global<u8> = Global::new(0x4e2f78);

/// The screen id while a game is running.
pub const SCREEN_IN_GAME: u8 = 0x12;
/// The screen id at the end of a mission.
pub const SCREEN_END_OF_MISSION: u8 = 0x13;

#[cfg(test)]
mod tests {
    use super::*;
    use rl_mem::{Flat, Mem};

    /// Every layout item lies inside the exe image window, where `Flat` and the emulator map it.
    #[test]
    fn layout_addresses_are_in_the_image() {
        let ends = [
            RNG_SEED.addr + 4,
            TICK_COUNTER.addr + 4,
            buildings::Building::at(buildings::Building::COUNT).addr,
            buildings::BuildingType::BASE,
            economy::StockEntry::at(economy::StockEntry::COUNT).addr,
            units::UNITS_PTR.addr,
            units::UnitStats::at(units::UnitStats::COUNT).addr,
            players::PLAYERS_PTR.addr,
            research::ResearchState::at(4).addr,
            research::ITEM_TABLES[3] + research::ITEMS_PER_AREA * research::ResearchItem::STRIDE,
            waves::MonsterOrder::at(waves::MonsterOrder::COUNT).addr,
            objectives::Zone::at(objectives::Zone::COUNT).addr,
        ];
        for a in ends {
            assert!((rl_mem::IMAGE_BASE..rl_mem::IMAGE_END).contains(&a), "{a:#x}");
        }
    }

    #[test]
    fn records_land_on_the_documented_bytes() {
        let mut m = Flat::new();
        // Stockpile: clan 2, food (kind 1) amount at 0x4e2ea8 + (2*4+1)*8 + 2.
        economy::stock(2, economy::FOOD).set_amount(&mut m, 9999);
        assert_eq!(m.rd16(0x4e2ea8 + 9 * 8 + 2), 9999);
        // Building 0xffff (the unchecked "none" id) reaches past the image window: zeros.
        assert_eq!(buildings::Building::at(0xffff).kind(&m), 0);
        buildings::Building::at(3).set_progress(&mut m, 0x1234);
        assert_eq!(m.rd16(0x49a0c8 + 3 * 0x114 + 0xa), 0x1234);
        // Research progress (a double) of clan 1.
        research::ResearchState::at(1).set_progress(&mut m, 0.5);
        assert_eq!(m.rd32(0x5080f4 + 16 + 12), (0.5f64.to_bits() >> 32) as u32);
        // Units through the pointer.
        m.wr32(units::UNITS_PTR.addr, 0x40_5000);
        let u = units::unit(&m, 2);
        assert_eq!(u.addr, 0x40_5000 + 2 * 0x114);
        u.set_state(&mut m, 7);
        assert_eq!(m.rd8(0x40_5000 + 2 * 0x114 + 2), 7);
        // Player attitude [a][b] at +0xc + b*2.
        m.wr32(players::PLAYERS_PTR.addr, 0x40_6000);
        players::player(&m, 1).set_attitude(&mut m, 3, -25);
        assert_eq!(m.rd16(0x40_6000 + 0x14 + 0xc + 6), (-25i16) as u16);
        // Objective 9 type, done flag.
        objectives::Objective::at(9).set_kind(&mut m, 0xff);
        objectives::OBJECTIVE_DONE.set(&mut m, 9, 1);
        assert_eq!((m.rd8(0x4e1d20 + 90), m.rd8(0x4e1d88 + 9)), (0xff, 1));
    }
}
