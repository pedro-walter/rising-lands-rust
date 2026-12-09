//! The pass over every building once per tick, the end of a storage building and the effect
//! spawned at a frame of a building's animation.

use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, CLAN_BUILDING};
use crate::layout::misc::{BYTE_4DFB9B, BYTE_4DFB50, PERIOD_495C02};
use crate::map::tiles::plane_bit10_clear;
use crate::objectives::CLAN_COUNT_B;
use crate::port::{Ctx, Mem, Regs, port};
use crate::{ai, diplomacy, trade, units};

use super::{area, kind_step, wreck};

/// The effect spawner `0x46e44c` ([`crate::projectiles::spawn`]).
const SPAWN_EFFECT: u32 = 0x46e44c;

/// Guest `0x4266e1`: when clan `clan` has a building of its slot ([`CLAN_BUILDING`]) and that
/// building's byte `+0x104` is 3, spawns an effect (type 0x1e, at the building's tile, `arg`
/// as its second register) through `0x46e44c`, raises the grudge (event 8) of the
/// clan against itself (which does nothing) and clears the building's queue and byte `+0x104`,
/// setting its amount to 1.
#[port(0x4266e1, abi = "eax=clan:u8, edx=arg:u16", check = 0xca5f_b1ee, clobbers = "eax, edx, eflags")]
pub fn storage_ended(ctx: &mut Ctx, clan: u8, arg: u16) {
    // The frame: 3 saved registers and 4 bytes of locals.
    ctx.with_stack(0x10, |ctx, _| {
        let id = CLAN_BUILDING.get(ctx, clan as u32);
        if id == 0xffff || Building::at(id as u32).field_104(ctx) != 3 {
            return;
        }
        let tile = Building::at(id as u32).tile(ctx) as u32;
        let regs = Regs { eax: 0x1e, edx: tile, ebx: arg as u32, ecx: 3, ..Regs::default() };
        ctx.call(SPAWN_EFFECT, regs, &[id as u32, 0, 0x43, 0xffff_ffde, 0]);
        diplomacy::grudge(ctx, clan as u32, clan as u32, 8);
        let rec = Building::at(CLAN_BUILDING.get(ctx, clan as u32) as u32);
        rec.set_queue(ctx, 0);
        rec.set_field_104(ctx, 0);
        rec.set_amount(ctx, 1);
    });
}

/// Guest `0x4281c7`: the pass over the 1000 buildings. Clears the trade slots, [`BYTE_4DFB9B`]
/// every [`PERIOD_495C02`] ticks and the per-clan counts ([`CLAN_COUNT_B`]); then for each
/// building that is in use: counts it for its clan unless its kind is 9, 0xc or 0x11, and runs the
/// [`wreck::wreck`] when its state is 3. Any other state runs [`kind_step::step`] and the unit event
/// check, then for every plane other than its owner's clears the footprint edges where the
/// footprint is clear, and sets or clears the building's watch byte of each other clan as its ring
/// of tiles is revealed (watching the footprint when the byte changes). Ends by clearing
/// [`BYTE_4DFB50`].
#[allow(clippy::manual_is_multiple_of)]
#[port(0x4281c7, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn tick_pass(ctx: &mut Ctx) {
    // The frame: 6 saved registers and 8 bytes of locals.
    ctx.with_stack(0x20, |ctx, _| {
        trade::clear_slots(ctx);
        let period = PERIOD_495C02.get(ctx) as u32;
        if TICK_COUNTER.get(ctx) % period == 0 {
            BYTE_4DFB9B.set(ctx, 0);
        }
        for clan in 0..4 {
            CLAN_COUNT_B.set(ctx, clan, 0);
        }
        for id in 0..1000u32 {
            let b = Building::at(id);
            if b.state(ctx) == 0 {
                continue;
            }
            let owner = b.owner(ctx) as u32;
            let kind = b.kind(ctx);
            if owner < 4 && kind != 9 && kind != 0xc && kind != 0x11 {
                let n = CLAN_COUNT_B.get(ctx, owner);
                CLAN_COUNT_B.set(ctx, owner, n.wrapping_add(1));
            }
            if b.state(ctx) == 3 {
                wreck::wreck(ctx, id as u16);
                continue;
            }
            ai::unit_events::state_changed_if_kind_1(ctx, 3, id as u16);
            kind_step::step(ctx, id);
            let centre = area::occupied_centre(ctx, id as u16);
            for plane in 0..4u32 {
                if b.owner(ctx) as u32 == plane {
                    continue;
                }
                if plane_bit10_clear(ctx, centre & 0xffff, plane as u8) & 0xff != 0 {
                    continue;
                }
                if area::footprint_plane_clear(ctx, id as u16, plane as u8) & 0xff != 0 {
                    area::clear_footprint_edges(ctx, id as u16, plane as u8);
                }
            }
            for plane in 0..4u32 {
                if b.owner(ctx) as u32 == plane {
                    continue;
                }
                let offset = id * Building::STRIDE;
                let index = plane + offset;
                // (its frame sits below the return address a real call pushes; its residue is placed from there)
                let revealed = {
                    ctx.call_residue(0, 0x4283b1);
                    area::ring_revealed(ctx, id as u16, plane as u8, offset, index, id, plane)
                } & 0xff
                    != 0;
                let watching = b.watch(ctx, plane) != 0;
                if revealed && !watching {
                    area::watch_footprint(ctx, id as u16, plane as u8, 1);
                    b.set_watch(ctx, plane, 1);
                } else if !revealed && watching {
                    area::watch_footprint(ctx, id as u16, plane as u8, 0);
                    b.set_watch(ctx, plane, 0);
                }
            }
        }
        BYTE_4DFB50.set(ctx, 0);
    });
}

