//! The host of the original executable's replacement: the flat machine that runs the ported
//! functions on guest memory, and the host state and services. There is no CPU: the emulator that
//! ran the original's code is at the git tag `emu-final` (`docs/ORACLE.md`).

pub mod audio_hash;
pub mod com;
pub mod core;
pub mod debug;
pub mod digest;
#[cfg(test)]
mod env_tests;
pub mod flat;
pub mod input;
pub mod lockstep;
pub mod mp;
pub mod natives;
pub mod netsync;
pub mod pacer;
pub mod pixels;
pub mod recording;
pub mod rules_ahead;
pub mod snapshot;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod win32;

// The host services, under the module names this crate has always used.
pub use rl_host::{audio, campaign, dplay, vfs};
pub use rl_media::video;
pub use rl_mem::pe;
pub use rl_net::{chat, net, relay, upnp};
