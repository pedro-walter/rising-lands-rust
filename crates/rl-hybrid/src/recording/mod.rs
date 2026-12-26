//! Recordings of a player's games (P6-46): a mission, a skirmish or a loaded game is recorded while it is played, and
//! can be played back exactly. Not to be confused with the recordings of the tests ([`crate::lockstep`]), which begin
//! with the program and run on a clock of their own.
//!
//! A recording begins with the whole state ([`state`]) at the end of the frame in which the game began. Then come, frame
//! by frame ([`frame`]), the input that reached the game, by the step it came before, and what the host answered where
//! the state does not decide it ([`rl_host::tape`]): the clock, which is read once a frame, the player's files, and which
//! sounds still play. Every few seconds the hashes of state and screen are noted, and a playback that has others
//! stops. The file ([`file`]) is written by a thread of its own.
//!
//! The state holds data of the game (pictures, sounds, the map), so a recording is not for sharing.

pub mod bytes;
pub mod file;
pub mod frame;
pub mod state;

use crate::core::{Backend, Core, Driver};
use crate::lockstep::{self, FrameHash, Kind};
use bytes::Out;
use file::{Head, Job, Limits, Named, Recording, Start, Unreadable, content};
use frame::Frame;
use rl_game::rules::Rules;
use rl_host::tape::Tape;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

/// The folder of the recordings, in the user directory.
pub const FOLDER: &str = "recordings";
/// Frames in a piece of the file, and between two checks: five seconds.
const PIECE: u32 = 150;

/// Told to the player when a recording had to be given up. The game goes on.
pub const FAILED: &str = "A gravação da partida para rever parou: não foi possível escrever no disco";
/// Told when a playback has come to its end.
pub const OVER: &str = "Fim da gravação";

/// The one of a [`Core`]: a game is recorded, or a recording is played back.
pub enum Session {
    Recording(Recorder),
    Playing(Player),
}

/// The input as the game has seen it.
struct Seen {
    msgs: usize,
    keys: [bool; 256],
    cursor: (i32, i32),
    speed: f64,
    block_edges: bool,
}

impl Seen {
    fn new(c: &Core) -> Seen {
        Seen { msgs: c.msgs.len(), keys: c.keys, cursor: c.cursor, speed: c.speed, block_edges: c.block_edges }
    }

    /// What has changed since.
    fn changes(&self, c: &Core) -> Vec<Kind> {
        let mut v: Vec<Kind> =
            c.msgs.iter().skip(self.msgs).map(|m| Kind::Msg(m.hwnd, m.message, m.wparam, m.lparam)).collect();
        v.extend(
            (0..=255u8)
                .filter(|&k| c.keys[k as usize] != self.keys[k as usize])
                .map(|k| Kind::Key(k, c.keys[k as usize])),
        );
        if c.cursor != self.cursor {
            v.push(Kind::Cursor(c.cursor.0, c.cursor.1));
        }
        if c.speed != self.speed {
            v.push(Kind::Speed(c.speed));
        }
        if c.block_edges != self.block_edges {
            v.push(Kind::BlockEdges(c.block_edges));
        }
        v
    }
}

pub struct Recorder {
    step: u32,
    seen: Seen,
    /// The frame under way.
    now: Frame,
    /// The last whole frame: it does not count if the game turns out to have ended in it.
    last: Option<Frame>,
    frames: u32,
    piece: Out,
    in_piece: u32,
    /// Frames between two checks.
    check: u32,
    /// The settings files told so far.
    settings: usize,
    rules: Rules,
    /// Where the game waits for its next frame.
    esp: u32,
    jobs: Sender<Job>,
    failed: Arc<Mutex<Option<String>>>,
    thread: JoinHandle<()>,
}

/// The thread that writes a recording that has ended. Dropping it waits for the disk.
#[derive(Default)]
pub struct Writing(Option<JoinHandle<()>>);

impl Writing {
    pub fn wait(&mut self) {
        if let Some(t) = self.0.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        self.wait();
    }
}

