//! Rising Lands. For now this runs RISING.EXE on a software x86 CPU (`rl-hybrid`) with host-provided
//! Windows and DirectX; ported functions replace the original ones as the port advances.

mod frontend;
mod options;
mod overlay;

use rl_hybrid::core::{Core, Driver};
use rl_hybrid::{audio, com, flat, input, lockstep, machine, video};
use rl_platform::{App, AudioSource, Frame, Input, MouseButton, RgbFrame, ScriptAction, ScriptStep, Window};

use std::{
    collections::VecDeque,
    env,
    path::{Path, PathBuf},
    process::ExitCode,
};

fn xy(arg: &str) -> (i32, i32) {
    let (x, y) = arg.split_once(',').unwrap_or(("0", "0"));
    (x.trim().parse().unwrap_or(0), y.trim().parse().unwrap_or(0))
}

fn run_custom_command(m: &mut dyn Driver, cmd: &str, arg: &str) -> bool {
    match cmd {
        // Debug: hex dump of guest memory, arg `addr:len` (hex).
        "mem" => {
            if let Some((a, l)) = arg.split_once(':') {
                let (a, l) = (u32::from_str_radix(a, 16).unwrap_or(0), usize::from_str_radix(l, 16).unwrap_or(0));
                eprintln!("[mem {a:x}] {:02x?}", machine::rd_bytes(m.core(), a, l));
            }
        }
        // Debug: list the building table (index, +1, +2, +8, +0x72, +0x7c, +0xab).
        "bld" => {
            let c = m.core();
            let base = machine::rd32(c, 0x4e19a0);
            eprintln!("[bld] base={base:#x} blds={:#x}", machine::rd32(c, 0x4e19a4));
            for i in 0..800u32 {
                let b = machine::rd_bytes(c, base + i * 0x114, 0x114);
                if b[2] != 0 {
                    if i == 0 {
                        eprintln!("[bld0] {:02x?}", b);
                    }
                    eprintln!(
                        "[bld] {i} own={} t1={:#x} t2={:#x} p8={} n0a={} cap0c={} list={:?} n70={} f72={:#x} p7c={} fab={:#x} p7e={}",
                        b[0],
                        b[1],
                        b[2],
                        u16::from_le_bytes([b[8], b[9]]),
                        u16::from_le_bytes([b[0xa], b[0xb]]),
                        u16::from_le_bytes([b[0xc], b[0xd]]),
                        (0..4).map(|k| u16::from_le_bytes([b[0x10 + 2 * k], b[0x11 + 2 * k]])).collect::<Vec<_>>(),
                        u16::from_le_bytes([b[0x70], b[0x71]]),
                        b[0x72],
                        u16::from_le_bytes([b[0x7c], b[0x7d]]),
                        b[0xab],
                        u16::from_le_bytes([b[0x7e], b[0x7f]])
                    );
                }
            }
        }
        // Debug: `find a,b` lists guest addresses holding the u16/u32 value `a` with `b` within the next 16 bytes (decimal).
        "find" => {
            let (a, b) = xy(arg);
            for r in &m.core().ram {
                let (lo, buf) = (r.base() as u64, machine::rd_bytes(m.core(), r.base(), r.len() as usize));
                for w in [2usize, 4] {
                    let g = |i: usize| (0..w).fold(0i64, |v, k| v | (buf[i + k] as i64) << (8 * k));
                    for i in (0..buf.len().saturating_sub(24)).step_by(w) {
                        if g(i) == a as i64 && (w..=16).step_by(w).any(|d| g(i + d) == b as i64) {
                            eprintln!("[find] u{} at {:#x}", w * 8, lo + i as u64);
                        }
                    }
                }
            }
        }
        // Debug console command (see debug.rs).
        "dbg" => eprintln!("[dbg] {}", m.console(arg)),
        other => eprintln!("script: unknown command {other}"),
    }
    true
}

