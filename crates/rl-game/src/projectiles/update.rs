//! The per-tick update of one moving record (`0x46eaf8`): waiting kinds end on a frame count,
//! moving kinds walk and, on arrival, strike and throw debris (kinds 6 to 8) around.

use super::{Launch, arrive, spawn_here, step_walk, strike_pushed};
use crate::layout::projectiles::Projectile;
use crate::layout::video::SHAKE_AMOUNT;
use crate::map::{claim_tile, scan::unwatch_disc};
use crate::misc::util::dist_sq;
use crate::port::{Ctx, port};
use crate::{rng, sections};

/// The debris kind a draw of the RNG gives: 6, 7 or 8.
fn debris_kind(ctx: &mut Ctx) -> u8 {
    6 + (ctx.direct(rng::rand) % 3) as u8
}

/// The 3 by 3 block of tiles around `tile`, cut at the grid edges: its first tile's x and y and
/// its width and height.
fn block_3x3(tile: u16) -> (u32, u32, u32, u32) {
    let (x, y) = (tile as u32 % 0x100, tile as u32 / 0x100);
    let (mut w, mut h) = (3, 3);
    let x0 = if x == 0 {
        w = 2;
        0
    } else {
        x - 1
    };
    let y0 = if y == 0 {
        h = 2;
        0
    } else {
        y - 1
    };
    if x == 0xff {
        w -= 1;
    }
    if y == 0xff {
        h -= 1;
    }
    (x0, y0, w, h)
}

/// Guest `0x46eaf8`: one tick of the record at `p`, by kind:
/// * 1 to 5, 9 to 0xd, 0x11, 0x14 to 0x17, and 0x1d and 0x1e once the frame counter reaches 0xc:
///   moving. The byte at +3 counts the ticks; when +0x19 is set and the count reaches +4, the
///   next kind (`kind + 1`) is launched along the same path and +0x19 cleared. With steps left the
///   walk advances ([`step_walk`]) and a record with a speed byte adds its speed to +0x24; else
///   the record arrives (below) and is freed.
/// * 6 to 8, 0x12, 0x13 and 0x22 (debris): at frame 0x20 the record is freed and its target
///   tile claimed with a random value 0x38 to 0x3d ([`claim_tile`]).
/// * 0xe to 0x10 end at frame 0x10, 0x1a and 0x1b at frame 8, 0x1f and 0x20 at frame 0x20;
///   0x18 strikes ([`arrive`]) at frame 0x20, 0x19 strikes and claims its tile.
/// * 0x1c (a sight disc): when the frame counter equals section 0's duration, the clan in the
///   attacker's low byte stops watching the disc of section 0's radius around the target.
/// * 0x21: at frame 0x14, every other time the target moves to a random tile of the 3 by 3 block
///   around it; a piece of debris flies from there to the old target, then the record strikes.
///
/// On arrival: kinds 9, 0x11, 0x15 and 0x17 to 0x19 strike; kind 1 strikes and throws one piece
/// of debris onto its target; kinds 0x14, 0x16 and 0x1d strike and throw debris from each tile
/// of the 3 by 3 block (the original steps between rows by 256 minus the block's height, not its
/// width, so an edge block is skewed); kind 0x1e shakes the screen and strikes (kind 4, the record
/// kind as weapon) every tile within a squared distance of 0x31 in the 15 by 15 square around the
/// target, each throwing a piece of debris. Other kinds just end.
#[port(0x46eaf8, abi = "eax=p:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn update(ctx: &mut Ctx, p: u32) {
    // The frame: 6 saved registers and 0x1c4 bytes of locals.
    ctx.with_stack(0x1dc, |ctx, _| {
        let r = Projectile::from_addr(p);
        match r.kind(ctx) {
            0 => {}
            1..=5 | 9..=0xd | 0x11 | 0x14..=0x17 => advance(ctx, r),
            6..=8 | 0x12 | 0x13 | 0x22 => settle(ctx, r),
            0xe..=0x10 => end_at(ctx, r, 0x10),
            0x18 => {
                if r.frame(ctx) == 0x20 {
                    ctx.direct(|ctx| arrive(ctx, p));
                    r.set_active(ctx, 0);
                }
            }
            0x19 => {
                if r.frame(ctx) == 0x20 {
                    ctx.direct(|ctx| arrive(ctx, p));
                    claim_random(ctx, r);
                    r.set_active(ctx, 0);
                }
            }
            0x1a | 0x1b => end_at(ctx, r, 8),
            0x1c => {
                let frame = r.frame(ctx) as u16;
                if frame == ctx.direct(|ctx| sections::duration(ctx, 0)) {
                    let radius = ctx.direct(|ctx| sections::radius(ctx, 0)) as u32;
                    let (target, clan) = (r.target(ctx), r.attacker(ctx) as u8);
                    ctx.direct(|ctx| unwatch_disc(ctx, target, radius, clan));
                    r.set_active(ctx, 0);
                }
            }
            0x1d | 0x1e if r.frame(ctx) >= 0xc => advance(ctx, r),
            0x1f | 0x20 => end_at(ctx, r, 0x20),
            0x21 if r.frame(ctx) == 0x14 => scatter(ctx, r),
            _ => {}
        }
    });
}

/// Frees the record when its frame counter is `frame`.
fn end_at(ctx: &mut Ctx, r: Projectile, frame: u8) {
    if r.frame(ctx) == frame {
        r.set_active(ctx, 0);
    }
}

/// Claims the target tile of `r` with a random value from 0x38 to 0x3d.
fn claim_random(ctx: &mut Ctx, r: Projectile) {
    let v = (ctx.direct(rng::rand) % 6 + 0x38) as u8;
    let t = r.target(ctx);
    ctx.direct(|ctx| claim_tile(ctx, t, v));
}

