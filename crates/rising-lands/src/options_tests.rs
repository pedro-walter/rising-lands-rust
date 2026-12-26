use super::*;
use crate::look::Look;
use crate::look::tests::{RED, SIZES, at, draw, holds, looks, made};

const FIXED: Rules = Rules { profile: Profile::Fixed, c40_off: false };

/// The panel with the `n`th row of the game page selected.
fn game_page(n: usize) -> Options {
    Options { sel: FIRST_PAGE.len() + n, ..Options::default() }
}

#[test]
fn selection_wraps_over_the_pages_and_volumes_step_within_bounds() {
    let mut o = Options::default();
    o.select(-1);
    assert_eq!((o.sel, o.page(), o.row()), (10, 1, Row::Record));
    o.select(1);
    assert_eq!((o.sel, o.page(), o.row()), (0, 0, Row::Music));
    o.turn(1);
    assert_eq!(o.row(), Row::Rules);
    o.turn(1);
    assert_eq!(o.row(), Row::Music);
    o.turn(-1);
    assert_eq!(o.row(), Row::Rules);
    o.turn(1);
    let mut v = Volumes::default();
    let mut p = Prefs::default();
    o.adjust(&mut v, &mut p, 1);
    assert_eq!(v.music, 100);
    for _ in 0..30 {
        o.adjust(&mut v, &mut p, -1);
    }
    assert_eq!(v.music, 0);
    o.sel = 1;
    o.adjust(&mut v, &mut p, -1);
    assert_eq!(v.hammer, 95);
    assert_eq!(v.effects, 100);
    // On the switch rows left/right turn them off/on.
    o.sel = 4;
    o.adjust(&mut v, &mut p, -1);
    assert!(!p.edge_scroll);
    o.adjust(&mut v, &mut p, 1);
    assert!(p.edge_scroll);
    o.sel = 5;
    o.adjust(&mut v, &mut p, 1);
    assert!(p.fullscreen);
    o.sel = 8;
    o.adjust(&mut v, &mut p, 1);
    assert!(p.net_ai);
}

#[test]
fn the_rules_rows_change_what_the_next_start_plays_by() {
    let (mut v, mut p) = (Volumes::default(), Prefs::default());
    let o = game_page(0);
    assert_eq!(o.value(Row::Rules, &p), ("Originais".into(), true));
    assert_eq!(o.value(Row::C40, &p), (NOT_APPLYING.into(), false));
    // Under `original` the C40 row does nothing.
    game_page(1).adjust(&mut v, &mut p, -1);
    assert!(p.c40);
    assert_eq!(o.notes(&p)[1..], [NEXT_START, ORIGINAL_FREEZES], "nothing was changed");
    o.adjust(&mut v, &mut p, 1);
    assert_eq!(p.rules, Some(Profile::Fixed));
    assert_eq!(o.value(Row::C40, &p), ("Sim".into(), true));
    assert_eq!(o.notes(&p)[1..], [NEXT_START.to_string(), "Agora em uso: regras originais".to_string()]);
    game_page(1).adjust(&mut v, &mut p, -1);
    assert_eq!(p.chosen_rules(Profile::Original).name(), "fixed-no-c40");
    let running = Options { running: FIXED, ..game_page(0) };
    assert_eq!(running.notes(&p)[1..], [NEXT_START, "Agora em uso: regras corrigidas"]);
    let running = Options { running: Rules::new(Profile::Fixed, false), ..game_page(0) };
    assert_eq!(running.notes(&p)[1..], [NEXT_START]);
    o.adjust(&mut v, &mut p, -1);
    assert_eq!(p.chosen_rules(Profile::Original), Rules::default());
    let now = "Agora em uso: regras corrigidas sem a correção das ondas";
    assert_eq!(running.notes(&p)[1..], [NEXT_START, now, ORIGINAL_FREEZES]);
}

/// P6-59: in a campaign the change counts from its next load or mission, and a mission on the screen goes on as it is.
#[test]
fn in_a_campaign_the_notes_say_when_a_change_counts() {
    let (fixed, original) = (Some(Profile::Fixed), Some(Profile::Original));
    let notes = |rules, mission| {
        let o = Options { running: FIXED, campaign: true, mission, ..game_page(0) };
        o.notes(&Prefs { rules, ..Prefs::default() })[1..].to_vec()
    };
    let now = "Agora em uso: regras corrigidas";
    assert_eq!(notes(fixed, true), [NEXT_LOAD, THIS_MISSION]);
    assert_eq!(notes(original, true), [NEXT_LOAD, THIS_MISSION, now, ORIGINAL_FREEZES]);
    assert_eq!(notes(fixed, false), [NEXT_LOAD]);
    // A skirmish, for which no campaign is open.
    let o =
        Options { running: FIXED, campaign: true, new_campaigns: true, mission: true, skirmish: true, ..game_page(0) };
    assert_eq!(o.notes(&Prefs { rules: fixed, ..Prefs::default() })[1..], [NEW_CAMPAIGNS, THIS_SKIRMISH]);
    assert_eq!(notes(original, false), [NEXT_LOAD, ORIGINAL_FREEZES], "in the menu no rules are in use");
}

