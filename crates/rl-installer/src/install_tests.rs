use super::*;
use crate::kit::{self, CUE, EXE, GAME, Tmp, ZIP_TYPE, iso, reply, serve, zip_with};
#[cfg(all(unix, not(target_os = "macos")))]
use crate::shortcuts::desktop_entry;
use std::sync::Mutex;

/// Runs `install` into `t/base`; returns the result and every report.
fn run(t: &Tmp, sys: &System, zip: Option<PathBuf>) -> (Res<()>, Vec<(String, f32)>) {
    let l = Layout::new(t.join("base"));
    let cancel = AtomicBool::new(false);
    let seen = Mutex::new(Vec::new());
    let report = |what: &str, frac: f32| seen.lock().unwrap().push((what.to_string(), frac));
    let r = install(&Job { layout: &l, sys, cancel: &cancel, report: &report, zip });
    (r, seen.into_inner().unwrap())
}

fn assert_installed(t: &Tmp, l: &Layout) {
    assert!(l.is_installed());
    assert_eq!(fs::read(l.install_dir().join("RISING.EXE")).unwrap(), EXE);
    assert_eq!(fs::read(l.disc().join("track02.raw")).unwrap(), vec![0x5a; 3 * 2352]);
    assert_eq!(fs::read(l.game_exe()).unwrap(), GAME);
    assert_eq!(fs::read(l.setup_exe()).unwrap(), b"the installer");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(l.game_exe()).unwrap().permissions().mode() & 0o777, 0o755);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    assert_eq!(fs::read_to_string(t.join("data/applications/rising-lands.desktop")).unwrap(), desktop_entry(l));
    assert!(!l.download_dir().exists());
    let _ = t;
}

#[test]
fn a_download_installs_the_game_the_icon_and_the_shortcut() {
    // Stored large enough for more than one progress line.
    let mut zip = kit::good_zip();
    // Xorshift: bytes that deflate cannot shrink.
    let mut x = 1u32;
    let big: Vec<u8> = std::iter::repeat_with(|| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 24) as u8
    })
    .take(600_000)
    .collect();
    let t = Tmp::new();
    zip_with(
        &t.join("z"),
        &[("pad", &big), ("RL/X.BIN", &iso("INSTALHD", "RISING.EXE", EXE)), ("RL/X.CUE", CUE.as_bytes())],
    );
    zip.clone_from(&fs::read(t.join("z")).unwrap());
    let size = zip.len();
    assert!(size > 512 * 1024, "{size}");
    let url = serve(move |path, _, s| match path {
        "/zip" => reply(s, "200 OK", ZIP_TYPE, &zip),
        _ => reply(s, "200 OK", "", &kit::png()),
    });
    let mut sys = kit::system_in(&t);
    (sys.download_url, sys.image_url) = (format!("{url}/zip"), format!("{url}/image"));
    let (r, seen) = run(&t, &sys, None);
    r.unwrap();
    let l = Layout::new(t.join("base"));
    assert_installed(&t, &l);
    let png = fs::read(l.icon_png()).unwrap();
    assert_eq!(image::load_from_memory(&png).unwrap().width(), icon::SIZE);
    assert_eq!(fs::read(l.icon_ico()).unwrap(), icon::ico_from_png(&png));

    // Download lines: the first at 0, then at most one per 256 KB, the last complete and at 60%.
    assert_eq!(seen[0], ("Downloading the game disc...".to_string(), 0.0));
    let lines: Vec<_> = seen.iter().filter(|s| s.0.contains(" of ")).collect();
    assert!(lines.len() >= 2 && lines.len() <= size / (256 * 1024) + 1, "{lines:?}");
    let mb = size as f32 / 1_048_576.0;
    let last = lines.last().unwrap();
    assert_eq!(last.0, format!("Downloading the game disc... {mb:.0} of {mb:.0} MB"));
    assert!((last.1 - 0.6).abs() < 1e-6);
    let fracs: Vec<f32> = seen.iter().map(|s| s.1).collect();
    assert!(fracs.windows(2).all(|w| w[0] <= w[1]), "{fracs:?}");
    let stages: Vec<&str> = seen.iter().map(|s| s.0.as_str()).filter(|s| !s.contains(" of ")).collect();
    assert_eq!(
        stages,
        [
            "Downloading the game disc...",
            "Unpacking the disc image...",
            "Extracting the game files and music...",
            "Setting up shortcuts...",
            "Cleaning up...",
            "Done"
        ]
    );
    assert_eq!(seen.last().unwrap().1, 1.0);
    let unpack = seen.iter().find(|s| s.0.starts_with("Unpacking")).unwrap();
    assert!((unpack.1 - 0.8).abs() < 1e-6, "everything unpacked: {unpack:?}");
}

