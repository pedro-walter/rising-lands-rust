//! What a building's arrival and departure do to the per-clan counters (P3-043): the storage
//! count, the type 6 and type 0x12 counters and the group lists they drive, and the collapse of a
//! building.

use crate::ai::unit_events::building_event;
use crate::buildings::status::take_marker_share;
use crate::economy::{stock, storage::set_fill};
use crate::groups;
use crate::layout::buildings::{
    BUILDING_TABLE_4DD6E8, Building, BuildingType, CLAN_4DFAB8, RESET_4DFB48, TYPE_18_COUNTS,
};
use crate::layout::economy::{FOOD, STONE, Storage, stock as stock_entry};
use crate::layout::video::SHAKE_AMOUNT;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::units::{clan_agent, state};

/// The group list of `clan` in the table at [`BUILDING_TABLE_4DD6E8`] that holds its type 0x12
/// building entries (the records are 0x8f0 bytes apart).
fn type_18_list(clan: u8) -> u32 {
    (clan as u32).wrapping_mul(0x8f0).wrapping_add(BUILDING_TABLE_4DD6E8).wrapping_add(0x750)
}

/// Guest `0x41be88`: counts building `id` in for `clan` by its type: a storage (3) raises the
/// clan's storage count and, for a clan below 4 with storages, refreshes the fill level; a type 6
/// raises its per-clan counter; a type 0x12 takes a clan agent, raises its counter and, when the
/// owner's count exceeds the unit-pair word of the owner and 0x10 and no list entry 6 exists,
/// starts the list with one slot and an entry 6.
#[port(0x41be88, abi = "eax=id:u16, edx=clan:u8", check = 0x4dd7_001a, clobbers = "eax, edx, eflags")]
pub fn count_in(ctx: &mut Ctx, id: u16, clan: u8) {
    // Three saved registers, 0x10 bytes of locals and the return address of each call.
    ctx.with_stack(0x18, |ctx, base| {
        let rec = Building::at(id as u32);
        match rec.kind(ctx) {
            3 => {
                let s = Storage::at(clan as u32);
                let n = s.count(ctx).wrapping_add(1);
                s.set_count(ctx, n);
                if clan < 4 && n != 0 {
                    // The call pushes the clan below the locals (the frame's last slot), then
                    // the return address.
                    let locals = base + 4;
                    ctx.with_stack(4, |ctx, _| {
                        stock::available_into(ctx, locals + 0xc, locals + 8, locals, locals + 4, clan);
                    });
                    let sum = ctx.rd16(locals + 0xc).wrapping_add(ctx.rd16(locals + 8));
                    set_fill(ctx, clan, sum);
                }
            }
            6 => {
                let v = RESET_4DFB48.get(ctx, clan as u32).wrapping_add(1);
                RESET_4DFB48.set(ctx, clan as u32, v);
            }
            0x12 => {
                clan_agent::acquire(ctx, clan);
                let v = TYPE_18_COUNTS.get(ctx, clan as u32).wrapping_add(1);
                TYPE_18_COUNTS.set(ctx, clan as u32, v);
                let owner = ctx.rd8(rec.addr.wrapping_add(4));
                let have = TYPE_18_COUNTS.get(ctx, owner as u32);
                let want = state::pair_word(ctx, owner, 0x10);
                if have as i32 > want as i32 {
                    let list = type_18_list(clan);
                    if groups::count_matching(ctx, list, 6, 0x10) as u16 == 0 {
                        groups::reset(ctx, list, 1);
                        groups::add(ctx, list, 6, 0x10);
                    }
                }
            }
            _ => {}
        }
    });
}

