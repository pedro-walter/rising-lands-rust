//! Tests of what this crate reads from the environment. The environment cannot be changed safely
//! inside the test process, so each case runs an ignored test of this binary in a child process.

/// Runs the test `name` of this binary in a child process whose only `RL_*` variables are `vars`.
pub(crate) fn in_child(name: &str, vars: &[(&str, &str)]) {
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", name, "--ignored", "--nocapture"]);
    for (k, _) in std::env::vars_os() {
        if k.to_str().is_some_and(|k| k.starts_with("RL_")) {
            cmd.env_remove(k);
        }
    }
    cmd.envs(vars.iter().copied());
    let out = cmd.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && text.contains("1 passed"),
        "{name}: {text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A directory for the test, named by the variable the parent sets.
pub(crate) fn child_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("UT_DIR").expect("set by the parent test"))
}

pub(crate) fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rl-hybrid-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Core;
    use crate::netsync::Config;
    use rl_game::rules::Profile;

    fn exe() -> Vec<u8> {
        crate::pe::testing::exe(&[0xc3], &["ExitProcess"])
    }

    /// Configures a core over [`child_dir`].
    fn configure() -> (Core, Result<(), String>) {
        let d = child_dir();
        let mut c = Core::new(&d, &d, &d);
        let r = c.configure(&exe()).map_err(|e| e.to_string());
        (c, r)
    }

    #[test]
    fn a_core_is_configured_from_the_environment() {
        let dir = temp_dir("configure");
        let d = dir.to_str().unwrap();
        let loopback = ("RL_NET_LOOPBACK", "1");
        in_child("env_tests::tests::child_plain_run", &[("UT_DIR", d), loopback]);
        in_child(
            "env_tests::tests::child_lockstep_run",
            &[("UT_DIR", d), ("RL_LOCKSTEP", "1"), ("RL_FPS", "20"), ("RL_HASH", "image")],
        );
        in_child(
            "env_tests::tests::child_two_copy_run",
            &[
                ("UT_DIR", d),
                ("RL_LOCKSTEP", "1"),
                loopback,
                ("RL_MP_NET", "1"),
                ("RL_RULES", "fixed"),
                ("RL_MP_SEEDS", "0"),
                ("RL_MP_RESYNC", "0"),
                ("RL_MP_CHECK_EVERY", "7"),
                ("RL_MP_AI", "1"),
                ("RL_NET_BUILD", "other build"),
            ],
        );
        // A recording of the `fixed` rules replays under them only, and the other way round.
        for (name, header) in [("fixed.rec", "rules fixed\n"), ("original.rec", "")] {
            std::fs::write(dir.join(name), format!("rl-record 1\nfps 30\n{header}end 0\n")).unwrap();
        }
        let [fixed, original] = ["fixed.rec", "original.rec"].map(|n| dir.join(n).to_str().unwrap().to_string());
        for (rec, rules, ok) in
            [(&fixed, "fixed", "1"), (&fixed, "original", "0"), (&original, "original", "1"), (&original, "fixed", "0")]
        {
            in_child(
                "env_tests::tests::child_replay_rules",
                &[("UT_DIR", d), ("RL_REPLAY", rec), ("RL_RULES", rules), ("UT_OK", ok)],
            );
        }
        // Mods (F29): in the user directory or where `RL_MODS` says; none in recordings and replays.
        for (f, text) in [("RISING.INI", "game"), ("user/mods/m/RISING.INI", "mod"), ("else/m/RISING.INI", "other")] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), text).unwrap();
        }
        let other = dir.join("else").to_str().unwrap().to_string();
        let rec = dir.join("new.rec").to_str().unwrap().to_string();
        let two = [("RL_LOCKSTEP", "1"), ("RL_MP_NET", "1")];
        let cases: [(&[(&str, &str)], &str); 9] = [
            (&[], "mod"),
            (&[("RL_MODS", &other)], "other"),
            (&[("RL_MODS", "")], "game"),
            (&[("RL_LOCKSTEP", "1")], "game"),
            (&[("RL_RECORD", &rec), ("RL_MODS", &other)], "game"),
            (&[("RL_REPLAY", &original), ("RL_MODS", &other)], "game"),
            (&two, "mod"),
            (&[two[0], two[1], ("RL_RECORD", &rec)], "game"),
            (&[two[0], two[1], ("RL_REPLAY", &original)], "game"),
        ];
        for (vars, want) in cases {
            let all = [&[("UT_DIR", d), ("UT_WANT", want), loopback], vars].concat();
            in_child("env_tests::tests::child_mods", &all);
        }
        in_child("env_tests::tests::child_bad_rules", &[("UT_DIR", d), ("RL_RULES", "nope")]);
        for (var, value) in
            [("RL_STATE_DUMP", "5"), ("RL_STATE_DUMP", "x:a"), ("RL_SCREEN_DUMP", "1:a,2"), ("RL_EXPECT_HASHES", "/no")]
        {
            in_child(
                "env_tests::tests::child_bad_lockstep_variable",
                &[("UT_DIR", d), ("RL_LOCKSTEP", "1"), (var, value)],
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Which `RISING.INI` a run with these settings reads.
    #[test]
    #[ignore = "run by a_core_is_configured_from_the_environment"]
    fn child_mods() {
        let d = child_dir();
        let mut c = Core::new(&d, &d, &d.join("user"));
        c.configure(&exe()).unwrap();
        let got = std::fs::read_to_string(c.vfs.resolve("RISING.INI").unwrap()).unwrap();
        assert_eq!(got, std::env::var("UT_WANT").unwrap());
    }

    #[test]
    #[ignore = "run by a_core_is_configured_from_the_environment"]
    fn child_plain_run() {
        let (c, r) = configure();
        r.unwrap();
        assert!(c.lockstep.is_none() && c.mp_trace.is_none());
        assert!(c.netsync.enabled);
        assert_eq!(c.netsync.config, Config::default());
        assert_eq!(c.netsync.image, crate::lockstep::writable_sections(&exe()));
        assert_eq!(c.rules.profile, Profile::default());
        assert_eq!(crate::netsync::build_id(), format!("rising-lands {}", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    #[ignore = "run by a_core_is_configured_from_the_environment"]
    fn child_lockstep_run() {
        let (mut c, r) = configure();
        r.unwrap();
        // A lockstep run stays off the network.
        assert!(!c.netsync.enabled);
        let ls = c.lockstep.as_mut().expect("lockstep");
        assert_eq!(ls.image, crate::lockstep::writable_sections(&exe()));
        // 20 fps: the 65th clock call of a frame adds a millisecond.
        let ticks: Vec<u32> = (0..66).map(|_| ls.tick()).collect();
        assert_eq!((ticks[63], ticks[64], ticks[65]), (0, 1, 2));
        crate::lockstep::end_frame(&mut c);
        assert_eq!(c.lockstep.as_mut().unwrap().tick(), 52, "50 ms of frame and 2 of the calls");
    }

    #[test]
    #[ignore = "run by a_core_is_configured_from_the_environment"]
    fn child_two_copy_run() {
        let (c, r) = configure();
        r.unwrap();
        assert!(c.netsync.enabled && c.lockstep.is_some());
        assert_eq!(c.netsync.config, Config { seeds: false, resync: false, every: 7, ai: true, ..Config::default() });
        assert_eq!(c.rules.profile, Profile::Fixed);
        assert_eq!(crate::netsync::build_id(), "other build");
    }

    #[test]
    #[ignore = "run by a_core_is_configured_from_the_environment"]
    fn child_replay_rules() {
        let r = configure().1;
        if std::env::var("UT_OK").unwrap() == "1" {
            r.unwrap();
        } else {
            let e = r.unwrap_err();
            assert!(e.contains("was made with the `"), "{e}");
        }
    }

    #[test]
    #[ignore = "run by a_core_is_configured_from_the_environment"]
    fn child_bad_rules() {
        let e = configure().1.unwrap_err();
        assert!(e.contains("`nope`"), "{e}");
    }

    #[test]
    #[ignore = "run by a_core_is_configured_from_the_environment"]
    fn child_bad_lockstep_variable() {
        let e = configure().1.unwrap_err();
        assert!(["RL_STATE_DUMP", "RL_SCREEN_DUMP", "RL_EXPECT_HASHES"].iter().any(|v| e.starts_with(v)), "{e}");
    }

    #[test]
    fn the_audio_hash_file_is_named_by_the_environment() {
        let dir = temp_dir("audio-env");
        let file = dir.join("a.hash");
        let d = dir.to_str().unwrap();
        in_child("env_tests::tests::child_no_audio_hash", &[]);
        in_child("env_tests::tests::child_audio_hash", &[("UT_DIR", d), ("RL_AUDIO_HASH", file.to_str().unwrap())]);
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 1);
        in_child("env_tests::tests::child_bad_audio_hash", &[("RL_AUDIO_HASH", d)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "run by the_audio_hash_file_is_named_by_the_environment"]
    fn child_no_audio_hash() {
        assert!(crate::audio_hash::AudioHash::from_env().unwrap().is_none());
    }

    #[test]
    #[ignore = "run by the_audio_hash_file_is_named_by_the_environment"]
    fn child_audio_hash() {
        // no-assert: the parent test reads the file written here.
        crate::audio_hash::AudioHash::from_env().unwrap().unwrap().note(&[1, 2]);
    }

    #[test]
    #[ignore = "run by the_audio_hash_file_is_named_by_the_environment"]
    fn child_bad_audio_hash() {
        let e = crate::audio_hash::AudioHash::from_env().err().unwrap();
        assert!(e.starts_with("RL_AUDIO_HASH"), "{e}");
    }
}
