//! Resource markers a building takes out of the stockpile, and the refresh after a building
//! changes (P3-038).

use crate::buildings::{roster, upkeep};
use crate::economy::stock;
use crate::layout::buildings::{Building, BuildingType};
use crate::layout::economy::Storage;
use crate::map::{scan, tiles};
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;

/// Sets the fill level of `clan`'s storages from the 16-bit `sum` of food and stone above the
/// theft floor: `sum / count * 7 / capacity`, the low byte kept (a zero capacity is a divide
/// error in the original, a panic here).
pub(crate) fn set_fill(ctx: &mut Ctx, clan: u8, sum: u16) {
    let s = Storage::at(clan as u32);
    let per_store = sum / s.count(ctx);
    let level = (per_store as u32 * 7) as i32 / s.capacity(ctx) as i32;
    s.set_fill(ctx, level as u8);
}

/// The food and stone of `clan` above the theft floor, as `available_into` stores them.
fn above_floor(ctx: &mut Ctx, clan: u8) -> (u16, u16) {
    ctx.with_stack(0x20, |ctx, base| {
        stock::available_into(ctx, base, base + 8, base + 4, base + 12, clan);
        (ctx.rd16(base), ctx.rd16(base + 8))
    })
}

/// Takes from `clan`'s stock of `kind` the share that the markers of a building stand for
/// (`amount` is the stock above its theft floor, `0` in the original's locals when there is
/// none) and returns the marker amount. With storages the share is half of what one storage holds
/// and the fill level is refreshed; without, the whole amount goes.
fn take_share(ctx: &mut Ctx, clan: u8, kind: u8, amount: u16) -> u16 {
    if amount == 0 {
        return amount;
    }
    let count = Storage::at(clan as u32).count(ctx);
    if count == 0 {
        stock::take(ctx, kind, amount, clan as u16);
        // The original tests the count again, and finds it still zero.
        return amount;
    }
    let share = (amount / count) >> 1;
    stock::take(ctx, kind, share, clan as u16);
    if Storage::at(clan as u32).count(ctx) != 0 {
        let (food, stone) = above_floor(ctx, clan);
        set_fill(ctx, clan, food.wrapping_add(stone));
    }
    share
}

/// Guest `0x41bb8a`: for `clan`, takes food (`mode` 0) or stone (`mode` 1) from the stock for
/// the markers of building `id` and puts them on `tile` ([`scan::add_markers`], kind 1 for food, 2
/// for stone). The amount is the stock above the theft floor, shared among the storages (half of
/// one storage's part, see [`take_share`]); when `half_cost` is set half the building type's food
/// or stone cost is added, and for stone the count is halved once more. Another `mode` does
/// nothing. A tile that holds markers of another kind takes none, so after the food the stone is
/// lost; with fix C33 goods that the tile does not take go to one near it
/// ([`tiles::tile_with_room`]).
#[port(
    0x41bb8a,
    abi = "eax=clan:u8, edx=id:u16, ebx=tile:u16, ecx=mode:u8, stack0=half_cost:u8",
    check = 0x7e3c_519a,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn take_marker_share(ctx: &mut Ctx, clan: u8, id: u16, tile: u16, mode: u8, half_cost: u8) {
    if mode > 1 {
        return;
    }
    let (food, stone) = above_floor(ctx, clan);
    // The building's type is read only for the half cost.
    let types = |ctx: &Ctx| BuildingType::at(Building::at(id as u32).kind(ctx) as u32);
    if mode == 0 {
        let mut amount = take_share(ctx, clan, 1, food);
        if half_cost != 0 {
            amount = (amount as u32 + types(ctx).field_08(ctx) as u32 / 2) as u16;
        }
        put_down(ctx, tile, 1, amount);
    } else {
        let mut amount = take_share(ctx, clan, 2, stone);
        if half_cost != 0 {
            amount = (amount as u32 + types(ctx).field_0a(ctx) as u32 / 2) as u16;
        }
        put_down(ctx, tile, 2, amount >> 1);
    }
}

/// Puts `count` markers of `kind` on `tile`, or with fix C33 where there is room for them.
fn put_down(ctx: &mut Ctx, tile: u16, kind: u8, count: u16) {
    let mut tile = tile;
    if count != 0 && ctx.rules().has(Fix::C33) {
        match tiles::tile_with_room(ctx, tile, kind + 0x42) {
            Some(t) => tile = t,
            None => return,
        }
    }
    scan::add_markers(ctx, tile, kind, count);
}

/// Guest `0x41cc70`: refreshes building `id` after it changed: rebuilds its group list, clears
/// the link of a type 4, refreshes the storage fill level of a type 3, then moves the fog
/// watchers around its centre (the disc cleared is 3 wider than the one watched, by type; a
/// type above 0x15 uses `edi` as the radius). Types 9, 0xc and 0x11 skip all this. Sets the
/// word at +0x84 to 200.
#[port(0x41cc70, frame = 0x2c, abi = "eax=id:u16, edi=edi:u32", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn refresh(ctx: &mut Ctx, id: u16, edi: u32) {
    let b = Building::at(id as u32);
    roster::rebuild_group_list(ctx, b.owner(ctx), b.kind(ctx));
    let kind = b.kind(ctx);
    if !matches!(kind, 0x11 | 9 | 0xc) {
        if kind == 4 {
            b.set_link(ctx, 0);
        } else if kind == 3 {
            let owner = b.owner(ctx);
            if owner < 4 {
                upkeep::refresh_fill(ctx, owner);
            }
        }
        let radius: u32 = match b.kind(ctx) {
            0 => 0x14,
            1 | 3 | 5..=8 | 0xd..=0x10 | 0x12 | 0x14 => 8,
            2 => 10,
            4 => 5,
            0xa | 0xb => 7,
            0x11 | 0x13 | 0x15 => 4,
            _ => edi,
        };
        let centre = crate::buildings::area::occupied_centre(ctx, id) as u16;
        let owner = b.owner(ctx);
        scan::clear_disc(ctx, centre, radius.wrapping_add(3) & 0xffff, owner);
        scan::watch_disc(ctx, centre, radius & 0xffff, owner);
    }
    b.set_field_84(ctx, 200);
}
