//! Carrier units (types 0xb to 0x11 and the fallback for the others): they collect markers lying
//! on the map or buy goods from the clan's stock into their group list (+0xa, count at +0xa
//! and +0x70, capacity at +0xc), then hand them to a building or another unit (P3-058). Roles of
//! some fields are *unverified*.

use super::building_walk::at_rest;
use super::ops::set_tile_7e_and_deselect;
use super::walk::{order_step, rec, set_state_and_deselect};
use crate::map::{scan, tiles};
use crate::misc::util::dist_sq;
use crate::port::{Ctx, Mem, port};
use crate::{buildings, economy, groups, lists, rng};

/// Whether the list (+0x70 entries) has room for one more entry (capacity +0xc).
fn has_room(ctx: &Ctx, r: u32) -> bool {
    (ctx.rd16(r + 0x70) as u32) < ctx.rd16(r + 0xc) as u32
}

/// The class byte of the goods kind in +0x84.
fn goods_class(ctx: &Ctx, r: u32) -> u8 {
    ctx.rd8(r + 0x84).wrapping_add(0x42)
}

/// Appends an entry of kind 2 with `value` to the list: the count (+0x70) and the list length
/// (+0xa) grow, the kind byte and the value word are stored at the old length.
fn list_push(ctx: &mut Ctx, r: u32, value: u16) {
    ctx.wr16(r + 0x70, ctx.rd16(r + 0x70).wrapping_add(1));
    let idx = ctx.rd16(r + 0xa) as u32;
    ctx.wr8(r + 0xa + idx + 0x42, 2);
    ctx.wr16(r + 0xa + 6 + idx * 2, value);
    ctx.wr16(r + 0xa, (idx as u16).wrapping_add(1));
}

/// The free tile of the class around `tile` within `radius` for unit `slot` ([`scan::find_free_tile`]
/// with the slot pushed as the original does); 0xffff for none.
fn find_near(ctx: &mut Ctx, slot: u16, tile: u16, radius: u32, class: u8) -> u16 {
    ctx.with_stack(4, |ctx, _| scan::find_free_tile(ctx, tile as u32, radius, class, class, slot)) as u16
}

/// The tile around the unit scattered by two random draws: its tile plus 0 to 4 in x, minus 2 in
/// x and 2 in y, plus 0 to 4 rows (the second draw is shifted by a row each).
fn scatter(ctx: &mut Ctx, r: u32) -> u16 {
    let tile = (ctx.rd16(r + 8) as u32).wrapping_add(rng::rand(ctx) % 5);
    let rows = (rng::rand(ctx) % 5) << 8;
    tile.wrapping_sub(2).wrapping_add(rows.wrapping_sub(0x200)) as u16
}

/// Whether the unit's tile is more than 4 tiles (squared distance 0x10) from the tile in +0x80.
fn far_from_goal(ctx: &mut Ctx, r: u32) -> bool {
    let (a, b) = (ctx.rd16(r + 0x80) as u32, ctx.rd16(r + 8) as u32);
    dist_sq(ctx, (b % 0x100) as u16, (b / 0x100) as u16, (a % 0x100) as u16, (a / 0x100) as u16) > 0x10
}

/// Sets phase `phase` and the counter (+0x8b).
fn set_phase(ctx: &mut Ctx, r: u32, phase: u8, counter: u8) {
    ctx.wr8(r + 0x89, phase);
    ctx.wr8(r + 0x8b, counter);
}

/// Guest `0x44e35c`: a carrier that buys goods for its list (the goods kind is +0x84, the target
/// kind +0x82: 1 a unit, 2 a building at +0x80). Phase 0: with room it goes to the target
/// (running [`order_step`] until it touches the building), else starts phase 1. Phase 1: with
/// room, every 10 ticks it spends one item from the clan's stock when affordable and appends it;
/// when full it sets out for the target (phase 2; a missing building makes it idle, 7). Phase 2:
/// a building target is reached at rest (it leaves its list); a unit target within 4 tiles gets
/// a free tile for the goods class; then phase 3. Phase 3: every 10 ticks the goods are handed
/// over ([`groups::remove`], the building's [`buildings::deposit::deliver`] or
/// [`super::events::group_action`]); when the list is empty it returns to its first tile (+0xb2)
/// as phase 0 or goes idle.
#[port(0x44e35c, abi = "eax=slot:u16", check = 0x1f99_ed1f, clobbers = "eax, eflags")]
pub fn supply_step(ctx: &mut Ctx, slot: u16) {
    // Six saved registers, the frame pointer and 0x28 bytes of locals.
    ctx.with_stack(0x40, |ctx, _| ctx.direct(|ctx| supply_body(ctx, slot)));
}

