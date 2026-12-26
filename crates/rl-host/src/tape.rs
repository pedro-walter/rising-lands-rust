//! The answers of the host that a game's state does not decide (P6-46): what the clock says, what is in the player's
//! files, whether a sound still plays. While a player's game is recorded they are noted, in the order the game asked;
//! while the recording is played back the game gets the same ones, whatever the host would say now.
//!
//! What the game reads from its own files is not noted, only that it did: the recording names those files by their
//! content. Of the player's files a playback opens none and writes none.

use crate::vfs::Vfs;
use crate::win32::INVALID;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

/// More questions about the time than this in one frame move the clock on by a millisecond each, so that a loop that
/// waits for it ends.
const CALLS_PER_FRAME: u32 = 64;

/// Where a file that was opened is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Among the game's files or in a mod.
    Game,
    /// In the player's directory, or it is being written.
    Player,
    Nowhere,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Opened(Source),
    /// A position in a file, or how many bytes were written if not all were.
    Number(u32),
    Flag(bool),
    /// A result and the bytes that came with it.
    Reply(u32, Vec<u8>),
}

/// A log of answers. `after` counts the questions between two of them whose answer was the expected one.
#[derive(Debug)]
pub struct Log<A> {
    entries: VecDeque<(u32, A)>,
    quiet: u32,
}

impl<A> Default for Log<A> {
    fn default() -> Log<A> {
        Log { entries: VecDeque::new(), quiet: 0 }
    }
}

impl<A> Log<A> {
    fn note(&mut self, a: A) {
        self.entries.push_back((std::mem::take(&mut self.quiet), a));
    }

    /// The entry for the question asked now, if there is one.
    fn next(&mut self) -> Option<A> {
        if self.entries.front().is_some_and(|e| e.0 == self.quiet) {
            self.quiet = 0;
            return self.entries.pop_front().map(|e| e.1);
        }
        None
    }

    /// Ends a frame of a recording: its entries.
    pub fn take(&mut self) -> Vec<(u32, A)> {
        self.quiet = 0;
        std::mem::take(&mut self.entries).into()
    }

