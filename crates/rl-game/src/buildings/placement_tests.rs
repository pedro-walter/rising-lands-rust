//! Tests of the tile checks of a new building and of the site preview ([`super::placement`]).

use super::placement::*;
use super::test_world::*;
use crate::layout::buildings::{Building, BuildingFootprint, SITE_GRID, SITE_OK};
use crate::layout::map::{SCROLL_X, SCROLL_Y, TILE_IMAGES_PTR, TILE_OCCUPANT_PTR, VIEW_H, VIEW_W};
use crate::layout::sprites::{REMAP_D, SCREEN_BUFFER, SCREEN_STRIDE, VIEW_RECT};
use crate::port::testing::{FlatBackend, SCREEN, clear_screen, drawn, pixel};
use crate::port::{Ctx, Mem};

/// A 2 by 2 type and the gate (one tile, on terrain marker 0).
const HOUSE: u8 = 1;
const GATE_KIND: u8 = 0xc;
const ID: u16 = 3;
const SLOT: u16 = 1;
/// The bottom right tile of the site.
const AT: u16 = 0x0a0a;

#[test]
fn a_footprint_leaves_room_when_every_blocked_tile_holds_the_unit() {
    let room = |blocked: &[u16], stands: u16| {
        let mut b = town();
        let ctx = &mut b.ctx();
        put(ctx, SLOT, HUMAN, 1, stands);
        for &t in blocked {
            block(ctx, t);
        }
        leaves_room_for(ctx, HOUSE, AT as u32, SLOT) & 0xff
    };
    assert_eq!(room(&[], 0x3030), 1);
    // The footprint counts back from the tile.
    for t in [AT, AT - 1, AT - 0x100, AT - 0x101] {
        assert_eq!(room(&[t], 0x3030), 0, "{t:#x}");
        assert_eq!(room(&[t], t), 1, "{t:#x}");
    }
    for t in [AT + 1, AT - 2, AT + 0x100, AT - 0x200] {
        assert_eq!(room(&[t], 0x3030), 1, "{t:#x}");
    }
}

#[test]
fn a_gate_needs_a_wall_tile_with_a_building_of_the_units_clan() {
    let room = |class_: u8, occupied: bool, owner: u8| {
        let mut b = town();
        let ctx = &mut b.ctx();
        wall_types(ctx);
        put(ctx, SLOT, HUMAN, 1, 0x3030);
        set_class(ctx, AT, class_, 0);
        house(ctx, ID, owner, 9, AT);
        let v = if occupied { 0x8000 | ID << 5 } else { ID << 5 };
        ctx.wr16(TILE_OCCUPANT_PTR.get(ctx) + AT as u32 * 2, v);
        leaves_room_for(ctx, GATE_KIND, AT as u32, SLOT)
    };
    assert_eq!(room(0xfe, true, HUMAN) & 0xff, 1);
    assert_eq!(room(0xfe, true, OTHER) & 0xff, 0);
    assert_eq!(room(0xfd, true, HUMAN), 0x0a00);
    assert_eq!(room(0xfe, false, HUMAN), 0xff00);
}

/// Checks a 2 by 2 site around `tile` over buildable ground; the cells and the answer.
fn site(tile: u16, tweak: impl FnOnce(&mut Ctx)) -> ([u8; 4], u8, u32) {
    let mut b = town();
    let ctx = &mut b.ctx();
    for t in 0..0x1_0000u32 {
        ctx.wr16(TILE_IMAGES_PTR.get(ctx) + t * 2, 0x15d);
    }
    put(ctx, SLOT, HUMAN, 1, 0x3030);
    tweak(ctx);
    let r = check_site(ctx, HOUSE, tile, SLOT);
    ([0, 1, 2, 3].map(|i| ctx.rd8(SITE_GRID + i)), SITE_OK.get(ctx), r)
}

