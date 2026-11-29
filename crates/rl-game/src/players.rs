//! Player (clan) records ([`crate::layout::players::Player`]). `docs/re/AI.md`.

use crate::layout::players::{CONTROLLER_AI, player};
use crate::port::{Ctx, port};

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
}
