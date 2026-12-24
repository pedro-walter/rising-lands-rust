//! The ported game code, one module per subsystem.

// `#[port]` expands to `::rl_game::port::...` paths, which must also resolve inside this crate.
extern crate self as rl_game;

pub mod ai;
pub mod bridge;
pub mod buildings;
#[cfg(test)]
mod call_targets;
pub mod campaign;
pub mod campaign_menu;
pub mod clan_tables;
pub mod crt;
pub mod difftest;
pub mod digest;
pub mod diplomacy;
pub mod economy;
pub mod groups;
pub mod hud;
pub mod input;
pub mod layout;
pub mod lists;
pub mod main_loop;
pub mod map;
pub mod memory;
pub mod menu;
pub mod messages;
pub mod minimap;
pub mod misc;
pub mod movie;
pub mod multiplayer;
pub mod objectives;
pub mod players;
pub mod port;
pub mod projectiles;
pub mod research;
pub mod rng;
pub mod rules;
pub mod rules_change;
pub mod savefile;
pub mod savegame;
pub mod screen;
pub mod sections;
pub mod skirmish;
pub mod sound;
pub mod sprites;
pub mod startup;
pub mod text;
pub mod tick;
pub mod trade;
pub mod units;
pub mod video;
pub mod window;
