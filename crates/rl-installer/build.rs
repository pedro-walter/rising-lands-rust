//! Embeds the game binary (`RL_GAME_BIN`) so the installer is a single file. Without it the installer looks for
//! `rising-lands` next to itself, which is what a `cargo run` during development does.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=RL_GAME_BIN");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("game.bin");
    match env::var_os("RL_GAME_BIN") {
        Some(p) => {
            println!("cargo:rerun-if-changed={}", PathBuf::from(&p).display());
            fs::copy(&p, &out).expect("copy RL_GAME_BIN");
        }
        None => fs::write(&out, []).expect("write empty game.bin"),
    }
}
