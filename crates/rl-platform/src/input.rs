//! Keyboard, mouse, and text input types, Windows virtual-key mapping, click latching, and F09
//! double-click synthesis.

use std::time::Duration;

/// Maximum time between two left clicks to synthesise a double click (Windows default: 500 ms).
pub const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);

/// Maximum Manhattan/axis distance in game pixels between two clicks to synthesise a double click.
pub const DOUBLE_CLICK_DIST: i32 = 4;

/// Physical key identifier, independent of keyboard layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// Left arrow.
    Left,
    /// Up arrow.
    Up,
    /// Right arrow.
    Right,
    /// Down arrow.
    Down,
    /// Main Enter / Return key.
    Enter,
    /// Keypad Enter key.
    NumpadEnter,
    /// Escape.
    Escape,
    /// Space bar.
    Space,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Left Shift.
    LShift,
    /// Right Shift.
    RShift,
    /// Left Control.
    LCtrl,
    /// Right Control.
    RCtrl,
    /// Left Alt.
    LAlt,
    /// Right Alt / AltGr.
    RAlt,
    /// Delete.
    Delete,
    /// Insert.
    Insert,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Pause / Break.
    Pause,
    /// Caps Lock.
    CapsLock,
    /// Physical key left of `1` (console toggle).
    Backquote,
    /// Main `=` / `+` key.
    Equal,
    /// Main `-` / `_` key.
    Minus,
    /// Keypad `+`.
    NumpadAdd,
    /// Keypad `-`.
    NumpadSubtract,
    /// Letter `A`.
    A,
    /// Letter `B`.
    B,
    /// Letter `C`.
    C,
    /// Letter `D`.
    D,
    /// Letter `E`.
    E,
    /// Letter `F`.
    F,
    /// Letter `G`.
    G,
    /// Letter `H`.
    H,
    /// Letter `I`.
    I,
    /// Letter `J`.
    J,
    /// Letter `K`.
    K,
    /// Letter `L`.
    L,
    /// Letter `M`.
    M,
    /// Letter `N`.
    N,
    /// Letter `O`.
    O,
    /// Letter `P`.
    P,
    /// Letter `Q`.
    Q,
    /// Letter `R`.
    R,
    /// Letter `S`.
    S,
    /// Letter `T`.
    T,
    /// Letter `U`.
    U,
    /// Letter `V`.
    V,
    /// Letter `W`.
    W,
    /// Letter `X`.
    X,
    /// Letter `Y`.
    Y,
    /// Letter `Z`.
    Z,
    /// Top-row `0`.
    Digit0,
    /// Top-row `1`.
    Digit1,
    /// Top-row `2`.
    Digit2,
    /// Top-row `3`.
    Digit3,
    /// Top-row `4`.
    Digit4,
    /// Top-row `5`.
    Digit5,
    /// Top-row `6`.
    Digit6,
    /// Top-row `7`.
    Digit7,
    /// Top-row `8`.
    Digit8,
    /// Top-row `9`.
    Digit9,
    /// Function key `F1`.
    F1,
    /// Function key `F2`.
    F2,
    /// Function key `F3`.
    F3,
    /// Function key `F4`.
    F4,
    /// Function key `F5`.
    F5,
    /// Function key `F6`.
    F6,
    /// Function key `F7`.
    F7,
    /// Function key `F8`.
    F8,
    /// Function key `F9`.
    F9,
    /// Function key `F10`.
    F10,
    /// Function key `F11`.
    F11,
    /// Function key `F12`.
    F12,
    /// Keypad `0`.
    Numpad0,
    /// Keypad `1`.
    Numpad1,
    /// Keypad `2`.
    Numpad2,
    /// Keypad `3`.
    Numpad3,
    /// Keypad `4`.
    Numpad4,
    /// Keypad `5`.
    Numpad5,
    /// Keypad `6`.
    Numpad6,
    /// Keypad `7`.
    Numpad7,
    /// Keypad `8`.
    Numpad8,
    /// Keypad `9`.
    Numpad9,
}

