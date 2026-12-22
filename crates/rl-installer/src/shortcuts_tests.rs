use super::*;
use crate::kit::Tmp;
#[cfg(all(unix, not(target_os = "macos")))]
use crate::kit::system;

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn create_writes_an_executable_entry_in_the_data_home_and_remove_takes_both_menus_away() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tmp::new();
    let sys = system(&t.0);
    let l = Layout::new(t.join("base"));
    create(&l, &sys).unwrap();
    let entry = t.join("data/applications/rising-lands.desktop");
    assert_eq!(fs::read_to_string(&entry).unwrap(), desktop_entry(&l));
    assert_eq!(fs::metadata(&entry).unwrap().permissions().mode() & 0o777, 0o755);
    // The Windows folder of the Start Menu, and something beside it.
    fs::create_dir_all(t.join("menu/Rising Lands")).unwrap();
    fs::write(t.join("menu/other.lnk"), b"x").unwrap();
    remove(&sys);
    assert!(!entry.exists());
    assert!(!t.join("menu/Rising Lands").exists());
    assert!(t.join("menu/other.lnk").exists());
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn without_menu_folders_nothing_is_written_or_removed() {
    let t = Tmp::new();
    let mut sys = system(&t.0);
    (sys.data_home, sys.start_menu) = (None, None);
    create(&Layout::new(t.join("base")), &sys).unwrap();
    remove(&sys);
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 0);
}

#[test]
fn an_entry_that_cannot_be_written_is_an_error() {
    let t = Tmp::new();
    fs::write(t.join("data"), b"a file, not a folder").unwrap();
    assert!(create_linux(&Layout::new(t.join("base")), &t.join("data")).is_err());
}

#[test]
fn windows_arguments_are_quoted() {
    assert_eq!(windows_quote("C:\\a b"), "\"C:\\a b\"");
}
