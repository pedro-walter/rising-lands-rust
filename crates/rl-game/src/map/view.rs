//! Drawing the terrain of the view (P3-029).

use crate::layout::map::{RECORD_FIELD, TILE_IMAGES_PTR, VIEW_H, VIEW_W};
use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, VIEW_LIMITS};
use crate::layout::units::LIST_OWNER;
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::map::{self, decor, tiles};
use crate::port::{Ctx, Mem, port};
use crate::sprites;

/// Guest `0x41068e`: draws the tiles of the view. The first tile index is `x + off + ((y + off)
/// << 8)` (a word, `off` the signed [`VIEW_OFFSET_BYTE`]); rows and columns are the view size
/// less twice `off`, each tile 32 by 32 pixels starting `off` tiles in on the screen. A tile
/// whose terrain image exists but whose tile is not revealed uses the fog sprite
/// `0x15d + ((tile >> 8) % 8) * 8 + tile % 8`, every other tile its own image word; the sprite is
/// then passed through [`map::fog_tile_sprite`], copied to the screen and followed by the tile's
/// feature ([`decor::draw_tile_feature`]).
#[port(0x41068e, frame = 0x2c, abi = "eax=x:u16, edx=y:u16", check = 0xb3cb_c5b2, clobbers = "eax, edx, eflags")]
pub fn draw_view_tiles(ctx: &mut Ctx, x: u16, y: u16) {
    let off = VIEW_OFFSET_BYTE.get(ctx) as i8 as i32;
    let off16 = off as u16;
    let mut tile = x.wrapping_add(off16).wrapping_add(y.wrapping_add(off16) << 8);
    let mut img = TILE_IMAGES_PTR.get(ctx).wrapping_add(tile as u32 * 2);
    let limit0 = ctx.rd16(VIEW_LIMITS) as u32;
    let shifted = (off << 5) as u32;
    let mut row_dst = SCREEN_BUFFER.get(ctx).wrapping_add(shifted.wrapping_mul(limit0)).wrapping_add(shifted);
    let mut y_pix: u16 = off16 << 5;
    let mut r: u16 = 0;
    loop {
        let off = VIEW_OFFSET_BYTE.get(ctx) as i8 as i32;
        if r as i32 >= VIEW_H.get(ctx) as i32 - 2 * off {
            return;
        }
        let mut dst = row_dst;
        let mut x_pix: u16 = (VIEW_OFFSET_BYTE.get(ctx) as i8 as u16) << 5;
        let mut c: u16 = 0;
        loop {
            let off = VIEW_OFFSET_BYTE.get(ctx) as i8 as i32;
            let cols = VIEW_W.get(ctx) as i32 - 2 * off;
            if c as i32 >= cols {
                row_dst = row_dst.wrapping_add(SCREEN_STRIDE.get(ctx) << 5);
                img = img.wrapping_add((0x100u32.wrapping_sub(cols as u32)).wrapping_mul(2));
                let off16 = VIEW_OFFSET_BYTE.get(ctx) as i8 as u16;
                let step = 0x100u16.wrapping_sub((VIEW_W.get(ctx)).wrapping_sub(off16.wrapping_mul(2)));
                tile = tile.wrapping_add(step);
                y_pix = y_pix.wrapping_add(0x20);
                break;
            }
            let t = tile as u32;
            let sprite_in = if map::tile_has_terrain_image(ctx, t) as u8 != 0
                && tiles::fog_revealed(ctx, t, LIST_OWNER.get(ctx)) as u8 == 0
            {
                let a = (t % 0x100) % 8;
                let b = (t >> 8) % 8;
                (b * 8 + a + 0x15d) & 0xffff
            } else {
                ctx.rd16(img) as u32
            };
            let sprite = map::fog_tile_sprite(ctx, sprite_in, tile) & 0xffff;
            let record = ctx.rd32(RECORD_FIELD.get(ctx).wrapping_add(sprite * 4).wrapping_sub(4));
            let src = ctx.rd32(record.wrapping_add(8));
            img = img.wrapping_add(2);
            tile = tile.wrapping_add(1);
            sprites::put_tile(ctx, dst, src);
            decor::draw_tile_feature(ctx, x_pix, y_pix, t);
            dst = dst.wrapping_add(0x20);
            x_pix = x_pix.wrapping_add(0x20);
            c = c.wrapping_add(1);
        }
        r = r.wrapping_add(1);
    }
}
