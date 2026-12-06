//! The table of moving records ([`crate::layout::projectiles`]): a straight walk to a target tile
//! and an animation counter. Roles are inferred from the ports and *unverified*.

use crate::layout::projectiles::*;
use crate::port::{Ctx, Mem, port};

pub(crate) mod draw;
pub(crate) mod save;

/// The record `index` of the table (not range-checked).
fn record(ctx: &Ctx, index: u32) -> Projectile {
    Projectile::from_addr(PROJECTILES_PTR.get(ctx).wrapping_add(index.wrapping_mul(Projectile::STRIDE)))
}

/// Guest `0x46e00a`: sets byte +2 of all 100 records to 0.
#[port(0x46e00a, abi = "", check = 0x2a14_922e, clobbers = "eax, eflags")]
pub fn clear_active(ctx: &mut Ctx) {
    for i in 0..PROJECTILE_COUNT {
        record(ctx, i).set_active(ctx, 0);
    }
}

/// Guest `0x46e049`: sets up the walk of the record at `p` from its position to the centre of its
/// target tile (a Bresenham line): the signed offset on each axis, the longer one as the number
/// of steps (+0x34), the step along it (+0x2c) and the diagonal step (+0x2a, +1 or -1 per x and
/// +-0x2000 per y), the error term and its two increments, and the position as `y * 0x2000 + x`.
/// A record with a speed byte (+0x23) also gets `0x3200 / steps` as its speed (0x3200 for no
/// steps) and its dword at +0x24 cleared.
#[port(0x46e049, abi = "eax=p:u32", check = 0x1062_8143, clobbers = "eax, eflags")]
pub fn start_walk(ctx: &mut Ctx, p: u32) {
    let r = Projectile::from_addr(p);
    let (x, y) = (r.x(ctx), r.y(ctx));
    let tile = r.target(ctx);
    let target_x = (tile & 0xff).wrapping_mul(0x20).wrapping_add(0x10);
    let target_y = (tile >> 8).wrapping_mul(0x20).wrapping_add(0x10);
    let (mut dx, mut dy) = (target_x.wrapping_sub(x) as i16, target_y.wrapping_sub(y) as i16);
    let (mut x_dir, mut y_dir) = (1i32, 0x2000i32);
    if dx < 0 {
        dx = dx.wrapping_neg();
        x_dir = -1;
    }
    if dy < 0 {
        dy = dy.wrapping_neg();
        y_dir = -0x2000;
    }
    // The major axis is the longer one (y on a tie); the step along it is a single axis step.
    let (major, minor, step) = if dx > dy { (dx, dy, x_dir) } else { (dy, dx, y_dir) };
    let minor2 = (minor as i32).wrapping_mul(2);
    let major2 = (major as i32).wrapping_mul(2);
    r.set_steps(ctx, major as u16);
    r.set_step_straight(ctx, step as u16);
    r.set_error_straight(ctx, minor2 as u16);
    r.set_step_diag(ctx, (x_dir + y_dir) as u16);
    r.set_error_diag(ctx, minor2.wrapping_sub(major2) as u16);
    r.set_pos(ctx, ((y as i16 as i32) << 13).wrapping_add(x as i16 as i32) as u32);
    r.set_error(ctx, minor2.wrapping_sub(major as i32) as u16);
    if r.has_speed(ctx) != 0 {
        r.set_speed(ctx, if major == 0 { 0x3200 } else { (0x3200 / major as i32) as i16 });
        r.set_dword_24(ctx, 0);
    }
}

