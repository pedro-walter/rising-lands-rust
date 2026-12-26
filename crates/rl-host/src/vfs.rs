//! Host file access for the guest, with Windows-style paths.
//!
//! `C:` is the installed game directory and `D:` is the CD (the extracted disc root).
//! Lookups are case-insensitive, as on Windows. A file is looked for in the user directory (`C:`
//! only), then in the player's mods ([`crate::mods`]), then in the installed game or on the disc.

use crate::campaign;
use crate::mods::{Mods, Roots};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Write,
    io::{Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub struct Vfs {
    /// Writable per-user directory layered over `C:`: saves and settings go here.
    pub overlay: PathBuf,
    pub install: PathBuf,
    pub disc: PathBuf,
    /// Current directory, as an absolute Windows path (`C:\RISING`).
    pub cwd: String,
    /// The player's mods; none until [`Vfs::load_mods`].
    pub mods: Mods,
    /// Whether the game reads the owner's texts (`texts.rs`). Off in recordings, replays and checks: the names and
    /// menu lines are in the game's memory, which these compare byte for byte.
    pub own_texts: bool,
    /// Where the ten save slots are; none: in the user directory, as in the original.
    pub slots: Option<Slots>,
    /// The saved game that a slot (0 to 9) stands for when it is read, whatever is in the slot: how the game, which
    /// knows slots only, loads an autosave or a checkpoint. Until the host takes it away.
    pub stand_in: Option<(u8, PathBuf)>,
    /// A slot could not be written whole, and has what it had: to be told to the player.
    pub save_failed: bool,
    /// The slots of a campaign written whole, since the host last looked.
    pub saved: Vec<PathBuf>,
    files: HashMap<u32, Open>,
    next_handle: u32,
}

/// The save slots of the campaign being played ([`crate::campaign`]).
pub struct Slots {
    /// Its folder; made when the first slot is written.
    pub dir: PathBuf,
    /// A slot that is not in the folder is the user directory's, to read only: a save into it goes to
    /// the folder, and the older file stays as it is.
    pub older_saves: bool,
}

/// An open file.
struct Open {
    file: File,
    /// A slot being written: it takes the place of the file it stands for once it is closed.
    new: Option<PathBuf>,
    failed: bool,
    /// One of the game's or a mod's, open to be read: its full name.
    game: Option<String>,
}

pub struct Find {
    pub entries: Vec<PathBuf>,
    pub next: usize,
}

fn pattern_match(pat: &[u8], name: &[u8]) -> bool {
    match (pat.first(), name.first()) {
        (None, None) => true,
        (Some(b'*'), _) => pattern_match(&pat[1..], name) || (!name.is_empty() && pattern_match(pat, &name[1..])),
        (Some(b'?'), Some(_)) => pattern_match(&pat[1..], &name[1..]),
        (Some(p), Some(n)) if p.eq_ignore_ascii_case(n) => pattern_match(&pat[1..], &name[1..]),
        _ => false,
    }
}

impl Vfs {
    pub fn new(install: PathBuf, disc: PathBuf, overlay: PathBuf) -> Vfs {
        Vfs {
            overlay,
            install,
            disc,
            cwd: "C:\\RISING".into(),
            mods: Mods::default(),
            own_texts: false,
            slots: None,
            stand_in: None,
            save_failed: false,
            saved: Vec::new(),
            files: HashMap::new(),
            next_handle: 0x100,
        }
    }

    /// Takes the mods in the folder `dir` ([`Mods::scan`]); the result is what to tell the player.
    pub fn load_mods(&mut self, dir: &Path) -> Vec<String> {
        let roots = Roots { overlay: &self.overlay, install: &self.install, disc: &self.disc };
        let (mods, log) = Mods::scan(dir, &roots);
        self.mods = mods;
        log
    }

    /// Splits a Windows path into (drive letter, components) after applying the cwd.
    fn normalize(&self, path: &str) -> (char, Vec<String>) {
        let p = path.replace('/', "\\");
        let (drive, rest) = match p.as_bytes() {
            [d, b':', ..] => (d.to_ascii_uppercase() as char, &p[2..]),
            _ => (self.cwd.chars().next().unwrap_or('C'), &p[..]),
        };
        let mut comps: Vec<String> = Vec::new();
        if !rest.starts_with('\\') {
            // Relative: start from the cwd (when it is on the same drive).
            let cwd_rest = &self.cwd[self.cwd.find(':').map_or(0, |i| i + 1)..];
            comps.extend(cwd_rest.split('\\').filter(|c| !c.is_empty()).map(String::from));
        }
        for c in rest.split('\\') {
            match c {
                "" | "." => {}
                ".." => {
                    comps.pop();
                }
                c => comps.push(c.to_string()),
            }
        }
        (drive, comps)
    }

    /// [`Vfs::normalize`] from the root of the drive's folder: `C:\RISING` is the install dir itself.
    fn below_root(&self, path: &str) -> (char, Vec<String>) {
        let (drive, mut comps) = self.normalize(path);
        if drive == 'C' && comps.first().is_some_and(|c| c.eq_ignore_ascii_case("RISING")) {
            comps.remove(0);
        }
        (drive, comps)
    }

    /// Resolves a Windows path to an existing host path (the per-user overlay wins over `C:`, then
    /// the mods).
    pub fn resolve(&self, path: &str) -> Option<PathBuf> {
        let (drive, comps) = self.below_root(path);
        self.user_file(path)
            .or_else(|| self.mods.get(drive, &comps).map(Path::to_path_buf))
            .or_else(|| self.original(drive, &comps))
    }

    /// The campaign's slots and the file's name, if the path is a save slot of a campaign.
    fn slot(&self, path: &str) -> Option<(&Slots, String)> {
        let slots = self.slots.as_ref()?;
        match self.below_root(path) {
            ('C', comps) if comps.len() == 1 && campaign::slot_of(&comps[0]).is_some() => {
                Some((slots, comps[0].clone()))
            }
            _ => None,
        }
    }

    /// Whether the user's file `path` is a saved game with data of ours behind it ([`campaign::OWN_DATA`]).
    pub fn has_own_data(&self, path: &str) -> bool {
        let file = self.overlay_path(path).and_then(|p| fs::read(p).ok());
        file.is_some_and(|f| campaign::own_data(&f).is_some())
    }

    /// Whether the path is a save slot of a campaign.
    pub fn is_slot(&self, path: &str) -> bool {
        self.slot(path).is_some()
    }

    /// Deletes a file of the user directory (an older save, which a campaign only shows, stays).
    pub fn delete(&self, path: &str) -> bool {
        let file = match self.slot(path) {
            Some((slots, name)) => lookup(&slots.dir, &name),
            None => self.user_file(path),
        };
        file.is_some_and(|p| fs::remove_file(p).is_ok())
    }

    /// The path in the user directory, if it is there.
    pub fn user_file(&self, path: &str) -> Option<PathBuf> {
        if let Some((slots, name)) = self.slot(path) {
            if let Some((_, file)) = self.stand_in.as_ref().filter(|s| campaign::slot_of(&name) == Some(s.0)) {
                return Some(file.clone());
            }
            let older = || slots.older_saves.then(|| lookup(&self.overlay, &name))?;
            return lookup(&slots.dir, &name).or_else(older);
        }
        let (drive, comps) = self.below_root(path);
        (drive == 'C').then(|| walk(&self.overlay, &comps))?
    }

    /// The path in the installed game or on the disc.
    fn original(&self, drive: char, comps: &[String]) -> Option<PathBuf> {
        match drive {
            'C' => walk(&self.install, comps),
            'D' => walk(&self.disc, comps),
            _ => None,
        }
    }

    /// Host path in the overlay for a `C:` path (in the campaign's folder for a slot), creating parent
    /// directories.
    fn overlay_path(&self, path: &str) -> Option<PathBuf> {
        if let Some((slots, name)) = self.slot(path) {
            fs::create_dir_all(&slots.dir).ok()?;
            return Some(lookup(&slots.dir, &name).unwrap_or_else(|| slots.dir.join(name)));
        }
        let (drive, comps) = self.below_root(path);
        if drive != 'C' {
            return None;
        }
        let (last, dir) = comps.split_last()?;
        let mut cur = self.overlay.clone();
        for c in dir {
            cur = lookup(&cur, c).unwrap_or_else(|| cur.join(c));
        }
        fs::create_dir_all(&cur).ok()?;
        Some(lookup(&cur, last).unwrap_or_else(|| cur.join(last)))
    }

    /// The file that a playback reads for `path`: the game's or a mod's, whatever the player's directory has.
    pub fn game_file(&self, path: &str) -> Option<PathBuf> {
        let (drive, comps) = self.below_root(path);
        let modded = self.mods.get(drive, &comps).map(Path::to_path_buf);
        modded.or_else(|| self.original(drive, &comps)).map(|p| self.read_path(p))
    }

    /// Opens a file of the host to read.
    pub(crate) fn open_host(&mut self, path: &Path, game: Option<String>) -> Option<u32> {
        let file = File::open(path).ok()?;
        let h = self.take_handle();
        self.files.insert(h, Open { file, new: None, failed: false, game });
        Some(h)
    }

    /// The name of a file from the root of its drive, wherever the game is.
    pub(crate) fn full_name(&self, path: &str) -> String {
        let (drive, comps) = self.normalize(path);
        format!("{drive}:\\{}", comps.join("\\"))
    }

    /// The game's files that are open, by handle: their names and the positions in them.
    pub fn open_game_files(&self) -> Vec<(u32, String, u64)> {
        let mut v: Vec<_> = self
            .files
            .iter()
            .filter_map(|(h, o)| Some((*h, o.game.clone()?, (&o.file).stream_position().ok()?)))
            .collect();
        v.sort_unstable();
        v
    }

    /// Has just these files open, as [`Vfs::open_game_files`] told of them. False if one is not there.
    pub fn reopen_game_files(&mut self, files: Vec<(u32, String, u64)>) -> bool {
        self.files.clear();
        files.into_iter().all(|(h, name, at)| {
            let file = self.game_file(&name).and_then(|p| File::open(p).ok());
            let Some(file) = file.filter(|mut f| f.seek(SeekFrom::Start(at)).is_ok()) else { return false };
            self.files.insert(h, Open { file, new: None, failed: false, game: Some(name) });
            true
        })
    }

    /// A handle, with no file behind it yet.
    pub(crate) fn take_handle(&mut self) -> u32 {
        self.next_handle += 4;
        self.next_handle - 4
    }

    /// The handle that the next file opened gets: the game keeps it in its memory.
    pub fn next_handle(&self) -> u32 {
        self.next_handle
    }

    pub fn set_next_handle(&mut self, h: u32) {
        self.next_handle = h;
    }

    pub fn open(&mut self, path: &str, write: bool, create: bool) -> Option<u32> {
        let mut new = None;
        let file = if write || create {
            let mut dst = self.overlay_path(path)?;
            if !dst.exists() && !create {
                // Copy-on-write: start from the installed file, not a mod's, which may go again, or
                // from the older save a slot shows.
                let (drive, comps) = self.below_root(path);
                let older = self.slot(path).and_then(|_| self.user_file(path));
                fs::copy(older.or_else(|| self.original(drive, &comps))?, &dst).ok()?;
            }
            if create && self.slot(path).is_some() {
                let unfinished = campaign::unfinished(&dst);
                new = Some(std::mem::replace(&mut dst, unfinished));
            }
            fs::OpenOptions::new().read(true).write(true).create(create).truncate(create).open(dst).ok()?
        } else {
            File::open(self.patched(self.resolve(path)?)).ok()?
        };
        let game = (!write && !create && self.user_file(path).is_none()).then(|| self.full_name(path));
        let h = self.take_handle();
        self.files.insert(h, Open { file, new, failed: false, game });
        Some(h)
    }

    /// Text corrections applied to installed files when they are read: (file name, wrong, right),
    /// all CP1252 bytes. The corrected copy lives in the overlay; the install is never touched.
    const TEXT_FIXES: &'static [(&'static str, &'static [u8], &'static [u8])] = &[
        // Mission 1 asks for a storage with 50 food and 50 stone, not for protecting a cave.
        (
            "monde01.txt",
            b"- Proteja uma caverna.\r\n- Estoque 50 sacos de comida e\r\n50 sacos de pedras na caverna.",
            b"- Construa um armaz\xe9m.\r\n- Estoque 50 sacos de comida e\r\n50 sacos de pedras no armaz\xe9m.",
        ),
        // Mission 11 asks for 50 food and a technology; no objective checks the swamps, so the bullet goes.
        (
            "monde11.txt",
            b"- Cruzar os p\xe2ntanos.\r\n",
            b"",
        ),
        // Mission 12's summary asks to penetrate the enemy block, which no objective checks, so the bullet goes.
        (
            "monde12.txt",
            b"- Penetrar no bloco inimigo.\r\n",
            b"",
        ),
        // Mission 14 asks for 50 stone too; no objective checks it (food >= 100 only), so the stone goes.
        (
            "monde14.txt",
            b"- Produzir 50 blocos de pedras e\r\n100 sacos de comida.",
            b"- Produzir 100 sacos de comida.",
        ),
        // Mission 15 is won by one discovery and the elimination; nothing checks the clan's size.
        (
            "monde15.txt",
            b"- Expandir seu Cl\xe3.",
            b"- Desenvolver uma tecnologia.",
        ),
        // Research 103 ends "...o SCORCHER está pronto para blaze!"; the menus call the unit INCENDIÁRIO.
        (
            "events.ini",
            b"*O SCORCHER est\xe1 pronto para blaze!",
            b"*O INCENDI\xc1RIO est\xe1 pronto pra queimar!",
        ),
        // Research 109: the menus call them MECÂNICOS.
        (
            "events.ini",
            b"nossos MECHANICS, claro",
            b"nossos MEC\xc2NICOS, claro",
        ),
        // Research 106: the plural, and an English remark of the translator's (the owner's words).
        (
            "events.ini",
            b"Tornar-se um ARQUEIROS  (or thief)...*",
            b"Tornar-se um ARQUEIRO...*",
        ),
        // A technology theft that rolls well but finds nothing to steal showed no message (see
        // `patch_silent_tech_theft` in machine.rs); message 503 is that case.
        (
            "events.ini",
            b"502 = A tentativa de roubo fracassou!!!\r\n",
            b"502 = A tentativa de roubo fracassou!!!\r\n503 = O roubo n\xe3o rendeu nada: n\xe3o h\xe1 tecnologia a roubar!\r\n",
        ),
    ];

    /// The file at `host` as the game should read it: with `TEXT_FIXES` applied and, in a player's run, the
    /// texts of `texts.rs` ([`Vfs::own_texts`]), but for a mod's file: its text is what its maker wrote.
    pub fn read_path(&self, host: PathBuf) -> PathBuf {
        self.patched(host)
    }

    fn patched(&self, src: PathBuf) -> PathBuf {
        if self.mods.owns(&src) {
            return src;
        }
        let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        let fixes: Vec<_> = Self::TEXT_FIXES.iter().filter(|f| f.0 == name).collect();
        if fixes.is_empty() && !self.own_texts {
            return src;
        }
        let Ok(mut data) = fs::read(&src) else { return src };
        let mut changed = false;
        for (_, from, to) in fixes {
            if let Some(i) = data.windows(from.len()).position(|w| w == *from) {
                data.splice(i..i + from.len(), to.iter().copied());
                changed = true;
            }
        }
        if self.own_texts
            && let Some(own) = crate::texts::apply(&name, &data)
        {
            (data, changed) = (own, true);
        }
        let dir = self.overlay.join(".textfix");
        let dst = dir.join(&name);
        if !changed {
            return src;
        }
        // The settings are asked for more than a thousand times when the game starts, and writing is slow.
        let there = fs::read(&dst).is_ok_and(|old| old == data);
        if there || (fs::create_dir_all(&dir).is_ok() && fs::write(&dst, data).is_ok()) { dst } else { src }
    }

    pub fn file(&mut self, h: u32) -> Option<&mut File> {
        self.files.get_mut(&h).map(|o| &mut o.file)
    }

    /// Writes to an open file; how many bytes went.
    pub fn write(&mut self, h: u32, data: &[u8]) -> usize {
        let Some(o) = self.files.get_mut(&h) else { return 0 };
        let n = o.file.write(data).unwrap_or(0);
        o.failed |= n < data.len();
        n
    }

    /// Closes a file. A slot that was written takes its place now, unless a write failed.
    pub fn close(&mut self, h: u32) -> bool {
        let Some(Open { file, new, failed, game: _ }) = self.files.remove(&h) else { return false };
        if let Some(dst) = new {
            let unfinished = campaign::unfinished(&dst);
            let whole = !failed && file.sync_all().is_ok();
            drop(file);
            if !whole || fs::rename(&unfinished, &dst).is_err() {
                let _ = fs::remove_file(&unfinished);
                self.save_failed = true;
            } else {
                self.saved.push(dst);
            }
        }
        true
    }

    pub fn find(&self, pattern: &str) -> Find {
        let p = pattern.replace('/', "\\");
        let (dir, pat) = p.rsplit_once('\\').unwrap_or((".", &p));
        let dir = if dir.is_empty() { "\\" } else { dir };
        // The place in the list, and the file.
        let mut entries: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let (drive, mut comps) = self.below_root(dir);
        let own = if drive == 'C' { walk(&self.overlay, &comps) } else { None };
        let game = self.original(drive, &comps);
        for (d, in_game) in [(own, false), (game, true)] {
            let Some(rd) = d.and_then(|d| fs::read_dir(d).ok()) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                if pattern_match(pat.as_bytes(), name.as_bytes()) && seen.insert(name.clone()) {
                    // A mod's file takes the place of the one it stands in for.
                    comps.push(name);
                    let modded = if in_game { self.mods.get(drive, &comps) } else { None };
                    comps.pop();
                    entries.push((e.path(), modded.map_or_else(|| e.path(), Path::to_path_buf)));
                }
            }
        }
        entries.sort();
        Find { entries: entries.into_iter().map(|e| e.1).collect(), next: 0 }
    }
}

