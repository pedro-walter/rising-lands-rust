//! The synthetic map of [`crate::ai::test_world`] with what the buildings' per-tick work needs:
//! a footprint for every building type (2 by 2, all four tiles solid), the two building sound
//! banks, and helpers for buildings, their group lists and their sounds.

pub use crate::ai::test_world::*;
use crate::buildings::tick::{SCALE_OTHER, SCALE_TYPE_E};
use crate::groups;
use crate::groups::List;
use crate::layout::buildings::{Building, BuildingFootprint, BuildingRecord};
use crate::layout::sound::{BANK_A, BANK_B, BANK_C, Channel};
use crate::layout::units::{GROUP_TABLE, Unit, UnitStats};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const SOUNDS_A: u32 = 0x60_2000;
const SOUNDS_B: u32 = 0x60_4000;
/// The pointers to the clans' group records, then the records.
const GROUPS: u32 = 0x66_0000;
/// The number of building types.
pub const TYPES: u8 = 0x16;
/// Where the footprint masks of each building type are (`buildings::sequence_byte_reg`).
const MASKS: [u32; TYPES as usize] = [
    0x495c04, 0x495c10, 0x495c30, 0x495c50, 0x495cec, 0x495c80, 0x495d6c, 0x495d30, 0x495cf8, 0x495d8a, 0x495d64,
    0x495d5c, 0x495d8b, 0x495c6c, 0x495ca4, 0x495d1c, 0x495cd4, 0x495ce8, 0x495d48, 0x495cbc, 0x495d1c, 0x495cc8,
];

fn bank(ctx: &mut Ctx, at: u32, entries: u32, keys: &[u32]) {
    for (i, &key) in (0..).zip(keys) {
        ctx.wr32(entries + i * 12, key);
    }
    ctx.wr16(at + 4, keys.len() as u16);
    ctx.wr32(at + 0xc, entries);
}

pub fn town() -> FlatBackend {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for kind in 0..TYPES {
        // The one-tile types keep a single solid tile.
        let side = if kind == 9 || kind == 0xc { 1 } else { 2 };
        let fp = BuildingFootprint::at(kind as u32);
        fp.set_width(c, side);
        fp.set_height(c, side);
        fp.set_mask(c, MASKS[kind as usize]);
        for i in 0..(side * side) as u32 {
            c.wr8(MASKS[kind as usize] + i, 1);
        }
    }
    bank(c, BANK_A, SOUNDS_A, &[0, 0x1_0300, 0x2_0000, 0x1_0000, 0x1_0100, 0x2_0100, 0x2_0200, 0x700]);
    let keys: Vec<u32> = (0..TYPES as u32)
        .flat_map(|kind| [0x500, 0x800, 0x2300, 0x2500, 0x2600, 0x2700].map(|code| kind << 16 | code))
        .collect();
    bank(c, BANK_B, SOUNDS_B, &keys);
    // The unit bank also gets the sound 6 of each type (a unit trained).
    let n = c.rd16(BANK_C + 4) as u32;
    let at = c.rd32(BANK_C + 0xc);
    for kind in 0..UnitStats::COUNT {
        c.wr32(at + (n + kind) * 12, kind << 16 | 0x600);
    }
    c.wr16(BANK_C + 4, (n + UnitStats::COUNT) as u16);
    // The two factors of the progress gain: for the other types and for type 0xe.
    for (at, v) in [(SCALE_OTHER, 100.0f64), (SCALE_TYPE_E, 10.0)] {
        c.wr_bytes(at, &v.to_bits().to_le_bytes());
    }
    GROUP_TABLE.set(c, GROUPS);
    for clan in 0..4 {
        c.wr32(GROUPS + clan * 4, GROUPS + 0x1000 + clan * 0x1000);
    }
    b
}

/// A finished building (state 4) with no task, no target, no sound and an empty group list of 8
/// slots; its record is cleared first.
pub fn house(ctx: &mut Ctx, id: u16, owner: u8, kind: u8, tile: u16) -> Building {
    let b = Building::at(id as u32);
    ctx.state_mut().buildings.records[id as usize] = BuildingRecord::from_bytes(&[0; 0x114]);
    b.set_owner(ctx, owner);
    b.set_kind(ctx, kind);
    b.set_tile(ctx, tile);
    b.set_state(ctx, 4);
    b.set_tag(ctx, 0xff);
    b.set_link(ctx, NONE);
    b.set_target(ctx, NONE);
    b.set_target2(ctx, NONE);
    b.set_sound(ctx, NO_SOUND);
    groups::reset(ctx, b.members(), 8);
    b
}

/// The address of the group list of a building.
pub fn list(b: Building) -> u32 {
    b.members().address()
}

/// A unit of `owner` and `kind` on `tile` that is in the group list of the building (kind 1).
pub fn member(ctx: &mut Ctx, b: Building, slot: u16, kind: u8, tile: u16) -> Unit {
    let owner = b.owner(ctx);
    let u = put(ctx, slot, owner, kind, tile);
    groups::add(ctx, b.members(), 1, slot);
    u
}

/// The entries of the group list at `at`, as (kind, value).
pub fn entries(ctx: &mut Ctx, at: u32) -> Vec<(u8, u16)> {
    let list = List::from_address(at);
    let n = groups::len(ctx, list);
    (0..n).map(|i| (groups::kind_at(ctx, list, i) as u8, groups::value_at(ctx, list, i) as u16)).collect()
}

/// The key and volume of the sound on the building's channel.
pub fn building_sound(ctx: &Ctx, b: Building) -> Option<(u32, u32)> {
    let i = b.sound(ctx);
    if i == NO_SOUND {
        return None;
    }
    let ch = Channel::at(i);
    Some((ctx.rd32(ch.addr), ch.volume(ctx)))
}
