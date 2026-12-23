//! `rl-tool record`, `replay` and `audio-hash` (P2-06, `rl_hybrid::lockstep`, `scenarios/README.md`).
//!
//! A scenario is `scenarios/<name>.script` (launch flags, length and the scripted input), the
//! recording made from it (`<name>.rec`: input events by frame, no game data) and the state and
//! screen hashes of every frame (`<name>.hashes`, `<state> <screen>` per line). Each run uses a fresh user directory under the work
//! directory (`local/replay` by default), so saved games and options of the player never leak in.
//!
//! Beside them, the picture and the save files each run leaves are checked ([`crate::observe`]).
//!
//! The committed recordings and hashes were made by the original exe in the emulator (git tag
//! `emu-final`, `docs/ORACLE.md`): `record` never writes over one.

use crate::Res;
use crate::audio;
use crate::difftest::game_bin;
use crate::profile;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A parsed `scenarios/<name>.script`.
#[derive(Debug, Default, PartialEq)]
pub struct Script {
    pub args: Vec<String>,
    pub ticks: u64,
    /// `rl-platform` script steps joined with `;`.
    pub steps: String,
    /// `rules fixed` or `rules fixed-no-c40`: record under these rules (P6-14, P6-40).
    pub fixed: Option<String>,
}

impl Script {
    /// Lines: `args <flags>`, `ticks <n>`, `rules original|fixed|fixed-no-c40`, `#` comments, and one script step per line.
    pub fn parse(text: &str) -> Res<Script> {
        let mut s = Script::default();
        let mut steps = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if let Some(a) = line.strip_prefix("args ") {
                s.args = a.split_whitespace().map(String::from).collect();
            } else if let Some(r) = line.strip_prefix("rules ") {
                s.fixed = profile::is_fixed_name(r.trim())?.then(|| r.trim().to_string());
            } else if let Some(t) = line.strip_prefix("ticks ") {
                s.ticks = t.trim().parse().map_err(|_| format!("bad ticks `{t}`"))?;
            } else {
                steps.push(line);
            }
        }
        if s.ticks == 0 {
            return Err("the script needs `ticks <n>`".into());
        }
        s.steps = steps.join(";");
        Ok(s)
    }
}

/// Scenario names in `dir` that have a file with extension `ext`, sorted.
pub fn scenario_names(dir: &Path, ext: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.extension()? == ext).then(|| p.file_stem()?.to_str().map(String::from))?
        })
        .collect();
    v.sort();
    v
}

pub(crate) fn pick(dir: &Path, ext: &str, which: &[String]) -> Res<Vec<String>> {
    let all = scenario_names(dir, ext);
    if which.is_empty() || which.iter().any(|w| w == "all") {
        if all.is_empty() {
            return Err(format!("no *.{ext} in {}", dir.display()).into());
        }
        return Ok(all);
    }
    for w in which {
        if !all.contains(w) {
            return Err(format!("no scenario `{w}` in {} (have: {})", dir.display(), all.join(", ")).into());
        }
    }
    Ok(which.to_vec())
}

/// Common options of the three commands.
#[derive(Clone, Debug)]
pub struct Opts {
    pub scenarios: PathBuf,
    pub work: PathBuf,
    pub jobs: usize,
}

impl Opts {
    pub fn new(scenarios: PathBuf, work: PathBuf, jobs: usize) -> Opts {
        Opts { scenarios, work, jobs }
    }
}

/// One headless run of the game.
#[derive(Clone, Debug, Default)]
struct Run {
    /// The game to run; `None`: the one of this build.
    bin: Option<PathBuf>,
    args: Vec<String>,
    env: Vec<(String, String)>,
    user: PathBuf,
}

