//! Checks of a run that do not depend on where the state lies in memory (P6-12, `docs/ORACLE.md`):
//! the picture (`NAME.pixels`, written by the game, `rl_hybrid::pixels`) and the files the game
//! wrote into its user directory (`NAME.saves`), which `replay`, `record` and `validate` run with
//! every scenario.

use crate::Res;
use crate::replay::Opts;
use rl_hybrid::lockstep::hash_range;
use std::path::{Path, PathBuf};

/// The environment of run `tag` in `dir`: where the game writes the pixel hashes. A file left by
/// an earlier run goes first, so that a game which writes none cannot pass with it.
pub(crate) fn run_env(dir: &Path, tag: &str) -> Res<(String, String)> {
    let p = dir.join(format!("{tag}.pixels"));
    if p.exists() {
        std::fs::remove_file(&p)?;
    }
    Ok(("RL_PIXEL_HASHES".into(), p.display().to_string()))
}

/// `record`: a scenario that already has a picture or save baseline is refused.
pub(crate) fn refuse_existing(o: &Opts, n: &str) -> Res {
    match ["pixels", "saves"].map(|x| o.scenarios.join(format!("{n}.{x}"))).iter().find(|f| f.exists()) {
        Some(f) => Err(format!("{n}: {} exists and is not written over", f.display()).into()),
        None => Ok(()),
    }
}

/// `record`: the game writes the pixel baseline itself.
pub(crate) fn record_env(o: &Opts, n: &str) -> (String, String) {
    ("RL_PIXEL_HASHES".into(), o.scenarios.join(format!("{n}.pixels")).display().to_string())
}

/// `record`: the save baseline, if the run in the user directory `user` wrote any file.
pub(crate) fn record_saves(o: &Opts, n: &str, user: &Path) -> Res {
    let lines = saves_of(user)?;
    if !lines.is_empty() {
        std::fs::write(o.scenarios.join(format!("{n}.saves")), lines.concat())?;
    }
    Ok(())
}

/// A save of version 3 or later starts with `SAV`, the version digit and a name of 32 bytes. The
/// game writes that name from a stack buffer: what follows its NUL is whatever the stack held
/// (return addresses among it), which no load reads. It counts as zeros.
fn normalise(data: &mut [u8]) {
    if data.len() >= 36 && data.starts_with(b"SAV") && data[3] >= b'3' {
        let name = &mut data[4..36];
        if let Some(end) = name.iter().position(|&b| b == 0) {
            name[end..].fill(0);
        }
    }
}