impl Key {
    /// Returns the Windows virtual-key code (`VK_*`) for this key, if the game uses it.
    pub const fn to_vk(self) -> Option<u8> {
        vk_of(self)
    }

    /// Returns the canonical physical [`Key`] for a Windows virtual-key code, if mapped.
    pub const fn from_vk(vk: u8) -> Option<Key> {
        Some(match vk {
            0x08 => Key::Backspace,
            0x09 => Key::Tab,
            0x0d => Key::Enter,
            0x10 => Key::LShift,
            0x11 => Key::LCtrl,
            0x12 => Key::LAlt,
            0x13 => Key::Pause,
            0x14 => Key::CapsLock,
            0x1b => Key::Escape,
            0x20 => Key::Space,
            0x21 => Key::PageUp,
            0x22 => Key::PageDown,
            0x23 => Key::End,
            0x24 => Key::Home,
            0x25 => Key::Left,
            0x26 => Key::Up,
            0x27 => Key::Right,
            0x28 => Key::Down,
            0x2d => Key::Insert,
            0x2e => Key::Delete,
            b'0' => Key::Digit0,
            b'1' => Key::Digit1,
            b'2' => Key::Digit2,
            b'3' => Key::Digit3,
            b'4' => Key::Digit4,
            b'5' => Key::Digit5,
            b'6' => Key::Digit6,
            b'7' => Key::Digit7,
            b'8' => Key::Digit8,
            b'9' => Key::Digit9,
            b'A' => Key::A,
            b'B' => Key::B,
            b'C' => Key::C,
            b'D' => Key::D,
            b'E' => Key::E,
            b'F' => Key::F,
            b'G' => Key::G,
            b'H' => Key::H,
            b'I' => Key::I,
            b'J' => Key::J,
            b'K' => Key::K,
            b'L' => Key::L,
            b'M' => Key::M,
            b'N' => Key::N,
            b'O' => Key::O,
            b'P' => Key::P,
            b'Q' => Key::Q,
            b'R' => Key::R,
            b'S' => Key::S,
            b'T' => Key::T,
            b'U' => Key::U,
            b'V' => Key::V,
            b'W' => Key::W,
            b'X' => Key::X,
            b'Y' => Key::Y,
            b'Z' => Key::Z,
            0x60 => Key::Numpad0,
            0x61 => Key::Numpad1,
            0x62 => Key::Numpad2,
            0x63 => Key::Numpad3,
            0x64 => Key::Numpad4,
            0x65 => Key::Numpad5,
            0x66 => Key::Numpad6,
            0x67 => Key::Numpad7,
            0x68 => Key::Numpad8,
            0x69 => Key::Numpad9,
            0x70 => Key::F1,
            0x71 => Key::F2,
            0x72 => Key::F3,
            0x73 => Key::F4,
            0x74 => Key::F5,
            0x75 => Key::F6,
            0x76 => Key::F7,
            0x77 => Key::F8,
            0x78 => Key::F9,
            0x79 => Key::F10,
            0x7a => Key::F11,
            0x7b => Key::F12,
            _ => return None,
        })
    }
}

