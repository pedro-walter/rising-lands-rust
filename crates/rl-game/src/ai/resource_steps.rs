//! The steps of the AI script (`RISING.RUL`) about resources: the fields the workers farm, the
//! mines and the scrap piles, with the helpers they share. [`super::tasks::run_list`] calls them
//! as the steps in [`super::steps`]: EAX points at the argument dwords, the running clan is at
//! +0x1c and the task at +0x20; the result is EAX, -1 taking the node's other branch. None of
//! them yields. The names are the script's, in English.
//!
//! A clan claims up to [`AI_SITES`] fields at a time: its slots ([`AiEcon::sites`]) hold the squad
//! working a field and the field's tile (-1 for a free slot), and [`AiEcon::site_count`] counts the
//! fields claimed. A mine is claimed in [`AiEcon::d7c`] and [`AiEcon::d80`] (squad, mine).

use super::squad_moves;
use super::squad_steps::{each_active, each_unit};
use super::steps::{CLAN, NO, TASK, YES, arg, bool_step};
use crate::economy::stock;
use crate::economy::storage::capacity;
use crate::layout::ai::{AI_RADII, AI_SITES, AI_WEIGHTS, AiEcon, CLAN_STATE_TAIL, Task};
use crate::layout::economy::Storage;
use crate::layout::map::{Footprint, TILE_CLASS_PTR};
use crate::layout::players::ClanState;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::units::{gather, ops, orders, records};
use crate::{buildings, map};

/// Which of [`AI_RADII`] a search uses: how far from a storage (a radius, signed) it looks for a field, a
/// mine and scrap.
const FIELD_RADIUS: u32 = 0;
const MINE_RADIUS: u32 = 1;
const SCRAP_RADIUS: u32 = 2;
/// Among the same: the reach of the field value count ([`field_value_around`]).
const VALUE_RADIUS: u32 = 3;
/// And what a field must be worth to be taken, and the workers one needs.
const FIELD_VALUE_LIMIT: u32 = 4;

/// One of the resource settings, [`AI_RADII`].
fn setting(ctx: &Ctx, i: u32) -> u32 {
    AI_RADII.get(ctx, i)
}

/// Slot `i` of `clan`: the squad that works the field, in the pairs of [`AiEcon::sites`], and the field.
fn slot_squad(ctx: &Ctx, clan: u32, i: u32) -> u32 {
    AiEcon::at(clan).sites(ctx, 2 * i)
}

fn slot_field(ctx: &Ctx, clan: u32, i: u32) -> u32 {
    AiEcon::at(clan).sites(ctx, 2 * i + 1)
}

/// Gives slot `i` of `clan` to a squad and a field (-1 for none).
fn set_slot(ctx: &mut Ctx, clan: u32, i: u32, squad: u32, field: u32) {
    let rec = AiEcon::at(clan);
    rec.set_sites(ctx, 2 * i + 1, field);
    rec.set_sites(ctx, 2 * i, squad);
}

/// Guest `0x485b72`: 1 in AL when one of `clan`'s field slots holds `tile`, else 0 in AL. The rest
/// of EAX is the offset of the slot the search ended at, as the original leaves it.
#[port(0x485b72, abi = "eax=clan:u32, edx=tile:u32 -> eax", check = 0xf214_eee2, clobbers = "edx, eflags")]
pub fn field_is_worked(ctx: &mut Ctx, clan: u32, tile: u32) -> u32 {
    let mut off = clan.wrapping_mul(0xa8);
    let n = AI_SITES.get(ctx) as i32;
    let mut i = 0i32;
    while i < n {
        if slot_field(ctx, clan, i as u32) == tile {
            return (off & !0xff) | 1;
        }
        off = off.wrapping_add(8);
        i += 1;
    }
    off & !0xff
}

