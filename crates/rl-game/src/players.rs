//! Player (clan) records ([`crate::layout::players::Player`]). `docs/re/AI.md`.

use crate::layout::TICK_COUNTER;
use crate::layout::players::*;
use crate::port::{Ctx, Mem, port};

/// Guest `0x46d817`, with the register it returns: the controller of clan `al` (byte +1 of its
/// record), or [`CONTROLLER_AI`] in AL for clans 4 and up, the other bits of EAX kept. Rust
/// callers use [`controller`].
#[port(0x46d817, abi = "eax -> eax", check = 0xd5f1_dcc3, clobbers = "eflags")]
pub fn controller_reg(ctx: &mut Ctx, eax: u32) -> u32 {
    let clan = eax as u8;
    if clan < 4 { player(ctx, clan as u32).controller(ctx) as u32 } else { (eax & !0xff) | CONTROLLER_AI as u32 }
}

/// The controller of `clan`: none, human or AI ([`crate::layout::players::CONTROLLER_HUMAN`],
/// ...). Clans 4 and up (the black clan) count as AI.
pub fn controller(ctx: &mut Ctx, clan: u8) -> u8 {
    controller_reg(ctx, clan as u32) as u8
}

/// Guest `0x46d7f2`: sets up the record of clan `clan`: its clan number and its controller.
#[port(0x46d7f2, abi = "eax=clan:u8, edx=controller:u8", check = 0xc3d6_5429, clobbers = "eax, eflags")]
pub fn init_record(ctx: &mut Ctx, clan: u8, controller: u8) {
    player(ctx, clan as u32).set_clan(ctx, clan);
    player(ctx, clan as u32).set_controller(ctx, controller);
}

/// Guest `0x46d6d6`: stores the multiplayer player id of clan `clan`.
#[port(0x46d6d6, abi = "eax=clan:u8, edx=net_id:u32", check = 0x0639_6412, clobbers = "eax, edx, eflags")]
pub fn set_net_id(ctx: &mut Ctx, clan: u8, net_id: u32) {
    player(ctx, clan as u32).set_net_id(ctx, net_id);
}

/// The address of the counter of hostile acts of clan `a` against clan `b`.
fn hostile_acts(a: u32, b: u32) -> u32 {
    HOSTILE_ACTS + a * 0x14 + b * 4
}

/// Guest `0x46d600`: counts one more hostile act of clan `a` against clan `b`; nothing for clans
/// 4 and up.
#[port(0x46d600, abi = "eax=a:u8, edx=b:u8", check = 0x9107_3f99, clobbers = "eax, edx, eflags")]
pub fn count_hostile_act(ctx: &mut Ctx, a: u8, b: u8) {
    if a < 4 && b < 4 {
        let at = hostile_acts(a as u32, b as u32);
        ctx.wr32(at, ctx.rd32(at).wrapping_add(1));
    }
}

/// Guest `0x46d628`: does nothing (a stub the game loop calls).
#[port(0x46d628, abi = "", check = 0xf924_200a)]
pub fn stub(_ctx: &mut Ctx) {}

/// Guest `0x46d629`: every 2000 ticks, for each ordered pair of different clans 0-3 that did no
/// hostile act since the last time, fires grudge event [`GRUDGE_QUIET`] (clan `a` against `b`);
/// every counter is reset to 0 on the way.
#[port(0x46d629, abi = "", check = 0xd565_414c, clobbers = "eax, eflags")]
pub fn quiet_grudges(ctx: &mut Ctx) {
    if !TICK_COUNTER.get(ctx).is_multiple_of(2000) {
        return;
    }
    for a in 0..4u32 {
        for b in 0..4u32 {
            if ctx.rd32(hostile_acts(a, b)) == 0 && a != b {
                crate::diplomacy::grudge(ctx, a, b, GRUDGE_QUIET);
            }
            ctx.wr32(hostile_acts(a, b), 0);
        }
    }
}

