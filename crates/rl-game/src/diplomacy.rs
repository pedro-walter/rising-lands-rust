//! Alliances and attitudes between clans. `docs/re/AI.md` (Grudges).

use crate::layout::players::{ClanState, GrudgeEvent, PLAYER_COUNT, Player, pair_flag_of, player};
use crate::layout::units::LIST_OWNER;
use crate::players::beyond;
use crate::port::{Ctx, Mem, port};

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
    let mask = player(a as u32).ally_mask(ctx);
    ((mask & bit != 0) as u32, (edx & !0xff) | bit as u32)
}

/// Whether `a` counts `b` as an ally (one-sided; `docs/re/AI.md`).
pub fn allied(ctx: &mut Ctx, a: u8, b: u8) -> bool {
    allied_reg(ctx, a as u32, b as u32).0 & 0xff != 0
}

/// Guest `0x46dc6c`: `attitude[a][b]`, how much clan `a` likes clan `b`, zero-extended into
/// EAX (callers sign-extend it). Not range-checked: a `b` past 3 reads on into the next record, an `a` past 4 the
/// heap. Rust callers use [`attitude`].
#[port(0x46dc6c, abi = "eax=a:u8, edx=b:u8 -> eax", check = 0x1758_9085, clobbers = "edx, eflags")]
pub fn attitude_bits(ctx: &mut Ctx, a: u8, b: u8) -> u16 {
    if a as u32 >= PLAYER_COUNT || b >= 4 {
        return beyond(ctx, attitude_offset(a, b), |ctx, at| ctx.rd16(at));
    }
    player(a as u32).attitude(ctx, b as u32) as u16
}

/// Where `attitude[a][b]` is from the start of the records.
fn attitude_offset(a: u8, b: u8) -> u32 {
    a as u32 * Player::STRIDE + 0xc + b as u32 * 2
}

/// How much clan `a` likes clan `b` (-50..=50 once a grudge has applied).
pub fn attitude(ctx: &mut Ctx, a: u8, b: u8) -> i16 {
    attitude_bits(ctx, a, b) as i16
}

/// Guest `0x46dc90`: sets `attitude[a][b]` to `value`. Not range-checked or clamped.
#[port(0x46dc90, abi = "eax=a:u8, edx=b:u8, ebx=value:i16", check = 0xba8e_f785, clobbers = "eax, edx, eflags")]
pub fn set_attitude(ctx: &mut Ctx, a: u8, b: u8, value: i16) {
    if a as u32 >= PLAYER_COUNT || b >= 4 {
        return beyond(ctx, attitude_offset(a, b), |ctx, at| ctx.wr16(at, value as u16));
    }
    player(a as u32).set_attitude(ctx, b as u32, value);
}

