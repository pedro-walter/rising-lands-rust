use super::*;

fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    |k| pairs.iter().find(|p| p.0 == k).map(|p| p.1.into())
}

fn base(pairs: &'static [(&'static str, &'static str)]) -> Option<PathBuf> {
    Layout::detect_from(&env_of(pairs)).map(|l| l.base)
}

#[test]
fn rl_userdir_wins_and_is_taken_as_it_is() {
    assert_eq!(base(&[("RL_USERDIR", "/u"), ("HOME", "/h"), ("XDG_DATA_HOME", "/x")]), Some("/u".into()));
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn linux_takes_xdg_data_home_and_else_the_home_folder() {
    assert_eq!(base(&[("XDG_DATA_HOME", "/x"), ("HOME", "/h")]), Some("/x/rising-lands".into()));
    assert_eq!(base(&[("HOME", "/h")]), Some("/h/.local/share/rising-lands".into()));
    assert_eq!(base(&[]), None);
}

#[test]
fn detect_reads_the_process_environment() {
    assert_eq!(Layout::detect(), Layout::detect_from(&|k| env::var_os(k)));
}

#[test]
fn menu_folders_come_from_the_environment() {
    assert_eq!(xdg_data_home(&env_of(&[("XDG_DATA_HOME", "/x"), ("HOME", "/h")])), Some("/x".into()));
    assert_eq!(xdg_data_home(&env_of(&[("HOME", "/h")])), Some("/h/.local/share".into()));
    assert_eq!(xdg_data_home(&env_of(&[])), None);
    let menu = start_menu_programs(&env_of(&[("APPDATA", "/a")])).unwrap();
    assert_eq!(menu, PathBuf::from("/a").join(r"Microsoft\Windows\Start Menu\Programs"));
    assert_eq!(start_menu_programs(&env_of(&[("HOME", "/h")])), None);
}

#[test]
fn the_files_in_bin_have_their_names() {
    let l = Layout::new("/b".into());
    let exe = if cfg!(windows) { ".exe" } else { "" };
    assert_eq!(l.game_exe(), PathBuf::from(format!("/b/bin/rising-lands{exe}")));
    assert_eq!(l.setup_exe(), PathBuf::from(format!("/b/bin/rising-lands-setup{exe}")));
    assert_eq!(l.icon_png(), PathBuf::from("/b/bin/rising-lands.png"));
    assert_eq!(l.icon_ico(), PathBuf::from("/b/bin/rising-lands.ico"));
    assert_eq!(l.download_dir(), PathBuf::from("/b/download"));
}

#[test]
fn installed_means_both_the_disc_exe_and_the_game() {
    let t = crate::kit::Tmp::new();
    let l = Layout::new(t.0.clone());
    std::fs::create_dir_all(l.install_dir()).unwrap();
    std::fs::write(l.install_dir().join("RISING.EXE"), b"x").unwrap();
    assert!(!l.is_installed(), "no game binary yet");
    std::fs::create_dir_all(l.bin_dir()).unwrap();
    std::fs::write(l.game_exe(), b"x").unwrap();
    assert!(l.is_installed());
    std::fs::remove_file(l.install_dir().join("RISING.EXE")).unwrap();
    assert!(!l.is_installed(), "no disc exe");
}
