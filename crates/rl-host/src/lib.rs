//! What the game asked of Windows, as Rust services. Nothing here knows about the emulated CPU: the
//! callers in `rl-hybrid` read the guest's arguments and hand plain Rust values over.

pub mod audio;
pub mod heap;
pub mod ini;
pub mod vfs;
pub mod win32;

/// The host services a ported function may use (`rl_game::port::Ctx::host`). Native code goes
/// through these instead of host time, randomness or files. More services join as ported code
/// needs them (P4).
pub struct Services<'a> {
    pub heap: &'a mut heap::Heap,
    pub ini: &'a mut ini::IniCache,
    /// The Win32 imports, one method per import; files go through the VFS behind it
    /// ([`win32::Imports`]; a difftest answers from the original's recorded calls instead).
    pub win32: Box<dyn win32::Win32 + 'a>,
}