fn apply_script_action(m: &mut dyn Driver, action: &ScriptAction) -> bool {
    match action {
        ScriptAction::Move(x, y) => {
            if env::var_os("RL_LOG_MOVE").is_some() {
                eprintln!("[move] {x},{y}");
            }
            input::inject_mouse(m.core_mut(), *x, *y, None);
        }
        ScriptAction::Click(x, y) => {
            input::inject_mouse(m.core_mut(), *x, *y, None);
            input::inject_mouse_msg(m.core_mut(), *x, *y, Some((false, true)), false);
        }
        ScriptAction::RightClick(x, y) => {
            input::inject_mouse(m.core_mut(), *x, *y, None);
            input::inject_mouse_msg(m.core_mut(), *x, *y, Some((true, true)), false);
        }
        ScriptAction::DoubleClick(x, y) => {
            input::inject_mouse(m.core_mut(), *x, *y, None);
            input::inject_mouse_msg(m.core_mut(), *x, *y, Some((false, true)), true);
        }
        ScriptAction::MouseUp { right, x, y } => {
            input::inject_mouse(m.core_mut(), *x, *y, Some((*right, false)));
        }
        ScriptAction::Key(vk) => input::inject_key(m.core_mut(), *vk, true),
        ScriptAction::KeyUp(vk) => input::inject_key(m.core_mut(), *vk, false),
        ScriptAction::Shot(path) => dump(m.core(), Some(&path.to_string_lossy())),
        ScriptAction::Quit => return false,
        ScriptAction::Custom { cmd, arg } => return run_custom_command(m, cmd, arg),
    }
    true
}

/// The Windows-1252 byte for `c`, which is what the game's ANSI `WM_CHAR` carries.
fn cp1252(c: char) -> Option<u8> {
    // Bytes 0x80-0x9f; U+FFFD marks the five the code page leaves undefined.
    const HIGH: &str = "\u{20ac}\u{fffd}\u{201a}\u{192}\u{201e}\u{2026}\u{2020}\u{2021}\u{2c6}\u{2030}\u{160}\u{2039}\u{152}\u{fffd}\u{17d}\u{fffd}\
                        \u{fffd}\u{2018}\u{2019}\u{201c}\u{201d}\u{2022}\u{2013}\u{2014}\u{2dc}\u{2122}\u{161}\u{203a}\u{153}\u{fffd}\u{17e}\u{178}";
    match u32::from(c) {
        n @ (0..=0x7f | 0xa0..=0xff) => Some(n as u8),
        0xfffd => None,
        _ => HIGH.chars().position(|h| h == c).map(|i| 0x80 + i as u8),
    }
}

struct MixerAudio {
    mixer: audio::Shared,
    /// `RL_AUDIO_HASH` (headless runs only).
    hash: Option<rl_hybrid::audio_hash::AudioHash>,
}

impl AudioSource for MixerAudio {
    fn sample_rate(&self) -> u32 {
        audio::OUT_RATE
    }

    fn mix_i16(&mut self, out: &mut [i16]) {
        match self.mixer.lock() {
            Ok(mut m) => m.mix(out),
            Err(_) => out.fill(0),
        }
        if let Some(h) = self.hash.as_mut() {
            h.note(out);
        }
    }
}

struct HybridApp {
    m: Box<dyn Driver>,
    tick_count: u64,
    auto: VecDeque<ScriptStep>,
    auto_t0_tick: Option<u64>,
    activated: bool,
    prev_keys: [bool; 256],
    prev_buttons: [bool; 3],
    frame_buf: Option<com::IndexedSnapshot>,
    frame_seq: u64,
    exit_code: ExitCode,
    guest_exited: bool,
    failed: bool,
    /// The host keys, prompts and pointer of a windowed run (`None` headless).
    fe: Option<frontend::Frontend>,
    /// `RL_SECS` in a windowed run: when to stop, by the wall clock.
    deadline: Option<std::time::Instant>,
    /// A headless script's `wait:` ([`rl_hybrid::mp::Wait`]), until it is met.
    wait: Option<rl_hybrid::mp::Wait>,
    /// The answer of `script_hold` for a tick (`tick_count`): asked again after each custom
    /// command of the tick, it must not move a step clock on.
    hold_of_tick: Option<(u64, bool)>,
}

impl HybridApp {
    fn new(m: Box<dyn Driver>, auto: VecDeque<ScriptStep>) -> HybridApp {
        HybridApp {
            m,
            tick_count: 0,
            auto,
            auto_t0_tick: None,
            activated: false,
            prev_keys: [false; 256],
            prev_buttons: [false; 3],
            frame_buf: None,
            frame_seq: 0,
            exit_code: ExitCode::SUCCESS,
            guest_exited: false,
            failed: false,
            fe: None,
            deadline: None,
            wait: None,
            hold_of_tick: None,
        }
    }

