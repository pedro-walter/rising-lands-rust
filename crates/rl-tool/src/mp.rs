//! `rl-tool mp-pair`, `mp-compare` and `mp-diff` (MP-01): two copies of the game on loopback, one
//! hosting and one joining, each following its own script, and what their memory says about drift.
//!
//! This is the one tool that opens sockets. It is opt-in and local: not part of `validate`,
//! `tools/ci-local.sh` or CI. Every socket is on 127.0.0.1 (`RL_NET_LOOPBACK`), UPnP is off
//! (`RL_NO_UPNP`), the port is a free one. Its output (traces, dumps, screens, logs) goes under the
//! work directory (`local/mp` by default): game memory, never to be committed.
//!
//! A pair is `scenarios/mp-pair/NAME.host.script` and `NAME.join.script` (the scenario format:
//! `args`, `ticks`, `<tick>t:<action>` lines; `$OUT` stands for the run's directory). Both copies
//! run in lockstep mode (virtual clock) with the real network (`RL_MP_NET`) and paced to the wall
//! clock (`RL_REALTIME`), so the lobbies see each other as players would. A script lines itself up
//! with the other peer with `wait:` (`players N`, `sessions N`, `screen X`, and `steps`, after which
//! its clock counts game steps: input then reaches the same game step on every run). See
//! `rl_hybrid::mp`.

use crate::Res;
use crate::difftest::game_bin;
use crate::replay::{Global, Script, annotate, diff_dumps};
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Options of `mp-pair`.
#[derive(Clone, Debug)]
pub struct PairOpts {
    pub scenarios: PathBuf,
    pub work: PathBuf,
    pub native: String,
    /// Game steps to dump state and screen at (`RL_MP_DUMPS`).
    pub dumps: String,
    /// Seconds before both copies are stopped.
    pub timeout: u64,
    pub name: String,
}

/// One line of a trace (`rl_hybrid::mp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub step: u64,
    pub frame: u64,
    pub counter: u32,
    pub state: u64,
    pub shared: u64,
    pub screen: u64,
}

pub fn parse_trace(text: &str) -> Vec<Step> {
    text.lines()
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            let hex = |i: usize| w.get(i).and_then(|v| u64::from_str_radix(v, 16).ok());
            Some(Step {
                step: w.first()?.parse().ok()?,
                frame: w.get(1)?.parse().ok()?,
                counter: u32::from_str_radix(w.get(2)?, 16).ok()?,
                state: hex(3)?,
                shared: hex(4)?,
                screen: hex(5)?,
            })
        })
        .collect()
}

fn read_trace(dir: &Path) -> Res<Vec<Step>> {
    let p = dir.join("trace.txt");
    Ok(parse_trace(&std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?))
}

/// A port free on 127.0.0.1 for both TCP and UDP (the host listens on one, discovery on the other).
fn free_port() -> Res<u16> {
    for _ in 0..50 {
        let t = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = t.local_addr()?.port();
        if UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return Ok(port);
        }
    }
    Err("no free port on 127.0.0.1".into())
}

/// The script's steps, `$OUT` replaced by `out`.
fn load_script(p: &Path, out: &Path) -> Res<Script> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut s = Script::parse(&text)?;
    s.steps = s.steps.replace("$OUT", &out.display().to_string());
    Ok(s)
}

/// Starts one copy. Its log goes to `dir.log`.
fn spawn(s: &Script, dir: &Path, port: u16, o: &PairOpts) -> Res<Child> {
    let disc = std::env::var_os("RL_DISC").map_or_else(|| PathBuf::from("original"), PathBuf::from);
    if !["WORLD", "World", "world"].iter().any(|w| disc.join(w).is_dir()) {
        return Err(format!("no WORLD folder in the disc root {}: set RL_DISC", disc.display()).into());
    }
    let user = dir.join("user");
    std::fs::create_dir_all(&user)?;
    let log = std::fs::File::create(dir.with_extension("log"))?;
    let mut c = Command::new(game_bin()?);
    c.args(&s.args);
    for k in ["RL_RECORD", "RL_REPLAY", "RL_HASHES", "RL_EXPECT_HASHES", "RL_STATE_DUMP", "RL_SCREEN_DUMP", "RL_JOIN"] {
        c.env_remove(k);
    }
    c.env("RL_HEADLESS", "1")
        .env("RL_USERDIR", &user)
        .env("RL_SCRIPT", &s.steps)
        .env("RL_TICKS", s.ticks.to_string())
        .env("RL_NATIVE", &o.native)
        .env("RL_LOCKSTEP", "1")
        .env("RL_MP_NET", "1")
        .env("RL_NET_LOOPBACK", "1")
        .env("RL_NO_UPNP", "1")
        .env("RL_NET_PORT", port.to_string())
        .env("RL_REALTIME", "1")
        .env("RL_MP_TRACE", dir)
        .env("RL_MP_DUMPS", &o.dumps)
        .stdout(Stdio::null())
        .stderr(log);
    Ok(c.spawn()?)
}