/// Maps a physical [`Key`] to its Windows virtual-key code (`VK_*`), including keypad digits.
pub const fn vk_of(key: Key) -> Option<u8> {
    Some(match key {
        Key::Left => 0x25,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
        Key::Enter | Key::NumpadEnter => 0x0d,
        Key::Escape => 0x1b,
        Key::Space => 0x20,
        Key::Tab => 0x09,
        Key::Backspace => 0x08,
        Key::LShift | Key::RShift => 0x10,
        Key::LCtrl | Key::RCtrl => 0x11,
        Key::LAlt | Key::RAlt => 0x12,
        Key::Delete => 0x2e,
        Key::Insert => 0x2d,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::Pause => 0x13,
        Key::CapsLock => 0x14,
        Key::A => b'A',
        Key::B => b'B',
        Key::C => b'C',
        Key::D => b'D',
        Key::E => b'E',
        Key::F => b'F',
        Key::G => b'G',
        Key::H => b'H',
        Key::I => b'I',
        Key::J => b'J',
        Key::K => b'K',
        Key::L => b'L',
        Key::M => b'M',
        Key::N => b'N',
        Key::O => b'O',
        Key::P => b'P',
        Key::Q => b'Q',
        Key::R => b'R',
        Key::S => b'S',
        Key::T => b'T',
        Key::U => b'U',
        Key::V => b'V',
        Key::W => b'W',
        Key::X => b'X',
        Key::Y => b'Y',
        Key::Z => b'Z',
        Key::Digit0 => b'0',
        Key::Digit1 => b'1',
        Key::Digit2 => b'2',
        Key::Digit3 => b'3',
        Key::Digit4 => b'4',
        Key::Digit5 => b'5',
        Key::Digit6 => b'6',
        Key::Digit7 => b'7',
        Key::Digit8 => b'8',
        Key::Digit9 => b'9',
        Key::F1 => 0x70,
        Key::F2 => 0x71,
        Key::F3 => 0x72,
        Key::F4 => 0x73,
        Key::F5 => 0x74,
        Key::F6 => 0x75,
        Key::F7 => 0x76,
        Key::F8 => 0x77,
        Key::F9 => 0x78,
        Key::F10 => 0x79,
        Key::F11 => 0x7a,
        Key::F12 => 0x7b,
        Key::Numpad0 => 0x60,
        Key::Numpad1 => 0x61,
        Key::Numpad2 => 0x62,
        Key::Numpad3 => 0x63,
        Key::Numpad4 => 0x64,
        Key::Numpad5 => 0x65,
        Key::Numpad6 => 0x66,
        Key::Numpad7 => 0x67,
        Key::Numpad8 => 0x68,
        Key::Numpad9 => 0x69,
        Key::Backquote | Key::Equal | Key::Minus | Key::NumpadAdd | Key::NumpadSubtract => return None,
    })
}

/// Mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// Primary (left) button (`VK_LBUTTON` = `0x01`).
    Left,
    /// Secondary (right) button (`VK_RBUTTON` = `0x02`).
    Right,
    /// Middle button (`VK_MBUTTON` = `0x04`).
    Middle,
}

impl MouseButton {
    /// Slot index (`0..3`) in [`Input::mouse_buttons`].
    pub const fn index(self) -> usize {
        match self {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
        }
    }

    /// Corresponding Windows virtual-key code (`VK_LBUTTON`, `VK_RBUTTON`, `VK_MBUTTON`).
    pub const fn vk(self) -> u8 {
        match self {
            MouseButton::Left => 1,
            MouseButton::Right => 2,
            MouseButton::Middle => 4,
        }
    }
}

/// Modifier key state for the current tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Either Shift key is held.
    pub shift: bool,
    /// Either Control key is held.
    pub ctrl: bool,
    /// Either Alt key is held.
    pub alt: bool,
}

/// A discrete keyboard press or release event observed during a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// Physical key, when known.
    pub key: Option<Key>,
    /// Windows virtual-key code, if mapped or supplied directly.
    pub vk: Option<u8>,
    /// `true` for key down, `false` for key up.
    pub down: bool,
    /// `true` for OS key-repeat events.
    pub repeat: bool,
}

/// A discrete mouse button event observed during a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    /// Button that changed state.
    pub button: MouseButton,
    /// `true` for button press, `false` for release.
    pub down: bool,
    /// `true` when a left press was synthesised (or explicitly sent) as a double click (`F09`).
    pub double_click: bool,
    /// Clamped X coordinate in game pixels.
    pub x: i32,
    /// Clamped Y coordinate in game pixels.
    pub y: i32,
}