    fn feed_input(&mut self, input: &Input) {
        let c = self.m.core_mut();
        if !self.activated && !c.win.windows.is_empty() {
            self.activated = true;
            input::activate(c);
        }
        if input.focus_gained {
            input::post(c, input::WM_SETFOCUS, 0, 0);
        }
        if input.mouse_moved && input.mouse_events.is_empty() {
            c.cursor = input.mouse;
            let lp = ((input.mouse.1 as u32) << 16) | (input.mouse.0 as u32 & 0xffff);
            input::post(c, input::WM_MOUSEMOVE, 0, lp);
        }
        for ev in &input.mouse_events {
            c.cursor = (ev.x, ev.y);
            let lp = ((ev.y as u32) << 16) | (ev.x as u32 & 0xffff);
            let msg = match (ev.button, ev.down, ev.double_click) {
                (MouseButton::Left, true, true) => input::WM_LBUTTONDBLCLK,
                (MouseButton::Left, true, false) => input::WM_LBUTTONDOWN,
                (MouseButton::Left, false, _) => input::WM_LBUTTONUP,
                (MouseButton::Right, true, _) => input::WM_RBUTTONDOWN,
                (MouseButton::Right, false, _) => input::WM_RBUTTONUP,
                (MouseButton::Middle, true, _) => input::WM_MBUTTONDOWN,
                (MouseButton::Middle, false, _) => input::WM_MBUTTONUP,
            };
            input::post(c, msg, 0, lp);
        }
        for (idx, btn) in [MouseButton::Left, MouseButton::Right, MouseButton::Middle].into_iter().enumerate() {
            if input.mouse_buttons[idx] != self.prev_buttons[idx] {
                c.keys[btn.vk() as usize] = input.mouse_buttons[idx];
                self.prev_buttons[idx] = input.mouse_buttons[idx];
            }
        }
        for ev in &input.key_events {
            if let Some(vk) = ev.vk {
                c.keys[vk as usize] = ev.down;
                if !(ev.repeat && !ev.down) {
                    input::post(
                        c,
                        if ev.down { input::WM_KEYDOWN } else { input::WM_KEYUP },
                        vk as u32,
                        if ev.down { 1 } else { 0xc000_0001 },
                    );
                }
                if ev.down && matches!(vk, 0x0d | 0x1b | 0x08 | 0x09) {
                    input::post(c, input::WM_CHAR, vk as u32, 1);
                }
            }
        }
        for vk in 0..256 {
            if input.keys[vk] != self.prev_keys[vk] {
                c.keys[vk] = input.keys[vk];
                self.prev_keys[vk] = input.keys[vk];
            }
        }
        for ch in input.text.chars().filter_map(cp1252) {
            input::post(c, input::WM_CHAR, ch.into(), 1);
        }
    }
}

impl App for HybridApp {
    fn tick(&mut self, input: &Input, win: &mut Window) -> bool {
        let replaying = lockstep::replaying(self.m.core());
        if let Some(fe) = self.fe.as_mut() {
            if !replaying {
                let filtered = fe.filter(self.m.as_mut(), input, win);
                self.feed_input(&filtered);
            }
            win.set_speed(self.m.core().speed);
        } else if !replaying {
            self.feed_input(input);
        }
        if input.quit_requested {
            win.request_quit();
            return false;
        }
        if self.deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            print_top_calls(self.m.core());
            return false;
        }
        if !self.auto.is_empty() {
            if self.auto_t0_tick.is_none() && self.m.core().com.ddraw.frames_presented > 60 {
                self.auto_t0_tick = Some(self.tick_count);
            }
            if let Some(t0) = self.auto_t0_tick {
                let elapsed = self.tick_count - t0;
                while self.auto.front().is_some_and(|s| s.tick <= elapsed) {
                    let st = self.auto.pop_front().unwrap();
                    if !apply_script_action(self.m.as_mut(), &st.action) {
                        win.request_quit();
                        return false;
                    }
                }
            }
        }
        video_tick(self.m.core_mut());
        if let Some(h) = self.m.core_mut().ui.submitted_host.take() {
            let _ = std::fs::create_dir_all(userdir());
            let _ = std::fs::write(userdir().join("lasthost.txt"), &h);
            self.m.core_mut().com.dplay.net.add_host(&h);
        }

        const MAX_STEPS_PER_TICK: usize = 256;
        for _ in 0..MAX_STEPS_PER_TICK {
            self.m.core_mut().yielded_idle = false;
            match self.m.step() {
                Ok(Some(code)) => {
                    eprintln!("guest exited with {code}");
                    self.guest_exited = true;
                    self.exit_code = ExitCode::SUCCESS;
                    return false;
                }
                Ok(None) => {
                    if lockstep::finished(self.m.core()) {
                        self.exit_code = ExitCode::SUCCESS;
                        return false;
                    }
                    if self.m.core().yielded_idle {
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    self.failed = true;
                    self.exit_code = ExitCode::FAILURE;
                    return false;
                }
            }
        }
        self.tick_count += 1;
        true
    }

