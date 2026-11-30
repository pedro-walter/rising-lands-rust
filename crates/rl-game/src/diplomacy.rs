//! Alliances and attitudes between clans. `docs/re/AI.md` (Grudges).

use crate::layout::players::{ClanState, GrudgeEvent, player};
use crate::port::{Ctx, port};

/// Guest `0x46d838`, with the registers it returns: whether clan `al` counts clan `dl` as an
/// ally (bit `dl` of its [`ally_mask`](crate::layout::players::Player::ally_mask)), in AL. A clan is
/// its own ally (AL = 1, the rest of EAX kept); clans past 4 are nobody's (EAX = 0). When the
/// mask is read, DL is left holding the bit tested. Rust callers use [`allied`].
#[port(0x46d838, abi = "eax, edx -> eax, edx", check = 0x3a8b_654a, clobbers = "eflags")]
pub fn allied_reg(ctx: &mut Ctx, eax: u32, edx: u32) -> (u32, u32) {
    let (a, b) = (eax as u8, edx as u8);
    if a == b {
        return ((eax & !0xff) | 1, edx);
    }
    // Clan 4 passes the check (the original tests `> 4`).
    if a > 4 || b > 4 {
        return (0, edx);
    }
    let bit = 1u8 << b;
    let mask = player(ctx, a as u32).ally_mask(ctx);
    ((mask & bit != 0) as u32, (edx & !0xff) | bit as u32)
}

/// Whether `a` counts `b` as an ally (one-sided; `docs/re/AI.md`).
pub fn allied(ctx: &mut Ctx, a: u8, b: u8) -> bool {
    allied_reg(ctx, a as u32, b as u32).0 & 0xff != 0
}

/// Guest `0x46dc6c`: `attitude[a][b]`, how much clan `a` likes clan `b`, zero-extended into
/// EAX (callers sign-extend it). Not range-checked. Rust callers use [`attitude`].
#[port(0x46dc6c, abi = "eax=a:u8, edx=b:u8 -> eax", check = 0x1758_9085, clobbers = "edx, eflags")]
pub fn attitude_bits(ctx: &mut Ctx, a: u8, b: u8) -> u16 {
    player(ctx, a as u32).attitude(ctx, b as u32) as u16
}

/// How much clan `a` likes clan `b` (-50..=50 once a grudge has applied).
pub fn attitude(ctx: &mut Ctx, a: u8, b: u8) -> i16 {
    attitude_bits(ctx, a, b) as i16
}

/// Guest `0x46dc90`: sets `attitude[a][b]` to `value`. Not range-checked or clamped.
#[port(0x46dc90, abi = "eax=a:u8, edx=b:u8, ebx=value:i16", check = 0xba8e_f785, clobbers = "eax, edx, eflags")]
pub fn set_attitude(ctx: &mut Ctx, a: u8, b: u8, value: i16) {
    player(ctx, a as u32).set_attitude(ctx, b as u32, value);
}

/// Guest `0x475118`: clan `a` feels grudge `event` towards clan `b` (`docs/re/AI.md`, table of
/// events). Nothing happens unless `a != b`, both are clans 0-3 and neither is eliminated.
/// Then the event's counter goes up; when it reaches the threshold it restarts at 0 and the
/// event's delta is added to `attitude[a][b]`, or to every ordered pair of clans 0-3 if the
/// event applies to everyone, each result clamped to -50..=50. `event` is not range-checked.
#[port(0x475118, abi = "eax=a:u32, edx=b:u32, ebx=event:u32", check = 0x3b63_a662, clobbers = "eax, edx, ebx, eflags")]
pub fn grudge(ctx: &mut Ctx, a: u32, b: u32, event: u32) {
    if a == b || a >= 4 || b >= 4 || ClanState::at(a).eliminated(ctx) != 0 || ClanState::at(b).eliminated(ctx) != 0 {
        return;
    }
    let e = GrudgeEvent::from_addr(GrudgeEvent::BASE.wrapping_add(event.wrapping_mul(GrudgeEvent::STRIDE)));
    let n = e.counter(ctx).wrapping_add(1);
    e.set_counter(ctx, n);
    if n < e.threshold(ctx) {
        return;
    }
    e.set_counter(ctx, 0);
    if e.everyone(ctx) == 1 {
        for i in 0..4 {
            for j in 0..4 {
                if i != j {
                    shift(ctx, e, i, j);
                }
            }
        }
    } else {
        shift(ctx, e, a as u8, b as u8);
    }
}

