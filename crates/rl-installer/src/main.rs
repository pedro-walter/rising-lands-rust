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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    if flag("--help") || flag("-h") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let layout = match value("--dir").map(|d| Layout::new(d.into())).or_else(Layout::detect) {
        Some(l) => l,
        None => {
            eprintln!("cannot tell where to install: no home folder");
            return ExitCode::FAILURE;
        }
    };
    let zip: Option<PathBuf> = value("--zip").map(PathBuf::from);
    let uninstall = flag("--uninstall");

    if flag("--cli") {
        if uninstall {
            shortcuts::remove();
            install::uninstall(&layout);
            println!("removed {}", layout.disc().display());
            return ExitCode::SUCCESS;
        }
        let cancel = AtomicBool::new(false);
        let report = |what: &str, frac: f32| println!("[{:3.0}%] {what}", frac * 100.0);
        let job = install::Job { layout: &layout, cancel: &cancel, report: &report, zip };
        return match install::install(&job) {
            Ok(()) => {
                println!("installed in {}", layout.base.display());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    match gui::run(layout, zip, uninstall) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cannot open the window ({e}); try --cli");
            ExitCode::FAILURE
        }
    }
}