impl Run {
    fn exec(&self) -> Res {
        // The mission maps (`WORLD/`) are only on the disc. Without them the game still starts
        // and then faults when the mission begins (frame 307 of `m01-5min`), which looks like
        // a divergence. The game falls back to `./original` like this does.
        let disc = std::env::var_os("RL_DISC").map_or_else(|| PathBuf::from("original"), PathBuf::from);
        if !["WORLD", "World", "world"].iter().any(|w| disc.join(w).is_dir()) {
            return Err(format!("no WORLD folder in the disc root {}: set RL_DISC", disc.display()).into());
        }
        if self.user.exists() {
            std::fs::remove_dir_all(&self.user)?;
        }
        std::fs::create_dir_all(&self.user)?;
        let mut c = Command::new(match &self.bin {
            Some(b) => b.clone(),
            None => game_bin()?,
        });
        c.args(&self.args).env("RL_HEADLESS", "1").env("RL_USERDIR", &self.user);
        for k in [
            "RL_SCRIPT",
            "RL_RECORD",
            "RL_REPLAY",
            "RL_HASHES",
            "RL_EXPECT_HASHES",
            "RL_STATE_DUMP",
            "RL_SCREEN_DUMP",
            "RL_AUDIO_HASH",
            "RL_PIXEL_HASHES",
            "RL_PIXEL_BLOCK",
            "RL_DIGEST",
            // The two-copy harness (MP-01): a replay never opens a socket.
            "RL_MP_NET",
            "RL_MP_TRACE",
            "RL_MP_DUMPS",
            "RL_NET_LOOPBACK",
            "RL_NET_PORT",
            // The original rules, unless the script or the recording asks for `fixed` (`env`).
            "RL_RULES",
            "RL_BRIDGE_CHECK",
            // Nor the features of a player's run (P6-42, P6-43).
            "RL_PLAYER_FEATURES",
            // Nor the player's mods, which a replay ignores anyway (P6-45).
            "RL_MODS",
        ] {
            c.env_remove(k);
        }
        for (k, v) in &self.env {
            c.env(k, v);
        }
        let out = c.output()?;
        // The game's log (debug console answers, replay warnings) next to the user directory.
        std::fs::write(self.user.with_extension("log"), &out.stderr)?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let tail: Vec<&str> = err.lines().rev().take(5).collect();
            return Err(format!("game run failed ({}): {}", out.status, tail.join(" | ")).into());
        }
        Ok(())
    }
}

/// Runs `f` over `items` on up to `jobs` threads, keeping the order. Each thread takes the
/// next item as soon as it is free.
pub(crate) fn par_map<T: Sync, R: Send>(items: &[T], jobs: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let order: Vec<usize> = (0..items.len()).collect();
    par_map_in(items, &order, jobs, f)
}

/// [`par_map`], starting the items with the largest `cost` first so that a long one does not
/// start last and keep one thread busy after the others are done. The results stay in `items`'
/// order.
pub(crate) fn par_map_costly_first<T: Sync, R: Send>(
    items: &[T],
    jobs: usize,
    cost: impl Fn(&T) -> u64,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    // Stable: equal costs keep their order.
    order.sort_by_key(|&i| std::cmp::Reverse(cost(&items[i])));
    par_map_in(items, &order, jobs, f)
}

/// Runs `f` over `items`, starting them in `order` (a permutation of their indices).
fn par_map_in<T: Sync, R: Send>(items: &[T], order: &[usize], jobs: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1).min(items.len()) {
            s.spawn(|| {
                while let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let r = f(&items[i]);
                    out.lock().expect("worker panicked")[i] = Some(r);
                }
            });
        }
    });
    out.into_inner().expect("worker panicked").into_iter().map(|r| r.expect("item not run")).collect()
}

/// Parallel runs by default: one per core.
pub fn default_jobs() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

/// What a replay of scenario `name` costs, roughly: its recorded frames (the size of its hashes).
pub(crate) fn scenario_cost(o: &Opts, name: &str) -> u64 {
    std::fs::metadata(o.scenarios.join(format!("{name}.hashes"))).map_or(0, |m| m.len())
}

/// One line of a hashes file: the state hash and the screen hash (`rl_hybrid::lockstep::FrameHash`).
pub type Frame = (u64, u64);

pub(crate) fn read_hashes(p: &Path) -> Res<Vec<Frame>> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    t.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let w: Vec<Option<u64>> = l.split_whitespace().map(|w| u64::from_str_radix(w, 16).ok()).collect();
            match w[..] {
                [Some(a), Some(b)] => Ok((a, b)),
                _ => Err(format!("{}: bad hash line `{l}` (want `<state> <screen>`)", p.display()).into()),
            }
        })
        .collect()
}

