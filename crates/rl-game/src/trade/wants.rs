//! Filling the wanted units and stock of a clan from its buildings (P3-046).

use crate::buildings::spawn::spawn_into;
use crate::economy::storage::spend;
use crate::layout::buildings::{Building, TYPE_8_LIMIT};
use crate::layout::economy::StockEntry;
use crate::layout::trade::{WANT_STOCK, WANT_UNITS};
use crate::port::{Ctx, Mem, port};
use crate::{buildings, groups, players, trade, units};

const CLAN_SLOTS: u32 = 0x4e296c;

/// The building of the first of clan `b`'s slots that has fewer than half of the type 8 limit
/// of group members of another clan, or 0xffff.
fn free_slot(ctx: &mut Ctx, b: u8) -> u16 {
    for idx in 0..10u32 {
        let s = ctx.rd16(CLAN_SLOTS + b as u32 * 0x14 + idx * 2);
        if s == 0xffff {
            continue;
        }
        let list = Building::at(s as u32).addr.wrapping_add(0xc);
        buildings::field_0c_addr(ctx, s);
        let len = groups::len_reg(ctx, list) as u16;
        let mut others: u32 = 0;
        for j in 0..len {
            let unit = groups::value_at(ctx, list, j) as u16;
            let owner = units::records::owner(ctx, unit);
            if owner != buildings::owner(ctx, s).0 as u8 {
                others += 1;
            }
        }
        if (others & 0xffff) < (TYPE_8_LIMIT.get(ctx) / 2) as u32 {
            return ctx.rd16(CLAN_SLOTS + b as u32 * 0x14 + idx * 2);
        }
    }
    0xffff
}

/// Guest `0x46189a`: fills the wants of clan `b` for the controller of clan `a`. For each unit
/// kind (0-0x19) it counts down the wanted units (words at 0x4e2a8c, 0x34 bytes per clan): each
/// one needs a building among the slots of `b` with room ([`free_slot`]). A human `a` takes a
/// unit of that kind from the members of its slot buildings and moves it into the building; an
/// AI `a` spawns one there ([`spawn_into`]). A want is counted off only when it was met. The
/// wanted stock (three words per clan) of kinds 0-2 is then paid from the storage for a human
/// `a` ([`spend`]) and added to the clan's stockpile, the want being cleared.
#[port(0x46189a, abi = "eax=a:u8, edx=b:u8", check = 0xdfcc_0af6, clobbers = "eax, edx, eflags")]
pub fn fill_wants(ctx: &mut Ctx, a: u8, b: u8) {
    for kind in 0..0x1au8 {
        let at = WANT_UNITS + b as u32 * 0x34 + kind as u32 * 2;
        let want = ctx.rd16(at) as u32;
        if want == 0 {
            continue;
        }
        let mut n: u8 = 0;
        while (n as u32) < want {
            let slot = free_slot(ctx, b);
            if slot != 0xffff {
                let building = Building::at(slot as u32).addr;
                let controller = players::controller(ctx, a);
                if controller == 1 {
                    let (found, id) = ctx.with_stack(0x38, |ctx, base| {
                        let r = trade::find_slot_member(ctx, a, kind, base + 8);
                        (r as u16, ctx.rd16(base + 8))
                    });
                    if found != 0xffff {
                        trade::remove_from_slots(ctx, id, found);
                        groups::add(ctx, building.wrapping_add(0xc), 1, found);
                        let w = ctx.rd16(at).wrapping_sub(1);
                        ctx.wr16(at, w);
                    }
                } else if players::controller(ctx, a) == 2 {
                    spawn_into(ctx, slot, kind, a);
                    let w = ctx.rd16(at).wrapping_sub(1);
                    ctx.wr16(at, w);
                }
            }
            n = n.wrapping_add(1);
        }
    }
    for i in 0..3u32 {
        let at = WANT_STOCK + b as u32 * 6 + i * 2;
        if ctx.rd16(at) == 0 {
            continue;
        }
        if players::controller(ctx, a) == 1 {
            let amount = ctx.rd16(at);
            spend(ctx, i as u8, amount, a);
        }
        let e = StockEntry::at(b as u32 * 4 + i);
        let have2 = ctx.rd16(e.addr.wrapping_add(2));
        let want = ctx.rd16(at);
        let have0 = ctx.rd16(e.addr);
        ctx.wr16(e.addr.wrapping_add(2), have2.wrapping_add(want));
        ctx.wr16(at, 0);
        ctx.wr16(e.addr, have0.wrapping_add(want));
    }
}
