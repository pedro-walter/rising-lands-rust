//! Campaigns (P6-44, `docs/CAMPAIGN_PLAN.md`): the folder `campaigns/<id>/` in the user directory with a
//! campaign's ten save slots ([`crate::vfs::Slots`]), its autosaves, the checkpoint of each mission,
//! and `campaign.txt`. The skirmishes have a folder of the same kind beside them ([`Campaign::skirmishes`]). Every file here is written whole under another name and then renamed, so
//! that no crash leaves half of one.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The folder of the campaigns in the user directory.
pub const FOLDER: &str = "campaigns";
/// The folder, in the user directory, of the skirmishes' save slots.
pub const SKIRMISHES: &str = "skirmishes";
/// The file that says what a campaign is.
pub const FILE: &str = "campaign.txt";
/// The folder, among them, of the campaign that the game makes by itself. Its name is fixed, so that its
/// saves are found again also if `campaign.txt` is lost.
pub const AUTOMATIC: &str = "0";
/// The version of the folder's layout.
const FORMAT: u32 = 1;
/// The folder, among them, where a deleted campaign goes ([`Campaign::delete`]).
pub const DELETED: &str = ".deleted";
/// The first mission number that is none of the campaign: a map by its name (50) and the skirmish (51).
pub const NO_MISSION: u8 = 0x32;
/// The mission number of a skirmish (`rl_game::skirmish`).
pub const SKIRMISH: u8 = 51;
/// The mission whose map goes by the number of rivals, 0 to [`MOST_RIVALS`], which no save has ([`Made::rivals`]).
pub const RIVALS_MISSION: u8 = 9;
pub const MOST_RIVALS: u8 = 3;
/// How much older than the last the other missions of a campaign begun with several are at least: more than the
/// coarsest file times (2 seconds, FAT).
const EARLIER: Duration = Duration::from_secs(4);
/// How many autosaves are kept.
pub const AUTOSAVES: usize = 3;
/// What a file is called until it is whole, and the folder, among the campaigns, of one that is not yet.
const UNFINISHED: &str = ".new";
/// A checkpoint is larger than this: an empty board makes a save of 0x1d_d862 bytes, for the map and the tables have fixed
/// sizes. A smaller file is a part of one.
pub const LEAST: usize = 0x1d_0000;

/// What our own data behind a saved game begin with (`rl_game::savegame::extra`, P6-41).
pub const OWN_DATA: [u8; 8] = *b"RL+DATA\x1a";

/// Where in a saved game they begin.
pub fn own_data(save: &[u8]) -> Option<usize> {
    save.windows(OWN_DATA.len()).position(|w| w == OWN_DATA)
}

/// A campaign: its folder, which is there once [`Campaign::store`] has run, and what `campaign.txt` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Campaign {
    pub dir: PathBuf,
    /// Empty for the campaign that the game made by itself.
    pub name: String,
    /// Seconds since 1970, UTC; 0 when not known.
    pub created: u64,
    pub played: u64,
    /// The name of its rules (`rl_game::rules::Rules::name`); none until they are settled.
    pub rules: Option<String>,
    /// The campaign of the saves from before there were campaigns ([`AUTOMATIC`]): a slot it has not written yet shows
    /// the user directory's file, which stays there as it is.
    pub older_saves: bool,
    /// Under which rules its saved games were made (P6-59), one entry for a file's name.
    pub made: Vec<Made>,
    /// The rules of the saved games that [`Campaign::made`] does not know: those the campaign had when a build that
    /// keeps that list first played it. None until then.
    pub unlisted: Option<String>,
    /// Lines of the file this build does not know.
    unknown: Vec<String>,
}

/// The rules one saved game was made under: a line `save=` of `campaign.txt`, and `rivals=` for mission 9. The save
/// itself, in the original's format, does not say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    /// The name of the file, to know which entry a new save replaces.
    pub file: String,
    /// What the file held ([`fingerprint`]): one that was written since by a build without this list has no entry, and a
    /// copy under another name has.
    pub print: u64,
    pub rules: String,
    /// The number of rivals that chose the map of [`RIVALS_MISSION`]: a line of its own, for a build that does not
    /// know it keeps such a line, but not a longer `save=` (P6-64).
    pub rivals: Option<u8>,
}

