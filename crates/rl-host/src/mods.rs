//! The player's mod folder (F29, `docs/MODS.md`): loose files, in the game's own formats, that the
//! game reads instead of the installed ones.
//!
//! The folder is read once, before the game starts ([`Mods::scan`]), and gives a table from the
//! game's file names to the mods' files. The game's own requests are looked up in that table only,
//! so nothing the game asks for can lead out of the folder. Mods come from anywhere, so a file
//! gets into the table only if it is a plain file, stands in for one the game has, is not among
//! [`NEVER`], and has the shape the game's loaders rely on ([`check`]).

use rl_assets::{cmp::SpriteArchive, eta, lzs, pie};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// The folder of mods in the user directory.
pub const FOLDER: &str = "mods";
/// What a mod's folder ends in when the player turned it off.
const OFF: &str = ".off";

/// Installed files that a mod cannot stand in for: the program, which the host reads itself, and
/// files the game never opens. Saved games are refused by their extension.
const NEVER: [&str; 4] = ["RISING.EXE", "RISING.SBL", "README.TXT", "MANUAL.TXT"];

/// The forms a track of CD music may have, the preferred one first.
pub const TRACK_FORMS: [&str; 3] = ["flac", "ogg", "raw"];

/// The largest file taken, in bytes: a movie or a music track, and any other file.
const MAX_MEDIA: u64 = 512 << 20;
const MAX_DATA: u64 = 32 << 20;

/// The game's records in a map file: places in the building and unit tables, and terrain tiles.
const MAP_RECORDS: u16 = 800;

/// The files that mods replace.
#[derive(Debug, Default)]
pub struct Mods {
    /// By drive and path from its root, in capitals (`('C', "GRAPHICS\\BLOCS.CMP")`).
    files: BTreeMap<(char, String), Entry>,
}

#[derive(Debug)]
struct Entry {
    path: PathBuf,
    /// The name of the mod.
    from: String,
}

/// The folders of the game and of the player.
pub struct Roots<'a> {
    pub overlay: &'a Path,
    pub install: &'a Path,
    pub disc: &'a Path,
}

fn key(drive: char, comps: &[impl AsRef<str>]) -> (char, String) {
    let names: Vec<String> = comps.iter().map(|c| c.as_ref().to_ascii_uppercase()).collect();
    (drive, names.join("\\"))
}

/// The name without extension of a track of CD music, in whatever form; `name` in capitals.
fn track(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    let form = TRACK_FORMS.iter().any(|f| f.eq_ignore_ascii_case(ext));
    (form && matches!(stem, "TRACK02" | "TRACK03")).then_some(stem)
}

impl Mods {
    /// Reads the folder `dir`: a folder for each mod, in alphabetical order (capitals do not
    /// count), a later one's file before an earlier one's. Also gives what to tell the player.
    pub fn scan(dir: &Path, roots: &Roots) -> (Mods, Vec<String>) {
        let mut s = Scan { roots, mods: Mods::default(), log: Vec::new() };
        let mut names = Vec::new();
        match fs::read_dir(dir) {
            Ok(rd) => {
                for e in rd.flatten() {
                    let shown = e.file_name().to_string_lossy().into_owned();
                    let folder = e.file_type().is_ok_and(|t| t.is_dir());
                    match e.file_name().into_string() {
                        Ok(n) if folder && n.to_ascii_lowercase().ends_with(OFF) => s.log.push(format!("{n:?} is off")),
                        Ok(n) if folder => names.push(n),
                        _ => s.skip(&shown, "only folders are mods (no links, no archives)"),
                    }
                }
            }
            Err(e) => s.log.push(format!("cannot read {}: {e}", dir.display())),
        }
        names.sort_by_key(|n| (n.to_lowercase(), n.clone()));
        for n in &names {
            s.folder(n, &dir.join(n), &mut Vec::new());
        }
        s.match_sound_banks();
        let Scan { mods, mut log, .. } = s;
        for ((_, name), e) in &mods.files {
            log.push(format!("{name} from {:?}", e.from));
        }
        (mods, log)
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The mod's file for the path `comps` from the root of `drive` (`C:` is the game's folder).
    pub fn get(&self, drive: char, comps: &[impl AsRef<str>]) -> Option<&Path> {
        if self.files.is_empty() {
            return None;
        }
        self.files.get(&key(drive, comps)).map(|e| e.path.as_path())
    }

