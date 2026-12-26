use super::*;
use crate::ini::IniCache;
use crate::win32::{FixedClock, Imports, Notices, Objects, Win32, WindowTable};
use std::path::Path;

/// Runs `f` with the imports over the folder `dir` (`install` and `user` in it) and the tape `files`.
fn with<R>(vfs: &mut Vfs, files: &mut Files, f: impl FnOnce(&mut Imports) -> R) -> R {
    let (cd, mut err, mut notices) = (crate::audio::Shared::default(), 0, Notices::default());
    let (mut ini, mut win, mut objects) = (IniCache::default(), WindowTable::default(), Objects::default());
    let (mut cursor, mut reported_cursor) = Default::default();
    f(&mut Imports {
        vfs,
        last_error: &mut err,
        notices: &mut notices,
        ini: &mut ini,
        clock: Box::new(FixedClock(0)),
        win: &mut win,
        cd: &cd,
        objects: &mut objects,
        cursor: &mut cursor,
        reported_cursor: &mut reported_cursor,
        block_edges: false,
        tape: Some(files),
    })
}

fn vfs(dir: &Path) -> Vfs {
    Vfs::new(dir.join("install"), dir.join("disc"), dir.join("user"))
}

/// Everything the game does with files; what it saw.
fn session(w: &mut Imports) -> Vec<String> {
    let mut seen = Vec::new();
    let mut see = |s: String| seen.push(s);
    for name in ["C:\\GAME.DAT", "C:\\SAVE.DAT", "C:\\NONE.DAT"] {
        let h = w.create_file(name, 0x8000_0000, 0, 3, 0);
        see(format!("{h}"));
        if h != INVALID {
            see(format!("{} {:?} {:?}", w.set_file_pointer(h, 2, 0), w.read_file(h, 3), w.read_file(h, 90)));
            see(format!("{}", w.close_handle(h)));
        }
    }
    let h = w.create_file("C:\\NEW.DAT", 0x4000_0000, 0, 2, 0);
    see(format!("{h} {:?} {:?} {}", w.write_file(h, b"abc"), w.write_file(h, b"d"), w.close_handle(h)));
    see(format!("{} {}", w.delete_file("C:\\OLD.DAT"), w.delete_file("C:\\OLD.DAT")));
    let (h, data) = w.find_first_file("C:\\S*.DAT");
    see(format!("{h} {data:?} {:?}", w.find_next_file(h)));
    see(format!("{} {}", w.set_current_directory("C:\\WORLD"), w.set_current_directory("C:\\NOWHERE")));
    see(format!("{}", w.create_file("C:\\GAME.DAT", 0x8000_0000, 0, 3, 0)));
    seen
}

