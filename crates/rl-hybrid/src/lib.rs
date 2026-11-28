//! Unicorn runner that hosts the original executable and the native replacements.

pub mod com;
pub mod debug;
pub mod dplay;
pub mod input;
pub mod machine;
pub mod pe;
#[cfg(any(test, feature = "native-rng"))]
pub mod spike;
pub mod win32;

// The host services, under the module names the emulator code has always used.
pub use rl_host::{audio, vfs};
pub use rl_media::video;
pub use rl_net::{net, upnp};
