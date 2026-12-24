//! Tests of [`super::waves`]: the monsters of the map gathered in squads, the waves that appear, the
//! queue of their orders, and the targets the squads get. The two fixes here, F04 (the queue holds 16)
//! and F05 (the wave table is made again after a load), are no switches: every rules profile has them.
//! C31 (units appear on the map), C36 (the orders after a load) and C40 (only the living hold the waves
//! back) are on in the fixed profile only.

use super::saveload_tests::{play, record};
use super::squads;
use super::test_world::*;
use super::waves::*;
use crate::layout::ai::*;
use crate::layout::map::{TILE_CLASS_PTR, TILE_OCCUPANT_PTR};
use crate::layout::players::{CONTROLLER_AI, player};
use crate::layout::units::{LIST_OWNER, unit};
use crate::layout::waves::*;
use crate::layout::{CAMPAIGN_MISSION, TICK_COUNTER};
use crate::port::{Ctx, Mem};
use crate::rng;
use crate::rules::{Fix, Profile, Rules};

/// The clan of the monsters, and the kind of their squads.
const MONSTERS: u32 = 4;
const WILD: u32 = 0x10;
/// Orders: a march (the squad starts out again and again), an ambush, a storage, a tile to roam to.
const MARCH: u32 = 0x31;
const AMBUSH: u32 = 0x2e;
const RAID: u32 = 0x30;
const ROAM: u32 = 0x2f;
/// Ticks between two starts of a march.
const MARCH_TICKS: u32 = 0x1c2;
/// The unit type that marches.
const TURTLE: u8 = 0x18;

/// The map with zones of the monsters that no task waits for.
fn wild_world() -> FlatBackend {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    for i in 0..AI_ZONES {
        ai_zone(MONSTERS, i).set_task(&mut ctx, u32::MAX);
    }
    ai_zone(MONSTERS, u32::MAX).set_task(&mut ctx, u32::MAX);
    // The special targets of the shipped game.
    chances(&mut ctx, [5, 2, 2]);
    b
}

fn chances(ctx: &mut Ctx, all: [u32; 3]) {
    for (i, v) in (0..).zip(all) {
        TARGET_CHANCES.set(ctx, i, v);
    }
}

/// A squad of the monsters with these units.
fn pack(ctx: &mut Ctx, units: &[u16]) -> u32 {
    let s = squads::alloc(ctx, MONSTERS, WILD);
    assert_ne!(s, -1);
    enlist(ctx, s as u32, units);
    s as u32
}

/// The squads without an order, the last one is the next to get one.
fn lost(ctx: &Ctx) -> Vec<u32> {
    (0..MONSTER_LOST_COUNT.get(ctx) as u32).map(|i| MONSTER_LOST.get(ctx, i)).collect()
}

fn lose(ctx: &mut Ctx, squads: &[u32]) {
    MONSTER_LOST_COUNT.set(ctx, squads.len() as u8);
    for (i, &s) in (0..).zip(squads) {
        MONSTER_LOST.set(ctx, i, s);
    }
}

/// The orders in the queue, as (command, squad, tile, units).
fn orders(ctx: &Ctx) -> Vec<(u32, u32, u16, u32)> {
    let all = (0..MONSTER_QUEUE_COUNT.get(ctx)).map(MonsterOrder::at);
    all.map(|o| (o.command(ctx) as u32, o.entry(ctx), o.tile(ctx), o.counter(ctx))).collect()
}

fn is_used(ctx: &Ctx, squad: u32) -> bool {
    Squad::at(squad).used(ctx) != 0
}

/// How many units of the type a wave of the level has.
fn set_wave(ctx: &mut Ctx, level: u32, units: &[(u8, u8)]) {
    for &(kind, n) in units {
        WAVE_UNITS.set(ctx, level * 26 + kind as u32, n);
    }
    WAVE_SIZES.set(ctx, level, units.iter().map(|u| u.1).sum());
}

/// Seeds the game's random numbers so that the next ones meet `want`.
fn next_randoms<const N: usize>(ctx: &mut Ctx, want: impl Fn([u32; N]) -> bool) {
    let draws = |mut s: u32| std::array::from_fn(|_| rng::step(&mut s));
    let seed = (1..).find(|&s| want(draws(s))).unwrap();
    ctx.state_mut().rng.seed = seed;
}

/// How many random numbers were drawn since the seed was `seed`.
fn drawn(ctx: &Ctx, mut seed: u32) -> usize {
    let now = ctx.state().rng.seed;
    (0..1000)
        .find(|_| {
            let found = seed == now;
            rng::step(&mut seed);
            found
        })
        .unwrap()
}

// The INI and the saved game.

