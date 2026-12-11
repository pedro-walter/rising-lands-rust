//! The steps of the AI script (`RISING.RUL`) about war: strengths, battles, defence and targets.
//! Called by [`super::tasks::run_list`] as the steps in [`super::steps`]: EAX points at the argument
//! dwords, the running clan is at +0x1c and the task at +0x20; the result is EAX, -1 taking the
//! node's other branch. None of them yields. The names are the script's, in English.

use super::squad_moves;
use super::squad_steps::each_unit;
use super::squads::{self, squad_addr, unit_rec};
use super::steps::{CLAN, NO, TASK, YES, arg, bool_step};
use super::war::{self, NONE, unit_value};
use super::{control, zones};
use crate::layout::ai::{Squad, UNIT_TYPE_MASKS};
use crate::port::{Ctx, Mem, port};
use crate::units::{kinds, ops, records};
use crate::{buildings, map, units};

/// Whether units of unit `slot`'s type have the bit `bit` in [`UNIT_TYPE_MASKS`] (bit `n` is for
/// the squads of kind `n`).
fn has_type_bit(ctx: &Ctx, slot: u16, bit: u8) -> bool {
    let kind = unit_rec(ctx, slot).kind(ctx);
    UNIT_TYPE_MASKS.get(ctx, kind as u32) & (1 << (bit & 31)) != 0
}

/// Guest `0x47fc58`: the value ([`unit_value`]) of the active units of the first argument's
/// squad whose type has the bit of the second ([`has_type_bit`]).
#[port(0x47fc58, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x409a_2112, clobbers = "eflags")]
pub fn squad_strength(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    let a = squad_addr(squad);
    if a == 0 || Squad::from_addr(a).units(ctx) == 0 {
        return 0;
    }
    let mut sum = 0u32;
    each_unit(ctx, squad, |ctx, slot| {
        let bit = ctx.rd8(args.wrapping_add(4));
        if has_type_bit(ctx, slot, bit) && ops::is_active(ctx, slot) {
            let kind = unit_rec(ctx, slot).kind(ctx) as u32;
            sum = sum.wrapping_add(unit_value(ctx, kind));
        }
    });
    sum
}

/// Guest `0x47fce9`: moves active units from the first argument's squad to the second's, until that is
/// as strong ([`squad_moves::strength`]) as the third argument or is at its limit: each time the
/// unit nearest to the tile of the fourth, among those of a type its kind takes. Returns the
/// strength it gained.
#[port(0x47fce9, frame = 0x2c, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn fill_with_soldiers(ctx: &mut Ctx, args: u32) -> u32 {
    let to = arg(ctx, args, 4);
    let to_at = squad_addr(to);
    if to_at == 0 {
        return 0;
    }
    let from = arg(ctx, args, 0);
    let from_at = squad_addr(from);
    if from_at == 0 {
        return 0;
    }
    let (to_rec, from_rec) = (Squad::from_addr(to_at), Squad::from_addr(from_at));
    if from_rec.units(ctx) == 0 {
        return 0;
    }
    let strength = if to_rec.units(ctx) == 0 { 0 } else { squad_moves::strength(ctx, to) };
    let mut gained = 0u32;
    loop {
        if gained.wrapping_add(strength) as i32 >= arg(ctx, args, 8) as i32 || to_rec.units(ctx) >= to_rec.w14(ctx) {
            break;
        }
        let mut nearest = 1_000_000;
        let mut pick = None;
        each_unit(ctx, from, |ctx, slot| {
            if has_type_bit(ctx, slot, to_rec.kind(ctx)) && ops::is_active(ctx, slot) {
                let tile = records::tile_7c_reg(ctx, slot) & 0xffff;
                let d = control::tile_dist_sq(ctx, arg(ctx, args, 0xc), tile) as i32;
                if d < nearest {
                    nearest = d;
                    pick = Some(slot);
                }
            }
        });
        let Some(slot) = pick else { break };
        squads::remove_unit(ctx, from, slot);
        squads::add_unit(ctx, to, slot);
        let kind = unit_rec(ctx, slot).kind(ctx) as u32;
        gained = gained.wrapping_add(unit_value(ctx, kind));
        if from_rec.units(ctx) == 0 {
            break;
        }
    }
    gained
}

/// Guest `0x47fe4b`: the value of the active units of the clan in the first argument.
#[port(0x47fe4b, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0xab27_9da4, clobbers = "eflags")]
pub fn clan_strength(ctx: &mut Ctx, args: u32) -> u32 {
    let mut sum = 0u32;
    for slot in 0..800u16 {
        if ops::is_active(ctx, slot) && records::owner_reg(ctx, slot) & 0xff == arg(ctx, args, 0) {
            let kind = units::kind(ctx, slot).0 & 0xff;
            sum = sum.wrapping_add(unit_value(ctx, kind));
        }
    }
    sum
}

