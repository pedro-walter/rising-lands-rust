//! The ported game code, one module per subsystem.

// `#[port]` expands to `::rl_game::port::...` paths, which must also resolve inside this crate.
extern crate self as rl_game;

pub mod buildings;
pub mod campaign;
pub mod difftest;
pub mod layout;
pub mod port;
pub mod rng;
pub mod rules;
pub mod units;