/// A folder with this `MONSTRE.INI`, and the names of the file, its section and its keys where the
/// game has them.
fn with_ini(name: &str, ini: &str, check: impl Fn(&mut Ctx)) {
    let dir = std::env::temp_dir().join(format!("rl-waves-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("MONSTRE.INI"), format!("[GENERAL]\n{ini}")).unwrap();
    let mut b = FlatBackend::default().with_files(&dir);
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let mut put = |at: u32, s: &str| c.wr_bytes(at, format!("{s}\0").as_bytes());
    const FILE: &str = ".\\monstre.ini";
    for ((file, section, key, _), name) in INI_PARAMS.into_iter().zip(["Humans", "Player", "Clan", "Ambush"]) {
        put(file, FILE);
        put(section, "GENERAL");
        put(key, name);
    }
    for (at, s) in [(0x49_4ed9, "GROUPE%02d"), (0x49_4ee4, FILE), (0x49_4ef3, "GENERAL"), (0x49_4efb, "%d")] {
        put(at, s);
    }
    // The digits and character classes that reading and writing numbers takes.
    use crate::crt::string::{CTYPE, DIGIT, SPACE, UTOA_DIGITS};
    c.wr_bytes(UTOA_DIGITS, b"0123456789abcdefghijklmnopqrstuvwxyz");
    c.wr_bytes(0x49_12f5, b"0123456789abcdef");
    for d in b'0'..=b'9' {
        c.wr8(CTYPE + d as u32 + 1, DIGIT);
    }
    c.wr8(CTYPE + b' ' as u32 + 1, SPACE);
    // Group value i is unit type 0x14 + i.
    for i in 0..8 {
        MONSTER_GROUP_KINDS.set(c, i, 0x14 + i as u8);
    }
    check(c);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The units per wave as (level, type, how many), and the sizes that are not 0 by level.
type Waves = (Vec<(u32, u32, u8)>, Vec<(u32, u8)>);

fn waves(ctx: &Ctx) -> Waves {
    let units = (0..WAVE_UNITS.len).map(|i| (i / 26, i % 26, WAVE_UNITS.get(ctx, i)));
    let sizes = (0..16).map(|i| (i, WAVE_SIZES.get(ctx, i)));
    (units.filter(|u| u.2 != 0).collect(), sizes.filter(|s| s.1 != 0).collect())
}

const INI: &str = "GROUPE00=2\nGROUPE01=0, 1,0\nGROUPE02=\nGROUPE03=x,3\nGROUPE15=1,1,1,1\nGROUPE16=1\n";

#[test]
fn a_map_starts_with_the_waves_of_the_ini() {
    with_ini("start", INI, |c| {
        for i in 0..WAVE_UNITS.len {
            WAVE_UNITS.set(c, i, 9);
        }
        for i in 0..16 {
            WAVE_SIZES.set(c, i, 9);
        }
        WaveTimer::at(99).set_interval(c, 5);
        WaveTimer::at(99).set_last(c, 5);
        WaveTimer::at(100).set_tile(c, 0x1234);
        c.state_mut().rng.seed = 77;
        load_ini(c);
        let units = vec![(0, 0x16, 1), (1, 0x14, 2), (1, 0x15, 1), (3, 0x17, 1), (15, 0x15, 4)];
        assert_eq!(waves(c), (units, vec![(0, 1), (1, 3), (3, 1), (15, 4)]));
        let mut seed = 77;
        for i in 0..100 {
            let t = WaveTimer::at(i);
            let level = (rng::step(&mut seed) & 0xf) as u8;
            let all = (t.tile(c), t.levels(c), t.interval(c), t.level(c), t.last(c));
            assert_eq!(all, (0xffff, 0xffff, 0, level, 0), "timer {i}");
        }
        assert_eq!(WaveTimer::at(100).tile(c), 0x1234);
        assert_eq!((HUMAN_ONLY.get(c), [0, 1, 2].map(|i| TARGET_CHANCES.get(c, i))), (0, [5, 2, 2]));
    });
}

#[test]
fn the_chances_of_the_targets_come_from_the_ini() {
    with_ini("chances", "Humans=3\nPlayer=10\nClan=20\nAmbush=30\n", |c| {
        load_ini(c);
        assert_eq!((HUMAN_ONLY.get(c), [0, 1, 2].map(|i| TARGET_CHANCES.get(c, i))), (1, [10, 20, 30]));
        assert_eq!(waves(c), (vec![], vec![]));
    });
}

#[test]
fn f05_a_saved_game_does_not_bring_its_wave_table() {
    with_ini("save", INI, |c| {
        let want = {
            rebuild_units(c);
            waves(c)
        };
        assert_eq!(want.1, [(0, 1), (1, 3), (3, 1), (15, 4)]);
        // What the overflow of the queue left in the table of the original.
        for i in 0..WAVE_UNITS.len {
            WAVE_UNITS.set(c, i, 0xac);
        }
        let file = record(c, save);
        assert!(file.ends_with(&[0xac; 16 * 26]), "the table is in the file");
        for i in 0..16 {
            WAVE_SIZES.set(c, i, 0xac);
        }
        play(c, &file, load_save);
        assert_eq!(waves(c), want);
    });
}

#[test]
fn a_saved_game_keeps_the_time_the_waves_have_left() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for i in 0..3 {
        WaveTimer::at(i).set_tile(c, 0x1010 + i as u16);
        WaveTimer::at(i).set_last(c, 900 + i);
    }
    WAVE_TIMER_COUNT.set(c, 2);
    TICK_COUNTER.set(c, 1000);
    let file = record(c, save);
    TICK_COUNTER.set(c, 50);
    play(c, &file, load_save);
    // They were 100 and 99 ticks old; the third is not in use.
    let last = [0, 1, 2].map(|i| WaveTimer::at(i).last(c) as i32);
    assert_eq!(last, [50 - 100, 50 - 99, 902]);
    assert_eq!((TICK_COUNTER.get(c), WaveTimer::at(1).tile(c)), (50, 0x1011));
}

#[test]
fn a_saved_game_has_only_the_first_four_orders() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for i in 0..6 {
        assert_eq!(queue_order(c, MARCH, i, 0x1010 + i as u16, 0), 1);
    }
    let before = orders(c);
    let file = record(c, save);
    for i in 0..6 {
        MonsterOrder::at(i).set_entry(c, 99);
    }
    play(c, &file, load_save);
    assert_eq!(orders(c)[..4], before[..4]);
    // As in the original: the count is that of all six.
    assert_eq!([4, 5].map(|i| orders(c)[i].1), [99, 99]);
}

/// Saves the monsters' part of a game, plays on, and loads it under the fixed rules.
fn reload(c: &mut Ctx) {
    let file = record(c, save);
    for i in 0..16 {
        let o = MonsterOrder::at(i);
        o.set_entry(c, 99);
        o.set_command(c, MARCH as u16);
    }
    play(c, &file, load_save);
}

#[test]
fn c36_the_orders_a_saved_game_does_not_hold_are_made_again() {
    let mut b = fixed(wild_world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let all: Vec<u32> = (1..=9)
        .map(|slot| {
            put(c, slot, MONSTERS as u8, 0x14, 0x1010 + slot);
            pack(c, &[slot])
        })
        .collect();
    let kinds = [ROAM, MARCH, RAID, ROAM, MARCH, ROAM, RAID, AMBUSH];
    for (i, (&squad, kind)) in all.iter().zip(kinds).enumerate() {
        assert_eq!(queue_order(c, kind, squad, 0x2020 + i as u16, 0), 1);
    }
    // One squad waits for a target.
    lose(c, &all[8..]);
    let before = orders(c);
    let timers = [5, 6, 7].map(|i| MonsterOrder::at(i).timer(c));
    reload(c);
    // The fifth, a march, is gone: its squad waits for a target too.
    assert_eq!(orders(c)[..4], before[..4]);
    assert_eq!(orders(c)[4..], before[5..]);
    assert_eq!([4, 5, 6].map(|i| MonsterOrder::at(i).timer(c)), timers);
    assert_eq!(lost(c), [all[8], all[4]]);
    // Once more: there is nothing left to put right.
    let before = orders(c);
    reload(c);
    assert_eq!((orders(c), lost(c)), (before, vec![all[8], all[4]]));
}

#[test]
fn c36_four_orders_are_loaded_as_they_are() {
    let mut b = fixed(wild_world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let all: Vec<u32> = (1..=5).map(|slot| pack(c, &[slot])).collect();
    for &squad in &all[..4] {
        assert_eq!(queue_order(c, MARCH, squad, 0x2020 + squad as u16, 0), 1);
    }
    let before = orders(c);
    reload(c);
    assert_eq!((orders(c), lost(c)), (before, vec![]));
}

#[test]
fn c36_a_full_list_takes_no_more_squads() {
    let mut b = fixed(wild_world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let all: Vec<u32> = (1..=6).map(|slot| pack(c, &[slot])).collect();
    for &squad in &all {
        assert_eq!(queue_order(c, MARCH, squad, 0x2020 + squad as u16, 0), 1);
    }
    lose(c, &[90; 15]);
    reload(c);
    assert_eq!((MONSTER_QUEUE_COUNT.get(c), lost(c).len()), (4, 16));
}

// The start of a map.

/// Units of these types on the map, from slot 1 on; what they are before they are gathered.
fn roaming(ctx: &mut Ctx, kinds: &[u8]) {
    for (slot, &kind) in (1..).zip(kinds) {
        put(ctx, slot, NOBODY, kind, 0x1000 + slot);
    }
}

fn squads_of(ctx: &Ctx, all: &[u32]) -> Vec<Vec<u16>> {
    all.iter().map(|&s| members(ctx, s)).collect()
}

/// The squads of the monsters in use.
fn packs(ctx: &Ctx) -> usize {
    let mut n = 0;
    let mut i = squads::head_inline(ctx, MONSTERS, WILD);
    while i != -1 {
        n += 1;
        i = Squad::at(i as u32).next(ctx);
    }
    n
}

#[test]
fn a_map_without_monsters_has_no_squad_of_them() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    WAVES_STARTED.set(c, 1);
    MONSTER_QUEUE_COUNT.set(c, 3);
    MONSTER_ORDER_TOTAL.set(c, 5);
    lose(c, &[9]);
    set_wave(c, 2, &[(0x14, 1)]);
    put(c, 1, AI, 0, 0x1010);
    form_squads(c);
    assert_eq!((WAVES_STARTED.get(c), orders(c), lost(c), MONSTER_ORDER_TOTAL.get(c)), (0, vec![], vec![], 0));
    assert_eq!((packs(c), unit(c, 1).owner(c)), (0, AI));
    assert_eq!([0, 1].map(|i| MONSTERS_GATHERED.get(c, i)), [3, 0xffff]);
}

#[test]
fn the_monsters_of_the_map_become_the_black_clan() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Types 0x14 to 0x18 are the monsters; one of them is dead, one was never there.
    roaming(c, &[0x13, 0x14, 0x16, 0x18, 0x19, 0x15, 0x15]);
    unit(c, 6).set_state(c, 4);
    unit(c, 7).set_state(c, 0);
    put(c, 0x31f, NOBODY, 0x17, 0x2020);
    form_squads(c);
    // Without a wave to fill they are all in one squad.
    assert_eq!(squads_of(c, &lost(c)), [[0x31f, 4, 3, 2]]);
    assert_eq!(MONSTER_ORDER_TOTAL.get(c), 4);
    let owners = [1, 2, 3, 4, 5, 6, 7, 0x31f].map(|slot| unit(c, slot).owner(c));
    assert_eq!(owners, [NOBODY, 4, 4, 4, NOBODY, NOBODY, NOBODY, 4]);
}

#[test]
fn the_largest_waves_are_filled_first() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[0x14, 0x14, 0x14, 0x15, 0x16, 0x14]);
    set_wave(c, 3, &[(0x14, 1)]);
    set_wave(c, 8, &[(0x14, 1), (0x15, 1)]);
    set_wave(c, 9, &[(0x14, 2)]);
    form_squads(c);
    // Level 8 (the first of two units), and once more without its second unit; then level 9; for level 3
    // nothing is left. The unit in no wave stays alone. The last units of the map come first.
    assert_eq!(squads_of(c, &lost(c)), [vec![4, 6], vec![3], vec![1, 2], vec![5]]);
    assert_eq!((packs(c), MONSTER_ORDER_TOTAL.get(c)), (4, 6));
}

