//! Headless backend: deterministic tick-driven scripting (`RL_SCRIPT`), PNG screenshots (`RL_SHOT`),
//! and discarded or WAV audio (`RL_WAV`).

use crate::{
    App,
    audio::{AudioOutput, AudioSink, AudioSource},
    frame::{write_png_rgb, write_png_rgba},
    input::{InputTracker, MouseButton},
    window::{DEFAULT_FPS, TickPacer, Window},
};
use std::{path::PathBuf, time::Instant};

/// One action scheduled for a specific simulation tick in a headless script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptAction {
    /// Move the pointer to `(x, y)`.
    Move(i32, i32),
    /// Press the left mouse button at `(x, y)`.
    Click(i32, i32),
    /// Press the right mouse button at `(x, y)`.
    RightClick(i32, i32),
    /// Double-click the left mouse button at `(x, y)`.
    DoubleClick(i32, i32),
    /// Release a mouse button (`right = true` for right button) at `(x, y)`.
    MouseUp {
        /// `true` for the right button, `false` for the left button.
        right: bool,
        /// X coordinate in game pixels.
        x: i32,
        /// Y coordinate in game pixels.
        y: i32,
    },
    /// Press a Windows virtual key code.
    Key(u8),
    /// Release a Windows virtual key code.
    KeyUp(u8),
    /// Save a PNG screenshot to `path` (skipped if `path` is empty).
    Shot(PathBuf),
    /// End the headless session cleanly.
    Quit,
    /// Application-specific debug command (e.g. `mem`, `bld`, `find`, `dbg`).
    Custom {
        /// Command name.
        cmd: String,
        /// Command argument string.
        arg: String,
    },
}

/// One scheduled script entry bound to a simulation tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptStep {
    /// Zero-based tick index when this action runs.
    pub tick: u64,
    /// Action to perform.
    pub action: ScriptAction,
}

fn parse_xy(arg: &str) -> (i32, i32) {
    let (x, y) = arg.split_once(',').unwrap_or(("0", "0"));
    (x.trim().parse().unwrap_or(0), y.trim().parse().unwrap_or(0))
}

fn parse_tick_spec(spec: &str, fps: f64) -> Option<u64> {
    let s = spec.trim();
    if let Some(rest) = s.strip_prefix('t').or_else(|| s.strip_prefix('T')) {
        return rest.parse::<u64>().ok();
    }
    if let Some(rest) = s.strip_suffix('t').or_else(|| s.strip_suffix('T')) {
        return rest.parse::<u64>().ok();
    }
    let secs: f64 = s.parse().ok()?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    Some((secs * fps).round() as u64)
}

