//! The AI's battles: a clan's zones ([`super::zones`]) are its battles (the tile fought over, the
//! squad sent there, the task that waits for the end), the scans of the square around a tile for
//! enemies, and the orders for a defence. The helpers of the script's war steps
//! ([`super::war_steps`]). `docs/re/AI.md`.

use super::{counter, scans, squads, tasks, zones};
use crate::layout::ai::{AI_ZONES, AiClanC, AiZone, Squad, ai_zone};
use crate::layout::buildings::Building;
use crate::layout::map::TILE_OCCUPANT_PTR;
use crate::port::{Ctx, Mem, port};
use crate::units::{init, ops, records, state};
use crate::{buildings, groups, units};

/// What a unit of each type is worth, a dword per type.
pub(super) const UNIT_VALUES: u32 = 0x498cf4;
/// The same for a building type.
const BUILDING_VALUES: u32 = 0x498d5c;
/// What the searches return when they find nothing.
pub const NONE: u32 = 0xffff;
/// Three lists of (unit type, counter) bytes, ended by 0xff: what [`order_units`] may order, in
/// the order it goes through them.
const ORDER_LISTS: [u32; 3] = [0x498cec, 0x498ce0, 0x498cd8];
/// A byte per unit type in each [`AiClanC`] record: whether the clan may train it now.
const TRAIN_FLAGS: u32 = 0x1128;
/// The task kind that trains a unit of the type in its first key.
const TRAIN_TASK: u32 = 3;
/// The unit types (bits) that are a danger to a squad.
const DANGEROUS_UNITS: u32 = 0x3f1_991f;
/// The building types (bits) that are: the two towers.
const DANGEROUS_BUILDINGS: u32 = 0xc00;

/// What a unit of type `kind` is worth.
pub(super) fn unit_value(ctx: &Ctx, kind: u32) -> u32 {
    ctx.rd32(UNIT_VALUES.wrapping_add(kind.wrapping_mul(4)))
}

/// The first battle of `clan` centred on `tile`.
fn battle_on(ctx: &Ctx, clan: u32, tile: u32) -> Option<(u32, AiZone)> {
    (0..AI_ZONES).map(|i| (i, ai_zone(clan, i))).find(|(_, z)| z.tile(ctx) == tile)
}

/// The record of squad `squad`, unless it is -1 or at address 0.
fn squad_of(squad: u32) -> Option<Squad> {
    let a = squads::squad_addr(squad);
    (squad != u32::MAX && a != 0).then(|| Squad::from_addr(a))
}

/// Guest `0x4876da`: gives `clan`'s battle on `tile` the squad `squad` (which gets the battle's
/// number, unless it is -1) and the radius `radius`. Returns its number, -1 when there is none.
#[port(
    0x4876da,
    frame = 4,
    abi = "eax=clan:u32, edx=tile:u32, ebx=radius:u16, ecx=squad:u32 -> eax",
    check = 0xe9e2_22e4,
    clobbers = "edx, eflags"
)]
pub fn start_battle(ctx: &mut Ctx, clan: u32, tile: u32, radius: u16, squad: u32) -> u32 {
    let Some((i, z)) = battle_on(ctx, clan, tile) else { return u32::MAX };
    z.set_squad(ctx, squad);
    z.set_radius(ctx, radius);
    if let Some(s) = squad_of(squad) {
        s.set_dc(ctx, i as i32);
    }
    i
}

/// Guest `0x48772f`: ends `clan`'s battle on `tile`, if there is one: its record is free again and
/// its squad has no battle (its record keeps the squad's number).
#[port(0x48772f, frame = 8, abi = "eax=clan:u32, edx=tile:u32", check = 0xb5a9_af4e, clobbers = "eax, edx, eflags")]
pub fn end_battle(ctx: &mut Ctx, clan: u32, tile: u32) {
    let Some((_, z)) = battle_on(ctx, clan, tile) else { return };
    z.set_tile(ctx, u32::MAX);
    z.set_task(ctx, u32::MAX);
    z.set_w0e(ctx, 0);
    let squad = z.squad(ctx);
    z.set_radius(ctx, 0);
    if let Some(s) = squad_of(squad) {
        s.set_dc(ctx, -1);
    }
}

