//! The feature sprite of a map tile, drawn by the tile pass of the map view (`0x41068e`, P3-025),
//! and the object on a tile (`0x415acf`, P3-026).

use crate::layout::TICK_COUNTER;
use crate::layout::map::{TILE_AUX_PTR, TILE_CLASS_PTR};
use crate::layout::units::LIST_OWNER;
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::map::tiles;
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};

fn class(ctx: &Ctx, tile: u16) -> u8 {
    ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32))
}

fn aux(ctx: &Ctx, tile: u16) -> u8 {
    ctx.rd8(TILE_AUX_PTR.get(ctx).wrapping_add(tile as u32))
}

fn draw(ctx: &mut Ctx, x: u16, y: u16, index: u16) {
    sprites::draw_clipped(ctx, x, y, index, 1);
}

/// Guest `0x410085`: the feature of map tile `tile` with its corner at (`x`, `y`), when the
/// viewing clan has the tile's low plane bits clear. The tile class picks the sprite and its
/// offset; classes 0xc-0x16 have one sprite while the tile is revealed (fog) and another while
/// it is not. Classes 0x17-0x1a and 0x42-0x44 take their frame from the auxiliary plane, and
/// class 0x46 (owned by the viewing clan in that plane) animates with [`TICK_COUNTER`]; those
/// and class 0x36 are shaded over again while not revealed. Classes 0x1c-0x34 not listed above
/// draw sprite `0x293c` (revealed) or `0x297c` plus the class.
#[port(
    0x410085,
    frame = 0x1c,
    abi = "eax=x:u16, edx=y:u16, ebx=tile:u32",
    check = 0x3396_c996,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_tile_feature(ctx: &mut Ctx, x: u16, y: u16, tile: u32) {
    let t = tile as u16;
    let owner = LIST_OWNER.get(ctx);
    if tiles::plane_low5_clear(ctx, t as u32, owner) as u8 == 0 {
        return;
    }
    let owner = LIST_OWNER.get(ctx);
    let revealed = tiles::fog_revealed(ctx, t as u32, owner) as u8 != 0;
    let pick = |a: u16, b: u16| if revealed { a } else { b };
    let c = class(ctx, t);
    match c {
        0xc => draw(ctx, x, y, pick(0x294d, 0x298d)),
        0xd => draw(ctx, x.wrapping_add(0x10), y.wrapping_add(0x10), pick(0x294e, 0x298e)),
        0xe => draw(ctx, x, y, pick(0x294f, 0x298f)),
        0xf => draw(ctx, x.wrapping_add(0x12), y.wrapping_add(0xb), pick(0x2950, 0x2990)),
        0x10 => draw(ctx, x.wrapping_add(0x12), y, pick(0x2951, 0x2991)),
        0x11 => draw(ctx, x.wrapping_add(0x12), y.wrapping_add(0x19), pick(0x2952, 0x2992)),
        0x12 => draw(ctx, x, y.wrapping_add(0x19), pick(0x2953, 0x2993)),
        0x13 => draw(ctx, x, y, pick(0x2954, 0x2994)),
        0x14 => draw(ctx, x, y, pick(0x2955, 0x2995)),
        0x15 => draw(ctx, x.wrapping_sub(3), y.wrapping_sub(5), pick(0x2956, 0x2996)),
        0x16 => draw(ctx, x.wrapping_sub(1), y.wrapping_sub(1), pick(0x2957, 0x2997)),
        0x17..=0x1a => {
            let base: u16 = match c {
                0x17 => 0x2385,
                0x18 => 0x2395,
                0x19 => 0x23a5,
                _ => 0x23b5,
            };
            draw(ctx, x, y, base + aux(ctx, t) as u16);
            if !revealed {
                let index = base + aux(ctx, t) as u16;
                runs::shade_a(ctx, x, y, index, 1);
            }
        }
        0x36 => {
            let x = x.wrapping_sub(4);
            draw(ctx, x, y, 0x2a47);
            if !revealed {
                runs::shade_a(ctx, x, y, 0x2a47, 1);
            }
        }
        0x42..=0x44 => {
            let x = if c == 0x42 { x.wrapping_sub(4) } else { x };
            let base = ((c as u16).wrapping_sub(0x42) << 4).wrapping_add(0x2a47);
            draw(ctx, x, y, base.wrapping_add((aux(ctx, t) / 2) as u16));
            if !revealed {
                let index = base.wrapping_add((aux(ctx, t) / 2) as u16);
                runs::shade_a(ctx, x, y, index, 1);
            }
        }
        0x46 => {
            if LIST_OWNER.get(ctx) != aux(ctx, t) {
                return;
            }
            let (x, y) = (x.wrapping_add(8), y.wrapping_add(8));
            let frame = |ctx: &Ctx| 0x2375 + ((tile as u16).wrapping_add(ctx.rd16(TICK_COUNTER.addr)) & 0xf);
            let index = frame(ctx);
            draw(ctx, x, y, index);
            if !revealed {
                let index = frame(ctx);
                runs::shade_a(ctx, x, y, index, 1);
            }
        }
        _ => {
            let c = class(ctx, t);
            if (0x1c..0x35).contains(&c) {
                draw(ctx, x, y, pick(0x293c, 0x297c) + c as u16);
            }
        }
    }
}