/// Guest `0x485ba9`: the field (tile) the squad `squad` of `clan` works, -1 when it has none.
#[port(0x485ba9, abi = "eax=clan:u32, edx=squad:u32 -> eax", check = 0xf214_eee2, clobbers = "edx, eflags")]
pub fn field_of_squad(ctx: &mut Ctx, clan: u32, squad: u32) -> u32 {
    let n = AI_SITES.get(ctx) as i32;
    for i in 0..n.max(0) as u32 {
        if slot_squad(ctx, clan, i) == squad {
            return slot_field(ctx, clan, i);
        }
    }
    NO
}

/// Guest `0x489034`: the sum, over the tiles of the rectangle `rx` columns each side of `tile` and
/// `ry` rows each side (clipped to the map), of the class number minus 0x1c, for the classes 0x1d
/// to 0x34 (the food fields).
#[port(
    0x489034,
    abi = "eax=tile:u32, edx=rx:u32, ebx=ry:u32 -> eax",
    check = 0xa177_ceac,
    clobbers = "edx, ebx, eflags"
)]
pub fn field_value_around(ctx: &mut Ctx, tile: u32, rx: u32, ry: u32) -> u32 {
    let (rx, ry) = (rx as i32, ry as i32);
    let x0 = (tile & 0xff) as i32;
    let y0 = (tile >> 8) as i32;
    let classes = TILE_CLASS_PTR.get(ctx);
    let mut sum = 0u32;
    let mut x = x0.wrapping_sub(rx);
    while x <= x0.wrapping_add(rx) {
        let mut y = y0.wrapping_sub(ry);
        while y <= y0.wrapping_add(ry) {
            if (0..0x100).contains(&x) && (0..0x100).contains(&y) {
                let class = ctx.rd8(classes.wrapping_add((y << 8).wrapping_add(x) as u32)) as u32;
                if (0x1d..0x35).contains(&class) {
                    sum = sum.wrapping_add(class - 0x1c);
                }
            }
            y = y.wrapping_add(1);
        }
        x = x.wrapping_add(1);
    }
    sum
}

/// Guest `0x4890fa`: the index (0-19) of the footprint entry whose 2 by 2 block holds `tile`
/// (its anchor or the tile below it, plus 0 or 1 to the right), 0xffff when none.
#[port(0x4890fa, abi = "eax=tile:u32 -> eax", check = 0x4325_1ef8, clobbers = "eflags")]
pub fn mine_at_tile(ctx: &mut Ctx, tile: u32) -> u32 {
    for i in 0..Footprint::COUNT {
        let anchor = Footprint::at(i).anchor(ctx) as u32;
        if anchor != 0 && (anchor + 0x100 == tile || anchor + 0x101 == tile) {
            return i;
        }
    }
    0xffff
}

/// The tile (16 bits) of the map at offset `(dx, dy)` from `(x0, y0)`, when it is on the map.
fn tile_at(x0: i32, y0: i32, dx: i32, dy: i32) -> Option<u32> {
    let (x, y) = (dx.wrapping_add(x0), dy.wrapping_add(y0));
    ((0..0x100).contains(&x) && (0..0x100).contains(&y)).then(|| (x + (y << 8)) as u32)
}

/// The tiles of the squares of radius 1, 2, ... around `(x0, y0)` as the searches walk them: for
/// each radius `r`, the two rows then the two columns, each from -r to r, the near side first.
/// `visit` gets the tile and answers whether the search ends; the radius goes on while it is
/// below the setting `limit` ([`AI_RADII`], read again after each radius).
fn ring_search<T>(
    ctx: &mut Ctx,
    (x0, y0): (i32, i32),
    limit: u32,
    mut visit: impl FnMut(&mut Ctx, u32) -> Option<T>,
) -> Option<T> {
    let mut r = 1i32;
    loop {
        for m in 0..2 {
            for v in -r..=r {
                for side in [-r, r] {
                    let (dx, dy) = if m == 0 { (v, side) } else { (side, v) };
                    if let Some(tile) = tile_at(x0, y0, dx, dy)
                        && let Some(found) = visit(ctx, tile)
                    {
                        return Some(found);
                    }
                }
            }
        }
        r += 1;
        if r >= setting(ctx, limit) as i32 {
            return None;
        }
    }
}

