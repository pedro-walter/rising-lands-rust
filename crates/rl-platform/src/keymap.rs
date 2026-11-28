//! winit physical key codes to [`Key`]. Physical keys are layout-independent, so `Backquote` is the
//! key left of `1` on every layout (the console key).

use crate::input::Key;
use winit::keyboard::KeyCode;

/// Maps a winit physical [`KeyCode`] to the [`Key`] the game knows, if any.
pub fn key_from_winit(code: KeyCode) -> Option<Key> {
    use KeyCode as K;
    Some(match code {
        K::ArrowLeft => Key::Left,
        K::ArrowUp => Key::Up,
        K::ArrowRight => Key::Right,
        K::ArrowDown => Key::Down,
        K::Enter => Key::Enter,
        K::NumpadEnter => Key::NumpadEnter,
        K::Escape => Key::Escape,
        K::Space => Key::Space,
        K::Tab => Key::Tab,
        K::Backspace => Key::Backspace,
        K::ShiftLeft => Key::LShift,
        K::ShiftRight => Key::RShift,
        K::ControlLeft => Key::LCtrl,
        K::ControlRight => Key::RCtrl,
        K::AltLeft => Key::LAlt,
        K::AltRight => Key::RAlt,
        K::Delete => Key::Delete,
        K::Insert => Key::Insert,
        K::Home => Key::Home,
        K::End => Key::End,
        K::PageUp => Key::PageUp,
        K::PageDown => Key::PageDown,
        K::Pause => Key::Pause,
        K::CapsLock => Key::CapsLock,
        K::Backquote => Key::Backquote,
        K::Equal => Key::Equal,
        K::Minus => Key::Minus,
        K::NumpadAdd => Key::NumpadAdd,
        K::NumpadSubtract => Key::NumpadSubtract,
        K::KeyA => Key::A,
        K::KeyB => Key::B,
        K::KeyC => Key::C,
        K::KeyD => Key::D,
        K::KeyE => Key::E,
        K::KeyF => Key::F,
        K::KeyG => Key::G,
        K::KeyH => Key::H,
        K::KeyI => Key::I,
        K::KeyJ => Key::J,
        K::KeyK => Key::K,
        K::KeyL => Key::L,
        K::KeyM => Key::M,
        K::KeyN => Key::N,
        K::KeyO => Key::O,
        K::KeyP => Key::P,
        K::KeyQ => Key::Q,
        K::KeyR => Key::R,
        K::KeyS => Key::S,
        K::KeyT => Key::T,
        K::KeyU => Key::U,
        K::KeyV => Key::V,
        K::KeyW => Key::W,
        K::KeyX => Key::X,
        K::KeyY => Key::Y,
        K::KeyZ => Key::Z,
        K::Digit0 => Key::Digit0,
        K::Digit1 => Key::Digit1,
        K::Digit2 => Key::Digit2,
        K::Digit3 => Key::Digit3,
        K::Digit4 => Key::Digit4,
        K::Digit5 => Key::Digit5,
        K::Digit6 => Key::Digit6,
        K::Digit7 => Key::Digit7,
        K::Digit8 => Key::Digit8,
        K::Digit9 => Key::Digit9,
        K::F1 => Key::F1,
        K::F2 => Key::F2,
        K::F3 => Key::F3,
        K::F4 => Key::F4,
        K::F5 => Key::F5,
        K::F6 => Key::F6,
        K::F7 => Key::F7,
        K::F8 => Key::F8,
        K::F9 => Key::F9,
        K::F10 => Key::F10,
        K::F11 => Key::F11,
        K::F12 => Key::F12,
        K::Numpad0 => Key::Numpad0,
        K::Numpad1 => Key::Numpad1,
        K::Numpad2 => Key::Numpad2,
        K::Numpad3 => Key::Numpad3,
        K::Numpad4 => Key::Numpad4,
        K::Numpad5 => Key::Numpad5,
        K::Numpad6 => Key::Numpad6,
        K::Numpad7 => Key::Numpad7,
        K::Numpad8 => Key::Numpad8,
        K::Numpad9 => Key::Numpad9,
        _ => return None,
    })
}