/// Guest `0x47fe9b`: the value of the running clan's enemies around a tile ([`war::enemy_strength`];
/// arguments: the tile, the radius).
#[port(0x47fe9b, frame = 8, abi = "eax=args:u32 -> eax", check = 0x8421_1237, clobbers = "eflags")]
pub fn enemy_strength_in_zone(ctx: &mut Ctx, args: u32) -> u32 {
    let (tile, radius) = (arg(ctx, args, 0), arg(ctx, args, 4));
    war::enemy_strength(ctx, arg(ctx, args, CLAN), tile, radius)
}

/// Guest `0x47fead`: the value of a squad's units around a tile ([`war::squad_strength_around`];
/// arguments: the tile, the radius, the squad).
#[port(0x47fead, frame = 8, abi = "eax=args:u32 -> eax", check = 0x8421_1237, clobbers = "eflags")]
pub fn squad_strength_in_zone(ctx: &mut Ctx, args: u32) -> u32 {
    let (tile, radius) = (arg(ctx, args, 0), arg(ctx, args, 4));
    war::squad_strength_around(ctx, arg(ctx, args, 8), tile, radius)
}

/// Guest `0x47febf`: gives the running clan's battle on a tile its radius and squad
/// ([`war::start_battle`]; arguments: the tile, the radius, the squad). 1, or -1 when it has no battle there.
#[port(0x47febf, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x86fc_a715, clobbers = "eflags")]
pub fn start_battle(ctx: &mut Ctx, args: u32) -> u32 {
    let (tile, radius, squad) = (arg(ctx, args, 0), arg(ctx, args, 4), arg(ctx, args, 8));
    let i = war::start_battle(ctx, arg(ctx, args, CLAN), tile, radius as u16, squad);
    bool_step(i != NO)
}

/// Guest `0x47fee0`: a new battle of the running clan ([`zones::add_zone`]; arguments: the tile, the
/// radius, the squad). -1 when the tile is in one already or it has 16.
#[port(0x47fee0, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0x5df6_f11e, clobbers = "eflags")]
pub fn new_battle(ctx: &mut Ctx, args: u32) -> u32 {
    if zones::zone_at(ctx, arg(ctx, args, CLAN), arg(ctx, args, 0) as i32) != NO {
        return NO;
    }
    let (tile, radius, squad) = (arg(ctx, args, 0), arg(ctx, args, 4), arg(ctx, args, 8));
    bool_step(zones::add_zone(ctx, arg(ctx, args, CLAN), tile, radius as u16, squad) != NO)
}

/// Guest `0x47ff22`: ends the running clan's battle on the tile of the first argument
/// ([`war::end_battle`]). Always 1.
#[port(0x47ff22, frame = 4, abi = "eax=args:u32 -> eax", check = 0x97f1_8b79, clobbers = "eflags")]
pub fn end_battle(ctx: &mut Ctx, args: u32) -> u32 {
    let tile = arg(ctx, args, 0);
    war::end_battle(ctx, arg(ctx, args, CLAN), tile);
    YES
}

/// Guest `0x47ff34`: orders units worth the first argument for the running clan ([`war::order_units`]): the
/// first unit type ordered, -1 when it can train none.
#[port(0x47ff34, frame = 4, abi = "eax=args:u32 -> eax", check = 0x5ff1_3351, clobbers = "eflags")]
pub fn order_defence(ctx: &mut Ctx, args: u32) -> u32 {
    let strength = arg(ctx, args, 0) as i32;
    let kind = war::order_units(ctx, arg(ctx, args, CLAN), strength);
    if kind == 0xff { NO } else { kind }
}

/// Guest `0x47ff4d`: the task waits for the battle of the first argument's squad, at most the second's
/// number of runs ([`war::set_wait`]). Always 1.
#[port(0x47ff4d, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x090f_49d9, clobbers = "eflags")]
pub fn wait_battle(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, wait) = (arg(ctx, args, 0), arg(ctx, args, 4));
    let task = arg(ctx, args, TASK);
    war::set_wait(ctx, arg(ctx, args, CLAN), task, squad, wait);
    YES
}

/// Guest `0x47ff65`: whether an enemy that is a danger, a unit or a tower, is around a tile
/// ([`war::enemy_unit`], [`war::enemy_building`]; arguments: the tile, the radius).
#[port(0x47ff65, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x5d7e_27b4, clobbers = "eflags")]
pub fn unit_in_danger(ctx: &mut Ctx, args: u32) -> u32 {
    let (clan, tile, radius) = (arg(ctx, args, CLAN), arg(ctx, args, 0), arg(ctx, args, 4));
    bool_step(war::enemy_unit(ctx, clan, tile, radius) != NONE || war::enemy_building(ctx, clan, tile, radius) != NONE)
}

