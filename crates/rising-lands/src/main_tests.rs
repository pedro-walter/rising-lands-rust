//! The launcher: command line, folders, the headless and windowed runs and the tick.

use super::*;
use rl_game::campaign_menu;
use rl_game::rules::Profile;
use rl_hybrid::recording::state::Cpu;
use rl_hybrid::{
    core::{AsCore, Backend, Console, Window as GuestWindow, rd_bytes, wr_bytes, wr32},
    testing::{Idle, core_with_units},
};
use rl_platform::{HeadlessConfig, HeadlessResult, KeyEvent, MouseEvent, RunConfig, WindowConfig, WindowGeometry};
use std::{cell::RefCell, rc::Rc};

/// What the machine held at its latest step.
#[derive(Default)]
struct Seen {
    steps: u32,
    last_host: String,
    skip_movies: bool,
    frame_interval: Option<std::time::Duration>,
    messages: Vec<u32>,
}

/// A machine whose steps answer what the test queued, then idle polls.
struct Scripted {
    idle: Idle,
    answers: VecDeque<Result<Option<u32>, String>>,
    /// Frames presented from the first step on.
    presents: u64,
    seen: Rc<RefCell<Seen>>,
}

impl Scripted {
    fn new() -> Scripted {
        Scripted { idle: Idle::new(core_with_units()), answers: VecDeque::new(), presents: 0, seen: Rc::default() }
    }
}

impl AsCore for Scripted {
    fn core(&self) -> &Core {
        &self.idle.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.idle.core
    }
}

impl Console for Scripted {
    fn console_call(
        &mut self,
        target: u32,
        regs: [u32; 4],
        esi: Option<u32>,
        edi: Option<u32>,
        stack: &[u32],
    ) -> Result<u32, String> {
        self.idle.console_call(target, regs, esi, edi, stack)
    }
}

impl Backend for Scripted {
    fn console(&mut self, line: &str) -> String {
        self.idle.console(line)
    }
}

impl Driver for Scripted {
    fn step(&mut self) -> Result<Option<u32>, Box<dyn std::error::Error>> {
        let c = &mut self.idle.core;
        c.yielded_idle = true;
        rl_hybrid::recording::end_frame(c);
        c.com.ddraw.frames_presented += self.presents;
        let mut seen = self.seen.borrow_mut();
        seen.steps += 1;
        seen.last_host.clone_from(&c.ui.last_host);
        seen.skip_movies = c.objects.movies.skip;
        seen.frame_interval = Some(c.frame_interval);
        seen.messages = c.msgs.iter().map(|m| m.message).collect();
        match self.answers.pop_front() {
            Some(a) => a.map_err(Into::into),
            None => Ok(None),
        }
    }

    fn cpu(&self) -> Cpu {
        self.idle.cpu()
    }