    /// Whether `path`, as [`Mods::get`] gave it, is a mod's file.
    pub fn owns(&self, path: &Path) -> bool {
        self.files.values().any(|e| e.path == path)
    }

    /// Every replaced file, in a fixed order: its name in the game and the file.
    pub fn files(&self) -> impl Iterator<Item = (String, &Path)> {
        self.files.iter().map(|((d, n), e)| (format!("{d}:\\{n}"), e.path.as_path()))
    }
}

struct Scan<'a> {
    roots: &'a Roots<'a>,
    mods: Mods,
    log: Vec<String>,
}

impl Scan<'_> {
    /// Names come from the mod, so they are written escaped.
    fn skip(&mut self, name: &str, why: &str) {
        self.log.push(format!("NOT USED: {name:?}: {why}"));
    }

    /// Takes the files of the mod `from` in its folder `dir`, `at` levels down. It goes no deeper
    /// than the game's own folders do.
    fn folder(&mut self, from: &str, dir: &Path, at: &mut Vec<String>) {
        let mut entries: Vec<_> = match fs::read_dir(dir) {
            Ok(rd) => rd.flatten().collect(),
            Err(e) => return self.skip(&format!("{from}/{}", at.join("/")), &e.to_string()),
        };
        entries.sort_by_key(fs::DirEntry::file_name);
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            at.push(name.clone());
            let shown = format!("{from}/{}", at.join("/"));
            let result = match e.file_type() {
                // A link could show the game any file of the computer.
                Ok(t) if t.is_symlink() => Err("links are not followed".to_string()),
                Ok(_) if name.contains(['\\', '/', ':']) || e.file_name().to_str().is_none() => {
                    Err("not a name the game can ask for".to_string())
                }
                Ok(t) if t.is_dir() => {
                    if at.len() == 1 && name.eq_ignore_ascii_case("INSTALHD") {
                        Err("put what is in INSTALHD at the top of the mod's folder".to_string())
                    } else if self.originals(at).iter().any(|(_, p)| p.is_dir()) {
                        self.folder(from, &e.path(), at);
                        Ok(())
                    } else {
                        Err("the game has no such folder".to_string())
                    }
                }
                Ok(t) if t.is_file() => self.file(from, e.path(), at),
                Ok(_) => Err("not a file".to_string()),
                Err(e) => Err(e.to_string()),
            };
            if let Err(why) = result {
                self.skip(&shown, &why);
            }
            at.pop();
        }
    }

    /// What the game has at `comps`, on its drives.
    fn originals(&self, comps: &[String]) -> Vec<(char, PathBuf)> {
        let find = |root: &Path, comps: &[String]| crate::vfs::walk(root, comps);
        let mut v = Vec::new();
        v.extend(find(self.roots.install, comps).map(|p| ('C', p)));
        let on_disc = find(self.roots.disc, comps).or_else(|| {
            // Music in another form than the disc's.
            let [name] = comps else { return None };
            let upper = name.to_ascii_uppercase();
            let stem = track(&upper)?;
            TRACK_FORMS.iter().find_map(|f| find(self.roots.disc, &[format!("{stem}.{f}")]))
        });
        v.extend(on_disc.map(|p| ('D', p)));
        v
    }

    fn file(&mut self, from: &str, path: PathBuf, comps: &[String]) -> Result<(), String> {
        let name = comps.last().map(|n| n.to_ascii_uppercase()).unwrap_or_default();
        if name.ends_with(".SAV") {
            return Err("a mod cannot bring saved games".into());
        }
        let originals: Vec<_> = self.originals(comps).into_iter().filter(|(_, p)| p.is_file()).collect();
        if originals.is_empty() {
            return Err("the game has no such file".into());
        }
        if NEVER.contains(&name.as_str()) {
            return Err("this file cannot be replaced".into());
        }
        if originals[0].0 == 'C' && crate::vfs::walk(self.roots.overlay, comps).is_some() {
            return Err("the user folder has its own, which goes first".into());
        }
        check(&name, &path, &originals[0].1)?;
        for (drive, _) in originals {
            if let Some(stem) = track(&name) {
                // Of a track in several forms, the last mod's.
                self.mods.files.retain(|(d, n), _| *d != drive || *n == name || track(n) != Some(stem));
            }
            let k = key(drive, comps);
            let line = format!("{}: {from:?} goes before ", k.1);
            if let Some(old) = self.mods.files.insert(k, Entry { path: path.clone(), from: from.into() }) {
                self.log.push(format!("{line}{:?}", old.from));
            }
        }
        Ok(())
    }

    /// A sound bank is two files, and the `.HED` holds the size of the `.SND`: a pair that does
    /// not fit is left out, both files of it.
    fn match_sound_banks(&mut self) {
        for bank in ["A", "B", "P"] {
            let halves = ["HED", "SND"].map(|e| ["SOUND".to_string(), format!("{bank}.{e}")]);
            if halves.iter().all(|h| self.mods.get('C', h).is_none()) {
                continue;
            }
            let [hed, snd] = halves.each_ref().map(|h| {
                self.mods.get('C', h).map(Path::to_path_buf).or_else(|| crate::vfs::walk(self.roots.install, h))
            });
            let said = hed.and_then(|p| fs::read(p).ok()).and_then(|d| u32_at(&d, 8));
            let size = snd.and_then(|p| fs::metadata(p).ok()).map(|m| m.len());
            if said.map(u64::from) != size {
                self.mods.files.retain(|k, _| halves.iter().all(|h| *k != key('C', h)));
                self.skip(&format!("SOUND/{bank}"), "its .HED and .SND files do not belong together");
            }
        }
    }
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// Whether the mod's file at `path` can stand in for the game's `original`, both called `name`.
/// The original's loaders trust their files, so what they would write out of bounds, or not
/// notice, is caught here where that is cheap. Text files, rules and the frames of `.FLC` movies are not looked into.
fn check(name: &str, path: &Path, original: &Path) -> Result<(), String> {
    let ext = name.rsplit_once('.').map_or("", |x| x.1);
    let len = |p: &Path| fs::metadata(p).map(|m| m.len()).map_err(|e| e.to_string());
    let media = matches!(ext, "AVI" | "FLC" | "RAW" | "FLAC" | "OGG");
    let size = len(path)?;
    if size == 0 {
        return Err("the file is empty".into());
    }
    if size > if media { MAX_MEDIA } else { MAX_DATA } {
        return Err("the file is too large".into());
    }
    if media {
        let (new, old) = (head(path)?, head(original)?);
        return match ext {
            "AVI" if !new.starts_with(b"RIFF") || new.get(8..12) != Some(b"AVI ") => Err("not an AVI movie".into()),
            // The size of the picture too: the game shows all of them in one place.
            "FLC" if new.len() < 128 || u16_at(&new, 4) != Some(0xaf12) => Err("not an FLC movie".into()),
            "FLC" if new[8..12] != old[8..12] => Err("the movie has another width or height than the game's".into()),
            "FLAC" if !new.starts_with(b"fLaC") => Err("not a FLAC file".into()),
            "OGG" if !new.starts_with(b"OggS") => Err("not an Ogg file".into()),
            _ => Ok(()),
        };
    }
    if matches!(ext, "COL" | "MAP" | "FNT") && size != len(original)? {
        return Err("a table of another size than the game's".into());
    }
    let read = |p: &Path| fs::read(p).map_err(|e| e.to_string());
    let bad = |e: rl_assets::Error| format!("broken file: {e}");
    match ext {
        "CMP" => sprites(name, &SpriteArchive::parse(&read(path)?).map_err(bad)?, original),
        "PIE" | "LZS" => {
            let (d, at) = (read(path)?, if ext == "PIE" { 3 } else { 4 });
            if d.get(at..at + 4) != head(original)?.get(at..at + 4) {
                return Err("the picture has another width or height than the game's".into());
            }
            (if ext == "PIE" { pie::parse(&d) } else { lzs::parse(&d) }).map(drop).map_err(bad)
        }
        "ETA" | "NET" => map(&read(path)?, original),
        "HED" => {
            let d = read(path)?;
            let whole = u32_at(&d, 4).is_some_and(|n| n as usize == d.len() - 16);
            (d.starts_with(b"ABCD") && whole).then_some(()).ok_or_else(|| "broken file: sound bank header".into())
        }
        "RUL" => script(&read(path)?).ok_or_else(|| "broken file: computer players' script".into()),
        "WAV" if !read(path)?.starts_with(b"RIFF") => Err("not a WAV file".into()),
        _ => Ok(()),
    }
}

