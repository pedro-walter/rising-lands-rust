//! The steps of the AI script (`RISING.RUL`) that make, fill and command squads. Called by
//! [`super::tasks::run_list`] as the steps in [`super::steps`]: EAX points at the argument
//! dwords, the running clan is at +0x1c and the task at +0x20; the result is EAX, -1 taking the
//! node's other branch. None of them yields. The names are the script's, in English.

use super::squad_moves;
use super::squads::{self, squad_addr, unit_rec};
use super::steps::{CLAN, NO, TASK, YES, arg, bool_step};
use crate::layout::ai::{Squad, Task, UNIT_TYPE_MASKS};
use crate::layout::buildings::Building;
use crate::port::{Ctx, Mem, port};
use crate::units::{gather, init, lifecycle, ops, orders, records, state};
use crate::{buildings, groups, map};

/// Calls `f` for each unit of squad `squad`, in its order ([`squads::first_unit`]).
pub(super) fn each_unit(ctx: &mut Ctx, squad: u32, mut f: impl FnMut(&mut Ctx, u16)) {
    let mut slot = squads::first_unit(ctx, squad) as u16;
    while slot != 0xffff {
        f(ctx, slot);
        slot = squads::next_unit(ctx) as u16;
    }
}

/// [`each_unit`], only the active ones.
pub(super) fn each_active(ctx: &mut Ctx, squad: u32, mut f: impl FnMut(&mut Ctx, u16)) {
    each_unit(ctx, squad, |ctx, slot| {
        if ops::is_active(ctx, slot) {
            f(ctx, slot);
        }
    });
}

fn has_byte_72(ctx: &mut Ctx, slot: u16) -> bool {
    ops::byte_72(ctx, slot) & 0xff != 0
}

/// Puts a unit in state 5 whose byte at +0x72 is 0 back on the map, at its tile.
fn back_on_map(ctx: &mut Ctx, slot: u16) {
    if records::state_reg(ctx, slot) & 0xff == 5 && !has_byte_72(ctx, slot) {
        let tile = unit_rec(ctx, slot).tile(ctx);
        map::footprint::aux_down(ctx, tile);
        lifecycle::place_on_map(ctx, slot);
    }
}

/// Guest `0x481c28`: a new squad of the first argument's kind for the running clan, -1 when none
/// is free.
#[port(0x481c28, frame = 4, abi = "eax=args:u32 -> eax", check = 0x38f2_88ec, clobbers = "eflags")]
pub fn new_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let (kind, clan) = (arg(ctx, args, 0), arg(ctx, args, CLAN));
    squads::alloc(ctx, clan, kind) as u32
}

/// Guest `0x481c38`: frees the squad of the first argument (the script does it to empty ones).
/// Returns 1.
#[port(0x481c38, frame = 4, abi = "eax=args:u32 -> eax", check = 0x39f2_8a7f, clobbers = "eflags")]
pub fn free_empty_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, clan) = (arg(ctx, args, 0), arg(ctx, args, CLAN));
    squads::free(ctx, clan, squad as i32);
    YES
}

/// Guest `0x481c4a`: moves a unit of the second argument's type to the squad of the first
/// ([`squad_moves::transfer`]): 1, or -1 when there is none.
#[port(0x481c4a, frame = 8, abi = "eax=args:u32 -> eax", check = 0x8421_1237, clobbers = "eflags")]
pub fn transfer_unit(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, kind, clan) = (arg(ctx, args, 0), arg(ctx, args, 4), arg(ctx, args, CLAN));
    bool_step(squad_moves::transfer(ctx, clan, squad, kind) & 0xffff != 0xffff)
}

/// Guest `0x481c75`: fills the squad of the first argument up to its limit with units of the
/// second argument's type ([`squad_moves::transfer_up_to`]): 1 when at least one came, else -1.
#[port(0x481c75, frame = 8, abi = "eax=args:u32 -> eax", check = 0x8421_1237, clobbers = "eflags")]
pub fn fill_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, kind, clan) = (arg(ctx, args, 0), arg(ctx, args, 4), arg(ctx, args, CLAN));
    bool_step(squad_moves::transfer_up_to(ctx, clan, squad, kind) & 0xff != 0)
}

