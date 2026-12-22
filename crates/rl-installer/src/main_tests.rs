use super::*;
use kit::{Tmp, system_in};
use std::sync::Mutex;

#[derive(Default)]
struct Seen {
    ok: bool,
    out: Vec<String>,
    err: Vec<String>,
    /// What the window was opened with.
    window: Option<(Layout, Option<PathBuf>, bool)>,
}

fn call(t: &Tmp, args: &[&str], home: Option<Layout>, window: Result<(), String>) -> Seen {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let (out, err) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()));
    let mut opened = None;
    let ok = run(
        &args,
        system_in(t),
        || home,
        |l, zip, uninstall, _| {
            opened = Some((l, zip, uninstall));
            window
        },
        &Console {
            out: &|s| out.lock().unwrap().push(s.to_string()),
            err: &|s| err.lock().unwrap().push(s.to_string()),
        },
    );
    Seen { ok, out: out.into_inner().unwrap(), err: err.into_inner().unwrap(), window: opened }
}

#[test]
fn help_prints_and_does_nothing_else() {
    let t = Tmp::new();
    for flag in ["--help", "-h"] {
        let s = call(&t, &[flag, "--cli"], None, Ok(()));
        assert!(s.ok && s.err.is_empty() && s.window.is_none());
        assert_eq!(s.out, [HELP.trim_end()]);
    }
}

#[test]
fn without_a_home_folder_it_fails_unless_one_is_given() {
    let t = Tmp::new();
    let s = call(&t, &[], None, Ok(()));
    assert!(!s.ok && s.window.is_none());
    assert_eq!(s.err, ["cannot tell where to install: no home folder"]);
    let s = call(&t, &["--dir", "/given"], None, Ok(()));
    assert!(s.ok);
    assert_eq!(s.window.unwrap().0, Layout::new("/given".into()));
}

#[test]
fn the_window_gets_the_layout_and_the_options() {
    let t = Tmp::new();
    let home = Layout::new("/home-layout".into());
    let s = call(&t, &[], Some(home.clone()), Ok(()));
    assert_eq!(s.window.unwrap(), (home.clone(), None, false));
    let s = call(&t, &["--uninstall", "--zip", "a.zip"], Some(home.clone()), Ok(()));
    assert_eq!(s.window.unwrap(), (home.clone(), Some("a.zip".into()), true));
    let s = call(&t, &[], Some(home), Err("no display".into()));
    assert!(!s.ok);
    assert_eq!(s.err, ["cannot open the window (no display); try --cli"]);
}

#[test]
fn cli_installs_and_uninstalls_without_a_window() {
    let t = Tmp::new();
    std::fs::write(t.join("z.zip"), kit::good_zip()).unwrap();
    let (base, zip) = (t.join("base"), t.join("z.zip"));
    let l = Layout::new(base.clone());
    let (dir, zip) = (base.to_str().unwrap(), zip.to_str().unwrap());
    let s = call(&t, &["--cli", "--dir", dir, "--zip", zip], None, Ok(()));
    assert!(s.ok && s.window.is_none(), "{:?}", s.err);
    assert!(l.is_installed());
    assert_eq!(s.out.last().unwrap(), &format!("installed in {dir}"));
    assert!(s.out.contains(&"[100%] Done".to_string()), "{:?}", s.out);
    assert!(s.out.contains(&"[ 82%] Extracting the game files and music...".to_string()), "{:?}", s.out);

    let s = call(&t, &["--cli", "--uninstall", "--dir", dir], None, Ok(()));
    assert!(s.ok && s.window.is_none());
    assert_eq!(s.out, [format!("removed {}", l.disc().display())]);
    assert!(!l.disc().exists() && !l.bin_dir().exists());
    assert!(!t.join("data/applications/rising-lands.desktop").exists());
}

#[test]
fn cli_reports_a_failed_install() {
    let t = Tmp::new();
    let dir = t.join("base");
    let s = call(&t, &["--cli", "--dir", dir.to_str().unwrap(), "--zip", "/nowhere.zip"], None, Ok(()));
    assert!(!s.ok);
    assert!(s.err[0].starts_with("error: file error"), "{:?}", s.err);
}

#[cfg(unix)]
#[test]
fn launch_starts_the_game_in_the_base_folder_with_the_two_data_folders() {
    use std::{os::unix::fs::PermissionsExt, thread, time::Duration};
    let t = Tmp::new();
    let l = Layout::new(t.0.clone());
    std::fs::create_dir_all(l.bin_dir()).unwrap();
    std::fs::write(l.game_exe(), "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$@\" > args.tmp && mv args.tmp args\n").unwrap();
    std::fs::set_permissions(l.game_exe(), std::fs::Permissions::from_mode(0o755)).unwrap();
    // Another test forking while the script was open for writing can make the first try fail ("text file busy").
    let mut got = String::new();
    for i in 0..500 {
        if i % 100 == 0 {
            launch(&l);
        }
        thread::sleep(Duration::from_millis(10));
        got = std::fs::read_to_string(t.join("args")).unwrap_or_default();
        if !got.is_empty() {
            break;
        }
    }
    let got: Vec<&str> = got.lines().collect();
    let base = std::fs::canonicalize(&t.0).unwrap();
    assert_eq!(std::fs::canonicalize(got[0]).unwrap(), base);
    assert_eq!(got[1..], l.game_args());
}
