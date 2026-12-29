//! Lockstep replay (P2-06): a virtual clock, input recording and replay, and a hash of the game
//! state and of the screen at the end of every guest frame. `docs/HYBRID.md` §6 has the overview.
//!
//! * A **frame** is one pass of the game loop: it ends when the guest polls an empty message
//!   queue (`PeekMessageA`, see `win32.rs`), or when the guest exits. A **step** is one [`crate::core::Driver::step`]
//!   call; frontends inject input only between steps. Events are keyed by `(frame, step within
//!   the frame)`, so a recording made in the window replays the same way headless.
//! * In lockstep mode `GetTickCount`/`timeGetTime` return a virtual clock that advances by one
//!   frame interval (`RL_FPS`, default 30, divided by the game speed) per frame, instead of the
//!   wall clock.
//! * `RL_RECORD=file` writes the input events (window messages, key and cursor state, game speed,
//!   edge-scroll switch, debug console commands), the RNG seed at start and the size and hash of
//!   every file the game opens. `RL_REPLAY=file` feeds such a file back and ends the run at its
//!   last frame. `RL_HASHES=file` writes one line per frame, `<state hash> <screen hash>` in hex
//!   ([`FrameHash`]); `RL_EXPECT_HASHES=file` ends the run after the first frame where either
//!   differs from that file's (the warning says which). `RL_STATE_DUMP=frame:file[,..]` writes the
//!   hashed state bytes at the end of those frames, `RL_SCREEN_DUMP=frame:file[,..]` the screen as
//!   a PPM image (local data: never commit either).
//! * A recording of another rules profile than `original` says so in its header (`rules fixed`,
//!   P6-14); [`Lockstep::set_rules`] refuses to replay one under the other.
//! * The **state hash** covers the writable sections of the image (`.data`, `.bss`) and every live
//!   guest heap block except DirectDraw surfaces and DirectSound buffers (host-owned, and large).
//!   The stack is left out: native ports may leave different residue below ESP (`docs/HYBRID.md`
//!   §3). `RL_HASH=image` hashes the image sections only.
//! * The **screen hash** ([`screen_hash`]) covers the primary surface's size and 8-bit pixels and
//!   the colours of the palette attached to it (a palette change alters the picture with no pixel
//!   change); a fixed value while there is no primary surface. Of each 4-byte palette entry only
//!   the red, green and blue bytes count: the game's `set_palette` (`0x43ee31`) leaves the flags
//!   byte as stack residue, which native ports may leave differently, and it is not drawn. Drawing ports are checked
//!   by it; the state hash never sees the surfaces.

use crate::core::{Backend, Core};
use crate::core::{Msg, rd32};
use rl_game::rules::Rules;
use rl_host::ddraw;
use std::collections::VecDeque;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// The RNG seed (`0x4704dc` reads and writes it).
pub const RNG_SEED: u32 = 0x497164;
pub(crate) const FORMAT: &str = "rl-record 1";
/// More `GetTickCount` calls than this in one frame advance the clock by 1 ms each, so a guest
/// busy-wait on the clock still ends (two calls per frame is normal).
const CALLS_PER_FRAME: u32 = 64;

/// One input event, applied before step `step` of frame `frame`.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub frame: u64,
    pub step: u32,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A message appended to the guest's queue: hwnd, message, wparam, lparam.
    Msg(u32, u32, u32, u32),
    Key(u8, bool),
    Cursor(i32, i32),
    /// Game speed multiplier (F1-F4).
    Speed(f64),
    /// The frontend's edge-scroll switch (`State::block_edges`).
    BlockEdges(bool),
    /// A debug console command (`debug::run`).
    Cmd(String),
}

impl Event {
    pub fn to_line(&self) -> String {
        let at = format!("{}.{}", self.frame, self.step);
        match &self.kind {
            Kind::Msg(h, m, w, l) => format!("{at} msg {h:x} {m:x} {w:x} {l:x}"),
            Kind::Key(vk, d) => format!("{at} key {vk} {}", *d as u8),
            Kind::Cursor(x, y) => format!("{at} cur {x} {y}"),
            Kind::Speed(s) => format!("{at} speed {s}"),
            Kind::BlockEdges(b) => format!("{at} edges {}", *b as u8),
            Kind::Cmd(c) => format!("{at} cmd {c}"),
        }
    }

    pub fn parse(line: &str) -> Option<Event> {
        let (at, rest) = line.split_once(' ')?;
        let (f, s) = at.split_once('.')?;
        let (frame, step) = (f.parse().ok()?, s.parse().ok()?);
        let (what, args) = rest.split_once(' ').unwrap_or((rest, ""));
        let w: Vec<&str> = args.split_whitespace().collect();
        let hex = |i: usize| w.get(i).and_then(|v| u32::from_str_radix(v, 16).ok());
        let dec = |i: usize| w.get(i).and_then(|v| v.parse::<i32>().ok());
        let kind = match what {
            "msg" => Kind::Msg(hex(0)?, hex(1)?, hex(2)?, hex(3)?),
            "key" => Kind::Key(u8::try_from(dec(0)?).ok()?, dec(1)? != 0),
            "cur" => Kind::Cursor(dec(0)?, dec(1)?),
            "speed" => Kind::Speed(w.first()?.parse().ok()?),
            "edges" => Kind::BlockEdges(dec(0)? != 0),
            "cmd" => Kind::Cmd(args.to_string()),
            _ => return None,
        };
        Some(Event { frame, step, kind })
    }
}

/// A parsed recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recording {
    pub fps: f64,
    pub seed: Option<u32>,
    pub skip_movies: bool,
    /// The rules it was recorded under; `original` unless a `rules` line says otherwise. `rules
    /// fixed` has fix C40 on, `rules fixed-no-c40` off.
    pub rules: Rules,
    /// Files the game opened: name, size, hash.
    pub files: Vec<(String, u64, u64)>,
    pub events: Vec<Event>,
    /// The number of frames recorded.
    pub end: Option<u64>,
}