/// The first frame (1-based) whose hashes differ, or where one list ends early.
pub fn first_divergence<T: PartialEq>(a: &[T], b: &[T]) -> Option<u64> {
    let i = a.iter().zip(b).position(|(x, y)| x != y).or((a.len() != b.len()).then(|| a.len().min(b.len())))?;
    Some(i as u64 + 1)
}

/// What differs at frame `f` (1-based): `state`, `screen`, `state and screen`, or `length` when
/// one run ended earlier.
pub fn what_differs(a: &[Frame], b: &[Frame], f: u64) -> &'static str {
    match (a.get(f as usize - 1), b.get(f as usize - 1)) {
        (Some(x), Some(y)) => match (x.0 != y.0, x.1 != y.1) {
            (true, true) => "state and screen",
            (true, false) => "state",
            (false, true) => "screen",
            (false, false) => "nothing",
        },
        _ => "length",
    }
}

/// `rl-tool record NAME...`: plays `scenarios/NAME.script` and writes `NAME.rec` and
/// `NAME.hashes` next to it. A new scenario only: one that has either file is refused, since what
/// the ports do now would take the place of what the original did.
pub fn cmd_record(o: &Opts, which: &[String]) -> Res {
    let names = pick(&o.scenarios, "script", which)?;
    let runs: Vec<(String, Run)> = names
        .iter()
        .map(|n| {
            let s = Script::parse(&std::fs::read_to_string(o.scenarios.join(format!("{n}.script")))?)
                .map_err(|e| format!("{n}.script: {e}"))?;
            let [rec, hashes, audio] = ["rec", "hashes", "audio"].map(|x| o.scenarios.join(format!("{n}.{x}")));
            if let Some(f) = [&rec, &hashes, &audio].into_iter().find(|f| f.exists()) {
                return Err(format!("{n}: {} exists and is not written over", f.display()).into());
            }
            crate::observe::refuse_existing(o, n)?;
            let mut env = vec![
                crate::observe::record_env(o, n),
                ("RL_TICKS".into(), s.ticks.to_string()),
                ("RL_SCRIPT".into(), s.steps.clone()),
                ("RL_RECORD".into(), rec.display().to_string()),
                ("RL_HASHES".into(), hashes.display().to_string()),
                ("RL_AUDIO_HASH".into(), audio.display().to_string()),
            ];
            if let Some(rules) = s.fixed {
                env.push(("RL_RULES".into(), rules));
            }
            Ok((n.clone(), Run { bin: None, args: s.args, env, user: o.work.join(n).join("record") }))
        })
        .collect::<Res<Vec<_>>>()?;
    let res = par_map(&runs, o.jobs, |(n, r)| {
        eprintln!("record: {n}");
        r.exec().map_err(|e| e.to_string())
    });
    for ((n, _), r) in runs.iter().zip(res) {
        r.map_err(|e| format!("{n}: {e}"))?;
        crate::observe::record_saves(o, n, &o.work.join(n).join("record"))?;
        let frames = read_hashes(&o.scenarios.join(format!("{n}.hashes")))?.len();
        println!("{n}: recorded {frames} frames");
    }
    Ok(())
}

/// Prints how run `tag` of scenario `n` (hashes `got`) compares with `n.hashes`; returns
/// whether it matched (or there was nothing to compare).
pub(crate) fn check_run(o: &Opts, n: &str, tag: &str, got: &[Frame]) -> bool {
    check_run_timed(o, n, tag, got, None)
}

/// [`check_run`], with the run's wall time (seconds) at the end of the line.
pub(crate) fn check_run_timed(o: &Opts, n: &str, tag: &str, got: &[Frame], secs: Option<f64>) -> bool {
    let time = secs.map_or(String::new(), |s| format!(" ({s:.1} s)"));
    let mut same = true;
    match read_hashes(&o.scenarios.join(format!("{n}.hashes"))).ok() {
        Some(w) => match first_divergence(&w, got) {
            None => println!("{n} [{tag}]: {} frames identical to {n}.hashes{}{time}", got.len(), profile::label(o, n)),
            Some(f) => {
                let what = what_differs(&w, got, f);
                println!("{n} [{tag}]: DIVERGES from {n}.hashes at frame {f} ({what}){time}");
                same = false;
            }
        },
        None => println!("{n} [{tag}]: {} frames (no {n}.hashes to compare){time}", got.len()),
    }
    crate::observe::check(o, n, tag) && same
}

