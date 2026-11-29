//! `rl-tool record`, `replay` and `coverage` (P2-06, `rl_hybrid::lockstep`, `scenarios/README.md`).
//!
//! A scenario is `scenarios/<name>.script` (launch flags, length and the scripted input), the
//! recording made from it (`<name>.rec`: input events by frame, no game data) and the state hash
//! of every frame (`<name>.hashes`). Each run uses a fresh user directory under the work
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
        for k in ["RL_SCRIPT", "RL_RECORD", "RL_REPLAY", "RL_HASHES", "RL_STATE_DUMP", "RL_COVERAGE", "RL_CAPTURE"] {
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
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1).min(items.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(it) = items.get(i) else { break };
                    let r = f(it);
                    out.lock().expect("worker panicked")[i] = Some(r);
                }
            });
        }
    });
    out.into_inner().expect("worker panicked").into_iter().map(|r| r.expect("item not run")).collect()
}

pub(crate) fn read_hashes(p: &Path) -> Res<Vec<u64>> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    t.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| u64::from_str_radix(l.trim(), 16).map_err(|_| format!("{}: bad hash `{l}`", p.display()).into()))
        .collect()
}

/// The first frame (1-based) whose hashes differ, or where one list ends early.
pub fn first_divergence(a: &[u64], b: &[u64]) -> Option<u64> {
    let i = a.iter().zip(b).position(|(x, y)| x != y).or((a.len() != b.len()).then(|| a.len().min(b.len())))?;
    Some(i as u64 + 1)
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

/// Replays `rec` with `native`, returning the per-frame hashes.
fn replay_run(o: &Opts, name: &str, rec: &Path, native: &str, tag: &str, extra: &[(String, String)]) -> Res<Vec<u64>> {
    let dir = o.work.join(name);
    let hashes = dir.join(format!("{tag}.hashes"));
    let mut env = vec![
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
        let got = par_map(&jobs, o.jobs, |(n, t)| {
            let rec = o.scenarios.join(format!("{n}.rec"));
            replay_run(o, n, &rec, &a.native, t, &[]).map_err(|e| e.to_string())
        });
        for ((n, t), g) in jobs.iter().zip(got) {
            let g = g.map_err(|e| format!("{n}: {e}"))?;
            match read_hashes(&o.scenarios.join(format!("{n}.hashes"))).ok() {
                Some(w) => match first_divergence(&w, &g) {
                    None => println!("{n} [{t}, native {}]: {} frames identical to {n}.hashes", a.native, g.len()),
                    Some(f) => {
                        ok = false;
                        println!("{n} [{t}, native {}]: DIVERGES from {n}.hashes at frame {f}", a.native);
                    }
                },
                None => println!("{n} [{t}]: {} frames (no {n}.hashes to compare)", g.len()),
            }
        }
        return Ok(ok);
    }
    for n in &names {
        let rec = o.scenarios.join(format!("{n}.rec"));
        // Original against the selection.
        let pair = [("none".to_string(), "orig"), (a.native.clone(), "native")];
        let got = par_map(&pair, o.jobs, |(sel, tag)| replay_run(o, n, &rec, sel, tag, &[]).map_err(|e| e.to_string()));
        let [orig, nat]: [Vec<u64>; 2] = got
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
        println!("{n}: native `{}` DIVERGES at frame {f} (of {})", a.native, orig.len());
        if f as usize <= orig.len().min(nat.len()) {
            let dumps: Vec<_> = pair
                .iter()
                .map(|(sel, tag)| {
                    let p = o.work.join(n).join(format!("{tag}-frame{f}.dump"));
                    (sel.clone(), tag.to_string(), p)
                })
                .collect();
            let res = par_map(&dumps, o.jobs, |(sel, tag, p)| {
                let extra = [("RL_STATE_DUMP".to_string(), format!("{f}:{}", p.display()))];
                replay_run(o, n, &rec, sel, &format!("{tag}-dump"), &extra).map_err(|e| e.to_string())
            });
            for r in res {
                r.map_err(|e| format!("{n}: {e}"))?;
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
    let mut v: Vec<Function> = text
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            if f.get(1) != Some(&"game") {
                return None;
            }
            Some(Function {
                addr: u32::from_str_radix(f[0].trim_start_matches("0x"), 16).ok()?,
                size: f.get(2)?.parse().ok()?,
                name: f.get(11).unwrap_or(&"").to_string(),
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
    let names = pick(&o.scenarios, "rec", which)?;
    let funcs =
        parse_functions(&std::fs::read_to_string(functions).map_err(|e| format!("{}: {e}", functions.display()))?);
    let res = par_map(&names, o.jobs, |n| {
        let csv = o.work.join(n).join("coverage.csv");
        let rec = o.scenarios.join(format!("{n}.rec"));
        let extra = [("RL_COVERAGE".to_string(), csv.display().to_string())];
        replay_run(o, n, &rec, native, "coverage", &extra).map_err(|e| e.to_string()).map(|_| csv)
    });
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
        let blocks: BTreeMap<u32, (u32, u64)> = parse_blocks("block,size,count\n0x401000,6,3\n0x40100c,8,1\n")
            .into_iter()
            .map(|(a, s, c)| (a, (s, c)))
            .collect();
        assert_eq!(roll_up(&f, &blocks), vec![(10, 3), (0, 0)]);
    }

    #[test]
    fn par_map_keeps_order() {
        assert_eq!(par_map(&[1, 2, 3, 4, 5], 2, |x| x * 10), vec![10, 20, 30, 40, 50]);
    }
}
