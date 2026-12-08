//! The AI's zone attacks (P3-042). Roles of fields are *unverified*.

use crate::ai::planner::zone_add_target;
use crate::layout::ai::AiClanC;
use crate::layout::buildings::Building;
use crate::layout::map::TILE_OCCUPANT_PTR;
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::{Ctx, Mem, port};
use crate::units::{ops, orders, records, state};
use crate::{buildings, units};

/// What the AI makes of a unit type (a dword per type), and of a building kind.
const UNIT_VALUES: u32 = 0x498cf4;
const BUILDING_VALUES: u32 = 0x498d5c;

/// The mode and target `units_start_attack` takes for a target word: a building (bit 15) is mode
/// 3 with the id, a unit mode 1.
fn mode_and_target(id: u16) -> (u8, u16) {
    if id & 0x8000 != 0 { (3, id & 0x7fff) } else { (1, id) }
}

/// The unit type byte of unit `slot` (as the original reads it: record offset wrapped).
fn unit_kind(ctx: &Ctx, slot: u32) -> u8 {
    ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(slot.wrapping_mul(Unit::STRIDE)) + 1)
}

/// The enemy of `owner` worth most among the units and buildings standing on the tiles of the
/// square of zone record `z`: its id (0x8000 set for a building), or 0xffff.
fn best_target(ctx: &mut Ctx, owner: u32, z: u32) -> u32 {
    let tile = ctx.rd32(z.wrapping_add(4)) as i32;
    let (col, row) = (tile % 0x100, tile / 0x100);
    let radius = |ctx: &Ctx| ctx.rd16(z.wrapping_add(0xc)) as i32;
    let col_min = (col - radius(ctx)).max(0);
    let row_min = (row - radius(ctx)).max(0);
    let col_max = if col + radius(ctx) >= 0x100 { 0xff } else { col + radius(ctx) };
    let row_max = if radius(ctx) + row >= 0x100 { 0xff } else { radius(ctx) + row };
    let (mut best, mut best_value) = (0xffffu32, 0i32);
    let mut row_shift = row_min << 8;
    while row_shift <= row_max << 8 {
        let mut t = row_shift.wrapping_add(col_min) as u32;
        let mut col_i = col_min;
        while col_i <= col_max {
            let at = (t & 0xffff) * 2;
            let word = ctx.rd16(TILE_OCCUPANT_PTR.get(ctx).wrapping_add(at));
            let id = if (word >> 8) & 0xc0 == 0x40 { ((word & 0x3ff8) >> 3) as u32 } else { 0xffff };
            if id != 0xffff
                && ops::is_active_reg(ctx, id as u16) & 0xff != 0
                && records::tile_7c_reg(ctx, id as u16) & 0xffff == t
                && ops::is_enemy_of(ctx, id as u16, owner as u8) & 0xff != 0
            {
                let kind = units::kind(ctx, id as u16).0 & 0xff;
                let value = ctx.rd32(UNIT_VALUES.wrapping_add(kind * 4)) as i32;
                if value > best_value {
                    best_value = value;
                    best = id;
                }
            }
            let word = ctx.rd16(TILE_OCCUPANT_PTR.get(ctx).wrapping_add(at));
            let id = if word & 0x8000 != 0 { ((word & 0x7fe0) >> 5) as u32 } else { 0xffff };
            if id != 0xffff
                && buildings::is_active(ctx, id as u16) != 0
                && buildings::is_state_3(ctx, id as u16) == 0
                && buildings::is_enemy(ctx, id as u16, owner as u8) != 0
            {
                let kind = buildings::kind(ctx, id as u16) & 0xff;
                let value = ctx.rd32(BUILDING_VALUES.wrapping_add(kind * 4)) as i32;
                if value > best_value {
                    best = id | 0x8000;
                    best_value = value;
                }
            }
            t = t.wrapping_add(1);
            col_i += 1;
        }
        row_shift += 0x100;
    }
    best
}

