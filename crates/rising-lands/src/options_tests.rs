use super::*;

const FIXED: Rules = Rules { profile: Profile::Fixed, c40_off: false };

/// The panel with the `n`th row of the game page selected.
fn game_page(n: usize) -> Options {
    Options { sel: FIRST_PAGE.len() + n, ..Options::default() }
}

#[test]
fn selection_wraps_over_the_pages_and_volumes_step_within_bounds() {
    let mut o = Options::default();
    o.select(-1);
    assert_eq!((o.sel, o.page(), o.row()), (9, 1, Row::Autosave));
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
    assert_eq!(o.value(Row::Rules, &p), ("ORIGINAIS".into(), true));
    assert_eq!(o.value(Row::C40, &p), (NOT_APPLYING.into(), false));
    // Under `original` the C40 row does nothing.
    game_page(1).adjust(&mut v, &mut p, -1);
    assert!(p.c40);
    assert_eq!(o.notes(&p)[1..], [NEXT_START, ORIGINAL_FREEZES], "nothing was changed");
    o.adjust(&mut v, &mut p, 1);
    assert_eq!(p.rules, Some(Profile::Fixed));
    assert_eq!(o.value(Row::C40, &p), ("SIM".into(), true));
    assert_eq!(o.notes(&p)[1..], [NEXT_START.to_string(), "AGORA EM USO: REGRAS ORIGINAIS".to_string()]);
    game_page(1).adjust(&mut v, &mut p, -1);
    assert_eq!(p.chosen_rules(Profile::Original).name(), "fixed-no-c40");
    let running = Options { running: FIXED, ..game_page(0) };
    assert_eq!(running.notes(&p)[1..], [NEXT_START, "AGORA EM USO: REGRAS CORRIGIDAS"]);
    let running = Options { running: Rules::new(Profile::Fixed, false), ..game_page(0) };
    assert_eq!(running.notes(&p)[1..], [NEXT_START]);
    o.adjust(&mut v, &mut p, -1);
    assert_eq!(p.chosen_rules(Profile::Original), Rules::default());
    let now = "AGORA EM USO: REGRAS CORRIGIDAS SEM A CORRECAO DAS ONDAS";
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
    let now = "AGORA EM USO: REGRAS CORRIGIDAS";
    assert_eq!(notes(fixed, true), [NEXT_LOAD, THIS_MISSION]);
    assert_eq!(notes(original, true), [NEXT_LOAD, THIS_MISSION, now, ORIGINAL_FREEZES]);
    assert_eq!(notes(fixed, false), [NEXT_LOAD]);
    assert_eq!(notes(original, false), [NEXT_LOAD, ORIGINAL_FREEZES], "in the menu no rules are in use");
}

#[test]
fn rl_rules_is_shown_and_cannot_be_changed() {
    let (mut v, mut p) = (Volumes::default(), Prefs { rules: Some(Profile::Original), ..Prefs::default() });
    let before = p;
    let off = Rules::new(Profile::Fixed, false);
    let locked = |n| Options { running: off, locked: true, ..game_page(n) };
    assert_eq!(locked(0).value(Row::Rules, &p), ("CORRIGIDAS".into(), false));
    assert_eq!(locked(0).value(Row::C40, &p), ("NAO".into(), false));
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
    assert_eq!(o.value(Row::Autosave, &p).0, "A CADA 5 MIN");
    o.adjust(&mut v, &mut p, -1);
    o.adjust(&mut v, &mut p, -1);
    assert_eq!((p.autosave, o.value(Row::Autosave, &p).0), (0, "DESLIGADO".into()));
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
        (d.edge_scroll, d.fullscreen, d.net_ai, d.rules, d.c40, d.autosave),
        (true, false, false, None, true, 5)
    );
    assert!(!d.to_text().contains("rules"), "no answer is saved before there is one");
    let p = Prefs {
        edge_scroll: false,
        fullscreen: true,
        net_ai: true,
        rules: Some(Profile::Fixed),
        c40: false,
        autosave: 0,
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
    let (w, h) = (800, 600);
    let l = layout(w, h);
    let (mut o, mut v, mut p) = (Options::default(), Volumes::default(), Prefs::default());
    let x = l.bar_x as i32 + 20;
    assert!(o.pointer(&mut v, &mut p, w, h, x, bar_y(&l, 4) as i32 + 5, true));
    assert!(!p.edge_scroll);
    assert_eq!((o.sel, o.drag), (4, None));
    let tab = |t: usize| (l.x + TAB_X[t]) as i32 + 4;
    assert!(o.pointer(&mut v, &mut p, w, h, tab(1), (l.y + TAB_Y) as i32 + 4, true));
    assert_eq!(o.row(), Row::Rules);
    assert!(o.pointer(&mut v, &mut p, w, h, x, bar_y(&l, 0) as i32 + 5, true));
    assert_eq!(p.rules, Some(Profile::Fixed));
    assert!(o.pointer(&mut v, &mut p, w, h, x, bar_y(&l, 1) as i32 + 5, true));
    assert!(!p.c40 && o.drag.is_none());
    assert!(o.pointer(&mut v, &mut p, w, h, x, bar_y(&l, 0) as i32 + 5, true));
    assert_eq!(p.rules, Some(Profile::Original));
    assert!(o.pointer(&mut v, &mut p, w, h, tab(0), (l.y + TAB_Y) as i32 + 4, true));
    assert_eq!(o.row(), Row::Music);
    assert_eq!(v, Volumes::default());
}

