//! The install pipeline: download, unzip, extract the disc, check the exe, copy the game, shortcuts, clean up.

use crate::{
    download,
    error::{Error, Res},
    icon,
    paths::Layout,
    shortcuts,
    system::System,
};
use sha1::{Digest, Sha1};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[path = "../../rl-tool/src/disc.rs"]
#[allow(dead_code)]
mod disc;

/// SHA-1 of the PT-BR `RISING.EXE` every address in this project is for (`docs/HOWTO.md`).
pub const EXE_SHA1: &str = "741fbeea594be19527a647e99bf017c99f2777d1";

/// The game binary built into the installer (empty in a development build).
pub static EMBEDDED_GAME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/game.bin"));

pub struct Job<'a> {
    pub layout: &'a Layout,
    pub sys: &'a System,
    pub cancel: &'a AtomicBool,
    /// `(what is happening, 0.0..=1.0 overall)`.
    pub report: &'a (dyn Fn(&str, f32) + Sync),
    /// Use this zip instead of downloading (`--zip`).
    pub zip: Option<PathBuf>,
}

impl Job<'_> {
    fn check(&self) -> Res<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(Error::Cancelled) } else { Ok(()) }
    }
    fn say(&self, what: &str, frac: f32) {
        (self.report)(what, frac);
    }
}

