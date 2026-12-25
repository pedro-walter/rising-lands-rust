//! The table of moving records ([`crate::layout::projectiles`]): a straight walk to a target tile
//! and an animation counter. Roles are inferred from the ports and *unverified*.
//!
//! The table is owned by [`Projectiles`] (P6-30, `docs/BRIDGE.md`); [`Projectile`] is the index of a record.
//! The original passes the addresses of records to four functions: these ports (`.._at`) find the record,
//! Rust callers pass it.

use crate::bridge::{Part, Reader, Ref, Writer};
use crate::layout::projectiles::*;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::units::strike::strike_as;
use crate::{map, sections};

pub(crate) mod draw;
pub(crate) mod save;
pub(crate) mod update;

/// The table's field in the digest's list ([`crate::digest::table`]).
const RECORDS: &str = "projectiles.records";

/// The table of moving records.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Projectiles {
    /// [`PROJECTILE_COUNT`] of them; none while no mission is loaded.
    pub records: Vec<ProjectileRecord>,
    /// [`free_table`] has freed the block, and [`PROJECTILES_PTR`] still holds its address: a block found
    /// there is somebody else's.
    freed: bool,
}

impl Part for Projectiles {
    fn fields(&self) -> &'static [&'static str] {
        if self.freed { &[] } else { &[RECORDS] }
    }

    fn size(&self, _: &str) -> u32 {
        self.records.len() as u32 * Projectile::STRIDE
    }

    fn read(&mut self, _: &str, r: &mut Reader) {
        let n = r.len() / Projectile::STRIDE;
        self.records = (0..n).map(|i| ProjectileRecord::from_bytes(&r.bytes(i * Projectile::STRIDE))).collect();
    }

    fn write(&self, _: &str, w: &mut Writer) {
        for (at, r) in (0..).step_by(Projectile::STRIDE as usize).zip(&self.records) {
            w.bytes(at, &r.to_bytes());
        }
    }
}

impl rl_mem::Table<ProjectileRecord> for Ctx<'_> {
    fn record(&self, index: u32) -> &ProjectileRecord {
        &self.state().projectiles.records[index as usize]
    }

    fn record_mut(&mut self, index: u32) -> &mut ProjectileRecord {
        &mut self.state_mut().projectiles.records[index as usize]
    }
}

/// Every record of the table.
pub(crate) fn all() -> impl Iterator<Item = Projectile> {
    (0..PROJECTILE_COUNT).map(Projectile::at)
}

/// The record that the original has at the address `p`.
fn at_address(ctx: &mut Ctx, p: u32) -> Projectile {
    match ctx.reference(p, &[RECORDS]) {
        Ref::In(_, at) if at.is_multiple_of(Projectile::STRIDE) => Projectile::at(at / Projectile::STRIDE),
        _ => panic!("{p:#x} is not the address of a projectile"),
    }
}

/// Guest `0x46e00a`: sets byte +2 of all 100 records to 0.
#[port(0x46e00a, abi = "", check = 0x2a14_922e, clobbers = "eax, eflags")]
pub fn clear_active(ctx: &mut Ctx) {
    for r in all() {
        r.set_active(ctx, 0);
    }
}

/// Guest `0x46e049`: sets up the walk of the record at `p` from its position to the centre of its
/// target tile (a Bresenham line): the signed offset on each axis, the longer one as the number
/// of steps (+0x34), the step along it (+0x2c) and the diagonal step (+0x2a, +1 or -1 per x and
/// +-0x2000 per y), the error term and its two increments, and the position as `y * 0x2000 + x`.
/// A record with a speed byte (+0x23) also gets `0x3200 / steps` as its speed (0x3200 for no
/// steps) and its dword at +0x24 cleared.
#[port(0x46e049, abi = "eax=p:u32", check = 0x1062_8143, clobbers = "eax, eflags")]
pub fn start_walk_at(ctx: &mut Ctx, p: u32) {
    let r = at_address(ctx, p);
    start_walk(ctx, r);
}