#[test]
fn every_tile_of_a_site_needs_buildable_free_ground() {
    let (cells, ok, r) = site(AT, |_| {});
    assert_eq!((cells, ok, r), ([1; 4], 1, 1));
    // The site starts half its size up and left of the tile: AT - 0x101.
    let image = |ctx: &mut Ctx, t: u16, v: u16| ctx.wr16(TILE_IMAGES_PTR.get(ctx) + t as u32 * 2, v);
    for (t, cell) in [(AT - 0x101, 0), (AT - 0x100, 1), (AT - 1, 2), (AT, 3)] {
        let mut want = [1; 4];
        want[cell] = 0;
        assert_eq!(site(AT, |ctx| image(ctx, t, 0x1a5)).0, want);
        assert_eq!(site(AT, |ctx| block(ctx, t)).0, want);
        let plane = |ctx: &mut Ctx| {
            let at = crate::layout::map::PLANE_PTRS.get(ctx, HUMAN as u32) + t as u32;
            ctx.wr8(at, 1);
        };
        assert_eq!(site(AT, plane).0, want);
    }
    assert_eq!(site(AT, |ctx| image(ctx, AT, 0x1a4)).1, 1);
    assert_eq!(site(AT, |ctx| image(ctx, AT, 0x15c)).1, 0);
    // A blocked tile that the unit stands on is fine.
    let (cells, ok, _) = site(AT, |ctx| {
        block(ctx, AT);
        put(ctx, SLOT, HUMAN, 1, AT);
    });
    assert_eq!((cells, ok), ([1; 4], 1));
}

#[test]
fn a_site_over_the_edge_of_the_map_is_refused() {
    for tile in [0x0a00, 0x000a] {
        assert_eq!(site(tile, |_| {}).0, [0; 4], "{tile:#x}");
    }
    // One tile past the map passes the edge check (as the original).
    for tile in [0x0a01u16, 0x010a, 0x0aff, 0xff0a] {
        assert_eq!(site(tile, |_| {}).1, 1, "{tile:#x}");
    }
}

#[test]
fn a_gate_site_needs_a_stretch_of_wall() {
    let gate = |left: u8, own: u8, right: u8| {
        let mut b = town();
        let ctx = &mut b.ctx();
        wall_types(ctx);
        set_class(ctx, AT - 1, left, 0);
        set_class(ctx, AT, own, 0);
        set_class(ctx, AT + 1, right, 0);
        ctx.wr8(SITE_GRID, 0x55);
        let r = check_site(ctx, GATE_KIND, AT, SLOT);
        (ctx.rd8(SITE_GRID), r & 0xff)
    };
    assert_eq!(gate(0xfe, 0xfe, 0xfe), (1, 1));
    assert_eq!(gate(0xfe, 0, 0xfe), (0, 0));
    assert_eq!(gate(0xfe, 0xfe, 0), (0, 0));
}

/// The building types stamped on the map with their first terrain image.
const IMAGES: [(u8, u16); 20] = [
    (0x00, 0x2fa),
    (0x01, 0x2be),
    (0x02, 0x2dc),
    (0x03, 0x306),
    (0x04, 0x393),
    (0x05, 0x333),
    (0x06, 0x415),
    (0x07, 0x3d7),
    (0x08, 0x39f),
    (0x0a, 0x403),
    (0x0b, 0x433),
    (0x0d, 0x31f),
    (0x0e, 0x357),
    (0x0f, 0x3c3),
    (0x14, 0x3c3),
    (0x10, 0x36f),
    (0x11, 0x38f),
    (0x12, 0x3ef),
    (0x13, 0x383),
    (0x15, 0x409),
];

#[test]
fn each_type_is_stamped_with_its_terrain_images() {
    // A type past the table takes the caller's EDX.
    for (kind, image) in IMAGES.into_iter().chain([(0x16, 0x123)]) {
        let mut b = town();
        let ctx = &mut b.ctx();
        if kind == 0x16 {
            let fp = BuildingFootprint::at(0x16);
            fp.set_width(ctx, 2);
            fp.set_height(ctx, 2);
        }
        house(ctx, ID, HUMAN, kind, AT);
        mark_on_map(ctx, ID as u32, 0x123);
        let got = [AT, AT + 1, AT + 0x100, AT + 0x101].map(|t| ctx.rd16(TILE_IMAGES_PTR.get(ctx) + t as u32 * 2));
        assert_eq!(got, [image, image + 1, image + 2, image + 3], "type {kind:#x}");
    }
}

