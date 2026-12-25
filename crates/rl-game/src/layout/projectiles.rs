//! A table of 100 moving records of 0x38 bytes that travel to a target tile in a straight line
//! (a Bresenham walk) and have a small animation counter. Roles are inferred from the ports in
//! [`crate::projectiles`] and are *unverified*; the per-tick update is `0x46eaf8`.
//! Fields set by the launch (`0x46e208`) are named after it.
//!
//! The records are in a struct ([`crate::projectiles::Projectiles`]), no longer in guest memory (P6-30).

use rl_mem::{Global, view};

/// Pointer to the heap block where the original keeps the table: its place in hashes and saves.
pub const PROJECTILES_PTR: Global<u32> = Global::new(0x5080f0);
/// How many records the table has.
pub const PROJECTILE_COUNT: u32 = 100;

view! {
    /// A moving record, 0x38 bytes.
    pub Projectile @ *PROJECTILES_PTR.addr, owned ProjectileRecord, stride 0x38, count PROJECTILE_COUNT {
        /// Which kind of thing it is (0 is none); selects how the counter at +0x18 steps.
        kind: u8 @ 0x0,
        /// Set to 1 by `0x46e208`, 0 for kinds 1, 9, 0x11 and 0x14 to 0x17. Role *unverified*.
        byte_1: u8 @ 0x1,
        /// Set to 0 for every record by `0x46e00a`. Role *unverified*.
        active: u8 @ 0x2,
        /// Cleared by `0x46e208`; counts the ticks of a moving kind in `0x46eaf8`. Role *unverified*.
        byte_3: u8 @ 0x3,
        /// Set per kind by `0x46e208` (0xf, 0xa, 8, 4 or 2): the tick count at which `0x46eaf8`
        /// launches the next kind along the same path. Role *unverified*.
        byte_4: u8 @ 0x4,
        /// The position as `y << 13 | x`, the x in the low 13 bits (a sub-tile grid of 32 per tile).
        pos: u32 @ 0x8,
        /// The x coordinate in sub-tile units (`pos & 0x1fff`).
        x: u16 @ 0xc,
        /// The y coordinate in sub-tile units (`pos >> 13`).
        y: u16 @ 0xe,
        /// The x offset in the start tile given at launch (sub-tile units, signed).
        offset_x: u16 @ 0x10,
        /// The y offset in the start tile given at launch (sub-tile units, signed).
        offset_y: u16 @ 0x12,
        /// The start tile, `y << 8 | x`.
        source: u16 @ 0x14,
        /// The target tile, `y << 8 | x`.
        target: u16 @ 0x16,
        /// The animation counter.
        frame: u8 @ 0x18,
        /// Set per kind by `0x46e208` (1 or 0): whether the next kind is still to be launched
        /// (`0x46eaf8` clears it once done). Role *unverified*.
        byte_19: u8 @ 0x19,
        /// Set per kind by `0x46e208` (0xc by default, 5 or 0x14). Role *unverified*.
        word_1a: u16 @ 0x1a,
        /// Set per kind by `0x46e208` (0, 5 or 0xa). Role *unverified*.
        word_1c: u16 @ 0x1c,
        /// The kind of hit passed to the strike on arrival ([`crate::units::strike::strike`]).
        hit_kind: u8 @ 0x1f,
        /// The attacker passed to the strike on arrival (for kind 0x1c, its low byte is the clan
        /// whose sight disc is opened).
        attacker: u16 @ 0x20,
        /// A sub-kind that picks the sprite of some kinds in `0x46ff70` (`(variant - 1) / 2` rows
        /// of 32 frames, or 8 frames per step for kind 0x1b). Role *unverified*.
        /// It is also the weapon passed to the strike on arrival.
        variant: u8 @ 0x22,
        /// Non-zero: the speed is recomputed from the length of the walk.
        /// It is also the flag passed to the first strike on arrival.
        has_speed: u8 @ 0x23,
        /// A dword cleared when the speed is recomputed. Role *unverified*.
        dword_24: u32 @ 0x24,
        /// The speed, `0x3200 / steps`.
        speed: i16 @ 0x28,
        /// The step added to the position when the error term is not negative (diagonal).
        step_diag: u16 @ 0x2a,
        /// The step added to the position when the error term is negative (along the major axis).
        step_straight: u16 @ 0x2c,
        /// The error term of the walk.
        error: u16 @ 0x2e,
        /// Added to the error term after a diagonal step: `2 * minor - 2 * major`.
        error_diag: u16 @ 0x30,
        /// Added to the error term after a straight step: `2 * minor`.
        error_straight: u16 @ 0x32,
        /// The steps left: the length of the major axis.
        steps: u16 @ 0x34,
        /// Not used by the original. With fix C44, 1 when the attacker's slot has gone to another unit
        /// since the launch.
        shooter_gone: u8 @ 0x36,
    }
}
