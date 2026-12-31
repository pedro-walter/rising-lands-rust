//! `mp-pair`, `mp-compare` and `mp-diff` against a stand-in for the game: `/bin/sh` running a
//! script that writes the files and log lines the real game would.

use super::*;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rl-tool-mp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A state dump of the given `(address, bytes)` ranges.
fn dump(ranges: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut d = b"RLSD1".to_vec();
    for (a, b) in ranges {
        d.extend_from_slice(&a.to_le_bytes());
        d.extend_from_slice(&(b.len() as u32).to_le_bytes());
        d.extend_from_slice(b);
    }
    d
}

/// Trace lines: `(step, counter, shared hash)`.
fn trace(steps: &[(u64, u32, u64)]) -> String {
    steps.iter().map(|(s, c, h)| format!("{s} {s} {c:x} 0 {h:x} 0\n")).collect()
}

/// A pair whose two copies run the given shell text.
struct Fake {
    d: PathBuf,
    env: Env,
    o: PairOpts,
}

impl Fake {
    fn new(tag: &str) -> Fake {
        let d = tmp(tag);
        std::fs::create_dir_all(d.join("disc/WORLD")).unwrap();
        std::fs::create_dir_all(d.join("sc")).unwrap();
        let env = Env { game: Some("/bin/sh".into()), disc: d.join("disc"), install: None };
        let o = PairOpts {
            scenarios: d.join("sc"),
            work: d.join("work"),
            dumps: "1,2".into(),
            timeout: 60,
            name: "p".into(),
            line: Default::default(),
        };
        Fake { d, env, o }
    }

    /// Writes the pair: each side's shell text, and extra lines of its script.
    fn pair(&self, host: (&str, &str), join: (&str, &str)) {
        for (side, (body, lines)) in [("host", host), ("join", join)] {
            let sh = self.d.join(format!("{side}.sh"));
            std::fs::write(&sh, format!("cd \"$RL_MP_TRACE\"\n{body}\n")).unwrap();
            let script = format!("args {}\nticks 5\n{lines}\n1t:quit\n", sh.display());
            std::fs::write(self.d.join(format!("sc/p.{side}.script")), script).unwrap();
        }
    }

    fn run(&self) -> Res<bool> {
        mp_pair(&self.o, &[], &self.env)
    }
}

/// Shell text that writes `trace.txt`, then `log` to the log.
fn writes(steps: &[(u64, u32, u64)], log: &str) -> String {
    format!("cat > trace.txt <<'T'\n{}T\nprintf '%s\\n' '{log}' >&2", trace(steps))
}

const SAME: &[(u64, u32, u64)] = &[(1, 1, 10), (2, 2, 20), (3, 3, 30)];

#[test]
fn copies_that_agree_pass() {
    let f = Fake::new("same");
    let state = |b: u8| {
        let d: String = dump(&[(0x60_0000, vec![b; 4])]).iter().map(|x| format!("\\{x:03o}")).collect();
        format!("{}\nprintf '{d}' > state-1.bin", writes(SAME, ""))
    };
    // A dump only the host made is skipped.
    f.pair((&format!("{}\ncp state-1.bin state-2.bin", state(1)), ""), (&state(2), ""));
    // The work of an earlier run is removed.
    std::fs::create_dir_all(f.o.work.join("p")).unwrap();
    std::fs::write(f.o.work.join("p/stale"), "").unwrap();
    assert!(f.run().unwrap());
    let dir = f.o.work.join("p");
    assert!(!dir.join("stale").exists());
    assert!(dir.join("host.log").is_file() && dir.join("join/user").is_dir());
    assert_eq!(dumped_steps(&dir.join("host")), [1, 2]);
    std::fs::remove_dir_all(&f.d).unwrap();
}

#[test]
fn copies_that_drift_or_fail_do_not_pass() {
    let f = Fake::new("drift");
    let good = writes(SAME, "");
    let case = |host: &str, join: &str| {
        f.pair((host, ""), (join, ""));
        f.run().unwrap()
    };
    assert!(!case(&good, &writes(&[(1, 1, 10), (2, 2, 21)], "")), "shared state differs");
    assert!(!case(&good, &writes(&[(9, 9, 1)], "")), "no step in common");
    assert!(!case(&writes(SAME, "[mp] DESYNC at step 2: host 1, peer 2"), &good), "a desync in the log");
    assert!(!case(&format!("{good}\nexit 1"), &good), "the host failed");
    assert!(!case(&good, &format!("{good}\nexit 1")), "the joiner failed");
    assert!(f.o.work.join("p/host").is_dir());
    // A copy that wrote no trace is an error.
    f.pair((&good, ""), ("true", ""));
    assert!(f.run().unwrap_err().to_string().contains("trace.txt"));
    std::fs::remove_dir_all(&f.d).unwrap();
}