impl Made {
    fn parse(value: &str) -> Option<Made> {
        let mut words = value.split(' ');
        let (file, print, rules) = (words.next()?, words.next()?, words.next()?);
        let print = u64::from_str_radix(print, 16).ok()?;
        words.next().is_none().then(|| Made { file: file.into(), print, rules: rules.into(), rivals: None })
    }

    /// A line `rivals=`: the file, its content and the number.
    fn parse_rivals(value: &str) -> Option<(&str, u64, u8)> {
        let mut words = value.split(' ');
        let (file, print, n) = (words.next()?, words.next()?, words.next()?);
        let (print, n) = (u64::from_str_radix(print, 16).ok()?, n.parse().ok()?);
        (words.next().is_none() && n <= MOST_RIVALS).then_some((file, print, n))
    }
}

/// A number that tells the content of one saved game from another's (FNV-1a over words of 8 bytes).
pub fn fingerprint(data: &[u8]) -> u64 {
    let (words, rest) = data.as_chunks::<8>();
    let mut last = [0; 8];
    last[..rest.len()].copy_from_slice(rest);
    let all = words.iter().chain([&last]).map(|w| u64::from_le_bytes(*w)).chain([data.len() as u64]);
    all.fold(0xcbf2_9ce4_8422_2325, |h, w| (h ^ w).wrapping_mul(0x100_0000_01b3).rotate_left(23))
}

/// What a saved game is, in a campaign.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// From before there were campaigns: this slot's file in the user directory itself.
    Older(u8),
    /// The start of this mission.
    Checkpoint(u8),
    /// An autosave, by its number: a later one has a higher number.
    Autosave(u32),
    /// The player's own, in this slot (0 to 9).
    Slot(u8),
}

/// A saved game of a campaign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub kind: Kind,
    pub path: PathBuf,
    pub mission: u8,
    /// The name the game gave it (empty in the oldest formats).
    pub name: String,
    pub modified: SystemTime,
}

impl Save {
    /// Whether it is a mission of the campaign, and no skirmish.
    pub fn in_campaign(&self) -> bool {
        self.mission < NO_MISSION
    }

    pub fn is_skirmish(&self) -> bool {
        self.mission == SKIRMISH
    }
}

/// The start of a mission, taken from one campaign for another ([`Campaign::starts`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub mission: u8,
    data: Vec<u8>,
    /// The rules it was made under, if the campaign's text says so.
    rules: Option<String>,
    /// [`Made::rivals`].
    rivals: Option<u8>,
    modified: SystemTime,
}

/// The slot (0 to 9, its place in the game's list) a file name of the original stands for: `save1.sav`
/// is the first and `save0.sav` the last.
pub fn slot_of(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_bytes() {
        [b's', b'a', b'v', b'e', d @ b'0'..=b'9', b'.', b's', b'a', b'v'] => Some((d - b'0' + 9) % 10),
        _ => None,
    }
}

