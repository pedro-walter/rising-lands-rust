use super::*;
use crate::layout::units::Unit;
use crate::units::test_world::*;

const SLOT: u16 = 1;
const MATE: u16 = 2;
const SOLDIER: u8 = 0;
const FAR: u16 = 0x3030;
const LIST: u32 = 0x6f_0000;
const COUNT: u32 = 0x6e_0000;

/// The selected unit stands at `tile` and looks for ground that is free for a walker (mask 1)
/// that takes `footprint` tiles.
fn walker(ctx: &mut Ctx, tile: u16, footprint: u8) -> Unit {
    let u = put(ctx, SLOT, HUMAN, SOLDIER, tile);
    SELECTED_UNIT.set(ctx, SLOT);
    PATH_MASK.set(ctx, 1);
    PATH_FOOTPRINT.set(ctx, footprint);
    u
}

#[test]
fn the_facing_follows_the_signs_of_the_distance() {
    let mut b = world();
    let ctx = b.ctx();
    for (i, (dx, dy)) in DIRECTIONS.into_iter().enumerate() {
        for far in [1, 5] {
            // Not only the exact diagonals: 1 across and 5 down is still "down and across".
            let to = 0x1010 + dx * far + dy * 0x100;
            assert_eq!(facing_towards(&ctx, 0x1010, to as u32), 2 * i as u8 + 1, "({dx}, {dy}) times {far}");
        }
    }
    assert_eq!(facing_towards(&ctx, 0x1010, 0x1010), 5, "nowhere to go counts as up");
    // Only the low words are tiles.
    assert_eq!(facing_towards(&ctx, 0x7777_1010, 0x1111_1011), 9);
}

#[test]
fn a_step_off_the_map_gives_ffff() {
    let mut b = world();
    let ctx = b.ctx();
    for (i, (dx, dy)) in DIRECTIONS.into_iter().enumerate() {
        let facing = 2 * i as u8 + 1;
        assert_eq!(step(&ctx, 0x1010, facing), (0x1010 + dx + dy * 0x100) as u32);
        // The corners of the 64 by 64 map.
        for (x, y) in [(0, 0), (63, 0), (0, 63), (63, 63)] {
            let (nx, ny) = (x + dx, y + dy);
            let inside = (0..64).contains(&nx) && (0..64).contains(&ny);
            let want = if inside { (ny << 8 | nx) as u32 } else { 0xffff };
            assert_eq!(step(&ctx, (y << 8 | x) as u32, facing), want, "({x}, {y}) facing {facing}");
        }
    }
}

#[test]
fn a_tile_blocks_by_its_flags_under_the_mask() {
    let mut b = world();
    let mut ctx = b.ctx();
    walker(&mut ctx, FAR, 1);
    assert!(can_stand(&mut ctx, 0x1010, 9));
    crate::map::tiles::tile_flags_set(&mut ctx, 0x1010, 2);
    assert!(can_stand(&mut ctx, 0x1010, 9), "a flyer above does not matter on the ground");
    PATH_MASK.set(&mut ctx, 2);
    assert!(!can_stand(&mut ctx, 0x1010, 9));
}

#[test]
fn a_gate_blocks_walkers_whatever_its_flags_say() {
    let mut b = world();
    let mut ctx = b.ctx();
    walker(&mut ctx, FAR, 1);
    set_class(&mut ctx, 0x1010, 0xfd, 0);
    assert!(!can_stand(&mut ctx, 0x1010, 9));
    // And never a flyer.
    PATH_MASK.set(&mut ctx, 2);
    crate::map::tiles::tile_flags_set(&mut ctx, 0x1010, 2);
    assert!(can_stand(&mut ctx, 0x1010, 9));
}

#[test]
fn a_large_unit_needs_the_tiles_to_the_left_and_above_too() {
    let mut b = world();
    let mut ctx = b.ctx();
    for footprint in [2, 3] {
        walker(&mut ctx, FAR, footprint);
        for blocked in [0x1010, 0x100f, 0x0f10, 0x0f0f] {
            block(&mut ctx, blocked);
            assert!(!can_stand(&mut ctx, 0x1010, 9), "{blocked:#x}");
            crate::map::tiles::tile_flags_clear(&mut ctx, blocked as u32, 1);
        }
        for free in [0x1110, 0x1011, 0x1111, 0x0e10] {
            block(&mut ctx, free);
        }
        assert!(can_stand(&mut ctx, 0x1010, 9));
        // No room at the left and top edges.
        assert!(!can_stand(&mut ctx, 0x1000, 9));
        assert!(!can_stand(&mut ctx, 0x0010, 9));
    }
    // One tile is all a small unit takes; other footprints are not checked at all.
    walker(&mut ctx, FAR, 1);
    block(&mut ctx, 0x100f);
    assert!(can_stand(&mut ctx, 0x1010, 9));
    assert!(can_stand(&mut ctx, 0x1000, 9));
    block(&mut ctx, 0x1010);
    for (footprint, free) in [(0, true), (1, false), (4, true)] {
        PATH_FOOTPRINT.set(&mut ctx, footprint);
        assert_eq!(can_stand(&mut ctx, 0x1010, 9), free, "footprint {footprint}");
    }
}