#[test]
fn a_copy_that_does_not_end_is_stopped_at_the_timeout() {
    let mut f = Fake::new("timeout");
    f.o.timeout = 1;
    let good = writes(SAME, "");
    f.pair((&format!("{good}\nexec sleep 60"), ""), (&good, ""));
    let t = Instant::now();
    assert!(!f.run().unwrap());
    assert!(t.elapsed() < Duration::from_secs(30));
    std::fs::remove_dir_all(&f.d).unwrap();
}

#[test]
fn an_expected_resync_must_repair_a_drift() {
    let f = Fake::new("resync");
    let host = writes(SAME, "");
    let drifted: &[(u64, u32, u64)] = &[(1, 1, 10), (2, 2, 99), (3, 3, 30)];
    let case = |join_steps: &[(u64, u32, u64)], log: &str| {
        f.pair((&host, "expect resync"), (&writes(join_steps, log), ""));
        f.run().unwrap()
    };
    let resynced = |at: u32| format!("[mp] resynced at step {at}: 1 bytes differed");
    assert!(case(drifted, &resynced(3)), "drift at counter 2, repaired at 3");
    assert!(!case(drifted, ""), "no resync");
    assert!(!case(SAME, &resynced(3)), "no drift to repair");
    assert!(!case(drifted, &resynced(2)), "still drifting at the resync");
    assert!(!case(drifted, &resynced(9)), "nothing after the resync");
    std::fs::remove_dir_all(&f.d).unwrap();
}

#[test]
fn an_expected_refusal_needs_the_message_and_no_game() {
    let f = Fake::new("refused");
    let refusal = format!("[net] cannot join: {}: another build", rl_hybrid::net::REFUSED);
    let case = |host: &[(u64, u32, u64)], join: &[(u64, u32, u64)], log: &str| {
        f.pair((&writes(host, ""), "expect refused"), (&writes(join, log), ""));
        f.run().unwrap()
    };
    assert!(case(SAME, &[], &refusal));
    assert!(!case(SAME, &[], "timed out"));
    assert!(!case(SAME, SAME, &refusal), "a game started");
    std::fs::remove_dir_all(&f.d).unwrap();
}

#[test]
fn user_copies_are_the_installed_files_with_the_last_byte_changed() {
    let mut f = Fake::new("usercopy");
    let good = writes(SAME, "");
    f.pair((&good, ""), (&good, "user-copy WORLD/NET/A.NET\nmod-copy WORLD/NET/A.NET"));
    // Without an install the joiner cannot start; the host that did is stopped.
    f.o.timeout = 600;
    assert!(f.run().unwrap_err().to_string().contains("RL_INSTALL"));
    let install = f.d.join("install");
    std::fs::create_dir_all(install.join("WORLD/NET")).unwrap();
    f.env.install = Some(install.clone());
    assert!(f.run().unwrap_err().to_string().contains("A.NET"), "the file is missing");
    std::fs::write(install.join("WORLD/NET/A.NET"), [1, 2, 3]).unwrap();
    assert!(f.run().unwrap());
    assert_eq!(std::fs::read(f.o.work.join("p/join/user/WORLD/NET/A.NET")).unwrap(), [1, 2, 0xfc]);
    assert_eq!(std::fs::read(f.o.work.join("p/join/user/mods/pair/WORLD/NET/A.NET")).unwrap(), [1, 2, 0xfc]);
    assert!(!f.o.work.join("p/host/user/WORLD").exists() && !f.o.work.join("p/host/user/mods").exists());
    assert_eq!(std::fs::read(install.join("WORLD/NET/A.NET")).unwrap(), [1, 2, 3]);
    std::fs::remove_dir_all(&f.d).unwrap();
}

