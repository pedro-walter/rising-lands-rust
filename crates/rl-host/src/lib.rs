//! What the game asked of Windows, as Rust services. Nothing here knows about the emulated CPU: the
//! callers in `rl-hybrid` read the guest's arguments and hand plain Rust values over.

pub mod audio;
pub mod heap;
pub mod ini;
pub mod vfs;

/// The host services a ported function may use (`rl_game::port::Ctx::host`). Native code goes
/// through these instead of host time, randomness or files. More services join as ported code
/// needs them (P4).
pub struct Services<'a> {
    pub heap: &'a mut heap::Heap,
    pub vfs: &'a mut vfs::Vfs,
    pub ini: &'a mut ini::IniCache,
}