/// Guest `0x46da1e`: whether the dword at row `a`, column `b` of [`PAIR_FLAGS`] is not 0 (the
/// result is 0 or 1 in all of EAX).
#[port(0x46da1e, abi = "eax=a:u8, edx=b:u8 -> eax", check = 0xcec5_7a9f, clobbers = "eflags")]
pub fn pair_flag(ctx: &mut Ctx, a: u8, b: u8) -> u32 {
    (ctx.rd32(PAIR_FLAGS + (a as u32) * 16 + (b as u32) * 4) != 0) as u32
}

/// Copies the alliance mask and the four attitudes of every clan 0-3 from the records at `from`
/// to the records at `to`.
fn copy_diplomacy(ctx: &mut Ctx, from: u32, to: u32) {
    for clan in 0..4 {
        let (src, dst) = (Player::from_addr(from).offset(clan), Player::from_addr(to).offset(clan));
        let mask = src.ally_mask(ctx);
        dst.set_ally_mask(ctx, mask);
    }
    for clan in 0..4 {
        let (src, dst) = (Player::from_addr(from).offset(clan), Player::from_addr(to).offset(clan));
        for b in 0..4 {
            let v = src.attitude(ctx, b);
            dst.set_attitude(ctx, b, v);
        }
    }
}

/// Guest `0x46dee5`: saves the alliance masks and attitudes of the four clans from the player
/// records ([`PLAYERS_PTR`]) into the saved copy ([`SAVED_PLAYERS_PTR`]).
#[port(0x46dee5, abi = "", check = 0x29a8_1760, clobbers = "eax, eflags")]
pub fn save_diplomacy(ctx: &mut Ctx) {
    let (from, to) = (PLAYERS_PTR.get(ctx), SAVED_PLAYERS_PTR.get(ctx));
    copy_diplomacy(ctx, from, to);
}

/// Guest `0x46df41`: the reverse of [`save_diplomacy`]: restores the alliance masks and attitudes
/// from the saved copy, so both carry over to the next mission.
#[port(0x46df41, abi = "", check = 0x29a8_1760, clobbers = "eax, eflags")]
pub fn restore_diplomacy(ctx: &mut Ctx) {
    let (from, to) = (SAVED_PLAYERS_PTR.get(ctx), PLAYERS_PTR.get(ctx));
    copy_diplomacy(ctx, from, to);
}

