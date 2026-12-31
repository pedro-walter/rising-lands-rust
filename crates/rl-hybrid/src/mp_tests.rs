//! The multiplayer trace and the script's waits.

use super::*;
use crate::core::{HEAP_BASE, wr_bytes, wr32};
use crate::env_tests::{child_dir, in_child, temp_dir};
use crate::lockstep::{Config, Lockstep};
use crate::testing::com_core;
use rl_game::port::Mem;
use rl_host::dplay::{Network, Objects, SessionInfo};
use std::cell::RefCell;
use std::rc::Rc;

/// A heap block `(start, end)` `n` blocks of 0x1000 into the heap.
fn block(n: u32, len: u32) -> (u32, u32) {
    (HEAP_BASE + n * 0x1000, HEAP_BASE + n * 0x1000 + len)
}

#[test]
fn local_heap_ranges_follow_the_pointers_in_the_image() {
    let mut c = com_core();
    let tile = block(1, 0x20);
    let table = block(2, 10);
    let record = block(3, 0x10);
    let pixels = block(4, 0x40);
    let flags = block(5, 0x100);
    let clan4 = block(6, 0x10);
    let first = block(7, 8);
    let last = block(8, 8);
    let beyond = block(9, 8);
    let other = block(11, 0x10);
    // Three records of 0x114 bytes would need 0x330; the last lacks its last byte.
    let units = block(10, 0x32f);
    let blocks = [tile, table, record, pixels, flags, clan4, first, last, beyond, units, other];
    // A pointer into the middle of a block means the whole block.
    wr32(&mut c, 0x49a050, tile.0 + 8);
    wr32(&mut c, 0x508f6c, table.0);
    wr32(&mut c, table.0, record.0);
    // The table's second entry: another record, whose pointer is null.
    wr32(&mut c, table.0 + 4, other.0);
    wr32(&mut c, record.0 + 8, pixels.0);
    // Present flags: one in the block, one whose 0xc offset is past its end.
    wr32(&mut c, 0x4e2458, flags.0);
    wr32(&mut c, 0x4e245c, flags.1 - 0xc);
    wr32(&mut c, 0x4e2468, clan4.0);
    wr32(&mut c, 0x52211c, first.0);
    wr32(&mut c, 0x52211c + 39 * 4, last.0);
    wr32(&mut c, 0x52211c + 40 * 4, beyond.0);
    wr32(&mut c, 0x4e19a0, units.0);
    let mut got = local_heap_ranges(&c, &blocks);
    got.sort_unstable();
    let want = [
        tile,
        table,
        record,
        pixels,
        (flags.0 + 0xc, flags.0 + 0x10),
        clan4,
        first,
        last,
        (units.0 + 0xf9, units.0 + 0xfa),
        (units.0 + 0x104, units.0 + 0x108),
        (units.0 + 0x20d, units.0 + 0x20e),
        (units.0 + 0x218, units.0 + 0x21c),
        (units.0 + 0x321, units.0 + 0x322),
        other,
    ];
    assert_eq!(got, want);
    // Null pointers name nothing, and one past a block's end is not in it.
    let mut c = com_core();
    wr32(&mut c, 0x49a050, tile.1);
    assert_eq!(local_heap_ranges(&c, &blocks), []);
}

#[test]
fn image_ranges_repeat_by_stride() {
    let ranges = local_image_ranges();
    // The buildings' sound channels: 1000 records 0x114 apart, 4 bytes each.
    for i in [0, 1, 999] {
        assert!(ranges.contains(&(0x49a1c8 + i * 0x114, 0x49a1c8 + i * 0x114 + 4)), "{i}");
    }
    assert!(!ranges.contains(&(0x49a1c8 + 1000 * 0x114, 0x49a1c8 + 1000 * 0x114 + 4)));
    assert!(ranges.contains(&(0x496394, 0x496398)));
}

