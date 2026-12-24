//! Tests of the building pieces drawn for a map tile ([`super::tile_sprites::draw`]).
//!
//! Every sprite is three pixels wide and draws `[1, lo, hi]` of its own index, so a screen can be
//! read back as a list of (offset from the picture's corner, sprite, how it was drawn): the tint
//! and shade tables each flip other bits, the marker pixel tells which.

use super::tile_sprites::draw;
use super::{draw as parts, overlay};
use crate::groups;
use crate::hud::panels::GAUGE_BUILDING;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, BuildingType, CLAN_BUILDING, LOOP_FLAGS};
use crate::layout::economy::Storage;
use crate::layout::map::*;
use crate::layout::misc::ANIM_TICK;
use crate::layout::sprites::{self as sprite_layout, *};
use crate::layout::units::{LIST_OWNER, UNITS_PTR, Unit};
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::port::testing::{FlatBackend, SCREEN, clear_screen, drawn};
use crate::port::{Ctx, Mem};
use sprite_layout::VIEW_RECT;

const CLASS: u32 = 0x80_0000;
const IMAGES: u32 = 0x82_0000;
const OCCUPANT: u32 = 0x86_0000;
const PLANE: u32 = 0x8a_0000;
const UNITS: u32 = 0x8c_0000;
const RECORDS: u32 = 0x100_0000;
const PIXELS: u32 = 0x120_0000;
const SPRITES: u32 = 0x3000;
const SPRITE_TABLES: u32 = 0x60_0000;

const ID: u16 = 7;
/// Its low byte, 5, is what the animation counters are offset by.
const TILE: u16 = 0x0305;
const UNIT: u16 = 9;
/// Where the tile is drawn.
const X: u16 = 300;
const Y: u32 = 250;

/// How a sprite reached the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum How {
    /// Copied.
    P,
    /// Copied through the owner's tint table.
    T,
    /// Copied, then shaded (`shade_d`).
    D,
}

type Seen = (i32, i32, u16, How);

fn table(ctx: &mut Ctx, at: u32, flip: u8) -> u32 {
    for v in 0..=255u8 {
        ctx.wr8(at + v as u32, v ^ flip);
    }
    at
}

/// Gives sprite `index` `rows` rows of three pixels.
fn sprite(ctx: &mut Ctx, index: u16, rows: u16) {
    let rec = RECORDS + index as u32 * 0x10;
    let mut px = PIXELS + index as u32 * 4;
    if rows > 1 {
        // The tall ones have their data elsewhere (one at a time).
        px = PIXELS + 0x10_0000;
    }
    ctx.wr32(SPRITE_TABLES + (index as u32 - 1) * 4, rec);
    ctx.wr16(rec, 3);
    ctx.wr16(rec + 2, rows);
    ctx.wr32(rec + 8, px);
    for row in 0..rows as u32 {
        ctx.wr_bytes(px + row * 4, &[0xfd, 1, index as u8, (index >> 8) as u8]);
    }
}

/// The tile holds building [`ID`] of clan 0 (the one shown), type 1, build time 200 (so the build
/// percentage is the progress), with the image `image`.
fn world(image: u16) -> FlatBackend {
    let mut b = FlatBackend::default();
    let mut c = b.ctx();
    let ctx = &mut c;
    SCREEN_STRIDE.set(ctx, 800);
    SCREEN_BUFFER.set(ctx, SCREEN);
    SPRITE_TABLE.set(ctx, SPRITE_TABLES);
    for index in 1..SPRITES as u16 {
        sprite(ctx, index, 1);
    }
    let tint = table(ctx, 0x63_0000, 0x40);
    for clan in 0..5 {
        ctx.wr32(TINT_TABLES + clan * 4, tint);
    }
    for (i, (remap, flip)) in (1..).zip([(REMAP_A, 0xa0), (REMAP_B, 0x60), (REMAP_D, 0x80)]) {
        let at = table(ctx, 0x63_0000 + i * 0x100, flip);
        remap.set(ctx, at);
    }
    full_view(ctx);
    VIEW_W.set(ctx, 25);
    VIEW_H.set(ctx, 18);
    TILE_CLASS_PTR.set(ctx, CLASS);
    TILE_IMAGES_PTR.set(ctx, IMAGES);
    TILE_OCCUPANT_PTR.set(ctx, OCCUPANT);
    PLANE_PTRS.set(ctx, 0, PLANE);
    TERRAIN_MARKERS.set(ctx, 0, 0xfe);
    TERRAIN_MARKERS.set(ctx, 1, 0xfd);
    UNITS_PTR.set(ctx, UNITS);
    LIST_OWNER.set(ctx, 0);
    ctx.wr16(IMAGES + TILE as u32 * 2, image);
    ctx.wr16(OCCUPANT + TILE as u32 * 2, 0x8000 | ID << 5);
    for clan in 0..4 {
        CLAN_BUILDING.set(ctx, clan, 0xffff);
    }
    GAUGE_BUILDING.set(ctx, 0xffff);
    ctx.wr32(TICK_COUNTER.addr, 0x13);
    // The dword: the loop counter's low byte is 0x22, the word above it counts for one piece.
    ctx.wr32(LOOP_FLAGS.addr, 0x122);
    ctx.wr32(ANIM_TICK.addr, 0x34);
    for kind in 0..22 {
        BuildingType::at(kind).set_build_time(ctx, 200);
    }
    let rec = Building::at(ID as u32);
    rec.set_kind(ctx, 1);
    rec.set_tile(ctx, TILE);
    rec.set_state(ctx, 5);
    groups::reset(ctx, rec.members().addr, 8);
    b
}