/// The hashes of state and screen now.
fn hashes(core: &mut Core) -> FrameHash {
    let image = core.image.clone();
    core.with_memory(|c| FrameHash {
        state: lockstep::with_extra(c, lockstep::hash_of(c, &lockstep::game_ranges(c, &image, true))),
        screen: lockstep::screen_hash(c),
    })
}

/// The hash of this program's own file: a version may have many builds, and the state is that of one. Read once; ask
/// for it when the program starts.
pub fn program() -> u64 {
    static HASH: OnceLock<u64> = OnceLock::new();
    *HASH.get_or_init(|| content(std::env::current_exe().ok().as_deref()))
}

/// Where the recordings of the player whose directory this is are.
pub fn folder(userdir: &Path) -> PathBuf {
    userdir.join(FOLDER)
}

/// Begins to record the game that has just begun; the game waits for its next frame. `before` is the thread of the
/// recording before, whose end the new one's waits for. `check`: frames between two checks, if not the usual.
pub fn record(
    m: &mut dyn Driver,
    mut head: Head,
    limits: Limits,
    check: Option<u32>,
    before: Writing,
) -> Result<(), String> {
    let esp = m.cpu().regs.esp;
    head.esp = esp;
    let core = m.core_mut();
    core.skipped_steps = 0;
    if core.session.is_some() || core.lockstep.is_some() {
        return Err("a recording is under way".into());
    }
    let exe = std::fs::read(&core.exe).map_err(|e| format!("{}: {e}", core.exe.display()))?;
    let now = core.start.elapsed().as_millis() as u32;
    head.build = crate::netsync::build_id();
    head.program = program();
    head.rules = core.rules.name().into();
    head.exe = lockstep::hash_bytes(0, &exe);
    let h = hashes(core);
    (head.state, head.screen) = (h.state, h.screen);
    let state = state::freeze(m, now);
    let core = m.core_mut();
    let dir = folder(&core.vfs.overlay);
    let (jobs, inbox) = channel();
    for (name, path) in core.vfs.mods.files() {
        let _ = jobs.send(Job::Used(Named::Mod, name, Some(path.into())));
    }
    let failed = Arc::new(Mutex::new(None));
    let told = failed.clone();
    let thread = std::thread::spawn(move || {
        drop(before);
        file::write(&dir, limits, Start { head, state, exe }, inbox, &told);
    });
    let mut tape = Tape::new(false, now);
    tape.files.begin(&core.vfs);
    core.tape = Some(Box::new(tape));
    core.session = Some(Box::new(Session::Recording(Recorder {
        step: 0,
        seen: Seen::new(core),
        now: Frame::default(),
        last: None,
        frames: 0,
        piece: Out::default(),
        in_piece: 0,
        check: check.unwrap_or(PIECE).max(1),
        settings: 0,
        rules: core.rules,
        esp,
        jobs,
        failed,
        thread,
    })));
    Ok(())
}

impl Recorder {
    /// Counts the last frame, and sends what there is if it is enough.
    fn count(&mut self, end: bool) {
        if let Some(f) = self.last.take() {
            f.write(&mut self.piece);
            self.in_piece += 1;
        }
        if self.in_piece > 0 && (end || self.in_piece >= PIECE || self.piece.0.len() > 1 << 20) {
            let n = std::mem::take(&mut self.in_piece);
            let _ = self.jobs.send(Job::Frames(n, std::mem::take(&mut self.piece.0)));
        }
    }

    fn end_frame(&mut self, core: &mut Core) {
        self.count(false);
        self.frames += 1;
        let check = self.frames.is_multiple_of(self.check).then(|| hashes(core));
        // Read again, and written with a correction: what the game reads is what counts.
        let settings: Vec<String> = core.ini.names.iter().cloned().collect();
        if settings.len() != self.settings {
            self.settings = settings.len();
            for name in settings {
                let path = core.vfs.resolve(&name).map(|p| core.vfs.read_path(p));
                let _ = self.jobs.send(Job::Used(Named::Settings, name, path));
            }
        }
        let now = core.start.elapsed().as_millis() as u32;
        let tape = core.tape.as_mut().expect("a recording has a tape");
        for (name, path) in tape.files.opened.drain(..) {
            let _ = self.jobs.send(Job::Used(Named::Opened, name, Some(path)));
        }
        let mut f = std::mem::take(&mut self.now);
        f.clock = tape.clock.go_to(now);
        f.files = tape.files.log.take();
        f.sounds = tape.sounds.log.take();
        f.check = check;
        self.last = Some(f);
        self.step = 0;
    }
}

