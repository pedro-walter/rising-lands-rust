//! The windowed frontend on top of `rl-platform`: the host keys (F1-F3 speed, F4 swallowed, F10
//! options, Ctrl +/- frame rate, Alt+Enter full screen, Alt+W WASD, the console key), the host
//! prompts and toasts, and the host-drawn pointer (FIXES F02, F11, F15-F17, F22).
//!
//! [`Frontend::filter`] turns one tick of host [`Input`] into what the guest may see; the rest is
//! handled here. [`Frontend::overlay`] draws the host layer as the frame's cursor sprite.

use crate::{
    campaign_screens::{Action, Answer, Screens},
    chat::{self, Chat},
    clock,
    first_launch::Question,
    look::{Face, Ink, Look, Pen},
    options::{Options, Prefs},
    overlay,
    recordings::{Control, Strip},
    recordings_screen,
};
use rl_game::campaign_menu;
use rl_game::rules::{Profile, Rules};
use rl_hybrid::core::Backend;
use rl_platform::{Input, Key, KeyEvent, MouseButton, Sprite, Window};
use std::time::Instant;

const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;

/// Side of the host arrow sprite (`overlay::draw_arrow`).
const ARROW: u32 = 14;

const ASK_ADDRESS: &str = "Endereço do anfitrião (IP ou IP:porta) - Enter confirma, Esc cancela";

/// The same with a relay set (P6-50).
const ASK_CODE: &str = "Código da partida ou endereço do anfitrião - Enter confirma, Esc cancela";
/// Before the code, in the lobby of the player who hosts.
const ROOM_CODE: &str = "Código da partida: ";
/// The strip of a playback.
const PAUSED: &str = "PAUSA";
const WATCH_KEYS: &str = "Espaço: pausa - Esq/Dir: velocidade - Esc: sai";

/// Our lines in the credits (P6-67) and how far below [`CREDITS_TOP`] each is; the last one is the repository's address.
const OUR_CREDITS: [(&str, Face, i32); 3] = [
    ("Versão em Rust", Face::Title, 0),
    ("Pedro Walter e Claude", Face::Head, 38),
    (env!("CARGO_PKG_REPOSITORY"), Face::Entry, 66),
];
/// Their place: the bare wall below the original's animation, which is drawn from (464, 155) to (784, 395)
/// (`rl_game::video::credits_step`), and around its middle. The window's ledge ends at 437.
const CREDITS_MIDDLE: i32 = 464 + 320 / 2;
const CREDITS_TOP: i32 = 440;
const CREDITS_WIDTH: i32 = 320;

/// What happens to a key event the host looked at.
#[derive(PartialEq)]
enum Host {
    /// The game gets it.
    Pass,
    /// The host used it; the key's state still reaches the game (WASD sets the arrows from it).
    Drop,
    /// The host used it; the game does not see the key held until it is released.
    HoldBack,
}

pub struct Frontend {
    /// Text being typed in the host-address prompt or the console, when one is open.
    prompt: Option<String>,
    /// The open prompt is the debug console (the key left of 1) rather than the host-address one.
    console: bool,
    /// The volume options (F10), when open.
    options: Option<Options>,
    /// The first launch's question about the rules, until it is answered.
    question: Option<Question>,
    /// The campaign screens, when open.
    screens: Option<Screens>,
    /// What the player chose in them, for the driver.
    action: Option<Action>,
    /// A recording is watched: the screens it was chosen in wait behind it.
    pub watching: bool,
    /// What shows over it while it plays.
    pub strip: Option<Strip>,
    /// `RL_RULES` set the rules of this run: the options show them and cannot change them.
    rules_locked: bool,
    /// The on/off switches of the options menu.
    prefs: Prefs,
    /// The same as they were last saved.
    saved: Prefs,
    /// Whether the run plays in campaigns, and if so, whether one is open: then the rules of the panel are its own,
    /// and [`Frontend::new_campaigns`] keeps those of `options.txt`.
    campaign: Option<bool>,
    /// The rules in `options.txt`, for campaigns to come: the profile and fix C40.
    new_campaigns: (Option<Profile>, bool),
    /// W/A/S/D scroll the map like the arrow keys (`RL_WASD=1`, toggled with Alt+W).
    wasd: bool,
    /// `RL_GRAB`: confine the pointer to the window.
    grab: bool,
    /// What the players of a network game write to each other (P6-84).
    chat: Chat,
    /// The window settings (hidden pointer, grab, saved full screen) have been applied.
    started: bool,
    /// The frame looks like the in-game view (the game draws its own pointer on the map only).
    pub ingame: bool,
    /// The original's credits show, and our lines with them.
    pub credits: bool,
    /// The code others join by, in the lobby of the player who hosts over a relay (P6-50).
    pub code: Option<String>,
    /// Keys (virtual-key codes, mouse buttons included) the host consumed: the game does not see
    /// them held until they are released (and not in the tick of the release either).
    held_back: [bool; 256],
    /// Left/right Ctrl and Alt, followed through the key events in order.
    ctrl: [bool; 2],
    alt: [bool; 2],
    mixer: crate::audio::Shared,
    /// The game's fonts and pictures for the panels, once one was drawn.
    look: Option<Look>,
    /// The host layer (RGBA, transparent where the game shows through).
    layer: Vec<u8>,
}

impl Frontend {
    pub fn new(mixer: crate::audio::Shared, prefs: Prefs) -> Frontend {
        Frontend {
            prompt: None,
            console: false,
            options: None,
            question: None,
            screens: None,
            action: None,
            watching: false,
            strip: None,
            rules_locked: false,
            prefs,
            saved: prefs,
            campaign: None,
            new_campaigns: (prefs.rules, prefs.c40),
            wasd: std::env::var_os("RL_WASD").is_some(),
            grab: std::env::var_os("RL_GRAB").is_some(),
            chat: Chat::default(),
            started: false,
            ingame: false,
            credits: false,
            code: None,
            held_back: [false; 256],
            ctrl: [false; 2],
            alt: [false; 2],
            mixer,
            look: None,
            layer: Vec::new(),
        }
    }

    /// Asks the player which rules to play by before the game starts.
    pub fn ask_rules(&mut self) {
        self.question = Some(Question::default());
    }

    /// The question is open: the game must not run.
    pub fn asking(&self) -> bool {
        self.question.is_some()
    }

    /// `RL_RULES` set the rules of this run.
    pub fn lock_rules(&mut self) {
        self.rules_locked = true;
    }

    /// The run plays in campaigns, and one is open or not. The panel shows and changes the rules of the open one,
    /// `rules` once they are settled; else those for new campaigns.
    pub fn campaign(&mut self, open: bool, rules: Option<Rules>) {
        self.campaign = Some(open);
        let (profile, c40) = match rules.filter(|_| open) {
            Some(r) => (Some(r.profile), if r.profile == Profile::Fixed { !r.c40_off } else { self.new_campaigns.1 }),
            None => self.new_campaigns,
        };
        for p in [&mut self.prefs, &mut self.saved] {
            (p.rules, p.c40) = (profile, c40);
        }
    }

    /// The rules for new campaigns, once the player has chosen any.
    pub fn new_campaigns(&self) -> Option<Rules> {
        self.new_campaigns.0.map(|p| Rules::new(p, self.new_campaigns.1))
    }

    /// The options are open: what they show stays as it is until they close.
    pub fn choosing(&self) -> bool {
        self.options.is_some()
    }

    /// Opens the campaign screen behind this entry of the one-player menu.
    pub fn open_screens(&mut self, m: &dyn Backend, entry: u8) {
        let running = m.core().rules;
        let rules = if self.rules_locked { running } else { self.new_campaigns().unwrap_or(running) };
        self.screens = Some(Screens::open(entry, &m.core().vfs.overlay, rules, self.rules_locked));
        if entry == campaign_menu::RECORDINGS {
            self.read_recordings(m);
        }
    }

    /// Has the open screens show the recordings there are.
    pub fn read_recordings(&mut self, m: &dyn Backend) {
        let items = recordings_screen::items(m.core(), self.fixed_rules(m));
        let on = self.recording();
        if let Some(s) = self.screens.as_mut() {
            s.show_recordings(items, on);
        }
    }

