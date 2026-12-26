//! The imports that answer fixed values or pass through to the heap and files.

use super::*;

#[test]
fn fixed_answers_heap_blocks_and_file_handles() {
    let dir = std::env::temp_dir().join(format!("rl-host-imports-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("install")).unwrap();
    std::fs::write(dir.join("install/A.TXT"), b"0123456789").unwrap();
    std::fs::write(dir.join("install/T.INI"), "[S]\nn=42x\nbad=x\n").unwrap();
    let mut vfs = Vfs::new(dir.join("install"), dir.join("disc"), dir.join("overlay"));
    let (mut err, mut notices) = (0, Notices::default());
    let mut ini = crate::ini::IniCache::default();
    let (mut win, cd) = (WindowTable::default(), crate::audio::Shared::default());
    let mut objects = Objects::default();
    let (mut cursor, mut reported) = ((1, 2), (3, 4));
    let mut w = Imports {
        vfs: &mut vfs,
        last_error: &mut err,
        notices: &mut notices,
        ini: &mut ini,
        clock: Box::new(FixedClock(1234)),
        win: &mut win,
        cd: &cd,
        objects: &mut objects,
        cursor: &mut cursor,
        reported_cursor: &mut reported,
        block_edges: false,
        tape: None,
    };
    let mut heap = Heap::default();

    assert_eq!(w.time_get_time(), 1234);
    let a = w.global_alloc(&mut heap, 0, 20);
    assert_eq!(heap.size(a), Some(32));
    assert_eq!((w.global_lock(a), w.global_handle(a), w.global_unlock(a)), (a, a, 1));
    assert_eq!(w.global_free(&mut heap, a), 0);
    assert_eq!(heap.size(a), None);
    assert_eq!(w.global_compact(5), GLOBAL_COMPACT);
    assert_eq!(w.global_memory_status(), MEMORY_STATUS);
    assert_eq!(w.get_user_name(), (1, b"player\0".to_vec(), 7));
    assert_eq!(w.get_computer_name(), (1, b"RISING\0".to_vec(), 6));
    assert_eq!(w.get_version(), WINDOWS_VERSION);
    assert_eq!(w.get_module_handle(), MODULE_HANDLE);
    assert_eq!(w.get_module_file_name(64), (20, b"C:\\RISING\\RISING.EXE\0".to_vec()));
    assert_eq!(w.get_current_thread_id(), THREAD_ID);
    assert_eq!(w.get_std_handle(0xffff_fff5), 0xffff_fff5);
    assert_eq!((w.load_library("WINNLS32.DLL"), w.get_proc_address(0, "x"), w.free_library(1)), (0, 0, 0));
    assert_eq!(w.set_error_mode(1), 0);
    assert_eq!(["C:\\", "d:", "E:", ""].map(|r| w.get_drive_type(r)), [3, 5, 1, 1]);
    assert_eq!(w.get_volume_information("d:\\").map(|v| v.label), Some(DISC_LABEL.to_string()));
    assert!(w.get_volume_information("C:\\").is_none());
    assert_eq!(w.get_private_profile_int("S", "n", 7, "t.ini"), 42);
    assert_eq!(w.get_private_profile_int("S", "none", 7, "t.ini"), 7);
    assert_eq!(w.fix_profile_value("t.ini", "S", "bad"), Some(Some("x".into())));
    assert_eq!(w.fix_profile_value("t.ini", "S", "no"), Some(None));

    let h = w.lopen("C:\\A.TXT", 0);
    assert_ne!(h, INVALID);
    assert_eq!(w.hread(h, 4), (4, b"0123".to_vec()));
    w.llseek(h, 8, 0);
    assert_eq!(w.hread(h, 4), (2, b"89".to_vec()));
    w.lclose(h);
    assert_eq!(w.hread(h, 4), (INVALID, Vec::new()));
    assert_eq!(w.lopen("C:\\NONE", 0), INVALID);
    // A file opened to be written is not a file read.
    assert_ne!(w.lopen("C:\\A.TXT", 2), INVALID);
    assert_eq!(w.notices.files_read, ["C:\\A.TXT"]);
    std::fs::remove_dir_all(&dir).unwrap();
}