#[test]
fn rl_rules_is_shown_and_cannot_be_changed() {
    let (mut v, mut p) = (Volumes::default(), Prefs { rules: Some(Profile::Original), ..Prefs::default() });
    let before = p;
    let off = Rules::new(Profile::Fixed, false);
    let locked = |n| Options { running: off, locked: true, ..game_page(n) };
    assert_eq!(locked(0).value(Row::Rules, &p), ("Corrigidas".into(), false));
    assert_eq!(locked(0).value(Row::C40, &p), ("Não".into(), false));
    for n in 0..2 {
        locked(n).adjust(&mut v, &mut p, 1);
        locked(n).click(locked(n).row(), &mut p);
    }
    assert_eq!(p, before);
    assert_eq!(locked(0).notes(&p)[1..], [FROM_ENV]);
}

#[test]
fn autosave_goes_from_off_to_30_minutes() {
    let (mut v, mut p) = (Volumes::default(), Prefs::default());
    assert_eq!(p.autosave, 5);
    let o = game_page(3);
    assert_eq!(o.row(), Row::Autosave);
    assert_eq!(o.value(Row::Autosave, &p).0, "A cada 5 min");
    o.adjust(&mut v, &mut p, -1);
    o.adjust(&mut v, &mut p, -1);
    assert_eq!((p.autosave, o.value(Row::Autosave, &p).0), (0, "Desligado".into()));
    for _ in 0..9 {
        o.adjust(&mut v, &mut p, 1);
    }
    assert_eq!(p.autosave, 30);
    o.click(Row::Autosave, &mut p);
    assert_eq!(p.autosave, 0);
    o.click(Row::Autosave, &mut p);
    assert_eq!(p.autosave, 5);
}

#[test]
fn prefs_round_trip_and_default_to_the_original_behaviour() {
    let d = Prefs::default();
    assert_eq!(Prefs::parse(""), d);
    assert_eq!(
        (d.edge_scroll, d.fullscreen, d.net_ai, d.rules, d.c40, d.autosave, d.record),
        (true, false, false, None, true, 5, true)
    );
    assert!(!d.to_text().contains("rules"), "no answer is saved before there is one");
    let p = Prefs {
        edge_scroll: false,
        fullscreen: true,
        net_ai: true,
        rules: Some(Profile::Fixed),
        c40: false,
        autosave: 0,
        record: false,
    };
    assert_eq!(Prefs::parse(&p.to_text()), p);
    assert_eq!(Prefs::parse("edge_scroll=maybe\nfullscreen=1\nrules=banana"), Prefs { fullscreen: true, ..d });
    assert_eq!(Prefs::parse("autosave=200").autosave, 30);
    assert_eq!(Prefs::parse("autosave=12").autosave, 10);
}

#[test]
fn a_save_keeps_the_lines_it_does_not_set() {
    let old = "music=10\n# mine\nfuture_key=7\nrules=banana\nedge_scroll=0\n";
    let new = keep_unknown_lines(old, "music=20\nedge_scroll=1\n");
    assert_eq!(new, "# mine\nfuture_key=7\nrules=banana\nmusic=20\nedge_scroll=1\n");
    assert_eq!(keep_unknown_lines(&new, "music=20\nedge_scroll=1\n"), new, "the file does not grow");
    assert_eq!(keep_unknown_lines("", "a=1\n"), "a=1\n");
    // The old name of the hammer's volume is read, and the line written after it wins.
    let new = keep_unknown_lines("building=30\n", "hammer=60\n");
    assert_eq!(Volumes::parse(&new).hammer, 60);
}