#[test]
fn local_ranges_are_merged_and_include_the_com_objects() {
    let mut c = com_core();
    let tile = block(1, 0x20);
    wr32(&mut c, 0x49a050, tile.0);
    for o in [block(2, 0).0, block(2, 0).0 + 16, block(3, 0).0] {
        c.com.table.release(o);
    }
    // Hashed ranges below the heap are no heap blocks.
    let got = local_ranges(&c, &[block(3, 16), (0x400000, 0x600000), tile]);
    assert!(got.windows(2).all(|w| w[0].1 < w[1].0), "sorted, merged");
    assert!(got.contains(&tile));
    assert!(got.contains(&(block(2, 0).0, block(2, 0).0 + 32)), "two objects side by side");
    assert!(got.contains(&(block(3, 0).0, block(3, 0).0 + 16)));
    assert!(got.contains(&(0x496394, 0x496398)));
}

/// P6-69: what one peer alone writes, by who it plays, hears and sees, is no drift.
#[test]
fn what_a_player_is_told_is_local() {
    use rl_game::layout::{units, video};
    use rl_game::rules::Profile;
    let mut c = com_core();
    let is_local = |c: &Core, a: u32| local_ranges(c, &[]).iter().any(|r| r.0 <= a && a < r.1);
    for a in [
        units::OTHER_UNITS_ALIVE.addr,
        units::HUMAN_UNITS_ALIVE.addr + 1,
        video::FOCUS_TICK.addr + 3,
        video::SHAKE_AMOUNT.addr,
        0x496ac8,
        0x4dfb9b,
        0x4e2f28,
    ] {
        assert!(is_local(&c, a), "{a:#x}");
    }
    // The pictures of the tiles depend on the next entry of the shake table, but not with fix C51.
    assert!(!is_local(&c, video::SHAKE_INDEX.addr));
    // Nor does a barter on where its player points, with fix C53 (P6-71); the barter itself is shared.
    use rl_game::layout::trade;
    let own = [trade::SIDE.addr + 3, trade::FIRST_SHOWN_OWN.addr, trade::PICK_INDEX_B.addr, trade::ARROW_OWN_UP];
    let barter = [trade::PARTNER.addr, trade::PANEL_STATE.addr, trade::FLAG_4E2E7C.addr, trade::WORD_4E2940.addr];
    assert!(own.iter().chain(&barter).all(|&a| !is_local(&c, a)));
    c.rules = Profile::Fixed.into();
    assert!(is_local(&c, video::SHAKE_INDEX.addr));
    assert!(own.iter().all(|&a| is_local(&c, a)));
    assert!(barter.iter().all(|&a| !is_local(&c, a)));
}

/// P6-88: how a player looks at the game is his own: the size of the picture (F11), its frame, the menu over it.
#[test]
fn how_a_player_looks_at_the_game_is_local() {
    use rl_game::layout::{buildings, map, misc, sprites, units, video};
    let c = com_core();
    let is_local = |a: u32| local_ranges(&c, &[]).iter().any(|r| r.0 <= a && a < r.1);
    let words =
        [map::VIEW_X, map::VIEW_Y, map::VIEW_W, map::VIEW_H, map::MINIMAP_X, map::MINIMAP_REL_Y, misc::LEAD_SLOT];
    let bytes = [
        misc::DRAW_EVERY,
        misc::GAUGE_BY_MINIMAP,
        misc::VIEW_OFFSET_SAVED,
        misc::VIEW_REFILL,
        misc::WIDE_MENUS,
        misc::GATHER_KIND,
        misc::INFO_PANEL_ON,
        units::SHOW_ALL_ROWS,
        video::VIEW_OFFSET_BYTE,
        rl_game::layout::SCREEN_ID,
    ];
    let dwords = [video::DD_OBJECT, video::PRIMARY_SURFACE, sprites::SCREEN_STRIDE, sprites::SCREEN_BUFFER];
    let own = words.iter().map(|g| g.addr).chain(bytes.iter().map(|g| g.addr)).chain(dwords.iter().map(|g| g.addr));
    for a in own.chain([misc::PANEL_COUNTERS.addr + 7]) {
        assert!(is_local(a), "{a:#x}");
    }
    for a in [map::MAP_WIDTH.addr, rl_game::layout::TICK_COUNTER.addr, misc::ANIM_TICK.addr, misc::SELECTION_BYTE.addr]
    {
        assert!(!is_local(a), "{a:#x} is the game's");
    }
    // Where the row of what a building offers begins, but not what it offers.
    for list in [buildings::ClanList::of(0, 0), buildings::ClanList::of(3, 21)] {
        let at = list.address();
        assert!(is_local(at + 4) && is_local(at + 5) && !is_local(at + 3) && !is_local(at + 6), "{at:#x}");
    }
}