/// Whether the game is recorded.
pub fn recording(core: &Core) -> bool {
    matches!(core.session.as_deref(), Some(Session::Recording(_)))
}

/// Ends a recording that is no longer written, because it is as large as it may be or because of an error: that one.
pub fn failure(core: &mut Core) -> Option<String> {
    let Some(Session::Recording(r)) = core.session.as_deref() else { return None };
    if !r.thread.is_finished() {
        return None;
    }
    let error = r.failed.lock().unwrap().take();
    stop(core, false);
    error
}

/// Whether the game that is recorded waits where it began to be, by the same rules. If not, its last frame is none that
/// can be played back.
pub fn holds(m: &mut dyn Driver) -> bool {
    let esp = m.cpu().regs.esp;
    let core = m.core();
    match core.session.as_deref() {
        Some(Session::Recording(r)) => r.esp == esp && r.rules == core.rules,
        _ => false,
    }
}

/// Ends the recording, with or without the last frame. The thread goes on until all is on the disk.
pub fn stop(core: &mut Core, with_last: bool) -> Writing {
    if !recording(core) {
        return Writing::default();
    }
    let Some(Session::Recording(mut r)) = core.session.take().map(|s| *s) else { unreachable!() };
    core.tape = None;
    if !with_last {
        r.last = None;
    }
    r.count(true);
    let _ = r.jobs.send(Job::End);
    Writing(Some(r.thread))
}

/// How a playback goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Going {
    On,
    /// It has come to the recording's end.
    Over,
    /// It does not do what the recorded game did, seen after this many frames, and why.
    Astray(u32, String),
}

pub struct Player {
    recording: Recording,
    frames: VecDeque<Frame>,
    now: Frame,
    /// The input still to come in this frame.
    events: VecDeque<(u32, Kind)>,
    step: u32,
    /// Frames played.
    pub frame: u32,
    /// The frames up to the last check that was right.
    pub sure: u32,
    /// How much input there was so far, by kind: messages, keys, moves of the pointer, speeds, other; and how often the
    /// host answered from the recording about files and about sounds.
    pub counts: [u32; 7],
    /// How many checks there were so far, all right.
    pub checks: u32,
    going: Going,
}

impl Player {
    /// The frames of the whole recording.
    pub fn length(&self) -> u32 {
        self.recording.frames
    }
}

/// Why a recording is not played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl From<Unreadable> for Refused {
    fn from(e: Unreadable) -> Refused {
        Refused(match e {
            Unreadable::Io(e) => format!("Não foi possível abrir a gravação: {e}"),
            Unreadable::Unknown => "Este arquivo não é uma gravação que esta versão do jogo conhece".into(),
            Unreadable::Damaged => "Esta gravação está danificada".into(),
        })
    }
}

/// The hash of the game's program, as [`Head::exe`] has it.
pub fn exe_hash(core: &Core) -> u64 {
    lockstep::hash_bytes(0, &std::fs::read(&core.exe).unwrap_or_default())
}

/// What of [`fits`] the head alone tells: the build, the rules and the game's program, whose hash is `exe`.
pub fn head_fits(head: &Head, exe: u64, fixed: Option<Rules>) -> Result<Rules, Refused> {
    let no = |s: String| Err(Refused(s));
    let build = crate::netsync::build_id();
    if head.build != build {
        return no(format!("Esta gravação é de outra versão do jogo ({}); esta é a {build}", head.build));
    }
    if head.program != program() {
        return no(format!("Esta gravação é de outra compilação do jogo ({build})"));
    }
    let Some(rules) = Rules::parse(&head.rules) else {
        return no(format!("Esta gravação usa regras que esta versão do jogo não conhece ({})", head.rules));
    };
    if let Some(f) = fixed.filter(|f| *f != rules) {
        return no(format!("Esta gravação usa as regras `{}`, e o jogo foi aberto com `{}`", rules.name(), f.name()));
    }
    if head.exe != exe {
        return no("Esta gravação foi feita com outro RISING.EXE".into());
    }
    Ok(rules)
}

