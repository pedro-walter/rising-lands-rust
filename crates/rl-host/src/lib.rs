//! What the game asked of Windows, as Rust services. Nothing here knows about the emulated CPU: the
//! callers in `rl-hybrid` read the guest's arguments and hand plain Rust values over.

pub mod audio;
pub mod heap;
pub mod ini;
pub mod vfs;