/// Guest `0x41c017`: the reverse of [`count_in`] for building `id` of `clan`: a storage lowers the
/// storage count and, unless the building is in state 3, takes the food and stone markers
/// ([`take_marker_share`], from the stock of [`CLAN_4DFAB8`], the clan that last had a building come
/// down; with fix C37 from `clan`'s) onto its tile (+0x202); a type 6 lowers its counter and, at zero, clears the clan's grid row and rebuilds its groups; a type 0x12 releases
/// the clan agent, lowers its counter and, when the owner's count is no more than the unit-pair
/// word, empties the list to one slot and removes entry 6; a type 0x14 clears its queue and +0x104
/// and sets +0x108 to 1.
#[port(0x41c017, abi = "eax=id:u16, edx=clan:u8", check = 0xa830_4efb, clobbers = "eax, edx, eflags")]
pub fn count_out(ctx: &mut Ctx, id: u16, clan: u8) {
    // Four saved registers and the return address of each call.
    ctx.with_stack(0x14, |ctx, _| {
        let rec = Building::at(id as u32);
        match rec.kind(ctx) {
            3 => {
                let s = Storage::at(clan as u32);
                let n = s.count(ctx).wrapping_sub(1);
                s.set_count(ctx, n);
                if rec.state(ctx) != 3 {
                    let tile = rec.tile(ctx).wrapping_add(0x202);
                    // Each call pushes its last argument first.
                    for mode in 0..2u8 {
                        let owner = if ctx.rules().has(Fix::C37) { clan } else { CLAN_4DFAB8.get(ctx) };
                        take_marker_share(ctx, owner, id, tile, mode, 0);
                    }
                }
            }
            6 => {
                let v = RESET_4DFB48.get(ctx, clan as u32).wrapping_sub(1);
                RESET_4DFB48.set(ctx, clan as u32, v);
                if v == 0 {
                    crate::misc::grid_clear_row(ctx, clan);
                    crate::misc::groups_from_grid(ctx, clan);
                }
            }
            0x12 => {
                clan_agent::release(ctx, clan);
                let v = TYPE_18_COUNTS.get(ctx, clan as u32).wrapping_sub(1);
                TYPE_18_COUNTS.set(ctx, clan as u32, v);
                let owner = ctx.rd8(rec.addr.wrapping_add(4));
                let have = TYPE_18_COUNTS.get(ctx, owner as u32);
                let want = state::pair_word(ctx, owner, 0x10);
                if have as i32 <= want as i32 {
                    let list = type_18_list(clan);
                    groups::reset(ctx, list, 1);
                    groups::remove(ctx, list, 6, 0x10);
                }
            }
            0x14 => {
                ctx.wr8(rec.addr.wrapping_add(0x7a), 0);
                ctx.wr8(rec.addr.wrapping_add(0x104), 0);
                ctx.wr32(rec.addr.wrapping_add(0x108), 1);
            }
            _ => {}
        }
    });
}

/// Guest `0x41eddf`: when building `id` belongs to `owner`, it collapses: the AI is told (event 2),
/// the byte at +0x90 is set, the state becomes 3, a type other than 9 and 0xc shakes the screen
/// (strength 0x14), a type 0x14 gets +0x84 = 0x113, and half of the type's food and stone costs
/// go back to the owner's stock, to both the amount and the theft floor.
#[port(0x41eddf, abi = "eax=id:u16, edx=owner:u8", check = 0xba5f_98be, clobbers = "eax, edx, eflags")]
pub fn collapse(ctx: &mut Ctx, id: u16, owner: u8) {
    // Three saved registers, a local and the return address of each call.
    ctx.with_stack(0x14, |ctx, _| {
        let rec = Building::at(id as u32);
        if owner != rec.owner(ctx) {
            return;
        }
        building_event(ctx, id, 2, 0);
        ctx.wr8(rec.addr.wrapping_add(0x90), 1);
        let kind = rec.kind(ctx);
        rec.set_state(ctx, 3);
        if kind != 9 && kind != 0xc {
            SHAKE_AMOUNT.set(ctx, 0x14);
        }
        if rec.kind(ctx) == 0x14 {
            rec.set_field_84(ctx, 0x113);
        }
        let refund = |ctx: &mut Ctx, kind: u32, cost: fn(BuildingType, &Ctx) -> u16| {
            let half = cost(BuildingType::at(rec.kind(ctx) as u32), ctx) >> 1;
            let e = stock_entry(owner as u32, kind);
            let v = e.amount(ctx).wrapping_add(half);
            e.set_amount(ctx, v);
            let v = e.theft_floor(ctx).wrapping_add(half);
            e.set_theft_floor(ctx, v);
        };
        refund(ctx, FOOD, |t, c| t.field_08(c));
        refund(ctx, STONE, |t, c| t.field_0a(c));
    });
}