#[test]
fn clicking_a_switch_row_flips_it_and_a_tab_turns_the_page() {
    for ((w, h), wall) in SIZES.into_iter().flat_map(|s| [(s, false), (s, true)]) {
        let l = layout(w, h, wall);
        let (mut v, mut p) = (Volumes::default(), Prefs::default());
        let mut o = Options { wall, ..Options::default() };
        let x = l.bar_x + 20;
        assert!(o.pointer(&mut v, &mut p, w, h, x, row_top(&l, 0, 4) + 5, true));
        assert!(!p.edge_scroll);
        assert_eq!((o.sel, o.drag), (4, None));
        let name = |t: usize| (l.x + PANEL_W / 2 + TAB_X[t] + 4, l.y + TAB_Y + 4);
        assert!(o.pointer(&mut v, &mut p, w, h, name(1).0, name(1).1, true));
        assert_eq!(o.row(), Row::Rules);
        assert!(o.pointer(&mut v, &mut p, w, h, x, row_top(&l, 1, 0) + 5, true));
        assert_eq!(p.rules, Some(Profile::Fixed));
        assert!(o.pointer(&mut v, &mut p, w, h, x, row_top(&l, 1, 1) + 5, true));
        assert!(!p.c40 && o.drag.is_none());
        assert!(o.pointer(&mut v, &mut p, w, h, x, row_top(&l, 1, 0) + 5, true));
        assert_eq!(p.rules, Some(Profile::Original));
        // Each row has its own place, to the last.
        let places: Vec<_> = (0..600)
            .filter_map(|y| {
                let mut o = Options { sel: 6, wall, ..Options::default() };
                o.pointer(&mut v, &mut p.clone(), w, h, x, y, true).then_some(o.sel)
            })
            .collect();
        assert!(places.is_sorted() && (6..11).all(|r| places.contains(&r)));
        assert!(o.pointer(&mut v, &mut p, w, h, x, row_top(&l, 1, 4) + 5, true));
        assert!(o.row() == Row::Record && !p.record);
        assert!(o.pointer(&mut v, &mut p, w, h, name(0).0, name(0).1, true));
        assert_eq!(o.row(), Row::Music);
        assert_eq!(v, Volumes::default());
        // What closes the panel is none of these.
        let (x, y) = (w as i32 / 2, l.y + CLOSE_Y + 7);
        assert!(o.closes(w, h, x, y) && !o.pointer(&mut v, &mut p, w, h, x, y, true));
        assert!(!o.closes(w, h, x, row_top(&l, 0, 5)) && !o.closes(w, h, 2, 2));
    }
}

#[test]
fn mouse_sets_the_slider_it_lands_on_and_drags_stay_on_their_row() {
    let (w, h) = (800, 600);
    let l = layout(w, h, false);
    let mut o = Options::default();
    let mut v = Volumes::default();
    let y1 = row_top(&l, 0, 1) + 5;
    assert!(o.pointer(&mut v, &mut Prefs::default(), w, h, l.bar_x + GAUGE_W / 2, y1, true));
    assert_eq!((o.sel, v.hammer), (1, 50));
    // Dragging far below the bar still moves row 1, and past the ends clamps.
    assert!(o.pointer(&mut v, &mut Prefs::default(), w, h, l.bar_x - 80, y1 + 200, false));
    assert_eq!(v.hammer, 0);
    assert!(o.pointer(&mut v, &mut Prefs::default(), w, h, l.bar_x + GAUGE_W + 40, y1, false));
    assert_eq!(v.hammer, 100);
    o.drag = None;
    assert!(!o.pointer(&mut v, &mut Prefs::default(), w, h, 5, 5, true), "outside every bar");
    assert!(!o.pointer(&mut v, &mut Prefs::default(), w, h, 5, 5, false), "no drag in progress");
    assert_eq!((v.music, v.effects, v.speech), (100, 100, 100));
}