/// Waits for `child` until `deadline`, then stops it (by its own handle: only what we started).
fn wait_or_stop(child: &mut Child, deadline: Instant, what: &str) -> Res<bool> {
    loop {
        if let Some(st) = child.try_wait()? {
            if !st.success() {
                eprintln!("{what}: exited with {st}");
            }
            return Ok(st.success());
        }
        if Instant::now() >= deadline {
            eprintln!("{what}: still running at the timeout, stopped");
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Runs the pair `o.name` and compares the two peers. The run's directory is
/// `<work>/<name>-<native>`, with `host/` and `join/` (trace, dumps, user directory) and their logs.
pub fn cmd_mp_pair(o: &PairOpts, globals: &[Global]) -> Res<bool> {
    let dir = o.work.join(format!("{}-{}", o.name, o.native.replace(',', "+")));
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    let (hd, jd) = (dir.join("host"), dir.join("join"));
    std::fs::create_dir_all(&hd)?;
    std::fs::create_dir_all(&jd)?;
    let hs = load_script(&o.scenarios.join(format!("{}.host.script", o.name)), &dir)?;
    let js = load_script(&o.scenarios.join(format!("{}.join.script", o.name)), &dir)?;
    let port = free_port()?;
    println!("{}: port {port}, ports {}, in {}", o.name, o.native, dir.display());
    let t0 = Instant::now();
    let deadline = t0 + Duration::from_secs(o.timeout);
    let mut host = spawn(&hs, &hd, port, o)?;
    // The joiner looks for the session from its own start; the host needs a moment to be listed.
    std::thread::sleep(Duration::from_millis(500));
    let mut join = match spawn(&js, &jd, port, o) {
        Ok(c) => c,
        Err(e) => {
            let _ = host.kill();
            let _ = host.wait();
            return Err(e);
        }
    };
    let ok_h = wait_or_stop(&mut host, deadline, "host")?;
    let ok_j = wait_or_stop(&mut join, deadline, "join")?;
    println!("  ran {:.0} s; host {}, join {}", t0.elapsed().as_secs_f64(), ok(ok_h), ok(ok_j));
    let same = report_peers(&hd, &jd, globals)?;
    Ok(ok_h && ok_j && same)
}

fn ok(b: bool) -> &'static str {
    if b { "ok" } else { "FAILED" }
}

/// The first step at which the shared hashes of `a` and `b` differ (by step number), and how many
/// steps both have.
pub fn first_drift(a: &[Step], b: &[Step]) -> (Option<u64>, usize) {
    let bm: BTreeMap<u64, &Step> = b.iter().map(|s| (s.step, s)).collect();
    let mut both = 0;
    for s in a {
        let Some(t) = bm.get(&s.step) else { continue };
        both += 1;
        if s.shared != t.shared {
            return (Some(s.step), both);
        }
    }
    (None, both)
}

/// Host against joiner: steps in common, the first drift of the shared state, and at the dumps
/// the bytes that differ (local ranges marked).
fn report_peers(hd: &Path, jd: &Path, globals: &[Global]) -> Res<bool> {
    let (h, j) = (read_trace(hd)?, read_trace(jd)?);
    let (drift, both) = first_drift(&h, &j);
    println!("  steps: host {}, join {}, in common {both}", h.len(), j.len());
    match drift {
        None if both > 0 => println!("  shared state identical at every common step"),
        None => println!("  NO COMMON STEP: the game did not start on both"),
        Some(s) => println!("  FIRST DRIFT at step {s}"),
    }
    for step in dumped_steps(hd) {
        let (a, b) = (hd.join(format!("state-{step}.bin")), jd.join(format!("state-{step}.bin")));
        if b.exists() {
            println!("  step {step}, host vs join:");
            diff_files(&a, &b, globals, 40)?;
        }
    }
    Ok(both > 0 && drift.is_none())
}

fn dumped_steps(dir: &Path) -> Vec<u64> {
    let mut v: Vec<u64> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let n = e.ok()?.file_name().into_string().ok()?;
            n.strip_prefix("state-")?.strip_suffix(".bin")?.parse().ok()
        })
        .collect();
    v.sort_unstable();
    v
}

fn read_dump(p: &Path) -> Res<Vec<(u32, Vec<u8>)>> {
    let d = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(rl_hybrid::lockstep::parse_dump(&d).map_err(|e| format!("{}: {e}", p.display()))?)
}

/// The local range (`LOCAL_STATE`) that holds `addr`, if any.
pub fn local_name(addr: u32) -> Option<&'static str> {
    rl_game::layout::multiplayer::LOCAL_STATE
        .iter()
        .find(|l| (0..l.count).any(|i| (l.addr + i * l.stride..l.addr + i * l.stride + l.len).contains(&addr)))
        .map(|l| l.what)
}