    fn set_cpu(&mut self, cpu: Cpu) {
        self.idle.set_cpu(cpu);
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rising-lands-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

fn vars<'a>(v: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    move |k| v.iter().find(|(n, _)| *n == k).map(|(_, x)| x.into())
}

fn launch(skip_intro: bool, mission: Option<u32>, new_game: bool, rest: &[&str]) -> Launch {
    Launch { skip_intro, mission, new_game, skirmish: None, record: false, play: None, args: args(rest) }
}

#[test]
fn flags_are_read_and_the_folders_left() {
    assert_eq!(parse_args(args(&["in", "disc"])), launch(false, None, false, &["in", "disc"]));
    assert_eq!(parse_args(args(&["--skip-intro", "in"])), launch(true, None, false, &["in"]));
    assert_eq!(parse_args(args(&["--new-game", "--wat"])), launch(true, None, true, &[]));
    assert_eq!(parse_args(args(&["--mission", "7", "in"])), launch(true, Some(7), true, &["in"]));
    assert_eq!(parse_args(args(&["--map", "WORLD/MONDE05.ETA"])), launch(true, Some(5), true, &[]));
    assert_eq!(parse_args(args(&["--map", r"WORLD\monde25.eta"])), launch(true, Some(25), true, &[]));
    // Out of range, unreadable or missing: the flag and its value go, nothing else happens.
    for bad in ["26", "0", "abc"] {
        assert_eq!(parse_args(args(&["--mission", bad, "in"])), launch(false, None, false, &["in"]), "{bad}");
    }
    assert_eq!(parse_args(args(&["in", "--mission"])), launch(false, None, false, &["in"]));
    assert_eq!(parse_args(args(&["--avi", "a"])), launch(false, None, false, &["--avi", "a"]));
    // Recordings of the player's games.
    let recorded = Launch { record: true, ..launch(false, None, false, &["in"]) };
    assert_eq!(parse_args(args(&["--record", "in"])), recorded);
    let played = |f: &str, rest: &[&str]| Launch { play: Some(f.into()), ..launch(false, None, false, rest) };
    assert_eq!(parse_args(args(&["--play", "a.rlgame", "in"])), played("a.rlgame", &["in"]));
    assert_eq!(parse_args(args(&["in", "--play"])), played("", &["in"]));
}

/// In a window the options say it (`Keeper::on`), headless nobody but the flags does.
#[test]
fn only_a_players_run_records_its_games_and_a_headless_one_only_if_asked() {
    let mut m = Scripted::new();
    m.core_mut().player_features = true;
    let plain = || launch(false, None, false, &[]);
    let wanted = |c: &Core, l: &Launch, v: &[(&str, &str)]| {
        [true, false].map(|headless| recorder(c, l, &vars(v), headless).is_some())
    };
    let (on, off) = ([("RL_RECORD_GAMES", "1")], [("RL_RECORD_GAMES", "0")]);
    assert_eq!(wanted(m.core(), &plain(), &[]), [false, true]);
    assert_eq!(wanted(m.core(), &plain(), &off), [false; 2]);
    assert_eq!(wanted(m.core(), &plain(), &on), [true; 2]);
    assert_eq!(wanted(m.core(), &Launch { record: true, ..plain() }, &off), [true; 2]);
    assert_eq!(wanted(m.core(), &Launch { play: Some("a".into()), ..plain() }, &on), [false; 2]);
    // The tests' recordings and replays never do.
    m.core_mut().lockstep = Some(replay(false));
    assert_eq!(wanted(m.core(), &plain(), &on), [false; 2]);
    m.core_mut().lockstep = None;
    m.core_mut().player_features = false;
    assert_eq!(wanted(m.core(), &plain(), &on), [false; 2]);
    let none = open_playback(&mut m, Path::new("/nowhere/a.rlgame"), &vars(&[]));
    assert!(none.err().unwrap().starts_with("Não foi possível abrir a gravação"));
}

#[test]
fn a_skirmish_is_read_from_its_flags_and_started_by_the_console() {
    let read = |a: &[&str]| {
        let l = parse_args(args(a));
        let step = launch_script(&l, 10.0).pop_front().map(|s| s.action);
        (l.skirmish, l.args, step)
    };
    let dbg = |arg: &str| Some(ScriptAction::Custom { cmd: "dbg".into(), arg: arg.into() });
    let all = ["--monsters", "in", "--level", "hard", "--skirmish", "CRANE", "--all-tech", "--rivals", "2", "disc"];
    let words = "CRANE 2 hard tech monsters";
    assert_eq!(read(&all), (Some(words.into()), args(&["in", "disc"]), dbg("skirmish CRANE 2 hard tech monsters")));
    assert!(rl_game::skirmish::Setup::parse(words).is_some());
    assert_eq!(read(&["in", "--skirmish", "crane"]), (Some("crane".into()), args(&["in"]), dbg("skirmish crane")));
    assert_eq!(read(&["in", "disc"]), (None, args(&["in", "disc"]), None));
    let l = parse_args(args(&["--skirmish", "CRANE"]));
    assert!(l.skip_intro && l.new_game && l.mission.is_none(), "as the other launch flags: {l:?}");
}

#[test]
fn folders_come_from_the_command_line_then_the_environment() {
    let pair = |a: &str, b: &str| (PathBuf::from(a), PathBuf::from(b));
    let env = [("RL_INSTALL", "ei"), ("RL_GAME", "eg"), ("RL_DISC", "ed")];
    assert_eq!(folders(&args(&["i", "d"]), &vars(&env)), pair("i", "d"));
    assert_eq!(folders(&[], &vars(&env)), pair("ei", "ed"));
    assert_eq!(folders(&[], &vars(&env[1..])), pair("eg", "ed"));
    assert_eq!(folders(&[], &vars(&env[2..])), pair("ed/INSTALHD", "ed"));
    assert_eq!(folders(&[], &vars(&[])), pair("original/INSTALHD", "original"));
}

#[cfg(target_os = "linux")]
#[test]
fn the_user_directory_follows_xdg() {
    let env = [("RL_USERDIR", "/u"), ("XDG_DATA_HOME", "/x"), ("HOME", "/h")];
    assert_eq!(userdir_from(&vars(&env)), PathBuf::from("/u"));
    assert_eq!(userdir_from(&vars(&env[1..])), PathBuf::from("/x/rising-lands"));
    assert_eq!(userdir_from(&vars(&env[2..])), PathBuf::from("/h/.local/share/rising-lands"));
    assert_eq!(userdir_from(&vars(&[])), PathBuf::from("./rising-lands"));
}

#[test]
fn the_new_game_script_clicks_through_the_menus() {
    let steps = |m| new_game_script(m, 10.0).into_iter().map(|s| (s.tick, s.action)).collect::<Vec<_>>();
    let plain = steps(None);
    assert_eq!(steps(Some(1)), plain, "mission 1 needs no poke");
    let click = |x, y| ScriptAction::Click(x, y);
    let presses: Vec<_> = plain.iter().filter(|(_, a)| matches!(a, ScriptAction::Click(..))).cloned().collect();
    assert_eq!(presses, [(40, click(400, 296)), (60, click(400, 296)), (95, click(318, 528))]);
    assert_eq!(plain[0], (35, ScriptAction::Move(400, 296)));
    let fifth = steps(Some(5));
    assert_eq!(fifth.len(), plain.len() + 1);
    let poke = (75, ScriptAction::Custom { cmd: "dbg".into(), arg: "poke 496fe4 5 1".into() });
    assert!(fifth.contains(&poke), "{fifth:?}");
}

/// A windowed run that must not happen.
fn no_window(
    _: &mut HybridApp,
    _: WindowConfig,
    _: f64,
    _: Option<Box<dyn AudioSource>>,
) -> Result<HeadlessResult, String> {
    panic!("no window in this run")
}

fn config(headless: bool, max_ticks: Option<u64>) -> RunConfig {
    RunConfig {
        headless,
        headless_config: HeadlessConfig { max_ticks, ..Default::default() },
        window: WindowConfig::default(),
    }
}

#[test]
fn start_reports_what_is_missing() {
    let d = tmp("start");
    let dir = d.to_str().unwrap();
    let go = |a: &[&str]| start(args(a), &vars(&[]), config(true, Some(1)), no_window);
    assert_eq!(go(&[dir, dir]), ExitCode::from(2), "no RISING.EXE");
    std::fs::write(d.join("RISING.EXE"), b"not an executable").unwrap();
    assert_eq!(go(&[dir, dir]), ExitCode::FAILURE);
    let avi = d.join("m.avi");
    std::fs::write(&avi, b"RIFF\0\0\0\0AVI ").unwrap();
    let a = ["--avi", avi.to_str().unwrap(), d.join("f").to_str().unwrap(), "0", "1"].map(String::from);
    assert_eq!(start(a.to_vec(), &vars(&[]), config(true, None), no_window), ExitCode::SUCCESS);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_headless_run_takes_the_user_settings_and_ends_at_the_tick_limit() {
    let d = tmp("headless");
    std::fs::write(d.join("lasthost.txt"), " 10.0.0.9 \n").unwrap();
    std::fs::write(d.join(options::FILE), "music=30\n").unwrap();
    let mut m = Scripted::new();
    m.presents = 100;
    let seen = m.seen.clone();
    let mixer = m.core().mixer.clone();
    let before = format!("{:?}", mixer.lock().unwrap().volumes);
    let code =
        run(Box::new(m), &launch(true, None, true, &[]), &vars(&[]), config(true, Some(200)), d.clone(), no_window);
    assert_eq!(code, ExitCode::SUCCESS);
    let want = audio::Volumes::parse("music=30\n");
    assert_eq!(format!("{:?}", mixer.lock().unwrap().volumes), format!("{want:?}"));
    assert_ne!(before, format!("{want:?}"), "the file must say something the defaults do not");
    let s = seen.borrow();
    assert_eq!(s.steps, 200, "one idle poll a tick");
    assert_eq!(s.last_host, "10.0.0.9");
    assert!(s.skip_movies);
    assert_eq!(s.frame_interval, Some(std::time::Duration::ZERO));
    // `--new-game`: the menu clicks start once 60 frames were shown.
    assert!(s.messages.contains(&0x201), "{:x?}", s.messages);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn rl_ticks_runs_headless_and_no_new_game_clicks_nothing() {
    let d = tmp("ticks");
    let mut m = Scripted::new();
    m.presents = 100;
    let seen = m.seen.clone();
    let env = [("RL_TICKS", "3")];
    let code =
        run(Box::new(m), &launch(false, None, false, &[]), &vars(&env), config(false, Some(150)), d.clone(), no_window);
    assert_eq!(code, ExitCode::SUCCESS);
    let s = seen.borrow();
    assert_eq!((s.steps, s.skip_movies, s.messages.len()), (150, false, 0));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_windowed_run_restores_and_saves_the_window() {
    let d = tmp("window");
    let old = WindowGeometry { size: Some((640, 480)), pos: Some((3, 4)), maximized: false };
    std::fs::write(d.join(WINDOW_FILE), old.to_text()).unwrap();
    std::fs::write(d.join(options::FILE), "fullscreen=1\n").unwrap();
    let new = WindowGeometry { size: Some((1024, 768)), pos: Some((1, 2)), maximized: true };
    let (got, saved) = (old, new);
    let env = [("RL_SECS", "1000")];
    let dir = d.clone();
    let code = run(
        Box::new(Scripted::new()),
        &launch(true, Some(3), true, &[]),
        &vars(&env),
        config(false, None),
        d.clone(),
        move |app: &mut HybridApp, cfg: WindowConfig, fps, audio: Option<Box<dyn AudioSource>>| {
            assert_eq!(cfg.geometry, Some(got));
            assert_eq!(fps, rl_platform::HeadlessConfig::default().fps);
            assert!(app.fe.is_some());
            assert_eq!(app.userdir, dir);
            assert_eq!(app.auto, new_game_script(Some(3), fps), "the mission 3 script");
            let left = app.deadline.unwrap() - std::time::Instant::now();
            assert!(left.as_secs() > 900 && left.as_secs() <= 1000);
            let mut audio = audio.unwrap();
            assert_eq!(audio.sample_rate(), audio::OUT_RATE);
            let mut out = [5i16; 8];
            audio.mix_i16(&mut out);
            assert_eq!(out, [0; 8], "nothing is playing");
            Ok(HeadlessResult { geometry: Some(saved), ..Default::default() })
        },
    );
    assert_eq!(code, ExitCode::SUCCESS);
    let text = std::fs::read_to_string(d.join(WINDOW_FILE)).unwrap();
    assert_eq!(WindowGeometry::parse(&text), new);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn no_display_is_a_failure_and_bad_rl_secs_no_deadline() {
    let d = tmp("nowindow");
    for secs in ["-1", "inf", "soon"] {
        let env = [("RL_SECS", secs)];
        let code = run(
            Box::new(Scripted::new()),
            &launch(false, None, false, &[]),
            &vars(&env),
            config(false, None),
            d.clone(),
            |app: &mut HybridApp, cfg: WindowConfig, _, _| {
                assert!(app.deadline.is_none() && app.auto.is_empty() && cfg.geometry.is_none());
                Err("no display".into())
            },
        );
        assert_eq!(code, ExitCode::FAILURE);
    }
    assert!(!d.join(WINDOW_FILE).exists());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_poisoned_mixer_plays_silence() {
    let mixer = Scripted::new().core().mixer.clone();
    let m2 = mixer.clone();
    let _ = std::thread::spawn(move || {
        let _held = m2.lock().unwrap();
        panic!("poison");
    })
    .join();
    let mut a = MixerAudio { mixer, hash: None };
    let mut out = [7i16; 4];
    a.mix_i16(&mut out);
    assert_eq!(out, [0; 4]);
}

fn app() -> HybridApp {
    HybridApp::new(Box::new(Scripted::new()), VecDeque::new())
}

fn app_with(m: Scripted) -> (HybridApp, Rc<RefCell<Seen>>) {
    let seen = m.seen.clone();
    (HybridApp::new(Box::new(m), VecDeque::new()), seen)
}

fn messages(a: &HybridApp) -> Vec<(u32, u32, u32)> {
    a.m.core().msgs.iter().map(|m| (m.message, m.wparam, m.lparam)).collect()
}

fn window() -> Window {
    Window::new("test", 30.0)
}

#[test]
fn the_first_window_is_activated_once() {
    let mut a = app();
    a.feed_input(&Input::default());
    assert!(messages(&a).is_empty(), "no window yet");
    a.m.core_mut().win.windows.push(GuestWindow { proc_: 0 });
    a.feed_input(&Input::default());
    let ids: Vec<u32> = messages(&a).iter().map(|m| m.0).collect();
    assert_eq!(ids, [0x1c, 6, 7]);
    a.feed_input(&Input::default());
    assert_eq!(messages(&a).len(), 3);
    a.feed_input(&Input { focus_gained: true, ..Default::default() });
    assert_eq!(messages(&a)[3], (7, 0, 0));
}

#[test]
fn mouse_input_becomes_messages_and_button_keys() {
    let mut a = app();
    a.feed_input(&Input { mouse: (5, 6), mouse_moved: true, ..Default::default() });
    assert_eq!((a.m.core().cursor, messages(&a)), ((5, 6), vec![(0x200, 0, 0x0006_0005)]));
    a.m.core_mut().msgs.clear();
    let ev = |button, down, double_click| MouseEvent { button, down, double_click, x: 9, y: 2 };
    use MouseButton::{Left, Middle, Right};
    let events = vec![
        ev(Left, true, false),
        ev(Left, true, true),
        ev(Left, false, false),
        ev(Right, true, false),
        ev(Right, false, false),
        ev(Middle, true, false),
        ev(Middle, false, false),
    ];
    // Events carry the position, so the motion flag adds no WM_MOUSEMOVE.
    a.feed_input(&Input {
        mouse_moved: true,
        mouse_events: events,
        mouse_buttons: [false, true, false],
        ..Default::default()
    });
    let ids: Vec<u32> = messages(&a).iter().map(|m| m.0).collect();
    assert_eq!(ids, [0x201, 0x203, 0x202, 0x204, 0x205, 0x207, 0x208]);
    assert!(messages(&a).iter().all(|m| m.2 == 0x0002_0009));
    assert_eq!(a.m.core().cursor, (9, 2));
    assert_eq!(a.m.core().keys[1..5], [false, true, false, false], "VK_RBUTTON held");
    a.feed_input(&Input::default());
    assert!(!a.m.core().keys[2]);
}

#[test]
fn key_input_becomes_messages_and_key_state() {
    let mut a = app();
    let ev = |vk, down, repeat| KeyEvent { key: None, vk, down, repeat };
    let events = vec![
        ev(Some(0x41), true, false),
        ev(Some(0x43), true, true),
        ev(Some(0x0d), true, false),
        ev(Some(0x0d), false, false),
        ev(Some(0x42), false, true),
        ev(None, true, false),
    ];
    let mut keys = [false; 256];
    keys[0x41] = true;
    a.feed_input(&Input { key_events: events, keys, ..Default::default() });
    assert_eq!(
        messages(&a),
        [(0x100, 0x41, 1), (0x100, 0x43, 1), (0x100, 0x0d, 1), (0x102, 0x0d, 1), (0x101, 0x0d, 0xc000_0001)],
        "a repeated press is posted, a repeated release is not; Enter also types a character"
    );
    assert!(a.m.core().keys[0x41]);
    a.feed_input(&Input::default());
    assert!(!a.m.core().keys[0x41]);
}

#[test]
fn a_tick_ends_on_a_quit_request_or_the_deadline() {
    let (mut a, seen) = app_with(Scripted::new());
    let mut w = window();
    assert!(!a.tick(&Input { quit_requested: true, ..Default::default() }, &mut w));
    assert!(w.quit_requested());
    a.deadline = Some(std::time::Instant::now());
    let mut w = window();
    assert!(!a.tick(&Input::default(), &mut w));
    assert_eq!(seen.borrow().steps, 0);
    a.deadline = Some(std::time::Instant::now() + std::time::Duration::from_secs(600));
    assert!(a.tick(&Input::default(), &mut w));
    assert_eq!((seen.borrow().steps, a.tick_count), (1, 1));
}

#[test]
fn a_tick_runs_the_guest_until_it_is_idle_exits_or_fails() {
    let mut w = window();
    let mut m = Scripted::new();
    m.answers.push_back(Ok(Some(3)));
    let (mut a, _) = app_with(m);
    assert!(!a.tick(&Input::default(), &mut w));
    assert!(a.guest_exited && !a.failed && a.exit_code == ExitCode::SUCCESS);

    let mut m = Scripted::new();
    m.answers.push_back(Err("boom".into()));
    let (mut a, _) = app_with(m);
    assert!(!a.tick(&Input::default(), &mut w));
    assert!(a.failed && !a.guest_exited && a.exit_code == ExitCode::FAILURE);
    assert_eq!(a.tick_count, 0);
}

fn replay(finished: bool) -> Box<lockstep::Lockstep> {
    let cfg = lockstep::Config { fps: 30.0, ..Default::default() };
    let mut l = lockstep::Lockstep::new(&cfg, Vec::new()).unwrap();
    l.replay_skip_movies = Some(true);
    l.finished = finished;
    Box::new(l)
}

#[test]
fn a_replay_takes_no_host_input_and_ends_the_run() {
    let typed = Input { text: "a".into(), ..Default::default() };
    for frontend in [false, true] {
        let (mut a, seen) = app_with(Scripted::new());
        if frontend {
            a.fe = Some(frontend::Frontend::new(a.m.core().mixer.clone(), Default::default()));
        }
        a.m.core_mut().lockstep = Some(replay(false));
        assert!(a.tick(&typed, &mut window()));
        assert_eq!(seen.borrow().messages, Vec::<u32>::new(), "frontend {frontend}");
        a.m.core_mut().lockstep = None;
        assert!(a.tick(&typed, &mut window()));
        assert_eq!(seen.borrow().messages, [0x102], "frontend {frontend}");
        a.m.core_mut().lockstep = Some(replay(true));
        assert!(!a.tick(&typed, &mut window()));
        assert!(!a.guest_exited && a.exit_code == ExitCode::SUCCESS);
    }
}

#[test]
fn the_window_follows_the_game_speed() {
    let mut a = app();
    a.fe = Some(frontend::Frontend::new(a.m.core().mixer.clone(), Default::default()));
    a.m.core_mut().speed = 2.0;
    let mut w = window();
    assert!(a.tick(&Input::default(), &mut w));
    assert_eq!(w.speed(), 2.0);
}

#[test]
fn a_submitted_host_address_is_remembered() {
    let d = tmp("lasthost");
    let mut a = app();
    a.userdir = d.join("user");
    a.m.core_mut().ui.submitted_host = Some("192.168.1.7".into());
    assert!(a.tick(&Input::default(), &mut window()));
    assert_eq!(std::fs::read_to_string(d.join("user/lasthost.txt")).unwrap(), "192.168.1.7");
    assert!(a.m.core().ui.submitted_host.is_none());
    std::fs::remove_dir_all(d).unwrap();
}

/// P6-50: with a relay in the options a code is not remembered as the host's address, and it shows in the
/// lobby of the player who hosts, there only.
#[test]
fn a_relay_in_the_options_makes_codes_of_what_looks_like_one() {
    use rl_hybrid::{dplay::Network, net};
    struct Hosting;
    impl Network for Hosting {
        fn sessions(&self) -> Vec<net::SessionInfo> {
            vec![]
        }
        fn players(&self) -> Vec<(u32, String, bool)> {
            vec![]
        }
        fn relay_code(&self) -> Option<String> {
            Some("K7QF-2MXR".into())
        }
    }
    let d = tmp("relay");
    let mut a = app();
    a.userdir = d.join("user");
    a.m.core_mut().com.dplay = rl_hybrid::dplay::Objects::new(net::Net::loopback_on(1));
    let mut submit = |relay: Option<&str>, text: &str| {
        a.m.core().com.dplay.net.set_relay(relay.map(String::from));
        a.m.core_mut().ui.submitted_host = Some(text.into());
        assert!(a.tick(&Input::default(), &mut window()));
        std::fs::read_to_string(d.join("user/lasthost.txt")).ok()
    };
    // Nobody answers at port 1 of this machine.
    assert_eq!(submit(Some("127.0.0.1:1"), "K7QF-2MXR"), None);
    assert_eq!(submit(Some("127.0.0.1:1"), "10.0.0.7").as_deref(), Some("10.0.0.7"));
    assert_eq!(submit(None, "K7QF-2MXR").as_deref(), Some("K7QF-2MXR"), "without a relay it is a name");

    let core = a.m.core_mut();
    assert_eq!(campaign::room_code(core), None);
    core.com.dplay = rl_hybrid::dplay::Objects::new(Hosting);
    core.with_memory(|c| rl_game::layout::SCREEN_ID.set(c, 6));
    assert_eq!(campaign::room_code(core).as_deref(), Some("K7QF-2MXR"));
    core.with_memory(|c| rl_game::layout::SCREEN_ID.set(c, 0));
    assert_eq!(campaign::room_code(core), None);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_scripted_quit_ends_the_tick_at_its_time() {
    let mut m = Scripted::new();
    m.idle.core.com.ddraw.frames_presented = 61;
    let (mut a, seen) = app_with(m);
    a.auto =
        [ScriptStep { tick: 0, action: ScriptAction::Key(65) }, ScriptStep { tick: 2, action: ScriptAction::Quit }]
            .into();
    let mut w = window();
    assert!(a.tick(&Input::default(), &mut w));
    assert_eq!(seen.borrow().messages, [0x100]);
    assert!(a.tick(&Input::default(), &mut w));
    assert!(!w.quit_requested());
    assert!(!a.tick(&Input::default(), &mut w));
    assert!(w.quit_requested());
    assert_eq!(seen.borrow().steps, 2);
}

#[test]
fn the_script_waits_for_sixty_frames() {
    let mut m = Scripted::new();
    m.idle.core.com.ddraw.frames_presented = 60;
    let (mut a, seen) = app_with(m);
    a.auto = [ScriptStep { tick: 0, action: ScriptAction::Key(65) }].into();
    assert!(a.tick(&Input::default(), &mut window()));
    assert!(seen.borrow().messages.is_empty() && a.auto_t0_tick.is_none());
}

/// Gives the machine a 2x1 primary surface.
fn surface(c: &mut Core) {
    let mem = c.alloc(2);
    wr_bytes(c, mem, &[1, 2]);
    c.com.ddraw.objs.insert(
        0x100,
        com::ddraw::Obj::Surface(com::ddraw::Surface { w: 2, h: 1, mem, palette: None, back: None, key: None }),
    );
    c.com.ddraw.primary = Some(0x100);
}

#[test]
fn a_frame_is_snapshotted_when_the_guest_presents_one() {
    let mut a = app();
    assert!(a.frame().is_none(), "no surface yet");
    surface(a.m.core_mut());
    let f = a.frame().unwrap();
    assert_eq!((f.w, f.h, f.pixels, f.cursor.is_none()), (2, 1, &[1u8, 2][..], true));
    // The pixels change, but without a new frame the old snapshot stays.
    let mem = match a.m.core().com.ddraw.objs.get(&0x100) {
        Some(com::ddraw::Obj::Surface(s)) => s.mem,
        _ => unreachable!(),
    };
    wr_bytes(a.m.core_mut(), mem, &[8, 9]);
    assert_eq!(a.frame().unwrap().pixels, [1, 2]);
    a.m.core_mut().com.ddraw.frames_presented += 1;
    assert_eq!(a.frame().unwrap().pixels, [8, 9]);
    // With the frontend, its pointer comes with the frame, or the whole layer for a toast.
    a.fe = Some(frontend::Frontend::new(a.m.core().mixer.clone(), Default::default()));
    let pointer = a.frame().unwrap().cursor.unwrap();
    assert_eq!(pointer.w, pointer.h);
    // The overlay needs a screen of the game's size.
    let c = a.m.core_mut();
    let mem = c.alloc(640 * 480);
    if let Some(com::ddraw::Obj::Surface(s)) = c.com.ddraw.objs.get_mut(&0x100) {
        (s.w, s.h, s.mem) = (640, 480, mem);
    }
    c.com.ddraw.frames_presented += 1;
    c.ui.toast = Some(("saved".into(), std::time::Instant::now()));
    let layer = a.frame().unwrap().cursor.unwrap();
    assert_eq!((layer.w, layer.h, layer.x, layer.y), (640, 480, 0, 0));
}

/// P6-67: our lines are in the frame of a player's run while screen 0xa shows, and the game's picture has none of them.
#[test]
fn our_lines_come_with_the_credits_of_a_players_run() {
    use rl_game::layout::SCREEN_ID;
    let mut a = app();
    let c = a.m.core_mut();
    surface(c);
    let mem = c.alloc(800 * 600);
    if let Some(com::ddraw::Obj::Surface(s)) = c.com.ddraw.objs.get_mut(&0x100) {
        (s.w, s.h, s.mem) = (800, 600, mem);
    }
    a.fe = Some(frontend::Frontend::new(a.m.core().mixer.clone(), Default::default()));
    let mut shown = |own: bool, screen: u8| {
        let c = a.m.core_mut();
        c.vfs.own_texts = own;
        SCREEN_ID.set(c, screen);
        let f = a.frame().unwrap();
        assert!(f.pixels.iter().all(|&p| p == 0));
        f.cursor.unwrap().w == 800
    };
    assert!(shown(true, 0xa));
    assert!(!shown(false, 0xa), "a recording, or no player features");
    assert!(!shown(true, 2) && !shown(true, 0x12));
}

/// An AVI of `frames` 8x4 Cinepak frames with no strips.
fn avi(frames: usize) -> Vec<u8> {
    fn chunk(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut c = id.to_vec();
        c.extend_from_slice(&(body.len() as u32).to_le_bytes());
        c.extend_from_slice(body);
        c
    }
    let mut avih = vec![0u8; 56];
    avih[32..36].copy_from_slice(&8u32.to_le_bytes());
    avih[36..40].copy_from_slice(&4u32.to_le_bytes());
    let mut strh = vec![0u8; 56];
    strh[..4].copy_from_slice(b"vids");
    let mut movi = b"movi".to_vec();
    for _ in 0..frames {
        movi.extend(chunk(b"00dc", &[0; 10]));
    }
    let mut body = b"AVI ".to_vec();
    body.extend(chunk(b"avih", &avih));
    body.extend(chunk(b"strh", &strh));
    body.extend(chunk(b"LIST", &movi));
    chunk(b"RIFF", &body)
}

#[test]
fn a_playing_movie_is_shown_and_dumped() {
    let d = tmp("movie");
    let mut a = app();
    assert!(a.movie_frame().is_none());
    a.m.core_mut().objects.movies.playing = Some(video::Player::new(video::Avi::parse(&avi(1)).unwrap()));
    video_tick(a.m.core_mut());
    let f = a.movie_frame().unwrap();
    assert_eq!((f.w, f.h, f.rgb.len()), (8, 4, 96));
    // A screenshot takes the movie rather than the surface.
    surface(a.m.core_mut());
    let p = d.join("shot.png");
    assert!(a.script_input(&ScriptAction::Shot(p.clone())));
    let r = png::Decoder::new(std::fs::File::open(&p).unwrap()).read_info().unwrap();
    assert_eq!((r.info().width, r.info().height), (8, 4));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn the_avi_dump_writes_the_frames_asked_for() {
    let d = tmp("avidump");
    std::fs::write(d.join("m.avi"), avi(4)).unwrap();
    let a = ["--avi", d.join("m.avi").to_str().unwrap(), d.join("f").to_str().unwrap(), "1", "2"].map(String::from);
    assert_eq!(dump_avi(&a), ExitCode::SUCCESS);
    let mut names: Vec<String> =
        std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["f0001.png", "f0002.png", "m.avi"]);
    let r = png::Decoder::new(std::fs::File::open(d.join("f0001.png")).unwrap()).read_info().unwrap();
    assert_eq!((r.info().width, r.info().height, r.info().color_type), (8, 4, png::ColorType::Rgb));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_step_wait_holds_the_script_until_the_game_reaches_it() {
    const STEP_COUNTER: u32 = rl_hybrid::mp::STEP_COUNTER;
    let mut a = app();
    assert!(!a.script_hold(), "nothing to wait for");
    assert!(!a.custom_command("wait", "nonsense"), "a bad wait stops the script");
    assert!(a.custom_command("wait", "steps 3"));
    assert!(a.script_hold());
    wr32(a.m.core_mut(), STEP_COUNTER, 3);
    assert!(a.script_hold(), "asked again in the same tick: the same answer");
    a.tick_count += 1;
    assert!(!a.script_hold());
    assert!(!a.script_hold(), "and it stays so for the tick, without moving the clock");
    a.tick_count += 1;
    assert!(a.script_hold(), "the clock is at step 4 now");
}

#[test]
fn a_met_wait_is_over() {
    let mut a = app();
    assert!(a.custom_command("wait", "players 1"));
    assert!(a.script_hold());
    assert!(a.wait.is_some());
    assert!(a.custom_command("wait", "players 0"));
    assert!(!a.script_hold());
    assert!(a.wait.is_none());
}

#[test]
fn other_custom_commands_reach_the_debug_commands() {
    let mut a = app();
    assert!(a.custom_command("dbg", "poke 403000 5 1"));
    assert_eq!(rd_bytes(a.m.core(), 0x40_3000, 1), [5]);
    assert!(a.custom_command("mem", "no-colon"));
    assert!(a.custom_command("find", "7,9"));
    // A building at index 0 also dumps its record.
    wr32(a.m.core_mut(), 0x4e19a0, rl_hybrid::core::HEAP_BASE);
    wr_bytes(a.m.core_mut(), rl_hybrid::core::HEAP_BASE + 2, &[1]);
    assert!(a.custom_command("bld", ""));
}

#[test]
fn a_players_features_are_on_in_a_window_only() {
    for (env, headless, lockstep, on) in [
        (None, false, false, true),
        (None, true, false, false),
        (None, false, true, false),
        (Some("1"), true, true, true),
        (Some("0"), false, false, false),
        (Some(""), true, false, false),
    ] {
        assert_eq!(player_features(env, headless, lockstep), on, "{env:?} {headless} {lockstep}");
    }
}

/// Runs `app` in a window for `ticks` ticks, pressing `keys` before the second.
fn ticks_with(app: &mut HybridApp, ticks: u32, keys: &[rl_platform::Key]) {
    let mut win = window();
    let mut tracker = rl_platform::InputTracker::default();
    for n in 0..ticks {
        if n == 1 {
            for &k in keys {
                tracker.push_key(k, true, false);
                tracker.push_key(k, false, false);
            }
        }
        assert!(app.tick(&tracker.finish_tick(), &mut win));
        assert!(app.frame().is_some() || !app.asking(), "the question is shown over a blank frame");
    }
}

/// P6-40: the rules are asked before the game takes its first step, and only of a player.
#[test]
fn a_first_launch_asks_the_rules_before_the_game_runs() {
    use rl_platform::Key;
    let d = tmp("ask");
    let mut m = Scripted::new();
    m.core_mut().vfs.overlay = d.clone();
    let seen = m.seen.clone();
    let code = run(
        Box::new(m),
        &launch(true, None, false, &[]),
        &vars(&[]),
        config(false, None),
        d.clone(),
        |app: &mut HybridApp, _, _, _| {
            ticks_with(app, 5, &[]);
            assert!(app.asking());
            assert_eq!((seen.borrow().steps, app.tick_count), (0, 0), "nothing of the game has run");
            ticks_with(app, 2, &[Key::Down, Key::Down, Key::Enter]);
            assert!(!app.asking());
            assert_eq!(app.m.core().rules, Rules::from(Profile::Fixed));
            assert!(app.m.core().msgs.iter().all(|m| m.message != 0x100), "the answer's keys stay with the host");
            Ok(HeadlessResult::default())
        },
    );
    assert_eq!((code, seen.borrow().steps), (ExitCode::SUCCESS, 1));

    // The next start plays by the answer without asking; `RL_RULES` would win over it.
    let again = |env: &[(&str, &str)], headless: bool| {
        let mut m = Scripted::new();
        // What the set-up makes of `RL_RULES`.
        m.core_mut().rules = env.iter().find(|v| v.0 == "RL_RULES").and_then(|v| Rules::parse(v.1)).unwrap_or_default();
        let got = Rc::new(RefCell::new(None));
        let g = got.clone();
        let windowed = move |app: &mut HybridApp, _: WindowConfig, _, _: Option<Box<dyn AudioSource>>| {
            assert!(!headless && !app.asking());
            *g.borrow_mut() = Some(app.m.core().rules);
            Ok(HeadlessResult::default())
        };
        let l = launch(false, None, false, &[]);
        run(Box::new(m), &l, &vars(env), config(headless, Some(1)), d.clone(), windowed);
        *got.borrow()
    };
    assert_eq!(again(&[], false), Some(Rules::from(Profile::Fixed)));
    assert_eq!(again(&[("RL_RULES", "original")], false), Some(Rules::default()));
    std::fs::write(d.join(options::FILE), "rules=fixed\nc40=0\n").unwrap();
    assert_eq!(again(&[], false), Some(Rules::new(Profile::Fixed, false)));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn scripted_and_headless_runs_and_rl_rules_are_not_asked() {
    let d = tmp("noask");
    let quiet = |l: &Launch, env: &[(&str, &str)]| {
        let windowed = |app: &mut HybridApp, _: WindowConfig, _, _: Option<Box<dyn AudioSource>>| {
            assert!(!app.asking());
            assert_eq!(app.m.core().rules, Rules::default());
            Ok(HeadlessResult::default())
        };
        let code = run(Box::new(Scripted::new()), l, &vars(env), config(false, None), d.clone(), windowed);
        assert_eq!(code, ExitCode::SUCCESS);
    };
    quiet(&launch(true, None, true, &[]), &[]);
    quiet(&launch(true, Some(3), true, &[]), &[]);
    quiet(&launch(false, None, false, &[]), &[("RL_RULES", "original")]);
    // A recording (not a replay) asks nothing either.
    let mut m = Scripted::new();
    let mut recording = replay(false);
    recording.replay_skip_movies = None;
    m.core_mut().lockstep = Some(recording);
    let windowed = |app: &mut HybridApp, _: WindowConfig, _, _: Option<Box<dyn AudioSource>>| {
        assert!(!app.asking());
        Ok(HeadlessResult::default())
    };
    run(Box::new(m), &launch(false, None, false, &[]), &vars(&[]), config(false, None), d.clone(), windowed);
    // Headless: `no_window` never opens one, and the saved answer is not used either.
    std::fs::write(d.join(options::FILE), "rules=fixed\n").unwrap();
    let m = Scripted::new();
    let seen = m.seen.clone();
    run(Box::new(m), &launch(false, None, false, &[]), &vars(&[]), config(true, Some(3)), d.clone(), no_window);
    assert_eq!(seen.borrow().steps, 3);
    std::fs::remove_dir_all(d).unwrap();
}

/// P6-44: a player's run plays in the campaign, by its rules, and the launch flags, recordings and
/// headless runs know none.
#[test]
fn a_players_run_has_a_campaign_with_its_own_rules() {
    use rl_hybrid::campaign::Campaign;
    use rl_platform::Key;
    let d = tmp("campaign");
    std::fs::write(d.join(options::FILE), "rules=original\nautosave=10\n").unwrap();
    let go = |m: Scripted, l: Launch, env: &[(&str, &str)], keys: &[Key]| {
        let mut m = m;
        m.core_mut().vfs.overlay = d.clone();
        let got = Rc::new(RefCell::new(None));
        let g = got.clone();
        let windowed = move |app: &mut HybridApp, _: WindowConfig, _, _: Option<Box<dyn AudioSource>>| {
            let c = app.m.core();
            assert_eq!(c.vfs.own_texts, c.player_features && c.lockstep.is_none(), "never in a recording");
            let r = app.m.core().rules;
            *g.borrow_mut() = Some((app.m.core().vfs.slots.is_some(), app.keeper.is_some(), r.name()));
            ticks_with(app, 4, keys);
            Ok(HeadlessResult::default())
        };
        assert_eq!(run(Box::new(m), &l, &vars(env), config(false, None), d.clone(), windowed), ExitCode::SUCCESS);
        *got.borrow()
    };
    let play = || launch(false, None, false, &[]);
    assert_eq!(go(Scripted::new(), play(), &[], &[]), Some((true, true, "original")));
    assert!(!d.join("campaigns").exists(), "nothing was played");
    let mut c = Campaign::automatic(&d);
    (c.created, c.rules) = (1, Some("fixed-no-c40".into()));
    c.store().unwrap();
    assert_eq!(go(Scripted::new(), play(), &[], &[]), Some((true, true, "original")), "none is open");
    // F10, the game page, the first row, left: the original rules, for new campaigns alone.
    std::fs::write(d.join(options::FILE), "rules=fixed\nautosave=10\n").unwrap();
    let keys = [Key::F10, Key::PageDown, Key::Left, Key::Escape];
    assert_eq!(go(Scripted::new(), play(), &[], &keys), Some((true, true, "fixed")));
    assert_eq!(Campaign::automatic(&d).rules.as_deref(), Some("fixed-no-c40"));
    let text = std::fs::read_to_string(d.join(options::FILE)).unwrap();
    assert!(text.contains("rules=original\n") && text.contains("c40=1\n"), "{text}");
    std::fs::write(d.join(options::FILE), "rules=fixed\nautosave=10\n").unwrap();
    // The flags, a run without the features, and a recording.
    assert_eq!(go(Scripted::new(), launch(true, Some(3), true, &[]), &[], &[]), Some((false, false, "fixed")));
    assert!(!go(Scripted::new(), play(), &[("RL_PLAYER_FEATURES", "0")], &[]).unwrap().1);
    let mut m = Scripted::new();
    let mut recording = replay(false);
    recording.replay_skip_movies = None;
    m.core_mut().lockstep = Some(recording);
    assert!(!go(m, play(), &[("RL_PLAYER_FEATURES", "1")], &[]).unwrap().1);
    let mut m = Scripted::new();
    m.core_mut().vfs.overlay = d.clone();
    run(Box::new(m), &play(), &vars(&[]), config(true, Some(3)), d.clone(), no_window);
    std::fs::remove_dir_all(d).unwrap();
}

/// P6-59: a change in the panel is the campaign's from the first frame of a run that has one, and from the moment it
/// begins in another; `RL_RULES` wins over the campaign's rules at each load of its run.
#[test]
fn the_panel_and_the_core_know_the_campaign() {
    use rl_hybrid::campaign::Campaign;
    use rl_platform::Key;
    let d = tmp("campaign-panel");
    let options = || std::fs::read_to_string(d.join(options::FILE)).unwrap();
    let go = |env: &[(&str, &str)], play: &dyn Fn(&mut HybridApp)| {
        std::fs::write(d.join(options::FILE), "rules=fixed\n").unwrap();
        let mut m = Scripted::new();
        m.core_mut().vfs.overlay = d.clone();
        m.core_mut().rules = env.first().and_then(|v| Rules::parse(v.1)).unwrap_or_default();
        let windowed = |app: &mut HybridApp, _: WindowConfig, _, _: Option<Box<dyn AudioSource>>| {
            play(app);
            Ok(HeadlessResult::default())
        };
        run(Box::new(m), &launch(false, None, false, &[]), &vars(env), config(false, None), d.clone(), windowed);
    };
    // F10, the game page, the first row, left.
    let to_original = |app: &mut HybridApp| {
        let mut keys = rl_platform::InputTracker::default();
        for k in [Key::F10, Key::PageDown, Key::Left, Key::Escape] {
            keys.push_key(k, true, false);
            keys.push_key(k, false, false);
        }
        assert!(app.tick(&keys.finish_tick(), &mut window()));
    };
    // The campaign begins, then the change: it is not for new ones.
    go(&[], &|app| {
        app.m.core_mut().began = Some(rl_game::port::Began::Mission);
        ticks_with(app, 1, &[]);
        to_original(app);
    });
    assert!(options().contains("rules=fixed\n"), "{}", options());
    let mut c = Campaign::automatic(&d);
    assert_eq!((c.rules.as_deref(), c.unlisted.as_deref()), (Some("original"), Some("fixed")));
    // In the next run it is not open, so the change is for new ones.
    c.rules = Some("fixed".into());
    c.store().unwrap();
    go(&[], &to_original);
    assert!(options().contains("rules=original\n"), "{}", options());
    assert_eq!(Campaign::automatic(&d).rules.as_deref(), Some("fixed"));
    c.rules = Some("original".into());
    c.store().unwrap();
    let chosen = |app: &HybridApp| app.m.core().campaign_rules.as_ref().unwrap().chosen.name();
    go(&[], &|app| assert_eq!(chosen(app), "original"));
    go(&[("RL_RULES", "fixed-no-c40")], &|app| {
        ticks_with(app, 2, &[]);
        assert_eq!(chosen(app), "fixed-no-c40");
    });
    std::fs::remove_dir_all(d).unwrap();
}

/// The driver of a player's run in the one-player menu, on the user directory `d`, with the machine's part of the game
/// played by the test.
struct Play<'a> {
    app: &'a mut HybridApp,
    win: Window,
}

impl Play<'_> {
    fn press(&mut self, keys: &[rl_platform::Key]) {
        let mut t = rl_platform::InputTracker::default();
        for &k in keys {
            t.push_key(k, true, false);
            t.push_key(k, false, false);
        }
        assert!(self.app.tick(&t.finish_tick(), &mut self.win));
    }

    /// The game shows `screen`.
    fn screen(&mut self, screen: u8) {
        let c = self.app.m.core_mut();
        c.import_state();
        c.with_memory(|c| rl_game::layout::SCREEN_ID.set(c, screen));
        self.press(&[]);
    }

    /// The player chooses `entry` of the one-player menu; the next keys are for the screens.
    fn choose(&mut self, entry: u8) {
        self.screen(3);
        self.app.m.core_mut().campaign_chosen = Some(entry);
        self.press(&[]);
        assert!(self.screens());
    }

    fn screens(&mut self) -> bool {
        self.app.fe.as_mut().unwrap().screens().is_some()
    }

    /// What the game was asked to start, once.
    fn starts(&mut self) -> Option<Start> {
        self.app.m.core_mut().bridge.state_mut().campaign.take()
    }

    /// The folder of the slots, and what the first one stands for, below the user directory.
    fn slots(&self) -> (String, Option<String>) {
        let v = &self.app.m.core().vfs;
        let name = |p: &Path| p.strip_prefix(&v.overlay).unwrap().to_string_lossy().replace('\\', "/");
        (name(&v.slots.as_ref().unwrap().dir), v.stand_in.as_ref().map(|s| name(&s.1)))
    }

    fn began(&mut self, how: rl_game::port::Began) {
        self.app.m.core_mut().with_memory(|c| rl_game::layout::CAMPAIGN_MISSION.set(c, 3));
        self.app.m.core_mut().began = Some(how);
        self.screen(0x12);
    }

    fn toast(&mut self) -> Option<String> {
        self.app.m.core_mut().ui.toast.take().map(|t| t.0)
    }

    fn rules(&self) -> &'static str {
        self.app.m.core().rules.name()
    }
}

fn with_campaigns(d: &Path, env: &[(&str, &str)], test: impl Fn(&mut Play)) {
    let mut m = Scripted::new();
    m.core_mut().vfs.overlay = d.to_path_buf();
    if let Some(r) = env.iter().find(|v| v.0 == "RL_RULES") {
        m.core_mut().rules = Rules::parse(r.1).unwrap();
    }
    let windowed = |app: &mut HybridApp, _: WindowConfig, _, _: Option<Box<dyn AudioSource>>| {
        test(&mut Play { app, win: window() });
        Ok(HeadlessResult::default())
    };
    let code =
        run(Box::new(m), &launch(false, None, false, &[]), &vars(env), config(false, None), d.to_path_buf(), windowed);
    assert_eq!(code, ExitCode::SUCCESS);
}

/// The head of a save of mission 3, at `path`.
fn put_save(path: &Path) {
    let mut v = b"SAV6".to_vec();
    v.resize(0x24, 0);
    v.push(3);
    std::fs::write(path, v).unwrap();
}

/// P6-51: from the menu into a campaign, out again and into another.
#[test]
fn campaigns_are_made_played_and_left() {
    use rl_game::port::Began;
    use rl_platform::Key::*;
    let d = tmp("campaigns-play");
    std::fs::write(d.join(options::FILE), "rules=fixed\n").unwrap();
    put_save(&d.join("save3.sav"));
    let read = |n: &str| Campaign::read(&d.join("campaigns").join(n)).unwrap();
    with_campaigns(&d, &[], |p| {
        assert!(p.app.m.core().campaign_screens);
        assert_eq!((p.slots(), p.rules()), (("campaigns/0".into(), None), "fixed"));
        // A new one, by the original rules.
        p.choose(campaign_menu::NEW);
        p.press(&[Right, Enter]);
        assert!(!p.screens());
        assert_eq!((p.starts(), p.slots()), (Some(Start::New), ("campaigns/1".into(), None)));
        assert_eq!(read("1").rules.as_deref(), Some("original"));
        p.app.m.core_mut().set_rules(Rules::parse("original").unwrap()).unwrap();
        p.began(Began::Mission);
        assert_eq!(p.toast().as_deref(), Some("Regras desta campanha: originais"));
        // F10 is about it; with the panel open the campaign is not left under the player's hands.
        p.press(&[F10, PageDown, Right]);
        p.screen(2);
        assert_eq!(p.slots().0, "campaigns/1");
        p.press(&[Escape]);
        p.press(&[]);
        assert_eq!((p.slots().0.as_str(), p.rules()), ("campaigns/0", "fixed"));
        assert_eq!(read("1").rules.as_deref(), Some("fixed"));
        // Now F10 is about new ones, and what is played from the menus goes by its rules at once.
        p.press(&[F10, PageDown, Left, Escape]);
        assert_eq!(p.rules(), "original");
        let text = std::fs::read_to_string(d.join(options::FILE)).unwrap();
        assert!(text.contains("rules=original\n"), "{text}");
        assert_eq!(read("1").rules.as_deref(), Some("fixed"));
        // The older saves, played now for the first time: by the rules for new ones.
        p.choose(campaign_menu::CONTINUE);
        p.press(&[Down, Enter, Enter]);
        assert_eq!(p.starts(), Some(Start::Saved(0)));
        assert_eq!(p.slots(), ("campaigns/0".into(), Some("save3.sav".into())));
        assert_eq!(p.app.m.core().campaign_rules.as_ref().unwrap().chosen.name(), "original");
        p.began(Began::Loaded);
        assert_eq!(p.slots(), ("campaigns/0".into(), None));
        assert_eq!(p.app.m.core().rules.name(), "original");
        p.screen(2);
        assert_eq!(read("0").rules.as_deref(), Some("original"));
        // A save that is gone when the game opens it: back in the menu, and told.
        p.toast();
        p.choose(campaign_menu::CONTINUE);
        p.press(&[Enter, Enter]);
        assert!(p.starts().is_some());
        p.press(&[]);
        assert_eq!(p.toast().as_deref(), Some(campaign_screens::LOAD_FAILED));
        assert_eq!(p.slots(), ("campaigns/0".into(), None));
    });
    assert_eq!(std::fs::read(d.join("save3.sav")).unwrap().len(), 0x25, "as it was");
    // `RL_RULES` rules its run, in the menus too, and is not stored.
    with_campaigns(&d, &[("RL_RULES", "fixed-no-c40")], |p| {
        p.screen(2);
        assert_eq!(p.rules(), "fixed-no-c40");
        p.choose(campaign_menu::CONTINUE);
        p.press(&[Enter, Enter]);
        assert_eq!(p.app.m.core().campaign_rules.as_ref().unwrap().chosen.name(), "fixed-no-c40");
    });
    assert_eq!(read("0").rules.as_deref(), Some("original"));
    std::fs::remove_dir_all(d).unwrap();
}

/// P6-48: a skirmish from its screen, saved in slots of its own and left; then one that a campaign's slot has.
#[test]
fn a_skirmish_is_played_saved_and_loaded() {
    use rl_game::port::Began;
    use rl_game::skirmish::{MISSION, Setup};
    use rl_platform::Key::*;
    let d = tmp("skirmish-play");
    std::fs::write(d.join(options::FILE), "rules=fixed\n").unwrap();
    let a = Campaign::create(&d, "A", Some("original".into()), std::time::UNIX_EPOCH).unwrap();
    put_save(&a.dir.join("save1.sav"));
    let skirmish_save = |path: &Path| {
        put_save(path);
        let mut v = std::fs::read(path).unwrap();
        *v.last_mut().unwrap() = MISSION;
        std::fs::write(path, v).unwrap();
    };
    skirmish_save(&a.dir.join("save3.sav"));
    // Whatever the game says it plays, as it says it.
    let began = |p: &mut Play, how: Began, mission: u8| {
        p.app.m.core_mut().with_memory(|c| rl_game::layout::CAMPAIGN_MISSION.set(c, mission));
        p.app.m.core_mut().began = Some(how);
        p.screen(0x12);
    };
    let asked = |p: &mut Play| p.app.m.core_mut().bridge.state_mut().skirmish.take();
    let own = d.join("skirmishes");
    with_campaigns(&d, &[], |p| {
        p.choose(campaign_menu::SKIRMISH);
        // Three rivals, by the original rules.
        p.press(&[Down, Left, Down, Down, Down, Down, Right, Enter]);
        assert!(!p.screens());
        assert_eq!((asked(p), p.starts()), (Setup::parse("CIRQUE 3"), None));
        assert_eq!(p.rules(), "original");
        assert!(std::fs::read_to_string(d.join("skirmish.txt")).unwrap().contains("rivals=3\n"));
        began(p, Began::Skirmish, MISSION);
        assert_eq!((p.slots(), p.rules()), (("skirmishes".into(), None), "original"));
        assert_eq!(p.toast().as_deref(), Some("Regras deste jogo: originais"));
        // F10 is about new campaigns, and leaves it alone.
        p.press(&[F10, PageDown, Right, Escape]);
        assert_eq!(p.rules(), "original");
        let c = p.app.m.core_mut();
        let h = c.vfs.open("save2.sav", true, true).unwrap();
        c.vfs.write(h, b"SAV6 a skirmish");
        c.vfs.close(h);
        p.press(&[]);
        // Back in the menus: the rules for new games again, and no campaign.
        p.screen(2);
        p.press(&[]);
        assert_eq!((p.slots(), p.rules()), (("campaigns/0".into(), None), "fixed"));
        assert_eq!(Campaign::skirmishes(&d).made[0].rules, "original");
        // Its own save, by its own rules.
        skirmish_save(&own.join("save2.sav"));
        p.choose(campaign_menu::SKIRMISH);
        p.press(&[Up, Up, Enter, Enter]);
        assert_eq!(p.starts(), Some(Start::Saved(0)));
        assert_eq!(p.slots(), ("skirmishes".into(), Some("skirmishes/save2.sav".into())));
        assert!(p.app.m.core().campaign_rules.as_ref().unwrap().keep);
        began(p, Began::Loaded, MISSION);
        assert_eq!(p.slots(), ("skirmishes".into(), None));
        // The one of the campaign: loaded from there, and gone on with in the skirmishes' slots.
        p.screen(2);
        p.press(&[]);
        p.choose(campaign_menu::SKIRMISH);
        p.press(&[Up, Up, Enter, Down, Enter]);
        assert_eq!(p.starts(), Some(Start::Saved(0)));
        assert_eq!(p.slots(), ("campaigns/1".into(), Some("campaigns/1/save3.sav".into())));
        began(p, Began::Loaded, MISSION);
        assert_eq!(p.slots(), ("skirmishes".into(), None));
        // F10 is about new campaigns again, not about that one.
        p.press(&[F10, PageDown, Left, Escape]);
        assert_eq!(Campaign::read(&a.dir).unwrap().rules.as_deref(), Some("original"));
        assert!(std::fs::read_to_string(d.join(options::FILE)).unwrap().contains("rules=original\n"));
        // A save that is gone.
        p.screen(2);
        p.press(&[]);
        p.choose(campaign_menu::SKIRMISH);
        p.press(&[Up, Up, Enter]);
        std::fs::remove_file(own.join("save2.sav")).unwrap();
        p.press(&[Enter]);
        assert_eq!(p.app.fe.as_mut().unwrap().screens().unwrap().error(), Some(campaign_screens::LOAD_FAILED));
        assert_eq!(p.starts(), None);
    });
    assert_eq!(Campaign::read(&a.dir).unwrap(), a, "the campaign is as it was, not even played");
    std::fs::remove_dir_all(d).unwrap();
}

/// P6-48: the launch flag's skirmish has its own slots in a player's run too; the other flags know no campaigns.
#[test]
fn a_skirmish_from_the_command_line_has_its_slots() {
    let d = tmp("skirmish-flag");
    let slots = |skirmish: Option<&str>, panels: bool| {
        let mut m = Scripted::new();
        m.core_mut().vfs.overlay = d.clone();
        let l = Launch { skirmish: skirmish.map(String::from), ..launch(true, None, true, &[]) };
        let dir = std::cell::RefCell::new(vec![]);
        let windowed = |app: &mut HybridApp, _: WindowConfig, _, _: Option<Box<dyn AudioSource>>| {
            if !panels {
                app.fe = None;
            }
            app.m.core_mut().with_memory(|c| rl_game::layout::CAMPAIGN_MISSION.set(c, rl_game::skirmish::MISSION));
            app.m.core_mut().began = Some(rl_game::port::Began::Skirmish);
            app.auto.clear();
            ticks_with(app, 1, &[]);
            let slots = |app: &HybridApp| app.m.core().vfs.slots.as_ref().map(|s| s.dir.clone());
            *dir.borrow_mut() = vec![slots(app)];
            // Back in the main menu.
            app.m.core_mut().import_state();
            app.m.core_mut().with_memory(|c| {
                rl_game::layout::SCREEN_ID.set(c, 2);
                rl_game::layout::misc::SELECTION_BYTE.set(c, 0);
            });
            ticks_with(app, 1, &[]);
            dir.borrow_mut().push(slots(app));
            Ok(HeadlessResult::default())
        };
        run(Box::new(m), &l, &vars(&[]), config(false, None), d.clone(), windowed);
        dir.into_inner()
    };
    for panels in [true, false] {
        assert_eq!(slots(Some("CRANE"), panels), [Some(d.join("skirmishes")), Some(d.join("campaigns/0"))]);
        assert_eq!(slots(None, panels), [None, None]);
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// P6-51: what cannot be done is told in the screens, which stay; a deleted campaign goes from the list.
#[test]
fn a_failure_is_told_in_the_campaign_screens() {
    use rl_platform::Key::*;
    let d = tmp("campaigns-fail");
    std::fs::write(d.join(options::FILE), "rules=fixed\n").unwrap();
    std::fs::write(d.join("campaigns"), "in the way").unwrap();
    with_campaigns(&d, &[], |p| {
        p.choose(campaign_menu::NEW);
        p.press(&[Enter]);
        assert_eq!(p.app.fe.as_mut().unwrap().screens().unwrap().error(), Some(campaign_screens::CREATE_FAILED));
        assert_eq!(p.starts(), None);
        std::fs::remove_file(d.join("campaigns")).unwrap();
        p.press(&[Enter]);
        assert_eq!(p.starts(), Some(Start::New));
        let dir = d.join("campaigns/1");
        put_save(&dir.join("save1.sav"));
        p.screen(2);
        p.choose(campaign_menu::CONTINUE);
        std::fs::rename(dir.join("save1.sav"), dir.join("elsewhere")).unwrap();
        p.press(&[Enter, Enter]);
        assert_eq!(p.app.fe.as_mut().unwrap().screens().unwrap().error(), Some(campaign_screens::LOAD_FAILED));
        assert_eq!((p.starts(), p.slots().0.as_str()), (None, "campaigns/0"));
        // Where it goes is taken by a file; then it is not.
        std::fs::write(d.join("campaigns/.deleted"), "in the way").unwrap();
        p.press(&[Escape, Delete, Right, Enter]);
        assert_eq!(p.app.fe.as_mut().unwrap().screens().unwrap().error(), Some(campaign_screens::DELETE_FAILED));
        assert!(dir.exists());
        std::fs::remove_file(d.join("campaigns/.deleted")).unwrap();
        p.press(&[Enter]);
        assert_eq!(p.app.fe.as_mut().unwrap().screens().unwrap().error(), None);
        assert!(!dir.exists() && d.join("campaigns/.deleted/1/elsewhere").exists());
        // The list, without it: nothing is left but the way back.
        p.press(&[Enter]);
        assert!(!p.screens() && !d.join("campaigns/.deleted/1-2").exists());
    });
    std::fs::remove_dir_all(d).unwrap();
}

/// The start of `mission` as the game keeps it.
fn put_start(c: &Campaign, mission: u8) {
    let mut v = b"SAV6".to_vec();
    v.resize(0x24, 0);
    v.push(mission);
    v.resize(rl_hybrid::campaign::LEAST, mission);
    std::fs::write(c.checkpoint(mission), v).unwrap();
}

/// P6-52: a mission is played again in a new campaign, whose slots and rules the game then has; what cannot be done is
/// told and leaves everything as it was.
#[test]
fn a_mission_is_played_again_from_the_menu() {
    use rl_game::port::Began;
    use rl_platform::Key::*;
    let d = tmp("campaigns-again");
    std::fs::write(d.join(options::FILE), "rules=fixed\n").unwrap();
    let old = Campaign::create(&d, "Velha", Some("original".into()), std::time::UNIX_EPOCH).unwrap();
    (1..=5).for_each(|n| put_start(&old, n));
    let files = |dir: &Path| {
        let v =
            std::fs::read_dir(dir).unwrap().flatten().map(|e| (e.path(), e.metadata().unwrap().modified().unwrap()));
        let mut v: Vec<_> = v.map(|(p, t)| (std::fs::read(&p).unwrap(), p, t)).collect();
        v.sort();
        v
    };
    let before = files(&old.dir);
    with_campaigns(&d, &[], |p| {
        let error = |p: &mut Play| p.app.fe.as_mut().unwrap().screens().unwrap().error().map(String::from);
        p.choose(campaign_menu::CONTINUE);
        p.press(&[Enter, Down, Down, Enter, Down, Down, Enter]);
        // The start is gone, or is no whole one, since the list was made.
        std::fs::rename(old.checkpoint(3), d.join("elsewhere")).unwrap();
        for _ in 0..2 {
            p.press(&[Enter]);
            assert_eq!((error(p), p.starts()), (Some(campaign_screens::LOAD_FAILED.into()), None));
            std::fs::write(old.checkpoint(3), "SAV6").unwrap();
        }
        std::fs::rename(d.join("elsewhere"), old.checkpoint(3)).unwrap();
        // Nothing can be made there.
        std::fs::write(d.join("campaigns/.new"), "in the way").unwrap();
        p.press(&[Enter]);
        assert_eq!((error(p), p.starts()), (Some(campaign_screens::CREATE_FAILED.into()), None));
        assert_eq!((Campaign::all(&d).len(), p.slots().0.as_str()), (1, "campaigns/0"));
        std::fs::remove_file(d.join("campaigns/.new")).unwrap();
        // Now it goes.
        p.press(&[Enter]);
        assert!(!p.screens());
        assert_eq!(p.starts(), Some(Start::Saved(0)));
        assert_eq!(p.slots(), ("campaigns/2".into(), Some("campaigns/2/mission03.sav".into())));
        assert_eq!(p.app.m.core().campaign_rules.as_ref().unwrap().chosen.name(), "original");
        let new = Campaign::read(&d.join("campaigns/2")).unwrap();
        assert_eq!((new.name.as_str(), new.rules.as_deref()), ("Velha - missão 3", Some("original")));
        assert_eq!(new.saves(&d).len(), 3);
        // What is played now is the new one's.
        p.began(Began::Loaded);
        let h = p.app.m.core_mut().vfs.open("save1.sav", true, true).unwrap();
        p.app.m.core_mut().vfs.write(h, b"mine");
        p.app.m.core_mut().vfs.close(h);
        p.screen(2);
        assert!(d.join("campaigns/2/save1.sav").exists());
    });
    assert!(files(&old.dir) == before, "the old campaign is as it was");
    std::fs::remove_dir_all(d).unwrap();
}

/// P6-51: without the host's panels the game keeps the original's menu and campaign 0; `RL_FRONTEND` gives them to a
/// headless run, but not to a recording.
#[test]
fn a_headless_run_has_the_screens_only_when_asked() {
    let d = tmp("campaigns-headless");
    std::fs::write(d.join(options::FILE), "rules=fixed\n").unwrap();
    let go = |env: &[(&str, &str)], recording: bool| {
        let mut m = Scripted::new();
        m.core_mut().vfs.overlay = d.clone();
        if recording {
            m.core_mut().lockstep = Some(replay(false));
        }
        let mut env = env.to_vec();
        env.push(("RL_PLAYER_FEATURES", "1"));
        let mut keeper = (!recording).then(|| campaign::Keeper::new(m.core_mut(), &d));
        let fe = headless_front(&mut m, &mut keeper, options::Prefs::default(), &vars(&env), false).unwrap();
        (fe.is_some(), m.core().campaign_screens, keeper.is_some_and(|k| k.is_open()))
    };
    assert_eq!(go(&[], false), (false, false, true));
    assert_eq!(go(&[("RL_FRONTEND", "1")], false), (true, true, false));
    assert_eq!(go(&[("RL_FRONTEND", "1")], true), (false, false, false));
    // Text typed by the script, and its keys and clicks, go through the panels.
    let mut app = HybridApp::new(Box::new(Scripted::new()), VecDeque::new());
    assert!(app.script_input(&ScriptAction::Key(65)));
    app.m.core_mut().msgs.clear();
    app.fe = Some(frontend::Frontend::new(Default::default(), options::Prefs::default()));
    assert!(!app.script_input(&ScriptAction::Key(65)));
    assert!(app.custom_command("text", "ab"));
    app.tick(&Input::default(), &mut window());
    assert_eq!(messages(&app).iter().map(|m| (m.0, m.1)).collect::<Vec<_>>(), [(0x102, 97), (0x102, 98)]);
    std::fs::remove_dir_all(d).unwrap();
}

/// The files below `d`, with what is in them.
fn all_files(d: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() { v.extend(all_files(&e)) } else { v.push((e.clone(), std::fs::read(&e).unwrap())) }
    }
    v.sort();
    v
}

/// P6-46: a game is recorded, for the options say so, and watched from the menu, which knows nothing of it after.
#[test]
fn a_game_is_watched_from_the_menu_and_leaves_no_trace() {
    use rl_game::layout::{CAMPAIGN_MISSION, SCREEN_ID};
    use rl_game::port::Began;
    use rl_hybrid::recording::{self, state};
    use rl_platform::Key::*;
    let d = tmp("watch");
    std::fs::write(d.join(options::FILE), "rules=fixed\n").unwrap();
    std::fs::write(d.join("RISING.EXE"), rl_hybrid::pe::testing::exe(&[0xc3; 8], &["ExitProcess"])).unwrap();
    with_campaigns(&d, &[], |p| {
        p.app.m.core_mut().exe = d.join("RISING.EXE");
        p.app.make = |menu| {
            let mut m = Scripted::new();
            m.core_mut().exe = menu.exe.clone();
            m.core_mut().vfs.overlay = menu.vfs.overlay.clone();
            Ok(Box::new(m))
        };
        // The game under way ends with the menu.
        let game = |p: &mut Play, frames: usize| {
            p.app.m.core_mut().set_rules(Rules::parse("original").unwrap()).unwrap();
            p.began(Began::Mission);
            (0..frames).for_each(|_| p.press(&[]));
            p.screen(2);
            p.toast();
        };
        let list = || recording::file::list(&recording::folder(&d));
        game(p, 400);
        p.choose(campaign_menu::RECORDINGS);
        assert_eq!(
            list().iter().map(|i| (i.head.mission, i.head.rules.as_str())).collect::<Vec<_>>(),
            [(3, "original")]
        );
        let frames = list()[0].frames;
        assert!((398..=401).contains(&frames), "{frames}");

        p.app.m.core_mut().ui.last_host = "the menu".into();
        p.app.m.core().mixer.lock().unwrap().volumes.music = 35;
        let before = |p: &mut Play| {
            let f = state::freeze(p.app.m.as_mut(), 0);
            let c = p.app.m.core();
            let chosen = c.campaign_rules.as_ref().unwrap().chosen.name();
            (f.host, f.ram, c.rules.name(), p.slots(), c.player_features, chosen, c.msgs.len())
        };
        let (menu, files) = (before(p), all_files(&d));
        let at = |p: &Play| recording::playing(p.app.m.core()).map(|(p, _)| p.frame);
        let watch = |p: &mut Play| {
            p.press(&[Enter]);
            p.press(&[]);
            assert_eq!(at(p), Some(1));
            assert_eq!(SCREEN_ID.get(p.app.m.core()), 0x12);
            assert_eq!((CAMPAIGN_MISSION.get(p.app.m.core()), p.rules()), (3, "original"));
            assert!(p.app.fe.as_ref().unwrap().watching);
        };
        let back = |p: &mut Play| {
            assert!(p.app.playback.is_none() && p.app.away.is_none() && p.screens());
            assert_eq!(p.app.m.core().ui.last_host, "the menu", "the same machine");
            assert!(before(p) == menu && all_files(&d) == files);
            let fe = p.app.fe.as_ref().unwrap();
            assert!(!fe.watching && fe.strip.is_none());
            assert_eq!(p.app.m.core().mixer.lock().unwrap().volumes.music, 35);
        };
        p.press(&[Enter]);
        watch(p);
        p.press(&[Down, F10, A, Space]);
        p.press(&[]);
        // What the player's keeper takes from the game is not asked for.
        p.app.m.core_mut().campaign_chosen = Some(campaign_menu::NEW);
        assert_eq!((at(p), p.app.m.core().msgs.len()), (Some(1), 0), "it stands still, and hears nothing");
        p.press(&[Space, Right, Right, Right]);
        assert_eq!(at(p), Some(9));
        assert_eq!(p.app.m.core().campaign_chosen, Some(campaign_menu::NEW));
        p.press(&[Escape]);
        assert_eq!(p.toast(), None);
        back(p);
        // To its end, where the last picture stays for a while.
        watch(p);
        (0..frames + 80).for_each(|_| p.press(&[]));
        assert!(p.app.away.is_some() && at(p) == Some(frames) && p.app.fe.as_ref().unwrap().strip.is_none());
        (0..20).for_each(|_| p.press(&[]));
        assert_eq!(p.toast().as_deref(), Some(recording::OVER));
        back(p);
        // One that goes astray, and one whose game ends by itself: told, and the player's run goes on.
        for ends in [false, true] {
            watch(p);
            if ends {
                p.app.m = Box::new(Scripted { answers: [Ok(Some(3))].into(), ..Scripted::new() });
            } else {
                p.app.m.core_mut().tape.as_mut().unwrap().files.astray = Some("another file".into());
            }
            (0..100).for_each(|_| p.press(&[]));
            assert!(p.toast().unwrap().starts_with("A reprodução parou aos 0min 0"));
            back(p);
            assert!(!p.app.guest_exited && p.app.exit_code == ExitCode::SUCCESS);
        }
        // The window is closed while one plays.
        watch(p);
        p.app.finish_recording();
        back(p);
        // Kept, then refused, as the game's program has changed; deleted.
        p.press(&[Down, Enter]);
        p.press(&[]);
        assert!(list()[0].kept());
        std::fs::write(d.join("RISING.EXE"), "x").unwrap();
        p.press(&[Enter]);
        p.press(&[]);
        let error = p.app.fe.as_mut().unwrap().screens().unwrap().error().map(String::from);
        assert_eq!(error.as_deref(), Some("Esta gravação foi feita com outro RISING.EXE"));
        assert!(p.app.away.is_none() && p.app.m.core().ui.last_host == "the menu");
        p.press(&[Escape, Delete, Right, Enter]);
        p.press(&[]);
        assert!(list().is_empty() && p.screens());
        // The next game is recorded; switched off in the options, none is.
        std::fs::write(d.join("RISING.EXE"), rl_hybrid::pe::testing::exe(&[0xc3; 8], &["ExitProcess"])).unwrap();
        p.press(&[Escape]);
        game(p, 400);
        p.app.finish_recording();
        assert_eq!(list().len(), 1);
        p.press(&[F10, Up, Left, Escape]);
        game(p, 400);
        p.app.finish_recording();
        assert_eq!(list().len(), 1);
    });
    std::fs::remove_dir_all(d).unwrap();
}
