//! A group command on one unit: bringing its followers into action, or sending it to the
//! nearest tile of a class (P3-046).

use crate::layout::units::{SELECTED_UNIT, UNITS_PTR, Unit};
use crate::map::tiles::{find_class_near, find_tile_for_class};
use crate::port::{Ctx, Mem, port};
use crate::units::events::{clear_selection, counts_as_follower, group_action};
use crate::units::ops::reset_to_state_2;
use crate::units::orders::send_to;

/// Guest `0x444533`: acts on unit `slot` according to `mode`.
///
/// * 1: while the group list at +0xa has a member of kind 1 whose unit type counts as a follower
///   ([`counts_as_follower`]), runs [`group_action`] (mode 1) with the type of the first member
///   as the target.
/// * 2: resets the unit to state 2 and looks for a tile within 10 of it (any class for a
///   `target` of 0, else class `target + 0x42`); when found the unit goes to state 0x11 there
///   (mode kept at +0x82, target at +0x84, deselecting it if selected); when the class is not
///   found nearby the tile of the unit is tried, and without a result the unit is sent to the
///   tile at +0x7c ([`send_to`]).
///
/// Other modes do nothing.
#[port(
    0x444533,
    frame = 0x14,
    abi = "eax=slot:u16, edx=mode:u8, ebx=target:u16",
    check = 0x06d6_06f6,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn group_command(ctx: &mut Ctx, slot: u16, mode: u8, target: u16) {
    let rec = |ctx: &Ctx| UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
    let u = rec(ctx);
    match mode {
        1 => {
            let list = u.wrapping_add(0xa);
            loop {
                let mut found = false;
                let mut i: u16 = 0;
                while i < ctx.rd16(list + 2) {
                    if ctx.rd8(list + 0x42 + i as u32) == 1 {
                        let member = ctx.rd16(list + 6 + i as u32 * 2) as u32;
                        let kind = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(member * Unit::STRIDE + 1));
                        if counts_as_follower(kind) {
                            found = true;
                            break;
                        }
                    }
                    i = i.wrapping_add(1);
                }
                if !found {
                    return;
                }
                let first = ctx.rd16(u.wrapping_add(0x10)) as u32;
                let kind = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(first * Unit::STRIDE + 1));
                group_action(ctx, slot, 1, kind as u16);
            }
        }
        2 => {
            reset_to_state_2(ctx, slot);
            let here = ctx.rd16(u.wrapping_add(8)) as u32;
            let tile = if target == 0 {
                let r = find_class_near(ctx, here, 0xa, 0, 0);
                if r & 0xffff == 0xffff {
                    return;
                }
                r as u16
            } else {
                let class = (target as u8).wrapping_add(0x42);
                let r = find_class_near(ctx, here, 0xa, class, class);
                let near = if r & 0xffff == 0xffff { ctx.rd16(u.wrapping_add(8)) } else { r as u16 };
                let t = find_tile_for_class(ctx, near as u32, class);
                if t & 0xffff == 0xffff {
                    let at = ctx.rd16(u.wrapping_add(0x7c));
                    send_to(ctx, slot, at);
                    return;
                }
                t as u16
            };
            ctx.wr8(u.wrapping_add(0x82), mode);
            ctx.wr16(u.wrapping_add(0x84), target);
            ctx.wr8(u.wrapping_add(2), 0x11);
            let u = rec(ctx);
            ctx.wr16(u.wrapping_add(0x7e), tile);
            if slot == SELECTED_UNIT.get(ctx) {
                clear_selection(ctx);
            }
            ctx.wr8(u.wrapping_add(0x88), 0);
        }
        _ => {}
    }
}
