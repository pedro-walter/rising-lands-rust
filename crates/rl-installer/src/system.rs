//! What the installer takes from the machine around it: the site, the game binary, its own file and the folders
//! the shortcuts go to. The tests give their own, so that they touch neither the network nor the real menu.

use crate::{download, install, paths};
use std::{env, path::PathBuf};

pub struct System {
    pub download_url: String,
    pub image_url: String,
    /// SHA-1 the disc's `RISING.EXE` must have.
    pub exe_sha1: &'static str,
    /// The game built into the installer; empty means `rising-lands` next to `installer`.
    pub embedded_game: &'static [u8],
    /// The running installer, copied for `--uninstall`.
    pub installer: Option<PathBuf>,
    /// `paths::xdg_data_home` (Linux shortcuts).
    pub data_home: Option<PathBuf>,
    /// `paths::start_menu_programs` (Windows shortcuts).
    pub start_menu: Option<PathBuf>,
}

impl System {
    pub fn real() -> Self {
        let var = |k: &str| env::var_os(k);
        System {
            download_url: download::DOWNLOAD_URL.into(),
            image_url: download::IMAGE_URL.into(),
            exe_sha1: install::EXE_SHA1,
            embedded_game: install::EMBEDDED_GAME,
            installer: env::current_exe().ok(),
            data_home: paths::xdg_data_home(&var),
            start_menu: paths::start_menu_programs(&var),
        }
    }
}
