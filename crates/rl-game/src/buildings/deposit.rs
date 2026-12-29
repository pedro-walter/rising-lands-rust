//! Delivering a resource into a clan's storage from a building (P3-046).

use crate::economy::stock;
use crate::economy::storage::{capacity, set_fill};
use crate::groups;
use crate::layout::buildings::Building;
use crate::layout::economy::Storage;
use crate::map::scan;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;

/// Guest `0x42340f`: building `id` hands `amount` of resource `kind` to clan `clan`.
///
/// * Type 4: when its group list has room ([`groups::has_room`]) the counter at +0x78 grows up to
///   5; otherwise the building is removed and markers are put on the map beside it.
/// * Others, when the clan has storages: the amount that fits (food and stone above the theft
///   floor plus the amount, capped by the storage count times its capacity, 16-bit) is deposited
///   ([`stock::deposit`]), the fill level is refreshed and the part that did not fit is left
///   over. Without storages everything is left over. When the clan already has more than its
///   storages hold (one was destroyed), the amount that fits is negative and wraps: the surplus
///   of the whole stock is left over and the stock drops by it, or jumps to its cap of 9999. With
///   fix C38 nothing is deposited then, and only `amount` is left over.
///
/// A leftover on a type 3 or 2 building becomes markers on the map at its tile (shifted by a
/// type-specific offset).
#[port(
    0x42340f,
    frame = 0x28,
    abi = "eax=kind:u8, edx=amount:u16, ebx=clan:u8, ecx=id:u16",
    check = 0xcc52_62d6,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn deliver(ctx: &mut Ctx, kind: u8, amount: u16, clan: u8, id: u16) {
    let b = Building::at(id as u32);
    let mut left: u16 = 0;
    let mut amount = amount;
    if b.kind(ctx) == 4 {
        let room = groups::has_room(ctx, b.members(), 1, id);
        if room & 0xff != 0 {
            let n = b.link(ctx);
            if n < 5 {
                b.set_link(ctx, n + 1);
            }
        } else {
            let out = crate::buildings::events::remove_building(ctx, id as u32) as u16;
            // Fix C54: the colonist the full farm sent out.
            if out != 0xffff {
                super::rally::go(ctx, id, out);
            }
            let tile = b.tile(ctx).wrapping_add(0x200);
            scan::add_markers(ctx, tile, 1, 1);
        }
    } else {
        let s = Storage::at(clan as u32);
        if s.count(ctx) == 0 {
            left = amount;
        } else {
            let (food, stone) = ctx.with_stack(0x28, |ctx, base| {
                stock::available_into(ctx, base + 0xc, base + 0x10, base + 4, base, clan);
                (ctx.rd16(base + 0xc), ctx.rd16(base + 0x10))
            });
            let have = food.wrapping_add(stone);
            let cap = capacity(ctx, clan).wrapping_mul(s.count(ctx));
            let mut stored = have.wrapping_add(amount);
            if amount as u32 + have as u32 > cap as u32 {
                let fits = if ctx.rules().has(Fix::C38) { cap.saturating_sub(have) } else { cap.wrapping_sub(have) };
                left = amount.wrapping_sub(fits);
                amount = fits;
                stored = cap;
            }
            stock::deposit(ctx, kind, amount, clan as u16);
            set_fill(ctx, clan, stored);
        }
    }
    if left == 0 {
        return;
    }
    let tile = b.tile(ctx);
    let at_tile = match b.kind(ctx) {
        3 if kind == 1 => tile.wrapping_add(0x202),
        3 => tile.wrapping_add(3),
        2 => tile.wrapping_add(0x303),
        _ => return,
    };
    scan::add_markers(ctx, at_tile, kind, left);
}