/// The attack of entry `entry` of a zone on behalf of unit `slot` (`units_start_attack` with
/// the mode and target of the entry's id), after the clan type byte of the pair is added to the
/// entry's word at +2 (`add_to_word` there, the zone's word at +0x12 otherwise). Returns the
/// entry's id with the upper half of the entry's address.
fn attack_entry(ctx: &mut Ctx, slot: u32, entry: u32, count_at: u32) -> u32 {
    let id = ctx.rd16(entry);
    let attacker = unit_kind(ctx, slot);
    let victim = if id & 0x8000 != 0 { 0x1a } else { unit_kind(ctx, id as u32) };
    let bonus = state::clan_type_byte(ctx, attacker, victim) & 0xff;
    let w = ctx.rd16(count_at).wrapping_add(bonus as u16);
    ctx.wr16(count_at, w);
    let id = ctx.rd16(entry);
    let (mode, target) = mode_and_target(id);
    orders::start_attack(ctx, slot as u16, mode, target);
    (entry & 0xffff_0000) | ctx.rd16(entry) as u32
}

/// Guest `0x48829d`: lets unit `slot` attack for zone `zone` of its owner's AI. A unit of 0xffff
/// gives 0xffff. When the zone has no target yet, the enemy of most value on the tiles of its
/// square (units by [`UNIT_VALUES`], buildings by [`BUILDING_VALUES`]; 0xffff when there is none)
/// is added as a target. Then the first target (in two passes, the first needing the unit to
/// reach it) whose word at +2 is below the unit's strength (a unit's +0x9a, a building's +0xa
/// less +6) and whose clan type byte is not 0 is attacked, and that byte is added to the word;
/// when there is none the first target is attacked and the byte added to the zone's word at
/// +0x12. Returns the id of the target (the upper half is the entry's address).
#[port(
    0x48829d,
    frame = 0x44,
    abi = "eax=slot:u32, edx=zone:u32 -> eax",
    check = 0xe3cc_1142,
    clobbers = "edx, eflags"
)]
pub fn attack_for_zone(ctx: &mut Ctx, slot: u32, zone: u32) -> u32 {
    let owner = ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(slot.wrapping_mul(Unit::STRIDE))) as u32;
    if slot == 0xffff {
        return 0xffff;
    }
    let z = AiClanC::at(owner).addr.wrapping_add(0x28).wrapping_add(zone.wrapping_mul(0x110));
    if ctx.rd16(z.wrapping_add(0xe)) == 0 {
        let best = best_target(ctx, owner, z);
        if best & 0xffff == 0xffff {
            return 0xffff;
        }
        zone_add_target(ctx, owner, zone, best & 0xffff);
    }
    let first = z.wrapping_add(0x10);
    for pass in [1, 0] {
        let mut entry = first;
        let mut i = 0i32;
        while i < ctx.rd16(z.wrapping_add(0xe)) as i32 {
            let id = ctx.rd16(entry);
            let w2 = ctx.rd16(entry.wrapping_add(2)) as i32;
            let strength = if id & 0x8000 != 0 {
                let b = Building::at((id & 0x7fff) as u32).addr;
                ctx.rd16(b.wrapping_add(0xa)) as i32 - ctx.rd16(b.wrapping_add(6)) as i32
            } else {
                let u = UNITS_PTR.get(ctx).wrapping_add(id as u32 * Unit::STRIDE);
                ctx.rd16(u.wrapping_add(0x9a)) as i32
            };
            if strength > w2 {
                let id = ctx.rd16(entry);
                let (mode, target) = mode_and_target(id);
                if pass == 0 || orders::in_reach_reg(ctx, slot as u16, mode, target) & 0xff != 0 {
                    let attacker = unit_kind(ctx, slot);
                    let id = ctx.rd16(entry);
                    let victim = if id & 0x8000 != 0 { 0x1a } else { unit_kind(ctx, id as u32) };
                    let bonus = state::clan_type_byte(ctx, attacker, victim) & 0xff;
                    if bonus != 0 {
                        let w = ctx.rd16(entry.wrapping_add(2)).wrapping_add(bonus as u16);
                        ctx.wr16(entry.wrapping_add(2), w);
                        let id = ctx.rd16(entry);
                        let (mode, target) = mode_and_target(id);
                        orders::start_attack(ctx, slot as u16, mode, target);
                        return (entry & 0xffff_0000) | ctx.rd16(entry) as u32;
                    }
                }
            }
            entry = entry.wrapping_add(8);
            i += 1;
        }
    }
    attack_entry(ctx, slot, first, z.wrapping_add(0x12))
}
