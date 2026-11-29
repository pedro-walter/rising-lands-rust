//! Campaign progress.

use crate::layout::CAMPAIGN_MISSION;
use crate::port::{Ctx, port};
use rl_mem::x86::flags;

/// The current campaign mission ([`CAMPAIGN_MISSION`]), zero-extended into AX. The original
/// clears AH with `xor ah, ah`, so the flags are those of a zero byte result.
#[port(0x46c11a, abi = "-> ax, flags", check = 0x481c_9584)]
pub fn mission(ctx: &mut Ctx) -> (u16, u32) {
    (CAMPAIGN_MISSION.get(ctx) as u16, flags::logic(0, 8))
}
