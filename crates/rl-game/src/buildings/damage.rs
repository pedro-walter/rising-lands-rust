//! A building taking a hit (P3-046).

use crate::buildings::area::view_distance_score;
use crate::buildings::events::change_sound;
use crate::layout::buildings::{Building, BuildingType};
use crate::layout::units::LIST_OWNER;
use crate::layout::video::SHAKE_AMOUNT;
use crate::port::{Ctx, Mem, port};
use crate::research::bonus::building_damage;
use crate::{diplomacy, sound};

/// Set once the clan being played has heard the sound of a building being hit.
const HIT_HEARD: u32 = 0x4dfb9b;

/// The progress of a building scaled to 0-200 by its type's build time (the word at +0x0).
fn scaled(ctx: &mut Ctx, kind: u8, value: u16) -> u32 {
    let time = BuildingType::at(kind as u32).build_time(ctx) as i32;
    ((value as i32 * 200) / time) as u32
}

/// Guest `0x41a2c1`: building `id` is hit by `clan` for `damage`: the word at +0x6 grows by it
/// (wrapping at 16 bits). The owner being played hears the hit sound (bank 0x42) when the
/// building has no channel, and the first hit change sound (3) once. When the new value scaled
/// to 0-200 of the build time passes the one of the word at +0xa (compared as 16 bits), the AI
/// is told (event 2), the byte at +0x90 is set, the state (+0x5) becomes 3, the screen shakes
/// (unless type 9 or 0xc) and a type 0x14 building shows frame 0x113; the grudge event 8 is
/// raised for `(clan, owner)` and the owner (or, for another clan, one that has the flag at
/// +0x110 of the list owner) hears change sound 1 (or 4). With fix C48 the owner's research makes the damage
/// less ([`building_damage`]).
#[port(
    0x41a2c1,
    abi = "eax=id:u16, edx=damage:u32, ebx=clan:u8",
    check = 0x3b63_a662,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn hit(ctx: &mut Ctx, id: u16, damage: u32, clan: u8) {
    let b = Building::at(id as u32);
    let (owner, kind) = (b.owner(ctx), b.kind(ctx));
    let damage = building_damage(ctx, owner, kind, damage as u16);
    let hit = b.alternate_progress(ctx).wrapping_add(damage);
    b.set_alternate_progress(ctx, hit);
    if b.owner(ctx) == LIST_OWNER.get(ctx) {
        let score = ctx.with_stack(0x20, |ctx, _| view_distance_score(ctx, id));
        if b.sound(ctx) == u32::MAX {
            let key = (b.kind(ctx) as u32) << 16 | 0x100;
            ctx.with_stack(0x20, |ctx, _| sound::start_in_bank(ctx, 0x42, key, b.index_place(), 0, score));
        }
    }
    if LIST_OWNER.get(ctx) == b.owner(ctx) && ctx.rd8(HIT_HEARD) == 0 {
        ctx.with_stack(0x20, |ctx, _| change_sound(ctx, 1, 3, 0));
        ctx.wr8(HIT_HEARD, 1);
    }
    let kind = b.kind(ctx);
    let now = scaled(ctx, kind, b.alternate_progress(ctx));
    let before = scaled(ctx, kind, b.progress(ctx));
    if (before as u16) >= (now as u16) {
        return;
    }
    // The record is compared with itself in the original, so this always holds.
    ctx.with_stack(0x20, |ctx, _| crate::ai::unit_events::building_event(ctx, id, 2, 0));
    b.set_field_90(ctx, 1);
    b.set_state(ctx, 3);
    let kind = b.kind(ctx);
    if kind != 9 && kind != 0xc {
        SHAKE_AMOUNT.set(ctx, 0x14);
    }
    if b.kind(ctx) == 0x14 {
        b.set_field_84(ctx, 0x113);
    }
    let owner = b.owner(ctx);
    ctx.with_stack(0x20, |ctx, _| diplomacy::grudge(ctx, clan as u32, owner as u32, 8));
    let listed = LIST_OWNER.get(ctx);
    if listed == b.owner(ctx) {
        ctx.with_stack(0x20, |ctx, _| change_sound(ctx, 1, 1, 0));
    } else if b.watch(ctx, listed as u32) != 0 {
        ctx.with_stack(0x20, |ctx, _| change_sound(ctx, 1, 4, 0));
    }
}
