//! The steps of the AI script (`RISING.RUL`) about building sites, buildings and research.
//! Called by [`super::tasks::run_list`] as the steps in [`super::steps`]: EAX points at the
//! argument dwords, the running clan is at +0x1c; the result is EAX, -1 taking the node's other
//! branch. None of them yields. The names are the script's, in English.

use super::steps::{CLAN, NO, YES, arg, bool_step};
use super::{control, ghosts, scans};
use crate::crt::string::memset;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::{buildings, diplomacy, map, rng, units};

/// The attack modes: six group numbers (dwords) per mode, 0 ending the list.
const ATTACK_MODES: u32 = 0x498468;
/// The building groups: a count dword, then the building types of the group, 0x18 bytes per group.
const BUILDING_GROUPS: u32 = 0x4984f8;
/// A list of building types the script picks a worker site from (a count, then the types).
const WORKER_LIST: u32 = 0x498588;
/// The same for [`building_with_room`].
const ROOM_LIST: u32 = 0x4985cc;
/// The building states a script state number stands for: 0x1c bytes per number, a count dword
/// and then the states.
const STATE_LISTS: u32 = 0x498610;

/// Guest `0x47ffd8`: 1 when the running clan can build the building type of the first argument,
/// else -1.
#[port(0x47ffd8, frame = 4, abi = "eax=args:u32 -> eax", check = 0x30ef_4632, clobbers = "eflags")]
pub fn knows_building(ctx: &mut Ctx, args: u32) -> u32 {
    let (kind, clan) = (ctx.rd8(args), ctx.rd8(args.wrapping_add(CLAN)));
    bool_step(buildings::roster::type_enabled(ctx, clan, kind) == 1)
}

/// Guest `0x47fffb`: 1 when the running clan can train the unit type of the first argument, else -1.
#[port(0x47fffb, frame = 4, abi = "eax=args:u32 -> eax", check = 0x30ef_4632, clobbers = "eflags")]
pub fn knows_unit(ctx: &mut Ctx, args: u32) -> u32 {
    let (kind, clan) = (ctx.rd8(args), ctx.rd8(args.wrapping_add(CLAN)));
    bool_step(units::records::kind_pair_flag(ctx, clan, kind) == 1)
}

/// Guest `0x48001e`: 1 when the running clan's next research item will make the building of the
/// first argument possible ([`scans::will_be_possible`] with code 3), else -1.
#[port(0x48001e, frame = 8, abi = "eax=args:u32 -> eax", check = 0x6713_f152, clobbers = "eflags")]
pub fn will_know_building(ctx: &mut Ctx, args: u32) -> u32 {
    let (kind, clan) = (arg(ctx, args, 0), ctx.rd8(args.wrapping_add(CLAN)));
    bool_step(scans::will_be_possible(ctx, clan, 3, kind) & 0xff == 1)
}

/// Guest `0x480064` (find a free site): the free site (kind of the first argument, not yet used
/// by the clan's mask) whose footprint can be built on and which is nearest to the tile of the
/// second argument: the tile of its middle, -1 when none.
#[port(0x480064, frame = 0x1c, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn find_free_site(ctx: &mut Ctx, args: u32) -> u32 {
    let kind = arg(ctx, args, 0);
    let mut best = u32::MAX;
    let mut best_site = 0;
    let mut i = 0u32;
    loop {
        let site = ghosts::nearest_free(ctx, i, kind as u8);
        i = site;
        if site == 0xffff {
            break;
        }
        if ghosts::is_free(ctx, site) & 0xff == 1 {
            let centre = ghosts::centre_tile(ctx, site, kind as u8);
            if ghosts::site_is_free(ctx, kind, centre) & 0xff == 1 {
                let t = ghosts::tile(ctx, site);
                let d = control::tile_dist_sq(ctx, arg(ctx, args, 4), t);
                if d <= best {
                    best = d;
                    best_site = site;
                }
            }
        }
        i = i.wrapping_add(1);
    }
    if best == u32::MAX { best } else { ghosts::centre_tile(ctx, best_site, kind as u8) }
}