    /// Begins a frame of a playback. False if the last one left entries: the game did not ask for them.
    pub fn give(&mut self, entries: Vec<(u32, A)>) -> bool {
        self.quiet = 0;
        std::mem::replace(&mut self.entries, entries.into()).is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The answers of a game that is recorded or played back.
#[derive(Default)]
pub struct Tape {
    pub files: Files,
    pub sounds: Sounds,
    pub clock: FrameClock,
}

impl Tape {
    pub fn new(playing: bool, now: u32) -> Tape {
        Tape {
            files: Files { playing, ..Default::default() },
            sounds: Sounds { playing, ..Default::default() },
            clock: FrameClock { now, calls: 0 },
        }
    }
}

/// The time, which stands still during a frame.
#[derive(Default)]
pub struct FrameClock {
    now: u32,
    calls: u32,
}

impl FrameClock {
    pub fn ask(&mut self) -> u32 {
        self.calls += 1;
        if self.calls > CALLS_PER_FRAME {
            self.now = self.now.wrapping_add(1);
        }
        self.now
    }

    /// The next frame begins at `real`, or where the clock is if that is later: by how much it moved.
    pub fn go_to(&mut self, real: u32) -> u32 {
        let step = real.wrapping_sub(self.now);
        let step = if step > u32::MAX / 2 { 0 } else { step };
        self.go_on(step);
        step
    }

    pub fn go_on(&mut self, step: u32) {
        self.calls = 0;
        self.now = self.now.wrapping_add(step);
    }

    pub fn now(&self) -> u32 {
        self.now
    }
}

/// Whether the sounds play.
#[derive(Default)]
pub struct Sounds {
    playing: bool,
    /// The status last told of each buffer, or the one that starting and stopping it gave it since.
    expected: HashMap<u32, u32>,
    pub log: Log<u32>,
}

impl Sounds {
    /// The game started or stopped the sound.
    pub(crate) fn set(&mut self, buffer: u32, status: u32) {
        self.expected.insert(buffer, status);
    }

    pub(crate) fn forget(&mut self, buffer: u32) {
        self.expected.remove(&buffer);
    }

    /// The status to tell, where the mixer says `real`.
    pub(crate) fn status(&mut self, buffer: u32, real: u32) -> u32 {
        let expected = self.expected.get(&buffer).copied().unwrap_or(0);
        let told = if self.playing { self.log.next().unwrap_or(expected) } else { real };
        if told == expected {
            // Also where a log said so: it does not, it only notes changes.
            self.log.quiet += 1;
        } else {
            if !self.playing {
                self.log.note(told);
            }
            self.expected.insert(buffer, told);
        }
        told
    }
}

/// The files, and the CD's answers.
#[derive(Default)]
pub struct Files {
    playing: bool,
    /// The open files of the game: their content needs no notes.
    game: HashSet<u32>,
    pub log: Log<Answer>,
    /// The game's files opened since the host last looked: as the game named them, and the file that was read.
    pub opened: Vec<(String, PathBuf)>,
    /// The first question of the game that does not fit the recording.
    pub astray: Option<String>,
}

impl Files {
    /// The game has these files of its own open already ([`Vfs::open_game_files`]).
    pub fn begin(&mut self, vfs: &Vfs) {
        for (h, name, _) in vfs.open_game_files() {
            self.game.insert(h);
            if let Some(p) = vfs.game_file(&name) {
                self.opened.push((name, p));
            }
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    fn stray(&mut self, what: String) {
        self.astray.get_or_insert(what);
    }

    /// Whether `handle` is a file of the game's, which is read as ever.
    pub(crate) fn is_games(&self, handle: u32) -> bool {
        self.game.contains(&handle)
    }

    pub(crate) fn open(&mut self, vfs: &mut Vfs, path: &str, write: bool, create: bool) -> Option<u32> {
        if self.playing {
            return match self.log.next() {
                Some(Answer::Opened(Source::Nowhere)) => None,
                Some(Answer::Opened(Source::Player)) => Some(vfs.take_handle()),
                Some(Answer::Opened(Source::Game)) if !write && !create => {
                    let h = vfs.game_file(path).and_then(|p| vfs.open_host(&p, Some(vfs.full_name(path))));
                    match h {
                        Some(h) => _ = self.game.insert(h),
                        None => self.stray(format!("cannot open {path}")),
                    }
                    h
                }
                other => {
                    self.stray(format!("opens {path}, the recording has {other:?}"));
                    None
                }
            };
        }
        let (h, source) = if write || create {
            (vfs.open(path, write, create), Source::Player)
        } else {
            let player = vfs.user_file(path).is_some();
            let host = vfs.resolve(path).map(|p| vfs.read_path(p));
            let name = vfs.full_name(path);
            let h = host.as_ref().and_then(|p| vfs.open_host(p, (!player).then(|| name.clone())));
            if let (Some(h), Some(p), false) = (h, host, player) {
                self.game.insert(h);
                self.opened.push((name, p));
            }
            (h, if player { Source::Player } else { Source::Game })
        };
        self.log.note(Answer::Opened(if h.is_some() { source } else { Source::Nowhere }));
        h
    }

    /// True if the file is one of a playback's stand-ins, which there is nothing behind.
    pub(crate) fn close(&mut self, handle: u32) -> bool {
        !self.game.remove(&handle) && self.playing
    }

    /// How many of `n` bytes went into a file: all of them, unless the recording says otherwise. `real` writes them.
    pub(crate) fn written(&mut self, n: u32, real: impl FnOnce() -> u32) -> u32 {
        if self.playing {
            return match self.log.next() {
                None => {
                    self.log.quiet += 1;
                    n
                }
                Some(Answer::Number(n)) => n,
                Some(other) => {
                    self.stray(format!("writes a file, the recording has {other:?}"));
                    n
                }
            };
        }
        let went = real();
        if went == n {
            self.log.quiet += 1
        } else {
            self.log.note(Answer::Number(went))
        }
        went
    }

    pub(crate) fn number(&mut self, real: impl FnOnce() -> u32) -> u32 {
        if self.playing {
            return match self.log.next() {
                Some(Answer::Number(n)) => n,
                other => {
                    self.stray(format!("moves in a file, the recording has {other:?}"));
                    INVALID
                }
            };
        }
        let n = real();
        self.log.note(Answer::Number(n));
        n
    }

    pub(crate) fn flag(&mut self, real: impl FnOnce() -> bool) -> bool {
        if self.playing {
            return match self.log.next() {
                Some(Answer::Flag(b)) => b,
                other => {
                    self.stray(format!("deletes a file or enters a folder, the recording has {other:?}"));
                    false
                }
            };
        }
        let b = real();
        self.log.note(Answer::Flag(b));
        b
    }

    pub(crate) fn reply(&mut self, real: impl FnOnce() -> (u32, Vec<u8>)) -> (u32, Vec<u8>) {
        if self.playing {
            return match self.log.next() {
                Some(Answer::Reply(n, b)) => (n, b),
                other => {
                    self.stray(format!("reads a file or a folder, the recording has {other:?}"));
                    (INVALID, Vec::new())
                }
            };
        }
        let r = real();
        self.log.note(Answer::Reply(r.0, r.1.clone()));
        r
    }
}

#[cfg(test)]
#[path = "tape_tests.rs"]
mod tests;
