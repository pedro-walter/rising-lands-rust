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
//!
//! P6-84: `log-has TEXT`, in either script: that copy's log must hold it, or the pair fails; and `env RL_FRONTEND=1` with
//! `RL_PLAYER_FEATURES=1`, for a copy with the keys and panels of a window.
//!
//! MP-02 adds three lines a pair's scripts may have ([`Extra`]), P6-45 a fourth: `env KEY=VALUE` (an `RL_MP_*`,
//! `RL_NET_BUILD` or `RL_RULES` setting for that copy), `user-copy PATH` (the installed file `PATH` copied into
//! that copy's user directory with its last byte changed: other game files), `mod-copy PATH` (the
//! same, into a mod of that copy's), and, in the host's
//! script, `expect resync` (a drift is caused on purpose: it must be repaired) or `expect refused`
//! (the joiner must be refused). A pair passes when both copies end normally, and: by default, no
//! drift at any common step and no desync in the logs; `resync`, a resync, and no drift from the
//! last resync to the end; `refused`, the refusal in the joiner's log and no game.

use crate::Res;
use crate::difftest::game_bin;
use crate::mp_relay::{Line, LineOpts, Pace, Way, stand_in, steps_in, wait_for_code};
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
    /// Game steps to dump state and screen at (`RL_MP_DUMPS`).
    pub dumps: String,
    /// Seconds before both copies are stopped.
    pub timeout: u64,
    pub name: String,
    /// Over a relay (P6-50) or a slow line (P6-78).
    pub line: LineOpts,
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

/// A port on 127.0.0.1 for one copy of a pair, for TCP and UDP, that no other pair is given while this lives.
struct Port {
    number: u16,
    /// Bound on the next port, which stands for this one: the copy binds its own only later, or, looking for a session,
    /// never. Another pair with the same number would find this pair's host.
    _held: UdpSocket,
}

impl Port {
    /// Below the ports that systems hand out by themselves.
    const FIRST: u16 = 20_000;
    const PAIRS: u16 = 6_000;

    fn take() -> Res<Port> {
        let start = std::process::id();
        for i in 0..Port::PAIRS as u32 {
            let number = Port::FIRST + (start.wrapping_add(i) % Port::PAIRS as u32) as u16 * 2;
            let Ok(held) = UdpSocket::bind((Ipv4Addr::LOCALHOST, number + 1)) else { continue };
            if TcpListener::bind((Ipv4Addr::LOCALHOST, number)).is_ok()
                && UdpSocket::bind((Ipv4Addr::LOCALHOST, number)).is_ok()
            {
                return Ok(Port { number, _held: held });
            }
        }
        Err("no free port on 127.0.0.1".into())
    }
}

/// What a pair's script says besides the scenario format (MP-02, see the module doc).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    pub env: Vec<(String, String)>,
    pub user_copies: Vec<String>,
    /// Under the install, and under a mod's folder.
    pub mod_copies: Vec<String>,
    /// What the copy's log must hold.
    pub log_has: Vec<String>,
    pub expect: Expect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Expect {
    #[default]
    Same,
    Resync,
    Refused,
}