/// Guest `0x481c9b`: sends the units the squad of the first argument has above its limit back to
/// the pool ([`squad_moves::trim_to_pool`]): 1 when there were any, else -1.
#[port(0x481c9b, frame = 4, abi = "eax=args:u32 -> eax", check = 0x12f2_4d1a, clobbers = "eflags")]
pub fn trim_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, clan) = (arg(ctx, args, 0), arg(ctx, args, CLAN));
    bool_step(squad_moves::trim_to_pool(ctx, clan, squad) as i32 > 0)
}

/// Guest `0x481cb8`: breaks up the squad of the first argument: its soldiers go to the reserve
/// while that needs them ([`squad_moves::return_to_reserve`]), the rest to the pool, and the squad is
/// freed. When the clan has no reserve squad the units are not moved (as the original).
/// Returns 1.
#[port(0x481cb8, frame = 8, abi = "eax=args:u32 -> eax", check = 0xfef7_9940, clobbers = "eflags")]
pub fn release_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, clan) = (arg(ctx, args, 0), arg(ctx, args, CLAN));
    if squad_moves::return_to_reserve(ctx, clan, squad) == squad_moves::UNITS_LEFT {
        squad_moves::return_to_pool(ctx, clan, squad);
    }
    squads::free(ctx, clan, squad as i32);
    YES
}

/// Guest `0x481ce3`: the active units of the squad of the third argument build the building type
/// of the first on the tile of the second ([`orders::start_build`]); one in state 5 is put back on
/// the map first. The squad's handlers become 1. Returns 1.
#[port(0x481ce3, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0xba72_17c4, clobbers = "eflags")]
pub fn build(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 8);
    each_active(ctx, squad, |ctx, slot| {
        back_on_map(ctx, slot);
        let (kind, tile) = (ctx.rd8(args), ctx.rd16(args.wrapping_add(4)));
        orders::start_build(ctx, slot, kind, tile as u32);
    });
    squad_moves::set_handlers(ctx, squad, 1);
    YES
}

/// Guest `0x481d7e`: the active units of the squad of the second argument repair the building of
/// the first ([`orders::start_state_f_building`]), as [`build`]. The squad's handlers become 3.
/// Returns 1.
#[port(0x481d7e, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0xba72_17c4, clobbers = "eflags")]
pub fn repair(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 4);
    each_active(ctx, squad, |ctx, slot| {
        back_on_map(ctx, slot);
        let building = ctx.rd16(args);
        orders::start_state_f_building(ctx, slot, building);
    });
    squad_moves::set_handlers(ctx, squad, 3);
    YES
}

/// Sends every unit of the squad of the second argument into the building of the first.
fn enter(ctx: &mut Ctx, args: u32, handlers: u16) -> u32 {
    let squad = arg(ctx, args, 4);
    each_unit(ctx, squad, |ctx, slot| {
        let building = ctx.rd16(args);
        ops::enter_building(ctx, slot, building);
    });
    squad_moves::set_handlers(ctx, squad, handlers);
    YES
}

/// Guest `0x481e07`: the units of the squad of the second argument enter the building of the
/// first ([`ops::enter_building`]); the squad's handlers become 2. Returns 1.
#[port(0x481e07, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x8d91_fafc, clobbers = "eflags")]
pub fn enter_building(ctx: &mut Ctx, args: u32) -> u32 {
    enter(ctx, args, 2)
}

/// Guest `0x481e4f`: as [`enter_building`], but the squad's handlers become 4.
#[port(0x481e4f, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x8d91_fafc, clobbers = "eflags")]
pub fn activate_building(ctx: &mut Ctx, args: u32) -> u32 {
    enter(ctx, args, 4)
}

/// Guest `0x481e88`: the active units of the squad of the first argument let their followers out
/// ([`gather::group_command`], mode 1). Returns 1.
#[port(0x481e88, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0xdda5_1821, clobbers = "eflags")]
pub fn empty_vehicle(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    each_active(ctx, squad, |ctx, slot| gather::group_command(ctx, slot, 1, 0));
    YES
}