/// Parses an `RL_SCRIPT` string (`time:cmd[:arg];...`) into tick-indexed [`ScriptStep`]s.
///
/// Timestamps can be either explicit ticks (`45t` or `t45`) or seconds (`1.5`), which are
/// converted deterministically using `fps`. Clicks (`click`, `rclick`, `dclick`) and `key`
/// automatically schedule matching release steps.
pub fn parse_script(spec: &str, fps: f64) -> Vec<ScriptStep> {
    let fps = fps.max(1.0);
    let click_hold = (0.25 * fps).round().max(1.0) as u64;
    let key_hold = (0.2 * fps).round().max(1.0) as u64;
    let mut out = Vec::new();
    let mut releases = Vec::new();

    for item in spec.split(';') {
        let mut p = item.trim().splitn(3, ':');
        let Some(tick) = p.next().and_then(|t| parse_tick_spec(t, fps)) else { continue };
        let Some(cmd) = p.next() else { continue };
        let arg = p.next().unwrap_or("");
        let action = match cmd {
            "move" => {
                let (x, y) = parse_xy(arg);
                ScriptAction::Move(x, y)
            }
            "click" => {
                let (x, y) = parse_xy(arg);
                releases
                    .push(ScriptStep { tick: tick + click_hold, action: ScriptAction::MouseUp { right: false, x, y } });
                ScriptAction::Click(x, y)
            }
            "rclick" => {
                let (x, y) = parse_xy(arg);
                releases
                    .push(ScriptStep { tick: tick + click_hold, action: ScriptAction::MouseUp { right: true, x, y } });
                ScriptAction::RightClick(x, y)
            }
            "dclick" => {
                let (x, y) = parse_xy(arg);
                releases
                    .push(ScriptStep { tick: tick + click_hold, action: ScriptAction::MouseUp { right: false, x, y } });
                ScriptAction::DoubleClick(x, y)
            }
            "up" | "dup" => {
                let (x, y) = parse_xy(arg);
                ScriptAction::MouseUp { right: false, x, y }
            }
            "rup" => {
                let (x, y) = parse_xy(arg);
                ScriptAction::MouseUp { right: true, x, y }
            }
            "key" => {
                let vk = arg.trim().parse::<u8>().unwrap_or(0);
                releases.push(ScriptStep { tick: tick + key_hold, action: ScriptAction::KeyUp(vk) });
                ScriptAction::Key(vk)
            }
            "keyup" => ScriptAction::KeyUp(arg.trim().parse::<u8>().unwrap_or(0)),
            "shot" => ScriptAction::Shot(PathBuf::from(arg.trim())),
            "quit" => ScriptAction::Quit,
            other => ScriptAction::Custom { cmd: other.to_string(), arg: arg.to_string() },
        };
        out.push(ScriptStep { tick, action });
    }
    out.extend(releases);
    out.sort_by_key(|s| s.tick);
    out
}

/// Configuration for [`run_headless`].
#[derive(Clone, Debug)]
pub struct HeadlessConfig {
    /// Fixed simulation rate in ticks per second (from `RL_FPS`, default `30.0`).
    pub fps: f64,
    /// Optional stop limit in ticks (`RL_TICKS`, or `RL_SECS * fps`).
    pub max_ticks: Option<u64>,
    /// Optional path for a final PNG screenshot when the run stops (`RL_SHOT`).
    pub final_shot: Option<PathBuf>,
    /// Audio destination (`RL_WAV` -> WAV file, otherwise discarded).
    pub audio: AudioOutput,
    /// Scripted actions to execute at their scheduled tick (`RL_SCRIPT`).
    pub script: Vec<ScriptStep>,
    /// When `true`, sleep between ticks according to `fps * speed` (from `RL_REALTIME=1`).
    pub pace_realtime: bool,
}

impl Default for HeadlessConfig {
    fn default() -> HeadlessConfig {
        HeadlessConfig {
            fps: DEFAULT_FPS,
            max_ticks: None,
            final_shot: None,
            audio: AudioOutput::Discard,
            script: Vec::new(),
            pace_realtime: false,
        }
    }
}

impl HeadlessConfig {
    /// Builds a configuration from standard environment variables (`RL_FPS`, `RL_TICKS`, `RL_SECS`,
    /// `RL_SHOT`, `RL_WAV`, `RL_SCRIPT`, `RL_REALTIME`).
    pub fn from_env() -> HeadlessConfig {
        let fps = std::env::var("RL_FPS")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|f| *f > 0.0 && f.is_finite())
            .unwrap_or(DEFAULT_FPS);
        let max_ticks = std::env::var("RL_TICKS").ok().and_then(|v| v.parse::<u64>().ok()).or_else(|| {
            std::env::var("RL_SECS")
                .ok()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|s| s.is_finite() && *s >= 0.0)
                .map(|s| (s * fps).ceil() as u64)
        });
        let final_shot = std::env::var_os("RL_SHOT").map(PathBuf::from);
        let audio = std::env::var_os("RL_WAV").map_or(AudioOutput::Discard, |p| AudioOutput::Wav(PathBuf::from(p)));
        let script = std::env::var("RL_SCRIPT").map(|s| parse_script(&s, fps)).unwrap_or_default();
        let pace_realtime = std::env::var_os("RL_REALTIME").is_some();
        HeadlessConfig { fps, max_ticks, final_shot, audio, script, pace_realtime }
    }
}

