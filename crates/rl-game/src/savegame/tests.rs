//! Tests of [`super`]: whole saved games on a disk of their own ([`Disk`]), the map files, and the
//! other files read here.

use super::*;
use crate::ai::saveload_tests::{bytes_at, record, scribble, words};
use crate::ai::test_world::{CLAN, MASK_8, OTHER, ai_world, class, queue, queued};
use crate::layout::buildings::{BUILDING_COUNTS, Building, BuildingFootprint, BuildingRecord, ClanList};
use crate::layout::economy::{FOOD, STONE, StockEntry, Storage, stock as stock_of};
use crate::layout::map::{Footprint, PLANE_PTRS, REGION_IDENTITY, TILE_OCCUPANT_PTR, VIEW_H, VIEW_W};
use crate::layout::messages::MSG_BYTE_59;
use crate::layout::misc::{MAP_NAME_PREFIX, MAP_NAME_SUFFIX, SELECTION_BYTE, SLOT_NAME_STRIDE};
use crate::layout::objectives::{OBJECTIVE_DONE, Objective, ZONE_B_COUNTER, Zone};
use crate::layout::players::{PLAYERS_PTR, PairFlag, SAVED_PLAYERS_PTR, player};
use crate::layout::projectiles::{PROJECTILES_PTR, Projectile};
use crate::layout::ranking::{CLAN_RECORDS, RANK_BYTES, RANK_COPY, RANK_TABLE};
use crate::layout::research::{ResearchItem, ResearchState, item};
use crate::layout::sprites::DEFAULT_TABLE;
use crate::layout::trade::{OPEN, PARTNER};
use crate::layout::units::{GROUP_TABLE, UnitStats, unit};
use crate::minimap::{BUF_LAYER_B, BUF_LAYER_C};
use crate::port::testing::FlatBackend;
use crate::savefile::OPEN_FILE;
use crate::savefile::file_tests::{Disk, all_closed, fill, joined, map_blocks, path_blocks, put_str, route_blocks};

const GROUPS: u32 = 0x6d_0000;
/// The table of the game's texts, and the texts, 0x40 bytes apart.
pub const TEXTS: u32 = 0x6e_0000;
/// Five records: the clans and the monsters.
const PLAYERS: u32 = 5 * 0x14;
/// Memory for file names and small results.
const NAMES: u32 = 0x6f_1000;
const OUT: u32 = 0x70_0000;

/// A pattern for a slot's name in an old file, and for the name of a new save.
const FORMATS: [(u32, &str); 3] = [(FMT_SLOT_NAME, "Old save %d"), (0x494b17, "%s %d"), (0x494b1e, "(%d)")];

/// What opening files, numbers in texts and the text table need.
fn texts(ctx: &mut Ctx) {
    ctx.wr_bytes(crate::crt::string::UTOA_DIGITS, b"0123456789abcdef");
    for c in b'0'..=b'9' {
        ctx.wr8(crate::crt::string::CTYPE + c as u32 + 1, crate::crt::string::DIGIT);
    }
    let modes = [
        MODE_READ_A,
        MODE_READ_B,
        MODE_READ_C,
        MODE_SLOT_SCAN,
        MODE_SAVE_READ,
        MODE_MAP_READ,
        0x494888,
        0x4948a8,
        0x4948d3,
        0x494b4b,
        0x494da4,
        0x494db7,
        0x494df5,
        0x494e2f,
        0x494e37,
        0x494f00,
        0x494f03,
    ];
    for at in modes {
        put_str(ctx, at, "rb");
    }
    put_str(ctx, MODE_SAVE_WRITE, "wb");
    for (at, s) in FORMATS {
        put_str(ctx, at, s);
    }
    put_str(ctx, GAME_DIR, "C:\\RISING");
    put_str(ctx, CD_DRIVE.addr, "D:");
    DWORD_TABLE_PTR.set(ctx, TEXTS);
    for i in 0..0x80 {
        ctx.wr32(TEXTS + i * 4, TEXTS + 0x1000 + i * 0x40);
        put_str(ctx, TEXTS + 0x1000 + i * 0x40, &format!("text {i:#x}"));
    }
    for slot in 0..10 {
        ctx.wr32(SLOT_FILE_PTRS + slot * 4, NAMES + slot * 0x10);
        put_str(ctx, NAMES + slot * 0x10, &format!("SAVE{slot}.SAV"));
    }
}

fn disk(tag: &str) -> Disk {
    let mut d = Disk::new(tag, FlatBackend::default());
    texts(&mut d.b.ctx());
    d
}

/// A game with a computer player ([`ai_world`]) that can be saved and loaded, and map files on the CD.
fn game(ctx: &mut Ctx) {
    texts(ctx);
    path_blocks(ctx);
    GROUP_TABLE.set(ctx, GROUPS);
    for clan in 0..4 {
        ctx.wr32(GROUPS + clan * 4, GROUPS + 0x100 + clan * 0xb00);
    }
    ctx.wr_bytes(SAVE_HEADER_PTR, b"SAV6");
    VIEW_W.set(ctx, 25);
    VIEW_H.set(ctx, 18);
    // Room for the two digits at +0xc.
    put_str(ctx, MAP_NAME_PREFIX, "\\World\\Monde00");
    put_str(ctx, MAP_NAME_SUFFIX, ".dat");
}

pub fn game_disk(tag: &str) -> Disk {
    let mut d = Disk::new(tag, ai_world());
    game(&mut d.b.ctx());
    d
}

/// The stock as the original keeps it.
fn stock_bytes(ctx: &mut Ctx) -> Vec<u8> {
    ctx.with_memory(|ctx| bytes_at(ctx, StockEntry::BASE, 0x80))
}

/// Where the original keeps the players' records, the pair flags and the saved copy of the records.
fn player_blocks(ctx: &Ctx) -> [(u32, u32); 3] {
    [(PLAYERS_PTR.get(ctx), PLAYERS), (PairFlag::BASE, 0x40), (SAVED_PLAYERS_PTR.get(ctx), PLAYERS)]
}

/// Everything in a saved game behind its header and name, part by part, in the order of the file.
pub fn parts(ctx: &mut Ctx) -> Vec<(&'static str, Vec<u8>)> {
    let marks = [
        (CAMPAIGN_MISSION.addr, 1),
        (TICK_COUNTER.addr, 4),
        (LOOP_FLAGS.addr, 4),
        (SAVE_WORD_508F84, 4),
        (VIEW_X.addr, 2),
        (VIEW_Y.addr, 2),
        (MAP_WIDTH.addr, 2),
        (MAP_HEIGHT.addr, 2),
        (MINIMAP_X.addr, 2),
        (MINIMAP_Y.addr, 2),
        (ZONE_B_COUNTER.addr, 4),
        (Thefts::BASE, 4),
    ];
    let marks = ctx.with_memory(|ctx| joined(ctx, &marks));
    let blocks = player_blocks(ctx);
    let [players, pairs, saved_players] = ctx.with_memory(|ctx| blocks.map(|(at, n)| bytes_at(ctx, at, n)));
    let mut all = vec![
        ("marks", marks),
        ("zones", record(ctx, ai::saveload::save_zones)),
        ("stock", stock_bytes(ctx)),
        ("players", players),
        ("pairs", pairs),
        ("saved players", saved_players),
        ("building types", [words(&[0x16]), bytes_at(ctx, BUILDING_TYPE_ENABLED.addr, 4 * 0x16)].concat()),
        ("unit types", [words(&[0x1a]), bytes_at(ctx, KIND_PAIR_FLAGS, 4 * 0x1a)].concat()),
        ("spells", record(ctx, misc::grid_save)),
        ("units", record(ctx, savefile::write_units)),
    ];
    let used: Vec<u16> = (0..1000).filter(|&id| Building::at(id as u32).state(ctx) != 0).collect();
    let mut buildings = words(&[used.len() as u16, 0x114]);
    for id in used {
        buildings.extend(words(&[id]));
        buildings.extend(ctx.state().buildings.records[id as usize].to_bytes());
    }
    let research = record(ctx, research::save_state);
    // The states of the clans, their second copy, and the clan tables.
    let (states, copy) = (4 * (5 + 8 + 4), 0x40);
    let routes = record(ctx, units::route::save_state);
    let map = map_blocks(ctx);
    let clans = record(ctx, units::ranking::save_clan_records);
    let projectiles = ctx.with_memory(|ctx| bytes_at(ctx, PROJECTILES_PTR.get(ctx), 100 * Projectile::STRIDE));
    all.extend([
        ("buildings", buildings),
        ("projectiles", projectiles),
        ("map", joined(ctx, &map)),
        ("research", research[..states].to_vec()),
        ("research copy", research[states..states + copy].to_vec()),
        ("clan tables", research[states + copy..].to_vec()),
        ("messages", record(ctx, savefile::write_messages)),
        ("occupants", routes[..0x2_0000].to_vec()),
        ("routes", routes[0x2_0000..].to_vec()),
        ("objectives", record(ctx, crate::objectives::save_state)),
        ("computer clans", record(ctx, ai::saveload::save_ai_state)),
        ("ranks copy", bytes_at(ctx, RANK_COPY, RANK_BYTES)),
        ("ranks", bytes_at(ctx, RANK_TABLE, RANK_BYTES)),
        ("clan records", clans),
    ]);
    all
}