/// Guest `0x481ece`: the active units of the squad of the first argument get into the vehicle of
/// the second ([`ops::start_state_13`]); the squad's handlers become 8. Returns 1.
#[port(0x481ece, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x1b30_a9b3, clobbers = "eflags")]
pub fn enter_vehicle(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    each_active(ctx, squad, |ctx, slot| {
        let vehicle = ctx.rd16(args.wrapping_add(4));
        ops::start_state_13(ctx, slot, vehicle);
    });
    squad_moves::set_handlers(ctx, squad, 8);
    YES
}

/// Guest `0x481f1a`: the task waits for the squad of the first argument to have had the messages
/// of the second ([`squad_moves::wait_message`]). Returns 1.
#[port(0x481f1a, frame = 8, abi = "eax=args:u32 -> eax", check = 0x8421_1237, clobbers = "eflags")]
pub fn wait_squad_message(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, messages, task) = (arg(ctx, args, 0), arg(ctx, args, 4), arg(ctx, args, TASK));
    squad_moves::wait_message(ctx, task, squad, messages);
    YES
}

/// Guest `0x481f2e`: the first unit of the second argument's type in the squad of the first, -1
/// when none.
#[port(0x481f2e, frame = 4, abi = "eax=args:u32 -> eax", check = 0x1aa7_e225, clobbers = "eflags")]
pub fn squad_has_unit(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, kind) = (arg(ctx, args, 0), arg(ctx, args, 4));
    let r = squads::find_kind_in(ctx, kind, squad) & 0xffff;
    if r == 0xffff { NO } else { r }
}

/// Guest `0x481f4c`: sends the active units of the squad of the first argument to the tile of the
/// second ([`orders::send_to`]), but those in state 1 whose word at +0xb8 is not 0xffff. Returns 1.
#[port(0x481f4c, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x7231_32a8, clobbers = "eflags")]
pub fn move_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    each_active(ctx, squad, |ctx, slot| {
        let u = unit_rec(ctx, slot);
        if u.state(ctx) == 1 && ctx.rd16(u.addr.wrapping_add(0xb8)) != 0xffff {
            return;
        }
        let tile = ctx.rd16(args.wrapping_add(4));
        orders::send_to(ctx, slot, tile);
    });
    YES
}

/// Guest `0x481fb4`: the running clan's first squad of the first argument's kind, -1 when none.
#[port(0x481fb4, frame = 4, abi = "eax=args:u32 -> eax", check = 0x3df2_90cb, clobbers = "eflags")]
pub fn own_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let (kind, clan) = (arg(ctx, args, 0), arg(ctx, args, CLAN));
    squads::head(ctx, clan, kind) as u32
}

/// Guest `0x481fc4`: a unit of the second argument's type goes to the squad of the first
/// ([`squad_moves::transfer`]); when there is none the squad and the task wait for one
/// ([`squad_moves::wait_for_unit`]). Returns 1.
#[port(0x481fc4, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0xc272_245c, clobbers = "eflags")]
pub fn wait_dispatcher(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, kind, clan) = (arg(ctx, args, 0), arg(ctx, args, 4), arg(ctx, args, CLAN));
    if squad_moves::transfer(ctx, clan, squad, kind) & 0xffff == 0xffff {
        let task = arg(ctx, args, TASK);
        squad_moves::wait_for_unit(ctx, clan, task, squad, kind as u8);
    }
    YES
}

/// Guest `0x482000`: the running clan's first squad of the first argument's kind that is below
/// its limit, -1 when none ([`squad_moves::find_open`]).
#[port(0x482000, frame = 4, abi = "eax=args:u32 -> eax", check = 0x18f2_568c, clobbers = "eflags")]
pub fn find_open_squad(ctx: &mut Ctx, args: u32) -> u32 {
    let (kind, clan) = (arg(ctx, args, 0), arg(ctx, args, CLAN));
    squad_moves::find_open(ctx, clan, kind)
}

