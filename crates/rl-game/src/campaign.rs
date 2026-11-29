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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn mission_is_zero_extended_with_zero_result_flags() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        CAMPAIGN_MISSION.set(&mut ctx, 0xc3);
        let (ax, fl) = mission(&mut ctx);
        assert_eq!(ax, 0x00c3);
        assert_eq!(fl & 0x8d5, 0x44, "ZF and PF set, SF/CF/AF/OF clear");
    }
}