/// Per-tick snapshot of all host input delivered to [`crate::App::tick`].
#[derive(Clone, Debug)]
pub struct Input {
    /// Current state of Windows virtual keys (`0..256`), including latched short presses.
    pub keys: [bool; 256],
    /// Key press and release events received since the previous tick.
    pub key_events: Vec<KeyEvent>,
    /// UTF-8 text committed via IME or keyboard text input during this tick.
    pub text: String,
    /// Current pointer position in game pixels, clamped to the active frame bounds.
    pub mouse: (i32, i32),
    /// `true` if pointer motion was reported during this tick.
    pub mouse_moved: bool,
    /// Button state indexed by [`MouseButton::index`] (`[Left, Right, Middle]`), with short clicks latched.
    pub mouse_buttons: [bool; 3],
    /// Mouse button transitions received during this tick.
    pub mouse_events: Vec<MouseEvent>,
    /// Accumulated scroll-wheel delta `(dx, dy)` for this tick.
    pub wheel: (f32, f32),
    /// Modifier key state at the start of the tick.
    pub modifiers: Modifiers,
    /// `true` if the window gained focus since the previous tick.
    pub focus_gained: bool,
    /// `true` if the user or script requested closing the application.
    pub quit_requested: bool,
}

impl Default for Input {
    fn default() -> Input {
        Input {
            keys: [false; 256],
            key_events: Vec::new(),
            text: String::new(),
            mouse: (0, 0),
            mouse_moved: false,
            mouse_buttons: [false; 3],
            mouse_events: Vec::new(),
            wheel: (0.0, 0.0),
            modifiers: Modifiers::default(),
            focus_gained: false,
            quit_requested: false,
        }
    }
}

impl Input {
    /// Returns `true` if the given Windows virtual-key code is currently down.
    pub fn is_vk_down(&self, vk: u8) -> bool {
        self.keys[vk as usize]
    }

    /// Returns `true` if the given physical key's mapped virtual-key is currently down.
    pub fn is_key_down(&self, key: Key) -> bool {
        key.to_vk().is_some_and(|vk| self.keys[vk as usize])
    }

    /// Returns `true` if `button` is currently down (including latched short clicks).
    pub fn is_mouse_down(&self, button: MouseButton) -> bool {
        self.mouse_buttons[button.index()]
    }
}

/// Stateful accumulator that normalizes raw backend events into deterministic per-tick [`Input`] snapshots.
///
/// Handles coordinate clamping, short-click latching (both keyboard and mouse), and F09 double-click
/// synthesis.
pub struct InputTracker {
    screen: (u32, u32),
    keys: [bool; 256],
    key_pressed_now: [bool; 256],
    key_late_release: [bool; 256],
    mouse: (i32, i32),
    mouse_moved: bool,
    mouse_buttons: [bool; 3],
    mouse_pressed_now: [bool; 3],
    mouse_late_release: [bool; 3],
    key_events: Vec<KeyEvent>,
    mouse_events: Vec<MouseEvent>,
    text: String,
    wheel: (f32, f32),
    focus_gained: bool,
    quit_requested: bool,
    last_left_click: Option<(Duration, (i32, i32))>,
    double_click_time: Duration,
    double_click_dist: i32,
}

impl Default for InputTracker {
    fn default() -> InputTracker {
        InputTracker::new(800, 600)
    }
}

impl InputTracker {
    /// Creates a new tracker clamped to `width x height` game pixels.
    pub fn new(width: u32, height: u32) -> InputTracker {
        InputTracker {
            screen: (width.max(1), height.max(1)),
            keys: [false; 256],
            key_pressed_now: [false; 256],
            key_late_release: [false; 256],
            mouse: (0, 0),
            mouse_moved: false,
            mouse_buttons: [false; 3],
            mouse_pressed_now: [false; 3],
            mouse_late_release: [false; 3],
            key_events: Vec::new(),
            mouse_events: Vec::new(),
            text: String::new(),
            wheel: (0.0, 0.0),
            focus_gained: false,
            quit_requested: false,
            last_left_click: None,
            double_click_time: DOUBLE_CLICK_TIME,
            double_click_dist: DOUBLE_CLICK_DIST,
        }
    }

    /// Updates the active frame dimensions used to clamp pointer coordinates.
    pub fn set_screen_size(&mut self, width: u32, height: u32) {
        self.screen = (width.max(1), height.max(1));
        self.mouse = self.clamp_point(self.mouse.0, self.mouse.1);
    }