/// P6-88: the pictures that the menu of one player loads, and where the rows of units begin.
#[test]
fn blocks_of_blocks_are_followed() {
    let mut c = com_core();
    let (head, table, record, pixels) = (block(1, 8), block(2, 8), block(3, 0x10), block(4, 0x40));
    let (clans, row) = (block(5, 8), block(6, 0x68 * 2));
    let palette = block(7, 0x300);
    wr32(&mut c, 0x508f68, head.0);
    wr32(&mut c, head.0 + 4, table.0);
    wr32(&mut c, table.0 + 4, record.0);
    wr32(&mut c, record.0 + 8, pixels.0);
    wr32(&mut c, 0x4e19b8, clans.0);
    wr32(&mut c, clans.0 + 4, row.0);
    wr32(&mut c, 0x4e24b0, palette.0);
    let mut got = local_heap_ranges(&c, &[head, table, record, pixels, clans, row, palette]);
    got.sort_unstable();
    let first_shown = [(row.0 + 4, row.0 + 6), (row.0 + 0x6c, row.0 + 0x6e)];
    assert_eq!(got, [head, table, record, pixels, first_shown[0], first_shown[1], palette]);
}

const IMAGE: (u32, u32) = (0x496000, 0x4a0000);

fn traced_core() -> Core {
    let mut c = com_core();
    c.lockstep = Some(Box::new(Lockstep::new(&Config { heap: true, ..Default::default() }, vec![IMAGE]).unwrap()));
    c
}

#[test]
fn the_shared_hash_ignores_what_is_local() {
    let mut c = traced_core();
    let (state, shared) = (state_hash(&c), shared_hash(&c));
    // The sound volumes are each peer's own.
    wr_bytes(&mut c, 0x498f14, &[9]);
    assert_ne!(state_hash(&c), state);
    assert_eq!(shared_hash(&c), shared);
    // The game seed is shared.
    wr_bytes(&mut c, 0x497164, &[9]);
    assert_ne!(shared_hash(&c), shared);
    assert_eq!(hash_ranges(&c, &shared_ranges(&c, &hashed_ranges(&c))), shared_hash(&c));
}

/// Runs in a child: a trace with dumps at step 2 and kept dumps of steps 3 and 4.
#[test]
#[ignore = "run by the_trace_writes_a_line_per_game_step_and_the_dumps_asked"]
fn child_trace() {
    let dir = child_dir();
    let mut c = traced_core();
    c.mp_trace = Trace::from_env().unwrap().map(Box::new);
    let frame = |c: &mut Core, counter: u32| {
        wr32(c, STEP_COUNTER, counter);
        end_frame(c);
    };
    // The first frame only notes the counter; a frame without a step writes nothing.
    frame(&mut c, 100);
    frame(&mut c, 100);
    frame(&mut c, 101);
    let line = std::fs::read_to_string(dir.join("t/trace.txt")).unwrap();
    let want = format!("1 3 65 {:016x} {:016x} {:016x}\n", state_hash(&c), shared_hash(&c), screen_hash(&c));
    assert_eq!(line, want);
    frame(&mut c, 101);
    assert_eq!(c.mp_trace.as_ref().unwrap().step, 1);
    // Step 2 is dumped at once; there is no screen yet.
    frame(&mut c, 102);
    let t = |f: &str| dir.join("t").join(f);
    assert_eq!(std::fs::read(t("state-2.bin")).unwrap(), state_dump(&c));
    let local = std::fs::read_to_string(t("local-2.txt")).unwrap();
    assert!(local.lines().any(|l| l == "00496394 00496398"), "{local}");
    assert!(!t("screen-2.ppm").exists());
    // Steps 3 and 4 are kept and written 30 steps after the last.
    frame(&mut c, 103);
    let kept3 = state_dump(&c);
    frame(&mut c, 104);
    for n in 105..134 {
        frame(&mut c, n);
    }
    assert!(!t("state-3.bin").exists() && !t("state-4.bin").exists(), "not before step 34");
    frame(&mut c, 134);
    assert_eq!(std::fs::read(t("state-3.bin")).unwrap(), kept3);
    assert!(t("state-4.bin").exists() && t("local-3.txt").exists() && t("local-4.txt").exists());
    assert_eq!(std::fs::read_to_string(t("trace.txt")).unwrap().lines().count(), 34);
}