fn full_view(ctx: &mut Ctx) {
    for (i, v) in [0u16, 599, 0, 799].into_iter().enumerate() {
        ctx.wr16(VIEW_RECT + i as u32 * 2, v);
    }
}

fn rec() -> Building {
    Building::at(ID as u32)
}

/// A unit of type 9 in the building's group.
fn man(ctx: &mut Ctx) {
    Unit::from_addr(UNITS).offset(UNIT as i32).set_kind(ctx, 9);
    groups::add(ctx, rec().members().addr, 1, UNIT);
}

fn paint(ctx: &mut Ctx) {
    draw(ctx, X, Y, TILE, 0, 0);
}

/// The sprites on the screen, as offsets from `(si, di)`.
fn read(ctx: &Ctx, (si, di): (i32, i32)) -> Vec<Seen> {
    let at = |x: u32, y: u32| ctx.rd8(SCREEN + y * 800 + x);
    let mut found = vec![];
    for y in 0..600 {
        let mut x = 0;
        while x < 798 {
            let (how, flip) = match at(x, y) {
                1 => (How::P, 0),
                0x41 => (How::T, 0x40),
                0x81 => (How::D, 0x80),
                _ => {
                    x += 1;
                    continue;
                }
            };
            let index = u16::from_le_bytes([at(x + 1, y) ^ flip, at(x + 2, y) ^ flip]);
            found.push((x as i32 - si, y as i32 - di, index, how));
            x += 3;
        }
    }
    found.sort_unstable();
    found
}

fn sorted(mut v: Vec<Seen>) -> Vec<Seen> {
    v.sort_unstable();
    v
}

fn all(how: How, pieces: &[(i32, i32, u16)]) -> Vec<Seen> {
    sorted(pieces.iter().map(|&(x, y, s)| (x, y, s, how)).collect())
}

/// One picture: the anchor image, the corner's offset from the tile, the rise heights below and
/// from 100 percent, the scaffold, its pieces while it rises, and the overlay kind.
struct Case {
    image: u16,
    corner: (i32, i32),
    low: i32,
    high: i32,
    scaffold: u16,
    rising: &'static [(i32, i32, u16)],
    overlay: u8,
}

const fn case(
    image: u16,
    corner: (i32, i32),
    (low, high): (i32, i32),
    scaffold: u16,
    rising: &'static [(i32, i32, u16)],
    overlay: u8,
) -> Case {
    Case { image, corner, low, high, scaffold, rising, overlay }
}