/// [`start_walk_at`] for the record `r`.
pub fn start_walk(ctx: &mut Ctx, r: Projectile) {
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
pub fn step_walk_at(ctx: &mut Ctx, p: u32) {
    let r = at_address(ctx, p);
    step_walk(ctx, r);
}

/// [`step_walk_at`] for the record `r`.
pub fn step_walk(ctx: &mut Ctx, r: Projectile) {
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
    let r = Projectile::at(index as u32);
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

/// The strike of a shot on `tile` for its attacker, below the 8 bytes the original pushes around the
/// call. With fix C44 nobody learns from the kill when the unit that shot is gone.
fn strike_pushed(ctx: &mut Ctx, r: Projectile, tile: u16, kind: u8, weapon: u8, flag: u8) {
    let learns = !ctx.rules().has(Fix::C44) || r.shooter_gone(ctx) == 0;
    let by = (r.attacker(ctx), learns);
    ctx.with_stack(8, |ctx, _| strike_as(ctx, tile, kind, by, weapon, flag));
}

/// Fix C44, when a new unit takes `slot`: the shots in the air that the slot's former unit fired are
/// marked, so that the new one learns nothing from them.
pub(crate) fn forget_shooter(ctx: &mut Ctx, slot: u16) {
    if !ctx.rules().has(Fix::C44) {
        return;
    }
    for r in all() {
        // Other kinds of hit have a building or a clan there, or nobody.
        if r.active(ctx) != 0 && r.hit_kind(ctx) == 1 && r.attacker(ctx) == slot {
            r.set_shooter_gone(ctx, 1);
        }
    }
}

/// Guest `0x46e208`: launches record `index` as a `kind` from tile `source` (at the sub-tile
/// offset `(dx, dy)`, signed) to tile `target`, with the strike arguments `hit_kind`, `attacker`
/// and `variant` (the weapon) for its arrival and `has_speed`. The common fields are set first
/// (frame counter 0, +0x1a = 0xc, +0x1 and +0x2 = 1, the speed dword and word cleared), then per
/// kind: most moving kinds set their step fields and start the walk ([`start_walk`]); kinds 0xf
/// and 0x10 with a speed byte get 0x3200 in the dword at +0x24; kind 0x1a strikes the target at
/// once; kind 0x1c opens the sight of clan `attacker & 0xff` over the disc of section 0's radius
/// around the target (clearing the plane edges 2 tiles further). Kinds 6 to 8, 0xe, 0x12,
/// 0x13, 0x18, 0x19, 0x1b and from 0x1f (and 0) only get the common fields.
#[port(
    0x46e208,
    abi = "eax=index:u16, edx=kind:u8, ebx=source:u16, ecx=target:u16, stack0=hit_kind:u8, \
           stack1=attacker:u16, stack2=variant:u8, stack3=dx:u16, stack4=dy:u16, stack5=has_speed:u8",
    check = 0x685f_7c21,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
#[allow(clippy::too_many_arguments)]
pub fn launch(
    ctx: &mut Ctx,
    index: u16,
    kind: u8,
    source: u16,
    target: u16,
    hit_kind: u8,
    attacker: u16,
    variant: u8,
    dx: u16,
    dy: u16,
    has_speed: u8,
) {
    // The frame: 2 saved registers and a 4-byte local holding the kind.
    ctx.with_stack(0xc, |ctx, base| {
        ctx.wr8(base, kind);
        let r = Projectile::at(index as u32);
        r.set_kind(ctx, kind);
        r.set_source(ctx, source);
        r.set_target(ctx, target);
        r.set_has_speed(ctx, has_speed);
        r.set_x(ctx, ((source % 0x100) << 5).wrapping_add(dx));
        r.set_byte_1(ctx, 1);
        r.set_dword_24(ctx, 0);
        r.set_speed(ctx, 0);
        r.set_active(ctx, 1);
        r.set_frame(ctx, 0);
        r.set_byte_3(ctx, 0);
        r.set_word_1a(ctx, 0xc);
        r.set_y(ctx, ((source / 0x100) << 5).wrapping_add(dy));
        r.set_offset_x(ctx, dx);
        r.set_offset_y(ctx, dy);
        r.set_hit_kind(ctx, hit_kind);
        r.set_attacker(ctx, attacker);
        if ctx.rules().has(Fix::C44) {
            r.set_shooter_gone(ctx, 0);
        }
        r.set_variant(ctx, variant);
        r.set_byte_19(ctx, 0);
        r.set_word_1c(ctx, 0);
        // The original tests the walk-starting cases through a table on `kind - 1`.
        match kind.wrapping_sub(1) {
            0x0 => {
                r.set_byte_1(ctx, 0);
                r.set_byte_4(ctx, 0xf);
                r.set_byte_19(ctx, 1);
                start_walk(ctx, r);
                r.set_word_1c(ctx, 0xa);
            }
            0x1..=0x3 => {
                let v = match kind {
                    2 => 0xa,
                    3 => 8,
                    _ => 4,
                };
                r.set_byte_4(ctx, v);
                r.set_byte_19(ctx, 1);
                start_walk(ctx, r);
            }
            0x4 => {
                r.set_byte_19(ctx, 0);
                start_walk(ctx, r);
            }
            0x8 => {
                r.set_byte_1(ctx, 0);
                r.set_word_1a(ctx, 5);
                r.set_byte_4(ctx, 2);
                r.set_byte_19(ctx, 1);
                start_walk(ctx, r);
                r.set_word_1c(ctx, 5);
            }
            0x9..=0xb => {
                r.set_word_1a(ctx, 5);
                r.set_byte_4(ctx, 2);
                r.set_byte_19(ctx, 1);
                start_walk(ctx, r);
            }
            0xc => {
                r.set_word_1a(ctx, 5);
                r.set_byte_4(ctx, 2);
                r.set_byte_19(ctx, 0);
                start_walk(ctx, r);
            }
            0xe | 0xf => {
                if r.has_speed(ctx) != 0 {
                    r.set_dword_24(ctx, 0x3200);
                }
            }
            0x10 => {
                r.set_byte_1(ctx, 0);
                r.set_byte_4(ctx, 0xf);
                r.set_byte_19(ctx, 0);
                start_walk(ctx, r);
                r.set_word_1c(ctx, 0xa);
            }
            0x13..=0x16 => {
                r.set_byte_1(ctx, 0);
                r.set_byte_4(ctx, 0xf);
                r.set_byte_19(ctx, 0);
                start_walk(ctx, r);
                r.set_word_1c(ctx, 0xa);
                r.set_word_1a(ctx, 0x14);
            }
            0x19 => {
                let (tile, kind, weapon) = (r.target(ctx), r.hit_kind(ctx), r.variant(ctx));
                strike_pushed(ctx, r, tile, kind, weapon, 0);
            }
            0x1b => {
                let clan = attacker as u8;
                let rad = sections::radius(ctx, 0);
                let far = rad.wrapping_add(2) as u32;
                map::scan::clear_disc(ctx, target, far, clan);
                let rad = sections::radius(ctx, 0) as u32;
                map::scan::watch_disc(ctx, target, rad, clan);
            }
            0x1c | 0x1d => {
                r.set_byte_19(ctx, 0);
                start_walk(ctx, r);
                r.set_word_1a(ctx, 0x14);
            }
            _ => {}
        }
    });
}

/// The first record whose active byte (+2) is 0, or [`PROJECTILE_COUNT`] when all are taken.
fn first_free(ctx: &Ctx) -> u16 {
    (0..PROJECTILE_COUNT as u16).find(|&i| Projectile::at(i as u32).active(ctx) == 0).unwrap_or(PROJECTILE_COUNT as u16)
}

/// The arguments of [`spawn`] (and of [`launch`] but the index), as the original reads them.
#[derive(Clone, Copy)]
pub(crate) struct Launch {
    pub kind: u8,
    pub source: u16,
    pub target: u16,
    pub hit_kind: u8,
    pub attacker: u16,
    pub variant: u8,
    pub dx: u16,
    pub dy: u16,
    pub has_speed: u8,
}

impl Launch {
    /// A thing of `kind` sent from `source` to the target of `r`, with the strike arguments and
    /// speed byte of `r` and no sub-tile offset.
    fn from_record(ctx: &Ctx, r: Projectile, kind: u8, source: u16) -> Self {
        Launch {
            kind,
            source,
            target: r.target(ctx),
            hit_kind: r.hit_kind(ctx),
            attacker: r.attacker(ctx),
            variant: r.variant(ctx),
            dx: 0,
            dy: 0,
            has_speed: r.has_speed(ctx),
        }
    }
}

/// The original's inlined copy of [`spawn`]'s body: launches `a` into the first free record, if
/// there is one, with the six stack arguments pushed under the current frame.
fn spawn_here(ctx: &mut Ctx, a: Launch) {
    let index = first_free(ctx);
    if index as u32 == PROJECTILE_COUNT {
        return;
    }
    launch(ctx, index, a.kind, a.source, a.target, a.hit_kind, a.attacker, a.variant, a.dx, a.dy, a.has_speed);
}

/// Guest `0x46e44c`: launches a `kind` from `source` to `target` ([`launch`]) into the first
/// free record of the table; does nothing when all 100 are in use.
#[port(
    0x46e44c,
    abi = "eax=kind:u8, edx=source:u16, ebx=target:u16, ecx=hit_kind:u8, stack0=attacker:u16, \
           stack1=variant:u8, stack2=dx:u16, stack3=dy:u16, stack4=has_speed:u8",
    check = 0xc887_22b1,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    ctx: &mut Ctx,
    kind: u8,
    source: u16,
    target: u16,
    hit_kind: u8,
    attacker: u16,
    variant: u8,
    dx: u16,
    dy: u16,
    has_speed: u8,
) {
    // The frame: 2 saved registers and a 4-byte local holding the kind.
    ctx.with_stack(0xc, |ctx, base| {
        ctx.wr8(base, kind);
        spawn_here(ctx, Launch { kind, source, target, hit_kind, attacker, variant, dx, dy, has_speed });
    });
}

/// [`spawn`] with its five stack arguments (attacker, variant, x and y offsets, speed byte) as
/// words.
pub(crate) fn spawn_pushed(ctx: &mut Ctx, kind: u8, source: u16, target: u16, hit_kind: u8, stack: [u32; 5]) {
    let [attacker, variant, dx, dy, has_speed] = stack;
    spawn(ctx, kind, source, target, hit_kind, attacker as u16, variant as u8, dx as u16, dy as u16, has_speed as u8);
}

/// Guest `0x46fc0f`: one game tick of the whole table: the animation counter of all 100 records
/// ([`step_frame`]), then 30 rounds of: every active record whose byte at +1 is clear gets one
/// [`update`](update::update), then that byte is cleared in every record (so a record launched
/// during a round starts moving in the next one).
#[port(0x46fc0f, abi = "", check = 0x60a5_2691, clobbers = "eax, eflags")]
pub fn tick_all(ctx: &mut Ctx) {
    // The frame: 3 saved registers.
    ctx.with_stack(0xc, |ctx, _| {
        for i in 0..PROJECTILE_COUNT as u16 {
            step_frame(ctx, i);
        }
        for _ in 0..0x1e {
            for r in all() {
                if r.active(ctx) != 0 && r.byte_1(ctx) == 0 {
                    update::update(ctx, r);
                }
            }
            for r in all() {
                if r.byte_1(ctx) != 0 {
                    r.set_byte_1(ctx, 0);
                }
            }
        }
    });
}

/// The eight neighbours of a tile in the order the arrival strikes them, as `(dx, dy)`: a
/// neighbour off the 256 by 256 grid (x or y 0 going down, 0xff going up) is skipped.
const NEIGHBOURS: [(i8, i8); 8] = [(-1, 0), (1, 0), (-1, -1), (0, -1), (1, -1), (-1, 1), (0, 1), (1, 1)];

/// Strikes the neighbours of the target of `r` that are on the grid, each with flag 0 and the
/// kind and weapon `args` gives (the target and the record are read again for each).
fn strike_neighbours(ctx: &mut Ctx, r: Projectile, args: fn(&Ctx, Projectile) -> (u8, u8)) {
    for (dx, dy) in NEIGHBOURS {
        let t = r.target(ctx);
        let (x, y) = (t % 0x100, t / 0x100);
        let off_x = (dx < 0 && x == 0) || (dx > 0 && x == 0xff);
        let off_y = (dy < 0 && y == 0) || (dy > 0 && y == 0xff);
        if off_x || off_y {
            continue;
        }
        let tile = t.wrapping_add((dy as i16 as u16).wrapping_mul(0x100)).wrapping_add(dx as i16 as u16);
        let (kind, weapon) = args(ctx, r);
        strike_pushed(ctx, r, tile, kind, weapon, 0);
    }
}

/// Guest `0x46e5fe`: the arrival of the record at `p`: strikes its target tile with its hit
/// kind, attacker, weapon ([`Projectile::variant`]) and flag ([`Projectile::has_speed`]), then
/// for kinds 0x14 and 0x16 strikes the eight neighbours the same way (flag 0), and for kind 0x1d
/// strikes them as kind 4 with the record kind as the weapon. With fix C48 the target of a kind 0x1d is
/// struck with that weapon too, by which [`crate::units::hit::apply_hit`] knows a spell from the druid's blow.
#[port(0x46e5fe, abi = "eax=p:u32", check = 0xa427_929f, clobbers = "eax, eflags")]
pub fn arrive_at(ctx: &mut Ctx, p: u32) {
    let r = at_address(ctx, p);
    arrive_entered(ctx, r);
}

/// [`arrive_at`] for the record `r`, with the return address the original's call pushes.
pub fn arrive(ctx: &mut Ctx, r: Projectile) {
    ctx.push_call(4, |ctx, _| arrive_entered(ctx, r));
}

fn arrive_entered(ctx: &mut Ctx, r: Projectile) {
    // The frame: 4 saved registers.
    ctx.with_stack(0x8, |ctx, _| {
        let (tile, kind, mut weapon, flag) = (r.target(ctx), r.hit_kind(ctx), r.variant(ctx), r.has_speed(ctx));
        if r.kind(ctx) == 0x1d && ctx.rules().has(Fix::C48) {
            weapon = 0x1d;
        }
        strike_pushed(ctx, r, tile, kind, weapon, flag);
        match r.kind(ctx) {
            0x14 | 0x16 => strike_neighbours(ctx, r, |ctx, r| (r.hit_kind(ctx), r.variant(ctx))),
            0x1d => strike_neighbours(ctx, r, |ctx, r| (4, r.kind(ctx))),
            _ => {}
        }
    });
}

/// Guest `0x46fe9a`: the tile (`y << 8 | x`) that record `index` stands on: its x and y words
/// divided by 32.
#[port(0x46fe9a, abi = "eax=index:u16 -> eax", check = 0x73a9_6b0b, clobbers = "eflags")]
pub fn tile_of(ctx: &mut Ctx, index: u16) -> u32 {
    let r = Projectile::at(index as u32);
    (r.x(ctx) as u32 >> 5) + ((r.y(ctx) as u32 >> 5) << 8)
}

#[cfg(test)]
mod tests;

/// Guest `0x46dfa0`: allocates the table of 100 moving records (0x15e0 bytes) into [`PROJECTILES_PTR`].
#[port(0x46dfa0, abi = "", check = 0x1185_1286, clobbers = "eax, eflags")]
pub fn alloc_table(ctx: &mut Ctx) {
    ctx.state_mut().projectiles.own_mut().freed = false;
    ctx.with_memory(|ctx| {
        let p = crate::memory::alloc_locked(ctx, 0x15e0);
        PROJECTILES_PTR.set(ctx, p);
    });
}

/// Guest `0x46dfb0`: frees the table of moving records ([`PROJECTILES_PTR`]).
#[port(0x46dfb0, abi = "", check = 0x2120_1fef, clobbers = "eax, eflags")]
pub fn free_table(ctx: &mut Ctx) {
    // The records go back first: the next user of the block may find them there.
    ctx.with_memory(|ctx| {
        let p = PROJECTILES_PTR.get(ctx);
        // A jump: no return address of its own.
        crate::memory::__port_entry_free_locked(ctx, p);
    });
    ctx.state_mut().projectiles.own_mut().freed = true;
}
