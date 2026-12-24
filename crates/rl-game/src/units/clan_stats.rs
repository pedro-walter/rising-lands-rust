//! Unit fields set from the per-clan tables ([`crate::clan_tables`]). Roles of the fields are
//! *unverified*.

use crate::clan_tables::entry_field;
use crate::layout::units::{Unit, unit};
use crate::port::{Ctx, port};
use crate::units::ops::kind_code;

/// Units in the table.
const SLOTS: u32 = 0x320;

/// The address of the record of unit `slot`.
fn rec(ctx: &Ctx, slot: u32) -> Unit {
    unit(ctx, slot)
}

/// Guest `0x448270`: field 12 of the clan entry of unit type 4 for `clan`, plus 10 (in AL; the
/// bits above are those [`entry_field`] returns).
#[port(0x448270, frame = 0x8, abi = "eax=clan:u8 -> eax", check = 0x05ae_b66d, clobbers = "eflags")]
pub fn type4_cap_reg(ctx: &mut Ctx, clan: u8) -> u32 {
    let v = entry_field(ctx, clan, 0xc, 4, 0);
    (v & !0xff) | (v as u8).wrapping_add(10) as u32
}

/// Guest `0x4482d3`: adds `delta` to the byte at +0xda of unit `slot` (wrapping), and caps it at
/// field 12 of its clan entry for its type plus 10.
#[port(0x4482d3, frame = 0xc, abi = "eax=slot:u16, edx=delta:u8", check = 0xdae9_5e1d, clobbers = "eax, edx, eflags")]
pub fn add_capped_da(ctx: &mut Ctx, slot: u16, delta: u8) {
    let off = slot as u32 * Unit::STRIDE;
    let r = rec(ctx, slot as u32);
    let v = r.byte_da(ctx).wrapping_add(delta);
    r.set_byte_da(ctx, v);
    let r = rec(ctx, slot as u32);
    let (owner, kind) = (r.owner(ctx), r.kind(ctx));
    let cap = (entry_field(ctx, owner, 0xc, kind, off) & 0xffff) as i32 + 10;
    if r.byte_da(ctx) as i32 >= cap {
        let r = rec(ctx, slot as u32);
        let (owner, kind) = (r.owner(ctx), r.kind(ctx));
        let c = entry_field(ctx, owner, 0xc, kind, off) as u8;
        let r = rec(ctx, slot as u32);
        r.set_byte_da(ctx, c.wrapping_add(10));
    }
}

/// Guest `0x4475ef`: for every unit of `clan` in a state other than 0 and 4, sets the slot count
/// of its member list (the word at +0xc) to field 1 of the clan entry for its type plus
/// [`kind_code`] of the type.
#[port(0x4475ef, frame = 0x18, abi = "eax=clan:u8", check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn set_list_slots(ctx: &mut Ctx, clan: u8) {
    for slot in 0..SLOTS {
        let r = rec(ctx, slot);
        if matches!(r.state(ctx), 0 | 4) || r.owner(ctx) != clan {
            continue;
        }
        let kind = r.kind(ctx);
        let code = kind_code(ctx, kind);
        let v = entry_field(ctx, clan, 1, kind, slot);
        r.set_list_slots(ctx, v.wrapping_add(code) as u16);
    }
}

#[cfg(test)]
mod tests;