/// One line `<hash> <size> <file>` for every file under `user`, in name order. Directories whose
/// name starts with a dot are the host's own (the corrected texts), not files the game wrote.
fn saves_of(user: &Path) -> Res<Vec<String>> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Res {
        for e in std::fs::read_dir(dir)? {
            let p = e?.path();
            if !p.is_dir() {
                out.push(p.strip_prefix(root)?.to_path_buf());
            } else if !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                walk(root, &p, out)?;
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(user, user, &mut files)?;
    files.sort();
    files
        .iter()
        .map(|f| {
            let mut data = std::fs::read(user.join(f))?;
            normalise(&mut data);
            let name: Vec<_> = f.components().map(|c| c.as_os_str().to_string_lossy()).collect();
            Ok(format!("{:016x} {} {}\n", hash_range(0, 0, &data), data.len(), name.join("/")))
        })
        .collect()
}

/// `<frame> <hash>` lines.
fn pixel_lines(text: &str) -> Vec<(u64, &str)> {
    text.lines().filter_map(|l| l.split_once(' ').and_then(|(f, h)| Some((f.parse().ok()?, h)))).collect()
}

/// Why the run's pixel hashes `got` are not the committed `want`, which names a frame every block.
/// A run may have a line for every frame (`RL_PIXEL_BLOCK`): only the frames of `want` count, and
/// the last one.
fn pixels_differ(want: &str, got: &str) -> Option<String> {
    let (want, got) = (pixel_lines(want), pixel_lines(got));
    let mut good = 0;
    for &(frame, hash) in &want {
        match got.iter().find(|g| g.0 == frame) {
            Some(g) if g.1 == hash => good = frame,
            Some(_) => return Some(format!("between frames {} and {frame}", good + 1)),
            None => return Some(format!("the run has no frame {frame}")),
        }
    }
    let ends = (want.last().map(|l| l.0), got.last().map(|l| l.0));
    (want.is_empty() || ends.0 != ends.1).then(|| format!("length: last frame {:?}, got {:?}", ends.0, ends.1))
}

/// Compares what run `tag` of scenario `n` left with `n.pixels` and `n.saves`, printing a line for
/// each; returns whether both agree. A scenario without `n.pixels` fails: a picture nobody compares
/// would pass whatever it was. One without `n.saves` must write no file.
pub(crate) fn check(o: &Opts, n: &str, tag: &str) -> bool {
    let dir = o.work.join(n);
    let mut same = true;
    match std::fs::read_to_string(o.scenarios.join(format!("{n}.pixels"))) {
        Ok(want) => {
            let got = std::fs::read_to_string(dir.join(format!("{tag}.pixels"))).unwrap_or_default();
            match pixels_differ(&want, &got) {
                None => println!("{n} [{tag}]: pixels identical to {n}.pixels"),
                Some(why) => {
                    println!("{n} [{tag}]: pixels DIVERGE from {n}.pixels ({why})");
                    same = false;
                }
            }
        }
        Err(e) => {
            println!("{n} [{tag}]: pixels cannot be compared, no {n}.pixels ({e})");
            same = false;
        }
    }
    let want = std::fs::read_to_string(o.scenarios.join(format!("{n}.saves"))).ok();
    let user = dir.join(format!("user-{tag}"));
    let got = if user.is_dir() { saves_of(&user) } else { Ok(Vec::new()) };
    match (want, got) {
        (_, Err(e)) => {
            println!("{n} [{tag}]: saves cannot be read: {e}");
            same = false;
        }
        (None, Ok(got)) if got.is_empty() => {}
        (want, Ok(got)) if want.as_deref() == Some(got.concat().as_str()) => {
            println!("{n} [{tag}]: saves identical to {n}.saves")
        }
        (want, Ok(got)) => {
            println!("{n} [{tag}]: saves DIVERGE from {n}.saves");
            for l in want.iter().flat_map(|w| w.lines()) {
                println!("    want {l}");
            }
            for l in &got {
                println!("    got  {l}");
            }
            same = false;
        }
    }
    same
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_follows_the_name_is_normalised() {
        let mut a = *b"SAV6ab\0residue_residue_residue_re\x07\x07\x07!";
        let mut b = a;
        b[7..36].fill(3);
        normalise(&mut a);
        normalise(&mut b);
        assert_eq!(a, b);
        assert_eq!(&a[..8], b"SAV6ab\0\0");
        assert_eq!(a[36], b'!');
        // Another kind of file, or an old save without a name, is hashed as it is.
        for head in [b"SAV2", b"XAV6"] {
            let mut d = [9u8; 40];
            d[..4].copy_from_slice(head);
            d[5] = 0;
            let was = d;
            normalise(&mut d);
            assert_eq!(d, was);
        }
    }

    #[test]
    fn pixel_files_compare_by_frame() {
        let want = "100 aa\n150 bb\n";
        assert_eq!(pixels_differ(want, want), None);
        assert_eq!(pixels_differ(want, "99 zz\n100 aa\n150 bb\n"), None);
        assert_eq!(pixels_differ(want, "100 aa\n150 cc\n").unwrap(), "between frames 101 and 150");
        assert_eq!(pixels_differ(want, "100 cc\n150 cc\n").unwrap(), "between frames 1 and 100");
        assert!(pixels_differ(want, "100 aa\n").unwrap().contains("no frame 150"));
        assert!(pixels_differ(want, "100 aa\n150 bb\n151 dd\n").unwrap().starts_with("length"));
        assert!(pixels_differ("", "").is_some());
    }

    #[test]
    fn saves_and_pixels_are_checked() {
        let d = std::env::temp_dir().join(format!("rl-tool-observe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (sc, user) = (d.join("scenarios"), d.join("work/s/user-run0"));
        std::fs::create_dir_all(&sc).unwrap();
        std::fs::create_dir_all(user.join(".textfix")).unwrap();
        std::fs::write(user.join(".textfix/a.txt"), "host's own").unwrap();
        let o = Opts::new(sc.clone(), d.join("work"), 1);
        assert!(!check(&o, "s", "run0"), "a scenario without s.pixels fails");
        std::fs::write(sc.join("s.pixels"), "2 aa\n").unwrap();
        std::fs::write(d.join("work/s/run0.pixels"), "2 aa\n").unwrap();
        assert!(check(&o, "s", "run0"), "nothing else written, nothing more to compare");
        record_saves(&o, "s", &user).unwrap();
        assert!(!sc.join("s.saves").exists());

        std::fs::write(user.join("save1.sav"), [1, 2, 3]).unwrap();
        assert!(!check(&o, "s", "run0"), "a file with no baseline");
        record_saves(&o, "s", &user).unwrap();
        assert!(refuse_existing(&o, "s").is_err() && refuse_existing(&o, "t").is_ok());
        assert!(check(&o, "s", "run0"));
        std::fs::write(user.join("save1.sav"), [1, 2, 4]).unwrap();
        assert!(!check(&o, "s", "run0"), "a byte differs");
        std::fs::remove_file(user.join("save1.sav")).unwrap();
        assert!(!check(&o, "s", "run0"), "the save is not written");
        std::fs::remove_file(sc.join("s.saves")).unwrap();

        std::fs::remove_file(d.join("work/s/run0.pixels")).unwrap();
        assert!(!check(&o, "s", "run0"), "no pixel file of the run");
        std::fs::write(d.join("work/s/run0.pixels"), "2 aa\n").unwrap();
        assert!(check(&o, "s", "run0"));
        run_env(&d.join("work/s"), "run0").unwrap();
        assert!(!d.join("work/s/run0.pixels").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
