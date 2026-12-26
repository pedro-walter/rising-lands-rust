//! What the game asked of Windows, as Rust services. Nothing here knows about the emulated CPU: the
//! callers in `rl-hybrid` read the guest's arguments and hand plain Rust values over.

pub mod audio;
pub mod campaign;
pub mod com;
pub mod ddraw;
pub mod dplay;
pub mod dsound;
pub mod heap;
pub mod ini;
pub mod mods;
pub mod tape;
mod texts;
pub mod vfs;
pub mod win32;

/// The host services a ported function may use (`rl_game::port::Ctx::host`). Native code goes
/// through these instead of host time, randomness or files. More services join as ported code
/// needs them (P4).
pub struct Services<'a> {
    pub heap: &'a mut heap::Heap,
    /// The Win32 imports, one method per import; files go through the VFS behind it
    /// ([`win32::Imports`]; a difftest answers from the original's recorded calls instead).
    pub win32: Box<dyn win32::Win32 + 'a>,
    /// The DirectDraw calls ([`ddraw::Host`]; a difftest answers from the original's recorded calls
    /// instead).
    pub ddraw: Box<dyn ddraw::DirectDraw + 'a>,
    /// The DirectSound calls ([`dsound::Host`]; a difftest as for `ddraw`).
    pub dsound: Box<dyn dsound::DirectSound + 'a>,
    /// The DirectPlay calls ([`dplay::Host`]; a difftest as for `ddraw`). Native code runs the
    /// callbacks of an enumeration itself.
    pub dplay: Box<dyn dplay::DirectPlay + 'a>,
    /// Driver steps native code stood in for (decision 2(i)). The COM stub path runs each guest
    /// callback in its own `Machine::step` and resumes after the stub in one more; native code
    /// that calls the callbacks itself adds those steps here, and the lockstep counter takes them
    /// before its next step, so replayed input keeps its step keys. Backends without a lockstep
    /// driver just let the count grow.
    pub skipped_steps: &'a mut u32,
}
