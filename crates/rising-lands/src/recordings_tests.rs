use super::*;
use rl_game::port::Mem;
use rl_hybrid::recording::file::list;
use rl_hybrid::testing::{Idle, com_core};
use std::path::PathBuf;

/// A machine without code in the main menu, whose folder has a small program for `RISING.EXE`.
fn machine(name: &str) -> (Idle, PathBuf) {
    let d = std::env::temp_dir().join(format!("rl-recordings-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let mut m = Idle::new(com_core());
    m.core.vfs.overlay = d.clone();
    m.core.exe = d.join("RISING.EXE");
    std::fs::write(&m.core.exe, rl_hybrid::pe::testing::exe(&[0xc3; 8], &["ExitProcess"])).unwrap();
    SCREEN_ID.set(&mut m.core, 2);
    (m, d)
}

fn keeper() -> Keeper {
    Keeper { limits: Limits { frames: 3, ..Limits::default() }, ..Keeper::new(Some(1)) }
}

fn frame(m: &mut Idle, k: &mut Keeper, screen: u8, began: Option<port::Began>) {
    SCREEN_ID.set(&mut m.core, screen);
    recording::end_frame(&mut m.core);
    k.frame(m, began);
}

#[test]
fn each_game_has_a_recording_from_its_first_frame_to_its_last() {
    let (mut m, d) = machine("games");
    let mut k = keeper();
    frame(&mut m, &mut k, 2, None);
    frame(&mut m, &mut k, GAME, None);
    assert!(!recording::recording(&m.core), "no game has begun");
    CAMPAIGN_MISSION.set(&mut m.core, 4);
    frame(&mut m, &mut k, 0x17, Some(port::Began::Mission));
    assert!(!recording::recording(&m.core), "the mission's text shows still");
    for screen in [GAME, GAME, 0x10, GAME, 0x13] {
        frame(&mut m, &mut k, screen, None);
        assert!(recording::recording(&m.core));
    }
    // Another one is loaded; the frame that did it is not the first one's.
    CAMPAIGN_MISSION.set(&mut m.core, 5);
    frame(&mut m, &mut k, GAME, Some(port::Began::Loaded));
    assert!(recording::recording(&m.core));
    (0..4).for_each(|_| frame(&mut m, &mut k, GAME, None));
    frame(&mut m, &mut k, 2, None);
    assert!(!recording::recording(&m.core));
    // One that the run's end cuts short.
    CAMPAIGN_MISSION.set(&mut m.core, 0x1b);
    frame(&mut m, &mut k, GAME, Some(port::Began::Skirmish));
    (0..6).for_each(|_| frame(&mut m, &mut k, GAME, None));
    k.finish(&mut m.core);
    let mut got: Vec<_> =
        list(&recording::folder(&d)).iter().map(|i| (i.head.mission, i.head.began, i.frames)).collect();
    got.sort_unstable_by_key(|g| g.0);
    assert_eq!(got, [(4, Began::Mission, 4), (5, Began::Loaded, 4), (0x1b, Began::Skirmish, 6)]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_recording_ends_with_the_rules_or_the_place_it_began_with() {
    let (mut m, d) = machine("ends");
    let mut k = keeper();
    let mut begin = |m: &mut Idle| {
        frame(m, &mut k, GAME, Some(port::Began::Mission));
        assert!(recording::recording(&m.core));
        m.cpu.regs.esp -= 0x20;
        frame(m, &mut k, GAME, None);
        assert!(!recording::recording(&m.core), "a movie waits somewhere else");
        frame(m, &mut k, GAME, Some(port::Began::Mission));
        m.core.set_rules(Rules::parse("fixed").unwrap()).unwrap();
        frame(m, &mut k, GAME, None);
        assert!(!recording::recording(&m.core));
    };
    begin(&mut m);
    k.finish(&mut m.core);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_playback_begins_where_the_game_waits_and_tells_its_end() {
    let (mut m, d) = machine("play");
    let mut k = keeper();
    CAMPAIGN_MISSION.set(&mut m.core, 4);
    frame(&mut m, &mut k, GAME, Some(port::Began::Mission));
    (0..5).for_each(|_| frame(&mut m, &mut k, GAME, None));
    k.finish(&mut m.core);
    let file = list(&recording::folder(&d)).remove(0).path;

    let run = |spoil: bool| {
        let (mut m, _) = (Idle::new(com_core()), ());
        m.core.exe = d.join("RISING.EXE");
        let mut p = Playback::open(&m.core, &file, None).unwrap();
        let esp = std::mem::replace(&mut m.cpu.regs.esp, 0x100);
        p.frame(&mut m);
        assert!(p.starting(), "it waits somewhere else");
        m.cpu.regs.esp = esp;
        p.frame(&mut m);
        assert!(!p.starting() && p.over.is_none());
        assert_eq!(SCREEN_ID.get(&m.core), GAME);
        assert_eq!(CAMPAIGN_MISSION.get(&m.core), 4);
        if spoil {
            let block = m.core.heap.alloc(16);
            m.core.wr_bytes(block, b"x");
        }
        for _ in 0..5 {
            recording::end_frame(&mut m.core);
            p.frame(&mut m);
        }
        (p.over.unwrap(), m.core.ui.toast.unwrap().0)
    };
    assert_eq!(run(false), (Ok(()), recording::OVER.into()));
    let (over, told) = run(true);
    assert_eq!(over, Err(told.clone()));
    assert!(told.starts_with("A reprodução parou aos 0min 00s"), "{told}");

    let open = |p: &Path| Playback::open(&m.core, p, None).err().unwrap().0;
    assert!(open(&d.join("none")).starts_with("Não foi possível abrir a gravação"));
    assert_eq!(open(&d.join("RISING.EXE")), "Este arquivo não é uma gravação que esta versão do jogo conhece");
    // One whose place the game never comes to.
    let mut p = Playback::open(&m.core, &file, None).unwrap();
    m.cpu.regs.esp = 0x100;
    (0..LONGEST_START + 1).for_each(|_| p.frame(&mut m));
    assert!(p.over.unwrap().unwrap_err().starts_with("O jogo não chegou"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn none_is_recorded_that_begins_with_the_switch_off() {
    let (mut m, d) = machine("off");
    let mut k = keeper();
    k.on = false;
    frame(&mut m, &mut k, GAME, Some(port::Began::Mission));
    k.on = true;
    frame(&mut m, &mut k, GAME, None);
    assert!(!recording::recording(&m.core), "it counts from the next one");
    frame(&mut m, &mut k, GAME, Some(port::Began::Loaded));
    k.on = false;
    frame(&mut m, &mut k, GAME, None);
    assert!(recording::recording(&m.core), "to its end");
    k.finish(&mut m.core);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_playback_goes_as_fast_as_it_is_told() {
    let mut p = Playback::default();
    let now = |p: &Playback| (p.frames_now(), p.hold());
    assert_eq!(now(&p), (1, Hold::None));
    p.control(Control::Slower);
    let mut speeds = Vec::new();
    for _ in 0..4 {
        p.control(Control::Faster);
        speeds.push(now(&p));
    }
    assert_eq!(speeds, [(2, Hold::None), (4, Hold::Silent), (8, Hold::Silent), (8, Hold::Silent)]);
    p.control(Control::Pause);
    assert_eq!(now(&p), (0, Hold::Still));
    p.control(Control::Slower);
    p.control(Control::Pause);
    assert_eq!(now(&p), (4, Hold::Silent));
    assert_eq!((0..LAST_PICTURE).filter(|_| p.last_picture()).count(), 1);
}

#[test]
fn for_the_machine_in_the_menu_no_time_goes_by() {
    let mut c = com_core();
    let now = c.start.elapsed();
    c.mixer.lock().unwrap().voices.insert(3, rl_hybrid::audio::Voice::new(8));
    let away = Away::new(&c, [false; 256], [false; 3]);
    c.mixer.lock().unwrap().hold = Hold::Still;
    std::thread::sleep(std::time::Duration::from_millis(300));
    away.back(&mut c);
    assert!(c.start.elapsed() - now < std::time::Duration::from_millis(200));
    let mixer = c.mixer.lock().unwrap();
    assert!(mixer.voices.contains_key(&3) && mixer.hold == Hold::None);
}

#[test]
fn after_a_playback_a_window_keeps_the_last_picture_and_a_headless_run_ends() {
    let run = |windowed: bool, over: Result<(), String>| {
        let (m, d) = machine(if windowed { "window" } else { "headless" });
        std::fs::remove_dir_all(&d).unwrap();
        let mut app = crate::HybridApp::new(Box::new(m), Default::default());
        app.windowed = windowed;
        app.playback = Some(Playback { over: Some(over), ..Playback::default() });
        let script = rl_platform::parse_script("0t:key:65;0t:move:12,34", 30.0);
        let cfg = rl_platform::HeadlessConfig { max_ticks: Some(4), script, ..Default::default() };
        let res = rl_platform::run_headless(&mut app, cfg, None);
        assert!(app.m.core().msgs.is_empty(), "no input of the player's reaches it");
        (res.ticks, format!("{:?}", app.exit_code))
    };
    let code = |c: std::process::ExitCode| format!("{c:?}");
    assert_eq!(run(true, Ok(())), (4, code(std::process::ExitCode::SUCCESS)));
    let (ticks, end) = run(false, Err("x".into()));
    assert!(ticks <= 1);
    assert_eq!(end, code(std::process::ExitCode::FAILURE));
}