#[test]
#[ignore = "run by the_trace_writes_a_line_per_game_step_and_the_dumps_asked"]
fn child_screen_dump() {
    use rl_host::ddraw::{Obj, Surface};
    let mut c = traced_core();
    c.mp_trace = Trace::from_env().unwrap().map(Box::new);
    let mem = block(1, 0).0;
    c.com.ddraw.objs.insert(1, Obj::Surface(Surface { w: 2, h: 1, mem, palette: None, back: None, key: None }));
    c.com.ddraw.primary = Some(1);
    for counter in [1, 2] {
        wr32(&mut c, STEP_COUNTER, counter);
        end_frame(&mut c);
    }
    let ppm = std::fs::read(child_dir().join("t/screen-1.ppm")).unwrap();
    assert_eq!(ppm, screen_ppm(&c).unwrap());
}

#[test]
#[ignore = "run by the_trace_writes_a_line_per_game_step_and_the_dumps_asked"]
fn child_bad_trace() {
    let e = Trace::from_env().err().unwrap();
    assert!(e.contains("bad step `x`") || e.starts_with("RL_MP_TRACE") || e.contains("trace.txt"), "{e}");
}

#[test]
#[ignore = "run by the_trace_writes_a_line_per_game_step_and_the_dumps_asked"]
fn child_no_trace() {
    assert!(Trace::from_env().unwrap().is_none());
}