/// Guest `0x481426`: for each of the running clan's buildings of type 2, its buildings of type 3
/// on the same ground are taken by increasing distance (see below), and around each the ring
/// search looks for a field tile (class 0x1c) on the same ground that no slot of the clan holds
/// and whose neighbourhood is worth more than [`FIELD_VALUE_LIMIT`]: that tile, -1 when none.
///
/// The "distance order" is the original's: it picks the last entry that has a larger distance
/// somewhere, then marks it taken, so it is not sorted. At most 100 type-3 buildings are kept
/// (the original's buffer; more would overwrite its other locals).
#[port(0x481426, frame = 0x2a0, abi = "eax=args:u32 -> eax", check = 0x46ac_1f3c, clobbers = "eflags")]
pub fn find_free_field(ctx: &mut Ctx, args: u32) -> u32 {
    let clan = ctx.rd8(args.wrapping_add(CLAN));
    let mut a = 0u32;
    loop {
        a = buildings::find_next(ctx, a & 0xffff, 2, clan) & 0xffff;
        if a == 0xffff {
            return NO;
        }
        let town = buildings::tile_reg(ctx, a as u16) & 0xffff;
        let mut tiles: Vec<u16> = Vec::new();
        let mut dist: Vec<u16> = Vec::new();
        let mut next = 0u32;
        loop {
            let id = buildings::find_next(ctx, next & 0xffff, 3, clan) & 0xffff;
            if id == 0xffff {
                break;
            }
            let tile = buildings::tile_reg(ctx, id as u16) & 0xffff;
            if map::same_occupant(ctx, town, tile) & 0xff == 1 {
                tiles.push(tile as u16);
                dist.push(super::control::tile_dist_sq(ctx, town, tile) as u16);
            }
            next = id.wrapping_add(1);
        }
        for _ in 0..tiles.len() {
            let mut pick = 0;
            for i in 0..dist.len() {
                for k in 0..dist.len() {
                    if i != k && dist[i] < dist[k] {
                        pick = i;
                    }
                }
            }
            dist[pick] = 0xffff;
            let storage = tiles[pick] as u32;
            let at = ((storage & 0xff) as i32, (storage >> 8) as i32);
            let found = ring_search(ctx, at, FIELD_RADIUS, |ctx, tile| {
                let class = ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile));
                if class != 0x1c || map::same_occupant(ctx, storage, tile) & 0xff != 1 {
                    return None;
                }
                if field_is_worked(ctx, arg(ctx, args, CLAN), tile) & 0xff != 0 {
                    return None;
                }
                let r = setting(ctx, VALUE_RADIUS);
                (field_value_around(ctx, tile, r, r) > setting(ctx, FIELD_VALUE_LIMIT)).then_some(tile)
            });
            if let Some(tile) = found {
                return tile;
            }
        }
        a = a.wrapping_add(1);
    }
}

/// The storage (type 3 building) of the running clan nearest to the tile in the first argument,
/// -1 when it has none: the shared body of the three `storage_for_*` steps.
fn nearest_storage(ctx: &mut Ctx, args: u32) -> u32 {
    let clan = ctx.rd8(args.wrapping_add(CLAN));
    let (mut best, mut pick) = (u32::MAX, 0);
    let mut at = 0u32;
    loop {
        let id = buildings::find_next(ctx, at & 0xffff, 3, clan) & 0xffff;
        if id == 0xffff {
            break;
        }
        let tile = buildings::tile_reg(ctx, id as u16) & 0xffff;
        let d = super::control::tile_dist_sq(ctx, ctx.rd16(args) as u32, tile);
        if d <= best {
            best = d;
            pick = id;
        }
        at = id.wrapping_add(1);
    }
    if best == u32::MAX { best } else { pick }
}