#[test]
fn a_wave_is_filled_as_often_as_there_are_units() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[0x14; 5]);
    set_wave(c, 1, &[(0x14, 1)]);
    set_wave(c, 6, &[(0x14, 2)]);
    form_squads(c);
    assert_eq!(squads_of(c, &lost(c)), [vec![4, 5], vec![2, 3], vec![1]]);
    assert_eq!(packs(c), 3, "the empty ones are freed");
}

#[test]
fn turtles_are_part_of_a_wave_too() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[TURTLE, 0x14, TURTLE]);
    set_wave(c, 14, &[(0x14, 1), (TURTLE, 1)]);
    form_squads(c);
    assert_eq!(squads_of(c, &lost(c)), [vec![3, 2], vec![1]]);
}

#[test]
fn a_crowd_of_fifty_stays_together() {
    for (n, squads) in [(49, 16), (50, 1)] {
        let mut b = wild_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        roaming(c, &vec![0x14; n]);
        set_wave(c, 0, &[(0x14, 1)]);
        form_squads(c);
        assert_eq!((lost(c).len(), MONSTER_ORDER_TOTAL.get(c)), (squads, n as u32), "{n} units");
    }
}

#[test]
fn sixteen_squads_are_the_most_a_map_starts_with() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[0x14; 20]);
    set_wave(c, 0, &[(0x14, 1)]);
    set_wave(c, 1, &[(0x14, 1)]);
    form_squads(c);
    assert_eq!(squads_of(c, &lost(c)), (5..=20).rev().map(|slot| vec![slot]).collect::<Vec<_>>());
    // As in the original: the four others are in a squad that nobody will send anywhere.
    assert_eq!((packs(c), members(c, 1)), (17, vec![4, 3, 2, 1]));
}

#[test]
fn in_mission_23_the_monsters_are_one_squad() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    CAMPAIGN_MISSION.set(c, 0x17);
    set_wave(c, 1, &[(0x14, 1)]);
    roaming(c, &[0x14, 0x14, 0x15]);
    form_squads(c);
    assert_eq!(squads_of(c, &lost(c)), [[3, 2, 1]]);
    assert_eq!(MONSTERS_GATHERED.get(c, 0), 0, "not set there");
}

#[test]
fn without_a_free_squad_the_monsters_stay_as_they_are() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[0x14, 0x14]);
    set_wave(c, 1, &[(0x14, 1)]);
    lose(c, &[9]);
    SQUAD_NEXT_FREE.set(c, 100);
    form_squads(c);
    assert_eq!((lost(c), unit(c, 1).owner(c)), (vec![], NOBODY));
    // One squad is free: it is for all of them.
    SQUAD_NEXT_FREE.set(c, 99);
    for i in 0..99 {
        Squad::at(i).set_used(c, 1);
    }
    form_squads(c);
    assert_eq!((lost(c), members(c, 99)), (vec![99], vec![2, 1]));
}

// A wave.

/// The units of the monsters as (slot, type, tile).
fn monsters(ctx: &Ctx) -> Vec<(u32, u8, u16)> {
    let all = (0..0x320).map(|slot| (slot, unit(ctx, slot)));
    all.filter(|(_, u)| u.state(ctx) != 0 && u.owner(ctx) == 4)
        .map(|(slot, u)| (slot, u.kind(ctx), u.tile(ctx)))
        .collect()
}

#[test]
fn a_wave_appears_around_its_tile() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    set_wave(c, 7, &[(0, 1), (0x15, 2), (0x19, 1)]);
    set_wave(c, 6, &[(1, 5)]);
    set_wave(c, 8, &[(1, 5)]);
    MONSTER_ORDER_TOTAL.set(c, 0x31);
    lose(c, &[50]);
    put(c, 0, HUMAN, 0, 0x3030);
    // The effect goes by the draw.
    next_randoms(c, |r: [u32; 4]| r.map(|r| r & 1) == [0, 1, 1, 0]);
    spawn_wave(c, 0xabcd_1010, 7);
    // The first tile of the ring is taken by the first unit, the last type is two tiles wide.
    let all = [(1, 0, 0x0f0f), (2, 0x15, 0x0f10), (3, 0x15, 0x0f11)];
    let found = monsters(c);
    assert_eq!(found[..3], all);
    let (slot, kind, tile) = found[3];
    assert_eq!((found.len(), slot, kind), (4, 4, 0x19));
    assert!(!is_blocked(c, 0x1210), "the next ring is open");
    let want = [(0x20, 0x0f0f), (0x1f, 0x0f10), (0x1f, 0x0f11), (0x20, tile)];
    assert_eq!(effects(c), want);
    for &(slot, _, tile) in &found {
        assert_eq!((occupant(c, tile), unit(c, slot).on_map(c)), (Some(slot as u16), 1));
        assert_eq!((unit(c, slot).facing(c), unit(c, slot).facing_want(c)), (1, 1));
    }
    assert_eq!(lost(c), [50, 1]);
    assert_eq!(members(c, 1), [4, 3, 2, 1]);
    assert_eq!(MONSTER_ORDER_TOTAL.get(c), 0x35, "a wave is not cut short");
}