/// Guest `0x46d6c2`: frees the live player records ([`PLAYERS_PTR`]) and the saved copy
/// ([`SAVED_PLAYERS_PTR`]); a tail call frees the saved copy last.
#[port(0x46d6c2, abi = "", check = 0x8338_e6c2, clobbers = "eax, eflags")]
pub fn free_players(ctx: &mut Ctx) {
    let live = PLAYERS_PTR.get(ctx);
    crate::memory::free_locked(ctx, live);
    let saved = SAVED_PLAYERS_PTR.get(ctx);
    crate::memory::free_locked(ctx, saved);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::players::{CONTROLLER_HUMAN, PLAYERS_PTR};
    use crate::port::testing::FlatBackend;

    #[test]
    fn controller_of_the_black_clan_is_ai() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        PLAYERS_PTR.set(&mut ctx, 0x40_6000);
        player(&ctx, 0).set_controller(&mut ctx, CONTROLLER_HUMAN);
        assert_eq!(controller(&mut ctx, 0), CONTROLLER_HUMAN);
        assert_eq!(controller_reg(&mut ctx, 0x1234_5600), CONTROLLER_HUMAN as u32);
        assert_eq!(controller_reg(&mut ctx, 0x1234_5604), 0x1234_5602);
    }

    #[test]
    fn records_hold_clan_controller_and_net_id() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        PLAYERS_PTR.set(&mut ctx, 0x40_6000);
        init_record(&mut ctx, 2, CONTROLLER_HUMAN);
        set_net_id(&mut ctx, 2, 0xabcd);
        assert_eq!((ctx.rd8(0x40_6000 + 0x28), ctx.rd8(0x40_6000 + 0x29), ctx.rd32(0x40_6000 + 0x30)), (2, 1, 0xabcd));
    }

    #[test]
    fn hostile_acts_are_counted_and_quiet_pairs_turn_into_grudges() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        count_hostile_act(&mut ctx, 1, 2);
        count_hostile_act(&mut ctx, 1, 2);
        count_hostile_act(&mut ctx, 4, 2);
        count_hostile_act(&mut ctx, 1, 4);
        assert_eq!(ctx.rd32(HOSTILE_ACTS + 0x14 + 8), 2);
        assert_eq!(ctx.rd32(HOSTILE_ACTS + 4 * 0x14 + 8), 0);
        PLAYERS_PTR.set(&mut ctx, 0x40_6000);
        GrudgeEvent::at(GRUDGE_QUIET).set_threshold(&mut ctx, 100);
        TICK_COUNTER.set(&mut ctx, 1999);
        quiet_grudges(&mut ctx);
        assert_eq!(ctx.rd32(HOSTILE_ACTS + 0x14 + 8), 2, "only on every 2000th tick");
        TICK_COUNTER.set(&mut ctx, 4000);
        quiet_grudges(&mut ctx);
        assert_eq!(ctx.rd32(HOSTILE_ACTS + 0x14 + 8), 0);
        // Each of the 12 quiet pairs fired the event once: its counter is 11 + 1 (pair 1-2 had acts).
        assert_eq!(GrudgeEvent::at(GRUDGE_QUIET).counter(&ctx), 11);
        stub(&mut ctx);
    }

    #[test]
    fn pair_flags_are_zero_or_one() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        ctx.wr32(PAIR_FLAGS + 16 + 8, 0x100);
        assert_eq!((pair_flag(&mut ctx, 1, 2), pair_flag(&mut ctx, 1, 1), pair_flag(&mut ctx, 2, 2)), (1, 0, 0));
    }

    #[test]
    fn diplomacy_is_saved_and_restored() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        PLAYERS_PTR.set(&mut ctx, 0x40_6000);
        SAVED_PLAYERS_PTR.set(&mut ctx, 0x40_7000);
        player(&ctx, 1).set_ally_mask(&mut ctx, 0x0d);
        player(&ctx, 3).set_attitude(&mut ctx, 2, -17);
        player(&ctx, 3).set_controller(&mut ctx, CONTROLLER_HUMAN);
        save_diplomacy(&mut ctx);
        assert_eq!(Player::from_addr(0x40_7000).offset(1).ally_mask(&ctx), 0x0d);
        assert_eq!(Player::from_addr(0x40_7000).offset(3).attitude(&ctx, 2), -17);
        assert_eq!(Player::from_addr(0x40_7000).offset(3).controller(&ctx), 0, "only masks and attitudes");
        player(&ctx, 1).set_ally_mask(&mut ctx, 0);
        player(&ctx, 3).set_attitude(&mut ctx, 2, 5);
        restore_diplomacy(&mut ctx);
        assert_eq!((player(&ctx, 1).ally_mask(&ctx), player(&ctx, 3).attitude(&ctx, 2)), (0x0d, -17));
    }

    #[test]
    fn free_players_frees_both_tables() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let live = crate::memory::alloc_locked(&mut ctx, 0x14);
        let saved = crate::memory::alloc_locked(&mut ctx, 0x14);
        PLAYERS_PTR.set(&mut ctx, live);
        SAVED_PLAYERS_PTR.set(&mut ctx, saved);
        free_players(&mut ctx);
    }
}

/// Guest `0x46d6a3`: allocates the live player table and its saved copy (0x64 bytes each) into
/// [`PLAYERS_PTR`] and [`SAVED_PLAYERS_PTR`]. The counterpart of [`free_players`].
#[port(0x46d6a3, abi = "", check = 0x7290_7fbd, clobbers = "eax, eflags")]
pub fn alloc_players(ctx: &mut Ctx) {
    let live = crate::memory::alloc_locked(ctx, 0x64);
    PLAYERS_PTR.set(ctx, live);
    let saved = crate::memory::alloc_locked(ctx, 0x64);
    SAVED_PLAYERS_PTR.set(ctx, saved);
}