/// Debris: at frame 0x20 the record is freed and its target claimed.
fn settle(ctx: &mut Ctx, r: Projectile) {
    if r.frame(ctx) == 0x20 {
        r.set_active(ctx, 0);
        claim_random(ctx, r);
    }
}

/// Kind 0x21 at frame 0x14: on an even draw the target moves to a random tile of the block
/// around it (rows drawn first, then columns); debris flies from the new target to the old one,
/// then the record arrives at the new one and is freed.
fn scatter(ctx: &mut Ctx, r: Projectile) {
    let mut tile = r.target(ctx);
    if ctx.direct(rng::rand) & 1 == 0 {
        let (x0, y0, w, h) = block_3x3(tile);
        let dy = ctx.direct(rng::rand) % h;
        let dx = ctx.direct(rng::rand) % w;
        tile = (((y0 + dy) << 8) + x0 + dx) as u16;
    }
    let kind = debris_kind(ctx);
    let a = Launch::from_record(ctx, r, kind, tile);
    spawn_here(ctx, a);
    r.set_target(ctx, tile);
    ctx.direct(|ctx| arrive(ctx, r.addr));
    r.set_active(ctx, 0);
}

/// A moving kind's tick (see [`update`]).
fn advance(ctx: &mut Ctx, r: Projectile) {
    let count = r.byte_3(ctx).wrapping_add(1);
    r.set_byte_3(ctx, count);
    if r.byte_19(ctx) != 0 && count == r.byte_4(ctx) {
        let a = Launch {
            kind: r.kind(ctx).wrapping_add(1),
            source: r.source(ctx),
            target: r.target(ctx),
            hit_kind: r.hit_kind(ctx),
            attacker: r.attacker(ctx),
            variant: r.variant(ctx),
            dx: r.offset_x(ctx),
            dy: r.offset_y(ctx),
            has_speed: r.has_speed(ctx),
        };
        spawn_here(ctx, a);
        r.set_byte_19(ctx, 0);
    }
    if r.steps(ctx) != 0 {
        ctx.direct(|ctx| step_walk(ctx, r.addr));
        if r.has_speed(ctx) != 0 {
            r.set_dword_24(ctx, r.dword_24(ctx).wrapping_add(r.speed(ctx) as u16 as u32));
        }
        return;
    }
    match r.kind(ctx) {
        1 => {
            ctx.direct(|ctx| arrive(ctx, r.addr));
            let kind = debris_kind(ctx);
            let a = Launch::from_record(ctx, r, kind, r.target(ctx));
            spawn_here(ctx, a);
        }
        9 | 0x11 | 0x15 | 0x17..=0x19 => ctx.direct(|ctx| arrive(ctx, r.addr)),
        0x14 | 0x16 | 0x1d => {
            ctx.direct(|ctx| arrive(ctx, r.addr));
            shower(ctx, r);
        }
        0x1e => explode(ctx, r),
        _ => {}
    }
    r.set_active(ctx, 0);
}

/// Debris from every tile of the block around the target of `r` to the target.
fn shower(ctx: &mut Ctx, r: Projectile) {
    let (x0, y0, w, h) = block_3x3(r.target(ctx));
    // The original's row step uses the height (see `update`).
    let row_step = 0x100u32.wrapping_sub(h);
    let mut tile = x0.wrapping_add(y0 << 8);
    for _ in 0..h {
        for _ in 0..w {
            let kind = debris_kind(ctx);
            let a = Launch::from_record(ctx, r, kind, tile as u16);
            spawn_here(ctx, a);
            tile = tile.wrapping_add(1);
        }
        tile = tile.wrapping_add(row_step);
    }
}

/// Kind 0x1e on arrival: shakes the screen, then strikes every tile of the grid within a squared
/// distance of 0x31 of the target in the 15 by 15 square around it, row by row, each followed by
/// a piece of debris from that tile to the target.
fn explode(ctx: &mut Ctx, r: Projectile) {
    SHAKE_AMOUNT.set(ctx, 0xf);
    let t = r.target(ctx) as u32;
    let (x, y) = (t % 0x100, t / 0x100);
    let (x0, w) = if x > 7 { (x - 7, 0xf) } else { (0, 8 + x) };
    let (y0, h) = if y > 7 { (y - 7, 0xf) } else { (0, 8 + y) };
    let row_step = 0x100u32.wrapping_sub(w);
    let mut tile = (y0 << 8).wrapping_add(x0);
    for cy in y0..y0 + h {
        if cy < 0x100 {
            for cx in x0..x0 + w {
                if cx < 0x100 && dist_sq(ctx, x as u16, y as u16, cx as u16, cy as u16) as u16 <= 0x31 {
                    let (weapon, attacker) = (r.kind(ctx), r.attacker(ctx));
                    strike_pushed(ctx, tile as u16, 4, attacker, weapon, 0);
                    let kind = debris_kind(ctx);
                    let a = Launch::from_record(ctx, r, kind, tile as u16);
                    spawn_here(ctx, a);
                }
                tile = tile.wrapping_add(1);
            }
        }
        tile = tile.wrapping_add(row_step);
    }
}

#[cfg(test)]
mod tests {
    use super::block_3x3;

    #[test]
    fn block_is_cut_at_the_grid_edges() {
        assert_eq!(block_3x3(0x0505), (4, 4, 3, 3));
        assert_eq!(block_3x3(0x0000), (0, 0, 2, 2));
        assert_eq!(block_3x3(0xffff), (0xfe, 0xfe, 2, 2));
        assert_eq!(block_3x3(0x00ff), (0xfe, 0, 2, 2));
        assert_eq!(block_3x3(0xff00), (0, 0xfe, 2, 2));
    }
}