#[test]
fn some_waves_do_not_come() {
    let come = |set: &dyn Fn(&mut Ctx), level: u8| {
        let mut b = wild_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        set_wave(c, 0, &[(0, 1)]);
        WAVE_UNITS.set(c, 0xff * 26, 1);
        set(c);
        let before = lost(c).len();
        spawn_wave(c, 0x1010, level);
        let found = monsters(c).len();
        assert_eq!(lost(c).len() - before, found, "no squad either");
        found
    };
    assert_eq!(come(&|_| (), 0), 1);
    assert_eq!(come(&|_| (), 0xff), 0);
    assert_eq!(come(&|c| MONSTER_ORDER_TOTAL.set(c, 0x31), 0), 1);
    assert_eq!(come(&|c| MONSTER_ORDER_TOTAL.set(c, 0x32), 0), 0);
    assert_eq!(come(&|c| lose(c, &[1; 15]), 0), 1);
    assert_eq!(come(&|c| lose(c, &[1; 16]), 0), 0);
    assert_eq!(come(&|c| SQUAD_NEXT_FREE.set(c, 100), 0), 0);
}

#[test]
fn a_unit_may_appear_in_the_row_above_the_map() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let mut open = |tile: u16, from: u32| {
        for t in 0..=0xffff {
            crate::map::tiles::tile_flags_clear(c, t as u32, 1);
            if t != tile {
                block(c, t);
            }
        }
        find_spawn_tile(c, from, 0) & 0xffff
    };
    // As in the original: the columns of a ring that reaches over the top start one row too high.
    assert_eq!(open(0xff21, 0x1010), 0xff21);
    assert_eq!(open(0xff20, 0x1010), 0xffff, "but not its row");
    // The columns count their tiles with the unit's column, which has to stay below the map's height.
    assert_eq!([open(0x0f3d, 0x103f), open(0x103d, 0x103f)], [0x0f3d, 0xffff]);
    assert_eq!([open(0x0320, 0x2020), open(0x0220, 0x2020)], [0x0320, 0xffff], "29 rings");
    assert_eq!([open(0x3f10, 0x3e10), open(0x4010, 0x3f10)], [0x3f10, 0xffff], "the last row");
    // The map has 64 columns; a row takes one more, a column does not.
    assert_eq!([open(0x0f40, 0x103f), open(0x103f, 0x103d), open(0x1040, 0x103e)], [0x0f40, 0x103f, 0xffff]);
}

#[test]
fn c31_a_unit_appears_on_the_map_only() {
    let mut b = fixed(wild_world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let mut open = |tile: u16, from: u32| {
        for t in 0..=0xffff {
            crate::map::tiles::tile_flags_clear(c, t as u32, 1);
            if t != tile {
                block(c, t);
            }
        }
        find_spawn_tile(c, from, 0)
    };
    // The map has 64 by 64 tiles.
    assert_eq!([open(0xff21, 0x1010), open(0x0f40, 0x103f), open(0x4010, 0x3f10)], [0xffff; 3]);
    // Its corners, first and last rows and columns, whatever the unit's own column.
    for tile in [0x0000, 0x003f, 0x3f00, 0x3f3f, 0x0010, 0x1000, 0x3f10, 0x103f] {
        let from = |v: u16| if v < 0x20 { v + 9 } else { v - 9 };
        let from = from(tile >> 8) << 8 | from(tile & 0xff);
        assert_eq!(open(tile, from as u32), tile as u32, "{tile:#x}");
    }
    // Every tile of a ring is looked at.
    for y in 0x0e..=0x12u16 {
        for x in 0x0e..=0x12 {
            let tile = y << 8 | x;
            assert_eq!(open(tile, 0x1010), if tile == 0x1010 { 0xffff } else { tile as u32 });
        }
    }
    assert_eq!([open(0x0320, 0x2020), open(0x0220, 0x2020), open(0x1010, 0x4010)], [0x0320, 0xffff, 0xffff]);
}

#[test]
fn c31_the_rings_are_searched_in_the_order_of_the_original() {
    let first = |fix: bool, blocked: &[u16]| {
        let mut b = if fix { fixed(wild_world()) } else { wild_world() };
        let mut ctx = b.ctx();
        for &t in blocked {
            block(&mut ctx, t);
        }
        find_spawn_tile(&mut ctx, 0x1010, 0) & 0xffff
    };
    let mut blocked = vec![];
    for want in [0x0f0f, 0x0f10, 0x0f11, 0x110f, 0x1110, 0x1111] {
        assert_eq!([first(false, &blocked), first(true, &blocked)], [want; 2]);
        blocked.push(want as u16);
    }
    for want in [0x100f, 0x1011, 0x0e0e] {
        assert_eq!(first(true, &blocked), want);
        blocked.push(want as u16);
    }
}

#[test]
fn a_unit_needs_all_the_tiles_it_stands_on() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Type 0xb is two by two, with its own tile at the bottom right; the first tile is 0x0f0f.
    for t in [0x0f0f, 0x0f0e, 0x0e0e, 0x0e0f] {
        assert_eq!(find_spawn_tile(c, 0x1010, 0xb) & 0xffff, 0x0f0f);
        block(c, t);
        assert_ne!(find_spawn_tile(c, 0x1010, 0xb) & 0xffff, 0x0f0f, "{t:#x} is blocked");
        crate::map::tiles::tile_flags_clear(c, t as u32, 1);
    }
    // Types 0x10 and 0x11 are held up by another flag than the rest.
    crate::map::tiles::tile_flags_set(c, 0x0f0f, 2);
    let first = [0xf, 0x10, 0x11, 0x12].map(|kind| find_spawn_tile(c, 0x1010, kind) & 0xffff == 0x0f0f);
    assert_eq!(first, [true, false, false, true]);
}

#[test]
fn units_without_a_place_or_a_slot_are_left_out() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    set_wave(c, 0, &[(0, 3)]);
    // One tile is open.
    for t in 0..=0xffff {
        if t != 0x1111 {
            block(c, t);
        }
    }
    spawn_wave(c, 0x1010, 0);
    assert_eq!(monsters(c), [(0, 0, 0x1111)]);
    assert_eq!((lost(c), members(c, 1), MONSTER_ORDER_TOTAL.get(c)), (vec![1], vec![0], 1));

    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    set_wave(c, 0, &[(0, 3)]);
    for slot in 0..0x320 {
        unit(c, slot).set_state(c, if slot == 0x31e { 0 } else { 7 });
    }
    spawn_wave(c, 0x1010, 0);
    assert_eq!((members(c, 1), MONSTER_ORDER_TOTAL.get(c)), (vec![0x31e], 1));
    // A squad is on the list even with nobody in it.
    spawn_wave(c, 0x1010, 0);
    assert_eq!((lost(c), members(c, 2)), (vec![1, 2], vec![]));
}

// The queue of orders.

#[test]
fn an_order_starts_a_task_but_a_march_a_timer() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[0x14, 0x14, 0x18]);
    let (raiders, turtle) = (pack(c, &[1, 2]), pack(c, &[3]));
    queue(c, 5, 0);
    assert_eq!(queue_order(c, RAID, raiders, 0x2020, 0x1001), 1);
    assert_eq!(queue_order(c, MARCH, turtle, 0x2121, 0x1002), 1);
    assert_eq!(orders(c), [(RAID, raiders, 0x2020, 2), (MARCH, turtle, 0x2121, 1)]);
    assert_eq!(queued(c, MONSTERS), [(RAID as u16, [raiders, 0x2020, 0x1001])]);
    let task = ListHeader::from_addr(TASK_LISTS).offset(MONSTERS as i32).head(c) as u32;
    assert_eq!([0, 1].map(|i| MonsterOrder::at(i).timer(c)), [task, MARCH_TICKS]);
    assert_eq!([raiders, turtle].map(|s| members(c, s).len()), [2, 1], "they stay with their squads");
}

