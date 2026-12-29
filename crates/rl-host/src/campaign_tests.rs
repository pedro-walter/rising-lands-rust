use super::*;
use crate::vfs::{Slots, Vfs};
use std::time::Duration;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Dir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

fn dir(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("rl-campaign-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// The head of a save of the last format.
fn save(mission: u8, name: &str) -> Vec<u8> {
    let mut v = b"SAV6".to_vec();
    v.extend(name.bytes());
    v.resize(0x24, 0);
    v.push(mission);
    v.extend([0; 40]);
    v
}

fn put(path: &Path, data: &[u8], age: u64) {
    fs::write(path, data).unwrap();
    let t = SystemTime::now() - Duration::from_secs(age);
    File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
}

/// Every file under `d`, with what it holds.
fn all(d: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();
    for e in fs::read_dir(d).into_iter().flatten().flatten() {
        let name = e.file_name().into_string().unwrap();
        match e.path().is_dir() {
            true => v.extend(all(&e.path()).into_iter().map(|(n, b)| (format!("{name}/{n}"), b))),
            false => v.push((name, fs::read(e.path()).unwrap())),
        }
    }
    v.sort();
    v
}

fn vfs(user: &Path, slots: Option<Slots>) -> Vfs {
    let mut v = Vfs::new(user.join("no-install"), user.join("no-disc"), user.to_path_buf());
    v.slots = slots;
    v
}

fn write(v: &mut Vfs, path: &str, data: &[u8]) {
    let h = v.open(path, true, true).unwrap();
    assert_eq!(v.write(h, data), data.len());
    assert!(v.close(h));
}

fn read(v: &mut Vfs, path: &str) -> Option<Vec<u8>> {
    let h = v.open(path, false, false)?;
    let mut b = Vec::new();
    v.file(h).unwrap().read_to_end(&mut b).unwrap();
    v.close(h);
    Some(b)
}

#[test]
fn campaign_text_survives_a_round_trip_with_what_it_does_not_know() {
    let d = dir("text");
    let mut c = Campaign::automatic(&d);
    assert_eq!((c.dir.clone(), c.older_saves, c.rules.clone()), (d.join("campaigns/0"), true, None));
    assert_eq!(all(&d), [], "nothing is written until the campaign is stored");
    c.name = "uma\nlinha".into();
    (c.created, c.played, c.rules) = (5, 7, Some("fixed-no-c40".into()));
    c.unknown = vec!["color=red".into(), "remark".into()];
    c.store().unwrap();
    c.name = "uma linha".into();
    assert_eq!(Campaign::read(&c.dir).unwrap(), c);
    assert_eq!(Campaign::automatic(&d), c, "the same one the next time");
}

#[test]
fn the_automatic_campaign_is_found_without_its_text() {
    let d = dir("automatic");
    let other = Campaign { name: "B".into(), ..Campaign::new(d.join("campaigns/1")) };
    assert!(!other.older_saves);
    other.store().unwrap();
    let c = Campaign::automatic(&d);
    c.store().unwrap();
    assert_eq!(Campaign::all(&d), [c.clone(), other]);
    fs::write(c.dir.join("save1.sav"), "mine").unwrap();
    fs::remove_file(c.dir.join(FILE)).unwrap();
    assert_eq!(Campaign::automatic(&d), c);
}

/// The owner's rule: the saves from before campaigns are seen and loaded, and never touched.
#[test]
fn older_saves_show_in_the_slots_and_are_never_touched() {
    let d = dir("older");
    fs::write(d.join("save0.sav"), "old 0").unwrap();
    fs::write(d.join("SAVE3.SAV"), "old 3").unwrap();
    let before = all(&d);
    let c = Campaign::automatic(&d);
    let mut v = vfs(&d, Some(Slots { dir: c.dir.clone(), older_saves: c.older_saves }));
    assert_eq!(read(&mut v, "save0.sav").unwrap(), b"old 0");
    assert_eq!(read(&mut v, "C:\\RISING\\Save3.sav").unwrap(), b"old 3");
    assert_eq!(read(&mut v, "save1.sav"), None);
    assert_eq!(all(&d), before, "looking writes nothing");
    write(&mut v, "save3.sav", b"new 3");
    write(&mut v, "save1.sav", b"new 1");
    assert_eq!(read(&mut v, "save3.sav").unwrap(), b"new 3");
    assert_eq!(read(&mut v, "save1.sav").unwrap(), b"new 1");
    assert_eq!(read(&mut v, "save0.sav").unwrap(), b"old 0");
    // Open for writing without starting afresh, and a delete.
    let h = v.open("save0.sav", true, false).unwrap();
    assert_eq!(v.write(h, b"NEW"), 3);
    v.close(h);
    assert_eq!(read(&mut v, "save0.sav").unwrap(), b"NEW 0");
    assert!(v.delete("save3.sav"));
    assert!(!v.delete("save3.sav"), "the older one is left, and stays");
    assert_eq!(read(&mut v, "save3.sav").unwrap(), b"old 3");
    let now = all(&d);
    assert!(before.iter().all(|f| now.contains(f)), "{now:?}");
    let names: Vec<_> = now.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(names, ["SAVE3.SAV", "campaigns/0/save0.sav", "campaigns/0/save1.sav", "save0.sav"]);
}

#[test]
fn the_slots_have_their_places_in_the_games_list() {
    let names = (1..=10).map(|i| format!("SAVE{}.sav", i % 10));
    assert!(names.map(|n| slot_of(&n)).eq((0..10).map(Some)));
    for n in ["save10.sav", "save.sav", "save1.sav.new", "xsave1.sav"] {
        assert_eq!(slot_of(n), None, "{n}");
    }
}

#[test]
fn another_campaign_has_only_its_own_slots() {
    let d = dir("own");
    fs::write(d.join("save0.sav"), "old").unwrap();
    let mut v = vfs(&d, Some(Slots { dir: d.join("campaigns/2"), older_saves: false }));
    assert_eq!(read(&mut v, "save0.sav"), None);
    // Only the ten slots are the campaign's.
    write(&mut v, "save10.sav", b"a");
    write(&mut v, "options.bin", b"b");
    write(&mut v, "sub\\save0.sav", b"c");
    write(&mut v, "save2.sav\\x", b"d");
    let names: Vec<_> = all(&d).into_iter().map(|f| f.0).collect();
    assert_eq!(names, ["options.bin", "save0.sav", "save10.sav", "save2.sav/x", "sub/save0.sav"]);
    // Without a campaign the slots are where they always were.
    let mut v = vfs(&d, None);
    write(&mut v, "save0.sav", b"mine");
    assert_eq!(fs::read(d.join("save0.sav")).unwrap(), b"mine");
}

#[test]
fn a_slot_is_replaced_only_by_a_whole_save() {
    let d = dir("whole");
    let slots = || Some(Slots { dir: d.join("campaigns/0"), older_saves: true });
    let mut v = vfs(&d, slots());
    write(&mut v, "save2.sav", b"first");
    // The game stops in the middle of a save.
    let h = v.open("save2.sav", true, true).unwrap();
    v.write(h, b"ha");
    assert_eq!(fs::read(d.join("campaigns/0/save2.sav")).unwrap(), b"first");
    drop(v);
    let mut v = vfs(&d, slots());
    assert_eq!(read(&mut v, "save2.sav").unwrap(), b"first");
    assert!(!v.save_failed);
    // The last step fails: something that cannot be replaced is in the way.
    fs::create_dir_all(d.join("campaigns/0/save4.sav/x")).unwrap();
    let h = v.open("save4.sav", true, true).unwrap();
    v.write(h, b"lost");
    v.close(h);
    assert!(v.save_failed);
    assert!(!d.join("campaigns/0/save4.sav.new").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_leaves_the_old_save() {
    let d = dir("full");
    let mut v = vfs(&d, Some(Slots { dir: d.join("c"), older_saves: false }));
    write(&mut v, "save0.sav", b"first");
    // `/dev/full` takes no byte.
    std::os::unix::fs::symlink("/dev/full", d.join("c/save0.sav.new")).unwrap();
    let h = v.open("save0.sav", true, true).unwrap();
    assert_eq!(v.write(h, b"second"), 0);
    v.close(h);
    assert!(v.save_failed);
    assert_eq!(read(&mut v, "save0.sav").unwrap(), b"first");
    // The same for the host's own files.
    std::os::unix::fs::symlink("/dev/full", d.join("c/save0.sav.new")).unwrap();
    assert!(write_whole(&d.join("c/save0.sav"), b"second").is_err());
    assert_eq!(read(&mut v, "save0.sav").unwrap(), b"first");
    assert!(!d.join("c/save0.sav.new").exists());
}

#[test]
fn the_last_three_autosaves_are_kept() {
    let d = dir("auto");
    let c = Campaign::automatic(&d);
    assert!(c.autosave(1, b"x").is_err(), "the folder is not there");
    c.store().unwrap();
    // Not the game's: they stay, and count for nothing.
    for f in ["auto.sav", "auto7x.sav", "auto000009.txt", "save1.sav", "mission01.sav"] {
        fs::write(c.dir.join(f), f).unwrap();
    }
    for i in 1..=5u8 {
        c.autosave(c.last_autosave() + 1, &[i]).unwrap();
        let v: Vec<_> = c.autosaves().iter().map(|(_, p)| fs::read(p).unwrap()[0]).collect();
        assert_eq!(v, (i.saturating_sub(2).max(1)..=i).collect::<Vec<_>>());
    }
    assert_eq!(all(&c.dir).len(), 3 + 5 + 1);
    // One that cannot be written costs none of them.
    fs::create_dir(c.dir.join("auto000006.sav.new")).unwrap();
    assert!(c.autosave(6, b"x").is_err());
    assert_eq!(c.autosaves().iter().map(|a| a.0).collect::<Vec<_>>(), [3, 4, 5]);
}

/// P6-74: the rules of an autosave are known as long as its file is there, also when later ones could not be written.
#[test]
fn a_kept_autosave_keeps_its_rules() {
    let d = dir("auto-rules");
    let mut c = Campaign::skirmishes(&d);
    c.store().unwrap();
    let files = |c: &Campaign| c.made.iter().map(|m| m.file[4..10].parse().unwrap()).collect::<Vec<u32>>();
    for n in 1..=3 {
        c.note(&Campaign::autosave_name(n), &[n as u8], "original", None);
        c.autosave(n, &[n as u8]).unwrap();
    }
    (4..=6).for_each(|n| c.note(&Campaign::autosave_name(n), &[n as u8], "original", None));
    assert_eq!(files(&c), [1, 2, 3, 4, 5, 6]);
    for n in 7..=10 {
        c.note(&Campaign::autosave_name(n), &[n as u8], "original", None);
        c.autosave(n, &[n as u8]).unwrap();
        let there: Vec<_> = c.autosaves().iter().map(|a| a.0).collect();
        assert!(there.len() == 3 && there.iter().all(|n| files(&c).contains(n)), "{n}: {there:?}");
    }
    // The one that has just gone, at the most, is still listed.
    assert_eq!(files(&c), [7, 8, 9, 10]);
}

#[test]
fn the_newest_save_is_found_whatever_its_kind() {
    let d = dir("newest");
    let mut c = Campaign::automatic(&d);
    assert_eq!(c.newest(&d), None);
    put(&d.join("save4.sav"), &save(2, "Mission 2(1)"), 500);
    let n = c.newest(&d).unwrap();
    assert_eq!((n.kind, n.mission, n.name.as_str()), (Kind::Older(3), 2, "Mission 2(1)"));
    assert_eq!(n.path, d.join("save4.sav"));
    c.store().unwrap();
    put(&c.checkpoint(3), &save(3, "c"), 400);
    assert_eq!(c.newest(&d).unwrap().kind, Kind::Checkpoint(3));
    put(&c.dir.join("auto000002.sav"), &save(3, "a"), 300);
    assert_eq!(c.newest(&d).unwrap().kind, Kind::Autosave(2));
    put(&c.dir.join("save1.sav"), &save(3, "s"), 200);
    assert_eq!(c.newest(&d).unwrap().kind, Kind::Slot(0));
    // The older one is there too, though the game's own list has only the campaign's.
    put(&d.join("save1.sav"), &save(9, "old"), 250);
    assert_eq!(c.newest(&d).unwrap().mission, 3);
    // Not saved games: empty, cut short, unfinished.
    put(&c.dir.join("save5.sav"), b"", 50);
    put(&c.dir.join("save6.sav"), &save(4, "x")[..0x24], 50);
    put(&c.dir.join("save7.sav.new"), &save(4, "x"), 50);
    assert_eq!(c.newest(&d).unwrap().kind, Kind::Slot(0));
    // The older formats: no name, and no head.
    put(&c.dir.join("save8.sav"), &[b"SAV2".as_slice(), &[6; 40]].concat(), 40);
    let n = c.newest(&d).unwrap();
    assert_eq!((n.mission, n.name.as_str()), (6, ""));
    put(&c.dir.join("save9.sav"), &[7; 40], 30);
    assert_eq!(c.newest(&d).unwrap().mission, 7);
    let kinds: Vec<_> = c.saves(&d).iter().map(|s| s.kind).collect();
    use Kind::*;
    assert_eq!(kinds, [Slot(8), Slot(7), Slot(0), Older(0), Autosave(2), Checkpoint(3), Older(3)]);
    c.older_saves = false;
    assert_eq!(c.saves(&d).len(), 5, "another campaign does not have the older ones");
}

#[test]
fn the_writer_runs_one_after_the_other_and_tells_an_error_once() {
    let d = dir("writer");
    let mut w = Writer::default();
    let f = d.join("f");
    for i in 0..4u8 {
        let f = f.clone();
        w.start(move || write_whole(&f, &[i]));
    }
    let bad = d.join("no/f");
    w.start(move || write_whole(&bad, &[9]));
    // The next one does not hide the error, nor does the error keep it from running.
    let (go, held) = std::sync::mpsc::channel();
    let g = f.clone();
    w.start(move || held.recv().map_err(io::Error::other).and_then(|()| write_whole(&g, &[4])));
    assert!(w.poll().is_ok(), "nobody waits for it");
    go.send(()).unwrap();
    while w.job.as_ref().is_some_and(|j| !j.is_finished()) {
        std::thread::yield_now();
    }
    assert_eq!(fs::read(&f).unwrap(), [4]);
    assert!(w.poll().is_err());
    assert!(w.poll().is_ok());
    let g = f.clone();
    w.start(move || write_whole(&g, &[5]));
    drop(w);
    assert_eq!(fs::read(&f).unwrap(), [5], "dropping it waits");
}

/// P6-59: `campaign.txt` has the rules each save was made under, one entry for a file and three for the autosaves.
#[test]
fn the_rules_of_each_save_are_kept_beside_it() {
    let d = dir("made");
    let mut c = Campaign::automatic(&d);
    c.unlisted = Some("fixed".into());
    c.unknown = vec!["save=broken".into(), "save=a zz fixed".into(), "save=a 1 fixed more".into()];
    c.note("save1.sav", b"one", "fixed", None);
    for i in 1..=5u8 {
        c.note(&Campaign::autosave_name(i.into()), &[i], "fixed", None);
    }
    c.note("mission01.sav", b"start", "original", None);
    c.note("save1.sav", b"two", "fixed-no-c40", None);
    let names: Vec<_> = c.made.iter().map(|m| (m.file.as_str(), m.rules.as_str())).collect();
    let autos = ["auto000003.sav", "auto000004.sav", "auto000005.sav"].map(|f| (f, "fixed"));
    assert_eq!(names, [&autos[..], &[("mission01.sav", "original"), ("save1.sav", "fixed-no-c40")]].concat());
    assert_eq!(c.made.last().unwrap().print, fingerprint(b"two"));
    c.store().unwrap();
    assert_eq!(Campaign::read(&c.dir).unwrap(), c);
}

/// P6-64: the number of rivals of mission 9 is a line of its own, which goes with the save it was noted for.
#[test]
fn the_rivals_of_mission_9_are_kept_beside_its_saves() {
    let d = dir("rivals");
    let mut c = Campaign::automatic(&d);
    c.unknown =
        ["rivals=broken", "rivals=a zz 1", "rivals=a 1 4", "rivals=a 1 -1", "rivals=a 1 1 1"].map(String::from).into();
    let nine = |tag: &str| save(9, tag);
    c.note("save1.sav", &nine("one"), "fixed", Some(2));
    c.note("save2.sav", &save(8, "eight"), "fixed", Some(2));
    c.note("mission09.sav", &nine("start"), "original", Some(0));
    c.note("save3.sav", &nine("none"), "fixed", None);
    c.note("save4.sav", &nine("more"), "fixed", Some(4));
    let rivals = |c: &Campaign| c.made.iter().map(|m| m.rivals).collect::<Vec<_>>();
    assert_eq!(rivals(&c), [Some(2), None, Some(0), None, None]);
    c.store().unwrap();
    assert_eq!(Campaign::read(&c.dir).unwrap(), c);
    let text = fs::read_to_string(c.dir.join(FILE)).unwrap();
    // A build that does not know the line reads this `save=` and keeps the other as it is, at the end; if it writes
    // the file over, or another save under the name, the line stays behind and says nothing.
    let print = fingerprint(&nine("one"));
    let (made, line) = (format!("save=save1.sav {print:016x} fixed\n"), format!("rivals=save1.sav {print:016x} 2\n"));
    assert!(text.contains(&made) && text.contains(&line), "{text}");
    let older = |made: &str| fs::write(c.dir.join(FILE), format!("{made}name=\n{line}")).unwrap();
    older(&made);
    assert_eq!(rivals(&Campaign::read(&c.dir).unwrap()), [Some(2)]);
    older(&made.replace("save1", "save2"));
    assert_eq!(rivals(&Campaign::read(&c.dir).unwrap()), [None]);
    older("save=save1.sav 1 fixed\n");
    let read = Campaign::read(&c.dir).unwrap();
    assert_eq!((rivals(&read), read.unknown.len()), (vec![None], 0));
}

#[test]
fn a_fingerprint_tells_saves_apart() {
    let long: Vec<u8> = (1..=100).collect();
    let mut all = vec![fingerprint(b""), fingerprint(&[0]), fingerprint(&[0; 8]), fingerprint(&[0; 9])];
    for i in 0..100 {
        let mut other = long.clone();
        other[i] ^= 1;
        all.extend([fingerprint(&other), fingerprint(&long[..i + 1])]);
    }
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n);
    assert_eq!(fingerprint(&long), fingerprint(&long.clone()));
}

/// The host is told of a campaign's slot once it is whole, not of another file.
#[test]
fn a_slot_written_whole_is_told() {
    let d = dir("told");
    let mut v = vfs(&d, Some(Slots { dir: d.join("c"), older_saves: false }));
    write(&mut v, "other.sav", b"a");
    let h = v.open("save2.sav", true, true).unwrap();
    v.write(h, b"b");
    assert!(v.saved.is_empty(), "not yet");
    v.close(h);
    assert_eq!(v.saved, [d.join("c/save2.sav")]);
    read(&mut v, "save2.sav");
    assert_eq!(v.saved.len(), 1);
}

#[test]
fn a_skirmish_is_not_what_continues_a_campaign() {
    let d = dir("skirmish");
    let c = Campaign::create(&d, "A", None, SystemTime::now()).unwrap();
    put(&c.dir.join("save1.sav"), &save(51, "s"), 0);
    assert_eq!(c.newest(&d), None);
    put(&c.checkpoint(25), &save(25, "c"), 90);
    put(&c.dir.join("save2.sav"), &save(50, "map"), 10);
    put(&c.dir.join("save3.sav"), &save(255, "x"), 5);
    assert_eq!(c.newest(&d).unwrap().kind, Kind::Checkpoint(25));
    assert_eq!(c.saves(&d).len(), 4, "the list has all of them");
}

/// P6-48: the skirmishes are none of the campaigns, and those saved in a campaign's slots, or before there were
/// campaigns, are still found.
#[test]
fn the_skirmishes_have_a_folder_and_a_list_of_their_own() {
    let d = dir("skirmishes");
    assert_eq!(Campaign::saved_skirmishes(&d), []);
    let c = Campaign::create(&d, "A", None, SystemTime::now()).unwrap();
    let own = Campaign::skirmishes(&d);
    assert!(own.is_skirmishes() && !c.is_skirmishes() && !own.older_saves && !own.dir.exists());
    own.store().unwrap();
    put(&own.dir.join("save1.sav"), &save(51, "new"), 5);
    put(&own.dir.join("save2.sav"), &save(4, "none"), 1);
    put(&c.dir.join("save3.sav"), &save(51, "in A"), 90);
    put(&c.dir.join("save4.sav"), &save(50, "map"), 1);
    put(&d.join("save5.sav"), &save(51, "old"), 50);
    let all: Vec<_> = Campaign::saved_skirmishes(&d).into_iter().map(|(c, s)| (c.dir, s.name)).collect();
    let automatic = d.join("campaigns/0");
    assert_eq!(all, [(own.dir.clone(), "new".into()), (automatic, "old".into()), (c.dir.clone(), "in A".into())]);
    assert_eq!(Campaign::all(&d), std::slice::from_ref(&c));
    // P6-74: neither has the other's autosaves.
    own.autosave(1, &save(51, "own auto")).unwrap();
    c.autosave(1, &save(4, "auto of A")).unwrap();
    let autos: Vec<_> =
        Campaign::saved_skirmishes(&d).into_iter().filter(|(_, s)| s.kind == Kind::Autosave(1)).collect();
    assert_eq!(autos.iter().map(|(c, s)| (&c.dir, &*s.name)).collect::<Vec<_>>(), [(&own.dir, "own auto")]);
    assert_eq!(c.newest(&d).unwrap().name, "auto of A");
    assert!(c.saves(&d).iter().all(|s| s.name != "own auto"));
}

#[test]
fn each_new_campaign_has_a_folder_of_its_own() {
    let d = dir("create");
    put(&d.join("save1.sav"), &save(1, "old"), 5);
    let now = UNIX_EPOCH + Duration::from_secs(77);
    let make = |name: &str| Campaign::create(&d, name, Some("fixed".into()), now).unwrap();
    let a = make("Uma=só / ..\\ \u{1f600}");
    assert_eq!((a.dir.clone(), a.created, a.played), (d.join("campaigns/1"), 77, 77));
    assert_eq!(Campaign::read(&a.dir).unwrap(), a, "a name is no path, and comes back as it was");
    assert!(!a.older_saves && a.saves(&d).is_empty());
    // One name for two, a number that is not free, and a number that only a deleted one had.
    let b = make(&a.name);
    assert_eq!((b.dir.clone(), &b.name), (d.join("campaigns/2"), &a.name));
    fs::write(d.join("campaigns/7"), "a file").unwrap();
    assert_eq!(make("C").dir, d.join("campaigns/8"));
    make("D").delete().unwrap();
    assert_eq!(make("E").dir, d.join("campaigns/10"));
    let names: Vec<_> = Campaign::all(&d).into_iter().map(|c| c.name).collect();
    assert_eq!(names, [a.name.as_str(), "E", &b.name, "C"]);
}

#[test]
fn a_campaign_that_cannot_be_written_leaves_nothing() {
    let d = dir("create-fails");
    fs::write(d.join(FOLDER), "in the way").unwrap();
    assert!(Campaign::create(&d, "A", None, SystemTime::now()).is_err());
    assert_eq!(all(&d), [(FOLDER.into(), b"in the way".to_vec())]);
}

/// Unless the tests run as root, for whom every folder can be written.
#[cfg(unix)]
#[test]
fn a_folder_without_leave_to_write_is_an_error() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("read-only");
    let c = Campaign::create(&d, "A", None, SystemTime::now()).unwrap();
    let folder = d.join(FOLDER);
    let mode = |m| fs::set_permissions(&folder, fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let root = fs::write(folder.join("x"), "").is_ok();
    let done = (Campaign::create(&d, "B", None, SystemTime::now()).is_err(), c.delete().is_err());
    mode(0o755);
    assert!(root || done == (true, true), "{done:?}");
    assert!(root || Campaign::all(&d) == [c]);
    // Its own folder is there, but nothing can be written into it.
    let half = folder.join("9");
    fs::create_dir(&half).unwrap();
    fs::set_permissions(&half, fs::Permissions::from_mode(0o555)).unwrap();
    assert!(root || Campaign::new(half.clone()).begin().is_err() && !half.exists());
}

#[test]
fn a_deleted_campaign_is_moved_and_the_older_one_stays() {
    let d = dir("delete");
    put(&d.join("save3.sav"), &save(1, "old"), 5);
    let c = Campaign::create(&d, "A", None, SystemTime::now()).unwrap();
    put(&c.dir.join("save1.sav"), &save(2, "mine"), 5);
    let before = all(&c.dir);
    assert_eq!(c.delete().unwrap(), d.join("campaigns/.deleted/1"));
    assert_eq!(all(&d.join("campaigns/.deleted/1")), before);
    assert!(Campaign::all(&d).is_empty() && !c.dir.exists());
    // Whatever lies about in there.
    fs::copy(d.join("campaigns/.deleted/1").join(FILE), d.join("campaigns/.deleted").join(FILE)).unwrap();
    assert!(Campaign::all(&d).is_empty());
    fs::remove_file(d.join("campaigns/.deleted").join(FILE)).unwrap();
    assert!(c.delete().is_err(), "it is not there any more");
    // Another folder of the same number does not take its place.
    c.store().unwrap();
    assert_eq!(c.delete().unwrap(), d.join("campaigns/.deleted/1-2"));
    assert_eq!(all(&d.join("campaigns/.deleted/1")), before);
    let older = Campaign::automatic(&d);
    older.store().unwrap();
    let before = all(&d);
    assert!(!older.deletable() && older.delete().is_err());
    assert_eq!(all(&d), before);
}

#[test]
fn a_damaged_text_does_not_hide_the_saves() {
    let d = dir("damaged");
    let broken: [&[u8]; 4] = [b"", b"\xff\xfe\0\0", b"name\nrules\ncreated=x\n=\n", b"name=\xe7 b\nplayed=-1"];
    for (i, text) in broken.iter().enumerate() {
        let to = d.join(format!("campaigns/{}", i + 1));
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join(FILE), text).unwrap();
        put(&to.join("save1.sav"), &save(3, "s"), 5);
    }
    // No text at all; without a save either it is no campaign.
    for n in ["5", "6"] {
        fs::create_dir_all(d.join(FOLDER).join(n)).unwrap();
    }
    put(&d.join("campaigns/5/mission02.sav"), &save(2, "s"), 5);
    let v = Campaign::all(&d);
    let names: Vec<_> = v.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["", "", "", "\u{fffd} b", ""]);
    assert!(v.iter().all(|c| c.created == 0 && c.newest(&d).is_some()));
}

#[test]
fn a_slot_can_stand_for_another_file_when_it_is_read() {
    let d = dir("stand-in");
    let c = Campaign::create(&d, "A", None, SystemTime::now()).unwrap();
    let mut v = vfs(&d, Some(Slots { dir: c.dir.clone(), older_saves: false }));
    write(&mut v, "save1.sav", b"slot");
    write(&mut v, "save2.sav", b"other");
    fs::write(c.checkpoint(1), "start").unwrap();
    v.stand_in = Some((0, c.checkpoint(1)));
    assert_eq!(read(&mut v, "C:\\RISING\\Save1.sav").unwrap(), b"start");
    assert_eq!(read(&mut v, "save2.sav").unwrap(), b"other");
    write(&mut v, "save1.sav", b"new");
    v.stand_in = None;
    assert_eq!(read(&mut v, "save1.sav").unwrap(), b"new");
    assert_eq!(fs::read(c.checkpoint(1)).unwrap(), b"start");
}

/// A whole save of `mission`, told from others by `tag`.
fn whole(mission: u8, tag: u8) -> Vec<u8> {
    let mut v = save(mission, "start");
    v.resize(LEAST + 5, tag);
    v
}

/// Every file under `d` with what it holds and its time, and the times of the folders.
fn everything(d: &Path) -> Vec<(PathBuf, SystemTime, Vec<u8>)> {
    let mut v = vec![(d.to_path_buf(), fs::metadata(d).unwrap().modified().unwrap(), Vec::new())];
    for e in fs::read_dir(d).unwrap().flatten() {
        match e.path().is_dir() {
            true => v.extend(everything(&e.path())),
            false => v.push((e.path(), e.metadata().unwrap().modified().unwrap(), fs::read(e.path()).unwrap())),
        }
    }
    v.sort();
    v
}

/// A campaign with the starts of missions 1 to 5, each noted with its rules but that of mission 2. Mission 3 was begun
/// anew after mission 5, and there is a save in a slot and an autosave.
fn played(d: &Path) -> Campaign {
    let mut c = Campaign::create(d, "Velha", Some("original".into()), UNIX_EPOCH).unwrap();
    c.unlisted = Some("fixed-no-c40".into());
    for (mission, age) in [(1, 9000), (2, 8000), (3, 100), (4, 6000), (5, 5000)] {
        let data = whole(mission, mission);
        put(&c.checkpoint(mission), &data, age);
        if mission != 2 {
            c.note(&format!("mission{mission:02}.sav"), &data, if mission < 4 { "fixed" } else { "original" }, None);
        }
    }
    put(&c.dir.join("save1.sav"), &whole(5, 77), 50);
    put(&c.dir.join("auto000004.sav"), &whole(5, 78), 40);
    c.note("save1.sav", &whole(5, 77), "original", None);
    c.store().unwrap();
    c
}

/// P6-52: the new campaign has the missions up to the one played again, and the old one is as it was.
#[test]
fn a_mission_is_played_again_in_a_campaign_of_its_own() {
    let d = dir("again");
    let old = played(&d);
    let before = everything(&old.dir);
    let now = SystemTime::now();
    let starts = old.starts(4).unwrap();
    assert_eq!(starts.iter().map(|s| s.mission).collect::<Vec<_>>(), [1, 2, 3, 4]);
    let (new, save) = old.again(&d, "Nova", Some("fixed".into()), &starts, now).unwrap();
    assert_eq!(everything(&old.dir), before);
    assert_eq!(new.dir, d.join("campaigns/2"));
    assert_eq!(Campaign::read(&new.dir).unwrap(), new);
    assert_eq!((new.name.as_str(), new.rules.as_deref()), ("Nova", Some("fixed")));
    assert_eq!((new.created, new.played), (seconds(now), seconds(now)));
    // The missions and nothing else, byte for byte.
    let files: Vec<_> = all(&new.dir).into_iter().filter(|f| f.0 != FILE).collect();
    let want: Vec<_> = (1..=4).map(|n| (format!("mission{n:02}.sav"), whole(n, n))).collect();
    assert!(files == want);
    // What each was made under, and what counts for the one that nobody noted.
    let made: Vec<_> = new.made.iter().map(|m| (m.file.as_str(), m.print, m.rules.as_str())).collect();
    let print = |n| fingerprint(&whole(n, n));
    let want = [
        ("mission01.sav", print(1), "fixed"),
        ("mission03.sav", print(3), "fixed"),
        ("mission04.sav", print(4), "original"),
    ];
    assert_eq!((made, new.unlisted.as_deref()), (want.to_vec(), Some("fixed-no-c40")));
    // "Continue" goes on from the mission played again, though mission 3 was begun last in the old one.
    assert_eq!((save.kind, save.mission, &save.path), (Kind::Checkpoint(4), 4, &new.checkpoint(4)));
    assert_eq!(new.newest(&d), Some(save));
    // The others keep their dates.
    let time = |c: &Campaign, n| fs::metadata(c.checkpoint(n)).unwrap().modified().unwrap();
    assert!((1..=3).all(|n| time(&new, n) == time(&old, n)));
    // From the new one again, and from the last mission of the old one.
    let (third, _) = new.again(&d, "C", None, &new.starts(1).unwrap(), now).unwrap();
    assert_eq!((third.dir.clone(), all(&third.dir).len()), (d.join("campaigns/3"), 2));
    assert_eq!(old.starts(5).unwrap().len(), 5);
    // A campaign whose rules nobody noted: its saves were made under those it has.
    let plain = Campaign { made: Vec::new(), unlisted: None, ..old.clone() };
    let (c, _) = plain.again(&d, "D", Some("fixed".into()), &plain.starts(1).unwrap(), now).unwrap();
    assert_eq!((c.made, c.unlisted.as_deref()), (vec![], Some("original")));
}

/// P6-64: the rivals of mission 9 go along, also when the copy is played again.
#[test]
fn a_mission_9_played_again_has_its_rivals() {
    let d = dir("again-rivals");
    let mut old = played(&d);
    for (mission, n) in [(9, 2), (10, 3)] {
        put(&old.checkpoint(mission), &whole(mission, mission), 10);
        old.note(&format!("mission{mission:02}.sav"), &whole(mission, mission), "fixed", Some(n));
    }
    let (new, _) = old.again(&d, "B", None, &old.starts(10).unwrap(), SystemTime::now()).unwrap();
    let (third, _) = new.again(&d, "C", None, &new.starts(9).unwrap(), SystemTime::now()).unwrap();
    for c in [new, third] {
        let read = Campaign::read(&c.dir).unwrap();
        let known: Vec<_> = read.made.iter().filter_map(|m| Some((m.file.as_str(), m.rivals?))).collect();
        assert_eq!(known, [("mission09.sav", 2)]);
    }
}

/// The dates of the old campaign may lie ahead: a clock that was set back.
#[test]
fn the_mission_played_again_is_the_newest_whatever_the_clock_was() {
    let d = dir("again-clock");
    let old = played(&d);
    let now = SystemTime::now() - Duration::from_secs(20_000);
    let (new, save) = old.again(&d, "Nova", None, &old.starts(5).unwrap(), now).unwrap();
    let saves = new.saves(&d);
    assert_eq!((saves.len(), saves[0].kind, &saves[0]), (5, Kind::Checkpoint(5), &save));
    assert!(saves[1..].iter().all(|s| now.duration_since(s.modified).unwrap() >= EARLIER));
}

#[test]
fn a_start_that_is_gone_or_damaged_is_not_played() {
    let d = dir("again-damaged");
    let old = played(&d);
    let starts = |c: &Campaign, n| c.starts(n).map(|v| v.iter().map(|s| s.mission).collect::<Vec<_>>()).ok();
    assert_eq!(starts(&old, 3), Some(vec![1, 2, 3]));
    let mut turned = whole(3, 3);
    turned[LEAST - 9] ^= 1;
    let cut = whole(3, 3)[..LEAST - 1].to_vec();
    for (what, data) in [("empty", vec![]), ("cut", cut), ("a byte", turned), ("other mission", whole(4, 4))] {
        fs::write(old.checkpoint(3), data).unwrap();
        assert_eq!(starts(&old, 3), None, "{what}");
        assert_eq!(starts(&old, 4), Some(vec![1, 2, 4]), "{what}: not in the way of another");
    }
    fs::remove_file(old.checkpoint(3)).unwrap();
    assert_eq!((starts(&old, 3), starts(&old, 4)), (None, Some(vec![1, 2, 4])));
    // One that cannot be read at all: nobody knows what would be missing.
    fs::create_dir(old.checkpoint(3)).unwrap();
    assert_eq!(starts(&old, 4), None);
    fs::remove_dir(old.checkpoint(3)).unwrap();
    // Without an entry only the size and the head tell.
    fs::write(old.checkpoint(2), &whole(2, 99)[..LEAST - 1]).unwrap();
    assert_eq!(starts(&old, 2), None);
    fs::write(old.checkpoint(2), whole(2, 99)).unwrap();
    assert_eq!(starts(&old, 2), Some(vec![1, 2]));
    // An older build, which keeps no list, plays in the campaign of the older saves.
    fs::write(old.checkpoint(4), whole(4, 99)).unwrap();
    assert_eq!(starts(&old, 4), None);
    let older = Campaign { older_saves: true, ..old };
    assert_eq!(starts(&older, 4), Some(vec![1, 2, 4]));
    assert_eq!(older.starts(4).unwrap()[2].rules, None);
}

/// Whatever goes wrong, and whenever: no part of a campaign is left, and the next try is as good as the first.
#[test]
fn a_campaign_from_another_is_made_whole_or_not_at_all() {
    let d = dir("again-fails");
    let old = played(&d);
    let starts = old.starts(5).unwrap();
    let before = all(&d);
    let now = SystemTime::now();
    for fails in 1..=5 {
        let mut n = 0;
        let done = old.again_by(&d, "Nova", None, &starts, now, |path, data| {
            n += 1;
            // As a disk that is full: a part of the file is there.
            fs::write(path, &data[..data.len() / 2])?;
            if n == fails { Err(io::ErrorKind::StorageFull.into()) } else { write_whole(path, data) }
        });
        assert_eq!((done.unwrap_err().kind(), n), (io::ErrorKind::StorageFull, fails));
        assert!(all(&d) == before && !d.join("campaigns/.new").exists(), "{fails}");
    }
    // The text cannot be written: the last step but the new name.
    let done = old.again_by(&d, "Nova", None, &starts, now, |path, data| {
        let _ = fs::create_dir(path.with_file_name(FILE));
        write_whole(path, data)
    });
    assert!(done.is_err() && all(&d) == before && !d.join("campaigns/.new").exists());
    assert!(old.again(&d, "Nova", None, &[], now).is_err() && all(&d) == before);
    // The game stopped in the middle: what is left is no campaign, and goes with the next one.
    fs::create_dir(d.join("campaigns/.new")).unwrap();
    fs::write(d.join("campaigns/.new/mission09.sav"), whole(9, 9)).unwrap();
    assert_eq!(Campaign::all(&d), std::slice::from_ref(&old));
    let (new, _) = old.again(&d, "Nova", None, &starts, now).unwrap();
    assert!(!new.checkpoint(9).exists() && !d.join("campaigns/.new").exists());
}

/// Unless the tests run as root, for whom every folder can be written.
#[cfg(unix)]
#[test]
fn a_mission_cannot_be_played_again_where_nothing_can_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("again-read-only");
    let old = played(&d);
    let starts = old.starts(5).unwrap();
    let folder = d.join(FOLDER);
    let before = all(&d);
    let mode = |m| fs::set_permissions(&folder, fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let root = fs::write(folder.join("x"), "").is_ok();
    let failed = old.again(&d, "Nova", None, &starts, SystemTime::now()).is_err();
    mode(0o755);
    assert!(root || failed && all(&d) == before);
}

/// P6-41: with data of ours behind it a save is listed, copied into another campaign and kept as any other.
#[test]
fn data_of_ours_behind_a_save_goes_where_the_save_goes() {
    let d = dir("own-data");
    let with = |n: u8| [&whole(n, n)[..], &OWN_DATA, b"some data"].concat();
    let mut old = Campaign::create(&d, "A", Some("fixed".into()), UNIX_EPOCH).unwrap();
    for n in 1..=2 {
        put(&old.checkpoint(n), &with(n), 100 - u64::from(n));
        old.note(&format!("mission{n:02}.sav"), &with(n), "fixed", None);
    }
    old.autosave(1, &with(2)).unwrap();
    old.store().unwrap();
    assert_eq!(own_data(&with(1)), Some(whole(1, 1).len()));
    assert_eq!(own_data(&whole(1, 1)), None);
    let plain = head(&whole(2, 2)).unwrap();
    assert!(old.saves(&d).iter().any(|s| s.kind == Kind::Autosave(1) && (s.mission, s.name.clone()) == plain));
    let (new, save) = old.again(&d, "B", None, &old.starts(2).unwrap(), SystemTime::now()).unwrap();
    assert!((1..=2).all(|n| fs::read(new.checkpoint(n)).unwrap() == with(n)));
    assert_eq!((save.mission, save.name), plain);
    assert_eq!(new.made.len(), 2, "known by the same fingerprint");
}
