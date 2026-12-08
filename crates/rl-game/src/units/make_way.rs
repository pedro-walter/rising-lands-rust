//! Moving a clan's own idle units out of the way (P3-023): of a building's exit tile, or of the
//! tiles ahead of a moving unit. Roles are inferred from the code and the callers.

use crate::layout::units::unit;
use crate::map::tiles;
use crate::port::{Ctx, port};
use crate::units::footprint::free_neighbour_by_mode;
use crate::units::ops::unit_on_tile_any;
use crate::units::orders::send_to;
use rl_mem::Global;

/// The unit the last make-way check found on the tile (`0xffff` none).
pub const WAY_UNIT: Global<u16> = Global::new(0x4e1a34);
/// The free tile the last make-way check sent that unit to (`0xffff` none).
pub const WAY_TILE: Global<u16> = Global::new(0x4e1a36);

/// Whether unit `found` (not `0xffff`) belongs to the owner of `slot` and stands still (its tile
/// is its +0x7e tile); if so, sends it to a free neighbour of `tile` when there is one.
fn move_aside(ctx: &mut Ctx, tile: u16, found: u16, slot: u16) -> bool {
    let f = unit(ctx, found as u32);
    if f.owner(ctx) != unit(ctx, slot as u32).owner(ctx) || f.tile(ctx) != f.tile_7e(ctx) {
        return false;
    }
    let to = free_neighbour_by_mode(ctx, tile, found) as u16;
    WAY_TILE.set(ctx, to);
    if to != 0xffff {
        send_to(ctx, found, to);
    }
    true
}

/// Guest `0x443470`: if a unit of the owner of `slot` stands idle on `tile`, sends it to a free
/// neighbour tile ([`clears_tile`]; no caller reads the answer it leaves in AL).
#[port(0x443470, frame = 0x10, abi = "eax=tile:u16, edx=slot:u16", check = 0xc8c4_0511, clobbers = "eax, edx, eflags")]
pub fn clear_tile(ctx: &mut Ctx, tile: u16, slot: u16) {
    clears_tile(ctx, tile, slot);
}

/// [`clear_tile`], with its answer: whether such a unit was found (whether or not it could move).
pub fn clears_tile(ctx: &mut Ctx, tile: u16, slot: u16) -> bool {
    let found = unit_on_tile_any(ctx, tile);
    WAY_UNIT.set(ctx, found);
    found != 0xffff && move_aside(ctx, tile, found, slot)
}

/// The direction codes 1-16 turn around: one step back from 1 is 16.
fn turn_back(dir: u8) -> u8 {
    if dir == 1 { 0x10 } else { dir.wrapping_sub(1) }
}

/// Guest `0x449176`: clears the way ahead of unit `slot`: the tiles one step from it in the
/// direction of its +0x7e tile, two codes to one side and two to the other ([`clear_tile`] on
/// each, for its own clan). Then clears +0x8b and sets +0x88. Returns 1 when any of the three
/// held such a unit.
#[port(0x449176, frame = 0x28, abi = "eax=slot:u16 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn clear_ahead(ctx: &mut Ctx, slot: u16) -> u32 {
    let u = unit(ctx, slot as u32);
    let mut any = false;
    let (from, to) = (u.tile(ctx), u.tile_7e(ctx));
    let mut dir = tiles::direction(ctx, from, to);
    for attempt in 0..3u8 {
        let t = tiles::step(ctx, u.tile(ctx) as u32, dir) as u16;
        if t != 0xffff {
            any |= clears_tile(ctx, t, slot);
        }
        dir = match attempt {
            0 => turn_back(turn_back(dir)),
            1 => (dir % 0x10 + 1) % 0x10 + 1,
            _ => dir,
        };
    }
    u.set_byte_8b(ctx, 0);
    u.set_byte_88(ctx, 1);
    any as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_FLAGS_PTR, TILE_OCCUPANT_PTR};
    use crate::layout::units::UNITS_PTR;
    use crate::port::Mem;
    use crate::port::testing::FlatBackend;

    fn put(ctx: &mut Ctx, slot: u32, owner: u8, tile: u16, to: u16) {
        let u = unit(ctx, slot);
        u.set_owner(ctx, owner);
        u.set_state(ctx, 7);
        u.set_tile(ctx, tile);
        u.set_tile_7c(ctx, tile);
        u.set_tile_7e(ctx, to);
        ctx.wr8(u.addr + 0x72, 1);
    }

    #[test]
    fn idle_units_of_the_clan_are_moved_off_the_way() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, 0x64_0000);
        TILE_OCCUPANT_PTR.set(&mut ctx, 0x70_0000);
        TILE_FLAGS_PTR.set(&mut ctx, 0x72_0000);
        MAP_WIDTH.set(&mut ctx, 0x40);
        MAP_HEIGHT.set(&mut ctx, 0x40);
        put(&mut ctx, 1, 0, 0x0505, 0x0505);
        put(&mut ctx, 2, 0, 0x0405, 0x0605);
        put(&mut ctx, 3, 1, 0x0909, 0x0909);
        assert!(!clears_tile(&mut ctx, 0x0909, 2));
        assert!(!clears_tile(&mut ctx, 0x2020, 2));
        assert_eq!(WAY_UNIT.get(&ctx), 0xffff);
        assert_eq!(clear_ahead(&mut ctx, 2), 1);
        assert_ne!(WAY_TILE.get(&ctx), 0xffff);
        assert_eq!(unit(&ctx, 1).tile_7e(&ctx), WAY_TILE.get(&ctx));
        assert_eq!((unit(&ctx, 2).byte_88(&ctx), unit(&ctx, 2).byte_8b(&ctx)), (1, 0));
        // Unit 1 is bound elsewhere now.
        clear_tile(&mut ctx, 0x0505, 2);
        assert_eq!(WAY_UNIT.get(&ctx), 1);
        assert!(!clears_tile(&mut ctx, 0x0505, 2));
    }

    #[test]
    fn turning_wraps_the_direction_codes() {
        assert_eq!((turn_back(1), turn_back(0x10), turn_back(0)), (0x10, 0xf, 0xff));
    }
}
