//! The feature sprite of a map tile, drawn by the tile pass of the map view (`0x41068e`, P3-025).

use crate::layout::TICK_COUNTER;
use crate::layout::map::{TILE_AUX_PTR, TILE_CLASS_PTR};
use crate::layout::units::LIST_OWNER;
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
#[port(0x410085, abi = "eax=x:u16, edx=y:u16, ebx=tile:u32", check = 0x3396_c996, clobbers = "eax, edx, ebx, eflags")]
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::{FOG_MAPS, PLANE_PTRS, VIEW_RECT};
    use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, SPRITE_TABLE};
    use crate::port::testing::FlatBackend;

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
}
