use super::*;
use rl_game::layout::misc::{DWORD_TABLE_PTR, SLOT_FILE_PTRS};
use rl_game::port::Mem;
use rl_hybrid::campaign::Kind;
use rl_hybrid::campaign::LEAST;
use rl_hybrid::core::AsCore;
use rl_hybrid::testing::{Idle, core_with_units};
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
    let mut m = Idle::new(core_with_units());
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
        self.kinds_in(Campaign::automatic(&self.user))
    }

    fn kinds_in(&self, c: Campaign) -> Vec<Kind> {
        let mut v: Vec<_> = c.saves(&self.user).into_iter().map(|s| s.kind).collect();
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

/// P6-74: a skirmish has autosaves as a campaign has, in its own folder and with its rules, and no checkpoint.
#[test]
fn a_skirmish_leaves_autosaves_by_the_time_played() {
    let mut r = run("skirmish-auto");
    CAMPAIGN_MISSION.set(&mut r.m.core, SKIRMISH);
    r.m.core.rules = rules("original");
    r.m.core.vfs.own_texts = true;
    r.m.core.import_state();
    r.m.core.bridge.state_mut().network_map = rl_game::skirmish::Game::Skirmish;
    // Not before it has begun: the slots are still the campaign's.
    SCREEN_ID.set(&mut r.m.core, GAME);
    r.play(700, 5);
    assert_eq!(r.kinds(), []);
    r.begin(Began::Skirmish);
    r.play(299, 5);
    let own = Campaign::skirmishes(&r.user);
    assert!(!own.dir.exists());
    // The time in the pause menu does not count.
    SCREEN_ID.set(&mut r.m.core, 0x10);
    r.play(1000, 5);
    SCREEN_ID.set(&mut r.m.core, GAME);
    assert!(!own.dir.exists());
    r.play(1, 5);
    assert_eq!(r.kinds_in(own.clone()), [Kind::Autosave(1)], "also into a folder that was not there");
    r.play(300 * 4, 5);
    let last = [Kind::Autosave(3), Kind::Autosave(4), Kind::Autosave(5)];
    assert_eq!(r.kinds_in(own.clone()), last);
    r.play(4000, 0);
    assert_eq!(r.kinds_in(own.clone()), last, "off");
    assert!(!r.user.join("campaigns").exists());
    // One that cannot be written is told and costs none of them, nor what is known of them.
    let blocked = own.dir.join("auto000006.sav.new");
    std::fs::create_dir(&blocked).unwrap();
    r.m.core.ui.toast = None;
    for _ in 0..600 {
        r.now += Duration::from_millis(500);
        r.k.frame(r.m.core_mut(), r.now, 5);
    }
    r.k.wait(&mut r.m.core);
    assert!(r.m.core.ui.toast.as_ref().is_some_and(|t| t.0 == FAILED));
    assert_eq!(r.kinds_in(own.clone()), last);
    std::fs::remove_dir(&blocked).unwrap();
    // Left and loaded: the rules of each are known, and it goes on by them, with the next number.
    r.k.close(&mut r.m.core);
    r.m.core.rules = rules("fixed");
    let own = Campaign::skirmishes(&r.user);
    let saves = own.saves(&r.user);
    assert!(saves.iter().all(|s| s.is_skirmish() && s.name == "Jogo personalizado"));
    r.k.open(&mut r.m.core, own.clone());
    for s in &saves {
        assert_eq!(made(&r, &std::fs::read(&s.path).unwrap()), Some("original"), "{:?}", s.kind);
    }
    assert!(saves.len() == 3 && r.m.core.campaign_rules.as_ref().unwrap().keep);
    r.m.core.vfs.stand_in = Some((0, saves[0].path.clone()));
    r.begin(Began::Loaded);
    r.play(299, 5);
    assert!(r.m.core.vfs.stand_in.is_none() && r.k.is_skirmish());
    assert_eq!(r.kinds_in(own.clone()), last);
    r.play(1, 5);
    assert_eq!(r.kinds_in(own).last(), Some(&Kind::Autosave(6)));
}

/// Neither a checkpoint nor an autosave is taken when it is not the time for one.
#[test]
fn nothing_is_saved_outside_of_the_game_of_one_player() {
    type Set = fn(&mut Core);
    let cases: [(&str, Set); 7] = [
        ("menu", |c| SCREEN_ID.set(c, 2)),
        ("pause", |c| SCREEN_ID.set(c, 0x10)),
        ("network", |c| SELECTION_BYTE.set(c, 1)),
        ("won", |c| OBJECTIVES_MET.set(c, 1)),
        ("map", |c| CAMPAIGN_MISSION.set(c, NO_MISSION)),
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
        for (mission, how) in [(4, Began::Mission), (SKIRMISH, Began::Skirmish)] {
            let mut r = run(name);
            CAMPAIGN_MISSION.set(&mut r.m.core, mission);
            r.begin(how);
            set(&mut r.m.core);
            r.play(700, 5);
            assert_eq!((r.kinds(), r.kinds_in(Campaign::skirmishes(&r.user))), (vec![], vec![]), "{name} {mission}");
        }
    }
}

#[test]
fn the_rules_are_the_campaigns_and_follow_the_players_choice() {
    let mut r = run("rules");
    assert_eq!(r.k.rules(), None);
    let fixed = Rules::parse("fixed").unwrap();
    r.k.choose(&mut r.m.core, None);
    r.k.choose(&mut r.m.core, Some(fixed));
    assert!(!r.user.join("campaigns").exists());
    r.begin(Began::Mission);
    r.play(1, 0);
    assert_eq!(Keeper::new(&mut r.m.core, &r.user).rules(), Some(fixed));
    let other = Rules::parse("fixed-no-c40").unwrap();
    r.k.choose(&mut r.m.core, Some(other));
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
        // The start of the mission has a notice of its own.
        if r.m.core.ui.toast.as_ref().is_some_and(|t| t.0 == FAILED) {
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
    // An empty board: no save is smaller.
    assert!((LEAST..LEAST + 0xe000).contains(&save.len()), "{:#x}", save.len());
    assert_eq!(c.bridge.state().rng.seed, 77);
    assert!(before == (image(c), c.heap.next, c.heap.sizes.clone()));
    assert_eq!(snapshot::take(c), save);
}

fn rules(name: &str) -> Rules {
    Rules::parse(name).unwrap()
}

/// What the core would be told of a save of this content.
fn made(r: &Run, data: &[u8]) -> Option<&'static str> {
    let c = r.m.core.campaign_rules.as_ref().unwrap();
    let print = rl_hybrid::campaign::fingerprint(data);
    c.saves.iter().rev().find(|s| s.0 == print).map(|s| s.1.name())
}

/// P6-59: every save is noted with the rules the game had when it was made, whatever is chosen for later.
#[test]
fn a_campaign_knows_the_rules_of_its_saves() {
    let mut r = run("made");
    r.m.core.rules = rules("fixed");
    r.k.choose(&mut r.m.core, Some(rules("fixed")));
    r.begin(Began::Mission);
    r.play(1, 1);
    r.k.choose(&mut r.m.core, Some(rules("original")));
    r.play(60, 1);
    // The game's own save, into a slot.
    let write = |r: &mut Run, data: &[u8]| {
        let h = r.m.core.vfs.open("save1.sav", true, true).unwrap();
        r.m.core.vfs.write(h, data);
        r.m.core.vfs.close(h);
        r.play(1, 0);
    };
    write(&mut r, b"SAV6 under fixed");
    r.m.core.rules = rules("original");
    rl_game::layout::TICK_COUNTER.set(&mut r.m.core, 77);
    r.play(59, 1);
    let c = Campaign::automatic(&r.user);
    let list: Vec<_> = c.made.iter().map(|m| (m.file.as_str(), m.rules.as_str())).collect();
    let want = [
        ("mission04.sav", "fixed"),
        ("auto000001.sav", "fixed"),
        ("save1.sav", "fixed"),
        ("auto000002.sav", "original"),
    ];
    assert_eq!(list, want);
    for m in &c.made {
        let data = std::fs::read(c.dir.join(&m.file)).unwrap();
        assert_eq!(m.print, rl_hybrid::campaign::fingerprint(&data), "{}", m.file);
        assert_eq!(made(&r, &data).map(str::to_string).as_ref(), Some(&m.rules), "{}", m.file);
    }
    assert_eq!(made(&r, b"SAV6 under fixed"), Some("fixed"));
    write(&mut r, b"SAV6 under original");
    assert_eq!(made(&r, b"SAV6 under original"), Some("original"));
    assert_eq!(made(&r, b"SAV6 under fixed"), None, "written over");
    // The next run knows them too.
    let k = Keeper::new(&mut r.m.core, &r.user);
    assert!(k.is_open() && k.rules() == Some(rules("original")));
    assert_eq!(made(&r, b"SAV6 under original"), Some("original"));
}

/// P6-64: every kind of save of mission 9 is noted with the number of rivals there were, and the core is told.
#[test]
fn a_campaign_knows_the_rivals_of_its_saves_of_mission_9() {
    let mut r = run("rivals");
    CAMPAIGN_MISSION.set(&mut r.m.core, 9);
    RIVALS_IN_ZONE.set(&mut r.m.core, 2);
    r.begin(Began::Mission);
    r.play(61, 1);
    let mut slot = b"SAV6".to_vec();
    slot.resize(0x24, 0);
    slot.push(9);
    let h = r.m.core.vfs.open("save1.sav", true, true).unwrap();
    r.m.core.vfs.write(h, &slot);
    r.m.core.vfs.close(h);
    r.play(1, 0);
    let check = |r: &Run| {
        let c = Campaign::automatic(&r.user);
        let list: Vec<_> = c.made.iter().map(|m| (m.file.as_str(), m.rivals)).collect();
        assert_eq!(list, ["mission09.sav", "auto000001.sav", "save1.sav"].map(|f| (f, Some(2))));
        let told = &r.m.core.campaign_rules.as_ref().unwrap().rivals;
        assert_eq!(*told, c.made.iter().map(|m| (m.print, 2)).collect::<Vec<_>>());
    };
    check(&r);
    // The next run knows them too.
    Keeper::new(&mut r.m.core, &r.user);
    check(&r);
}

/// The saves of a build that kept no list are taken to be made under the rules the campaign had then, whatever is
/// chosen later; without any, nothing is taken for certain.
#[test]
fn saves_without_an_entry_have_the_rules_the_campaign_had() {
    let mut r = run("unlisted");
    let told = |r: &Run| {
        let c = r.m.core.campaign_rules.clone().unwrap();
        (c.chosen.name(), c.others.map(Rules::name))
    };
    assert_eq!(told(&r), ("original", None));
    // An older campaign, played by `fixed`.
    let mut c = Campaign::automatic(&r.user);
    (c.created, c.rules) = (1, Some("fixed".into()));
    c.store().unwrap();
    r.k = Keeper::new(&mut r.m.core, &r.user);
    assert_eq!(told(&r), ("fixed", Some("fixed")));
    for name in ["original", "fixed-no-c40"] {
        r.k.choose(&mut r.m.core, Some(rules(name)));
        r.k.writer.wait().unwrap();
        assert_eq!(told(&r), (name, Some("fixed")));
        r.k = Keeper::new(&mut r.m.core, &r.user);
        assert_eq!(told(&r), (name, Some("fixed")));
    }
    // `RL_RULES` wins for its run, and is not stored.
    r.m.core.rules = rules("original");
    r.k.keep_rules(&mut r.m.core);
    assert_eq!(told(&r), ("original", Some("fixed")));
    r.k.choose(&mut r.m.core, Some(rules("fixed")));
    assert_eq!(told(&r).0, "original");
    // Older saves without a campaign: the first choice there is.
    let mut r = run("unlisted-new");
    r.k.choose(&mut r.m.core, Some(rules("fixed")));
    r.k.choose(&mut r.m.core, Some(rules("original")));
    assert_eq!(told(&r), ("original", Some("fixed")));
}

#[test]
fn the_rules_are_told_after_a_load_and_at_the_start_of_a_mission() {
    let mut r = run("notice");
    let mut say = |name: &str, how: Began, mission: u8| {
        r.m.core.rules = rules(name);
        CAMPAIGN_MISSION.set(&mut r.m.core, mission);
        r.begin(how);
        r.play(1, 0);
        r.m.core.ui.toast.take().map(|t| t.0)
    };
    let (fixed, original) = ("Regras desta campanha: corrigidas", "Regras desta campanha: originais");
    assert_eq!(say("fixed", Began::Mission, 4).as_deref(), Some(fixed));
    assert_eq!(say("fixed-no-c40", Began::Loaded, 4).as_deref(), Some(fixed));
    assert_eq!(say("original", Began::Loaded, 4).as_deref(), Some(original));
    assert_eq!(say("original", Began::Mission, 4).as_deref(), Some(original));
    // A skirmish is no campaign's, and `RL_RULES` are not the campaign's.
    assert_eq!(say("original", Began::Loaded, SKIRMISH).as_deref(), Some("Regras deste jogo: originais"));
    assert_eq!(say("fixed", Began::Skirmish, SKIRMISH).as_deref(), Some("Regras deste jogo: corrigidas"));
    CAMPAIGN_MISSION.set(&mut r.m.core, 4);
    r.k.keep_rules(&mut r.m.core);
    r.begin(Began::Loaded);
    r.play(1, 0);
    assert!(r.m.core.ui.toast.is_none());
}

/// P6-51: another campaign has its own slots, autosaves and rules; with none open the automatic one is there again.
#[test]
fn a_campaign_is_opened_and_left() {
    let mut r = run("open");
    r.k.choose(&mut r.m.core, Some(rules("fixed")));
    r.begin(Began::Mission);
    r.play(60, 1);
    let own = |r: &Run, dir: &str| std::fs::read_dir(r.user.join("campaigns").join(dir)).unwrap().count();
    assert_eq!(own(&r, "0"), 3, "its text, the checkpoint and an autosave");
    r.play(30, 1);
    let mut c = Campaign::create(&r.user, "B", Some("original".into()), SystemTime::now()).unwrap();
    std::fs::write(c.dir.join("auto000008.sav"), "x").unwrap();
    r.k.open(&mut r.m.core, c.clone());
    let slots = |r: &Run| r.m.core.vfs.slots.as_ref().map(|s| (s.dir.clone(), s.older_saves)).unwrap();
    assert_eq!(slots(&r), (c.dir.clone(), false));
    assert_eq!(r.m.core.campaign_rules.as_ref().unwrap().chosen, rules("original"));
    // Not the time played in the one before, nor its checkpoint.
    r.play(59, 1);
    assert_eq!((own(&r, "0"), own(&r, "1")), (3, 2));
    r.play(1, 1);
    assert!(c.dir.join("auto000009.sav").exists());
    c = Campaign::read(&c.dir).unwrap();
    assert_eq!((c.name.as_str(), c.made.len()), ("B", 1));
    // The slot stands for a file until the game has read it.
    r.m.core.vfs.stand_in = Some((0, c.checkpoint(1)));
    r.play(1, 0);
    assert!(r.m.core.vfs.stand_in.is_some());
    r.begin(Began::Loaded);
    r.play(1, 0);
    assert!(r.m.core.vfs.stand_in.is_none());
    r.m.core.vfs.stand_in = Some((0, c.checkpoint(1)));
    r.k.close(&mut r.m.core);
    assert!(!r.k.is_open() && r.m.core.vfs.stand_in.is_none());
    assert_eq!(slots(&r), (r.user.join("campaigns/0"), true));
    assert_eq!(r.m.core.campaign_rules.as_ref().unwrap().chosen, rules("fixed"));
    // From the pause menu of a skirmish: another skirmish opens nothing, a mission the automatic campaign.
    for (mission, open, dir) in [(SKIRMISH, false, "skirmishes"), (4, true, "campaigns/0")] {
        CAMPAIGN_MISSION.set(&mut r.m.core, mission);
        r.begin(Began::Loaded);
        r.play(1, 0);
        assert_eq!((r.k.is_open(), r.k.is_skirmish(), slots(&r).0), (open, !open, r.user.join(dir)));
    }
}

/// P6-48: a skirmish has slots of its own from its first frame, also one that a campaign had saved, which stays as it is.
#[test]
fn a_skirmish_leaves_the_campaigns_alone() {
    let mut r = run("skirmish");
    let c = Campaign::create(&r.user, "A", Some("original".into()), std::time::UNIX_EPOCH).unwrap();
    let text = std::fs::read(c.dir.join(rl_hybrid::campaign::FILE)).unwrap();
    let write = |r: &mut Run, name: &str, data: &[u8]| {
        let h = r.m.core.vfs.open(name, true, true).unwrap();
        r.m.core.vfs.write(h, data);
        r.m.core.vfs.close(h);
        r.play(1, 0);
    };
    r.k.open(&mut r.m.core, c.clone());
    CAMPAIGN_MISSION.set(&mut r.m.core, SKIRMISH);
    r.m.core.rules = rules("original");
    r.begin(Began::Loaded);
    r.play(600, 0);
    assert!(r.k.is_skirmish() && !r.k.is_open());
    assert_eq!(std::fs::read(c.dir.join(rl_hybrid::campaign::FILE)).unwrap(), text, "not even played");
    let own = Campaign::skirmishes(&r.user);
    assert!(!own.dir.exists(), "nothing was saved");
    // A save is noted with its rules, and goes on by them.
    write(&mut r, "save1.sav", b"one");
    let own = Campaign::read(&own.dir).unwrap();
    assert_eq!(own.made.iter().map(|m| (&*m.file, &*m.rules)).collect::<Vec<_>>(), [("save1.sav", "original")]);
    let told = r.m.core.campaign_rules.clone().unwrap();
    assert!(told.keep && told.saves.len() == 1);
    assert_eq!(std::fs::read_dir(&c.dir).unwrap().count(), 1);
    // `RL_RULES` rules a skirmish too.
    r.k.keep_rules(&mut r.m.core);
    assert!(!r.m.core.campaign_rules.as_ref().unwrap().keep);
    // In a run without the screens the automatic campaign is open again afterwards.
    r.k.close_skirmish(&mut r.m.core);
    assert!(r.k.is_open());
    assert_eq!(r.m.core.vfs.slots.as_ref().unwrap().dir, r.user.join("campaigns/0"));
    assert!(!r.m.core.campaign_rules.as_ref().unwrap().keep);
}

/// What the thread still writes when a campaign is left is there when it is read again.
#[test]
fn leaving_waits_for_the_last_save() {
    let mut r = run("leave");
    r.k.choose(&mut r.m.core, Some(rules("fixed")));
    r.begin(Began::Mission);
    r.k.frame(&mut r.m.core, Duration::from_secs(1), 0);
    r.k.close(&mut r.m.core);
    assert_eq!(r.k.campaign.made.len(), 1);
    assert_eq!(r.k.rules(), Some(rules("fixed")));
}

#[test]
fn the_menus_are_where_a_campaign_is_left() {
    let mut r = run("left");
    let c = &mut r.m.core;
    c.import_state();
    for (screen, menu) in [(2, true), (3, true), (4, false), (0x11, false), (GAME, false), (0x10, false)] {
        c.with_memory(|c| SCREEN_ID.set(c, screen));
        assert_eq!((in_menus(c), left(c)), (menu, menu), "{screen:#x}");
    }
    c.with_memory(|c| SCREEN_ID.set(c, 3));
    assert!(c.start_campaign(campaign_menu::Start::New));
    assert!(in_menus(c) && !left(c), "it is about to begin");
    c.bridge.state_mut().campaign = None;
    c.with_memory(|c| SCREEN_ID.set(c, 2));
    assert!(!c.start_campaign(campaign_menu::Start::New) && !c.campaign_starts());
    c.with_memory(|c| SELECTION_BYTE.set(c, 1));
    assert!(!in_menus(c), "a network game");
}

/// P6-41: the host's own saves have the data of ours, in a campaign and in a skirmish, and lose it with the game.
#[test]
fn a_checkpoint_and_an_autosave_have_the_data_of_ours() {
    use rl_game::buildings::rally::{Rally, Target};
    use rl_game::savegame::extra::Extra;
    let mut r = run("own-data");
    let extra = Extra { rally: vec![Rally { building: 3, clan: 0, target: Target::Tile(0x506) }], ..Extra::default() };
    let read = |r: &Run| -> Vec<Option<Extra>> {
        let mut v = Campaign::automatic(&r.user).saves(&r.user);
        v.sort_by_key(|s| s.kind);
        let files = v.into_iter().map(|s| std::fs::read(s.path).unwrap());
        files.map(|f| Some(Extra::from_bytes(&f[rl_hybrid::campaign::own_data(&f)?..]).unwrap().0)).collect()
    };
    r.begin(Began::Mission);
    r.play(1, 1);
    *r.m.core.bridge.extra_mut() = extra.clone();
    r.play(59, 1);
    assert_eq!(read(&r), [None, Some(extra.clone())], "the checkpoint, then the autosave");
    // The copy for the save took nothing away.
    assert_eq!(*r.m.core.bridge.extra(), extra);
    // The mission again, or one that is loaded with it.
    r.begin(Began::Loaded);
    r.play(60, 1);
    *r.m.core.bridge.extra_mut() = Extra::default();
    r.play(60, 1);
    let v = read(&r);
    assert_eq!((v.len(), v.last()), (4, Some(&None)));
}