#[test]
fn an_order_is_filed_even_without_a_task() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = pack(c, &[]);
    while super::tasks::add(c, CLAN, 5, 0, 0, 0, 0, 0, 0) != -1 {}
    assert_eq!(queue_order(c, ROAM, s, 0x2020, 0), 1);
    assert_eq!((orders(c), MonsterOrder::at(0).timer(c)), (vec![(ROAM, s, 0x2020, 0)], 0xff));
}

#[test]
fn a_squad_that_does_not_exist_gets_no_order() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    assert_eq!(queue_order(&mut ctx, ROAM, NULL_SQUAD, 0x2020, 0), 0);
    assert_eq!((orders(&ctx), queued(&ctx, MONSTERS)), (vec![], vec![]));
}

#[test]
fn f04_the_queue_takes_sixteen_orders() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[0x14; 2]);
    let (first, late) = (pack(c, &[1]), pack(c, &[2]));
    for i in 0..16 {
        assert_eq!(queue_order(c, ROAM, first, 0x1000 + i, 0), 1, "order {i}");
    }
    let (full, tasks) = (orders(c), queued(c, MONSTERS));
    assert_eq!(full.len(), 16);
    // The 17th record would lie on the table of the waves.
    assert_eq!(MonsterOrder::at(16).addr, WAVE_UNITS.addr);
    assert_eq!(queue_order(c, ROAM, late, 0x2020, 0), 0);
    assert_eq!(queue_order(c, MARCH, late, 0x2020, 0), 0);
    assert_eq!((orders(c), queued(c, MONSTERS)), (full, tasks), "nothing is done");
    assert!((0..WAVE_UNITS.len).all(|i| WAVE_UNITS.get(c, i) == 0));
    // To join another squad takes no record.
    assert_eq!(queue_order(c, ROAM, late, 0x100f, 0), 1);
    assert_eq!((orders(c).len(), orders(c)[15]), (16, (ROAM, first, 0x100f, 2)));
    assert_eq!((members(c, first), members(c, late)), (vec![2, 1], vec![]));
}

#[test]
fn a_squad_joins_the_one_with_the_same_order() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[0x14; 4]);
    let (first, other, late) = (pack(c, &[1]), pack(c, &[2]), pack(c, &[3, 4]));
    queue_order(c, ROAM, first, 0x2121, 0);
    queue_order(c, MARCH, other, 0x2020, 0);
    queue_order(c, ROAM, first, 0x2020, 0);
    let tasks = queued(c, MONSTERS);
    // A task waits for the battle in the squad's zone.
    let zone = 5;
    Squad::at(late).set_dc(c, zone);
    let waiting = queue(c, 5, 0);
    ai_zone(MONSTERS, zone as u32).set_task(c, waiting);
    assert_eq!(queue_order(c, ROAM, late, 0x2020, 0), 1);
    let want = [(ROAM, first, 0x2121, 1), (MARCH, other, 0x2020, 1), (ROAM, first, 0x2020, 3)];
    assert_eq!(orders(c), want);
    assert_eq!((members(c, first), members(c, other), members(c, late)), (vec![4, 3, 1], vec![2], vec![]));
    for slot in [3, 4] {
        assert_eq!((unit(c, slot).state(c), unit(c, slot).tile_7e(c)), (2, 0x2020));
    }
    assert_eq!(unit(c, 1).state(c), 7, "it goes on as before");
    assert_eq!((woken(c, waiting), queued(c, MONSTERS)), (Some(1), tasks));
}

#[test]
fn those_who_join_a_raid_attack_at_once() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[0x14; 3]);
    let (first, second, third) = (pack(c, &[1]), pack(c, &[2]), pack(c, &[3]));
    build(c, 0x155, HUMAN, 3, 0x2020);
    stand(c, 0x155, 0x2020);
    queue_order(c, RAID, first, 0x2020, 0);
    queue_order(c, RAID, second, 0x2020, 0);
    assert_eq!([1, 2].map(|slot| attacking(c, slot)), [None, Some((3, 0x155))]);
    // The building is gone, and a unit stands there.
    put(c, 9, HUMAN, 0, 0x2020);
    c.wr16(TILE_OCCUPANT_PTR.get(c) + 0x2020 * 2, 0x4000 | 9 << 3);
    queue_order(c, RAID, third, 0x2020, 0);
    assert_eq!(attacking(c, 3), Some((3, NONE)));
    assert_eq!(orders(c), [(RAID, first, 0x2020, 3)]);
}

// A tick.

/// A timer in use: its tile, levels and interval, at level 0 since tick 0.
fn timer(ctx: &mut Ctx, tile: u16, levels: u16, interval: u16) -> WaveTimer {
    let i = WAVE_TIMER_COUNT.get(ctx);
    WAVE_TIMER_COUNT.set(ctx, i + 1);
    let t = WaveTimer::at(i as u32);
    t.set_tile(ctx, tile);
    t.set_levels(ctx, levels);
    t.set_interval(ctx, interval);
    t
}

#[test]
fn the_first_wave_comes_an_interval_after_the_start() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    set_wave(c, 1, &[(0x14, 1)]);
    set_wave(c, 2, &[(0x15, 1)]);
    let (a, ambush) = (timer(c, 0x1010, 0b110, 100), timer(c, 0x2020, 0b110, 0));
    let mut at = |t: u32| {
        TICK_COUNTER.set(c, t);
        // The squads are left without a target: only the waves count here.
        MONSTER_LOST_COUNT.set(c, 0);
        tick(c);
        (monsters(c).iter().map(|m| m.1).collect::<Vec<_>>(), a.level(c), a.last(c))
    };
    assert_eq!(at(5000), (vec![], 0, 5000));
    assert_eq!(at(5099), (vec![], 0, 5000));
    assert_eq!(at(5100), (vec![0x14], 1, 5100));
    assert_eq!(at(5199), (vec![0x14], 1, 5100));
    assert_eq!(at(5250), (vec![0x14, 0x15], 2, 5250), "from the tick it came");
    assert_eq!(at(5350), (vec![0x14, 0x15, 0x14], 1, 5350));
    assert_eq!((WAVES_STARTED.get(c), ambush.level(c), ambush.last(c)), (1, 0, 5000));
}

#[test]
fn a_timer_without_levels_sends_nobody() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    WAVES_STARTED.set(c, 1);
    WAVE_UNITS.set(c, 0xff * 26, 1);
    let t = timer(c, 0x1010, 0, 100);
    TICK_COUNTER.set(c, 100);
    tick(c);
    assert_eq!((t.level(c), t.last(c), monsters(c)), (0xff, 100, vec![]));
}