/// The local ranges written next to a state dump (`state-N.bin` -> `local-N.txt`), if any.
fn local_heap_of(dump: &Path) -> Vec<(u32, u32)> {
    let name = dump.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let Some(n) = name.strip_prefix("state-") else { return Vec::new() };
    let p = dump.with_file_name(format!("local-{}", n.replace(".bin", ".txt")));
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(' ')?;
            Some((u32::from_str_radix(a, 16).ok()?, u32::from_str_radix(b, 16).ok()?))
        })
        .collect()
}

/// Prints the differing ranges of two state dumps, shared ones first, at most `max` lines of each.
/// Local: the image's `LOCAL_STATE`, and the heap ranges either run listed as local at that dump.
pub fn diff_files(a: &Path, b: &Path, globals: &[Global], max: usize) -> Res<usize> {
    let (da, db) = (read_dump(a)?, read_dump(b)?);
    let d = diff_dumps(&da, &db);
    let mut local_ranges = local_heap_of(a);
    local_ranges.extend(local_heap_of(b));
    for l in rl_game::layout::multiplayer::LOCAL_STATE {
        local_ranges.extend((0..l.count).map(|i| (l.addr + i * l.stride, l.addr + i * l.stride + l.len)));
    }
    local_ranges.sort_unstable();
    let is_local = |x: u32| {
        let i = local_ranges.partition_point(|r| r.0 <= x);
        local_ranges[..i].iter().rev().take(64).any(|r| x < r.1)
    };
    // The differing bytes that are not local, merged as `diff_dumps` merges.
    let bm: std::collections::HashMap<u32, &Vec<u8>> = db.iter().map(|(k, v)| (*k, v)).collect();
    let mut shared: Vec<(u32, u32, u32)> = Vec::new();
    for (start, x) in &da {
        let Some(y) = bm.get(start) else { continue };
        for i in 0..x.len().max(y.len()) {
            let at = start + i as u32;
            if x.get(i) == y.get(i) || is_local(at) {
                continue;
            }
            match shared.last_mut() {
                Some(r) if r.2 == *start && at - (r.0 + r.1) <= 16 => r.1 = at - r.0 + 1,
                _ => shared.push((at, 1, *start)),
            }
        }
    }
    // Blocks of one side only are reported whole, unless local.
    shared.extend(d.iter().filter(|(addr, len, range)| {
        addr == range
            && !is_local(*addr)
            && (!bm.contains_key(range) || !da.iter().any(|(k, _)| k == range))
            && *len > 0
    }));
    let local: Vec<_> = d.iter().filter(|(addr, _, _)| is_local(*addr)).collect();
    println!("    {} differing ranges: {} shared, {} local", d.len(), shared.len(), local.len());
    for (addr, len, range) in shared.iter().take(max) {
        println!("    {addr:#010x} +{len:<5} {}", annotate(globals, *addr, *range));
    }
    if shared.len() > max {
        println!("    ... {} more shared", shared.len() - max);
    }
    for (addr, len, _) in local.iter().take(max.min(8)) {
        println!("    {addr:#010x} +{len:<5} local: {}", local_name(*addr).unwrap_or("heap"));
    }
    Ok(shared.len())
}

/// `mp-compare A B`: two runs of the same pair (say ports off and ports on): the host's shared
/// hashes against the host's, the joiner's against the joiner's, step by step.
pub fn cmd_mp_compare(a: &Path, b: &Path) -> Res<bool> {
    let mut same = true;
    for side in ["host", "join"] {
        let (x, y) = (read_trace(&a.join(side))?, read_trace(&b.join(side))?);
        let (drift, both) = first_drift(&x, &y);
        match drift {
            None => println!("{side}: {both} common steps, shared state identical ({} and {} steps)", x.len(), y.len()),
            Some(s) => {
                println!("{side}: FIRST DIFFERENCE at step {s} of {both}");
                same = false;
            }
        }
        same &= both > 0;
    }
    Ok(same)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(step: u64, shared: u64) -> Step {
        Step { step, frame: step + 100, counter: step as u32 + 1, state: 0, shared, screen: 0 }
    }

    #[test]
    fn traces_parse_and_drift_is_found_by_step() {
        let t = parse_trace("1 360 2 e84b67e48bfb98d5 0000000000000001 85b1fd2d22bcab72\nbad line\n2 361 3 0 2 0\n");
        assert_eq!(t.len(), 2);
        assert_eq!(
            t[0],
            Step { step: 1, frame: 360, counter: 2, state: 0xe84b67e48bfb98d5, shared: 1, screen: 0x85b1fd2d22bcab72 }
        );
        assert_eq!(first_drift(&[st(1, 5), st(2, 6), st(3, 7)], &[st(2, 6), st(3, 8)]), (Some(3), 2));
        assert_eq!(first_drift(&[st(1, 5), st(2, 6)], &[st(1, 5), st(2, 6), st(3, 1)]), (None, 2));
        assert_eq!(first_drift(&[st(1, 5)], &[]), (None, 0));
    }
}
