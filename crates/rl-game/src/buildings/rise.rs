//! A building's level-rise step (P3-048). Roles of the fields are *unverified*.

use crate::buildings::clear_task;
use crate::buildings::traffic::receive_unit;
use crate::layout::buildings::Building;
use crate::port::{Ctx, port};
use crate::units::kinds::class_0b_11;
use crate::units::ops::byte_98;
use crate::units::squad_orders::tick_frame;

/// Guest `0x421387`: one step of the sequence at +0x7e of building `id`, driven by the unit at
/// +0x88 (nothing happens when there is none).
///
/// Step 0 sets the flag at +0x75 and, when the level (+0x76) is 7, moves on to step 1. Step 1
/// needs level 7 and the flag set: while the counter at +0x82 is above a threshold (-85 for
/// unit types 0xb-0x11 and for type 3, else -52, compared as signed words) it loses the byte
/// at +0x98 of the unit and the unit ticks its frame counter; otherwise the flag is cleared and
/// the step moves on to 2. Step 2 needs level 0 and the flag clear: the unit is received into the
/// building ([`receive_unit`], with `edi` as given) and the task is cleared.
#[port(0x421387, frame = 0x10, abi = "eax=id:u16, edi=edi:u32", check = 0x2544_67da, clobbers = "eax, eflags")]
pub fn rise_step(ctx: &mut Ctx, id: u16, edi: u32) {
    let b = Building::at(id as u32);
    let slot = b.target2(ctx);
    let kind = crate::units::kind(ctx, slot).0 as u8;
    let mut threshold: i16 = if class_0b_11(ctx, kind as u32) & 0xff != 0 { -85 } else { -52 };
    if crate::units::kind(ctx, slot).0 as u8 == 3 {
        threshold = -85;
    }
    if slot == 0xffff {
        return;
    }
    match b.field_7e(ctx) {
        0 => {
            b.set_level_rising(ctx, 1);
            if b.level(ctx) == 7 {
                b.set_field_7e(ctx, b.field_7e(ctx).wrapping_add(1));
            }
        }
        1 => {
            if !(b.level(ctx) == 7 && b.level_rising(ctx) != 0) {
                return;
            }
            if threshold < b.field_82(ctx) as i16 {
                let loss = byte_98(ctx, slot) as u8 as u16;
                b.set_field_82(ctx, b.field_82(ctx).wrapping_sub(loss));
                tick_frame(ctx, slot);
            } else {
                b.set_level_rising(ctx, 0);
                b.set_field_7e(ctx, b.field_7e(ctx).wrapping_add(1));
            }
        }
        2 if b.level(ctx) == 0 && b.level_rising(ctx) == 0 => {
            receive_unit(ctx, id as u32, slot, edi);
            clear_task(ctx, id);
        }
        _ => {}
    }
}