#[test]
fn a_march_starts_out_again_after_450_ticks() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[TURTLE, TURTLE, 0x14]);
    let (march, roam) = (pack(c, &[1, 2]), pack(c, &[3]));
    queue_order(c, ROAM, roam, 0x2121, 0);
    queue_order(c, MARCH, march, 0x2020, 0);
    let (roaming, o) = (MonsterOrder::at(0).timer(c), MonsterOrder::at(1));
    o.set_timer(c, 2);
    tick(c);
    assert_eq!((o.timer(c), unit(c, 1).state(c)), (1, 7));
    tick(c);
    assert_eq!(o.timer(c), MARCH_TICKS);
    for slot in [1, 2] {
        assert_eq!((unit(c, slot).state(c), unit(c, slot).tile_7e(c)), (2, 0x2020));
    }
    assert_eq!((unit(c, 3).state(c), MonsterOrder::at(0).timer(c)), (7, roaming), "another order");
    assert_eq!(orders(c).len(), 2);
}

/// The total that holds back new waves at 50 keeps the units that died between two orders.
#[test]
fn a_squad_that_dies_without_an_order_stays_in_the_order_total() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = pack(c, &[]);
    MONSTER_LOST.set(c, 0, s);
    MONSTER_LOST_COUNT.set(c, 1);
    MONSTER_ORDER_TOTAL.set(c, 0x32);
    tick(c);
    assert_eq!((lost(c), is_used(c, s)), (vec![], false), "the empty squad is freed");
    assert_eq!(MONSTER_ORDER_TOTAL.get(c), 0x32, "its units are still counted");
    set_wave(c, 0, &[(0, 3)]);
    spawn_wave(c, 0x1010, 0);
    assert_eq!(monsters(c), [], "no wave comes any more");
}

/// Fix C40: the limit of 50 is for the living of clan 4 without the vehicles, whatever the total says.
#[test]
fn c40_only_the_living_hold_the_waves_back() {
    type Change = fn(&mut Ctx);
    // What happens to one of 50 living monsters, and whether a wave comes then.
    let cases: [(&str, Change, bool); 10] = [
        ("nothing", |_| (), false),
        ("gone", |c| unit(c, 7).set_state(c, 0), true),
        ("dying", |c| unit(c, 7).set_state(c, 4), true),
        ("of another clan", |c| unit(c, 7).set_owner(c, 1), true),
        ("of nobody", |c| unit(c, 7).set_owner(c, 0xc8), true),
        ("inside something", |c| unit(c, 7).set_on_map(c, 0), false),
        ("a soldier", |c| unit(c, 7).set_kind(c, 0), false),
        ("a thief", |c| unit(c, 7).set_kind(c, 8), false),
        ("the first vehicle", |c| unit(c, 7).set_kind(c, 0xb), true),
        ("the last vehicle", |c| unit(c, 7).set_kind(c, 0x11), true),
    ];
    // `fixed` with the switch off (P6-40) counts as the original does.
    let (plain, with, without) = (Rules::default(), Rules::from(Profile::Fixed), Rules::new(Profile::Fixed, false));
    let runs = [(with, 0), (with, 0x32), (with, 500), (without, 0x31), (without, 0x32), (plain, 0x31), (plain, 0x32)];
    for (rules, total) in runs {
        let is_fixed = rules.has(Fix::C40);
        for (what, change, comes) in cases {
            let mut b = wild_world();
            b.rules = rules;
            let mut ctx = b.ctx();
            let c = &mut ctx;
            for slot in 1..=50 {
                put(c, slot, 4, 0x14, 0x2000 + slot);
            }
            // The last slot of the table is looked at too.
            unit(c, 50).set_state(c, 0);
            put(c, 0x31f, 4, 0x18, 0x3030);
            change(c);
            MONSTER_ORDER_TOTAL.set(c, total);
            set_wave(c, 0, &[(0x15, 3)]);
            let before = monsters(c).len();
            spawn_wave(c, 0x1010, 0);
            let new = monsters(c).len() - before;
            let want = if is_fixed { comes } else { total < 0x32 };
            assert_eq!(new, if want { 3 } else { 0 }, "fixed {is_fixed}, total {total}, {what}");
            // The total goes on as the original keeps it, for a save that `original` loads.
            assert_eq!(MONSTER_ORDER_TOTAL.get(c), total + new as u32);
        }
    }
}

/// P6-59: C40 goes off after a load. The total is what the orders and the squads on the lost list will take off it,
/// and only the timers that are overdue begin again.
#[test]
fn without_c40_the_total_is_that_of_the_squads_and_no_wave_is_overdue() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let all = [pack(c, &[1, 2, 3]), pack(c, &[4]), pack(c, &[5, 6])];
    for (i, &squad) in all[..2].iter().enumerate() {
        assert_eq!(queue_order(c, MARCH, squad, 0x2020 + i as u16, 0), 1);
    }
    // One of the first has died: its order still takes three off.
    squads::remove_unit(c, all[0], 1);
    // The last entry is no squad: a save may hold anything.
    lose(c, &[all[2], Squad::COUNT]);
    MONSTER_ORDER_TOTAL.set(c, 500);
    TICK_COUNTER.set(c, 10_000);
    for (interval, last) in [(100, 9_900), (100, 9_901), (0, 5), (100, 20)] {
        timer(c, 0x1010, 1, interval).set_last(c, last);
    }
    leave_c40(c);
    assert_eq!(MONSTER_ORDER_TOTAL.get(c), 3 + 1 + 2);
    assert_eq!([0, 1, 2, 3].map(|i| WaveTimer::at(i).last(c)), [10_000, 9_901, 5, 10_000]);
    assert_eq!((orders(c).len(), lost(c).len()), (2, 2), "nothing else changes");
}

/// The three timers of the tests of the pause: due at 100, 40 and 70 ticks after their last wave, which
/// was at tick 10000; every wave is one unit. `alive` monsters live, and the total stands at `total`.
fn paced_world(rules: Rules, alive: u16, total: u32) -> FlatBackend {
    let mut b = wild_world();
    b.rules = rules;
    let mut ctx = b.ctx();
    let c = &mut ctx;
    WAVES_STARTED.set(c, 1);
    for (tile, interval) in [(0x1010, 100), (0x2020, 40), (0x3030, 70)] {
        timer(c, tile, 1, interval).set_last(c, 10_000);
    }
    // Neither an ambush point nor a timer without levels sends a wave: their times do not matter.
    timer(c, 0x4040, 1, 0).set_last(c, 10_900);
    timer(c, 0x4141, 0, 0xffff).set_last(c, 10_900);
    set_wave(c, 0, &[(0x14, 1)]);
    for slot in 1..=alive {
        put(c, slot, 4, 0x14, 0x5000 + slot);
    }
    MONSTER_ORDER_TOTAL.set(c, total);
    b
}

/// The timers that sent a wave in a tick at `t`.
fn sent(c: &mut Ctx, t: u32) -> Vec<u32> {
    TICK_COUNTER.set(c, t);
    // The squads are left without a target: only the waves count here.
    MONSTER_LOST_COUNT.set(c, 0);
    let before = monsters(c).len();
    tick(c);
    let who: Vec<u32> = (0..3).filter(|&i| WaveTimer::at(i).last(c) == t).collect();
    assert_eq!(monsters(c).len() - before, who.len(), "one unit a wave at {t}");
    who
}

const WITH_C40: Rules = Rules { profile: Profile::Fixed, c40_off: false };