    /// The rules of this run, if they may not change.
    pub fn fixed_rules(&self, m: &dyn Backend) -> Option<Rules> {
        self.rules_locked.then_some(m.core().rules)
    }

    /// Whether the player wants the next games recorded.
    pub fn recording(&self) -> bool {
        self.saved.record
    }

    /// The campaign screens, if they are open.
    pub fn screens(&mut self) -> Option<&mut Screens> {
        self.screens.as_mut()
    }

    pub fn close_screens(&mut self) {
        self.screens = None;
    }

    /// What the player chose in the campaign screens, once.
    pub fn take_action(&mut self) -> Option<Action> {
        self.action.take()
    }

    fn answered(&mut self, answer: Answer) {
        match answer {
            Answer::Stay => {}
            Answer::Close => self.screens = None,
            Answer::Do(a) => self.action = Some(*a),
        }
    }

    /// The rules the player has chosen and closed the options on, if any.
    pub fn chosen_rules(&self) -> Option<Rules> {
        self.saved.rules.map(|p| Rules::new(p, self.saved.c40))
    }

    /// Minutes between autosaves, 0: none.
    pub fn autosave(&self) -> u8 {
        self.saved.autosave
    }

    /// The answer to the question: the rules of this run from now on, saved for the next ones.
    fn answer(&mut self, m: &mut dyn Backend, profile: Profile) {
        self.question = None;
        self.prefs.rules = Some(profile);
        self.new_campaigns.0 = Some(profile);
        let rules = Rules::new(profile, self.prefs.c40);
        if let Err(e) = m.core_mut().set_rules(rules) {
            eprintln!("error: {e}");
        }
        eprintln!("rules profile: {} (the player's answer)", rules.name());
        self.save_options(m);
    }

    /// A prompt, the options menu, the campaign screens or the question takes all input while it is open (the game keeps
    /// running, but for the question).
    fn modal(&self) -> bool {
        self.prompt.is_some() || self.options.is_some() || self.question.is_some() || self.screens.is_some()
    }

