//! The recordings of the player's games in a run of the game (P6-46): when one begins and ends, and how a run that
//! plays one back goes. The recordings themselves are `rl_hybrid::recording`'s.
//!
//! What the player watches from the menu runs on a machine of its own ([`machine`]), made for it. The one that waits in
//! the menu is put aside whole ([`Away`]) and takes not one step meanwhile, so that nothing of a playback can reach it;
//! only its clock is moved on when it comes back.

use crate::campaign::{in_menus, mission_or_its_end};
use rl_game::layout::misc::SELECTION_BYTE;
use rl_game::layout::{CAMPAIGN_MISSION, SCREEN_ID};
use rl_game::port;
use rl_game::rules::Rules;
use rl_game::skirmish;
use rl_hybrid::audio::{Hold, Sounds};
use rl_hybrid::core::{Core, Driver};
use rl_hybrid::flat::FlatMachine;
use rl_hybrid::netsync;
use rl_hybrid::recording::file::{Began, Head, Limits, Recording};
use rl_hybrid::recording::{self, Going, Refused, Writing};
use std::path::Path;
use std::time::{Instant, SystemTime};

/// The screen of the game itself.
const GAME: u8 = 0x12;
/// The frames a run has to come to where the game waits for its first one.
const LONGEST_START: u32 = 900;

const NOT_REACHED: &str = "O jogo não chegou ao ponto em que a gravação começa";

/// Records the games of a run.
#[derive(Default)]
pub struct Keeper {
    /// How the game under way began, until it is recorded.
    began: Option<Began>,
    /// The last recording may still be going to the disk.
    writing: Writing,
    limits: Limits,
    /// Frames between two checks (`RL_RECORDING_CHECK`).
    check: Option<u32>,
    /// The next games are recorded: `--record` and `RL_RECORD_GAMES` say so, or the player does in the options.
    pub on: bool,
}

impl Keeper {
    pub fn new(check: Option<u32>) -> Keeper {
        // Before anybody can put another in its place.
        recording::program();
        Keeper { check, on: true, ..Keeper::default() }
    }

    /// Waits until the recordings that have ended are on the disk.
    pub fn wait(&mut self) {
        self.writing.wait();
    }

    /// After a frame of the game; `began` if a game began in it.
    pub fn frame(&mut self, m: &mut dyn Driver, began: Option<port::Began>) {
        if let Some(e) = recording::failure(m.core_mut()) {
            eprintln!("recording: {e}");
            m.core_mut().ui.toast(recording::FAILED);
        }
        let holds = recording::holds(m);
        let core = m.core_mut();
        if recording::recording(core) && (began.is_some() || !holds || !played(core)) {
            // The frame that ended the game did what a playback cannot: it loaded another, or played a movie.
            self.writing = recording::stop(core, false);
        }
        if let Some(how) = began {
            self.began = Some(match how {
                port::Began::Mission => Began::Mission,
                port::Began::Skirmish => Began::Skirmish,
                port::Began::Loaded => Began::Loaded,
            });
        }
        if in_menus(core) || !self.on {
            self.began = None;
        }
        if self.began.is_none() || !can_begin(core) {
            return;
        }
        let head = Head {
            began: self.began.take().unwrap_or_default(),
            mission: CAMPAIGN_MISSION.get(core),
            map: core.with_memory(|c| skirmish::map_in(c)).unwrap_or_default().into(),
            date: SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            ..Head::default()
        };
        let t = Instant::now();
        match recording::record(m, head, self.limits, self.check, std::mem::take(&mut self.writing)) {
            Ok(()) => eprintln!("recording: begun, the game waited {:.1} ms", t.elapsed().as_secs_f64() * 1e3),
            Err(e) => eprintln!("recording: not begun: {e}"),
        }
    }

    /// The run ends: the recording under way too, and all is on the disk after this.
    pub fn finish(&mut self, core: &mut Core) {
        if recording::recording(core) {
            self.writing = recording::stop(core, true);
        }
        self.writing.wait();
    }
}

/// Whether the game that began is still played, or its end is shown.
fn played(core: &mut Core) -> bool {
    core.objects.movies.playing.is_none() && mission_or_its_end(core)
}