impl Recording {
    pub fn parse(text: &str) -> Result<Recording, String> {
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some(FORMAT) {
            return Err(format!("not a recording (first line must be `{FORMAT}`)"));
        }
        let mut r = Recording { fps: 30.0, ..Default::default() };
        for (n, line) in lines.enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = line.split_once(' ').unwrap_or((line, ""));
            let bad = || format!("line {}: cannot parse `{line}`", n + 2);
            match k {
                "fps" => r.fps = v.parse().map_err(|_| bad())?,
                "seed" => r.seed = Some(u32::from_str_radix(v.trim_start_matches("0x"), 16).map_err(|_| bad())?),
                "skip-movies" => r.skip_movies = v == "1",
                "rules" => r.rules = Rules::parse(v).ok_or_else(bad)?,
                // The port selection it was recorded with; only the emulator had one.
                "native" => {}
                "file" => {
                    let mut p = v.rsplitn(3, ' ');
                    let (h, s, name) = (p.next(), p.next(), p.next());
                    let h = h.and_then(|h| u64::from_str_radix(h, 16).ok()).ok_or_else(bad)?;
                    let s = s.and_then(|s| s.parse().ok()).ok_or_else(bad)?;
                    r.files.push((name.ok_or_else(bad)?.to_string(), s, h));
                }
                "end" => r.end = Some(v.parse().map_err(|_| bad())?),
                _ => r.events.push(Event::parse(line).ok_or_else(bad)?),
            }
        }
        Ok(r)
    }
}

/// What lockstep mode does in this run (from the environment).
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub record: Option<PathBuf>,
    pub replay: Option<PathBuf>,
    pub hashes: Option<PathBuf>,
    /// `RL_EXPECT_HASHES`: the run stops after the first frame whose hash differs from this file's.
    pub expect: Option<PathBuf>,
    pub dumps: Vec<(u64, PathBuf)>,
    /// `RL_PIXEL_HASHES` ([`crate::pixels`]).
    pub pixels: Option<PathBuf>,
    /// `RL_SCREEN_DUMP`: the screen as a PPM image at the end of these frames.
    pub screen_dumps: Vec<(u64, PathBuf)>,
    pub heap: bool,
    pub fps: f64,
}

/// `frame:file[,frame:file..]` of `RL_STATE_DUMP` and `RL_SCREEN_DUMP`.
fn parse_dumps(var: &str, spec: &str) -> Result<Vec<(u64, PathBuf)>, String> {
    spec.split(',')
        .map(|d| {
            let (f, p) = d.split_once(':').ok_or_else(|| format!("{var}: `{d}` is not frame:file"))?;
            Ok((f.parse().map_err(|_| format!("{var}: bad frame `{f}`"))?, PathBuf::from(p)))
        })
        .collect()
}

impl Config {
    /// `None` unless one of `RL_RECORD`, `RL_REPLAY`, `RL_HASHES`, `RL_STATE_DUMP`,
    /// `RL_SCREEN_DUMP` or `RL_LOCKSTEP` is set.
    pub fn from_env() -> Result<Option<Config>, String> {
        let p = |k: &str| std::env::var_os(k).map(PathBuf::from);
        let dumps = |var: &str| match std::env::var(var) {
            Ok(spec) => parse_dumps(var, &spec),
            Err(_) => Ok(Vec::new()),
        };
        let c = Config {
            record: p("RL_RECORD"),
            replay: p("RL_REPLAY"),
            hashes: p("RL_HASHES"),
            expect: p("RL_EXPECT_HASHES"),
            pixels: p("RL_PIXEL_HASHES"),
            dumps: dumps("RL_STATE_DUMP")?,
            screen_dumps: dumps("RL_SCREEN_DUMP")?,
            heap: std::env::var("RL_HASH").map_or(true, |v| v != "image"),
            fps: std::env::var("RL_FPS").ok().and_then(|v| v.parse().ok()).filter(|f: &f64| *f > 0.0).unwrap_or(30.0),
        };
        let on = c.record.is_some()
            || c.replay.is_some()
            || c.hashes.is_some()
            || c.pixels.is_some()
            || !c.dumps.is_empty()
            || !c.screen_dumps.is_empty()
            || std::env::var_os("RL_LOCKSTEP").is_some();
        Ok(on.then_some(c))
    }
}

/// Input state as the guest saw it at the end of the last step.
#[derive(Clone)]
struct Snap {
    msgs: usize,
    keys: [bool; 256],
    cursor: (i32, i32),
    speed: f64,
    block_edges: bool,
}

pub struct Lockstep {
    /// Frames completed.
    pub frame: u64,
    /// Steps run in the current frame.
    pub step: u32,
    fps: f64,
    frame_us: f64,
    clock_us: f64,
    calls_this_frame: u32,
    started: bool,
    snap: Option<Snap>,
    record: Option<BufWriter<std::fs::File>>,
    replay: VecDeque<Event>,
    /// The frame count at which the replay ends.
    pub end: Option<u64>,
    expect_seed: Option<u32>,
    expect_files: VecDeque<(String, u64, u64)>,
    /// The replay reached its end; the frontend should stop.
    pub finished: bool,
    hashes: Option<BufWriter<std::fs::File>>,
    pixels: Option<crate::pixels::PixelLog>,
    /// Hashes to stop at the first divergence from (`Config::expect`).
    expect: Option<Vec<FrameHash>>,
    dumps: Vec<(u64, PathBuf)>,
    screen_dumps: Vec<(u64, PathBuf)>,
    heap: bool,
    /// Writable image sections: `[start, end)`.
    pub image: Vec<(u32, u32)>,
    /// Mismatches seen while replaying (seed, files).
    pub warnings: Vec<String>,
    /// The replayed recording ran with `--skip-intro` (`None`: not replaying).
    pub replay_skip_movies: Option<bool>,
    /// The rules of the run, written in a recording's header.
    rules: Rules,
    /// The profile of the replayed recording (`None`: not replaying).
    replay_rules: Option<Rules>,
}

/// The hashes of one frame: one line of a hashes file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameHash {
    /// Image sections and heap ([`state_hash`]).
    pub state: u64,
    /// Primary surface and its palette ([`screen_hash`]).
    pub screen: u64,
}

impl FrameHash {
    /// `<state> <screen>`, each 16 hex digits.
    pub fn to_line(&self) -> String {
        format!("{:016x} {:016x}", self.state, self.screen)
    }

    pub fn parse(line: &str) -> Option<FrameHash> {
        let mut w = line.split_whitespace();
        let mut hex = || w.next().and_then(|v| u64::from_str_radix(v, 16).ok());
        let h = FrameHash { state: hex()?, screen: hex()? };
        w.next().is_none().then_some(h)
    }

    /// What differs from `other`: `"state"`, `"screen"`, `"state and screen"`, or `None`.
    pub fn differs(&self, other: &FrameHash) -> Option<&'static str> {
        match (self.state != other.state, self.screen != other.screen) {
            (true, true) => Some("state and screen"),
            (true, false) => Some("state"),
            (false, true) => Some("screen"),
            (false, false) => None,
        }
    }
}