#[test]
fn draws_a_panel_inside_the_frame_with_the_bars_filled_to_the_volume() {
    let (w, h) = (800, 600);
    let mut v = Volumes { music: 100, hammer: 0, effects: 50, speech: 100 };
    let l = layout(w, h, false);
    let y = |i| row_top(&l, 0, i) + 6;
    let o = Options { sel: 2, ..Options::default() };
    let buf = draw(&Look::default(), w, h, |pen| o.draw(pen, &mut v, Prefs::default()));
    assert_eq!(at(&buf, w, l.x, l.y), [220, 170, 90, 255], "gold top edge");
    assert_eq!(at(&buf, w, 0, 0), [0; 4], "nothing outside the panel");
    assert_eq!(at(&buf, w, l.bar_x + 10, y(2)), [220, 170, 90, 255], "selected bar filled");
    assert_eq!(at(&buf, w, l.bar_x + GAUGE_W - 10, y(2)), [120, 90, 50, 255], "half-filled bar is empty at the right");
    assert_eq!(at(&buf, w, l.bar_x + 10, y(1)), [120, 90, 50, 255], "muted bar is empty");
    // With the art: the same gauges on the stone, and only the selected row in red.
    let buf = draw(&made(), w, h, |pen| o.draw(pen, &mut v, Prefs::default()));
    let (blue, empty) = ([132, 166, 218, 255], [12, 8, 6, 255]);
    let gauges = [(0, 190), (1, 10), (2, 10), (2, 190)].map(|(i, x)| at(&buf, w, l.bar_x + x, y(i)));
    assert_eq!(gauges, [blue, empty, blue, empty]);
    let row = |i| Rect::new(l.left, row_top(&l, 0, i), 200, 14);
    assert_eq!([1, 2, 3].map(|i| holds(&buf, w, row(i), RED)), [false, true, false]);
    assert_eq!(at(&buf, w, 100, 100), [0; 4], "the game shows round the panel");
    // A frame smaller than the panel must not panic.
    for look in looks() {
        for o in [Options::default(), game_page(0), Options { wall: true, ..game_page(0) }] {
            draw(&look, 320, 200, |pen| o.draw(pen, &mut v, Prefs::default()));
        }
    }
}

/// Every text fits its place, on the panel and on the wall, in the smallest frame too.
#[test]
fn everything_fits_640_by_480() {
    const { assert!(PANEL_W <= 640 && PANEL_H <= 480) };
    let running = Options { running: Rules::new(Profile::Fixed, false), campaign: true, mission: true, ..game_page(1) };
    let p = Prefs { rules: Some(Profile::Original), autosave: 30, ..Prefs::default() };
    assert_eq!(running.notes(&p).len(), 5, "as many as there can be");
    for (look, wall) in looks().iter().flat_map(|l| [(l, false), (l, l.has_art())]) {
        let l = layout(640, 480, wall);
        assert!(l.y >= 0 && l.left >= l.x + BOX.x + 4 && l.right <= l.x + BOX.x + BOX.w - 4);
        let width = |t: &str| look.width(t, Face::Entry);
        for row in FIRST_PAGE.into_iter().chain(SECOND_PAGE) {
            let taken = if row.slider().is_some() { GAUGE_W } else { width(&running.value(row, &p).0) };
            assert!(width(row.label()) + taken + 8 <= l.right - l.left, "{}", row.label());
        }
        for (page, rows) in [(0, FIRST_PAGE.len()), (1, SECOND_PAGE.len())] {
            let end = if page == 0 { BOX.y + BOX.h } else { NOTES_Y };
            assert!(row_top(&l, page, rows - 1) + GAUGE_H + 2 < l.y + end);
        }
        // The notes of any row, in a mission and in the menus.
        for n in 0..SECOND_PAGE.len() {
            for (campaign, new_campaigns, mission) in [(true, false, true), (true, true, false), (false, false, true)] {
                let o = Options { campaign, new_campaigns, mission, ..game_page(n) };
                let o = Options { running: running.running, ..o };
                let lines = o
                    .notes(&p)
                    .iter()
                    .map(|t| look.wrap(t, Face::Note, NOTES_W[usize::from(wall)]).len())
                    .sum::<usize>();
                let end = NOTES_Y + lines as i32 * look.line(Face::Note);
                assert!(end <= BOX.y + BOX.h, "row {n}: {lines} lines");
            }
        }
        if wall {
            assert!(look.width(HELP, Face::Note) <= 620);
            assert!(l.y + CLOSE_Y + 16 < look::help_top(480));
        } else {
            let lines = look.wrap(HELP, Face::Note, PANEL_W - 24).len() as i32;
            assert!(HELP_Y + lines * look.line(Face::Note) <= PANEL_H - 4, "{lines}");
        }
        assert!(width(CLOSE[0]) <= 180 && PAGES.iter().all(|t| width(t) <= TAB_W));
    }
}

/// P6-51: with no campaign open the rows are those of new ones, and the note says so.
#[test]
fn with_no_campaign_open_the_rules_are_for_new_ones() {
    let p = Prefs { rules: Some(Profile::Original), ..Prefs::default() };
    let o = Options { running: Rules::new(Profile::Fixed, true), campaign: true, new_campaigns: true, ..game_page(0) };
    assert_eq!(o.notes(&p), [RULES_NOTE, NEW_CAMPAIGNS, ORIGINAL_FREEZES]);
    assert_eq!(Options { new_campaigns: false, ..o }.notes(&p)[1], NEXT_LOAD);
}