    /// Handles the host side of one tick of input and returns the input the guest gets.
    pub fn filter(&mut self, m: &mut dyn Backend, input: &Input, win: &mut Window) -> Input {
        self.start(win);
        if m.core().ui.want_host_address && self.prompt.is_none() {
            self.console = false;
            m.core_mut().ui.want_host_address = false;
            // A scripted copy of a pair has its address, and is not kept waiting because the other came up a moment later.
            if m.core().lockstep.is_none() {
                self.prompt = Some(m.core().ui.last_host.clone());
            }
        }
        m.core_mut().block_edges = !self.prefs.edge_scroll && self.ingame;
        // Fix C20: only the host's setting counts (its start frame tells the others).
        m.core_mut().netsync.ai_option = self.prefs.net_ai;
        self.refocus(input);
        let now = Instant::now();
        self.chat.tick(m.core_mut(), now);
        let typing_before = self.typed_for_chat(m, input);
        let modal_before = self.modal();
        // Text first: within one tick, characters are normally typed before Enter.
        if let Some(text) = self.prompt.as_mut() {
            let console = self.console;
            text.extend(
                input
                    .text
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || ".:-_[]".contains(*c) || (console && *c == ' ')),
            );
        }
        if self.options.is_none()
            && self.prompt.is_none()
            && let Some(s) = self.screens.as_mut()
        {
            s.text(&input.text);
        }
        let mut out = Input {
            mouse: input.mouse,
            wheel: input.wheel,
            modifiers: input.modifiers,
            focus_gained: input.focus_gained,
            quit_requested: input.quit_requested,
            ..Input::default()
        };
        // Hidden from the game this tick: held back before, or during the tick.
        let mut hidden = self.held_back;
        // Such a key types into the game no more than it is pressed there.
        let mut repeats = false;
        for ev in &input.key_events {
            self.track_modifiers(ev);
            // Nor does the game hear that a key repeats or came up that it never saw go down.
            let unseen = (!ev.down || ev.repeat) && ev.vk.is_some_and(|vk| self.held_back[usize::from(vk)]);
            repeats |= unseen && ev.down;
            let host = self.host_key(m, win, ev);
            if let Some(vk) = ev.vk.map(usize::from) {
                if !ev.down {
                    self.held_back[vk] = false;
                } else if host == Host::HoldBack {
                    self.held_back[vk] = true;
                    hidden[vk] = true;
                }
            }
            if host == Host::Pass && !unseen {
                out.key_events.push(*ev);
            }
        }
        if modal_before || self.modal() {
            self.modal_mouse(m, input, win, &mut hidden);
        } else {
            out.mouse_moved = input.mouse_moved;
            out.mouse_events = input.mouse_events.clone();
            // Not while a prompt opens: the console key's own character comes with that tick. The chat's too.
            if !typing_before && !self.chat.typing() && !repeats {
                out.text = input.text.clone();
            }
        }
        for ev in input.mouse_events.iter().filter(|e| !e.down) {
            self.held_back[ev.button.vk() as usize] = false;
        }
        for ((o, &k), &h) in out.keys.iter_mut().zip(&input.keys).zip(&hidden) {
            *o = k && !h;
        }
        for b in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            out.mouse_buttons[b.index()] = input.mouse_buttons[b.index()] && !hidden[b.vk() as usize];
        }
        // The game polls the arrow keys for scrolling, so WASD only has to set their state.
        if self.wasd {
            for (letter, arrow) in [(b'W', VK_UP), (b'A', VK_LEFT), (b'S', VK_DOWN), (b'D', VK_RIGHT)] {
                out.keys[arrow] |= out.keys[letter as usize];
                out.keys[letter as usize] = false;
            }
        }
        out
    }

    /// Gives the line of the chat what was typed, if it is open.
    fn typed_for_chat(&mut self, m: &dyn Backend, input: &Input) -> bool {
        if !self.chat.typing() {
            return false;
        }
        let width = frame_size(m).0;
        let held = chat::KEY.to_vk().is_some_and(|vk| input.keys[usize::from(vk)]);
        let again = input.key_events.iter().any(|e| e.key == Some(chat::KEY) && e.repeat);
        self.look(m);
        if let Some(look) = &self.look {
            self.chat.typed(&input.text, look, width, held, again);
        }
        true
    }

    /// Applies the window settings, once.
    fn start(&mut self, win: &mut Window) {
        if self.started {
            return;
        }
        self.started = true;
        // The game draws its own pointer; grabbing is opt-in (`RL_GRAB`).
        win.set_cursor_hidden(true);
        win.set_grab(self.grab);
        if self.prefs.fullscreen {
            win.set_fullscreen(true);
        }
    }

    /// Alt+Tab away: the Alt release went to another window, so start again from what the tracker holds now.
    fn refocus(&mut self, input: &Input) {
        if input.focus_gained {
            self.ctrl = [input.keys[0x11]; 2];
            self.alt = [input.keys[0x12]; 2];
        }
    }

    /// One tick of host input while a recording plays: what it does to the playback. The game gets none of it.
    pub fn watch(&mut self, m: &dyn Backend, input: &Input, win: &mut Window) -> Vec<Control> {
        self.start(win);
        self.refocus(input);
        let mut out = Vec::new();
        for ev in &input.key_events {
            self.track_modifiers(ev);
            let Some(vk) = ev.vk.map(usize::from) else { continue };
            // What is still down when the menu comes back is not for it.
            self.held_back[vk] = ev.down;
            if !ev.down || ev.repeat {
                continue;
            }
            match ev.key {
                Some(Key::Enter) if self.alt.contains(&true) => self.toggle_fullscreen(m, win),
                Some(Key::Escape) => out.push(Control::Leave),
                Some(Key::Space) => out.push(Control::Pause),
                Some(Key::Right) => out.push(Control::Faster),
                Some(Key::Left) => out.push(Control::Slower),
                _ => {}
            }
        }
        for ev in &input.mouse_events {
            self.held_back[ev.button.vk() as usize] = ev.down;
        }
        out
    }

    fn track_modifiers(&mut self, ev: &KeyEvent) {
        match ev.key {
            Some(Key::LCtrl) => self.ctrl[0] = ev.down,
            Some(Key::RCtrl) => self.ctrl[1] = ev.down,
            Some(Key::LAlt) => self.alt[0] = ev.down,
            Some(Key::RAlt) => self.alt[1] = ev.down,
            _ => {}
        }
    }

    /// Handles the keys the host owns.
    fn host_key(&mut self, m: &mut dyn Backend, win: &mut Window, ev: &KeyEvent) -> Host {
        let Some(key) = ev.key else { return Host::Pass };
        let press = ev.down && !ev.repeat;
        if self.prompt.is_some() {
            if ev.down {
                self.prompt_key(m, key, press);
            }
            return Host::HoldBack;
        }
        if self.options.is_some() {
            if ev.down {
                self.options_key(m, win, key);
            }
            return Host::HoldBack;
        }
        if self.question.is_some() {
            // Full screen works already; nothing else of the host's keys does.
            if key == Key::Enter && self.alt.contains(&true) && press {
                self.toggle_fullscreen(m, win);
            } else if press {
                self.question_key(m, key);
            }
            return Host::HoldBack;
        }
        if self.screens.is_some() {
            if key == Key::Enter && self.alt.contains(&true) {
                if press {
                    self.toggle_fullscreen(m, win);
                }
            } else if let Some(s) = self.screens.as_mut().filter(|_| ev.down) {
                // A key held repeats in a list and in the name, but confirms and goes back once.
                if press || !matches!(key, Key::Enter | Key::NumpadEnter | Key::Escape) {
                    let answer = s.key(key);
                    self.answered(answer);
                }
            }
            return Host::HoldBack;
        }
        let (ctrl, alt) = (self.ctrl.contains(&true), self.alt.contains(&true));
        if self.chat.typing() {
            // The mouse is still the game's.
            if key == Key::Enter && alt {
                if press {
                    self.toggle_fullscreen(m, win);
                }
            } else if ev.down {
                self.chat.key(m.core_mut(), key, press, Instant::now());
            } else if ev.vk.is_some_and(|vk| !self.held_back[usize::from(vk)]) {
                // The game saw it go down before the line opened.
                return Host::Pass;
            }
            return Host::HoldBack;
        }
        match key {
            chat::KEY if press && !ctrl && !alt && self.chat.open(m.core()) => {}
            Key::F10 if press => {
                let mission = crate::campaign::on_screen(m.core_mut());
                self.options = Some(Options {
                    wall: !mission && self.look(m).has_art(),
                    menu: crate::campaign::in_menus(m.core_mut()),
                    running: m.core().rules,
                    locked: self.rules_locked,
                    campaign: self.campaign.is_some(),
                    new_campaigns: self.campaign == Some(false),
                    mission,
                    skirmish: mission && crate::campaign::in_skirmish(m.core_mut()),
                    ..Options::default()
                });
            }
            Key::Backquote if press => {
                self.console = true;
                self.prompt = Some(String::new());
            }
            // Ctrl +/-: the frame rate, in steps of 5.
            Key::Equal | Key::NumpadAdd | Key::Minus | Key::NumpadSubtract if ctrl && press => {
                let up = matches!(key, Key::Equal | Key::NumpadAdd);
                let fps = (win.fps().round() as i32 + if up { 5 } else { -5 }).clamp(5, 120);
                win.set_fps(fps as f64);
                m.core_mut().ui.toast(format!("Velocidade: {fps} quadros por segundo"));
            }
            // F1-F3: 1x, 1.5x, 2x. The original skipped frames to go faster; here the pace scales
            // instead. F4 is the game's own frame-skip toggle; it is swallowed.
            Key::F1 | Key::F2 | Key::F3 | Key::F4 => {
                let speed = match key {
                    Key::F1 => Some((1.0, "1x")),
                    Key::F2 => Some((1.5, "1,5x")),
                    Key::F3 => Some((2.0, "2x")),
                    _ => None,
                };
                if let (true, Some((speed, label))) = (press, speed) {
                    let st = m.core_mut();
                    st.speed = speed;
                    st.ui.toast(format!("Velocidade: {label}"));
                }
            }
            Key::Enter if alt && press => self.toggle_fullscreen(m, win),
            Key::W if alt && press => {
                self.wasd = !self.wasd;
                m.core_mut().ui.toast(if self.wasd { "WASD rola o mapa" } else { "WASD desligado" });
            }
            Key::W | Key::A | Key::S | Key::D if self.wasd => return Host::Drop,
            _ => return Host::Pass,
        }
        Host::HoldBack
    }

    /// The look of the panels, read from the game's files the first time.
    fn look(&mut self, m: &dyn Backend) -> &Look {
        let vfs = &m.core().vfs;
        self.look.get_or_insert_with(|| Look::read(|file| std::fs::read(vfs.resolve(file)?).ok()))
    }

    fn toggle_fullscreen(&mut self, m: &dyn Backend, win: &mut Window) {
        let fs = !win.is_fullscreen();
        self.prefs.fullscreen = fs;
        win.set_fullscreen(fs);
        self.save_options(m);
    }

    fn question_key(&mut self, m: &mut dyn Backend, key: Key) {
        let Some(q) = self.question.as_mut() else { return };
        match key {
            Key::Up => q.select(-1),
            Key::Down | Key::Tab => q.select(1),
            Key::Enter | Key::NumpadEnter => {
                if let Some(p) = q.confirm() {
                    self.answer(m, p);
                }
            }
            _ => {}
        }
    }

    fn question_mouse(&mut self, m: &mut dyn Backend, input: &Input) {
        let (w, h) = frame_size(m);
        let Some(q) = self.question.as_mut() else { return };
        if input.mouse_moved {
            m.core_mut().cursor = input.mouse;
            q.hover(w, h, input.mouse.0, input.mouse.1);
        }
        let click = input.mouse_events.iter().filter(|e| e.down && e.button == MouseButton::Left);
        if let Some(p) = click.filter_map(|e| Question::at(w, h, e.x, e.y)).next() {
            self.answer(m, p);
        }
    }

    fn prompt_key(&mut self, m: &mut dyn Backend, key: Key, press: bool) {
        let Some(text) = self.prompt.as_mut() else { return };
        match key {
            Key::Backquote if self.console && press => self.prompt = None,
            Key::Backspace => {
                text.pop();
            }
            Key::Enter | Key::NumpadEnter => {
                let t = text.trim().to_string();
                self.prompt = None;
                if self.console {
                    let r = m.console(&t);
                    m.core_mut().ui.toast(r);
                } else if !t.is_empty() {
                    m.core_mut().ui.last_host = t.clone();
                    m.core_mut().ui.submitted_host = Some(t);
                }
            }
            Key::Escape => self.prompt = None,
            _ => {}
        }
    }

    fn volumes(&self) -> crate::audio::Volumes {
        self.mixer.lock().map(|m| m.volumes).unwrap_or_default()
    }

    /// Applies volume and switch changes made in the options menu.
    fn options_changed(
        &mut self,
        vol: crate::audio::Volumes,
        before: (crate::audio::Volumes, Prefs),
        win: &mut Window,
    ) {
        if vol != before.0
            && let Ok(mut m) = self.mixer.lock()
        {
            m.volumes = vol;
        }
        if self.prefs.fullscreen != before.1.fullscreen {
            win.set_fullscreen(self.prefs.fullscreen);
        }
    }

    fn options_key(&mut self, m: &mut dyn Backend, win: &mut Window, key: Key) {
        let Some(o) = self.options.as_mut() else { return };
        let mut vol = self.mixer.lock().map(|m| m.volumes).unwrap_or_default();
        let before = (vol, self.prefs);
        let mut close = false;
        match key {
            Key::Up => o.select(-1),
            Key::Down | Key::Tab => o.select(1),
            Key::PageUp => o.turn(-1),
            Key::PageDown => o.turn(1),
            Key::Left => o.adjust(&mut vol, &mut self.prefs, -1),
            Key::Right => o.adjust(&mut vol, &mut self.prefs, 1),
            Key::Home | Key::End => {
                if let Some(i) = o.row().slider() {
                    *vol.slot(i) = if key == Key::Home { 0 } else { 100 };
                }
            }
            Key::Escape | Key::F10 | Key::Enter | Key::NumpadEnter => close = true,
            _ => {}
        }
        self.options_changed(vol, before, win);
        if close {
            self.options = None;
            self.save_options(m);
        }
    }

    /// Mouse input while a prompt or the options menu is open: the options take it, the game gets
    /// none (buttons pressed now stay hidden from it until released).
    fn modal_mouse(&mut self, m: &mut dyn Backend, input: &Input, win: &mut Window, hidden: &mut [bool; 256]) {
        for ev in input.mouse_events.iter().filter(|e| e.down) {
            self.held_back[ev.button.vk() as usize] = true;
            hidden[ev.button.vk() as usize] = true;
        }
        if self.question.is_some() {
            return self.question_mouse(m, input);
        }
        let (w, h) = frame_size(m);
        if self.options.is_none() {
            return self.screens_mouse(m, input, w, h);
        }
        let mut vol = self.volumes();
        let before = (vol, self.prefs);
        let Some(o) = self.options.as_mut() else { return };
        let mut close = false;
        for ev in input.mouse_events.iter().filter(|e| e.button == MouseButton::Left) {
            if ev.down && o.closes(w, h, ev.x, ev.y) {
                close = true;
            } else if ev.down {
                o.pointer(&mut vol, &mut self.prefs, w, h, ev.x, ev.y, true);
            } else {
                if o.drag.is_some() {
                    o.pointer(&mut vol, &mut self.prefs, w, h, ev.x, ev.y, false);
                }
                o.drag = None;
            }
        }
        if input.mouse_moved {
            let (x, y) = input.mouse;
            m.core_mut().cursor = (x, y);
            o.over_close = o.drag.is_none() && o.closes(w, h, x, y);
            if o.drag.is_some() {
                o.pointer(&mut vol, &mut self.prefs, w, h, x, y, false);
            }
        }
        self.options_changed(vol, before, win);
        if close {
            self.options = None;
            self.save_options(m);
        }
    }

    fn screens_mouse(&mut self, m: &mut dyn Backend, input: &Input, w: usize, h: usize) {
        if self.prompt.is_some() {
            return;
        }
        let Some(s) = self.screens.as_mut() else { return };
        if input.mouse_moved {
            m.core_mut().cursor = input.mouse;
            s.hover(w, h, input.mouse.0, input.mouse.1);
        }
        if input.wheel.1 != 0.0 {
            s.wheel(input.wheel.1);
        }
        let click = input.mouse_events.iter().find(|e| e.down && e.button == MouseButton::Left);
        if let Some(answer) = click.map(|e| s.click(w, h, e.x, e.y)) {
            self.answered(answer);
        }
    }

    fn save_options(&mut self, m: &dyn Backend) {
        self.saved = self.prefs;
        let mut prefs = self.prefs;
        match self.campaign {
            Some(true) => (prefs.rules, prefs.c40) = self.new_campaigns,
            _ => self.new_campaigns = (prefs.rules, prefs.c40),
        }
        let file = m.core().vfs.overlay.join(crate::options::FILE);
        let old = std::fs::read_to_string(&file).unwrap_or_default();
        let text = self.volumes().to_text() + &prefs.to_text();
        // The folder is not there yet at the first launch.
        let _ = std::fs::create_dir_all(&m.core().vfs.overlay);
        let _ = std::fs::write(file, crate::options::keep_unknown_lines(&old, &text));
    }

    /// The game draws its pointer only over the map; elsewhere (menus, bottom bar) the host draws one.
    fn host_cursor(&self, m: &dyn Backend) -> Option<(i32, i32)> {
        let (x, y) = m.core().cursor;
        if !self.watching && (self.options.is_some() || self.question.is_some() || self.screens.is_some()) {
            return Some((x, y));
        }
        (!(self.ingame && y < 545) || m.core().sys_cursor).then_some((x, y))
    }

    /// The host layer over a `w` x `h` frame: the arrow alone as a small sprite, or the whole frame
    /// when a prompt, the options or a toast is shown.
    pub fn overlay(&mut self, m: &dyn Backend, w: u32, h: u32) -> Option<Sprite<'_>> {
        let cursor = self.host_cursor(m);
        let toast = m.core().ui.toast.as_ref().filter(|(_, t)| t.elapsed().as_secs() < 8).map(|(s, _)| s.clone());
        let code = self.code.as_ref().filter(|_| !self.watching).map(|c| format!("{ROOM_CODE}{c}"));
        let notice = toast.into_iter().chain(code).reduce(|a, b| a + " - " + &b);
        // The game shows its credits at this size only. They leave the place to a panel or the console.
        let modal = self.modal() && !self.watching;
        let credits = self.credits && (w, h) == (800, 600) && !modal;
        let now = Instant::now();
        let chat = !self.watching && self.chat.visible(now);
        if !modal && self.strip.is_none() && notice.is_none() && !credits && !chat {
            let (x, y) = cursor?;
            self.layer.clear();
            self.layer.resize((ARROW * ARROW * 4) as usize, 0);
            overlay::draw_arrow(&mut self.layer, ARROW as usize, ARROW as usize, 0, 0);
            return Some(Sprite { rgba: &self.layer, w: ARROW, h: ARROW, x, y });
        }
        self.look(m);
        let (stride, rows) = (w as usize, h as usize);
        self.layer.clear();
        self.layer.resize(stride * rows * 4, 0);
        let Some(look) = &self.look else { return None };
        let mut pen = Pen { look, rgba: &mut self.layer, w: stride, h: rows };
        if credits {
            draw_credits(&mut pen);
        }
        if let Some(s) = &self.strip {
            draw_strip(&mut pen, s);
        }
        if chat {
            self.chat.draw(&mut pen, m.core(), now);
        }
        match &self.prompt {
            Some(text) if self.console => {
                let label = "CONSOLE - ENTER EXECUTA, ESC FECHA (AJUDA: help)";
                let rgba = &mut *pen.rgba;
                let bw = (overlay::text_width(label, 2) + 24).min(stride - 8);
                let (bx, by) = ((stride - bw) / 2, rows / 2 - 30);
                overlay::fill_rect(rgba, stride, bx, by, bw, 70, [20, 12, 8, 255]);
                overlay::fill_rect(rgba, stride, bx, by, bw, 2, [220, 170, 90, 255]);
                overlay::fill_rect(rgba, stride, bx, by + 68, bw, 2, [220, 170, 90, 255]);
                overlay::draw_text(rgba, stride, bx + 12, by + 12, label, 2, [230, 200, 140, 255]);
                overlay::draw_text(rgba, stride, bx + 12, by + 40, &format!("{text}_"), 3, [255, 255, 255, 255]);
            }
            Some(text) => pen.text_box(if m.core().com.dplay.net.has_relay() { ASK_CODE } else { ASK_ADDRESS }, text),
            None => {}
        }
        if let Some(s) = self.screens.as_ref().filter(|_| !self.watching) {
            s.draw(&mut pen);
        }
        if let Some(o) = &self.options {
            let mut vol = self.mixer.lock().map(|m| m.volumes).unwrap_or_default();
            o.draw(&mut pen, &mut vol, self.prefs);
        }
        if let Some(q) = &self.question {
            q.draw(&mut pen);
        }
        if let Some(t) = notice {
            pen.notice(&t);
        }
        if let Some((cx, cy)) = cursor {
            overlay::draw_arrow(pen.rgba, stride, rows, cx, cy);
        }
        Some(Sprite { rgba: &self.layer, w, h, x: 0, y: 0 })
    }
}

