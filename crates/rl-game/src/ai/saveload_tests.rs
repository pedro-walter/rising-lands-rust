//! Tests of [`super::saveload`]: the AI's script, the map's wave timers, sites and zones, and the
//! AI's part of a saved game, through a file kept in guest memory ([`record`], [`play`]) or, for the
//! script, on disk.

use super::saveload::*;
use super::test_world::*;
use super::waves;
use crate::crt::heap::{SINGLE_HEAD, SINGLE_HEAD_TAIL};
use crate::layout::TICK_COUNTER;
use crate::layout::ai::*;
use crate::layout::objectives::{ZONE_B_COUNTER, Zone, ZoneB};
use crate::layout::players::ClanState;
use crate::layout::waves::*;
use crate::port::{Ctx, Mem};
use crate::savefile;

const FILE: u32 = 0x54_0000;
const TAPE: u32 = 0xe0_0000;

/// An open binary file whose buffer is `count` bytes at [`TAPE`].
fn open(ctx: &mut Ctx, count: u32, flags: u32) {
    // Its lock routines are bare returns.
    for lock in [0x49_90d0, 0x49_90d4] {
        ctx.wr32(lock, 0x48_e7cc);
    }
    for (field, v) in [(0, TAPE), (4, count), (8, TAPE), (0xc, 0x40 | flags), (0x14, 0x60_0000)] {
        ctx.wr32(FILE + field, v);
    }
    savefile::OPEN_FILE.set(ctx, FILE);
}

/// What `save` writes to the open file.
pub fn record(ctx: &mut Ctx, save: impl Fn(&mut Ctx)) -> Vec<u8> {
    open(ctx, 0, 2);
    save(ctx);
    let mut bytes = vec![0; ctx.rd32(FILE + 4) as usize];
    ctx.rd_bytes(TAPE, &mut bytes);
    bytes
}

/// Runs `load` on an open file with these bytes; it has to read them all.
pub fn play(ctx: &mut Ctx, bytes: &[u8], load: impl Fn(&mut Ctx)) {
    ctx.wr_bytes(TAPE, bytes);
    open(ctx, bytes.len() as u32, 1);
    load(ctx);
    assert_eq!((ctx.rd32(FILE + 4), ctx.rd32(FILE)), (0, TAPE + bytes.len() as u32), "bytes left");
}

pub fn words(all: &[u16]) -> Vec<u8> {
    all.iter().flat_map(|w| w.to_le_bytes()).collect()
}

pub fn bytes_at<M: Mem + ?Sized>(ctx: &M, at: u32, n: u32) -> Vec<u8> {
    let mut found = vec![0; n as usize];
    ctx.rd_bytes(at, &mut found);
    found
}

/// Fills memory with bytes that differ from place to place.
pub fn scribble(ctx: &mut Ctx, at: u32, n: u32) {
    for i in 0..n {
        ctx.wr8(at + i, ((at + i).wrapping_mul(0x9e37_79b1) >> 24) as u8);
    }
}

/// The sites as (tile, mask, occupant).
fn sites<const N: usize>(ctx: &Ctx) -> [(u16, u32, u8); N] {
    std::array::from_fn(|i| {
        let i = i as u32;
        (SITE_TILES.get(ctx, i), SITE_MASKS.get(ctx, i), SITE_OCCUPANTS.get(ctx, i))
    })
}

#[test]
fn the_sites_are_saved_one_after_the_other() {
    const ALL: [(u16, u32, u8); 3] = [(0x1010, 0x0102_0304, 0xff), (0xffff, 5, 2), (0x2030, 0, 3)];
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    SITE_COUNT.set(&mut ctx, 3);
    for (i, (tile, mask, occupant)) in (0..).zip(ALL) {
        SITE_TILES.set(&mut ctx, i, tile);
        SITE_MASKS.set(&mut ctx, i, mask);
        SITE_OCCUPANTS.set(&mut ctx, i, occupant);
    }
    let file = record(&mut ctx, save_table);
    let mut want = vec![3, 0];
    for (tile, mask, occupant) in ALL {
        want.extend(tile.to_le_bytes());
        want.extend(mask.to_le_bytes());
        want.push(occupant);
    }
    assert_eq!(file, want);

    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    play(&mut ctx, &file, load_table);
    assert_eq!(SITE_COUNT.get(&ctx), 3);
    assert_eq!(sites(&ctx), [ALL[0], ALL[1], ALL[2], (0, 0, 0)]);
}