#[test]
fn a_pair_needs_its_scripts_and_the_disc() {
    let mut f = Fake::new("missing");
    assert!(f.run().unwrap_err().to_string().contains("p.host.script"));
    f.pair(("true", "env PATH=1"), ("true", ""));
    let e = f.run().unwrap_err().to_string();
    assert!(e.contains("p.host.script") && e.contains("may be set"), "{e}");
    f.pair(("true", ""), ("true", ""));
    f.env.disc = f.d.join("nodisc");
    assert!(f.run().unwrap_err().to_string().contains("no WORLD"));
    std::fs::remove_dir_all(&f.d).unwrap();
}

#[test]
fn a_copy_gets_a_private_loopback_network_and_its_own_settings() {
    let s = Script::parse("args --skip-intro\nticks 7\n1t:quit\n").unwrap();
    let x = split_extra("env RL_MP_CHECK_EVERY=5\nenv RL_RULES=fixed").unwrap().1;
    let o = PairOpts {
        scenarios: "s".into(),
        work: "w".into(),
        dumps: "3,4".into(),
        timeout: 1,
        name: "p".into(),
        line: Default::default(),
    };
    let c = command(Path::new("game"), (&s, &x), Path::new("/run/host"), 4242, &o);
    assert_eq!(c.get_program(), "game");
    assert_eq!(c.get_args().collect::<Vec<_>>(), ["--skip-intro"]);
    let env: BTreeMap<_, _> =
        c.get_envs().map(|(k, v)| (k.to_str().unwrap(), v.map(|v| v.to_str().unwrap()))).collect();
    for (k, v) in [
        ("RL_HEADLESS", "1"),
        ("RL_USERDIR", "/run/host/user"),
        ("RL_SCRIPT", "1t:quit"),
        ("RL_TICKS", "7"),
        ("RL_LOCKSTEP", "1"),
        ("RL_MP_NET", "1"),
        ("RL_NET_LOOPBACK", "1"),
        ("RL_NO_UPNP", "1"),
        ("RL_NET_PORT", "4242"),
        ("RL_REALTIME", "1"),
        ("RL_MP_TRACE", "/run/host"),
        ("RL_MP_DUMPS", "3,4"),
        ("RL_MP_CHECK_EVERY", "5"),
        ("RL_RULES", "fixed"),
    ] {
        assert_eq!(env.get(k), Some(&Some(v)), "{k}");
    }
    // Nothing of the caller's recording or multiplayer settings reaches a copy.
    for k in [
        "RL_RECORD",
        "RL_REPLAY",
        "RL_HASHES",
        "RL_EXPECT_HASHES",
        "RL_STATE_DUMP",
        "RL_SCREEN_DUMP",
        "RL_JOIN",
        "RL_RELAY",
        "RL_MP_SEEDS",
        "RL_MP_RESYNC",
        "RL_NET_BUILD",
        "RL_MODS",
    ] {
        assert_eq!(env.get(k), Some(&None), "{k}");
    }
    let c = command(Path::new("game"), (&s, &Extra::default()), Path::new("/run/host"), 1, &o);
    let every = c.get_envs().find(|e| e.0 == "RL_MP_CHECK_EVERY").unwrap().1;
    assert_eq!(every.unwrap(), "1", "every step is compared unless the script says otherwise");
}

#[test]
fn a_port_is_free_for_tcp_and_udp() {
    let both = |p| {
        let (t, u) = (TcpListener::bind((Ipv4Addr::LOCALHOST, p)), UdpSocket::bind((Ipv4Addr::LOCALHOST, p)));
        p != 0 && t.is_ok() && u.is_ok()
    };
    // Another program can take the port before we do: one of a few must do.
    assert!((0..5).any(|_| both(Port::take().unwrap().number)));
}

