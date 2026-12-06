//! Ending a barter between two clans (P3-047): the units each side owes are taken and the
//! wanted ones made up.

use super::exchange::nth_unit_of_kind;
use super::flow::take_offers;
use super::wants::fill_wants;
use crate::buildings::spawn::spawn_at_clan_building;
use crate::buildings::table_addr;
use crate::groups;
use crate::layout::trade::{OFFER_UNITS, PARTNER, SELF_ONLY, SWAP_FLAG, WANT_UNITS};
use crate::layout::units::LIST_OWNER;
use crate::players;
use crate::port::{Ctx, Mem, port};

/// Guest `0x461bea`: flips the swap flag of clan `a`; unless the flag of `b` is set or `a` is a
/// human clan, stops. Otherwise takes the offers ([`take_offers`]), fills the wants
/// ([`fill_wants`]) and clears both flags.
#[port(0x461bea, abi = "eax=a:u8, edx=b:u8", check = 0x0287_5ef1, clobbers = "eax, edx, eflags")]
pub fn finish(ctx: &mut Ctx, a: u8, b: u8) {
    let was = SWAP_FLAG.get(ctx, a as u32);
    SWAP_FLAG.set(ctx, a as u32, (was == 0) as u8);
    if SWAP_FLAG.get(ctx, b as u32) == 0 && players::controller(ctx, a) != 2 {
        return;
    }
    take_offers(ctx, a, b);
    fill_wants(ctx, a, b);
    SWAP_FLAG.set(ctx, a as u32, 0);
    SWAP_FLAG.set(ctx, b as u32, 0);
}

fn row(clan: u8, kind: u8) -> u32 {
    clan as u32 * 0x34 + kind as u32 * 2
}

/// Guest `0x464cfd`: settles one unit `kind` of the trade of clan `a`. Returns 1 when something
/// was missing and had to be queued, else 0.
///
/// With the partner being the clan itself (or `a` trading alone) the unit offered is searched
/// among the buildings of `a` and queued in the table of buildings (list kind 6) when absent;
/// then, when the partner wants it, a unit is spawned for the partner, searched again and the
/// want lowered by one. Otherwise the wanted unit is searched in the clan being played and
/// queued when absent, and the partner's offer (counted with the partner's want count, as the
/// original does) is spawned, searched and lowered.
#[port(0x464cfd, abi = "eax=a:u8, edx=kind:u8 -> al", check = 0xb363_9bcd, clobbers = "edx, eflags")]
pub fn settle_unit(ctx: &mut Ctx, a: u8, kind: u8) -> u8 {
    let partner = if SELF_ONLY.get(ctx, a as u32) == 1 { a } else { PARTNER.get(ctx, a as u32) };
    let mut result = 0u8;
    let list = table_addr(ctx, 8, a);
    if partner == a {
        let n = ctx.rd16(OFFER_UNITS + row(a, kind));
        if n != 0 && nth_unit_of_kind(ctx, a as u16, kind as u16, n as u32) as u8 == 0 {
            result = 1;
            groups::add(ctx, list, 6, kind as u16);
        }
        let want = WANT_UNITS + row(partner, kind);
        if ctx.rd16(want) != 0 {
            spawn_at_clan_building(ctx, kind, PARTNER.get(ctx, a as u32));
            let n = ctx.rd16(want) as u32;
            let p = PARTNER.get(ctx, a as u32);
            if nth_unit_of_kind(ctx, p as u16, kind as u16, n) as u8 == 0 {
                result = 1;
            }
            let v = ctx.rd16(want).wrapping_sub(1);
            ctx.wr16(want, v);
        }
    } else {
        let want = WANT_UNITS + row(partner, kind);
        let n = ctx.rd16(want);
        if n != 0 {
            let owner = LIST_OWNER.get(ctx);
            if nth_unit_of_kind(ctx, owner as u16, kind as u16, n as u32) as u8 == 0 {
                result = 1;
                groups::add(ctx, list, 6, kind as u16);
            }
        }
        let offer = OFFER_UNITS + row(partner, kind);
        if ctx.rd16(offer) != 0 {
            spawn_at_clan_building(ctx, kind, PARTNER.get(ctx, a as u32));
            let n = ctx.rd16(want) as u32;
            if nth_unit_of_kind(ctx, partner as u16, kind as u16, n) as u8 == 0 {
                result = 1;
            }
            let v = ctx.rd16(offer).wrapping_sub(1);
            ctx.wr16(offer, v);
        }
    }
    result
}