/// Guest `0x481738`: the running clan's storage nearest to the tile of the first argument (a
/// field), -1 when it has none.
#[port(0x481738, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x409a_2112, clobbers = "eflags")]
pub fn storage_for_field(ctx: &mut Ctx, args: u32) -> u32 {
    nearest_storage(ctx, args)
}

/// Guest `0x48179e`: as [`storage_for_field`], for a mine.
#[port(0x48179e, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x3980_7e27, clobbers = "eflags")]
pub fn storage_for_mine(ctx: &mut Ctx, args: u32) -> u32 {
    nearest_storage(ctx, args)
}

/// Guest `0x481b46`: as [`storage_for_field`], for a scrap pile.
#[port(0x481b46, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x3980_7e27, clobbers = "eflags")]
pub fn storage_for_scrap(ctx: &mut Ctx, args: u32) -> u32 {
    nearest_storage(ctx, args)
}

/// Guest `0x4817f2`: [`field_value_around`] of the tile of the first argument, with the radius
/// at [`VALUE_RADIUS`] both ways.
#[port(0x4817f2, frame = 8, abi = "eax=args:u32 -> eax", check = 0xd432_02b9, clobbers = "eflags")]
pub fn field_value(ctx: &mut Ctx, args: u32) -> u32 {
    let r = setting(ctx, VALUE_RADIUS);
    field_value_around(ctx, arg(ctx, args, 0), r, r)
}

/// Guest `0x481806`: the first argument divided (signed) by [`FIELD_VALUE_LIMIT`]: the workers a
/// field of that value needs. A zero limit faults, as in the original.
#[port(0x481806, abi = "eax=args:u32 -> eax", check = 0xf459_b4af, clobbers = "eflags")]
pub fn field_worker_limit(ctx: &mut Ctx, args: u32) -> u32 {
    let (a, b) = (arg(ctx, args, 0) as i32, setting(ctx, FIELD_VALUE_LIMIT) as i32);
    a.wrapping_div(b) as u32
}

/// Guest `0x48181a`: the field the squad of the first argument works (a tile), -1 when none.
#[port(0x48181a, frame = 4, abi = "eax=args:u32 -> eax", check = 0x19f2_581f, clobbers = "eflags")]
pub fn field_of_squad_step(ctx: &mut Ctx, args: u32) -> u32 {
    let r = field_of_squad(ctx, arg(ctx, args, CLAN), arg(ctx, args, 0));
    if r == 0xffff { NO } else { r }
}

/// Guest `0x481833`: for each of the running clan's storages, the ring search around it for a
/// tile of a mine ([`mine_at_tile`]) on the same ground whose footprint is not barred
/// ([`bar_mine_tile`]) and has a value: the anchor tile of that footprint, -1 when none.
#[port(0x481833, frame = 0x3c, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn find_mine(ctx: &mut Ctx, args: u32) -> u32 {
    let clan = ctx.rd8(args.wrapping_add(CLAN));
    let mut a = 0u32;
    loop {
        a = buildings::find_next(ctx, a & 0xffff, 3, clan) & 0xffff;
        if a == 0xffff {
            return NO;
        }
        let storage = buildings::tile_reg(ctx, a as u16) & 0xffff;
        let at = ((storage & 0xff) as i32, (storage >> 8) as i32);
        let found = ring_search(ctx, at, MINE_RADIUS, |ctx, tile| {
            if mine_at_tile(ctx, tile) == 0xffff || map::same_occupant(ctx, storage, tile) & 0xff != 1 {
                return None;
            }
            let fp = map::find_footprint(ctx, tile as u16) & 0xffff;
            if fp == 0xffff || CLAN_STATE_TAIL.get(ctx, fp) != 0 {
                return None;
            }
            if map::footprint_value(ctx, fp as u16) == 0 {
                return None;
            }
            Some(Footprint::at(fp).anchor(ctx) as u32)
        });
        if let Some(anchor) = found {
            return anchor;
        }
        a = a.wrapping_add(1);
    }
}