/// One sprite of [`draw_tile_object`]: drawn plain or through [`runs::shade_a`], at an offset
/// from the tile corner, with index `base + aux` (`base` by whether the tile is revealed).
#[derive(Clone, Copy)]
enum Piece {
    /// Plain, `(dx, dy, revealed base, fogged base)`.
    Plain(i16, i16, u16, u16),
    /// Shaded, `(dx, dy, base)`.
    Shade(i16, i16, u16),
}

/// The pieces of the multi-sprite objects of [`draw_tile_object`] (tile classes 1-0xb).
fn object_pieces(class: u8) -> &'static [Piece] {
    use Piece::{Plain as P, Shade as S};
    match class {
        1 => &[P(2, -0x1b, 0x291d, 0x2979), S(9, 0xd, 0x2939)],
        2 => &[P(-4, -0x24, 0x2919, 0x2975), S(6, 0x15, 0x2935)],
        3 => &[P(-3, -0x53, 0x2915, 0x2971), S(0x10, 6, 0x2931)],
        4 => &[P(3, -0x59, 0x2915, 0x2971), S(0x16, 0, 0x2931), P(-3, -0x13, 0x291d, 0x2979), S(4, 0x15, 0x2939)],
        5 => &[
            P(-4, -0x5b, 0x2915, 0x2971),
            S(0xf, -2, 0x2931),
            P(-7, -0x18, 0x291d, 0x2979),
            S(0, 0x10, 0x2939),
            P(0xf, -0x22, 0x2919, 0x2975),
            S(0x19, 0x17, 0x2935),
        ],
        6 => &[P(-4, -0x19, 0x2929, 0x2985), S(9, 0x10, 0x2945)],
        7 => &[P(-7, -0x2b, 0x2925, 0x2981), S(0xe, 0xe, 0x2941)],
        8 => &[P(-0xb, -0x41, 0x2921, 0x297d), S(0xc, 0xd, 0x293d)],
        9 => &[P(-0xf, -0x4b, 0x2921, 0x297d), S(8, 3, 0x293d), P(7, -0x11, 0x2929, 0x2985), S(0x14, 0x18, 0x2945)],
        0xa => &[
            P(-7, -0x4a, 0x2921, 0x297d),
            S(0x10, 4, 0x293d),
            P(-0x12, -0x28, 0x2925, 0x2981),
            S(3, 0x11, 0x2941),
            P(0xb, -0x11, 0x2929, 0x2985),
            S(0x18, 0x18, 0x2945),
        ],
        0xb => &[P(-5, -0x24, 0x292d, 0x2989), S(0xe, 0xe, 0x2949)],
        _ => &[],
    }
}