/// Whether this game can play the recording: its build, its files and mods. `fixed`: the rules of this run, if they may
/// not change.
pub fn fits(core: &Core, r: &Recording, fixed: Option<Rules>) -> Result<Rules, Refused> {
    let no = |s: String| Err(Refused(s));
    let rules = head_fits(&r.head, exe_hash(core), fixed)?;
    let mods: Vec<(String, u64)> = core.vfs.mods.files().map(|(n, p)| (n, content(Some(p)))).collect();
    let theirs: Vec<(String, u64)> =
        r.used.iter().filter(|u| u.named == Named::Mod).map(|u| (u.name.clone(), u.hash)).collect();
    if mods != theirs {
        return no(match (theirs.is_empty(), mods.is_empty()) {
            (true, _) => "Esta gravação foi feita sem mods; desligue os mods para assistir".into(),
            (_, true) => "Esta gravação foi feita com mods que não estão ligados".into(),
            _ => "Esta gravação foi feita com outros mods".into(),
        });
    }
    for u in &r.used {
        let path = match u.named {
            Named::Opened => core.vfs.game_file(&u.name),
            Named::Settings => core.vfs.resolve(&u.name).map(|p| core.vfs.read_path(p)),
            Named::Mod => continue,
        };
        if content(path.as_deref()) != u.hash {
            return no(format!("O arquivo {} não é o mesmo de quando a partida foi gravada", u.name));
        }
    }
    Ok(rules)
}

/// Has the machine go on from where the recording begins. It must have run to where the game waits for its first frame.
pub fn play(m: &mut dyn Driver, mut r: Recording, rules: Rules) -> Result<(), Refused> {
    let damaged = || Refused::from(Unreadable::Damaged);
    let exe = std::fs::read(&m.core().exe).map_err(|e| Refused::from(Unreadable::Io(e)))?;
    m.core_mut().set_rules(rules).map_err(Refused)?;
    let fresh = state::Fresh::new(&exe).map_err(Refused)?;
    let (host, ram) = r.state(fresh).ok_or_else(damaged)?;
    let now = state::thaw(m, &host, ram).ok_or_else(damaged)?;
    let core = m.core_mut();
    // Of the player's things a playback has none.
    (core.vfs.slots, core.vfs.stand_in, core.campaign_rules) = (None, None, None);
    let mut tape = Tape::new(true, now);
    tape.files.begin(&core.vfs);
    core.tape = Some(Box::new(tape));
    let right = hashes(core) == r.head.hashes();
    let mut p = Player {
        recording: r,
        frames: VecDeque::new(),
        now: Frame::default(),
        events: VecDeque::new(),
        step: 0,
        frame: 0,
        sure: 0,
        checks: 0,
        counts: [0; 7],
        going: if right { Going::On } else { Going::Astray(0, "the state it begins with".into()) },
    };
    p.next(core);
    core.session = Some(Box::new(Session::Playing(p)));
    Ok(())
}

