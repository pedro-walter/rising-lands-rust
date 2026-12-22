//! Input for the guest as window messages, and the requests the host side has for the user.
//! The window is `rl-platform`'s; the `rising-lands` binary turns its input into these messages.

use crate::core::Core;
use crate::core::Msg;
use std::time::Instant;

pub const HWND_MAIN: u32 = 0x1000;

pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_ACTIVATEAPP: u32 = 0x001c;

/// Requests from the host side that need the user (the game itself has no UI for them).
#[derive(Default)]
pub struct Ui {
    /// Set when a join screen found no sessions: ask for the host's address.
    pub want_host_address: bool,
    /// A short message shown for a few seconds.
    pub toast: Option<(String, Instant)>,
    /// Address typed by the user, waiting to be handed to the network layer.
    pub submitted_host: Option<String>,
    pub last_host: String,
}

impl Ui {
    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }
}

impl rl_host::dplay::Ui for Ui {
    fn toast(&mut self, text: String) {
        Ui::toast(self, text);
    }
    fn ask_host_address(&mut self) {
        self.want_host_address = true;
    }
}

pub fn post(c: &mut Core, message: u32, wparam: u32, lparam: u32) {
    c.msgs.push_back(Msg { hwnd: HWND_MAIN, message, wparam, lparam });
}

/// Synthesises input for scripted (headless) runs.
pub fn inject_mouse(c: &mut Core, x: i32, y: i32, button: Option<(bool, bool)>) {
    inject_mouse_msg(c, x, y, button, false)
}

/// `dbl` turns a left press into the double-click message.
pub fn inject_mouse_msg(c: &mut Core, x: i32, y: i32, button: Option<(bool, bool)>, dbl: bool) {
    c.cursor = (x, y);
    let lp = ((y as u32) << 16) | (x as u32 & 0xffff);
    match button {
        None => post(c, WM_MOUSEMOVE, 0, lp),
        Some((right, down)) => {
            c.keys[if right { 2 } else { 1 }] = down;
            let m = match (right, down) {
                (false, true) if dbl => WM_LBUTTONDBLCLK,
                (false, true) => WM_LBUTTONDOWN,
                (false, false) => WM_LBUTTONUP,
                (true, true) => WM_RBUTTONDOWN,
                (true, false) => WM_RBUTTONUP,
            };
            post(c, m, 0, lp);
        }
    }
}

pub fn inject_key(c: &mut Core, vk: u8, down: bool) {
    c.keys[vk as usize] = down;
    post(c, if down { WM_KEYDOWN } else { WM_KEYUP }, vk as u32, if down { 1 } else { 0xc000_0001 });
    if down && matches!(vk, 0x0d | 0x1b | 0x08 | 0x09) {
        post(c, WM_CHAR, vk as u32, 1);
    }
}

/// Tells the guest its window is active (done once the window exists).
pub fn activate(c: &mut Core) {
    post(c, WM_ACTIVATEAPP, 1, 0);
    post(c, WM_ACTIVATE, 1, 0);
    post(c, WM_SETFOCUS, 0, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msgs(c: &mut Core) -> Vec<(u32, u32, u32)> {
        c.msgs.drain(..).map(|m| (m.message, m.wparam, m.lparam)).collect()
    }

    #[test]
    fn injected_input_becomes_window_messages() {
        // No CPU: input is the core's alone.
        let d = std::env::temp_dir();
        let mut c = Core::new(&d, &d, &d);
        inject_mouse(&mut c, 10, 20, None);
        assert_eq!(c.cursor, (10, 20));
        inject_mouse(&mut c, 5, 6, Some((false, true)));
        inject_mouse(&mut c, 5, 6, Some((false, false)));
        inject_mouse(&mut c, 5, 6, Some((true, true)));
        inject_mouse(&mut c, 5, 6, Some((true, false)));
        inject_mouse_msg(&mut c, 7, 8, Some((false, true)), true);
        let lp = |x: u32, y: u32| (y << 16) | x;
        assert_eq!(
            msgs(&mut c),
            [
                (WM_MOUSEMOVE, 0, lp(10, 20)),
                (WM_LBUTTONDOWN, 0, lp(5, 6)),
                (WM_LBUTTONUP, 0, lp(5, 6)),
                (WM_RBUTTONDOWN, 0, lp(5, 6)),
                (WM_RBUTTONUP, 0, lp(5, 6)),
                (WM_LBUTTONDBLCLK, 0, lp(7, 8))
            ]
        );
        assert!(c.keys[1] && !c.keys[2]);
        inject_key(&mut c, 0x41, true);
        inject_key(&mut c, 0x41, false);
        inject_key(&mut c, 0x0d, true);
        assert_eq!(
            msgs(&mut c),
            [(WM_KEYDOWN, 0x41, 1), (WM_KEYUP, 0x41, 0xc000_0001), (WM_KEYDOWN, 0x0d, 1), (WM_CHAR, 0x0d, 1)]
        );
        activate(&mut c);
        assert_eq!(msgs(&mut c), [(WM_ACTIVATEAPP, 1, 0), (WM_ACTIVATE, 1, 0), (WM_SETFOCUS, 0, 0)]);
    }

    #[test]
    fn toast_replaces_the_previous_message() {
        let mut ui = Ui::default();
        ui.toast("one");
        ui.toast(String::from("two"));
        assert_eq!(ui.toast.as_ref().map(|t| t.0.as_str()), Some("two"));
    }

    #[test]
    fn the_network_layer_asks_the_user_through_the_ui() {
        let mut ui = Ui::default();
        rl_host::dplay::Ui::toast(&mut ui, "hello".into());
        assert_eq!(ui.toast.as_ref().unwrap().0, "hello");
        assert!(!ui.want_host_address);
        rl_host::dplay::Ui::ask_host_address(&mut ui);
        assert!(ui.want_host_address);
    }
}