fn can_begin(core: &mut Core) -> bool {
    core.lockstep.is_none()
        && !recording::recording(core)
        && core.objects.movies.playing.is_none()
        // Asked at every frame until it can, so without `with_memory`: none of this has moved into a struct.
        && SCREEN_ID.get(core) == GAME
        && SELECTION_BYTE.get(core) == 0
        && !netsync::network_game(core)
}

/// How fast a recording can be played.
pub const SPEEDS: [u32; 4] = [1, 2, 4, 8];
/// Above this it is played without sound.
const LOUD: u32 = 2;
/// The ticks for which the last picture stays before the menu comes back.
const LAST_PICTURE: u32 = 90;
/// The frames at the start of a playback in which the strip tells the keys.
const KEYS_SHOWN: u32 = 150;

/// What the player does to a playback: the keys that are not the game's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Pause,
    Faster,
    Slower,
    Leave,
}

/// What the strip shows while a recording plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Strip {
    pub paused: bool,
    /// One of [`SPEEDS`].
    pub speed: u32,
    /// Frames played, and all of them.
    pub at: u32,
    pub length: u32,
    /// Whether it tells the keys too.
    pub keys: bool,
}

/// The recording that this run plays back.
#[derive(Default)]
pub struct Playback {
    paused: bool,
    /// An index of [`SPEEDS`].
    speed: usize,
    /// The ticks since it was over.
    since: u32,
    /// Until the game is where it can take the recording over.
    waiting: Option<(Recording, Rules)>,
    frames: u32,
    /// It is over, well or not: the picture stays.
    pub over: Option<Result<(), String>>,
}

impl Playback {
    /// Reads the recording `path`, or says why it cannot be played here.
    pub fn open(core: &Core, path: &Path, fixed: Option<Rules>) -> Result<Playback, Refused> {
        let r = Recording::read(path)?;
        let rules = recording::fits(core, &r, fixed)?;
        eprintln!(
            "recording: {} frames, rules {}, mission {}{}",
            r.frames,
            rules.name(),
            r.head.mission,
            if r.broken_off { ", it breaks off" } else { "" }
        );
        Ok(Playback { waiting: Some((r, rules)), ..Playback::default() })
    }

    /// Whether the game still goes to where it takes the recording over.
    pub fn starting(&self) -> bool {
        self.waiting.is_some()
    }

    /// The player pressed a key of the playback's; `Leave` is for the driver.
    pub fn control(&mut self, c: Control) {
        match c {
            Control::Pause => self.paused = !self.paused,
            Control::Faster => self.speed = (self.speed + 1).min(SPEEDS.len() - 1),
            Control::Slower => self.speed = self.speed.saturating_sub(1),
            Control::Leave => {}
        }
    }

    /// How many frames of the game go into this tick.
    pub fn frames_now(&self) -> u32 {
        match () {
            () if self.starting() => 1,
            () if self.paused => 0,
            () => SPEEDS[self.speed],
        }
    }

    /// What the player is to hear of the game's sounds.
    pub fn hold(&self) -> Hold {
        match () {
            () if self.paused => Hold::Still,
            () if SPEEDS[self.speed] > LOUD => Hold::Silent,
            () => Hold::None,
        }
    }

    /// What the strip shows; nothing before the first frame and after the last.
    pub fn strip(&self, core: &Core) -> Option<Strip> {
        let (p, _) = recording::playing(core).filter(|_| self.over.is_none())?;
        let keys = self.paused || p.frame < KEYS_SHOWN;
        Some(Strip { paused: self.paused, speed: SPEEDS[self.speed], at: p.frame, length: p.length(), keys })
    }

    /// A tick of the last picture: whether it was the last one.
    pub fn last_picture(&mut self) -> bool {
        self.since += 1;
        self.since >= LAST_PICTURE
    }

    /// The game has ended on its own, which none that is recorded does.
    pub fn broke(&mut self, core: &mut Core) {
        let at = recording::playing(core).map_or(0, |(p, _)| p.frame);
        self.end(core, Err(recording::astray_text(at)));
    }