#[test]
fn the_sites_of_a_map_come_without_an_occupant() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for i in 0..4 {
        SITE_OCCUPANTS.set(&mut ctx, i, 1);
    }
    let file = words(&[3, 0x1010, 7, 0, 0x1212, 0, 1, 0x1414, 0, 0]);
    play(&mut ctx, &file, load_table_v1);
    let all = [(0x1010, 7, 0xff), (0x1212, 0x1_0000, 0xff), (0x1414, 0, 0xff), (0, 0, 1)];
    assert_eq!(sites(&ctx), all, "nobody has claimed one");
}

fn zone(ctx: &Ctx, i: u32) -> [u16; 5] {
    let z = Zone::at(i);
    [z.x1(ctx), z.y1(ctx), z.x2(ctx), z.y2(ctx), z.spare(ctx)]
}

#[test]
fn the_zones_are_saved_whole() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    scribble(&mut ctx, Zone::BASE, 4000);
    let all = bytes_at(&ctx, Zone::BASE, 4000);
    let file = record(&mut ctx, save_zones);
    assert_eq!(file, [words(&[400, 10]), all.clone()].concat());
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    play(&mut ctx, &file, load_zones);
    assert_eq!(bytes_at(&ctx, Zone::BASE, 4000), all);
}

#[test]
fn zones_that_are_not_in_the_file_are_empty() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for i in 0..400 {
        Zone::at(i).set_spare(&mut ctx, 9);
        Zone::at(i).set_x1(&mut ctx, 1);
    }
    ZoneB::at(0).set_w2(&mut ctx, 0x1234);
    // Two records of eight bytes: the last word of a zone is not theirs.
    play(&mut ctx, &words(&[2, 8, 1, 2, 3, 4, 5, 6, 7, 8]), load_zones);
    const EMPTY: [u16; 5] = [0xffff, 0xffff, 0xffff, 0xffff, 9];
    assert_eq!([0, 1, 2, 399].map(|i| zone(&ctx, i)), [[1, 2, 3, 4, 9], [5, 6, 7, 8, 9], EMPTY, EMPTY]);
    assert_eq!(ZoneB::at(0).w2(&ctx), 0x1234, "the second table is another");
}

#[test]
fn the_second_table_of_zones_starts_out_free() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    scribble(&mut ctx, ZoneB::BASE, 1000);
    ZoneB::at(1).set_b9(&mut ctx, 0x55);
    ZONE_B_COUNTER.set(&mut ctx, 7);
    Zone::at(399).set_spare(&mut ctx, 0x1234);
    let file = [words(&[1, 9]), vec![1, 2, 3, 4, 5, 6, 7, 8, 9]].concat();
    play(&mut ctx, &file, load_zones_b);
    let rec = |i: u32| bytes_at(&ctx, ZoneB::at(i).addr, 9);
    assert_eq!(rec(0), [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    for i in [1, 99] {
        assert_eq!(rec(i), [200, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0], "record {i}");
    }
    assert_eq!(ZoneB::at(1).b9(&ctx), 0x55, "the last byte is left alone");
    assert_eq!((ZONE_B_COUNTER.get(&ctx), Zone::at(399).spare(&ctx)), (0, 0x1234));
}

#[test]
fn sixteen_bytes_are_skipped() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    play(&mut ctx, &[0xee; 17], |c| {
        skip_16(c);
        assert_eq!(savefile::read(c, SCRATCH, 1), 1);
    });
    assert_eq!(ctx.rd8(SCRATCH), 0xee);
}

#[test]
fn of_the_pairs_only_the_words_are_kept() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let after = WORD_ROWS.at(WORD_ROWS.len);
    ctx.wr8(after, 0x77);
    let mut file = vec![];
    for i in 0..400u16 {
        file.extend((i * 3).to_le_bytes());
        file.push(0xee);
    }
    play(&mut ctx, &file, load_word_rows);
    assert!((0..400).all(|i| WORD_ROWS.get(&ctx, i) == i as u16 * 3));
    assert_eq!(ctx.rd8(after), 0x77);
}