fn draw_strip(pen: &mut Pen, s: &Strip) {
    let left = if s.paused { PAUSED.to_string() } else { format!("{}x", s.speed) };
    let percent = (u64::from(s.at) * 100 / u64::from(s.length.max(1))).min(100) as u8;
    let time = format!("{} / {}", clock::length(s.at), clock::length(s.length));
    pen.progress(&left, percent, &time, s.keys.then_some(WATCH_KEYS));
}

fn draw_credits(pen: &mut Pen) {
    for (text, face, below) in OUR_CREDITS {
        let text = text.trim_start_matches("https://");
        pen.fitted(CREDITS_MIDDLE, CREDITS_TOP + below, text, face, Ink::Plain, CREDITS_WIDTH);
    }
}

/// The size of the game's primary surface (800x600 until it has one).
fn frame_size(m: &dyn Backend) -> (usize, usize) {
    m.core().com.ddraw.screen().map_or((800, 600), |(s, _)| (s.w as usize, s.h as usize))
}

/// The in-game screen has a grey stone bar along the bottom (rows 545..600 of an 800x600 frame).
pub fn looks_ingame(w: u32, h: u32, pixels: &[u8], palette: &[[u8; 3]; 256]) -> bool {
    let (w, h) = (w as usize, h as usize);
    if (w, h) != (800, 600) || pixels.len() < w * h {
        return false;
    }
    let grey = (0..20).filter(|i| {
        let [r, g, b] = palette[pixels[590 * w + 300 + i * 9] as usize].map(i32::from);
        (r - g).abs() < 16 && (g - b).abs() < 16 && (50..170).contains(&r)
    });
    grey.count() >= 12
}

