//! Per-clan AI zones ([`AiZone`]: a square of tiles around a centre, linked to a squad), the word
//! slots of [`AiClanB`], the AI's own random generator and the search for a clan's building
//! near a tile.

use crate::buildings;
use crate::layout::ai::*;
use crate::layout::map::TILE_OCCUPANT_PTR;
use crate::port::{Ctx, Mem, port};

/// `tile` split as the original does with `idiv 256`: (x, y), each rounded toward zero.
pub(super) fn split(tile: i32) -> (i32, i32) {
    (tile.wrapping_rem(0x100), tile.wrapping_div(0x100))
}

/// Guest `0x486025`: stores `value` in the first free (0xffff) of `clan`'s eight
/// [`AiClanB::slots`]; nothing when all are taken.
#[port(0x486025, abi = "eax=clan:u32, edx=value:u16", check = 0x84bd_275d, clobbers = "eax, edx, eflags")]
pub fn add_slot(ctx: &mut Ctx, clan: u32, value: u16) {
    let r = AiClanB::at(clan);
    for i in 0..8 {
        if r.slots(ctx, i) == 0xffff {
            r.set_slots(ctx, i, value);
            return;
        }
    }
}

/// Guest `0x486065`: frees (0xffff) the first of `clan`'s [`AiClanB::slots`] that holds `value`
/// (compared in 32 bits, so a value above 0xffff never matches).
#[port(0x486065, abi = "eax=clan:u32, edx=value:u32", check = 0x84bd_275d, clobbers = "eax, edx, eflags")]
pub fn remove_slot(ctx: &mut Ctx, clan: u32, value: u32) {
    let r = AiClanB::at(clan);
    for i in 0..8 {
        if r.slots(ctx, i) as u32 == value {
            r.set_slots(ctx, i, 0xffff);
            return;
        }
    }
}

/// Guest `0x486ca7`: loads [`AiClanC::d0`] and [`AiClanC::d8`] of `clan` from entry `k` of
/// [`AI_ZONE_TABLE_A`] and [`AI_ZONE_TABLE_B`].
#[port(0x486ca7, abi = "eax=clan:u32, edx=k:i8", check = 0x8f8d_1cd8, clobbers = "eax, edx, eflags")]
pub fn set_params(ctx: &mut Ctx, clan: u32, k: i8) {
    let off = (k as i32 as u32).wrapping_mul(4);
    let a = ctx.rd32(AI_ZONE_TABLE_A.wrapping_add(off));
    let b = ctx.rd32(AI_ZONE_TABLE_B.wrapping_add(off));
    let r = AiClanC::at(clan);
    r.set_d0(ctx, a);
    r.set_d8(ctx, b);
}

/// Guest `0x487594`: the first of `clan`'s zones whose square (centre ± radius, both bounds
/// included) holds `tile`, or -1.
#[port(0x487594, abi = "eax=clan:u32, edx=tile:i32 -> eax", check = 0xc7cb_e52e, clobbers = "edx, eflags")]
pub fn zone_at(ctx: &mut Ctx, clan: u32, tile: i32) -> u32 {
    let (px, py) = split(tile);
    for i in 0..AI_ZONES {
        let z = ai_zone(clan, i);
        let c = z.tile(ctx) as i32;
        if c == -1 {
            continue;
        }
        let (x, y) = split(c);
        let r = z.radius(ctx) as i32;
        if px < x.wrapping_sub(r) || px > x.wrapping_add(r) {
            continue;
        }
        if y.wrapping_sub(r) > py || y.wrapping_add(r) < py {
            continue;
        }
        return i;
    }
    u32::MAX
}

