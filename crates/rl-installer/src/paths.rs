//! Where everything lives. The base folder is the game's own user directory (`userdir()` in `rising-lands`):
//! `%APPDATA%\rising-lands` (Roaming) on Windows, `$XDG_DATA_HOME/rising-lands` or `~/.local/share/rising-lands`
//! on Linux. Saves and options sit in its root; the installer only adds the folders below.

use std::{env, path::PathBuf};

pub const APP_DIR: &str = "rising-lands";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub base: PathBuf,
}

impl Layout {
    pub fn new(base: PathBuf) -> Self {
        Layout { base }
    }

    /// Same choice as the game, so that saves land in the folder the installer set up. `RL_USERDIR` wins.
    pub fn detect() -> Option<Self> {
        if let Some(d) = env::var_os("RL_USERDIR") {
            return Some(Layout::new(d.into()));
        }
        let home = |rel: &str| env::var_os("HOME").map(|h| PathBuf::from(h).join(rel));
        let base = if cfg!(windows) {
            env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            home("Library/Application Support")
        } else {
            env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home(".local/share"))
        };
        base.map(|b| Layout::new(b.join(APP_DIR)))
    }

    /// The extracted disc: the game's `RL_DISC`.
    pub fn disc(&self) -> PathBuf {
        self.base.join("disc")
    }
    /// The `INSTALHD` folder: the game's `RL_INSTALL`.
    pub fn install_dir(&self) -> PathBuf {
        self.disc().join("INSTALHD")
    }
    pub fn bin_dir(&self) -> PathBuf {
        self.base.join("bin")
    }
    pub fn game_exe(&self) -> PathBuf {
        self.bin_dir().join(if cfg!(windows) { "rising-lands.exe" } else { "rising-lands" })
    }
    /// A copy of the installer, kept for `--uninstall`.
    pub fn setup_exe(&self) -> PathBuf {
        self.bin_dir().join(if cfg!(windows) { "rising-lands-setup.exe" } else { "rising-lands-setup" })
    }
    pub fn icon_png(&self) -> PathBuf {
        self.bin_dir().join("rising-lands.png")
    }
    pub fn icon_ico(&self) -> PathBuf {
        self.bin_dir().join("rising-lands.ico")
    }
    /// Scratch space for the download; removed when the install ends.
    pub fn download_dir(&self) -> PathBuf {
        self.base.join("download")
    }
    pub fn is_installed(&self) -> bool {
        self.install_dir().join("RISING.EXE").is_file() && self.game_exe().is_file()
    }
    /// The command the shortcuts run: the game with its two data folders as arguments.
    pub fn game_args(&self) -> Vec<String> {
        vec![self.install_dir().display().to_string(), self.disc().display().to_string()]
    }
}

/// `$XDG_DATA_HOME` or `~/.local/share` (Linux shortcuts and icons).
pub fn xdg_data_home() -> Option<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

/// `%APPDATA%\Microsoft\Windows\Start Menu\Programs` (Windows).
pub fn start_menu_programs() -> Option<PathBuf> {
    env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_hang_off_the_base() {
        let l = Layout::new(PathBuf::from("/b"));
        assert_eq!(l.install_dir(), PathBuf::from("/b/disc/INSTALHD"));
        assert_eq!(l.game_args(), vec!["/b/disc/INSTALHD".to_string(), "/b/disc".to_string()]);
        assert!(!l.is_installed());
    }
}