/// The path `comps` under `root`, if it is there.
pub(crate) fn walk(root: &Path, comps: &[String]) -> Option<PathBuf> {
    let mut cur = root.to_path_buf();
    for c in comps {
        cur = lookup(&cur, c)?;
    }
    Some(cur)
}

fn lookup(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dirs {
        root: PathBuf,
        vfs: Vfs,
    }

    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// install: `Maps/Level1.TXT`, `Rising.INI`; disc: `Data/Movie.AVI`; empty overlay.
    fn setup(name: &str) -> Dirs {
        let root = std::env::temp_dir().join(format!("rl-vfs-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["install/Maps", "disc/Data", "user"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::write(root.join("install/Maps/Level1.TXT"), b"one").unwrap();
        fs::write(root.join("install/Rising.INI"), b"ini").unwrap();
        fs::write(root.join("disc/Data/Movie.AVI"), b"avi").unwrap();
        let vfs = Vfs::new(root.join("install"), root.join("disc"), root.join("user"));
        Dirs { root, vfs }
    }

    #[test]
    fn wildcard_patterns() {
        assert!(pattern_match(b"*.txt", b"level1.txt"));
        assert!(pattern_match(b"LEVEL?.TXT", b"level1.txt"));
        assert!(pattern_match(b"*", b""));
        assert!(pattern_match(b"a*b*c", b"axxbyyc"));
        assert!(!pattern_match(b"*.txt", b"level1.ini"));
        assert!(!pattern_match(b"a?", b"a"));
        assert!(!pattern_match(b"abc", b"abcd"));
    }

    #[test]
    fn normalizes_paths_against_the_cwd() {
        let d = setup("norm");
        let n = |p| d.vfs.normalize(p);
        assert_eq!(n("c:\\Rising\\Maps"), ('C', vec!["Rising".into(), "Maps".into()]));
        assert_eq!(n("Maps/x.txt"), ('C', vec!["RISING".into(), "Maps".into(), "x.txt".into()]));
        assert_eq!(n("D:\\a\\.\\b\\..\\c"), ('D', vec!["a".into(), "c".into()]));
        assert_eq!(n("\\x"), ('C', vec!["x".into()]));
        assert_eq!(n("..\\x"), ('C', vec!["x".into()]));
    }

    #[test]
    fn resolves_case_insensitively_across_drives() {
        let d = setup("resolve");
        let v = &d.vfs;
        // On a case-insensitive host file system (Windows, macOS) the requested spelling already exists.
        let same = |got: Option<PathBuf>, want: &str| {
            let key = |p: &Path| p.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
            assert_eq!(got.as_deref().map(key), Some(key(&d.root.join(want))));
        };
        same(v.resolve("C:\\RISING\\maps\\LEVEL1.txt"), "install/Maps/Level1.TXT");
        same(v.resolve("rising.ini"), "install/Rising.INI");
        same(v.resolve("D:\\data\\movie.avi"), "disc/Data/Movie.AVI");
        assert_eq!(v.resolve("C:\\RISING"), Some(d.root.join("user")), "the overlay root wins when it exists");
        assert_eq!(v.resolve("C:\\nope.txt"), None);
        assert_eq!(v.resolve("E:\\x"), None);
    }

    #[test]
    fn reads_and_closes_handles() {
        let mut d = setup("read");
        let h = d.vfs.open("Rising.ini", false, false).unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(d.vfs.file(h).unwrap(), &mut s).unwrap();
        assert_eq!(s, "ini");
        assert!(d.vfs.close(h));
        assert!(!d.vfs.close(h));
        assert!(d.vfs.file(h).is_none());
        assert!(d.vfs.open("missing.ini", false, false).is_none());
        let (a, b) = (d.vfs.open("Rising.ini", false, false).unwrap(), d.vfs.open("Rising.ini", false, false).unwrap());
        assert_ne!(a, b);
    }

    #[test]
    fn writes_go_to_the_overlay_copy_on_write() {
        let mut d = setup("cow");
        let h = d.vfs.open("C:\\RISING\\Maps\\level1.txt", true, false).unwrap();
        std::io::Write::write_all(d.vfs.file(h).unwrap(), b"TWO").unwrap();
        d.vfs.close(h);
        assert_eq!(fs::read(d.root.join("install/Maps/Level1.TXT")).unwrap(), b"one", "install untouched");
        assert_eq!(
            fs::read(d.root.join("user/Maps/level1.txt")).unwrap(),
            b"TWO",
            "the overlay copy keeps the name the guest asked for"
        );
        // The overlay now wins on reads.
        let h = d.vfs.open("Maps\\Level1.TXT", false, false).unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(d.vfs.file(h).unwrap(), &mut s).unwrap();
        assert_eq!(s, "TWO");
        // The disc is read-only: no overlay path for it, and no writable open.
        assert!(d.vfs.open("D:\\Data\\Movie.AVI", true, false).is_none());
        assert!(d.vfs.open("nothing.sav", true, false).is_none(), "cannot copy a file that does not exist");
    }

    #[test]
    fn a_slot_that_lost_a_byte_does_not_take_its_place() {
        let mut d = setup("lost");
        d.vfs.slots = Some(Slots { dir: d.root.join("c"), older_saves: false });
        let h = d.vfs.open("save1.sav", true, true).unwrap();
        // A file that takes no write, though all else about it works.
        d.vfs.files.get_mut(&h).unwrap().file = File::open(d.root.join("install/Rising.INI")).unwrap();
        assert_eq!(d.vfs.write(h, b"abc"), 0);
        assert!(d.vfs.close(h) && d.vfs.save_failed);
        assert!(d.vfs.resolve("save1.sav").is_none() && !d.root.join("c/save1.sav.new").exists());
    }

    #[test]
    fn create_truncates_and_makes_directories() {
        let mut d = setup("create");
        let h = d.vfs.open("C:\\RISING\\Saves\\a.sav", true, true).unwrap();
        std::io::Write::write_all(d.vfs.file(h).unwrap(), b"first").unwrap();
        d.vfs.close(h);
        let h = d.vfs.open("saves\\A.SAV", true, true).unwrap();
        std::io::Write::write_all(d.vfs.file(h).unwrap(), b"2").unwrap();
        d.vfs.close(h);
        assert_eq!(fs::read(d.root.join("user/Saves/a.sav")).unwrap(), b"2");
        assert!(d.vfs.open("D:\\new.bin", true, true).is_none());
    }

    #[test]
    fn find_merges_overlay_and_install_without_duplicates() {
        let mut d = setup("find");
        fs::write(d.root.join("user/extra.ini"), b"x").unwrap();
        fs::write(d.root.join("user/RISING.INI"), b"override").unwrap();
        let names = |f: Find| {
            f.entries.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_ascii_lowercase()).collect::<Vec<_>>()
        };
        assert_eq!(names(d.vfs.find("C:\\RISING\\*.ini")), ["rising.ini", "extra.ini"]); // sorted by host path: RISING.INI < extra.ini
        assert_eq!(names(d.vfs.find("Maps\\level?.txt")), ["level1.txt"]);
        assert_eq!(names(d.vfs.find("D:\\Data\\*.*")), ["movie.avi"]);
        assert_eq!(names(d.vfs.find("D:\\Data\\*")), ["movie.avi"]);
        assert!(d.vfs.find("C:\\RISING\\*.zzz").entries.is_empty());
        assert_eq!(d.vfs.find("*.ini").next, 0);
        d.vfs.cwd = "C:\\RISING\\Maps".into();
        assert_eq!(names(d.vfs.find("*.txt")), ["level1.txt"]);
    }

    #[test]
    fn text_fixes_are_applied_on_read_without_touching_the_install() {
        let mut d = setup("fix");
        let original = b"Missao\r\n- Proteja uma caverna.\r\n- Estoque 50 sacos de comida e\r\n50 sacos de pedras na caverna.\r\nfim";
        fs::write(d.root.join("install/MONDE01.TXT"), original).unwrap();
        let h = d.vfs.open("monde01.txt", false, false).unwrap();
        let mut s = Vec::new();
        std::io::Read::read_to_end(d.vfs.file(h).unwrap(), &mut s).unwrap();
        let s = String::from_utf8_lossy(&s).into_owned();
        assert!(s.contains("Construa um armaz"), "{s}");
        assert!(!s.contains("caverna"));
        assert_eq!(fs::read(d.root.join("install/MONDE01.TXT")).unwrap(), original);
        // Mission 11: the swamp bullet is removed, the other two bullets stay.
        let m11 = b"Resumo:\r\n- Cruzar os p\xe2ntanos.\r\n- Produzir 50 sacos de comida.\r\n- Desenvolver uma tecnologia.\r\n";
        fs::write(d.root.join("install/MONDE11.TXT"), m11).unwrap();
        let h = d.vfs.open("monde11.txt", false, false).unwrap();
        let mut s = Vec::new();
        std::io::Read::read_to_end(d.vfs.file(h).unwrap(), &mut s).unwrap();
        assert_eq!(s, b"Resumo:\r\n- Produzir 50 sacos de comida.\r\n- Desenvolver uma tecnologia.\r\n");
        assert_eq!(fs::read(d.root.join("install/MONDE11.TXT")).unwrap(), m11);
        // Mission 12: the enemy-block bullet is removed, the other two bullets stay.
        let m12 = b"Resumo:\r\n- Penetrar no bloco inimigo.\r\n- Construir um santu\xe1rio no Nordeste.\r\n- Destruir todos os cl\xe3s inimigos.\r\n";
        fs::write(d.root.join("install/MONDE12.TXT"), m12).unwrap();
        let h = d.vfs.open("monde12.txt", false, false).unwrap();
        let mut s = Vec::new();
        std::io::Read::read_to_end(d.vfs.file(h).unwrap(), &mut s).unwrap();
        assert_eq!(
            s,
            b"Resumo:\r\n- Construir um santu\xe1rio no Nordeste.\r\n- Destruir todos os cl\xe3s inimigos.\r\n"
        );
        assert_eq!(fs::read(d.root.join("install/MONDE12.TXT")).unwrap(), m12);
        // Mission 14: the stone bullet (two lines in the file) is removed, the food bullet stays.
        let m14 =
            b"Resumo:\r\n- Resistir \xe0s criaturas.\r\n- Produzir 50 blocos de pedras e\r\n100 sacos de comida.\r\n";
        fs::write(d.root.join("install/MONDE14.TXT"), m14).unwrap();
        let h = d.vfs.open("monde14.txt", false, false).unwrap();
        let mut s = Vec::new();
        std::io::Read::read_to_end(d.vfs.file(h).unwrap(), &mut s).unwrap();
        assert_eq!(s, b"Resumo:\r\n- Resistir \xe0s criaturas.\r\n- Produzir 100 sacos de comida.\r\n");
        assert_eq!(fs::read(d.root.join("install/MONDE14.TXT")).unwrap(), m14);
        // Research 103 and 109 in EVENTS.INI: the English words are replaced, the rest is kept.
        let events: &[u8] = b"103 = O fogo: *O SCORCHER est\xe1 pronto para blaze!\r\n109 = SPEEDERS!*(com a ajuda de nossos MECHANICS, claro !)\r\n";
        fs::write(d.root.join("install/EVENTS.INI"), events).unwrap();
        let h = d.vfs.open("events.ini", false, false).unwrap();
        let mut s = Vec::new();
        std::io::Read::read_to_end(d.vfs.file(h).unwrap(), &mut s).unwrap();
        let want: &[u8] = b"103 = O fogo: *O INCENDI\xc1RIO est\xe1 pronto pra queimar!\r\n109 = SPEEDERS!*(com a ajuda de nossos MEC\xc2NICOS, claro !)\r\n";
        assert_eq!(s, want);
        assert_eq!(fs::read(d.root.join("install/EVENTS.INI")).unwrap(), events);
        // Research 106, the same way.
        let events = b"106 = Tornar-se um ARQUEIROS  (or thief)...*...o treinamento agora\r\n107 = O treino\r\n";
        fs::write(d.root.join("install/EVENTS.INI"), events).unwrap();
        let h = d.vfs.open("events.ini", false, false).unwrap();
        let mut s = Vec::new();
        std::io::Read::read_to_end(d.vfs.file(h).unwrap(), &mut s).unwrap();
        assert_eq!(s, b"106 = Tornar-se um ARQUEIRO...*...o treinamento agora\r\n107 = O treino\r\n");
        // The owner's texts are for a player's run only.
        let read = |v: &mut Vfs| {
            let mut s = Vec::new();
            let h = v.open("events.ini", false, false).unwrap();
            std::io::Read::read_to_end(v.file(h).unwrap(), &mut s).unwrap();
            String::from_utf8_lossy(&s).into_owned()
        };
        fs::write(d.root.join("install/EVENTS.INI"), b"[TEXTE]\r\n102 = Antes\r\n").unwrap();
        assert!(read(&mut d.vfs).contains("Antes"));
        d.vfs.own_texts = true;
        assert!(read(&mut d.vfs).contains("102=Nosso poder de luta aumentou"));
        // A file with no matching text is read straight from the install.
        fs::write(d.root.join("install/monde02.txt"), b"nothing to fix").unwrap();
        assert_eq!(d.vfs.patched(d.root.join("install/monde02.txt")), d.root.join("install/monde02.txt"));
        fs::write(d.root.join("install/other.txt"), b"x").unwrap();
        assert_eq!(d.vfs.patched(d.root.join("install/other.txt")), d.root.join("install/other.txt"));
    }
}
