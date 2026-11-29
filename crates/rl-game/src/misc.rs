//! Small functions on globals that belong to no subsystem yet.

use crate::layout::misc::*;
use crate::port::{Ctx, port};

/// Guest `0x42c3b0`: the selection byte ([`SELECTION_BYTE`]) in AL.
#[port(0x42c3b0, abi = "-> al", check = 0x107e_5303)]
pub fn selection(ctx: &mut Ctx) -> u8 {
    SELECTION_BYTE.get(ctx)
}

/// Guest `0x42c3b6`: sets the selection byte.
#[port(0x42c3b6, abi = "eax=value:u8", check = 0xe14e_9450)]
pub fn set_selection(ctx: &mut Ctx, value: u8) {
    SELECTION_BYTE.set(ctx, value);
}

/// Guest `0x428ef1`: counts how often `key` is passed in a row. The same key as last time raises
/// [`STEP_COUNT`] by one up to [`STEP_LIMIT`]; a new key sets it to 1 when `restart` is set and
/// to the limit otherwise. Then the key and `value` are stored.
#[port(0x428ef1, abi = "eax=key:u32, edx=restart:u8, ebx=value:u16", check = 0x9374_0d6b, clobbers = "edx, eflags")]
pub fn count_step(ctx: &mut Ctx, key: u32, restart: u8, value: u16) {
    if key == STEP_KEY.get(ctx) {
        let n = STEP_COUNT.get(ctx);
        if n < STEP_LIMIT.get(ctx) {
            STEP_COUNT.set(ctx, n + 1);
        }
    } else if restart != 0 {
        STEP_COUNT.set(ctx, 1);
    } else {
        let limit = STEP_LIMIT.get(ctx);
        STEP_COUNT.set(ctx, limit);
    }
    STEP_KEY.set(ctx, key);
    STEP_VALUE.set(ctx, value);
}

#[cfg(test)]
mod tests;