/// Fix C40: once the original's count would end the waves, they come 120 s apart and 60 s more by
/// the living monsters (30 ticks a second), one at a time, the one that is late the longest first.
#[test]
fn c40_waves_keep_their_distance_once_the_count_is_full() {
    // Living monsters, and the ticks from the last wave to the next.
    for (alive, pause) in [(0, 3600), (1, 3636), (25, 4500), (49, 5364)] {
        for total in [0x32, 400] {
            let mut b = paced_world(WITH_C40, alive, total);
            let mut ctx = b.ctx();
            let c = &mut ctx;
            assert_eq!(sent(c, 10_100), [], "{alive} alive: all are due, all wait");
            assert_eq!(sent(c, 10_000 + pause - 1), []);
            assert_eq!(sent(c, 10_000 + pause), [1], "{alive} alive: the shortest interval was up first");
            assert_eq!(sent(c, 10_001 + pause), [], "the others keep waiting");
        }
    }
    // One after the other, with the living that the waves before left (the new wave is killed here).
    let mut b = paced_world(WITH_C40, 0, 0x32);
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let mut at = 10_000;
    for next in [1, 2, 0, 1, 2, 0] {
        at += 3600;
        assert_eq!(sent(c, at - 1), []);
        assert_eq!(sent(c, at), [next]);
        for (slot, ..) in monsters(c) {
            unit(c, slot).set_state(c, 0);
        }
    }
}

/// Before the count is full, without the fix, and with its switch off, every timer goes by itself.
#[test]
fn c40_the_pause_is_only_for_a_full_count() {
    let off = Rules::new(Profile::Fixed, false);
    for (rules, total) in [(WITH_C40, 0), (WITH_C40, 0x2f), (Rules::default(), 0), (off, 0), (off, 0x2f)] {
        let mut b = paced_world(rules, 5, total);
        let mut ctx = b.ctx();
        assert_eq!(sent(&mut ctx, 10_100), [0, 1, 2], "{rules:?}, total {total}");
    }
    // The wave that fills the count is the last to come without a pause, even in the same tick.
    let mut b = paced_world(WITH_C40, 5, 0x31);
    let mut ctx = b.ctx();
    assert_eq!(sent(&mut ctx, 10_100), [0]);
    // A full count: a timer has its turn and sends nobody.
    for rules in [Rules::default(), off] {
        let mut b = paced_world(rules, 5, 0x32);
        let mut ctx = b.ctx();
        let c = &mut ctx;
        TICK_COUNTER.set(c, 20_000);
        tick(c);
        assert_eq!((monsters(c).len(), WaveTimer::at(0).last(c)), (5, 20_000), "{rules:?}");
    }
}

/// A timer that finds 50 alive or no room for a squad keeps its turn: the wave comes when there is room.
#[test]
fn c40_a_wave_that_is_held_back_keeps_its_turn() {
    let mut b = paced_world(WITH_C40, 50, 0x32);
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assert_eq!(sent(c, 30_000), []);
    unit(c, 50).set_state(c, 4);
    let empty = pack(c, &[]);
    lose(c, &[empty; 16]);
    TICK_COUNTER.set(c, 30_001);
    tick(c);
    assert_eq!(WaveTimer::at(1).last(c), 10_000, "sixteen squads wait for a target");
    assert_eq!(sent(c, 30_002), [1]);
}

/// The time since the last wave goes through a saved game: the clock may stand anywhere after the load.
#[test]
fn c40_a_load_keeps_the_pause() {
    let mut b = paced_world(WITH_C40, 0, 0x32);
    let mut ctx = b.ctx();
    let c = &mut ctx;
    TICK_COUNTER.set(c, 11_000);
    let file = record(c, save);
    for clock in [11_000, 50, 900_000] {
        TICK_COUNTER.set(c, clock);
        play(c, &file, load_save);
        // No INI here to make the wave table from again (F05).
        set_wave(c, 0, &[(0x14, 1)]);
        assert_eq!(MONSTER_ORDER_TOTAL.get(c), 0x32);
        assert_eq!(sent(c, clock + 2599), [], "1000 of the 3600 ticks were over");
        assert_eq!(sent(c, clock + 2600), [1]);
        for (slot, ..) in monsters(c) {
            unit(c, slot).set_state(c, 0);
        }
    }
}

#[test]
fn a_march_ends_when_nobody_is_left() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    roaming(c, &[TURTLE]);
    let (gone, march) = (pack(c, &[]), pack(c, &[1]));
    let other = pack(c, &[]);
    for (s, tile) in [(gone, 0x2020), (other, 0x2121), (march, 0x2222)] {
        queue_order(c, MARCH, s, tile, 0);
    }
    for i in [0, 2] {
        MonsterOrder::at(i).set_timer(c, 1);
    }
    MonsterOrder::at(0).set_counter(c, 3);
    MONSTER_ORDER_TOTAL.set(c, 10);
    tick(c);
    // The last order took the place of the ended one and had its turn there.
    assert_eq!(orders(c), [(MARCH, march, 0x2222, 1), (MARCH, other, 0x2121, 0)]);
    assert_eq!([0, 1].map(|i| MonsterOrder::at(i).timer(c)), [MARCH_TICKS, MARCH_TICKS - 1]);
    assert_eq!(unit(c, 1).tile_7e(c), 0x2222);
    assert_eq!((MONSTER_ORDER_TOTAL.get(c), lost(c)), (7, vec![]));
    assert_eq!([gone, march, other].map(|s| is_used(c, s)), [false, true, true]);
}

#[test]
fn in_mission_23_the_squad_gets_a_task_of_its_own() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    CAMPAIGN_MISSION.set(c, 0x17);
    WAVES_STARTED.set(c, 1);
    timer(c, 0x1010, 1, 1);
    set_wave(c, 0, &[(0, 1)]);
    TICK_COUNTER.set(c, 100);
    let entry = SCRIPT_ENTRIES.get(c, 0x12);
    SCRIPT_ENTRIES.set(c, 0x12, 0);
    lose(c, &[7, 8]);
    tick(c);
    assert_eq!((lost(c), queued(c, MONSTERS)), (vec![7, 8], vec![]), "no such task");
    SCRIPT_ENTRIES.set(c, 0x12, entry);
    tick(c);
    assert_eq!((lost(c), queued(c, MONSTERS)), (vec![7], vec![(0x12, [8, 0, 0])]));
    tick(c);
    tick(c);
    assert_eq!((lost(c), queued(c, MONSTERS).len()), (vec![], 2));
    assert_eq!(monsters(c), [], "no wave comes");
}

// The target of a squad.

/// The tile the squad in [`target_of`] stands on, and those it may go to.
const HERE: u16 = 0x1010;
const MARK: u16 = 0x3030;
const POINT: u16 = 0x2828;
/// The storage of clan 0 to 3.
const STORAGES: [u16; 4] = [0x2000, 0x2100, 0x2200, 0x2300];

/// A lone squad without an order, with one unit of type `kind`; an ambush point, a marked tile and a
/// storage of each clan to go to.
fn seeker(ctx: &mut Ctx, kind: u8) -> u32 {
    put(ctx, 1, 4, kind, 0x0505).set_tile_7c(ctx, HERE);
    let s = pack(ctx, &[1]);
    lose(ctx, &[s]);
    WAVES_STARTED.set(ctx, 1);
    timer(ctx, POINT, 0, 0);
    set_class(ctx, MARK, 0x1c, 0);
    for (clan, tile) in (0..).zip(STORAGES) {
        build(ctx, 10 + clan as u16, clan, 3, tile);
    }
    s
}