    fn frame(&mut self) -> Option<Frame<'_>> {
        let n = self.m.core().com.ddraw.frames_presented;
        if self.frame_buf.is_none() || n != self.frame_seq {
            self.frame_buf = com::snapshot_indexed(self.m.core());
            self.frame_seq = n;
        }
        let s = self.frame_buf.as_ref()?;
        let cursor = match self.fe.as_mut() {
            Some(fe) => {
                fe.ingame = frontend::looks_ingame(s.w, s.h, &s.pixels, &s.palette);
                fe.overlay(self.m.as_ref(), s.w, s.h)
            }
            None => None,
        };
        Some(Frame { pixels: &s.pixels, w: s.w, h: s.h, palette: &s.palette, cursor })
    }

    fn movie_frame(&mut self) -> Option<RgbFrame<'_>> {
        let v = self.m.core().objects.movies.playing.as_ref()?;
        Some(RgbFrame { rgb: &v.dec.rgb, w: v.avi.width as u32, h: v.avi.height as u32 })
    }

    /// Scripted input goes straight to the guest's message queue: each action in script order, a
    /// `WM_MOUSEMOVE` before every button press, and double clicks only for `dclick`.
    fn script_input(&mut self, action: &ScriptAction) -> bool {
        apply_script_action(self.m.as_mut(), action);
        true
    }

    fn shot_written(&mut self, path: &Path, w: u32, h: u32) {
        log_shot(self.m.core(), path, w, h);
    }

    fn custom_command(&mut self, cmd: &str, arg: &str) -> bool {
        if cmd == "wait" {
            match rl_hybrid::mp::Wait::parse(arg) {
                Ok(w) => {
                    self.wait = Some(w);
                    self.hold_of_tick = None;
                }
                Err(e) => {
                    eprintln!("{e}");
                    return false;
                }
            }
            return true;
        }
        run_custom_command(self.m.as_mut(), cmd, arg)
    }

    fn script_hold(&mut self) -> bool {
        if let Some((t, held)) = self.hold_of_tick
            && t == self.tick_count
        {
            return held;
        }
        let held = self.hold_now();
        self.hold_of_tick = Some((self.tick_count, held));
        held
    }
}

impl HybridApp {
    /// Whether the script's wait holds this tick (a step clock moves on when it does not).
    fn hold_now(&mut self) -> bool {
        let Some(w) = self.wait.as_mut() else { return false };
        let held = w.holds(self.m.core());
        if !held && !matches!(w, rl_hybrid::mp::Wait::Steps(_)) {
            eprintln!("[wait] {:?} met at tick {}", self.wait.take().unwrap(), self.tick_count);
        }
        held
    }
}

/// Where saved games and other writable files live.
fn userdir() -> PathBuf {
    if let Some(d) = env::var_os("RL_USERDIR") {
        return PathBuf::from(d);
    }
    let home = |rel: &str| env::var_os("HOME").map(|h| PathBuf::from(h).join(rel));
    let base = if cfg!(windows) {
        env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home("Library/Application Support")
    } else {
        env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home(".local/share"))
    };
    base.unwrap_or_else(|| PathBuf::from(".")).join("rising-lands")
}

/// Debug helper: `rising-lands --avi movie.avi out_prefix first count` writes decoded frames as PNGs.
fn dump_avi(args: &[String]) -> ExitCode {
    let bytes = std::fs::read(&args[1]).expect("read avi");
    let avi = video::Avi::parse(&bytes).expect("parse avi");
    eprintln!(
        "{}x{} {} frames rate {:?} audio {} samples {}ch {}Hz",
        avi.width,
        avi.height,
        avi.frames.len(),
        avi.rate,
        avi.audio.len(),
        avi.channels,
        avi.sample_rate
    );
    let (first, count): (usize, usize) = (args[3].parse().unwrap_or(0), args[4].parse().unwrap_or(1));
    let mut dec = video::Cinepak::new(avi.width, avi.height);
    for (i, f) in avi.frames.iter().enumerate().take(first + count) {
        dec.decode(f).expect("decode");
        if i >= first {
            let file = std::fs::File::create(format!("{}{i:04}.png", args[2])).expect("png");
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), avi.width as u32, avi.height as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().and_then(|mut w| w.write_image_data(&dec.rgb)).expect("write");
        }
    }
    ExitCode::SUCCESS
}

