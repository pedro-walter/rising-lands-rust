//! Tests of the unit linked to a building ([`super::draw::draw_linked_unit`]) and the frame sizes
//! of the corner marks.

use super::draw::*;
use crate::layout::buildings::{Building, BuildingFootprint};
use crate::layout::map::{PLANE_PTRS, VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::sprites::VIEW_RECT;
use crate::layout::units::{LIST_OWNER, UNIT_ALWAYS_ROW, UNITS_PTR, UnitStats, unit};
use crate::port::testing::{FlatBackend, clear_screen, drawn, sprite_screen};
use crate::port::{Ctx, Mem};

const UNITS: u32 = 0x80_0000;
const FOG: u32 = 0x90_0000;
/// The building of type 0xe, whose sprite tile is its own plus 0x402.
const TILE: u16 = 0x0a10;
const SPRITE_TILE: u16 = TILE + 0x402;

/// Unit 3 is linked to building 0 and stands on `0x0505`; the view shows 20 by 15 tiles from
/// (`vx`, `vy`).
fn setup(ctx: &mut Ctx, vx: u16, vy: u16) {
    sprite_screen(ctx, 0x1000..0x2c00);
    UNITS_PTR.set(ctx, UNITS);
    VIEW_W.set(ctx, 20);
    VIEW_H.set(ctx, 15);
    VIEW_X.set(ctx, vx);
    VIEW_Y.set(ctx, vy);
    for kind in 0..28 {
        ctx.wr16(UnitStats::BASE + kind * UnitStats::STRIDE + 8, 100);
    }
    UNIT_ALWAYS_ROW.set(ctx, 0xffff);
    LIST_OWNER.set(ctx, 1);
    PLANE_PTRS.set(ctx, 5, FOG);
    let u = unit(ctx, 3);
    u.set_owner(ctx, 1);
    u.set_kind(ctx, 1);
    u.set_next_tile(ctx, 0x0505);
    ctx.wr8(u.addr + 0x91, 3);
    ctx.wr8(u.addr + 0xa5, 2);
    ctx.wr8(u.addr + 0xa6, 4);
    ctx.wr16(u.addr + 0x9a, 50);
    let b = Building::at(0);
    b.set_kind(ctx, 0xe);
    b.set_tile(ctx, TILE);
    b.set_target2(ctx, 3);
    b.set_field_80(ctx, 7);
    b.set_field_82(ctx, 9);
    BuildingFootprint::at(0xe).set_width(ctx, 1);
}

/// What the unit draw alone puts on the screen at `(x, y)` within the window from `(x0, y0)`.
fn alone(vx: u16, vy: u16, (x0, y0): (u16, u16), (x, y): (u16, u16)) -> Vec<(u32, u32, u8)> {
    let mut b = FlatBackend::default();
    let ctx = &mut b.ctx();
    setup(ctx, vx, vy);
    crate::map::set_view(ctx, x0, y0, 20 * 32, 15 * 32);
    crate::units::map_draw::draw_unit_full(ctx, x, y, 3);
    drawn(ctx)
}

#[test]
fn the_linked_unit_is_drawn_at_the_buildings_sprite_tile_and_offset() {
    let (col, row) = (SPRITE_TILE & 0xff, SPRITE_TILE >> 8);
    for (vx, vy) in [(2, 3), (col, row)] {
        let mut b = FlatBackend::default();
        let ctx = &mut b.ctx();
        setup(ctx, vx, vy);
        let before = [0, 1, 2, 3].map(|i| ctx.rd16(VIEW_RECT + 2 * i));
        // The building draw that calls it has saved the view; the unit draw restores that.
        crate::map::save_view(ctx);
        draw_linked_unit(ctx, 0);
        let (xs, ys) = ((col - vx) as i32, (row - vy) as i32);
        let window = (((xs - 1) * 32 - 2).max(0) as u16, ((ys - 2) * 32 - 0x13).max(0) as u16);
        let at = ((xs * 32 + 7) as u16, (ys * 32 + 9) as u16);
        let want = alone(vx, vy, window, at);
        assert!(!want.is_empty(), "view {vx},{vy}");
        assert_eq!(drawn(ctx), want, "view {vx},{vy}");
        assert_eq!([0, 1, 2, 3].map(|i| ctx.rd16(VIEW_RECT + 2 * i)), before);
    }
}

#[test]
fn an_unseen_or_missing_linked_unit_is_not_drawn() {
    let mut b = FlatBackend::default();
    let ctx = &mut b.ctx();
    setup(ctx, 2, 3);
    ctx.wr8(FOG + 0x0505, 0x10);
    draw_linked_unit(ctx, 0);
    assert_eq!(drawn(ctx), []);
    ctx.wr8(FOG + 0x0505, 0);
    Building::at(0).set_target2(ctx, 0xffff);
    clear_screen(ctx);
    draw_linked_unit(ctx, 0);
    assert_eq!(drawn(ctx), []);
}

#[test]
fn each_type_frames_its_corner_marks_with_its_own_sprite() {
    let frames: [(u8, u16); 21] = [
        (0, 0x1ba3),
        (1, 0x1b75),
        (2, 0x1b77),
        (3, 0x1bb5),
        (4, 0x1c78),
        (5, 0x1c09),
        (6, 0x1cb5),
        (7, 0x1ca8),
        (8, 0x1c7a),
        (0xa, 0x1cb4),
        (0xb, 0x1cbf),
        (0xd, 0x1bf7),
        (0xe, 0x1c3d),
        (0xf, 0x1c94),
        (0x14, 0x1c94),
        (0x10, 0x1c52),
        (0x11, 0x1c6f),
        (0x12, 0x1cae),
        (0x13, 0x1c64),
        (0x15, 0x1c6e),
        // Type 9 takes the caller's sprite.
        (9, 0x1234),
    ];
    let mut b = FlatBackend::default();
    let ctx = &mut b.ctx();
    sprite_screen(ctx, 0x1000..0x2c00);
    // Each sprite claims its own width, so where the right marks land tells which one framed.
    for (i, &(_, sprite)) in (0..).zip(&frames) {
        ctx.wr16(0x0068_0000 + sprite as u32 * 0x10, 40 + 3 * i);
        ctx.wr16(0x0068_0000 + sprite as u32 * 0x10 + 2, 10 + i);
    }
    for (kind, sprite) in frames {
        // Types 0xf and 0x14 share a sprite: the size written last is the one it has.
        let i = frames.iter().rposition(|f| f.1 == sprite).unwrap() as u32;
        clear_screen(ctx);
        Building::at(0).set_kind(ctx, kind);
        draw_corners(ctx, 0, 100, 100, 0x1234);
        let found: Vec<_> = drawn(ctx).iter().map(|p| (p.0, p.1)).collect();
        let (w, h) = (40 + 3 * i, 10 + i);
        assert!(found.contains(&(100 + 0x14 + w - 0x11, 100 + h)), "type {kind:#x}: {found:?}");
    }
}