/// Guest `0x4800f1` (find a taken site): as [`find_free_site`] for the free sites whose footprint
/// holds something ([`ghosts::site_taken_by_type`] for the running clan): the tile of the
/// nearest such building, -1 when none.
#[port(0x4800f1, frame = 0x24, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn find_taken_site(ctx: &mut Ctx, args: u32) -> u32 {
    let kind = arg(ctx, args, 0);
    let clan = arg(ctx, args, CLAN);
    let mut best = u32::MAX;
    let mut best_building = 0;
    let mut i = 0u32;
    loop {
        let site = ghosts::nearest_free(ctx, i, kind as u8);
        i = site;
        if site == 0xffff {
            break;
        }
        if ghosts::is_free(ctx, site) & 0xff == 1 {
            let centre = ghosts::centre_tile(ctx, site, kind as u8);
            let taken = ghosts::site_taken_by_type(ctx, kind, centre, clan);
            if taken != 0xffff {
                let t = ghosts::tile(ctx, site);
                let d = control::tile_dist_sq(ctx, arg(ctx, args, 4), t);
                if d <= best {
                    best = d;
                    best_building = buildings::at_tile(ctx, taken as u16) as u32;
                }
            }
        }
        i = i.wrapping_add(1);
    }
    if best == u32::MAX {
        return best;
    }
    buildings::tile_reg(ctx, best_building as u16) & 0xffff
}

/// Guest `0x4801a2`: the first free tile found around the zone tile of the first argument, in
/// boxes of radius 1, 2, ... up to 0xff ([`ghosts::zone_free_tile`]); -1 when none.
#[port(0x4801a2, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0x11fe_9494, clobbers = "eflags")]
pub fn free_tile_near_zone(ctx: &mut Ctx, args: u32) -> u32 {
    let mut r = 1;
    while r < 0x100 {
        let t = ghosts::zone_free_tile(ctx, arg(ctx, args, 0), r, r);
        if t != 0xffff {
            return t;
        }
        r += 1;
    }
    NO
}

/// Guest `0x480617`: a free tile in the rings around the tile of the first argument, for the
/// running clan's first active unit of type 9 ([`units::footprint::free_in_rings`]), as 16 bits.
#[port(0x480617, frame = 8, abi = "eax=args:u32 -> eax", check = 0x412c_afb9, clobbers = "eflags")]
pub fn free_tile_near_site(ctx: &mut Ctx, args: u32) -> u32 {
    let clan = ctx.rd8(args.wrapping_add(CLAN));
    let slot = scans::units_find_type(ctx, 9, clan) & 0xffff;
    let tile = ctx.rd16(args) as u32;
    units::footprint::free_in_rings(ctx, tile, slot as u16) & 0xffff
}

/// Guest `0x480644`: the first building of the first argument's type of the running clan whose
/// state is not 3, as its number; -1 when none. That can be a building that is gone (state 0): the
/// slot keeps its type, and workers who were sent in and arrive too late make it their clan's again
/// ([`buildings::traffic::receive_unit`]). A script that asks until the building can be used then
/// goes round for ever within one tick. Fix C41 passes over those.
#[port(0x480644, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0x2144_eeb4, clobbers = "eflags")]
pub fn has_building(ctx: &mut Ctx, args: u32) -> u32 {
    let (kind, clan) = (ctx.rd8(args), ctx.rd8(args.wrapping_add(CLAN)));
    let mut at = 0u32;
    loop {
        let found = buildings::find_next(ctx, at & 0xffff, kind, clan) & 0xffff;
        if found == 0xffff {
            return NO;
        }
        let gone = ctx.rules().has(Fix::C41) && buildings::is_active(ctx, found as u16) == 0;
        if buildings::is_state_3(ctx, found as u16) == 0 && !gone {
            return found;
        }
        at = found.wrapping_add(1);
    }
}

/// Guest `0x48068f`: 1 when the state of the building of the first argument is one of the list
/// of states the second argument names ([`STATE_LISTS`]), else -1.
#[port(0x48068f, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0x5525_3b4e, clobbers = "eflags")]
pub fn building_state(ctx: &mut Ctx, args: u32) -> u32 {
    let id = ctx.rd16(args);
    let state = buildings::state(ctx, id) & 0xff;
    let list = STATE_LISTS.wrapping_add(arg(ctx, args, 4).wrapping_mul(0x1c));
    let n = ctx.rd32(list);
    for i in 1..=n {
        if ctx.rd32(list.wrapping_add(4 * i)) == state {
            return YES;
        }
    }
    NO
}