/// Main menu (PT-BR release): single player, new game, then OK on the mission 1 briefing. For another
/// mission the campaign counter is set while the briefing shows, and the game loads that map instead.
fn new_game_script(mission: Option<u32>, fps: f64) -> VecDeque<ScriptStep> {
    let mut script = String::from("3.5:move:400,296;4:click:400,296;5.5:move:400,296;6:click:400,296");
    if let Some(n) = mission.filter(|&n| n > 1) {
        script += &format!(";7.5:dbg:poke 496fe4 {n} 1");
    }
    script += ";9:move:318,528;9.5:click:318,528";
    rl_platform::parse_script(&script, fps).into()
}

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().skip(1).collect();
    // Prototyping flags: `--skip-intro` drops the movies, `--new-game` clicks through the menus into mission 1.
    let skip_intro = args.iter().any(|a| a == "--skip-intro" || a == "--new-game");
    // `--mission N` / `--map WORLD/MONDE05.ETA`: like `--new-game`, then jump to mission N.
    let mission: Option<u32> = args.iter().position(|a| a == "--mission" || a == "--map").and_then(|i| {
        let digits: String = args
            .get(i + 1)?
            .rsplit(['/', '\\'])
            .next()?
            .to_ascii_lowercase()
            .trim_start_matches("monde")
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok().filter(|n| (1..=25).contains(n))
    });
    let skip_intro = skip_intro || mission.is_some();
    let new_game = args.iter().any(|a| a == "--new-game") || mission.is_some();
    if let Some(i) = args.iter().position(|a| a == "--mission" || a == "--map") {
        args.drain(i..(i + 2).min(args.len()));
    }
    // `--backend emu|flat` (default `RL_BACKEND`, else emu): the machine the game runs on.
    let mut backend = env::var("RL_BACKEND").ok().filter(|b| !b.is_empty()).unwrap_or_else(|| "emu".into());
    if let Some(i) = args.iter().position(|a| a == "--backend") {
        if let Some(b) = args.get(i + 1) {
            backend = b.clone();
        }
        args.drain(i..(i + 2).min(args.len()));
    }
    args.retain(|a| !a.starts_with("--") || a == "--avi");
    if args.first().map(String::as_str) == Some("--avi") && args.len() >= 5 {
        return dump_avi(&args);
    }
    // Default layout: the folder the disc was extracted to (see `rl-tool disc`).
    let disc =
        PathBuf::from(args.get(1).cloned().or_else(|| env::var("RL_DISC").ok()).unwrap_or_else(|| "original".into()));
    let install = PathBuf::from(
        args.first()
            .cloned()
            .or_else(|| env::var("RL_INSTALL").or_else(|_| env::var("RL_GAME")).ok())
            .unwrap_or_else(|| disc.join("INSTALHD").to_string_lossy().into_owned()),
    );
    if !install.join("RISING.EXE").exists() {
        eprintln!(
            "usage: rising-lands [<INSTALHD dir> [<disc root dir>]]\n\nCannot find RISING.EXE in {}.\nExtract your disc first: rl-tool disc <image.bin> original",
            install.display()
        );
        return ExitCode::from(2);
    }
    let exe = install.join("RISING.EXE");
    let made: Result<Box<dyn Driver>, Box<dyn std::error::Error>> = match backend.as_str() {
        "emu" => machine::Machine::new(&exe, &install, &disc, &userdir()).map(|m| Box::new(m) as Box<dyn Driver>),
        "flat" => flat::FlatMachine::new(&exe, &install, &disc, &userdir()).map(|m| Box::new(m) as Box<dyn Driver>),
        other => Err(format!("unknown backend `{other}` (emu or flat)").into()),
    };
    let mut m = match made {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Ok(h) = std::fs::read_to_string(userdir().join("lasthost.txt")) {
        m.core_mut().ui.last_host = h.trim().to_string();
    }
    if let Ok(t) = std::fs::read_to_string(userdir().join(options::FILE)) {
        m.core().mixer.lock().unwrap().volumes = audio::Volumes::parse(&t);
    }
    // A replay runs with the recording's `--skip-intro` setting.
    let replay_skip = m.core().lockstep.as_ref().and_then(|l| l.replay_skip_movies);
    m.core_mut().objects.movies.skip = replay_skip.unwrap_or(skip_intro);

    let run_cfg = rl_platform::RunConfig::from_env();
    if run_cfg.headless || env::var_os("RL_TICKS").is_some() {
        // Headless runs use rl-platform's fixed-tick loop rather than win32::pace_frame sleeps.
        m.core_mut().frame_interval = std::time::Duration::ZERO;
        let auto = if new_game { new_game_script(mission, run_cfg.headless_config.fps) } else { VecDeque::new() };
        let mixer = m.core().mixer.clone();
        let has_limit = run_cfg.headless_config.max_ticks.is_some();
        let hash = match rl_hybrid::audio_hash::AudioHash::from_env() {
            Ok(h) => h,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        };
        let mut app = HybridApp::new(m, auto);
        let audio = MixerAudio { mixer, hash };
        let _res = rl_platform::run_headless(&mut app, run_cfg.headless_config, Some(Box::new(audio)));
        if has_limit && !app.guest_exited && !app.failed {
            print_top_calls(app.m.core());
        }
        lockstep::finish(app.m.core_mut());
        app.m.finish();
        return app.exit_code;
    }

    // Windowed: rl-platform's winit loop paces the ticks (`RL_FPS`, F1-F3, Ctrl +/-), the mixer
    // plays through its cpal device, and the frontend handles the host keys and overlays.
    m.core_mut().frame_interval = std::time::Duration::ZERO;
    let fps = run_cfg.headless_config.fps;
    let auto = if new_game { new_game_script(mission, fps) } else { VecDeque::new() };
    let prefs =
        std::fs::read_to_string(userdir().join(options::FILE)).map(|t| options::Prefs::parse(&t)).unwrap_or_default();
    let mixer = m.core().mixer.clone();
    let mut app = HybridApp::new(m, auto);
    app.fe = Some(frontend::Frontend::new(mixer.clone(), prefs));
    // `RL_SECS` on its own ends a windowed run after that many wall-clock seconds.
    app.deadline = env::var("RL_SECS")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(|s| std::time::Instant::now() + std::time::Duration::from_secs_f64(s));
    let res = rl_platform::run_windowed(
        &mut app,
        run_cfg.window,
        fps,
        None,
        Some(Box::new(MixerAudio { mixer, hash: None })),
    );
    lockstep::finish(app.m.core_mut());
    app.m.finish();
    if let Err(e) = res {
        eprintln!("error: cannot open a window ({e}); set RL_HEADLESS=1 to run without one");
        return ExitCode::FAILURE;
    }
    app.exit_code
}