#[test]
fn mouse_sets_the_slider_it_lands_on_and_drags_stay_on_their_row() {
    let (w, h) = (800, 600);
    let l = layout(w, h);
    let mut o = Options::default();
    let mut v = Volumes::default();
    let y1 = bar_y(&l, 1) as i32 + 5;
    assert!(o.pointer(&mut v, &mut Prefs::default(), w, h, (l.bar_x + BAR_W / 2) as i32, y1, true));
    assert_eq!((o.sel, v.hammer), (1, 50));
    // Dragging far below the bar still moves row 1, and past the ends clamps.
    assert!(o.pointer(&mut v, &mut Prefs::default(), w, h, l.bar_x as i32 - 80, y1 + 200, false));
    assert_eq!(v.hammer, 0);
    assert!(o.pointer(&mut v, &mut Prefs::default(), w, h, (l.bar_x + BAR_W + 40) as i32, y1, false));
    assert_eq!(v.hammer, 100);
    o.drag = None;
    assert!(!o.pointer(&mut v, &mut Prefs::default(), w, h, 5, 5, true), "outside every bar");
    assert!(!o.pointer(&mut v, &mut Prefs::default(), w, h, 5, 5, false), "no drag in progress");
    assert_eq!((v.music, v.effects, v.speech), (100, 100, 100));
}

#[test]
fn draws_a_panel_inside_the_frame_with_the_bars_filled_to_the_volume() {
    let (w, h) = (800usize, 600usize);
    let mut buf = vec![0u8; w * h * 4];
    let mut v = Volumes { music: 100, hammer: 0, effects: 50, speech: 100 };
    Options { sel: 2, ..Options::default() }.draw(&mut buf, w, h, &mut v, Prefs::default());
    let l = layout(w, h);
    let px = |x: usize, y: usize| -> [u8; 4] { buf[(y * w + x) * 4..][..4].try_into().unwrap() };
    assert_eq!(px(l.x, l.y), [220, 170, 90, 255], "gold top edge");
    assert_eq!(px(0, 0), [0; 4], "nothing outside the panel");
    let y = bar_y(&l, 2) + 2;
    assert_eq!(px(l.bar_x + 10, y), [220, 170, 90, 255], "selected bar filled");
    assert_eq!(px(l.bar_x + BAR_W - 10, y), [120, 90, 50, 255], "half-filled bar is empty at the right");
    assert_eq!(px(l.bar_x + 10, bar_y(&l, 1) + 2), [120, 90, 50, 255], "muted bar is empty");
    // A frame smaller than the panel must not panic.
    let mut small = vec![0u8; 320 * 200 * 4];
    Options::default().draw(&mut small, 320, 200, &mut v, Prefs::default());
    game_page(0).draw(&mut small, 320, 200, &mut v, Prefs::default());
}

/// Every text fits the panel, and the panel both frame sizes, the hidden row included.
#[test]
fn everything_fits_640_by_480() {
    const { assert!(PANEL_W <= 640 && PANEL_H <= 480) };
    let last = bar_y(&layout(640, 480), SECOND_PAGE.len() - 1) + BAR_H;
    let notes_end = ROWS_Y + SECOND_PAGE.len() * ROW_H + 20 + 4 * 18 + 7;
    assert!(last < 480 && notes_end < PANEL_H - 20 && ROWS_Y + FIRST_PAGE.len() * ROW_H < PANEL_H - 20);
    for row in FIRST_PAGE.into_iter().chain(SECOND_PAGE) {
        assert!(20 + overlay::text_width(row.label(), SCALE) - SCALE < 350 - 8, "{}", row.label());
        assert!(overlay::text_width(row.note(), 1) <= PANEL_W - 10, "{}", row.note());
    }
    let running = Options { running: Rules::new(Profile::Fixed, false), campaign: true, mission: true, ..game_page(1) };
    let p = Prefs { rules: Some(Profile::Original), autosave: 30, ..Prefs::default() };
    assert_eq!(running.notes(&p).len(), 5, "as many as there can be");
    for note in running.notes(&p).iter().map(String::as_str).chain([HELP, FROM_ENV, NEXT_START, NEW_CAMPAIGNS]) {
        assert!(overlay::text_width(note, 1) <= PANEL_W - 10, "{note}");
    }
    for value in [NOT_APPLYING.to_string(), running.value(Row::Autosave, &p).0] {
        assert!(350 + overlay::text_width(&value, SCALE) <= PANEL_W, "{value}");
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