/// Guest `0x4819d7`: as [`find_mine`] for a scrap pile: the tile of class 0x42 to 0x44 and
/// marker index 0, on the same ground as the storage; the tile, -1 when none.
#[port(0x4819d7, frame = 0x3c, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn find_scrap(ctx: &mut Ctx, args: u32) -> u32 {
    let clan = ctx.rd8(args.wrapping_add(CLAN));
    let mut a = 0u32;
    loop {
        a = buildings::find_next(ctx, a & 0xffff, 3, clan) & 0xffff;
        if a == 0xffff {
            return NO;
        }
        let storage = buildings::tile_reg(ctx, a as u16) & 0xffff;
        let at = ((storage & 0xff) as i32, (storage >> 8) as i32);
        let found = ring_search(ctx, at, SCRAP_RADIUS, |ctx, tile| {
            let t = tile as u16;
            if crate::map::tiles::tile_class_is_42_to_44(ctx, t) & 0xff != 1
                || crate::map::tiles::tile_marker_index_reg(ctx, t) & 0xff != 0
                || map::same_occupant(ctx, storage, tile) & 0xff != 1
            {
                return None;
            }
            Some(tile)
        });
        if let Some(tile) = found {
            return tile;
        }
        a = a.wrapping_add(1);
    }
}

/// Guest `0x481b9e`: the aux byte of the tile of the first argument ([`map::aux_for_class`]):
/// the scrap left there.
#[port(0x481b9e, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn scrap_value(ctx: &mut Ctx, args: u32) -> u32 {
    map::aux_for_class(ctx, ctx.rd16(args)) & 0xffff
}

/// Guest `0x481bb1`: 1 when there is scrap on the tile of the first argument, else -1.
#[port(0x481bb1, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn scrap_left(ctx: &mut Ctx, args: u32) -> u32 {
    bool_step(map::aux_for_class(ctx, ctx.rd16(args)) as u16 != 0)
}

/// Guest `0x481bcf`: the value of the footprint the tile of the first argument belongs to.
#[port(0x481bcf, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn mine_value(ctx: &mut Ctx, args: u32) -> u32 {
    let fp = map::find_footprint(ctx, ctx.rd16(args)) & 0xffff;
    map::footprint_value(ctx, fp as u16) as u32
}

/// Guest `0x481be8`: bars the footprint of the tile of the first argument ([`CLAN_STATE_TAIL`]
/// entry set to 1: [`find_mine`] skips it). Nothing checks that the tile has one: the byte is
/// written at the entry number found, 0xffff when none, as the original. Returns 1.
#[port(0x481be8, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn bar_mine_tile(ctx: &mut Ctx, args: u32) -> u32 {
    let fp = map::find_footprint(ctx, ctx.rd16(args)) & 0xffff;
    CLAN_STATE_TAIL.set(ctx, fp, 1);
    YES
}

/// Guest `0x481c03`: undoes [`bar_mine_tile`]. Returns 1.
#[port(0x481c03, frame = 4, abi = "eax=args:u32 -> eax", check = 0x795e_71a9, clobbers = "eflags")]
pub fn restore_mine_tile(ctx: &mut Ctx, args: u32) -> u32 {
    let fp = map::find_footprint(ctx, ctx.rd16(args)) & 0xffff;
    CLAN_STATE_TAIL.set(ctx, fp, 0);
    YES
}