/// A hashes file: one [`FrameHash`] line per frame.
fn read_expected(p: &Path) -> Result<Vec<FrameHash>, String> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("RL_EXPECT_HASHES: {}: {e}", p.display()))?;
    t.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            FrameHash::parse(l).ok_or_else(|| {
                format!("RL_EXPECT_HASHES: bad line `{l}` (want `<state> <screen>` in hex; re-record an old file)")
            })
        })
        .collect()
}

fn create(p: &Path) -> Result<BufWriter<std::fs::File>, String> {
    if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::File::create(p).map(BufWriter::new).map_err(|e| format!("{}: {e}", p.display()))
}

impl Lockstep {
    /// `image`: the writable sections of the exe.
    pub fn new(cfg: &Config, image: Vec<(u32, u32)>) -> Result<Lockstep, String> {
        let rec = match &cfg.replay {
            Some(p) => Some(Recording::parse(
                &std::fs::read_to_string(p).map_err(|e| format!("RL_REPLAY: {}: {e}", p.display()))?,
            )?),
            None => None,
        };
        let fps = rec.as_ref().map_or(cfg.fps, |r| r.fps);
        let ls = Lockstep {
            frame: 0,
            step: 0,
            fps,
            frame_us: 1e6 / fps,
            clock_us: 0.0,
            calls_this_frame: 0,
            started: false,
            snap: None,
            record: cfg.record.as_deref().map(create).transpose()?,
            replay: rec.as_ref().map(|r| r.events.iter().cloned().collect()).unwrap_or_default(),
            end: rec.as_ref().and_then(|r| r.end),
            expect_seed: rec.as_ref().and_then(|r| r.seed),
            expect_files: rec.as_ref().map(|r| r.files.iter().cloned().collect()).unwrap_or_default(),
            finished: false,
            hashes: cfg.hashes.as_deref().map(create).transpose()?,
            expect: cfg.expect.as_deref().map(read_expected).transpose()?,
            pixels: match &cfg.pixels {
                Some(p) => {
                    let block = std::env::var("RL_PIXEL_BLOCK").ok().and_then(|v| v.parse().ok());
                    Some(crate::pixels::PixelLog::new(Box::new(create(p)?), block.unwrap_or(crate::pixels::BLOCK)))
                }
                None => None,
            },
            dumps: cfg.dumps.clone(),
            screen_dumps: cfg.screen_dumps.clone(),
            heap: cfg.heap,
            image,
            warnings: Vec::new(),
            replay_skip_movies: rec.as_ref().map(|r| r.skip_movies),
            rules: Rules::default(),
            replay_rules: rec.as_ref().map(|r| r.rules),
        };
        Ok(ls)
    }

    /// Whether the run makes a recording or plays one, whose rules are those of its header.
    pub(crate) fn keeps_rules(&self) -> bool {
        self.record.is_some() || self.replay_rules.is_some()
    }

    /// Whether the first step has begun: a recording's header, with its rules, is written then.
    pub(crate) fn started(&self) -> bool {
        self.started
    }

    /// Tells the session the run's rules profile. A replay under another profile than its
    /// recording's would diverge, or show nothing: it is refused.
    pub fn set_rules(&mut self, rules: Rules) -> Result<(), String> {
        if let Some(want) = self.replay_rules.filter(|w| *w != rules) {
            return Err(format!(
                "RL_REPLAY: the recording was made with the `{}` rules and this run has `{}` (set RL_RULES={})",
                want.name(),
                rules.name(),
                want.name()
            ));
        }
        self.rules = rules;
        Ok(())
    }

    fn write_record(&mut self, line: &str) {
        if let Some(w) = &mut self.record {
            let _ = writeln!(w, "{line}");
        }
    }

    fn emit(&mut self, kind: Kind) {
        let e = Event { frame: self.frame, step: self.step, kind };
        let line = e.to_line();
        self.write_record(&line);
    }

    fn header(&mut self, seed: u32, skip_movies: bool, fps: f64) {
        let h = format!("{FORMAT}\nfps {fps}\nseed {seed:#010x}\nskip-movies {}", skip_movies as u8);
        self.write_record(&h);
        // Only when not the default, so that recordings of the original rules look as before.
        if self.rules != Rules::default() {
            let line = format!("rules {}", self.rules.name());
            self.write_record(&line);
        }
    }

    /// Flushes the output files and writes the recording's `end` line.
    pub fn finish(&mut self) {
        let end = format!("end {}", self.frame);
        if let Some(mut w) = self.record.take() {
            let _ = writeln!(w, "{end}");
            let _ = w.flush();
        }
        if let Some(mut w) = self.hashes.take() {
            let _ = w.flush();
        }
        if let Some(mut w) = self.pixels.take() {
            w.finish();
        }
    }
}

impl Drop for Lockstep {
    fn drop(&mut self) {
        self.finish();
    }
}

fn snap(s: &Core) -> Snap {
    Snap { msgs: s.msgs.len(), keys: s.keys, cursor: s.cursor, speed: s.speed, block_edges: s.block_edges }
}

pub(crate) fn apply(m: &mut dyn Backend, k: &Kind) {
    let s = m.core_mut();
    match k {
        Kind::Msg(hwnd, message, wparam, lparam) => {
            s.msgs.push_back(Msg { hwnd: *hwnd, message: *message, wparam: *wparam, lparam: *lparam })
        }
        Kind::Key(vk, d) => s.keys[*vk as usize] = *d,
        Kind::Cursor(x, y) => s.cursor = (*x, *y),
        Kind::Speed(v) => s.speed = *v,
        Kind::BlockEdges(b) => s.block_edges = *b,
        Kind::Cmd(c) => {
            let out = m.console(c);
            eprintln!("[replay] {c}: {out}");
        }
    }
}