/// Guest `0x488d21`: task `task` waits for the battle of squad `squad` and, when it is not -1, sleeps
/// for `wait` runs. The battle's record is written even when the squad has none (-1): the original
/// does not check, and the dword is then 0xe0 bytes before the clan's record.
#[port(
    0x488d21,
    frame = 0xc,
    abi = "eax=clan:u32, edx=task:u32, ebx=squad:u32, ecx=wait:u32",
    check = 0x177a_e8f4,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn set_wait(ctx: &mut Ctx, clan: u32, task: u32, squad: u32, wait: u32) {
    let a = squads::squad_addr(squad);
    if a == 0 {
        return;
    }
    let s = Squad::from_addr(a);
    // Not `ai_zone`: the number can be -1.
    let battle = s.dc(ctx) as u32;
    let z = ai_zone(clan, 0).addr.wrapping_add(battle.wrapping_mul(AiZone::STRIDE));
    AiZone::from_addr(z).set_task(ctx, task);
    s.set_d8(ctx, task as i32);
    if task != u32::MAX {
        tasks::sleep(ctx, task, wait);
    }
}

/// The square of `radius` around `tile` clamped to the map: its first and last column, first
/// and last row (both empty ranges when it is off the map). The tile is split as a signed number.
fn square(tile: u32, radius: u32) -> [i32; 4] {
    let (x, y) = zones::split(tile as i32);
    let r = radius as i32;
    let low = |v: i32| v.wrapping_sub(r).max(0);
    let high = |v: i32| v.wrapping_add(r).min(0xff);
    [low(x), high(x), low(y), high(y)]
}

/// Calls `f` for each tile of [`square`], row by row, until it gives a result.
fn scan_square<T>(ctx: &mut Ctx, tile: u32, radius: u32, mut f: impl FnMut(&mut Ctx, u32) -> Option<T>) -> Option<T> {
    let [x0, x1, y0, y1] = square(tile, radius);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let r = f(ctx, ((y << 8) + x) as u32);
            if r.is_some() {
                return r;
            }
        }
    }
    None
}

/// The address of `tile`'s word in the map's occupant table.
fn occupant_addr(ctx: &Ctx, tile: u32) -> u32 {
    TILE_OCCUPANT_PTR.get(ctx).wrapping_add(tile.wrapping_mul(2))
}

/// The unit on `tile`.
pub(super) fn unit_on(ctx: &Ctx, tile: u32) -> Option<u16> {
    let w = ctx.rd16(occupant_addr(ctx, tile));
    (w & 0xc000 == 0x4000).then_some((w & 0x3ff8) >> 3)
}

/// The building on `tile`.
fn building_on(ctx: &Ctx, tile: u32) -> Option<u16> {
    let a = occupant_addr(ctx, tile);
    (ctx.rd8(a.wrapping_add(1)) & 0x80 != 0).then(|| (ctx.rd16(a) & 0x7fe0) >> 5)
}

/// Whether unit `slot` is active and stands on `tile` (a moving unit is also on the next one).
fn stands_on(ctx: &mut Ctx, slot: u16, tile: u32) -> bool {
    ops::is_active(ctx, slot) && records::tile_7c_reg(ctx, slot) & 0xffff == tile
}

fn is_enemy_unit(ctx: &mut Ctx, slot: u16, tile: u32, clan: u8) -> bool {
    stands_on(ctx, slot, tile) && ops::is_enemy_of(ctx, slot, clan) & 0xff != 0
}

/// Guest `0x487797`: the value ([`unit_value`]) of `clan`'s enemies in the square of `radius`
/// around `tile`: its units, and its buildings that are not collapsing (counted at their centre).
#[port(
    0x487797,
    frame = 0x24,
    abi = "eax=clan:u32, edx=tile:u32, ebx=radius:u32 -> eax",
    check = 0x7464_001d,
    clobbers = "edx, ebx, eflags"
)]
pub fn enemy_strength(ctx: &mut Ctx, clan: u32, tile: u32, radius: u32) -> u32 {
    let mut sum = 0u32;
    scan_square(ctx, tile, radius, |ctx, t| {
        if let Some(slot) = unit_on(ctx, t)
            && is_enemy_unit(ctx, slot, t, clan as u8)
        {
            let kind = units::kind(ctx, slot).0 & 0xff;
            sum = sum.wrapping_add(unit_value(ctx, kind));
        }
        if let Some(id) = building_on(ctx, t)
            && buildings::is_active(ctx, id) != 0
            && buildings::area::occupied_centre(ctx, id) & 0xffff == t
            && buildings::is_state_3(ctx, id) == 0
            && buildings::is_enemy(ctx, id, clan as u8) != 0
        {
            let kind = buildings::kind(ctx, id) & 0xff;
            sum = sum.wrapping_add(ctx.rd32(BUILDING_VALUES + 4 * kind));
        }
        None::<()>
    });
    sum
}

