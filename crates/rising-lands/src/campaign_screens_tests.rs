use super::*;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("rl-screens-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// A saved game, by its head, made `age` hours ago.
fn save(path: &Path, mission: u8, name: &str, age: u64) {
    let mut v = b"SAV6".to_vec();
    v.extend(name.chars().map(|c| c as u8));
    v.resize(0x24, 0);
    v.push(mission);
    std::fs::write(path, v).unwrap();
    let t = SystemTime::now() - Duration::from_secs(3600 * age);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
}

fn campaign(d: &Dir, name: &str, rules: &str) -> Campaign {
    Campaign::create(&d.0, name, Some(rules.into()), SystemTime::UNIX_EPOCH).unwrap()
}

fn open(d: &Dir, entry: u8) -> Screens {
    Screens::open(entry, &d.0, Rules::from(Profile::Fixed), false)
}

/// What the last of `keys` answers; the others leave the screens open.
fn press(s: &mut Screens, keys: &[Key]) -> Answer {
    let (last, before) = keys.split_last().unwrap();
    for &k in before {
        assert_eq!(s.key(k), Answer::Stay);
    }
    s.key(*last)
}

fn does(a: Action) -> Answer {
    Answer::Do(Box::new(a))
}

fn done(a: Answer) -> Action {
    let Answer::Do(a) = a else { panic!("{a:?}") };
    *a
}

fn names(s: &Screens) -> Vec<String> {
    s.list.iter().map(Entry::name).collect()
}

use Key::{Backspace, Delete, Down, Enter, Escape, Left, PageDown, PageUp, Right, Tab, Up};

#[test]
fn a_new_campaign_has_a_name_and_rules() {
    let d = dir("new");
    campaign(&d, "campanha 1", "fixed");
    let mut s = open(&d, campaign_menu::NEW);
    let made =
        |name: &str, rules: &str| does(Action::Create { name: name.into(), rules: Rules::parse(rules).unwrap() });
    assert_eq!(press(&mut s, &[Enter]), made("Campanha 2", "fixed"), "a free name is there");
    press(&mut s, &[Backspace; 30]);
    s.text("  ");
    assert_eq!(press(&mut s, &[Enter]), Answer::Stay);
    assert_eq!(s.error, Some(EMPTY_NAME));
    // What the font cannot show is not taken, and an accent stays in the name.
    s.text("Zé\n\u{1f600}\u{4e2d}~=/ç ");
    assert_eq!((s.name.as_str(), s.error), ("  Zé/ç ", None));
    assert_eq!(press(&mut s, &[Right, Enter]), made("Zé/ç", "original"));
    assert_eq!(press(&mut s, &[Left, Enter]), made("Zé/ç", "fixed"));
    // The buttons.
    assert_eq!(press(&mut s, &[Down, Down, Enter]), made("Zé/ç", "fixed"));
    assert_eq!(press(&mut s, &[Tab, Enter]), Answer::Close);
    assert_eq!(press(&mut s, &[Escape]), Answer::Close);
    // Not longer than it shows.
    s.text(&"M".repeat(99));
    assert_eq!(s.name.chars().count(), NAME_MAX);
}

#[test]
fn a_name_that_shows_already_is_refused() {
    let d = dir("taken");
    campaign(&d, "Zé", "fixed");
    let mut s = open(&d, campaign_menu::NEW);
    for name in ["ze", " ZÊ ", "Jogos salvos de antes"] {
        s.name = name.into();
        assert_eq!(press(&mut s, &[Enter]), Answer::Stay, "{name}");
        assert_eq!(s.error, Some(NAME_TAKEN));
    }
    s.key(Backspace);
    assert_eq!(s.error, None);
    assert!(matches!(press(&mut s, &[Enter]), Answer::Do(_)));
}

#[test]
fn rules_set_from_outside_cannot_be_changed() {
    let d = dir("locked");
    let no_c40 = Rules::new(Profile::Fixed, false);
    let mut s = Screens::open(campaign_menu::NEW, &d.0, no_c40, true);
    let want = does(Action::Create { name: "Campanha 1".into(), rules: no_c40 });
    assert_eq!(press(&mut s, &[Right, Enter]), want);
    // C40's switch is F10's, there and back.
    s.locked = None;
    assert_eq!(press(&mut s, &[Right, Right, Enter]), want);
}

#[test]
fn a_campaign_goes_on_from_its_newest_save_or_another() {
    let d = dir("continue");
    let a = campaign(&d, "A", "fixed");
    let b = campaign(&d, "B", "original");
    campaign(&d, "Vazia", "fixed");
    save(&a.checkpoint(1), 1, "x", 9);
    save(&b.checkpoint(4), 4, "x", 8);
    save(&b.dir.join("auto000007.sav"), 4, "x", 5);
    save(&b.dir.join("save2.sav"), 51, "x", 2);
    save(&d.0.join("save3.sav"), 2, "Missão 2 (1)", 1);
    let mut s = open(&d, campaign_menu::CONTINUE);
    assert_eq!(names(&s), [OLDER, "B", "A", "VAZIA"], "the one played last is first");
    let kind = |a: Answer| match done(a) {
        Action::Play(c, save) => (c.name, save.map(|s| s.kind)),
        a => panic!("{a:?}"),
    };
    assert_eq!(kind(press(&mut s, &[Enter, Enter])), (String::new(), Some(Kind::Older(2))));
    // The skirmish is not what "continue" loads, but it is in the list.
    assert_eq!(kind(press(&mut s, &[Escape, Down, Enter, Enter])), ("B".into(), Some(Kind::Autosave(7))));
    assert_eq!(kind(press(&mut s, &[Down, Enter, Enter])), ("B".into(), Some(Kind::Slot(1))));
    assert_eq!(kind(press(&mut s, &[Down, Down, Enter])), ("B".into(), Some(Kind::Checkpoint(4))));
    assert_eq!(press(&mut s, &[Down, Enter]), Answer::Stay, "back");
    assert_eq!((s.page, s.sel), (Page::Campaign { of: 1 }, 1));
    // One without a save begins.
    assert_eq!(kind(press(&mut s, &[Escape, Down, Down, Enter, Enter])), ("Vazia".into(), None));
    assert_eq!(press(&mut s, &[Down, Enter]), Answer::Stay);
    assert_eq!((s.page, s.rows()), (Page::Saves { of: 3 }, 0));
    assert_eq!(press(&mut s, &[Escape, Escape, Escape]), Answer::Close);
    // Played since from an older save, without a new one.
    let now = rl_hybrid::campaign::seconds(SystemTime::now());
    let a = Campaign::read(&a.dir).map(|mut a| {
        a.played = now;
        a
    });
    a.unwrap().store().unwrap();
    s.read(&d.0);
    assert_eq!(names(&s), ["A", OLDER, "B", "VAZIA"]);
    // A skirmish saved since is no going on with its campaign.
    save(&b.dir.join("save2.sav"), 51, "x", 0);
    s.read(&d.0);
    assert_eq!(names(&s), ["A", OLDER, "B", "VAZIA"]);
}

#[test]
fn a_campaign_is_deleted_only_after_a_yes() {
    let d = dir("delete");
    campaign(&d, "A", "fixed");
    save(&d.0.join("save3.sav"), 2, "Missão 2 (1)", 1);
    let mut s = open(&d, campaign_menu::CONTINUE);
    assert_eq!(names(&s), [OLDER, "A"]);
    // The older saves: neither by the key nor by a button.
    s.key(Delete);
    assert_eq!((s.page, s.error), (Page::List, Some(NOT_DELETABLE)));
    s.key(Enter);
    assert_eq!((s.choices(), s.error), (4, None));
    assert_eq!(press(&mut s, &[Down, Down, Down, Enter]), Answer::Stay, "that is the way back");
    assert_eq!(s.page, Page::List);
    // Enter alone says no.
    assert_eq!(press(&mut s, &[Down, Delete]), Answer::Stay);
    assert_eq!((s.page, s.sel), (Page::Delete { of: 1 }, 0));
    assert_eq!(press(&mut s, &[Enter]), Answer::Stay);
    assert_eq!((s.page, s.sel), (Page::Campaign { of: 1 }, 3));
    assert_eq!(press(&mut s, &[Enter, Escape]), Answer::Stay);
    assert_eq!(s.page, Page::Campaign { of: 1 });
    let Action::Delete(c) = done(press(&mut s, &[Enter, Right, Enter])) else { panic!() };
    assert_eq!(c.name, "A");
    // It could not be; then it could.
    s.fail(DELETE_FAILED);
    assert_eq!((s.page, s.error), (Page::Delete { of: 1 }, Some(DELETE_FAILED)));
    c.delete().unwrap();
    s.deleted(&d.0);
    assert_eq!((s.page, s.error, names(&s)), (Page::List, None, vec![OLDER.to_string()]));
}

#[test]
fn two_campaigns_of_one_name_and_one_without_are_told_apart() {
    let d = dir("same");
    let a = campaign(&d, "Mesma", "fixed");
    let b = campaign(&d, "Mesma", "original");
    save(&a.checkpoint(3), 3, "x", 9);
    save(&b.checkpoint(4), 4, "x", 8);
    // Without its text, and with a name of nothing the font has.
    let c = campaign(&d, "C", "fixed");
    save(&c.checkpoint(5), 5, "x", 7);
    std::fs::remove_file(c.dir.join("campaign.txt")).unwrap();
    campaign(&d, "\u{4e2d}\t", "fixed");
    let mut s = open(&d, campaign_menu::CONTINUE);
    assert_eq!(names(&s), ["CAMPANHA SEM NOME (3)", "MESMA", "MESMA", "??"]);
    let Action::Delete(gone) = done(press(&mut s, &[Down, Down, Delete, Right, Enter])) else { panic!() };
    assert_eq!(gone, a, "the one that was chosen");
}

#[test]
fn a_long_list_scrolls() {
    let d = dir("long");
    for i in 1..=20 {
        save(&campaign(&d, &format!("C{i}"), "fixed").checkpoint(1), 1, "x", i);
    }
    let mut s = open(&d, campaign_menu::CONTINUE);
    let see = |s: &Screens| (s.top, s.sel);
    s.key(Down);
    assert_eq!(see(&s), (0, 1));
    press(&mut s, &[Down; 6]);
    assert_eq!(see(&s), (1, 7));
    press(&mut s, &[Up; 7]);
    assert_eq!(see(&s), (0, 0));
    press(&mut s, &[PageDown, PageDown]);
    assert_eq!(see(&s), (8, 14));
    s.key(PageDown);
    assert_eq!(see(&s), (13, 19));
    s.key(Down);
    assert_eq!(see(&s), (13, 20), "the way back");
    s.key(Down);
    assert_eq!(see(&s), (0, 0), "round");
    s.key(PageUp);
    assert_eq!(see(&s), (0, 0));
    s.wheel(-3.0);
    assert_eq!(see(&s), (3, 3));
    s.wheel(-99.0);
    assert_eq!(see(&s), (13, 13));
    s.wheel(99.0);
    assert_eq!(see(&s), (0, 6));
    // The mouse takes the rows that show.
    s.wheel(-3.0);
    let (x, y) = (400, 80 + LIST_Y as i32 + 5);
    s.hover(800, 600, x, y + LIST_ROW as i32);
    assert_eq!(s.sel, 4);
    s.hover(800, 600, 2, 2);
    assert_eq!((s.sel, s.click(800, 600, 2, 2)), (4, Answer::Stay));
    s.click(800, 600, x, y);
    assert_eq!(s.page, Page::Campaign { of: 3 });
    // Back at the campaign it came from.
    s.key(Escape);
    assert_eq!((s.page, s.sel), (Page::List, 3));
}

#[test]
fn a_save_is_told_by_its_mission_its_kind_and_its_time() {
    let made = |kind, mission, name: &str| {
        let s = Save { kind, path: PathBuf::new(), mission, name: name.into(), modified: SystemTime::now() };
        let (first, second) = marker(&s);
        let time = clock::local(s.modified);
        assert!(second.starts_with(&time) && time.len() == 16, "{second}");
        format!("{first}{}", &second[16..])
    };
    assert_eq!(made(Kind::Checkpoint(5), 5, "Missão 5"), "MISSAO 5 - INICIO DA MISSAO");
    assert_eq!(made(Kind::Autosave(9), 5, "Missão 5"), "MISSAO 5 - SALVAMENTO AUTOMATICO");
    assert_eq!(made(Kind::Slot(9), 5, "Missão 5 (1)"), "MISSAO 5 - JOGO SALVO 10 - MISSAO 5 (1)");
    assert_eq!(made(Kind::Older(0), 5, " "), "MISSAO 5 - JOGO SALVO 1 DE ANTES");
    assert_eq!(made(Kind::Slot(2), 51, "Missão 51 (1)"), "JOGO PERSONALIZADO - JOGO SALVO 3");
}

/// Every screen draws inside the panel, with the longest texts there can be.
#[test]
fn everything_stays_in_the_panel() {
    const { assert!(PANEL_W <= 640 && PANEL_H <= 480) };
    let d = dir("fits");
    let long = "W".repeat(31);
    save(&d.0.join("save0.sav"), 25, &long, 1);
    for i in 0..9 {
        let c = campaign(&d, &"W".repeat(24 + i * 20), "original");
        save(&c.dir.join("save0.sav"), 25, &long, 2 + i as u64);
        save(&c.dir.join("save1.sav"), 51, &long, 2 + i as u64);
        if i == 0 {
            (14..=25).for_each(|m| save(&c.checkpoint(m), m, &long, 50));
        }
    }
    campaign(&d, "", "fixed");
    let mut errors = vec![None];
    errors.extend([EMPTY_NAME, NAME_TAKEN, CREATE_FAILED, LOAD_FAILED, DELETE_FAILED, NOT_DELETABLE].map(Some));
    let mut s = open(&d, campaign_menu::NEW);
    s.name = "W".repeat(AGAIN_NAME_MAX);
    s.rules = Rules::from(Profile::Original);
    assert_eq!(s.list.len(), 11);
    let mut pages = vec![Page::New { again: None }, Page::New { again: Some((0, 25)) }, Page::List];
    pages.extend(
        (0..11).flat_map(|of| [Page::Campaign { of }, Page::Saves { of }, Page::Missions { of }, Page::Delete { of }]),
    );
    // One with missions, one that has none though it was played, and one that was not.
    assert_eq!([1, 2, 10].map(|of| (s.list[of].missions().len(), s.list[of].saves.len())), [(12, 14), (0, 2), (0, 0)]);
    for page in pages {
        for error in &errors {
            s.go(page, 0);
            s.error = *error;
            // Wider than the game's frames, to see what goes over the edge.
            let (w, h) = (1000, 480);
            let mut rgba = vec![0; w * h * 4];
            s.draw(&mut rgba, w, h);
            let (px, py) = origin(w, h);
            let outside = (0..w * h).filter(|i| {
                let (x, y) = (i % w, i / w);
                rgba[i * 4 + 3] != 0 && !((px..px + PANEL_W).contains(&x) && (py..py + PANEL_H).contains(&y))
            });
            assert_eq!(outside.count(), 0, "{page:?}");
            // And the 8 pixels at each side have nothing but the panel's two lines.
            let bg = |x: usize, y: usize| rgba[(y * w + x) * 4..][..4] == BG;
            let mut rows = py + 2..py + PANEL_H - 2;
            assert!(rows.all(|y| (0..8).all(|x| bg(px + x, y) && bg(px + PANEL_W - 1 - x, y))), "{page:?} {error:?}");
        }
        // The areas neither meet nor leave the panel.
        let v = s.areas();
        for (n, (_, a)) in v.iter().enumerate() {
            assert!(a.x + a.w <= PANEL_W && a.y + a.h < HELP_Y);
            let apart = |b: &Area| a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
            assert!(v[n + 1..].iter().all(|(_, b)| apart(b)), "{page:?}");
        }
    }
}

/// P6-52: from a campaign to one of its missions, and a new campaign for it with the old one's rules.
#[test]
fn a_mission_is_chosen_to_be_played_again() {
    let d = dir("again");
    let mut a = campaign(&d, "Zé", "fixed-no-c40");
    (a.created, a.played) = (1, 1);
    a.store().unwrap();
    for (mission, age) in [(1, 9), (10, 3), (2, 1)] {
        save(&a.checkpoint(mission), mission, "x", age);
    }
    // No missions to play again: a slot, a skirmish, a map, and a start of something else than its name says.
    save(&a.dir.join("save1.sav"), 11, "x", 2);
    save(&a.checkpoint(51), 51, "x", 2);
    save(&a.checkpoint(50), 50, "x", 2);
    save(&a.checkpoint(12), 7, "x", 2);
    let mut s = open(&d, campaign_menu::CONTINUE);
    assert_eq!(press(&mut s, &[Enter, Down, Down, Enter]), Answer::Stay);
    assert_eq!((s.page, s.sel, s.rows()), (Page::Missions { of: 0 }, 0, 3));
    let missions = |s: &Screens| s.list[0].missions().iter().map(|m| m.mission).collect::<Vec<_>>();
    assert_eq!(missions(&s), [1, 2, 10], "by their numbers, not by their dates");
    assert_eq!(press(&mut s, &[Down, Down, Enter]), Answer::Stay, "nothing is made before its name is confirmed");
    assert_eq!((s.page, s.name.as_str()), (Page::New { again: Some((0, 10)) }, "Zé - missao 10"));
    let again = |name: &str, mission, profile| {
        // C40's switch is the old campaign's.
        let rules = Rules { profile, ..Rules::parse("fixed-no-c40").unwrap() };
        does(Action::Again { of: a.clone(), mission, name: name.into(), rules })
    };
    assert_eq!(press(&mut s, &[Enter]), again("Zé - missao 10", 10, Profile::Fixed));
    // The name and the rules can be changed.
    s.text("!");
    assert_eq!(press(&mut s, &[Right, Enter]), again("Zé - missao 10!", 10, Profile::Original));
    s.name = "zé".into();
    assert_eq!((press(&mut s, &[Enter]), s.error), (Answer::Stay, Some(NAME_TAKEN)));
    // The way back, and another mission: its own name, and the campaign's rules again.
    assert_eq!(press(&mut s, &[Escape]), Answer::Stay);
    assert_eq!((s.page, s.sel), (Page::Missions { of: 0 }, 2));
    assert_eq!(press(&mut s, &[Up, Up, Enter, Enter]), again("Zé - missao 1", 1, Profile::Fixed));
    press(&mut s, &[Escape, Escape]);
    assert_eq!((s.page, s.sel), (Page::Campaign { of: 0 }, 2));
    press(&mut s, &[Enter, Down, Down, Down, Enter]);
    assert_eq!(s.page, Page::Campaign { of: 0 }, "the button for the way back");
    // With the mouse.
    s.click(800, 600, 400, 80 + 216 + 10);
    s.click(800, 600, 400, 80 + (LIST_Y + LIST_ROW) as i32 + 5);
    assert_eq!(s.page, Page::New { again: Some((0, 2)) });
}

#[test]
fn a_mission_played_again_has_a_name_of_its_own() {
    let d = dir("again-names");
    let suggested = |name: &str, others: &[&str], mission| {
        let c = campaign(&d, name, "fixed");
        save(&c.checkpoint(mission), mission, "x", 1);
        let others: Vec<_> = others.iter().map(|n| campaign(&d, n, "fixed")).collect();
        let mut s = open(&d, campaign_menu::CONTINUE);
        s.play_again(s.list.iter().position(|e| e.campaign == c).unwrap(), mission);
        std::fs::remove_dir_all(d.0.join("campaigns")).unwrap();
        assert!(others.len() < 3 && s.name.chars().count() <= AGAIN_NAME_MAX);
        s.name
    };
    assert_eq!(suggested("Campanha 1", &[], 5), "Campanha 1 - missao 5");
    assert_eq!(suggested("Campanha 1", &["CAMPANHA 1 - MISSÃO 5"], 5), "Campanha 1 - missao 5 (2)");
    let two = ["Campanha 1 - missao 5", "Campanha 1 - missao 5 (2)"];
    assert_eq!(suggested("Campanha 1", &two, 5), "Campanha 1 - missao 5 (3)");
    // Again from one that was made so.
    assert_eq!(suggested("Campanha 1 - missao 5", &[], 12), "Campanha 1 - missao 12");
    assert_eq!(suggested("Campanha 1 - missao 5 (2)", &[], 5), "Campanha 1 - missao 5");
    assert_eq!(suggested("A - missao final", &[], 5), "A - missao final - missao 5");
    // Too long: the mission stays.
    assert_eq!(suggested(&"M".repeat(40), &[], 12), format!("{} - missao 12", "M".repeat(21)));
    assert_eq!(suggested("  ", &[], 5), "Campanha sem nome (1) - missao 5");
    // The older saves' campaign, whose missions since then have their starts.
    let c = Campaign::automatic(&d.0);
    c.store().unwrap();
    save(&c.checkpoint(12), 12, "x", 1);
    let mut s = open(&d, campaign_menu::CONTINUE);
    press(&mut s, &[Enter, Down, Down, Enter, Enter]);
    assert_eq!((s.name.as_str(), s.rules), ("Jogos salvos de antes - missao 12", Rules::from(Profile::Fixed)));
    s.key(Backspace);
    s.text("xy");
    assert_eq!(s.name, "Jogos salvos de antes - missao 1x", "as long as it shows, and no longer");
}

/// `RL_RULES` shows as what the run goes by, and the new campaign has the rules of the old one.
#[test]
fn rules_set_from_outside_are_not_kept_for_a_mission_played_again() {
    let d = dir("again-locked");
    let c = campaign(&d, "A", "original");
    save(&c.checkpoint(1), 1, "x", 1);
    let mut s = Screens::open(campaign_menu::CONTINUE, &d.0, Rules::from(Profile::Fixed), true);
    let a = done(press(&mut s, &[Enter, Down, Down, Enter, Enter, Right, Enter]));
    let Action::Again { rules, .. } = a else { panic!("{a:?}") };
    assert_eq!((rules, s.locked), (Rules::from(Profile::Original), Some(Rules::from(Profile::Fixed))));
}

/// Whether the 14 rows from `y` of the panel, inside the frames, are what `draw` makes there.
fn shows(s: &Screens, y: usize, draw: impl Fn(&mut Canvas)) -> bool {
    let blank = || vec![0; 640 * 480 * 4];
    let (mut is, mut want) = (blank(), blank());
    s.draw(&mut is, 640, 480);
    let at = origin(640, 480);
    let mut c = Canvas { rgba: &mut want, w: 640, at };
    c.fill(0, y, PANEL_W, 14, BG);
    draw(&mut c);
    (at.1 + y..at.1 + y + 14).all(|row| {
        let line = (row * 640 + 22) * 4..(row * 640 + PANEL_W - 22) * 4;
        is[line.clone()] == want[line]
    })
}

#[test]
fn an_empty_list_of_missions_says_why() {
    let d = dir("again-empty");
    let c = campaign(&d, "A", "fixed");
    let says = |s: &Screens, y, text: &str, colour| shows(s, y, |c| c.centred(y, text, 2, colour));
    let mut s = open(&d, campaign_menu::CONTINUE);
    press(&mut s, &[Enter, Down, Down, Enter]);
    assert_eq!((s.page, s.rows()), (Page::Missions { of: 0 }, 0));
    assert!(says(&s, 160, NO_MISSIONS, TEXT) && says(&s, 200, NOT_BEGUN, GOLD));
    save(&c.dir.join("save1.sav"), 3, "x", 1);
    s.read(&d.0);
    assert!(says(&s, 160, NO_MISSIONS, TEXT));
    assert!(says(&s, 200, NOT_KEPT[0], GOLD) && says(&s, 230, NOT_KEPT[1], GOLD));
    // Enter goes back, for there is nothing else.
    assert_eq!(press(&mut s, &[Enter]), Answer::Stay);
    assert_eq!(s.page, Page::Campaign { of: 0 });
}

#[test]
fn the_screens_of_a_mission_played_again_say_which() {
    let d = dir("again-shows");
    let c = campaign(&d, "A", "original");
    save(&c.checkpoint(4), 4, "x", 5);
    save(&c.checkpoint(12), 12, "x", 3);
    save(&c.dir.join("save1.sav"), 12, "x", 1);
    let mut s = Screens::open(campaign_menu::CONTINUE, &d.0, Rules::from(Profile::Fixed), true);
    press(&mut s, &[Enter, Down, Down]);
    assert!(shows(&s, 231, |c| c.centred(231, AGAIN, 2, WHITE)));
    s.key(Enter);
    for (i, (text, colour)) in [("MISSAO 4", WHITE), ("MISSAO 12", TEXT)].into_iter().enumerate() {
        let y = LIST_Y + i * LIST_ROW + 6;
        assert!(shows(&s, y, |c| c.text(30, y, &format!("{text} - INICIO DA MISSAO"), 2, colour)), "{text}");
    }
    press(&mut s, &[Down, Enter]);
    let begins =
        |s: &Screens| shows(s, 262, |c| c.centred(262, "COMECA NA MISSAO 12 - A OUTRA CAMPANHA NAO MUDA", 2, TEXT));
    assert!(begins(&s));
    // The rules of this run, which `RL_RULES` has set, though the new campaign will have others.
    let rules = |s: &Screens, name: &str, colour| {
        shows(s, 145, |c| {
            c.text(34, 145, RULES, 2, TEXT);
            c.text(160, 145, name, 2, colour);
        })
    };
    assert!(rules(&s, "CORRIGIDAS", DIM));
    s.locked = None;
    assert!(rules(&s, "ORIGINAIS", WHITE));
    // A new campaign from its first mission has no such line.
    s.go(Page::New { again: None }, 0);
    assert!(!begins(&s) && shows(&s, 262, |_| ()));
}
