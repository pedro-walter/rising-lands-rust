//! The file of a recording: a line that names the format, then pieces, each with its kind, its length and a checksum of
//! its own, compressed. The first is the head ([`Head`]), then come the state (memory, then the host's part) and the
//! frames, some seconds in a piece, with the names and hashes of the files the game read; the last piece says that the
//! recording ended. A file that breaks off is good up to its last whole piece.

use super::bytes::{In, Out};
use super::frame::Frame;
use super::state::{Fresh, Frozen};
use crate::lockstep::{FrameHash, hash_bytes};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

const MAGIC: &[u8] = b"rl-game-recording 1\n";
/// Kind, frames in it, length before and after compression, checksum.
const PIECE_HEAD: usize = 21;
const LEVEL: u8 = 4;
/// More than any piece holds: a damaged length must not ask for all the memory there is.
const MAX_PIECE: usize = 256 << 20;

const HEAD: u8 = 1;
const MEMORY: u8 = 2;
const HOST: u8 = 3;
const FRAMES: u8 = 4;
const FILES: u8 = 5;
const END: u8 = 6;

/// The ending of a recording's name, and of one that is being written.
pub const ENDING: &str = "rlgame";
const UNFINISHED: &str = "part";
/// How the names begin of those that are made, and deleted when there are more, by themselves.
const AUTOMATIC: &str = "partida-";
/// How they begin when the player keeps one for good.
const KEPT: &str = "guardada-";

/// How many recordings there may be, how large and how short.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub files: usize,
    /// A recording that has reached this ends there, and the game goes on without.
    pub bytes: u64,
    /// One with fewer frames is not kept.
    pub frames: u32,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { files: 5, bytes: 100 << 20, frames: 300 }
    }
}

/// How the game that is recorded began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Began {
    #[default]
    Mission,
    Skirmish,
    Loaded,
}

/// What a recording is of, and what it needs to be played back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
    /// [`crate::netsync::build_id`].
    pub build: String,
    /// [`super::program`].
    pub program: u64,
    pub rules: String,
    pub exe: u64,
    pub began: Began,
    /// The game's own number of it (a skirmish has [`rl_game::skirmish::MISSION`]).
    pub mission: u8,
    /// The map of a skirmish, by its name; empty in a mission.
    pub map: String,
    /// When, in seconds since 1970.
    pub date: u64,
    /// The hashes of the state it begins with.
    pub state: u64,
    pub screen: u64,
    /// The stack pointer of the game where it waits for its next frame.
    pub esp: u32,
}

impl Head {
    fn write(&self) -> Vec<u8> {
        let mut o = Out::default();
        o.bytes(self.build.as_bytes());
        o.hash(self.program);
        o.bytes(self.rules.as_bytes());
        o.hash(self.exe);
        o.num(self.began as u8);
        o.num(self.mission);
        o.num(self.date);
        o.hash(self.state);
        o.hash(self.screen);
        o.num(self.esp);
        o.bytes(self.map.as_bytes());
        o.0
    }

    fn read(b: &[u8]) -> Option<Head> {
        let mut i = In(b);
        Some(Head {
            build: i.string()?,
            program: i.hash()?,
            rules: i.string()?,
            exe: i.hash()?,
            began: *[Began::Mission, Began::Skirmish, Began::Loaded].get(i.num::<usize>()?)?,
            mission: i.num()?,
            date: i.num()?,
            state: i.hash()?,
            screen: i.hash()?,
            esp: i.num()?,
            // The first recordings end here.
            map: i.string().unwrap_or_default(),
        })
    }

    pub fn hashes(&self) -> FrameHash {
        FrameHash { state: self.state, screen: self.screen }
    }
}

/// How the game found a file that it read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    /// It opened it: one of the game's or a mod's.
    Opened,
    /// A table of settings (`RISING.INI`), which may also be in the player's directory.
    Settings,
    /// A mod replaces it.
    Mod,
}

/// A file the game read: by its name in the game, with a hash of what was in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Used {
    pub named: Named,
    pub name: String,
    pub hash: u64,
}

/// The hash of a file's content; one that is not there has its own.
pub fn content(path: Option<&Path>) -> u64 {
    path.and_then(|p| fs::read(p).ok()).map_or(0, |d| hash_bytes(d.len() as u64 ^ 0x5f5f, &d))
}

