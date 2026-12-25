//! Recording and replaying input, files, dumps and the hashed ranges, on a core with no code.

use super::*;
use crate::core::{AsCore, HEAP_BASE, wr_bytes, wr32};
use crate::env_tests::temp_dir;
use crate::testing::{Idle, com_core};
use rl_game::rules::{Profile, Rules};
use rl_host::ddraw::{Obj, Surface};

fn lockstep(cfg: &Config) -> Box<Lockstep> {
    Box::new(Lockstep::new(cfg, vec![(RNG_SEED, RNG_SEED + 4)]).unwrap())
}

fn idle(cfg: &Config) -> Idle {
    let mut m = Idle::new(com_core());
    m.core.lockstep = Some(lockstep(cfg));
    wr32(&mut m.core, RNG_SEED, 42);
    m
}

/// The queued messages, the escape key, the cursor, the speed and the edge switch.
type Input = (Vec<(u32, u32, u32, u32)>, bool, (i32, i32), f64, bool);

/// What the input of a machine looks like.
fn input(c: &Core) -> Input {
    let msgs = c.msgs.iter().map(|m| (m.hwnd, m.message, m.wparam, m.lparam)).collect();
    (msgs, c.keys[27], c.cursor, c.speed, c.block_edges)
}

#[test]
fn every_kind_of_input_is_recorded_and_replayed() {
    let dir = temp_dir("kinds");
    let rec = dir.join("sub/a.rec");
    let cfg = Config { record: Some(rec.clone()), fps: 25.0, ..Default::default() };
    let mut m = idle(&cfg);
    before_step(&mut m);
    after_step(&mut m.core);
    m.core.msgs.push_back(Msg { hwnd: 1, message: 2, wparam: 3, lparam: 4 });
    m.core.keys[27] = true;
    m.core.cursor = (-3, 7);
    m.core.speed = 2.0;
    m.core.block_edges = true;
    before_step(&mut m);
    // Nothing changes: nothing more to record.
    after_step(&mut m.core);
    before_step(&mut m);
    note_command(&mut m.core, "res all 5");
    let want = input(&m.core);
    finish(&mut m.core);
    let r = Recording::parse(&std::fs::read_to_string(&rec).unwrap()).unwrap();
    assert_eq!((r.fps, r.seed, r.skip_movies, r.end), (25.0, Some(42), false, Some(0)));
    let kinds: Vec<(u32, Kind)> = r.events.iter().map(|e| (e.step, e.kind.clone())).collect();
    assert_eq!(
        kinds,
        [
            (1, Kind::Msg(1, 2, 3, 4)),
            (1, Kind::Key(27, true)),
            (1, Kind::Cursor(-3, 7)),
            (1, Kind::Speed(2.0)),
            (1, Kind::BlockEdges(true)),
            (3, Kind::Cmd("res all 5".into())),
        ]
    );

    // The replay applies each at its step; the recording's frame rate wins over the run's.
    let mut p = idle(&Config { replay: Some(rec.clone()), fps: 60.0, ..Default::default() });
    assert!(replaying(&p.core) && !finished(&p.core));
    before_step(&mut p);
    assert_eq!(input(&p.core), (vec![], false, (0, 0), 1.0, false));
    before_step(&mut p);
    assert_eq!(input(&p.core), want);
    before_step(&mut p);
    before_step(&mut p);
    assert!(p.core.lockstep.as_ref().unwrap().replay.is_empty());
    assert!(p.core.lockstep.as_ref().unwrap().warnings.is_empty());
    assert!(p.calls.is_empty(), "`res` wrote memory without calling the game: {:?}", p.calls);
    // Frames at 25 fps and speed 2: 20 ms each.
    end_frame(&mut p.core);
    end_frame(&mut p.core);
    assert_eq!(p.core.lockstep.as_mut().unwrap().tick(), 40);
    assert!(finished(&p.core), "the recording ends at frame 0");

    // Another seed is only warned about.
    let mut p = idle(&Config { replay: Some(rec), ..Default::default() });
    wr32(&mut p.core, RNG_SEED, 43);
    before_step(&mut p);
    assert_eq!(p.core.lockstep.as_ref().unwrap().warnings, ["RNG seed 0x2b differs from the recording's 0x2a"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn nothing_is_recorded_or_replayed_without_being_asked() {
    let mut m = idle(&Config::default());
    before_step(&mut m);
    after_step(&mut m.core);
    assert!(m.core.lockstep.as_ref().unwrap().snap.is_none());
    assert!(!replaying(&m.core) && !finished(&m.core));
    m.core.lockstep = None;
    assert!(!replaying(&m.core) && !finished(&m.core));
    assert!(hashed_ranges(&m.core).is_empty());
    note_file(&mut m.core, "x");
    finish(&mut m.core);
    end_frame(&mut m.core);
    assert!(m.core().lockstep.is_none());
}

#[test]
fn missing_and_unreadable_files_are_errors() {
    let dir = temp_dir("errors");
    let err = |cfg: Config| Lockstep::new(&cfg, vec![]).err().unwrap();
    let missing = Some(dir.join("none"));
    assert!(err(Config { replay: missing.clone(), ..Default::default() }).starts_with("RL_REPLAY"));
    assert!(err(Config { expect: missing, ..Default::default() }).starts_with("RL_EXPECT_HASHES"));
    // A directory cannot be written over, nor a file be a directory.
    assert!(err(Config { record: Some(dir.clone()), ..Default::default() }).contains(dir.to_str().unwrap()));
    std::fs::write(dir.join("file"), "").unwrap();
    assert!(err(Config { hashes: Some(dir.join("file/h")), ..Default::default() }).contains("file"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn opened_files_are_recorded_and_checked_on_replay() {
    let dir = temp_dir("files");
    std::fs::write(dir.join("A B.DAT"), b"abc").unwrap();
    std::fs::write(dir.join("C.DAT"), b"xy").unwrap();
    let over_dir = |cfg: &Config| {
        let mut c = Core::new(&dir, &dir, &dir.join("user"));
        c.lockstep = Some(lockstep(cfg));
        c
    };
    let rec = dir.join("a.rec");
    let mut c = over_dir(&Config { record: Some(rec.clone()), ..Default::default() });
    for f in ["C:\\A B.DAT", "C:\\C.DAT", "C:\\NONE"] {
        note_file(&mut c, f);
    }
    // The header goes first in a real run; write it as `before_step` would.
    drop(c);
    let text = std::fs::read_to_string(&rec).unwrap();
    let h = hash_bytes(FNV_OFFSET, b"abc");
    assert!(text.starts_with(&format!("file C:\\A_B.DAT 3 {h:016x}\n")), "{text}");
    assert!(text.contains(&format!("file C:\\NONE 0 {FNV_OFFSET:016x}\n")), "{text}");
    std::fs::write(&rec, format!("{FORMAT}\n{text}")).unwrap();

    // The same size: only the hash tells.
    std::fs::write(dir.join("C.DAT"), b"ab").unwrap();
    let mut c = over_dir(&Config { replay: Some(rec), ..Default::default() });
    // Names are compared without case; a file not in the recording is ignored.
    for f in ["c:\\a b.dat", "C:\\C.DAT", "C:\\OTHER"] {
        note_file(&mut c, f);
    }
    let ls = c.lockstep.as_ref().unwrap();
    let (was, is) = (hash_bytes(FNV_OFFSET, b"xy"), hash_bytes(FNV_OFFSET, b"ab"));
    assert_eq!(ls.warnings, [format!("C:\\C.DAT: 2 bytes hash {is:016x}, the recording has 2 bytes {was:016x}")]);
    assert_eq!(ls.expect_files.len(), 1, "only the missing one is left");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn surfaces_and_sound_buffers_are_not_state() {
    let mut c = com_core();
    let blocks: Vec<u32> = (0..4).map(|_| c.alloc(32)).collect();
    let surface = Surface { w: 4, h: 4, mem: blocks[1], palette: None, back: None, key: None };
    c.com.ddraw.objs.insert(1, Obj::Surface(surface));
    c.com.ddraw.objs.insert(2, Obj::Palette([0; 1024]));
    c.com.dsound.buffers.insert(3, rl_host::dsound::Buffer { mem: blocks[2], size: 32, primary: false });
    let image = [(0x49_0000, 0x49_0010)];
    let got = game_ranges(&c, &image, true);
    let block = |i: usize| (blocks[i], blocks[i] + c.heap.sizes[&blocks[i]]);
    assert_eq!(got, [image[0], block(0), block(3)]);
    assert_eq!(game_ranges(&c, &image, false), image);
}

#[test]
fn frames_dump_the_state_and_the_screen_asked_for() {
    let dir = temp_dir("dumps");
    let at = |f: &str| dir.join(f);
    let cfg = Config {
        dumps: vec![(1, at("s1")), (2, at("new/s2")), (2, dir.clone())],
        screen_dumps: vec![(1, at("p1")), (2, at("p2"))],
        ..Default::default()
    };
    let mut c = com_core();
    c.lockstep = Some(lockstep(&cfg));
    wr32(&mut c, RNG_SEED, 7);
    end_frame(&mut c);
    assert_eq!(parse_dump(&std::fs::read(at("s1")).unwrap()).unwrap(), [(RNG_SEED, vec![7, 0, 0, 0])]);
    assert!(!at("p1").exists(), "no surface yet");
    let mem = HEAP_BASE + 0x100;
    wr_bytes(&mut c, mem, &[1, 2]);
    c.com.ddraw.objs.insert(1, Obj::Surface(Surface { w: 2, h: 1, mem, palette: None, back: None, key: None }));
    c.com.ddraw.primary = Some(1);
    end_frame(&mut c);
    assert_eq!(std::fs::read(at("p2")).unwrap(), screen_ppm(&c).unwrap());
    assert!(at("new/s2").exists());
    assert_eq!(c.lockstep.as_ref().unwrap().frame, 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn state_dumps_reject_other_data() {
    assert_eq!(parse_dump(b"RLSD1"), Ok(vec![]));
    assert!(parse_dump(b"nope").is_err());
    assert!(parse_dump(b"RLSD1\0\0\0").is_err(), "a cut header");
}

#[test]
fn recordings_reject_bad_header_lines() {
    for bad in
        ["fps x", "seed zz", "end -1", "file a", "file a 1 zz", "file a x 1", "file 1 1", "1.0 key 300 1", "1.0 msg 1"]
    {
        let e = Recording::parse(&format!("{FORMAT}\n\n{bad}")).unwrap_err();
        assert_eq!(e, format!("line 3: cannot parse `{bad}`"));
    }
}

#[test]
fn the_rules_profile_is_part_of_the_recording() {
    let dir = temp_dir("rules");
    for profile in [Rules::default(), Rules::from(Profile::Fixed), Rules::new(Profile::Fixed, false)] {
        let rec = dir.join(format!("{}.rec", profile.name()));
        let mut m = idle(&Config { record: Some(rec.clone()), ..Default::default() });
        m.core.lockstep.as_mut().unwrap().set_rules(profile).unwrap();
        before_step(&mut m);
        finish(&mut m.core);
        let text = std::fs::read_to_string(&rec).unwrap();
        // The default profile adds no line: its recordings are the ones of before.
        assert_eq!(text.contains("\nrules "), profile.profile == Profile::Fixed, "{text}");
        assert_eq!(Recording::parse(&text).unwrap().rules, profile);
        let mut p = idle(&Config { replay: Some(rec), ..Default::default() });
        let ls = p.core.lockstep.as_mut().unwrap();
        ls.set_rules(profile).unwrap();
        let other = if profile == Rules::from(Profile::Fixed) {
            Rules::new(Profile::Fixed, false)
        } else {
            Rules::from(Profile::Fixed)
        };
        let e = ls.set_rules(other).unwrap_err();
        assert!(e.contains(&format!("made with the `{}` rules", profile.name())), "{e}");
    }
    assert!(Recording::parse("rl-record 1\nrules nope").is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The state hash and the dump of a state that a struct owns are those of the same state in memory.
#[test]
fn hashes_and_dumps_see_what_structs_own() {
    let d = temp_dir("owned");
    let run = |owned: bool, check: bool| {
        let at = |f: &str| d.join(format!("{f}-{owned}-{check}"));
        let mut c = com_core();
        c.bridge.check = check;
        wr32(&mut c, RNG_SEED, 7);
        c.lockstep = Some(lockstep(&Config {
            hashes: Some(at("hashes")),
            dumps: vec![(1, at("dump"))],
            fps: 30.0,
            ..Default::default()
        }));
        if owned {
            c.import_state();
        }
        end_frame(&mut c);
        if owned {
            c.bridge.state_mut().rng.seed = 8;
        } else {
            wr32(&mut c, RNG_SEED, 8);
        }
        end_frame(&mut c);
        finish(&mut c);
        assert_eq!(c.bridge.is_owned(), owned);
        (std::fs::read(at("hashes")).unwrap(), std::fs::read(at("dump")).unwrap())
    };
    let want = run(false, false);
    assert_eq!(parse_dump(&want.1).unwrap(), [(RNG_SEED, vec![7, 0, 0, 0])]);
    assert_eq!(run(true, false), want);
    assert_eq!(run(true, true), want);
}

/// What lies past the end of an owned table and belongs to another one comes from its struct, under check too.
#[test]
fn bytes_that_structs_own_are_found_by_their_old_place() {
    // The hostile acts, behind the local clan.
    const ACTS: u32 = 0x508044;
    for check in [false, true] {
        let mut c = com_core();
        c.bridge.check = check;
        wr32(&mut c, ACTS, 7);
        assert!(c.owned_bytes(ACTS, 4).is_empty(), "the memory has them");
        c.import_state();
        c.bridge.state_mut().players.hostile_acts[0].count = 0x0403_0201;
        assert_eq!(c.owned_bytes(ACTS + 1, 2), [Some(2), Some(3)]);
        // Behind them is the pointer to the players, which is in memory.
        assert_eq!(c.owned_bytes(ACTS + 100 - 1, 3), [Some(0), None, None]);
        assert!(c.owned_bytes(ACTS + 100, 4).is_empty());
        assert_eq!(c.with_memory(|c| rl_mem::Mem::rd32(c, ACTS)), 0x0403_0201);
    }
}
