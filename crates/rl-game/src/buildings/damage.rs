//! A building taking a hit (P3-046).

use crate::buildings::area::view_distance_score;
use crate::buildings::events::change_sound;
use crate::layout::buildings::Building;
use crate::layout::units::LIST_OWNER;
use crate::layout::video::SHAKE_AMOUNT;
use crate::port::{Ctx, Mem, port};
use crate::{diplomacy, sound};

/// Set once the clan being played has heard the sound of a building being hit.
const HIT_HEARD: u32 = 0x4dfb9b;
/// The build time table: 0x34 bytes per building type, the time in the first word.
const BUILD_TIME: u32 = 0x495d90;

/// The progress of a building scaled to 0-200 by its type's build time (the word at +0x0).
fn scaled(ctx: &mut Ctx, kind: u8, value: u16) -> u32 {
    let time = ctx.rd16(BUILD_TIME + kind as u32 * 0x34) as i32;
    ((value as i32 * 200) / time) as u32
}

/// Guest `0x41a2c1`: building `id` is hit by `clan` for `damage`: the word at +0x6 grows by it
/// (wrapping at 16 bits). The owner being played hears the hit sound (bank 0x42) when the
/// building has no channel, and the first hit change sound (3) once. When the new value scaled
/// to 0-200 of the build time passes the one of the word at +0xa (compared as 16 bits), the AI
/// is told (event 2), the byte at +0x90 is set, the state (+0x5) becomes 3, the screen shakes
/// (unless type 9 or 0xc) and a type 0x14 building shows frame 0x113; the grudge event 8 is
/// raised for `(clan, owner)` and the owner (or, for another clan, one that has the flag at
/// +0x110 of the list owner) hears change sound 1 (or 4).
#[port(
    0x41a2c1,
    abi = "eax=id:u16, edx=damage:u32, ebx=clan:u8",
    check = 0x3b63_a662,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn hit(ctx: &mut Ctx, id: u16, damage: u32, clan: u8) {
    let b = Building::at(id as u32).addr;
    let at = |o: u32| b.wrapping_add(o);
    let hit = ctx.rd16(at(6)).wrapping_add(damage as u16);
    ctx.wr16(at(6), hit);
    if ctx.rd8(at(4)) == LIST_OWNER.get(ctx) {
        let score = ctx.with_stack(0x20, |ctx, _| view_distance_score(ctx, id));
        if ctx.rd32(at(0x100)) == u32::MAX {
            let key = (ctx.rd8(at(8)) as u32) << 16 | 0x100;
            ctx.with_stack(0x20, |ctx, _| sound::start_in_bank(ctx, 0x42, key, at(0x100), 0, score));
        }
    }
    if LIST_OWNER.get(ctx) == ctx.rd8(at(4)) && ctx.rd8(HIT_HEARD) == 0 {
        ctx.with_stack(0x20, |ctx, _| change_sound(ctx, 1, 3, 0));
        ctx.wr8(HIT_HEARD, 1);
    }
    let kind = ctx.rd8(at(8));
    let now = scaled(ctx, kind, ctx.rd16(at(6)));
    let before = scaled(ctx, kind, ctx.rd16(at(0xa)));
    if (before as u16) >= (now as u16) {
        return;
    }
    // The record is compared with itself in the original, so this always holds.
    ctx.with_stack(0x20, |ctx, _| crate::ai::unit_events::building_event(ctx, id, 2, 0));
    ctx.wr8(at(0x90), 1);
    ctx.wr8(at(5), 3);
    let kind = ctx.rd8(at(8));
    if kind != 9 && kind != 0xc {
        SHAKE_AMOUNT.set(ctx, 0x14);
    }
    if ctx.rd8(at(8)) == 0x14 {
        ctx.wr16(at(0x84), 0x113);
    }
    let owner = ctx.rd8(at(4));
    ctx.with_stack(0x20, |ctx, _| diplomacy::grudge(ctx, clan as u32, owner as u32, 8));
    let listed = LIST_OWNER.get(ctx);
    if listed == ctx.rd8(at(4)) {
        ctx.with_stack(0x20, |ctx, _| change_sound(ctx, 1, 1, 0));
    } else if ctx.rd8(at(0x110 + listed as u32)) != 0 {
        ctx.with_stack(0x20, |ctx, _| change_sound(ctx, 1, 4, 0));
    }
}