/// The first bytes of a file.
fn head(p: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut d = Vec::new();
    fs::File::open(p).and_then(|f| f.take(128).read_to_end(&mut d)).map_err(|e| e.to_string())?;
    Ok(d)
}

/// The game counts the sprites of all its archives in one row, so each archive must keep its number.
fn sprites(name: &str, new: &SpriteArchive, original: &Path) -> Result<(), String> {
    let old = fs::read(original).map_err(|e| e.to_string())?;
    let count = u16_at(&old, 0).unwrap_or(0) as usize;
    if new.sprites.len() != count {
        return Err(format!("{} sprites, but the game needs {count}", new.sprites.len()));
    }
    for (i, s) in new.sprites.iter().enumerate() {
        if name == "BLOCS.CMP" && (s.width, s.height) != (32, 32) {
            return Err(format!("sprite {i}: a terrain tile is 32 by 32"));
        }
        if s.width > 1024 || s.height > 1024 {
            return Err(format!("sprite {i} is too large"));
        }
        s.decode().map_err(|e| format!("broken file: sprite {i}: {e}"))?;
    }
    Ok(())
}

/// A map's records go straight into the game's tables, at the place each one names.
fn map(d: &[u8], original: &Path) -> Result<(), String> {
    let new = eta::Map::parse(d).map_err(|e| format!("broken file: {e}"))?;
    let old = fs::read(original).map_err(|e| e.to_string())?;
    // `count, size, count x (place, size bytes)`, twice.
    let table = |d: &[u8], at: usize| Some((u16_at(d, at)?, u16_at(d, at + 2)?));
    let units = |d: &[u8]| {
        let (n, size) = table(d, 0x50030)?;
        table(d, 0x50034 + n as usize * (2 + size as usize))
    };
    let sizes = |d: &[u8]| Some((table(d, 0x50030)?.1, units(d)?.1));
    if sizes(d) != sizes(&old) {
        return Err("broken file: records of another size than the game's".into());
    }
    let mut places = new.buildings.iter().map(|b| b.slot).chain(new.units.iter().map(|u| u.id));
    if places.any(|p| p >= MAP_RECORDS) {
        return Err("broken file: a unit or building outside the game's tables".into());
    }
    Ok(())
}

/// What `ai::saveload::load_script` asks of `RISING.RUL`; the game would go on without a script.
fn script(d: &[u8]) -> Option<()> {
    let (strings, nodes, entries) = (u32_at(d, 8)? as usize, u16_at(d, 12)? as usize, u16_at(d, 14)? as usize);
    let len = 16 + nodes * 0x14 + entries * 2 + strings;
    (d.starts_with(b"RULE") && nodes <= 0x4b0 && entries <= 0x40 && d.len() >= len).then_some(())
}

#[cfg(test)]
#[path = "mods_tests.rs"]
mod tests;