/// Guest `0x47ffa4`: the second argument's squad joins the running clan's battle around the tile of
/// the first: 1, or -1 when there is none.
#[port(0x47ffa4, frame = 8, abi = "eax=args:u32 -> eax", check = 0xbef2_66c0, clobbers = "eflags")]
pub fn join_battle(ctx: &mut Ctx, args: u32) -> u32 {
    let a = squad_addr(arg(ctx, args, 4));
    if a == 0 {
        return NO;
    }
    let tile = arg(ctx, args, 0) as i32;
    let i = zones::zone_at(ctx, arg(ctx, args, CLAN), tile);
    if i != NO {
        Squad::from_addr(a).set_dc(ctx, i as i32);
    }
    bool_step(i != NO)
}

/// The tiles of the square ring of radius `r` around `at`, as the searches walk them: the top
/// and bottom rows a column at a time, then the left and right columns a row at a time; those
/// on the map only. (A ring of radius 0 is its one tile, four times.)
fn ring((x0, y0): (i32, i32), r: i32) -> impl Iterator<Item = u32> {
    (0..2).flat_map(move |m| {
        (-r..=r).flat_map(move |v| {
            [-r, r].into_iter().filter_map(move |side| {
                let (dx, dy) = if m == 0 { (v, side) } else { (side, v) };
                let (x, y) = (x0.wrapping_add(dx), y0.wrapping_add(dy));
                ((0..0x100).contains(&x) && (0..0x100).contains(&y)).then(|| ((y << 8) + x) as u32)
            })
        })
    })
}

/// Guest `0x4801d2`: the building nearest to the tile of the first argument (by [`ring`]s, up to the
/// radius of the second) that is not the running clan's, or -1.
#[port(0x4801d2, frame = 0x34, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn building_in_zone(ctx: &mut Ctx, args: u32) -> u32 {
    let at = zones::split(arg(ctx, args, 0) as i32);
    let mut r = 0;
    while r <= arg(ctx, args, 4) as i32 {
        for tile in ring(at, r) {
            let id = buildings::at_tile(ctx, tile as u16);
            if id != 0xffff && buildings::owner(ctx, id).0 & 0xff != arg(ctx, args, CLAN) {
                return id as u32;
            }
        }
        r += 1;
    }
    NO
}

/// Guest `0x4802fb`: a tile on the way between the first argument's tile and the second's, for the
/// clan in the third: from the second towards the first, a row at a time, the first tile that
/// either is on the clan's map, not in its fog and on the same ground as the first argument's, or is not
/// on the clan's map and has no building. When none is, the tile halfway: but column 0 when both are in the
/// same column, and row 0 when both are in the same row (as the original). The first
/// argument's row and column are not looked at, unless the two have the same row.
#[port(0x4802fb, frame = 0x34, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn find_waypoint(ctx: &mut Ctx, args: u32) -> u32 {
    let (x0, y0) = zones::split(arg(ctx, args, 0) as i32);
    let (x1, y1) = zones::split(arg(ctx, args, 4) as i32);
    // Between the lower and the higher of the two, and the step from the second to the first.
    let between = |a: i32, b: i32| if a == b { 0 } else { a.min(b) + (a - b).abs() / 2 };
    let halfway = between(x0, x1).wrapping_add(between(y0, y1) << 8) as u32;
    let (dx, dy) = ((x0 - x1).signum(), (y0 - y1).signum());
    let on_map = 0..0x100;
    let mut y = y1;
    loop {
        let mut x = x1;
        while x != x0 {
            if on_map.contains(&x) && on_map.contains(&y) {
                let tile = ((y << 8) + x) as u32;
                let clan = ctx.rd8(args.wrapping_add(8));
                let good = if map::tiles::plane_bit10_clear(ctx, tile, clan) & 0xff == 1 {
                    let clan = ctx.rd8(args.wrapping_add(8));
                    map::tiles::fog_revealed(ctx, tile, clan) & 0xff == 0 && {
                        let to = ctx.rd16(args) as u32;
                        map::same_occupant(ctx, to, tile) & 0xff == 1
                    }
                } else {
                    buildings::at_tile(ctx, tile as u16) == 0xffff
                };
                if good {
                    return tile;
                }
            }
            x += dx;
        }
        y += dy;
        if y == y0 {
            return halfway;
        }
    }
}

/// Guest `0x4804a1`: the tile of the unit nearest to the tile of the second argument (by [`ring`]s)
/// that belongs to the clan of the first and is no soldier ([`kinds::class_a`]), or -1.
#[port(0x4804a1, frame = 0x38, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn nearest_civilian(ctx: &mut Ctx, args: u32) -> u32 {
    let at = zones::split(arg(ctx, args, 4) as i32);
    for r in 0..0x100 {
        for tile in ring(at, r) {
            let Some(slot) = war::unit_on(ctx, tile) else { continue };
            if records::owner_reg(ctx, slot) & 0xff != arg(ctx, args, 0) {
                continue;
            }
            let kind = units::kind(ctx, slot).0 as u8;
            if kinds::class_a(ctx, kind) == 0 {
                return tile;
            }
        }
    }
    NO
}
