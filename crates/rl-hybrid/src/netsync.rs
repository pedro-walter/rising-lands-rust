//! Keeping the peers of a network game in step (MP-02, `docs/MULTIPLAYER_PLAN.md`).
//!
//! Every peer simulates the whole game; nothing in the original checks that they agree. On the
//! host's sync channel ([`rl_net::net::Net::send_sync`], apart from the game's own messages) this:
//!
//! * **avoids** drift at the start: when the game starts (the lobby, screen 6 or 7, gives way to
//!   screen 0 in a session) the host sends its game and AI seeds and the hash of the map file; every
//!   peer waits for them and takes the seeds (`RL_MP_SEEDS=0`: not, fix C18). The build, rules profile
//!   and game files are checked when a peer connects ([`rl_net::net::Identity`]).
//! * **detects** drift: at the end of every `RL_MP_CHECK_EVERY`-th game step (30 by default, 0: never)
//!   each peer sends the host the hash of its shared memory (the game's memory less what is local by
//!   design, [`crate::mp::shared_ranges`]); the host compares it with its own and logs a mismatch.
//! * **repairs** it (`RL_MP_RESYNC=0`: not, fix C19): the host names a step two ahead of its own (no
//!   peer can be past it: a step needs the host's record of that step, which is sent after this), and
//!   at the end of that step sends its shared memory, compressed; every peer waits for it there and
//!   writes it over its own. Each logs the ranges that differed.
//!
//! * runs **computer clans on the host only** (fix C20, off by default: `RL_MP_AI=1` or the host's
//!   options panel): when the game starts the host gives the clans nobody plays to the computer and
//!   says so in its start frame, so that every peer does the same before the mission loads. Where
//!   the tick loop runs such a clan ([`ai_tick_begin`]) the host runs it and sends what it changed in
//!   the shared memory (a delta of byte spans, compressed); every other peer waits there for it and
//!   writes it instead of running the AI. The game and AI seeds are in it, so the AI's draws stay
//!   one machine's.
//!
//! * says how far **ahead** commands are sent (fix C55, [`crate::pacer`], [`rl_game::multiplayer::ahead`]): the host in its
//!   start frame, and in its records from then on.
//!
//! All of this is about guest memory, so state that structs own is put there first
//! ([`Core::with_memory`]). A struct's changes are not in the write log of a computer clan's tick:
//! they are found by comparing its place before and after ([`moved_now`]).
//!
//! The end of a game step is the first empty message poll after the step counter changed: the tick
//! is over and the next one has not begun, on every peer alike. A peer that waits blocks there (a
//! pause, short on a LAN). Nothing here runs outside a session: replays and scenarios are offline.

use crate::core::{Core, rd_bytes, rd_cstr, rd32, wr32};
use crate::lockstep::with_extra;
use crate::mp::{STEP_COUNTER, cut, hash_ranges, shared_ranges};
use rl_game::layout::players::{CONTROLLER_AI, CONTROLLER_HUMAN, CONTROLLER_NONE};
use rl_game::players;
use rl_game::port::{AiNotice, AiTick};
use rl_game::savegame::extra::Extra;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The screen id.
const SCREEN: u32 = 0x4e2f78;
/// Non-zero in a network game (`SELECTION_BYTE`).
const NETWORK: u32 = 0x4e0730;
/// The game's random seed (`RNG_SEED`) and the AI's (`AI_RNG_SEED`).
const GAME_SEED: u32 = 0x497164;
const AI_SEED: u32 = 0x498db4;
/// The lobby message: the map's path first (`load_map_file` reads it).
const LOBBY_MESSAGE: u32 = 0x4e3acc;

/// Sync channel frames (the first byte).
const CHECK: u8 = 1;
const START: u8 = 2;
const RESYNC_AT: u8 = 3;
const SNAPSHOT: u8 = 4;
const AI_DELTA: u8 = 5;

/// How long a peer waits for the host's start or snapshot.
const WAIT: Duration = Duration::from_secs(20);
/// A step this far ahead of the host's own is where it resyncs (see the module doc), and further by the records it has sent
/// ahead (fix C55): with them a peer can go on.
const RESYNC_AHEAD: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Fix C18: peers take the host's seeds when the game starts.
    pub seeds: bool,
    /// Fix C19: a mismatch is repaired from the host's memory.
    pub resync: bool,
    /// Compare every this many steps (0: never).
    pub every: u32,
    /// Fix C20 (`RL_MP_AI=1`, the host's): the empty clans are the computer's, run by the host.
    pub ai: bool,
    /// Fix C55, for tests (`RL_MP_AHEAD`, the host's): how far ahead, whatever the round trips are.
    pub ahead: Option<crate::pacer::Forced>,
    /// How long a step takes at speed 1 (`RL_FPS`), for the choice of N. Not [`Core::frame_interval`]: the program sets
    /// that to nothing, as its own loop paces the steps.
    pub step: Duration,
}

impl Default for Config {
    fn default() -> Config {
        Config { seeds: true, resync: true, every: 30, ai: false, ahead: None, step: Duration::from_secs(1) / 30 }
    }
}

impl Config {
    pub fn from_env() -> Config {
        let off = |k: &str| std::env::var(k).is_ok_and(|v| v == "0");
        let d = Config::default();
        Config {
            seeds: !off("RL_MP_SEEDS"),
            resync: !off("RL_MP_RESYNC"),
            every: std::env::var("RL_MP_CHECK_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(d.every),
            ai: std::env::var("RL_MP_AI").is_ok_and(|v| v == "1"),
            ahead: std::env::var("RL_MP_AHEAD").ok().and_then(|v| crate::pacer::Forced::parse(&v)),
            step: std::env::var("RL_FPS")
                .ok()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|f| (1.0..=240.0).contains(f))
                .map_or(d.step, |f| Duration::from_secs_f64(1.0 / f)),
        }
    }
}

/// What the host sends when the game starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Start {
    game_seed: u32,
    ai_seed: u32,
    map: u64,
    /// Bit `c`: clan `c` is the computer's (fix C20).
    ai: u8,
    /// Commands are sent so many turns ahead at first (fix C55).
    ahead: u8,
}

/// The host, at the start of a computer clan's tick.
struct AiSnapshot {
    clan: u8,
    heap: HeapMark,
    /// The memory of what structs own: their changes are not in the write log.
    moved: (Ranges, Vec<u8>),
    extra: Extra,
    /// `RL_MP_AI_CHECK=1`: the whole game memory as well, to check the write log against.
    full: Option<(Ranges, Vec<u8>)>,
}

/// What tells whether the guest heap changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HeapMark {
    next: u32,
    blocks: usize,
    free: usize,
    quarantine: usize,
}

fn heap_mark(core: &Core) -> HeapMark {
    let h = &core.heap;
    HeapMark { next: h.next, blocks: h.sizes.len(), free: h.free_blocks.len(), quarantine: h.quarantine.len() }
}

/// The computer clans' deltas, counted for the log (fix C20).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AiStats {
    /// Ticks sent (the host) or written (a peer).
    pub ticks: u32,
    /// Changed bytes, spans and frame bytes (compressed, with the header), in all.
    pub bytes: u64,
    pub spans: u64,
    pub sent: u64,
    /// The largest frame.
    pub max: u32,
    /// Ticks that changed the heap's layout (allocated or freed).
    pub heap: u32,
    /// `RL_MP_AI_CHECK=1`: ticks whose changes the write log missed.
    pub missed: u32,
    /// A peer: ticks it ran itself because the host's delta did not come.
    pub ran_here: u32,
    /// Time spent on the deltas, in microseconds.
    pub micros: u64,
}