/// Summary returned by [`run_headless`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeadlessResult {
    /// Number of simulation ticks executed.
    pub ticks: u64,
    /// Number of non-empty frames observed.
    pub frames_rendered: u64,
    /// Number of PNG screenshots written.
    pub shots_written: usize,
    /// Total stereo audio frames pulled from the audio source.
    pub audio_frames: u64,
    /// Whether `final_shot` failed to find any frame to dump.
    pub missing_final_frame: bool,
    /// The window's geometry when a windowed run ended (`None` headless).
    pub geometry: Option<crate::present::WindowGeometry>,
}

fn save_app_shot(app: &mut impl App, path: &std::path::Path) -> Result<bool, std::io::Error> {
    if path.as_os_str().is_empty() {
        return Ok(false);
    }
    if let Some(rgb) = app.movie_frame() {
        let (w, h) = (rgb.w, rgb.h);
        write_png_rgb(path, w, h, rgb.rgb)?;
        app.shot_written(path, w, h);
        return Ok(true);
    }
    if let Some(frame) = app.frame() {
        let (w, h) = (frame.w, frame.h);
        let rgba = frame.to_rgba();
        write_png_rgba(path, w, h, &rgba)?;
        app.shot_written(path, w, h);
        return Ok(true);
    }
    Ok(false)
}