#[test]
fn a_zip_already_downloaded_is_used_without_the_network_and_then_removed() {
    let t = Tmp::new();
    let l = Layout::new(t.join("base"));
    fs::create_dir_all(l.download_dir()).unwrap();
    fs::write(l.download_dir().join("rising-lands.zip"), kit::good_zip()).unwrap();
    // The site of the test `System` has nobody listening; without it there is no icon either.
    let (r, seen) = run(&t, &kit::system_in(&t), None);
    r.unwrap();
    assert_installed(&t, &l);
    assert!(!l.icon_png().exists() && !l.icon_ico().exists());
    assert!(!seen.iter().any(|s| s.0.starts_with("Downloading")));
}

#[test]
fn a_zip_given_by_the_user_is_kept() {
    let t = Tmp::new();
    fs::write(t.join("mine.zip"), kit::good_zip()).unwrap();
    let (r, _) = run(&t, &kit::system_in(&t), Some(t.join("mine.zip")));
    r.unwrap();
    assert_installed(&t, &Layout::new(t.join("base")));
    assert!(t.join("mine.zip").exists());
}

#[test]
fn a_given_zip_that_is_missing_fails_before_anything_is_installed() {
    let t = Tmp::new();
    let (r, _) = run(&t, &kit::system_in(&t), Some(t.join("none.zip")));
    assert!(r.unwrap_err().to_string().starts_with("file error"));
    assert!(!t.join("base/disc").exists() && !t.join("base/bin").exists());
}

#[test]
fn a_failed_download_is_reported() {
    let t = Tmp::new();
    let (r, _) = run(&t, &kit::system_in(&t), None);
    assert!(r.unwrap_err().to_string().starts_with("network error"));
}