fn supply_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    match ctx.rd8(r + 0x89) {
        0 => supply_0(ctx, slot, r),
        1 => supply_1(ctx, slot, r),
        2 => supply_2(ctx, slot, r),
        3 => supply_3(ctx, slot, r),
        _ => {}
    }
}

fn supply_0(ctx: &mut Ctx, slot: u16, r: u32) {
    if !has_room(ctx, r) {
        set_phase(ctx, r, 1, 10);
        return;
    }
    if ctx.rd16(r + 8) != ctx.rd16(r + 0x7e)
        && buildings::area::touches_footprint(ctx, ctx.rd16(r + 0xc0), ctx.rd16(r + 8) as u32) & 0xff == 0
    {
        order_step(ctx, slot);
        return;
    }
    if buildings::area::touches_footprint(ctx, ctx.rd16(r + 0xc0), ctx.rd16(r + 8) as u32) & 0xff != 0 {
        set_phase(ctx, r, 1, 10);
        return;
    }
    let centre = buildings::area::occupied_centre(ctx, ctx.rd16(r + 0xc0)) as u16;
    set_tile_7e_and_deselect(ctx, slot, centre);
}

fn supply_1(ctx: &mut Ctx, slot: u16, r: u32) {
    let mut full = false;
    if !has_room(ctx, r) {
        full = true;
    } else {
        let counter = ctx.rd8(r + 0x8b).wrapping_sub(1);
        ctx.wr8(r + 0x8b, counter);
        if counter == 0 {
            let goods = ctx.rd16(r + 0x84);
            let owner = ctx.rd8(r);
            // The clan is pushed.
            let (f, s, m) = ((goods == 1) as u16, (goods == 2) as u16, (goods == 0) as u16);
            if ctx.with_stack(4, |ctx, _| economy::stock::can_afford(ctx, f, s, m, owner)) {
                economy::storage::spend(ctx, goods as u8, 1, owner);
                list_push(ctx, r, goods);
                ctx.wr8(r + 0x8b, 10);
            }
        }
    }
    if !full {
        return;
    }
    match ctx.rd8(r + 0x82) {
        2 => {
            if ctx.rd16(r + 0x80) == 0xffff {
                set_state_and_deselect(ctx, slot, r, 7);
            } else {
                let centre = buildings::area::occupied_centre(ctx, ctx.rd16(r + 0x80)) as u16;
                ctx.wr8(r + 0x89, 2);
                set_tile_7e_and_deselect(ctx, slot, centre);
            }
        }
        1 => {
            ctx.wr8(r + 0x89, 2);
            set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0x80));
        }
        _ => {}
    }
}

fn supply_2(ctx: &mut Ctx, slot: u16, r: u32) {
    match ctx.rd8(r + 0x82) {
        2 => {
            if at_rest(ctx, r)
                && buildings::area::touches_footprint(ctx, ctx.rd16(r + 0x80), ctx.rd16(r + 8) as u32) & 0xff != 0
            {
                lists::leave(ctx, slot);
                set_phase(ctx, r, 3, 10);
            } else {
                order_step(ctx, slot);
            }
        }
        1 => {
            if ctx.rd16(r + 8) != ctx.rd16(r + 0x7e) {
                order_step(ctx, slot);
                return;
            }
            if far_from_goal(ctx, r) {
                set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0x80));
                return;
            }
            let class = goods_class(ctx, r);
            if tiles::tile_takes_class(ctx, ctx.rd16(r + 8) as u32, class) & 0xff != 0 {
                set_phase(ctx, r, 3, 10);
                return;
            }
            let found = tiles::find_free_tile_for_class(ctx, ctx.rd16(r + 0x80) as u32, class, slot) as u16;
            if found != 0xffff {
                set_tile_7e_and_deselect(ctx, slot, found);
            }
        }
        _ => {}
    }
}

fn supply_3(ctx: &mut Ctx, slot: u16, r: u32) {
    let counter = ctx.rd8(r + 0x8b).wrapping_sub(1);
    ctx.wr8(r + 0x8b, counter);
    if counter != 0 {
        return;
    }
    ctx.wr8(r + 0x8b, 10);
    let goods = ctx.rd16(r + 0x84);
    if groups::count_matching(ctx, r + 0xa, 2, goods) & 0xffff != 0 {
        match ctx.rd8(r + 0x82) {
            2 => {
                buildings::deposit::deliver(ctx, goods as u8, 1, ctx.rd8(r), ctx.rd16(r + 0x80));
                groups::remove(ctx, r + 0xa, 2, goods);
            }
            1 => super::events::group_action(ctx, slot, 2, goods),
            _ => {}
        }
        return;
    }
    if ctx.rd16(r + 0xb2) == 0xffff {
        set_state_and_deselect(ctx, slot, r, 7);
        return;
    }
    ctx.wr8(r + 0x89, 0);
    set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0xb2));
}

