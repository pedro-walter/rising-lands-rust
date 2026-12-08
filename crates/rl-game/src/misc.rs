//! Small functions on globals that belong to no subsystem yet.

use crate::layout::TICK_COUNTER;
use crate::layout::misc::*;
use crate::port::{Ctx, Mem, port};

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

pub mod animation;
pub mod bits;
pub mod fx;
pub mod slots;
pub mod small;
pub mod util;

#[cfg(test)]
mod util_tests;

#[cfg(test)]
mod tests;

/// Guest `0x475328`: sets [`PERIODIC_FLAG`] when the tick counter is a multiple of
/// [`TIMER_DIVISOR`]. A zero divisor is a divide error in the original, a panic here.
#[port(0x475328, abi = "", check = 0xf45d_3eb5, clobbers = "eax, eflags")]
// `%` on purpose: a zero divisor panics as the original's divide error does; `is_multiple_of` would not.
#[allow(clippy::manual_is_multiple_of)]
pub fn periodic_tick(ctx: &mut Ctx) {
    let divisor = TIMER_DIVISOR.get(ctx) as u32;
    if TICK_COUNTER.get(ctx) % divisor == 0 {
        PERIODIC_FLAG.set(ctx, 1);
    }
}

/// The address of cell (`row`, `col`) of the [`GRID_8X5`] grid: five bytes per row, `col` a
/// word. Rows 4 to 7 are the second set (`0x474991` and `0x4749ad` add 4 to the row).
fn grid_cell(row: u32, col: u32) -> u32 {
    GRID_8X5.wrapping_add(row.wrapping_mul(5)).wrapping_add(col)
}

/// Guest `0x474958`: cell (`row`, `col`) of the first set (rows 0-3), as `(col & 0xff00) | byte`.
#[port(0x474958, abi = "eax=row:u8, edx=col:u16 -> eax", check = 0x0639_6412, clobbers = "edx, eflags")]
pub fn grid_a_reg(ctx: &mut Ctx, row: u8, col: u16) -> u32 {
    let b = ctx.rd8(grid_cell(row as u32, col as u32));
    (col as u32 & 0xff00) | b as u32
}

/// Guest `0x474974`: sets cell (`row`, `col`) of the first set to 1.
#[port(0x474974, abi = "eax=row:u8, edx=col:u16", check = 0x0639_6412, clobbers = "eax, edx, eflags")]
pub fn grid_a_set(ctx: &mut Ctx, row: u8, col: u16) {
    ctx.wr8(grid_cell(row as u32, col as u32), 1);
}

/// Guest `0x474991`: cell (`row` + 4, `col`) of the grid, as [`grid_a_reg`] returns it.
#[port(0x474991, abi = "eax=row:u8, edx=col:u16 -> eax", check = 0x0639_6412, clobbers = "edx, eflags")]
pub fn grid_b_reg(ctx: &mut Ctx, row: u8, col: u16) -> u32 {
    let b = ctx.rd8(grid_cell(row as u32 + 4, col as u32));
    (col as u32 & 0xff00) | b as u32
}

/// Guest `0x4749ad`: sets cell (`row` + 4, `col`) of the grid to 1.
#[port(0x4749ad, abi = "eax=row:u8, edx=col:u16", check = 0x0639_6412, clobbers = "eax, edx, eflags")]
pub fn grid_b_set(ctx: &mut Ctx, row: u8, col: u16) {
    ctx.wr8(grid_cell(row as u32 + 4, col as u32), 1);
}

/// Guest `0x4749ca`: clears the five cells of row `row` of the first set.
#[port(0x4749ca, abi = "eax=row:u8", check = 0xb03e_d004, clobbers = "eax, eflags")]
pub fn grid_clear_row(ctx: &mut Ctx, row: u8) {
    for col in 0..5 {
        ctx.wr8(grid_cell(row as u32, col), 0);
    }
}

/// Guest `0x4749f2`: clears all 40 cells of the grid.
#[port(0x4749f2, abi = "", check = 0x0637_2c88, clobbers = "eax, eflags")]
pub fn grid_clear_all(ctx: &mut Ctx) {
    for i in 0..40 {
        ctx.wr8(GRID_8X5 + i, 0);
    }
}