/// The single sprites of tile classes 0x38-0x41 in [`draw_tile_object`]: `(dx, dy, base)`,
/// index `base + aux % 32`.
fn frame_pieces(class: u8) -> &'static [(i16, i16, u16)] {
    match class {
        0x38 | 0x3b => &[(0xb, 4, 0x1ff5)],
        0x39 => &[(0xb, -0xb, 0x2015)],
        0x3a => &[(0xb, -0x12, 0x2035)],
        0x3c => &[(0xb, -0xb, 0x2015), (0x1c, 0xf, 0x1ff5)],
        0x3d => &[(0, 0, 0x1ff5), (0xb, -0x12, 0x2035), (0x1c, 8, 0x2015)],
        0x3e => &[(0, 0, 0x2075)],
        0x3f => &[(-0xa, 0, 0x2075)],
        0x40 => &[(-0x14, 0, 0x2095)],
        0x41 => &[(-0x18, -0x10, 0x20b5)],
        _ => &[],
    }
}

/// Guest `0x415acf`: the object on map tile `tile` with the tile's corner at (`x`, `y`), when
/// the viewing clan has the tile's low plane bits clear; the auxiliary plane byte `aux` picks
/// its frame. Classes 1-0xb are trees and the like: plain sprites (one set while the tile is
/// revealed, another while not) each with a shaded sprite beside it. Classes 0x38-0x41 are one
/// to three sprites of frame `aux % 32`. Classes 0x1b and 0x37 are two shaded sprites (through
/// [`runs::shade_b`] and [`runs::shade_a`]): frame `aux` raised by `aux` less the parity of the
/// next [`SHAKE_TABLE`] entry, then frame `(aux + 3) % 16` in place. Other classes draw nothing.
#[port(0x415acf, abi = "eax=x:u32, edx=y:u32, ebx=tile:u32", check = 0x6c95_9051, clobbers = "eax, edx, ebx, eflags")]
pub fn draw_tile_object(ctx: &mut Ctx, x: u32, y: u32, tile: u32) {
    let t = tile as u16;
    // Four saved registers and 0x10 bytes of locals: x at +0, a sprite at +4, the tile at +8 and
    // the revealed flag at +0xc.
    ctx.with_stack(0x20, |ctx, esp| {
        ctx.wr32(esp, x);
        ctx.wr32(esp + 8, tile);
        ctx.wr8(esp + 0xc, 0);
        let owner = LIST_OWNER.get(ctx);
        if tiles::plane_low5_clear(ctx, t as u32, owner) as u8 == 0 {
            return;
        }
        let owner = LIST_OWNER.get(ctx);
        let revealed = tiles::fog_revealed(ctx, t as u32, owner) as u8 != 0;
        if revealed {
            ctx.wr8(esp + 0xc, 1);
        }
        let (x, y) = (x as u16, y as u16);
        let at = |dx: i16, dy: i16| (x.wrapping_add(dx as u16), y.wrapping_add(dy as u16));
        let c = class(ctx, t);
        match c {
            0x1b | 0x37 => {
                let shade = if c == 0x1b { runs::shade_b } else { runs::shade_a };
                let first = (aux(ctx, t) as u32 + 0x23c5) & 0xffff;
                ctx.wr32(esp + 4, first);
                let i = SHAKE_INDEX.get(ctx);
                let parity = SHAKE_TABLE.get(ctx, i as u32) % 2;
                SHAKE_INDEX.set(ctx, i.wrapping_add(1));
                let rise = (aux(ctx, t) as u16).wrapping_sub(parity as u16);
                shade(ctx, x, y.wrapping_sub(rise), first as u16, 1);
                let second = (aux(ctx, t) as u16 + 3) % 16 + 0x23c5;
                shade(ctx, x, y, second, 1);
            }
            0x38..=0x41 => {
                for &(dx, dy, base) in frame_pieces(c) {
                    let (px, py) = at(dx, dy);
                    draw(ctx, px, py, base + (aux(ctx, t) % 32) as u16);
                }
            }
            _ => {
                for &piece in object_pieces(c) {
                    match piece {
                        Piece::Plain(dx, dy, a, b) => {
                            let (px, py) = at(dx, dy);
                            let base = if revealed { a } else { b };
                            draw(ctx, px, py, base + aux(ctx, t) as u16);
                        }
                        Piece::Shade(dx, dy, base) => {
                            let (px, py) = at(dx, dy);
                            runs::shade_a(ctx, px, py, base + aux(ctx, t) as u16, 1);
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::{FOG_MAPS, PLANE_PTRS, VIEW_RECT};
    use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, SPRITE_TABLE};
    use crate::port::testing::{FlatBackend, clear_screen, drawn, sprite_screen};

    const SCREEN: u32 = 0x0070_0000;
    const STRIDE: u32 = 800;
    const CLASSES: u32 = 0x0080_0000;
    const AUX: u32 = 0x0081_0000;

    /// One-pixel sprites for every index in `0x2375..0x2a80`, each drawing its low byte (or 1
    /// for a low byte of 0), a full-screen clip and the class and auxiliary planes.
    fn setup(ctx: &mut Ctx) {
        SCREEN_STRIDE.set(ctx, STRIDE);
        SCREEN_BUFFER.set(ctx, SCREEN);
        SPRITE_TABLE.set(ctx, 0x0060_0000);
        let rec = 0x0062_0000;
        ctx.wr16(rec, 1);
        ctx.wr16(rec + 2, 1);
        for index in 0x2375u32..0x2a80 {
            let rec = 0x0062_0000 + index * 0x10;
            let px = 0x0061_0000 + index * 4;
            ctx.wr32(0x0060_0000 + (index - 1) * 4, rec);
            ctx.wr16(rec, 1);
            ctx.wr16(rec + 2, 1);
            ctx.wr32(rec + 8, px);
            ctx.wr8(px, 0xff);
            ctx.wr8(px + 1, (index as u8).max(1));
        }
        VIEW_RECT.set_coord_1(ctx, 599);
        VIEW_RECT.set_coord_3(ctx, 799);
        TILE_CLASS_PTR.set(ctx, CLASSES);
        TILE_AUX_PTR.set(ctx, AUX);
    }

    fn pixel(ctx: &Ctx, x: u32, y: u32) -> u8 {
        ctx.rd8(SCREEN + y * STRIDE + x)
    }

    /// Draws tile 5 of class `class` and aux byte `aux` at (100, 100) on a clear screen, and
    /// returns the pixel at (100 + dx, 100 + dy).
    fn feature(ctx: &mut Ctx, class: u8, aux: u8, dx: i32, dy: i32) -> u8 {
        for i in 0..STRIDE * 600 / 4 {
            ctx.wr32(SCREEN + i * 4, 0);
        }
        ctx.wr8(CLASSES + 5, class);
        ctx.wr8(AUX + 5, aux);
        draw_tile_feature(ctx, 100, 100, 5);
        pixel(ctx, (100 + dx) as u32, (100 + dy) as u32)
    }

    #[test]
    fn features_by_class() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        // Revealed: the fog bit 0x10 of the tile is clear.
        assert_eq!(feature(&mut ctx, 0xc, 0, 0, 0), 0x4d);
        assert_eq!(feature(&mut ctx, 0xd, 0, 0x10, 0x10), 0x4e);
        assert_eq!(feature(&mut ctx, 0x15, 0, -3, -5), 0x56);
        assert_eq!(feature(&mut ctx, 0x20, 0, 0, 0), 0x5c);
        assert_eq!(feature(&mut ctx, 0x17, 4, 0, 0), 0x89);
        assert_eq!(feature(&mut ctx, 0x18, 4, 0, 0), 0x99);
        assert_eq!(feature(&mut ctx, 0x19, 4, 0, 0), 0xa9);
        assert_eq!(feature(&mut ctx, 0x1a, 4, 0, 0), 0xb9);
        assert_eq!(feature(&mut ctx, 0x36, 0, -4, 0), 0x47);
        assert_eq!(feature(&mut ctx, 0x42, 4, -4, 0), 0x49);
        assert_eq!(feature(&mut ctx, 0x44, 6, 0, 0), 0x6a);
        TICK_COUNTER.set(&mut ctx, 0x13);
        // Frame (5 + 0x13) & 0xf = 8.
        assert_eq!(feature(&mut ctx, 0x46, 0, 8, 8), 0x7d);
        // Class 0x46 of another clan.
        assert_eq!(feature(&mut ctx, 0x46, 1, 8, 8), 0);
        // Not revealed.
        FOG_MAPS.set(&mut ctx, 0, 0x0082_0000);
        ctx.wr8(0x0082_0005, 0x10);
        assert_eq!(feature(&mut ctx, 0xc, 0, 0, 0), 0x8d);
        assert_eq!(feature(&mut ctx, 0xd, 0, 0x10, 0x10), 0x8e);
        assert_eq!(feature(&mut ctx, 0xe, 0, 0, 0), 0x8f);
        assert_eq!(feature(&mut ctx, 0xf, 0, 0x12, 0xb), 0x90);
        assert_eq!(feature(&mut ctx, 0x10, 0, 0x12, 0), 0x91);
        assert_eq!(feature(&mut ctx, 0x11, 0, 0x12, 0x19), 0x92);
        assert_eq!(feature(&mut ctx, 0x12, 0, 0, 0x19), 0x93);
        assert_eq!(feature(&mut ctx, 0x13, 0, 0, 0), 0x94);
        assert_eq!(feature(&mut ctx, 0x14, 0, 0, 0), 0x95);
        assert_eq!(feature(&mut ctx, 0x15, 0, -3, -5), 0x96);
        assert_eq!(feature(&mut ctx, 0x16, 0, -1, -1), 0x97);
        assert_eq!(feature(&mut ctx, 0x20, 0, 0, 0), 0x9c);
        assert_eq!(feature(&mut ctx, 0x40, 0, 0, 0), 0);
        assert_eq!(feature(&mut ctx, 0x3, 0, 0, 0), 0);
        assert_eq!(feature(&mut ctx, 0x45, 0, 0, 0), 0);
        // The frames are shaded over (with clear remap tables, to 0).
        for class in 0x17..=0x1a {
            assert_eq!(feature(&mut ctx, class, 2, 0, 0), 0);
        }
        assert_eq!(feature(&mut ctx, 0x36, 0, -4, 0), 0);
        assert_eq!(feature(&mut ctx, 0x43, 4, 0, 0), 0);
        assert_eq!(feature(&mut ctx, 0x46, 0, 8, 8), 0);
    }

    #[test]
    fn tiles_with_plane_bits_draw_nothing() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        PLANE_PTRS.set(&mut ctx, 0, 0x0083_0000);
        ctx.wr8(0x0083_0005, 1);
        assert_eq!(feature(&mut ctx, 0xc, 0, 0, 0), 0);
    }

    /// Draws the object of tile 5 of class `class` and aux byte `aux` at (100, 100) on a clear
    /// screen, and returns the pixel at (100 + dx, 100 + dy).
    fn object(ctx: &mut Ctx, class: u8, aux: u8, dx: i32, dy: i32) -> u8 {
        for i in 0..STRIDE * 600 / 4 {
            ctx.wr32(SCREEN + i * 4, 0);
        }
        ctx.wr8(CLASSES + 5, class);
        ctx.wr8(AUX + 5, aux);
        draw_tile_object(ctx, 100, 100, 5);
        pixel(ctx, (100 + dx) as u32, (100 + dy) as u32)
    }

    #[test]
    fn objects_by_class() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        for index in 0x1ff5u32..0x20e0 {
            let rec = 0x0062_0000 + index * 0x10;
            let px = 0x0061_0000 + index * 4;
            ctx.wr32(0x0060_0000 + (index - 1) * 4, rec);
            ctx.wr16(rec, 1);
            ctx.wr16(rec + 2, 1);
            ctx.wr32(rec + 8, px);
            ctx.wr8(px, 0xff);
            ctx.wr8(px + 1, index as u8);
        }
        // Revealed tree of class 1: its sprite 0x291d + aux up and right.
        assert_eq!(object(&mut ctx, 1, 2, 2, -0x1b), 0x1f);
        assert_eq!(object(&mut ctx, 5, 0, 0xf, -0x22), 0x19);
        assert_eq!(object(&mut ctx, 0xa, 1, -0x12, -0x28), 0x26);
        // Frames of classes 0x38-0x41 by aux % 32.
        assert_eq!(object(&mut ctx, 0x38, 0x21, 0xb, 4), 0xf6);
        assert_eq!(object(&mut ctx, 0x3d, 0, 0x1c, 8), 0x15);
        assert_eq!(object(&mut ctx, 0x41, 3, -0x18, -0x10), 0xb8);
        // Shaded pairs use a shake entry each.
        object(&mut ctx, 0x1b, 4, 0, 0);
        object(&mut ctx, 0x37, 4, 0, 0);
        assert_eq!(SHAKE_INDEX.get(&ctx), 2);
        // Another class draws nothing.
        assert_eq!(object(&mut ctx, 0x30, 0, 0, 0), 0);
        // Not revealed: the fogged sprite.
        FOG_MAPS.set(&mut ctx, 0, 0x0082_0000);
        ctx.wr8(0x0082_0005, 0x10);
        assert_eq!(object(&mut ctx, 1, 2, 2, -0x1b), 0x7b);
    }

    /// Every object class as the pieces it draws: (dx, dy, sprite), shaded ones with sprite 0.
    #[test]
    fn each_object_class_draws_its_pieces() {
        type Pieces = &'static [(i32, i32, u16)];
        let cases: [(u8, Pieces); 21] = [
            (1, &[(2, -0x1b, 0x291d), (9, 0xd, 0)]),
            (2, &[(-4, -0x24, 0x2919), (6, 0x15, 0)]),
            (3, &[(-3, -0x53, 0x2915), (0x10, 6, 0)]),
            (4, &[(3, -0x59, 0x2915), (0x16, 0, 0), (-3, -0x13, 0x291d), (4, 0x15, 0)]),
            (
                5,
                &[
                    (-4, -0x5b, 0x2915),
                    (0xf, -2, 0),
                    (-7, -0x18, 0x291d),
                    (0, 0x10, 0),
                    (0xf, -0x22, 0x2919),
                    (0x19, 0x17, 0),
                ],
            ),
            (6, &[(-4, -0x19, 0x2929), (9, 0x10, 0)]),
            (7, &[(-7, -0x2b, 0x2925), (0xe, 0xe, 0)]),
            (8, &[(-0xb, -0x41, 0x2921), (0xc, 0xd, 0)]),
            (9, &[(-0xf, -0x4b, 0x2921), (8, 3, 0), (7, -0x11, 0x2929), (0x14, 0x18, 0)]),
            (
                0xa,
                &[
                    (-7, -0x4a, 0x2921),
                    (0x10, 4, 0),
                    (-0x12, -0x28, 0x2925),
                    (3, 0x11, 0),
                    (0xb, -0x11, 0x2929),
                    (0x18, 0x18, 0),
                ],
            ),
            (0xb, &[(-5, -0x24, 0x292d), (0xe, 0xe, 0)]),
            (0x38, &[(0xb, 4, 0x1ff5)]),
            (0x39, &[(0xb, -0xb, 0x2015)]),
            (0x3a, &[(0xb, -0x12, 0x2035)]),
            (0x3b, &[(0xb, 4, 0x1ff5)]),
            (0x3c, &[(0xb, -0xb, 0x2015), (0x1c, 0xf, 0x1ff5)]),
            (0x3d, &[(0, 0, 0x1ff5), (0xb, -0x12, 0x2035), (0x1c, 8, 0x2015)]),
            (0x3e, &[(0, 0, 0x2075)]),
            (0x3f, &[(-0xa, 0, 0x2075)]),
            (0x40, &[(-0x14, 0, 0x2095)]),
            (0x41, &[(-0x18, -0x10, 0x20b5)]),
        ];
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        sprite_screen(&mut ctx, 0x1ff5..0x2a80);
        TILE_CLASS_PTR.set(&mut ctx, CLASSES);
        TILE_AUX_PTR.set(&mut ctx, AUX);
        for (class, pieces) in cases {
            clear_screen(&mut ctx);
            ctx.wr8(CLASSES + 5, class);
            ctx.wr8(AUX + 5, 1);
            draw_tile_object(&mut ctx, 100, 100, 5);
            let mut want: Vec<_> = pieces
                .iter()
                .map(|&(dx, dy, s)| {
                    let v = if s == 0 { 0x80 } else { ((s + 1) as u8).max(1) };
                    ((100 + dx) as u32, (100 + dy) as u32, v)
                })
                .collect();
            want.sort_by_key(|p| (p.1, p.0));
            assert_eq!(drawn(&ctx), want, "class {class:#x}");
        }
    }
}
