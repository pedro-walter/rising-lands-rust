//! The two-copy multiplayer trace (MP-01, `rl-tool mp-pair`, `docs/MULTIPLAYER_PLAN.md`).
//!
//! `RL_MP_TRACE=dir` writes `dir/trace.txt`: one line per **game step** (a frame in which the step
//! counter [`STEP_COUNTER`] changed), so that two peers, whose menus and lobbies took a different
//! number of frames, line up step by step:
//!
//! `<step> <frame> <counter> <state hash> <shared hash> <screen hash>` (hex hashes).
//!
//! The state hash is the lockstep one ([`crate::lockstep::state_hash`]); the shared hash leaves out
//! what is local to a peer by design ([`LOCAL_STATE`], [`LOCAL_HEAP`]). `RL_MP_DUMPS=
//! step[,step..]` also writes, at the end of those steps, `dir/state-<step>.bin` (the lockstep state
//! dump), `dir/local-<step>.txt` (the local ranges then, `lo hi` in hex) and `dir/screen-<step>.ppm`.
//! `RL_MP_KEEP=step[,step..]` takes the state and local dumps in memory and writes them 30 steps
//! after the last (the writing does not slow those steps, MP-02).
//! Needs lockstep mode (`RL_LOCKSTEP`). Local data: never commit it.

use crate::core::{Core, rd32};
use crate::lockstep::{hash_range, hashed_ranges, screen_hash, screen_ppm, state_dump, state_hash, with_extra};
use rl_game::layout::multiplayer::{LOBBY_COUNT, LOCAL_HEAP, LOCAL_STATE, LOCAL_WITH_C51, LOCAL_WITH_C53, LocalHeap};
use rl_game::rules::Fix;
use std::io::{BufWriter, Write};
use std::path::PathBuf;

/// The game's step counter (`0x496d40`, raised once per game step by `misc::small::bump_counter`).
pub const STEP_COUNTER: u32 = 0x496d40;

pub struct Trace {
    dir: PathBuf,
    out: BufWriter<std::fs::File>,
    dumps: Vec<u64>,
    /// `RL_MP_KEEP=step[,step..]`: dumps taken in memory at those steps and written 30 steps after
    /// the last, so that the writing does not slow the early steps (MP-02).
    keep: Vec<u64>,
    kept: Vec<(u64, Vec<u8>, String)>,
    last: Option<u32>,
    /// Game steps seen so far.
    pub step: u64,
    frame: u64,
}

impl Trace {
    /// `None` unless `RL_MP_TRACE` is set.
    pub fn from_env() -> Result<Option<Trace>, String> {
        let Some(dir) = std::env::var_os("RL_MP_TRACE").map(PathBuf::from) else { return Ok(None) };
        std::fs::create_dir_all(&dir).map_err(|e| format!("RL_MP_TRACE: {}: {e}", dir.display()))?;
        let p = dir.join("trace.txt");
        let out = std::fs::File::create(&p).map(BufWriter::new).map_err(|e| format!("{}: {e}", p.display()))?;
        let steps = |var: &str| -> Result<Vec<u64>, String> {
            match std::env::var(var) {
                Ok(v) => v
                    .split(',')
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().parse().map_err(|_| format!("{var}: bad step `{s}`")))
                    .collect(),
                Err(_) => Ok(Vec::new()),
            }
        };
        let (dumps, keep) = (steps("RL_MP_DUMPS")?, steps("RL_MP_KEEP")?);
        Ok(Some(Trace { dir, out, dumps, keep, kept: Vec::new(), last: None, step: 0, frame: 0 }))
    }
}

/// `ranges` with the `local` ranges cut out (both `[lo, hi)`, `local` sorted and disjoint).
pub fn cut(ranges: &[(u32, u32)], local: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for &(lo, hi) in ranges {
        let mut at = lo;
        // The first local range that ends after `lo`; the ones after it start in order.
        let first = local.partition_point(|l| l.1 <= lo);
        for &(l, h) in local[first..].iter().take_while(|(l, _)| *l < hi) {
            if l > at {
                out.push((at, l));
            }
            at = at.max(h);
        }
        if at < hi {
            out.push((at, hi));
        }
    }
    out
}

/// The local ranges of the image (`LOCAL_STATE`), `[lo, hi)`.
pub fn local_image_ranges() -> Vec<(u32, u32)> {
    LOCAL_STATE
        .iter()
        .flat_map(|l| (0..l.count).map(move |i| (l.addr + i * l.stride, l.addr + i * l.stride + l.len)))
        .collect()
}