#[test]
fn words_that_cannot_be_read_stay_unset() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    WORD_ROWS.set(&mut ctx, 399, 5);
    // A file that is not open for reading gives nothing at all.
    open(&mut ctx, 0, 2);
    ctx.wr32(crate::crt::stdio::ERR_RECORD, 0x48_e7c7);
    load_word_rows(&mut ctx);
    assert_eq!([0, 100, 399].map(|i| WORD_ROWS.get(&ctx, i)), [0xffff; 3]);
}

// The AI's part of a saved game.

/// The blocks of a saved game between the clans' state and the waves, as (address, length).
const FIRST: [(u32, u32); 9] = [
    (ClanState::BASE, 4 * ClanState::STRIDE),
    (TASKS_HEADER.addr, 0x70),
    (Task::BASE, 100 * Task::STRIDE),
    (Squad::BASE, Squad::COUNT * Squad::STRIDE),
    (SQUAD_NEXT_FREE.addr, 4),
    (SQUAD_HEADS.addr, SQUAD_HEADS.len * 4),
    (AiEcon::BASE, 4 * AiEcon::STRIDE),
    (AiClan::BASE, 4 * AiClan::STRIDE),
    (AiClanC::BASE, 5 * AiClanC::STRIDE),
];
/// The waves, behind the tick counter.
const WAVES: [(u32, u32); 9] = [
    (WAVES_STARTED.addr, 1),
    (MONSTER_QUEUE_COUNT.addr, 4),
    (MONSTER_ORDER_TOTAL.addr, 4),
    (WAVE_TIMER_COUNT.addr, 2),
    (MONSTER_LOST_COUNT.addr, 1),
    (MonsterOrder::BASE, 4 * MonsterOrder::STRIDE),
    (WaveTimer::BASE, 100 * WaveTimer::STRIDE),
    (MONSTER_LOST.addr, 16 * 4),
    (WAVE_UNITS.addr, 16 * 26),
];

fn contents(ctx: &Ctx, blocks: &[(u32, u32)]) -> Vec<Vec<u8>> {
    blocks.iter().map(|&(at, n)| bytes_at(ctx, at, n)).collect()
}

#[test]
fn a_game_is_saved_and_loaded_block_by_block() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for (at, n) in [&FIRST[..], &WAVES[..]].concat() {
        scribble(c, at, n);
    }
    WAVE_TIMER_COUNT.set(c, 0);
    TICK_COUNTER.set(c, 1000);
    SITE_COUNT.set(c, 1);
    SITE_TILES.set(c, 0, 0x1234);
    scribble(c, CLAN_STATE_TAIL.addr, CLAN_STATE_TAIL.len);
    let (first, waves) = (contents(c, &FIRST), contents(c, &WAVES));
    let tail = bytes_at(c, CLAN_STATE_TAIL.addr, 20);
    let trade = record(c, crate::trade::save_state);
    let sites = record(c, save_table);
    let file = record(c, save_ai_state);
    let want = [first.concat(), words(&[1000, 0]), waves.concat(), sites, tail.clone(), trade];
    assert!(file == want.concat(), "the order of the blocks");

    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    play(c, &file, load_ai_state);
    // The lists of tasks point at the pool, whatever the file says.
    let header = |i| ListHeader::from_addr(TASKS_HEADER.addr).offset(i);
    for i in 0..6 {
        assert_eq!(header(i).base(c), Task::BASE, "list {i}");
        let (at, n) = (i as usize * 0x10, 0xc);
        assert_eq!(bytes_at(c, header(i).addr, n), first[1][at..at + n as usize], "list {i}");
    }
    let loaded = contents(c, &FIRST);
    for i in [0, 2, 3, 4, 5, 6, 7, 8] {
        assert!(loaded[i] == first[i], "block {i}");
    }
    // The units per wave are not taken from the file (F05): there is no INI here.
    let loaded = contents(c, &WAVES);
    assert_eq!(loaded[..8], waves[..8]);
    assert_eq!(loaded[8], [0; 16 * 26]);
    assert_eq!((SITE_COUNT.get(c), SITE_TILES.get(c, 0)), (1, 0x1234));
    assert_eq!(bytes_at(c, CLAN_STATE_TAIL.addr, 20), tail);
}