/// Guest `0x4806db`: the building type the unit type of the first argument works from
/// ([`scans::type_for_unit`]), with the low byte of EDX (the node's address, as the original passes
/// it on) for an unlisted type.
#[port(0x4806db, abi = "eax=args:u32, edx=other:u32 -> eax", check = 0x1c9d_a653, clobbers = "eflags")]
pub fn building_type_for_unit(ctx: &mut Ctx, args: u32, other: u32) -> u32 {
    let unit = ctx.rd8(args) as u32;
    scans::type_for_unit(ctx, unit, other as u8) & 0xff
}

/// Guest `0x4806ed`: 1 when the number of workers of the building of the first argument is at
/// least the second argument (signed), else -1.
#[port(0x4806ed, frame = 4, abi = "eax=args:u32 -> eax", check = 0xa6f6_3042, clobbers = "eflags")]
pub fn worker_minimum(ctx: &mut Ctx, args: u32) -> u32 {
    let id = ctx.rd16(args);
    let n = buildings::roster::count_group_kind_9(ctx, id) & 0xffff;
    bool_step(n as i32 >= arg(ctx, args, 4) as i32)
}

/// Guest `0x480712`: removes the building of the first argument ([`buildings::events::remove_building`])
/// and returns what it returns, -1 for 0xffff.
#[port(0x480712, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn worker_leaves(ctx: &mut Ctx, args: u32) -> u32 {
    let id = ctx.rd16(args) as u32;
    let r = buildings::events::remove_building(ctx, id) & 0xffff;
    if r == 0xffff { NO } else { r }
}

/// Guest `0x480731`: the building of the first argument takes a training order for the unit type
/// of the second argument for the running clan, then the clan's selection is cleared. Returns 1.
#[port(0x480731, frame = 8, abi = "eax=args:u32 -> eax", check = 0xa819_35ca, clobbers = "eflags")]
pub fn train_unit(ctx: &mut Ctx, args: u32) -> u32 {
    let id = ctx.rd16(args);
    buildings::events::claim_clan_slot(ctx, id);
    let (kind, clan) = (ctx.rd8(args.wrapping_add(4)), ctx.rd8(args.wrapping_add(CLAN)));
    buildings::orders::order_unit(ctx, kind, clan);
    buildings::clear_selected(ctx, clan);
    YES
}

/// Guest `0x480760`: of the running clan's buildings with at least the first argument's number
/// of workers, the last of each type; then the first type of the list at [`WORKER_LIST`] that has
/// one: that building's number, -1 when none.
#[port(0x480760, frame = 0x3c, abi = "eax=args:u32 -> eax", check = 0xfd4d_e8ce, clobbers = "eflags")]
pub fn occupied_building(ctx: &mut Ctx, args: u32) -> u32 {
    ctx.with_stack(0x3c, |ctx, sp| {
        memset(ctx, sp, 0xff, 0x2c);
        let clan = ctx.rd8(args.wrapping_add(CLAN));
        let mut next = 0u32;
        loop {
            let id = scans::nth_of_clan(ctx, next & 0xffff, clan) & 0xffff;
            if id == 0xffff {
                break;
            }
            let n = buildings::roster::count_group_kind_9(ctx, id as u16) & 0xffff;
            if n as i32 >= arg(ctx, args, 0) as i32 {
                let kind = buildings::kind(ctx, id as u16) & 0xff;
                ctx.wr16(sp.wrapping_add(kind * 2), id as u16);
            }
            next = id.wrapping_add(1);
        }
        first_listed(ctx, sp, WORKER_LIST)
    })
}

/// The first type in the list at `list` (a count dword, then the types) whose word in the table at
/// `table` is not 0xffff, as that word; -1 when none.
fn first_listed(ctx: &mut Ctx, table: u32, list: u32) -> u32 {
    let n = ctx.rd32(list);
    for i in 1..=n {
        let kind = ctx.rd32(list.wrapping_add(4 * i));
        let w = ctx.rd16(table.wrapping_add(kind.wrapping_mul(2))) as u32;
        if w != 0xffff {
            return w;
        }
    }
    NO
}