/// Guest `0x48794a`: the value of squad `squad`'s units in the square of `radius` around `tile`.
#[port(
    0x48794a,
    frame = 0x24,
    abi = "eax=squad:u32, edx=tile:u32, ebx=radius:u32 -> eax",
    check = 0x7464_001d,
    clobbers = "edx, ebx, eflags"
)]
pub fn squad_strength_around(ctx: &mut Ctx, squad: u32, tile: u32, radius: u32) -> u32 {
    let mut sum = 0u32;
    scan_square(ctx, tile, radius, |ctx, t| {
        if let Some(slot) = unit_on(ctx, t)
            && stands_on(ctx, slot, t)
            && squads::unit_rec(ctx, slot).squad(ctx) == squad
        {
            let kind = units::kind(ctx, slot).0 & 0xff;
            sum = sum.wrapping_add(unit_value(ctx, kind));
        }
        None::<()>
    });
    sum
}

/// Guest `0x4888ae`: the first enemy unit of `clan` in the square of `radius` around `tile` that is a
/// danger ([`DANGEROUS_UNITS`]), or [`NONE`].
#[port(
    0x4888ae,
    frame = 0x20,
    abi = "eax=clan:u32, edx=tile:u32, ebx=radius:u32 -> eax",
    check = 0x6c95_9051,
    clobbers = "edx, ebx, eflags"
)]
pub fn enemy_unit(ctx: &mut Ctx, clan: u32, tile: u32, radius: u32) -> u32 {
    scan_square(ctx, tile, radius, |ctx, t| {
        let slot = unit_on(ctx, t)?;
        if !is_enemy_unit(ctx, slot, t, clan as u8) {
            return None;
        }
        let kind = units::kind(ctx, slot).0;
        (1u32 << (kind & 31) & DANGEROUS_UNITS != 0).then_some(slot as u32)
    })
    .unwrap_or(NONE)
}

/// Guest `0x4889e6`: the first standing enemy building of `clan` on a tile of the square of `radius`
/// around `tile` that is a danger ([`DANGEROUS_BUILDINGS`]), or [`NONE`].
#[port(
    0x4889e6,
    frame = 0x20,
    abi = "eax=clan:u32, edx=tile:u32, ebx=radius:u32 -> eax",
    check = 0x6c95_9051,
    clobbers = "edx, ebx, eflags"
)]
pub fn enemy_building(ctx: &mut Ctx, clan: u32, tile: u32, radius: u32) -> u32 {
    scan_square(ctx, tile, radius, |ctx, t| {
        let id = building_on(ctx, t)?;
        if buildings::is_active(ctx, id) == 0
            || buildings::is_state_3(ctx, id) != 0
            || buildings::is_enemy(ctx, id, clan as u8) == 0
        {
            return None;
        }
        let kind = buildings::kind(ctx, id);
        (1u32 << (kind & 31) & DANGEROUS_BUILDINGS != 0).then_some(id as u32)
    })
    .unwrap_or(NONE)
}

/// Where [`TRAIN_FLAGS`] has `clan`'s byte for the unit type of the list entry at `entry`.
fn train_flag(ctx: &Ctx, clan: u32, entry: u32) -> u32 {
    let flags = AiClanC::BASE.wrapping_add(TRAIN_FLAGS).wrapping_add(clan.wrapping_mul(AiClanC::STRIDE));
    flags.wrapping_add(ctx.rd8(entry) as u32)
}