#[test]
fn lifting_a_building_gives_the_tiles_back_their_occupants() {
    let mut b = town();
    let ctx = &mut b.ctx();
    house(ctx, ID, HUMAN, HOUSE, AT);
    let tiles = [AT, AT + 1, AT + 0x100, AT + 0x101];
    let occupant_at = |ctx: &Ctx, t: u16| ctx.rd16(TILE_OCCUPANT_PTR.get(ctx) + t as u32 * 2);
    for (i, &t) in (1..).zip(&tiles) {
        ctx.wr16(TILE_OCCUPANT_PTR.get(ctx) + t as u32 * 2, i);
    }
    mark_on_map(ctx, ID as u32, 0);
    assert!(tiles.iter().all(|&t| occupant_at(ctx, t) & 0x8000 != 0));
    lift_from_map(ctx, ID);
    assert_eq!(tiles.map(|t| occupant_at(ctx, t)), [1, 2, 3, 4]);
    assert_eq!(Building::at(ID as u32).kind(ctx), HOUSE);
}

const SHADES: u32 = 0x61_0000;

/// A screen for the preview: the cursor at `(x, y)` pixels over a 25 by 18 tile view, placing a
/// type 1 of 3 by 3 tiles. Shading flips bit 7.
fn preview_setup(ctx: &mut Ctx, x: u16, y: u16) {
    SCREEN_STRIDE.set(ctx, 800);
    SCREEN_BUFFER.set(ctx, SCREEN);
    for (i, v) in [0u16, 599, 0, 799].into_iter().enumerate() {
        ctx.wr16(VIEW_RECT + i as u32 * 2, v);
    }
    for v in 0..=255u8 {
        ctx.wr8(SHADES + v as u32, v ^ 0x80);
    }
    REMAP_D.set(ctx, SHADES);
    VIEW_W.set(ctx, 25);
    VIEW_H.set(ctx, 18);
    SCROLL_X.set(ctx, x);
    SCROLL_Y.set(ctx, y);
    CURSOR_MODE.set(ctx, 3);
    PLACING_KIND.set(ctx, 1);
    let fp = BuildingFootprint::at(1);
    fp.set_width(ctx, 3);
    fp.set_height(ctx, 3);
    for i in 0..9 {
        ctx.wr8(SITE_GRID + i, 1);
    }
}

#[test]
fn the_preview_outlines_the_footprint_around_the_tile_under_the_cursor() {
    let mut b = FlatBackend::default();
    let ctx = &mut b.ctx();
    // The tile corner under (210, 110) is (192, 96); one tile up and left of it.
    preview_setup(ctx, 210, 110);
    draw_site_preview(ctx);
    // The outline is shaded over like the inside.
    for (x, y) in [(160, 64), (256, 64), (160, 160), (256, 160)] {
        assert_eq!(pixel(ctx, x, y), 0x1f ^ 0x80, "{x},{y}");
    }
    assert_eq!(pixel(ctx, 200, 100), 0x80);
    assert_eq!((pixel(ctx, 159, 64), pixel(ctx, 160, 63), pixel(ctx, 257, 160)), (0, 0, 0));
}

#[test]
fn unfit_cells_get_their_own_outline() {
    for (cell, (x, y)) in [(0, (160, 64)), (1, (192, 64)), (5, (224, 96)), (8, (224, 128))] {
        let mut b = FlatBackend::default();
        let ctx = &mut b.ctx();
        preview_setup(ctx, 192, 96);
        ctx.wr8(SITE_GRID + cell, 0);
        draw_site_preview(ctx);
        // The corners of the 32 by 32 cell, and nothing else in the unfit colour inside.
        let unfit: Vec<_> = drawn(ctx).into_iter().filter(|p| p.2 == 0x94).map(|p| (p.0, p.1)).collect();
        for corner in [(x, y), (x + 32, y), (x, y + 32), (x + 32, y + 32)] {
            assert!(unfit.contains(&corner), "cell {cell}: {corner:?}");
        }
        assert!(unfit.iter().all(|&(px, py)| (x..=x + 32).contains(&px) && (y..=y + 32).contains(&py)));
    }
}

#[test]
fn the_preview_needs_the_placing_mode_and_the_cursor_over_the_view() {
    let mut b = FlatBackend::default();
    let ctx = &mut b.ctx();
    for (x, y, mode, shown) in [(800, 576, 3, true), (801, 100, 3, false), (100, 577, 3, false), (100, 100, 2, false)] {
        preview_setup(ctx, x, y);
        clear_screen(ctx);
        CURSOR_MODE.set(ctx, mode);
        draw_site_preview(ctx);
        assert_eq!(!drawn(ctx).is_empty(), shown, "{x},{y} mode {mode}");
    }
}