#[cfg(test)]
mod tests {
    use super::*;
    use rl_hybrid::core::rd_bytes;
    use rl_hybrid::testing::{Idle, bare_core};
    use rl_platform::InputTracker;
    use std::time::Duration;

    fn idle() -> Idle {
        Idle::new(bare_core())
    }

    /// One tick: host events in, filtered input out.
    struct Rig {
        fe: Frontend,
        m: Idle,
        win: Window,
        tr: InputTracker,
        t: Duration,
    }

    impl Rig {
        fn new() -> Rig {
            let fe = Frontend::new(Default::default(), Prefs::default());
            Rig { fe, m: idle(), win: Window::default(), tr: InputTracker::default(), t: Duration::ZERO }
        }

        fn keys(&mut self, keys: &[(Key, bool)]) -> Input {
            for &(k, down) in keys {
                self.tr.push_key(k, down, false);
            }
            self.tick()
        }

        fn press(&mut self, keys: &[Key]) -> Input {
            let seq: Vec<_> = keys.iter().flat_map(|&k| [(k, true), (k, false)]).collect();
            self.keys(&seq)
        }

        fn click(&mut self, b: MouseButton, down: bool, x: i32, y: i32) {
            self.t += Duration::from_secs(1);
            self.tr.push_mouse_button(b, down, x, y, self.t, false);
        }

        fn tick(&mut self) -> Input {
            let input = self.tr.finish_tick();
            self.fe.filter(&mut self.m, &input, &mut self.win)
        }
    }

    fn vks(i: &Input) -> Vec<(Option<u8>, bool)> {
        i.key_events.iter().map(|e| (e.vk, e.down)).collect()
    }

    #[test]
    fn ingame_view_is_recognised_by_the_stone_bar() {
        let mut pal = [[0u8; 3]; 256];
        pal[1] = [100, 100, 100];
        pal[2] = [200, 40, 40];
        pal[3] = [10, 10, 10];
        let bar = |c: u8| {
            let mut px = vec![0u8; 800 * 600];
            px[590 * 800..591 * 800].fill(c);
            px
        };
        assert!(looks_ingame(800, 600, &bar(1), &pal));
        assert!(!looks_ingame(800, 600, &bar(2), &pal), "coloured menu");
        assert!(!looks_ingame(800, 600, &bar(3), &pal), "too dark");
        assert!(!looks_ingame(640, 480, &[1; 640 * 480], &pal), "only the 800x600 layout is checked");
        assert!(!looks_ingame(800, 600, &[1; 10], &pal), "short buffer");
    }

    #[test]
    fn first_tick_hides_the_pointer_and_applies_saved_full_screen() {
        let mut r = Rig::new();
        r.fe.prefs.fullscreen = true;
        r.fe.grab = true;
        r.tick();
        assert!(r.win.is_cursor_hidden() && r.win.is_grabbed() && r.win.is_fullscreen());
    }

    #[test]
    fn game_keys_pass_and_host_keys_are_swallowed() {
        let mut r = Rig::new();
        let i = r.press(&[Key::Left, Key::Enter]);
        assert_eq!(vks(&i), [(Some(0x25), true), (Some(0x25), false), (Some(0x0d), true), (Some(0x0d), false)]);
        assert!(i.keys[0x25], "a short press stays latched for the tick");
        // F1-F4 never reach the game; F1-F3 set the speed.
        let i = r.press(&[Key::F3]);
        assert!(i.key_events.is_empty() && !i.keys[0x72]);
        assert_eq!(r.m.core.speed, 2.0);
        assert!(r.m.core.ui.toast.as_ref().is_some_and(|t| t.0.contains("2x")));
        r.press(&[Key::F2]);
        assert_eq!(r.m.core.speed, 1.5);
        let i = r.keys(&[(Key::F4, true)]);
        assert!(i.key_events.is_empty() && !i.keys[0x73], "held F4 stays hidden");
        let i = r.keys(&[(Key::F4, true)]);
        assert!(!i.keys[0x73]);
        r.keys(&[(Key::F4, false)]);
        r.press(&[Key::F1]);
        assert_eq!(r.m.core.speed, 1.0);
        // F11 is the game's own resolution key.
        assert_eq!(vks(&r.press(&[Key::F11])), [(Some(0x7a), true), (Some(0x7a), false)]);
    }

    #[test]
    fn ctrl_plus_minus_changes_the_frame_rate() {
        let mut r = Rig::new();
        let i = r.keys(&[(Key::LCtrl, true), (Key::NumpadAdd, true), (Key::NumpadAdd, false)]);
        assert_eq!(r.win.fps(), 35.0);
        assert_eq!(vks(&i), [(Some(0x11), true), (None, false)], "Ctrl itself reaches the game");
        r.keys(&[(Key::Minus, true), (Key::Minus, false), (Key::Minus, true)]);
        assert_eq!(r.win.fps(), 25.0);
        r.keys(&[(Key::LCtrl, false), (Key::Equal, true)]);
        assert_eq!(r.win.fps(), 25.0, "no Ctrl, no change");
        for _ in 0..30 {
            r.keys(&[(Key::RCtrl, true), (Key::Equal, true), (Key::Equal, false)]);
        }
        assert_eq!(r.win.fps(), 120.0, "capped");
        assert!(r.m.core.ui.toast.as_ref().is_some_and(|t| t.0.contains("120")));
    }