/// The parts that a file of `version` has not got.
fn missing(version: u8) -> Vec<&'static str> {
    let since = [(2, "ranks copy"), (4, "ranks"), (4, "research copy"), (5, "saved players"), (6, "clan records")];
    since.into_iter().filter(|p| version < p.0).map(|p| p.1).collect()
}

/// A saved game of `version` with these parts.
fn file_of(version: u8, name: &str, parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut file = vec![];
    if version > 0 {
        file.extend([b'S', b'A', b'V', b'0' + version]);
    }
    if version >= 3 {
        let mut field = name.as_bytes().to_vec();
        field.resize(0x20, 0);
        file.extend(field);
    }
    for (part, bytes) in parts {
        if missing(version).contains(part) {
            continue;
        }
        file.extend(bytes);
        if version == 0 && *part == "occupants" {
            // The oldest files have a second table there.
            file.extend(vec![0xee; 0x2_0000]);
        }
    }
    file
}

/// Fills the state of the game with values that a load leaves as they are.
pub fn play_on(ctx: &mut Ctx) {
    let blocks = map_blocks(ctx);
    fill(ctx, &blocks);
    let blocks = route_blocks(ctx);
    fill(ctx, &blocks);
    fill(
        ctx,
        &[
            (BUILDING_TYPE_ENABLED.addr, 4 * 0x16),
            (KIND_PAIR_FLAGS, 4 * 0x1a),
            (Zone::BASE, 4000),
            (RANK_COPY, 2 * RANK_BYTES),
            (CLAN_RECORDS, 0x20),
            (ResearchState::BASE, 0x80),
        ],
    );
    ctx.with_memory(|ctx| {
        let table = PROJECTILES_PTR.get(ctx);
        fill(ctx, &[(table, 100 * Projectile::STRIDE), (StockEntry::BASE, 0x80)]);
        let players = player_blocks(ctx);
        fill(ctx, &players);
    });
    CAMPAIGN_MISSION.set(ctx, 7);
    TICK_COUNTER.set(ctx, 0x0102_0304);
    ctx.wr32(LOOP_FLAGS.addr, 0x0506_0708);
    ctx.wr32(SAVE_WORD_508F84, 0x090a_0b0c);
    VIEW_X.set(ctx, 10);
    VIEW_Y.set(ctx, 20);
    MAP_WIDTH.set(ctx, 80);
    MAP_HEIGHT.set(ctx, 90);
    MINIMAP_X.set(ctx, 100);
    MINIMAP_Y.set(ctx, 200);
    ZONE_B_COUNTER.set(ctx, 0x0d0e_0f10);
    for i in 0..4 {
        Thefts::at(i).set_left(ctx, 0x32);
    }
    OTHER_UNITS_ALIVE.set(ctx, 1);
    HUMAN_UNITS_ALIVE.set(ctx, 2);
    crate::messages::push(ctx, 3, 0x1234);
    for (slot, owner) in [(4, 1), (700, 2)] {
        let u = unit(ctx, slot);
        scribble(ctx, u.address(), 0x114);
        u.set_owner(ctx, owner);
        u.set_kind(ctx, 5);
        u.set_state(ctx, 7);
        // As a load leaves them.
        u.set_list_flag(ctx, 0);
        u.set_sound(ctx, u32::MAX);
        u.set_attack_tick(ctx, 0);
    }
    for (id, owner, kind) in [(3, 1, 8), (17, 1, 8), (999, 2, 3)] {
        let b = Building::at(id);
        ctx.state_mut().buildings.records[id as usize] = BuildingRecord::from_bytes(&std::array::from_fn(|i| {
            ((i as u32 + id).wrapping_mul(0x9e37_79b1) >> 24) as u8
        }));
        b.set_owner(ctx, owner);
        b.set_kind(ctx, kind);
        b.set_state(ctx, 4);
    }
    misc::grid_b_set(ctx, 1, 2);
}

/// Leaves traces of another game where nothing may depend on them, and on the stack, which the original
/// uses without clearing it. [`check_cleared`] looks for the ones that a load removes.
fn leave_traces(ctx: &mut Ctx) {
    let sp = ctx.sp();
    for at in sp - 0x1000..sp - 0x10 {
        ctx.wr8(at, 0xcc);
    }
    fill(ctx, &[(DEFAULT_TABLE, 60)]);
    MSG_BYTE_59.set(ctx, 1);
    Projectile::at(7).set_active(ctx, 1);
    for layer in [BUF_LAYER_B, BUF_LAYER_C] {
        let at = ctx.rd32(layer);
        ctx.wr8(at + 0x3f, 9);
    }
}

fn check_cleared(ctx: &Ctx) {
    let table: Vec<u8> = bytes_at(ctx, DEFAULT_TABLE, 60);
    assert_eq!(table, words(&[0x29b1, 1, 0]).repeat(10));
    assert_eq!(MSG_BYTE_59.get(ctx), 0);
}

/// [`check_cleared`], and what a saved game brings but a map does not.
fn check_cleared_by_a_map(ctx: &Ctx) {
    check_cleared(ctx);
    assert_eq!(Projectile::at(7).active(ctx), 0);
    assert_eq!([BUF_LAYER_B, BUF_LAYER_C].map(|b| ctx.rd8(ctx.rd32(b) + 0x3f)), [0; 2]);
}

/// The first difference between two lists of parts.
fn same(got: &[(&'static str, Vec<u8>)], want: &[(&'static str, Vec<u8>)], but: &[&str]) {
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(want) {
        if !but.contains(&w.0) {
            let at = g.1.iter().zip(&w.1).position(|(a, b)| a != b);
            assert_eq!((g.0, g.1.len(), at), (w.0, w.1.len(), None), "the first difference");
        }
    }
}

#[test]
fn a_game_is_saved_part_by_part() {
    let mut d = game_disk("save");
    d.put("SAVE3.SAV", b"SAV6Mission x\0");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    put_str(c, TEXTS + 0x1000 + 0x73 * 0x40, "Mission");
    leave_traces(c);
    let want = parts(c);
    save_game(c, 2);
    assert_eq!((OPEN_FILE.get(c), all_closed(c)), (0, true));
    let file = d.get("SAVE2.SAV");
    assert_eq!(file[..0x10], *b"SAV6Mission 7(1)");
    assert_eq!(file[0x10], 0, "the name of the mission, the first of that name");
    let want = file_of(6, "", &want);
    assert_eq!(file.len(), want.len());
    let at = (0x24..file.len()).find(|&i| file[i] != want[i]);
    assert_eq!(at, None, "the first difference");
    // Only the one slot is written, and the next save of the mission has the next number.
    assert_eq!(d.get("SAVE3.SAV"), b"SAV6Mission x\0");
    let mut ctx = d.b.ctx();
    save_game(&mut ctx, 0);
    assert_eq!(d.get("SAVE0.SAV")[..0x11], *b"SAV6Mission 7(2)\0");
}