pub fn sha1_file(path: &Path) -> Res<String> {
    let mut f = File::open(path)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Copies the `.BIN` and `.CUE` out of the zip as `disc.BIN` / `disc.CUE` in `dir`. `progress(done, total)`.
pub fn unzip_disc(
    zip: &Path,
    dir: &Path,
    job: &Job<'_>,
    progress: &mut dyn FnMut(u64, u64),
) -> Res<(PathBuf, PathBuf)> {
    let mut z = zip::ZipArchive::new(File::open(zip)?)?;
    let mut want: Vec<(usize, &'static str, u64)> = Vec::new();
    for i in 0..z.len() {
        let f = z.by_index(i)?;
        let name = f.name()?.to_ascii_lowercase();
        if f.is_dir() {
            continue;
        }
        if name.ends_with(".bin") {
            want.push((i, "disc.BIN", f.size()));
        } else if name.ends_with(".cue") {
            want.push((i, "disc.CUE", f.size()));
        }
    }
    if !want.iter().any(|w| w.1 == "disc.BIN") || !want.iter().any(|w| w.1 == "disc.CUE") {
        return Err(Error::msg("the zip has no .BIN/.CUE disc image in it"));
    }
    fs::create_dir_all(dir)?;
    let total: u64 = want.iter().map(|w| w.2).sum();
    let mut done = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    for (i, out_name, _) in want {
        let mut src = z.by_index(i)?;
        let mut out = File::create(dir.join(out_name))?;
        loop {
            job.check()?;
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            if done % (16 << 20) < n as u64 || done == total {
                progress(done, total); // about every 16 MB
            }
        }
    }
    Ok((dir.join("disc.BIN"), dir.join("disc.CUE")))
}

/// Extracts the disc into `final_dir` (through a sibling `.tmp` folder, so a failure leaves nothing half-done).
pub fn extract_disc(bin: &Path, final_dir: &Path, exe_sha1: &str) -> Res<()> {
    let tmp = final_dir.with_extension("tmp");
    let _ = fs::remove_dir_all(&tmp);
    let d = disc::Disc::open(bin)?;
    let files = d.extract(&tmp, &["DIRECTX"])?;
    if files == 0 {
        return Err(Error::msg("the disc image holds no files"));
    }
    let cue = bin.with_extension("CUE");
    if cue.exists() {
        d.extract_audio(&cue, &tmp)?;
    }
    let exe = tmp.join("INSTALHD").join("RISING.EXE");
    let have = sha1_file(&exe).map_err(|_| Error::msg("the disc has no INSTALHD/RISING.EXE; is it the right disc?"))?;
    if have != exe_sha1 {
        let _ = fs::remove_dir_all(&tmp);
        return Err(Error::msg(format!(
            "this is not the supported Portuguese (Brazil) release of the game (RISING.EXE is {have}, expected {exe_sha1})"
        )));
    }
    let _ = fs::remove_dir_all(final_dir);
    fs::rename(&tmp, final_dir)?;
    Ok(())
}

/// Puts the game binary in `bin/`: the built-in one, or `rising-lands` next to the installer (development).
fn install_game(l: &Layout, sys: &System) -> Res<()> {
    fs::create_dir_all(l.bin_dir())?;
    let exe = l.game_exe();
    let _ = fs::remove_file(&exe); // a running game on Linux keeps its inode; on Windows this fails if it runs
    let me = sys.installer.as_deref().ok_or_else(|| Error::msg("cannot find the installer's own file"));
    if !sys.embedded_game.is_empty() {
        fs::write(&exe, sys.embedded_game)?;
    } else {
        let me = me.as_ref().map_err(|e| Error::msg(e.to_string()))?;
        let beside = me.with_file_name(exe.file_name().unwrap());
        fs::copy(&beside, &exe).map_err(|e| {
            Error::msg(format!(
                "no game binary: this installer has none built in and {} is missing ({e})",
                beside.display()
            ))
        })?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    }
    // The installer itself, for `--uninstall`.
    let setup = l.setup_exe();
    let _ = fs::remove_file(&setup);
    fs::copy(me?, &setup)?;
    Ok(())
}

pub fn install(job: &Job<'_>) -> Res<()> {
    let l = job.layout;
    fs::create_dir_all(&l.base)?;
    let dl = l.download_dir();
    fs::create_dir_all(&dl)?;

    // 1. The zip.
    let zip = match &job.zip {
        Some(z) => z.clone(),
        None => {
            let zip = dl.join("rising-lands.zip");
            if !zip.is_file() {
                job.say("Downloading the game disc...", 0.0);
                let mut last = 0u64;
                download::fetch_zip(&job.sys.download_url, &zip, job.cancel, &mut |done, total| {
                    if done - last >= 256 * 1024 || done == total {
                        last = done;
                        let mb = |b: u64| b as f32 / 1_048_576.0;
                        let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                        job.say(
                            &format!("Downloading the game disc... {:.0} of {:.0} MB", mb(done), mb(total)),
                            frac * 0.6,
                        );
                    }
                })?;
            }
            zip
        }
    };

    // 2. Cut the disc image out of it.
    job.check()?;
    let (bin, _cue) = unzip_disc(&zip, &dl, job, &mut |done, total| {
        job.say("Unpacking the disc image...", 0.6 + 0.2 * done as f32 / total.max(1) as f32);
    })?;

    // 3. Game files and music.
    job.check()?;
    job.say("Extracting the game files and music...", 0.82);
    extract_disc(&bin, &l.disc(), job.sys.exe_sha1)?;

    // 4. The game, the icon, the shortcuts.
    job.say("Setting up shortcuts...", 0.94);
    install_game(l, job.sys)?;
    match download::fetch_image(&job.sys.image_url).and_then(|b| icon::square_png(&b)) {
        Ok(png) => {
            fs::write(l.icon_png(), &png)?;
            fs::write(l.icon_ico(), icon::ico_from_png(&png))?;
        }
        Err(e) => eprintln!("no icon ({e}); the shortcuts use the default one"),
    }
    shortcuts::create(l, job.sys)?;

    // 5. The disc image and the zip are not needed any more.
    job.say("Cleaning up...", 0.98);
    if job.zip.is_none() {
        let _ = fs::remove_dir_all(&dl);
    } else {
        let _ = fs::remove_file(&bin);
        let _ = fs::remove_file(dl.join("disc.CUE"));
        let _ = fs::remove_dir(&dl);
    }
    job.say("Done", 1.0);
    Ok(())
}

/// Removes the game and its data (the caller removes the shortcuts). Saves and options in the base folder stay.
pub fn uninstall(l: &Layout) {
    let _ = fs::remove_dir_all(l.disc());
    let _ = fs::remove_dir_all(l.download_dir());
    let _ = fs::remove_dir_all(l.base.join("disc.tmp"));
    remove_bin_dir(l);
}

/// `bin/` holds the running installer when it is used to uninstall: Windows cannot delete it, so a detached
/// command does it after we exit.
fn remove_bin_dir(l: &Layout) {
    let bin = l.bin_dir();
    if fs::remove_dir_all(&bin).is_err() {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let cmd = format!("ping -n 3 127.0.0.1 >nul & rmdir /S /Q \"{}\"", bin.display());
            let _ = std::process::Command::new("cmd").args(["/C", &cmd]).creation_flags(0x0800_0000).spawn();
        }
    }
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod more_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rl-inst-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn zip_with(path: &Path, files: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (n, data) in files {
            w.start_file(*n, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    fn job<'a>(l: &'a Layout, cancel: &'a AtomicBool) -> Job<'a> {
        static SYS: std::sync::LazyLock<System> =
            std::sync::LazyLock::new(|| crate::kit::system(Path::new("/nowhere")));
        Job { layout: l, sys: &SYS, cancel, report: &|_, _| {}, zip: None }
    }

    #[test]
    fn sha1_of_a_known_string() {
        let d = tmp("sha");
        fs::write(d.join("a"), b"abc").unwrap();
        assert_eq!(sha1_file(&d.join("a")).unwrap(), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn unzip_picks_the_image_and_the_sheet_from_a_folder() {
        let d = tmp("unzip");
        zip_with(
            &d.join("z.zip"),
            &[("Folder/X.CUE", b"cue"), ("Folder/X.BIN", b"binary"), ("Folder/readme.txt", b"no")],
        );
        let (l, c) = (Layout::new(d.clone()), AtomicBool::new(false));
        let mut last = (0, 0);
        let (bin, cue) = unzip_disc(&d.join("z.zip"), &d.join("out"), &job(&l, &c), &mut |a, b| last = (a, b)).unwrap();
        assert_eq!(fs::read(bin).unwrap(), b"binary");
        assert_eq!(fs::read(cue).unwrap(), b"cue");
        assert_eq!(last, (9, 9));
    }

    #[test]
    fn unzip_rejects_a_zip_without_a_disc() {
        let d = tmp("nodisc");
        zip_with(&d.join("z.zip"), &[("a.txt", b"x")]);
        let (l, c) = (Layout::new(d.clone()), AtomicBool::new(false));
        assert!(unzip_disc(&d.join("z.zip"), &d.join("out"), &job(&l, &c), &mut |_, _| {}).is_err());
    }

    #[test]
    fn unzip_stops_when_cancelled() {
        let d = tmp("cancel");
        zip_with(&d.join("z.zip"), &[("a.cue", b"c"), ("a.bin", b"b")]);
        let (l, c) = (Layout::new(d.clone()), AtomicBool::new(true));
        let r = unzip_disc(&d.join("z.zip"), &d.join("out"), &job(&l, &c), &mut |_, _| {});
        assert!(matches!(r, Err(Error::Cancelled)));
    }

    #[test]
    fn a_disc_that_is_not_the_right_release_is_refused() {
        let d = tmp("wrongdisc");
        fs::write(d.join("d.BIN"), vec![0u8; 2352 * 20]).unwrap();
        assert!(extract_disc(&d.join("d.BIN"), &d.join("disc"), EXE_SHA1).is_err());
        assert!(!d.join("disc").exists());
    }

    #[test]
    fn uninstall_keeps_saves() {
        let d = tmp("uninst");
        let l = Layout::new(d.join("rl"));
        fs::create_dir_all(l.disc()).unwrap();
        fs::create_dir_all(l.bin_dir()).unwrap();
        fs::write(l.base.join("save1.sav"), b"s").unwrap();
        uninstall(&l);
        assert!(!l.disc().exists() && !l.bin_dir().exists());
        assert!(l.base.join("save1.sav").exists());
    }
}