/// The (dx, dy) offsets of the effect at the frames 1 to 32, for kind 0xb.
const OFFSETS_B: [(i16, i16); 32] = [
    (-11, 3),
    (-10, -2),
    (-9, -7),
    (-7, -11),
    (-2, -17),
    (2, -20),
    (9, -23),
    (17, -26),
    (24, -26),
    (32, -25),
    (38, -23),
    (45, -21),
    (50, -16),
    (53, -13),
    (58, -7),
    (58, -2),
    (59, 4),
    (59, 7),
    (58, 12),
    (54, 16),
    (49, 22),
    (44, 26),
    (38, 27),
    (31, 27),
    (25, 28),
    (18, 28),
    (10, 25),
    (5, 23),
    (0, 19),
    (-5, 16),
    (-8, 11),
    (-10, 8),
];
/// The same for kind 0xa.
const OFFSETS_A: [(i16, i16); 32] = [
    (-9, -15),
    (-9, -24),
    (-7, -29),
    (-3, -35),
    (1, -37),
    (7, -41),
    (13, -43),
    (17, -43),
    (23, -43),
    (30, -43),
    (36, -42),
    (43, -40),
    (46, -37),
    (52, -33),
    (54, -29),
    (56, -24),
    (56, -19),
    (56, -12),
    (55, -8),
    (51, -4),
    (47, 0),
    (41, 3),
    (35, 5),
    (30, 6),
    (25, 6),
    (18, 6),
    (13, 5),
    (7, 2),
    (2, 0),
    (-2, -3),
    (-5, -7),
    (-9, -13),
];

/// Guest `0x425100`: for a building of kind 0xa or 0xb at animation frame `frame` (1 to 32),
/// spawns an effect through `0x46e44c`: type 0x14 for kind 0xb, 0x15 for kind 0xa, at
/// `tile`, with `value` as its second register and the offset of the frame (the signed low words of
/// ESI and EDI when the frame is outside 1 to 32). The second stack word (the source) is passed on
/// to the effect; the last argument is a flag, set for kind 0xa when `units::kinds::class_10_11`
/// holds for the kind of unit in the first stack word (the target). Any other kind does nothing.
/// Pops its two stack words, which the original reads only when it uses them.
#[port(
    0x425100,
    abi = "eax=frame:u8, edx=kind:u8, ebx=tile:u16, ecx=value:u16, esi=esi:u32, edi=edi:u32",
    pop = 8,
    check = 0x5e0a_20ef,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn frame_effect(ctx: &mut Ctx, frame: u8, kind: u8, tile: u16, value: u16, esi: u32, edi: u32) {
    let sp = ctx.sp();
    spawn_frame_effect(ctx, frame, kind, tile, value, (esi, edi), |c| c.rd16(sp + 4), |c| c.rd16(sp + 8));
}

/// [`frame_effect`] for a Rust caller: `target` and `source` are the two stack words.
#[allow(clippy::too_many_arguments)]
pub fn frame_effect_args(
    ctx: &mut Ctx,
    frame: u8,
    kind: u8,
    tile: u16,
    value: u16,
    esi: u32,
    edi: u32,
    target: u16,
    source: u16,
) {
    spawn_frame_effect(ctx, frame, kind, tile, value, (esi, edi), |_| target, |_| source);
}

#[allow(clippy::too_many_arguments)]
fn spawn_frame_effect(
    ctx: &mut Ctx,
    frame: u8,
    kind: u8,
    tile: u16,
    value: u16,
    (esi, edi): (u32, u32),
    target: impl FnOnce(&Ctx) -> u16,
    source: impl FnOnce(&Ctx) -> u16,
) {
    let table = match kind {
        0xb => &OFFSETS_B,
        0xa => &OFFSETS_A,
        _ => return,
    };
    let (dx, dy) = match frame.wrapping_sub(1) {
        i @ 0..=0x1f => table[i as usize],
        _ => (edi as i16, esi as i16),
    };
    let (effect, flag) = if kind == 0xb {
        (0x14, 0)
    } else {
        let (k, _) = units::kind(ctx, target(ctx));
        (0x15, (units::kinds::class_10_11(ctx, k as u8) != 0) as u32)
    };
    let source = source(ctx);
    let regs = Regs { eax: effect, edx: tile as u32, ebx: value as u32, ecx: 3, ..Regs::default() };
    ctx.call(SPAWN_EFFECT, regs, &[source as u32, 0, dx as i32 as u32, dy as i32 as u32, flag]);
}