#[test]
fn a_unit_does_not_block_itself() {
    let mut b = world();
    let mut ctx = b.ctx();
    block(&mut ctx, 0x1010);
    // (its mode byte, the mask, its state, whether its own tile is let through)
    for (mode, mask, state, free) in
        [(0, 1, 7, true), (0x32, 1, 7, false), (1, 1, 7, true), (0, 1, 0xe, false), (0x32, 1, 0xe, false)]
    {
        let u = walker(&mut ctx, 0x1010, 1);
        u.set_mode(&mut ctx, mode);
        u.set_state(&mut ctx, state);
        PATH_MASK.set(&mut ctx, mask);
        assert_eq!(can_stand(&mut ctx, 0x1010, 9), free, "mode {mode:#x} mask {mask} state {state}");
    }
    // In the air.
    crate::map::tiles::tile_flags_set(&mut ctx, 0x1010, 2);
    for (mode, free) in [(0, false), (0x32, true)] {
        let u = walker(&mut ctx, 0x1010, 1);
        u.set_mode(&mut ctx, mode);
        PATH_MASK.set(&mut ctx, 2);
        assert_eq!(can_stand(&mut ctx, 0x1010, 9), free, "mode {mode:#x} in the air");
    }
    walker(&mut ctx, 0x1011, 1);
    assert!(!can_stand(&mut ctx, 0x1010, 9), "a small unit next to the tile does not cover it");
}

#[test]
fn a_large_unit_does_not_block_itself_with_any_of_its_tiles() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (at, covers) in
        [(0x1010, true), (0x1011, true), (0x1111, true), (0x1110, true), (0x100f, false), (0x0f10, false)]
    {
        walker(&mut ctx, at, 2);
        block(&mut ctx, 0x1010);
        assert_eq!(can_stand(&mut ctx, 0x1010, 9), covers, "standing at {at:#x}");
    }
}

#[test]
fn a_unit_on_its_way_in_the_same_direction_is_no_obstacle() {
    let mut b = world();
    let mut ctx = b.ctx();
    walker(&mut ctx, FAR, 1);
    let mate = put(&mut ctx, MATE, HUMAN, SOLDIER, 0x1010);
    crate::units::footprint::occupy(&mut ctx, MATE as u32, 0x1010, 0, 0, 0, 0, 0);
    mate.set_facing_want(&mut ctx, 9);
    for answer in [false, true] {
        mate.set_tile_7e(&mut ctx, 0x1010);
        assert!(!can_stand_with(&mut ctx, 0x1010, 9, answer), "it stands still");
        mate.set_tile_7e(&mut ctx, 0x1020);
        assert!(can_stand_with(&mut ctx, 0x1010, 9, answer), "it moves on");
        assert!(!can_stand_with(&mut ctx, 0x1010, 1, answer), "it comes the other way");
    }
    // The same for one part of a large unit's place.
    PATH_FOOTPRINT.set(&mut ctx, 2);
    assert!(can_stand(&mut ctx, 0x1111, 9));
    block(&mut ctx, 0x1110);
    assert!(!can_stand(&mut ctx, 0x1111, 9), "nobody stands on the other blocked tile");
}

/// The tiles [`walk_line`] left behind, and its result.
fn line(ctx: &mut Ctx, start: u32, dest: u32) -> (u32, Vec<u16>) {
    COMMAND_FLAG.set(ctx, 1);
    ctx.wr32(COUNT, 0xaaaa);
    let eax = walk_line(ctx, start, dest, LIST, COUNT);
    assert_eq!(COMMAND_FLAG.get(ctx), 0);
    let n = ctx.rd32(COUNT);
    (eax, if n == 0xaaaa { vec![] } else { (0..n).map(|i| ctx.rd16(LIST + i * 2)).collect() })
}