/// The host's own save (P6-44) is the player's, but for the number in the name, and needs no file.
#[test]
fn the_hosts_save_holds_what_the_players_does() {
    let mut d = game_disk("snapshot");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    put_str(c, TEXTS + 0x1000 + 0x73 * 0x40, "Mission");
    leave_traces(c);
    let names = c.host_bytes(SLOT_NAMES, 0x140);
    d.b.captured = Some(Vec::new());
    snapshot(&mut d.b.ctx());
    let taken = d.b.captured.take().unwrap();
    let c = &mut d.b.ctx();
    assert_eq!((OPEN_FILE.get(c), c.host_bytes(SLOT_NAMES, 0x140)), (0, names));
    save_game(c, 2);
    let file = d.get("SAVE2.SAV");
    assert_eq!(taken[..0x24], [b"SAV6Mission 7".as_slice(), &[0; 0x17]].concat());
    assert_eq!(taken.len(), file.len());
    assert_eq!((0x24..file.len()).find(|&i| file[i] != taken[i]), None, "the first difference");
}

/// P6-74: that of a skirmish has the name and the choices of the player's.
#[test]
fn the_hosts_save_of_a_skirmish_is_named_as_the_players() {
    use crate::skirmish::{MISSION, Setup, furnish, pretend, setup};
    let mut d = game_disk("snapshot-skirmish");
    let words = Setup::parse("CRANE 1 tech");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    put_str(c, TEXTS + 0x1000 + 0x73 * 0x40, "Mission");
    player(1).set_controller(c, 2);
    c.state_mut().skirmish = words;
    furnish(c, PAGE_NAME);
    pretend(c, MISSION);
    assert!(words.is_some() && setup(c) == words);
    drop(ctx);
    let mut take = |ours: bool| {
        d.b.own_texts = ours;
        d.b.captured = Some(Vec::new());
        snapshot(&mut d.b.ctx());
        d.b.captured.take().unwrap()
    };
    let name = |v: &[u8]| v[4..0x24].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect::<String>();
    let (ours, original) = (take(true), take(false));
    assert_eq!((name(&ours), name(&original)), ("Jogo personalizado".into(), "Mission 51".into()));
    save_game(&mut d.b.ctx(), 2);
    assert!(ours[0x24..] == d.get("SAVE2.SAV")[0x24..], "all of it but the name");
}

#[test]
fn a_game_loads_as_it_was_saved_whatever_was_played_since() {
    let mut d = game_disk("load");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    let want = parts(c);
    save_game(c, 1);
    let mut later = game_disk("load-later");
    later.put("SAVE1.SAV", &d.get("SAVE1.SAV"));
    let mut ctx = later.b.ctx();
    let c = &mut ctx;
    // Things that are not in the file have to go.
    unit(c, 30).set_state(c, 7);
    Building::at(40).set_state(c, 4);
    OTHER_UNITS_ALIVE.set(c, 0);
    HUMAN_UNITS_ALIVE.set(c, 0);
    crate::messages::push(c, 1, 1);
    crate::messages::push(c, 1, 1);
    leave_traces(c);
    load_game(c, 1);
    check_cleared(c);
    assert_eq!((OPEN_FILE.get(c), all_closed(c)), (0, true));
    let got = parts(c);
    same(&got, &want, &[]);
    assert_eq!((OTHER_UNITS_ALIVE.get(c), HUMAN_UNITS_ALIVE.get(c)), (1, 2));
    // What the file does not hold is made again: the counts, the lists of what can be had, the zones
    // of the screen.
    assert_eq!([8, 3].map(|k| BUILDING_COUNTS.get(c, 22 + k)), [2, 0]);
    assert_eq!([8, 3].map(|k| BUILDING_COUNTS.get(c, 2 * 22 + k)), [0, 1]);
    let list = |c: &Ctx, at: u32| -> Vec<u16> { (0..c.rd16(at) as u32).map(|i| c.rd16(at + 6 + i * 2)).collect() };
    let builders: Vec<u16> =
        (0..0x16).filter(|&k| k != 0x14 && BUILDING_TYPE_ENABLED.get(c, 22 + k as u32) != 0).collect();
    assert!(!builders.is_empty());
    assert_eq!(list(c, GROUPS + 0x100 + 0xb00 + 7 * 0x68), builders);
    assert_eq!(ClanList::of(2, 3).slots(c), 3, "the offers of the store of clan 2");
    assert_ne!(crate::layout::misc::SLOT_LAST.get(c), 0);
}

#[test]
fn the_spells_known_are_on_offer_after_a_load() {
    let mut d = game_disk("spells");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    misc::grid_clear_all(c);
    // The first set of clan 3.
    c.wr8(crate::layout::misc::GRID_8X5 + 3 * 5 + 4, 1);
    save_game(c, 0);
    let list = GROUPS + 0x100 + 3 * 0xb00 + 4 * 0x68;
    assert_eq!(c.rd16(list), 0);
    load_game(c, 0);
    assert_eq!((c.rd16(list), c.rd16(list + 6)), (1, 4));
}

#[test]
fn a_view_off_the_map_is_put_back_after_a_load() {
    let mut d = game_disk("clamp");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    VIEW_X.set(c, 70);
    MINIMAP_Y.set(c, 2000);
    save_game(c, 0);
    load_game(c, 0);
    assert_eq!((VIEW_X.get(c), VIEW_Y.get(c)), (80 - 25, 20));
    assert_eq!((MINIMAP_X.get(c), MINIMAP_Y.get(c)), (100, 18 * 32 - 64 - 2));
}

/// The original writes the thefts each clan has left and reads them, but the units, read later,
/// give all of them back.
#[test]
fn loading_a_game_gives_the_thefts_back() {
    let mut d = game_disk("thefts");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    Thefts::at(1).set_left(c, 3);
    save_game(c, 0);
    let marks = file_of(6, "", &[]).len();
    assert_eq!(d.get("SAVE0.SAV")[marks + 29..marks + 33], [0x32, 3, 0x32, 0x32]);
    let mut ctx = d.b.ctx();
    load_game(&mut ctx, 0);
    assert_eq!(Thefts::at(1).left(&ctx), 0x32);
}

#[test]
fn c28_a_clan_has_the_thefts_it_had_left() {
    let mut d = game_disk("thefts-kept");
    d.b.rules = crate::rules::Rules::from(crate::rules::Profile::Fixed);
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    let left = [50, 3, 0, 17];
    for (clan, n) in (0..).zip(left) {
        Thefts::at(clan).set_left(c, n);
    }
    save_game(c, 0);
    for clan in 0..4 {
        Thefts::at(clan).set_left(c, 9);
    }
    load_game(c, 0);
    assert_eq!([0, 1, 2, 3].map(|clan| Thefts::at(clan).left(c)), left);
}

/// The veterans that wait after a load of a game saved with some, in mission `mission`.
fn veterans_after_a_load(tag: &str, mission: u8, profile: crate::rules::Profile) -> Vec<u8> {
    let mut d = game_disk(tag);
    d.b.rules = profile.into();
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    CAMPAIGN_MISSION.set(c, mission);
    c.wr_bytes(RANK_COPY, &VETERANS);
    save_game(c, 0);
    c.wr_bytes(RANK_COPY, &[7; RANK_BYTES as usize]);
    (0..4).for_each(|clan| Storage::at(clan).set_capacity(c, 100));
    load_game(c, 0);
    bytes_at(c, RANK_COPY, RANK_BYTES)
}

