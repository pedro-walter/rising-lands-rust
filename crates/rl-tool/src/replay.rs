//! `rl-tool record`, `replay` and `coverage` (P2-06, `rl_hybrid::lockstep`, `scenarios/README.md`).
//!
//! A scenario is `scenarios/<name>.script` (launch flags, length and the scripted input), the
//! recording made from it (`<name>.rec`: input events by frame, no game data) and the state and
//! screen hashes of every frame (`<name>.hashes`, `<state> <screen>` per line). Each run uses a fresh user directory under the work
//! directory (`local/replay` by default), so saved games and options of the player never leak in.

use crate::Res;
use crate::difftest::game_bin;
use rl_game::port::{PORTS, Selection};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A parsed `scenarios/<name>.script`.
#[derive(Debug, Default, PartialEq)]
pub struct Script {
    pub args: Vec<String>,
    pub ticks: u64,
    /// `rl-platform` script steps joined with `;`.
    pub steps: String,
}

impl Script {
    /// Lines: `args <flags>`, `ticks <n>`, `#` comments, and one script step per line.
    pub fn parse(text: &str) -> Res<Script> {
        let mut s = Script::default();
        let mut steps = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if let Some(a) = line.strip_prefix("args ") {
                s.args = a.split_whitespace().map(String::from).collect();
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
    /// `--backend`: the machine runs with every port on use (`flat`, the default, or `emu`). Runs
    /// with ports off, or some of them, need guest code: they always use the emulator, which the
    /// game binary has only if built with `--features emu`.
    pub backend: String,
}

impl Opts {
    pub fn new(scenarios: PathBuf, work: PathBuf, jobs: usize) -> Opts {
        Opts { scenarios, work, jobs, backend: "flat".into() }
    }

    /// Whether every run with every port on uses the flat machine.
    pub fn flat(&self) -> bool {
        self.backend == "flat"
    }

    /// The backend of a run with the `RL_NATIVE` selection `native`.
    pub fn backend_for(&self, native: &str) -> &str {
        if native == "all" { &self.backend } else { "emu" }
    }
}

/// One headless run of the game.
#[derive(Clone, Debug, Default)]
struct Run {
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
        let mut c = Command::new(game_bin()?);
        c.args(&self.args).env("RL_HEADLESS", "1").env("RL_USERDIR", &self.user);
        for k in [
            "RL_BACKEND",
            "RL_SCRIPT",
            "RL_RECORD",
            "RL_REPLAY",
            "RL_HASHES",
            "RL_EXPECT_HASHES",
            "RL_STATE_DUMP",
            "RL_SCREEN_DUMP",
            "RL_COVERAGE",
            "RL_STUBS",
            "RL_CAPTURE",
            "RL_AUDIO_HASH",
            // The two-copy harness (MP-01): a replay never opens a socket.
            "RL_MP_NET",
            "RL_MP_TRACE",
            "RL_MP_DUMPS",
            "RL_NET_LOOPBACK",
            "RL_NET_PORT",
        ] {
            c.env_remove(k);
        }
        for (k, v) in &self.env {
            c.env(k, v);
        }
        // `RL_NO_GUEST` (P5-03) holds for runs with every port on; the others run guest code.
        if self.env.iter().any(|(k, v)| k == "RL_NATIVE" && v != "all") {
            c.env_remove("RL_NO_GUEST");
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

/// `rl-tool record NAME...`: plays `scenarios/NAME.script` with every port off and writes
/// `NAME.rec` and `NAME.hashes` next to it.
pub fn cmd_record(o: &Opts, which: &[String]) -> Res {
    let names = pick(&o.scenarios, "script", which)?;
    let runs: Vec<(String, Run)> = names
        .iter()
        .map(|n| {
            let s = Script::parse(&std::fs::read_to_string(o.scenarios.join(format!("{n}.script")))?)
                .map_err(|e| format!("{n}.script: {e}"))?;
            let env = vec![
                ("RL_BACKEND".into(), "emu".into()),
                ("RL_NATIVE".into(), "none".into()),
                ("RL_TICKS".into(), s.ticks.to_string()),
                ("RL_SCRIPT".into(), s.steps.clone()),
                ("RL_RECORD".into(), o.scenarios.join(format!("{n}.rec")).display().to_string()),
                ("RL_HASHES".into(), o.scenarios.join(format!("{n}.hashes")).display().to_string()),
            ];
            Ok((n.clone(), Run { args: s.args, env, user: o.work.join(n).join("record") }))
        })
        .collect::<Res<Vec<_>>>()?;
    let res = par_map(&runs, o.jobs, |(n, r)| {
        eprintln!("record: {n}");
        r.exec().map_err(|e| e.to_string())
    });
    for ((n, _), r) in runs.iter().zip(res) {
        r.map_err(|e| format!("{n}: {e}"))?;
        let frames = read_hashes(&o.scenarios.join(format!("{n}.hashes")))?.len();
        println!("{n}: recorded {frames} frames");
    }
    Ok(())
}

/// Prints how run `tag` of scenario `n` (hashes `got`) compares with `n.hashes`; returns
/// whether it matched (or there was nothing to compare).
pub(crate) fn check_run(o: &Opts, n: &str, tag: &str, native: &str, got: &[Frame]) -> bool {
    check_run_timed(o, n, tag, native, got, None)
}

/// [`check_run`], with the run's wall time (seconds) at the end of the line.
pub(crate) fn check_run_timed(o: &Opts, n: &str, tag: &str, native: &str, got: &[Frame], secs: Option<f64>) -> bool {
    let time = secs.map_or(String::new(), |s| format!(" ({s:.1} s)"));
    let run = format!("{n} [{tag}, native {native}, {}]", o.backend_for(native));
    match read_hashes(&o.scenarios.join(format!("{n}.hashes"))).ok() {
        Some(w) => match first_divergence(&w, got) {
            None => println!("{run}: {} frames identical to {n}.hashes{time}", got.len()),
            Some(f) => {
                let what = what_differs(&w, got, f);
                println!("{run}: DIVERGES from {n}.hashes at frame {f} ({what}){time}");
                return false;
            }
        },
        None => println!("{n} [{tag}]: {} frames (no {n}.hashes to compare){time}", got.len()),
    }
    true
}

/// Replays `rec` with `native`, returning the per-frame hashes.
pub(crate) fn replay_run(
    o: &Opts,
    name: &str,
    rec: &Path,
    native: &str,
    tag: &str,
    extra: &[(String, String)],
) -> Res<Vec<Frame>> {
    let dir = o.work.join(name);
    let hashes = dir.join(format!("{tag}.hashes"));
    let mut env = vec![
        ("RL_BACKEND".into(), o.backend_for(native).to_string()),
        ("RL_NATIVE".into(), native.to_string()),
        ("RL_REPLAY".into(), rec.display().to_string()),
        ("RL_HASHES".into(), hashes.display().to_string()),
        // A safety net only: the replay stops at the recording's last frame.
        ("RL_TICKS".into(), "1000000".into()),
    ];
    env.extend(extra.iter().cloned());
    Run { args: Vec::new(), env, user: dir.join(format!("user-{tag}")) }.exec()?;
    read_hashes(&hashes)
}

#[derive(Clone, Debug)]
pub struct ReplayArgs {
    pub which: Vec<String>,
    pub native: String,
    pub compare: bool,
    pub bisect: bool,
    pub twice: bool,
    /// `--native` was given.
    pub native_set: bool,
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

fn read_dump(p: &Path) -> Res<Vec<(u32, Vec<u8>)>> {
    let d = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut rest = d.strip_prefix(b"RLSD1").ok_or_else(|| format!("{}: not a state dump", p.display()))?;
    let mut v = Vec::new();
    while rest.len() >= 8 {
        let a = u32::from_le_bytes(rest[0..4].try_into().unwrap());
        let n = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        let body = rest.get(8..8 + n).ok_or_else(|| format!("{}: truncated", p.display()))?;
        v.push((a, body.to_vec()));
        rest = &rest[8 + n..];
    }
    Ok(v)
}

/// A binary PPM (P6, as `RL_SCREEN_DUMP` writes it): width, height, RGB bytes.
fn parse_ppm(d: &[u8]) -> Option<(u32, u32, &[u8])> {
    let mut rest = d.strip_prefix(b"P6\n")?;
    let mut field = || {
        let end = rest.iter().position(|c| c.is_ascii_whitespace())?;
        let v: u32 = std::str::from_utf8(&rest[..end]).ok()?.parse().ok()?;
        rest = &rest[end + 1..];
        Some(v)
    };
    let (w, h, max) = (field()?, field()?, field()?);
    (max == 255 && rest.len() == (w * h * 3) as usize).then_some((w, h, rest))
}

/// How two screens differ: the number of differing pixels and their bounding box.
pub fn diff_ppm(a: &[u8], b: &[u8]) -> String {
    let (Some((w, h, x)), Some((w2, h2, y))) = (parse_ppm(a), parse_ppm(b)) else { return "unreadable image".into() };
    if (w, h) != (w2, h2) {
        return format!("sizes differ ({w}x{h} -> {w2}x{h2})");
    }
    let (mut n, mut lo, mut hi) = (0u64, (u32::MAX, u32::MAX), (0u32, 0u32));
    for (i, (p, q)) in x.chunks(3).zip(y.chunks(3)).enumerate() {
        if p != q {
            let (px, py) = (i as u32 % w, i as u32 / w);
            n += 1;
            lo = (lo.0.min(px), lo.1.min(py));
            hi = (hi.0.max(px), hi.1.max(py));
        }
    }
    if n == 0 {
        return "same pixels (palette entries differ only where no pixel uses them)".into();
    }
    format!("{n} pixels differ in ({},{})-({},{})", lo.0, lo.1, hi.0, hi.1)
}

/// The ports `native` turns on, by address.
fn selected_ports(native: &str) -> Res<Vec<u32>> {
    let sel = Selection::parse(native)?;
    let mut v: Vec<u32> = PORTS.iter().filter(|p| sel.enabled(p)).map(|p| p.addr).collect();
    v.sort_unstable();
    Ok(v)
}

fn list(addrs: &[u32]) -> String {
    if addrs.is_empty() {
        return "none".into();
    }
    addrs.iter().map(|a| format!("{a:#x}")).collect::<Vec<_>>().join(",")
}

fn port_name(a: u32) -> &'static str {
    rl_game::port::find(a).map_or("?", |p| p.name)
}

/// Returns whether everything replayed identically.
pub fn cmd_replay(o: &Opts, a: &ReplayArgs, globals: &[Global]) -> Res<bool> {
    let names = pick(&o.scenarios, "rec", &a.which)?;
    let mut ok = true;
    if !a.compare {
        // Every run of every scenario at once, against the committed hashes.
        let rounds = if a.twice { 2 } else { 1 };
        let jobs: Vec<(String, String)> =
            names.iter().flat_map(|n| (0..rounds).map(move |i| (n.clone(), format!("run{i}")))).collect();
        let got = par_map_costly_first(
            &jobs,
            o.jobs,
            |(n, _)| scenario_cost(o, n),
            |(n, t)| {
                let rec = o.scenarios.join(format!("{n}.rec"));
                let start = std::time::Instant::now();
                let r = replay_run(o, n, &rec, &a.native, t, &[]).map_err(|e| e.to_string());
                r.map(|g| (g, start.elapsed().as_secs_f64()))
            },
        );
        for ((n, t), g) in jobs.iter().zip(got) {
            let (g, secs) = g.map_err(|e| format!("{n}: {e}"))?;
            ok &= check_run_timed(o, n, t, &a.native, &g, Some(secs));
        }
        return Ok(ok);
    }
    for n in &names {
        let rec = o.scenarios.join(format!("{n}.rec"));
        // Original against the selection.
        let pair = [("none".to_string(), "orig"), (a.native.clone(), "native")];
        let got = par_map(&pair, o.jobs, |(sel, tag)| replay_run(o, n, &rec, sel, tag, &[]).map_err(|e| e.to_string()));
        let [orig, nat]: [Vec<Frame>; 2] = got
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{n}: {e}"))?
            .try_into()
            .map_err(|_| "two runs")?;
        let Some(f) = first_divergence(&orig, &nat) else {
            println!("{n}: native `{}` identical to the original over {} frames", a.native, orig.len());
            continue;
        };
        ok = false;
        let what = what_differs(&orig, &nat, f);
        println!("{n}: native `{}` DIVERGES at frame {f} (of {}): {what}", a.native, orig.len());
        if f as usize <= orig.len().min(nat.len()) {
            // Both runs again, writing the state and the screen at the end of frame f.
            let dumps: Vec<_> = pair
                .iter()
                .map(|(sel, tag)| {
                    let p = o.work.join(n).join(format!("{tag}-frame{f}"));
                    (sel.clone(), tag.to_string(), p.with_extension("dump"), p.with_extension("ppm"))
                })
                .collect();
            let res = par_map(&dumps, o.jobs, |(sel, tag, dump, ppm)| {
                let _ = std::fs::remove_file(ppm);
                let extra = [
                    ("RL_STATE_DUMP".to_string(), format!("{f}:{}", dump.display())),
                    ("RL_SCREEN_DUMP".to_string(), format!("{f}:{}", ppm.display())),
                ];
                replay_run(o, n, &rec, sel, &format!("{tag}-dump"), &extra).map_err(|e| e.to_string())
            });
            for r in res {
                r.map_err(|e| format!("{n}: {e}"))?;
            }
            if what.contains("screen") {
                let (pa, pb) = (&dumps[0].3, &dumps[1].3);
                match (std::fs::read(pa), std::fs::read(pb)) {
                    (Ok(x), Ok(y)) => println!("  screen: {}; {} -> {}", diff_ppm(&x, &y), pa.display(), pb.display()),
                    _ => println!("  screen: no image (no primary surface in one run)"),
                }
            }
            let (da, db) = (read_dump(&dumps[0].2)?, read_dump(&dumps[1].2)?);
            let diffs = diff_dumps(&da, &db);
            println!("  {} changed ranges at the end of frame {f} (original -> native):", diffs.len());
            let get = |d: &[(u32, Vec<u8>)], at: u32, len: u32, start: u32| -> String {
                d.iter()
                    .find(|r| r.0 == start)
                    .map(|r| {
                        let lo = (at - start) as usize;
                        let hi = (lo + len.min(16) as usize).min(r.1.len());
                        r.1.get(lo..hi).unwrap_or(&[]).iter().map(|b| format!("{b:02x}")).collect::<String>()
                    })
                    .unwrap_or_else(|| "-".into())
            };
            for (at, len, start) in diffs.iter().take(20) {
                println!(
                    "  {at:#x} +{len}: {}  {} -> {}",
                    annotate(globals, *at, *start),
                    get(&da, *at, *len, *start),
                    get(&db, *at, *len, *start)
                );
            }
        }
        if a.bisect {
            let mut set = selected_ports(&a.native)?;
            println!("  bisect over {} ports", set.len());
            while set.len() > 1 {
                let (x, y) = set.split_at(set.len() / 2);
                let halves = [x.to_vec(), y.to_vec()];
                let r = par_map(&halves, o.jobs, |h| {
                    replay_run(o, n, &rec, &list(h), &format!("bisect-{:x}-{}", h[0], h.len()), &[])
                        .map_err(|e| e.to_string())
                });
                let div: Vec<bool> = r
                    .into_iter()
                    .map(|h| h.map(|h| first_divergence(&orig, &h).is_some()))
                    .collect::<Result<_, _>>()
                    .map_err(|e| format!("{n}: {e}"))?;
                println!("  {}: {}  {}: {}", list(x), div[0], list(y), div[1]);
                set = match (div[0], div[1]) {
                    (true, _) => halves[0].clone(),
                    (false, true) => halves[1].clone(),
                    (false, false) => {
                        println!("  neither half diverges alone: the ports interact ({})", list(&set));
                        break;
                    }
                };
            }
            if let [one] = set.as_slice() {
                println!("  culprit: {one:#x} {}", port_name(*one));
            }
        }
    }
    Ok(ok)
}

/// A game function of `inventory/functions.csv`.
#[derive(Clone, Debug)]
pub struct Function {
    pub addr: u32,
    pub size: u32,
    pub name: String,
}

/// The `game` rows of `functions.csv`.
pub fn parse_functions(text: &str) -> Vec<Function> {
    let mut lines = text.lines();
    let header = crate::slice::csv_fields(lines.next().unwrap_or(""));
    let name_col = header.iter().position(|h| h == "name");
    let mut v: Vec<Function> = lines
        .filter_map(|l| {
            let f = crate::slice::csv_fields(l);
            if f.get(1).map(String::as_str) != Some("game") {
                return None;
            }
            Some(Function {
                addr: u32::from_str_radix(f[0].trim_start_matches("0x"), 16).ok()?,
                size: f.get(2)?.parse().ok()?,
                name: name_col.and_then(|c| f.get(c)).cloned().unwrap_or_default(),
            })
        })
        .collect();
    v.sort_by_key(|f| f.addr);
    v
}

/// `block,size,count` rows (`rl_hybrid::coverage`).
pub fn parse_blocks(text: &str) -> Vec<(u32, u32, u64)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split(',');
            let a = u32::from_str_radix(f.next()?.trim_start_matches("0x"), 16).ok()?;
            Some((a, f.next()?.parse().ok()?, f.next()?.parse().ok()?))
        })
        .collect()
}

/// Per function: (bytes of executed blocks inside it, executions of its entry block or 0).
pub fn roll_up(funcs: &[Function], blocks: &BTreeMap<u32, (u32, u64)>) -> Vec<(u32, u64)> {
    funcs
        .iter()
        .map(|f| {
            let end = f.addr + f.size;
            let covered: u32 =
                blocks.range(f.addr..end).map(|(a, (n, _))| (*n).min(end - a)).fold(0u32, |s, n| s.saturating_add(n));
            let entry = blocks.get(&f.addr).map_or(0, |b| b.1);
            (covered.min(f.size), entry)
        })
        .collect()
}

/// `rl-tool coverage`: replays scenarios with `RL_COVERAGE` and rolls the blocks up per function.
pub fn cmd_coverage(o: &Opts, which: &[String], native: &str, functions: &Path) -> Res {
    // The blocks are guest code.
    let o = &Opts { backend: "emu".into(), ..o.clone() };
    let names = pick(&o.scenarios, "rec", which)?;
    let funcs =
        parse_functions(&std::fs::read_to_string(functions).map_err(|e| format!("{}: {e}", functions.display()))?);
    let res = par_map_costly_first(
        &names,
        o.jobs,
        |n| scenario_cost(o, n),
        |n| {
            let csv = o.work.join(n).join("coverage.csv");
            let rec = o.scenarios.join(format!("{n}.rec"));
            let extra = [("RL_COVERAGE".to_string(), csv.display().to_string())];
            replay_run(o, n, &rec, native, "coverage", &extra).map_err(|e| e.to_string()).map(|_| csv)
        },
    );
    let mut all: BTreeMap<u32, (u32, u64)> = BTreeMap::new();
    let total: u64 = funcs.iter().map(|f| f.size as u64).sum();
    for (n, r) in names.iter().zip(res) {
        let csv = r.map_err(|e| format!("{n}: {e}"))?;
        let mut one: BTreeMap<u32, (u32, u64)> = BTreeMap::new();
        for (a, s, c) in parse_blocks(&std::fs::read_to_string(&csv)?) {
            one.insert(a, (s, c));
            let e = all.entry(a).or_insert((s, 0));
            e.1 += c;
        }
        let r = roll_up(&funcs, &one);
        let reached = r.iter().filter(|x| x.0 > 0).count();
        let bytes: u64 = r.iter().map(|x| x.0 as u64).sum();
        println!(
            "{n}: {reached} of {} game functions ran emulated code, {:.1}% of their bytes",
            funcs.len(),
            100.0 * bytes as f64 / total.max(1) as f64
        );
    }
    let r = roll_up(&funcs, &all);
    let mut out = String::from("addr,size,covered_bytes,entry_count,name\n");
    for (f, (c, e)) in funcs.iter().zip(&r) {
        out += &format!("{:#x},{},{c},{e},{}\n", f.addr, f.size, f.name);
    }
    let path = o.work.join("coverage-functions.csv");
    std::fs::create_dir_all(&o.work)?;
    std::fs::write(&path, out)?;
    let reached = r.iter().filter(|x| x.0 > 0).count();
    let bytes: u64 = r.iter().map(|x| x.0 as u64).sum();
    println!(
        "all: {reached} of {} game functions ran emulated code ({} never), {:.1}% of game code bytes; per function: {}",
        funcs.len(),
        funcs.len() - reached,
        100.0 * bytes as f64 / total.max(1) as f64,
        path.display()
    );
    let mut cold: Vec<(&Function, u32)> =
        funcs.iter().zip(&r).filter(|(_, x)| x.0 == 0).map(|(f, _)| (f, f.size)).collect();
    cold.sort_by_key(|c| std::cmp::Reverse(c.1));
    let top: Vec<String> = cold.iter().take(10).map(|(f, s)| format!("{:#x} ({s} B)", f.addr)).collect();
    println!("largest never-run functions: {}", top.join(", "));
    Ok(())
}

/// One row of a stub census: kind, name, caller, return address, count (`rl_hybrid::stubs`).
type StubRow = (String, String, String, Option<u32>, u64);

/// Parses the rows of a stub census (`kind,name,caller,ret,count`).
pub fn parse_stub_rows(text: &str) -> Vec<StubRow> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            let ret = u32::from_str_radix(f.get(3)?.trim_start_matches("0x"), 16).ok();
            Some((f[0].to_string(), f[1].to_string(), f[2].to_string(), ret, f.get(4)?.parse().ok()?))
        })
        .collect()
}