#[test]
fn a_playback_answers_as_the_recording_whatever_the_players_files_are_now() {
    let dir = std::env::temp_dir().join(format!("rl-host-tape-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("install/WORLD")).unwrap();
    std::fs::create_dir_all(dir.join("user")).unwrap();
    std::fs::write(dir.join("install/GAME.DAT"), "0123456789").unwrap();
    std::fs::write(dir.join("user/SAVE.DAT"), "abcdefgh").unwrap();
    std::fs::write(dir.join("user/OLD.DAT"), "x").unwrap();

    let mut files = Files::default();
    let mut v = vfs(&dir);
    let recorded = with(&mut v, &mut files, session);
    let without = |seen: &[String]| seen.iter().filter(|s| **s == INVALID.to_string()).count();
    assert_eq!(without(&recorded), 1, "{recorded:?}");
    assert!(!dir.join("user/OLD.DAT").exists() && dir.join("user/NEW.DAT").exists());
    let names: Vec<_> = files.opened.iter().map(|o| o.0.as_str()).collect();
    assert_eq!(names, ["C:\\GAME.DAT", "C:\\GAME.DAT"], "only the game's own files are told");
    let log = files.log.take();
    assert!(!log.iter().any(|e| format!("{e:?}").contains("[50, 51")), "what is in the game's files is not noted");

    // The player's directory has changed since; one of its files even has the name of one of the game's.
    std::fs::remove_file(dir.join("user/SAVE.DAT")).unwrap();
    std::fs::remove_file(dir.join("user/NEW.DAT")).unwrap();
    std::fs::write(dir.join("user/OLD.DAT"), "mine").unwrap();
    std::fs::write(dir.join("user/GAME.DAT"), "mine").unwrap();
    std::fs::write(dir.join("user/NONE.DAT"), "mine").unwrap();
    let mut files = Files { playing: true, ..Files::default() };
    assert!(files.log.give(log.clone()));
    let mut v = vfs(&dir);
    assert_eq!(with(&mut v, &mut files, session), recorded);
    assert_eq!(files.astray, None);
    assert!(files.log.is_empty());
    assert_eq!(v.next_handle(), {
        let mut w = vfs(&dir);
        for _ in 0..4 {
            w.take_handle();
        }
        w.next_handle()
    });
    assert_eq!(std::fs::read(dir.join("user/OLD.DAT")).unwrap(), b"mine", "a playback deletes nothing");
    assert!(!dir.join("user/NEW.DAT").exists(), "and writes nothing");

    // Another question than the recorded one is noticed.
    files.log.give(log);
    with(&mut v, &mut files, |w| w.delete_file("C:\\OLD.DAT"));
    assert!(files.astray.take().unwrap().contains("Opened"));
    assert!(dir.join("user/OLD.DAT").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_write_that_the_disk_did_not_take_is_noted() {
    let mut files = Files::default();
    assert_eq!([files.written(5, || 5), files.written(5, || 2), files.written(5, || 5)], [5, 2, 5]);
    let log = files.log.take();
    assert_eq!(log, [(1, Answer::Number(2))]);
    let mut files = Files { playing: true, ..Files::default() };
    files.log.give(log);
    let none = || unreachable!("a playback writes nothing");
    assert_eq!([files.written(5, none), files.written(5, none), files.written(5, none)], [5, 2, 5]);
}

#[test]
fn only_the_ends_of_sounds_are_noted() {
    let run = |s: &mut Sounds, real: &[u32]| -> Vec<u32> {
        s.set(8, 1);
        let mut told: Vec<u32> = real[..4].iter().map(|&r| s.status(8, r)).collect();
        s.set(8, 5);
        told.push(s.status(8, real[4]));
        s.forget(8);
        told.push(s.status(8, 0));
        told
    };
    let mut s = Sounds::default();
    let real = [1, 1, 0, 0, 5];
    let told = run(&mut s, &real);
    assert_eq!(told, [1, 1, 0, 0, 5, 0]);
    let log = s.log.take();
    assert_eq!(log, [(2, 0)]);
    // The mixer of the playback is behind; it does not matter.
    let mut s = Sounds { playing: true, ..Sounds::default() };
    assert!(s.log.give(log));
    assert_eq!(run(&mut s, &[1, 1, 1, 1, 0]), told);
    assert!(s.log.give(Vec::new()), "all of it was asked for");
}

#[test]
fn the_clock_stands_still_during_a_frame() {
    let mut c = Tape::new(false, 1000).clock;
    assert_eq!([c.ask(), c.ask()], [1000, 1000]);
    assert_eq!(c.go_to(1033), 33);
    assert_eq!(c.ask(), 1033);
    // A loop that waits for the clock ends; the clock then waits for the real one.
    assert_eq!((0..100).map(|_| c.ask()).last(), Some(1070));
    assert_eq!((c.go_to(1066), c.now()), (0, 1070));
    assert_eq!((c.go_to(1100), c.ask()), (30, 1100));
    // Past the end of its 49 days.
    let mut c = Tape::new(false, u32::MAX).clock;
    assert_eq!((c.go_to(9), c.now()), (10, 9));
    let mut p = Tape::new(true, u32::MAX).clock;
    p.go_on(10);
    assert_eq!(p.ask(), 9);
}

#[test]
fn a_file_of_the_games_that_was_open_before_is_not_noted() {
    let dir = std::env::temp_dir().join(format!("rl-host-tape-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("install")).unwrap();
    std::fs::create_dir_all(dir.join("user")).unwrap();
    std::fs::write(dir.join("install/GAME.DAT"), "0123456789").unwrap();
    std::fs::write(dir.join("user/SAVE.DAT"), "abc").unwrap();
    let mut v = vfs(&dir);
    let (game, save) = (v.open("GAME.DAT", false, false).unwrap(), v.open("SAVE.DAT", false, false).unwrap());
    assert_eq!(v.open_game_files(), [(game, "C:\\RISING\\GAME.DAT".to_string(), 0)]);
    let mut files = Files::default();
    files.begin(&v);
    assert_eq!(files.opened, [("C:\\RISING\\GAME.DAT".to_string(), dir.join("install/GAME.DAT"))]);
    let read = with(&mut v, &mut files, |w| [w.read_file(game, 4).1, w.read_file(save, 4).1]);
    assert_eq!(read, [b"0123".to_vec(), b"abc".to_vec()]);
    assert_eq!(files.log.take(), [(0, Answer::Reply(1, b"abc".to_vec()))], "only the player's");

    // Another run goes on in the same place.
    let mut other = vfs(&dir);
    assert!(other.reopen_game_files(v.open_game_files()));
    let mut files = Files { playing: true, ..Files::default() };
    files.begin(&other);
    assert_eq!(with(&mut other, &mut files, |w| w.read_file(game, 4).1), b"4567");
    assert!(files.astray.is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}