/// Guest `0x480803`: the tile of the building of the first argument.
#[port(0x480803, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn building_tile(ctx: &mut Ctx, args: u32) -> u32 {
    let id = ctx.rd16(args);
    buildings::tile_reg(ctx, id) & 0xffff
}

/// Guest `0x480816`: claims the site whose middle is the first argument for a building of the
/// second argument's type, for the running clan ([`ghosts::claim`]). 1 when it did, else -1.
#[port(0x480816, frame = 8, abi = "eax=args:u32 -> eax", check = 0x2a8b_2a62, clobbers = "eflags")]
pub fn claim_site(ctx: &mut Ctx, args: u32) -> u32 {
    let tile = ghosts::from_centre_tile(ctx, arg(ctx, args, 0), arg(ctx, args, 4) as u8);
    let clan = arg(ctx, args, CLAN) as u8;
    bool_step(ghosts::claim(ctx, clan, tile) & 0xff == 1)
}

/// Guest `0x480842`: releases the site whose middle is the first argument, for a building of the
/// second argument's type ([`ghosts::release`]). Returns 1.
#[port(0x480842, frame = 4, abi = "eax=args:u32 -> eax", check = 0xc29e_d9b3, clobbers = "eflags")]
pub fn release_site(ctx: &mut Ctx, args: u32) -> u32 {
    let tile = ghosts::from_centre_tile(ctx, arg(ctx, args, 0), arg(ctx, args, 4) as u8);
    ghosts::release(ctx, tile);
    YES
}

/// Guest `0x480859`: the tile of the running clan's first building of type 2, else of the first
/// site not yet marked for type 2; -1 when none.
#[port(0x480859, frame = 8, abi = "eax=args:u32 -> eax", check = 0xfa74_838c, clobbers = "eflags")]
pub fn town_tile(ctx: &mut Ctx, args: u32) -> u32 {
    let clan = ctx.rd8(args.wrapping_add(CLAN));
    let found = buildings::find_next(ctx, 0, 2, clan) & 0xffff;
    if found != 0xffff {
        return buildings::tile_reg(ctx, found as u16) & 0xffff;
    }
    let site = ghosts::nearest(ctx, 0, 2);
    if site == 0xffff { NO } else { ghosts::tile(ctx, site) }
}

/// Guest `0x4808b4`: of the running clan's buildings of the second argument's type, the one
/// nearest to the tile of the first argument among those whose tile holds the same thing
/// ([`map::same_occupant`]): its number, -1 when none.
#[port(0x4808b4, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x3b9a_1933, clobbers = "eflags")]
pub fn nearest_building(ctx: &mut Ctx, args: u32) -> u32 {
    let (clan, kind) = (ctx.rd8(args.wrapping_add(CLAN)), ctx.rd8(args.wrapping_add(4)));
    let from = ctx.rd16(args) as u32;
    let (mut best, mut pick) = (u32::MAX, 0);
    let mut at = 0u32;
    loop {
        let id = buildings::find_next(ctx, at & 0xffff, kind, clan) & 0xffff;
        if id == 0xffff {
            break;
        }
        let tile = buildings::tile_reg(ctx, id as u16) & 0xffff;
        if map::same_occupant(ctx, from, tile) & 0xff == 1 {
            let d = control::tile_dist_sq(ctx, from, tile);
            if d <= best {
                best = d;
                pick = id;
            }
        }
        at = id.wrapping_add(1);
    }
    if best == u32::MAX { best } else { pick }
}

/// Guest `0x48094a`: the first building (0-999) whose group list holds the unit slot of the first
/// argument ([`scans::bag_holds`]); 0xffff when none.
#[port(0x48094a, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0xe3fd_42f3, clobbers = "eflags")]
pub fn building_of_unit(ctx: &mut Ctx, args: u32) -> u32 {
    let slot = ctx.rd16(args);
    for id in 0..1000u32 {
        let list = buildings::field_0c_addr(ctx, id as u16);
        if scans::bag_holds(ctx, list, slot) & 0xff == 1 {
            return id;
        }
    }
    0xffff
}