/// Takes the [`Extra`] lines out of a script's text.
pub fn split_extra(text: &str) -> Res<(String, Extra)> {
    let mut x = Extra::default();
    let mut rest = String::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(kv) = t.strip_prefix("env ") {
            let (k, v) = kv.trim().split_once('=').ok_or_else(|| format!("`{t}`: env KEY=VALUE"))?;
            const ALLOWED: [&str; 4] = ["RL_NET_BUILD", "RL_RULES", "RL_FRONTEND", "RL_PLAYER_FEATURES"];
            if !(k.starts_with("RL_MP_") || ALLOWED.contains(&k)) {
                return Err(format!("`{t}`: only RL_MP_* and {} may be set", ALLOWED.join(", ")).into());
            }
            x.env.push((k.to_string(), v.to_string()));
        } else if let Some((what, p)) = t.split_once(' ').filter(|x| matches!(x.0, "user-copy" | "mod-copy")) {
            let p = p.trim();
            if p.is_empty() || p.contains("..") || p.starts_with('/') {
                return Err(format!("`{t}`: a path under the install").into());
            }
            if what == "mod-copy" { &mut x.mod_copies } else { &mut x.user_copies }.push(p.to_string());
        } else if let Some(s) = t.strip_prefix("log-has ") {
            x.log_has.push(s.trim().to_string());
        } else if let Some(e) = t.strip_prefix("expect ") {
            x.expect = match e.trim() {
                "resync" => Expect::Resync,
                "refused" => Expect::Refused,
                _ => return Err(format!("`{t}`: expect resync or refused").into()),
            };
        } else {
            rest.push_str(line);
            rest.push('\n');
        }
    }
    Ok((rest, x))
}

/// The script's steps, `$OUT` replaced by `out`, and its [`Extra`] lines.
fn load_script(p: &Path, out: &Path) -> Res<(Script, Extra)> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let (text, extra) = split_extra(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut s = Script::parse(&text)?;
    s.steps = s.steps.replace("$OUT", &out.display().to_string());
    Ok((s, extra))
}

/// Where a pair's game and files come from: the environment's, or a test's stand-ins.
#[derive(Clone, Debug, Default)]
pub struct Env {
    /// The game binary; `None`: [`game_bin`].
    pub game: Option<PathBuf>,
    /// `RL_DISC`, the disc root.
    pub disc: PathBuf,
    /// `RL_INSTALL`, for `user-copy`.
    pub install: Option<PathBuf>,
}

impl Env {
    fn from_env() -> Env {
        Env {
            game: None,
            disc: std::env::var_os("RL_DISC").map_or_else(|| PathBuf::from("original"), PathBuf::from),
            install: std::env::var_os("RL_INSTALL").map(PathBuf::from),
        }
    }
}

/// `user-copy` and `mod-copy`: the installed file at `rel` into the folder `user`, its last byte changed.
fn user_copy(rel: &str, install: Option<&Path>, user: &Path) -> Res<()> {
    let install = install.ok_or("user-copy and mod-copy need RL_INSTALL")?;
    let src = install.join(rel);
    let mut d = std::fs::read(&src).map_err(|e| format!("{}: {e}", src.display()))?;
    if let Some(b) = d.last_mut() {
        *b ^= 0xff;
    }
    let dst = user.join(rel);
    std::fs::create_dir_all(dst.parent().unwrap_or(user))?;
    std::fs::write(&dst, d)?;
    Ok(())
}

/// Starts one copy, `more` added to its environment. Its log goes to `dir.log`.
fn spawn(
    (s, x): &(Script, Extra),
    dir: &Path,
    port: u16,
    o: &PairOpts,
    env: &Env,
    more: BTreeMap<&str, String>,
) -> Res<Child> {
    let disc = &env.disc;
    if !["WORLD", "World", "world"].iter().any(|w| disc.join(w).is_dir()) {
        return Err(format!("no WORLD folder in the disc root {}: set RL_DISC", disc.display()).into());
    }
    let user = dir.join("user");
    std::fs::create_dir_all(&user)?;
    for rel in &x.user_copies {
        user_copy(rel, env.install.as_deref(), &user)?;
    }
    for rel in &x.mod_copies {
        user_copy(rel, env.install.as_deref(), &user.join("mods/pair"))?;
    }
    let log = std::fs::File::create(dir.with_extension("log"))?;
    let game = match &env.game {
        Some(g) => g.clone(),
        None => game_bin()?,
    };
    Ok(command(&game, (s, x), dir, port, o).envs(more).stderr(log).spawn()?)
}