/// Runs `app` headlessly without creating any window or audio device.
///
/// Executes scripted inputs at their scheduled ticks, optionally captures PNG screenshots, and
/// pulls audio into `cfg.audio` (`Discard` or `Wav`).
pub fn run_headless(
    app: &mut impl App,
    cfg: HeadlessConfig,
    audio_source: Option<Box<dyn AudioSource>>,
) -> HeadlessResult {
    let mut win = Window::new("Rising Lands", cfg.fps);
    let mut tracker = InputTracker::default();
    let mut sink = AudioSink::from_output(&cfg.audio, audio_source).unwrap_or_else(|e| {
        eprintln!("warning: cannot open audio output ({e}); discarding audio");
        AudioSink::discard(None)
    });
    let mut script = cfg.script.into_iter().peekable();
    let mut pacer = TickPacer::new(Instant::now());
    let mut res = HeadlessResult::default();
    let mut tick: u64 = 0;
    // The script's clock: `tick`, less the ticks the app held it ([`App::script_hold`]).
    let mut script_tick: u64 = 0;

    loop {
        if cfg.max_ticks.is_some_and(|limit| tick >= limit) {
            break;
        }
        let dt = win.tick_interval();
        let sim_time = dt.mul_f64(tick as f64);

        let mut quit_script = false;
        let mut held = app.script_hold();
        while !held && script.peek().is_some_and(|s| s.tick <= script_tick) {
            let step = script.next().unwrap();
            let is_input =
                !matches!(step.action, ScriptAction::Shot(_) | ScriptAction::Quit | ScriptAction::Custom { .. });
            if is_input && app.script_input(&step.action) {
                continue;
            }
            match step.action {
                ScriptAction::Move(x, y) => tracker.push_mouse_move(x, y),
                ScriptAction::Click(x, y) => {
                    tracker.forget_last_click();
                    tracker.push_mouse_button(MouseButton::Left, true, x, y, sim_time, false);
                }
                ScriptAction::RightClick(x, y) => {
                    tracker.push_mouse_button(MouseButton::Right, true, x, y, sim_time, false);
                }
                ScriptAction::DoubleClick(x, y) => {
                    tracker.push_mouse_button(MouseButton::Left, true, x, y, sim_time, true);
                }
                ScriptAction::MouseUp { right, x, y } => {
                    let btn = if right { MouseButton::Right } else { MouseButton::Left };
                    tracker.push_mouse_button(btn, false, x, y, sim_time, false);
                }
                ScriptAction::Key(vk) => tracker.push_vk(vk, true),
                ScriptAction::KeyUp(vk) => tracker.push_vk(vk, false),
                ScriptAction::Shot(path) => match save_app_shot(app, &path) {
                    Ok(true) => res.shots_written += 1,
                    Ok(false) => {
                        if !path.as_os_str().is_empty() {
                            eprintln!("no primary surface to dump");
                        }
                    }
                    Err(e) => eprintln!("error writing {}: {e}", path.display()),
                },
                ScriptAction::Quit => {
                    tracker.push_quit();
                    quit_script = true;
                }
                ScriptAction::Custom { cmd, arg } => {
                    if !app.custom_command(&cmd, &arg) {
                        quit_script = true;
                    }
                    // A wait started: the steps of the same tick after it wait too.
                    held = app.script_hold();
                }
            }
        }
        if quit_script {
            break;
        }

        let input = tracker.finish_tick();
        let keep_going = app.tick(&input, &mut win);
        res.ticks += 1;

        if let Some(frame) = app.frame() {
            tracker.set_screen_size(frame.w, frame.h);
            res.frames_rendered += 1;
        } else if app.movie_frame().is_some() {
            res.frames_rendered += 1;
        }

        sink.step_secs(1.0 / (win.fps() * win.speed()));

        if !keep_going || win.quit_requested() {
            break;
        }

        tick += 1;
        if !held {
            script_tick += 1;
        }
        if cfg.pace_realtime {
            let interval = win.tick_interval();
            let now = Instant::now();
            if !pacer.poll_due(now, interval) {
                std::thread::sleep(pacer.next_deadline().saturating_duration_since(now));
                let _ = pacer.poll_due(Instant::now(), interval);
            }
        }
    }

    if let Some(path) = cfg.final_shot.as_deref() {
        match save_app_shot(app, path) {
            Ok(true) => res.shots_written += 1,
            Ok(false) => {
                res.missing_final_frame = true;
                eprintln!("no primary surface to dump");
            }
            Err(e) => eprintln!("error writing {}: {e}", path.display()),
        }
    }
    let _ = sink.finish();
    res.audio_frames = sink.frames_pulled();
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio::AudioFn,
        frame::{Frame, Sprite},
        input::Input,
    };

    struct TestApp {
        w: u32,
        h: u32,
        pixels: Vec<u8>,
        palette: [[u8; 3]; 256],
        seen_clicks: Vec<(i32, i32, bool)>,
        seen_keys: Vec<u8>,
        customs: Vec<(String, String)>,
        switch_res_at_tick: Option<u64>,
        tick_count: u64,
        /// `wait:N` holds the script until `tick_count` reaches N.
        hold_until: u64,
        /// The tick (`tick_count`) at which each custom command ran.
        custom_ticks: Vec<u64>,
    }

    impl TestApp {
        fn new() -> TestApp {
            let mut palette = [[0u8; 3]; 256];
            palette[1] = [20, 140, 220];
            TestApp {
                w: 800,
                h: 600,
                pixels: vec![1u8; 800 * 600],
                palette,
                seen_clicks: Vec::new(),
                seen_keys: Vec::new(),
                customs: Vec::new(),
                switch_res_at_tick: None,
                tick_count: 0,
                hold_until: 0,
                custom_ticks: Vec::new(),
            }
        }
    }

    impl App for TestApp {
        fn tick(&mut self, input: &Input, win: &mut Window) -> bool {
            self.tick_count += 1;
            if Some(self.tick_count) == self.switch_res_at_tick {
                self.w = 640;
                self.h = 480;
                self.pixels = vec![1u8; 640 * 480];
            }
            for ev in &input.mouse_events {
                if ev.down {
                    self.seen_clicks.push((ev.x, ev.y, ev.double_click));
                }
            }
            for ev in &input.key_events {
                if ev.down
                    && let Some(vk) = ev.vk
                {
                    self.seen_keys.push(vk);
                }
            }
            if input.quit_requested {
                win.request_quit();
                return false;
            }
            true
        }

        fn frame(&mut self) -> Option<Frame<'_>> {
            static CUR: [u8; 4] = [255, 255, 255, 255];
            Some(Frame {
                pixels: &self.pixels,
                w: self.w,
                h: self.h,
                palette: &self.palette,
                cursor: Some(Sprite { rgba: &CUR, w: 1, h: 1, x: 5, y: 5 }),
            })
        }

        fn custom_command(&mut self, cmd: &str, arg: &str) -> bool {
            self.customs.push((cmd.to_string(), arg.to_string()));
            self.custom_ticks.push(self.tick_count);
            if cmd == "wait" {
                self.hold_until = arg.parse().unwrap();
            }
            true
        }

        fn script_hold(&mut self) -> bool {
            self.tick_count < self.hold_until
        }
    }

    /// A wait holds the script's clock, not the simulation: what follows keeps its distance from
    /// the end of the wait, the steps of the wait's own tick included.
    #[test]
    fn a_held_script_shifts_the_steps_after_the_wait() {
        let cfg = HeadlessConfig {
            max_ticks: Some(30),
            script: parse_script("1t:dbg:a; 2t:wait:10; 2t:dbg:b; 5t:dbg:c; 7t:quit", 30.0),
            ..HeadlessConfig::default()
        };
        let mut app = TestApp::new();
        let res = run_headless(&mut app, cfg, None);
        // `b` runs once the app has ticked 10 times, `c` three ticks later, quit two after that.
        assert_eq!(app.custom_ticks, vec![1, 2, 10, 13]);
        assert_eq!(res.ticks, 15);
    }

    #[test]
    fn parse_script_supports_ticks_and_seconds_and_generates_releases() {
        let steps = parse_script("2t:move:10,20; t4:click:30,40; 0.5:key:13; 1.0:dbg:res all 5; 2.0:quit", 20.0);
        assert_eq!(steps[0], ScriptStep { tick: 2, action: ScriptAction::Move(10, 20) });
        assert_eq!(steps[1], ScriptStep { tick: 4, action: ScriptAction::Click(30, 40) });
        assert_eq!(steps[2], ScriptStep { tick: 9, action: ScriptAction::MouseUp { right: false, x: 30, y: 40 } });
        assert_eq!(steps[3], ScriptStep { tick: 10, action: ScriptAction::Key(13) });
        assert_eq!(steps[4], ScriptStep { tick: 14, action: ScriptAction::KeyUp(13) });
        assert_eq!(
            steps[5],
            ScriptStep { tick: 20, action: ScriptAction::Custom { cmd: "dbg".into(), arg: "res all 5".into() } }
        );
        assert_eq!(steps[6], ScriptStep { tick: 40, action: ScriptAction::Quit });
    }

    #[test]
    fn headless_runs_scripted_ticks_screenshots_resolution_change_and_wav() {
        let dir = std::env::temp_dir().join(format!("rl-platform-headless-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shot1 = dir.join("shot1.png");
        let shot2 = dir.join("shot2.png");
        let wav = dir.join("audio.wav");

        let spec = format!(
            "0t:click:900,700; 1t:click:900,700; 2t:dclick:10,20; 3t:key:27; 4t:dbg:hello; 6t:shot:{}; 10t:quit",
            shot1.display()
        );
        let cfg = HeadlessConfig {
            fps: 30.0,
            max_ticks: Some(20),
            final_shot: Some(shot2.clone()),
            audio: AudioOutput::Wav(wav.clone()),
            script: parse_script(&spec, 30.0),
            pace_realtime: false,
        };
        let mut app = TestApp::new();
        app.switch_res_at_tick = Some(5);

        let audio_src = Box::new(AudioFn::new(44_100, |out| out.fill(100)));
        let res = run_headless(&mut app, cfg, Some(audio_src));

        assert_eq!(res.ticks, 10);
        assert_eq!(res.shots_written, 2);
        assert_eq!(res.audio_frames, 1470 * 10);
        // Two quick scripted clicks stay single clicks; only `dclick` is a double click.
        assert_eq!(app.seen_clicks, vec![(799, 599, false), (799, 599, false), (10, 20, true)]);
        assert_eq!(app.seen_keys, vec![27]);
        assert_eq!(app.customs, vec![("dbg".into(), "hello".into())]);

        let dec1 = png::Decoder::new(std::fs::File::open(&shot1).unwrap()).read_info().unwrap();
        assert_eq!((dec1.info().width, dec1.info().height), (640, 480));
        let dec2 = png::Decoder::new(std::fs::File::open(&shot2).unwrap()).read_info().unwrap();
        assert_eq!((dec2.info().width, dec2.info().height), (640, 480));
        let wav_bytes = std::fs::read(&wav).unwrap();
        assert_eq!(&wav_bytes[0..4], b"RIFF");
        assert_eq!(wav_bytes.len(), 44 + (1470 * 10 * 4));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_script_reads_every_command_and_tick_form() {
        let spec = "T3:rclick:1,2; 4T:dclick:3,4; 1t:up:5,6; 2t:dup:7,8; 5t:rup:9,1; 6t:keyup:65; 7t:shot: a.png ;\
                    8t:move:bad; 9t:key:x; -1:quit; nan:quit; x:quit; 12t; 13t:find";
        let got: Vec<_> = parse_script(spec, 10.0).into_iter().map(|s| (s.tick, s.action)).collect();
        let up = |right, x, y| ScriptAction::MouseUp { right, x, y };
        assert_eq!(
            got,
            [
                (1, up(false, 5, 6)),
                (2, up(false, 7, 8)),
                (3, ScriptAction::RightClick(1, 2)),
                (4, ScriptAction::DoubleClick(3, 4)),
                (5, up(true, 9, 1)),
                // The releases come after the steps of the same tick; click holds 3 ticks at
                // 10 fps (2.5 rounded), a key 2.
                (6, ScriptAction::KeyUp(65)),
                (6, up(true, 1, 2)),
                (7, ScriptAction::Shot("a.png".into())),
                (7, up(false, 3, 4)),
                (8, ScriptAction::Move(0, 0)),
                (9, ScriptAction::Key(0)),
                (11, ScriptAction::KeyUp(0)),
                (13, ScriptAction::Custom { cmd: "find".into(), arg: String::new() }),
            ]
        );
        // A rate under 1 tick per second is taken as 1.
        assert_eq!(parse_script("2:click:0,0", 0.1)[0].tick, 2);
        assert_eq!(parse_script("2:click:0,0", 0.1)[1].tick, 3);
    }

    /// Shows a movie, or nothing, and records what reaches it.
    #[derive(Default)]
    struct Bare {
        movie: Option<Vec<u8>>,
        inputs: Vec<Input>,
        shots: Vec<(PathBuf, u32, u32)>,
        takes_moves: bool,
        taken: Vec<ScriptAction>,
        offered: u32,
        stop_on_custom: bool,
    }

    impl App for Bare {
        fn tick(&mut self, input: &Input, _win: &mut Window) -> bool {
            self.inputs.push(input.clone());
            true
        }
        fn frame(&mut self) -> Option<Frame<'_>> {
            None
        }
        fn movie_frame(&mut self) -> Option<crate::frame::RgbFrame<'_>> {
            self.movie.as_deref().map(|rgb| crate::frame::RgbFrame { rgb, w: 4, h: 2 })
        }
        fn script_input(&mut self, action: &ScriptAction) -> bool {
            self.offered += 1;
            let take = self.takes_moves && matches!(action, ScriptAction::Move(..));
            if take {
                self.taken.push(action.clone());
            }
            take
        }
        fn shot_written(&mut self, path: &std::path::Path, w: u32, h: u32) {
            self.shots.push((path.to_owned(), w, h));
        }
        fn custom_command(&mut self, _cmd: &str, _arg: &str) -> bool {
            !self.stop_on_custom
        }
    }

    fn config(script: &str, max_ticks: u64) -> HeadlessConfig {
        HeadlessConfig { max_ticks: Some(max_ticks), script: parse_script(script, 30.0), ..Default::default() }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rl-platform-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scripted_input_reaches_the_tick_unless_the_app_takes_it() {
        let mut app = Bare::default();
        run_headless(&mut app, config("0t:move:5,6; 1t:rclick:7,8; 2t:rup:7,8; 3t:key:65; 4t:keyup:65", 20), None);
        assert_eq!(app.inputs[0].mouse, (5, 6));
        assert_eq!(app.inputs[1].mouse_buttons, [false, true, false]);
        assert!(app.inputs[1].mouse_events[0].down);
        assert_eq!(app.inputs[2].mouse_buttons, [false; 3]);
        assert!(!app.inputs[2].mouse_events[0].down);
        assert_eq!(app.inputs[3].key_events[0].vk, Some(65));
        assert!(app.inputs[3].keys[65]);
        assert!(!app.inputs[4].keys[65]);

        // Shots, quits and custom commands are not input: they are not offered.
        let mut app = Bare { takes_moves: true, ..Default::default() };
        run_headless(&mut app, config("0t:move:5,6; 0t:shot:; 0t:dbg; 1t:quit", 20), None);
        assert_eq!((app.offered, app.taken), (1, vec![ScriptAction::Move(5, 6)]));
        assert_eq!(app.inputs[0].mouse, (0, 0));
    }

    #[test]
    fn a_command_that_returns_false_ends_the_run_at_once() {
        let mut app = Bare { stop_on_custom: true, ..Default::default() };
        let res = run_headless(&mut app, config("2t:dbg", 20), None);
        assert_eq!((res.ticks, app.inputs.len()), (2, 2));
    }

    #[test]
    fn a_movie_is_counted_and_shot() {
        let dir = temp_dir("movie");
        let shot = dir.join("sub").join("m.png");
        let mut app = Bare { movie: Some((0..24).collect()), ..Default::default() };
        let res = run_headless(&mut app, config(&format!("1t:shot:{}", shot.display()), 3), None);
        assert_eq!((res.frames_rendered, res.shots_written, res.missing_final_frame), (3, 1, false));
        assert_eq!(app.shots, [(shot.clone(), 4, 2)]);
        let mut reader = png::Decoder::new(std::fs::File::open(&shot).unwrap()).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels, (0..24).collect::<Vec<u8>>());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn shots_that_cannot_be_written_are_not_counted() {
        let dir = temp_dir("noshot");
        let shot = dir.join("s.png");
        let spec = format!("0t:shot:{}; 0t:shot:", shot.display());
        // Nothing to show.
        let cfg = HeadlessConfig { final_shot: Some(dir.join("f.png")), ..config(&spec, 2) };
        let mut app = Bare::default();
        let res = run_headless(&mut app, cfg, None);
        assert_eq!((res.frames_rendered, res.shots_written, res.missing_final_frame), (0, 0, true));
        assert!(!shot.exists() && !dir.join("f.png").exists());
        // A directory is in the way: an error, not a missing frame.
        let cfg = HeadlessConfig { final_shot: Some(dir.clone()), ..config(&format!("0t:shot:{}", dir.display()), 2) };
        let mut app = Bare { movie: Some(vec![0; 24]), ..Default::default() };
        let res = run_headless(&mut app, cfg, None);
        assert_eq!((res.ticks, res.shots_written, res.missing_final_frame), (2, 0, false));
        assert!(app.shots.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unwritable_wav_is_replaced_by_discarding() {
        let dir = temp_dir("nowav");
        let cfg = HeadlessConfig { audio: AudioOutput::Wav(dir.clone()), ..config("", 3) };
        let res = run_headless(&mut Bare::default(), cfg, None);
        assert_eq!((res.ticks, res.audio_frames), (3, 1470 * 3));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn realtime_pacing_waits_between_ticks() {
        let cfg = HeadlessConfig { fps: 100.0, pace_realtime: true, ..config("", 6) };
        let start = Instant::now();
        assert_eq!(run_headless(&mut Bare::default(), cfg, None).ticks, 6);
        // Five waits of 10 ms at least (the last tick ends the run after its wait, or before).
        assert!(start.elapsed() >= std::time::Duration::from_millis(45), "{:?}", start.elapsed());
    }
}