/// Guest `0x480951`: of the running clan's buildings that have room for one more, the one of each
/// type with the fewest foot soldiers; then the first type of the list at [`ROOM_LIST`] that
/// has one: that building's number, -1 when none.
#[port(0x480951, frame = 0x6c, abi = "eax=args:u32 -> eax", check = 0x5062_e603, clobbers = "eflags")]
pub fn building_with_room(ctx: &mut Ctx, args: u32) -> u32 {
    ctx.with_stack(0x6c, |ctx, sp| {
        memset(ctx, sp, 0xff, 0x58);
        let clan = ctx.rd8(args.wrapping_add(CLAN));
        let mut next = 0u32;
        loop {
            let id = scans::nth_of_clan(ctx, next & 0xffff, clan) & 0xffff;
            if id == 0xffff {
                break;
            }
            if scans::has_room(ctx, id, 1) & 0xff == 1 {
                let count = scans::foot_unit_count(ctx, id);
                let kind = buildings::kind(ctx, id as u16) & 0xff;
                if ctx.rd16(sp + kind * 2 + 0x2c) as u32 > count {
                    ctx.wr16(sp + kind * 2, id as u16);
                    ctx.wr16(sp + kind * 2 + 0x2c, count as u16);
                }
            }
            next = id.wrapping_add(1);
        }
        first_listed(ctx, sp, ROOM_LIST)
    })
}

/// Guest `0x480abd`: 1 when a building of the first argument's type takes workers
/// ([`scans::type_capacity`] is not 0), else -1.
#[port(0x480abd, abi = "eax=args:u32 -> eax", check = 0xe2fe_a0aa, clobbers = "eflags")]
pub fn building_needs_worker(ctx: &mut Ctx, args: u32) -> u32 {
    let kind = arg(ctx, args, 0);
    bool_step(scans::type_capacity(ctx, kind) != 0)
}

/// Guest `0x480ace`: the number of the building on the tile of the first argument, -1 when none.
#[port(0x480ace, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn building_at_tile(ctx: &mut Ctx, args: u32) -> u32 {
    let tile = ctx.rd16(args);
    let r = buildings::find_at_tile(ctx, tile) & 0xffff;
    if r == 0xffff { NO } else { r }
}

/// Guest `0x480aed` (pick a target building): for the attack mode of the second argument
/// (a list of building groups) counts which groups have a building of the first argument's
/// clan; type 3 only counts as present while the clan has three or more of it (or a lower
/// count is excused); then picks, from the first group with a present type, a type at random
/// and returns the building of that type nearest to the tile of the third argument; -1 when
/// none. A draw that gives a type that is not present, or stores that are to be spared, is made
/// again: a group with nothing else would be drawn from for ever while a later one has a target
/// (the game's own lists have the stores in the last group, so there it cannot happen). Fix C27
/// goes on to the next group.
#[port(0x480aed, frame = 0x60, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn pick_target_building(ctx: &mut Ctx, args: u32) -> u32 {
    ctx.with_stack(0x60, |ctx, sp| {
        let clan = ctx.rd8(args);
        let mode = ATTACK_MODES.wrapping_add(arg(ctx, args, 4).wrapping_mul(0x18));
        let group_at = |g: u32| BUILDING_GROUPS.wrapping_add(g.wrapping_mul(0x18));
        let mut found_any = 0u32;
        let mut seen3 = false;
        let mut j = 0u32;
        loop {
            let g = ctx.rd32(mode.wrapping_add(4 * j));
            ctx.wr32(sp.wrapping_add(4 * g), 0);
            let n = ctx.rd32(group_at(g));
            for k in 1..=n {
                let at = group_at(g).wrapping_add(4 * k);
                if scans::count_of_type(ctx, ctx.rd8(at), clan) & 0xffff != 0 {
                    if ctx.rd32(at) == 3 {
                        seen3 = true;
                        if (scans::count_of_type(ctx, 3, clan) & 0xffff) as i32 >= 3 {
                            let c = ctx.rd32(sp.wrapping_add(4 * g));
                            ctx.wr32(sp.wrapping_add(4 * g), c.wrapping_add(1));
                            continue;
                        }
                    }
                    found_any = 1;
                    let c = ctx.rd32(sp.wrapping_add(4 * g));
                    ctx.wr32(sp.wrapping_add(4 * g), c.wrapping_add(1));
                }
            }
            j += 1;
            if g == 0 {
                break;
            }
        }
        if seen3 && found_any == 0 {
            found_any = 1;
        } else {
            seen3 = false;
        }
        if found_any == 0 {
            return NO;
        }
        let c27 = ctx.rules().has(Fix::C27);
        let mut j = 0u32;
        loop {
            let g = ctx.rd32(mode.wrapping_add(4 * j));
            let may_attack = |ctx: &mut Ctx, ty: u32| {
                let n = scans::count_of_type(ctx, ty as u8, clan) & 0xffff;
                n != 0 && (ty != 3 || n < 3 || seen3)
            };
            let passed = c27
                && !(1..=ctx.rd32(group_at(g))).any(|k| {
                    let ty = ctx.rd32(group_at(g).wrapping_add(4 * k));
                    may_attack(ctx, ty)
                });
            if ctx.rd32(sp.wrapping_add(4 * g)) != 0 && !passed {
                let ty = loop {
                    let r = rng::rand(ctx);
                    let n = ctx.rd32(group_at(g));
                    let ty = ctx.rd32(group_at(g).wrapping_add(4 * (r % n)).wrapping_add(4));
                    if scans::count_of_type(ctx, ty as u8, clan) & 0xffff == 0 {
                        continue;
                    }
                    let ok = if ty == 3 {
                        ((scans::count_of_type(ctx, 3, clan) & 0xffff) as i32) < 3 || seen3
                    } else {
                        true
                    };
                    if ok {
                        break ty;
                    }
                };
                let (mut best, mut pick) = (u32::MAX, 0xffff);
                let mut at = 0u32;
                loop {
                    let id = buildings::find_next(ctx, at & 0xffff, ty as u8, clan) & 0xffff;
                    if id == 0xffff {
                        break;
                    }
                    let tile = buildings::tile_reg(ctx, id as u16) & 0xffff;
                    let d = control::tile_dist_sq(ctx, arg(ctx, args, 8), tile);
                    if d <= best {
                        pick = id;
                        best = d;
                    }
                    at = id.wrapping_add(1);
                }
                if pick != 0xffff {
                    return pick;
                }
            }
            j += 1;
            if g == 0 {
                return NO;
            }
        }
    })
}

