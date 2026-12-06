//! Sending the units a building holds out (P3-042). Roles of fields are *unverified*.

use super::area::{free_tile_near_corner, pick_clear_tile};
use super::sites::free_tile_or_base;
use crate::ai::planner::unit_event;
use crate::buildings::corner_tile;
use crate::groups;
use crate::layout::buildings::Building;
use crate::port::{Ctx, Mem, port};
use crate::units::{lifecycle, orders, state};

/// Guest `0x41d931`: moves the units out of the group list at +0xc of building `id`.
///
/// * Kind 8: every entry leaves the list (the first one each time) and is teleported to a free
///   tile near the building ([`free_tile_or_base`]) and told to the AI as event 0x42. Returns the
///   last entry taken (or what the original's stack word held when there was none).
/// * Another kind: a tile is chosen (a kind 5 building's clear tile, else the tile next to its
///   corner, remembered at +0x7c, and the corner tile itself); the first unit of kind 9 found in
///   the list leaves it, is teleported there, told to the AI as event 0x42 and sent to the tile
///   at +0x7c; that entry comes back (0xffff when none).
///
/// `esi` and `edi` are the caller's, which the tile routines read for some kinds.
#[port(0x41d931, abi = "eax=id:u16, esi=esi:u32, edi=edi:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn eject_units(ctx: &mut Ctx, id: u16, esi: u32, edi: u32) -> u32 {
    let entry_sp = ctx.sp();
    // Six saved registers, 0x14 bytes of locals, the argument word and the return address of each
    // call.
    ctx.with_stack(0x34, |ctx, _| {
        let b = Building::at(id as u32).addr;
        let list = b.wrapping_add(0xc);
        let kind = ctx.rd8(b.wrapping_add(8));
        if kind == 8 {
            let n = groups::len_reg(ctx, list) as u16;
            let mut last = None;
            for _ in 0..n {
                let unit = groups::remove_at(ctx, list, 0);
                last = Some(unit as u32);
                if unit == 0xffff {
                    continue;
                }
                let tile = free_tile_or_base(ctx, id, unit) as u16;
                lifecycle::teleport(ctx, unit, tile);
                unit_event(ctx, unit, 0x42, 0);
            }
            // With no pass the original returns an uninitialised local.
            return last.unwrap_or_else(|| ctx.rd32(entry_sp.wrapping_sub(0x28)));
        }
        let tile = if kind == 5 {
            pick_clear_tile(ctx, id)
        } else {
            let near = free_tile_near_corner(ctx, id, esi, edi);
            ctx.wr16(b.wrapping_add(0x7c), near as u16);
            corner_tile(ctx, id, esi, edi)
        } as u16;
        let n = groups::len_reg(ctx, list) as u16;
        for _ in 0..n {
            let taken = groups::remove(ctx, list, 1, 9);
            let unit = taken as u16;
            if unit == 0xffff {
                continue;
            }
            state::commit_word_76(ctx, unit);
            lifecycle::teleport(ctx, unit, tile);
            unit_event(ctx, unit, 0x42, 0);
            let target = ctx.rd16(b.wrapping_add(0x7c));
            orders::send_to(ctx, unit, target);
            return taken;
        }
        0xffff
    })
}