/// Two soldiers of clan 0, an empty entry, and an archer of clan 3 at the end.
const VETERANS: [u8; RANK_BYTES as usize] = {
    let mut v = [0; RANK_BYTES as usize];
    (v[1], v[3], v[4], v[38], v[39]) = (0x20, 0x20, 0xff, 3, 0x40);
    v
};

#[test]
fn c52_a_saved_skirmish_loses_the_veterans_of_a_campaign() {
    use crate::rules::Profile::{Fixed, Original};
    let mut none = VETERANS;
    (none[0], none[1], none[2], none[3], none[38], none[39]) = (0xff, 0, 0xff, 0, 0xff, 0);
    assert_eq!(veterans_after_a_load("c52-skirmish", crate::skirmish::MISSION, Fixed), none);
    assert_eq!(veterans_after_a_load("c52-campaign", 5, Fixed), VETERANS, "the campaign keeps its own");
    assert_eq!(veterans_after_a_load("c52-original", crate::skirmish::MISSION, Original), VETERANS);
}

/// The fill level of clan 2's store after a load of a game in which it has one with 70 goods (of 100),
/// played after another in which the clan had `before` stores.
fn level_after_a_load(tag: &str, before: u16, rules: crate::rules::Rules) -> u8 {
    let mut d = game_disk(tag);
    d.b.rules = rules;
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    // Clan 1 has the same goods and no store.
    for clan in [1, 2] {
        for (kind, amount) in [(FOOD, 60), (STONE, 30)] {
            stock_of(clan, kind).set_amount(c, amount);
            stock_of(clan, kind).set_theft_floor(c, 10);
        }
    }
    let stock = stock_bytes(c);
    save_game(c, 0);
    for clan in 0..4 {
        Storage::at(clan).set_capacity(c, 100);
    }
    Storage::at(2).set_count(c, before);
    load_game(c, 0);
    assert_eq!([0, 1, 2, 3].map(|clan| Storage::at(clan).count(c)), [0, 0, 1, 0]);
    assert_eq!([0, 1, 3].map(|clan| Storage::at(clan).fill(c)), [0; 3]);
    assert_eq!(stock_bytes(c), stock, "the stock is as it was");
    Storage::at(2).fill(c)
}

#[test]
fn a_loaded_skirmish_is_still_one() {
    use crate::skirmish::{MISSION, on_network_map, playing, pretend};
    let mut d = game_disk("skirmish-load");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    for (slot, mission, other) in [(0, MISSION, 5), (1, 5, MISSION)] {
        pretend(c, mission);
        save_game(c, slot);
        (0..4).for_each(|clan| Storage::at(clan).set_capacity(c, 100));
        pretend(c, other);
        load_game(c, slot);
        assert_eq!((playing(c), on_network_map(c)), (mission == MISSION, mission == MISSION), "mission {mission}");
    }
}

#[test]
fn c47_a_store_looks_as_full_as_it_is_after_a_load() {
    use crate::rules::{Profile, Rules};
    let original = [0, 1, 2].map(|before| level_after_a_load("level", before, Rules::default()));
    assert_eq!(original, [0, 4, 2], "by the number of stores of the game before");
    let fixed = [0, 1, 2].map(|before| level_after_a_load("level-c47", before, Rules::from(Profile::Fixed)));
    assert_eq!(fixed, [4; 3]);
}

#[test]
fn games_saved_by_older_versions_load() {
    let mut d = game_disk("old");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    play_on(c);
    let want = parts(c);
    for version in 0..=6 {
        let mut d = game_disk(&format!("old-{version}"));
        d.put("SAVE9.SAV", &file_of(version, "Old", &want));
        let mut ctx = d.b.ctx();
        let c = &mut ctx;
        fill(c, &[(RANK_COPY, RANK_BYTES)]);
        let ranks: Vec<u8> = (0..RANK_BYTES as u8).collect();
        c.wr_bytes(RANK_TABLE, &ranks);
        c.wr_bytes(RANK_COPY, &ranks);
        load_game(c, 9);
        assert!(all_closed(c));
        let got = parts(c);
        same(&got, &want, &missing(version));
        let part = |name| &got.iter().find(|p| p.0 == name).unwrap().1;
        if version < 2 {
            assert_eq!(*part("ranks copy"), ranks, "version {version}: left alone");
        }
        if version < 4 {
            assert_eq!(*part("ranks"), ranks, "version {version}: left alone");
            let states = bytes_at(c, ResearchState::BASE, 0x40);
            assert_eq!(*part("research copy"), states, "version {version}: as they are now");
        }
        if version < 5 {
            let live = part("players").clone();
            for (saved, live) in part("saved players").chunks(0x14).take(4).zip(live.chunks(0x14)) {
                assert_eq!((saved[6], &saved[0xc..]), (live[6], &live[0xc..]), "version {version}");
                assert_eq!(saved[..6], [0; 6]);
            }
        }
        if version < 6 {
            let clan = [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];
            assert_eq!(*part("clan records"), [clan; 4].concat(), "version {version}: as in a new game");
        }
    }
}

#[test]
fn the_slots_have_the_names_of_their_files() {
    let mut d = disk("slots");
    let named = |head: &str, name: &str| {
        let mut file = format!("{head}{name}").into_bytes();
        file.resize(0x60, 0);
        file
    };
    d.put("SAVE1.SAV", &named("SAV6", "Newest"));
    d.put("SAVE2.SAV", &named("SAV3", "First with a name"));
    d.put("SAVE3.SAV", &named("SAV2", "Nameless"));
    d.put("SAVE9.SAV", &named("\x01", "Oldest"));
    // Each letter of the mark counts.
    d.put("SAVE4.SAV", &named("XAV6", "None"));
    d.put("SAVE5.SAV", &named("SXV6", "None"));
    d.put("SAVE6.SAV", &named("SAX6", "None"));
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    read_slot_names(c);
    let names: Vec<String> = (0..10).map(|i| c.host_cstr(SLOT_NAMES + i * SLOT_NAME_STRIDE)).collect();
    let empty = "text 0x72";
    let want = [
        empty,
        "Newest",
        "First with a name",
        "Old save 4",
        "Old save 5",
        "Old save 6",
        "Old save 7",
        empty,
        empty,
        "Old save 10",
    ];
    assert_eq!(names, want);
    assert!(all_closed(c));
}

#[test]
fn the_next_mission_is_there_if_its_map_is() {
    let mut d = game_disk("next");
    std::fs::create_dir(d.dir.join("World")).unwrap();
    d.put("World/Monde05.dat", b"");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    CAMPAIGN_MISSION.set(c, 4);
    assert_eq!((next_mission_exists(c) & 0xff, CAMPAIGN_MISSION.get(c)), (1, 5));
    assert_eq!((next_mission_exists(c), CAMPAIGN_MISSION.get(c)), (0, 6), "counted all the same");
    assert!(all_closed(c));
}

// Map files.

/// Where things stand in [`map_file`].
const HOUSE: u16 = 0x0a0a;
const WALKER: u16 = 0x0505;