/// The command line and environment of one copy.
fn command(game: &Path, (s, x): (&Script, &Extra), dir: &Path, port: u16, o: &PairOpts) -> Command {
    let mut c = Command::new(game);
    c.args(&s.args);
    for k in ["RL_RECORD", "RL_REPLAY", "RL_HASHES", "RL_EXPECT_HASHES", "RL_STATE_DUMP", "RL_SCREEN_DUMP", "RL_JOIN"] {
        c.env_remove(k);
    }
    for k in [
        "RL_MP_SEEDS",
        "RL_MP_RESYNC",
        "RL_MP_CHECK_EVERY",
        "RL_MP_AHEAD",
        "RL_NET_BUILD",
        "RL_RULES",
        "RL_MODS",
        "RL_RELAY",
    ] {
        c.env_remove(k);
    }
    c.env_remove("RL_FRONTEND").env_remove("RL_PLAYER_FEATURES");
    // Every step is compared in a pair, unless the script says otherwise.
    c.env("RL_MP_CHECK_EVERY", "1");
    for (k, v) in &x.env {
        c.env(k, v);
    }
    c.env("RL_HEADLESS", "1")
        .env("RL_USERDIR", dir.join("user"))
        .env("RL_SCRIPT", &s.steps)
        .env("RL_TICKS", s.ticks.to_string())
        .env("RL_LOCKSTEP", "1")
        .env("RL_MP_NET", "1")
        .env("RL_NET_LOOPBACK", "1")
        .env("RL_NO_UPNP", "1")
        .env("RL_NET_PORT", port.to_string())
        .env("RL_REALTIME", "1")
        .env("RL_MP_TRACE", dir)
        .env("RL_MP_DUMPS", &o.dumps)
        .stdout(Stdio::null());
    c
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
            eprintln!("{what}: did not end by itself, stopped");
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Runs the pair `o.name` and compares the two peers. The run's directory is
/// `<work>/<name>`, with `host/` and `join/` (trace, dumps, user directory) and their logs.
pub fn cmd_mp_pair(o: &PairOpts, globals: &[Global]) -> Res<bool> {
    mp_pair(o, globals, &Env::from_env())
}

/// [`cmd_mp_pair`] with the game and its folders from `env`.
fn mp_pair(o: &PairOpts, globals: &[Global], env: &Env) -> Res<bool> {
    let dir = o.work.join(&o.name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    let (hd, jd) = (dir.join("host"), dir.join("join"));
    std::fs::create_dir_all(&hd)?;
    std::fs::create_dir_all(&jd)?;
    let mut hs = load_script(&o.scenarios.join(format!("{}.host.script", o.name)), &dir)?;
    let js = load_script(&o.scenarios.join(format!("{}.join.script", o.name)), &dir)?;
    if o.line.relayed && hs.1.expect == Expect::Refused {
        // The joiner starts once there is a code, and the host's script waits for nobody.
        stay_longer(&mut hs.0, 1200);
    }
    let (hosts, joins) = (Port::take()?, Port::take()?);
    let port = hosts.number;
    println!("{}: port {port}, in {}", o.name, dir.display());
    let t0 = Instant::now();
    let deadline = t0 + Duration::from_secs(o.timeout);
    let way = o.line.relayed.then(|| Way::open(o.line)).transpose()?;
    let mut host = spawn(&hs, &hd, port, o, env, way.as_ref().map(Way::host_env).unwrap_or_default())?;
    let mut direct = None;
    let joined = match &way {
        // The joiner looks for the session from its own start; the host needs a moment to be listed.
        None => {
            std::thread::sleep(Duration::from_millis(500));
            joiners_port(port, o.line).and_then(|(port, line)| {
                direct = line;
                spawn(&js, &jd, port, o, env, BTreeMap::new())
            })
        }
        // On a port of its own: the host is not found there.
        Some(w) => wait_for_code(&hd.with_extension("log"), || matches!(host.try_wait(), Ok(None)))
            .and_then(|code| spawn(&js, &jd, joins.number, o, env, w.join_env(&code))),
    };
    let mut join = match joined {
        Ok(c) => c,
        Err(e) => {
            let _ = host.kill();
            let _ = host.wait();
            return Err(e);
        }
    };
    let line = way.as_ref().map(|w| &w.line).or(direct.as_ref());
    let first = watch((way.as_ref(), line), o.line.vanish, (&mut host, &hd), (&mut join, &jd), deadline)?;
    // The one whose line fell silent on purpose has no end of its script to come to.
    let limit = if o.line.vanish.is_some() { deadline } else { deadline.min(first + AFTER) };
    let ok_h = wait_or_stop(&mut host, limit, "host")?;
    let ok_j = wait_or_stop(&mut join, limit, "join")?;
    println!("  ran {:.0} s; host {}, join {}", t0.elapsed().as_secs_f64(), ok(ok_h), ok(ok_j));
    let same = report_peers(&hd, &jd, globals, hs.1.expect, &dir)?;
    let told = [(&hs.1, &hd), (&js.1, &jd)].map(|(x, side)| {
        let log = std::fs::read(side.with_extension("log")).unwrap_or_default();
        let missing = missing_in(&String::from_utf8_lossy(&log), &x.log_has);
        missing.iter().for_each(|s| println!("  NOT IN {}: {s}", side.with_extension("log").display()));
        missing.is_empty()
    });
    Ok(ok_h && ok_j && same && told == [true; 2])
}

/// The texts that no line of `log` has.
fn missing_in<'a>(log: &str, texts: &'a [String]) -> Vec<&'a String> {
    texts.iter().filter(|t| !log.contains(t.as_str())).collect()
}