#[test]
fn cancel_between_the_steps_installs_nothing() {
    let t = Tmp::new();
    fs::write(t.join("z.zip"), kit::good_zip()).unwrap();
    let l = Layout::new(t.join("base"));
    let sys = kit::system_in(&t);
    // Cancel at the start, and when the unpacking is reported.
    for at in ["", "Unpacking"] {
        let cancel = AtomicBool::new(at.is_empty());
        let report = |what: &str, _: f32| {
            if !at.is_empty() && what.starts_with(at) {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        let r = install(&Job { layout: &l, sys: &sys, cancel: &cancel, report: &report, zip: Some(t.join("z.zip")) });
        assert!(matches!(r, Err(Error::Cancelled)), "{at:?}");
        assert!(!l.disc().exists(), "{at:?}");
        assert_eq!(l.download_dir().join("disc.BIN").exists(), !at.is_empty(), "{at:?}");
    }
}

#[test]
fn large_images_report_their_progress_about_every_16_mb() {
    let t = Tmp::new();
    zip_with(&t.join("z.zip"), &[("a.bin", &vec![0u8; 40 << 20]), ("a.cue", b"c"), ("sub/", b"")]);
    let l = Layout::new(t.0.clone());
    let (sys, cancel) = (kit::system(&t.0), AtomicBool::new(false));
    let job = Job { layout: &l, sys: &sys, cancel: &cancel, report: &|_, _| {}, zip: None };
    let mut seen = Vec::new();
    unzip_disc(&t.join("z.zip"), &t.join("out"), &job, &mut |a, b| seen.push((a, b))).unwrap();
    let total = (40 << 20) + 1;
    assert_eq!(seen.iter().map(|s| s.0 >> 24).collect::<Vec<_>>(), [1, 2, 2]);
    assert_eq!(seen.last(), Some(&(total, total)));
}

#[test]
fn a_zip_with_only_one_of_the_two_files_is_refused() {
    let t = Tmp::new();
    let l = Layout::new(t.0.clone());
    let (sys, cancel) = (kit::system(&t.0), AtomicBool::new(false));
    let job = Job { layout: &l, sys: &sys, cancel: &cancel, report: &|_, _| {}, zip: None };
    for only in ["a.bin", "a.cue"] {
        zip_with(&t.join("z.zip"), &[(only, b"x")]);
        let r = unzip_disc(&t.join("z.zip"), &t.join("out"), &job, &mut |_, _| {});
        assert!(r.unwrap_err().to_string().contains("no .BIN/.CUE"), "{only}");
        assert!(!t.join("out").exists(), "{only}");
    }
}

#[test]
fn a_wrong_disc_says_why_and_leaves_the_old_one() {
    let t = Tmp::new();
    let (bin, disc) = (t.join("d.BIN"), t.join("disc"));
    fs::create_dir_all(&disc).unwrap();
    fs::write(disc.join("old"), b"o").unwrap();
    let why = |image: Vec<u8>| {
        fs::write(&bin, image).unwrap();
        extract_disc(&bin, &disc, kit::exe_sha1()).unwrap_err().to_string()
    };
    assert!(why(iso("INSTALHD", "", b"")).contains("holds no files"));
    assert!(why(iso("OTHER", "RISING.EXE", EXE)).contains("is it the right disc"));
    let e = why(iso("INSTALHD", "RISING.EXE", b"another release"));
    assert!(e.contains("not the supported Portuguese") && e.contains(kit::exe_sha1()), "{e}");
    assert!(!t.join("disc.tmp").exists());
    assert!(disc.join("old").exists());
}

#[test]
fn a_good_disc_without_a_cue_sheet_replaces_what_was_there() {
    let t = Tmp::new();
    let (bin, disc) = (t.join("d.BIN"), t.join("disc"));
    fs::write(&bin, iso("INSTALHD", "RISING.EXE", EXE)).unwrap();
    for d in [&disc, &t.join("disc.tmp")] {
        fs::create_dir_all(d).unwrap();
        fs::write(d.join("stale"), b"s").unwrap();
    }
    extract_disc(&bin, &disc, kit::exe_sha1()).unwrap();
    assert!(disc.join("INSTALHD/RISING.EXE").is_file());
    assert!(!disc.join("stale").exists() && !disc.join("track02.raw").exists());
    assert!(!t.join("disc.tmp").exists());
}

#[test]
fn without_a_built_in_game_the_one_beside_the_installer_is_copied() {
    let t = Tmp::new();
    let mut sys = kit::system_in(&t);
    sys.embedded_game = b"";
    let l = Layout::new(t.join("base"));
    let e = install_game(&l, &sys).unwrap_err().to_string();
    assert!(e.contains("no game binary") && e.contains("rising-lands"), "{e}");
    fs::write(t.join(&l.game_exe().file_name().unwrap().to_string_lossy()), b"beside").unwrap();
    install_game(&l, &sys).unwrap();
    assert_eq!(fs::read(l.game_exe()).unwrap(), b"beside");
    assert_eq!(fs::read(l.setup_exe()).unwrap(), b"the installer");
}

#[test]
fn an_installer_that_cannot_find_itself_fails() {
    let t = Tmp::new();
    let l = Layout::new(t.join("base"));
    for game in [b"".as_slice(), GAME] {
        let mut sys = kit::system_in(&t);
        (sys.installer, sys.embedded_game) = (None, game);
        let e = install_game(&l, &sys).unwrap_err().to_string();
        assert!(e.contains("installer's own file"), "{e}");
    }
}

#[test]
fn uninstall_also_removes_the_half_done_folders() {
    let t = Tmp::new();
    let l = Layout::new(t.0.clone());
    for d in [l.download_dir(), l.base.join("disc.tmp")] {
        fs::create_dir_all(d.join("x")).unwrap();
    }
    uninstall(&l);
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 0);
}