    /// The game waits for its next frame. What went wrong is for the player.
    pub fn frame(&mut self, m: &mut dyn Driver) {
        if self.over.is_some() {
            return;
        }
        self.frames += 1;
        let there = m.cpu().regs.esp;
        if let Some((r, rules)) = self.waiting.take_if(|w| w.0.head.esp == there) {
            if let Err(Refused(why)) = recording::play(m, r, rules) {
                return self.end(m.core_mut(), Err(why));
            }
        } else if self.waiting.is_some() {
            if self.frames > LONGEST_START {
                self.end(m.core_mut(), Err(NOT_REACHED.into()));
            }
            return;
        }
        let Some((p, going)) = recording::playing(m.core()) else { return };
        let result = match going {
            Going::On => return,
            Going::Over => {
                eprintln!("recording: {} frames played back, all as recorded ({} checks)", p.frame, p.checks);
                let [msgs, keys, moves, speeds, other, files, sounds] = p.counts;
                eprintln!(
                    "recording: {msgs} messages, {keys} keys, {moves} moves of the pointer, {speeds} changes of speed, {other} \
                     other input; {files} answers about files, {sounds} about sounds"
                );
                Ok(())
            }
            Going::Astray(at, what) => {
                eprintln!("recording: astray at frame {at}, right up to frame {}: {what}", p.sure);
                Err(recording::astray_text(*at))
            }
        };
        self.end(m.core_mut(), result);
    }

    fn end(&mut self, core: &mut Core, result: Result<(), String>) {
        // They would go on.
        drop(core.mixer.lock().unwrap().take_sounds());
        let text = result.as_ref().err().map_or(recording::OVER, String::as_str);
        eprintln!("{text}");
        core.ui.toast(text);
        self.over = Some(result);
    }
}

/// What the machine that waits in the menu needs to go on as if no time had passed, and what the driver knew of it.
pub struct Away {
    sounds: Sounds,
    since: Instant,
    /// The keys and buttons as the machine has seen them.
    pub keys: [bool; 256],
    pub buttons: [bool; 3],
}

impl Away {
    /// The machine is put aside: its sounds stop, and the mixer is another's.
    pub fn new(core: &Core, keys: [bool; 256], buttons: [bool; 3]) -> Away {
        let sounds = core.mixer.lock().unwrap().take_sounds();
        Away { sounds, since: Instant::now(), keys, buttons }
    }

    /// It goes on. The machine that played the recording must be gone.
    pub fn back(self, core: &mut Core) {
        let away = self.since.elapsed();
        core.start += away;
        core.next_frame += away;
        let mut mixer = core.mixer.lock().unwrap();
        mixer.put_sounds(self.sounds);
        mixer.hold = Hold::None;
    }
}

/// Makes the machine for a playback, from the core of the one in the menu.
pub type Make = fn(&Core) -> Result<Box<dyn Driver>, String>;

/// A machine of the same game, before its first step.
pub fn machine(menu: &Core) -> Result<Box<dyn Driver>, String> {
    let v = &menu.vfs;
    let m = FlatMachine::new(&menu.exe, &v.install, &v.disc, &v.overlay).map_err(|e| e.to_string())?;
    Ok(Box::new(m))
}

/// Has the new machine `m` run to the first frame of the recording `path`. `mixer` is the player's.
pub fn begin(
    m: &mut dyn Driver,
    path: &Path,
    fixed: Option<Rules>,
    mixer: rl_hybrid::audio::Shared,
) -> Result<Playback, Refused> {
    let core = m.core_mut();
    core.frame_interval = std::time::Duration::ZERO;
    // As in the player's run that was recorded, also before its files are compared; the recording says the rest.
    (core.player_features, core.vfs.own_texts, core.objects.movies.skip) = (true, true, true);
    core.mixer = mixer;
    let mut p = Playback::open(core, path, fixed)?;
    let mut activated = false;
    let mut steps = 0;
    while p.starting() && p.over.is_none() {
        if !activated && !m.core().win.windows.is_empty() {
            activated = true;
            rl_hybrid::input::activate(m.core_mut());
        }
        m.core_mut().yielded_idle = false;
        steps += 1;
        match m.step() {
            Ok(None) if m.core().yielded_idle => p.frame(m),
            Ok(None) if steps < LONGEST_START * 256 => {}
            Ok(_) => return Err(Refused(NOT_REACHED.into())),
            Err(e) => {
                eprintln!("error: {e}");
                return Err(Refused(NOT_REACHED.into()));
            }
        }
    }
    match p.over.take() {
        Some(Err(why)) => Err(Refused(why)),
        over => {
            p.over = over;
            Ok(p)
        }
    }
}

#[cfg(test)]
#[path = "recordings_tests.rs"]
mod tests;
