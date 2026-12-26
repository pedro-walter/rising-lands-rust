use super::super::bytes::Out;
use super::*;
use crate::env_tests::temp_dir;
use std::sync::mpsc::channel;

fn exe() -> Vec<u8> {
    crate::pe::testing::exe(&[0xc3; 8], &["ExitProcess"])
}

fn start(date: u64) -> Start {
    let head = Head { build: "b".into(), rules: "fixed".into(), exe: 7, mission: 3, date, esp: 9, ..Head::default() };
    let ram = vec![(rl_mem::HEAP_BASE, vec![5; 0x2000]), (rl_mem::HEAP_BASE + 0x9000, vec![0; 0x1000])];
    Start { head, state: Frozen { host: vec![1, 2, 3], ram }, exe: exe() }
}

fn frames(n: u32) -> Job {
    let mut o = Out::default();
    (0..n).for_each(|clock| Frame { clock, ..Frame::default() }.write(&mut o));
    Job::Frames(n, o.0)
}

const LIMITS: Limits = Limits { files: 3, bytes: 1 << 20, frames: 10 };

/// Writes a recording of these jobs into `dir`; the error, if there was one.
fn written(dir: &Path, limits: Limits, date: u64, jobs: Vec<Job>) -> Option<String> {
    let (tx, rx) = channel();
    jobs.into_iter().for_each(|j| tx.send(j).unwrap());
    drop(tx);
    let failed = Arc::default();
    write(dir, limits, start(date), rx, &failed);
    failed.lock().unwrap().take()
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> =
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

#[test]
fn a_recording_is_read_as_it_was_written() {
    let dir = temp_dir("recording-file");
    fs::write(dir.join("a.dat"), "a").unwrap();
    let used = |n: &str| Job::Used(Named::Opened, n.into(), Some(dir.join("a.dat")));
    let jobs = vec![used("A.DAT"), frames(12), used("A.DAT"), used("B.DAT"), frames(8), Job::End, frames(1)];
    assert_eq!(written(&dir.join("r"), LIMITS, 5, jobs), None);
    let info = list(&dir.join("r"));
    assert_eq!((info.len(), info[0].frames, &info[0].head), (1, 20, &start(5).head));

    let mut r = Recording::read(&info[0].path).unwrap();
    assert_eq!((r.frames, r.broken_off, &r.head), (20, false, &start(5).head));
    let hash = content(Some(&dir.join("a.dat")));
    let one = |name: &str| Used { named: Named::Opened, name: name.into(), hash };
    assert_eq!(r.used, [one("A.DAT"), one("B.DAT")]);
    let (host, fresh) = r.state(Fresh::new(&exe()).unwrap()).unwrap();
    assert_eq!(host, [1, 2, 3]);
    assert!(fresh.changed((rl_mem::HEAP_BASE, vec![5; 0x2000])).is_empty());
    assert_eq!(r.next_piece().unwrap().len(), 12);
    assert_eq!(r.next_piece().unwrap()[7].clock, 7);
    assert!(r.next_piece().is_none());

    // Whatever byte is wrong, it is noticed or does not matter; what breaks off is good up to there.
    let data = fs::read(&info[0].path).unwrap();
    let bad = dir.join("bad.rlgame");
    for i in 0..data.len() {
        let mut d = data.clone();
        d[i] ^= 0x10;
        fs::write(&bad, d).unwrap();
        let whole = Recording::read(&bad).is_ok_and(|r| !r.broken_off && r.frames == 20);
        assert!(!whole, "byte {i}");
    }
    for n in 0..data.len() {
        fs::write(&bad, &data[..n]).unwrap();
        assert!(Recording::read(&bad).map_or(true, |r| r.broken_off), "{n} bytes");
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn there_are_only_so_many_and_none_too_large_or_too_short() {
    let dir = temp_dir("recording-limits");
    fs::write(dir.join("kept-by-hand.rlgame"), "x").unwrap();
    for date in 1..=5 {
        assert_eq!(written(&dir, LIMITS, date, vec![frames(10)]), None);
    }
    assert_eq!(written(&dir, LIMITS, 6, vec![frames(9), Job::End]), None, "too short");
    let dates: Vec<u64> = list(&dir).iter().map(|i| i.head.date).collect();
    assert_eq!(dates, [5, 4, 3], "the newest three, newest first");
    assert_eq!(names(&dir).len(), 4, "nothing else is left, and a file with another name stays");

    let small = Limits { bytes: 1, ..LIMITS };
    assert_eq!(written(&dir, small, 7, vec![frames(10), frames(10)]), None);
    assert_eq!(list(&dir)[0].frames, 10, "it ends where it is large enough");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_disk_that_takes_nothing_leaves_nothing_but_the_error() {
    let dir = temp_dir("recording-disk");
    fs::write(dir.join("r"), "a file, not a folder").unwrap();
    assert!(written(&dir.join("r"), LIMITS, 1, vec![frames(10)]).is_some());
    assert_eq!(fs::read(dir.join("r")).unwrap(), b"a file, not a folder");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_a_crash_left_is_completed_or_cleared_away() {
    let dir = temp_dir("recording-crash");
    assert_eq!(written(&dir, LIMITS, 1, vec![frames(10), frames(10)]), None);
    let whole = list(&dir).remove(0).path;
    let data = fs::read(&whole).unwrap();
    fs::remove_file(&whole).unwrap();
    // The end and some of the last frames are missing in one, all frames in the other; a third is still written.
    fs::write(dir.join("partida-0000000001-1.part"), &data[..data.len() - PIECE_HEAD - 5]).unwrap();
    fs::write(dir.join("partida-0000000002-1.part"), &data[..60]).unwrap();
    fs::write(dir.join("partida-0000000003-1.part"), &data[..60]).unwrap();
    let busy = File::open(dir.join("partida-0000000003-1.part")).unwrap();
    busy.try_lock().unwrap();
    assert_eq!(written(&dir, LIMITS, 9, vec![Job::End]), None);
    assert_eq!(names(&dir), ["partida-0000000001-1.rlgame", "partida-0000000003-1.part"]);
    let r = Recording::read(&dir.join("partida-0000000001-1.rlgame")).unwrap();
    assert_eq!((r.frames, r.broken_off), (10, false));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_recording_is_kept_under_a_name_that_none_is_deleted_by() {
    let dir = temp_dir("recording-keep");
    let one = |date| assert_eq!(written(&dir, LIMITS, date, vec![frames(20), Job::End]), None);
    one(1);
    let first = list(&dir).remove(0);
    assert!(!first.kept());
    let kept = keep(&first.path).unwrap();
    assert_eq!(keep(&kept).unwrap(), kept, "again");
    (2..7).for_each(one);
    let all = list(&dir);
    assert_eq!(
        all.iter().map(|i| (i.head.date, i.kept())).collect::<Vec<_>>(),
        [(6, false), (5, false), (4, false), (1, true)]
    );
    // Another file is not overwritten.
    fs::copy(&kept, &first.path).unwrap();
    assert!(keep(&first.path).is_err() && first.path.exists());
    assert!(keep(&dir.join("partida-none.rlgame")).is_err());
}

#[test]
fn a_head_without_a_map_is_read() {
    let head = Head { map: "CRANE".into(), ..start(4).head };
    let b = head.write();
    assert_eq!(Head::read(&b).as_ref(), Some(&head));
    // As the first recordings had it.
    let old = &b[..b.len() - "CRANE".len() - 1];
    assert_eq!(Head::read(old), Some(Head { map: String::new(), ..head }));
}