/// Guest `0x44ea78`: a carrier that collects markers from the map (the goods kind is +0x84, the
/// target +0x80 of kind +0x82). Phase 0: with room it goes to the marker tile, starts phase 1 on
/// a tile with its markers (the count at the tile equal to the kind), else looks for a free
/// tile of the goods class near its first tile (5 tiles; without one it is sent back to +0x7c);
/// full carriers start phase 1. Phase 1: with room, every 10 ticks it takes a marker off the tile
/// ([`tiles::tile_marker_count_down`]), appends it and picks a scattered free tile to continue
/// (phase 0); when full it heads for the target (phase 2; a building target without a building
/// is sent to tile 0). Phase 2: a building target in state 3 is left (sent back), otherwise it
/// is reached at rest; a unit target within 4 tiles needs a free tile for the class. Phase 3:
/// every 10 ticks it hands the goods over as [`supply_step`] does, and without goods looks for
/// a free tile again or goes idle (7).
#[port(0x44ea78, abi = "eax=slot:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn collect_step(ctx: &mut Ctx, slot: u16) {
    // Six saved registers and 0x14 bytes of locals.
    ctx.with_stack(0x2c, |ctx, _| collect_body(ctx, slot));
}

fn collect_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    match ctx.rd8(r + 0x89) {
        0 => collect_0(ctx, slot, r),
        1 => collect_1(ctx, slot, r),
        2 => collect_2(ctx, slot, r),
        3 => collect_3(ctx, slot, r),
        _ => {}
    }
}

fn collect_0(ctx: &mut Ctx, slot: u16, r: u32) {
    if !has_room(ctx, r) {
        set_phase(ctx, r, 1, 10);
        ctx.wr8(r + 0xa4, 0);
        return;
    }
    if ctx.rd16(r + 0x7e) != ctx.rd16(r + 8) {
        order_step(ctx, slot);
        return;
    }
    if tiles::tile_marker_index_reg(ctx, ctx.rd16(r + 8)) & 0xff == ctx.rd16(r + 0x84) as u32 {
        set_phase(ctx, r, 1, 10);
        ctx.wr8(r + 0xa4, 0);
        return;
    }
    let class = goods_class(ctx, r);
    let found = find_near(ctx, slot, ctx.rd16(r + 0xb2), 5, class);
    if found == 0xffff {
        super::orders::send_to(ctx, slot, ctx.rd16(r + 0x7c));
    } else {
        set_tile_7e_and_deselect(ctx, slot, found);
    }
}

fn collect_1(ctx: &mut Ctx, slot: u16, r: u32) {
    let mut full = false;
    if !has_room(ctx, r) {
        full = true;
    } else {
        let counter = ctx.rd8(r + 0x8b).wrapping_sub(1);
        ctx.wr8(r + 0x8b, counter);
        if counter == 0 {
            let marker = tiles::tile_marker_count_down(ctx, ctx.rd16(r + 8) as u32) as u8;
            list_push(ctx, r, marker as u16);
            let class = goods_class(ctx, r);
            let tile = scatter(ctx, r);
            let found = find_near(ctx, slot, tile, 5, class);
            if found == 0xffff || !has_room(ctx, r) {
                full = true;
            } else {
                ctx.wr8(r + 0xa4, 0);
                set_tile_7e_and_deselect(ctx, slot, found);
                ctx.wr8(r + 0x89, 0);
            }
        }
    }
    if !full {
        return;
    }
    match ctx.rd8(r + 0x82) {
        2 => {
            ctx.wr16(r + 0xc0, ctx.rd16(r + 0x80));
            if ctx.rd16(r + 0xc0) == 0xffff {
                super::orders::send_to(ctx, slot, 0);
            } else {
                let centre = buildings::area::occupied_centre(ctx, ctx.rd16(r + 0xc0)) as u16;
                ctx.wr8(r + 0x89, 2);
                set_tile_7e_and_deselect(ctx, slot, centre);
            }
        }
        1 => {
            ctx.wr8(r + 0x89, 2);
            set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0x80));
        }
        _ => {}
    }
}