/// The local heap ranges (`LOCAL_HEAP`) as they are now, `[lo, hi)`: of the live `blocks`.
pub fn local_heap_ranges(c: &Core, blocks: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let block_of = |p: u32| {
        let i = blocks.partition_point(|b| b.0 <= p);
        (i > 0 && p < blocks[i - 1].1).then(|| blocks[i - 1])
    };
    // A table of pointers to records, each with a pointer at +8: all of these blocks.
    let table = |out: &mut Vec<(u32, u32)>, at: u32| {
        let Some((lo, hi)) = block_of(rd32(c, at)) else { return };
        out.push((lo, hi));
        for e in (lo..hi.saturating_sub(3)).step_by(4) {
            if let Some(r) = block_of(rd32(c, e)) {
                out.push(r);
                out.extend(block_of(rd32(c, rd32(c, e).wrapping_add(8))));
            }
        }
    };
    let records = |out: &mut Vec<(u32, u32)>, at: u32, [size, off, len]: [u32; 3]| {
        if let Some((lo, hi)) = block_of(rd32(c, at)) {
            let mut r = lo;
            while r + off + len <= hi {
                out.push((r + off, r + off + len));
                r += size;
            }
        }
    };
    let mut out = Vec::new();
    for h in LOCAL_HEAP {
        match *h {
            LocalHeap::Block(at, _) => out.extend(block_of(rd32(c, at))),
            LocalHeap::Table(at, _) => table(&mut out, at),
            LocalHeap::Pictures(at, _) => {
                if let Some(head) = block_of(rd32(c, at)) {
                    out.push(head);
                    table(&mut out, head.0 + 4);
                }
            }
            LocalHeap::Pointed { at, count, stride, .. } => {
                out.extend((0..count).filter_map(|i| block_of(rd32(c, at + i * stride))));
            }
            LocalHeap::Records { at, size, off, len, .. } => {
                records(&mut out, at, [size, off, len]);
            }
            LocalHeap::RecordTables { at, size, off, len, .. } => {
                if let Some((lo, hi)) = block_of(rd32(c, at)) {
                    (lo..hi.saturating_sub(3)).step_by(4).for_each(|p| records(&mut out, p, [size, off, len]));
                }
            }
            LocalHeap::Field { at, count, off, len, .. } => {
                for i in 0..count {
                    let p = rd32(c, at + i * 4).wrapping_add(off);
                    if block_of(p).is_some() {
                        out.push((p, p + len));
                    }
                }
            }
        }
    }
    out
}

/// Every local range now, sorted and merged.
pub fn local_ranges(c: &Core, hashed: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut blocks: Vec<(u32, u32)> = hashed.iter().copied().filter(|r| r.0 >= rl_mem::HEAP_BASE).collect();
    blocks.sort_unstable();
    let mut v = local_image_ranges();
    if c.rules.has(Fix::C51) {
        v.push((LOCAL_WITH_C51.addr, LOCAL_WITH_C51.addr + LOCAL_WITH_C51.len));
    }
    if c.rules.has(Fix::C53) {
        v.extend(LOCAL_WITH_C53.iter().map(|l| (l.addr, l.addr + l.len)));
    }
    v.extend(local_heap_ranges(c, &blocks));
    // The host's COM objects (16 bytes each, never freed): sound buffers are made as sounds play,
    // which differs by peer.
    v.extend(c.com.table.objects().map(|o| (o, o + 16)));
    v.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (lo, hi) in v {
        match merged.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => merged.push((lo, hi)),
        }
    }
    merged
}

/// The state hash without the local ranges.
pub fn shared_hash(c: &Core) -> u64 {
    with_extra(c, hash_ranges(c, &shared_ranges(c, &hashed_ranges(c))))
}

/// `all` (the game's memory, [`crate::lockstep::game_ranges`]) less what is local now.
pub fn shared_ranges(c: &Core, all: &[(u32, u32)]) -> Vec<(u32, u32)> {
    cut(all, &local_ranges(c, all))
}

/// The hash of the memory in `ranges` (with their addresses).
pub fn hash_ranges(c: &Core, ranges: &[(u32, u32)]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325;
    let mut buf = Vec::new();
    for &(lo, hi) in ranges {
        buf.resize((hi - lo) as usize, 0);
        let _ = c.read(lo, &mut buf);
        h = hash_range(h, lo, &buf);
    }
    h
}