const CASES: [Case; 19] = [
    case(0x2cb, (0x5e, 0x9a), (0xbc, 0xbc), 0x1b75, &[(0, 0, 0x1b76)], 1),
    case(
        0x2ed,
        (0x96, 0x5d),
        (0x99, 0x99),
        0x1b77,
        &[(0, 0, 0x1b78), (0x4a, 5, 0x1b89), (0x59, 0x5f, 0x1b79), (0x97, 0x83, 0x1b81), (0x12, 0x3f, 0x1b91)],
        2,
    ),
    case(0x2fb, (0x1b, 0x5d), (0x91, 0x91), 0x1ba3, &[(0, 0, 0x1ba4), (0xd, 0x17, 0x1bad)], 0),
    case(
        0x30d,
        (0x39, 0x2f),
        (0x61, 0x61),
        0x1bb5,
        &[
            (0, 0, 0x1bb6),
            (3, 0xa, 0x1bb7),
            (0x2b, 0, 0x1bbf),
            (0x3c, 0x17, 0x1bc7),
            (0x40, 0x29, 0x1bd1),
            (0xc, 0x2e, 0x1bd7),
            (0x15, 0x10, 0x1bdf),
        ],
        3,
    ),
    case(0x326, (0x5b, 0x63), (0x92, 0x8d), 0x1bf7, &[(0, 0, 0x1bf8), (0x10, 0x20, 0x1bf9), (0x14, 0x61, 0x1c01)], 0xd),
    case(
        0x343,
        (0x7a, 0x6a),
        (0x92, 0x92),
        0x1c09,
        &[(0, 0, 0x1c0a), (7, 0x1c, 0x1c2b), (0x32, -0x30, 0x1c0b), (0x56, 0x30, 0x1c35), (0x27, 0x5c, 0x1c33)],
        5,
    ),
    case(
        0x35e,
        (0x4a, 0x2f),
        (0x71, 0x71),
        0x1c3d,
        &[(0, 0, 0x1c3e), (0x28, 0x1f, 0x1c3f), (9, 0x2e, 0x1c47), (0x44, 3, 0x1c4f)],
        0xe,
    ),
    case(0x37a, (0x54, 0x49), (0x71, 0x71), 0x1c52, &[(0, 0, 0x1c53), (2, 0x1c, 0x1c54), (0x56, 0x25, 0x1c5c)], 0x10),
    case(0x388, (0x2f, 0x2e), (0x58, 0x58), 0x1c64, &[(0, 0, 0x1c65), (0, 0x29, 0x1c66)], 0x13),
    case(0x390, (6, 0x21), (0x45, 0x45), 0x1c6f, &[(0, 0, 0x1c70)], 0x11),
    case(0x398, (0x2f, 0x2c), (0x4d, 0x4d), 0x1c78, &[(0, 0, 0x1c79)], 4),
    case(
        0x3b0,
        (0x9d, 0x3e),
        (0x62, 0x62),
        0x1c7a,
        &[(0, 0, 0x1c7b), (0, 0x37, 0x1c7c), (0x89, 0x37, 0x1c84), (0x31, 0x28, 0x1c8c)],
        8,
    ),
    case(0x3ce, (0x3d, 0x41), (0x74, 0x74), 0x1c94, &[(0, 0, 0x1c95), (1, 0x28, 0x1c98)], 0xf),
    case(0x3e1, (0x34, 0x4c), (0x62, 0x62), 0x1ca8, &[(0, 0, 0x1ca9), (3, 0xd, 0x1caa), (6, 0x36, 0x1cac)], 7),
    case(0x3f8, (0x1c, 0x44), (0x53, 0x53), 0x1cae, &[(0, 0, 0x1caf), (0x28, 0x1a, 0x1cb0)], 0x12),
    case(0x406, (0x19, 0x25), (0x39, 0x39), 0x1cb4, &[(-6, -0x19, 0x1cd0)], 0xa),
    case(0x40e, (0x2c, 0x2d), (0x5d, 0x5d), 0x1c6e, &[(0, 0, 0x1d90)], 0x15),
    case(
        0x42a,
        (0x30, 0x61),
        (0x81, 0x81),
        0x1cb5,
        &[(0, 0, 0x1cb6), (0xf, 0x2d, 0x1cb7), (0x4b, 0x31, 0x1cb9), (0x5e, 0x45, 0x1cbb), (0x30, 0x61, 0x1cbd)],
        7,
    ),
    case(0x436, (0x2c, 0x2d), (0x45, 0x45), 0x1cbf, &[(0, 0, 0x1d50)], 0xb),
];

fn corner(c: &Case) -> (i32, i32) {
    (X as i32 - c.corner.0, Y as i32 - c.corner.1)
}

/// The level used by the pictures that show one.
const LEVEL: u8 = 2;

fn case_world(c: &Case, state: u8, progress: u16) -> FlatBackend {
    let mut b = world(c.image);
    let ctx = &mut b.ctx();
    rec().set_state(ctx, state);
    rec().set_progress(ctx, progress);
    rec().set_level(ctx, LEVEL);
    rec().set_field_8a(ctx, 1);
    b
}

/// The rows of sprite `index` on the screen, relative to `di`.
fn rows_of(ctx: &Ctx, at: (i32, i32), index: u16) -> Vec<i32> {
    read(ctx, at).into_iter().filter(|p| p.2 == index).map(|p| p.1).collect()
}

#[test]
fn below_100_percent_the_scaffold_rises_from_the_ground() {
    for c in &CASES {
        for pct in [50u16, 75] {
            let mut b = case_world(c, 2, pct);
            let ctx = &mut b.ctx();
            sprite(ctx, c.scaffold, 0x100);
            man(ctx);
            paint(ctx);
            let seen = read(ctx, corner(c));
            assert!(seen.iter().all(|p| p.2 == c.scaffold), "image {:#x}: {seen:x?}", c.image);
            let first = (100 - pct as i32) * c.low / 100;
            assert_eq!(rows_of(ctx, corner(c), c.scaffold).first(), Some(&first), "image {:#x}", c.image);
        }
    }
}

#[test]
fn from_100_percent_the_scaffold_stays_above_the_rising_line() {
    for c in &CASES {
        let mut b = case_world(c, 2, 150);
        let ctx = &mut b.ctx();
        sprite(ctx, c.scaffold, 0x100);
        man(ctx);
        paint(ctx);
        let line = 50 * c.high / 100;
        let rows = rows_of(ctx, corner(c), c.scaffold);
        assert_eq!((rows.first(), rows.last()), (Some(&0), Some(&line)), "image {:#x}", c.image);
        // The finished pieces only show from the line down.
        let pieces = read(ctx, corner(c)).into_iter().filter(|p| p.2 != c.scaffold);
        for p in pieces {
            assert!(p.1 >= line, "image {:#x}: {p:x?}", c.image);
        }
    }
}