/// Replays `rec`, returning the per-frame hashes.
pub(crate) fn replay_run(o: &Opts, name: &str, rec: &Path, tag: &str, extra: &[(String, String)]) -> Res<Vec<Frame>> {
    replay_with(None, o, name, rec, tag, extra)
}

/// [`replay_run`] with the game binary `bin` (`None`: this build's).
pub(crate) fn replay_with(
    bin: Option<&Path>,
    o: &Opts,
    name: &str,
    rec: &Path,
    tag: &str,
    extra: &[(String, String)],
) -> Res<Vec<Frame>> {
    let dir = o.work.join(name);
    let hashes = dir.join(format!("{tag}.hashes"));
    let mut env = vec![
        ("RL_REPLAY".into(), rec.display().to_string()),
        ("RL_HASHES".into(), hashes.display().to_string()),
        // A safety net only: the replay stops at the recording's last frame.
        ("RL_TICKS".into(), "1000000".into()),
    ];
    env.extend(extra.iter().cloned());
    if profile::is_fixed(rec) {
        env.push(profile::fixed_env(rec));
    }
    env.push(crate::observe::run_env(&dir, tag)?);
    // The second run looks for mistakes at the bridge as well (`docs/BRIDGE.md`): its hashes are the same.
    if tag == "run1" {
        env.push(("RL_BRIDGE_CHECK".into(), "1".into()));
    }
    let bin = bin.map(Path::to_path_buf);
    Run { bin, args: Vec::new(), env, user: dir.join(format!("user-{tag}")) }.exec()?;
    read_hashes(&hashes)
}

/// A global of `inventory/globals.csv`.
#[derive(Clone, Debug, PartialEq)]
pub struct Global {
    pub addr: u32,
    pub size: u32,
    pub name: String,
}

/// `addr,size,name,...` rows; a missing size counts as 4 bytes.
pub fn parse_globals(text: &str) -> Vec<Global> {
    let mut v: Vec<Global> = text
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split(',');
            let addr = u32::from_str_radix(f.next()?.trim().trim_start_matches("0x"), 16).ok()?;
            let size = f.next()?.trim();
            let size = u32::from_str_radix(size.trim_start_matches("0x"), 16).unwrap_or(4).max(1);
            Some(Global { addr, size, name: f.next()?.trim().to_string() })
        })
        .collect();
    v.sort_by_key(|g| g.addr);
    v
}

/// Changed byte ranges between two state dumps, as `(addr, len, range start)`: differences
/// less than 16 bytes apart are merged. Ranges present in only one dump are reported whole.
pub fn diff_dumps(a: &[(u32, Vec<u8>)], b: &[(u32, Vec<u8>)]) -> Vec<(u32, u32, u32)> {
    let bm: HashMap<u32, &Vec<u8>> = b.iter().map(|(k, v)| (*k, v)).collect();
    let am: HashMap<u32, &Vec<u8>> = a.iter().map(|(k, v)| (*k, v)).collect();
    let mut out = Vec::new();
    for (start, x) in a {
        let Some(y) = bm.get(start) else {
            out.push((*start, x.len() as u32, *start));
            continue;
        };
        let n = x.len().max(y.len());
        let mut cur: Option<(usize, usize)> = None;
        for i in 0..n {
            if x.get(i) != y.get(i) {
                cur = match cur {
                    Some((lo, hi)) if i - hi <= 16 => Some((lo, i)),
                    Some((lo, hi)) => {
                        out.push((start + lo as u32, (hi - lo + 1) as u32, *start));
                        Some((i, i))
                    }
                    None => Some((i, i)),
                };
            }
        }
        if let Some((lo, hi)) = cur {
            out.push((start + lo as u32, (hi - lo + 1) as u32, *start));
        }
    }
    for (start, y) in b {
        if !am.contains_key(start) {
            out.push((*start, y.len() as u32, *start));
        }
    }
    out.sort_unstable();
    out
}

