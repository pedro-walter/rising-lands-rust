//! `validate` with game runs. The stand-in game is named by the environment, which only one test
//! sets: `replay`'s `commands_run_against_a_fake_game` calls [`with_fake_game`].
//! The game is a shell script, so only on Unix.
#![cfg_attr(not(unix), allow(dead_code))]

use super::*;
use crate::difftest::tests::rng_fixture;
use std::path::PathBuf;

/// `RL_GAME_BIN` names a game that writes the hashes `1 a`, `2 a`, `3 a` and the audio hashes
/// `1f 3`, `20 0` and the pixel hash `3 aa`; `d` is a scratch folder.
pub(crate) fn with_fake_game(d: &Path) {
    let d = d.join("validate");
    let sc = d.join("sc");
    let fx = d.join("fx/0x4704dc");
    std::fs::create_dir_all(&sc).unwrap();
    std::fs::create_dir_all(&fx).unwrap();
    let good = "1 a\n2 a\n3 a\n";
    // `long` has the longer hashes file, so it runs first; the fake game diverges from it.
    let long = "1 b\n2 b\n3 b\n4 b\n";
    for (n, hashes) in [("long", long), ("short", good)] {
        std::fs::write(sc.join(format!("{n}.rec")), "").unwrap();
        std::fs::write(sc.join(format!("{n}.hashes")), hashes).unwrap();
        std::fs::write(sc.join(format!("{n}.audio")), "1f 3\n20 0\n").unwrap();
        std::fs::write(sc.join(format!("{n}.pixels")), "3 aa\n").unwrap();
    }
    let work = |w: &str| -> PathBuf { d.join(w) };
    let args = |w: &str, which: &[&str], ports: &[&str]| ValidateArgs {
        opts: Opts::new(sc.clone(), work(w), 1),
        difftest: DifftestArgs {
            dir: d.join("fx"),
            opts: Default::default(),
            verbose: false,
            ports: ports.iter().map(|p| p.to_string()).collect(),
            jobs: 1,
        },
        which: which.iter().map(|w| w.to_string()).collect(),
        run_difftest: !ports.is_empty(),
        run_replay: true,
        run_twice: true,
    };
    let ran = |w: &str, n: &str, tag: &str| work(w).join(n).join(format!("user-{tag}")).is_dir();
    let fixture = rng_fixture();
    std::fs::write(fx.join("0.bin"), fixture.to_bytes()).unwrap();

    // All of it passes: with `--ports`, one run a scenario.
    assert!(cmd_validate(&args("pass", &["short"], &["0x4704dc"])).unwrap());
    assert!(ran("pass", "short", "run0") && !ran("pass", "short", "run1"));
    // Without it, two; a divergence fails the check but every run still happens.
    assert!(!cmd_validate(&args("all", &[], &[])).unwrap());
    for n in ["long", "short"] {
        assert!(ran("all", n, "run0") && ran("all", n, "run1"), "{n}");
        // The second run looks for mistakes at the bridge too.
        let log = |tag: &str| std::fs::read_to_string(work("all").join(n).join(format!("user-{tag}.log"))).unwrap();
        assert_eq!((log("run0"), log("run1")), ("bridge check .\n".into(), "bridge check 1.\n".into()));
    }
    // Only the second run of each, or only the first.
    let mut again = args("again", &["short"], &[]);
    again.run_replay = false;
    assert!(cmd_validate(&again).unwrap());
    assert!(!ran("again", "short", "run0") && ran("again", "short", "run1"));
    let mut once = args("once", &["short"], &[]);
    once.run_twice = false;
    assert!(cmd_validate(&once).unwrap());
    assert!(ran("once", "short", "run0") && !ran("once", "short", "run1"));

    // `--ports` stops at the first failure: after a diverging run nothing else starts...
    assert!(!cmd_validate(&args("stop", &[], &["0x4704dc"])).unwrap());
    assert!(ran("stop", "long", "run0") && !ran("stop", "short", "run0"));
    // ...and a failing fixture (they go first) stops the other fixtures and every run.
    let mut bad = fixture.clone();
    bad.exit.eax = 1;
    for f in ["0.bin", "1.bin"] {
        std::fs::write(fx.join(f), bad.to_bytes()).unwrap();
    }
    assert!(!cmd_validate(&args("bad", &[], &["0x4704dc"])).unwrap());
    assert!(!work("bad").exists());
    // A fixture that cannot be read is an error of the difftest, which fails the whole.
    std::fs::write(fx.join("0.bin"), "junk").unwrap();
    std::fs::remove_file(fx.join("1.bin")).unwrap();
    assert!(!cmd_validate(&args("junk", &["short"], &["0x4704dc"])).unwrap());

    // Another sound, or none committed, fails a run whose states are right.
    for audio in [Some("1f 3\n21 0\n"), None] {
        match audio {
            Some(a) => std::fs::write(sc.join("short.audio"), a).unwrap(),
            None => std::fs::remove_file(sc.join("short.audio")).unwrap(),
        }
        assert!(!cmd_validate(&args("sound", &["short"], &[])).unwrap(), "{audio:?}");
    }
    std::fs::write(sc.join("short.audio"), "1f 3\n20 0\n").unwrap();

    // A run that cannot write its hashes is an error, not a pass.
    std::fs::create_dir_all(work("broken").join("short/run0.hashes")).unwrap();
    assert!(!cmd_validate(&args("broken", &["short"], &[])).unwrap());
    assert!(cmd_validate(&args("none", &["nosuch"], &[])).is_err());
}