    #[test]
    fn alt_enter_toggles_full_screen_and_saves_it() {
        let mut r = Rig::new();
        let dir = std::env::temp_dir().join(format!("rl-fe-fs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        r.m.core.vfs.overlay = dir.clone();
        let i = r.keys(&[(Key::RAlt, true), (Key::Enter, true)]);
        assert!(r.win.is_fullscreen() && r.fe.prefs.fullscreen);
        assert!(!i.keys[0x0d] && vks(&i) == [(Some(0x12), true)], "Enter is swallowed");
        let saved = std::fs::read_to_string(dir.join(crate::options::FILE)).unwrap();
        assert!(Prefs::parse(&saved).fullscreen);
        r.keys(&[(Key::Enter, false), (Key::Enter, true)]);
        assert!(!r.win.is_fullscreen());
        // Alt+Tab away: the Alt release never arrives, so focus coming back forgets it.
        r.tr.push_vk(0x12, false);
        r.tr.push_focus_gained();
        r.tick();
        r.keys(&[(Key::Enter, false), (Key::Enter, true)]);
        assert!(!r.win.is_fullscreen(), "plain Enter after refocusing");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn wasd_is_opt_in_and_sets_the_arrow_state() {
        let mut r = Rig::new();
        let i = r.keys(&[(Key::W, true)]);
        assert!(i.keys[b'W' as usize] && !i.keys[VK_UP], "off by default");
        assert_eq!(vks(&i), [(Some(b'W'), true)]);
        r.keys(&[(Key::W, false), (Key::LAlt, true), (Key::W, true)]);
        assert!(r.fe.wasd);
        let i = r.tick();
        assert!(!i.keys[b'W' as usize] && !i.keys[VK_UP], "the W of Alt+W is held back");
        r.keys(&[(Key::W, false), (Key::LAlt, false)]);
        let i = r.keys(&[(Key::W, true), (Key::A, true)]);
        assert!(i.keys[VK_UP] && i.keys[VK_LEFT] && !i.keys[b'W' as usize]);
        assert!(i.key_events.iter().all(|e| e.key == Some(Key::LAlt)), "letters do not reach the game");
        let i = r.keys(&[(Key::W, false)]);
        assert!(!i.keys[VK_UP] && i.keys[VK_LEFT]);
    }

    #[test]
    fn console_and_host_prompts_take_all_input() {
        let mut r = Rig::new();
        // The key left of 1 opens the console; its own character is dropped.
        r.tr.push_text("'");
        let i = r.press(&[Key::Backquote]);
        assert!(r.fe.prompt.as_deref() == Some("") && i.text.is_empty() && i.key_events.is_empty());
        r.tr.push_text("poke 401000 9 1");
        r.click(MouseButton::Left, true, 5, 5);
        let i = r.press(&[Key::A]);
        assert!(i.key_events.is_empty() && i.mouse_events.is_empty() && i.text.is_empty());
        assert!(!i.keys[b'A' as usize] && !i.mouse_buttons[0] && !i.keys[1]);
        r.click(MouseButton::Left, false, 5, 5);
        r.press(&[Key::Enter]);
        assert_eq!(rd_bytes(&r.m, 0x40_1000, 1), [9]);
        assert!(r.fe.prompt.is_none());
        // The console key also closes it.
        r.press(&[Key::Backquote]);
        r.press(&[Key::Backquote]);
        assert!(r.fe.prompt.is_none());

        // The host-address prompt: asked for by the join screen, Backspace edits, Enter submits.
        r.m.core.ui.want_host_address = true;
        r.m.core.ui.last_host = "10.0.0.1".into();
        r.press(&[Key::Backspace]);
        r.tr.push_text("5 !");
        r.press(&[Key::Enter]);
        assert_eq!(r.m.core.ui.submitted_host.as_deref(), Some("10.0.0.5"));
        // Escape cancels; an empty answer submits nothing.
        r.m.core.ui.want_host_address = true;
        r.press(&[Key::Escape]);
        assert!(r.fe.prompt.is_none());
        r.m.core.ui.want_host_address = true;
        r.m.core.ui.submitted_host = None;
        r.m.core.ui.last_host.clear();
        r.press(&[Key::Enter]);
        assert!(r.m.core.ui.submitted_host.is_none());
        // Typed text reaches the game when nothing is open.
        r.tr.push_text("hi");
        assert_eq!(r.tick().text, "hi");
    }

    #[test]
    fn options_menu_takes_keys_and_mouse_and_saves() {
        let mut r = Rig::new();
        let vols = |r: &Rig| r.fe.mixer.lock().unwrap().volumes;
        r.press(&[Key::F10]);
        assert!(r.fe.options.is_some());
        r.press(&[Key::Left, Key::Down, Key::Left, Key::Left, Key::Left, Key::Down, Key::End, Key::Down, Key::Home]);
        r.click(MouseButton::Right, true, 400, 300);
        let i = r.tick();
        assert_eq!(vols(&r), crate::audio::Volumes { music: 95, hammer: 85, effects: 100, speech: 0 });
        assert!(i.key_events.is_empty() && i.mouse_events.is_empty() && !i.mouse_buttons[1] && !i.keys[2]);
        r.click(MouseButton::Right, false, 400, 300);
        r.tick();
        // Dragging: press on the first bar, move, release, move again.
        let (bx, by) = (crate::options::bar_x(800), crate::options::row_y(800, 600, 0) + 4);
        r.click(MouseButton::Left, true, bx + 100, by);
        r.tick();
        assert_eq!(vols(&r).music, 50);
        r.tr.push_mouse_move(bx + 40, by + 90);
        r.tick();
        assert_eq!(vols(&r).music, 20);
        r.click(MouseButton::Left, false, bx + 40, by + 90);
        r.tick();
        r.tr.push_mouse_move(bx + 190, by);
        r.tick();
        assert_eq!(vols(&r).music, 20, "a released drag stops following the mouse");
        assert_eq!(r.m.core.cursor, (bx + 190, by));
        // Escape closes and saves.
        let dir = std::env::temp_dir().join(format!("rl-fe-opt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        r.m.core.vfs.overlay = dir.clone();
        r.press(&[Key::Escape]);
        assert!(r.fe.options.is_none());
        let saved = std::fs::read_to_string(dir.join(crate::options::FILE)).unwrap();
        assert_eq!(crate::audio::Volumes::parse(&saved), vols(&r));
        r.press(&[Key::F10]);
        r.press(&[Key::F10]);
        assert!(r.fe.options.is_none(), "F10 toggles it closed again");
        // The switches: edge scroll off blocks the edges in game; full screen follows its row.
        r.fe.ingame = true;
        r.press(&[Key::F10, Key::Down, Key::Down, Key::Down, Key::Down, Key::Left, Key::Down, Key::Right, Key::Escape]);
        assert!(!r.fe.prefs.edge_scroll && r.fe.prefs.fullscreen && r.win.is_fullscreen());
        r.tick();
        assert!(r.m.core.block_edges, "the game no longer sees the pointer at the edges");
        // Fix C20: the last row but two, computer clans in a network game this copy hosts.
        assert!(!r.fe.prefs.net_ai && !r.m.core.netsync.ai_option);
        r.press(&[Key::F10, Key::Up, Key::Up, Key::Up, Key::Right, Key::Escape]);
        r.tick();
        assert!(r.fe.prefs.net_ai && r.m.core.netsync.ai_option);
        let saved = std::fs::read_to_string(dir.join(crate::options::FILE)).unwrap();
        assert_eq!(Prefs::parse(&saved), r.fe.prefs);
        // Autosave, the last row but one, and the recordings: they count once the panel closes.
        r.press(&[Key::F10, Key::Up, Key::Left, Key::Up, Key::Right]);
        assert!(!r.fe.prefs.record && r.fe.recording());
        assert_eq!((r.fe.prefs.autosave, r.fe.autosave()), (10, 5));
        r.press(&[Key::Escape]);
        assert_eq!((r.fe.autosave(), r.fe.recording()), (10, false));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// P6-66: what closes the panel with the mouse saves as Escape does, and the game does not see the click.
    #[test]
    fn a_click_closes_the_options_and_saves_them() {
        let mut r = Rig::new();
        let dir = std::env::temp_dir().join(format!("rl-fe-close-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        r.m.core.vfs.overlay = dir.clone();
        r.press(&[Key::F10, Key::PageDown, Key::Right]);
        let o = r.fe.options.as_ref().unwrap();
        assert!(!o.wall, "without the game's files it is a panel in the menus too");
        let y = (0..600).find(|&y| o.closes(800, 600, 400, y)).unwrap();
        r.tr.push_mouse_move(400, y);
        r.tick();
        assert!(r.fe.options.as_ref().unwrap().over_close);
        r.click(MouseButton::Left, true, 400, y - 1);
        r.tick();
        assert!(r.fe.options.is_some(), "just above it");
        r.click(MouseButton::Left, false, 400, y - 1);
        r.click(MouseButton::Left, true, 400, y);
        let i = r.tick();
        assert!(r.fe.options.is_none() && i.mouse_events.is_empty() && !i.mouse_buttons[0] && !i.keys[1]);
        let saved = std::fs::read_to_string(dir.join(crate::options::FILE)).unwrap();
        assert_eq!(Prefs::parse(&saved).rules, Some(Profile::Fixed));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_rules_pages_show_the_run_and_save_a_choice_for_the_next() {
        let mut r = Rig::new();
        let dir = std::env::temp_dir().join(format!("rl-fe-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(crate::options::FILE);
        std::fs::write(&file, "later=1\n").unwrap();
        r.m.core.vfs.overlay = dir.clone();
        // Opening and closing the menu gives no answer, and loses no line.
        r.press(&[Key::F10, Key::Escape]);
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.starts_with("later=1\n") && !saved.contains("rules="), "{saved}");
        r.press(&[Key::F10, Key::PageDown, Key::Right, Key::Down, Key::Left]);
        assert_eq!(r.fe.options.as_ref().map(|o| o.row()), Some(crate::options::Row::C40));
        r.press(&[Key::Home, Key::PageUp]);
        assert_eq!(r.fe.options.as_ref().map(|o| o.row()), Some(crate::options::Row::Music));
        r.press(&[Key::Escape]);
        assert_eq!((r.fe.prefs.rules, r.fe.prefs.c40), (Some(Profile::Fixed), false));
        assert_eq!(r.m.core.rules, Rules::default(), "from the next start on");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains("later=1\n") && saved.contains("rules=fixed\n") && saved.contains("c40=0\n"), "{saved}");
        // Under `RL_RULES` the rows cannot change.
        r.fe.lock_rules();
        r.press(&[Key::F10, Key::PageDown, Key::Left, Key::Down, Key::Right, Key::Escape]);
        assert_eq!((r.fe.prefs.rules, r.fe.prefs.c40), (Some(Profile::Fixed), false));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// P6-59: the panel's rules are the campaign's once it has begun; `options.txt` keeps those for new ones.
    #[test]
    fn the_rules_of_a_campaign_are_not_those_of_the_options_file() {
        let mut r = Rig::new();
        let dir = std::env::temp_dir().join(format!("rl-fe-campaign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        r.m.core.vfs.overlay = dir.clone();
        let saved = |r: &Rig| {
            let text = std::fs::read_to_string(dir.join(crate::options::FILE)).unwrap();
            let p = Prefs::parse(&text);
            (p.rules, p.c40, p.fullscreen, r.fe.chosen_rules().map(Rules::name))
        };
        let (fixed, original) = (Some(Profile::Fixed), Some(Profile::Original));
        // No campaign yet: the choice is for the one to come.
        r.fe.campaign(false, None);
        r.press(&[Key::F10, Key::PageDown, Key::Right, Key::Escape]);
        assert_eq!(saved(&r), (fixed, true, false, Some("fixed")));
        assert_eq!(r.fe.new_campaigns().map(Rules::name), Some("fixed"));
        // One without rules begins with these.
        r.fe.campaign(true, None);
        r.press(&[Key::F10, Key::PageDown, Key::Down, Key::Left]);
        let o = r.fe.options.as_ref().unwrap();
        assert!(o.campaign && !o.new_campaigns && !o.mission && r.fe.choosing());
        r.press(&[Key::Escape]);
        assert_eq!(saved(&r), (fixed, true, false, Some("fixed-no-c40")));
        r.press(&[Key::F10, Key::PageDown, Key::Left, Key::Up, Key::Right, Key::Escape]);
        assert_eq!(saved(&r), (fixed, true, true, Some("original")), "what is not a rule is saved");
        // Left again: the panel has those for new ones, and so has the file.
        r.fe.campaign(false, None);
        assert_eq!(r.fe.chosen_rules().map(Rules::name), Some("fixed"));
        r.press(&[Key::F10]);
        let o = r.fe.options.as_ref().unwrap();
        assert!(o.campaign && o.new_campaigns);
        r.press(&[Key::PageDown, Key::Down, Key::Left, Key::Escape]);
        assert_eq!(saved(&r), (fixed, false, true, Some("fixed-no-c40")));
        // A campaign that has other rules than the file.
        r.fe.campaign(true, Some(Rules::from(Profile::Original)));
        r.press(&[Key::F10, Key::Escape]);
        assert_eq!(saved(&r), (fixed, false, true, Some("original")));
        r.fe.campaign(true, Some(Rules::from(Profile::Fixed)));
        assert_eq!(r.fe.chosen_rules().map(Rules::name), Some("fixed"));
        // Neither the campaign nor the file had rules, and the player was asked: the answer is for both.
        r.fe = Frontend::new(Default::default(), Prefs::default());
        r.fe.campaign(false, None);
        r.fe.ask_rules();
        r.press(&[Key::Down, Key::Enter]);
        assert_eq!(saved(&r), (original, true, false, Some("original")));
        // In a mission.
        rl_game::layout::SCREEN_ID.set(&mut r.m.core, 0x12);
        r.press(&[Key::F10]);
        assert!(r.fe.options.as_ref().unwrap().mission);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_first_question_waits_for_an_answer_chosen_or_clicked() {
        let dir = std::env::temp_dir().join(format!("rl-fe-ask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut r = Rig::new();
        r.m.core.vfs.overlay = dir.clone();
        r.fe.ask_rules();
        // No default: Enter and Escape do nothing, and the game hears none of it.
        let i = r.press(&[Key::Enter, Key::Escape, Key::F10, Key::F3, Key::Backquote]);
        assert!(r.fe.asking() && r.fe.options.is_none() && r.fe.prompt.is_none() && i.key_events.is_empty());
        assert_eq!(r.m.core.speed, 1.0);
        let i = r.keys(&[(Key::LAlt, true), (Key::Enter, true)]);
        assert!(r.win.is_fullscreen() && r.fe.asking() && !i.keys[0x0d]);
        r.keys(&[(Key::Enter, false), (Key::LAlt, false)]);
        r.press(&[Key::Down, Key::Down, Key::Enter]);
        assert!(!r.fe.asking());
        assert_eq!(r.m.core.rules, Rules::from(Profile::Fixed));
        let saved = std::fs::read_to_string(dir.join(crate::options::FILE)).unwrap();
        assert_eq!(Prefs::parse(&saved).rules, Some(Profile::Fixed), "{saved}");

        // The mouse: a click outside does nothing, one on a box answers, and the game gets neither.
        let mut r = Rig::new();
        r.m.core.vfs.overlay = dir.clone();
        r.fe.ask_rules();
        r.click(MouseButton::Left, true, 3, 3);
        r.click(MouseButton::Left, false, 3, 3);
        r.tick();
        assert!(r.fe.asking());
        assert!(r.fe.overlay(&r.m, 800, 600).is_some_and(|s| s.w == 800));
        r.tr.push_mouse_move(400, 290);
        r.click(MouseButton::Left, true, 400, 290);
        let i = r.tick();
        assert!(!r.fe.asking() && i.mouse_events.is_empty() && !i.mouse_buttons[0] && !i.keys[1]);
        assert_eq!(r.m.core.rules, Rules::default());
        let saved = std::fs::read_to_string(dir.join(crate::options::FILE)).unwrap();
        assert_eq!(Prefs::parse(&saved).rules, Some(Profile::Original), "{saved}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// P6-51: the campaign screens take all input, and their choice waits for the driver.
    #[test]
    fn the_campaign_screens_take_the_keys_the_text_and_the_mouse() {
        let mut r = Rig::new();
        let dir = std::env::temp_dir().join(format!("rl-fe-screens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        r.m.core.vfs.overlay = dir.clone();
        let created = |r: &mut Rig| match r.fe.take_action() {
            Some(Action::Create { name, rules }) => Some((name, rules.name())),
            None => None,
            Some(a) => panic!("{a:?}"),
        };
        r.fe.campaign(false, None);
        r.fe.open_screens(&r.m, 0);
        // Neither the console nor the options open, and the game sees nothing.
        r.tr.push_text("'x");
        let i = r.press(&[Key::Backquote, Key::F10, Key::F3, Key::Backspace, Key::Backspace]);
        assert!(r.fe.prompt.is_none() && r.fe.options.is_none() && i.key_events.is_empty() && i.text.is_empty());
        assert_eq!(r.m.core.speed, 1.0);
        // Enter held says it once; with Alt it is the full screen.
        r.tr.push_key(Key::Enter, true, true);
        r.tick();
        assert_eq!(created(&mut r), None);
        r.keys(&[(Key::LAlt, true), (Key::Enter, true), (Key::Enter, false), (Key::LAlt, false)]);
        assert!(r.win.is_fullscreen());
        assert_eq!(created(&mut r), None);
        let i = r.press(&[Key::Enter]);
        assert!(!i.keys[0x0d]);
        // No choice was made in F10: the rules that run.
        assert_eq!(created(&mut r), Some(("Campanha 1".into(), "original")));
        assert_eq!(created(&mut r), None, "once");
        assert!(r.fe.screens().is_some(), "they stay until the driver has done it");
        // The mouse, on the start button; the pointer is drawn by the host over the whole frame.
        r.click(MouseButton::Left, true, 400, 400);
        r.tr.push_mouse_move(401, 401);
        let i = r.tick();
        assert!(i.mouse_events.is_empty() && !i.mouse_buttons[0]);
        assert_eq!(created(&mut r).map(|c| c.0).as_deref(), Some("Campanha 1"));
        assert_eq!(r.m.core.cursor, (401, 401));
        r.fe.ingame = true;
        assert!(r.fe.overlay(&r.m, 800, 600).is_some_and(|s| s.w == 800));
        r.click(MouseButton::Left, false, 401, 401);
        r.press(&[Key::Escape]);
        assert!(r.fe.screens().is_none() && created(&mut r).is_none());
        // The rules of F10 for new ones, whatever runs; `RL_RULES` wins.
        r.press(&[Key::F10, Key::PageDown, Key::Right, Key::Down, Key::Left, Key::Escape]);
        r.fe.open_screens(&r.m, 0);
        r.press(&[Key::Enter]);
        assert_eq!(created(&mut r).unwrap().1, "fixed-no-c40");
        r.fe.lock_rules();
        r.fe.open_screens(&r.m, 0);
        r.press(&[Key::Left, Key::Enter]);
        assert_eq!(created(&mut r).unwrap().1, "original");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// P6-46: while a recording plays the keys are for it alone, and the screens wait behind it.
    #[test]
    fn a_playback_takes_the_keys_and_covers_the_screens() {
        let mut r = Rig::new();
        let watch = |r: &mut Rig, keys: &[(Key, bool)]| {
            keys.iter().for_each(|&(k, down)| r.tr.push_key(k, down, false));
            let input = r.tr.finish_tick();
            r.fe.watch(&r.m, &input, &mut r.win)
        };
        r.fe.open_screens(&r.m, 2);
        r.fe.look = Some(crate::look::tests::made());
        let screens = r.fe.overlay(&r.m, 800, 600).unwrap().rgba.to_vec();
        r.fe.watching = true;
        assert_eq!(r.fe.overlay(&r.m, 800, 600).unwrap().w, ARROW, "the picture alone");
        let strip = Strip { paused: false, speed: 4, at: 30, length: 90, keys: false };
        r.fe.strip = Some(strip.clone());
        let playing = r.fe.overlay(&r.m, 800, 600).unwrap().rgba.to_vec();
        assert!(playing != screens && playing[(300 * 800 + 400) * 4 + 3] == 0, "the map shows");
        r.fe.strip = Some(Strip { paused: true, ..strip });
        assert!(r.fe.overlay(&r.m, 800, 600).unwrap().rgba != playing);

        let press = |k| [(k, true), (k, false)];
        assert_eq!(watch(&mut r, &press(Key::Space)), [Control::Pause]);
        assert_eq!(watch(&mut r, &[press(Key::Right), press(Key::Left)].concat()), [Control::Faster, Control::Slower]);
        assert_eq!(watch(&mut r, &[press(Key::F10), press(Key::A), press(Key::Backquote)].concat()), []);
        assert!(r.fe.options.is_none() && r.fe.prompt.is_none());
        r.tr.push_key(Key::Space, true, true);
        assert_eq!(watch(&mut r, &[]), [], "a key that repeats");
        // Escape still held when the menu is back is not the game's.
        assert_eq!(watch(&mut r, &[(Key::Escape, true)]), [Control::Leave]);
        (r.fe.watching, r.fe.strip) = (false, None);
        r.fe.close_screens();
        let i = r.tick();
        assert!(!i.keys[0x1b] && i.key_events.is_empty());
        r.keys(&[(Key::Escape, false)]);
        assert!(r.press(&[Key::Escape]).keys[0x1b], "the next one is");
    }

    #[test]
    fn overlay_draws_the_arrow_alone_or_a_full_layer() {
        let mut r = Rig::new();
        r.m.core.cursor = (30, 40);
        let s = r.fe.overlay(&r.m, 800, 600).unwrap();
        assert_eq!((s.w, s.h, s.x, s.y), (ARROW, ARROW, 30, 40));
        assert_eq!(&s.rgba[..4], &[0x10, 0x10, 0x10, 255], "tip pixel");
        // In game, the map (above the bar) has the game's own pointer.
        r.fe.ingame = true;
        assert!(r.fe.overlay(&r.m, 800, 600).is_none());
        r.m.core.cursor = (30, 560);
        assert!(r.fe.overlay(&r.m, 800, 600).is_some(), "the bottom bar gets the host arrow");
        // A toast or a prompt: one opaque layer over the whole frame.
        r.m.core.ui.toast("hello");
        r.fe.prompt = Some("abc".into());
        let s = r.fe.overlay(&r.m, 640, 480).unwrap();
        assert_eq!((s.w, s.h, s.x, s.y), (640, 480, 0, 0));
        let px = |x: usize, y: usize| &s.rgba[(y * 640 + x) * 4..(y * 640 + x) * 4 + 4];
        assert_eq!(px(8, 8), [20, 12, 8, 255], "toast background, made opaque");
        assert_eq!(px(639, 479)[3], 0, "transparent elsewhere");
        r.fe.prompt = None;
        // The code stays when the notice has gone (P6-50).
        r.m.core.ui.toast = None;
        r.fe.code = Some("K7QF-2MXR".into());
        assert_eq!(r.fe.overlay(&r.m, 640, 480).unwrap().w, 640);
        r.fe.code = None;
        assert_eq!(r.fe.overlay(&r.m, 640, 480).unwrap().w, ARROW);
        r.fe.console = true;
        r.fe.options = Some(Options::default());
        let s = r.fe.overlay(&r.m, 800, 600).unwrap();
        assert_eq!((s.w, s.h), (800, 600));
    }

    /// P6-67: our lines stand on the bare wall, beside nothing of the original's credits.
    #[test]
    fn our_lines_are_below_the_credits() {
        use crate::look::{Rect, tests::looks};
        let animation = Rect::new(464, 155, 320, 240);
        let wall = Rect::new(438, animation.y + animation.h, 800 - 438, 600 - (animation.y + animation.h));
        for look in looks() {
            let mut r = Rig::new();
            r.fe.look = Some(look);
            r.m.core.cursor = (0, 0);
            assert_eq!(r.fe.overlay(&r.m, 800, 600).unwrap().w, ARROW, "another screen");
            r.fe.credits = true;
            let s = r.fe.overlay(&r.m, 800, 600).unwrap();
            assert_eq!((s.w, s.h, s.x, s.y), (800, 600, 0, 0));
            let mut rows = [false; 600];
            for (i, _) in s.rgba.chunks(4).enumerate().filter(|(_, px)| px[3] != 0) {
                let (x, y) = (i as i32 % 800, i as i32 / 800);
                assert!(wall.has(x, y) || (x < ARROW as i32 && y < ARROW as i32), "{x},{y}");
                rows[y as usize] |= x >= wall.x;
            }
            let lines = rows.windows(2).filter(|w| !w[0] && w[1]).count();
            assert_eq!(lines, OUR_CREDITS.len(), "each line apart from the others");
            // A click is the game's, as without them.
            r.click(MouseButton::Left, true, CREDITS_MIDDLE, CREDITS_TOP);
            assert_eq!(r.tick().mouse_events.len(), 1);
            // The options cover the wall.
            r.fe.options = Some(Options { wall: true, ..Options::default() });
            let with = r.fe.overlay(&r.m, 800, 600).unwrap().rgba.to_vec();
            r.fe.credits = false;
            assert!(r.fe.overlay(&r.m, 800, 600).unwrap().rgba == with);
        }
        let text = OUR_CREDITS.map(|c| c.0).concat();
        assert!(text.ends_with("/rising-lands-rust") && !text.contains('@') && !text.contains(".git/"), "{text}");
    }
}
