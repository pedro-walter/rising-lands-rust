use super::*;
use crate::look::tests::{RED, SIZES, draw, holds, looks, made};
use rl_hybrid::recording::file::{Began, Head, Info};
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
    assert_eq!(s.error(), Some(EMPTY_NAME));
    // What the font cannot show is not taken, and an accent stays in the name.
    s.text("Zé\n\u{1f600}\u{4e2d}~=/ç ");
    assert_eq!((s.name.as_str(), s.error()), ("  Zé/ç ", None));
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
        assert_eq!(s.error(), Some(NAME_TAKEN));
    }
    s.key(Backspace);
    assert_eq!(s.error(), None);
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
    assert_eq!(names(&s), [OLDER, "B", "A", "Vazia"], "the one played last is first");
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
    assert_eq!(names(&s), ["A", OLDER, "B", "Vazia"]);
    // A skirmish saved since is no going on with its campaign.
    save(&b.dir.join("save2.sav"), 51, "x", 0);
    s.read(&d.0);
    assert_eq!(names(&s), ["A", OLDER, "B", "Vazia"]);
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
    assert_eq!((s.page, s.error()), (Page::List, Some(NOT_DELETABLE)));
    s.key(Enter);
    assert_eq!((s.choices(), s.error()), (4, None));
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
    assert_eq!((s.page, s.error()), (Page::Delete { of: 1 }, Some(DELETE_FAILED)));
    c.delete().unwrap();
    s.deleted(&d.0);
    assert_eq!((s.page, s.error(), names(&s)), (Page::List, None, vec![OLDER.to_string()]));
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
    assert_eq!(names(&s), ["Campanha sem nome (3)", "Mesma", "Mesma", "??"]);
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
    let (x, y) = (400, look::wall_top(600) + s.list().0 + 5);
    s.hover(800, 600, x, y + s.list().1);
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
    assert_eq!(made(Kind::Checkpoint(5), 5, "Missão 5"), "Missão 5 - início da missão");
    assert_eq!(made(Kind::Autosave(9), 5, "Missão 5"), "Missão 5 - salvamento automático");
    assert_eq!(made(Kind::Slot(9), 5, "Missão 5 (1)"), "Missão 5 - jogo salvo 10 - Missão 5 (1)");
    assert_eq!(made(Kind::Older(0), 5, " "), "Missão 5 - jogo salvo 1 de antes");
    assert_eq!(made(Kind::Slot(2), 51, "Missão 51 (1)"), "Jogo personalizado - jogo salvo 3");
}

/// Every screen draws inside its column, with the longest texts there can be.
#[test]
fn everything_stays_in_its_place() {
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
    errors.extend([EMPTY_NAME, NAME_TAKEN, CREATE_FAILED, LOAD_FAILED, DELETE_FAILED, NOT_DELETABLE, WHY].map(Some));
    let mut s = open(&d, campaign_menu::NEW);
    s.name = "W".repeat(AGAIN_NAME_MAX);
    s.rules = Rules::from(Profile::Original);
    assert_eq!(s.list.len(), 11);
    let mut pages = vec![Page::New { again: None }, Page::New { again: Some((0, 25)) }, Page::List];
    pages.extend(
        (0..11).flat_map(|of| [Page::Campaign { of }, Page::Saves { of }, Page::Missions { of }, Page::Delete { of }]),
    );
    pages.extend([Page::Skirmish, Page::Skirmishes]);
    s.skirmishes = Campaign::saved_skirmishes(&d.0);
    assert_eq!(s.skirmishes.len(), 9);
    pages.extend([Page::Recordings, Page::Recording { of: 0 }, Page::Recording { of: 8 }]);
    pages.push(Page::DeleteRecording { of: 0 });
    s.recordings = recordings(9);
    // The longest line about the difficulty.
    ROWS.iter().for_each(|&r| s.choice.step(r, -1));
    s.choice.step(ROWS[2], -1);
    // One with missions, one that has none though it was played, and one that was not.
    assert_eq!([1, 2, 10].map(|of| (s.list[of].missions().len(), s.list[of].saves.len())), [(12, 14), (0, 2), (0, 0)]);
    for look in looks() {
        // On a frame that shows nothing but the texts: those of a 640 x 480 one, with room round them.
        let (w, h) = (1000, 480);
        for &page in &pages {
            for error in &errors {
                s.go(page, 0);
                s.error = error.map(Into::into);
                let wall = draw(&look, w, h, |pen| pen.wall(true));
                let rgba = draw(&look, w, h, |pen| s.draw(pen));
                let changed = |x: usize, y: usize| rgba[(y * w + x) * 4..][..4] != wall[(y * w + x) * 4..][..4];
                let outside = (0..w * h).filter(|i| !(188..812).contains(&(i % w)) && changed(i % w, i / w));
                assert_eq!(outside.count(), 0, "{page:?} {error:?}");
                // Between the last line and the help there is a row with nothing.
                let help = look::help_top(h) as usize;
                assert!((help - 6..help + 1).any(|y| (0..w).all(|x| !changed(x, y))), "{page:?} {error:?}");
            }
        }
    }
    for (w, h) in SIZES {
        for &page in &pages {
            s.go(page, 0);
            // The areas neither meet nor leave the column, and what is in one is chosen there.
            let (v, top) = (s.areas(), look::wall_top(h));
            for (n, (i, a)) in v.iter().enumerate() {
                assert!(a.x >= -COLUMN / 2 && a.x + a.w <= COLUMN / 2 && a.y > 25);
                assert!(top + a.y + a.h < look::help_top(h));
                let apart = |b: &Rect| a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(v[n + 1..].iter().all(|(_, b)| apart(b)), "{page:?}");
                let (x, y) = (w as i32 / 2 + a.x, top + a.y);
                let corners = [(x, y), (x + a.w - 1, y + a.h - 1)].map(|(x, y)| s.at(w, h, x, y));
                assert_eq!(corners, [Some(*i); 2], "{page:?}");
            }
        }
    }
}

