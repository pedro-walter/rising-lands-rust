//! Tests of [`super::profile`]: the tuning values, and what the AI sets up when the game starts.

use super::profile::*;
use super::test_world::*;
use crate::crt::heap::SINGLE_HEAD;
use crate::layout::ai::*;
use crate::port::{Ctx, Mem};
use crate::savefile;
use rl_mem::Array;

/// The names of the two files, and the mode the second is opened with, in the exe's data.
const SYMBOL_FILE: u32 = 0x494f84;
const SCRIPT_FILE: u32 = 0x494f28;
const SCRIPT_MODE: u32 = 0x494f63;

fn table<const N: usize>(ctx: &Ctx, t: Array<u32>, first: u32, step: u32) -> [u32; N] {
    std::array::from_fn(|i| t.get(ctx, first + i as u32 * step))
}

#[test]
fn the_phases_get_their_values() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    assert_eq!(load_phase_tables(&mut ctx), 0);
    assert_eq!(table(&ctx, AI_PHASE_B, 0, 1), [100, 800, 100, 1000]);
    assert_eq!(table(&ctx, AI_PHASE_C, 0, 1), [20, 5, 1, 1]);
    // Only the food of the four quads.
    assert_eq!(table(&ctx, AI_PHASE_QUADS, 0, 4), [0, 30, 30, 20]);
    assert_eq!(table(&ctx, AI_PHASE_QUADS, 1, 4), [0; 4]);
    assert_eq!([0, 1, 2, 3, 4, 5].map(|i| AI_RADII.get(&ctx, i)), [100, 100, 100, 5, 80, 5]);
    assert_eq!((AI_SITES.get(&ctx), AI_WEIGHTS.get(&ctx, 0), AI_WEIGHTS.get(&ctx, 1)), (5, 3, 2));
}

#[test]
fn the_planner_gets_its_values_and_keeps_those_of_the_units() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for kind in 0..AI_UNIT_VALUES.len {
        AI_UNIT_VALUES.set(&mut ctx, kind, 1000 + kind);
    }
    assert_eq!(load_zone_tables(&mut ctx), 0);
    assert_eq!(table(&ctx, AI_ZONE_TABLE_A, 0, 1), [10500, 3500, 1500, 1000]);
    assert_eq!(table(&ctx, AI_ZONE_TABLE_B, 0, 1), [5, 3, 15, 10]);
    assert!((0..AI_UNIT_VALUES.len).all(|kind| AI_UNIT_VALUES.get(&ctx, kind) == 1000 + kind));
    assert_eq!((AI_BIG_ATTACK.get(&ctx), AI_SMALL_ATTACK.get(&ctx)), (10, 10));
    assert_eq!((AI_MIN_STOCK.get(&ctx), AI_MIN_DEFENCE.get(&ctx)), (40, 10));
    assert_eq!(AI_TASK_PERIOD.get(&ctx), 6000);
}

#[test]
fn the_economy_records_are_saved_whole() {
    const FILE: u32 = 0x54_0000;
    const DISK: u32 = 0xe0_0000;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for clan in 0..4 {
        AiEcon::at(clan).set_stock(&mut ctx, 0, 100 + clan);
        AiEcon::at(clan).set_opened_4(&mut ctx, 1 + clan as u8);
    }
    AiClanC::at(0).set_d0(&mut ctx, 77);
    // A binary stream open for writing whose buffer takes everything (its lock routines are bare
    // returns).
    for lock in [0x49_90d0, 0x49_90d4] {
        ctx.wr32(lock, 0x48_e7cc);
    }
    for (field, v) in [(0, DISK), (4, 0), (8, DISK), (0xc, 0x42), (0x14, 0x8_0000)] {
        ctx.wr32(FILE + field, v);
    }
    savefile::OPEN_FILE.set(&mut ctx, FILE);
    save_clans_tail(&mut ctx);
    let size = 4 * AiEcon::STRIDE;
    assert_eq!(ctx.rd32(FILE + 4), size, "bytes written");
    for clan in 0..4 {
        let saved = AiEcon::from_addr(DISK).offset(clan as i32);
        assert_eq!((saved.stock(&ctx, 0), saved.opened_4(&ctx)), (100 + clan, 1 + clan as u8));
    }
}

/// Runs [`init_defaults`] in a folder with the two files: the symbol file and, if any, the script.
fn start_up(name: &str, script: Option<&[u8]>, check: impl Fn(&Ctx)) {
    let dir = std::env::temp_dir().join(format!("rl-ai-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The end mark of an empty symbol table, every bit inverted.
    std::fs::write(dir.join("SYMBOLS.DAT"), [0; 4]).unwrap();
    if let Some(script) = script {
        std::fs::write(dir.join("SCRIPT.DAT"), script).unwrap();
    }
    let mut b = FlatBackend::default().with_files(&dir);
    let mut ctx = b.ctx();
    crate::crt::stdio::tests::runtime(&mut ctx);
    crate::crt::heap::tests::enable(&mut ctx);
    // A bare return, as its lock routines.
    ctx.wr32(crate::crt::stdio::CLOSE_HOOK, 0x48_e7cc);
    ctx.wr_bytes(SYMBOL_FILE, b"SYMBOLS.DAT\0");
    ctx.wr_bytes(SCRIPT_FILE, b"SCRIPT.DAT\0");
    ctx.wr_bytes(SCRIPT_MODE, b"rb\0");
    AI_RNG_SEED.set(&mut ctx, 5);
    init_defaults(&mut ctx, 0, 0);
    // The clock of the test host stands at 0.
    assert_eq!(AI_RNG_SEED.get(&ctx), 0, "seeded from the clock");
    check(&ctx);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn starting_up_loads_the_script_and_every_table() {
    // The tag, the size of the names (1), the nodes (the 4 that are skipped) and no entries.
    let mut script = b"RULE\0\0\0\0\x01\0\0\0\x04\0\0\0".to_vec();
    script.extend([0; 4 * 0x14 + 1]);
    start_up("all", Some(&script), |ctx| {
        assert_eq!(table(ctx, AI_PHASE_A, 0, 1), [2000, 2500, 1000, 1000]);
        assert_eq!((AI_PHASE_B.get(ctx, 0), AI_ZONE_TABLE_A.get(ctx, 0)), (100, 10500));
        assert_eq!(ctx.rd32(SINGLE_HEAD), 0, "the symbols are not needed any more");
    });
}

#[test]
fn without_a_script_no_table_is_set() {
    start_up("none", None, |ctx| {
        assert_eq!((AI_PHASE_A.get(ctx, 0), AI_PHASE_B.get(ctx, 0), AI_ZONE_TABLE_A.get(ctx, 0)), (0, 0, 0));
        assert_ne!(ctx.rd32(SINGLE_HEAD), 0, "the symbols stay in memory");
    });
}