/// Guest `0x482010`: sets the limit of the squad of the first argument to the second. Returns 1.
#[port(0x482010, frame = 4, abi = "eax=args:u32 -> eax", check = 0x7a9e_685b, clobbers = "eflags")]
pub fn set_squad_limit(ctx: &mut Ctx, args: u32) -> u32 {
    let (squad, limit) = (arg(ctx, args, 0), arg(ctx, args, 4));
    squad_moves::set_limit(ctx, squad, limit as u16);
    YES
}

/// Guest `0x48219e`: sends the active units of the squad of the first argument whose byte at
/// +0x72 is not 0 to their own tile at +0x7c. Returns 1.
#[port(0x48219e, frame = 8, abi = "eax=args:u32 -> eax", check = 0x53f4_cd1e, clobbers = "eflags")]
pub fn idle(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    each_active(ctx, squad, |ctx, slot| {
        if has_byte_72(ctx, slot) {
            let tile = unit_rec(ctx, slot).next_tile(ctx);
            orders::send_to(ctx, slot, tile);
        }
    });
    YES
}

/// Guest `0x4822ed`: the active units of the squad of the second argument attack the building of
/// the first ([`orders::start_attack`], mode 3). Returns 1.
#[port(0x4822ed, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0x2770_f9c5, clobbers = "eflags")]
pub fn attack_building(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 4);
    each_active(ctx, squad, |ctx, slot| {
        let building = ctx.rd16(args);
        orders::start_attack(ctx, slot, 3, building);
    });
    YES
}

/// Guest `0x48232f`: 1 when the squad of the first argument has no units, else -1.
///
/// The farm task (command 0xb) gives up at a farm squad below its limit without units, and is given the
/// same squad every time: once the farm stands, the task that carries food between it and the store (command
/// 0x15) takes a clan's only farmer out of it, and the clan farms no more. On the network maps every clan
/// starts with one farmer or none, so there
/// ([`crate::skirmish::on_network_map`]) such a squad that has its field is taken for one to fill up.
#[port(0x48232f, abi = "eax=args:u32 -> eax", check = 0xa264_9006, clobbers = "eflags")]
pub fn squad_empty(ctx: &mut Ctx, args: u32) -> u32 {
    let a = squad_addr(arg(ctx, args, 0));
    let empty = a == 0 || Squad::from_addr(a).units(ctx) == 0;
    bool_step(empty && !to_be_filled(ctx, args))
}

/// The task that sends farmers to the fields.
const FARM: u16 = 0xb;

/// Whether the empty squad of the first argument is a farm squad to fill up ([`squad_empty`]).
fn to_be_filled(ctx: &mut Ctx, args: u32) -> bool {
    crate::skirmish::on_network_map(ctx)
        && Task::at(arg(ctx, args, TASK)).kind(ctx) == FARM
        && super::resource_steps::field_of_squad(ctx, arg(ctx, args, CLAN), arg(ctx, args, 0)) & 0xffff != 0xffff
}

/// Guest `0x482354`: how long the squad of the first argument takes from the tile of the second
/// to the tile of the third: the larger of the two distances times 40, divided by the lowest
/// speed (the byte at +0x98) of its units (at most 0x100); -1 for an empty squad. A speed of 0
/// is a divide error, as in the original.
#[port(0x482354, frame = 0x1c, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn travel_time(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    let a = squad_addr(squad);
    if a == 0 || Squad::from_addr(a).units(ctx) == 0 {
        return NO;
    }
    let mut speed = 0x100i32;
    each_unit(ctx, squad, |ctx, slot| {
        speed = speed.min(ctx.rd8(unit_rec(ctx, slot).addr.wrapping_add(SPEED)) as i32);
    });
    let (from, to) = (arg(ctx, args, 4) as i32, arg(ctx, args, 8) as i32);
    let dx = (from % 0x100 - to % 0x100).abs();
    let dy = (from / 0x100 - to / 0x100).abs();
    (dx.max(dy).wrapping_mul(40) / speed) as u32
}