// The wave timers of a map.

/// The timers in use, as (tile, levels, interval, level, last).
fn timers(ctx: &Ctx) -> Vec<(u16, u16, u16, u8, u32)> {
    let all = (0..WAVE_TIMER_COUNT.get(ctx) as u32).map(WaveTimer::at);
    all.map(|t| (t.tile(ctx), t.levels(ctx), t.interval(ctx), t.level(ctx), t.last(ctx))).collect()
}

/// Loads a map with these timers: tile, levels, interval and level.
fn load_timers(all: &[[u16; 4]], check: impl Fn(&Ctx)) {
    load_timers_into(FlatBackend::default(), all, check);
}

fn load_timers_into(mut b: FlatBackend, all: &[[u16; 4]], check: impl Fn(&Ctx)) {
    let mut ctx = b.ctx();
    let file = [words(&[all.len() as u16, 7])]
        .into_iter()
        .chain(all.iter().map(|t| words(t)[..7].to_vec()))
        .collect::<Vec<_>>()
        .concat();
    play(&mut ctx, &file, load_monster_timers);
    check(&ctx);
}

#[test]
fn the_wave_timers_of_a_map_get_ticks_and_their_next_level() {
    let all = [
        [0x1010, 0b1_0010, 10, 1],
        [0x2020, 0b1_0010, 0, 4],
        [0x3030, 0x8000, 2184, 15],
        [0x4040, 1, 2185, 14],
        [0x5050, 0, 1, 3],
    ];
    load_timers(&all, |ctx| {
        let want = [
            (0x1010, 0b1_0010, 300, 4, 0),
            (0x2020, 0b1_0010, 0, 1, 0),
            // The only level there is comes round again.
            (0x3030, 0x8000, 65520, 15, 0),
            // 16 bits hold no more than 2184 seconds.
            (0x4040, 1, 14, 0, 0),
            (0x5050, 0, 30, 0xff, 0),
        ];
        assert_eq!(timers(ctx), want);
    });
}

#[test]
fn a_timer_without_a_level_in_the_file_starts_with_a_random_one() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    next_random(&mut ctx, |r| r & 0xf == 6);
    play(&mut ctx, &words(&[1, 6, 0x1010, 0xffff, 1]), load_monster_timers);
    assert_eq!(timers(&ctx), [(0x1010, 0xffff, 30, 7, 0)]);
}

#[test]
fn free_wave_timers_are_dropped() {
    let (a, z, free) = ([0x1010, 1, 10, 0], [0x2020, 2, 20, 0], [0xffff, 4, 40, 0]);
    let (a_in, z_in) = ((0x1010, 1, 300, 0, 0), (0x2020, 2, 600, 1, 0));
    load_timers(&[a, z, free, free], |ctx| assert_eq!(timers(ctx), [a_in, z_in]));
    load_timers(&[free, free], |ctx| assert_eq!(timers(ctx), []));
    // The original moves only the tile into the gap: levels and interval stay those of the free one.
    load_timers(&[a, free, z], |ctx| assert_eq!(timers(ctx), [a_in, (0x2020, 4, 1200, 2, 0)]));
    load_timers(&[free, a, free], |ctx| assert_eq!(timers(ctx), [(0x1010, 4, 1200, 2, 0)]));
}

#[test]
fn c29_a_wave_timer_moves_with_its_levels_and_interval() {
    let (a, m, z, free) = ([0x1010, 1, 10, 0], [0x3030, 0x80, 0, 0], [0x2020, 2, 20, 0], [0xffff, 4, 40, 0]);
    let (a_in, m_in, z_in) = ((0x1010, 1, 300, 0, 0), (0x3030, 0x80, 0, 7, 0), (0x2020, 2, 600, 1, 0));
    let load = |all: &[[u16; 4]], want: &[(u16, u16, u16, u8, u32)]| {
        load_timers_into(fixed(FlatBackend::default()), all, |ctx| assert_eq!(timers(ctx), want));
    };
    load(&[a, z, free, free], &[a_in, z_in]);
    load(&[a, free, z], &[a_in, z_in]);
    load(&[free, a, free], &[a_in]);
    load(&[free, a, free, m, z], &[m_in, a_in, z_in]);
}