/// `attitude[a][b] += delta`, clamped to -50..=50 (32-bit sum, as the original).
fn shift(ctx: &mut Ctx, e: GrudgeEvent, a: u8, b: u8) {
    let v = e.delta(ctx).wrapping_add(attitude(ctx, a, b) as i32).clamp(-50, 50);
    set_attitude(ctx, a, b, v as i16);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::players::PLAYERS_PTR;
    use crate::port::testing::FlatBackend;

    fn setup(ctx: &mut Ctx) {
        PLAYERS_PTR.set(ctx, 0x40_6000);
    }

    #[test]
    fn grudges_count_to_the_threshold_and_clamp() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        let e = GrudgeEvent::at(3);
        e.set_delta(&mut ctx, -30);
        e.set_threshold(&mut ctx, 2);
        grudge(&mut ctx, 1, 0, 3);
        assert_eq!((e.counter(&ctx), attitude(&mut ctx, 1, 0)), (1, 0), "below the threshold");
        grudge(&mut ctx, 1, 0, 3);
        assert_eq!((e.counter(&ctx), attitude(&mut ctx, 1, 0)), (0, -30));
        grudge(&mut ctx, 1, 0, 3);
        grudge(&mut ctx, 1, 0, 3);
        assert_eq!(attitude(&mut ctx, 1, 0), -50, "clamped");
        assert_eq!(attitude(&mut ctx, 0, 1), 0, "one-sided");
        ClanState::at(0).set_eliminated(&mut ctx, 1);
        grudge(&mut ctx, 1, 0, 3);
        assert_eq!(e.counter(&ctx), 0, "an eliminated clan stops it before the counter");
    }

    #[test]
    fn an_everyone_event_hits_all_twelve_pairs() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        let e = GrudgeEvent::at(8);
        e.set_delta(&mut ctx, -50);
        e.set_everyone(&mut ctx, 1);
        e.set_threshold(&mut ctx, 1);
        set_attitude(&mut ctx, 2, 3, -20);
        grudge(&mut ctx, 0, 1, 8);
        for i in 0..4 {
            for j in 0..4 {
                assert_eq!(attitude(&mut ctx, i, j), if i == j { 0 } else { -50 }, "{i} {j}");
            }
        }
    }

    #[test]
    fn alliance_registers() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        player(&ctx, 1).set_ally_mask(&mut ctx, 1 << 3);
        assert!(allied(&mut ctx, 1, 3));
        assert!(!allied(&mut ctx, 3, 1));
        assert_eq!(allied_reg(&mut ctx, 0xaabb_cc01, 0x1122_3303), (1, 0x1122_3308));
        assert_eq!(allied_reg(&mut ctx, 0xaabb_cc02, 0x1122_3302), (0xaabb_cc01, 0x1122_3302));
        assert_eq!(allied_reg(&mut ctx, 0xaabb_cc05, 0x1122_3301), (0, 0x1122_3301));
    }
}

/// Guest `0x475267`: when both clans are below 4, moves `attitude[a][b]` by `delta` (added to
/// the sign-extended attitude) and clamps the result to -50..=50 before storing it.
#[port(0x475267, abi = "eax=a:u32, edx=b:u32, ebx=delta:i32", check = 0x5a42_7cf2, clobbers = "eax, edx, ebx, eflags")]
pub fn nudge_attitude(ctx: &mut Ctx, a: u32, b: u32, delta: i32) {
    if a < 4 && b < 4 {
        let current = attitude(ctx, a as u8, b as u8) as i32;
        let value = delta.wrapping_add(current).clamp(-50, 50);
        set_attitude(ctx, a as u8, b as u8, value as i16);
    }
}