    /// Clamps `(x, y)` to `[0, width - 1] x [0, height - 1]`.
    pub fn clamp_point(&self, x: i32, y: i32) -> (i32, i32) {
        let max_x = self.screen.0.saturating_sub(1) as i32;
        let max_y = self.screen.1.saturating_sub(1) as i32;
        (x.clamp(0, max_x), y.clamp(0, max_y))
    }

    /// Records a physical key transition.
    pub fn push_key(&mut self, key: Key, down: bool, repeat: bool) {
        let vk = key.to_vk();
        if let Some(code) = vk {
            self.record_vk(code, down);
        }
        self.key_events.push(KeyEvent { key: Some(key), vk, down, repeat });
    }

    /// Records a raw Windows virtual-key transition (used by scripts).
    pub fn push_vk(&mut self, vk: u8, down: bool) {
        self.record_vk(vk, down);
        self.key_events.push(KeyEvent { key: Key::from_vk(vk), vk: Some(vk), down, repeat: false });
    }

    fn record_vk(&mut self, vk: u8, down: bool) {
        let idx = vk as usize;
        if down {
            self.keys[idx] = true;
            self.key_pressed_now[idx] = true;
            self.key_late_release[idx] = false;
        } else if self.key_pressed_now[idx] {
            self.key_late_release[idx] = true;
        } else {
            self.keys[idx] = false;
        }
    }

