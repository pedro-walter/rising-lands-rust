//! Unicorn runner that hosts the original executable and the native replacements.

pub mod audio_hash;
pub mod capture;
pub mod com;
pub mod core;
pub mod coverage;
pub mod debug;
pub mod dplay;
pub mod flat;
pub mod input;
pub mod lockstep;
pub mod machine;
pub mod mp;
pub mod native;
pub mod natives;
pub mod netsync;
pub mod resume;
#[cfg(test)]
mod spike;
pub mod stubs;
pub mod synthetic;
pub mod win32;

// The host services, under the module names the emulator code has always used.
pub use rl_host::{audio, vfs};
pub use rl_media::video;
pub use rl_mem::pe;
pub use rl_net::{net, upnp};
