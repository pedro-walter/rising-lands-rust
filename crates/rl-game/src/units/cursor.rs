//! What a command on a unit would do for the unit the player has selected (P3-016).

use crate::diplomacy;
use crate::layout::units::{COMMAND_FLAG, SELECTED_UNIT, UNITS_PTR};
use crate::port::{Ctx, Mem, port};
use crate::units::kinds::{class_0c_0f, class_c};

/// The shared test of `0x42eba4` and `0x42ece0`. `unit` is a unit record index (not range
/// checked) and `facing` a facing value; `answer` is what the allied and ordered cases give. The
/// selected unit's clan is compared with the unit's (allied). `close` is whether the unit is
/// turned within one step of `facing`; `pending` whether it has an order (word +0x7e differs
/// from +8; some types drop it, see below).
/// * Allied: with a pending order `answer` if `close`; without one `answer` if [`COMMAND_FLAG`].
/// * Not allied: 1 when the selected unit's type is 0xc or 0xf and the unit's is a type
///   [`class_c`] accepts; else with a pending order `answer` if `close`; else 0.
///
/// Returns EAX (the pending flag in AH) and EDX, as the original leaves them: the unit's word at
/// +8, or the last byte read by the state probe.
fn answer(ctx: &mut Ctx, unit: u32, facing: u32, answer: u32) -> (u32, u32) {
    let table = UNITS_PTR.get(ctx);
    let selected = table.wrapping_add((SELECTED_UNIT.get(ctx) as u32).wrapping_mul(0x114));
    let u = table.wrapping_add(unit.wrapping_mul(0x114));
    let d = (ctx.rd8(u + 0x90) as i32).wrapping_sub(facing as i32);
    let mut turn = d.wrapping_sub(d >> 31) >> 1;
    if turn < -4 {
        turn += 8;
    }
    if turn > 4 {
        turn -= 8;
    }
    let close = turn > -2 && turn < 2;
    let (eax, edx) = diplomacy::allied_reg(ctx, ctx.rd8(selected) as u32, ctx.rd8(u) as u32);
    let allied = eax & 0xff != 0;
    let selected_kind = ctx.rd8(selected + 1);
    let kind = ctx.rd8(u + 1);
    let fixed = class_0c_0f(ctx, selected_kind) != 0 && class_c(ctx, kind) != 0;
    let mut ah = (ctx.rd16(u + 0x7e) != ctx.rd16(u + 8)) as u32;
    let mut edx = (edx & 0xffff_0000) | ctx.rd16(u + 8) as u32;
    // Some types drop the pending order when the state byte at +2 and a second byte agree.
    let probe = match kind {
        0 | 1 | 0x14 | 0x15 => Some((1, 0x8a)),
        6 | 7 => Some((0xf, 0x89)),
        _ => None,
    };
    if let Some((state, offset)) = probe {
        edx = ctx.rd8(u + 2) as u32;
        if edx == state {
            edx = ctx.rd8(u + offset) as u32;
            if edx == 1 {
                ah = 0;
            }
        }
    }
    let al = if allied {
        if ah != 0 {
            if close { answer } else { 0 }
        } else if COMMAND_FLAG.get(ctx) != 0 {
            answer
        } else {
            0
        }
    } else if fixed {
        1
    } else if ah != 0 && close {
        answer
    } else {
        0
    };
    ((ah << 8) | al, edx)
}

/// Guest `0x42eba4`: [`answer`] with 2 for the allied and flagged cases.
#[port(0x42eba4, abi = "eax=unit:u32, edx=facing:u32 -> eax, edx", check = 0x0a5b_2a66, clobbers = "eflags")]
pub fn command_answer(ctx: &mut Ctx, unit: u32, facing: u32) -> (u32, u32) {
    answer(ctx, unit, facing, 2)
}

/// Guest `0x42ece0`: [`answer`] with 1 for the allied and flagged cases.
#[port(0x42ece0, abi = "eax=unit:u32, edx=facing:u32 -> eax, edx", check = 0x0a5b_2a66, clobbers = "eflags")]
pub fn command_answer_flag(ctx: &mut Ctx, unit: u32, facing: u32) -> (u32, u32) {
    answer(ctx, unit, facing, 1)
}