#[test]
fn a_line_goes_diagonally_first_and_leaves_out_its_end() {
    let mut b = world();
    let mut ctx = b.ctx();
    walker(&mut ctx, FAR, 1);
    assert_eq!(line(&mut ctx, 0x0505, 0x0508), (0x0501, vec![0x0505, 0x0506, 0x0507]));
    assert_eq!(line(&mut ctx, 0x0505, 0x0708), (0x0701, vec![0x0505, 0x0606, 0x0707]));
    assert_eq!(line(&mut ctx, 0x0505, 0x0304), (0x0301, vec![0x0505, 0x0404]));
    // Already there: the high word of the target stays, its row does not.
    assert_eq!(line(&mut ctx, 0x0505, 0xabcd_0505), (0xabcd_0001, vec![]));
}

#[test]
fn a_line_stops_at_a_blocked_tile_but_not_at_a_blocked_end() {
    let mut b = world();
    let mut ctx = b.ctx();
    walker(&mut ctx, FAR, 1);
    block(&mut ctx, 0x0508);
    assert_eq!(line(&mut ctx, 0x0505, 0x050a), (0, vec![0x0505, 0x0506, 0x0507]));
    assert_eq!(line(&mut ctx, 0x0505, 0x0508), (0x0501, vec![0x0505, 0x0506, 0x0507]));
    // The first step is checked before anything is written, even when it is the end.
    ctx.wr16(LIST, 0x1234);
    assert_eq!(line(&mut ctx, 0x0507, 0x0508), (0, vec![]));
    assert_eq!(ctx.rd16(LIST), 0x1234);
}

#[test]
fn a_line_off_the_map_fails_at_the_edge() {
    let mut b = world();
    let mut ctx = b.ctx();
    walker(&mut ctx, FAR, 1);
    assert_eq!(line(&mut ctx, 0x053e, 0x0550), (0xff00, vec![0x053e, 0x053f]));
}

#[test]
fn a_line_lasts_255_steps_at_most() {
    let mut b = world();
    let mut ctx = b.ctx();
    walker(&mut ctx, FAR, 1);
    MAP_WIDTH.set(&mut ctx, 256);
    let (eax, tiles) = line(&mut ctx, 0x0500, 0x05ff);
    assert_eq!((eax, tiles.len(), tiles[254]), (0x0501, 255, 0x05fe));
}

fn smooth(ctx: &mut Ctx, tiles: &[u16]) -> Vec<u16> {
    walker(ctx, FAR, 1);
    set_path(ctx, SLOT, tiles);
    let at = ctx.rd32(crate::layout::units::UNIT_BLOCKS_PTR.get(ctx) + SLOT as u32 * 4);
    smooth_path(ctx, at);
    path(ctx, SLOT)
}

#[test]
fn smoothing_drops_a_loop_that_comes_back_next_to_itself() {
    let mut b = world();
    let mut ctx = b.ctx();
    assert_eq!(smooth(&mut ctx, &[0x0505, 0x0405, 0x0406, 0x0506]), [0x0505, 0x0506]);
    // The farthest tile that touches it wins: here the last one, not the third.
    assert_eq!(smooth(&mut ctx, &[0x0505, 0x0405, 0x0406, 0x0407, 0x0506, 0x0606]), [0x0505, 0x0606]);
    // Two columns or two rows away does not touch.
    assert_eq!(smooth(&mut ctx, &[0x0505, 0x0406, 0x0507]), [0x0505, 0x0406, 0x0507]);
    assert_eq!(smooth(&mut ctx, &[0x0505, 0x0604, 0x0705]), [0x0505, 0x0604, 0x0705]);
    assert_eq!(smooth(&mut ctx, &[0x0705, 0x0604, 0x0505]), [0x0705, 0x0604, 0x0505]);
}

#[test]
fn smoothing_straightens_a_bend_on_open_ground() {
    let mut b = world();
    let mut ctx = b.ctx();
    let bend = [0x0505, 0x0606, 0x0707, 0x0608, 0x0509, 0x050a];
    assert_eq!(smooth(&mut ctx, &bend), [0x0505, 0x0506, 0x0507, 0x0508, 0x0509, 0x050a]);
    // With the straight way blocked it takes the farthest tile it can walk to, here (8, 6).
    block(&mut ctx, 0x0507);
    assert_eq!(smooth(&mut ctx, &bend), [0x0505, 0x0606, 0x0607, 0x0608, 0x0509, 0x050a]);
}

#[test]
fn smoothing_keeps_a_path_it_cannot_shorten() {
    let mut b = world();
    let mut ctx = b.ctx();
    assert_eq!(smooth(&mut ctx, &[]), []);
    assert_eq!(smooth(&mut ctx, &[0x0505]), [0x0505]);
    block(&mut ctx, 0x0606);
    let around = [0x0605, 0x0506, 0x0607, 0x0608];
    assert_eq!(smooth(&mut ctx, &around), around);
}