/// A map of 70 by 60 tiles: a unit in slot 9 (type 2) and a building 33 (type 8) of clan 1, an
/// objective, a zone, a site, a footprint and a wave timer.
pub fn map_file() -> Vec<u8> {
    let mut planes = vec![0; 0x5_0000];
    let (images, classes, aux) = (0x1_0000, 0x3_0000, 0x4_0000);
    // A rock that nothing walks on, and an image.
    planes[0x0303] = 1;
    planes[classes + 0x0303] = 1;
    planes[images + 0x0303 * 2] = 0x34;
    planes[images + 0x0303 * 2 + 1] = 0x12;
    // Class 0x36 becomes 0x42.
    for (tile, class, v) in [(0x0101, 0x36, 9), (0x0102, 0x35, 9), (0xffff, 0x36, 0)] {
        planes[classes + tile] = class;
        planes[aux + tile] = v;
    }
    let mut file = [b"MAP!".to_vec(), planes].concat();
    // Food, stone and metal of the four clans, the size, and where each clan looks.
    file.extend(words(&[101, 102, 103, 104, 201, 202, 203, 204, 301, 302, 303, 304]));
    file.extend(words(&[70, 60, 11, 12, 13, 14, 15, 16, 17, 18]));
    // Buildings.
    let mut b = BuildingRecord::from_bytes(&[0; 0x114]);
    (b.tile, b.owner, b.state, b.kind) = (HOUSE, 1, 4, 8);
    file.extend(words(&[1, 0x114, 33]));
    file.extend(b.to_bytes());
    // Units, with the hole of the old format. They and the objectives are made in a memory of their own.
    let (m, at) = (&mut rl_mem::Flat::new(), 0x49_a000);
    let u = crate::layout::units::Unit::in_table(at, 0);
    u.set_owner(m, 1);
    u.set_kind(m, 2);
    u.set_state(m, 7);
    u.set_tile(m, WALKER);
    u.set_next_tile(m, WALKER);
    u.set_goal(m, WALKER);
    u.set_on_map(m, 1);
    file.extend(words(&[1, 0x314, 9]));
    file.extend(bytes_at(m, u.address(), 0x8c));
    file.extend([0xee; 0x200]);
    file.extend(bytes_at(m, u.address() + 0x8c, 0x114 - 0x8c));
    // Footprints, the second table of zones, the sites, the zones.
    file.extend(words(&[1, 0x0708, 0x0009]));
    file.extend(words(&[0, 9]));
    file.extend(words(&[1, 0x2121, 5, 0]));
    file.extend(words(&[1, 10, 1, 2, 3, 4, 0]));
    // Objectives: three of a kind that stocks fulfil, then the 16 bytes and the pairs.
    let o = Objective::from_addr(at + 0x400);
    o.set_kind(m, 1);
    o.set_value(m, 77);
    file.extend(words(&[1, Objective::STRIDE as u16]));
    file.extend(bytes_at(m, o.addr, Objective::STRIDE));
    file.extend([0xee; 16]);
    file.extend((0..400).flat_map(|i: u16| [i as u8, 0, 0xee]));
    // Wave timers.
    file.extend(words(&[1, 7, 0x3131, 1, 10]));
    file.push(0);
    file
}

/// Prepares memory for [`map_file`]: what its building needs, all clans human, and things that
/// a map has to clear.
pub fn before_the_map(ctx: &mut Ctx) {
    let b = crate::units::test_world::build(ctx, 500, 0, 8, 0x1010);
    b.set_tile(ctx, 0x2020);
    BuildingFootprint::at(8).set_mask(ctx, MASK_8);
    for clan in 0..4 {
        player(clan).set_controller(ctx, 1);
        PARTNER.set(ctx, clan, 1);
    }
    unit(ctx, 30).set_state(ctx, 7);
    queue(ctx, 1, 0);
    crate::messages::push(ctx, 1, 1);
    fill(ctx, &[(RANK_COPY, RANK_BYTES), (RANK_TABLE, RANK_BYTES)]);
    UnitStats::at(2).set_radius(ctx, 3);
    // A list of buildings that can no longer be built.
    ctx.wr16(BUILDERS, 5);
    leave_traces(ctx);
}

/// The buildings that clan 1 can build: a count, and the types from +6.
const BUILDERS: u32 = GROUPS + 0x100 + 0xb00 + 7 * 0x68;

/// Checks everything that comes from [`map_file`].
fn check_the_map(ctx: &mut Ctx) {
    let c = ctx;
    check_cleared_by_a_map(c);
    assert_eq!((OPEN_FILE.get(c), all_closed(c)), (0, true));
    assert_eq!((MAP_WIDTH.get(c), MAP_HEIGHT.get(c)), (70, 60));
    assert_eq!([0x0101, 0x0102, 0xffff].map(|t| class(c, t)), [(0x42, 1), (0x35, 9), (0x42, 1)]);
    assert_eq!(c.rd16(TILE_IMAGES_PTR.get(c) + 0x0303 * 2), 0x1234);
    // Metal, food and stone.
    for clan in 0..4 {
        let v = clan as u16;
        assert_eq!([0, 1, 2].map(|kind| stock_of(clan, kind).amount(c)), [301 + v, 101 + v, 201 + v]);
    }
    // The view of the list owner only: clan 1.
    assert_eq!((VIEW_X.get(c), VIEW_Y.get(c)), (13, 14));
    let b = Building::at(33);
    assert_eq!((b.tile(c), b.owner(c), b.state(c), b.kind(c)), (HOUSE, 1, 4, 8));
    let u = unit(c, 9);
    assert_eq!((u.owner(c), u.kind(c), u.tile(c), u.range(c)), (1, 2, WALKER, 3));
    // They stand on the map, and what was there before is gone.
    let on = |c: &Ctx, t: u16| c.rd16(TILE_OCCUPANT_PTR.get(c) + t as u32 * 2);
    assert_eq!((on(c, WALKER), on(c, HOUSE)), (0x4000 | 9 << 3, 0x8000 | 33 << 5));
    assert_eq!((unit(c, 30).state(c), Building::at(500).state(c)), (0, 0));
    assert_eq!([8, 22 + 8].map(|i| BUILDING_COUNTS.get(c, i)), [0, 1]);
    // Off the map nothing can stand; the rock is a region apart from the ground around it.
    let flags = TILE_FLAGS_PTR.get(c);
    assert_eq!([0x0303, 0x0304, 70, 60 << 8].map(|t| c.rd8(flags + t) & 1), [1, 0, 1, 1]);
    assert_ne!(on(c, 0x0303), on(c, 0x0304));
    assert_eq!((on(c, 0x0304), REGION_IDENTITY.get(c, 1)), (1, 1));
    assert_eq!([0, 1].map(|i| Footprint::at(i).anchor(c)), [0x0708, 0]);
    let z = Zone::at(0);
    assert_eq!([z.x1(c), z.y1(c), z.x2(c), z.y2(c)], [1, 2, 3, 4]);
    let o = Objective::at(0);
    assert_eq!((o.kind(c), o.value(c), Objective::at(1).kind(c), OBJECTIVE_DONE.get(c, 0)), (1, 77, 0xff, 0));
    use crate::layout::ai::{SITE_COUNT, SITE_TILES, WORD_ROWS};
    use crate::layout::waves::{WAVE_TIMER_COUNT, WaveTimer};
    assert_eq!((SITE_COUNT.get(c), SITE_TILES.get(c, 0)), (1, 0x2121));
    assert_eq!(WORD_ROWS.get(c, 399), 399 & 0xff);
    assert_eq!((WAVE_TIMER_COUNT.get(c), WaveTimer::at(0).tile(c)), (1, 0x3131));
    // The computer clans and the trade start afresh.
    assert_eq!(queued(c, CLAN), []);
    assert_eq!([0, 3].map(|clan| (PARTNER.get(c, clan), OPEN.get(c, clan))), [(0xff, 1); 2]);
    assert_eq!(c.rd16(crate::layout::messages::MSG_WRITE.addr), 0);
    assert_eq!(record(c, units::ranking::save_clan_records), [[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]; 4].concat());
}

#[test]
fn a_mission_starts_from_its_map() {
    let mut d = game_disk("mission");
    std::fs::create_dir(d.dir.join("World")).unwrap();
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    let file = map_file();
    std::fs::write(d.dir.join("World/Monde05.dat"), file).unwrap();
    before_the_map(c);
    CAMPAIGN_MISSION.set(c, 5);
    LIST_OWNER.set(c, OTHER);
    // The attitudes at the end of the last mission, and the ranks.
    c.state_mut().players.saved[0].attitude[2] = 21;
    let ranks = bytes_at(c, RANK_TABLE, RANK_BYTES);
    ResearchState::at(1).set_level(c, 2, 9);
    BUILDING_TYPE_ENABLED.set(c, 22 + 9, 1);
    load_mission_map(c);
    check_the_map(c);
    assert_eq!(player(0).attitude(c, 2), 21);
    assert_eq!(bytes_at(c, RANK_COPY, RANK_BYTES), ranks);
    // The research is not touched: it was applied on its own screen.
    assert_eq!((ResearchState::at(1).level(c, 2), BUILDING_TYPE_ENABLED.get(c, 22 + 9)), (9, 1));
    assert_eq!(CAMPAIGN_MISSION.get(c), 5);
    assert_eq!((c.rd16(BUILDERS), c.rd16(BUILDERS + 6)), (1, 9));
    assert_eq!(d.b.notices.files_read, ["D:\\World\\Monde05.dat"]);
}