/// Guest `0x475118`: clan `a` feels grudge `event` towards clan `b` (`docs/re/AI.md`, table of
/// events). Nothing happens unless `a != b`, both are clans 0-3 and neither is eliminated.
/// Then the event's counter goes up; when it reaches the threshold it restarts at 0 and the
/// event's delta is added to `attitude[a][b]`, or to every ordered pair of clans 0-3 if the
/// event applies to everyone, each result clamped to -50..=50. `event` is not range-checked.
#[port(
    0x475118,
    frame = 0x20,
    abi = "eax=a:u32, edx=b:u32, ebx=event:u32",
    check = 0x3b63_a662,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn grudge(ctx: &mut Ctx, a: u32, b: u32, event: u32) {
    if a == b || a >= 4 || b >= 4 || ClanState::at(a).eliminated(ctx) != 0 || ClanState::at(b).eliminated(ctx) != 0 {
        return;
    }
    let e = GrudgeEvent::at(event);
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
    use crate::port::testing::FlatBackend;

    fn setup(ctx: &mut Ctx) {
        crate::players::alloc_players(ctx);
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
    fn nudges_clamp_and_only_clans_below_four_count() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        set_attitude(&mut ctx, 1, 2, 45);
        nudge_attitude(&mut ctx, 1, 2, 20);
        assert_eq!(attitude(&mut ctx, 1, 2), 50, "clamped above");
        nudge_attitude(&mut ctx, 1, 2, -120);
        assert_eq!(attitude(&mut ctx, 1, 2), -50, "clamped below");
        nudge_attitude(&mut ctx, 4, 2, 10);
        assert_eq!(attitude(&mut ctx, 1, 2), -50, "clan 4 is nobody's");
    }

    #[test]
    fn alliances_are_made_and_broken_and_the_list_owner_is_told() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        LIST_OWNER.set(&mut ctx, 0);
        add_ally(&mut ctx, 0, 2);
        assert!(allied(&mut ctx, 0, 2));
        // Clan 1 is not the list owner: no peer to tell here, the mask still changes.
        add_ally(&mut ctx, 1, 2);
        assert!(allied(&mut ctx, 1, 2));
        remove_ally(&mut ctx, 0, 2);
        remove_ally(&mut ctx, 1, 2);
        assert!(!allied(&mut ctx, 0, 2) && !allied(&mut ctx, 1, 2));
        // Out of range or the same clan: nothing.
        add_ally(&mut ctx, 5, 1);
        add_ally(&mut ctx, 1, 1);
        assert_eq!(player(1).ally_mask(&ctx), 0, "a clan does not ally itself");
        make_allies(&mut ctx, 2, 3);
        assert!(allied(&mut ctx, 2, 3) && allied(&mut ctx, 3, 2));
    }

    #[test]
    fn an_alliance_request_breaks_an_alliance_or_asks_the_player() {
        use crate::layout::players::CONTROLLER_HUMAN;
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        LIST_OWNER.set(&mut ctx, 0);
        // Allies already: both ways removed.
        player(0).set_ally_mask(&mut ctx, 1 << 1);
        player(1).set_ally_mask(&mut ctx, 1 << 0);
        toggle_alliance(&mut ctx, 0, 1);
        assert!(!allied(&mut ctx, 0, 1) && !allied(&mut ctx, 1, 0));
        // A human list owner is asked: the message and the pair flag of (owner, asker).
        player(0).set_controller(&mut ctx, CONTROLLER_HUMAN);
        toggle_alliance(&mut ctx, 1, 0);
        assert_eq!(pair_flag_of(0, 1).ticks(&ctx), 800);
        // Another human clan (no peer to ask): nothing happens.
        player(3).set_controller(&mut ctx, CONTROLLER_HUMAN);
        toggle_alliance(&mut ctx, 1, 3);
        assert!(!allied(&mut ctx, 1, 3));
        // A computer clan is asked through the proposal task.
        player(2).set_controller(&mut ctx, crate::layout::players::CONTROLLER_AI);
        toggle_alliance(&mut ctx, 1, 2);
    }

    /// Fix C51: a proposal to a player of a network game is noted by every machine, and so is its end.
    #[test]
    fn a_proposal_is_noted_alike_by_every_machine() {
        use crate::layout::misc::SELECTION_BYTE;
        use crate::layout::players::CONTROLLER_HUMAN;
        use crate::rules::Profile;
        // Clan 1 asks clan 0; the machine is that of `me`.
        let after = |me: u8, network: u8, profile: Profile| {
            let mut b = FlatBackend::default();
            b.rules = profile.into();
            let mut ctx = b.ctx();
            setup(&mut ctx);
            LIST_OWNER.set(&mut ctx, me);
            SELECTION_BYTE.set(&mut ctx, network);
            player(0).set_controller(&mut ctx, CONTROLLER_HUMAN);
            let e = GrudgeEvent::at(9);
            e.set_delta(&mut ctx, -7);
            e.set_threshold(&mut ctx, 1);
            toggle_alliance(&mut ctx, 1, 0);
            let asked = pair_flag_of(0, 1).ticks(&ctx);
            pair_flag_of(0, 1).set_ticks(&mut ctx, 1);
            crate::players::pair_flags_tick(&mut ctx);
            (asked, attitude(&mut ctx, 1, 0))
        };
        assert_eq!(after(0, 1, Profile::Fixed), (800, -7));
        assert_eq!(after(1, 1, Profile::Fixed), (800, -7));
        assert_eq!(after(1, 1, Profile::Original), (0, 0));
        assert_eq!(after(1, 0, Profile::Fixed), (0, 0), "a game for one");
        assert_eq!(after(0, 0, Profile::Original), (800, -7));
    }

    #[test]
    fn alliance_registers() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        player(1).set_ally_mask(&mut ctx, 1 << 3);
        assert!(allied(&mut ctx, 1, 3));
        assert!(!allied(&mut ctx, 3, 1));
        assert_eq!(allied_reg(&mut ctx, 0xaabb_cc01, 0x1122_3303), (1, 0x1122_3308));
        assert_eq!(allied_reg(&mut ctx, 0xaabb_cc02, 0x1122_3302), (0xaabb_cc01, 0x1122_3302));
        assert_eq!(allied_reg(&mut ctx, 0xaabb_cc05, 0x1122_3301), (0, 0x1122_3301));
    }
}