#[test]
fn a_rising_picture_is_darkened_until_it_holds_a_unit() {
    for c in &CASES {
        for held in [true, false] {
            // 300 percent: the line is a whole height above the picture, which shows entirely.
            let mut b = case_world(c, 2, 300);
            let ctx = &mut b.ctx();
            if held {
                man(ctx);
            }
            paint(ctx);
            let mut want = match held {
                true => all(How::P, c.rising),
                false => all(How::D, c.rising),
            };
            if c.image == 0x388 && held {
                want.push((0x26, 0, 0x2b2d, How::P));
            }
            if c.image == 0x390 {
                want = all(How::P, c.rising);
            }
            if c.image == 0x406 {
                // Its piece lies 6 pixels left of the corner, outside the clip of the rising
                // picture, which starts at the corner.
                want.clear();
            }
            if c.image == 0x30d && !held {
                // The level piece is darkened three rows higher than it is drawn.
                want.retain(|p| p.2 != 0x1bd1);
                want.push((0x40, 0x29, 0x1bd1, How::P));
            }
            let mut seen = read(ctx, corner(c));
            if c.image == 0x30d && !held {
                seen.retain(|p| p.2 < 0x1000 || p.1 != 0x26);
            }
            assert_eq!(seen, sorted(want), "image {:#x}, held {held}", c.image);
        }
    }
}

/// The finished picture with a unit: tinted pieces (T) and animated ones (P).
fn manned(image: u16) -> Vec<Seen> {
    use How::{P, T};
    sorted(match image {
        0x2cb => vec![(0, 0, 0x1b76, T), (0x48, 4, 0x2b20, T)],
        0x2ed => vec![
            (0, 0, 0x1b78, T),
            (0x4a, 5, 0x1b8a, T),
            (0x59, 0x5f, 0x1b79, P),
            (0x97, 0x83, 0x1b88, P),
            (0x30, 0x40, 0x1b96, T),
            (0x90, 0x4a, 0x1b9e, T),
            (0x12, 0x3f, 0x1b91, P),
        ],
        // The third piece of 0x2fb shades the screen (see its own test).
        0x2fb => vec![(0, 0, 0x1ba4, T), (0xd, 0x17, 0x1bb4, P)],
        0x30d => vec![
            (0, 0, 0x1bb6, T),
            (3, 0xa, 0x1bbe, P),
            (0x2b, 0, 0x1bc6, P),
            (0x3c, 0x17, 0x1bce, P),
            (0xc, 0x2e, 0x1bd7, P),
            (0x15, 0x10, 0x1bdf, P),
            (0x40, 0x29, 0x1bd1, P),
        ],
        0x326 => vec![(0, 0, 0x1bf8, P), (0x10, 0x20, 0x1c00, P), (0x14, 0x61, 0x1c08, T)],
        // Flickering (the shake table is zero) and waving (so is the random number).
        0x343 => vec![
            (0, 0, 0x1c0a, T),
            (7, 0x1c, 0x1c32, P),
            (0x32, -0x30, 0x1c12, P),
            (0x56, 0x30, 0x1c37, P),
            (0x27, 0x5c, 0x1c34, P),
        ],
        0x35e => vec![(0, 0, 0x1c3e, T), (0x28, 0x1f, 0x1c46, P), (9, 0x2e, 0x1c49, P), (0x44, 3, 0x1c4f, P)],
        0x37a => vec![(0, 0, 0x1c53, T), (2, 0x1c, 0x1c5b, P), (0x56, 0x25, 0x1c63, P)],
        0x388 => vec![(0, 0, 0x1c65, T), (0, 0x29, 0x1c6d, P), (0x26, 0, 0x2b35, P)],
        0x390 => vec![(0, 0, 0x1c71, P)],
        0x398 => vec![(0, 0, 0x1c79, T)],
        0x3b0 => vec![(0, 0, 0x1c7b, T), (0, 0x37, 0x1c7e, P), (0x89, 0x37, 0x1c86, P), (0x31, 0x28, 0x1c8e, P)],
        0x3ce => vec![(0, 0, 0x1c95, T), (1, 0x28, 0x1c9f, T)],
        0x3e1 => vec![(0, 0, 0x1ca9, T), (3, 0xd, 0x1cab, P), (6, 0x36, 0x1cad, P)],
        0x3f8 => vec![(0, 0, 0x1caf, T), (0x28, 0x1a, 0x1cb3, P)],
        // +0x8a is 1: the first set, at the level.
        0x406 => vec![(-6, -0x19, 0x1cd2, T)],
        0x40e => vec![(0, 0, 0x1d91, T)],
        0x42a => vec![
            (0, 0, 0x1cb6, T),
            (0xf, 0x2d, 0x1cb8, P),
            (0x4b, 0x31, 0x1cba, P),
            (0x5e, 0x45, 0x1cbc, P),
            (0x30, 0x61, 0x1cbe, P),
        ],
        0x436 => vec![(0, 0, 0x1d52, T)],
        _ => unreachable!(),
    })
}