#[test]
fn a_map_that_is_not_there_leaves_an_empty_board() {
    let mut d = game_disk("no-map");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, OUT, "GONE.MAP");
    // What clan 1 can build, train and cast.
    let allow = |c: &mut Ctx| {
        BUILDING_TYPE_ENABLED.set(c, 22 + 9, 1);
        c.wr8(KIND_PAIR_FLAGS + 26 + 9, 1);
        misc::grid_b_set(c, 1, 2);
    };
    let allowed = |c: &mut Ctx| {
        [BUILDING_TYPE_ENABLED.get(c, 22 + 9), c.rd8(KIND_PAIR_FLAGS + 26 + 9), misc::grid_b_reg(c, 1, 2) as u8]
    };
    for (load, kept) in [(load_mission_map as fn(&mut Ctx), 1), (|c| load_map_file(c, OUT), 0)] {
        before_the_map(c);
        MAP_WIDTH.set(c, 33);
        allow(c);
        OTHER_UNITS_ALIVE.set(c, 0);
        HUMAN_UNITS_ALIVE.set(c, 0);
        let hidden = PLANE_PTRS.get(c, 0);
        c.wr8(hidden, 0);
        scribble(c, Zone::BASE, 16);
        let zone = bytes_at(c, Zone::BASE, 16);
        load(c);
        check_cleared_by_a_map(c);
        assert_eq!(allowed(c), [kept; 3], "the research of a mission is applied before");
        assert_eq!((unit(c, 30).state(c), Building::at(500).state(c)), (0, 0));
        assert_eq!((OTHER_UNITS_ALIVE.get(c), HUMAN_UNITS_ALIVE.get(c)), (0xffff, 0xffff));
        assert_eq!(c.rd8(PLANE_PTRS.get(c, 0)), 0x1f, "all hidden");
        // The rest is that of the game before.
        assert_eq!((MAP_WIDTH.get(c), PARTNER.get(c, 0)), (33, 1));
        assert_eq!((bytes_at(c, Zone::BASE, 16), queued(c, CLAN).len()), (zone, 1));
        ai::tasks::init_pool(c);
    }
}

/// The extension of maps under the game's directory, and the directory of both kinds.
pub const NET_EXTENSION: u32 = 0x494b3e;
pub const MAPS_DIR: u32 = 0x494b43;

#[test]
fn a_single_map_brings_its_own_research() {
    let mut d = game_disk("single");
    std::fs::create_dir_all(d.dir.join("HD/Maps")).unwrap();
    std::fs::create_dir_all(d.dir.join("Maps")).unwrap();
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, NET_EXTENSION, ".net");
    put_str(c, MAPS_DIR, "\\Maps\\");
    put_str(c, GAME_DIR, "C:\\RISING\\HD");
    let file = map_file();
    // A network map comes from the game's directory, whatever the case, any other from the CD.
    std::fs::write(d.dir.join("HD/Maps/duel.NET"), &file).unwrap();
    std::fs::write(d.dir.join("Maps/alone.dat"), &file).unwrap();
    std::fs::write(d.dir.join("Maps/duel.NET"), b"").unwrap();
    std::fs::write(d.dir.join("HD/Maps/alone.dat"), b"").unwrap();
    for area in 0..4 {
        for i in 0..30 {
            item(area, i).set_effect(c, 0xff);
        }
    }
    // An item of mission 1 that gives building type 6, and one of mission 60 that gives type 7.
    for (i, (mission, kind)) in (0..).zip([(1, 6), (60, 7)]) {
        let it: ResearchItem = item(2, i);
        it.set_effect(c, 0);
        it.set_mission(c, mission);
        it.set_params(c, 0, 3);
        it.set_params(c, 1, kind);
    }
    LIST_OWNER.set(c, OTHER);
    for (name, network, given) in
        [("alone.dat", false, vec![]), ("alone.dat", false, vec![6]), ("duel.NET", true, vec![6, 7])]
    {
        // Research that is not there ends the list.
        item(2, 0).set_effect(c, if given.is_empty() { 0xff } else { 0 });
        put_str(c, OUT + 0x800, name);
        before_the_map(c);
        SELECTION_BYTE.set(c, network as u8);
        // Left from another game.
        BUILDING_TYPE_ENABLED.set(c, 22 + 9, 1);
        c.wr8(KIND_PAIR_FLAGS + 26 + 9, 1);
        misc::grid_b_set(c, 1, 2);
        ResearchState::at(4 + 1).set_level(c, 3, 9);
        load_map_file(c, OUT + 0x800);
        check_the_map(c);
        assert_eq!(CAMPAIGN_MISSION.get(c), 0x32, "{name}");
        let types: Vec<u32> = (0..22).filter(|k| BUILDING_TYPE_ENABLED.get(c, 22 + k) != 0).collect();
        // All of the research in a network game, else that of the first 50 missions.
        assert_eq!(types, given, "{name}");
        assert_eq!(c.rd16(BUILDERS) as usize, types.len());
        assert_eq!(ResearchState::at(1).level(c, 2) as usize, types.len());
        assert_eq!(ResearchState::at(1).level(c, 3), 0);
        assert_eq!((c.rd8(KIND_PAIR_FLAGS + 26 + 9), misc::grid_b_reg(c, 1, 2) & 0xff), (0, 0));
        assert!((0..20).all(|i| c.rd8(RANK_TABLE + i * 2) == 0xff), "no ranks");
    }
}

// Graphics, texts and pictures.

/// A block file: a count, then the blocks, each two words, its size and its bytes.
fn block_file(blocks: &[(u16, u16, &[u8])]) -> Vec<u8> {
    let mut file = words(&[blocks.len() as u16]);
    for (w, h, data) in blocks {
        file.extend(words(&[*w, *h]));
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(*data);
    }
    file
}

/// The blocks of a table made from block files.
fn blocks(ctx: &Ctx, head: u32) -> Vec<(u16, u16, Vec<u8>)> {
    let table = ctx.rd32(head + 4);
    (0..ctx.rd16(head) as u32)
        .map(|i| {
            let rec = ctx.rd32(table + i * 4);
            (ctx.rd16(rec), ctx.rd16(rec + 2), bytes_at(ctx, ctx.rd32(rec + 8), ctx.rd32(rec + 4)))
        })
        .collect()
}

#[test]
fn a_block_file_becomes_a_table_of_blocks() {
    let mut d = disk("blocks");
    d.put("ONE.CMP", &block_file(&[(1, 2, b"abc"), (3, 4, b"d")]));
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, OUT, "ONE.CMP");
    let head = load_block_file(c, OUT);
    assert_eq!(blocks(c, head), [(1, 2, b"abc".to_vec()), (3, 4, b"d".to_vec())]);
    let table = c.rd32(head + 4);
    assert!(c.host().heap.size(table) >= Some(8), "a pointer for each");
    assert!(all_closed(c));
    put_str(c, OUT, "TWO.CMP");
    assert_eq!(load_block_file(c, OUT), 0);
}

