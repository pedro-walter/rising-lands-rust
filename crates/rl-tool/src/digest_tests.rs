//! `digest` on made-up dumps and digest files, and with two stand-in games
//! ([`with_fake_games`], called by the one test that sets the environment).

use super::*;
use std::fs;

/// A state dump with the RNG seed `seed`, and `extra` at a hole of the table (0x4e2070).
fn dump(seed: u32, extra: u8) -> Vec<u8> {
    let mut d = b"RLSD1".to_vec();
    for (lo, hi) in [(0x494000u32, 0x499800u32), (0x49a000, 0x522400), (0x523000, 0x523e00), (0x52d000, 0x52d600)] {
        let mut b = vec![0u8; (hi - lo) as usize];
        if lo == 0x494000 {
            b[0x3164..0x3168].copy_from_slice(&seed.to_le_bytes());
        } else if lo == 0x49a000 {
            b[0x48070] = extra;
        }
        d.extend(lo.to_le_bytes());
        d.extend((hi - lo).to_le_bytes());
        d.extend(b);
    }
    d
}

/// A digest file of `frames`: each owner's digest is the frame's number, but the RNG's, given.
fn digest_file(rng: &[u32]) -> String {
    let mut t = header() + "\n";
    for (i, r) in rng.iter().enumerate() {
        let line: Vec<String> =
            Owner::ALL.iter().map(|o| if *o == Owner::Rng { *r } else { i as u32 }.to_string()).collect();
        t += &(line.join(" ") + "\n");
    }
    t
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rl-tool-digest-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn two_dumps_or_digest_files_are_compared() {
    let d = scratch("diff");
    let file = |n: &str, b: &[u8]| {
        fs::write(d.join(n), b).unwrap();
        d.join(n).display().to_string()
    };
    let (a, b) = (file("a", &dump(1, 0)), file("b", &dump(2, 0)));
    assert!(cmd(&args(&["--diff", &a, &a])).unwrap());
    assert!(!cmd(&args(&["--diff", &a, &b])).unwrap());
    let (x, y) = (file("x", digest_file(&[1, 2]).as_bytes()), file("y", digest_file(&[1, 3]).as_bytes()));
    assert!(cmd(&args(&["--diff", &x, &x])).unwrap());
    assert!(!cmd(&args(&["--diff", &x, &y])).unwrap());
    assert!(cmd(&args(&["--diff", &x, &d.join("none").display().to_string()])).is_err());
    assert!(cmd(&args(&["--diff", &x, &a])).is_err(), "a digest file and a dump");
    // The fields cover all of the image but the known holes: nothing reaches outside.
    assert!(cmd(&args(&["--cover", &a, &b])).unwrap());
    // Half of the state gone: fields lie outside.
    let short = file("short", &dump(1, 0)[..5 + 8 + 0x5800]);
    assert!(!cmd(&args(&["--cover", &short])).unwrap());
    assert!(cmd(&args(&["--cover", &x])).is_err());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_comparison_reads_owner_first() {
    let c = |x: &[u8], y: &[u8]| compare(&Dump::parse(x).unwrap(), &Dump::parse(y).unwrap());
    let g = replay::parse_globals("h\n0x4e2070,0x10,hole\n");
    let (a, b) = (dump(1, 0), dump(0x201, 7));
    let t = describe(&c(&a, &b), false, &g);
    let lines: Vec<&str> = t.lines().map(str::trim).collect();
    assert_eq!(lines[0], "differ: rng");
    assert_eq!(lines[1], "rng.seed: 1 bytes, first at +0x1: 00 00 00 -> 02 00 00");
    assert_eq!(lines[2], "no field: 0x4e2070 +1 hole+0x0");
    assert_eq!(describe(&c(&a, &a), true, &g).trim(), "identical");
    assert!(describe(&c(&a, &a), false, &g).contains("only addresses"));
    let many =
        Comparison { rest: (0..50).map(|i| (i * 100, i * 100 + 1)).collect(), moved: true, ..Default::default() };
    let t = describe(&many, false, &g);
    assert!(t.contains("10 more ranges") && t.contains("other addresses"), "{t}");
}

#[test]
fn digest_files_give_the_first_frame_and_its_owners() {
    let read = |t: &str| Digests::parse(t).unwrap();
    let a = read(&digest_file(&[1, 2, 3]));
    assert_eq!(a.first_difference(&a), None);
    assert_eq!(a.first_difference(&read(&digest_file(&[1, 5, 6]))), Some((2, "rng differ".into())));
    let short = a.first_difference(&read(&digest_file(&[1]))).unwrap();
    assert_eq!(short, (2, "one run ended (3 and 1 frames)".into()));
    // The C library's digest holds addresses: it does not count.
    let mut moved = read(&digest_file(&[1, 2, 3]));
    moved.frames[0][Owner::Runtime as usize] = "f".into();
    assert_eq!(a.first_difference(&moved), None);
    assert!(Digests::parse("rl-digest 1 rng\n").is_err(), "other subsystems");
    assert!(Digests::parse(&(header() + "\n1 2\n")).is_err());
}

#[test]
fn a_recording_is_cut_and_options_are_checked() {
    assert_eq!(cut("rl-record 1\n3.0 key 1 1\nend 90\n", 7), "rl-record 1\n3.0 key 1 1\nend 7\n");
    assert!(cmd(&[]).unwrap_err().to_string().contains("name a scenario"));
    assert!(cmd(&args(&["--nope"])).unwrap_err().to_string().contains("--nope"));
    assert!(cmd(&args(&["--base"])).is_err());
    let e = cmd(&args(&["--frames", "--base", "x", "--work", "w", "--scenarios", "/nonexistent", "n"])).unwrap_err();
    assert!(e.to_string().contains("/nonexistent"), "{e}");
}

/// Two games that write what the files in their folder say; `d` is a scratch folder, and the
/// environment names a disc.
#[cfg(unix)]
pub(crate) fn with_fake_games(d: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let d = d.join("digest");
    let sc = d.join("sc");
    fs::create_dir_all(&sc).unwrap();
    fs::write(sc.join("s.rec"), "rl-record 1\nend 2\n").unwrap();
    fs::write(sc.join("s.hashes"), "1 a\n2 a\n").unwrap();
    let game = |name: &str, hashes: &str, digests: &[u32], seed: u32| -> PathBuf {
        let g = d.join(name);
        fs::create_dir_all(&g).unwrap();
        fs::write(g.join("hashes"), hashes).unwrap();
        fs::write(g.join("digest"), digest_file(digests)).unwrap();
        fs::write(g.join("dump"), dump(seed, 0)).unwrap();
        let g = g.display();
        let p = d.join(format!("{name}.sh"));
        let body = format!(
            "#!/bin/sh\n\
             [ -n \"$RL_HASHES\" ] && cp {g}/hashes \"$RL_HASHES\"\n\
             [ -n \"$RL_DIGEST\" ] && cp {g}/digest \"$RL_DIGEST\"\n\
             [ -n \"$RL_STATE_DUMP\" ] && cp {g}/dump \"${{RL_STATE_DUMP#*:}}\"\n\
             exit 0\n"
        );
        fs::write(&p, body).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    let base = game("base", "1 a\n2 a\n", &[1, 2], 1);
    let good = game("good", "1 a\n2 a\n", &[1, 2], 1);
    let bad = game("bad", "1 a\n3 a\n", &[1, 3], 2);
    let o = Opts::new(sc, d.join("work"), 1);
    for frames in [false, true] {
        assert!(scenario(&o, "s", Some(&good), &base, frames, &[]).unwrap());
        assert!(!scenario(&o, "s", Some(&bad), &base, frames, &[]).unwrap());
        // The dumps are of the frame that differs.
        assert_eq!(fs::read_to_string(d.join("work/s/cut.rec")).unwrap(), "rl-record 1\nend 2\n");
        assert_eq!(fs::read(d.join("work/s/now.bin")).unwrap(), dump(2, 0));
    }
    let e = scenario(&o, "s", Some(&bad), &d.join("nogame"), false, &[]).unwrap_err().to_string();
    assert!(e.contains("RL_BASE_BIN"), "{e}");
}