/// Guest `0x475267`: when both clans are below 4, moves `attitude[a][b]` by `delta` (added to
/// the sign-extended attitude) and clamps the result to -50..=50 before storing it.
#[port(
    0x475267,
    frame = 0x8,
    abi = "eax=a:u32, edx=b:u32, ebx=delta:i32",
    check = 0x5a42_7cf2,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn nudge_attitude(ctx: &mut Ctx, a: u32, b: u32, delta: i32) {
    if a < 4 && b < 4 {
        let current = attitude(ctx, a as u8, b as u8) as i32;
        let value = delta.wrapping_add(current).clamp(-50, 50);
        set_attitude(ctx, a as u8, b as u8, value as i16);
    }
}

/// Message kind of the alliance notices pushed by the ally ports below.
const MSG_ALLIANCE: u8 = 0xa;

/// Sets bit `b` of clan `a`'s ally mask when both are below 5 and differ. The list owner is
/// told with message `notice + b`. Shared by `0x46d877`, `0x46d8cb` and `0x46d927`.
fn set_ally_bit(ctx: &mut Ctx, a: u8, b: u8, notice: u16) {
    if a != b && a < 5 && b < 5 {
        let p = player(a as u32);
        p.set_ally_mask(ctx, p.ally_mask(ctx) | (1u8 << b));
        if a == LIST_OWNER.get(ctx) {
            crate::messages::push(ctx, MSG_ALLIANCE, notice.wrapping_add(b as u16));
        } else {
            tell_remote(ctx, a, MSG_ALLIANCE, notice.wrapping_add(b as u16), false);
        }
    }
}

/// Fix C20: in a computer clan's tick run by the host, what the list owner would be told goes to
/// human clan `clan` on its own peer (nothing anywhere else).
fn tell_remote(ctx: &mut Ctx, clan: u8, kind: u8, value: u16, slots: bool) {
    if ctx.ai_notice_for(clan) {
        ctx.ai_notice(crate::port::AiNotice { clan, kind, value, slots });
    }
}

/// Guest `0x46d877`: clan `a` starts counting clan `b` as an ally (one-sided): bit `b` is set in
/// its mask, for different clans below 5. When `a` is the list owner, message 0x18f + `b` is
/// pushed.
#[port(0x46d877, frame = 0x8, abi = "eax=a:u8, edx=b:u8", check = 0x7df7_fe37, clobbers = "eax, edx, eflags")]
pub fn add_ally(ctx: &mut Ctx, a: u8, b: u8) {
    set_ally_bit(ctx, a, b, 0x18f);
}

/// Guest `0x46d8cb`: the reverse of [`add_ally`]: clears bit `b` of the mask of clan `a` (same
/// checks) and, for the list owner, pushes message 0x192 + `b`.
#[port(0x46d8cb, abi = "eax=a:u8, edx=b:u8", check = 0x85f8_0acf, clobbers = "eax, edx, eflags")]
pub fn remove_ally(ctx: &mut Ctx, a: u8, b: u8) {
    if a != b && a < 5 && b < 5 {
        let p = player(a as u32);
        p.set_ally_mask(ctx, p.ally_mask(ctx) & !(1u8 << b));
        if a == LIST_OWNER.get(ctx) {
            crate::messages::push(ctx, MSG_ALLIANCE, 0x192u16.wrapping_add(b as u16));
        } else {
            tell_remote(ctx, a, MSG_ALLIANCE, 0x192u16.wrapping_add(b as u16), false);
        }
    }
}

