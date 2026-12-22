#![cfg_attr(any(windows, target_os = "macos"), allow(dead_code))] // the Linux launcher is only built in on Linux

//! Start-menu shortcuts: a `.desktop` file on Linux, `.lnk` files in the Start Menu on Windows. Both start the
//! game with its two data folders as arguments, and offer an uninstall entry.

use crate::{error::Res, paths::Layout, system::System};
use std::{fs, path::Path};

pub const NAME: &str = "Rising Lands";

/// A string for a `.desktop` `Exec` line: quoted, with the characters the spec reserves escaped.
pub fn desktop_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of the launcher entry.
pub fn desktop_entry(l: &Layout) -> String {
    let mut exec = desktop_quote(&l.game_exe().display().to_string());
    for a in l.game_args() {
        exec.push(' ');
        exec.push_str(&desktop_quote(&a));
    }
    let uninstall = format!("{} --uninstall", desktop_quote(&l.setup_exe().display().to_string()));
    format!(
        "[Desktop Entry]\nType=Application\nName={NAME}\nComment=Real-time strategy game by Microids (1998)\n\
         Exec={exec}\nPath={}\nIcon={}\nTerminal=false\nCategories=Game;StrategyGame;\nKeywords=rts;strategy;rising;lands;\n\
         Actions=Uninstall;\n\n[Desktop Action Uninstall]\nName=Uninstall {NAME}\nExec={uninstall}\n",
        l.base.display(),
        l.icon_png().display()
    )
}

fn desktop_file(data_home: &Path) -> std::path::PathBuf {
    data_home.join("applications").join("rising-lands.desktop")
}

/// Writes the Linux launcher under `data_home/applications`.
pub fn create_linux(l: &Layout, data_home: &Path) -> Res<()> {
    let f = desktop_file(data_home);
    fs::create_dir_all(f.parent().unwrap())?;
    fs::write(&f, desktop_entry(l))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&f, fs::Permissions::from_mode(0o755))?; // some desktops want it executable
    }
    // Best effort: refresh the menu cache so the entry shows up at once.
    let _ = std::process::Command::new("update-desktop-database")
        .arg(f.parent().unwrap())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    Ok(())
}

pub fn remove_linux(data_home: &Path) {
    let _ = fs::remove_file(desktop_file(data_home));
}

fn windows_quote(s: &str) -> String {
    format!("\"{s}\"")
}

/// Writes the Windows shortcuts in `programs\Rising Lands\`.
#[cfg(windows)]
pub fn create_windows(l: &Layout, programs: &Path) -> Res<()> {
    use crate::error::Error;
    use mslnk::ShellLink;
    let dir = programs.join(NAME);
    fs::create_dir_all(&dir)?;
    let lnk_err = |e: mslnk::MSLinkError| Error::msg(format!("shortcut: {e}"));
    let mut play = ShellLink::new(l.game_exe()).map_err(lnk_err)?;
    play.set_arguments(Some(l.game_args().iter().map(|a| windows_quote(a)).collect::<Vec<_>>().join(" ")));
    play.set_working_dir(Some(l.base.display().to_string()));
    play.set_name(Some(NAME.into()));
    if l.icon_ico().is_file() {
        play.set_icon_location(Some(l.icon_ico().display().to_string()));
    }
    play.create_lnk(dir.join(format!("{NAME}.lnk"))).map_err(lnk_err)?;
    let mut un = ShellLink::new(l.setup_exe()).map_err(lnk_err)?;
    un.set_arguments(Some("--uninstall".into()));
    un.set_name(Some(format!("Uninstall {NAME}")));
    un.create_lnk(dir.join(format!("Uninstall {NAME}.lnk"))).map_err(lnk_err)?;
    Ok(())
}

pub fn remove_windows(programs: &Path) {
    let _ = fs::remove_dir_all(programs.join(NAME));
}

/// Shortcuts and icon for the current platform, under the menu folders of `sys`.
pub fn create(l: &Layout, sys: &System) -> Res<()> {
    #[cfg(windows)]
    {
        if let Some(p) = &sys.start_menu {
            return create_windows(l, p);
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(d) = &sys.data_home {
            return create_linux(l, d);
        }
    }
    let _ = (l, sys, windows_quote);
    Ok(())
}

pub fn remove(sys: &System) {
    if let Some(p) = &sys.start_menu {
        remove_windows(p);
    }
    if let Some(d) = &sys.data_home {
        remove_linux(d);
    }
}

#[cfg(test)]
#[path = "shortcuts_tests.rs"]
mod more_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rl-inst-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn quoting_escapes_what_the_spec_reserves() {
        assert_eq!(desktop_quote("/a b/c"), "\"/a b/c\"");
        assert_eq!(desktop_quote("50%$x\"y"), "\"50%%\\$x\\\"y\"");
    }

    #[cfg(unix)] // the paths in it are the platform's
    #[test]
    fn entry_runs_the_game_with_both_folders() {
        let l = Layout::new(PathBuf::from("/home/u/my games/rl"));
        let e = desktop_entry(&l);
        assert!(e.contains(
            "Exec=\"/home/u/my games/rl/bin/rising-lands\" \"/home/u/my games/rl/disc/INSTALHD\" \"/home/u/my games/rl/disc\"\n"
        ));
        assert!(e.contains("Icon=/home/u/my games/rl/bin/rising-lands.png\n"));
        assert!(e.contains("[Desktop Action Uninstall]"));
    }

    #[test]
    fn linux_entry_is_written_and_removed() {
        let d = tmp("desktop");
        create_linux(&Layout::new(d.join("base")), &d).unwrap();
        let f = d.join("applications/rising-lands.desktop");
        assert!(fs::read_to_string(&f).unwrap().starts_with("[Desktop Entry]"));
        remove_linux(&d);
        assert!(!f.exists());
    }
}