/// What each unit of a squad does in the steps that send it to work: the units that are active
/// (and, if `skip_working`, not already in state 5) get `start`, then the fields at +0x80: the
/// mode (a), the word at +4 of the arguments (read then, as the original) and the extra (c).
fn send_to_work(
    ctx: &mut Ctx,
    squad: u32,
    skip_working: bool,
    (args, a, c): (u32, u8, u8),
    mut start: impl FnMut(&mut Ctx, u16),
) {
    each_unit(ctx, squad, |ctx, slot| {
        if ops::is_active(ctx, slot) && !(skip_working && records::state_reg(ctx, slot) & 0xff == 5) {
            start(ctx, slot);
            let b = ctx.rd16(args.wrapping_add(4));
            ops::set_fields_80(ctx, slot, a, b, c);
        }
    });
}

/// Guest `0x482020`: the units of the squad of the third argument that are active and not
/// already in state 5 go to work the tile of the first (state 5, mode 2, the second argument,
/// extra 1). Returns 1.
#[port(0x482020, frame = 0x14, abi = "eax=args:u32 -> eax", check = 0x8674_00ff, clobbers = "eflags")]
pub fn harvest(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 8);
    send_to_work(ctx, squad, true, (args, 2, 1), |ctx, slot| {
        let tile = ctx.rd16(args);
        orders::start_state_5(ctx, slot, tile);
    });
    YES
}

/// Guest `0x482085`: as [`harvest`] with mode 1.
#[port(0x482085, frame = 0x14, abi = "eax=args:u32 -> eax", check = 0x8674_00ff, clobbers = "eflags")]
pub fn pick_field(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 8);
    send_to_work(ctx, squad, true, (args, 1, 1), |ctx, slot| {
        let tile = ctx.rd16(args);
        orders::start_state_5(ctx, slot, tile);
    });
    YES
}

/// Guest `0x4820e7`: the active units of the squad of the third argument go to the building of
/// the first as state 0x14, mode 2, extra 1. Returns 1.
#[port(0x4820e7, frame = 0x14, abi = "eax=args:u32 -> eax", check = 0x8674_00ff, clobbers = "eflags")]
pub fn shuttle_to_field(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 8);
    send_to_work(ctx, squad, false, (args, 2, 1), |ctx, slot| {
        let building = ctx.rd16(args);
        ops::start_state_14(ctx, slot, building);
    });
    YES
}

/// Guest `0x48213c`: as [`harvest`] but the tile one row below ([`orders::start_state_5_below`])
/// and extra 2: the miners. Returns 1.
#[port(0x48213c, frame = 0x14, abi = "eax=args:u32 -> eax", check = 0x8674_00ff, clobbers = "eflags")]
pub fn work_mine(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 8);
    send_to_work(ctx, squad, true, (args, 2, 2), |ctx, slot| {
        let tile = ctx.rd16(args);
        orders::start_state_5_below(ctx, slot, tile);
    });
    YES
}

/// Guest `0x4821f0`: the units of the squad of the third argument that are active and not in
/// state 5 go to the scrap at the tile of the first (state 0x12, mode 2, extra 0); the squad's
/// handlers become 5. Returns 1.
#[port(0x4821f0, frame = 0x14, abi = "eax=args:u32 -> eax", check = 0x8674_00ff, clobbers = "eflags")]
pub fn work_scrap(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 8);
    send_to_work(ctx, squad, true, (args, 2, 0), |ctx, slot| {
        let tile = ctx.rd16(args);
        ops::start_state_12(ctx, slot, tile);
    });
    squad_moves::set_handlers(ctx, squad, 5);
    YES
}

/// Guest `0x482265`: the active units of the squad of the first argument drop what they carry
/// ([`gather::group_command`], mode 2); the squad's handlers become 7. Returns 1.
#[port(0x482265, frame = 0x14, abi = "eax=args:u32 -> eax", check = 0x8674_00ff, clobbers = "eflags")]
pub fn drop_scrap(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    each_active(ctx, squad, |ctx, slot| gather::group_command(ctx, slot, 2, 0));
    squad_moves::set_handlers(ctx, squad, 7);
    YES
}