/// Before each [`crate::core::Driver::step`]: applies the replay events that are due and records
/// what the frontend changed since the last step.
///
/// Steps native code stood in for since the last step ([`Core::skipped_steps`], guest callbacks
/// it ran itself where the COM stub path takes a step for each) count first, so the step keys of
/// replayed input stay those of the stub path.
pub fn before_step(m: &mut dyn Backend) {
    skip_steps(m.core_mut());
    let Some(mut ls) = m.core_mut().lockstep.take() else { return };
    if !ls.started {
        ls.started = true;
        let seed = m.core_mut().with_memory(|c| rd32(c, RNG_SEED));
        let skip = m.core().objects.movies.skip;
        let fps = ls.fps;
        ls.header(seed, skip, fps);
        if let Some(want) = ls.expect_seed.filter(|w| *w != seed) {
            ls.warnings.push(format!("RNG seed {seed:#x} differs from the recording's {want:#x}"));
        }
    }
    let at = (ls.frame, ls.step);
    while ls.replay.front().is_some_and(|e| (e.frame, e.step) <= at) {
        let e = ls.replay.pop_front().unwrap();
        m.core_mut().lockstep = Some(ls);
        apply(m, &e.kind);
        ls = m.core_mut().lockstep.take().unwrap();
    }
    if ls.record.is_some()
        && let Some(old) = ls.snap.take()
    {
        let s = m.core();
        let mut ev = Vec::new();
        for m in s.msgs.iter().skip(old.msgs) {
            ev.push(Kind::Msg(m.hwnd, m.message, m.wparam, m.lparam));
        }
        for vk in 0..256 {
            if s.keys[vk] != old.keys[vk] {
                ev.push(Kind::Key(vk as u8, s.keys[vk]));
            }
        }
        if s.cursor != old.cursor {
            ev.push(Kind::Cursor(s.cursor.0, s.cursor.1));
        }
        if s.speed != old.speed {
            ev.push(Kind::Speed(s.speed));
        }
        if s.block_edges != old.block_edges {
            ev.push(Kind::BlockEdges(s.block_edges));
        }
        for k in ev {
            ls.emit(k);
        }
    }
    ls.step += 1;
    m.core_mut().lockstep = Some(ls);
}

/// Adds the steps native code stood in for to the step counter.
fn skip_steps(c: &mut Core) {
    let n = std::mem::take(&mut c.skipped_steps);
    if let Some(ls) = c.lockstep.as_mut() {
        ls.step += n;
    }
}

/// After each step: remembers the input state the guest has seen.
pub fn after_step(c: &mut Core) {
    if c.lockstep.as_ref().is_some_and(|l| l.record.is_some()) {
        let s = snap(c);
        c.lockstep.as_mut().unwrap().snap = Some(s);
    }
}

/// A debug console command is about to run (recorded as an event of the next step).
pub fn note_command(c: &mut Core, line: &str) {
    skip_steps(c);
    if let Some(ls) = c.lockstep.as_mut()
        && ls.record.is_some()
    {
        ls.emit(Kind::Cmd(line.to_string()));
    }
}

impl Lockstep {
    /// `GetTickCount` / `timeGetTime` in lockstep mode: the frame clock, a millisecond more for
    /// every call past [`CALLS_PER_FRAME`] in the same frame.
    pub fn tick(&mut self) -> u32 {
        self.calls_this_frame += 1;
        if self.calls_this_frame > CALLS_PER_FRAME {
            self.clock_us += 1000.0;
        }
        (self.clock_us / 1000.0) as u32
    }
}

/// The game opened a file for reading: record its size and hash, or check them on replay.
pub fn note_file(c: &mut Core, name: &str) {
    if c.lockstep.as_ref().is_none_or(|l| l.record.is_none() && l.expect_files.is_empty()) {
        return;
    }
    let p = c.vfs.resolve(name);
    let bytes = p.and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let (size, h) = (bytes.len() as u64, hash_bytes(FNV_OFFSET, &bytes));
    let name = name.replace(' ', "_");
    let ls = c.lockstep.as_mut().unwrap();
    ls.write_record(&format!("file {name} {size} {h:016x}"));
    if let Some(pos) = ls.expect_files.iter().position(|f| f.0.eq_ignore_ascii_case(&name)) {
        let (_, s, eh) = ls.expect_files.remove(pos).unwrap();
        if (s, eh) != (size, h) {
            ls.warnings.push(format!("{name}: {size} bytes hash {h:016x}, the recording has {s} bytes {eh:016x}"));
        }
    }
}

/// The ranges the state hash covers, in address order.
pub fn hashed_ranges(c: &Core) -> Vec<(u32, u32)> {
    let Some(ls) = c.lockstep.as_ref() else { return Vec::new() };
    game_ranges(c, &ls.image, ls.heap)
}