#[test]
fn the_graphics_come_from_six_files_in_one_table() {
    let mut d = disk("graphics");
    std::fs::create_dir(d.dir.join("G")).unwrap();
    let mut want = vec![];
    for i in 0..6u16 {
        // As many blocks as the number of the file: the first has none.
        let data = [i as u8; 3];
        let own = vec![(i, 9, &data[..]); i as usize];
        d.put(&format!("G/{i}.CMP"), &block_file(&own));
        want.extend(own.iter().map(|b| (b.0, b.1, b.2.to_vec())));
    }
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    for i in 0..6 {
        c.wr32(BLOCK_FILE_NAMES + i * 4, OUT + i * 0x10);
        put_str(c, OUT + i * 0x10, &format!("\\G\\{i}.CMP"));
    }
    let head = load_block_files(c);
    assert_eq!(blocks(c, head), want);
    assert!(all_closed(c));
    drop(ctx);
    std::fs::remove_file(d.dir.join("G/5.CMP")).unwrap();
    assert_eq!(load_block_files(&mut d.b.ctx()), 0);
}

/// The kind of text, and whether it is written with two bytes a letter.
fn script(ctx: &Ctx) -> (u32, u32) {
    (ctx.rd32(0x4e1d94), ctx.rd32(0x4e1d98))
}

/// The names of the two fonts with two bytes a letter, and the pattern of their path.
const FONTS: [(u8, u32, &str); 2] = [(6, 0x49488c, "SIX.FNT"), (9, 0x4948ab, "NINE.FNT")];
const FONT_PATH: u32 = 0x494899;

#[test]
fn two_kinds_of_text_have_a_font_of_their_own() {
    let mut d = disk("fonts");
    std::fs::create_dir(d.dir.join("Graphics")).unwrap();
    for (_, _, name) in FONTS {
        d.put(&format!("Graphics/{name}"), name.as_bytes());
    }
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, FONT_PATH, "%s\\Graphics\\%s");
    for (kind, at, name) in FONTS {
        put_str(c, at, name);
        load_text_script(c, kind);
        assert_eq!(script(c), (kind as u32, 1));
        let font = OBJECTIVE_GFX.get(c);
        assert_eq!(bytes_at(c, font, name.len() as u32), name.as_bytes());
        assert!(all_closed(c));
    }
    OBJECTIVE_GFX.set(c, 0);
    load_text_script(c, 2);
    assert_eq!((script(c), OBJECTIVE_GFX.get(c)), ((2, 0), 0));
}

/// How many lines the text table has room for, the file, and the name of section 2 in it.
const LINES: u32 = 0x4973ec;
const TEXT_FILE: u32 = 0x494df8;
const SECTION_2: u32 = 0x494dcd;

#[test]
fn the_texts_of_a_language_fill_the_table() {
    let mut d = disk("texts");
    d.put("TEXT", b"[ONE]\nno\n[TWO]\nfirst\n/ a note\nsecond\n[SIX]\nno\n");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, SECTION_2, "TWO");
    let lines = |c: &mut Ctx, file: &str| {
        c.wr16(LINES, 4);
        put_str(c, TEXT_FILE, file);
        load_text_tables(c, 2);
        let table = DWORD_TABLE_PTR.get(c);
        assert!(c.host().heap.size(table) >= Some(16));
        assert_eq!((script(c), all_closed(c)), ((2, 0), true));
        [0, 1, 2, 3].map(|i| {
            let line = c.rd32(table + i * 4);
            assert_eq!(c.host().heap.size(line), Some(0x100));
            c.host_cstr(line)
        })
    };
    assert_eq!(lines(c, "TEXT"), ["first", "second", "", ""]);
    assert_eq!(c.rd16(LINES), 2, "the lines there are");
    assert_eq!(lines(c, "GONE"), [""; 4]);
}

#[test]
fn a_palette_goes_from_six_bits_to_eight() {
    let mut d = disk("palette");
    let colours = [63, 63, 63, 1, 2, 3, 0x40, 0x7f, 0];
    d.put("GOOD", &[&b"Pie....\x03\0"[..], &colours, &[9; 3]].concat());
    for (i, tag) in ["Qie", "PIe", "Pif"].into_iter().enumerate() {
        d.put(&format!("BAD{i}"), &[tag.as_bytes(), b"....\x03\0", &colours].concat());
    }
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, NAMES, "GOOD");
    load_palette(c, NAMES, OUT);
    // Colour 0 is black whatever the file says; what does not fit in a byte is lost.
    assert_eq!(bytes_at(c, OUT, 10), [0, 0, 0, 4, 8, 12, 0, 0xfc, 0, 0]);
    assert!(all_closed(c));
    c.wr_bytes(OUT, &[7; 9]);
    for bad in ["GONE", "BAD0", "BAD1", "BAD2"] {
        put_str(c, NAMES, bad);
        load_palette(c, NAMES, OUT);
        assert_eq!(bytes_at(c, OUT, 9), [7; 9], "{bad}");
        // The original forgets to close it.
        assert_eq!(all_closed(c), bad == "GONE");
    }
}

/// A packed picture: the size, a word, 0x300 bytes of colours and the packed rows.
fn picture(tag: &[u8], (w, h): (u16, u16), packed: &[u8]) -> Vec<u8> {
    [tag, &words(&[w, h, 0xeeee]), &[0xee; 0x300], packed].concat()
}

/// Loads the picture into a cleared surface of rows of `stride` bytes; its first 24 bytes.
fn surface(ctx: &mut Ctx, name: &str, stride: u32) -> Vec<u8> {
    put_str(ctx, NAMES, name);
    SCREEN_STRIDE.set(ctx, stride);
    ctx.wr_bytes(OUT, &[0; 24]);
    load_picture(ctx, NAMES, OUT);
    bytes_at(ctx, OUT, 24)
}

#[test]
fn a_picture_is_unpacked_row_by_row() {
    let mut d = disk("picture");
    // Four literals; three times 5 and one literal; twice 6 and twice 7. Nothing is read past the end.
    let packed = [3, 1, 2, 3, 4, 0xfe, 5, 0, 9, 0xff, 6, 0xff, 7, 0, 8];
    d.put("GOOD.PIE", &picture(b"Pie", (4, 3), &packed));
    // A run longer than the row: what is over is dropped, but counts.
    d.put("LONG.PIE", &picture(b"Pie", (4, 3), &[0xfb, 5, 5, 1, 2, 3, 4, 5, 6]));
    for (i, tag) in [b"Qie", b"PIe", b"Pif"].into_iter().enumerate() {
        d.put(&format!("BAD{i}.PIE"), &picture(tag, (4, 3), &packed));
    }
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    let rows = [1, 2, 3, 4, 5, 5, 5, 9, 6, 6, 7, 7];
    assert_eq!(surface(c, "GOOD.PIE", 4), [&rows[..], &[0; 12]].concat());
    assert!(all_closed(c));
    assert_eq!(surface(c, "LONG.PIE", 4), [&[5, 5, 5, 5, 1, 2, 3, 4][..], &[0; 16]].concat());
    // Narrower than the surface: the next row starts a whole line further.
    let wide = surface(c, "GOOD.PIE", 8);
    assert_eq!([&wide[..4], &wide[8..12], &wide[16..20]].concat(), rows);
    assert_eq!(surface(c, "GONE.PIE", 4), [0; 24]);
    assert!(all_closed(c));
    for bad in 0..3 {
        assert_eq!(surface(c, &format!("BAD{bad}.PIE"), 4), [0; 24]);
        assert!(!all_closed(c), "left open");
    }
}

/// The extension of the other kind of picture, and the marks of its header and its two parts.
const BITMAP: u32 = 0x494e32;
const BITMAP_MARKS: [(u32, &str); 3] = [(0x4948c4, "HEAD"), (0x4948c9, "PALS"), (0x4948ce, "BODY")];

/// Three literals and four spaces (packed as four bytes from an empty part of the window).
const PACKED: &[u8] = &[7, b'a', b'b', b'c', 0xe0, 0xf1];
const UNPACKED: &[u8] = b"abc    ";