/// Guest `0x480cee`: of the buildings of the second argument's type owned by the clan of the first,
/// the one nearest to the tile of the third argument: its number, -1 when none.
#[port(0x480cee, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x409a_2112, clobbers = "eflags")]
pub fn trade_building(ctx: &mut Ctx, args: u32) -> u32 {
    let (owner, kind) = (ctx.rd8(args), ctx.rd8(args.wrapping_add(4)));
    let (mut best, mut pick) = (u32::MAX, 0xffff);
    let mut at = 0u32;
    loop {
        let id = buildings::find_next(ctx, at & 0xffff, kind, owner) & 0xffff;
        if id == 0xffff {
            break;
        }
        let tile = buildings::tile_reg(ctx, id as u16) & 0xffff;
        let d = control::tile_dist_sq(ctx, arg(ctx, args, 8), tile);
        if d <= best {
            pick = id;
            best = d;
        }
        at = id.wrapping_add(1);
    }
    if pick == 0xffff { NO } else { pick }
}

/// Guest `0x480fc7`: 1 when the distance of the first argument from the third is more than 10
/// times its distance from the second (integer quotient; -1 when the second distance is 0). The
/// original also asks whether the running clan and the fourth argument's clan are allied, and
/// answers the same either way.
#[port(0x480fc7, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0x8006_8fa7, clobbers = "eflags")]
pub fn pick_free_site(ctx: &mut Ctx, args: u32) -> u32 {
    let (a, b, c) = (arg(ctx, args, 0) as i32, arg(ctx, args, 4) as i32, arg(ctx, args, 8) as i32);
    let near = if a < b { b.wrapping_sub(a) } else { a.wrapping_sub(b) } as u32;
    let far = if a < c { c.wrapping_sub(a) } else { a.wrapping_sub(c) } as u32;
    let ratio = far.checked_div(near).unwrap_or(0);
    let (me, other) = (ctx.rd8(args.wrapping_add(CLAN)), ctx.rd8(args.wrapping_add(0xc)));
    let _ = diplomacy::allied(ctx, me, other);
    bool_step(ratio > 10)
}
