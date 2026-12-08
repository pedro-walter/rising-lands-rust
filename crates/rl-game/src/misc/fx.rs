//! The scattered-point effect (P3-005): 120 points with a position and a phase, started at random
//! and drifted every frame. Roles are inferred from the ports; the effect itself is *unverified*.

use crate::layout::map::VIEW_X;
use crate::layout::sprites::{POINT_COUNT, POINT_DRIFT, POINTS};
use crate::port::{Ctx, Mem, port};

/// Guest `0x45abd0`: gives each of the 120 points a random x below 0x1fe, y below 0x1be and phase
/// 0-3 (three random draws per point, in that order).
#[port(0x45abd0, frame = 0x10, abi = "", check = 0x43d3_1da2, clobbers = "eax, eflags")]
pub fn init_points(ctx: &mut Ctx) {
    for i in 0..POINT_COUNT {
        let e = POINTS + i * 6;
        let x = crate::rng::rand(ctx) % 0x1fe;
        ctx.wr16(e, x as u16);
        let y = crate::rng::rand(ctx) % 0x1be;
        ctx.wr16(e + 2, y as u16);
        let p = crate::rng::rand(ctx);
        ctx.wr8(e + 4, (p & 3) as u8);
    }
}

/// Guest `0x45ac31`: drifts the points by the drift record ([`POINT_DRIFT`]: mode byte, two signed
/// words A and B). Mode 2 shifts y by B times a per-40-points factor and x by A, less the view
/// scroll; mode 1 moves y by 0x14, x by 0x14 over 5 minus the strength byte (toward A's sign) and
/// steps the phase. Remainders are signed, as the original's `idiv`. Other modes do nothing.
#[port(0x45ac31, abi = "", check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn drift_points(ctx: &mut Ctx) {
    let a = ctx.rd16(POINT_DRIFT + 2) as i16 as i32;
    let low = ctx.rd8(POINT_DRIFT + 2);
    let strength = if a < 0 { low.wrapping_neg() } else { low };
    match ctx.rd8(POINT_DRIFT) {
        2 => {
            let b = ctx.rd16(POINT_DRIFT + 4) as i16 as i32;
            for i in 0..POINT_COUNT {
                let e = POINTS + i * 6;
                let y = ctx.rd16(e + 2) as i16 as i32;
                let ny = b.wrapping_mul((i / 40 + 1) as i32).wrapping_add(y) % 0x1be;
                ctx.wr16(e + 2, ny as u16);
                let x = ctx.rd16(e) as i16 as i32;
                let nx =
                    a.wrapping_add(x).wrapping_add(0x11ee).wrapping_sub(((VIEW_X.get(ctx) as u32) << 5) as i32) % 0x1fe;
                ctx.wr16(e, nx as u16);
            }
        }
        1 => {
            for i in 0..POINT_COUNT {
                let e = POINTS + i * 6;
                let y = ctx.rd16(e + 2) as i16 as i32;
                ctx.wr16(e + 2, ((y + 0x14) % 0x1be) as u16);
                let a = ctx.rd16(POINT_DRIFT + 2) as i16 as i32;
                if a != 0 {
                    let q = 0x14 / (5 - strength as i32);
                    let x = ctx.rd16(e) as i16 as i32;
                    let v = if a > 0 { q + x } else { x - q };
                    ctx.wr16(e, ((v + 0x1fe) % 0x1fe) as u16);
                }
                let ph = ctx.rd8(e + 4) as u32;
                ctx.wr8(e + 4, ((ph + 1) % 4) as u8);
            }
        }
        _ => {}
    }
}