/// What is chosen is in red, inside the place where a click chooses it, and nothing else is.
#[test]
fn the_choice_is_red_where_the_mouse_finds_it() {
    let d = dir("red");
    let c = campaign(&d, "A", "fixed");
    save(&c.checkpoint(1), 1, "x", 3);
    save(&c.checkpoint(2), 2, "x", 2);
    let mut s = open(&d, campaign_menu::CONTINUE);
    let look = made();
    let all = [
        Page::New { again: None },
        Page::List,
        Page::Campaign { of: 0 },
        Page::Saves { of: 0 },
        Page::Missions { of: 0 },
        Page::Delete { of: 0 },
        Page::Skirmish,
        Page::Skirmishes,
        Page::Recordings,
        Page::Recording { of: 0 },
        Page::Recording { of: 1 },
        Page::DeleteRecording { of: 1 },
    ];
    s.recordings = recordings(2);
    save(&c.dir.join("save1.sav"), 51, "x", 2);
    s.skirmishes = Campaign::saved_skirmishes(&d.0);
    for page in all {
        for sel in 0..s.areas().len() {
            s.go(page, 0);
            s.sel = sel.min(s.choices() - 1);
            let rgba = draw(&look, 800, 600, |pen| s.draw(pen));
            for (i, a) in s.areas() {
                let here = Rect::new(400 + a.x, look::wall_top(600) + a.y, a.w, a.h);
                assert_eq!(holds(&rgba, 800, here, RED), i == s.sel, "{page:?} {i}");
            }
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
    assert_eq!((s.page, s.name.as_str()), (Page::New { again: Some((0, 10)) }, "Zé - missão 10"));
    let again = |name: &str, mission, profile| {
        // C40's switch is the old campaign's.
        let rules = Rules { profile, ..Rules::parse("fixed-no-c40").unwrap() };
        does(Action::Again { of: a.clone(), mission, name: name.into(), rules })
    };
    assert_eq!(press(&mut s, &[Enter]), again("Zé - missão 10", 10, Profile::Fixed));
    // The name and the rules can be changed.
    s.text("!");
    assert_eq!(press(&mut s, &[Right, Enter]), again("Zé - missão 10!", 10, Profile::Original));
    s.name = "zé".into();
    assert_eq!((press(&mut s, &[Enter]), s.error()), (Answer::Stay, Some(NAME_TAKEN)));
    // The way back, and another mission: its own name, and the campaign's rules again.
    assert_eq!(press(&mut s, &[Escape]), Answer::Stay);
    assert_eq!((s.page, s.sel), (Page::Missions { of: 0 }, 2));
    assert_eq!(press(&mut s, &[Up, Up, Enter, Enter]), again("Zé - missão 1", 1, Profile::Fixed));
    press(&mut s, &[Escape, Escape]);
    assert_eq!((s.page, s.sel), (Page::Campaign { of: 0 }, 2));
    press(&mut s, &[Enter, Down, Down, Down, Enter]);
    assert_eq!(s.page, Page::Campaign { of: 0 }, "the button for the way back");
    // With the mouse.
    let top = look::wall_top(600);
    s.click(800, 600, 400, top + 180);
    s.click(800, 600, 400, top + s.list().0 + s.list().1 + 5);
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
    assert_eq!(suggested("Campanha 1", &[], 5), "Campanha 1 - missão 5");
    assert_eq!(suggested("Campanha 1", &["CAMPANHA 1 - MISSÃO 5"], 5), "Campanha 1 - missão 5 (2)");
    let two = ["Campanha 1 - missão 5", "Campanha 1 - missão 5 (2)"];
    assert_eq!(suggested("Campanha 1", &two, 5), "Campanha 1 - missão 5 (3)");
    // Again from one that was made so.
    assert_eq!(suggested("Campanha 1 - missão 5", &[], 12), "Campanha 1 - missão 12");
    assert_eq!(suggested("Campanha 1 - missão 5 (2)", &[], 5), "Campanha 1 - missão 5");
    assert_eq!(suggested("A - missão final", &[], 5), "A - missão final - missão 5");
    // And one that was named before the names had accents.
    assert_eq!(suggested("Campanha 1 - missao 5 (2)", &[], 12), "Campanha 1 - missão 12");
    assert_eq!(suggested("Campanha 1", &["Campanha 1 - missao 5"], 5), "Campanha 1 - missão 5 (2)");
    // Too long: the mission stays.
    assert_eq!(suggested(&"M".repeat(40), &[], 12), format!("{} - missão 12", "M".repeat(21)));
    assert_eq!(suggested("  ", &[], 5), "Campanha sem nome (1) - missão 5");
    // The older saves' campaign, whose missions since then have their starts.
    let c = Campaign::automatic(&d.0);
    c.store().unwrap();
    save(&c.checkpoint(12), 12, "x", 1);
    let mut s = open(&d, campaign_menu::CONTINUE);
    press(&mut s, &[Enter, Down, Down, Enter, Enter]);
    assert_eq!((s.name.as_str(), s.rules), ("Jogos salvos de antes - missão 12", Rules::from(Profile::Fixed)));
    s.key(Backspace);
    s.text("xy");
    assert_eq!(s.name, "Jogos salvos de antes - missão 1x", "as long as it shows, and no longer");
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

/// Whether the line at `y` from the title is what `line` draws on the wall.
fn shows(s: &Screens, y: i32, line: impl Fn(&mut Canvas)) -> bool {
    let look = made();
    let is = draw(&look, 640, 480, |pen| s.draw(pen));
    let want = draw(&look, 640, 480, |pen| {
        pen.wall(true);
        line(&mut Canvas { cx: 320, top: look::wall_top(480), pen });
    });
    let first = (look::wall_top(480) + y) as usize * 640 * 4;
    let rows = first..first + 13 * 640 * 4;
    is[rows.clone()] == want[rows]
}

fn says(s: &Screens, y: i32, text: &str, face: Face, ink: Ink) -> bool {
    shows(s, y, |c| c.centred(y, text, face, ink))
}

#[test]
fn an_empty_list_of_missions_says_why() {
    let d = dir("again-empty");
    let c = campaign(&d, "A", "fixed");
    let mut s = open(&d, campaign_menu::CONTINUE);
    press(&mut s, &[Enter, Down, Down, Enter]);
    assert_eq!((s.page, s.rows()), (Page::Missions { of: 0 }, 0));
    assert!(says(&s, 120, NO_MISSIONS, Face::Entry, Ink::Plain) && says(&s, 160, NOT_BEGUN, Face::Entry, Ink::Dim));
    save(&c.dir.join("save1.sav"), 3, "x", 1);
    s.read(&d.0);
    assert!(says(&s, 120, NO_MISSIONS, Face::Entry, Ink::Plain));
    assert!(says(&s, 160, NOT_KEPT[0], Face::Entry, Ink::Dim) && says(&s, 186, NOT_KEPT[1], Face::Entry, Ink::Dim));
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
    assert!(says(&s, 172, AGAIN, Face::Entry, Ink::Chosen));
    s.key(Enter);
    for (i, (text, ink)) in [("Missão 4", Ink::Chosen), ("Missão 12", Ink::Plain)].into_iter().enumerate() {
        let y = LIST_Y[0] + i as i32 * LIST_ROW[0];
        let text = format!("{text} - início da missão");
        assert!(shows(&s, y, |c| c.pen.text(c.cx - COLUMN / 2, c.top + y, &text, Face::Head, ink)), "{text}");
    }
    press(&mut s, &[Down, Enter]);
    let note = "Começa na missão 12 - a outra campanha não muda";
    let begins = |s: &Screens| says(s, 254, note, Face::Entry, Ink::Plain);
    assert!(begins(&s));
    // The rules of this run, which `RL_RULES` has set, though the new campaign will have others.
    let rules = |s: &Screens, name: &str, ink| shows(s, 171, |c| c.pen.stepper(c.cx, c.top + 171, name, ink));
    assert!(rules(&s, "Corrigidas", Ink::Dim));
    s.locked = None;
    assert!(rules(&s, "Originais", Ink::Plain));
    // A new campaign from its first mission has no such line.
    s.go(Page::New { again: None }, 0);
    assert!(!begins(&s) && shows(&s, 254, |_| ()));
}

/// P6-48: what a skirmish is to be, with the keys and the mouse; it starts by the rules of F10 or those chosen here.
#[test]
fn a_skirmish_is_chosen_and_started() {
    let d = dir("skirmish");
    let starts = |words: &str, rules: &str| {
        does(Action::Skirmish(skirmish::Setup::parse(words).unwrap(), Rules::parse(rules).unwrap()))
    };
    let mut s = open(&d, campaign_menu::SKIRMISH);
    assert_eq!(press(&mut s, &[Enter]), starts("CIRQUE 1", "fixed"));
    assert_eq!(press(&mut s, &[Right, Down, Right, Down, Left, Enter]), starts("MASSIF 2 easy", "fixed"));
    let keys = [Down, Right, Down, Left, Down, Right, Down, Enter];
    assert_eq!(press(&mut s, &keys), starts("MASSIF 2 easy tech monsters", "original"), "the button");
    // On the buttons the arrows change nothing.
    assert_eq!(press(&mut s, &[Right, Left, Left, Enter]), starts("MASSIF 2 easy tech monsters", "original"));
    assert_eq!(press(&mut s, &[Down, Down, Enter]), Answer::Close);
    assert_eq!(press(&mut s, &[Escape]), Answer::Close);
    // The mouse: the arrow at the left goes back, the value and its other arrow on; the button starts.
    let mut s = open(&d, campaign_menu::SKIRMISH);
    let top = look::wall_top(600);
    let row = |i: i32| top + ROW_Y + i * ROW_STEP + 8;
    for (x, i) in [(VALUE_X - 95, 0), (VALUE_X, 1), (VALUE_X + 95, 1), (VALUE_X + 95, 2), (VALUE_X, 5)] {
        assert_eq!(s.click(800, 600, 400 + x, row(i)), Answer::Stay);
    }
    assert_eq!(s.click(800, 600, 400, top + START_Y + 5), starts("ALIBABA 3 hard", "original"));
    // `RL_RULES`.
    let mut s = Screens::open(campaign_menu::SKIRMISH, &d.0, Rules::from(Profile::Fixed), true);
    assert_eq!(press(&mut s, &[Up, Up, Up, Up, Right, Enter]), starts("CIRQUE 1", "fixed"));
    // What was started last is there again.
    crate::skirmish_screen::remember(&d.0, skirmish::Setup::parse("CRANE 3 hard tech").unwrap()).unwrap();
    assert_eq!(press(&mut open(&d, campaign_menu::SKIRMISH), &[Enter]), starts("CRANE 3 hard tech", "fixed"));
}

#[test]
fn a_skirmish_says_what_is_chosen() {
    let d = dir("skirmish-says");
    let mut s = open(&d, campaign_menu::SKIRMISH);
    let stock = "Dificuldade normal: o rival começa com 180 de comida e 120 rochas";
    assert!(says(&s, NOTES_Y, stock, Face::Note, Ink::Plain));
    for row in ROWS {
        for look in looks() {
            // Whole in a frame of 640 columns, whatever is chosen.
            for _ in 0..30 {
                s.choice.step(row, 1);
                assert!(look.width(s.choice.note(row), Face::Note) <= 600, "{row:?}");
            }
        }
        assert!(says(&s, NOTES_Y + 17, s.choice.note(row), Face::Note, Ink::Dim), "{row:?}");
        s.key(Down);
    }
    assert!(says(&s, NOTES_Y + 17, options::RULES_NOTE, Face::Note, Ink::Dim));
    let warns = |s: &Screens| says(s, NOTES_Y + 34, options::ORIGINAL_FREEZES, Face::Note, Ink::Plain);
    assert!(!warns(&s));
    s.key(Right);
    assert!(warns(&s));
    s.locked = Some(Rules::from(Profile::Fixed));
    assert!(!warns(&s) && says(&s, NOTES_Y + 17, options::FROM_ENV, Face::Note, Ink::Dim));
}

/// The saved skirmishes, those of a campaign's slots among them; each goes on from where it is.
#[test]
fn a_saved_skirmish_is_loaded_from_its_own_list() {
    let d = dir("skirmish-saves");
    let mut s = open(&d, campaign_menu::SKIRMISH);
    press(&mut s, &[Up, Up, Enter]);
    assert_eq!((s.page, s.rows()), (Page::Skirmishes, 0));
    assert!(says(&s, 140, NO_SAVES, Face::Entry, Ink::Plain));
    assert_eq!((press(&mut s, &[Enter]), s.page, s.sel), (Answer::Stay, Page::Skirmish, SKIRMISH_LOAD));
    let a = campaign(&d, "A", "original");
    let own = Campaign::skirmishes(&d.0);
    std::fs::create_dir(&own.dir).unwrap();
    save(&own.dir.join("save2.sav"), 51, "Jogo personalizado (3)", 5);
    save(&own.dir.join("auto000007.sav"), 51, "Jogo personalizado", 9);
    save(&a.dir.join("save4.sav"), 51, "Missão 51 (1)", 1);
    save(&a.dir.join("save5.sav"), 3, "Missão 3 (1)", 0);
    let mut s = open(&d, campaign_menu::SKIRMISH);
    press(&mut s, &[Up, Up, Enter]);
    assert_eq!(s.rows(), 3);
    let names = ["Jogo personalizado - jogo salvo 4", "Jogo personalizado (3)", "Jogo personalizado"];
    for (i, first) in names.into_iter().enumerate() {
        let y = LIST_Y[0] + i as i32 * LIST_ROW[0];
        let row = |c: &mut Canvas| c.pen.text(c.cx - COLUMN / 2, c.top + y, first, Face::Head, ink(i == 0));
        assert!(shows(&s, y, row), "{first}");
    }
    // P6-74: an autosave says so in the words the campaigns have for theirs, whole.
    let second = format!("{} - salvamento automático", clock::local(s.skirmishes[2].1.modified));
    let y = LIST_Y[0] + 2 * LIST_ROW[0] + 21;
    assert!(shows(&s, y, |c| c.pen.text(c.cx - COLUMN / 2, c.top + y, &second, Face::Note, Ink::Plain)));
    let plays = |a: Answer| match done(a) {
        Action::Play(c, Some(s)) => (c.dir, s.kind),
        a => panic!("{a:?}"),
    };
    assert_eq!(plays(press(&mut s, &[Enter])), (a.dir, Kind::Slot(3)));
    assert_eq!(plays(press(&mut s, &[Down, Enter])), (own.dir.clone(), Kind::Slot(1)));
    assert_eq!(plays(press(&mut s, &[Down, Enter])), (own.dir, Kind::Autosave(7)));
    // A failure is told there.
    s.fail(LOAD_FAILED);
    assert!(says(&s, BACK_Y[0] + ERROR_BELOW, LOAD_FAILED, Face::Head, Ink::Plain));
    assert_eq!((press(&mut s, &[Escape]), s.page), (Answer::Stay, Page::Skirmish));
}

/// About the longest reason why one cannot be watched.
const WHY: &str =
    "Esta gravação é de outra versão do jogo (rising-lands 0123456789ab); esta é a rising-lands ba9876543210";

/// `n` recordings; the first ones are automatic and refused, the last is kept and can be played.
fn recordings(n: u64) -> Vec<Item> {
    let item = |i: u64| {
        let last = i == n - 1;
        let name = if last { "guardada-1.rlgame".into() } else { format!("partida-{i}.rlgame") };
        let head =
            Head { mission: 51, map: "ALIBABA".into(), rules: "original".into(), date: 1000 - i, ..Head::default() };
        Item { info: Info { path: name.into(), head, frames: 30 * 3600 * 12 }, refused: (!last).then(|| WHY.into()) }
    };
    (0..n).map(item).collect()
}

/// P6-46: a recording is played, kept or deleted from its page, and the last only after a yes.
#[test]
fn a_recording_is_watched_kept_or_deleted() {
    let d = dir("recordings");
    let mut s = open(&d, campaign_menu::RECORDINGS);
    s.show_recordings(recordings(3), true);
    assert_eq!((s.page, s.rows(), s.choices()), (Page::Recordings, 3, 4));
    // One of another build says why and does nothing else.
    assert_eq!(press(&mut s, &[Enter, Enter]), Answer::Stay);
    assert!(shows(&s, 128, |c| {
        c.pen.lines(c.cx, c.top + 128, WHY, Face::Note, Ink::Plain, COLUMN);
    }));
    assert_eq!(s.page, Page::Recording { of: 0 });
    assert_eq!(press(&mut s, &[Down, Enter]), does(Action::Keep("partida-0.rlgame".into())));
    // The driver has done it: the page is still that one's, which cannot be kept again.
    let mut items = recordings(3);
    items[0].info.path = "guardada-0.rlgame".into();
    s.show_recordings(items, true);
    assert_eq!((s.page, s.choices()), (Page::Recording { of: 0 }, 3));
    // Deleted: Enter alone is a no.
    press(&mut s, &[Down, Enter]);
    assert_eq!((s.page, s.sel), (Page::DeleteRecording { of: 0 }, 0));
    assert_eq!(press(&mut s, &[Enter]), Answer::Stay);
    assert_eq!((s.page, s.sel), (Page::Recordings, 0));
    // From the list, too.
    assert_eq!(
        press(&mut s, &[Down, Down, Key::Delete, Right, Enter]),
        does(Action::DeleteRecording("guardada-1.rlgame".into()))
    );
    let mut items = recordings(3);
    items.pop();
    s.show_recordings(items, true);
    assert_eq!((s.page, s.sel, s.rows()), (Page::Recordings, 2, 2));
    s.key(Key::Delete);
    assert_eq!(s.page, Page::Recordings, "the way back cannot be deleted");
    s.show_recordings(recordings(1), true);
    s.go(Page::Recordings, 0);
    assert_eq!(press(&mut s, &[Enter, Enter]), does(Action::Watch("guardada-1.rlgame".into())));
    assert_eq!(press(&mut s, &[Escape, Escape]), Answer::Close);
}

#[test]
fn the_list_of_recordings_says_what_each_is() {
    let d = dir("recordings-say");
    let mut s = open(&d, campaign_menu::RECORDINGS);
    s.show_recordings(Vec::new(), true);
    let note = |s: &Screens, t: &str| says(s, 166, t, Face::Entry, Ink::Plain);
    assert!(says(&s, 140, recorded::NONE_YET, Face::Entry, Ink::Plain) && note(&s, recorded::COMING));
    s.show_recordings(Vec::new(), false);
    assert!(note(&s, recorded::SWITCHED_OFF) && !note(&s, recorded::COMING));
    let mut items = recordings(3);
    items[2].info.head = Head { mission: 7, rules: "fixed".into(), ..items[2].info.head.clone() };
    s.show_recordings(items, true);
    assert!(says(&s, 31, recorded::NOT_TO_SHARE, Face::Note, Ink::Dim));
    let row = |s: &Screens, i: i32, left: &str, right: &str, ink| {
        let y = LIST_Y[0] + i * LIST_ROW[0];
        let first = |c: &mut Canvas| {
            c.pen.text(c.cx - COLUMN / 2, c.top + y, left, Face::Head, ink);
            c.pen.right(c.cx + COLUMN / 2, c.top + y + 3, right, Face::Note, Ink::Dim);
        };
        shows(s, y, first)
    };
    assert!(row(&s, 0, "Jogo personalizado - ALIBABA", "Originais", Ink::Chosen));
    assert!(row(&s, 1, "Jogo personalizado - ALIBABA", "Originais", Ink::Grey), "of another build");
    assert!(row(&s, 2, "Missão 7", "Corrigidas", Ink::Plain));
    let r = &s.recordings[2];
    assert_eq!((r.length().as_str(), r.rules_and_length().as_str()), ("12:00:00", "Regras corrigidas - 12:00:00"));
    let began = [Began::Mission, Began::Skirmish, Began::Loaded].map(|began| {
        let head = Head { began, ..r.info.head.clone() };
        let r = Item { info: Info { head, ..r.info.clone() }, refused: None };
        r.when().split_once(" - ").unwrap().1.to_string()
    });
    assert_eq!(began, ["do início da missão", "do início do jogo", "de um jogo salvo"]);
}
