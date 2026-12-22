//! Rising Lands installer: downloads the disc image, sets the game up in the user's folder and adds start-menu
//! shortcuts, so that playing is one click afterwards. See `docs/INSTALLER.md`.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod download;
mod error;
mod gui;
mod icon;
mod install;
mod paths;
mod shortcuts;
mod system;

#[cfg(test)]
#[path = "kit_tests.rs"]
mod kit;

use paths::Layout;
use std::{path::PathBuf, process::ExitCode, sync::atomic::AtomicBool};

const HELP: &str = "Rising Lands installer

  rising-lands-installer              open the installer window
  rising-lands-installer --uninstall  remove the game (saved games stay)
  --cli                               no window: install (or uninstall) and print progress
  --zip <file>                        use this disc zip instead of downloading it
  --dir <folder>                      install here instead of the default folder
";

/// Starts the installed game; it keeps running after the installer closes.
pub fn launch(l: &Layout) {
    let _ = std::process::Command::new(l.game_exe()).args(l.game_args()).current_dir(&l.base).spawn();
}

/// Where the command line's lines go; `println!`/`eprintln!` outside the tests.
struct Console<'a> {
    out: &'a (dyn Fn(&str) + Sync),
    err: &'a (dyn Fn(&str) + Sync),
}

/// The whole program over its arguments; `window` opens the installer window. False is a failure exit.
fn run(
    args: &[String],
    sys: system::System,
    detect: impl FnOnce() -> Option<Layout>,
    window: impl FnOnce(Layout, Option<PathBuf>, bool, system::System) -> Result<(), String>,
    console: &Console<'_>,
) -> bool {
    let flag = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    if flag("--help") || flag("-h") {
        (console.out)(HELP.trim_end());
        return true;
    }
    let layout = match value("--dir").map(|d| Layout::new(d.into())).or_else(detect) {
        Some(l) => l,
        None => {
            (console.err)("cannot tell where to install: no home folder");
            return false;
        }
    };
    let zip: Option<PathBuf> = value("--zip").map(PathBuf::from);
    let uninstall = flag("--uninstall");

    if flag("--cli") {
        if uninstall {
            shortcuts::remove(&sys);
            install::uninstall(&layout);
            (console.out)(&format!("removed {}", layout.disc().display()));
            return true;
        }
        let cancel = AtomicBool::new(false);
        let report = |what: &str, frac: f32| (console.out)(&format!("[{:3.0}%] {what}", frac * 100.0));
        let job = install::Job { layout: &layout, sys: &sys, cancel: &cancel, report: &report, zip };
        return match install::install(&job) {
            Ok(()) => {
                (console.out)(&format!("installed in {}", layout.base.display()));
                true
            }
            Err(e) => {
                (console.err)(&format!("error: {e}"));
                false
            }
        };
    }
    match window(layout, zip, uninstall, sys) {
        Ok(()) => true,
        Err(e) => {
            (console.err)(&format!("cannot open the window ({e}); try --cli"));
            false
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let console = Console { out: &|s| println!("{s}"), err: &|s| eprintln!("{s}") };
    let ok = run(&args, system::System::real(), Layout::detect, gui::run, &console);
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