/// Puts off the end of a script by `ticks`.
fn stay_longer(s: &mut Script, ticks: u64) {
    if let Some((before, at)) = s.steps.strip_suffix("t:quit").map(|r| r.rsplit_once(';').unwrap_or(("", r)))
        && let Ok(at) = at.parse::<u64>()
    {
        s.steps = format!("{before};{}t:quit", at + ticks);
        s.ticks += ticks;
    }
}

/// Where a direct pair's joiner looks for the host that listens on `port`: there, or over a slow line.
fn joiners_port(port: u16, o: LineOpts) -> Res<(u16, Option<Line>)> {
    if o.delay == Default::default() && o.vanish.is_none() {
        return Ok((port, None));
    }
    let host = (Ipv4Addr::LOCALHOST, port).into();
    let line = Line::to(host, o.delay)?;
    Ok((stand_in(host, line.address)?, Some(line)))
}

/// How long a copy may go on after the other has ended: the scripts of a pair end within seconds of each other. One that
/// goes on has come to a stop somewhere, and would otherwise end by its limit of ticks and count as well.
const AFTER: Duration = Duration::from_secs(120);

/// Follows a pair until the host ends, or for [`AFTER`] once the joiner has: its pace, the relay's traffic, and the joiner's
/// line, which falls silent after `vanish` steps. Answers when the first of the two ended.
fn watch(
    (w, line): (Option<&Way>, Option<&Line>),
    vanish: Option<usize>,
    (host, hd): (&mut Child, &Path),
    (join, jd): (&mut Child, &Path),
    deadline: Instant,
) -> Res<Instant> {
    let mut pace = Pace::default();
    let mut vanished = false;
    let mut first = None;
    while host.try_wait()?.is_none() && Instant::now() < deadline {
        if first.is_none() && join.try_wait()?.is_some() {
            first = Some(Instant::now());
        }
        if vanish.is_none() && first.is_some_and(|t: Instant| t.elapsed() > AFTER) {
            break;
        }
        pace.see(Instant::now(), steps_in(hd), w.map_or(0, |w| w.relay.stats().bytes));
        if !vanished && vanish.is_some_and(|n| steps_in(jd) >= n) {
            vanished = true;
            line.iter().for_each(|l| l.fall_silent());
            println!("  the joiner's line fell silent after {} of its steps", steps_in(jd));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some((steps, bytes)) = pace.rates() {
        println!("  pace: {steps:.1} steps/s, longest pause {:.1} s", pace.longest.as_secs_f64());
        if let Some(w) = w {
            println!(
                "  relay: {:.2} KB/s = {:.1} MB an hour, {} bytes in all",
                bytes / 1e3,
                bytes * 3600.0 / 1e6,
                w.relay.stats().bytes
            );
        }
    }
    Ok(first.unwrap_or_else(Instant::now))
}

/// What the copies' logs say about keeping in step (`rl_hybrid::netsync`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncLog {
    /// Mismatches the host found, by step.
    pub desyncs: Vec<u64>,
    /// Resyncs the joiner did (by counter value).
    pub resynced: Vec<u64>,
    pub refused: bool,
}

pub fn parse_sync_log(host: &str, join: &str) -> SyncLog {
    let num = |l: &str, key: &str| {
        l.split(key).nth(1).and_then(|r| r.trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
    };
    SyncLog {
        desyncs: host.lines().filter_map(|l| num(l, "[mp] DESYNC at step")).collect(),
        resynced: join.lines().filter_map(|l| num(l, "[mp] resynced at step")).collect(),
        refused: join.contains(rl_hybrid::net::REFUSED),
    }
}

/// What a copy's log says about commands sent ahead (fix C55): how far at first and each change of that, and the last
/// count of how long orders took.
pub fn ahead_lines(log: &str) -> Vec<&str> {
    let lines = || log.lines().filter_map(|l| l.strip_prefix("[mp] "));
    let first = lines().filter_map(|l| l.rsplit_once(", ")).map(|l| l.1).find(|l| l.starts_with("commands "));
    let changes = lines().filter(|l| l.starts_with("commands ")).take(8);
    first.into_iter().chain(changes).chain(lines().rfind(|l| l.contains(" orders run, "))).collect()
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

/// The common steps (by counter) at which `a` and `b` differ.
pub fn drifting(a: &[Step], b: &[Step]) -> Vec<(u64, u32)> {
    let bm: BTreeMap<u64, &Step> = b.iter().map(|s| (s.step, s)).collect();
    a.iter().filter(|s| bm.get(&s.step).is_some_and(|t| t.shared != s.shared)).map(|s| (s.step, s.counter)).collect()
}

/// Host against joiner: steps in common, the first drift of the shared state, what the logs say
/// about desyncs and resyncs, and at the dumps the bytes that differ (local ranges marked).
fn report_peers(hd: &Path, jd: &Path, globals: &[Global], expect: Expect, dir: &Path) -> Res<bool> {
    let (h, j) = (read_trace(hd)?, read_trace(jd)?);
    let (drift, both) = first_drift(&h, &j);
    println!("  steps: host {}, join {}, in common {both}", h.len(), j.len());
    match drift {
        None if both > 0 => println!("  shared state identical at every common step"),
        None => println!("  NO COMMON STEP: the game did not start on both"),
        Some(s) => println!("  FIRST DRIFT at step {s}"),
    }
    let read = |side: &str| std::fs::read_to_string(dir.join(format!("{side}.log"))).unwrap_or_default();
    let log = parse_sync_log(&read("host"), &read("join"));
    for side in ["host", "join"] {
        for l in ahead_lines(&read(side)) {
            println!("  {side}: {l}");
        }
    }
    let bad = drifting(&h, &j);
    println!(
        "  netsync: {} desync(s) found by the host (counters {:?}), {} resync(s) by the joiner (counters {:?}){}",
        log.desyncs.len(),
        log.desyncs,
        log.resynced.len(),
        log.resynced,
        if log.refused { ", the joiner was REFUSED" } else { "" }
    );
    if !bad.is_empty() {
        let (first, last) = (bad[0], bad[bad.len() - 1]);
        println!(
            "  {} drifting step(s): steps {}..={} (counters {:#x}..={:#x})",
            bad.len(),
            first.0,
            last.0,
            first.1,
            last.1
        );
    }
    let verdict = match expect {
        Expect::Same => both > 0 && drift.is_none() && log.desyncs.is_empty(),
        Expect::Resync => {
            let last = log.resynced.last().copied();
            let after: Vec<&Step> = h.iter().filter(|s| last.is_some_and(|r| s.counter as u64 >= r)).collect();
            let clean = bad.iter().all(|b| last.is_some_and(|r| (b.1 as u64) < r));
            println!(
                "  expected a repaired drift: {}",
                if last.is_some() && clean && !after.is_empty() && !bad.is_empty() {
                    format!("drift from step {} repaired, identical for the {} steps after", bad[0].0, after.len())
                } else {
                    "NOT SEEN".to_string()
                }
            );
            last.is_some() && clean && !after.is_empty() && !bad.is_empty()
        }
        Expect::Refused => {
            println!("  expected a refusal: {}", if log.refused && both == 0 { "seen" } else { "NOT SEEN" });
            log.refused && both == 0
        }
    };
    for step in dumped_steps(hd) {
        let (a, b) = (hd.join(format!("state-{step}.bin")), jd.join(format!("state-{step}.bin")));
        if b.exists() {
            println!("  step {step}, host vs join:");
            diff_files(&a, &b, globals, 40)?;
        }
    }
    Ok(verdict)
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

/// `mp-compare A B`: two runs of the same pair (say two builds): the host's shared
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

#[cfg(all(test, unix))] // the stand-in game is a shell script
#[path = "mp_tests.rs"]
mod pair_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn st(step: u64, shared: u64) -> Step {
        Step { step, frame: step + 100, counter: step as u32 + 1, state: 0, shared, screen: 0 }
    }

    #[test]
    fn extra_lines_are_taken_out_of_a_script() {
        let (rest, x) = split_extra(
            "args --skip-intro\nenv RL_MP_RESYNC=0\nuser-copy WORLD/NET/A.NET\nmod-copy A.TXT\nexpect resync\nticks 9\n1t:quit\n",
        )
        .unwrap();
        assert_eq!(rest, "args --skip-intro\nticks 9\n1t:quit\n");
        assert_eq!(x.env, [("RL_MP_RESYNC".to_string(), "0".to_string())]);
        assert_eq!((x.user_copies, x.expect), (vec!["WORLD/NET/A.NET".to_string()], Expect::Resync));
        assert!(split_extra("env PATH=/x").is_err(), "only the game's multiplayer settings");
        assert_eq!(x.mod_copies, ["A.TXT"]);
        assert!(split_extra("user-copy ../x").is_err());
        assert!(split_extra("mod-copy /x").is_err());
        assert!(split_extra("expect nothing").is_err());
        let (rest, x) = split_extra("env RL_FRONTEND=1\nlog-has [chat] a: b\nlog-has never\n5t:quit\n").unwrap();
        assert_eq!((rest.as_str(), x.log_has.len(), x.env.len()), ("5t:quit\n", 2, 1));
        assert_eq!(missing_in("x\n[chat] a: b\n", &x.log_has), ["never"]);
    }

    #[test]
    fn sync_logs_give_desyncs_resyncs_and_refusals() {
        let host = "[mp] DESYNC at step 140: host 1, peer (connection 1) 2\n[mp] resync at step 142\n";
        let join = "x\n[mp] resynced at step 142: 3 bytes differed in 1 spans, loaded in 2 ms\n";
        assert_eq!(parse_sync_log(host, join), SyncLog { desyncs: vec![140], resynced: vec![142], refused: false });
        let join = "[net] cannot join: refused by the host: another build";
        assert!(parse_sync_log("", join).refused);
        assert_eq!(drifting(&[st(1, 5), st(2, 6), st(3, 7)], &[st(1, 5), st(2, 9), st(3, 8)]), [(2, 3), (3, 4)]);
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