/// The game function containing `addr` (`funcs` sorted by address), or `?`.
fn function_at(funcs: &[Function], addr: u32) -> String {
    let i = funcs.partition_point(|f| f.addr <= addr);
    match i.checked_sub(1).map(|i| &funcs[i]) {
        Some(f) if addr < f.addr + f.size => format!("{:#x}", f.addr),
        _ => "?".to_string(),
    }
}

/// Rolls census rows of several scenarios up to (kind, name, who) -> (calls, scenarios), where
/// who is `native`, `other` or `guest <function>`.
pub fn roll_up_stubs(
    funcs: &[Function],
    per_scenario: &[(String, Vec<StubRow>)],
) -> BTreeMap<(String, String, String), (u64, Vec<String>)> {
    let mut out: BTreeMap<(String, String, String), (u64, Vec<String>)> = BTreeMap::new();
    for (sc, rows) in per_scenario {
        for (kind, name, caller, ret, n) in rows {
            let who = match (caller.as_str(), ret) {
                ("guest", Some(r)) => format!("guest {}", function_at(funcs, *r)),
                (c, _) => c.to_string(),
            };
            let e = out.entry((kind.clone(), name.clone(), who)).or_default();
            e.0 += n;
            if !e.1.contains(sc) {
                e.1.push(sc.clone());
            }
        }
    }
    out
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

/// `rl-tool audio-hash NAME...`: replays each scenario with every port off and with `native`, and
/// compares what the mixer played, tick by tick (`RL_AUDIO_HASH`). Returns whether all agree.
pub fn cmd_audio_hash(o: &Opts, which: &[String], native: &str) -> Res<bool> {
    let names = pick(&o.scenarios, "rec", which)?;
    // The reference is the original's code, which needs the emulator: without it, a second run with
    // the ports on only shows that the sound does not change from one run to the next.
    let reference = if rl_hybrid::EMU {
        ("none", "audio-none")
    } else {
        eprintln!(
            "audio-hash: no emulator in this build (--features emu): two ports-on runs, not compared with the original"
        );
        (native, "audio-ref")
    };
    let runs: Vec<(&String, &str, &str)> =
        names.iter().flat_map(|n| [(n, reference.0, reference.1), (n, native, "audio-native")]).collect();
    let res = par_map_costly_first(
        &runs,
        o.jobs,
        |(n, ..)| scenario_cost(o, n),
        |(n, native, tag)| {
            let out = std::path::absolute(o.work.join(n).join(format!("{tag}.txt"))).map_err(|e| e.to_string())?;
            let rec = o.scenarios.join(format!("{n}.rec"));
            let extra = [("RL_AUDIO_HASH".to_string(), out.display().to_string())];
            replay_run(o, n, &rec, native, tag, &extra).map_err(|e| e.to_string())?;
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

/// `rl-tool stubs`: replays scenarios with all ports on and `RL_STUBS`, counting every call that
/// reached an import stub (Win32 or COM) by caller; writes `<work>/stubs.csv`.
pub fn cmd_stubs(o: &Opts, which: &[String], native: &str, functions: &Path) -> Res {
    // The stubs are the emulator's.
    let o = &Opts { backend: "emu".into(), ..o.clone() };
    let names = pick(&o.scenarios, "rec", which)?;
    let funcs =
        parse_functions(&std::fs::read_to_string(functions).map_err(|e| format!("{}: {e}", functions.display()))?);
    let res = par_map_costly_first(
        &names,
        o.jobs,
        |n| scenario_cost(o, n),
        |n| {
            let csv = o.work.join(n).join("stubs.csv");
            let rec = o.scenarios.join(format!("{n}.rec"));
            let extra = [("RL_STUBS".to_string(), csv.display().to_string())];
            replay_run(o, n, &rec, native, "stubs", &extra).map_err(|e| e.to_string()).map(|_| csv)
        },
    );
    let mut per = Vec::new();
    for (n, r) in names.iter().zip(res) {
        let csv = r.map_err(|e| format!("{n}: {e}"))?;
        per.push((n.clone(), parse_stub_rows(&std::fs::read_to_string(&csv)?)));
    }
    let rolled = roll_up_stubs(&funcs, &per);
    let mut out = String::from("kind,name,caller,calls,scenarios\n");
    let mut totals: BTreeMap<(String, String), (u64, std::collections::BTreeSet<String>)> = BTreeMap::new();
    for ((kind, name, who), (n, scs)) in &rolled {
        out += &format!("{kind},{name},{who},{n},{}\n", scs.join(" "));
        let class = who.split(' ').next().unwrap_or("").to_string();
        let t = totals.entry((kind.clone(), class)).or_default();
        t.0 += n;
        t.1.insert(name.clone());
    }
    let path = o.work.join("stubs.csv");
    std::fs::create_dir_all(&o.work)?;
    std::fs::write(&path, out)?;
    for ((kind, class), (n, set)) in &totals {
        println!("{kind:12} {class:7} {n:>10} calls, {} distinct", set.len());
    }
    if totals.is_empty() {
        println!("no import stub was reached");
    }
    println!("per stub and caller: {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_parse_flags_length_and_steps() {
        let s = Script::parse("# menus\nargs --skip-intro\nticks 400\n150t:move:1,2\n\n155t:click:1,2\n").unwrap();
        assert_eq!(
            s,
            Script { args: vec!["--skip-intro".into()], ticks: 400, steps: "150t:move:1,2;155t:click:1,2".into() }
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
    fn coverage_rolls_up_per_function() {
        let f = parse_functions(
            "addr,region,size,lines,level,n_callers,callees,fp,imports,status,batch,name,rust,notes\n\
             0x401000,game,16,1,0,0,,,,todo,,f1,,\n0x401010,game,8,1,0,0,,,,todo,,,,\n0x48d3c8,crt,4,1,0,0,,,,n/a,,,,\n",
        );
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].name, "f1");
        let blocks: BTreeMap<u32, (u32, u64)> = parse_blocks("block,size,count\n0x401000,6,3\n0x40100c,8,1\n")
            .into_iter()
            .map(|(a, s, c)| (a, (s, c)))
            .collect();
        assert_eq!(roll_up(&f, &blocks), vec![(10, 3), (0, 0)]);
    }

    #[test]
    fn parse_functions_reads_name_column_past_quoted_fields() {
        let f = parse_functions("addr,region,size,abi,name\n0x401000,game,16,\"eax, edx\",units_step\n");
        assert_eq!(f[0].name, "units_step");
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
    fn screens_diff_by_pixel() {
        let img = |px: &[u8]| [b"P6\n2 2\n255\n".as_slice(), px].concat();
        let a = img(&[0; 12]);
        let mut px = [0u8; 12];
        assert_eq!(diff_ppm(&a, &a), "same pixels (palette entries differ only where no pixel uses them)");
        px[3] = 1;
        px[11] = 1;
        assert_eq!(diff_ppm(&a, &img(&px)), "2 pixels differ in (1,0)-(1,1)");
        assert_eq!(diff_ppm(&a, b"P6\n1 1\n255\nabc"), "sizes differ (2x2 -> 1x1)");
        for bad in [&b"P5\n1 1\n255\nabc"[..], b"P6\n1 1\n255\nab", b"P6\n1 1\n15\nabc", b"P6\nx 1\n255\n"] {
            assert_eq!(diff_ppm(&a, bad), "unreadable image");
        }
    }

    #[test]
    fn hashes_and_dumps_are_read() {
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

        let mut dump = b"RLSD1".to_vec();
        for (a, body) in [(0x1000u32, vec![1u8, 2, 3]), (0x2000, vec![])] {
            dump.extend(a.to_le_bytes());
            dump.extend((body.len() as u32).to_le_bytes());
            dump.extend(body);
        }
        std::fs::write(d.join("ok.dump"), &dump).unwrap();
        assert_eq!(read_dump(&d.join("ok.dump")).unwrap(), vec![(0x1000, vec![1, 2, 3]), (0x2000, vec![])]);
        std::fs::write(d.join("trunc.dump"), &dump[..dump.len() - 9]).unwrap();
        assert!(read_dump(&d.join("trunc.dump")).unwrap_err().to_string().contains("truncated"));
        std::fs::write(d.join("magic.dump"), b"nope").unwrap();
        assert!(read_dump(&d.join("magic.dump")).unwrap_err().to_string().contains("not a state dump"));
        assert!(read_dump(&d.join("none")).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn port_lists_and_names() {
        assert_eq!(list(&[]), "none");
        assert_eq!(list(&[0x401000, 0x402000]), "0x401000,0x402000");
        assert_eq!(port_name(0x4704dc), "rl_game::rng::rand_with_flags");
        assert_eq!(port_name(1), "?");
        assert!(selected_ports("").unwrap().windows(2).all(|w| w[0] < w[1]));
        assert!(selected_ports("0x4704dc").unwrap().contains(&0x4704dc));
        assert!(selected_ports("not-a-port").is_err());
    }

    #[test]
    fn parsers_skip_malformed_rows() {
        let g = parse_globals("h\nzz,4,bad\n0x10,0x8,two\n0x08,,one\n0x20\n");
        assert_eq!(g.iter().map(|x| (x.addr, x.size)).collect::<Vec<_>>(), [(8, 4), (0x10, 8)]);
        let f = parse_functions("h\n0x1,game,x\n0x2,game,4\n0x3,crt,4\nzz,game,4\n");
        assert!(f.is_empty() || f.iter().all(|x| x.addr != 3));
        assert_eq!(parse_blocks("h\n0x1,2,3\n0x1,x,3\nzz,1,1\n0x2,4\n"), [(1, 2, 3)]);
        assert_eq!(first_divergence::<Frame>(&[], &[]), None);
        assert_eq!(first_divergence(&[1], &[]), Some(1));
        assert!(Script::parse("ticks 5\nargs a b\n").unwrap().args == ["a", "b"]);
    }

    #[test]
    fn stub_rows_roll_up_by_caller_function() {
        let funcs = vec![
            Function { addr: 0x401000, size: 0x100, name: "a".into() },
            Function { addr: 0x401200, size: 0x10, name: String::new() },
        ];
        let rows = parse_stub_rows(
            "kind,name,caller,ret,count\nwin32,GetTickCount,guest,0x401010,3\nwin32,GetTickCount,guest,0x401200,1\n\
             win32,GetTickCount,guest,0x401150,2\nwin32,GetTickCount,native,,4\ndirectdraw,IDirectDraw::Release,other,,1\n",
        );
        assert_eq!(rows.len(), 5);
        let per = vec![("s1".to_string(), rows.clone()), ("s2".to_string(), rows)];
        let r = roll_up_stubs(&funcs, &per);
        let k = |kind: &str, who: &str| (kind.to_string(), "GetTickCount".to_string(), who.to_string());
        assert_eq!(r[&k("win32", "guest 0x401000")].0, 6);
        assert_eq!(r[&k("win32", "guest 0x401200")].0, 2);
        assert_eq!(r[&k("win32", "guest ?")].0, 4);
        assert_eq!(r[&k("win32", "native")], (8, vec!["s1".to_string(), "s2".to_string()]));
    }

    #[test]
    fn roll_up_clamps_to_function_size() {
        let f = Function { addr: 0x100, size: 8, name: String::new() };
        let blocks = BTreeMap::from([(0x104, (100, 2)), (0x200, (4, 9))]);
        assert_eq!(roll_up(&[f], &blocks), vec![(4, 0)]);
    }

    /// Drives record, replay (plain, twice, compare, bisect) and coverage against a stand-in for
    /// the game binary: a shell script that writes the files the real one would.
    #[cfg(unix)]
    #[test]
    fn commands_run_against_a_fake_game() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("fake");
        let disc = d.join("disc");
        std::fs::create_dir_all(disc.join("WORLD")).unwrap();
        let bin = d.join("fake-game.sh");
        std::fs::write(
            &bin,
            "#!/bin/sh\n\
             if [ \"$RL_NATIVE\" = none ]; then h='1 a\n2 a\n3 a\n'; else\n\
               case \"$RL_NATIVE\" in *4704dc*) h='1 a\n9 a\n3 a\n';; *45abb1*) h='1 a\n2 b\n3 a\n';; *) h='1 a\n2 a\n3 a\n';; esac\n\
             fi\n\
             if [ \"$RL_NATIVE\" = none ]; then b='\\000'; else b='\\001'; fi\n\
             [ -n \"$RL_HASHES\" ] && printf \"$h\" > \"$RL_HASHES\"\n\
             [ -n \"$RL_RECORD\" ] && printf rec > \"$RL_RECORD\"\n\
             if [ -n \"$RL_STATE_DUMP\" ]; then\n\
               printf 'RLSD1\\140\\161\\111\\000\\004\\000\\000\\000' > \"${RL_STATE_DUMP#*:}\"\n\
               printf \"$b\\000\\000\\000\" >> \"${RL_STATE_DUMP#*:}\"\n\
             fi\n\
             [ -n \"$RL_SCREEN_DUMP\" ] && printf \"P6\\n2 1\\n255\\n\\000\\000\\000$b\\000\\000\" > \"${RL_SCREEN_DUMP#*:}\"\n\
             [ -n \"$RL_STUBS\" ] && printf 'kind,name,caller,ret,count\\nwin32,GetTickCount,native,,2\\n' > \"$RL_STUBS\"\n\
             [ -n \"$RL_COVERAGE\" ] && printf 'block,size,count\\n0x401000,6,3\\n' > \"$RL_COVERAGE\"\n\
             if [ -n \"$RL_CAPTURE\" ]; then\n\
               for t in $(cat \"${RL_CAPTURE#@}\"); do mkdir -p \"$RL_CAPTURE_DIR/$t\"; printf x > \"$RL_CAPTURE_DIR/$t/0.bin\"; printf y > \"$RL_CAPTURE_DIR/$t/1.bin\"; done\n\
             fi\n\
             exit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: this is the only test that touches the environment.
        unsafe {
            std::env::set_var("RL_GAME_BIN", &bin);
            std::env::set_var("RL_DISC", &disc);
        }
        let sc = d.join("scenarios");
        std::fs::create_dir_all(&sc).unwrap();
        std::fs::write(sc.join("s1.script"), "ticks 3\n").unwrap();
        // The checks against ports-off runs (the stand-in needs no emulator for them).
        let o = Opts { backend: "emu".into(), ..Opts::new(sc.clone(), d.join("work"), 2) };
        cmd_record(&o, &[]).unwrap();
        assert_eq!(read_hashes(&sc.join("s1.hashes")).unwrap(), [(1, 0xa), (2, 0xa), (3, 0xa)]);
        // Capture: sharded and unsharded, cached on the second run, forced on the third.
        let inv = d.join("inv.csv");
        std::fs::write(&inv, "addr,region\n0x401000,game\n0x401100,game\n0x402000,crt\n").unwrap();
        let cap =
            |shards: Option<usize>, force: bool, targets: Vec<u32>, scenario: &str| crate::difftest::CaptureArgs {
                scenario: scenario.into(),
                scenarios: sc.clone(),
                n: 1,
                force,
                out: d.join("fixtures"),
                cache: d.join("cache"),
                inventory: inv.clone(),
                targets,
                jobs: 2,
                shards,
                check: true,
            };
        crate::difftest::cmd_capture(&cap(None, false, vec![], "all")).unwrap();
        assert!(d.join("fixtures/0x401000/0.bin").exists() && !d.join("fixtures/0x401000/1.bin").exists());
        crate::difftest::cmd_capture(&cap(None, false, vec![], "s1")).unwrap();
        crate::difftest::cmd_capture(&cap(Some(2), true, vec![0x401000, 0x401100, 0x403000], "s1")).unwrap();
        assert!(d.join("fixtures/0x401100/0.bin").exists());
        assert!(crate::difftest::cmd_capture(&cap(None, false, vec![], "nope")).is_err());
        std::fs::write(sc.join("s1.hashes"), "1 a\n5 a\n3 a\n").unwrap();
        crate::difftest::cmd_capture(&cap(Some(1), true, vec![0x401000], "s1")).unwrap();
        std::fs::write(sc.join("s1.hashes"), "1 a\n2 a\n3 a\n").unwrap();
        std::fs::write(sc.join("bad.script"), "nothing\n").unwrap();
        assert!(cmd_record(&o, &["bad".into()]).is_err());
        std::fs::remove_file(sc.join("bad.script")).unwrap();

        let globals = parse_globals("addr,size,name\n0x497160,4,seed\n");
        let args = |native: &str, compare: bool, bisect: bool, twice: bool| ReplayArgs {
            which: vec![],
            native: native.into(),
            compare,
            bisect,
            twice,
            native_set: true,
        };
        assert!(cmd_replay(&o, &args("none", false, false, true), &globals).unwrap());
        assert!(!cmd_replay(&o, &args("0x4704dc", false, false, false), &globals).unwrap());
        assert!(!cmd_replay(&o, &args("0x45abb1", false, false, false), &globals).unwrap(), "screen only");
        // The three checks at once: an empty fixture directory passes, a changed hash fails.
        let v = |run_difftest: bool, ports: &[&str]| crate::validate::ValidateArgs {
            opts: o.clone(),
            difftest: crate::difftest::DifftestArgs {
                dir: d.join("no-fixtures"),
                opts: Default::default(),
                verbose: false,
                ports: vec![],
                jobs: 2,
            },
            which: vec![],
            run_difftest,
            run_replay: true,
            run_twice: true,
            esp_trace: run_difftest,
            ports: ports.iter().map(|p| p.to_string()).collect(),
        };
        assert!(crate::validate::cmd_validate(&v(true, &[])).unwrap());
        assert!(o.work.join("s1/user-none-run1").is_dir() && o.work.join("s1/user-all").is_dir());
        std::fs::write(sc.join("s1.hashes"), "1 a\n5 a\n3 a\n").unwrap();
        assert!(!crate::validate::cmd_validate(&v(false, &[])).unwrap());
        // --ports: only scenarios whose coverage holds a port; none without coverage is skipped.
        assert_eq!(crate::validate::reaches(&o, "s1", &[0x4704dc]), None);
        assert!(!crate::validate::cmd_validate(&v(false, &["0x4704dc"])).unwrap(), "no coverage: replayed");
        std::fs::write(o.work.join("s1/coverage.csv"), "block,size,count\n0x401000,6,3\n").unwrap();
        assert_eq!(crate::validate::reaches(&o, "s1", &[0x401005]), Some(true));
        assert!(crate::validate::cmd_validate(&v(false, &["0x4704dc"])).unwrap(), "not reached: not replayed");
        std::fs::write(o.work.join("s1/coverage.csv"), "block,size,count\n0x4704d0,16,3\n").unwrap();
        assert!(!crate::validate::cmd_validate(&v(false, &["0x4704dc"])).unwrap(), "reached: diverges");
        assert!(crate::validate::cmd_validate(&v(true, &["0x4704dc"])).is_ok_and(|ok| !ok), "no fixtures");
        std::fs::write(sc.join("s1.hashes"), "1 a\n2 a\n3 a\n").unwrap();
        assert!(crate::validate::cmd_validate(&v(false, &["0x4704dc"])).unwrap());
        assert!(crate::validate::cmd_validate(&v(false, &["nope"])).is_err());
        std::fs::remove_file(sc.join("s1.hashes")).unwrap();
        assert!(cmd_replay(&o, &args("none", false, false, false), &globals).unwrap());
        assert!(cmd_replay(&o, &args("0x46c11a", true, false, false), &globals).unwrap());
        assert!(!cmd_replay(&o, &args("0x4704dc,0x46c11a", true, true, false), &globals).unwrap());
        assert!(!cmd_replay(&o, &args("0x46c11a,0x4704dc", true, true, false), &globals).unwrap());
        // A screen divergence writes both frames as images.
        assert!(!cmd_replay(&o, &args("0x45abb1,0x46c11a", true, true, false), &globals).unwrap());
        let ppm = |t: &str| std::fs::read(o.work.join(format!("s1/{t}-frame2.ppm"))).unwrap();
        assert_eq!(diff_ppm(&ppm("orig"), &ppm("native")), "1 pixels differ in (1,0)-(1,0)");

        let funcs = d.join("functions.csv");
        std::fs::write(&funcs, "addr,region,size,lines,level,n_callers,callees,fp,imports,status,batch,name,rust,notes\n0x401000,game,16,1,0,0,,,,todo,,f1,,\n0x401100,game,32,1,0,0,,,,todo,,f2,,\n")
            .unwrap();
        cmd_coverage(&o, &[], "none", &funcs).unwrap();
        let out = std::fs::read_to_string(o.work.join("coverage-functions.csv")).unwrap();
        assert!(out.contains("0x401000,16,6,3,f1") && out.contains("0x401100,32,0,0,f2"));
        assert!(cmd_coverage(&o, &[], "none", &d.join("missing.csv")).is_err());
        cmd_stubs(&o, &[], "all", &funcs).unwrap();
        assert!(std::fs::read_to_string(o.work.join("stubs.csv")).unwrap().contains("win32,GetTickCount,native,2,s1"));
        assert!(cmd_stubs(&o, &[], "all", &d.join("missing.csv")).is_err());

        // A failing game run and a disc without WORLD are reported.
        let fail = d.join("fail-game.sh");
        std::fs::write(&fail, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&fail, std::fs::Permissions::from_mode(0o755)).unwrap();
        unsafe { std::env::set_var("RL_GAME_BIN", &fail) };
        assert!(cmd_record(&o, &[]).unwrap_err().to_string().contains("game run failed"));
        unsafe { std::env::set_var("RL_DISC", d.join("nodisc")) };
        assert!(cmd_record(&o, &[]).unwrap_err().to_string().contains("no WORLD"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