/// The finished picture without a unit, darkened (level 2).
fn empty(image: u16) -> Vec<Seen> {
    use How::{D, P};
    match image {
        0x30d => {
            let mut v = all(
                D,
                &[
                    (0, 0, 0x1bb6),
                    (3, 0xa, 0x1bb7),
                    (0x2b, 0, 0x1bbf),
                    (0x3c, 0x17, 0x1bc7),
                    (0xc, 0x2e, 0x1bd7),
                    (0x15, 0x10, 0x1bdf),
                ],
            );
            v.push((0x40, 0x29, 0x1bcf, P));
            sorted(v)
        }
        0x343 => all(
            D,
            &[(0, 0, 0x1c0a), (7, 0x1c, 0x1c2b), (0x32, -0x30, 0x1c0b), (0x56, 0x30, 0x1c37), (0x27, 0x5c, 0x1c33)],
        ),
        0x3b0 => all(D, &[(0, 0, 0x1c7b), (0, 0x37, 0x1c7e), (0x89, 0x37, 0x1c86), (0x31, 0x28, 0x1c8e)]),
        0x390 => all(P, &[(0, 0, 0x1c71)]),
        _ => all(D, CASES.iter().find(|c| c.image == image).unwrap().rising),
    }
}

#[test]
fn a_finished_building_with_a_unit_is_animated_in_its_colours() {
    for c in &CASES {
        let mut b = case_world(c, 5, 200);
        let ctx = &mut b.ctx();
        man(ctx);
        paint(ctx);
        let mut seen = read(ctx, corner(c));
        if c.image == 0x2fb {
            // shade_b over the empty screen; only its place shows.
            let (x, y) = corner(c);
            let at = (x - 0x24, y + 9);
            let shade = (0..3).map(|i| ctx.rd8(SCREEN + at.1 as u32 * 800 + at.0 as u32 + i));
            assert_eq!(shade.collect::<Vec<_>>(), [0x60; 3]);
            seen.retain(|p| p.0 >= 0);
        }
        assert_eq!(seen, manned(c.image), "image {:#x}", c.image);
    }
}

#[test]
fn a_finished_building_without_a_unit_is_darkened() {
    for c in &CASES {
        for state in [4, 5] {
            let mut b = case_world(c, state, 200);
            let ctx = &mut b.ctx();
            paint(ctx);
            let mut seen = read(ctx, corner(c));
            if c.image == 0x30d {
                seen.retain(|p| p.2 < 0x1000 || p.1 != 0x26);
            }
            assert_eq!(seen, empty(c.image), "image {:#x}", c.image);
        }
    }
}

#[test]
fn a_damaged_building_gets_the_overlay_of_its_picture() {
    for c in &CASES {
        for held in [true, false] {
            let picture = |alternate: u16| {
                let mut b = case_world(c, 5, 200);
                let ctx = &mut b.ctx();
                rec().set_alternate_progress(ctx, alternate);
                if held {
                    man(ctx);
                }
                paint(ctx);
                b
            };
            let (mut plain, mut damaged) = (picture(0), picture(200));
            let ctx = &mut plain.ctx();
            rec().set_alternate_progress(ctx, 200);
            let (x, y) = corner(c);
            let before = drawn(ctx);
            overlay::draw(ctx, x as u16, y as u16, TILE, ID, c.overlay);
            assert_ne!(drawn(ctx), before, "image {:#x}", c.image);
            assert_eq!(drawn(&damaged.ctx()), drawn(ctx), "image {:#x}, held {held}", c.image);
        }
    }
}

#[test]
fn a_collapsing_building_shakes_and_sinks() {
    for c in &CASES {
        let mut b = case_world(c, 3, 200);
        let ctx = &mut b.ctx();
        // The bottom edge's shake, the top edge's and the sideways one.
        for (i, v) in [1, 2, 4].into_iter().enumerate() {
            SHAKE_TABLE.set(ctx, i as u32, v);
        }
        // Top edge: di + 2 + 0xc8 - 0xd8, above the picture.
        rec().set_field_84(ctx, 0xd8);
        paint(ctx);
        let (x, y) = corner(c);
        let down = if c.image == 0x3ce { 0x4b } else { 0 };
        // The picture moves to the clip's new top, 14 rows above where it stood.
        let first = read(ctx, (x + 1, y - 14 + down));
        let mut want = empty(c.image);
        // Rows outside the clip window are cut off: it ends 1 + the height below the old corner.
        want.retain(|p| p.1 + down >= 0 && p.1 + down <= c.low + 15);
        if c.image == 0x390 {
            want = all(How::P, &[(0, 0, 0x1c71)]);
        }
        let seen: Vec<Seen> = first.into_iter().filter(|p| c.image != 0x30d || p.2 < 0x1000 || p.1 != 0x26).collect();
        assert_eq!(seen, want, "image {:#x}", c.image);
        assert_eq!(SHAKE_INDEX.get(ctx), 3, "image {:#x}", c.image);
    }
}

#[test]
fn the_shake_clips_the_top_and_bottom_of_the_picture() {
    let c = &CASES[1];
    // The window: the rows from di + top to di + 0x99 + the bottom shake.
    let rows = |sunk: u16, bottom: u8| {
        let mut b = case_world(c, 3, 200);
        let ctx = &mut b.ctx();
        SHAKE_TABLE.set(ctx, 0, bottom);
        rec().set_field_84(ctx, sunk);
        for (i, rows) in [(0x1b78, 0x100), (0x1b89, 1)] {
            sprite(ctx, i, rows);
        }
        paint(ctx);
        let r = rows_of(ctx, corner(c), 0x1b78);
        (r.first().copied(), r.last().copied())
    };
    assert_eq!(rows(0x90, 0), (Some(0x38), Some(0x99)));
    assert_eq!(rows(0x90, 2), (Some(0x38), Some(0x9b)));
    // Never above the screen's top, and only the remainder of 3 of the table value counts.
    assert_eq!(rows(0xc8, 4), (Some(0), Some(0x9a)));
}