/// The end of a frame: a line, and the dumps, if the game stepped in it.
pub fn end_frame(c: &mut Core) {
    let Some(mut t) = c.mp_trace.take() else { return };
    t.frame += 1;
    let counter = rd32(c, STEP_COUNTER);
    if t.last.is_some_and(|l| l != counter) {
        t.step += 1;
        let line = format!(
            "{} {} {counter:x} {:016x} {:016x} {:016x}\n",
            t.step,
            t.frame,
            state_hash(c),
            shared_hash(c),
            screen_hash(c)
        );
        let _ = t.out.write_all(line.as_bytes());
        if t.dumps.contains(&t.step) {
            let _ = std::fs::write(t.dir.join(format!("state-{}.bin", t.step)), state_dump(c));
            let hashed = hashed_ranges(c);
            let local: String =
                local_ranges(c, &hashed).iter().map(|(lo, hi)| format!("{lo:08x} {hi:08x}\n")).collect();
            let _ = std::fs::write(t.dir.join(format!("local-{}.txt", t.step)), local);
            if let Some(p) = screen_ppm(c) {
                let _ = std::fs::write(t.dir.join(format!("screen-{}.ppm", t.step)), p);
            }
        }
        if t.keep.contains(&t.step) {
            let hashed = hashed_ranges(c);
            let local: String =
                local_ranges(c, &hashed).iter().map(|(lo, hi)| format!("{lo:08x} {hi:08x}\n")).collect();
            t.kept.push((t.step, state_dump(c), local));
        }
        if t.keep.iter().max().is_some_and(|m| t.step == m + 30) {
            for (step, dump, local) in std::mem::take(&mut t.kept) {
                let _ = std::fs::write(t.dir.join(format!("state-{step}.bin")), dump);
                let _ = std::fs::write(t.dir.join(format!("local-{step}.txt")), local);
            }
        }
        let _ = t.out.flush();
    }
    t.last = Some(counter);
    c.mp_trace = Some(t);
}

/// A headless script's `wait:` (the harness's way to line two peers up): holds the script until
/// the condition is met (`rl_platform::App::script_hold`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    /// `players N`: our session has `N` players (a host waiting for the others), and the game's lobby
    /// counts them. The lobby looks every 40 frames, and takes a player it has received into its count
    /// one look later; until then it ignores a click on "start", which a script does only once.
    Players(usize),
    /// `sessions N`: discovery lists `N` sessions (a player waiting for a host).
    Sessions(usize),
    /// `steps N`: from now on the script's clock is the game's step counter ([`STEP_COUNTER`]):
    /// the wait's own script tick runs once the counter is `N` (`.0`, then one more for each later
    /// tick), so that input reaches the same game step whatever the network made each peer wait.
    /// Never ends. A counter already past is caught up a tick at a time, and said (the input is
    /// late: choose `N` after both peers reach the wait).
    Steps(u32),
    /// `screen X`: the screen id (`0x4e2f78`) is `X` (hex).
    Screen(u8),
}

impl Wait {
    /// Parses the argument of `wait:` (`players 2`, `sessions 1`, `steps 30`, `screen 12`).
    pub fn parse(arg: &str) -> Result<Wait, String> {
        let mut w = arg.split_whitespace();
        let what = w.next().unwrap_or("");
        let n = w.next();
        let num = || n.and_then(|n| n.parse::<u32>().ok()).ok_or_else(|| format!("wait: `{arg}` needs a number"));
        Ok(match what {
            "players" => Wait::Players(num()? as usize),
            "sessions" => Wait::Sessions(num()? as usize),
            "steps" => Wait::Steps(num()?),
            "screen" => Wait::Screen(
                n.and_then(|n| u8::from_str_radix(n, 16).ok())
                    .ok_or_else(|| format!("wait: `{arg}` needs a hex id"))?,
            ),
            _ => return Err(format!("wait: unknown condition `{arg}` (players N, sessions N, steps N, screen X)")),
        })
    }

    /// Whether the script still waits.
    pub fn holds(&mut self, c: &Core) -> bool {
        let net = &c.com.dplay.net;
        match *self {
            Wait::Steps(ref mut next) => {
                let n = rd32(c, STEP_COUNTER);
                if n < *next {
                    return true;
                }
                if n > *next {
                    eprintln!("[wait] steps: late, the script is at step {next} and the game at {n}");
                }
                *next += 1;
                false
            }
            Wait::Players(n) => net.players().len() < n || (rd32(c, LOBBY_COUNT.addr) as usize) < n,
            Wait::Sessions(n) => net.sessions().len() < n,
            Wait::Screen(x) => crate::core::rd_bytes(c, 0x4e2f78, 1)[0] != x,
        }
    }
}

#[cfg(test)]
#[path = "mp_tests.rs"]
mod file_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_ranges_are_cut_out() {
        let r = [(0x100, 0x200), (0x300, 0x400)];
        assert_eq!(cut(&r, &[]), r);
        assert_eq!(cut(&r, &[(0x150, 0x160), (0x180, 0x320)]), [(0x100, 0x150), (0x160, 0x180), (0x320, 0x400)]);
        assert_eq!(cut(&r, &[(0, 0x1000)]), []);
        assert_eq!(cut(&r, &[(0x100, 0x200)]), [(0x300, 0x400)]);
    }
}