/// A unit's speed, a byte of its record.
const SPEED: u32 = 0x98;

/// Guest `0x482433`: moves the fastest unit (the byte at +0x98, above 0; the first of equals) of
/// the squad of the second argument that the kind of the squad of the first accepts (the bit in
/// [`UNIT_TYPE_MASKS`]) to that squad: 1, or -1 when there is none.
#[port(0x482433, frame = 0x20, abi = "eax=args:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn transfer_fastest(ctx: &mut Ctx, args: u32) -> u32 {
    let from = arg(ctx, args, 4);
    if squad_addr(from) == 0 {
        return NO;
    }
    let to = arg(ctx, args, 0);
    let dest = squad_addr(to);
    if dest == 0 {
        return NO;
    }
    let (mut best, mut speed) = (0xffffu16, 0u8);
    each_unit(ctx, from, |ctx, slot| {
        let bit = Squad::from_addr(dest).kind(ctx) as u32 & 31;
        let u = unit_rec(ctx, slot);
        if UNIT_TYPE_MASKS.get(ctx, u.kind(ctx) as u32) & (1 << bit) != 0 {
            let s = ctx.rd8(u.addr.wrapping_add(SPEED));
            if s > speed {
                (best, speed) = (slot, s);
            }
        }
    });
    if best == 0xffff {
        return NO;
    }
    squads::remove_unit(ctx, from, best);
    squads::add_unit(ctx, to, best);
    YES
}

/// Guest `0x482501`: feeds the active units of the squad of the first argument: the word at +4
/// becomes that at +0x76 and the one at +0x74 becomes 0. Returns 1.
#[port(0x482501, frame = 8, abi = "eax=args:u32 -> eax", check = 0xed23_6e6f, clobbers = "eflags")]
pub fn feed_everyone(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    each_active(ctx, squad, |ctx, slot| {
        let u = unit_rec(ctx, slot).addr;
        let full = ctx.rd16(u.wrapping_add(0x76));
        ctx.wr16(u.wrapping_add(4), full);
        ctx.wr16(u.wrapping_add(0x74), 0);
    });
    YES
}

/// Guest `0x482550`: the tile (+0x7c) of the first unit of the squad of the first argument, -1
/// for an empty squad.
#[port(0x482550, abi = "eax=args:u32 -> eax", check = 0x9e83_e17c, clobbers = "eflags")]
pub fn squad_tile(ctx: &mut Ctx, args: u32) -> u32 {
    let squad = arg(ctx, args, 0);
    let slot = squads::first_unit(ctx, squad) as u16;
    if slot == 0xffff {
        return NO;
    }
    records::tile_7c_reg(ctx, slot) & 0xffff
}

/// Guest `0x482579`: the building of the first argument gets a new unit of type 9 (a worker) of
/// its owner inside it (state 0xe), which joins the running clan's first kind-10 squad: 1, or -1
/// when the unit table or the building is full. `edi` is the register it passes on to
/// [`buildings::traffic::receive_unit`].
#[port(0x482579, frame = 0x10, abi = "eax=args:u32, edi=edi:u32 -> eax", check = 0xff70_bacd, clobbers = "eflags")]
pub fn grant_workers(ctx: &mut Ctx, args: u32, edi: u32) -> u32 {
    let b = Building::at(arg(ctx, args, 0));
    if state::has_free_slot(ctx) & 0xff == 0 {
        return NO;
    }
    if groups::has_room(ctx, b.addr.wrapping_add(0xc), 1, b.addr as u16) & 0xff == 0 {
        return NO;
    }
    let (owner, tile) = (b.owner(ctx), b.tile(ctx));
    let slot = init::spawn(ctx, tile as u32, 1, 9, owner) as u16;
    let id = ctx.rd16(args) as u32;
    buildings::traffic::receive_unit(ctx, id, slot, edi);
    records::set_state(ctx, slot, 0xe);
    let clan = arg(ctx, args, CLAN);
    let squad = squads::head(ctx, clan, 10) as u32;
    squads::add_unit(ctx, squad, slot);
    YES
}