fn write_used(v: &[Used]) -> Vec<u8> {
    let mut o = Out::default();
    for u in v {
        o.num(u.named as u8);
        o.bytes(u.name.as_bytes());
        o.hash(u.hash);
    }
    o.0
}

fn read_used(b: &[u8]) -> Option<Vec<Used>> {
    let (mut i, mut v) = (In(b), Vec::new());
    while !i.0.is_empty() {
        let named = *[Named::Opened, Named::Settings, Named::Mod].get(i.num::<usize>()?)?;
        v.push(Used { named, name: i.string()?, hash: i.hash()? });
    }
    Some(v)
}

/// What the game's thread sends to the one that writes.
pub enum Job {
    /// So many frames.
    Frames(u32, Vec<u8>),
    /// The game read this file.
    Used(Named, String, Option<PathBuf>),
    End,
}

/// What a recording starts with.
pub struct Start {
    pub head: Head,
    pub state: Frozen,
    /// The game's program.
    pub exe: Vec<u8>,
}

struct Writer {
    file: File,
    written: u64,
}

impl Writer {
    fn piece(&mut self, kind: u8, frames: u32, raw: &[u8]) -> io::Result<()> {
        let body = miniz_oxide::deflate::compress_to_vec(raw, LEVEL);
        let mut b = Vec::with_capacity(PIECE_HEAD + body.len());
        b.push(kind);
        for n in [frames, raw.len() as u32, body.len() as u32] {
            b.extend_from_slice(&n.to_le_bytes());
        }
        // The head counts too: a wrong number of frames would show.
        let sum = hash_bytes(hash_bytes(0, &b), &body);
        b.extend_from_slice(&sum.to_le_bytes());
        b.extend_from_slice(&body);
        self.written += b.len() as u64;
        // In one go, so that what a crash leaves is whole pieces but for the last.
        self.file.write_all(&b)
    }
}

/// Writes a recording into the folder `dir` until `jobs` end; run on a thread of its own. What fails is left in `failed`,
/// and nothing of the recording stays.
pub fn write(dir: &Path, limits: Limits, start: Start, jobs: Receiver<Job>, failed: &Arc<Mutex<Option<String>>>) {
    // Two may begin in the same second.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!("{AUTOMATIC}{:010}-{}-{n:04}", start.head.date, std::process::id());
    let part = dir.join(&name).with_extension(UNFINISHED);
    let whole = dir.join(&name).with_extension(ENDING);
    let result = write_all(dir, limits, start, jobs, &part, &whole);
    if let Err(e) = result {
        // Also makes room again on a disk that is full.
        let _ = fs::remove_file(&part);
        *failed.lock().unwrap() = Some(format!("{}: {e}", part.display()));
    }
}

fn write_all(
    dir: &Path,
    limits: Limits,
    start: Start,
    jobs: Receiver<Job>,
    part: &Path,
    whole: &Path,
) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    complete_unfinished(dir, limits);
    let file = File::create(part)?;
    // Tells another copy of the game that this one is still written.
    let _ = file.try_lock();
    let mut w = Writer { file, written: MAGIC.len() as u64 };
    w.file.write_all(MAGIC)?;
    w.piece(HEAD, 0, &start.head.write())?;
    let fresh = Fresh::new(&start.exe).map_err(io::Error::other)?;
    let mut raw = Vec::new();
    for piece in start.state.ram {
        for (at, bytes) in fresh.changed(piece) {
            raw.extend_from_slice(&at.to_le_bytes());
            raw.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            raw.extend_from_slice(&bytes);
        }
        if raw.len() >= 4 << 20 {
            w.piece(MEMORY, 0, &raw)?;
            raw.clear();
        }
    }
    w.piece(MEMORY, 0, &raw)?;
    drop((raw, fresh));
    w.piece(HOST, 0, &start.state.host)?;

    let state = w.written;
    let (mut frames, mut used, mut told) = (0u32, Vec::new(), std::collections::HashSet::new());
    // The game's thread is gone without a word if it panicked: what there is counts.
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Used(named, name, path) => {
                if told.insert((named as u8, name.clone())) {
                    used.push(Used { named, name, hash: content(path.as_deref()) });
                }
            }
            Job::Frames(n, raw) => {
                // The files first: whoever has the frames knows what they need.
                if !used.is_empty() {
                    w.piece(FILES, 0, &write_used(&std::mem::take(&mut used)))?;
                }
                w.piece(FRAMES, n, &raw)?;
                frames += n;
                if w.written >= limits.bytes {
                    break;
                }
            }
            Job::End => break,
        }
    }
    if frames < limits.frames {
        drop(w);
        return fs::remove_file(part);
    }
    w.piece(END, 0, &[])?;
    w.file.sync_all()?;
    let bytes = w.written;
    drop(w);
    fs::rename(part, whole)?;
    prune(dir, limits.files);
    eprintln!("recording: {frames} frames in {}: {} bytes, {state} of them the start", whole.display(), bytes);
    Ok(())
}