fn collect_2(ctx: &mut Ctx, slot: u16, r: u32) {
    match ctx.rd8(r + 0x82) {
        2 => {
            if buildings::is_state_3(ctx, ctx.rd16(r + 0xc0)) != 0 {
                super::orders::send_to(ctx, slot, ctx.rd16(r + 0x7e));
                return;
            }
            if at_rest(ctx, r)
                && buildings::area::touches_footprint(ctx, ctx.rd16(r + 0xc0), ctx.rd16(r + 8) as u32) & 0xff != 0
            {
                set_phase(ctx, r, 3, 10);
            } else {
                order_step(ctx, slot);
            }
        }
        1 => {
            if ctx.rd16(r + 8) != ctx.rd16(r + 0x7e) {
                order_step(ctx, slot);
                return;
            }
            if far_from_goal(ctx, r) {
                set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0x80));
                return;
            }
            let class = goods_class(ctx, r);
            if tiles::tile_takes_class(ctx, ctx.rd16(r + 8) as u32, class) & 0xff != 0 {
                set_phase(ctx, r, 3, 10);
                return;
            }
            let found = tiles::find_free_tile_for_class(ctx, ctx.rd16(r + 0x80) as u32, class, slot) as u16;
            if found != 0xffff {
                set_tile_7e_and_deselect(ctx, slot, found);
            }
        }
        _ => {}
    }
}

fn collect_3(ctx: &mut Ctx, slot: u16, r: u32) {
    if buildings::is_state_3(ctx, ctx.rd16(r + 0xc0)) != 0 {
        super::orders::send_to(ctx, slot, ctx.rd16(r + 0x7e));
    }
    let counter = ctx.rd8(r + 0x8b).wrapping_sub(1);
    ctx.wr8(r + 0x8b, counter);
    if counter != 0 {
        return;
    }
    ctx.wr8(r + 0x8b, 10);
    let goods = ctx.rd16(r + 0x84);
    if groups::count_matching(ctx, r + 0xa, 2, goods) & 0xffff != 0 {
        match ctx.rd8(r + 0x82) {
            2 => {
                buildings::deposit::deliver(ctx, goods as u8, 1, ctx.rd8(r), ctx.rd16(r + 0x80));
                groups::remove(ctx, r + 0xa, 2, goods);
            }
            1 => super::events::group_action(ctx, slot, 2, goods),
            _ => return,
        }
        ctx.wr8(r + 0x8b, 10);
        return;
    }
    if ctx.rd16(r + 0xb2) == 0xffff {
        set_state_and_deselect(ctx, slot, r, 7);
        return;
    }
    let class = goods_class(ctx, r);
    let found = find_near(ctx, slot, ctx.rd16(r + 0xb2), 5, class);
    if found == 0xffff {
        set_state_and_deselect(ctx, slot, r, 7);
    } else if found != ctx.rd16(r + 0x80) {
        ctx.wr8(r + 0x89, 0);
        set_tile_7e_and_deselect(ctx, slot, found);
    }
}

/// Guest `0x44f2d4`: the step of a carrier. Types 0xb to 0x11 with a target of kind other than 1
/// (a building) run their own five phases; every other unit runs [`collect_step`]. Phase 0: goes
/// to the marker tile, starts phase 1 there (as [`collect_step`] with a 10-tile search and no
/// fallback). Phase 1: collects markers like [`collect_step`]; when full the building target
/// is taken as +0xc0 (none: back to +0x7c) and its training starts ([`buildings::start_training`]),
/// phase 2 at the tile two columns right and a row above its centre. Phase 2: at the goal, phase
/// 3 (heading 9 for a building). Phase 3: turns to its heading, flags the building and, once
/// it is charged, phase 4 with 0x32 ticks. Phase 4: hands the goods over every tick count and
/// stops the building's training at the end, back to phase 0 at +0xb2.
#[port(0x44f2d4, abi = "eax=slot:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn carrier_step(ctx: &mut Ctx, slot: u16) {
    // Six saved registers and 8 bytes of locals.
    ctx.with_stack(0x20, |ctx, _| ctx.direct(|ctx| carrier_body(ctx, slot)));
}