/// Guest `0x46e4ca`: advances the walk of the record at `p` by one step, when it has steps left:
/// the position moves by the diagonal step when the error term is not negative (and the error
/// grows by its diagonal increment), else by the straight step (and the error by the straight
/// increment). The x and y words are re-derived from the position and the steps left drop by 1.
/// The steps are read as the high words of the unaligned dwords the original uses.
#[port(0x46e4ca, abi = "eax=p:u32", check = 0x378a_0c52, clobbers = "eflags")]
pub fn step_walk(ctx: &mut Ctx, p: u32) {
    let r = Projectile::from_addr(p);
    if r.steps(ctx) == 0 {
        return;
    }
    // The dwords at +0x2c, +0x2a and +0x28, arithmetic-shifted by 16, are the words at +0x2e,
    // +0x2c and +0x2a.
    let pos = r.pos(ctx);
    let (pos, add) = if (r.error(ctx) as i16) < 0 {
        (pos.wrapping_add(r.step_straight(ctx) as i16 as i32 as u32), r.error_straight(ctx))
    } else {
        (pos.wrapping_add(r.step_diag(ctx) as i16 as i32 as u32), r.error_diag(ctx))
    };
    r.set_pos(ctx, pos);
    r.set_error(ctx, r.error(ctx).wrapping_add(add));
    r.set_x(ctx, (r.pos(ctx) as u16) & 0x1fff);
    r.set_steps(ctx, r.steps(ctx).wrapping_sub(1));
    r.set_y(ctx, (r.pos(ctx) >> 13) as u16);
}

/// Guest `0x46e52c`: steps the animation counter (+0x18) of record `index` by its kind: nothing
/// for kinds 0 and 9-13, +1 for 6-8, 14-16, 18-19, 24-28, 31-34, the tick count added modulo 4
/// for 1-5 and 17, modulo 8 for 20-23, and for 29 and 30 a count to 12 then modulo 20 (back to
/// 12 on 0). Other kinds are left alone.
#[port(0x46e52c, abi = "eax=index:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn step_frame(ctx: &mut Ctx, index: u16) {
    let r = record(ctx, index as u32);
    // Only the bytes the original reads: the frame and the low byte of the tick count when used.
    let tick = |ctx: &Ctx| ctx.rd8(crate::layout::TICK_COUNTER.addr);
    match r.kind(ctx) {
        0 | 9..=13 => {}
        1..=5 | 17 => r.set_frame(ctx, r.frame(ctx).wrapping_add(tick(ctx)) & 3),
        20..=23 => r.set_frame(ctx, r.frame(ctx).wrapping_add(tick(ctx)) & 7),
        29 | 30 => {
            let frame = r.frame(ctx);
            if frame < 12 {
                r.set_frame(ctx, frame + 1);
            } else {
                let next = (frame as u32 + 1) % 20;
                r.set_frame(ctx, if next == 0 { 12 } else { next as u8 });
            }
        }
        6..=8 | 14..=16 | 18 | 19 | 24..=28 | 31..=34 => r.set_frame(ctx, r.frame(ctx).wrapping_add(1)),
        _ => {}
    }
}

/// Guest `0x46fe9a`: the tile (`y << 8 | x`) that record `index` stands on: its x and y words
/// divided by 32.
#[port(0x46fe9a, abi = "eax=index:u16 -> eax", check = 0x73a9_6b0b, clobbers = "eflags")]
pub fn tile_of(ctx: &mut Ctx, index: u16) -> u32 {
    let r = record(ctx, index as u32);
    (r.x(ctx) as u32 >> 5) + ((r.y(ctx) as u32 >> 5) << 8)
}

#[cfg(test)]
mod tests;

/// Guest `0x46dfa0`: allocates the table of 100 moving records (0x15e0 bytes) into [`PROJECTILES_PTR`].
#[port(0x46dfa0, abi = "", check = 0x1185_1286, clobbers = "eax, eflags")]
pub fn alloc_table(ctx: &mut Ctx) {
    let p = crate::memory::alloc_locked(ctx, 0x15e0);
    PROJECTILES_PTR.set(ctx, p);
}

/// Guest `0x46dfb0`: frees the table of moving records ([`PROJECTILES_PTR`]).
#[port(0x46dfb0, abi = "", check = 0x2120_1fef, clobbers = "eax, eflags")]
pub fn free_table(ctx: &mut Ctx) {
    let p = PROJECTILES_PTR.get(ctx);
    crate::memory::free_locked(ctx, p);
}
