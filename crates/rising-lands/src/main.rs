//! Rising Lands: the ported functions of RISING.EXE on a flat machine (`rl-hybrid`) with host-provided
//! Windows and DirectX.

mod campaign;
mod campaign_screens;
mod chat;
mod clock;
mod first_launch;
mod frontend;
mod look;
mod options;
mod overlay;
mod recordings;
mod recordings_screen;
mod skirmish_screen;

use campaign_screens::Action;
use recordings::Control;
use rl_game::campaign_menu::Start;
use rl_game::rules::Rules;
use rl_hybrid::campaign::Campaign;
use rl_hybrid::core::{Core, Driver, rd_bytes, rd32};
use rl_hybrid::{audio, com, flat::FlatMachine, input, lockstep, video};
use rl_platform::{App, AudioSource, Frame, Input, MouseButton, RgbFrame, ScriptAction, ScriptStep, Window};

use std::{
    collections::VecDeque,
    env,
    ffi::OsString,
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
                eprintln!("[mem {a:x}] {:02x?}", m.core_mut().with_memory(|c| rd_bytes(c, a, l)));
            }
        }
        // Debug: list the building table (index, +1, +2, +8, +0x72, +0x7c, +0xab).
        "bld" => m.core_mut().with_memory(|c| {
            let base = rd32(c, 0x4e19a0);
            eprintln!("[bld] base={base:#x} blds={:#x}", rd32(c, 0x4e19a4));
            for i in 0..800u32 {
                let b = rd_bytes(c, base + i * 0x114, 0x114);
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
        }),
        // Debug: `find a,b` lists guest addresses holding the u16/u32 value `a` with `b` within the next 16 bytes (decimal).
        "find" => {
            let (a, b) = xy(arg);
            let regions = m.core_mut().with_memory(|c| {
                c.ram.iter().map(|r| (r.base() as u64, rd_bytes(c, r.base(), r.len() as usize))).collect::<Vec<_>>()
            });
            for (lo, buf) in regions {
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

/// The Windows-1252 bytes 0x80-0x9f; U+FFFD marks the five the code page leaves undefined.
const CP1252_HIGH: &str = "\u{20ac}\u{fffd}\u{201a}\u{192}\u{201e}\u{2026}\u{2020}\u{2021}\u{2c6}\u{2030}\u{160}\u{2039}\u{152}\u{fffd}\u{17d}\u{fffd}\
                           \u{fffd}\u{2018}\u{2019}\u{201c}\u{201d}\u{2022}\u{2013}\u{2014}\u{2dc}\u{2122}\u{161}\u{203a}\u{153}\u{fffd}\u{17e}\u{178}";

/// The Windows-1252 byte for `c`, which is what the game's ANSI `WM_CHAR` carries.
fn cp1252(c: char) -> Option<u8> {
    match u32::from(c) {
        n @ (0..=0x7f | 0xa0..=0xff) => Some(n as u8),
        0xfffd => None,
        _ => CP1252_HIGH.chars().position(|h| h == c).map(|i| 0x80 + i as u8),
    }
}

/// The character of a Windows-1252 byte.
fn from_cp1252(b: u8) -> Option<char> {
    match b {
        0x80..=0x9f => CP1252_HIGH.chars().nth(usize::from(b) - 0x80).filter(|&c| c != '\u{fffd}'),
        _ => Some(char::from(b)),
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
    /// The campaign being played; none in a run that is a script, a recording or a replay.
    keeper: Option<campaign::Keeper>,
    /// Records the player's games.
    recorder: Option<recordings::Keeper>,
    /// A recording is played back: this run does nothing else (`--play`), or the player watches it from the menu.
    playback: Option<recordings::Playback>,
    /// The menu's machine in the second case; `m` is the one that plays.
    away: Option<(Box<dyn Driver>, recordings::Away)>,
    /// Makes that one.
    make: recordings::Make,
    /// `--record` or `RL_RECORD_GAMES` said whether games are recorded, whatever the options say.
    record_asked: bool,
    /// `RL_FRONTEND`: the text that a headless script types in this tick.
    typed: String,
    /// Minutes between autosaves of a run without the options panel.
    autosave: u8,
    /// When the app was made: the campaign's clock in a window. A headless run counts its ticks.
    born: std::time::Instant,
    /// In a window, not headless.
    windowed: bool,
    /// Ticks per second, for the clock of a headless run.
    fps: f64,
    /// `RL_SECS` in a windowed run: when to stop, by the wall clock.
    deadline: Option<std::time::Instant>,
    /// A headless script's `wait:` ([`rl_hybrid::mp::Wait`]), until it is met.
    wait: Option<rl_hybrid::mp::Wait>,
    /// The answer of `script_hold` for a tick (`tick_count`): asked again after each custom
    /// command of the tick, it must not move a step clock on.
    hold_of_tick: Option<(u64, bool)>,
    /// [`userdir`], where `lasthost.txt` is written.
    userdir: PathBuf,
    /// What is shown under the first launch's question: the game has drawn nothing yet.
    blank: Vec<u8>,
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
            keeper: None,
            recorder: None,
            playback: None,
            away: None,
            make: recordings::machine,
            record_asked: false,
            typed: String::new(),
            autosave: 0,
            born: std::time::Instant::now(),
            windowed: false,
            fps: 30.0,
            deadline: None,
            wait: None,
            hold_of_tick: None,
            userdir: userdir(),
            blank: Vec::new(),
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
        let typed;
        let input = if self.typed.is_empty() {
            input
        } else {
            typed = Input { text: std::mem::take(&mut self.typed), ..input.clone() };
            &typed
        };
        if self.playback.is_some() {
            return self.watch(input, win);
        }
        if let Some(fe) = self.fe.as_mut() {
            if !replaying {
                // The tick of the answer is the question's too.
                let asked = fe.asking();
                let filtered = fe.filter(self.m.as_mut(), input, win);
                if !asked {
                    self.feed_input(&filtered);
                }
            }
            win.set_speed(self.m.core().speed);
        } else if !replaying {
            self.feed_input(input);
        }
        if self.ends(input, win) {
            return false;
        }
        self.campaign_action();
        // A recording has taken the game's place, from the next tick on.
        if self.playback.is_some() {
            return true;
        }
        // Not one step of the game before the rules are chosen (P6-40): they are read as it goes.
        if self.asking() {
            return true;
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
            // A code is of one game only.
            if !self.m.core().com.dplay.net.is_code(&h) {
                let _ = std::fs::create_dir_all(&self.userdir);
                let _ = std::fs::write(self.userdir.join("lasthost.txt"), &h);
            }
            self.m.core_mut().com.dplay.net.add_host(&h);
        }

        if !self.run_frame() {
            return false;
        }
        self.tick_count += 1;
        true
    }

    fn frame(&mut self) -> Option<Frame<'_>> {
        if self.asking() {
            static BLACK: [[u8; 3]; 256] = [[0; 3]; 256];
            let (w, h) = (800, 600);
            self.blank.resize((w * h) as usize, 0);
            let cursor = self.fe.as_mut().and_then(|fe| fe.overlay(self.m.as_ref(), w, h));
            return Some(Frame { pixels: &self.blank, w, h, palette: &BLACK, cursor });
        }
        let n = self.m.core().com.ddraw.frames_presented;
        if self.frame_buf.is_none() || n != self.frame_seq {
            self.frame_buf = com::snapshot_indexed(self.m.core());
            self.frame_seq = n;
        }
        let s = self.frame_buf.as_ref()?;
        let cursor = match self.fe.as_mut() {
            Some(fe) => {
                fe.ingame = frontend::looks_ingame(s.w, s.h, &s.pixels, &s.palette);
                fe.credits = campaign::in_credits(self.m.core_mut());
                fe.code = campaign::room_code(self.m.core_mut());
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
        // With the host's panels (`RL_FRONTEND`) it goes the way of a window's input.
        if self.fe.is_some() {
            return false;
        }
        if self.playback.is_some() && !matches!(action, ScriptAction::Shot(_)) {
            return true;
        }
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
        if cmd == "text" && self.fe.is_some() {
            self.typed += arg;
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
    /// The window is closed, or the run's time is up.
    fn ends(&mut self, input: &Input, win: &mut Window) -> bool {
        if input.quit_requested {
            win.request_quit();
            return true;
        }
        self.deadline.is_some_and(|d| std::time::Instant::now() >= d)
    }

    /// Has the game run until it waits for its next frame. False if the run is over.
    fn run_frame(&mut self) -> bool {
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
                        self.between_frames();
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
        true
    }

    /// A tick while a recording plays: its input is the recording's, the player's keys are for the playback alone.
    fn watch(&mut self, input: &Input, win: &mut Window) -> bool {
        win.set_speed(1.0);
        let controls = self.fe.as_mut().map(|fe| fe.watch(self.m.as_ref(), input, win)).unwrap_or_default();
        if self.ends(input, win) {
            return false;
        }
        if controls.contains(&Control::Leave) {
            return self.leave_playback(None);
        }
        // Until it begins, the game has to be told that it has the window.
        if self.playback.as_ref().is_some_and(recordings::Playback::starting) {
            self.feed_input(&Input::default());
        }
        let Some(p) = self.playback.as_mut() else { return true };
        if let Some(end) = p.over.clone() {
            if self.away.is_some() {
                let last = p.last_picture();
                return !last || self.leave_playback(Some(end));
            }
            if end.is_err() {
                self.exit_code = ExitCode::FAILURE;
            }
            // In a window the last picture stays until it is closed.
            return self.windowed;
        }
        controls.into_iter().for_each(|c| p.control(c));
        self.m.core().mixer.lock().unwrap().hold = p.hold();
        for _ in 0..p.frames_now() {
            let code = self.exit_code;
            if !self.run_frame() {
                if self.away.is_none() {
                    return false;
                }
                // It is not the player's game that has ended.
                (self.exit_code, self.guest_exited, self.failed) = (code, false, false);
                if let Some(p) = self.playback.as_mut() {
                    p.broke(self.m.core_mut());
                }
            }
            if self.playback.as_ref().is_some_and(|p| p.over.is_some()) {
                break;
            }
        }
        if let (Some(fe), Some(p)) = (self.fe.as_mut(), self.playback.as_ref()) {
            (fe.watching, fe.strip) = (true, p.strip(self.m.core()));
        }
        self.tick_count += 1;
        true
    }

    /// Plays the recording `path` on a machine of its own; the menu's is put aside until it is over.
    fn start_playback(&mut self, path: &Path) -> Result<(), String> {
        let t = std::time::Instant::now();
        let fixed = self.fe.as_ref().and_then(|fe| fe.fixed_rules(self.m.as_ref()));
        let mut m = (self.make)(self.m.core())?;
        let mixer = self.m.core().mixer.clone();
        let away = recordings::Away::new(self.m.core(), self.prev_keys, self.prev_buttons);
        match recordings::begin(m.as_mut(), path, fixed, mixer) {
            Ok(p) => {
                eprintln!("recording: watched from the menu, ready in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
                self.away = Some((std::mem::replace(&mut self.m, m), away));
                (self.playback, self.frame_buf) = (Some(p), None);
                if let Some(fe) = self.fe.as_mut() {
                    fe.watching = true;
                }
                Ok(())
            }
            Err(why) => {
                drop(m);
                away.back(self.m.core_mut());
                Err(why.0)
            }
        }
    }

    /// Back to the menu, with what is to be told there. False if there is none: this run was for the playback alone.
    fn leave_playback(&mut self, end: Option<Result<(), String>>) -> bool {
        let Some((menu, away)) = self.away.take() else { return false };
        self.playback = None;
        (self.prev_keys, self.prev_buttons) = (away.keys, away.buttons);
        // The machine that played goes before the menu's sounds are back.
        drop(std::mem::replace(&mut self.m, menu));
        away.back(self.m.core_mut());
        self.frame_buf = None;
        if let Some(fe) = self.fe.as_mut() {
            (fe.watching, fe.strip) = (false, None);
        }
        if let Some(end) = end {
            let text = end.err().unwrap_or(rl_hybrid::recording::OVER.into());
            self.m.core_mut().ui.toast(text);
        }
        true
    }

    /// The game has just waited for its next frame.
    fn between_frames(&mut self) {
        if let Some(p) = self.playback.as_mut() {
            self.m.core_mut().began = None;
            return p.frame(self.m.as_mut());
        }
        let began = self.m.core().began;
        self.keep_campaign();
        // Without a campaign nobody else takes it.
        self.m.core_mut().began = None;
        if let Some(r) = self.recorder.as_mut() {
            if let Some(fe) = self.fe.as_ref().filter(|_| !self.record_asked) {
                r.on = fe.recording();
            }
            r.frame(self.m.as_mut(), began);
        }
    }

    fn finish_recording(&mut self) {
        // The window may have been closed during a playback.
        self.leave_playback(None);
        if let Some(r) = self.recorder.as_mut() {
            r.finish(self.m.core_mut());
        }
    }

    /// The campaign's part of a frame.
    fn keep_campaign(&mut self) {
        let Some(k) = self.keeper.as_mut() else { return };
        let core = self.m.core_mut();
        let Some(fe) = self.fe.as_mut() else {
            let now = std::time::Duration::from_secs_f64(self.tick_count as f64 / self.fps);
            k.frame(core, now, self.autosave);
            if k.is_skirmish() && campaign::left(core) {
                k.close_skirmish(core);
            }
            return;
        };
        if k.is_open() {
            k.choose(core, fe.chosen_rules());
        }
        let was_open = k.is_open();
        k.frame(core, self.born.elapsed(), fe.autosave());
        if k.is_open() && !was_open {
            fe.campaign(true, k.rules());
            k.choose(core, fe.chosen_rules());
        } else if was_open && !k.is_open() {
            // A skirmish from the slots of the campaign: it is none of its missions.
            fe.campaign(false, None);
        }
        // What was changed in the options for the open campaign is still its own.
        if (k.is_open() || k.is_skirmish()) && !fe.choosing() && campaign::left(core) {
            if core.in_campaign_menu() {
                core.ui.toast(campaign_screens::LOAD_FAILED);
            }
            k.close(core);
            fe.campaign(false, None);
        }
        // With none open the game goes by the rules for new ones: what else is played from the menus has no others.
        if !k.is_open()
            && campaign::in_menus(core)
            && let Some(rules) = k.rules_without(fe.new_campaigns())
            && rules != core.rules
            && let Err(e) = core.set_rules(rules)
        {
            eprintln!("error: {e}");
        }
        if let Some(entry) = core.campaign_chosen.take() {
            k.wait(core);
            if let Some(r) = self.recorder.as_mut() {
                r.wait();
            }
            fe.open_screens(self.m.as_ref(), entry);
        }
    }

    /// Does what the player chose in the campaign screens.
    fn campaign_action(&mut self) {
        let Some(action) = self.fe.as_mut().and_then(frontend::Frontend::take_action) else { return };
        let Some(action) = self.recording_action(action) else { return };
        let (Some(k), Some(fe)) = (self.keeper.as_mut(), self.fe.as_mut()) else { return };
        let core = self.m.core_mut();
        let userdir = core.vfs.overlay.clone();
        let failed = match action {
            Action::Create { name, rules } => {
                match Campaign::create(&userdir, &name, Some(rules.name().into()), std::time::SystemTime::now()) {
                    Ok(c) => {
                        play(core, k, fe, c, None);
                        None
                    }
                    Err(e) => Some((campaign_screens::CREATE_FAILED, e)),
                }
            }
            Action::Again { of, mission, name, rules } => {
                let rules = Some(rules.name().into());
                let make = |starts: Vec<_>| of.again(&userdir, &name, rules, &starts, std::time::SystemTime::now());
                match of.starts(mission).map(make) {
                    Ok(Ok((c, save))) => {
                        eprintln!("campaign: {} goes on from {}", c.dir.display(), of.dir.display());
                        play(core, k, fe, c, Some(save));
                        None
                    }
                    Ok(Err(e)) => Some((campaign_screens::CREATE_FAILED, e)),
                    Err(e) => Some((campaign_screens::LOAD_FAILED, e)),
                }
            }
            Action::Play(c, save) => match save.as_ref().map(|s| std::fs::File::open(&s.path)) {
                Some(Err(e)) => Some((campaign_screens::LOAD_FAILED, e)),
                _ => {
                    play(core, k, fe, c, save);
                    None
                }
            },
            Action::Skirmish(setup, rules) => {
                if let Err(e) = skirmish_screen::remember(&userdir, setup) {
                    eprintln!("skirmish: {}: {e}", skirmish_screen::FILE);
                }
                k.wait(core);
                if core.start_skirmish(setup)
                    && let Err(e) = core.set_rules(rules)
                {
                    eprintln!("error: {e}");
                }
                fe.close_screens();
                None
            }
            Action::Delete(c) => match c.delete() {
                Ok(to) => {
                    eprintln!("campaign: {} is now {}", c.dir.display(), to.display());
                    fe.screens().into_iter().for_each(|s| s.deleted(&userdir));
                    None
                }
                Err(e) => Some((campaign_screens::DELETE_FAILED, e)),
            },
            // Done above.
            Action::Watch(_) | Action::Keep(_) | Action::DeleteRecording(_) => None,
        };
        if let Some((text, e)) = failed {
            eprintln!("campaign: {text}: {e}");
            fe.screens().into_iter().for_each(|s| s.fail(text));
        }
    }

    /// Does what the player chose for a recording; any other action it gives back.
    fn recording_action(&mut self, action: Action) -> Option<Action> {
        let done = match &action {
            Action::Watch(path) => self.start_playback(path),
            Action::Keep(path) => rl_hybrid::recording::file::keep(path).map(|_| ()).map_err(|e| {
                eprintln!("recording: {}: {e}", path.display());
                recordings_screen::KEEP_FAILED.into()
            }),
            Action::DeleteRecording(path) => std::fs::remove_file(path).map_err(|e| {
                eprintln!("recording: {}: {e}", path.display());
                recordings_screen::DELETE_FAILED.into()
            }),
            _ => return Some(action),
        };
        let fe = self.fe.as_mut()?;
        if !matches!(action, Action::Watch(_)) {
            fe.read_recordings(self.m.as_ref());
        }
        if let (Err(why), Some(s)) = (done, fe.screens()) {
            s.fail(why);
        }
        None
    }

    /// The first launch's question is open.
    fn asking(&self) -> bool {
        self.fe.as_ref().is_some_and(frontend::Frontend::asking)
    }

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

/// Opens `campaign`, or the skirmishes' folder, and has the game begin it, or go on from `save`.
fn play(
    core: &mut Core,
    k: &mut campaign::Keeper,
    fe: &mut frontend::Frontend,
    campaign: Campaign,
    save: Option<rl_hybrid::campaign::Save>,
) {
    const SLOT: u8 = 0;
    fe.close_screens();
    let start = if save.is_some() { Start::Saved(SLOT) } else { Start::New };
    if !core.start_campaign(start) {
        return;
    }
    k.open(core, campaign);
    fe.campaign(k.is_open(), k.rules());
    // One without rules of its own takes those for new ones.
    if k.is_open() {
        k.choose(core, fe.chosen_rules());
    }
    core.vfs.stand_in = save.map(|s| (SLOT, s.path));
}

/// The window's size, position and maximized state, in the user directory.
const WINDOW_FILE: &str = "window.txt";

/// Where saved games and other writable files live.
fn userdir() -> PathBuf {
    userdir_from(&|k| env::var_os(k))
}

/// [`userdir`] in the environment `env`.
fn userdir_from(env: Env) -> PathBuf {
    if let Some(d) = env("RL_USERDIR") {
        return PathBuf::from(d);
    }
    let home = |rel: &str| env("HOME").map(|h| PathBuf::from(h).join(rel));
    let base = if cfg!(windows) {
        env("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home("Library/Application Support")
    } else {
        env("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home(".local/share"))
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

/// What the launch flags click or command: [`new_game_script`], or a skirmish from the main menu.
fn launch_script(launch: &Launch, fps: f64) -> VecDeque<ScriptStep> {
    match &launch.skirmish {
        Some(s) => rl_platform::parse_script(&format!("3.5:dbg:skirmish {s}"), fps).into(),
        None if launch.new_game => new_game_script(launch.mission, fps),
        None => VecDeque::new(),
    }
}

/// An environment variable's value ([`env::var_os`]; the tests give their own).
type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// [`Env`] for a value that must be UTF-8 ([`env::var`]).
fn utf8(env: Env, key: &str) -> Option<String> {
    env(key).and_then(|v| v.into_string().ok())
}

/// The command line, without what [`parse_args`] made sense of.
#[derive(Debug, PartialEq)]
struct Launch {
    skip_intro: bool,
    mission: Option<u32>,
    new_game: bool,
    /// `--skirmish`: the arguments of the console's `skirmish` ([`rl_game::skirmish::Setup::parse`]).
    skirmish: Option<String>,
    /// `--record`: the player's games are recorded.
    record: bool,
    /// `--play FILE`: a recording to play back; empty if the file is missing.
    play: Option<PathBuf>,
    /// What is left: the folders, or `--avi` and its arguments.
    args: Vec<String>,
}

fn parse_args(mut args: Vec<String>) -> Launch {
    let play = args.iter().position(|a| a == "--play");
    let play = play.map(|i| args.drain(i..(i + 2).min(args.len())).nth(1).unwrap_or_default().into());
    let record = args.iter().any(|a| a == "--record");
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
    let skirmish = skirmish_args(&mut args);
    let skip_intro = skip_intro || mission.is_some() || skirmish.is_some();
    let new_game = args.iter().any(|a| a == "--new-game") || mission.is_some() || skirmish.is_some();
    if let Some(i) = args.iter().position(|a| a == "--mission" || a == "--map") {
        args.drain(i..(i + 2).min(args.len()));
    }
    args.retain(|a| !a.starts_with("--") || a == "--avi");
    Launch { skip_intro, mission, new_game, skirmish, record, play, args }
}

/// Takes `--skirmish MAP [--rivals 1-3] [--level easy|normal|hard] [--all-tech] [--monsters]` out of
/// `args`: a game on a network map against computer clans (P6-48).
fn skirmish_args(args: &mut Vec<String>) -> Option<String> {
    let mut words = Vec::new();
    for flag in ["--skirmish", "--rivals", "--level"] {
        if let Some(i) = args.iter().position(|a| a == flag) {
            words.extend(args.drain(i..(i + 2).min(args.len())).nth(1));
        } else if flag == "--skirmish" {
            return None;
        }
    }
    for (flag, word) in [("--all-tech", "tech"), ("--monsters", "monsters")] {
        if args.iter().any(|a| a == flag) {
            words.push(word.into());
        }
    }
    Some(words.join(" "))
}

/// The install and disc folders: from the command line, else the environment.
fn folders(args: &[String], env: Env) -> (PathBuf, PathBuf) {
    // Default layout: the folder the disc was extracted to (see `rl-tool disc`).
    let disc =
        PathBuf::from(args.get(1).cloned().or_else(|| utf8(env, "RL_DISC")).unwrap_or_else(|| "original".into()));
    let install = PathBuf::from(
        args.first()
            .cloned()
            .or_else(|| utf8(env, "RL_INSTALL").or_else(|| utf8(env, "RL_GAME")))
            .unwrap_or_else(|| disc.join("INSTALHD").to_string_lossy().into_owned()),
    );
    (install, disc)
}

fn main() -> ExitCode {
    start(
        env::args().skip(1).collect(),
        &|k| env::var_os(k),
        rl_platform::RunConfig::from_env(),
        |app, cfg, fps, audio| rl_platform::run_windowed(app, cfg, fps, None, audio),
    )
}

/// Loads the game the command line names and runs it. `windowed` is [`rl_platform::run_windowed`].
fn start(args: Vec<String>, env: Env, run_cfg: rl_platform::RunConfig, windowed: impl Windowed) -> ExitCode {
    let launch = parse_args(args);
    if launch.args.first().map(String::as_str) == Some("--avi") && launch.args.len() >= 5 {
        return dump_avi(&launch.args);
    }
    let (install, disc) = folders(&launch.args, env);
    if !install.join("RISING.EXE").exists() {
        eprintln!(
            "usage: rising-lands [<INSTALHD dir> [<disc root dir>]]\n\nCannot find RISING.EXE in {}.\nExtract your disc first: rl-tool disc <image.bin> original",
            install.display()
        );
        return ExitCode::from(2);
    }
    let exe = install.join("RISING.EXE");
    let userdir = userdir_from(env);
    let m: Box<dyn Driver> = match FlatMachine::new(&exe, &install, &disc, &userdir) {
        Ok(m) => Box::new(m),
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    run(m, &launch, env, run_cfg, userdir, windowed)
}

/// What opens the window and runs the app in it until it is closed.
trait Windowed:
    FnOnce(
    &mut HybridApp,
    rl_platform::WindowConfig,
    f64,
    Option<Box<dyn AudioSource>>,
) -> Result<rl_platform::HeadlessResult, String>
{
}

impl<F> Windowed for F where
    F: FnOnce(
        &mut HybridApp,
        rl_platform::WindowConfig,
        f64,
        Option<Box<dyn AudioSource>>,
    ) -> Result<rl_platform::HeadlessResult, String>
{
}

/// Whether the host features of a player's run are on ([`Core::player_features`]): in a window,
/// outside recordings and replays. `RL_PLAYER_FEATURES` (1 or 0) says otherwise, to check them in
/// a headless run.
fn player_features(env: Option<&str>, headless: bool, lockstep: bool) -> bool {
    match env {
        Some("1") => true,
        Some("0") => false,
        _ => !headless && !lockstep,
    }
}

/// The host's keys, panels and pointer for a player's run, with the rules settled by which it starts: those for new
/// campaigns, as none is open before the player chooses one in the menu (P6-51).
fn front(
    m: &mut dyn Driver,
    keeper: &mut Option<campaign::Keeper>,
    prefs: options::Prefs,
    env: Env,
    new_game: bool,
) -> Result<frontend::Frontend, ExitCode> {
    // Settled before the first step of the game (P6-40). `RL_RULES`, which the set-up has read, wins; a replay plays
    // by its recording's rules; `--new-game`, `--mission`, `--map` and `--skirmish` are scripts and ask nothing.
    let rules_from_env = env("RL_RULES").is_some();
    let replay = lockstep::replaying(m.core());
    let ask = !rules_from_env && !replay && m.core().lockstep.is_none() && !new_game && prefs.rules.is_none();
    if !rules_from_env
        && !replay
        && let Some(profile) = prefs.rules
    {
        let rules = Rules::new(profile, prefs.c40);
        if let Err(e) = m.core_mut().set_rules(rules) {
            eprintln!("error: {e}");
            return Err(ExitCode::FAILURE);
        }
        eprintln!("rules profile: {} ({})", rules.name(), options::FILE);
    }
    let mut fe = frontend::Frontend::new(m.core().mixer.clone(), prefs);
    if let Some(k) = keeper {
        k.close(m.core_mut());
        fe.campaign(false, None);
        m.core_mut().campaign_screens = true;
    }
    if rules_from_env {
        fe.lock_rules();
    }
    if ask {
        fe.ask_rules();
    }
    Ok(fe)
}

/// `RL_FRONTEND`: a headless run with the host's panels as in a window, to try and to picture them. Not a recording
/// or a replay.
fn headless_front(
    m: &mut dyn Driver,
    keeper: &mut Option<campaign::Keeper>,
    prefs: options::Prefs,
    env: Env,
    new_game: bool,
) -> Result<Option<frontend::Frontend>, ExitCode> {
    // A copy of a pair (`rl-tool mp-pair`) keeps its steps as a recording does, and is none.
    let wanted = env("RL_FRONTEND").is_some() && (m.core().lockstep.is_none() || m.core().netsync.enabled);
    wanted.then(|| front(m, keeper, prefs, env, new_game)).transpose()
}

/// `--record` or `RL_RECORD_GAMES` (1 or 0) say whether a run records its games; none if they do not.
fn record_asked(launch: &Launch, env: Env) -> Option<bool> {
    match utf8(env, "RL_RECORD_GAMES").as_deref() {
        _ if launch.record => Some(true),
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

/// What records the games of a player's run: if it was asked to, or in a window, where the options say when.
fn recorder(core: &Core, launch: &Launch, env: Env, headless: bool) -> Option<recordings::Keeper> {
    let asked = record_asked(launch, env);
    if !asked.unwrap_or(!headless) || launch.play.is_some() {
        return None;
    }
    if !core.player_features || core.lockstep.is_some() || lockstep::replaying(core) {
        if asked.is_some() {
            eprintln!("recording: only in a player's run (RL_PLAYER_FEATURES=1)");
        }
        return None;
    }
    let check = utf8(env, "RL_RECORDING_CHECK").and_then(|v| v.parse().ok());
    Some(recordings::Keeper::new(check))
}

/// `--play FILE`: the recording, if this run can play it.
fn open_playback(m: &mut dyn Driver, file: &Path, env: Env) -> Result<recordings::Playback, String> {
    let core = m.core_mut();
    if core.lockstep.is_some() {
        return Err("`--play` não funciona com RL_RECORD nem RL_REPLAY".into());
    }
    let fixed = env("RL_RULES").map(|_| core.rules);
    let p = recordings::Playback::open(core, file, fixed).map_err(|e| e.0)?;
    core.objects.movies.skip = true;
    Ok(p)
}

/// Sets the loaded game up from the user directory and runs it, headless or in a window.
fn run(
    mut m: Box<dyn Driver>,
    launch: &Launch,
    env: Env,
    run_cfg: rl_platform::RunConfig,
    userdir: PathBuf,
    windowed: impl Windowed,
) -> ExitCode {
    let &Launch { skip_intro, new_game, .. } = launch;
    if let Ok(h) = std::fs::read_to_string(userdir.join("lasthost.txt")) {
        m.core_mut().ui.last_host = h.trim().to_string();
    }
    if let Ok(t) = std::fs::read_to_string(userdir.join(options::FILE)) {
        m.core().mixer.lock().unwrap().volumes = audio::Volumes::parse(&t);
        m.core().com.dplay.net.set_relay(rl_hybrid::relay::address_in(&t));
    }
    // A replay runs with the recording's `--skip-intro` setting.
    let replay_skip = m.core().lockstep.as_ref().and_then(|l| l.replay_skip_movies);
    m.core_mut().objects.movies.skip = replay_skip.unwrap_or(skip_intro);
    let headless = run_cfg.headless || env("RL_TICKS").is_some();
    let lockstep = m.core().lockstep.is_some();
    // What is played back was a player's run.
    m.core_mut().player_features =
        launch.play.is_some() || player_features(utf8(env, "RL_PLAYER_FEATURES").as_deref(), headless, lockstep);
    // Before the game starts, for that is when it reads its names and menus.
    let own_texts = m.core().player_features && !lockstep && !lockstep::replaying(m.core());
    m.core_mut().vfs.own_texts = own_texts;
    let prefs =
        std::fs::read_to_string(userdir.join(options::FILE)).map(|t| options::Prefs::parse(&t)).unwrap_or_default();
    // Recordings, replays and the launch flags know no campaigns: their slots are in the user directory. But a skirmish
    // has slots of its own, whatever has started it.
    let kept = (!new_game || launch.skirmish.is_some()) && launch.play.is_none();
    let mut keeper = (m.core().player_features && !lockstep && !lockstep::replaying(m.core()) && kept)
        .then(|| campaign::Keeper::new(m.core_mut(), &userdir));

    // `RL_RULES` wins over the campaign's rules, for this run.
    if env("RL_RULES").is_some()
        && let Some(k) = keeper.as_mut()
    {
        k.keep_rules(m.core_mut());
    }

    let playback = match launch.play.as_deref().map(|file| open_playback(m.as_mut(), file, env)).transpose() {
        Ok(p) => p,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::FAILURE;
        }
    };
    // A playback asks nothing, as the launch flags that are scripts.
    let new_game = new_game || playback.is_some();
    let recorder = recorder(m.core(), launch, env, headless);
    let record_asked = record_asked(launch, env).is_some();

    if headless {
        // Headless runs use rl-platform's fixed-tick loop rather than win32::pace_frame sleeps.
        m.core_mut().frame_interval = std::time::Duration::ZERO;
        let auto = launch_script(launch, run_cfg.headless_config.fps);
        let mixer = m.core().mixer.clone();
        let hash = match rl_hybrid::audio_hash::AudioHash::from_env() {
            Ok(h) => h,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        };
        let fe = match headless_front(m.as_mut(), &mut keeper, prefs, env, new_game) {
            Ok(fe) => fe,
            Err(code) => return code,
        };
        let mut app = HybridApp::new(m, auto);
        app.userdir = userdir;
        app.fe = fe;
        (app.recorder, app.playback, app.record_asked) = (recorder, playback, record_asked);
        (app.keeper, app.autosave, app.fps) = (keeper, prefs.autosave, run_cfg.headless_config.fps);
        let audio = MixerAudio { mixer, hash };
        let _res = rl_platform::run_headless(&mut app, run_cfg.headless_config, Some(Box::new(audio)));
        app.finish_recording();
        lockstep::finish(app.m.core_mut());
        return app.exit_code;
    }

    // Windowed: rl-platform's winit loop paces the ticks (`RL_FPS`, F1-F3, Ctrl +/-), the mixer
    // plays through its cpal device, and the frontend handles the host keys and overlays.
    m.core_mut().frame_interval = std::time::Duration::ZERO;
    let fps = run_cfg.headless_config.fps;
    let auto = launch_script(launch, fps);
    let mixer = m.core().mixer.clone();
    let fe = match front(m.as_mut(), &mut keeper, prefs, env, new_game) {
        Ok(fe) => fe,
        Err(code) => return code,
    };
    let mut app = HybridApp::new(m, auto);
    app.userdir = userdir.clone();
    app.keeper = keeper;
    app.fe = Some(fe);
    (app.recorder, app.playback, app.windowed) = (recorder, playback, true);
    app.record_asked = record_asked;
    // `RL_SECS` on its own ends a windowed run after that many wall-clock seconds.
    app.deadline = utf8(env, "RL_SECS")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(|s| std::time::Instant::now() + std::time::Duration::from_secs_f64(s));
    // The window comes back where it was (size, position, maximized) unless `RL_USERDIR` has none.
    let geometry_file = userdir.join(WINDOW_FILE);
    let mut window_cfg = run_cfg.window;
    window_cfg.geometry = std::fs::read_to_string(&geometry_file).ok().map(|t| rl_platform::WindowGeometry::parse(&t));
    let res = windowed(&mut app, window_cfg, fps, Some(Box::new(MixerAudio { mixer, hash: None })));
    app.finish_recording();
    lockstep::finish(app.m.core_mut());
    if let Some(g) = res.as_ref().ok().and_then(|r| r.geometry) {
        let _ = std::fs::create_dir_all(&userdir);
        let _ = std::fs::write(&geometry_file, g.to_text());
    }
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
#[path = "main_tests.rs"]
mod launch_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use rl_hybrid::{
        core::{AsCore, HEAP_BASE, rd_bytes, wr_bytes, wr32},
        testing::{Idle, com_core},
    };

    /// A machine without code, with the guest's image and heap.
    fn machine() -> Idle {
        Idle::new(com_core())
    }

    #[test]
    fn coordinate_parsing_is_forgiving() {
        assert_eq!(xy("400, 296"), (400, 296));
        assert_eq!(xy("x,y"), (0, 0));
        assert_eq!(xy("12"), (0, 0));
        assert_eq!(xy("-5,7"), (-5, 7));
    }

    #[test]
    fn script_actions_drive_the_guest_input_queue() {
        let mut m = machine();
        assert!(apply_script_action(&mut m, &ScriptAction::Move(10, 20)));
        assert_eq!(m.core.cursor, (10, 20));
        assert!(apply_script_action(&mut m, &ScriptAction::Click(30, 40)));
        let msgs: Vec<_> = m.core.msgs.iter().map(|x| x.message).collect();
        assert_eq!(msgs, [0x200, 0x200, 0x201]);
        assert!(m.core.keys[1]);
        assert!(apply_script_action(&mut m, &ScriptAction::MouseUp { right: false, x: 30, y: 40 }));
        assert!(!m.core.keys[1]);
        assert!(apply_script_action(&mut m, &ScriptAction::RightClick(1, 1)));
        assert!(m.core.keys[2]);
        assert!(apply_script_action(&mut m, &ScriptAction::MouseUp { right: true, x: 1, y: 1 }));
        assert!(!m.core.keys[2]);
        assert!(apply_script_action(&mut m, &ScriptAction::DoubleClick(1, 1)));
        assert_eq!(m.core.msgs.back().unwrap().message, 0x203);
        m.core.msgs.clear();
        assert!(apply_script_action(&mut m, &ScriptAction::Key(27)));
        assert!(apply_script_action(&mut m, &ScriptAction::KeyUp(27)));
        let msgs: Vec<_> = m.core.msgs.iter().map(|x| (x.message, x.wparam)).collect();
        assert_eq!(msgs, [(0x100, 27), (0x102, 27), (0x101, 27)]);
        assert!(!m.core.keys[27]);
        // Diagnostics and the debug console run against guest memory.
        wr_bytes(&mut m, 0x40_3000, &[1, 2, 3, 4]);
        assert!(run_custom_command(&mut m, "mem", "403000:4"));
        wr32(&mut m, 0x4e19a0, HEAP_BASE);
        wr_bytes(&mut m, HEAP_BASE + 0x114 * 3 + 2, &[7]);
        assert!(run_custom_command(&mut m, "bld", ""));
        assert!(run_custom_command(&mut m, "dbg", "poke 403010 77 1"));
        assert_eq!(rd_bytes(&m, 0x40_3010, 1), [77]);
        assert!(apply_script_action(&mut m, &ScriptAction::Shot(PathBuf::new())));
        assert!(run_custom_command(&mut m, "frobnicate", ""));
        assert!(!apply_script_action(&mut m, &ScriptAction::Quit));
    }

    #[test]
    fn hybrid_app_runs_headless_with_rl_platform() {
        let m = machine();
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
        assert_eq!(rd_bytes(app.m.core(), 0x40_3000, 1), [9]);
    }

    #[test]
    fn headless_scripted_clicks_send_the_original_message_sequence() {
        // The stand-in takes no message out of the queue, so they all stay there for inspection.
        let m = machine();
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
        let mut app = HybridApp::new(Box::new(machine()), VecDeque::new());
        // U+0141 and U+4E2D have no CP1252 byte and are dropped rather than truncated.
        app.feed_input(&Input { text: "a\u{141}\u{2019}\u{4e2d}".into(), ..Default::default() });
        let msgs: Vec<_> = app.m.core().msgs.iter().map(|x| (x.message, x.wparam)).collect();
        assert_eq!(msgs, [(0x102, 0x61), (0x102, 0x92)]);
    }

    #[test]
    fn screenshot_of_the_primary_surface_is_a_png() {
        let mut m = machine();
        let dir = std::env::temp_dir().join(format!("rl-shot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png_path = dir.join("shot.png");
        dump(m.core(), None);
        dump(m.core(), Some(png_path.to_str().unwrap()));
        assert!(!png_path.exists(), "no surface yet");
        // A 2x1 primary surface with a palette.
        let mem = m.core.alloc(2);
        wr_bytes(&mut m, mem, &[0, 0]);
        m.core.com.ddraw.objs.insert(
            0x100,
            com::ddraw::Obj::Surface(com::ddraw::Surface { w: 2, h: 1, mem, palette: None, back: None, key: None }),
        );
        m.core.com.ddraw.primary = Some(0x100);
        dump(m.core(), Some(png_path.to_str().unwrap()));
        let dec = png::Decoder::new(std::fs::File::open(&png_path).unwrap());
        let r = dec.read_info().unwrap();
        assert_eq!((r.info().width, r.info().height), (2, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn video_tick_advances_only_when_a_movie_plays() {
        let mut m = machine();
        video_tick(m.core_mut());
        let avi = video::Avi::parse(b"RIFF\0\0\0\0AVI ").unwrap();
        m.core.objects.movies.playing = Some(video::Player::new(avi));
        video_tick(m.core_mut());
        assert!(!m.core.objects.movies.playing.as_ref().unwrap().dirty, "no frames to decode");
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