fn log_shot(c: &Core, path: &Path, w: u32, h: u32) {
    let n = c.com.ddraw.frames_presented;
    eprintln!("wrote {} ({w}x{h}), {n} frames presented", path.display());
}

/// The most frequent Windows API calls, printed when a timed run ends.
fn print_top_calls(core: &Core) {
    let mut c: Vec<_> = core.api_counts.iter().map(|(k, v)| (*v, k.clone())).collect();
    c.sort();
    c.reverse();
    eprintln!("top calls: {:?}", &c[..c.len().min(12)]);
}

fn dump(c: &Core, shot: Option<&str>) {
    let Some(path) = shot.filter(|p| !p.is_empty()) else { return };
    let video = c.objects.movies.playing.as_ref().map(|v| {
        (
            v.avi.width as u32,
            v.avi.height as u32,
            v.dec.rgb.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect::<Vec<u8>>(),
        )
    });
    match video.or_else(|| com::snapshot(c)) {
        Some((w, h, rgba)) => {
            let f = std::fs::File::create(path).expect("create png");
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().and_then(|mut w| w.write_image_data(&rgba)).expect("write png");
            log_shot(c, Path::new(path), w, h);
        }
        None => eprintln!("no primary surface to dump"),
    }
}

/// Advances the movie that is playing, if any, and ends its audio when it is done.
fn video_tick(c: &mut Core) {
    let Some(v) = c.objects.movies.playing.as_mut() else { return };
    v.tick();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rl_hybrid::core::AsCore;
    use rl_hybrid::machine::testing::machine;

    #[test]
    fn coordinate_parsing_is_forgiving() {
        assert_eq!(xy("400, 296"), (400, 296));
        assert_eq!(xy("x,y"), (0, 0));
        assert_eq!(xy("12"), (0, 0));
        assert_eq!(xy("-5,7"), (-5, 7));
    }

    #[test]
    fn script_actions_drive_the_guest_input_queue() {
        let mut m = machine(&[0xeb, 0xfe], &[]);
        assert!(apply_script_action(&mut m, &ScriptAction::Move(10, 20)));
        assert_eq!(m.uc.get_data().cursor, (10, 20));
        assert!(apply_script_action(&mut m, &ScriptAction::Click(30, 40)));
        let msgs: Vec<_> = m.uc.get_data().msgs.iter().map(|x| x.message).collect();
        assert_eq!(msgs, [0x200, 0x200, 0x201]);
        assert!(m.uc.get_data().keys[1]);
        assert!(apply_script_action(&mut m, &ScriptAction::MouseUp { right: false, x: 30, y: 40 }));
        assert!(!m.uc.get_data().keys[1]);
        assert!(apply_script_action(&mut m, &ScriptAction::RightClick(1, 1)));
        assert!(m.uc.get_data().keys[2]);
        assert!(apply_script_action(&mut m, &ScriptAction::MouseUp { right: true, x: 1, y: 1 }));
        assert!(!m.uc.get_data().keys[2]);
        assert!(apply_script_action(&mut m, &ScriptAction::DoubleClick(1, 1)));
        assert_eq!(m.uc.get_data().msgs.back().unwrap().message, 0x203);
        m.uc.get_data_mut().msgs.clear();
        assert!(apply_script_action(&mut m, &ScriptAction::Key(27)));
        assert!(apply_script_action(&mut m, &ScriptAction::KeyUp(27)));
        let msgs: Vec<_> = m.uc.get_data().msgs.iter().map(|x| (x.message, x.wparam)).collect();
        assert_eq!(msgs, [(0x100, 27), (0x102, 27), (0x101, 27)]);
        assert!(!m.uc.get_data().keys[27]);
        // Diagnostics and the debug console run against guest memory.
        machine::wr_bytes(&mut m.uc, 0x40_3000, &[1, 2, 3, 4]);
        assert!(run_custom_command(&mut m, "mem", "403000:4"));
        machine::wr32(&mut m.uc, 0x4e19a0, 0x60_0000);
        machine::wr_bytes(&mut m.uc, 0x60_0000 + 0x114 * 3 + 2, &[7]);
        assert!(run_custom_command(&mut m, "bld", ""));
        assert!(run_custom_command(&mut m, "dbg", "poke 403010 77 1"));
        assert_eq!(machine::rd_bytes(&m.uc, 0x40_3010, 1), [77]);
        assert!(apply_script_action(&mut m, &ScriptAction::Shot(PathBuf::new())));
        assert!(run_custom_command(&mut m, "frobnicate", ""));
        assert!(!apply_script_action(&mut m, &ScriptAction::Quit));
    }

    #[test]
    fn hybrid_app_runs_headless_with_rl_platform() {
        // Poll PeekMessageA in a loop (like the game's message pump) so each tick yields cleanly.
        let slot = 0x40_2100u32.to_le_bytes();
        let code = [
            &[0x6a, 0x01, 0x6a, 0x00, 0x6a, 0x00, 0x6a, 0x00, 0x68, 0x00, 0x31, 0x40, 0x00, 0xff, 0x15][..],
            &slot,
            &[0xeb, 0xeb],
        ]
        .concat();
        let mut m = machine(&code, &["PeekMessageA"]);
        m.uc.get_data_mut().frame_interval = std::time::Duration::ZERO;
        let mut app = HybridApp::new(Box::new(m), VecDeque::new());
        let cfg = rl_platform::HeadlessConfig {
            fps: 30.0,
            max_ticks: Some(2),
            script: rl_platform::parse_script("0t:move:12,34;0t:key:65;1t:dbg:poke 403000 9 1", 30.0),
            ..Default::default()
        };
        let res = rl_platform::run_headless(&mut app, cfg, None);
        assert_eq!(res.ticks, 2);
        assert_eq!(app.m.core().cursor, (12, 34));
        assert_eq!(machine::rd_bytes(app.m.core(), 0x40_3000, 1), [9]);
    }

    #[test]
    fn headless_scripted_clicks_send_the_original_message_sequence() {
        // Poll PeekMessageA with PM_NOREMOVE, so the posted messages stay queued for inspection.
        let slot = 0x40_2100u32.to_le_bytes();
        let code = [
            &[0x6a, 0x00, 0x6a, 0x00, 0x6a, 0x00, 0x6a, 0x00, 0x68, 0x00, 0x31, 0x40, 0x00, 0xff, 0x15][..],
            &slot,
            &[0xeb, 0xeb],
        ]
        .concat();
        let mut m = machine(&code, &["PeekMessageA"]);
        m.uc.get_data_mut().frame_interval = std::time::Duration::ZERO;
        let mut app = HybridApp::new(Box::new(m), VecDeque::new());
        // Two quick clicks on one spot, a move sharing a tick with a release, and an explicit double click.
        let cfg = rl_platform::HeadlessConfig {
            max_ticks: Some(5),
            script: rl_platform::parse_script(
                "0t:click:30,40;1t:up:30,40;2t:click:31,41;3t:move:5,6;3t:up:31,41;4t:dclick:900,700",
                30.0,
            ),
            ..Default::default()
        };
        rl_platform::run_headless(&mut app, cfg, None);
        let lp = |x: u32, y: u32| (y << 16) | x;
        let msgs: Vec<_> = app.m.core().msgs.iter().map(|x| (x.message, x.lparam)).collect();
        assert_eq!(
            msgs,
            [
                (0x200, lp(30, 40)),
                (0x201, lp(30, 40)),
                (0x202, lp(30, 40)),
                (0x200, lp(31, 41)),
                (0x201, lp(31, 41)),
                (0x200, lp(5, 6)),
                (0x202, lp(31, 41)),
                (0x200, lp(900, 700)),
                (0x203, lp(900, 700)),
            ]
        );
    }

    #[test]
    fn typed_text_reaches_the_guest_as_cp1252() {
        assert_eq!(cp1252('A'), Some(b'A'));
        assert_eq!(cp1252('\u{e7}'), Some(0xe7));
        assert_eq!(cp1252('\u{20ac}'), Some(0x80));
        assert_eq!(cp1252('\u{178}'), Some(0x9f));
        assert_eq!(cp1252('\u{81}'), None);
        assert_eq!(cp1252('\u{fffd}'), None);
        let mut app = HybridApp::new(Box::new(machine(&[0xeb, 0xfe], &[])), VecDeque::new());
        // U+0141 and U+4E2D have no CP1252 byte and are dropped rather than truncated.
        app.feed_input(&Input { text: "a\u{141}\u{2019}\u{4e2d}".into(), ..Default::default() });
        let msgs: Vec<_> = app.m.core().msgs.iter().map(|x| (x.message, x.wparam)).collect();
        assert_eq!(msgs, [(0x102, 0x61), (0x102, 0x92)]);
    }

    #[test]
    fn user_directory_prefers_the_override() {
        // SAFETY: the tests here run on several threads, but none of them reads `RL_USERDIR`, and
        // environment writes are serialised by std.
        unsafe { std::env::set_var("RL_USERDIR", "/tmp/rl-custom-userdir") };
        assert_eq!(userdir(), PathBuf::from("/tmp/rl-custom-userdir"));
        // SAFETY: as above.
        unsafe { std::env::remove_var("RL_USERDIR") };
        assert!(userdir().ends_with("rising-lands"));
    }

    #[test]
    fn screenshot_of_the_primary_surface_is_a_png() {
        let mut m = machine(&[0xeb, 0xfe], &[]);
        let dir = std::env::temp_dir().join(format!("rl-shot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png_path = dir.join("shot.png");
        dump(m.core(), None);
        dump(m.core(), Some(png_path.to_str().unwrap()));
        assert!(!png_path.exists(), "no surface yet");
        // A 2x1 primary surface with a palette.
        let uc = &mut m.uc;
        let mem = uc.get_data_mut().alloc(2);
        machine::wr_bytes(uc, mem, &[0, 0]);
        uc.get_data_mut().com.ddraw.objs.insert(
            0x100,
            com::ddraw::Obj::Surface(com::ddraw::Surface { w: 2, h: 1, mem, palette: None, back: None, key: None }),
        );
        uc.get_data_mut().com.ddraw.primary = Some(0x100);
        dump(m.core(), Some(png_path.to_str().unwrap()));
        let dec = png::Decoder::new(std::fs::File::open(&png_path).unwrap());
        let r = dec.read_info().unwrap();
        assert_eq!((r.info().width, r.info().height), (2, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn video_tick_advances_only_when_a_movie_plays() {
        let mut m = machine(&[0xeb, 0xfe], &[]);
        video_tick(m.core_mut());
        let avi = video::Avi::parse(b"RIFF\0\0\0\0AVI ").unwrap();
        m.uc.get_data_mut().objects.movies.playing = Some(video::Player::new(avi));
        video_tick(m.core_mut());
        assert!(!m.uc.get_data().objects.movies.playing.as_ref().unwrap().dirty, "no frames to decode");
    }

    #[test]
    fn avi_dump_helper_writes_requested_frames() {
        let dir = std::env::temp_dir().join(format!("rl-avi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let avi = dir.join("m.avi");
        std::fs::write(&avi, b"RIFF\0\0\0\0AVI ").unwrap();
        let args: Vec<String> =
            ["--avi", avi.to_str().unwrap(), dir.join("f").to_str().unwrap(), "0", "2"].map(String::from).to_vec();
        assert_eq!(dump_avi(&args), ExitCode::SUCCESS);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