#[test]
fn the_storage_shows_fill_level_and_work() {
    let c = &CASES[3];
    let shown = |level: u8, fill: u8, working: u8, rising: u8| {
        let mut b = case_world(c, 5, 200);
        let ctx = &mut b.ctx();
        man(ctx);
        rec().set_level(ctx, level);
        rec().set_training_active(ctx, working);
        rec().set_level_rising(ctx, rising);
        Storage::at(0).set_fill(ctx, fill);
        paint(ctx);
        let seen = read(ctx, corner(c));
        let at = |x: i32, y: i32| seen.iter().find(|p| (p.0, p.1) == (x, y)).map(|p| p.2);
        (at(0x15, 0x10), at(0x40, 0x29), at(0x40, 0x26), at(0xc, 0x2e))
    };
    assert_eq!(shown(7, 4, 0, 0), (Some(0x1be3), Some(0x1bd6), None, Some(0x1bd7)));
    assert_eq!(shown(8, 0, 1, 0), (Some(0x1bdf), None, Some(0x1be9), Some(0x1bde)));
    assert_eq!(shown(0xf, 0, 0, 0), (Some(0x1bdf), None, Some(0x1bf0), Some(0x1bd7)));
    assert_eq!(shown(0xf, 0, 0, 1), (Some(0x1bdf), None, Some(0x1bf6), Some(0x1bd7)));
}

/// The offsets of the finished picture of `c` with a unit, after `set` changed the record.
fn manned_with(c: &Case, set: impl FnOnce(&mut Ctx)) -> Vec<(i32, i32, u16)> {
    let mut b = case_world(c, 5, 200);
    let ctx = &mut b.ctx();
    man(ctx);
    set(ctx);
    paint(ctx);
    read(ctx, corner(c)).into_iter().map(|p| (p.0, p.1, p.2)).collect()
}

#[test]
fn the_flag_waves_when_working_or_by_chance() {
    const RECORD: u32 = 0x95_0000;
    let flag = |seed: u32, working: u8| {
        let seen = manned_with(&CASES[5], |ctx| {
            // `crt_rand`'s record.
            ctx.wr32(crate::crt::stdio::ERR_RECORD, 0x48_e7c7);
            ctx.wr32(0x52_2244, RECORD);
            ctx.wr32(RECORD + 0xc, seed);
            rec().set_training_active(ctx, working);
            SHAKE_TABLE.set(ctx, 0, 1);
        });
        let at = |x: i32, y: i32| seen.iter().find(|p| (p.0, p.1) == (x, y)).map(|p| p.2);
        (at(0x32, -0x30), at(0x27, 0x5c))
    };
    let draw_of = |seed: u32| (seed.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039) >> 16) & 0x7fff;
    let still = (1..).find(|&s| draw_of(s) % 800 != 0).unwrap();
    let waves = (1..).find(|&s| draw_of(s) % 800 == 0).unwrap();
    assert_eq!(flag(still, 0), (Some(0x1c0b), Some(0x1c33)));
    assert_eq!(flag(waves, 0).0, Some(0x1c12));
    assert_eq!(flag(still, 1).0, Some(0x1c12));
}

#[test]
fn flickering_pieces_hold_still_most_of_the_time() {
    let pieces = |a: u8, b: u8| {
        let seen = manned_with(&CASES[13], |ctx| {
            SHAKE_TABLE.set(ctx, 0, a);
            SHAKE_TABLE.set(ctx, 1, b);
        });
        (seen[1].2, seen[2].2)
    };
    assert_eq!(pieces(1, 1), (0x1caa, 0x1cac));
    assert_eq!(pieces(20, 1), (0x1cab, 0x1cac));
    assert_eq!(pieces(1, 5), (0x1caa, 0x1cad));
}

#[test]
fn a_working_building_cycles_its_last_piece() {
    let seen = manned_with(&CASES[6], |ctx| rec().set_training_active(ctx, 1));
    // (tile 0x305 + the loop dword 0x122) % 3 = 1.
    assert!(seen.contains(&(0x44, 3, 0x1c50)), "{seen:x?}");
}

#[test]
fn a_working_building_in_state_4_shows_its_work_frames_first() {
    let c = &CASES[6];
    let mut plain = case_world(c, 4, 200);
    let ctx = &mut plain.ctx();
    rec().set_field_7e(ctx, 1);
    rec().set_tag(ctx, 0xb);
    // The frames are moved right into their clip, which starts 0x3d left of the tile.
    rec().set_field_80(ctx, 0x20);
    man(ctx);
    let edi = Y - 0x2f;
    parts::draw_charged_work(ctx, X as u32, Y, ID as u32, edi);
    let work = drawn(ctx);
    assert!(!work.is_empty());
    let mut full = case_world(c, 4, 200);
    let full = &mut full.ctx();
    rec().set_field_7e(full, 1);
    rec().set_tag(full, 0xb);
    rec().set_field_80(full, 0x20);
    man(full);
    paint(full);
    let seen = drawn(full);
    assert!(work.iter().all(|p| seen.contains(p) || (p.1 as i32) < 0), "work frames missing");
    // The same building finished in state 5 does not show them.
    clear_screen(ctx);
    rec().set_state(ctx, 5);
    paint(ctx);
    assert_ne!(drawn(ctx), seen);
}