/// Guest `0x46dadb`: clan `a` asks clan `b` to change their alliance. When `a` and `b` are the
/// same or `a` counts `b` as an ally, the alliance goes both ways ([`remove_ally`]). Otherwise a
/// human `b` (a clan from 4 up counts as AI) who is the list owner gets message 0x25d and a pair
/// flag of 800 for `(b, a)`, and the slot layout is redone in mode 1; an AI `b` starts a
/// proposal task ([`crate::ai::control::start_proposal_task`]).
#[port(0x46dadb, abi = "eax=a:u8, edx=b:u8", check = 0x7c40_fdbd, clobbers = "eax, edx, eflags")]
pub fn toggle_alliance(ctx: &mut Ctx, a: u8, b: u8) {
    if allied(ctx, a, b) {
        remove_ally(ctx, a, b);
        remove_ally(ctx, b, a);
    } else if crate::players::controller(ctx, b) == crate::layout::players::CONTROLLER_HUMAN {
        // Fix C51: the pair flag is part of the shared state, whoever is asked.
        if crate::multiplayer::alike(ctx) {
            pair_flag_of(b as u32, a as u32).set_ticks(ctx, 800);
        }
        if b == LIST_OWNER.get(ctx) {
            crate::messages::push(ctx, 0x21, 0x25d);
            pair_flag_of(b as u32, a as u32).set_ticks(ctx, 800);
            crate::misc::slots::layout_slots(ctx, 1);
        } else if ctx.ai_notice_for(b) {
            // Fix C20: a computer clan asks a human on another peer; the pair flag is shared.
            pair_flag_of(b as u32, a as u32).set_ticks(ctx, 800);
            ctx.ai_notice(crate::port::AiNotice { clan: b, kind: 0x21, value: 0x25d, slots: true });
        }
    } else {
        crate::ai::control::start_proposal_task(ctx, a, b);
    }
}

/// Guest `0x46d927`: makes clans `a` and `b` allies of each other ([`add_ally`] both ways, the
/// list owner being told in either case), then fires grudge event 0x10 for `(a, b)` and for
/// `(b, a)`.
#[port(0x46d927, abi = "eax=a:u8, edx=b:u8", check = 0x8d60_e4e7, clobbers = "eax, edx, eflags")]
pub fn make_allies(ctx: &mut Ctx, a: u8, b: u8) {
    set_ally_bit(ctx, a, b, 0x18f);
    set_ally_bit(ctx, b, a, 0x18f);
    grudge(ctx, a as u32, b as u32, 0x10);
    grudge(ctx, b as u32, a as u32, 0x10);
}

#[cfg(test)]
mod ally_tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn allies_are_added_removed_and_checked() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        crate::players::alloc_players(&mut ctx);
        LIST_OWNER.set(&mut ctx, 9);
        add_ally(&mut ctx, 1, 3);
        add_ally(&mut ctx, 1, 1);
        add_ally(&mut ctx, 5, 1);
        add_ally(&mut ctx, 1, 5);
        assert_eq!(player(1).ally_mask(&ctx), 1 << 3);
        add_ally(&mut ctx, 1, 2);
        remove_ally(&mut ctx, 1, 3);
        remove_ally(&mut ctx, 1, 7);
        assert_eq!(player(1).ally_mask(&ctx), 1 << 2);
    }

    #[test]
    fn making_allies_works_both_ways_and_fires_the_grudge_event() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        crate::players::alloc_players(&mut ctx);
        LIST_OWNER.set(&mut ctx, 9);
        make_allies(&mut ctx, 0, 2);
        assert_eq!(player(0).ally_mask(&ctx), 1 << 2);
        assert_eq!(player(2).ally_mask(&ctx), 1);
    }
}