/// Flags ([`TRAIN_FLAGS`]) the unit types of `list` that `clan` can train: those it may have,
/// with the counter of their entry above 0. Returns how many.
fn flag_trainable(ctx: &mut Ctx, clan: u32, list: u32) -> u32 {
    let mut n = 0;
    let mut e = list;
    while ctx.rd8(e) != 0xff {
        let kind = ctx.rd8(e);
        let can = records::kind_pair_flag(ctx, clan as u8, kind) != 0 && {
            let i = ctx.rd8(e.wrapping_add(1)) as u32;
            counter(ctx, clan, i) != 0
        };
        let flag = train_flag(ctx, clan, e);
        ctx.wr8(flag, can as u8);
        n += can as u32;
        e = e.wrapping_add(2);
    }
    n
}

/// A new worker (type 9) in the first building of `clan` that trains units of type `kind` and is
/// not collapsing, for the clan's kind-10 squad; nothing when there is no such building, no free unit
/// slot or no room in it. `other` is the building type for the unit types that need none.
fn add_worker(ctx: &mut Ctx, clan: u32, kind: u32, other: u8) {
    let ty = scans::type_for_unit(ctx, kind & 0xff, other) as u8;
    let mut start = 0;
    let id = loop {
        let id = buildings::find_next(ctx, start & 0xffff, ty, clan as u8) & 0xffff;
        if id == NONE {
            return;
        }
        if buildings::is_state_3(ctx, id as u16) == 0 {
            break id;
        }
        start = id + 1;
    };
    if state::has_free_slot(ctx) & 0xff == 0 {
        return;
    }
    let b = Building::at(id);
    if groups::has_room(ctx, b.addr.wrapping_add(0xc), 1, b.addr as u16) & 0xff == 0 {
        return;
    }
    let (owner, tile) = (b.owner(ctx), b.tile(ctx));
    let slot = init::spawn(ctx, tile as u32, 1, 9, owner) as u16;
    buildings::traffic::receive_unit(ctx, id, slot, kind);
    records::set_state(ctx, slot, 0xe);
    let squad = squads::head(ctx, clan, 10) as u32;
    squads::add_unit(ctx, squad, slot);
}

/// Guest `0x487089`: orders units for `clan` worth `strength` ([`unit_value`], signed): from each
/// of the [`ORDER_LISTS`], until that is reached, a type that it can train picked at random; unless a task
/// trains that type already, one is started, after a worker is put in the building it needs.
/// Returns the first type picked (even if its task was there), 0xff when the clan can train none.
#[port(
    0x487089,
    frame = 0x44,
    abi = "eax=clan:u32, edx=strength:i32 -> eax",
    check = 0x6659_fcac,
    clobbers = "edx, eflags"
)]
pub fn order_units(ctx: &mut Ctx, clan: u32, strength: i32) -> u32 {
    let mut any = 0;
    for list in ORDER_LISTS {
        any += flag_trainable(ctx, clan, list);
    }
    if any == 0 {
        return 0xff;
    }
    let mut first = 0xff;
    let mut ordered = 0i32;
    for list in ORDER_LISTS {
        if ordered >= strength {
            break;
        }
        let n = flag_trainable(ctx, clan, list);
        if n == 0 {
            continue;
        }
        let skip = zones::rand(ctx, n as i32) as i32;
        let next_flagged = |ctx: &Ctx, mut e: u32| {
            while ctx.rd8(train_flag(ctx, clan, e)) == 0 {
                e = e.wrapping_add(2);
            }
            e
        };
        let mut e = next_flagged(ctx, list);
        for _ in 0..skip {
            e = next_flagged(ctx, e.wrapping_add(2));
        }
        let kind = ctx.rd8(e) as u32;
        if first == 0xff {
            first = kind;
        }
        if kind == 0xff {
            continue;
        }
        // `find` takes its five stack arguments (all 0) off the stack itself.
        let (task, edx) = ctx.with_stack(0x44 + 0x18, |ctx, sp| {
            for k in 1..=5 {
                ctx.wr32(sp + 4 * k, 0);
            }
            tasks::find(ctx, clan, TRAIN_TASK, 1, kind)
        });
        if task != -1 {
            continue;
        }
        add_worker(ctx, clan, kind, edx as u8);
        tasks::add(ctx, clan, TRAIN_TASK as i32, kind, 0, 0, 0, 0, 0);
        ordered = ordered.wrapping_add(unit_value(ctx, kind) as i32);
    }
    first
}