#[test]
fn dumps_differ_in_shared_and_local_bytes() {
    let d = tmp("diff");
    let local = rl_game::layout::multiplayer::LOCAL_STATE[0].addr;
    assert_eq!(local, 0x49_6204);
    assert!(local_name(local).unwrap().starts_with("input:"));
    assert_eq!(local_name(local + 9), local_name(local));
    assert_eq!(local_name(local - 1), None);
    let write = |n: &str, r: &[(u32, Vec<u8>)]| {
        std::fs::write(d.join(n), dump(r)).unwrap();
        d.join(n)
    };
    let changed = |len: usize, at: &[usize]| {
        let mut v = vec![0u8; len];
        at.iter().for_each(|&i| v[i] = 1);
        v
    };
    let diff = |a: &[(u32, Vec<u8>)], b: &[(u32, Vec<u8>)]| {
        diff_files(&write("state-5.bin", a), &write("other.bin", b), &[], 40).unwrap()
    };
    let zero = |len| vec![(0x60_0000, vec![0u8; len])];
    // Close differences are one range, distant ones two.
    assert_eq!(diff(&zero(64), &[(0x60_0000, changed(64, &[0, 17]))]), 1);
    assert_eq!(diff(&zero(64), &[(0x60_0000, changed(64, &[0, 18]))]), 2);
    // Local bytes are not shared.
    assert_eq!(diff(&[(local, vec![0; 4])], &[(local, vec![1; 4])]), 0);
    // A block of one side only is one shared range.
    assert_eq!(diff(&zero(4), &[]), 1);
    assert_eq!(diff(&[], &zero(4)), 1);
    assert_eq!(diff(&[(local, vec![0; 4])], &[]), 0);
    // Heap ranges listed as local beside the dump.
    let heap = |at: usize| vec![(0x1000_0000, changed(64, &[at]))];
    std::fs::write(d.join("local-5.txt"), "10000008 10000010\nbad\n").unwrap();
    assert_eq!(diff(&[(0x1000_0000, vec![0; 64])], &heap(8)), 0);
    assert_eq!(diff(&[(0x1000_0000, vec![0; 64])], &heap(16)), 1);
    // More ranges than are printed still count.
    let a = write("state-6.bin", &zero(200));
    let b = write("b.bin", &[(0x60_0000, changed(200, &[0, 50, 100])), (local, vec![1])]);
    assert_eq!(diff_files(&a, &b, &[], 1).unwrap(), 3);
    assert!(diff_files(&a, &d.join("none"), &[], 1).unwrap_err().to_string().contains("none"));
    std::fs::write(d.join("junk"), "junk").unwrap();
    assert!(diff_files(&d.join("junk"), &b, &[], 1).unwrap_err().to_string().contains("not a state dump"));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn two_runs_are_compared_side_by_side() {
    let d = tmp("compare");
    let write = |run: &str, side: &str, steps: &[(u64, u32, u64)]| {
        std::fs::create_dir_all(d.join(run).join(side)).unwrap();
        std::fs::write(d.join(run).join(side).join("trace.txt"), trace(steps)).unwrap();
    };
    let compare = || cmd_mp_compare(&d.join("a"), &d.join("b"));
    for run in ["a", "b"] {
        write(run, "host", SAME);
        write(run, "join", SAME);
    }
    assert!(compare().unwrap());
    for side in ["host", "join"] {
        write("b", side, &[(1, 1, 10), (2, 2, 0)]);
        assert!(!compare().unwrap(), "{side} differs");
        write("b", side, &[(7, 7, 10)]);
        assert!(!compare().unwrap(), "{side} has no common step");
        write("b", side, SAME);
    }
    assert!(cmd_mp_compare(&d.join("a"), &d.join("none")).is_err());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_host_that_is_to_refuse_stays_for_a_late_joiner() {
    let mut s = Script::parse("args x\nticks 500\n1t:click:3,4\n401t:quit\n").unwrap();
    stay_longer(&mut s, 1200);
    assert_eq!((s.steps.as_str(), s.ticks), ("1t:click:3,4;1601t:quit", 1700));
}

#[test]
fn the_report_says_how_far_ahead_commands_went() {
    let log = "\
[mp] game start (host): seeds 0x1 0x2, map A 00, computer clans 0x0, commands 2 ahead
[mp] commands 5 ahead instead of 2
[mp] 5 orders run, 66.0 ms after the click, at most 70.0 ms; 2 ahead; waited 0.1 s in all
[mp] 10 orders run, 99.0 ms after the click, at most 170.0 ms; 5 ahead; waited 0.2 s in all
";
    let got = ahead_lines(log);
    assert_eq!(got[..2], ["commands 2 ahead", "commands 5 ahead instead of 2"]);
    assert_eq!(got.len(), 3);
    assert!(got[2].starts_with("10 orders run, 99.0 ms"));
    assert!(ahead_lines("[mp] nothing of it").is_empty());
}

/// A pair's port stays its own though nobody listens on it yet: else another pair's joiner finds the wrong host.
#[test]
fn no_two_pairs_get_the_same_port() {
    let held: Vec<Port> = (0..20).map(|_| Port::take().unwrap()).collect();
    let mut numbers: Vec<u16> = held.iter().map(|p| p.number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), 20);
}