// The script file.

/// The names in the game's data that [`load_script`] uses: the mode, and the name for "none".
const MODE: u32 = 0x49_4f63;
const NO_NAME: u32 = 0x49_4f4b;

/// A script: nodes (the first four are never resolved), entries, and the names.
fn script(nodes: &[u32], entries: &[u16], names: &[u8]) -> Vec<u8> {
    let mut file = b"RULE\0\0\0\0".to_vec();
    file.extend((names.len() as u32).to_le_bytes());
    file.extend(words(&[nodes.len() as u16, entries.len() as u16]));
    for (i, n) in nodes.iter().enumerate() {
        file.extend(n.to_le_bytes());
        file.extend([i as u8; 0x10]);
    }
    file.extend(words(entries));
    file.extend(names);
    file
}

/// Loads the script; the result, once the names are checked to be freed again.
fn load(test: &str, file: Option<&[u8]>, resolve: u32, check: impl Fn(&Ctx)) -> u32 {
    let dir = std::env::temp_dir().join(format!("rl-script-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    if let Some(file) = file {
        std::fs::write(dir.join("SCRIPT.DAT"), file).unwrap();
    }
    let mut b = FlatBackend::default().with_files(&dir);
    let mut ctx = b.ctx();
    let c = &mut ctx;
    crate::crt::stdio::tests::runtime(c);
    crate::crt::heap::tests::enable(c);
    c.wr32(crate::crt::stdio::CLOSE_HOOK, 0x48_e7cc);
    c.wr_bytes(MODE, b"rb\0");
    c.wr_bytes(NO_NAME, b"none\0");
    c.wr_bytes(SCRATCH, b"SCRIPT.DAT\0");
    // Two routines by name, then the end.
    for (i, (name, v)) in (0..).zip([(&b"walk\0"[..], 0x1111), (b"fight\0", 0x2222)]) {
        c.wr_bytes(SCRATCH + 0x20 + i * 0x10, name);
        SCRIPT_NAMES.set(c, 2 * i, SCRATCH + 0x20 + i * 0x10);
        SCRIPT_NAMES.set(c, 2 * i + 1, v);
    }
    SCRIPT_NAMES.set(c, 4, 0);
    // The symbols of the exe: one name with its suffix, and the address it is at.
    let symbols = SCRATCH + 0x100;
    c.wr32(symbols, 0x40);
    c.wr32(symbols + 4, 0x20);
    c.wr32(symbols + 8, u32::MAX);
    c.wr_bytes(symbols + 0x20, b"jump\0");
    c.wr32(SINGLE_HEAD, symbols);
    c.wr32(SINGLE_HEAD_TAIL, 0x3000);
    let r = load_script(c, SCRATCH, resolve);
    // What is left is the heap of the C runtime, which comes in large blocks.
    assert!(c.host().heap.sizes.values().all(|&n| n >= 0x1_0000), "the names are freed");
    assert_eq!(c.rd32(crate::crt::stdio::STREAMS), 0, "the file is closed");
    check(c);
    std::fs::remove_dir_all(&dir).unwrap();
    r
}

fn routines<const N: usize>(ctx: &Ctx) -> [u32; N] {
    std::array::from_fn(|i| ScriptNode::at(i as u32).routine(ctx))
}

/// A name at this offset of the names.
const fn named(offset: u32) -> u32 {
    0x8000_0000 | offset
}

#[test]
fn the_names_in_the_script_become_routines() {
    const NAMES: &[u8] = b"fight\0none\0walk\0";
    let file = script(&[named(0), 1, 2, 3, named(11), named(0), 77, named(6)], &[4, 0, 6], NAMES);
    let r = load("names", Some(&file), 0, |ctx| {
        assert_eq!(routines(ctx), [named(0), 1, 2, 3, 0x1111, 0x2222, 77, 0], "the first four stay");
        let n = ScriptNode::at(5);
        assert_eq!([n.flags(ctx), n.next(ctx), n.next_if_no(ctx), n.constant(ctx)], [0x0505_0505; 4]);
        assert_eq!([0, 1, 2, 3].map(|i| SCRIPT_ENTRIES.get(ctx, i)), [4, 0, 6, 0]);
        assert_eq!(SCRIPT_NODE_COUNT.get(ctx), 4);
    });
    assert_eq!(r, 0);
}

#[test]
fn the_names_can_come_from_the_symbols_of_the_exe() {
    let file = script(&[0, 0, 0, 0, named(0), named(5)], &[], b"jump\0none\0");
    assert_eq!(load("symbols", Some(&file), 1, |ctx| assert_eq!(routines(ctx), [0, 0, 0, 0, 0x3040, 0])), 0);
    assert_eq!(load("symbols-0", Some(&file), 0, |_| ()), 0x1a1a_0002, "not in the other table");
    let file = script(&[0, 0, 0, 0, named(0)], &[], b"walk\0");
    assert_eq!(load("symbols-1", Some(&file), 1, |_| ()), 0x1a1a_0002);
}

#[test]
fn a_script_with_an_unknown_name_is_refused() {
    let file = script(&[0, 0, 0, 0, named(0), named(5), named(0)], &[], b"walk\0swim\0");
    let r = load("unknown", Some(&file), 0, |ctx| {
        assert_eq!(routines(ctx), [0, 0, 0, 0, 0x1111, named(5), named(0)], "up to there");
    });
    assert_eq!(r, 0x1a1a_0002);
}

#[test]
fn a_script_that_is_not_one_is_refused() {
    const NOT_ONE: u32 = 0x1a1a_0004;
    assert_eq!(load("none", None, 0, |_| ()), NOT_ONE);
    let mut file = script(&[0; 5], &[], b"");
    assert_eq!(load("short", Some(&file[..15]), 0, |_| ()), NOT_ONE);
    file[0] = b'X';
    assert_eq!(load("tag", Some(&file), 0, |ctx| assert_eq!(SCRIPT_NODE_COUNT.get(ctx), 0)), NOT_ONE);
}

#[test]
fn a_script_has_room_for_1200_nodes_and_64_entries() {
    let full = script(&[7; 0x4b0], &[9; 0x40], b"x");
    let r = load("full", Some(&full), 0, |ctx| {
        assert_eq!((ScriptNode::at(0x4af).routine(ctx), SCRIPT_ENTRIES.get(ctx, 0x3f)), (7, 9));
        assert_eq!(SCRIPT_NODE_COUNT.get(ctx), 0x4b0 - 4);
    });
    assert_eq!(r, 0);
    let nothing = |ctx: &Ctx| assert_eq!(ScriptNode::at(0).routine(ctx), 0);
    assert_eq!(load("nodes", Some(&script(&[7; 0x4b1], &[], b"x")), 0, nothing), 0x1a1a_0008);
    let entries = script(&[7; 4], &[9; 0x41], b"x");
    assert_eq!(load("entries", Some(&entries), 0, |ctx| assert_eq!(SCRIPT_ENTRIES.get(ctx, 0), 0)), 0x1a1a_0001);
}

#[test]
fn a_script_cut_short_is_refused() {
    let file = script(&[7; 5], &[9; 3], b"walk\0");
    let (nodes, entries) = (0x10 + 5 * 0x14, 0x10 + 5 * 0x14 + 6);
    for len in [nodes - 1, entries - 1, file.len() - 1] {
        let r = load(&format!("cut-{len}"), Some(&file[..len]), 0, |ctx| {
            assert_eq!(SCRIPT_NODE_COUNT.get(ctx), 0);
        });
        assert_eq!(r, 0x1a1a_0001, "{len} bytes");
    }
}

#[test]
fn loading_a_game_takes_the_chances_from_the_ini() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    HUMAN_ONLY.set(&mut ctx, 1);
    let file = record(&mut ctx, waves::save);
    play(&mut ctx, &file, waves::load_save);
    // Nothing in the file, no INI: the defaults.
    assert_eq!((HUMAN_ONLY.get(&ctx), [0, 1, 2].map(|i| TARGET_CHANCES.get(&ctx, i))), (0, [5, 2, 2]));
}