#[test]
fn a_picture_of_the_other_kind_fills_the_screen() {
    let mut d = disk("bitmap");
    let of = |w: u16, h: u16| {
        let mut file = [b"HEAD".to_vec(), words(&[w, h]), b"PALS".to_vec(), vec![0xee; 0x300]].concat();
        file.extend(b"BODY");
        file.extend((PACKED.len() as u32).to_le_bytes());
        file.extend(PACKED);
        file
    };
    d.put("FULL.SCR", &of(800, 600));
    d.put("SMALL.SCR", &of(800, 599));
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, BITMAP, ".scr");
    for (at, s) in BITMAP_MARKS {
        put_str(c, at, s);
    }
    assert_eq!(surface(c, "SMALL.SCR", 4), [0; 24]);
    assert_eq!(surface(c, "FULL.SCR", 4)[..UNPACKED.len()], *UNPACKED);
    assert!(all_closed(c));
}

#[test]
fn the_values_of_the_tiles_are_read_whole() {
    let mut d = disk("tiles");
    let all: Vec<u8> = (0..0x2c0u32).map(|i| (i % 251) as u8).collect();
    d.put("FLAGS", &all);
    d.put("COLOURS", &all);
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    TILE_IMAGE_FLAGS_PTR.set(c, OUT);
    put_str(c, 0x509394, "FLAGS");
    put_str(c, 0x494daa, "\\COLOURS");
    load_tile_image_flags(c);
    load_terrain_image_values(c);
    for at in [OUT, TERRAIN_IMAGE_VALUE.addr] {
        assert_eq!(bytes_at(c, at, 0x2be), all[..0x2be]);
        assert_eq!(c.rd16(at + 0x2be), 0, "and no more");
    }
    assert!(all_closed(c));
    drop(ctx);
    assert_eq!(d.b.notices.files_read, ["FLAGS", "C:\\RISING\\COLOURS"]);
}

// The text of a mission.

/// The name of a mission's text; its digits, at +0xc, are set by the loader.
pub const PAGE_NAME: u32 = 0x498430;
const NO_LINE: u32 = 0x494f06;

/// The lines of the list, padding and all.
fn page(ctx: &Ctx) -> Vec<String> {
    (0..SCROLL_LIST_END.get(ctx) as u32).map(|i| ctx.host_cstr(ctx.rd32(0x511828 + i * 4))).collect()
}

#[test]
fn the_page_of_a_mission_is_split_into_lines() {
    let mut d = disk("page");
    std::fs::create_dir_all(d.dir.join("Texte")).unwrap();
    std::fs::create_dir_all(d.dir.join("HD/Texte")).unwrap();
    d.put("Texte/monde12.txt", b"one\r\n\r\nthree\r\nlast\0no\r\n");
    d.put("HD/Texte/monde12.txt", b"not this one\r\n");
    d.put("HD/Texte/monde07.txt", b"from the game's directory\r\nbare\nend\r\n");
    let lines: String = (0..18).map(|i| format!("{i}\r\n")).collect();
    d.put("Texte/monde18.txt", lines.as_bytes());
    d.put("Texte/monde19.txt", format!("{lines}more\r\n").as_bytes());
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, GAME_DIR, "C:\\RISING\\HD");
    put_str(c, PAGE_NAME, "\\Texte\\monde00.txt");
    let load = |c: &mut Ctx, n| {
        SCROLL_LIST_POS.set(c, 5);
        SCROLL_LIST_MOVED.set(c, 0);
        load_scroll_text(c, n);
        assert_eq!((SCROLL_LIST_POS.get(c), SCROLL_LIST_MOVED.get(c)), (0, 1));
        page(c)
    };
    let got = load(c, 7);
    assert_eq!((got.len(), &got[..3]), (18, &["from the game's directory", "bare", "end"].map(String::from)[..]));
    assert!(all_closed(c));
    // Full pages of 18 lines. The last line has no end, so its place is where the padding starts.
    let got = load(c, 12);
    assert_eq!((got.len(), &got[..5]), (18, &["one", "", "three", "last", ""].map(String::from)[..]));
    assert_eq!(c.rd32(0x511828 + 18 * 4), NO_LINE);
    // One on the CD is opened twice, and closed once.
    assert!(!all_closed(c));
    assert_eq!((load(c, 18).len(), load(c, 19).len()), (18, 36));
    // Without a file the list stays, but it goes back to the top.
    SCROLL_LIST_POS.set(c, 5);
    SCROLL_LIST_MOVED.set(c, 0);
    load_scroll_text(c, 44);
    assert_eq!((SCROLL_LIST_POS.get(c), SCROLL_LIST_MOVED.get(c), SCROLL_LIST_END.get(c)), (0, 0, 36));
    assert_eq!(page(c)[0], "", "though its text is cleared");
}

/// There is no file with a text for a skirmish: with our texts it has one, which says what is to be done.
#[test]
fn the_page_of_a_skirmish_says_what_to_do() {
    use crate::skirmish::{MISSION, Setup, furnish, pretend};
    let mut d = game_disk("page-skirmish");
    d.b.own_texts = true;
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    let lines = |c: &mut Ctx, mission: u8| {
        SCROLL_LIST_END.set(c, 0);
        load_scroll_text(c, mission);
        page(c).into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>()
    };
    assert_eq!(lines(c, MISSION), Vec::<String>::new(), "no skirmish is played");
    let set = |c: &mut Ctx, words: &str| {
        player(1).set_controller(c, 2);
        c.state_mut().skirmish = Setup::parse(words);
        furnish(c, PAGE_NAME);
        pretend(c, MISSION);
    };
    set(c, "CRANE 1 tech");
    let all_known = lines(c, MISSION);
    assert!(all_known.iter().any(|l| l.starts_with("Destrua")), "{all_known:?}");
    assert_eq!(SCROLL_LIST_END.get(c), 18, "a whole page");
    set(c, "CRANE 1");
    let research = lines(c, MISSION);
    assert_eq!(research[..all_known.len()], all_known);
    assert_eq!(research.last().unwrap(), "Escolha ao lado a \u{e1}rea de pesquisa.");
}

#[test]
fn the_script_of_the_computer_clans_has_a_fixed_name() {
    let mut d = disk("script");
    d.put("AI.DAT", b"not a script");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, 0x494f63, "rb");
    put_str(c, 0x494f28, "AI.DAT");
    assert_eq!(load_ai_script_default(c), 0x1a1a_0004);
    drop(ctx);
    assert_eq!(d.b.notices.files_read, ["AI.DAT"]);
}

/// The host shows no file dialog, which is as if the player cancelled it.
#[test]
fn a_cancelled_dialog_loads_no_map() {
    let mut d = game_disk("dialog");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    unit(c, 30).set_state(c, 7);
    crate::layout::sound::MAIN_WINDOW.set(c, 0x1234);
    c.wr32(OPEN_INSTANCE, 0x5678);
    for (at, s) in [(OPEN_NAME_INIT, ""), (OPEN_NAME_BUF, "old"), (OPEN_DIR_BUF, "old")] {
        put_str(c, at, s);
    }
    fill(c, &[(OPEN_DIALOG, 0x4c)]);
    assert_eq!(open_map_dialog(c) & 0xff, 0);
    assert_eq!(unit(c, 30).state(c), 7, "the game goes on");
    // What the dialog was asked for: its size, owner, instance, and where the name goes.
    let field = |o| c.rd32(OPEN_DIALOG + o);
    assert_eq!([0, 4, 8, 0xc].map(field), [0x4c, 0x1234, 0x5678, OPEN_TITLE]);
    assert_eq!([0x10, 0x14, 0x38, 0x40].map(field), [0; 4]);
    assert_eq!([0x1c, 0x20, 0x24, 0x28].map(field), [OPEN_NAME_BUF, 0x100, OPEN_DIR_BUF, 0x100]);
    assert_eq!([0x18, 0x2c, 0x30, 0x34, 0x3c].map(field), [1, OPEN_INIT_DIR, OPEN_FILTER, 0x1804, OPEN_DEF_EXT]);
    assert_eq!((c.host_cstr(OPEN_NAME_BUF), c.host_cstr(OPEN_DIR_BUF)), ("".into(), "".into()));
}
