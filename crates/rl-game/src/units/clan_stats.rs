//! Unit fields set from the per-clan tables ([`crate::clan_tables`]). Roles of the fields are
//! *unverified*.

use crate::clan_tables::entry_field;
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::{Ctx, Mem, port};
use crate::units::ops::kind_code;

/// Units in the table.
const SLOTS: u32 = 0x320;

/// The address of the record of unit `slot`.
fn rec(ctx: &Ctx, slot: u32) -> u32 {
    UNITS_PTR.get(ctx).wrapping_add(slot * Unit::STRIDE)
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
    let v = ctx.rd8(r + 0xda).wrapping_add(delta);
    ctx.wr8(r + 0xda, v);
    let r = rec(ctx, slot as u32);
    let (owner, kind) = (ctx.rd8(r), ctx.rd8(r + 1));
    let cap = (entry_field(ctx, owner, 0xc, kind, off) & 0xffff) as i32 + 10;
    if ctx.rd8(r + 0xda) as i32 >= cap {
        let r = rec(ctx, slot as u32);
        let (owner, kind) = (ctx.rd8(r), ctx.rd8(r + 1));
        let c = entry_field(ctx, owner, 0xc, kind, off) as u8;
        let r = rec(ctx, slot as u32);
        ctx.wr8(r + 0xda, c.wrapping_add(10));
    }
}

/// Guest `0x4475ef`: for every unit of `clan` in a state other than 0 and 4, sets the slot count
/// of its member list (the word at +0xc) to field 1 of the clan entry for its type plus
/// [`kind_code`] of the type.
#[port(0x4475ef, frame = 0x18, abi = "eax=clan:u8", check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn set_list_slots(ctx: &mut Ctx, clan: u8) {
    for slot in 0..SLOTS {
        let r = rec(ctx, slot);
        if matches!(ctx.rd8(r + 2), 0 | 4) || ctx.rd8(r) != clan {
            continue;
        }
        let kind = ctx.rd8(r + 1);
        let code = kind_code(ctx, kind);
        let v = entry_field(ctx, clan, 1, kind, slot);
        ctx.wr16(r + 0xc, v.wrapping_add(code) as u16);
    }
}

#[cfg(test)]
mod tests;