fn carrier_body(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let own_phases = matches!(ctx.rd8(r + 1), 0xb..=0x11);
    if !own_phases || ctx.rd8(r + 0x82) == 1 {
        collect_step(ctx, slot);
        return;
    }
    match ctx.rd8(r + 0x89) {
        0 => carrier_0(ctx, slot, r),
        1 => carrier_1(ctx, slot, r),
        2 => {
            if ctx.rd16(r + 0x7e) != ctx.rd16(r + 8) {
                order_step(ctx, slot);
                return;
            }
            ctx.wr8(r + 0x89, 3);
            if ctx.rd8(r + 0x82) == 2 {
                ctx.wr8(r + 0x90, 9);
            }
            ctx.wr8(r + 0x8b, 10);
        }
        3 => {
            if ctx.rd8(r + 0x90) != ctx.rd8(r + 0x91) {
                super::state::turn_step_16(ctx, slot);
                return;
            }
            if ctx.rd8(r + 0x82) == 2 {
                buildings::set_flag_75(ctx, ctx.rd16(r + 0xc0), 1);
                if buildings::charged_at_0xf(ctx, ctx.rd16(r + 0xc0)) & 0xff == 0 {
                    return;
                }
                set_phase(ctx, r, 4, 0x32);
            } else {
                set_phase(ctx, r, 4, 10);
            }
        }
        4 => carrier_4(ctx, slot, r),
        _ => {}
    }
}

fn carrier_0(ctx: &mut Ctx, slot: u16, r: u32) {
    if ctx.rd16(r + 0x7e) != ctx.rd16(r + 8) {
        order_step(ctx, slot);
        return;
    }
    if tiles::tile_marker_index_reg(ctx, ctx.rd16(r + 8)) & 0xff == ctx.rd16(r + 0x84) as u32 {
        set_phase(ctx, r, 1, 10);
        ctx.wr8(r + 0xa4, 0);
        return;
    }
    let class = goods_class(ctx, r);
    let found = find_near(ctx, slot, ctx.rd16(r + 0xb2), 10, class);
    if found != 0xffff {
        set_tile_7e_and_deselect(ctx, slot, found);
    }
}

fn carrier_1(ctx: &mut Ctx, slot: u16, r: u32) {
    let mut full = false;
    if !has_room(ctx, r) {
        full = true;
    } else {
        let counter = ctx.rd8(r + 0x8b).wrapping_sub(1);
        ctx.wr8(r + 0x8b, counter);
        if counter == 0 {
            let marker = tiles::tile_marker_count_down(ctx, ctx.rd16(r + 8) as u32) as u8;
            list_push(ctx, r, marker as u16);
            let class = goods_class(ctx, r);
            let tile = scatter(ctx, r);
            let found = find_near(ctx, slot, tile, 10, class);
            if found == 0xffff {
                full = true;
            } else {
                ctx.wr8(r + 0xa4, 0);
                set_tile_7e_and_deselect(ctx, slot, found);
                ctx.wr8(r + 0x89, 0);
            }
        }
    }
    if !full {
        return;
    }
    match ctx.rd8(r + 0x82) {
        2 => {
            ctx.wr16(r + 0xc0, ctx.rd16(r + 0x80));
            if ctx.rd16(r + 0xc0) == 0xffff {
                set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0x7c));
            } else {
                buildings::start_training(ctx, ctx.rd16(r + 0xc0));
                let centre = buildings::centre_tile(ctx, ctx.rd16(r + 0xc0), 0);
                ctx.wr8(r + 0x89, 2);
                set_tile_7e_and_deselect(ctx, slot, centre.wrapping_sub(0xfe) as u16);
            }
        }
        1 => {
            ctx.wr8(r + 0x89, 2);
            set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0x80));
        }
        _ => {}
    }
}

fn carrier_4(ctx: &mut Ctx, slot: u16, r: u32) {
    let goods = ctx.rd16(r + 0x84);
    if groups::count_matching(ctx, r + 0xa, 2, goods) & 0xffff == 0 {
        if ctx.rd8(r + 0x82) == 2 {
            buildings::set_flag_75(ctx, ctx.rd16(r + 0xc0), 0);
            buildings::stop_training(ctx, ctx.rd16(r + 0xc0));
        }
        ctx.wr16(r + 0xc0, 0xffff);
        ctx.wr8(r + 0x89, 0);
        set_tile_7e_and_deselect(ctx, slot, ctx.rd16(r + 0xb2));
        return;
    }
    let counter = ctx.rd8(r + 0x8b).wrapping_sub(1);
    ctx.wr8(r + 0x8b, counter);
    if counter != 0 {
        return;
    }
    groups::remove(ctx, r + 0xa, 2, goods);
    if ctx.rd8(r + 0x82) == 2 {
        buildings::deposit::deliver(ctx, goods as u8, 1, ctx.rd8(r), ctx.rd16(r + 0x80));
        ctx.wr8(r + 0x8b, 0x32);
    } else {
        super::events::group_action(ctx, slot, 2, goods);
        ctx.wr8(r + 0x8b, 10);
    }
}