/// Keeps printable text from a key event or IME commit (drops control characters such as the
/// `\r`, `\u{8}` and `\u{1b}` that winit reports for Enter, Backspace and Escape).
pub fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_keys_map_to_game_keys() {
        assert_eq!(key_from_winit(KeyCode::Backquote), Some(Key::Backquote));
        assert_eq!(key_from_winit(KeyCode::KeyQ), Some(Key::Q));
        assert_eq!(key_from_winit(KeyCode::Numpad5), Some(Key::Numpad5));
        assert_eq!(key_from_winit(KeyCode::NumpadEnter), Some(Key::NumpadEnter));
        assert_eq!(key_from_winit(KeyCode::F11), Some(Key::F11));
        assert_eq!(key_from_winit(KeyCode::AltRight), Some(Key::RAlt));
        assert_eq!(key_from_winit(KeyCode::SuperLeft), None);

        // Every key the game has a virtual-key code for is reachable from some winit code.
        let all = [
            KeyCode::ArrowLeft,
            KeyCode::ArrowUp,
            KeyCode::ArrowRight,
            KeyCode::ArrowDown,
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Space,
            KeyCode::Tab,
            KeyCode::Backspace,
            KeyCode::ShiftLeft,
            KeyCode::ShiftRight,
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::AltLeft,
            KeyCode::Delete,
            KeyCode::Insert,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Pause,
            KeyCode::CapsLock,
            KeyCode::Equal,
            KeyCode::Minus,
            KeyCode::NumpadAdd,
            KeyCode::NumpadSubtract,
        ];
        assert!(all.iter().all(|&k| key_from_winit(k).is_some()));
        let mut vks: Vec<u8> = (0..=255u8).filter(|&v| Key::from_vk(v).is_some()).collect();
        let letters_digits_f = [
            KeyCode::KeyA,
            KeyCode::KeyB,
            KeyCode::KeyC,
            KeyCode::KeyD,
            KeyCode::KeyE,
            KeyCode::KeyF,
            KeyCode::KeyG,
            KeyCode::KeyH,
            KeyCode::KeyI,
            KeyCode::KeyJ,
            KeyCode::KeyK,
            KeyCode::KeyL,
            KeyCode::KeyM,
            KeyCode::KeyN,
            KeyCode::KeyO,
            KeyCode::KeyP,
            KeyCode::KeyR,
            KeyCode::KeyS,
            KeyCode::KeyT,
            KeyCode::KeyU,
            KeyCode::KeyV,
            KeyCode::KeyW,
            KeyCode::KeyX,
            KeyCode::KeyY,
            KeyCode::KeyZ,
            KeyCode::Digit0,
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
            KeyCode::F1,
            KeyCode::F2,
            KeyCode::F3,
            KeyCode::F4,
            KeyCode::F5,
            KeyCode::F6,
            KeyCode::F7,
            KeyCode::F8,
            KeyCode::F9,
            KeyCode::F10,
            KeyCode::F12,
            KeyCode::Numpad0,
            KeyCode::Numpad1,
            KeyCode::Numpad2,
            KeyCode::Numpad3,
            KeyCode::Numpad4,
            KeyCode::Numpad6,
            KeyCode::Numpad7,
            KeyCode::Numpad8,
            KeyCode::Numpad9,
        ];
        let mapped: Vec<u8> = all
            .iter()
            .chain(&letters_digits_f)
            .chain(&[KeyCode::KeyQ, KeyCode::F11, KeyCode::Numpad5])
            .filter_map(|&k| key_from_winit(k).and_then(Key::to_vk))
            .collect();
        vks.retain(|v| !mapped.contains(v));
        assert!(vks.is_empty(), "virtual keys without a winit key: {vks:x?}");
    }

    #[test]
    fn printable_drops_control_characters() {
        assert_eq!(printable("a\r\u{8}\u{1b}ç"), "aç");
        assert_eq!(printable("\u{7f}"), "");
    }
}