#[test]
fn a_kind_0x14_building_also_draws_its_scaffold() {
    let c = &CASES[12];
    let scaffold = |kind: u8| {
        let mut b = case_world(c, 5, 200);
        let ctx = &mut b.ctx();
        man(ctx);
        rec().set_kind(ctx, kind);
        rec().set_field_82(ctx, 200);
        paint(ctx);
        read(ctx, corner(c)).into_iter().filter(|p| (p.0, p.1) == (0xa, -0x29)).collect::<Vec<_>>()
    };
    // At level 200 with a unit the top piece, over the tinted scaffold, is animated by the tick
    // and the tile: (0x13 + 0x305) & 7 = 0.
    assert_eq!(scaffold(0x14), [(0xa, -0x29, 0x1ca0, How::P)]);
    assert_eq!(scaffold(0xf), []);
}

#[test]
fn a_building_being_built_below_100_needs_no_unit() {
    // 0x390 draws the finished picture from 100 percent, without darkening.
    let c = &CASES[9];
    let mut b = case_world(c, 2, 300);
    let ctx = &mut b.ctx();
    paint(ctx);
    assert_eq!(read(ctx, corner(c)), all(How::P, &[(0, 0, 0x1c70)]));
}

#[test]
fn the_level_and_set_pick_the_frames_of_the_two_set_pictures() {
    let seen = manned_with(&CASES[15], |ctx| rec().set_field_8a(ctx, 3));
    assert_eq!(seen, [(-6, -0x19, 0x1cda)]);
    let seen = manned_with(&CASES[18], |ctx| {
        rec().set_field_8a(ctx, 3);
        rec().set_level(ctx, 1);
    });
    assert_eq!(seen, [(-0xd, -0x14, 0x1fd7), (0, 0, 0x1d55)]);
    let seen = manned_with(&CASES[18], |ctx| rec().set_field_8a(ctx, 3));
    assert_eq!(seen, [(0, 0, 0x1d56)]);
}

#[test]
fn the_four_gauges_switch_frames_above_their_thresholds() {
    let gauges = |a: u16, b: u16, c: u16, d: u16| {
        let seen = manned_with(&CASES[17], |ctx| {
            rec().set_field_7c(ctx, a);
            rec().set_field_80(ctx, b);
            rec().set_field_82(ctx, c);
            rec().set_field_7e(ctx, d);
        });
        let at = |x: i32| seen.iter().find(|p| p.0 == x && p.1 != 0).map(|p| p.2);
        [at(0xf), at(0x4b), at(0x5e), at(0x30)].map(Option::unwrap)
    };
    assert_eq!(gauges(0xfa, 0x7d, 0xb4, 0x50), [0x1cb8, 0x1cba, 0x1cbc, 0x1cbe]);
    assert_eq!(gauges(0xfb, 0x7e, 0xb5, 0x51), [0x1cb7, 0x1cb9, 0x1cbb, 0x1cbd]);
    // Only the first is unsigned.
    assert_eq!(gauges(0x8000, 0x8000, 0x8000, 0x8000), [0x1cb7, 0x1cba, 0x1cbc, 0x1cbe]);
}

#[test]
fn a_hidden_building_is_not_drawn() {
    let painted = |owner: u8, state: u8, seen: u8, fog: u8| {
        let mut b = case_world(&CASES[0], state, 200);
        let ctx = &mut b.ctx();
        rec().set_owner(ctx, owner);
        rec().set_watch(ctx, 0, seen);
        // A collapsing building at full height: at 0 it has sunk below its clip.
        rec().set_field_84(ctx, 0xc8);
        ctx.wr8(PLANE + TILE as u32, fog);
        paint(ctx);
        !drawn(ctx).is_empty()
    };
    assert!(painted(0, 5, 0, 0));
    assert!(!painted(1, 5, 0, 0));
    assert!(painted(1, 3, 0, 0));
    assert!(painted(1, 5, 1, 0));
    assert!(!painted(1, 5, 1, 0x10));
    assert!(!painted(0, 5, 0, 0x10));
}

#[test]
fn tiles_without_a_picture_or_a_building_draw_nothing_and_keep_the_view() {
    for (image, occupant) in [(0x2cc, 0x8000 | ID << 5), (0x2cb, 0)] {
        let mut b = world(image);
        let ctx = &mut b.ctx();
        ctx.wr16(OCCUPANT + TILE as u32 * 2, occupant);
        paint(ctx);
        assert_eq!(drawn(ctx), []);
        assert_eq!(VIEW_RECT_WORDS.map(|i| ctx.rd16(VIEW_RECT + i * 2)), [0, 599, 0, 799]);
    }
}