/// Guest `0x4822ab`: the active units of the squad of the second argument go to take the scrap
/// at the tile of the first (state 10); the squad's handlers become 6. Returns 1.
#[port(0x4822ab, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x8d91_fafc, clobbers = "eflags")]
pub fn take_scrap(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 4);
    each_active(ctx, squad, |ctx, slot| {
        let tile = ctx.rd16(args);
        orders::start_state_10(ctx, slot, tile);
    });
    squad_moves::set_handlers(ctx, squad, 6);
    YES
}

/// Guest `0x485d7b`: the running clan claims the field of the first argument for the squad of
/// the second: nothing happens when a slot holds the field already; else the first free slot
/// takes it and the count goes up (nothing when all are taken). Returns 1.
#[port(0x485d7b, abi = "eax=args:u32 -> eax", check = 0xf9b2_761b, clobbers = "eflags")]
pub fn claim_field(ctx: &mut Ctx, args: u32) -> u32 {
    let (clan, field, squad) = (arg(ctx, args, CLAN), arg(ctx, args, 0), arg(ctx, args, 4));
    let n = AI_SITES.get(ctx) as i32;
    for i in 0..n.max(0) as u32 {
        if slot_field(ctx, clan, i) == field {
            return YES;
        }
    }
    for i in 0..n.max(0) as u32 {
        if slot_field(ctx, clan, i) == NO {
            set_slot(ctx, clan, i, squad, field);
            let rec = AiEcon::at(clan);
            let v = rec.site_count(ctx).wrapping_add(1);
            rec.set_site_count(ctx, v);
            return YES;
        }
    }
    YES
}

/// The command of the task that defends a farm squad, and which of its [`Task::keys`] is the squad.
const DEFEND_FARMERS: u16 = 0x1e;
const DEFENDED_SQUAD: u32 = 2;

/// Guest `0x485dfc`: the running clan gives up the field of the first argument: its slot is
/// cleared and the count goes down. Returns 1.
///
/// The task that defends a farm squad reads the squad's field, waits for the battle to end and then gives
/// up the field it read. Meanwhile the squad may have moved to another field, and another squad to that
/// one: it then loses its field, and the farm task (node 326) looks for it for ever within one tick.
/// With fix C45 the defended squad gives up the field it has now, if any.
#[port(0x485dfc, abi = "eax=args:u32 -> eax", check = 0x7d7f_4d25, clobbers = "eflags")]
pub fn release_field(ctx: &mut Ctx, args: u32) -> u32 {
    let clan = arg(ctx, args, CLAN);
    let mut field = arg(ctx, args, 0);
    if ctx.rules().has(Fix::C45) {
        let task = Task::at(arg(ctx, args, TASK));
        if task.kind(ctx) == DEFEND_FARMERS {
            let squad = task.keys(ctx, DEFENDED_SQUAD);
            field = field_of_squad(ctx, clan, squad);
            if field == NO {
                return YES;
            }
        }
    }
    for i in 0..(AI_SITES.get(ctx) as i32).max(0) as u32 {
        if slot_field(ctx, clan, i) == field {
            set_slot(ctx, clan, i, NO, NO);
            let rec = AiEcon::at(clan);
            let v = rec.site_count(ctx).wrapping_sub(1);
            rec.set_site_count(ctx, v);
            return YES;
        }
    }
    YES
}

/// The running clan's state; [`ClanState::b1`] says whether its workers produce.
fn clan_state(ctx: &Ctx, args: u32) -> ClanState {
    ClanState::at(arg(ctx, args, CLAN))
}

/// Guest `0x485e53`: the running clan's workers produce ([`ClanState::b1`] becomes 1). Returns 1.
#[port(0x485e53, abi = "eax=args:u32 -> eax", check = 0xeca6_d37f, clobbers = "eflags")]
pub fn worker_production_on(ctx: &mut Ctx, args: u32) -> u32 {
    clan_state(ctx, args).set_b1(ctx, 1);
    YES
}