fn is_automatic(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().starts_with(AUTOMATIC))
}

/// The files of `dir` with this ending that are made by themselves, the oldest first.
fn automatic(dir: &Path, ending: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ending))
        .filter(|p| is_automatic(p))
        .collect();
    v.sort();
    v
}

fn prune(dir: &Path, keep: usize) {
    let all = automatic(dir, ENDING);
    for old in &all[..all.len().saturating_sub(keep)] {
        let _ = fs::remove_file(old);
    }
}

/// What a game that crashed left: completed, if it is worth keeping, else deleted.
fn complete_unfinished(dir: &Path, limits: Limits) {
    for part in automatic(dir, UNFINISHED) {
        let done = || -> io::Result<bool> {
            let mut file = File::options().read(true).write(true).open(&part)?;
            if file.try_lock().is_err() {
                // Another copy of the game writes it.
                return Ok(true);
            }
            let scan = scan(&mut file)?;
            if !scan.has_state || scan.frames < limits.frames {
                return Ok(false);
            }
            file.set_len(scan.good)?;
            file.seek(SeekFrom::End(0))?;
            let mut w = Writer { file, written: 0 };
            w.piece(END, 0, &[])?;
            w.file.sync_all()?;
            drop(w);
            fs::rename(&part, part.with_extension(ENDING))?;
            Ok(true)
        };
        if !done().unwrap_or(false) {
            let _ = fs::remove_file(&part);
        }
    }
}

/// A look through a file, without unpacking it.
#[derive(Default)]
struct Scan {
    head: Option<Head>,
    has_state: bool,
    frames: u32,
    ended: bool,
    /// Where the whole pieces end.
    good: u64,
}

fn scan(file: &mut File) -> io::Result<Scan> {
    let mut magic = [0; MAGIC.len()];
    let mut s = Scan::default();
    if file.read_exact(&mut magic).is_err() || magic != *MAGIC {
        return Ok(s);
    }
    s.good = MAGIC.len() as u64;
    let end = file.metadata()?.len();
    let mut head = [0; PIECE_HEAD];
    while file.read_exact(&mut head).is_ok() {
        let p = PieceHead::parse(&head);
        let next = s.good + PIECE_HEAD as u64 + p.len as u64;
        if next > end {
            break;
        }
        match p.kind {
            HEAD => {
                let mut body = vec![0; p.len];
                file.read_exact(&mut body)?;
                s.head = p.unpack(&head, &body).as_deref().and_then(Head::read);
            }
            HOST => s.has_state = true,
            FRAMES => s.frames += p.frames,
            END => s.ended = true,
            _ => {}
        }
        s.good = next;
        file.seek(SeekFrom::Start(next))?;
    }
    Ok(s)
}

struct PieceHead {
    kind: u8,
    frames: u32,
    raw: usize,
    len: usize,
    sum: u64,
}

impl PieceHead {
    fn parse(b: &[u8; PIECE_HEAD]) -> PieceHead {
        let n = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        PieceHead {
            kind: b[0],
            frames: n(1),
            raw: n(5) as usize,
            len: n(9) as usize,
            sum: u64::from_le_bytes(b[13..].try_into().unwrap()),
        }
    }

    /// The piece's content, if it is what was written.
    fn unpack(&self, head: &[u8; PIECE_HEAD], body: &[u8]) -> Option<Vec<u8>> {
        if hash_bytes(hash_bytes(0, &head[..13]), body) != self.sum || self.raw > MAX_PIECE {
            return None;
        }
        let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(body, self.raw).ok()?;
        (raw.len() == self.raw).then_some(raw)
    }
}

/// A recording in the folder, for a list of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub path: PathBuf,
    pub head: Head,
    pub frames: u32,
}