const VIEW_RECT_WORDS: [u32; 4] = [0, 1, 2, 3];

#[test]
fn the_view_is_restored_after_a_picture() {
    let mut b = case_world(&CASES[0], 2, 50);
    let ctx = &mut b.ctx();
    paint(ctx);
    assert_eq!(VIEW_RECT_WORDS.map(|i| ctx.rd16(VIEW_RECT + i * 2)), [0, 599, 0, 799]);
}

#[test]
fn a_marker_tile_shows_the_rising_piece_of_its_building() {
    let shown = |class: u8, variant: u16, progress: u16| {
        let mut b = world(0);
        let ctx = &mut b.ctx();
        ctx.wr8(CLASS + TILE as u32, class);
        rec().set_field_7c(ctx, variant);
        rec().set_level(ctx, 3);
        rec().set_progress(ctx, progress);
        paint(ctx);
        read(ctx, (X as i32, Y as i32)).into_iter().map(|p| (p.0, p.1, p.2)).collect::<Vec<_>>()
    };
    assert_eq!(shown(0xfe, 6, 100), [(0, 0, 0x1cc6)]);
    assert_eq!(shown(0xfd, 0, 100), [(0, 0, 0x1d9b)]);
    assert_eq!(shown(0xfd, 1, 100), [(5, 4, 0x1dbb)]);
    // At 50 percent the top 16 rows are clipped off.
    assert_eq!(shown(0xfe, 6, 50), []);
    assert_eq!(shown(0xfd, 1, 50), []);
}

#[test]
fn a_marker_tile_without_a_building_draws_nothing() {
    let mut b = world(0);
    let ctx = &mut b.ctx();
    ctx.wr8(CLASS + TILE as u32, 0xfe);
    ctx.wr16(OCCUPANT + TILE as u32 * 2, 0);
    paint(ctx);
    assert_eq!(drawn(ctx), []);
}

/// The corner marks and the build bar drawn on the 0x2cb picture of a building of clan `owner`,
/// selected by that clan when `selected`, shown by the panel when `gauge`.
fn marks(owner: u8, held: bool, selected: bool, gauge: bool, state: u8, kind: u8) -> (usize, bool) {
    let mut b = case_world(&CASES[0], state, 200);
    let ctx = &mut b.ctx();
    rec().set_owner(ctx, owner);
    rec().set_kind(ctx, kind);
    rec().set_watch(ctx, 0, 1);
    if held {
        man(ctx);
    }
    if selected {
        CLAN_BUILDING.set(ctx, owner as u32, ID);
    }
    if gauge {
        GAUGE_BUILDING.set(ctx, ID);
    }
    // The corner marks are clipped by nothing: their frame sprite is 3 by 1.
    paint(ctx);
    let seen = read(ctx, (0, 0));
    let corners = seen.iter().filter(|p| (0x2a77..=0x2a7a).contains(&p.2)).count();
    (corners, seen.iter().any(|p| p.2 == 0x2a7b))
}

#[test]
fn the_selected_building_of_the_shown_clan_gets_marks_and_a_bar() {
    assert_eq!(marks(0, true, true, false, 5, 1), (4, true));
    // In the panel but not selected: the bar only.
    assert_eq!(marks(0, true, false, true, 5, 1), (0, true));
    assert_eq!(marks(0, true, false, false, 5, 1), (0, false));
    // Another clan's selection shows nothing.
    assert_eq!(marks(1, true, true, false, 5, 1), (0, false));
    assert_eq!(marks(1, true, false, true, 5, 1), (0, false));
    // Neither without a unit nor while collapsing.
    assert_eq!(marks(0, false, true, true, 5, 1), (0, false));
    assert_eq!(marks(0, true, true, true, 3, 1), (0, false));
}

#[test]
fn a_type_0x11_building_shows_its_bar_without_a_unit() {
    assert_eq!(marks(0, false, false, true, 5, 0x11), (0, true));
    assert_eq!(marks(0, false, false, false, 5, 0x11), (0, false));
    assert_eq!(marks(1, false, false, true, 5, 0x11), (0, false));
    assert_eq!(marks(0, false, false, true, 5, 0x10), (0, false));
}

#[test]
fn a_store_over_its_limit_shows_no_other_building_under_c43() {
    let shown = |fixed: bool| {
        let mut b = case_world(&CASES[3], 5, 200);
        if fixed {
            b.rules = crate::rules::Profile::Fixed.into();
        }
        let ctx = &mut b.ctx();
        man(ctx);
        let s = Storage::at(0);
        s.set_count(ctx, 1);
        s.set_capacity(ctx, 100);
        crate::layout::economy::stock(0, 1).set_amount(ctx, 9999);
        crate::buildings::upkeep::refresh_fill(ctx, 0);
        paint(ctx);
        read(ctx, corner(&CASES[3])).iter().find(|p| (p.0, p.1) == (0x15, 0x10)).map(|p| p.2)
    };
    // 0x1c94 on are the pictures of image 0x3ce.
    assert_eq!((shown(false), shown(true)), (Some(0x1c9a), Some(0x1be6)));
}