/// The exe's writable sections `image`, then (`heap`) every guest heap block but DirectDraw surfaces
/// and DirectSound buffers, in address order: the game's memory.
pub fn game_ranges(s: &Core, image: &[(u32, u32)], heap: bool) -> Vec<(u32, u32)> {
    let mut v = image.to_vec();
    if heap {
        let mut skip: Vec<u32> = s
            .com
            .dsound
            .buffers
            .values()
            .map(|b| b.mem)
            .chain(s.com.ddraw.objs.values().filter_map(|o| match o {
                ddraw::Obj::Surface(sf) => Some(sf.mem),
                _ => None,
            }))
            .collect();
        skip.sort_unstable();
        let mut blocks: Vec<(u32, u32)> =
            s.heap.sizes.iter().filter(|(a, _)| skip.binary_search(a).is_err()).map(|(a, n)| (*a, a + n)).collect();
        blocks.sort_unstable();
        v.extend(blocks);
    }
    v
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a over 8-byte little-endian words (then the tail bytes): fast, and the same on every host.
pub fn hash_bytes(mut h: u64, b: &[u8]) -> u64 {
    let (words, tail) = b.as_chunks::<8>();
    for c in words {
        h = (h ^ u64::from_le_bytes(*c)).wrapping_mul(FNV_PRIME);
    }
    for &x in tail {
        h = (h ^ x as u64).wrapping_mul(FNV_PRIME);
    }
    h
}

/// Multiplier of [`mix`]: odd, so the multiplication is a bijection.
const MIX_K: u64 = 0x9e37_79b9_7f4a_7c15;
/// Starting offsets of the four lanes of [`hash_range`].
const LANES: [u64; 4] = [0x243f_6a88_85a3_08d3, 0x1319_8a2e_0370_7344, 0xa409_3822_299f_31d0, 0x082e_fa98_ec4e_6c89];

/// One step of the state hash. For a fixed `w` it is a bijection of `h` (xor, odd multiply,
/// rotate), so a word that differs always leaves a different lane behind.
fn mix(h: u64, w: u64) -> u64 {
    (h ^ w).wrapping_mul(MIX_K).rotate_left(29)
}

/// The state hash of one range, continuing from `h`: its address and length, then its bytes as
/// little-endian words spread over four independent lanes (so the CPU runs four multiplies at
/// once), folded back into one. Pure integer arithmetic: the same on every host.
pub fn hash_range(h: u64, lo: u32, bytes: &[u8]) -> u64 {
    let h = mix(h, lo as u64 | (bytes.len() as u64) << 32);
    let mut l = LANES.map(|s| h ^ s);
    let (blocks, rest) = bytes.as_chunks::<32>();
    for b in blocks {
        let (w, _) = b.as_chunks::<8>();
        for i in 0..4 {
            l[i] = mix(l[i], u64::from_le_bytes(w[i]));
        }
    }
    // Under 32 bytes left: whole words to lanes 0-2, the last 1-7 bytes zero-padded to lane 3
    // (the length is already in the hash).
    let (words, tail) = rest.as_chunks::<8>();
    for (i, w) in words.iter().enumerate() {
        l[i] = mix(l[i], u64::from_le_bytes(*w));
    }
    if !tail.is_empty() {
        let mut w = [0u8; 8];
        w[..tail.len()].copy_from_slice(tail);
        l[3] = mix(l[3], u64::from_le_bytes(w));
    }
    l.iter().fold(h, |h, &x| mix(h, x))
}

/// Calls `f` with the guest bytes `[lo, hi)`: in place if they are in host-allocated guest
/// memory, else copied out into `buf`.
pub(crate) fn with_bytes<R>(c: &Core, lo: u32, hi: u32, buf: &mut Vec<u8>, f: impl FnOnce(&[u8]) -> R) -> R {
    match c.slice(lo, hi) {
        Some(b) => f(b),
        None => {
            buf.resize((hi - lo) as usize, 0);
            let _ = c.read(lo, buf);
            f(buf)
        }
    }
}

/// The state hash: [`hash_range`] over every range in order. Ranges in host-allocated guest
/// memory are read in place; anything else is copied out.
pub fn state_hash(c: &Core) -> u64 {
    hash_of(c, &hashed_ranges(c))
}

/// [`hash_range`] over `ranges` in order.
pub(crate) fn hash_of(c: &Core, ranges: &[(u32, u32)]) -> u64 {
    let mut h = FNV_OFFSET;
    let mut buf = Vec::new();
    for &(lo, hi) in ranges {
        h = with_bytes(c, lo, hi, &mut buf, |b| hash_range(h, lo, b));
    }
    with_extra(c, h)
}

/// The hash `h` of the game's memory, and of what the game has besides ([`rl_game::savegame::extra`]): `h` itself if
/// that is nothing.
pub(crate) fn with_extra(c: &Core, h: u64) -> u64 {
    let extra = c.bridge.extra();
    if extra.is_empty() { h } else { hash_range(h, 0, &extra.to_bytes()) }
}

/// The screen hash while there is no primary surface.
pub const NO_SCREEN: u64 = 0x6e6f_2073_6372_6565;

/// The primary surface: its size, pixel memory and palette entries (`None`: no palette attached).
pub(crate) fn primary(c: &Core) -> Option<(u32, u32, u32, Option<&[u8; 1024]>)> {
    let (s, pal) = c.com.ddraw.screen()?;
    Some((s.w, s.h, s.mem, pal))
}

/// The screen hash: [`hash_range`] over the primary surface's pixels (keyed by its address and
/// size) and then its palette's 256 colours (red, green, blue of each entry; the flags byte is
/// stack residue, see the module doc), or a marker for no palette. The pixels are read in place.
/// [`NO_SCREEN`] if there is no primary surface yet.
pub fn screen_hash(c: &Core) -> u64 {
    let Some((w, h, mem, pal)) = primary(c) else { return NO_SCREEN };
    let mut buf = Vec::new();
    let x = mix(FNV_OFFSET, w as u64 | (h as u64) << 32);
    let x = with_bytes(c, mem, mem + w * h, &mut buf, |b| hash_range(x, mem, b));
    match pal {
        Some(e) => {
            let mut rgb = [0u8; 768];
            for (d, s) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(e.as_chunks::<4>().0) {
                d.copy_from_slice(&s[..3]);
            }
            hash_range(x, 0, &rgb)
        }
        None => mix(x, NO_SCREEN),
    }
}

/// The primary surface as a binary PPM (P6) image, palette applied; `None` without one.
pub fn screen_ppm(c: &Core) -> Option<Vec<u8>> {
    let (w, h, mem, pal) = primary(c)?;
    let pal = pal.copied().unwrap_or([0; 1024]);
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    let mut buf = Vec::new();
    with_bytes(c, mem, mem + w * h, &mut buf, |b| {
        out.reserve(b.len() * 3);
        for &i in b {
            out.extend_from_slice(&pal[i as usize * 4..i as usize * 4 + 3]);
        }
    });
    Some(out)
}

/// The hashed bytes as a dump: `RLSD1`, then `addr u32, len u32, bytes` per range.
pub fn state_dump(c: &Core) -> Vec<u8> {
    let mut out = b"RLSD1".to_vec();
    for (lo, hi) in hashed_ranges(c) {
        let mut buf = vec![0u8; (hi - lo) as usize];
        let _ = c.read(lo, &mut buf);
        out.extend_from_slice(&lo.to_le_bytes());
        out.extend_from_slice(&(hi - lo).to_le_bytes());
        out.extend_from_slice(&buf);
    }
    out
}

/// Parses [`state_dump`] output into `(addr, bytes)` ranges.
pub fn parse_dump(d: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, String> {
    let mut rest = d.strip_prefix(b"RLSD1").ok_or("not a state dump")?;
    let mut v = Vec::new();
    while !rest.is_empty() {
        if rest.len() < 8 {
            return Err("truncated state dump".into());
        }
        let a = u32::from_le_bytes(rest[0..4].try_into().unwrap());
        let n = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        let body = rest.get(8..8 + n).ok_or("truncated state dump")?;
        v.push((a, body.to_vec()));
        rest = &rest[8 + n..];
    }
    Ok(v)
}

/// The guest finished a frame (an empty message poll, or its exit): advance the clock, hash, dump.
pub fn end_frame(c: &mut Core) {
    // Network peers compare and repair their state first, so that the hashes below see it repaired.
    crate::netsync::end_frame(c);
    // The step count starts again: steps skipped earlier in this frame no longer matter.
    c.skipped_steps = 0;
    let Some(mut ls) = c.lockstep.take() else { return };
    ls.frame += 1;
    ls.step = 0;
    ls.calls_this_frame = 0;
    ls.clock_us += ls.frame_us / c.speed.max(0.01);
    let frame = ls.frame;
    let due =
        |d: &[(u64, PathBuf)]| -> Vec<PathBuf> { d.iter().filter(|d| d.0 == frame).map(|d| d.1.clone()).collect() };
    let (state_dumps, screen_dumps) = (due(&ls.dumps), due(&ls.screen_dumps));
    if let Some(p) = &mut ls.pixels {
        p.add(frame, crate::pixels::pixel_hash(c));
    }
    let hashing = ls.hashes.is_some() || ls.expect.is_some();
    c.lockstep = Some(ls);
    // The hashes and dumps below read guest memory: the state goes there, if anything asks for it.
    let exported = (hashing || !state_dumps.is_empty() || c.mp_trace.is_some()) && c.export_state();
    let h = hashing.then(|| FrameHash { state: state_hash(c), screen: screen_hash(c) });
    let write = |var: &str, p: &Path, d: &[u8]| {
        if let Err(e) = create(p).and_then(|mut w| w.write_all(d).map_err(|e| e.to_string())) {
            eprintln!("{var}: {}: {e}", p.display());
        }
    };
    for p in state_dumps {
        write("RL_STATE_DUMP", &p, &state_dump(c));
    }
    for p in screen_dumps {
        match screen_ppm(c) {
            Some(d) => write("RL_SCREEN_DUMP", &p, &d),
            None => eprintln!("RL_SCREEN_DUMP: frame {frame}: no primary surface yet"),
        }
    }
    crate::mp::end_frame(c);
    if exported {
        c.import_state();
    }
    crate::digest::end_frame(c);
    let ls = c.lockstep.as_mut().unwrap();
    if let (Some(w), Some(h)) = (&mut ls.hashes, h) {
        let mut line = h.to_line();
        line.push('\n');
        let _ = w.write_all(line.as_bytes());
    }
    if ls.end.is_some_and(|e| frame >= e) {
        ls.finished = true;
    }
    if let (Some(want), Some(h)) = (&ls.expect, h) {
        let what = match want.get(frame as usize - 1) {
            Some(w) => w.differs(&h).map(|d| format!("{d} hash differs from RL_EXPECT_HASHES")),
            None => Some("past the end of RL_EXPECT_HASHES".to_string()),
        };
        if let Some(what) = what {
            ls.warnings.push(format!("frame {frame}: {what}, stopping"));
            ls.finished = true;
            ls.expect = None;
        }
    }
}

/// A recording is being replayed: frontends must not add input of their own (not even the
/// window activation, which the recording already holds).
pub fn replaying(c: &Core) -> bool {
    c.lockstep.as_ref().is_some_and(|l| l.replay_skip_movies.is_some())
}

/// The replay has reached its last frame.
pub fn finished(c: &Core) -> bool {
    c.lockstep.as_ref().is_some_and(|l| l.finished)
}

/// Flushes the files and prints replay warnings.
pub fn finish(c: &mut Core) {
    if let Some(ls) = c.lockstep.as_mut() {
        ls.finish();
        for w in &ls.warnings {
            eprintln!("[replay] warning: {w}");
        }
        eprintln!("[lockstep] {} frames", ls.frame);
    }
}

/// The writable sections of a PE image as `[start, end)` guest addresses.
pub fn writable_sections(exe: &[u8]) -> Vec<(u32, u32)> {
    let Ok(pe) = goblin::pe::PE::parse(exe) else { return Vec::new() };
    let base = pe.image_base as u32;
    pe.sections
        .iter()
        .filter(|s| s.characteristics & goblin::pe::section_table::IMAGE_SCN_MEM_WRITE != 0)
        .map(|s| {
            let lo = base + s.virtual_address;
            (lo, lo + s.virtual_size.max(s.size_of_raw_data))
        })
        .collect()
}

#[cfg(test)]
#[path = "lockstep_tests.rs"]
mod file_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::AsCore;
    use crate::flat::FlatMachine;
    use crate::flat::tests::{PUMP_FRAMES, PUMP_SUM, PUMP_TICK, flat};
    use crate::testing::com_core;

    /// The flat tests' pump (program 4): ten frames of adding up the messages' lParams.
    fn pump() -> FlatMachine {
        flat(4)
    }

    fn run(cfg: &Config, post: &[(usize, u32)]) -> (u32, u32, FlatMachine) {
        let mut m = pump();
        m.core_mut().lockstep = Some(Box::new(Lockstep::new(cfg, vec![(PUMP_SUM, PUMP_FRAMES + 4)]).unwrap()));
        for i in 0..1000 {
            for (_, lp) in post.iter().filter(|p| p.0 == i) {
                crate::input::post(m.core_mut(), 0x200, 0, *lp);
            }
            if m.step().unwrap().is_some() {
                finish(m.core_mut());
                let (sum, tick) = (rd32(m.core(), PUMP_SUM), rd32(m.core(), PUMP_TICK));
                return (sum, tick, m);
            }
        }
        panic!("did not exit");
    }

    #[test]
    fn a_recording_replays_to_the_same_state_hashes() {
        let dir = std::env::temp_dir().join(format!("rl-lockstep-{}", std::process::id()));
        let p = |f: &str| Some(dir.join(f));
        let rec = Config { record: p("a.rec"), hashes: p("a.hashes"), heap: true, fps: 30.0, ..Default::default() };
        let (sum, tick, m) = run(&rec, &[(3, 7), (3, 5), (9, 100)]);
        drop(m);
        assert_eq!(sum, 112);
        assert_eq!(tick, 333, "virtual clock: the 10th empty poll ends frame 10, 10 x 33.3 ms");
        let text = std::fs::read_to_string(dir.join("a.rec")).unwrap();
        let r = Recording::parse(&text).unwrap();
        assert_eq!((r.fps, r.end, r.events.len()), (30.0, Some(11), 3));
        assert!(matches!(r.events[0].kind, Kind::Msg(_, 0x200, 0, 7)));
        let hashes = std::fs::read_to_string(dir.join("a.hashes")).unwrap();
        assert_eq!(hashes.lines().count(), 11, "the exit ends a frame too");

        let rep = Config { replay: p("a.rec"), hashes: p("b.hashes"), heap: true, fps: 30.0, ..Default::default() };
        let (sum2, tick2, m) = run(&rep, &[]);
        assert_eq!((sum2, tick2), (sum, tick));
        assert!(m.core().lockstep.as_ref().unwrap().warnings.is_empty());
        assert_eq!(std::fs::read_to_string(dir.join("b.hashes")).unwrap(), hashes);

        // Different input: the hashes differ from the frame the message lands in.
        let (_, _, m) = run(&Config { hashes: p("c.hashes"), heap: true, fps: 30.0, ..Default::default() }, &[(3, 8)]);
        drop(m);
        let c = std::fs::read_to_string(dir.join("c.hashes")).unwrap();
        let first = hashes.lines().zip(c.lines()).position(|(a, b)| a != b);
        assert!(first.is_some());

        // Expecting the first run's hashes: the same input never stops, other input stops at the
        // first frame that differs.
        let exp = |hashes: &str| Config {
            expect: p("a.hashes"),
            hashes: p(hashes),
            heap: true,
            fps: 30.0,
            ..Default::default()
        };
        let (_, _, m) = run(&exp("d.hashes"), &[(3, 7), (3, 5), (9, 100)]);
        assert!(m.core().lockstep.as_ref().unwrap().warnings.is_empty());
        let (_, _, m) = run(&exp("e.hashes"), &[(3, 8)]);
        let ls = m.core().lockstep.as_ref().unwrap();
        assert!(ls.finished);
        assert_eq!(
            ls.warnings,
            [format!("frame {}: state hash differs from RL_EXPECT_HASHES, stopping", first.unwrap() + 1)]
        );
        drop(m);
        // Each line holds both hashes (no screen here: the fixed value); a screen column that
        // differs stops the run too, and says so.
        let lines: Vec<FrameHash> = hashes.lines().map(|l| FrameHash::parse(l).unwrap()).collect();
        assert!(lines.iter().all(|h| h.screen == NO_SCREEN));
        let mut bent = lines.clone();
        bent[3].screen ^= 1;
        let text: String = bent.iter().map(|h| h.to_line() + "\n").collect();
        std::fs::write(dir.join("f.hashes"), text).unwrap();
        let cfg = Config { expect: p("f.hashes"), heap: true, fps: 30.0, ..Default::default() };
        let (_, _, m) = run(&cfg, &[(3, 7), (3, 5), (9, 100)]);
        let ls = m.core().lockstep.as_ref().unwrap();
        assert_eq!(ls.warnings, ["frame 4: screen hash differs from RL_EXPECT_HASHES, stopping"]);
        drop(m);
        // Too few lines: the run stops past their end; an old one-column file is refused.
        std::fs::write(dir.join("g.hashes"), lines[0].to_line()).unwrap();
        let (_, _, m) = run(&Config { expect: p("g.hashes"), heap: true, fps: 30.0, ..Default::default() }, &[]);
        let ls = m.core().lockstep.as_ref().unwrap();
        assert_eq!(ls.warnings, ["frame 2: past the end of RL_EXPECT_HASHES, stopping"]);
        drop(m);
        std::fs::write(dir.join("h.hashes"), "1f\n").unwrap();
        assert!(Lockstep::new(&Config { expect: p("h.hashes"), ..Default::default() }, vec![]).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn skipped_steps_count_before_the_next_step_and_end_with_the_frame() {
        let mut m = pump();
        m.core_mut().lockstep = Some(Box::new(Lockstep::new(&Config::default(), vec![]).unwrap()));
        let step = |m: &FlatMachine| m.core().lockstep.as_ref().unwrap().step;
        m.core_mut().skipped_steps = 3;
        before_step(&mut m);
        assert_eq!((step(&m), m.core().skipped_steps), (4, 0), "3 skipped, then this step");
        m.core_mut().skipped_steps = 2;
        note_command(m.core_mut(), "noop");
        assert_eq!(step(&m), 6, "a console command is keyed after the skipped steps");
        m.core_mut().skipped_steps = 5;
        end_frame(m.core_mut());
        assert_eq!((step(&m), m.core().skipped_steps), (0, 0), "a new frame counts from 0");
        // Without lockstep the count is just dropped.
        m.core_mut().lockstep = None;
        m.core_mut().skipped_steps = 2;
        before_step(&mut m);
        assert_eq!(m.core().skipped_steps, 0);
    }

    #[test]
    fn events_round_trip_through_text() {
        let ev = [
            Kind::Msg(0x1000, 0x201, 1, 0x0128_0190),
            Kind::Key(27, true),
            Kind::Cursor(-3, 599),
            Kind::Speed(2.0),
            Kind::BlockEdges(true),
            Kind::Cmd("res all 500".into()),
        ];
        for (i, k) in ev.into_iter().enumerate() {
            let e = Event { frame: 40 + i as u64, step: i as u32, kind: k };
            assert_eq!(Event::parse(&e.to_line()), Some(e));
        }
        assert_eq!(Event::parse("1.0 bogus 3"), None);
    }

    #[test]
    fn recordings_parse_header_files_and_events() {
        let r = Recording::parse(
            "rl-record 1\nfps 30\nseed 0x0000002a\nskip-movies 1\nnative none\n# note\n\
             file C:\\RISING\\RISING.INI 12 00000000000000ff\n3.1 key 13 1\nend 9\n",
        )
        .unwrap();
        assert_eq!((r.fps, r.seed, r.skip_movies, r.end), (30.0, Some(42), true, Some(9)));
        assert_eq!(r.files, vec![("C:\\RISING\\RISING.INI".into(), 12, 255)]);
        assert_eq!(r.events, vec![Event { frame: 3, step: 1, kind: Kind::Key(13, true) }]);
        assert!(Recording::parse("hello").is_err());
        assert!(Recording::parse("rl-record 1\n1.x key").is_err());
    }

    #[test]
    fn hash_depends_on_every_byte_and_dumps_round_trip() {
        let a = hash_bytes(FNV_OFFSET, b"0123456789abcdef!");
        assert_ne!(a, hash_bytes(FNV_OFFSET, b"0123456789abcdeF!"));
        assert_ne!(a, hash_bytes(FNV_OFFSET, b"0123456789abcdef?"));
        let mut d = b"RLSD1".to_vec();
        d.extend_from_slice(&0x400u32.to_le_bytes());
        d.extend_from_slice(&3u32.to_le_bytes());
        d.extend_from_slice(b"xyz");
        assert_eq!(parse_dump(&d).unwrap(), vec![(0x400, b"xyz".to_vec())]);
        assert!(parse_dump(&d[..d.len() - 1]).is_err());
    }

    #[test]
    fn frame_hash_lines_round_trip_and_say_what_differs() {
        let h = FrameHash { state: 0x1f, screen: 0xabcd_ef01_2345_6789 };
        assert_eq!(h.to_line(), "000000000000001f abcdef0123456789");
        assert_eq!(FrameHash::parse(&h.to_line()), Some(h));
        assert_eq!(FrameHash::parse("  1f   ABCDEF0123456789 "), Some(h));
        for bad in ["1f", "1f zz", "1f 2 3", ""] {
            assert_eq!(FrameHash::parse(bad), None, "{bad}");
        }
        let d = |state, screen| h.differs(&FrameHash { state, screen });
        assert_eq!(d(0x1f, h.screen), None);
        assert_eq!(d(0, h.screen), Some("state"));
        assert_eq!(d(0x1f, 0), Some("screen"));
        assert_eq!(d(0, 0), Some("state and screen"));
    }

    #[test]
    fn pixel_hash_sees_the_picture_and_not_where_it_lies() {
        use crate::core::{HEAP_BASE, wr_bytes};
        use crate::pixels::pixel_hash;
        use rl_host::ddraw::{Obj, Surface};
        let shown = |mem: u32, pixels: &[u8], palette: [u8; 1024], w: u32| {
            let mut c = com_core();
            wr_bytes(&mut c, mem, pixels);
            let s = Surface { w, h: 8 / w, mem, palette: Some(0x20), back: None, key: None };
            c.com.ddraw.objs.insert(0x10, Obj::Surface(s));
            c.com.ddraw.objs.insert(0x20, Obj::Palette(palette));
            c.com.ddraw.primary = Some(0x10);
            (pixel_hash(&c), screen_hash(&c))
        };
        assert_eq!(pixel_hash(&com_core()), NO_SCREEN);
        let (px, pal) = ([0, 1, 2, 3, 4, 5, 6, 7], [0; 1024]);
        let a = shown(HEAP_BASE + 0x100, &px, pal, 4);
        let moved = shown(HEAP_BASE + 0x900, &px, pal, 4);
        assert_eq!(a.0, moved.0);
        assert_ne!(a.1, moved.1, "the screen column is keyed by the address");
        let (mut other, mut colour, mut flags) = (px, pal, pal);
        (other[5], colour[6], flags[7]) = (9, 1, 1);
        assert_ne!(shown(HEAP_BASE + 0x100, &other, pal, 4).0, a.0, "a pixel");
        assert_ne!(shown(HEAP_BASE + 0x100, &px, colour, 4).0, a.0, "a colour");
        assert_eq!(shown(HEAP_BASE + 0x100, &px, flags, 4).0, a.0, "a flags byte");
        assert_ne!(shown(HEAP_BASE + 0x100, &px, pal, 2).0, a.0, "the shape");
    }

    #[test]
    fn screen_hash_sees_pixels_size_and_palette() {
        use crate::core::{HEAP_BASE, wr_bytes};
        use rl_host::ddraw::{Obj, Surface};
        let mut c = com_core();
        assert_eq!(screen_hash(&c), NO_SCREEN, "no primary surface yet");
        assert!(screen_ppm(&c).is_none());
        let (mem, sid, pid) = (HEAP_BASE + 0x100, 0x10, 0x20);
        let pixels: Vec<u8> = (0..8).collect();
        wr_bytes(&mut c, mem, &pixels);
        let set = |c: &mut Core, w: u32, h: u32, palette: Option<u32>| {
            let com = &mut c.com.ddraw;
            com.objs.insert(sid, Obj::Surface(Surface { w, h, mem, palette, back: None, key: None }));
            com.primary = Some(sid);
        };
        set(&mut c, 4, 2, None);
        let bare = screen_hash(&c);
        assert_ne!(bare, NO_SCREEN);
        // Every pixel, both ends of the byte.
        for i in 0..8 {
            for bit in [0, 7] {
                wr_bytes(&mut c, mem + i, &[pixels[i as usize] ^ 1 << bit]);
                assert_ne!(screen_hash(&c), bare, "pixel {i} bit {bit}");
                wr_bytes(&mut c, mem + i, &[pixels[i as usize]]);
            }
        }
        assert_eq!(screen_hash(&c), bare);
        // The same bytes as another shape are another picture.
        set(&mut c, 2, 4, None);
        assert_ne!(screen_hash(&c), bare);
        // Bytes past the surface do not count.
        set(&mut c, 4, 2, None);
        wr_bytes(&mut c, mem + 8, &[0xff]);
        assert_eq!(screen_hash(&c), bare);
        // A palette: attached (even all zero), then each of its colour bytes; not the flags byte.
        let mut e = [0u8; 1024];
        c.com.ddraw.objs.insert(pid, Obj::Palette(e));
        assert_eq!(screen_hash(&c), bare, "a palette nobody attached");
        set(&mut c, 4, 2, Some(pid));
        let zero = screen_hash(&c);
        assert_ne!(zero, bare);
        for i in [0, 2, 5 * 4 + 1, 1022] {
            e[i] = 1;
            c.com.ddraw.objs.insert(pid, Obj::Palette(e));
            assert_ne!(screen_hash(&c), zero, "palette byte {i}");
            e[i] = 0;
        }
        for i in [3, 1023] {
            e[i] = 0xff;
            c.com.ddraw.objs.insert(pid, Obj::Palette(e));
            assert_eq!(screen_hash(&c), zero, "flags byte {i}");
            e[i] = 0;
        }
        c.com.ddraw.objs.insert(pid, Obj::Palette(e));
        assert_eq!(screen_hash(&c), zero);
        // Fixed values: the hash must be the same on every host (scenarios/*.hashes).
        assert_eq!((bare, zero), (0x902a_d009_287c_8781, 0x5332_4bd6_1fdc_8179));
        // The PPM: header, then each pixel's colour through the palette.
        e[5 * 4..5 * 4 + 4].copy_from_slice(&[10, 20, 30, 99]);
        c.com.ddraw.objs.insert(pid, Obj::Palette(e));
        let ppm = screen_ppm(&c).unwrap();
        let body = ppm.strip_prefix(b"P6\n4 2\n255\n").unwrap();
        assert_eq!(body.len(), 24);
        assert_eq!(&body[15..18], &[10, 20, 30], "pixel 5");
        assert_eq!(&body[..3], &[0, 0, 0]);
    }

    #[test]
    fn range_hash_sees_every_byte_address_and_length() {
        let bytes: Vec<u8> = (0..100u32).map(|i| (i * 7 + 3) as u8).collect();
        // Every length up to 100, so every split into blocks, words and tail is covered.
        for n in 0..=100 {
            let b = &bytes[..n];
            let a = hash_range(1, 0x400, b);
            assert_ne!(a, hash_range(1, 0x404, b), "address, {n} bytes");
            assert_ne!(a, hash_range(2, 0x400, b), "previous hash, {n} bytes");
            if n > 0 {
                assert_ne!(a, hash_range(1, 0x400, &b[..n - 1]), "length, {n} bytes");
            }
            for i in 0..n {
                for bit in [0, 7] {
                    let mut c = b.to_vec();
                    c[i] ^= 1 << bit;
                    assert_ne!(a, hash_range(1, 0x400, &c), "byte {i} bit {bit} of {n}");
                }
            }
        }
        // Fixed values: the hash must be the same on every host (scenarios/*.hashes).
        assert_eq!(hash_range(0, 0, b""), 0x593e_1cf8_6e04_c9fb);
        assert_eq!(hash_range(FNV_OFFSET, 0x49_7000, &bytes), 0x6464_e054_ae7d_c03f);
    }
}