impl Player {
    /// Goes on to the next frame, if there is one.
    fn next(&mut self, core: &mut Core) {
        if self.frames.is_empty() && self.frame < self.recording.frames {
            match self.recording.next_piece() {
                Some(f) => self.frames = f.into(),
                None => return self.astray("a piece that cannot be read".into()),
            }
        }
        let Some(mut f) = self.frames.pop_front() else {
            if self.going == Going::On {
                self.going = Going::Over;
            }
            return;
        };
        let tape = core.tape.as_mut().expect("a playback has a tape");
        for (_, k) in &f.events {
            let i = match k {
                Kind::Msg(..) => 0,
                Kind::Key(..) => 1,
                Kind::Cursor(..) => 2,
                Kind::Speed(_) => 3,
                Kind::BlockEdges(_) | Kind::Cmd(_) => 4,
            };
            self.counts[i] += 1;
        }
        self.counts[5] += f.files.len() as u32;
        self.counts[6] += f.sounds.len() as u32;
        let asked = tape.files.log.give(std::mem::take(&mut f.files));
        let heard = tape.sounds.log.give(std::mem::take(&mut f.sounds));
        if !asked || !heard {
            self.astray(format!("{} not asked for", if asked { "a sound's status" } else { "a file" }));
        }
        self.events = std::mem::take(&mut f.events).into();
        self.step = 0;
        self.now = f;
    }

    fn astray(&mut self, why: String) {
        if self.going == Going::On {
            self.going = Going::Astray(self.frame, why);
        }
    }

    fn end_frame(&mut self, core: &mut Core) {
        if self.going != Going::On {
            return;
        }
        self.frame += 1;
        if !self.events.is_empty() {
            self.astray("the frame ended before its input".into());
        }
        let tape = core.tape.as_mut().expect("a playback has a tape");
        tape.clock.go_on(self.now.clock);
        if let Some(why) = tape.files.astray.take() {
            self.astray(why);
        }
        if let Some(want) = self.now.check {
            match want.differs(&hashes(core)) {
                Some(what) => self.astray(format!("the {what}")),
                None => (self.sure, self.checks) = (self.frame, self.checks + 1),
            }
        }
        self.next(core);
    }
}

/// Before each step of the machine: notes the input that has come since the last one, or brings that of the recording.
pub fn before_step(m: &mut dyn Backend) {
    let Some(mut s) = m.core_mut().session.take() else { return };
    let skipped = std::mem::take(&mut m.core_mut().skipped_steps);
    match &mut *s {
        Session::Recording(r) => {
            r.step += skipped;
            let step = r.step;
            r.now.events.extend(r.seen.changes(m.core()).into_iter().map(|k| (step, k)));
            r.step += 1;
        }
        Session::Playing(p) => {
            p.step += skipped;
            while let Some((_, k)) = p.events.pop_front_if(|e| e.0 <= p.step) {
                lockstep::apply(m, &k);
            }
            p.step += 1;
        }
    }
    m.core_mut().session = Some(s);
}

/// After each step: what the game has seen by now, and what it changed itself, is no input.
pub fn after_step(core: &mut Core) {
    if recording(core) {
        let seen = Seen::new(core);
        if let Some(Session::Recording(r)) = core.session.as_deref_mut() {
            r.seen = seen;
        }
    }
}

/// A command of the debug console is about to run: after the input that came before it. What it does itself is no input
/// ([`after_step`] then).
pub fn note_command(core: &mut Core, line: &str) {
    let skipped = core.skipped_steps;
    let Some(mut s) = core.session.take() else { return };
    if let Session::Recording(r) = &mut *s {
        r.step += skipped;
        let events = r.seen.changes(core).into_iter().chain([Kind::Cmd(line.into())]);
        r.now.events.extend(events.map(|k| (r.step, k)));
        core.skipped_steps = 0;
    }
    core.session = Some(s);
}

/// The game waits for its next frame.
pub fn end_frame(core: &mut Core) {
    let Some(mut s) = core.session.take() else { return };
    match &mut *s {
        Session::Recording(r) => r.end_frame(core),
        Session::Playing(p) => p.end_frame(core),
    }
    core.session = Some(s);
}

/// The playback under way, and how it goes.
pub fn playing(core: &Core) -> Option<(&Player, &Going)> {
    match core.session.as_deref() {
        Some(Session::Playing(p)) => Some((p, &p.going)),
        _ => None,
    }
}

/// What the player is told of a playback that went astray after `frame` frames.
pub fn astray_text(frame: u32) -> String {
    let s = frame / 30;
    format!("A reprodução parou aos {}min {:02}s: a partida não seguiu mais como foi gravada", s / 60, s % 60)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