    /// Appends committed text input for the current tick.
    pub fn push_text(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// Records pointer motion in game pixels (clamped to screen bounds).
    pub fn push_mouse_move(&mut self, x: i32, y: i32) {
        self.mouse = self.clamp_point(x, y);
        self.mouse_moved = true;
    }

    /// Forgets the previous left click, so that the next press cannot pair with it into a double click
    /// (scripts ask for double clicks explicitly).
    pub fn forget_last_click(&mut self) {
        self.last_left_click = None;
    }

    /// Records a mouse button transition at `(x, y)` at timestamp `at`.
    ///
    /// Consecutive left clicks within [`DOUBLE_CLICK_TIME`] and [`DOUBLE_CLICK_DIST`] automatically
    /// synthesise `double_click = true` (F09). Passing `force_double_click = true` also marks the event
    /// as a double click directly.
    pub fn push_mouse_button(
        &mut self,
        button: MouseButton,
        down: bool,
        x: i32,
        y: i32,
        at: Duration,
        force_double_click: bool,
    ) {
        let (cx, cy) = self.clamp_point(x, y);
        self.mouse = (cx, cy);
        let idx = button.index();
        let vk = button.vk() as usize;

        let mut dbl = false;
        if down {
            if button == MouseButton::Left {
                if force_double_click {
                    dbl = true;
                    self.last_left_click = None;
                } else if let Some((prev_t, (px, py))) = self.last_left_click
                    && at.saturating_sub(prev_t) <= self.double_click_time
                    && (cx - px).abs() <= self.double_click_dist
                    && (cy - py).abs() <= self.double_click_dist
                {
                    dbl = true;
                    self.last_left_click = None;
                } else {
                    self.last_left_click = Some((at, (cx, cy)));
                }
            }
            self.mouse_buttons[idx] = true;
            self.mouse_pressed_now[idx] = true;
            self.mouse_late_release[idx] = false;
            self.keys[vk] = true;
            self.key_pressed_now[vk] = true;
            self.key_late_release[vk] = false;
        } else {
            if self.mouse_pressed_now[idx] {
                self.mouse_late_release[idx] = true;
                self.key_late_release[vk] = true;
            } else {
                self.mouse_buttons[idx] = false;
                self.keys[vk] = false;
            }
        }
        self.mouse_events.push(MouseEvent { button, down, double_click: dbl, x: cx, y: cy });
    }

    /// Accumulates a mouse-wheel delta for this tick.
    pub fn push_wheel(&mut self, dx: f32, dy: f32) {
        self.wheel.0 += dx;
        self.wheel.1 += dy;
    }

    /// Notes that the window regained input focus.
    pub fn push_focus_gained(&mut self) {
        self.focus_gained = true;
    }

    /// Notes that a quit/close event was requested.
    pub fn push_quit(&mut self) {
        self.quit_requested = true;
    }

    /// Produces the [`Input`] snapshot for the current tick and prepares latches for the next tick.
    ///
    /// Call this once per tick immediately before invoking [`crate::App::tick`].
    pub fn finish_tick(&mut self) -> Input {
        let out = Input {
            keys: self.keys,
            key_events: std::mem::take(&mut self.key_events),
            text: std::mem::take(&mut self.text),
            mouse: self.mouse,
            mouse_moved: std::mem::replace(&mut self.mouse_moved, false),
            mouse_buttons: self.mouse_buttons,
            mouse_events: std::mem::take(&mut self.mouse_events),
            wheel: std::mem::replace(&mut self.wheel, (0.0, 0.0)),
            modifiers: Modifiers { shift: self.keys[0x10], ctrl: self.keys[0x11], alt: self.keys[0x12] },
            focus_gained: std::mem::replace(&mut self.focus_gained, false),
            quit_requested: self.quit_requested,
        };

        // Release any short clicks/presses that were latched for this tick.
        for i in 0..3 {
            if self.mouse_late_release[i] {
                self.mouse_buttons[i] = false;
                self.mouse_late_release[i] = false;
            }
            self.mouse_pressed_now[i] = false;
        }
        for i in 0..256 {
            if self.key_late_release[i] {
                self.keys[i] = false;
                self.key_late_release[i] = false;
            }
            self.key_pressed_now[i] = false;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_mapping_covers_letters_digits_fkeys_and_keypad() {
        assert_eq!(vk_of(Key::Left), Some(0x25));
        assert_eq!(vk_of(Key::Up), Some(0x26));
        assert_eq!(vk_of(Key::Right), Some(0x27));
        assert_eq!(vk_of(Key::Down), Some(0x28));
        assert_eq!(vk_of(Key::Enter), Some(0x0d));
        assert_eq!(vk_of(Key::NumpadEnter), Some(0x0d));
        assert_eq!(vk_of(Key::RShift), Some(0x10));
        assert_eq!(vk_of(Key::LCtrl), Some(0x11));
        assert_eq!(vk_of(Key::RAlt), Some(0x12));
        assert_eq!(vk_of(Key::Delete), Some(0x2e));
        assert_eq!(vk_of(Key::Insert), Some(0x2d));
        assert_eq!(vk_of(Key::Home), Some(0x24));
        assert_eq!(vk_of(Key::End), Some(0x23));
        assert_eq!(vk_of(Key::PageUp), Some(0x21));
        assert_eq!(vk_of(Key::PageDown), Some(0x22));
        assert_eq!(vk_of(Key::Pause), Some(0x13));
        assert_eq!(vk_of(Key::CapsLock), Some(0x14));
        assert_eq!(vk_of(Key::Space), Some(0x20));
        assert_eq!(vk_of(Key::Tab), Some(0x09));
        assert_eq!(vk_of(Key::Backspace), Some(0x08));
        assert_eq!(vk_of(Key::Escape), Some(0x1b));
        assert_eq!(vk_of(Key::A), Some(b'A'));
        assert_eq!(vk_of(Key::Z), Some(b'Z'));
        assert_eq!(vk_of(Key::Digit0), Some(b'0'));
        assert_eq!(vk_of(Key::Digit9), Some(b'9'));
        assert_eq!(vk_of(Key::F1), Some(0x70));
        assert_eq!(vk_of(Key::F12), Some(0x7b));
        assert_eq!(vk_of(Key::Numpad0), Some(0x60));
        assert_eq!(vk_of(Key::Numpad1), Some(0x61));
        assert_eq!(vk_of(Key::Numpad5), Some(0x65));
        assert_eq!(vk_of(Key::Numpad9), Some(0x69));
        assert_eq!(vk_of(Key::Backquote), None);
        assert_eq!(Key::from_vk(0x25), Some(Key::Left));
        assert_eq!(Key::from_vk(0x65), Some(Key::Numpad5));
        assert_eq!(Key::from_vk(0xff), None);
    }

    #[test]
    fn mouse_coordinates_are_clamped_to_active_resolution() {
        let mut t = InputTracker::new(800, 600);
        t.push_mouse_move(-50, 900);
        let inp = t.finish_tick();
        assert_eq!(inp.mouse, (0, 599));
        assert!(inp.mouse_moved);

        t.set_screen_size(640, 480);
        t.push_mouse_move(700, 500);
        let inp = t.finish_tick();
        assert_eq!(inp.mouse, (639, 479));
    }

    #[test]
    fn short_clicks_and_key_taps_are_latched_for_one_tick() {
        let mut t = InputTracker::new(800, 600);
        let t0 = Duration::from_millis(100);
        t.push_mouse_button(MouseButton::Left, true, 10, 20, t0, false);
        t.push_mouse_button(MouseButton::Left, false, 10, 20, t0, false);
        t.push_key(Key::Space, true, false);
        t.push_key(Key::Space, false, false);

        let tick1 = t.finish_tick();
        assert!(tick1.is_mouse_down(MouseButton::Left), "latched on tick 1");
        assert!(tick1.is_vk_down(1), "VK_LBUTTON latched on tick 1");
        assert!(tick1.is_key_down(Key::Space), "key tap latched on tick 1");
        assert_eq!(tick1.mouse_events.len(), 2);

        let tick2 = t.finish_tick();
        assert!(!tick2.is_mouse_down(MouseButton::Left), "released on tick 2");
        assert!(!tick2.is_vk_down(1));
        assert!(!tick2.is_key_down(Key::Space), "key released on tick 2");
    }

    #[test]
    fn double_clicks_are_synthesised_within_time_and_distance_f09() {
        let mut t = InputTracker::new(800, 600);
        // Pair within 500 ms and 4 px -> second press is a double click.
        t.push_mouse_button(MouseButton::Left, true, 100, 200, Duration::from_millis(100), false);
        t.push_mouse_button(MouseButton::Left, false, 100, 200, Duration::from_millis(120), false);
        t.push_mouse_button(MouseButton::Left, true, 103, 204, Duration::from_millis(350), false);
        // Third click immediately after is NOT another double click.
        t.push_mouse_button(MouseButton::Left, true, 103, 204, Duration::from_millis(400), false);
        let inp = t.finish_tick();
        assert!(!inp.mouse_events[0].double_click);
        assert!(inp.mouse_events[2].double_click);
        assert!(!inp.mouse_events[3].double_click);

        // Too far apart -> not a double click.
        t.push_mouse_button(MouseButton::Left, true, 120, 200, Duration::from_millis(450), false);
        // Too slow -> not a double click.
        t.push_mouse_button(MouseButton::Left, true, 120, 200, Duration::from_millis(1200), false);
        let inp = t.finish_tick();
        assert!(inp.mouse_events.iter().all(|e| !e.double_click));
    }

    #[test]
    fn text_wheel_modifiers_focus_and_quit_accumulate_per_tick() {
        let mut t = InputTracker::new(800, 600);
        t.push_key(Key::LCtrl, true, false);
        t.push_text("ab");
        t.push_text("c");
        t.push_wheel(0.0, 1.5);
        t.push_wheel(-1.0, 0.5);
        t.push_focus_gained();
        t.push_quit();

        let inp = t.finish_tick();
        assert_eq!(inp.text, "abc");
        assert_eq!(inp.wheel, (-1.0, 2.0));
        assert!(inp.modifiers.ctrl);
        assert!(!inp.modifiers.shift);
        assert!(inp.focus_gained);
        assert!(inp.quit_requested);

        let next = t.finish_tick();
        assert!(next.text.is_empty());
        assert_eq!(next.wheel, (0.0, 0.0));
        assert!(!next.focus_gained);
        assert!(next.modifiers.ctrl);
    }
}
