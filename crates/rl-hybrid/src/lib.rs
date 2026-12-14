//! The host of the original executable's replacement: the flat machine that runs the ported
//! functions, the host state and services, and, with the feature `emu`, the Unicorn runner that
//! hosts the original executable.

pub mod audio_hash;
#[cfg(feature = "emu")]
pub mod capture;
pub mod com;
pub mod core;
#[cfg(feature = "emu")]
pub mod coverage;
pub mod debug;
#[cfg(feature = "emu")]
pub mod dplay;
pub mod flat;
pub mod input;
pub mod lockstep;
#[cfg(feature = "emu")]
pub mod machine;
pub mod mp;
#[cfg(feature = "emu")]
pub mod native;
pub mod natives;
pub mod netsync;
#[cfg(feature = "emu")]
pub mod resume;
#[cfg(all(test, feature = "emu"))]
mod spike;
#[cfg(feature = "emu")]
pub mod stubs;
#[cfg(feature = "emu")]
pub mod synthetic;
pub mod win32;

// The host services, under the module names the emulator code has always used.
pub use rl_host::{audio, vfs};
pub use rl_media::video;
pub use rl_mem::pe;
pub use rl_net::{net, upnp};

/// Whether this build has the emulator (feature `emu`).
pub const EMU: bool = cfg!(feature = "emu");

/// What to say when something needs the emulator and this build has none.
pub const NEEDS_EMU: &str = "needs the emulator: build with --features emu";

/// The machine `backend` (`flat`, or `emu` with the feature `emu`) running the executable `exe`.
pub fn open(
    backend: &str,
    exe: &std::path::Path,
    install: &std::path::Path,
    disc: &std::path::Path,
    userdir: &std::path::Path,
) -> Result<Box<dyn core::Driver>, Box<dyn std::error::Error>> {
    match backend {
        "flat" => Ok(Box::new(flat::FlatMachine::new(exe, install, disc, userdir)?)),
        #[cfg(feature = "emu")]
        "emu" => Ok(Box::new(machine::Machine::new(exe, install, disc, userdir)?)),
        #[cfg(not(feature = "emu"))]
        "emu" => Err(format!("--backend emu {NEEDS_EMU}").into()),
        other => Err(format!("unknown backend `{other}` (flat or emu)").into()),
    }
}