/// Guest `0x487643`: the zone of `clan` centred on `tile`; else takes the first free one (radius
/// `radius`, linked to `squad`, which gets the zone's index in its `+0xc` unless `squad` is -1)
/// and returns it; -1 when all 16 are taken.
#[port(
    0x487643,
    abi = "eax=clan:u32, edx=tile:u32, ebx=radius:u16, ecx=squad:u32 -> eax",
    check = 0xcc6c_9b5c,
    clobbers = "edx, eflags"
)]
pub fn add_zone(ctx: &mut Ctx, clan: u32, tile: u32, radius: u16, squad: u32) -> u32 {
    for i in 0..AI_ZONES {
        if ai_zone(clan, i).tile(ctx) == tile {
            return i;
        }
    }
    for i in 0..AI_ZONES {
        let z = ai_zone(clan, i);
        let old = z.tile(ctx);
        if old != u32::MAX {
            continue;
        }
        z.set_w0e(ctx, 0);
        z.set_tile(ctx, tile);
        z.set_squad(ctx, squad);
        z.set_radius(ctx, radius);
        if squad == old {
            return i;
        }
        // The squad record's address; the original also skips a null one.
        let rec = (squad << 5).wrapping_add(crate::layout::ai::Squad::BASE);
        if rec != 0 {
            ctx.wr32(rec.wrapping_add(0xc), i);
        }
        return i;
    }
    u32::MAX
}

/// Guest `0x487a7b`: the first building (row by row from the top left) in the square of
/// `radius` around `tile`, clamped to the map, whose owner is `clan` or 200; 0xffff when none.
#[port(
    0x487a7b,
    frame = 0x1c,
    abi = "eax=clan:u32, edx=tile:i32, ebx=radius:i32 -> eax",
    check = 0x3396_c996,
    clobbers = "edx, ebx, eflags"
)]
pub fn building_near(ctx: &mut Ctx, clan: u32, tile: i32, radius: i32) -> u32 {
    let (x, y) = split(tile);
    let x0 = x.wrapping_sub(radius).max(0);
    let y0 = y.wrapping_sub(radius).max(0);
    let mut x1 = x.wrapping_add(radius);
    if x1 >= 0x100 {
        x1 = 0xff;
    }
    let mut y1 = y.wrapping_add(radius);
    if y1 >= 0x100 {
        y1 = 0xff;
    }
    let (end, mut row) = (y1 << 8, y0 << 8);
    while row <= end {
        let mut t = row.wrapping_add(x0) as u32;
        let mut cx = x0;
        while cx <= x1 {
            let a = TILE_OCCUPANT_PTR.get(ctx).wrapping_add((t as u16 as u32) * 2);
            let id = if ctx.rd8(a.wrapping_add(1)) & 0x80 != 0 { (ctx.rd16(a) & 0x7fe0) >> 5 } else { 0xffff };
            if id != 0xffff {
                let owner = buildings::owner(ctx, id).0 & 0xff;
                if owner == clan || owner == 200 {
                    return id as u32;
                }
            }
            t = t.wrapping_add(1);
            cx += 1;
        }
        row = row.wrapping_add(0x100);
    }
    0xffff
}

/// Guest `0x489728`: the AI's random generator (Park-Miller, 16807 mod 2^31-1 by Schrage's
/// method, on [`AI_RNG_SEED`]). `n > 0`: steps and returns the seed mod `n`. `n < 0`: seeds
/// with `-n` mod 2^31-1. `n == 0`: seeds from the host clock (`timeGetTime`). Both return 0.
#[port(0x489728, abi = "eax=n:i32 -> eax", check = 0x19d5_86d0, clobbers = "eflags")]
pub fn rand(ctx: &mut Ctx, n: i32) -> u32 {
    if n > 0 {
        let s = AI_RNG_SEED.get(ctx);
        let hi = (s / 0x1f31d).wrapping_mul(0xb14);
        let s = AI_RNG_SEED.get(ctx);
        let mut v = (s % 0x1f31d).wrapping_mul(0x41a7).wrapping_sub(hi);
        if v as i32 <= 0 {
            v = v.wrapping_add(0x7fff_ffff);
        }
        AI_RNG_SEED.set(ctx, v);
        return AI_RNG_SEED.get(ctx) % n as u32;
    }
    let seed = if n < 0 {
        n.wrapping_neg().wrapping_rem(0x7fff_ffff) as u32
    } else {
        ctx.host().win32.time_get_time() % 0x7fff_ffff
    };
    AI_RNG_SEED.set(ctx, seed);
    0
}

/// Guest `0x4897c8`: does nothing (an empty hook, no caller known).
#[port(0x4897c8, abi = "", check = 0x858e_5cf5, clobbers = "eflags")]
pub fn empty_hook(_ctx: &mut Ctx) {}