#[derive(Default)]
pub struct Netsync {
    /// On a real network (not `Offline`: replays and scenarios never get here).
    pub enabled: bool,
    pub config: Config,
    /// The exe's writable sections.
    pub image: Vec<(u32, u32)>,
    prev_screen: u8,
    last_counter: Option<u32>,
    /// A peer: the host's start, not used yet.
    start: Option<Start>,
    /// The host: its own hashes by step.
    own: BTreeMap<u32, u64>,
    /// The host: the peers' hashes not compared yet: (connection, step, hash).
    theirs: Vec<(u32, u32, u64)>,
    /// The step at whose end both resync.
    resync_at: Option<u32>,
    /// The last step resynced: hashes of steps up to it are stale.
    last_resync: u32,
    /// A peer: the host's snapshot (step, frame).
    snapshot: Option<(u32, Vec<u8>)>,
    /// Mismatches seen (the host) and resyncs done, this session.
    pub desyncs: u32,
    pub resyncs: u32,
    /// Fix C20 from the host's options panel (with [`Config::ai`]: either turns it on).
    pub ai_option: bool,
    /// Bit `c`: clan `c` is the computer's in this game (fix C20).
    pub ai_clans: u8,
    /// The host: the memory before the running computer clan's tick.
    ai_snapshot: Option<AiSnapshot>,
    /// A peer: the host's deltas not written yet: (step, clan, frame).
    ai_deltas: Vec<(u32, u8, Vec<u8>)>,
    /// The host, during a computer clan's tick: where native code wrote (address, length); the
    /// backend's `wr_bytes` adds to it.
    pub ai_writes: Option<Vec<(u32, u32)>>,
    /// The host: the notices of the running tick for humans on other peers.
    pub ai_notices_out: Vec<AiNotice>,
    /// A peer: the notices of the tick last written, for the game to show.
    pub ai_notices_in: Vec<AiNotice>,
    /// The host: the game's ranges (sorted) and the local ones, of a step and heap.
    ai_ranges: Option<((u32, HeapMark), Ranges, Ranges)>,
    pub ai_stats: AiStats,
    /// How far ahead commands are sent (fix C55).
    pub pacer: crate::pacer::Pacer,
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(d: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(at..at + 8)?.try_into().ok()?))
}

pub(crate) fn in_session(core: &Core) -> bool {
    !core.com.dplay.net.players().is_empty()
}

fn hosting(core: &Core) -> bool {
    core.com.dplay.net.hosting()
}

fn send(core: &Core, data: &[u8]) {
    core.com.dplay.net.send_sync(data);
}

fn ns(core: &mut Core) -> &mut Netsync {
    &mut core.netsync
}

/// The hash of the map file the lobby message names, as this copy would read it (0: none). The
/// path is made as `load_map_file` makes it: a name with the extension at `0x494b3e` is in the game
/// directory (`0x509494`), any other on the CD (`0x509594`), under the folder at `0x494b43`.
fn map_hash(core: &Core) -> (String, u64) {
    let name = rd_cstr(core, LOBBY_MESSAGE);
    let ext = rd_cstr(core, 0x494b3e);
    let own = name.len() >= 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(ext.as_bytes());
    let path = format!("{}{}{name}", rd_cstr(core, if own { 0x509494 } else { 0x509594 }), rd_cstr(core, 0x494b43));
    let h = core
        .vfs
        .resolve(&path)
        .and_then(|p| std::fs::read(p).ok())
        .map_or(0, |d| crate::lockstep::hash_bytes(d.len() as u64, &d));
    (path, h)
}

/// Every frame's end, before the lockstep's ([`crate::lockstep::end_frame`]).
pub fn end_frame(core: &mut Core) {
    if !ns(core).enabled {
        return;
    }
    if !in_session(core) {
        let n = ns(core);
        if n.last_counter.is_some() || n.desyncs != 0 || n.resyncs != 0 || n.start.is_some() || n.ai_clans != 0 {
            let (config, image, ai_option) = (n.config, std::mem::take(&mut n.image), n.ai_option);
            *n = Netsync { enabled: true, config, image, ai_option, ..Netsync::default() };
        }
        core.bridge.ahead_mut().end();
        ns(core).prev_screen = rd_bytes(core, SCREEN, 1)[0];
        return;
    }
    take_inbox(core);
    let host = hosting(core);
    crate::pacer::end_frame(core, host);
    let screen = rd_bytes(core, SCREEN, 1)[0];
    let network = rd_bytes(core, NETWORK, 1)[0] != 0;
    let prev = std::mem::replace(&mut ns(core).prev_screen, screen);
    if network && matches!(prev, 6 | 7) && screen == 0 {
        core.with_memory(|c| game_start(c, host));
    }
    let counter = rd32(core, STEP_COUNTER);
    let last = ns(core).last_counter.replace(counter);
    if !network || last.is_none_or(|l| l == counter) {
        return;
    }
    // A game step has ended.
    let n = ns(core);
    if n.resync_at.is_some_and(|r| r <= counter) {
        let at = n.resync_at.take().unwrap();
        if at < counter {
            eprintln!("[mp] resync at step {at} missed (now {counter})");
        } else {
            core.with_memory(|c| resync(c, host, counter));
        }
    } else if n.config.every != 0 && counter.is_multiple_of(n.config.every) {
        let h = core.with_memory(|c| {
            let all = crate::lockstep::game_ranges(c, &c.netsync.image, true);
            with_extra(c, hash_ranges(c, &shared_ranges(c, &all)))
        });
        if host {
            let n = ns(core);
            n.own.insert(counter, h);
            while n.own.len() > 64 {
                n.own.pop_first();
            }
        } else {
            let mut f = vec![CHECK];
            f.extend_from_slice(&counter.to_le_bytes());
            f.extend_from_slice(&h.to_le_bytes());
            send(core, &f);
        }
    }
    if host {
        compare(core, counter);
    }
}

/// Moves the sync channel's frames into the state (what arrived for the game goes to its queue).
fn take_inbox(core: &mut Core) {
    core.com.dplay.pump();
    let frames: Vec<(u32, Vec<u8>)> = core.com.dplay.sync.drain(..).collect();
    for (from, f) in frames {
        let n = ns(core);
        match f.first() {
            Some(&CHECK) => {
                if let (Some(step), Some(h)) = (u32_at(&f, 1), u64_at(&f, 5))
                    && step > n.last_resync
                {
                    n.theirs.push((from, step, h));
                }
            }
            Some(&START) => {
                if let (Some(game_seed), Some(ai_seed), Some(map)) = (u32_at(&f, 1), u32_at(&f, 5), u64_at(&f, 9)) {
                    let ai = f.get(17).copied().unwrap_or(0);
                    let ahead = f.get(18).copied().unwrap_or(0);
                    n.start = Some(Start { game_seed, ai_seed, map, ai, ahead });
                }
            }
            Some(&RESYNC_AT) => {
                if let Some(step) = u32_at(&f, 1) {
                    eprintln!("[mp] the host asks for a resync at step {step}");
                    n.resync_at = Some(step);
                }
            }
            Some(&SNAPSHOT) => {
                if let Some(step) = u32_at(&f, 1) {
                    n.snapshot = Some((step, f));
                }
            }
            Some(&AI_DELTA) => {
                if let (Some(step), Some(&clan)) = (u32_at(&f, 1), f.get(5)) {
                    n.ai_deltas.push((step, clan, f));
                }
            }
            _ => {}
        }
    }
}