#[test]
fn the_trace_writes_a_line_per_game_step_and_the_dumps_asked() {
    let dir = temp_dir("trace");
    let d = dir.to_str().unwrap();
    let t = dir.join("t");
    let t = t.to_str().unwrap();
    in_child(
        "mp::file_tests::child_trace",
        &[("UT_DIR", d), ("RL_MP_TRACE", t), ("RL_MP_DUMPS", " 2, ,"), ("RL_MP_KEEP", "3,4")],
    );
    in_child("mp::file_tests::child_screen_dump", &[("UT_DIR", d), ("RL_MP_TRACE", t), ("RL_MP_DUMPS", "1")]);
    assert!(dir.join("t/screen-1.ppm").exists(), "the child ran and dumped");
    in_child("mp::file_tests::child_no_trace", &[]);
    for var in ["RL_MP_DUMPS", "RL_MP_KEEP"] {
        in_child("mp::file_tests::child_bad_trace", &[("RL_MP_TRACE", t), (var, "1,x")]);
    }
    // A file where the directory should be, and a directory where the trace should be.
    let file = dir.join("file");
    std::fs::write(&file, "").unwrap();
    in_child("mp::file_tests::child_bad_trace", &[("RL_MP_TRACE", file.to_str().unwrap())]);
    std::fs::create_dir_all(dir.join("u/trace.txt")).unwrap();
    in_child("mp::file_tests::child_bad_trace", &[("RL_MP_TRACE", dir.join("u").to_str().unwrap())]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn waits_parse_their_conditions() {
    assert_eq!(Wait::parse("players 2"), Ok(Wait::Players(2)));
    assert_eq!(Wait::parse(" sessions  1 "), Ok(Wait::Sessions(1)));
    assert_eq!(Wait::parse("steps 30"), Ok(Wait::Steps(30)));
    assert_eq!(Wait::parse("screen 1f"), Ok(Wait::Screen(0x1f)));
    for (bad, say) in [
        ("players", "needs a number"),
        ("steps x", "needs a number"),
        ("sessions -1", "needs a number"),
        ("screen", "needs a hex id"),
        ("screen 100", "needs a hex id"),
        ("moon 1", "unknown condition"),
        ("", "unknown condition"),
    ] {
        let e = Wait::parse(bad).unwrap_err();
        assert!(e.contains(say), "{bad}: {e}");
    }
}

/// A network with the given number of players and sessions.
struct Counts(Rc<RefCell<(usize, usize)>>);

impl Network for Counts {
    fn players(&self) -> Vec<(u32, String, bool)> {
        (0..self.0.borrow().0).map(|i| (i as u32, String::new(), false)).collect()
    }
    fn sessions(&self) -> Vec<SessionInfo> {
        vec![SessionInfo::default(); self.0.borrow().1]
    }
    fn next_event(&self) -> Option<rl_host::dplay::Event> {
        None
    }
}

#[test]
fn waits_hold_until_the_condition_is_met() {
    let mut c = com_core();
    let net = Rc::new(RefCell::new((1, 0)));
    c.com.dplay = Objects::new(Counts(net.clone()));
    let (mut players, mut sessions) = (Wait::Players(2), Wait::Sessions(1));
    assert!(players.holds(&c) && sessions.holds(&c));
    *net.borrow_mut() = (2, 1);
    assert!(players.holds(&c) && !sessions.holds(&c), "the lobby does not count the second player yet");
    wr32(&mut c, 0x4e39a4, 1);
    assert!(players.holds(&c));
    wr32(&mut c, 0x4e39a4, 2);
    assert!(!players.holds(&c));
    *net.borrow_mut() = (3, 2);
    assert!(!players.holds(&c) && !sessions.holds(&c), "more will do");
    let mut screen = Wait::Screen(0x12);
    assert!(screen.holds(&c));
    c.wr8(0x4e2f78, 0x12);
    assert!(!screen.holds(&c));
    // Steps: held before step 5; then each later script tick waits for the next step.
    let mut steps = Wait::Steps(5);
    wr32(&mut c, STEP_COUNTER, 4);
    assert!(steps.holds(&c));
    wr32(&mut c, STEP_COUNTER, 5);
    assert!(!steps.holds(&c));
    assert_eq!(steps, Wait::Steps(6));
    assert!(steps.holds(&c));
    // A game already past is caught up a tick at a time.
    wr32(&mut c, STEP_COUNTER, 9);
    assert!(!steps.holds(&c));
    assert_eq!(steps, Wait::Steps(7));
}

/// P6-41: what the game has besides its memory counts in both hashes, and only if there is something.
#[test]
fn the_hashes_see_what_is_not_in_memory() {
    use rl_game::buildings::rally::{Rally, Target};
    use rl_game::savegame::extra::Extra;
    let mut c = traced_core();
    let hashes = |c: &Core| [state_hash(c), shared_hash(c)];
    let none = hashes(&c);
    let queue =
        |building| Extra { rally: vec![Rally { building, clan: 0, target: Target::Tile(1) }], ..Extra::default() };
    *c.bridge.extra_mut() = queue(1);
    let one = hashes(&c);
    // Also while guest memory holds the truth, as when a frame is hashed.
    assert_eq!(c.with_memory(|c| hashes(c)), one);
    *c.bridge.extra_mut() = queue(2);
    let two = hashes(&c);
    assert!((0..2).all(|i| none[i] != one[i] && one[i] != two[i]));
    *c.bridge.extra_mut() = Extra::default();
    assert_eq!(hashes(&c), none);
}
