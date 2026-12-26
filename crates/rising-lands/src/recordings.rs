//! The recordings of the player's games in a run of the game (P6-46): when one begins and ends, and how a run that
//! plays one back goes. The recordings themselves are `rl_hybrid::recording`'s.

use crate::campaign::{in_menus, mission_or_its_end};
use rl_game::layout::misc::SELECTION_BYTE;
use rl_game::layout::{CAMPAIGN_MISSION, SCREEN_ID};
use rl_game::port;
use rl_game::rules::Rules;
use rl_hybrid::core::{Core, Driver};
use rl_hybrid::netsync;
use rl_hybrid::recording::file::{Began, Head, Limits, Recording};
use rl_hybrid::recording::{self, Going, Refused, Writing};
use std::path::Path;
use std::time::{Instant, SystemTime};

/// The screen of the game itself.
const GAME: u8 = 0x12;
/// The frames a run has to come to where the game waits for its first one.
const LONGEST_START: u32 = 900;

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
}

impl Keeper {
    pub fn new(check: Option<u32>) -> Keeper {
        // Before anybody can put another in its place.
        recording::program();
        Keeper { check, ..Keeper::default() }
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
        if in_menus(core) {
            self.began = None;
        }
        if self.began.is_none() || !can_begin(core) {
            return;
        }
        let head = Head {
            began: self.began.take().unwrap_or_default(),
            mission: core.with_memory(|c| CAMPAIGN_MISSION.get(c)),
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
        && core.with_memory(|c| SCREEN_ID.get(c) == GAME && SELECTION_BYTE.get(c) == 0 && !netsync::network_game(c))
}

/// The recording that this run plays back.
pub struct Playback {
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
        Ok(Playback { waiting: Some((r, rules)), frames: 0, over: None })
    }

    /// Whether the game still goes to where it takes the recording over.
    pub fn starting(&self) -> bool {
        self.waiting.is_some()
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
                self.end(m.core_mut(), Err("O jogo não chegou ao ponto em que a gravação começa".into()));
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
        // The sounds would go on.
        *core.mixer.lock().unwrap() = Default::default();
        let text = result.as_ref().err().map_or(recording::OVER, String::as_str);
        eprintln!("{text}");
        core.ui.toast(text);
        self.over = Some(result);
    }
}

#[cfg(test)]
#[path = "recordings_tests.rs"]
mod tests;