/// Waits (pumping the network) until `done` holds, the session ends or [`WAIT`] passes.
fn wait_for(core: &mut Core, what: &str, done: impl Fn(&Netsync) -> bool) -> bool {
    let t0 = Instant::now();
    loop {
        take_inbox(core);
        if done(&core.netsync) {
            let ms = t0.elapsed().as_millis();
            if ms >= 100 {
                eprintln!("[mp] waited {ms} ms for {what}");
            }
            return true;
        }
        // Everything the host sent is taken by then.
        let lost = core.com.dplay.is_lost() || core.bridge.ahead().is_lost();
        if lost || !in_session(core) || t0.elapsed() > WAIT {
            eprintln!("[mp] no {what} from the host");
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The lobby has given way to the game: the host sends its seeds and map hash, a peer takes them.
fn game_start(core: &mut Core, host: bool) {
    let (path, map) = map_hash(core);
    let (game_seed, ai_seed) = (rd32(core, GAME_SEED), rd32(core, AI_SEED));
    if host {
        let n = ns(core);
        let ai = if n.config.ai || n.ai_option { empty_clans(core) } else { 0 };
        let mut f = vec![START];
        f.extend_from_slice(&game_seed.to_le_bytes());
        f.extend_from_slice(&ai_seed.to_le_bytes());
        f.extend_from_slice(&map.to_le_bytes());
        f.push(ai);
        // The way to cover is longer with computer clans.
        ns(core).ai_clans = ai;
        let ahead = crate::pacer::begin(core, None);
        f.push(ahead);
        send(core, &f);
        eprintln!(
            "[mp] game start (host): seeds {game_seed:#x} {ai_seed:#x}, map {path} {map:016x}, computer clans {ai:#x}, commands {ahead} ahead"
        );
        set_computer_clans(core, ai);
        return;
    }
    if !wait_for(core, "game start", |n| n.start.is_some()) {
        return;
    }
    let s = ns(core).start.take().unwrap();
    crate::pacer::begin(core, Some(s.ahead));
    eprintln!(
        "[mp] game start: the host's seeds {:#x} {:#x} (ours {game_seed:#x} {ai_seed:#x}), map {path} {}",
        s.game_seed,
        s.ai_seed,
        if s.map == map { "the same".to_string() } else { format!("DIFFERS (host {:016x}, ours {map:016x})", s.map) }
    );
    if ns(core).config.seeds {
        wr32(core, GAME_SEED, s.game_seed);
        wr32(core, AI_SEED, s.ai_seed);
    }
    if s.ai != 0 {
        eprintln!("[mp] computer clans {:#x}, run by the host", s.ai);
    }
    set_computer_clans(core, s.ai);
}

/// The clans 0 to 3 that nobody plays (no controller): a mask.
fn empty_clans(core: &Core) -> u8 {
    (0..4u8).filter(|&c| players::in_memory(core, c as u32).controller == CONTROLLER_NONE).fold(0, |m, c| m | 1 << c)
}

/// Fix C20 at the game's start, on every peer alike (the mission loads next): the clans in `mask`
/// become the computer's, and only the host will run them.
fn set_computer_clans(core: &mut Core, mask: u8) {
    ns(core).ai_clans = mask;
    if mask == 0 {
        return;
    }
    for c in (0..4u8).filter(|c| mask & 1 << c != 0) {
        players::change_in_memory(core, c as u32, |p| p.controller = CONTROLLER_AI);
    }
    let n = mask.count_ones();
    core.ui.toast(format!("Clãs do computador: {n} (calculados pelo anfitrião)"));
}

/// Whether computer clan `clan`'s tick is the host's to run and send (fix C20).
/// Fix C17: whether this is a network game the sync is watching (it is on, a session is open and
/// the game's network flag is set).
pub fn network_game(core: &Core) -> bool {
    core.netsync.enabled && in_session(core) && rd_bytes(core, NETWORK, 1)[0] != 0
}

fn host_runs(core: &Core, clan: u8) -> bool {
    let n = &core.netsync;
    n.enabled && clan < 4 && n.ai_clans & 1 << clan != 0 && in_session(core) && rd_bytes(core, NETWORK, 1)[0] != 0
}

/// The shared memory now: its ranges, and their bytes one after the other.
fn shared_now(core: &Core) -> (Vec<(u32, u32)>, Vec<u8>) {
    memory_now(core, true)
}

/// The game's memory now (less the local ranges with `shared`), sorted: its ranges, and their bytes
/// one after the other.
fn memory_now(core: &Core, shared: bool) -> (Vec<(u32, u32)>, Vec<u8>) {
    let mut all = crate::lockstep::game_ranges(core, &core.netsync.image, true);
    all.sort_unstable();
    let ranges = if shared { shared_ranges(core, &all) } else { all };
    let mut bytes = Vec::with_capacity(ranges.iter().map(|(lo, hi)| (hi - lo) as usize).sum());
    for &(lo, hi) in &ranges {
        let at = bytes.len();
        bytes.resize(at + (hi - lo) as usize, 0);
        let _ = core.read(lo, &mut bytes[at..]);
    }
    (ranges, bytes)
}

/// The places of what structs own, and their bytes one after the other. Only within
/// [`Core::with_memory`].
fn moved_now(core: &Core) -> (Ranges, Vec<u8>) {
    let ranges = core.moved_places();
    let mut bytes = Vec::new();
    // Range by range: byte by byte takes over ten times as long.
    ranges.iter().for_each(|&(lo, hi)| bytes.extend_from_slice(&rd_bytes(core, lo, (hi - lo) as usize)));
    (ranges, bytes)
}

/// [`rl_game::port::Backend::ai_tick_begin`]: the host takes a copy of the shared memory and runs
/// the tick; a peer waits for the host's delta of this step and clan and writes it.
pub fn ai_tick_begin(core: &mut Core, clan: u8) -> AiTick {
    if !host_runs(core, clan) {
        return AiTick::Run;
    }
    let t0 = Instant::now();
    if hosting(core) {
        let check = std::env::var("RL_MP_AI_CHECK").is_ok_and(|v| v == "1");
        let (moved, full) = core.with_memory(|c| (moved_now(c), check.then(|| memory_now(c, false))));
        let heap = heap_mark(core);
        let extra = core.bridge.extra().clone();
        let n = ns(core);
        n.ai_snapshot = Some(AiSnapshot { clan, heap, moved, extra, full });
        n.ai_writes = Some(Vec::with_capacity(4096));
        n.ai_notices_out.clear();
        n.ai_stats.micros += t0.elapsed().as_micros() as u64;
        return AiTick::Record;
    }
    let step = rd32(core, STEP_COUNTER);
    let found = |n: &Netsync| n.ai_deltas.iter().any(|d| d.0 == step && d.1 == clan);
    if !wait_for(core, "computer clan's tick", found) {
        // The host is gone: running it here keeps the game going (the peers may drift).
        ns(core).ai_stats.ran_here += 1;
        return AiTick::Run;
    }
    let n = ns(core);
    let i = n.ai_deltas.iter().position(|d| d.0 == step && d.1 == clan).unwrap();
    let (_, _, f) = n.ai_deltas.remove(i);
    // Older ones are of steps gone by (a resync, a late start): not written.
    n.ai_deltas.retain(|d| d.0 >= step);
    let t1 = Instant::now();
    match parse_ai_delta(&f) {
        Some((notices, extra, spans)) => {
            for n in &notices {
                eprintln!(
                    "[mp] step {step}: computer clan {clan} tells clan {}: message {:#x} {:#x}{}",
                    n.clan,
                    n.kind,
                    n.value,
                    if n.slots { ", slots" } else { "" }
                );
            }
            ns(core).ai_notices_in = notices;
            if let Some(extra) = extra {
                *core.bridge.extra_mut() = extra;
            }
            let mut bytes = 0u64;
            core.with_memory(|c| {
                for (lo, data) in &spans {
                    crate::core::wr_bytes(c, *lo, data);
                    bytes += data.len() as u64;
                }
            });
            let s = &mut ns(core).ai_stats;
            s.ticks += 1;
            s.bytes += bytes;
            s.spans += spans.len() as u64;
            s.sent += f.len() as u64;
            s.max = s.max.max(f.len() as u32);
            s.micros += t1.elapsed().as_micros() as u64;
            let s = *s;
            if s.ticks.is_multiple_of(300) {
                log_ai_stats("peer", &s);
            }
        }
        None => eprintln!("[mp] a bad computer clan frame (step {step}, clan {clan})"),
    }
    AiTick::Applied
}

/// [`rl_game::port::Backend::ai_tick_end`]: the host sends what the tick changed in the shared
/// memory.
pub fn ai_tick_end(core: &mut Core, clan: u8) {
    core.with_memory(|c| send_ai_tick(c, clan));
}

fn send_ai_tick(core: &mut Core, clan: u8) {
    let t0 = Instant::now();
    let mut writes = ns(core).ai_writes.take().unwrap_or_default();
    let Some(before) = ns(core).ai_snapshot.take().filter(|s| s.clan == clan) else { return };
    let (places, now) = moved_now(core);
    let (old, was) = &before.moved;
    writes.extend(changed(old, was, &places, &now).into_iter().map(|(lo, hi)| (lo, hi - lo)));
    let heap_now = heap_mark(core);
    let heap_changed = heap_now != before.heap;
    let step = rd32(core, STEP_COUNTER);
    // What the tick wrote, in the shared memory as it is now.
    // The game's ranges and the local ones, as of this step and heap (computing them is most of
    // the cost; the clans of one step share them).
    let key = (step, heap_now);
    if ns(core).ai_ranges.as_ref().is_none_or(|r| r.0 != key) {
        let mut all = crate::lockstep::game_ranges(core, &core.netsync.image, true);
        let local = crate::mp::local_ranges(core, &all);
        all.sort_unstable();
        ns(core).ai_ranges = Some((key, all, local));
    }
    let (_, all, local) = ns(core).ai_ranges.as_ref().unwrap();
    let spans: Vec<(u32, Vec<u8>)> = cut(&intersect(&merge_writes(writes), all), local)
        .into_iter()
        .map(|(lo, hi)| (lo, rd_bytes(core, lo, (hi - lo) as usize)))
        .collect();
    if let Some((old, was)) = &before.full {
        let (ranges, now) = shared_now(core);
        let missed = cut(&changed(old, was, &ranges, &now), &spans_ranges(&spans));
        if !missed.is_empty() {
            ns(core).ai_stats.missed += 1;
            eprintln!(
                "[mp] step {step}: clan {clan}'s write log missed {} spans, first {:x?}",
                missed.len(),
                &missed[..missed.len().min(4)]
            );
        }
    }
    if std::env::var_os("RL_MP_AI_LOG").is_some() {
        let list: Vec<String> = spans.iter().take(8).map(|(lo, d)| format!("{lo:#x}+{}", d.len())).collect();
        eprintln!("[mp] step {step} clan {clan}: {} spans {}", spans.len(), list.join(" "));
    }
    let notices = std::mem::take(&mut ns(core).ai_notices_out);
    for n in &notices {
        eprintln!(
            "[mp] step {step}: computer clan {clan} tells clan {} on its peer: message {:#x} {:#x}",
            n.clan, n.kind, n.value
        );
    }
    let extra = Some(core.bridge.extra()).filter(|e| **e != before.extra);
    let f = ai_delta_frame(step, clan, &notices, extra, &spans);
    send(core, &f);
    let s = &mut ns(core).ai_stats;
    s.ticks += 1;
    s.bytes += spans.iter().map(|(_, d)| d.len() as u64).sum::<u64>();
    s.spans += spans.len() as u64;
    s.sent += f.len() as u64;
    s.max = s.max.max(f.len() as u32);
    s.micros += t0.elapsed().as_micros() as u64;
    if heap_changed {
        s.heap += 1;
        eprintln!("[mp] step {step}: computer clan {clan}'s tick changed the heap ({:?} -> {heap_now:?})", before.heap);
    }
    let s = *s;
    if s.ticks.is_multiple_of(300) {
        log_ai_stats("host", &s);
    }
}

fn log_ai_stats(who: &str, s: &AiStats) {
    let t = s.ticks.max(1) as u64;
    eprintln!(
        "[mp] computer clans ({who}): {} ticks, per tick {} bytes in {} spans, {} bytes sent (max {}), {} us; heap changed in {}, missed {}, run here {}",
        s.ticks,
        s.bytes / t,
        s.spans / t,
        s.sent / t,
        s.max,
        s.micros / t,
        s.heap,
        s.missed,
        s.ran_here
    );
}

/// [`rl_game::port::Backend::ai_notice_for`]: during a computer clan's tick on the host, `clan` is
/// a human played on another peer.
pub fn ai_notice_for(core: &mut Core, clan: u8) -> bool {
    ns(core).ai_writes.is_some()
        && clan < 4
        && clan != core.bridge.state().local.clan.clan
        && core.bridge.state().players.records[clan as usize].controller == CONTROLLER_HUMAN
}

/// Write log entries (address, length) as sorted, merged ranges `[lo, hi)`.
fn merge_writes(mut w: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    w.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (lo, n) in w {
        let hi = lo.saturating_add(n);
        match out.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// The parts of `a` inside `b` (both sorted, disjoint `[lo, hi)`).
fn intersect(a: &[(u32, u32)], b: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        let (lo, hi) = (a[i].0.max(b[j].0), a[i].1.min(b[j].1));
        if lo < hi {
            out.push((lo, hi));
        }
        if a[i].1 < b[j].1 { i += 1 } else { j += 1 }
    }
    out
}

fn spans_ranges(spans: &[(u32, Vec<u8>)]) -> Vec<(u32, u32)> {
    spans.iter().map(|(lo, d)| (*lo, lo + d.len() as u32)).collect()
}

/// How much [`changed`] compares at once.
const BLOCK: usize = 256;

/// The bytes of `after` (over `ranges`) that differ from `before` (over `old`, which may cut them
/// up differently) or that `old` lacks: ranges `[lo, hi)`, sorted.
fn changed(old: &[(u32, u32)], before: &[u8], ranges: &[(u32, u32)], after: &[u8]) -> Vec<(u32, u32)> {
    let mut starts = Vec::with_capacity(old.len());
    let mut at = 0usize;
    for &(lo, hi) in old {
        starts.push(at);
        at += (hi - lo) as usize;
    }
    let was = |x: u32| {
        let i = old.partition_point(|r| r.0 <= x);
        (i > 0 && x < old[i - 1].1).then(|| before[starts[i - 1] + (x - old[i - 1].0) as usize])
    };
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut note = |x: u32| match out.last_mut() {
        Some(l) if l.1 == x => l.1 = x + 1,
        _ => out.push((x, x + 1)),
    };
    let mut at = 0usize;
    for (i, &(lo, hi)) in ranges.iter().enumerate() {
        let now = &after[at..at + (hi - lo) as usize];
        at += now.len();
        if old.get(i) == Some(&(lo, hi)) {
            // Cut as before, as nearly always: what is alike is passed over in blocks (the building table, P6-63).
            let blocks = before[starts[i]..].chunks(BLOCK).zip(now.chunks(BLOCK));
            for (first, (a, b)) in (lo..).step_by(BLOCK).zip(blocks) {
                if a.get(..b.len()) != Some(b) {
                    (first..).zip(a.iter().zip(b)).filter(|(_, (a, b))| a != b).for_each(|(x, _)| note(x));
                }
            }
        } else {
            (lo..hi).zip(now).filter(|(x, b)| was(*x) != Some(**b)).for_each(|(x, _)| note(x));
        }
    }
    out
}

/// A computer clan frame: `AI_DELTA`, step, clan, the notices (a count, then clan, kind, value and
/// slots each), what the game has besides its memory if the tick changed that ([`extra_out`]), the raw length, then the
/// spans (address, length, bytes) deflated.
fn ai_delta_frame(
    step: u32,
    clan: u8,
    notices: &[AiNotice],
    extra: Option<&Extra>,
    spans: &[(u32, Vec<u8>)],
) -> Vec<u8> {
    let mut raw = Vec::new();
    for (lo, d) in spans {
        raw.extend_from_slice(&lo.to_le_bytes());
        raw.extend_from_slice(&(d.len() as u32).to_le_bytes());
        raw.extend_from_slice(d);
    }
    let mut f = vec![AI_DELTA];
    f.extend_from_slice(&step.to_le_bytes());
    f.push(clan);
    f.push(notices.len().min(255) as u8);
    for n in notices.iter().take(255) {
        f.extend_from_slice(&[n.clan, n.kind]);
        f.extend_from_slice(&n.value.to_le_bytes());
        f.push(n.slots as u8);
    }
    extra_out(&mut f, extra);
    f.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    f.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(&raw, 1));
    f
}

/// Puts what a game has besides its memory ([`rl_game::savegame::extra`]) into a frame: a length, 0 for none told, and
/// the block.
fn extra_out(f: &mut Vec<u8>, extra: Option<&Extra>) {
    let block = extra.map(Extra::to_bytes).unwrap_or_default();
    f.extend_from_slice(&(block.len() as u32).to_le_bytes());
    f.extend_from_slice(&block);
}

/// Takes it from the frame at `at`, and answers where the frame goes on. Every peer has the same build, so a block with
/// something unknown is a bad frame.
fn extra_in(f: &[u8], at: usize) -> Option<(Option<Extra>, usize)> {
    let len = u32_at(f, at)? as usize;
    let block = f.get(at + 4..)?.get(..len)?;
    let extra = match len {
        0 => None,
        _ => Some(Extra::from_bytes(block).ok().filter(|e| e.1.is_empty())?.0),
    };
    Some((extra, at + 4 + len))
}

/// The notices, [`extra_in`] and the spans of a computer clan frame.
type AiDelta = (Vec<AiNotice>, Option<Extra>, Vec<(u32, Vec<u8>)>);
fn parse_ai_delta(f: &[u8]) -> Option<AiDelta> {
    let count = *f.get(6)? as usize;
    let mut notices = Vec::with_capacity(count);
    for i in 0..count {
        let n = f.get(7 + i * 5..12 + i * 5)?;
        notices.push(AiNotice { clan: n[0], kind: n[1], value: u16::from_le_bytes([n[2], n[3]]), slots: n[4] != 0 });
    }
    let (extra, at) = extra_in(f, 7 + count * 5)?;
    let len = u32_at(f, at)? as usize;
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(f.get(at + 4..)?, len).ok()?;
    if raw.len() != len {
        return None;
    }
    let mut out = Vec::new();
    let mut p = 0;
    while p < raw.len() {
        let (lo, n) = (u32_at(&raw, p)?, u32_at(&raw, p + 4)? as usize);
        out.push((lo, raw.get(p + 8..p + 8 + n)?.to_vec()));
        p += 8 + n;
    }
    Some((notices, extra, out))
}

/// The host: the peers' hashes against its own; a mismatch asks for a resync.
fn compare(core: &mut Core, counter: u32) {
    let ahead = core.bridge.ahead().sent_ahead();
    let n = ns(core);
    let (mut bad, mut keep) = (Vec::new(), Vec::new());
    for (from, step, h) in std::mem::take(&mut n.theirs) {
        match n.own.get(&step) {
            Some(&ours) if ours != h => bad.push((from, step, ours, h)),
            Some(_) => {}
            // Not hashed here yet (a peer can be a step ahead), or long gone.
            None if step > counter => keep.push((from, step, h)),
            None => {}
        }
    }
    n.theirs = keep;
    for (from, step, ours, theirs) in bad {
        n.desyncs += 1;
        eprintln!("[mp] DESYNC at step {step}: host {ours:016x}, peer (connection {from}) {theirs:016x}");
        if n.config.resync && n.resync_at.is_none() {
            let at = counter + RESYNC_AHEAD + ahead;
            n.resync_at = Some(at);
            eprintln!("[mp] resync at step {at}");
            let mut f = vec![RESYNC_AT];
            f.extend_from_slice(&at.to_le_bytes());
            send(core, &f);
            return;
        }
    }
}

/// The end of the step named for a resync: the host sends its shared memory, a peer loads it.
fn resync(core: &mut Core, host: bool, step: u32) {
    let t0 = Instant::now();
    let all = crate::lockstep::game_ranges(core, &core.netsync.image, true);
    let ranges = shared_ranges(core, &all);
    if host {
        let mut raw = Vec::new();
        for &(lo, hi) in &ranges {
            raw.extend_from_slice(&rd_bytes(core, lo, (hi - lo) as usize));
        }
        let packed = miniz_oxide::deflate::compress_to_vec(&raw, 1);
        let mut f = vec![SNAPSHOT];
        f.extend_from_slice(&step.to_le_bytes());
        extra_out(&mut f, Some(core.bridge.extra()));
        f.extend_from_slice(&(ranges.len() as u32).to_le_bytes());
        for &(lo, hi) in &ranges {
            f.extend_from_slice(&lo.to_le_bytes());
            f.extend_from_slice(&hi.to_le_bytes());
        }
        f.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        f.extend_from_slice(&packed);
        send(core, &f);
        let n = ns(core);
        n.resyncs += 1;
        n.last_resync = step;
        n.own.retain(|s, _| *s > step);
        n.theirs.retain(|t| t.1 > step);
        eprintln!(
            "[mp] resync at step {step}: sent {} bytes in {} ranges ({} compressed) in {} ms",
            raw.len(),
            ranges.len(),
            packed.len(),
            t0.elapsed().as_millis()
        );
        return;
    }
    if !wait_for(core, "snapshot", |n| n.snapshot.as_ref().is_some_and(|s| s.0 >= step)) {
        return;
    }
    let (at, f) = ns(core).snapshot.take().unwrap();
    if at != step {
        eprintln!("[mp] the host's snapshot is of step {at}, not {step}: not loaded");
        return;
    }
    match load(core, &f, &ranges) {
        Ok((bytes, spans)) => {
            let n = ns(core);
            n.resyncs += 1;
            n.last_resync = step;
            eprintln!(
                "[mp] resynced at step {step}: {bytes} bytes differed in {} spans, loaded in {} ms",
                spans.len(),
                t0.elapsed().as_millis()
            );
            for (lo, hi) in spans.iter().take(12) {
                eprintln!("[mp]   {lo:#010x} +{}", hi - lo);
            }
        }
        Err(e) => eprintln!("[mp] resync at step {step} failed: {e}"),
    }
}

/// Writes a snapshot frame over our memory if it covers our `ranges`: the bytes that differed and
/// their spans (ends `[lo, hi)`, merged when less than 16 bytes apart).
fn load(core: &mut Core, f: &[u8], ranges: &[(u32, u32)]) -> Result<(usize, Vec<(u32, u32)>), String> {
    let (extra, theirs, raw) = parse_snapshot(f).ok_or("a bad snapshot frame")?;
    if theirs != ranges {
        return Err(format!(
            "the memory layout differs ({} shared ranges here, {} on the host; the heap is not the same)",
            ranges.len(),
            theirs.len()
        ));
    }
    *core.bridge.extra_mut() = extra;
    let mut spans: Vec<(u32, u32)> = Vec::new();
    let (mut at, mut bytes) = (0usize, 0usize);
    for &(lo, hi) in ranges {
        let n = (hi - lo) as usize;
        let want = &raw[at..at + n];
        at += n;
        let have = rd_bytes(core, lo, n);
        if have == want {
            continue;
        }
        for (i, (a, b)) in have.iter().zip(want).enumerate() {
            if a == b {
                continue;
            }
            bytes += 1;
            let x = lo + i as u32;
            match spans.last_mut() {
                Some(s) if s.1 > lo && x - s.1 < 16 => s.1 = x + 1,
                _ => spans.push((x, x + 1)),
            }
        }
        crate::core::wr_bytes(core, lo, want);
    }
    Ok((bytes, spans))
}

/// Memory ranges `[lo, hi)`, in address order.
type Ranges = Vec<(u32, u32)>;

/// What a snapshot frame has besides memory, its ranges and their memory.
fn parse_snapshot(f: &[u8]) -> Option<(Extra, Ranges, Vec<u8>)> {
    let (extra, at) = extra_in(f, 5)?;
    let count = u32_at(f, at)? as usize;
    let mut p = at + 4;
    let mut ranges = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        ranges.push((u32_at(f, p)?, u32_at(f, p + 4)?));
        p += 8;
    }
    let len = u32_at(f, p)? as usize;
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(f.get(p + 4..)?, len).ok()?;
    let total: usize = ranges.iter().map(|(lo, hi)| hi.saturating_sub(*lo) as usize).sum();
    (raw.len() == len && total == len).then_some((extra?, ranges, raw))
}

/// A hash of the game files the simulation reads, as this copy reads them: the exe `exe`, its rule
/// files and the network maps (the peers' [`rl_net::net::Identity`]). With mods, every file they
/// replace as well, pictures and sounds too: peers play together only with the same ones. The names
/// of the mods do not matter.
pub fn content_hash(vfs: &rl_host::vfs::Vfs, exe: &[u8]) -> u64 {
    use crate::lockstep::hash_bytes;
    let mut h = hash_bytes(exe.len() as u64, exe);
    let mut files: Vec<(String, std::path::PathBuf)> = ["RISING.INI", "RISING.RUL", "MONSTRE.INI"]
        .iter()
        .filter_map(|n| Some((n.to_string(), vfs.resolve(&format!("C:\\{n}"))?)))
        .collect();
    let mut maps: Vec<(String, std::path::PathBuf)> = vfs
        .find("C:\\WORLD\\NET\\*.NET")
        .entries
        .into_iter()
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().to_ascii_uppercase(), p)))
        .collect();
    maps.sort();
    files.extend(maps);
    for (name, path) in files {
        h = hash_bytes(h, name.as_bytes());
        let d = std::fs::read(path).unwrap_or_default();
        h = hash_bytes(h ^ d.len() as u64, &d);
    }
    for (name, path) in vfs.mods.files() {
        h = hash_bytes(h, name.as_bytes());
        let d = std::fs::read(path).unwrap_or_default();
        h = hash_bytes(h ^ d.len() as u64, &d);
    }
    h
}