/// Guest `0x46b517`: clears the 26 unit type flags of each of the four clans at
/// [`crate::layout::units::KIND_PAIR_FLAGS`] (a row of 0x1a bytes a clan), then the 22 building
/// type flags of each clan ([`crate::layout::buildings::BUILDING_TYPE_ENABLED`]), then the
/// 8 by 5 grid ([`grid_clear_all`]).
#[port(0x46b517, frame = 0xc, abi = "", check = 0x03bd_37cf, clobbers = "eax, eflags")]
pub fn reset_type_flags(ctx: &mut Ctx) {
    for clan in 0..4u32 {
        for unit_type in 0..0x1a {
            ctx.wr8(crate::layout::units::KIND_PAIR_FLAGS + clan * 0x1a + unit_type, 0);
        }
    }
    for clan in 0..4u32 {
        for building_type in 0..0x16 {
            crate::layout::buildings::BUILDING_TYPE_ENABLED.set(ctx, clan * 0x16 + building_type, 0);
        }
    }
    grid_clear_all(ctx);
}

#[cfg(test)]
mod grid_tests;

#[cfg(test)]
mod small_tests;

/// Guest `0x46937d`: the word at [`WORD_4E2F6C`] in AX.
#[port(0x46937d, abi = "-> ax", check = 0x1d1a_e362)]
pub fn word_4e2f6c(ctx: &mut Ctx) -> u16 {
    WORD_4E2F6C.get(ctx)
}

/// Guest `0x474610`: reads the group grid from the open save file: a word count, then for each of
/// the four clans `count` bytes into its row of the first set and `count` bytes into its row of
/// the second set ([`GRID_8X5`], second set 0x14 bytes on). The count is read into the
/// original's frame.
#[port(0x474610, abi = "", check = 0x6611_713a, clobbers = "eax, eflags")]
pub fn grid_load(ctx: &mut Ctx) {
    ctx.with_stack(0x10, |ctx, esp| {
        crate::savefile::read(ctx, esp, 2);
        for clan in 0..4u32 {
            let n = ctx.rd16(esp) as u32;
            crate::savefile::read(ctx, GRID_8X5 + clan * 5, n);
            let n = ctx.rd16(esp) as u32;
            crate::savefile::read(ctx, GRID_8X5 + 0x14 + clan * 5, n);
        }
    });
}

/// Guest `0x47465f`: writes the group grid to the open save file: the word 5, then for each of the
/// four clans its 5-byte row of the first set and of the second set ([`grid_load`]).
#[port(0x47465f, abi = "", check = 0x6111_695b, clobbers = "eax, eflags")]
pub fn grid_save(ctx: &mut Ctx) {
    ctx.with_stack(0x10, |ctx, esp| {
        ctx.wr32(esp, 5);
        crate::savefile::write(ctx, esp, 2);
        for clan in 0..4u32 {
            let n = ctx.rd16(esp) as u32;
            crate::savefile::write(ctx, GRID_8X5 + clan * 5, n);
            let n = ctx.rd16(esp) as u32;
            crate::savefile::write(ctx, GRID_8X5 + 0x14 + clan * 5, n);
        }
    });
}

/// Rebuilds the group record of unit type 4 of `clan` ([`crate::units::ops::group_record`]): reset
/// to 5 slots, then every cell of the clan's grid row that is set adds an entry of kind 4 for its
/// column.
fn rebuild_groups(ctx: &mut Ctx, clan: u8) {
    let list = crate::units::ops::group_record(ctx, clan, 4);
    crate::groups::reset(ctx, list, 5);
    for col in 0..5u32 {
        if ctx.rd8(GRID_8X5 + clan as u32 * 5 + col) != 0 {
            crate::groups::add(ctx, list, 4, col as u16);
        }
    }
}

/// Guest `0x474a38`: [`rebuild_groups`] for `clan`.
#[port(0x474a38, abi = "eax=clan:u8", check = 0xce6b_79c6, clobbers = "eax, eflags")]
pub fn groups_from_grid(ctx: &mut Ctx, clan: u8) {
    rebuild_groups(ctx, clan);
}

/// Guest `0x474a95`: [`rebuild_groups`] for each of the four clans.
#[port(0x474a95, frame = 0x20, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn groups_from_grid_all(ctx: &mut Ctx) {
    for clan in 0..4u8 {
        rebuild_groups(ctx, clan);
    }
}