/// A name for `addr`: the global that holds it, else the nearest one before it in the image,
/// else the heap block (`range` is the dump range it came from).
pub fn annotate(globals: &[Global], addr: u32, range: u32) -> String {
    if addr >= rl_mem::HEAP_BASE {
        return format!("heap block {range:#x}+{:#x}", addr - range);
    }
    let before = globals.iter().rev().find(|g| g.addr <= addr);
    match before {
        Some(g) if addr < g.addr + g.size => format!("{}+{:#x}", g.name, addr - g.addr),
        Some(g) if addr - g.addr < 0x1000 => format!("after {} ({}+{:#x})", g.name, g.name, addr - g.addr),
        _ => "(no global)".into(),
    }
}

/// `rl-tool replay`: every scenario against its committed hashes, `twice` to see that two runs
/// agree. Returns whether everything replayed identically.
pub fn cmd_replay(o: &Opts, which: &[String], twice: bool) -> Res<bool> {
    let names = pick(&o.scenarios, "rec", which)?;
    let rounds = if twice { 2 } else { 1 };
    let jobs: Vec<(String, String)> =
        names.iter().flat_map(|n| (0..rounds).map(move |i| (n.clone(), format!("run{i}")))).collect();
    let got = par_map_costly_first(
        &jobs,
        o.jobs,
        |(n, _)| scenario_cost(o, n),
        |(n, t)| {
            let rec = o.scenarios.join(format!("{n}.rec"));
            let start = std::time::Instant::now();
            let r = replay_run(o, n, &rec, t, &[audio::env(o, n, t)]).map_err(|e| e.to_string());
            r.map(|g| (g, start.elapsed().as_secs_f64()))
        },
    );
    let mut ok = true;
    for ((n, t), g) in jobs.iter().zip(got) {
        let (g, secs) = g.map_err(|e| format!("{n}: {e}"))?;
        ok &= check_run_timed(o, n, t, &g, Some(secs));
        ok &= audio::check(o, n, t);
    }
    Ok(ok)
}

/// An audio hash file (`RL_AUDIO_HASH`): the hash and the peak sample of each tick.
pub fn parse_audio(text: &str) -> Vec<Frame> {
    text.lines()
        .filter_map(|l| {
            let (h, peak) = l.split_once(' ')?;
            Some((u64::from_str_radix(h, 16).ok()?, peak.parse().ok()?))
        })
        .collect()
}

