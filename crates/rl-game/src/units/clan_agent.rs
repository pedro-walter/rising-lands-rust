//! The per-clan agent unit ([`CLAN_RECORDS`]: a counter word at +0, the unit at +4 (0xffff for
//! none) and a word at +6 that holds a random map column). Roles are *unverified*.

use super::lifecycle::place;
use super::ops::deselect_if_selected;
use super::{init, orders};
use crate::ai::planner::unit_event;
use crate::layout::map::MAP_WIDTH;
use crate::layout::ranking::CLAN_RECORDS;
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::{Ctx, Mem, port};

/// The unit type [`acquire`] spawns.
const AGENT_KIND: u8 = 0x11;

/// Guest `0x441baa`: takes a hold on the agent of `clan`. The first hold (counter 0) makes sure
/// the clan has the unit: when its slot holds 0xffff a unit of type 0x11 is spawned at a random
/// column (kept at +6), told to the AI as event 0x45 and placed on the map. The unit is sent to
/// the centre of the clan's first building of kind 2, or 0x200 below the centre of its first of
/// kind 0x12, and remembered at +4. Every call raises the counter.
#[port(0x441baa, abi = "eax=clan:u8", check = 0x0462_6e5f, clobbers = "eax, eflags")]
pub fn acquire(ctx: &mut Ctx, clan: u8) {
    let rec = CLAN_RECORDS + clan as u32 * 8;
    if ctx.rd16(rec) == 0 {
        let mut unit = ctx.rd16(rec + 4) as u32;
        if unit == 0xffff {
            let column = crate::rng::rand(ctx) % MAP_WIDTH.get(ctx) as u32;
            ctx.wr16(rec + 6, column as u16);
            unit = init::spawn(ctx, column & 0xffff, 1, AGENT_KIND, clan) & 0xffff;
            unit_event(ctx, unit as u16, 0x45, 0);
            place(ctx, unit as u16);
        }
        let mut building = crate::buildings::find_kind_owner(ctx, 2, clan) & 0xffff;
        let mut tile;
        if building == 0xffff {
            building = crate::buildings::find_kind_owner(ctx, 0x12, clan) & 0xffff;
            tile = crate::buildings::area::occupied_centre(ctx, building as u16) as u16;
            tile = tile.wrapping_add(0x200);
        } else {
            tile = crate::buildings::area::occupied_centre(ctx, building as u16) as u16;
        }
        orders::send_to(ctx, unit as u16, tile);
        ctx.wr16(CLAN_RECORDS + clan as u32 * 8 + 4, unit as u16);
    }
    let count = ctx.rd16(CLAN_RECORDS + clan as u32 * 8);
    ctx.wr16(CLAN_RECORDS + clan as u32 * 8, count.wrapping_add(1));
}

/// Guest `0x441d4f`: lets go of the agent of `clan`. When the counter is nonzero it is lowered,
/// and at 0 the unit (at +4) is put into state 0x1e unless it is in state 0 or 4 (and deselected
/// when selected), sent to the tile at +6 and told to the AI as event 0x44.
#[port(0x441d4f, abi = "eax=clan:u8", check = 0xdc18_3a2d, clobbers = "eax, eflags")]
pub fn release(ctx: &mut Ctx, clan: u8) {
    let rec = CLAN_RECORDS + clan as u32 * 8;
    let count = ctx.rd16(rec);
    if count == 0 {
        return;
    }
    let count = count.wrapping_sub(1);
    ctx.wr16(rec, count);
    if count != 0 {
        return;
    }
    let unit = ctx.rd16(rec + 4);
    let r = UNITS_PTR.get(ctx).wrapping_add(unit as u32 * Unit::STRIDE);
    if !matches!(ctx.rd8(r + 2), 0 | 4) {
        let r = UNITS_PTR.get(ctx).wrapping_add(unit as u32 * Unit::STRIDE);
        ctx.wr8(r + 2, 0x1e);
        deselect_if_selected(ctx, unit);
    }
    let (unit, tile) = (ctx.rd16(rec + 4), ctx.rd16(rec + 6));
    orders::send_to(ctx, unit, tile);
    let unit = ctx.rd16(rec + 4);
    unit_event(ctx, unit, 0x44, 0);
}
