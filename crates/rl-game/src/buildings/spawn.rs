//! Units appearing at a clan's building (P3-046).

use crate::buildings::area::occupied_centre;
use crate::groups;
use crate::layout::buildings::Building;
use crate::port::{Ctx, Mem, port};
use crate::units::events::join_leader;
use crate::units::init::spawn;
use crate::units::kinds::class_0b_11;
use crate::units::records::set_state;

/// The slots of the buildings of each clan: ten words per clan, 0xffff for none.
const CLAN_SLOTS: u32 = 0x4e296c;

/// Spawns a unit of kind `kind` at the occupied centre of building `slot` and adds it to the
/// building's group list. For the kinds 0xb to 0x11 a leader of type 9 owned by `owner` appears
/// first, the unit itself is owned by 0xc8 and joins the leader ([`join_leader`]); the leader is
/// set to state 0xe. The unit is set to state 0xe in both cases.
pub(crate) fn spawn_into(ctx: &mut Ctx, slot: u16, kind: u8, owner: u8) {
    let b = Building::at(slot as u32).addr;
    let unit;
    if class_0b_11(ctx, kind as u32) & 0xff != 0 {
        let c = occupied_centre(ctx, slot);
        let leader = spawn(ctx, c & 0xffff, 1, 9, owner);
        let c = occupied_centre(ctx, slot);
        unit = spawn(ctx, c & 0xffff, 1, kind, 0xc8);
        join_leader(ctx, unit as u16, leader as u16);
        set_state(ctx, leader as u16, 0xe);
    } else {
        let c = occupied_centre(ctx, slot);
        unit = spawn(ctx, c & 0xffff, 1, kind, owner);
    }
    set_state(ctx, unit as u16, 0xe);
    groups::add(ctx, b.wrapping_add(0xc), 1, unit as u16);
}

/// Guest `0x464a82`: at the first building in the slots of clan `clan` (ten words, none being
/// 0xffff) spawns a unit of kind `kind` ([`spawn_into`]).
#[port(0x464a82, abi = "eax=kind:u8, edx=clan:u8", check = 0xc7cb_e52e, clobbers = "eax, edx, eflags")]
pub fn spawn_at_clan_building(ctx: &mut Ctx, kind: u8, clan: u8) {
    let mut slot = 0xffff;
    for i in 0..10u32 {
        let s = ctx.rd16(CLAN_SLOTS + clan as u32 * 0x14 + i * 2);
        if s != 0xffff {
            slot = s;
            break;
        }
    }
    if slot == 0xffff {
        return;
    }
    spawn_into(ctx, slot, kind, clan);
}