/// `rl-tool audio-hash NAME...`: replays each scenario twice and compares what the mixer played,
/// tick by tick (`RL_AUDIO_HASH`). The files stay in the work directory, so that a change can also
/// be compared with a run made before it. Returns whether all agree.
pub fn cmd_audio_hash(o: &Opts, which: &[String]) -> Res<bool> {
    let names = pick(&o.scenarios, "rec", which)?;
    let runs: Vec<(&String, &str)> = names.iter().flat_map(|n| [(n, "audio-a"), (n, "audio-b")]).collect();
    let res = par_map_costly_first(
        &runs,
        o.jobs,
        |(n, _)| scenario_cost(o, n),
        |(n, tag)| {
            let out = std::path::absolute(o.work.join(n).join(format!("{tag}.txt"))).map_err(|e| e.to_string())?;
            let rec = o.scenarios.join(format!("{n}.rec"));
            let extra = [("RL_AUDIO_HASH".to_string(), out.display().to_string())];
            replay_run(o, n, &rec, tag, &extra).map_err(|e| e.to_string())?;
            std::fs::read_to_string(&out).map(|t| parse_audio(&t)).map_err(|e| format!("{}: {e}", out.display()))
        },
    );
    let mut same = true;
    let mut heard = 0;
    for (n, pair) in names.iter().zip(res.chunks(2)) {
        let [a, b] = pair else { unreachable!("two runs a scenario") };
        let (a, b) = match (a, b) {
            (Ok(a), Ok(b)) if !a.is_empty() => (a, b),
            (Ok(_), Ok(_)) => return Err(format!("{n}: no audio hash written").into()),
            (Err(e), _) | (_, Err(e)) => return Err(format!("{n}: {e}").into()),
        };
        let sound = a.iter().filter(|f| f.1 > 0).count();
        heard += (sound > 0) as usize;
        match first_divergence(a, b) {
            None => println!("{n}: {} ticks identical, {sound} with sound", a.len()),
            Some(t) => {
                same = false;
                let differ = a.iter().zip(b).filter(|(x, y)| x != y).count();
                let (a, b) = (a.len(), b.len());
                println!("{n}: audio DIVERGES at tick {t} ({differ} ticks differ, {a} and {b} ticks)");
            }
        }
    }
    println!("{heard} of {} scenarios with sound: {}", names.len(), if same { "identical" } else { "DIVERGENT" });
    Ok(same)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_parse_flags_length_and_steps() {
        let s = Script::parse("# menus\nargs --skip-intro\nticks 400\n150t:move:1,2\n\n155t:click:1,2\n").unwrap();
        assert_eq!(
            s,
            Script {
                args: vec!["--skip-intro".into()],
                ticks: 400,
                steps: "150t:move:1,2;155t:click:1,2".into(),
                fixed: None
            }
        );
        assert!(Script::parse("150t:move:1,2").is_err());
        assert!(Script::parse("ticks x").is_err());
    }

    #[test]
    fn audio_hashes_parse() {
        let v = parse_audio("00000000000000ff 12\n0000000000000001 0\nbad\n");
        assert_eq!(v, [(0xff, 12), (1, 0)]);
    }

    #[test]
    fn divergence_is_the_first_differing_frame() {
        assert_eq!(first_divergence(&[1, 2, 3], &[1, 2, 3]), None);
        assert_eq!(first_divergence(&[1, 2, 3], &[1, 5, 3]), Some(2));
        assert_eq!(first_divergence(&[1, 2, 3], &[1, 2]), Some(3));
    }

    #[test]
    fn dumps_diff_into_merged_annotated_ranges() {
        let a = vec![(0x497160, vec![0u8; 64]), (0x1000_0000, vec![1, 2, 3]), (0x1000_0100, vec![9])];
        let mut b = a.clone();
        b[0].1[4] = 1;
        b[0].1[10] = 1;
        b[0].1[60] = 1;
        b[1].1[2] = 7;
        b.remove(2);
        let d = diff_dumps(&a, &b);
        assert_eq!(
            d,
            vec![
                (0x497164, 7, 0x497160),
                (0x49719c, 1, 0x497160),
                (0x1000_0002, 1, 0x1000_0000),
                (0x1000_0100, 1, 0x1000_0100)
            ]
        );
        let g = parse_globals("addr,size,name,type\n0x497164,4,rng_seed,u32\n0x497000,,other,u32\n");
        assert_eq!(g[1], Global { addr: 0x497164, size: 4, name: "rng_seed".into() });
        assert_eq!(annotate(&g, 0x497166, 0x497160), "rng_seed+0x2");
        assert_eq!(annotate(&g, 0x49719c, 0x497160), "after rng_seed (rng_seed+0x38)");
        assert_eq!(annotate(&g, 0x400000, 0x400000), "(no global)");
        assert_eq!(annotate(&g, 0x1000_0002, 0x1000_0000), "heap block 0x10000000+0x2");
    }

    #[test]
    fn par_map_keeps_order() {
        assert_eq!(par_map(&[1, 2, 3, 4, 5], 2, |x| x * 10), vec![10, 20, 30, 40, 50]);
        // Started costliest first (one thread: in that order), returned in item order.
        let started = std::sync::Mutex::new(Vec::new());
        let r = par_map_costly_first(
            &[1, 5, 3, 5],
            1,
            |&x| x,
            |&x| {
                started.lock().unwrap().push(x);
                x * 10
            },
        );
        assert_eq!(r, vec![10, 50, 30, 50]);
        assert_eq!(started.into_inner().unwrap(), [5, 5, 3, 1]);
        assert!(default_jobs() >= 1);
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rl-tool-replay-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn scenarios_are_listed_and_picked() {
        let d = tmp("pick");
        for f in ["b.rec", "a.rec", "c.script", "noext"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        assert_eq!(scenario_names(&d, "rec"), ["a", "b"]);
        assert!(scenario_names(&d.join("missing"), "rec").is_empty());
        assert_eq!(pick(&d, "rec", &[]).unwrap(), ["a", "b"]);
        assert_eq!(pick(&d, "rec", &["all".into()]).unwrap(), ["a", "b"]);
        assert_eq!(pick(&d, "rec", &["b".into()]).unwrap(), ["b"]);
        assert!(pick(&d, "rec", &["zz".into()]).unwrap_err().to_string().contains("have: a, b"));
        assert!(pick(&d, "hashes", &[]).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn hashes_are_read() {
        let d = tmp("read");
        std::fs::write(d.join("ok.hashes"), "1f 0\n\n  ABCDEF0123456789  2 \n").unwrap();
        assert_eq!(read_hashes(&d.join("ok.hashes")).unwrap(), [(0x1f, 0), (0xabcd_ef01_2345_6789, 2)]);
        for bad in ["zz 1\n", "1f\n", "1 2 3\n"] {
            std::fs::write(d.join("bad.hashes"), bad).unwrap();
            assert!(read_hashes(&d.join("bad.hashes")).unwrap_err().to_string().contains("bad hash"), "{bad}");
        }
        let (a, b) = ([(1, 1), (2, 2)], [(1, 1), (2, 3)]);
        assert_eq!((first_divergence(&a, &b), what_differs(&a, &b, 2)), (Some(2), "screen"));
        assert_eq!(what_differs(&a, &[(1, 1), (3, 3)], 2), "state and screen");
        assert_eq!(what_differs(&a, &[(1, 1), (3, 2)], 2), "state");
        assert_eq!(what_differs(&a, &a, 2), "nothing");
        assert_eq!(what_differs(&a, &a[..1], 2), "length");
        assert!(read_hashes(&d.join("none")).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn parsers_skip_malformed_rows() {
        let g = parse_globals("h\nzz,4,bad\n0x10,0x8,two\n0x08,,one\n0x20\n");
        assert_eq!(g.iter().map(|x| (x.addr, x.size)).collect::<Vec<_>>(), [(8, 4), (0x10, 8)]);
        assert_eq!(first_divergence::<Frame>(&[], &[]), None);
        assert_eq!(first_divergence(&[1], &[]), Some(1));
        assert!(Script::parse("ticks 5\nargs a b\n").unwrap().args == ["a", "b"]);
    }

    /// Drives record, replay, audio-hash and validate against a stand-in for the game binary: a
    /// shell script that writes the files the real one would.
    #[cfg(unix)]
    #[test]
    fn commands_run_against_a_fake_game() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("fake");
        let disc = d.join("disc");
        std::fs::create_dir_all(disc.join("WORLD")).unwrap();
        let script = |name: &str, body: &str| {
            let p = d.join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let bin = script(
            "fake-game.sh",
            "#!/bin/sh\n\
             echo \"bridge check $RL_BRIDGE_CHECK.\" >&2\n\
             [ -n \"$RL_HASHES\" ] && printf '1 a\\n2 a\\n3 a\\n' > \"$RL_HASHES\"\n\
             [ -n \"$RL_RECORD\" ] && printf rec > \"$RL_RECORD\"\n\
             [ -n \"$RL_AUDIO_HASH\" ] && printf '1f 3\\n20 0\\n' > \"$RL_AUDIO_HASH\"\n\
             [ -n \"$RL_PIXEL_HASHES\" ] && printf '3 aa\\n' > \"$RL_PIXEL_HASHES\"\n\
             exit 0\n",
        );
        // SAFETY: this is the only test that touches the environment.
        unsafe {
            std::env::set_var("RL_GAME_BIN", &bin);
            std::env::set_var("RL_DISC", &disc);
        }
        let sc = d.join("scenarios");
        std::fs::create_dir_all(&sc).unwrap();
        std::fs::write(sc.join("s1.script"), "ticks 3\n").unwrap();
        let o = Opts::new(sc.clone(), d.join("work"), 2);
        cmd_record(&o, &[]).unwrap();
        assert_eq!(read_hashes(&sc.join("s1.hashes")).unwrap(), [(1, 0xa), (2, 0xa), (3, 0xa)]);
        // What is recorded stays.
        let e = cmd_record(&o, &[]).unwrap_err().to_string();
        assert!(e.contains("s1.rec exists"), "{e}");
        std::fs::write(sc.join("bad.script"), "nothing\n").unwrap();
        assert!(cmd_record(&o, &["bad".into()]).is_err());
        std::fs::remove_file(sc.join("bad.script")).unwrap();

        assert!(cmd_replay(&o, &[], true).unwrap());
        // Recording wrote the sound too; another one fails the replay.
        assert_eq!(std::fs::read_to_string(sc.join("s1.audio")).unwrap(), "1f 3\n20 0\n");
        std::fs::write(sc.join("s1.audio"), "1f 3\n").unwrap();
        assert!(!cmd_replay(&o, &[], false).unwrap());
        std::fs::write(sc.join("s1.audio"), "1f 3\n20 0\n").unwrap();
        // Without the picture's baseline nothing passes.
        std::fs::remove_file(sc.join("s1.pixels")).unwrap();
        assert!(!cmd_replay(&o, &[], false).unwrap());
        std::fs::write(sc.join("s1.pixels"), "3 aa\n").unwrap();
        assert!(cmd_audio_hash(&o, &[]).unwrap());
        crate::validate::tests::with_fake_game(&d);
        crate::digest::tests::with_fake_games(&d);
        // The three checks at once: an empty fixture directory passes, a changed hash fails.
        let v = |run_difftest: bool, ports: &[&str]| crate::validate::ValidateArgs {
            opts: o.clone(),
            difftest: crate::difftest::DifftestArgs {
                dir: d.join("no-fixtures"),
                opts: Default::default(),
                verbose: false,
                ports: ports.iter().map(|p| p.to_string()).collect(),
                jobs: 2,
            },
            which: vec![],
            run_difftest,
            run_replay: true,
            run_twice: true,
        };
        assert!(crate::validate::cmd_validate(&v(true, &[])).unwrap());
        assert!(o.work.join("s1/user-run1").is_dir() && o.work.join("s1/user-run0").is_dir());
        std::fs::write(sc.join("s1.hashes"), "1 a\n5 a\n3 a\n").unwrap();
        assert!(!cmd_replay(&o, &[], false).unwrap());
        assert!(!crate::validate::cmd_validate(&v(false, &[])).unwrap());
        // --ports: the difftest of those ports and one run a scenario; a port without fixtures fails.
        assert!(!crate::validate::cmd_validate(&v(true, &["0x4704dc"])).unwrap());
        assert!(crate::validate::cmd_validate(&v(true, &["nope"])).is_err());
        std::fs::write(sc.join("s1.hashes"), "1 a\n2 a\n3 a\n").unwrap();
        assert!(crate::validate::cmd_validate(&v(false, &["0x4704dc"])).unwrap());
        std::fs::remove_file(sc.join("s1.hashes")).unwrap();
        assert!(cmd_replay(&o, &[], false).unwrap(), "nothing to compare");

        // A failing game run and a disc without WORLD are reported.
        std::fs::remove_file(sc.join("s1.rec")).unwrap();
        // The audio alone is enough to refuse a recording.
        let e = cmd_record(&o, &[]).unwrap_err().to_string();
        assert!(e.contains("s1.audio exists"), "{e}");
        std::fs::remove_file(sc.join("s1.audio")).unwrap();
        std::fs::remove_file(sc.join("s1.pixels")).unwrap();
        let fail = script("fail-game.sh", "#!/bin/sh\nexit 1\n");
        unsafe { std::env::set_var("RL_GAME_BIN", &fail) };
        assert!(cmd_record(&o, &[]).unwrap_err().to_string().contains("game run failed"));
        unsafe { std::env::set_var("RL_DISC", d.join("nodisc")) };
        assert!(cmd_record(&o, &[]).unwrap_err().to_string().contains("no WORLD"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