/// What the squad of [`seeker`] is sent to when the draws are `clan` and `roll`: command and tile.
fn target_of(ctx: &mut Ctx, squad: u32, clan: u32, roll: u32) -> Option<(u32, u16)> {
    next_randoms(ctx, |r: [u32; 2]| (r[0] + 1) & 3 == clan && r[1] % 100 == roll);
    lose(ctx, &[squad]);
    tick(ctx);
    let all = orders(ctx);
    assert!(all.len() <= 1);
    assert_eq!(lost(ctx).is_empty(), all.len() == 1, "it leaves the list with an order");
    let keys: Vec<_> = all.iter().map(|o| (o.0 as u16, [squad, o.2 as u32, HERE as u32])).collect();
    assert_eq!(super::test_world::take_tasks(ctx, MONSTERS), keys);
    MONSTER_QUEUE_COUNT.set(ctx, 0);
    all.first().map(|o| (o.0, o.2))
}

#[test]
fn the_roll_decides_where_a_squad_goes() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = seeker(c, 0x14);
    chances(c, [5, 10, 20]);
    LIST_OWNER.set(c, 1);
    let mut go = |clan, roll| target_of(c, s, clan, roll).unwrap();
    // The storage of the player, whatever the clan.
    assert_eq!([go(3, 0), go(2, 4)], [(RAID, STORAGES[1]); 2]);
    for clan in 0..4 {
        assert_eq!([go(clan, 5), go(clan, 14)], [(RAID, STORAGES[clan as usize]); 2]);
        assert_eq!([go(clan, 15), go(clan, 34)], [(AMBUSH, POINT); 2]);
        assert_eq!([go(clan, 35), go(clan, 99)], [(ROAM, MARK); 2]);
    }
}

#[test]
fn a_squad_without_its_target_takes_the_next_kind() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = seeker(c, 0x14);
    chances(c, [5, 10, 20]);
    WAVE_TIMER_COUNT.set(c, 0);
    assert_eq!(target_of(c, s, 2, 20), Some((RAID, STORAGES[2])), "no ambush point");
    for id in 10..14 {
        crate::layout::buildings::Building::at(id).set_state(c, 0);
        crate::layout::buildings::Building::at(id).set_owner(c, 0xff);
    }
    assert_eq!([0, 10, 20].map(|roll| target_of(c, s, 2, roll)), [Some((ROAM, MARK)); 3], "no storage");
    set_class(c, MARK, 0, 0);
    assert_eq!([0, 10, 20, 50].map(|roll| target_of(c, s, 2, roll)), [None; 4]);
}

#[test]
fn a_turtle_marches_to_a_mark_whatever_the_roll() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = seeker(c, TURTLE);
    next_randoms(c, |r: [u32; 2]| r[1].is_multiple_of(100));
    tick(c);
    assert_eq!((orders(c), lost(c)), (vec![(MARCH, s, MARK, 1)], vec![]));
    assert_eq!(queued(c, MONSTERS), []);
    MONSTER_QUEUE_COUNT.set(c, 0);
    // Without a mark it goes by the roll.
    set_class(c, MARK, 0, 0);
    assert_eq!(target_of(c, s, 2, 0), Some((RAID, STORAGES[0])));
}

#[test]
fn a_target_has_to_be_in_reach() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = seeker(c, 0x14);
    // Tiles of another region.
    let far = |c: &mut Ctx, tile: u16, region: u16| {
        c.wr16(TILE_OCCUPANT_PTR.get(c) + tile as u32 * 2, region);
    };
    far(c, MARK, 7);
    let mut seed = 0;
    let mut tries = |c: &mut Ctx, want: Option<(u32, u16)>| {
        // The number is drawn again in `target_of`; look at what is left after it.
        next_randoms(c, |r: [u32; 2]| (r[0] + 1) & 3 == 2 && r[1] % 100 == 50);
        seed = c.state().rng.seed;
        assert_eq!(target_of(c, s, 2, 50), want);
        drawn(c, seed) - 2
    };
    assert_eq!(tries(c, None), 20, "draws for a mark");
    far(c, HERE, 7);
    assert_eq!(tries(c, Some((ROAM, MARK))), 1);
    // The storages are not in that region, but a second mark is no obstacle.
    assert_eq!(target_of(c, s, 2, 0), Some((ROAM, MARK)));
}

#[test]
fn a_squad_waits_while_the_queue_is_full() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = seeker(c, 0x14);
    for i in 0..16 {
        queue_order(c, MARCH, 90, 0x3a00 + i, 0);
    }
    lose(c, &[s, s]);
    tick(c);
    assert_eq!((orders(c).len(), lost(c)), (16, vec![s, s]));
    MONSTER_QUEUE_COUNT.set(c, 15);
    tick(c);
    assert_eq!((orders(c).len(), lost(c)), (16, vec![s]), "one squad a tick");
}

#[test]
fn an_empty_squad_is_given_up() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = seeker(c, 0x14);
    let empty = pack(c, &[]);
    lose(c, &[s, empty]);
    tick(c);
    assert_eq!((lost(c), orders(c), is_used(c, empty), is_used(c, s)), (vec![s], vec![], false, true));
}

#[test]
fn only_humans_are_raided_when_the_ini_says_so() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = seeker(c, 0x14);
    chances(c, [0, 100, 0]);
    player(c, 3).set_controller(c, CONTROLLER_AI);
    // Two computer clans are drawn, then the human one, then the roll and the storage.
    let clans = |r: [u32; 3]| r.map(|r| (r + 1) & 3) == [2, 3, 1];
    for (flag, clan) in [(0, 2), (1, 1)] {
        HUMAN_ONLY.set(c, flag);
        next_randoms(c, clans);
        lose(c, &[s]);
        MONSTER_QUEUE_COUNT.set(c, 0);
        tick(c);
        assert_eq!(orders(c), [(RAID, s, STORAGES[clan], 1)], "flag {flag}");
    }
}

#[test]
fn the_ambush_points_take_turns() {
    let mut b = wild_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = seeker(c, 0x14);
    chances(c, [0, 0, 100]);
    // Behind the first: a spawn point, a free record and another ambush point.
    for (tile, interval) in [(0x2929, 30000), (0xffff, 0), (0x2a2a, 0)] {
        timer(c, tile, 0, interval);
    }
    let all = [0; 4].map(|_| target_of(c, s, 0, 50).unwrap());
    assert_eq!(all, [(AMBUSH, 0x2a2a), (AMBUSH, POINT), (AMBUSH, 0x2a2a), (AMBUSH, POINT)]);
    // With the cursor past the end it starts from the first.
    AMBUSH_CURSOR.set(c, 77);
    assert_eq!((target_of(c, s, 0, 50), AMBUSH_CURSOR.get(c)), (Some((AMBUSH, POINT)), 0));
    let class = TILE_CLASS_PTR.get(c);
    assert_eq!(c.rd8(class + MARK as u32), 0x1c, "a mark was there all the time");
}

#[test]
fn c36_a_list_that_does_not_end_does_not_hold_up_the_load() {
    let mut b = fixed(wild_world());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let squad = pack(c, &[1]);
    Squad::at(squad).set_next(c, squad as i32);
    assert_eq!(queue_order(c, ROAM, squad, 0x2020, 0), 1);
    let task = MonsterOrder::at(0).timer(c);
    Task::at(task).set_next(c, task as i32);
    MONSTER_QUEUE_COUNT.set(c, 5);
    reload(c);
    assert_eq!((MONSTER_QUEUE_COUNT.get(c), lost(c)), (4, vec![]));
}
