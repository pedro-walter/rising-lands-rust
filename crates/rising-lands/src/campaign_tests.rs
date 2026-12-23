use super::*;
use rl_game::layout::misc::{DWORD_TABLE_PTR, SLOT_FILE_PTRS};
use rl_game::port::Mem;
use rl_hybrid::campaign::Kind;
use rl_hybrid::core::AsCore;
use rl_hybrid::testing::{Idle, com_core};
use std::path::PathBuf;

struct Run {
    m: Idle,
    k: Keeper,
    user: PathBuf,
    now: Duration,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.user);
    }
}

fn run(name: &str) -> Run {
    let user = std::env::temp_dir().join(format!("rl-keeper-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&user);
    std::fs::create_dir_all(&user).unwrap();
    let mut m = Idle::new(com_core());
    m.core.vfs.overlay = user.clone();
    CAMPAIGN_MISSION.set(&mut m.core, 4);
    // The head of a save.
    m.core.wr_bytes(SLOT_FILE_PTRS + 0x28, b"SAV6");
    let k = Keeper::new(&mut m.core, &user);
    Run { m, k, user, now: Duration::ZERO }
}

impl Run {
    /// Plays for `secs` seconds, two frames each, with autosaves every `minutes`.
    fn play(&mut self, secs: u32, minutes: u8) {
        for _ in 0..2 * secs {
            self.now += Duration::from_millis(500);
            self.k.frame(self.m.core_mut(), self.now, minutes);
        }
        self.k.writer.wait().unwrap();
    }

    fn begin(&mut self, how: Began) {
        SCREEN_ID.set(&mut self.m.core, GAME);
        self.m.core.began = Some(how);
    }

    fn kinds(&self) -> Vec<Kind> {
        let mut v: Vec<_> = Campaign::automatic(&self.user).saves(&self.user).into_iter().map(|s| s.kind).collect();
        v.sort();
        v
    }
}

#[test]
fn a_mission_leaves_its_checkpoint_and_autosaves_by_the_time_played() {
    let mut r = run("autosave");
    r.play(700, 5);
    assert!(!r.user.join("campaigns").exists(), "no game has begun: nothing is written");
    r.begin(Began::Mission);
    r.play(1, 5);
    assert_eq!(r.kinds(), [Kind::Checkpoint(4)]);
    let c = Campaign::automatic(&r.user);
    assert!(c.created > 0 && c.played == c.created);
    assert_eq!(c.saves(&r.user)[0].mission, 4);
    r.play(298, 5);
    assert_eq!(r.kinds().len(), 1);
    // The time in the pause menu does not count.
    SCREEN_ID.set(&mut r.m.core, 0x10);
    r.play(1000, 5);
    assert_eq!(r.kinds().len(), 1);
    SCREEN_ID.set(&mut r.m.core, GAME);
    r.play(1, 5);
    assert_eq!(r.kinds(), [Kind::Checkpoint(4), Kind::Autosave(1)]);
    r.play(300 * 4, 5);
    assert_eq!(r.kinds(), [Kind::Checkpoint(4), Kind::Autosave(3), Kind::Autosave(4), Kind::Autosave(5)]);
    // Off, and at another interval.
    r.play(4000, 0);
    assert_eq!(r.kinds().last(), Some(&Kind::Autosave(5)));
    let mut r = run("interval");
    r.begin(Began::Loaded);
    r.play(599, 10);
    assert_eq!(r.kinds(), [], "a loaded game is no start of a mission");
    r.play(1, 10);
    assert_eq!(r.kinds(), [Kind::Autosave(1)]);
    // One loaded later starts the time again.
    r.play(599, 10);
    r.begin(Began::Loaded);
    r.play(599, 10);
    assert_eq!(r.kinds(), [Kind::Autosave(1)]);
}

/// Neither a checkpoint nor an autosave is taken when it is not the time for one.
#[test]
fn nothing_is_saved_outside_of_the_game_of_one_player() {
    type Set = fn(&mut Core);
    let cases: [(&str, Set); 8] = [
        ("menu", |c| SCREEN_ID.set(c, 2)),
        ("pause", |c| SCREEN_ID.set(c, 0x10)),
        ("network", |c| SELECTION_BYTE.set(c, 1)),
        ("won", |c| OBJECTIVES_MET.set(c, 1)),
        ("map", |c| CAMPAIGN_MISSION.set(c, NO_MISSION)),
        ("skirmish", |c| CAMPAIGN_MISSION.set(c, rl_game::skirmish::MISSION)),
        ("movie", |c| {
            let avi = rl_hybrid::video::Avi::parse(b"RIFF\0\0\0\0AVI ").unwrap();
            c.objects.movies.playing = Some(rl_hybrid::video::Player::new(avi));
        }),
        ("lockstep", |c| {
            let cfg =
                lockstep::Config { hashes: Some(std::env::temp_dir().join("rl-keeper.hashes")), ..Default::default() };
            c.lockstep = Some(Box::new(lockstep::Lockstep::new(&cfg, Vec::new()).unwrap()));
        }),
    ];
    for (name, set) in cases {
        let mut r = run(name);
        r.begin(Began::Mission);
        set(&mut r.m.core);
        r.play(700, 5);
        assert_eq!(r.kinds(), [], "{name}");
    }
}

#[test]
fn the_rules_are_the_campaigns_and_follow_the_players_choice() {
    let mut r = run("rules");
    assert_eq!(r.k.rules(), None);
    let fixed = Rules::parse("fixed").unwrap();
    r.k.choose(None);
    r.k.choose(Some(fixed));
    assert!(!r.user.join("campaigns").exists());
    r.begin(Began::Mission);
    r.play(1, 0);
    assert_eq!(Keeper::new(&mut r.m.core, &r.user).rules(), Some(fixed));
    let other = Rules::parse("fixed-no-c40").unwrap();
    r.k.choose(Some(other));
    r.k.writer.wait().unwrap();
    assert_eq!(Keeper::new(&mut r.m.core, &r.user).rules(), Some(other));
}

#[test]
fn a_failed_save_is_told() {
    let mut r = run("failed");
    // A file where the folder should be.
    std::fs::write(r.user.join("campaigns"), "").unwrap();
    r.begin(Began::Mission);
    for _ in 0..500 {
        r.k.frame(&mut r.m.core, Duration::ZERO, 5);
        if r.m.core.ui.toast.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(r.m.core.ui.toast.take().unwrap().0, FAILED);
    let _ = r.k.writer.wait();
    r.m.core.vfs.save_failed = true;
    r.k.frame(&mut r.m.core, Duration::ZERO, 5);
    assert_eq!(r.m.core.ui.toast.take().unwrap().0, FAILED);
    assert!(!r.m.core.vfs.save_failed);
}

/// The save is taken without a byte of the game changing.
#[test]
fn a_snapshot_changes_nothing() {
    let mut r = run("snapshot");
    let c = &mut r.m.core;
    // The text of the save's name, and some map.
    DWORD_TABLE_PTR.set(c, 0x50_0000);
    c.wr32(0x50_0000 + 0x73 * 4, 0x50_1000);
    c.wr_bytes(0x50_1000, b"Partida\0");
    c.import_state();
    c.bridge.state_mut().rng.seed = 77;
    let image =
        |c: &Core| c.ram.iter().map(|b| b.get(b.base(), b.base() + b.len()).unwrap().to_vec()).collect::<Vec<_>>();
    // The struct is written to its old place, which nobody reads: as before every look from outside.
    c.with_memory(|_| ());
    let before = (image(c), c.heap.next, c.heap.sizes.clone());
    let save = snapshot::take(c);
    assert_eq!(save[..0x25], [b"SAV6Partida 4".as_slice(), &[0; 0x17], &[4]].concat());
    assert!(save.len() > 1 << 20);
    assert_eq!(c.bridge.state().rng.seed, 77);
    assert!(before == (image(c), c.heap.next, c.heap.sizes.clone()));
    assert_eq!(snapshot::take(c), save);
}