impl Info {
    /// Whether it stays until the player deletes it.
    pub fn kept(&self) -> bool {
        !is_automatic(&self.path)
    }
}

/// Keeps the recording `path` for good: under a name that none is deleted by.
pub fn keep(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let Some(rest) = name.strip_prefix(AUTOMATIC) else { return Ok(path.into()) };
    let kept = path.with_file_name(format!("{KEPT}{rest}"));
    if kept.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(path, &kept)?;
    Ok(kept)
}

/// The whole recordings in the folder `dir`, the newest first.
pub fn list(dir: &Path) -> Vec<Info> {
    let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut v: Vec<Info> = files
        .filter(|p| p.extension().is_some_and(|e| e == ENDING))
        .filter_map(|path| {
            let s = scan(&mut File::open(&path).ok()?).ok()?;
            let head = s.head.filter(|_| s.has_state && s.frames > 0)?;
            Some(Info { path, head, frames: s.frames })
        })
        .collect();
    v.sort_by(|a, b| (b.head.date, &b.path).cmp(&(a.head.date, &a.path)));
    v
}

/// A recording that has been read. The frames are unpacked piece by piece, as they are played.
pub struct Recording {
    pub head: Head,
    pub used: Vec<Used>,
    /// How many frames there are.
    pub frames: u32,
    /// The game's thread or the machine stopped while it was written: it breaks off.
    pub broken_off: bool,
    host: Vec<u8>,
    memory: Vec<Vec<u8>>,
    pieces: std::collections::VecDeque<(u32, Vec<u8>)>,
}

/// Why a file is no recording.
#[derive(Debug)]
pub enum Unreadable {
    Io(io::Error),
    /// Not a recording, or of another format.
    Unknown,
    Damaged,
}

impl Recording {
    pub fn read(path: &Path) -> Result<Recording, Unreadable> {
        let data = fs::read(path).map_err(Unreadable::Io)?;
        let mut rest = data.strip_prefix(MAGIC).ok_or(Unreadable::Unknown)?;
        let (mut head, mut host, mut ended) = (None, None, false);
        let mut r = Recording {
            head: Head::default(),
            used: Vec::new(),
            frames: 0,
            broken_off: false,
            host: Vec::new(),
            memory: Vec::new(),
            pieces: Default::default(),
        };
        while let Some((h, body)) = rest.split_first_chunk() {
            let p = PieceHead::parse(h);
            let Some((body, after)) = body.split_at_checked(p.len) else { break };
            rest = after;
            let raw = p.unpack(h, body).ok_or(Unreadable::Damaged)?;
            match p.kind {
                HEAD => head = Head::read(&raw),
                MEMORY => r.memory.push(raw),
                HOST => host = Some(raw),
                FRAMES => {
                    r.frames += p.frames;
                    // Kept as it is in the file: an hour's frames unpacked are large.
                    r.pieces.push_back((p.frames, body.to_vec()));
                }
                FILES => r.used.extend(read_used(&raw).ok_or(Unreadable::Damaged)?),
                END => ended = true,
                _ => return Err(Unreadable::Unknown),
            }
        }
        (r.head, r.host) = head.zip(host).ok_or(Unreadable::Damaged)?;
        r.broken_off = !ended;
        Ok(r)
    }

    /// The state it begins with: the host's part, and the memory over that of a `fresh` machine.
    pub fn state(&mut self, mut fresh: Fresh) -> Option<(Vec<u8>, Fresh)> {
        for piece in std::mem::take(&mut self.memory) {
            let mut b = &piece[..];
            while !b.is_empty() {
                let (at, rest) = b.split_first_chunk()?;
                let (n, rest) = rest.split_first_chunk()?;
                let (bytes, rest) = rest.split_at_checked(u32::from_le_bytes(*n) as usize)?;
                if !fresh.write(u32::from_le_bytes(*at), bytes) {
                    return None;
                }
                b = rest;
            }
        }
        Some((std::mem::take(&mut self.host), fresh))
    }

    /// The next frames; none after the last.
    pub fn next_piece(&mut self) -> Option<Vec<Frame>> {
        let (n, body) = self.pieces.pop_front()?;
        let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(&body, MAX_PIECE).ok()?;
        let mut i = In(&raw);
        (0..n).map(|_| Frame::read(&mut i)).collect()
    }
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
