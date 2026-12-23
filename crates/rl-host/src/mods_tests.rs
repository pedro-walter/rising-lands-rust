use super::*;
use crate::vfs::Vfs;

/// A folder with `install`, `disc`, `user` and `mods`.
struct Dirs {
    root: PathBuf,
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Dirs {
    fn new(name: &str) -> Dirs {
        let root = std::env::temp_dir().join(format!("rl-mods-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["install", "disc", "user", "mods"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        Dirs { root }
    }

    fn put(&self, path: &str, data: impl AsRef<[u8]>) {
        let p = self.root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    /// The files with the mods taken in, and what the log says.
    fn load(&self) -> (Vfs, String) {
        let r = |d: &str| self.root.join(d);
        let mut v = Vfs::new(r("install"), r("disc"), r("user"));
        let log = v.load_mods(&r("mods"));
        (v, log.join("\n"))
    }
}

fn read(v: &mut Vfs, path: &str) -> Option<String> {
    let h = v.open(path, false, false)?;
    let mut d = Vec::new();
    std::io::Read::read_to_end(v.file(h).unwrap(), &mut d).unwrap();
    v.close(h);
    Some(String::from_utf8_lossy(&d).into_owned())
}

#[test]
fn a_mods_file_is_read_instead_of_the_installed_one_on_both_drives() {
    let d = Dirs::new("drives");
    d.put("install/RISING.INI", "game");
    d.put("install/TEXTES.TXT", "texts");
    d.put("disc/WORLD/monde03.txt", "mission");
    d.put("mods/One/rising.ini", "mod");
    d.put("mods/One/World/Monde03.TXT", "mod mission");
    let (mut v, log) = d.load();
    assert_eq!(read(&mut v, "C:\\RISING\\Rising.ini").unwrap(), "mod");
    assert_eq!(read(&mut v, "rising.INI").unwrap(), "mod");
    assert_eq!(read(&mut v, "D:\\WORLD\\MONDE03.txt").unwrap(), "mod mission");
    assert_eq!(read(&mut v, "textes.txt").unwrap(), "texts");
    assert_eq!(read(&mut v, "C:\\RISING\\WORLD\\monde03.txt"), None, "only on the drive that has it");
    assert_eq!(log, "RISING.INI from \"One\"\nWORLD\\MONDE03.TXT from \"One\"");
    let mut ini = crate::ini::IniCache::default();
    d.put("mods/One/rising.ini", "[A]\nb=2");
    assert_eq!(ini.value(&v, "rising.ini", "a", "b").as_deref(), Some("2"));
    let names: Vec<_> = v.mods.files().map(|f| f.0).collect();
    assert_eq!(names, ["C:\\RISING.INI", "D:\\WORLD\\MONDE03.TXT"]);
}

#[test]
fn without_mods_nothing_changes() {
    let d = Dirs::new("none");
    d.put("install/RISING.INI", "game");
    let (mut v, log) = d.load();
    assert!(v.mods.is_empty() && log.is_empty());
    assert_eq!(read(&mut v, "rising.ini").unwrap(), "game");
    fs::remove_dir(d.root.join("mods")).unwrap();
    let (v, log) = d.load();
    assert!(v.mods.is_empty() && log.starts_with("cannot read"), "{log}");
}

#[test]
fn the_later_mod_in_the_alphabet_wins_and_one_can_be_off() {
    let d = Dirs::new("order");
    d.put("install/RISING.INI", "game");
    d.put("install/TEXTES.TXT", "game");
    for m in ["b", "A", "C", "z.off", "Y.OFF"] {
        d.put(&format!("mods/{m}/RISING.INI"), m);
    }
    d.put("mods/A/TEXTES.TXT", "A");
    d.put("mods/RISING.INI", "loose");
    let (mut v, log) = d.load();
    assert_eq!(read(&mut v, "rising.ini").unwrap(), "C");
    assert_eq!(read(&mut v, "textes.txt").unwrap(), "A", "a file only the first one has");
    assert!(log.contains("RISING.INI: \"b\" goes before \"A\"\nRISING.INI: \"C\" goes before \"b\""), "{log}");
    assert!(log.contains("\"z.off\" is off") && log.contains("\"Y.OFF\" is off"), "{log}");
    assert!(log.contains("NOT USED: \"RISING.INI\": only folders"), "{log}");
}

#[test]
fn the_players_own_files_go_first_and_a_mod_brings_no_saves_or_options() {
    let d = Dirs::new("own");
    for f in ["RISING.INI", "SAVE1.SAV", "RISING.EXE", "README.TXT"] {
        d.put(&format!("install/{f}"), "game");
    }
    d.put("user/rising.ini", "mine");
    d.put("user/save2.sav", "my game");
    for f in ["RISING.INI", "save1.sav", "save2.sav", "save3.SAV", "options.txt", "RISING.EXE", "readme.txt"] {
        d.put(&format!("mods/m/{f}"), "mod");
    }
    let (mut v, log) = d.load();
    assert!(v.mods.is_empty(), "{log}");
    assert_eq!(read(&mut v, "rising.ini").unwrap(), "mine");
    assert_eq!(read(&mut v, "save1.sav").unwrap(), "game");
    assert_eq!(read(&mut v, "save2.sav").unwrap(), "my game");
    assert_eq!(read(&mut v, "save3.sav"), None);
    for (f, why) in [
        ("RISING.INI", "the user folder has its own"),
        ("save2.sav", "a mod cannot bring saved games"),
        ("save3.SAV", "a mod cannot bring saved games"),
        ("options.txt", "the game has no such file"),
        ("RISING.EXE", "this file cannot be replaced"),
        ("readme.txt", "this file cannot be replaced"),
    ] {
        assert!(log.contains(&format!("NOT USED: \"m/{f}\": {why}")), "{f}: {log}");
    }
    // A file of the player's that comes later goes first as well.
    let d = Dirs::new("own-later");
    d.put("install/RISING.INI", "game");
    d.put("mods/m/RISING.INI", "mod");
    let (mut v, _) = d.load();
    d.put("user/RISING.INI", "mine");
    assert_eq!(read(&mut v, "rising.ini").unwrap(), "mine");
}

#[test]
fn the_game_writes_and_deletes_no_file_of_a_mod() {
    let d = Dirs::new("write");
    d.put("install/RISING.INI", "game");
    // As the player has it: the mods in the user directory.
    d.put("user/mods/m/RISING.INI", "mod");
    let (mut v, _) = d.load();
    v.load_mods(&d.root.join("user/mods"));
    assert_eq!(read(&mut v, "rising.ini").unwrap(), "mod");
    assert_eq!(v.user_file("rising.ini"), None, "so there is nothing to delete");
    let h = v.open("rising.ini", true, false).unwrap();
    std::io::Write::write_all(v.file(h).unwrap(), b"G").unwrap();
    v.close(h);
    assert_eq!(fs::read(d.root.join("user/mods/m/RISING.INI")).unwrap(), b"mod");
    assert_eq!(fs::read(d.root.join("install/RISING.INI")).unwrap(), b"game");
    assert_eq!(read(&mut v, "rising.ini").unwrap(), "Game", "a copy of the installed file");
}

#[test]
fn a_mods_text_is_read_as_it_is() {
    let d = Dirs::new("text");
    let wrong = b"- Cruzar os p\xe2ntanos.\r\nend";
    d.put("disc/WORLD/MONDE11.TXT", wrong);
    assert_eq!(read(&mut d.load().0, "D:\\WORLD\\monde11.txt").unwrap(), "end", "the game's own is corrected");
    d.put("mods/m/WORLD/MONDE11.TXT", wrong);
    let (mut v, _) = d.load();
    assert_eq!(read(&mut v, "D:\\WORLD\\monde11.txt").unwrap(), String::from_utf8_lossy(wrong));
    let p = v.resolve("D:\\WORLD\\monde11.txt").unwrap();
    assert_eq!(v.read_path(p.clone()), p);
}

#[test]
fn nothing_outside_the_mod_can_be_reached() {
    let d = Dirs::new("escape");
    d.put("install/RISING.INI", "game");
    d.put("install/GRAPHICS/T.TXT", "game");
    d.put("mods/m/RISING.INI", "mod");
    d.put("secret/T.TXT", "secret");
    let (mut v, _) = d.load();
    for p in [
        "..\\mods\\m\\RISING.INI",
        "C:\\RISING\\..\\..\\secret\\T.TXT",
        "/secret/T.TXT",
        "GRAPHICS\\..\\..\\secret\\T.TXT",
    ] {
        assert_eq!(read(&mut v, p), None, "{p}");
    }
    assert_eq!(read(&mut v, "GRAPHICS\\..\\..\\rising.ini").unwrap(), "mod", "the root of the drive is the end");
}

// Other systems do not take these names.
#[cfg(target_os = "linux")]
#[test]
fn links_and_odd_names_are_refused() {
    use std::os::unix::{ffi::OsStrExt, fs::symlink, net::UnixListener};
    let d = Dirs::new("links");
    for f in ["RISING.INI", "TEXTES.TXT", "GRAPHICS/T.TXT", "WORLD/U.TXT"] {
        d.put(&format!("install/{f}"), "game");
    }
    d.put("secret/T.TXT", "secret");
    d.put("secret/RISING.INI", "secret");
    d.put("mods/m/x", "");
    let m = d.root.join("mods/m");
    symlink(d.root.join("secret/T.TXT"), m.join("RISING.INI")).unwrap();
    symlink(d.root.join("secret"), m.join("GRAPHICS")).unwrap();
    symlink(d.root.join("secret"), d.root.join("mods/n")).unwrap();
    let _socket = UnixListener::bind(m.join("TEXTES.TXT")).unwrap();
    d.put("mods/m/WORLD\\U.TXT", "x");
    d.put("mods/m/\x1b[31m", "x");
    fs::write(m.join(std::ffi::OsStr::from_bytes(b"\xff.TXT")), "x").unwrap();
    let (mut v, log) = d.load();
    assert!(v.mods.is_empty(), "{log}");
    assert_eq!(read(&mut v, "rising.ini").unwrap(), "game");
    assert_eq!(read(&mut v, "graphics\\t.txt").unwrap(), "game");
    for (f, why) in [
        ("m/RISING.INI", "links are not followed"),
        ("m/GRAPHICS", "links are not followed"),
        ("n", "only folders are mods"),
        ("m/TEXTES.TXT", "not a file"),
        ("m/WORLD\\\\U.TXT", "not a name the game can ask for"),
        ("m/\u{fffd}.TXT", "not a name the game can ask for"),
        ("m/\\u{1b}[31m", "the game has no such file"),
    ] {
        assert!(log.contains(&format!("NOT USED: \"{f}\": {why}")), "{f}: {log}");
    }
}

#[test]
fn folders_the_game_does_not_have_are_not_entered() {
    let d = Dirs::new("folders");
    d.put("install/RISING.INI", "game");
    d.put("disc/INSTALHD/RISING.INI", "game");
    d.put("mods/m/m/RISING.INI", "one level too deep");
    d.put("mods/m/InstalHD/RISING.INI", "as on the disc");
    let (v, log) = d.load();
    assert!(v.mods.is_empty());
    assert!(log.contains("NOT USED: \"m/m\": the game has no such folder"), "{log}");
    assert!(log.contains("NOT USED: \"m/InstalHD\": put what is in INSTALHD at the top"), "{log}");
}

#[test]
fn a_list_of_files_shows_the_mods_file_in_the_place_of_the_games() {
    let d = Dirs::new("find");
    for f in ["A", "B", "C"] {
        d.put(&format!("install/MAPS/{f}.TXT"), "1");
    }
    d.put("mods/m/maps/b.txt", "four");
    d.put("mods/m/maps/NEW.TXT", "x");
    let (v, _) = d.load();
    let found = v.find("C:\\RISING\\MAPS\\*.txt").entries;
    let sizes: Vec<_> = found.iter().map(|p| fs::metadata(p).unwrap().len()).collect();
    assert_eq!(sizes, [1, 4, 1]);
    d.put("user/MAPS/B.TXT", "mine!");
    let found = v.find("MAPS\\B.*").entries;
    assert_eq!(found, [d.root.join("user/MAPS/B.TXT")]);
}

#[test]
fn a_music_track_may_come_in_another_form() {
    let d = Dirs::new("tracks");
    d.put("disc/track02.flac", "fLaC");
    d.put("disc/track03.raw", "game");
    d.put("mods/a/TRACK02.RAW", "a");
    d.put("mods/a/track03.ogg", "OggS");
    d.put("mods/b/track02.ogg", "OggS");
    d.put("mods/b/track04.raw", "x");
    let (v, log) = d.load();
    let names: Vec<_> = v.mods.files().map(|f| f.0).collect();
    assert_eq!(names, ["D:\\TRACK02.OGG", "D:\\TRACK03.OGG"], "one form of each: {log}");
    assert_eq!(v.mods.get('D', &["track02.ogg"]), Some(d.root.join("mods/b/track02.ogg").as_path()));
}

/// `count, (w, h, size, tokens)..`: opaque sprites.
fn cmp(sizes: &[(u16, u16)]) -> Vec<u8> {
    let mut d = (sizes.len() as u16).to_le_bytes().to_vec();
    for &(w, h) in sizes {
        let mut data = Vec::new();
        for _ in 0..w as usize * h as usize {
            data.extend([0xff, 7]);
        }
        d.extend([w.to_le_bytes(), h.to_le_bytes()].concat());
        d.extend((data.len() as u32).to_le_bytes());
        d.extend(data);
    }
    d
}

/// A PIE screen of one colour.
fn pie_file(w: u16, h: u16) -> Vec<u8> {
    let mut d = b"Pie".to_vec();
    d.extend([w.to_le_bytes(), h.to_le_bytes(), 256u16.to_le_bytes()].concat());
    d.extend([0; 768]);
    for _ in 0..w as usize * h as usize {
        d.extend([0, 5]);
    }
    d
}

/// A map with one building and one unit at the places given.
fn eta_file(building: u16, unit: u16, unit_size: u16) -> Vec<u8> {
    let mut d = vec![0u8; 0x50030];
    d[..4].copy_from_slice(b"V0.3");
    d[0x5001c] = 10;
    d[0x5001e] = 10;
    for (place, size) in [(building, 20u16), (unit, unit_size)] {
        d.extend([1u16.to_le_bytes(), size.to_le_bytes(), place.to_le_bytes()].concat());
        d.extend(vec![0; size as usize]);
    }
    d
}

fn rul(nodes: u16, entries: u16, strings: u32, len: usize) -> Vec<u8> {
    let mut d = b"RULE\0\0\0\0".to_vec();
    d.extend(strings.to_le_bytes());
    d.extend([nodes.to_le_bytes(), entries.to_le_bytes()].concat());
    d.resize(len, 0);
    d
}

fn flc(magic: u16, width: u8) -> Vec<u8> {
    let mut d = vec![0; 128];
    d[4..6].copy_from_slice(&magic.to_le_bytes());
    d[8] = width;
    d
}

#[test]
fn a_file_that_would_break_the_game_is_left_out_with_its_reason() {
    let d = Dirs::new("check");
    let mut bad_sprite = cmp(&[(32, 32), (32, 32)]);
    let n = bad_sprite.len();
    bad_sprite[n - 2] = 0x7f;
    // (the game's name, its file, [(a mod's file, why it is left out)]).
    type Case = (&'static str, Vec<u8>, Vec<(Vec<u8>, &'static str)>);
    let cases: Vec<Case> = vec![
        (
            "GRAPHICS/BLOCS.CMP",
            cmp(&[(32, 32), (32, 32)]),
            vec![
                (cmp(&[(32, 32), (32, 32)]), ""),
                (vec![], "the file is empty"),
                (b"nonsense".to_vec(), "broken file"),
                (cmp(&[(32, 32)]), "1 sprites, but the game needs 2"),
                (cmp(&[(32, 32), (32, 31)]), "sprite 1: a terrain tile is 32 by 32"),
                (bad_sprite, "broken file: sprite 1"),
            ],
        ),
        ("GRAPHICS/MENU.CMP", cmp(&[(1, 1)]), vec![(cmp(&[(2, 3)]), ""), (cmp(&[(1025, 1)]), "sprite 0 is too large")]),
        (
            "TITRE.PIE",
            pie_file(4, 2),
            vec![
                (pie_file(4, 2), ""),
                (pie_file(2, 4), "another width or height"),
                (pie_file(4, 2)[..780].to_vec(), "broken file"),
            ],
        ),
        ("CHARGE.LZS", b"LZSS\x04\0\x02\0".to_vec(), vec![(b"LZSS\x04\0\x02\0CMAP".to_vec(), "broken file")]),
        (
            "WORLD/MONDE01.ETA",
            eta_file(1, 1, 30),
            vec![
                (eta_file(799, 799, 30), ""),
                (eta_file(1, 1, 31), "records of another size"),
                (eta_file(800, 1, 30), "outside the game's tables"),
                (eta_file(1, 800, 30), "outside the game's tables"),
                (vec![0; 100], "broken file"),
            ],
        ),
        ("COULEUR.MAP", vec![1; 9], vec![(vec![2; 9], ""), (vec![2; 10], "a table of another size")]),
        (
            "RISING.RUL",
            rul(5, 2, 9, 200),
            vec![
                (rul(5, 2, 9, 16 + 100 + 4 + 9), ""),
                (rul(5, 2, 9, 16 + 100 + 4 + 8), "computer players' script"),
                (rul(0x4b1, 2, 9, 99_999), "computer players' script"),
                (rul(5, 0x41, 9, 99_999), "computer players' script"),
                (b"RULE".to_vec(), "computer players' script"),
            ],
        ),
        (
            "EVENTS/SUN.FLC",
            flc(0xaf12, 9),
            vec![
                (flc(0xaf12, 9), ""),
                (flc(0xaf12, 8), "the movie has another width"),
                (flc(0xaf11, 9), "not an FLC movie"),
                (b"x".to_vec(), "not an FLC movie"),
            ],
        ),
        (
            "EVENTS/INTROFR.AVI",
            b"x".to_vec(),
            vec![(b"RIFF....AVI ".to_vec(), ""), (b"RIFF....WAVE".to_vec(), "not an AVI")],
        ),
        ("TICKONE.WAV", b"x".to_vec(), vec![(b"RIFF".to_vec(), ""), (b"x".to_vec(), "not a WAV")]),
        ("TRACK02.OGG", b"x".to_vec(), vec![(b"OggS".to_vec(), ""), (b"x".to_vec(), "not an Ogg")]),
        ("TRACK03.FLAC", b"x".to_vec(), vec![(b"fLaC".to_vec(), ""), (b"x".to_vec(), "not a FLAC")]),
    ];
    for (name, original, files) in cases {
        d.put(&format!("disc/{name}"), original);
        for (i, (file, why)) in files.into_iter().enumerate() {
            d.put(&format!("mods/m/{name}"), file);
            let (v, log) = d.load();
            assert_eq!(v.mods.is_empty(), !why.is_empty(), "{name} {i}: {log}");
            if !why.is_empty() {
                assert!(log.contains(&format!("NOT USED: \"m/{name}\": ")) && log.contains(why), "{name} {i}: {log}");
            }
        }
        fs::remove_dir_all(d.root.join("mods/m")).unwrap();
    }
}

#[test]
fn a_file_too_large_is_not_read() {
    let d = Dirs::new("large");
    d.put("install/TEXTES.TXT", "game");
    d.put("mods/m/TEXTES.TXT", "x");
    let f = fs::OpenOptions::new().write(true).open(d.root.join("mods/m/TEXTES.TXT")).unwrap();
    f.set_len(MAX_DATA).unwrap();
    assert!(!d.load().0.mods.is_empty());
    f.set_len(MAX_DATA + 1).unwrap();
    let (v, log) = d.load();
    assert!(v.mods.is_empty() && log.contains("the file is too large"), "{log}");
}

#[test]
fn the_two_files_of_a_sound_bank_must_fit() {
    let d = Dirs::new("bank");
    let hed = |snd: u32| [&b"ABCD"[..], &4u32.to_le_bytes(), &snd.to_le_bytes(), &[0; 4], &[9; 4]].concat();
    d.put("install/sound/A.HED", hed(3));
    d.put("install/sound/A.SND", "123");
    d.put("mods/m/SOUND/a.snd", "456");
    assert_eq!(d.load().0.mods.files().count(), 1, "the same size as the game's");
    d.put("mods/m/SOUND/a.snd", "4567");
    let (v, log) = d.load();
    assert!(v.mods.is_empty() && log.contains("NOT USED: \"SOUND/A\": its .HED and .SND"), "{log}");
    d.put("mods/m/SOUND/a.hed", hed(4));
    assert_eq!(d.load().0.mods.files().count(), 2, "both replaced");
    // The pair counts as it is in the end, from whatever mods.
    d.put("mods/n/SOUND/a.snd", "123");
    assert!(d.load().0.mods.is_empty());
    d.put("mods/m/SOUND/a.hed", &hed(4)[..19]);
    assert!(d.load().1.contains("sound bank header"));
}