/// This program's build, for [`rl_net::net::Identity`]: `RL_BUILD_ID` when it was built, else the
/// package version.
pub fn build_id() -> String {
    let id = option_env!("RL_BUILD_ID").unwrap_or(env!("CARGO_PKG_VERSION"));
    // A test of the refusal sets another at run time.
    std::env::var("RL_NET_BUILD").unwrap_or_else(|_| format!("rising-lands {id}"))
}

#[cfg(test)]
#[path = "netsync_tests.rs"]
mod file_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{wr_bytes, wr32};
    use crate::testing::bare_core;
    use rl_game::layout::players::{PLAYERS_PTR, SAVED_PLAYERS_PTR};
    use rl_host::dplay::{Event, Network, Objects, SessionInfo};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    pub(super) type Queue = Rc<RefCell<VecDeque<Event>>>;

    /// One end of a two-copy session in memory: what it sends on the sync channel arrives at the other.
    struct Link {
        hosting: bool,
        inbox: Queue,
        other: Queue,
    }

    impl Network for Link {
        fn sessions(&self) -> Vec<SessionInfo> {
            Vec::new()
        }
        fn players(&self) -> Vec<(u32, String, bool)> {
            vec![(1, "host".into(), self.hosting), (2, "peer".into(), !self.hosting)]
        }
        fn next_event(&self) -> Option<Event> {
            self.inbox.borrow_mut().pop_front()
        }
        fn hosting(&self) -> bool {
            self.hosting
        }
        fn send_sync(&self, data: &[u8]) {
            let from = if self.hosting { 0 } else { 1 };
            self.other.borrow_mut().push_back(Event::Sync { from, data: data.to_vec() });
        }
    }

    /// Something that a game has besides its memory.
    pub(super) fn queue(building: u16) -> Extra {
        use rl_game::buildings::rally::{Rally, Target};
        Extra { rally: vec![Rally { building, clan: 1, target: Target::Tile(0x506) }], ..Extra::default() }
    }

    pub(super) fn copy(hosting: bool, inbox: &Queue, other: &Queue) -> Core {
        let mut uc = bare_core();
        let s = &mut uc;
        s.com.dplay = Objects::new(Link { hosting, inbox: inbox.clone(), other: other.clone() });
        s.netsync.enabled = true;
        s.netsync.config = Config { every: 1, ..Config::default() };
        s.netsync.image = vec![(0x496000, 0x4a0000)];
        wr_bytes(&mut uc, NETWORK, &[1]);
        wr_bytes(&mut uc, SCREEN, &[if hosting { 6 } else { 7 }]);
        wr32(&mut uc, STEP_COUNTER, 10);
        uc
    }

    pub(super) fn shared(uc: &Core) -> u64 {
        hash_ranges(uc, &shared_ranges(uc, &uc.netsync.image))
    }

    pub(super) fn step(host: &mut Core, peer: &mut Core, counter: u32) {
        for uc in [&mut *host, &mut *peer] {
            wr32(uc, STEP_COUNTER, counter);
        }
        // The host ends a step first: a peer that waits for it would wait alone here.
        end_frame(host);
        end_frame(peer);
    }

    /// Two copies in memory: the peer takes the host's seeds at the start; a byte poked on the peer is
    /// found at the next check and repaired two steps later, by the host's memory.
    #[test]
    fn seeds_are_shared_and_a_drift_is_found_and_repaired() {
        let (a, b): (Queue, Queue) = Default::default();
        let (mut host, mut peer) = (copy(true, &a, &b), copy(false, &b, &a));
        end_frame(&mut host);
        end_frame(&mut peer);
        wr32(&mut host, GAME_SEED, 0x1234);
        wr32(&mut host, AI_SEED, 0x55);
        wr32(&mut peer, GAME_SEED, 0x999);
        for uc in [&mut host, &mut peer] {
            wr_bytes(uc, SCREEN, &[0]);
            end_frame(uc);
        }
        assert_eq!((rd32(&peer, GAME_SEED), rd32(&peer, AI_SEED)), (0x1234, 0x55));
        step(&mut host, &mut peer, 11);
        assert_eq!(shared(&host), shared(&peer));
        assert_eq!(host.netsync.desyncs, 0);
        wr32(&mut peer, 0x497000, 0xdead);
        // The host ends each step first, so it compares the peer's check of step 12 at step 13.
        step(&mut host, &mut peer, 12);
        assert_eq!(host.netsync.desyncs, 0);
        step(&mut host, &mut peer, 13);
        assert_eq!(host.netsync.desyncs, 1);
        assert_eq!(peer.netsync.resync_at, Some(15));
        step(&mut host, &mut peer, 14);
        assert_eq!(host.netsync.desyncs, 2, "step 13 differs too");
        assert_ne!(shared(&host), shared(&peer));
        step(&mut host, &mut peer, 15);
        assert_eq!(shared(&host), shared(&peer));
        assert_eq!(rd32(&peer, 0x497000), 0);
        assert_eq!((host.netsync.resyncs, peer.netsync.resyncs), (1, 1));
        // The peer's check of step 14, from before the resync, does not start another.
        step(&mut host, &mut peer, 16);
        step(&mut host, &mut peer, 17);
        assert_eq!(host.netsync.desyncs, 2);
        assert_eq!(host.netsync.resync_at, None);
    }

    /// Without a network nothing happens, not even in a session of `Offline`.
    #[test]
    fn nothing_runs_when_not_enabled() {
        let (a, b): (Queue, Queue) = Default::default();
        let mut uc = copy(false, &a, &b);
        uc.netsync.enabled = false;
        wr_bytes(&mut uc, SCREEN, &[0]);
        end_frame(&mut uc);
        wr32(&mut uc, STEP_COUNTER, 11);
        end_frame(&mut uc);
        assert!(b.borrow().is_empty(), "nothing sent");
        assert_eq!(uc.netsync.last_counter, None);
    }

    #[test]
    fn config_reads_switches_and_defaults_to_on_every_30() {
        let d = Config::default();
        assert_eq!((d.seeds, d.resync, d.every, d.ai, d.ahead), (true, true, 30, false, None));
        assert_eq!(d.step.as_micros(), 33_333);
    }

    /// The seed is a struct's while the ports run (`rl_game::bridge`): the host's start, its tick of a
    /// computer clan and its snapshot reach the peer's struct, and a drift in it is seen.
    #[test]
    fn what_structs_own_is_kept_in_step_too() {
        let (a, b): (Queue, Queue) = Default::default();
        let (mut host, mut peer) = (copy(true, &a, &b), copy(false, &b, &a));
        let seed = |uc: &Core| uc.bridge.state().rng.seed;
        for uc in [&mut host, &mut peer] {
            uc.bridge.check = true;
            players_with(uc, [1, 1, 0, 0]);
            end_frame(uc);
        }
        host.netsync.config.ai = true;
        host.bridge.state_mut().rng.seed = 0x1234;
        for uc in [&mut host, &mut peer] {
            wr_bytes(uc, SCREEN, &[0]);
            end_frame(uc);
        }
        assert_eq!((seed(&host), seed(&peer)), (0x1234, 0x1234));
        assert_eq!(ai_tick_begin(&mut host, 2), AiTick::Record);
        host.bridge.state_mut().rng.seed = 0x1299;
        let s = host.bridge.state_mut();
        s.players.records[2].ally_mask = 1;
        s.players.pair_flags[1].ticks = 3;
        // The clan played on the host is its own business.
        s.local.clan.clan = 1;
        crate::flat::mem_write(&mut host, 0x497000, &[5]);
        ai_tick_end(&mut host, 2);
        assert_eq!(ai_tick_begin(&mut peer, 2), AiTick::Applied);
        assert_eq!((seed(&peer), peer.netsync.ai_stats.bytes), (0x1299, 3), "the bytes that changed, and the poke");
        let s = peer.bridge.state();
        assert_eq!((s.players.records[2].ally_mask, s.local.clan.clan), (1, 0));
        // A tick that leaves the struct alone sends nothing of it.
        ai_tick_begin(&mut host, 2);
        ai_tick_end(&mut host, 2);
        assert_eq!(host.netsync.ai_stats.bytes, 3);
        step(&mut host, &mut peer, 11);
        step(&mut host, &mut peer, 12);
        assert_eq!(host.netsync.desyncs, 0);
        peer.bridge.state_mut().rng.seed = 1;
        for n in 13..=16 {
            step(&mut host, &mut peer, n);
        }
        assert!(host.netsync.desyncs > 0);
        assert_eq!((seed(&peer), peer.netsync.resyncs), (0x1299, 1));
    }

    /// The two blocks of player records in the guest's heap, with these controllers, owned by the structs.
    fn players_with(uc: &mut Core, controllers: [u8; 4]) {
        uc.ram.push(crate::core::HostRam::new(rl_mem::HEAP_BASE, 0x1_0000).expect("guest heap"));
        for ptr in [PLAYERS_PTR, SAVED_PLAYERS_PTR] {
            let block = uc.heap.alloc(0x64);
            ptr.set(uc, block);
        }
        for (clan, controller) in (0..).zip(controllers) {
            players::change_in_memory(uc, clan, |p| p.controller = controller);
        }
        uc.import_state();
    }

    fn controllers(uc: &mut Core) -> [u8; 4] {
        uc.with_memory(|c| [0, 1, 2, 3].map(|clan| players::in_memory(c, clan).controller))
    }

    /// Fix C20 in two copies: the host's option gives the empty clans to the computer on both; the
    /// host runs their ticks and the peer writes what they changed, less local and non-game memory.
    #[test]
    fn computer_clans_run_on_the_host_and_their_writes_reach_the_peer() {
        let (a, b): (Queue, Queue) = Default::default();
        let (mut host, mut peer) = (copy(true, &a, &b), copy(false, &b, &a));
        for uc in [&mut host, &mut peer] {
            players_with(uc, [1, 1, 0, 0]);
            end_frame(uc);
        }
        host.netsync.config.ai = true;
        for uc in [&mut host, &mut peer] {
            wr_bytes(uc, SCREEN, &[0]);
            end_frame(uc);
        }
        for uc in [&mut host, &mut peer] {
            assert_eq!(controllers(uc), [1, 1, 2, 2]);
            assert_eq!(uc.netsync.ai_clans, 0xc);
        }
        assert_eq!(ai_tick_begin(&mut host, 1), AiTick::Run, "a human's clan");
        assert_eq!(ai_tick_begin(&mut host, 2), AiTick::Record);
        for (addr, bytes) in [
            (0x497000, &[1, 2, 3, 4][..]),
            (0x497010, &0x55u32.to_le_bytes()),
            // Local (sound volumes) and outside the game's memory (a stack, say): not sent.
            (0x498f14, &[9]),
            (0x4f0000, &[7]),
        ] {
            crate::flat::mem_write(&mut host, addr, bytes);
        }
        // The host's own player (clan 0) is told by the game itself; clan 1, a human, is on the peer.
        assert!(!ai_notice_for(&mut host, 0) && !ai_notice_for(&mut host, 2) && ai_notice_for(&mut host, 1));
        let told = AiNotice { clan: 1, kind: 0xa, value: 0x18f, slots: false };
        host.netsync.ai_notices_out.push(told);
        ai_tick_end(&mut host, 2);
        assert_eq!(host.netsync.ai_writes, None);
        assert_eq!(ai_tick_begin(&mut peer, 2), AiTick::Applied);
        assert_eq!(peer.netsync.ai_notices_in, [told]);
        assert!(!ai_notice_for(&mut host, 1), "only during a tick");
        assert_eq!((rd32(&peer, 0x497000), rd32(&peer, 0x497010)), (0x0403_0201, 0x55));
        assert_eq!((rd_bytes(&peer, 0x498f14, 1)[0], rd_bytes(&peer, 0x4f0000, 1)[0]), (0, 0));
        assert_eq!(shared(&host), shared(&peer));
        let (h, p) = (host.netsync.ai_stats, peer.netsync.ai_stats);
        assert_eq!((h.ticks, h.bytes, h.spans), (1, 8, 2));
        assert_eq!((p.ticks, p.bytes, p.spans, p.sent), (1, 8, 2, h.sent));
    }

    /// With the option off nothing changes: no clan is the computer's and every tick runs.
    #[test]
    fn without_the_option_the_empty_clans_stay_empty() {
        let (a, b): (Queue, Queue) = Default::default();
        let (mut host, mut peer) = (copy(true, &a, &b), copy(false, &b, &a));
        for uc in [&mut host, &mut peer] {
            players_with(uc, [1, 0, 0, 0]);
            end_frame(uc);
        }
        for uc in [&mut host, &mut peer] {
            wr_bytes(uc, SCREEN, &[0]);
            end_frame(uc);
            assert_eq!(controllers(uc), [1, 0, 0, 0]);
            assert_eq!(ai_tick_begin(uc, 2), AiTick::Run);
        }
    }

    /// By blocks where the ranges are cut as before, by address where not: the same changes, at the edges of blocks and
    /// ranges too.
    #[test]
    fn changes_are_found_whatever_the_cut() {
        let n = BLOCK as u32;
        let (lo, mid, hi) = (0x1000, 0x1000 + 3 * n + 5, 0x1000 + 5 * n);
        let before: Vec<u8> = (0..hi - lo).map(|i| (i * 7) as u8).collect();
        let mut after = before.clone();
        for x in [0, n - 1, n, 2 * n + 9, 3 * n + 4, 3 * n + 5, 4 * n + 4, 4 * n + 5, 5 * n - 1] {
            after[x as usize] ^= 1;
        }
        let want = [
            (lo, lo + 1),
            (lo + n - 1, lo + n + 1),
            (lo + 2 * n + 9, lo + 2 * n + 10),
            (mid - 1, mid + 1),
            (mid + n - 1, mid + n + 1),
            (hi - 1, hi),
        ];
        let two = [(lo, mid), (mid, hi)];
        assert_eq!(changed(&two, &before, &two, &after), want);
        assert_eq!(changed(&[(lo, hi)], &before, &two, &after), want);
        assert_eq!(changed(&two, &before, &two, &before), []);
    }

    #[test]
    fn write_logs_merge_and_meet_the_shared_ranges() {
        assert_eq!(merge_writes(vec![(0x20, 4), (0x10, 4), (0x14, 2), (0x22, 8)]), [(0x10, 0x16), (0x20, 0x2a)]);
        assert_eq!(
            intersect(&[(0x10, 0x30), (0x40, 0x50)], &[(0x0, 0x18), (0x28, 0x44)]),
            [(0x10, 0x18), (0x28, 0x30), (0x40, 0x44)]
        );
        let old = [(0x100, 0x110), (0x200, 0x204)];
        let before = [0u8; 20];
        let mut after = [0u8; 20 + 8];
        after[1] = 1;
        after[5] = 2;
        after[15] = 3;
        // Cut up differently after (0x100..0x104 and 0x104..0x110): compared by address. The range at
        // 0x300 is new: changed whole.
        let ranges = [(0x100, 0x104), (0x104, 0x110), (0x200, 0x204), (0x300, 0x308)];
        let want = [(0x101, 0x102), (0x105, 0x106), (0x10f, 0x110), (0x300, 0x308)];
        assert_eq!(changed(&old, &before, &ranges, &after), want);
        let spans = vec![(0x101, vec![1, 0, 0, 0, 2]), (0x10f, vec![3])];
        let notices = [AiNotice { clan: 1, kind: 0x21, value: 0x25d, slots: true }];
        for extra in [None, Some(Extra::default()), Some(queue(4))] {
            let f = ai_delta_frame(7, 3, &notices, extra.as_ref(), &spans);
            assert_eq!((u32_at(&f, 1), f[5]), (Some(7), 3));
            assert_eq!(parse_ai_delta(&f), Some((notices.to_vec(), extra, spans.clone())));
            assert_eq!(parse_ai_delta(&f[..f.len() - 1]), None);
        }
    }

    #[test]
    fn snapshot_frames_parse_and_refuse_a_bad_length() {
        let raw: Vec<u8> = (0..24u8).collect();
        let packed = miniz_oxide::deflate::compress_to_vec(&raw, 1);
        let mut f = vec![SNAPSHOT];
        f.extend_from_slice(&7u32.to_le_bytes());
        extra_out(&mut f, Some(&queue(4)));
        f.extend_from_slice(&2u32.to_le_bytes());
        for v in [0x1000u32, 0x1010, 0x2000, 0x2008] {
            f.extend_from_slice(&v.to_le_bytes());
        }
        f.extend_from_slice(&24u32.to_le_bytes());
        let mut good = f.clone();
        good.extend_from_slice(&packed);
        assert_eq!(parse_snapshot(&good), Some((queue(4), vec![(0x1000, 0x1010), (0x2000, 0x2008)], raw.clone())));
        // The ranges say 24 bytes; 23 do not do.
        let mut short = f.clone();
        short[f.len() - 4] = 23;
        short.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(&raw[..23], 1));
        assert_eq!(parse_snapshot(&short), None);
        assert_eq!(parse_snapshot(&good[..10]), None);
        // One damaged byte of what is no memory.
        good[30] ^= 1;
        assert_eq!(parse_snapshot(&good), None);
    }
}