/// Guest `0x485e66`: as [`worker_production_on`], off (0). Returns 1.
#[port(0x485e66, abi = "eax=args:u32 -> eax", check = 0xc464_bfd3, clobbers = "eflags")]
pub fn worker_production_off(ctx: &mut Ctx, args: u32) -> u32 {
    clan_state(ctx, args).set_b1(ctx, 0);
    YES
}

/// Guest `0x485e7c`: 1 when the running clan's workers produce (the byte is 1), else -1.
#[port(0x485e7c, abi = "eax=args:u32 -> eax", check = 0x054f_5763, clobbers = "eflags")]
pub fn worker_production(ctx: &mut Ctx, args: u32) -> u32 {
    bool_step(clan_state(ctx, args).b1(ctx) == 1)
}

/// Guest `0x485e98`: the running clan's mine is the one of the first argument ([`AiEcon::d80`]),
/// worked by the squad of the second ([`AiEcon::d7c`]). Returns 1.
#[port(0x485e98, abi = "eax=args:u32 -> eax", check = 0x915d_6dd9, clobbers = "eflags")]
pub fn claim_mine(ctx: &mut Ctx, args: u32) -> u32 {
    let rec = AiEcon::at(arg(ctx, args, CLAN));
    let (mine, squad) = (arg(ctx, args, 0), arg(ctx, args, 4));
    rec.set_d80(ctx, mine as i32);
    rec.set_d7c(ctx, squad as i32);
    YES
}

/// Guest `0x485ec2`: the mine the squad of the first argument works, -1 when it is not the
/// clan's mining squad.
#[port(0x485ec2, abi = "eax=args:u32 -> eax", check = 0x0e6d_2ff5, clobbers = "eflags")]
pub fn mine_of_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let rec = AiEcon::at(arg(ctx, args, CLAN));
    if rec.d7c(ctx) as u32 == arg(ctx, args, 0) { rec.d80(ctx) as u32 } else { NO }
}

/// Guest `0x485ef3`: 1 when the running clan holds as many fields as it has slots, else -1.
#[port(0x485ef3, abi = "eax=args:u32 -> eax", check = 0xd55a_2ac6, clobbers = "eflags")]
pub fn field_limit_reached(ctx: &mut Ctx, args: u32) -> u32 {
    let held = AiEcon::at(arg(ctx, args, CLAN)).site_count(ctx) as i32;
    bool_step(held >= AI_SITES.get(ctx) as i32)
}

/// Guest `0x485f20`: 1 when the stone the running clan has above its theft floor is more than
/// its share of what its storages hold: `count * capacity * a / (a + b)`, where b and a
/// are the two [`AI_WEIGHTS`], else -1. A zero sum of weights faults.
#[port(0x485f20, frame = 0x20, abi = "eax=args:u32 -> eax", check = 0x9789_3845, clobbers = "eflags")]
pub fn stone_limit_reached(ctx: &mut Ctx, args: u32) -> u32 {
    let clan = ctx.rd8(args.wrapping_add(CLAN));
    let stone = ctx.with_stack(0x20, |ctx, s| {
        stock::available_into(ctx, s, s + 0xc, s + 4, s + 8, clan);
        ctx.rd16(s + 0xc) as i32
    });
    let s = Storage::at(arg(ctx, args, CLAN));
    let capacity = (s.count(ctx) as u32).wrapping_mul(capacity(ctx, clan) as u32);
    let a = AI_WEIGHTS.get(ctx, 1) as i32;
    let b = AI_WEIGHTS.get(ctx, 0) as i32;
    let share = ((capacity as i32).wrapping_mul(a)).wrapping_div(b.wrapping_add(a));
    bool_step(stone > share)
}
