//! What a command on a unit would do for the unit the player has selected (P3-016).

use crate::diplomacy;
use crate::layout::units::{COMMAND_FLAG, SELECTED_UNIT, unit as rec};
use crate::port::{Ctx, port};
use crate::units::kinds::{class_0c_0f, class_c};
use crate::units::state::place;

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
    let selected = rec(ctx, SELECTED_UNIT.get(ctx) as u32);
    let u = rec(ctx, unit);
    let d = (u.facing_want(ctx) as i32).wrapping_sub(facing as i32);
    let mut turn = d.wrapping_sub(d >> 31) >> 1;
    if turn < -4 {
        turn += 8;
    }
    if turn > 4 {
        turn -= 8;
    }
    let close = turn > -2 && turn < 2;
    let (eax, edx) = diplomacy::allied_reg(ctx, selected.owner(ctx) as u32, u.owner(ctx) as u32);
    let allied = eax & 0xff != 0;
    let selected_kind = selected.kind(ctx);
    let kind = u.kind(ctx);
    let fixed = class_0c_0f(ctx, selected_kind) != 0 && class_c(ctx, kind) != 0;
    let mut ah = (u.goal(ctx) != u.tile(ctx)) as u32;
    let mut edx = (edx & 0xffff_0000) | u.tile(ctx) as u32;
    // Some types drop the pending order when the state byte at +2 and a second byte agree.
    let probe = match kind {
        0 | 1 | 0x14 | 0x15 => Some((1, place!(attack_phase, set_attack_phase))),
        6 | 7 => Some((0xf, place!(phase, set_phase))),
        _ => None,
    };
    if let Some((state, place)) = probe {
        edx = u.state(ctx) as u32;
        if edx == state {
            edx = (place.get)(u, ctx) as u32;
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
#[port(
    0x42eba4,
    frame = 0x18,
    abi = "eax=unit:u32, edx=facing:u32 -> eax, edx",
    check = 0x0a5b_2a66,
    clobbers = "eflags"
)]
pub fn command_answer(ctx: &mut Ctx, unit: u32, facing: u32) -> (u32, u32) {
    answer(ctx, unit, facing, 2)
}

/// Guest `0x42ece0`: [`answer`] with 1 for the allied and flagged cases.
#[port(
    0x42ece0,
    frame = 0x18,
    abi = "eax=unit:u32, edx=facing:u32 -> eax, edx",
    check = 0x0a5b_2a66,
    clobbers = "eflags"
)]
pub fn command_answer_flag(ctx: &mut Ctx, unit: u32, facing: u32) -> (u32, u32) {
    answer(ctx, unit, facing, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::units::{UNITS_PTR, Unit};
    use crate::port::Mem;
    use crate::port::testing::FlatBackend;
    use crate::units::state::Place;

    const UNITS: u32 = 0x0060_0000;

    /// Unit 0 is the selected one (clan 0, kind `selected_kind`); unit 1 is `clan`/`kind` facing
    /// 0, with the order word +0x7e equal to +8 unless `pending`.
    fn setup(ctx: &mut Ctx, selected_kind: u8, clan: u8, kind: u8, pending: bool) {
        UNITS_PTR.set(ctx, UNITS);
        SELECTED_UNIT.set(ctx, 0);
        COMMAND_FLAG.set(ctx, 0);
        ctx.wr8(UNITS + 1, selected_kind);
        let u = Unit::in_table(UNITS, 1);
        u.set_owner(ctx, clan);
        u.set_kind(ctx, kind);
        u.set_facing_want(ctx, 0);
        u.set_tile(ctx, 0x0102);
        u.set_goal(ctx, if pending { 0x0304 } else { 0x0102 });
    }

    fn eax(ctx: &mut Ctx, facing: u32) -> u32 {
        command_answer(ctx, 1, facing).0
    }

    #[test]
    fn allied_with_a_pending_order_needs_a_close_facing() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 2, 0, 2, true);
        assert_eq!(eax(&mut ctx, 0), 0x0102);
        assert_eq!(command_answer_flag(&mut ctx, 1, 0).0, 0x0101);
        // Two steps away (4 / 2) is not close.
        assert_eq!(eax(&mut ctx, 4), 0x0100);
        assert_eq!(eax(&mut ctx, 2), 0x0102);
        // The turn wraps around: 0xe is 7 steps one way, 1 the other.
        assert_eq!(eax(&mut ctx, 0xe), 0x0102);
        assert_eq!(eax(&mut ctx, 8), 0x0100);
        Unit::in_table(UNITS, 1).set_facing_want(&mut ctx, 0xf);
        assert_eq!(eax(&mut ctx, 0), 0x0102);
        assert_eq!(eax(&mut ctx, 8), 0x0100);
    }

    #[test]
    fn allied_without_an_order_follows_the_command_flag() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 2, 0, 2, false);
        assert_eq!(eax(&mut ctx, 0), 0);
        COMMAND_FLAG.set(&mut ctx, 1);
        assert_eq!(eax(&mut ctx, 0), 2);
        assert_eq!(command_answer_flag(&mut ctx, 1, 0).0, 1);
        // The edx half is the unit's word at +8 in its low half.
        assert_eq!(command_answer(&mut ctx, 1, 0).1 & 0xffff, 0x0102);
    }

    #[test]
    fn others_are_fixed_by_the_selected_type_or_need_an_order() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        crate::players::alloc_players(&mut ctx);
        // Selected type 0xc against a type class_c accepts.
        setup(&mut ctx, 0xc, 1, 2, false);
        assert_eq!(eax(&mut ctx, 0), 1);
        assert_eq!(command_answer_flag(&mut ctx, 1, 0).0, 1);
        // Not a type it accepts (3), no order: nothing; with an order and a close facing: answer.
        setup(&mut ctx, 0xf, 1, 3, false);
        assert_eq!(eax(&mut ctx, 0), 0);
        setup(&mut ctx, 0xf, 1, 3, true);
        assert_eq!(eax(&mut ctx, 0), 0x0102);
        assert_eq!(eax(&mut ctx, 4), 0x0100);
        // A selected unit of another type is not fixed.
        setup(&mut ctx, 2, 1, 2, false);
        assert_eq!(eax(&mut ctx, 0), 0);
    }

    #[test]
    fn some_types_drop_the_pending_order() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let u = Unit::in_table(UNITS, 1);
        let (attack, phase): (Place, Place) = (place!(attack_phase, set_attack_phase), place!(phase, set_phase));
        for (kind, state, place) in [(0u8, 1u8, attack), (0x15, 1, attack), (6, 0xf, phase), (7, 0xf, phase)] {
            setup(&mut ctx, 2, 0, kind, true);
            u.set_state(&mut ctx, state);
            (place.set)(u, &mut ctx, 1);
            // Order dropped: allied with no flag gives 0, edx is the probed byte.
            assert_eq!(command_answer(&mut ctx, 1, 0), (0, 1), "kind {kind}");
            // The second byte differs: the order stays and edx is that byte.
            (place.set)(u, &mut ctx, 5);
            assert_eq!(command_answer(&mut ctx, 1, 0), (0x0102, 5), "kind {kind}");
            // The state byte differs: edx is the state byte.
            u.set_state(&mut ctx, 9);
            assert_eq!(command_answer(&mut ctx, 1, 0), (0x0102, 9), "kind {kind}");
        }
    }
}