/// `now` as `campaign.txt` has it.
pub fn seconds(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The name `path` has until it is whole.
pub(crate) fn unfinished(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(UNFINISHED);
    path.with_file_name(name)
}

/// Writes the file `path` with `data`, or leaves it as it was.
pub fn write_whole(path: &Path, data: &[u8]) -> io::Result<()> {
    let new = unfinished(path);
    let mut f = File::create(&new)?;
    let done = f.write_all(data).and_then(|()| f.sync_all());
    drop(f);
    let done = done.and_then(|()| fs::rename(&new, path));
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    done
}

impl Campaign {
    fn new(dir: PathBuf) -> Campaign {
        Campaign {
            older_saves: dir.file_name().is_some_and(|n| n == AUTOMATIC),
            dir,
            name: String::new(),
            created: 0,
            played: 0,
            rules: None,
            made: Vec::new(),
            unlisted: None,
            unknown: Vec::new(),
        }
    }

    /// The campaign in the folder `dir`. What is damaged in its text is as if it were not there.
    pub fn read(dir: &Path) -> io::Result<Campaign> {
        let text = fs::read(dir.join(FILE))?;
        let text = String::from_utf8_lossy(&text);
        let mut c = Campaign::new(dir.to_path_buf());
        let mut rivals = Vec::new();
        for line in text.lines() {
            let (key, value) = line.split_once('=').unwrap_or((line, ""));
            match key {
                "format" => {}
                "name" => c.name = value.into(),
                "created" => c.created = value.parse().unwrap_or(0),
                "played" => c.played = value.parse().unwrap_or(0),
                "rules" => c.rules = Some(value.into()),
                "rules-of-unlisted-saves" => c.unlisted = Some(value.into()),
                "save" if Made::parse(value).is_some() => c.made.extend(Made::parse(value)),
                "rivals" if Made::parse_rivals(value).is_some() => rivals.extend(Made::parse_rivals(value)),
                _ => c.unknown.push(line.into()),
            }
        }
        // One whose file was written over by a build that only keeps the line is of no use any more.
        for (file, print, n) in rivals {
            c.made.iter_mut().filter(|m| m.file == file && m.print == print).for_each(|m| m.rivals = Some(n));
        }
        Ok(c)
    }

    /// The campaigns of a user directory, in the order of their folders' names. A folder with saved games is one
    /// also without its text; the deleted ones ([`DELETED`]) are none.
    pub fn all(userdir: &Path) -> Vec<Campaign> {
        let dirs = fs::read_dir(userdir.join(FOLDER)).into_iter().flatten().flatten();
        let mut v: Vec<_> = dirs
            .filter(|d| !d.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|d| {
                let without_text = || Some(Campaign::new(d.path())).filter(|c| c.files().next().is_some());
                Campaign::read(&d.path()).ok().or_else(without_text)
            })
            .collect();
        v.sort_by(|a, b| a.dir.cmp(&b.dir));
        v
    }

    /// Makes a campaign with a folder of its own, whatever others are called, and writes its text.
    pub fn create(userdir: &Path, name: &str, rules: Option<String>, now: SystemTime) -> io::Result<Campaign> {
        let folder = userdir.join(FOLDER);
        fs::create_dir_all(&folder)?;
        let mut id = free_number(&folder);
        let dir = loop {
            let dir = folder.join(id.to_string());
            match fs::create_dir(&dir) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && id < u32::MAX => id += 1,
                done => break done.map(|()| dir)?,
            }
        };
        let now = seconds(now);
        Campaign { name: name.into(), created: now, played: now, rules, ..Campaign::new(dir) }.begin()
    }

    /// Writes the text into the new folder, or takes the empty folder away again.
    fn begin(self) -> io::Result<Campaign> {
        if let Err(e) = self.store() {
            let _ = fs::remove_dir(&self.dir);
            return Err(e);
        }
        Ok(self)
    }

    /// The starts of this campaign's missions up to `mission`, in their order, to begin another campaign with
    /// ([`Campaign::again`]). Nothing here is written. One that is damaged is left out, but it is an error if that is
    /// the start of `mission` itself, or if a file cannot be read.
    pub fn starts(&self, mission: u8) -> io::Result<Vec<Start>> {
        let mut files: Vec<_> = self
            .files()
            .filter_map(|(k, p)| if let Kind::Checkpoint(n) = k { Some((n, p)) } else { None })
            .filter(|f| (1..=mission).contains(&f.0))
            .collect();
        files.sort();
        files.dedup_by_key(|f| f.0);
        let mut v = Vec::new();
        for (n, path) in files {
            let data = fs::read(&path)?;
            let print = fingerprint(&data);
            let known = self.made.iter().rev().find(|m| m.print == print);
            // Every build that plays in the campaigns made by the player notes what it writes; one that does not may
            // have been in the campaign of the older saves.
            let listed = path.file_name().is_some_and(|f| self.made.iter().any(|m| f == m.file.as_str()));
            let changed = known.is_none() && listed && !self.older_saves;
            if data.len() < LEAST || changed || head(&data).is_none_or(|h| h.0 != n) {
                eprintln!("campaign: {} is damaged", path.display());
                continue;
            }
            let modified = fs::metadata(&path)?.modified()?;
            let (rules, rivals) = (known.map(|m| m.rules.clone()), known.and_then(|m| m.rivals));
            v.push(Start { mission: n, data, rules, rivals, modified });
        }
        if v.last().is_none_or(|s| s.mission != mission) {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("no whole start of mission {mission}")));
        }
        Ok(v)
    }

    /// Makes a campaign that goes on from the last of `starts`, which are this one's, and answers it with the save to
    /// go on from. This campaign stays as it is. The new one is there whole, or not at all.
    pub fn again(
        &self,
        userdir: &Path,
        name: &str,
        rules: Option<String>,
        starts: &[Start],
        now: SystemTime,
    ) -> io::Result<(Campaign, Save)> {
        self.again_by(userdir, name, rules, starts, now, write_whole)
    }

    /// [`Campaign::again`], with `write` for the files of the missions.
    fn again_by(
        &self,
        userdir: &Path,
        name: &str,
        rules: Option<String>,
        starts: &[Start],
        now: SystemTime,
        mut write: impl FnMut(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<(Campaign, Save)> {
        let folder = userdir.join(FOLDER);
        fs::create_dir_all(&folder)?;
        // It gets its number, which puts it among the campaigns, when all of it is on the disk.
        let new = folder.join(UNFINISHED);
        if new.is_dir() {
            fs::remove_dir_all(&new)?;
        }
        fs::create_dir(&new)?;
        let mut fill = || {
            let mut c = Campaign::new(new.clone());
            (c.name, c.rules) = (name.into(), rules.clone());
            (c.created, c.played) = (seconds(now), seconds(now));
            // What the old campaign takes a save for that its list does not have.
            c.unlisted = self.unlisted.clone().or_else(|| self.rules.clone());
            for (i, s) in starts.iter().enumerate() {
                let path = c.checkpoint(s.mission);
                write(&path, &s.data)?;
                // The last one is what "continue" loads, whenever the others were made: this campaign may have begun
                // an earlier mission anew after a later one.
                let last = i + 1 == starts.len();
                let time = if last { now } else { s.modified.min(now - EARLIER) };
                File::options().write(true).open(&path)?.set_modified(time)?;
                if let Some(rules) = &s.rules {
                    c.note(&path.file_name().unwrap_or_default().to_string_lossy(), &s.data, rules, s.rivals);
                }
            }
            c.store()?;
            c.dir = folder.join(free_number(&folder).to_string());
            let last = starts.last().map(|s| s.mission).ok_or(io::ErrorKind::InvalidInput)?;
            let save = read_save(Kind::Checkpoint(last), new.join(c.checkpoint(last).file_name().unwrap_or_default()));
            let save = Save { path: c.checkpoint(last), ..save.ok_or(io::ErrorKind::InvalidData)? };
            fs::rename(&new, &c.dir)?;
            Ok((c, save))
        };
        let done = fill();
        if done.is_err() {
            let _ = fs::remove_dir_all(&new);
        }
        done
    }

    /// Whether it can be deleted: the one of the older saves cannot.
    pub fn deletable(&self) -> bool {
        !self.older_saves
    }

    /// Takes the campaign out of the list: its folder goes to [`DELETED`] as it is, and nothing is erased. Answers
    /// where it is now.
    pub fn delete(&self) -> io::Result<PathBuf> {
        let (Some(folder), Some(id), true) = (self.dir.parent(), self.dir.file_name(), self.deletable()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let deleted = folder.join(DELETED);
        fs::create_dir_all(&deleted)?;
        let mut to = deleted.join(id);
        let mut n = 2;
        // A folder brought here by hand may have the number of a deleted one.
        while to.symlink_metadata().is_ok() {
            to = deleted.join(format!("{}-{n}", id.to_string_lossy()));
            n += 1;
        }
        fs::rename(&self.dir, &to)?;
        Ok(to)
    }

    /// The campaign the game makes by itself, the one of the older saves. Nothing is written: until
    /// [`Campaign::store`] it may only be in memory.
    pub fn automatic(userdir: &Path) -> Campaign {
        let dir = userdir.join(FOLDER).join(AUTOMATIC);
        Campaign::read(&dir).unwrap_or_else(|_| Campaign::new(dir))
    }

    /// The skirmishes: ten slots of their own, in a folder that is none of the campaigns ([`Campaign::all`]). Its text
    /// says which rules each save was made under. Nothing is written, as in [`Campaign::automatic`].
    pub fn skirmishes(userdir: &Path) -> Campaign {
        let dir = userdir.join(SKIRMISHES);
        Campaign::read(&dir).unwrap_or_else(|_| Campaign::new(dir))
    }

    /// Whether this is [`Campaign::skirmishes`].
    pub fn is_skirmishes(&self) -> bool {
        self.dir.file_name().is_some_and(|n| n == SKIRMISHES)
    }

    /// Every saved skirmish, the newest first, with what has it: the skirmishes' own folder, or the campaign in whose
    /// slots it was saved before they had one.
    pub fn saved_skirmishes(userdir: &Path) -> Vec<(Campaign, Save)> {
        let mut all = Campaign::all(userdir);
        // The one of the older saves may not be on the disk yet.
        let older = Some(Campaign::automatic(userdir)).filter(|a| all.iter().all(|c| c.dir != a.dir));
        all.extend(older);
        all.push(Campaign::skirmishes(userdir));
        let of = |c: Campaign| c.saves(userdir).into_iter().filter(Save::is_skirmish).map(move |s| (c.clone(), s));
        let mut v: Vec<_> = all.into_iter().flat_map(of).collect();
        v.sort_by_key(|(_, s)| std::cmp::Reverse((s.modified, s.kind)));
        v
    }

    /// Writes `campaign.txt`, and makes the folder if it is not there.
    pub fn store(&self) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let line = |s: &str| s.replace(['\r', '\n'], " ");
        let mut t =
            format!("format={FORMAT}\nname={}\ncreated={}\nplayed={}\n", line(&self.name), self.created, self.played);
        if let Some(r) = &self.rules {
            t += &format!("rules={}\n", line(r));
        }
        if let Some(r) = &self.unlisted {
            t += &format!("rules-of-unlisted-saves={}\n", line(r));
        }
        for m in &self.made {
            t += &format!("save={} {:016x} {}\n", m.file, m.print, m.rules);
            if let Some(n) = m.rivals {
                t += &format!("rivals={} {:016x} {n}\n", m.file, m.print);
            }
        }
        for l in &self.unknown {
            t += &format!("{l}\n");
        }
        write_whole(&self.dir.join(FILE), t.as_bytes())
    }

    /// Where the checkpoint of `mission` is.
    pub fn checkpoint(&self, mission: u8) -> PathBuf {
        self.dir.join(format!("mission{mission:02}.sav"))
    }

    /// The autosaves, from the first to the last written.
    fn autosaves(&self) -> Vec<(u32, PathBuf)> {
        let mut v: Vec<_> =
            self.files().filter_map(|(k, p)| if let Kind::Autosave(n) = k { Some((n, p)) } else { None }).collect();
        v.sort();
        v
    }

    /// The number of the newest autosave, 0 without one.
    pub fn last_autosave(&self) -> u32 {
        self.autosaves().last().map_or(0, |a| a.0)
    }

    /// The name of autosave `n`.
    pub fn autosave_name(n: u32) -> String {
        format!("auto{n:06}.sav")
    }

    /// Keeps `data` as autosave `n`, which is to be higher than those there are, and the last [`AUTOSAVES`] of them. An
    /// older one goes only once the new one is whole.
    pub fn autosave(&self, n: u32, data: &[u8]) -> io::Result<()> {
        let mut old = self.autosaves();
        old.retain(|a| a.0 != n);
        write_whole(&self.dir.join(Self::autosave_name(n)), data)?;
        old.truncate((old.len() + 1).saturating_sub(AUTOSAVES));
        for (_, path) in old {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }

    /// Notes that the file `file` holds the save `data`, made under `rules` and, if it is of [`RIVALS_MISSION`], with
    /// this number of rivals. The entries of autosaves that are no longer kept go: an older one whose file is still
    /// there stays, for the new ones may not have been written.
    pub fn note(&mut self, file: &str, data: &[u8], rules: &str, rivals: Option<u8>) {
        let rivals = rivals.filter(|&n| n <= MOST_RIVALS && head(data).is_some_and(|h| h.0 == RIVALS_MISSION));
        self.made.retain(|m| m.file != file);
        self.made.push(Made { file: file.into(), print: fingerprint(data), rules: rules.into(), rivals });
        let auto = |m: &Made| m.file.starts_with("auto");
        let mut over = self.made.iter().filter(|m| auto(m)).count().saturating_sub(AUTOSAVES);
        self.made.retain(|m| {
            let old = over > 0 && auto(m);
            over -= usize::from(old);
            !old || self.dir.join(&m.file).exists()
        });
    }

    /// The files of the folder that are saved games by their names.
    fn files(&self) -> impl Iterator<Item = (Kind, PathBuf)> {
        fs::read_dir(&self.dir).into_iter().flatten().flatten().filter_map(|e| {
            let name = e.file_name().to_str()?.to_ascii_lowercase();
            let number = |prefix: &str| -> Option<u32> {
                let digits = name.strip_prefix(prefix)?.strip_suffix(".sav")?;
                digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse().ok())?
            };
            let kind = slot_of(&name)
                .map(Kind::Slot)
                .or_else(|| number("auto").map(Kind::Autosave))
                .or_else(|| number("mission").and_then(|n| n.try_into().ok()).map(Kind::Checkpoint))?;
            Some((kind, e.path()))
        })
    }

    /// Every saved game of the campaign, the newest first. `userdir` is where the older saves are, those
    /// of [`Campaign::older_saves`]; they are here also when the campaign has written the slot anew, though the game's
    /// list has only that one then. A file that is no saved game is left out.
    pub fn saves(&self, userdir: &Path) -> Vec<Save> {
        let mut files: Vec<_> = self.files().collect();
        if self.older_saves {
            let old = fs::read_dir(userdir).into_iter().flatten().flatten();
            files.extend(old.filter_map(|e| Some((Kind::Older(slot_of(e.file_name().to_str()?)?), e.path()))));
        }
        let mut v: Vec<_> = files.into_iter().filter_map(|(kind, path)| read_save(kind, path)).collect();
        v.sort_by_key(|s| std::cmp::Reverse((s.modified, s.kind)));
        v
    }

    /// The newest saved game of the campaign, whatever its kind: what "continue" loads. Not a skirmish, which is saved
    /// in the slots of the campaign being played but is no part of it.
    pub fn newest(&self, userdir: &Path) -> Option<Save> {
        self.saves(userdir).into_iter().find(Save::in_campaign)
    }
}

/// A number that no campaign in `folder` has had, not even a deleted one.
fn free_number(folder: &Path) -> u32 {
    let used = [folder.join(DELETED), folder.to_path_buf()].into_iter().filter_map(|d| fs::read_dir(d).ok());
    let numbers = used.flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
    numbers.max().unwrap_or(0).saturating_add(1)
}

/// The mission and the name at the head of a saved game: `SAV`, the version digit, from version 3 on a name of 0x20
/// bytes, and the mission. The oldest format starts with the mission.
fn head(data: &[u8]) -> Option<(u8, String)> {
    let (name, at) = match data.strip_prefix(b"SAV") {
        Some([v, rest @ ..]) if *v >= b'3' => (rest.get(..0x20)?, 0x24),
        Some(_) => (&[][..], 4),
        None => (&[][..], 0),
    };
    let mission = *data.get(at)?;
    let name = name.iter().take_while(|&&b| b != 0).map(|&b| char::from(b)).collect();
    (mission != 0).then_some((mission, name))
}

fn read_save(kind: Kind, path: PathBuf) -> Option<Save> {
    let mut f = File::open(&path).ok()?;
    let modified = f.metadata().and_then(|m| m.modified()).ok()?;
    let mut data = Vec::new();
    Read::by_ref(&mut f).take(0x25).read_to_end(&mut data).ok()?;
    let (mission, name) = head(&data)?;
    Some(Save { kind, path, mission, name, modified })
}

/// Writes files on a thread of its own, one after the other, so that the game does not wait for the
/// disk. Dropping it waits for the last one.
#[derive(Default)]
pub struct Writer {
    job: Option<JoinHandle<io::Result<()>>>,
}

impl Writer {
    /// Runs `write` on the thread, after what it is at now. Does not wait; [`Writer::poll`] tells an
    /// error of either.
    pub fn start(&mut self, write: impl FnOnce() -> io::Result<()> + Send + 'static) {
        let mut before = Writer { job: self.job.take() };
        self.job = Some(std::thread::spawn(move || {
            let before = before.wait();
            write().and(before)
        }));
    }

    /// The end of what was started, if it is over; an error is told once.
    pub fn poll(&mut self) -> io::Result<()> {
        if self.job.as_ref().is_some_and(JoinHandle::is_finished) { self.wait() } else { Ok(()) }
    }

    /// Waits for all of it.
    pub fn wait(&mut self) -> io::Result<()> {
        self.job.take().map_or(Ok(()), |j| j.join().unwrap_or_else(|_| Err(io::Error::other("the writer stopped"))))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.wait();
    }
}

#[cfg(test)]
#[path = "campaign_tests.rs"]
mod tests;
