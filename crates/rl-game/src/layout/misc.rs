//! Globals that belong to no larger record yet. Roles are *unverified* unless stated.

use rl_mem::Global;

/// A byte read and written by `0x42c3b0` / `0x42c3b6`.
pub const SELECTION_BYTE: Global<u8> = Global::new(0x4e0730);

/// The last key of the step counter of `0x428ef1`.
pub const STEP_KEY: Global<u32> = Global::new(0x4e060c);
/// The step counter of `0x428ef1`: counts up to [`STEP_LIMIT`] while the key repeats.
pub const STEP_COUNT: Global<u16> = Global::new(0x4e0610);
/// The cap of [`STEP_COUNT`].
pub const STEP_LIMIT: Global<u16> = Global::new(0x49620a);
/// The last value stored with the step key by `0x428ef1`.
pub const STEP_VALUE: Global<u16> = Global::new(0x49620c);
