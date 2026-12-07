//! The screens of the game: switching the video mode, the map objects drawn in depth order and the
//! frame drawn for every screen id.

use crate::layout::map::{
    SCROLL_X, SCROLL_Y, TILE_CLASS_PTR, VIEW_H, VIEW_LIMIT_0, VIEW_LIMIT_1, VIEW_RECT, VIEW_W, VIEW_X, VIEW_Y,
};
use crate::layout::misc::*;
use crate::layout::multiplayer::GAME_DIR;
use crate::layout::sprites::{DEFAULT_TABLE_DIRTY, SCREEN_BUFFER};
use crate::layout::units::{LIST_OWNER, unit};
use crate::layout::video::{BLOCK_B, NUMBER_VALUE, VIEW_OFFSET_BYTE};
use crate::layout::{SCREEN_ID, TICK_COUNTER};
use crate::map::decor::draw_tile_object;
use crate::map::tiles::{fog_revealed, plane_low5_clear};
use crate::misc::slots::layout_slots;
use crate::port::{Ctx, Mem, Regs, port};
use crate::sprites::runs::draw_tinted;
use crate::sprites::{draw_clipped, fill_span_bytes, fill_span_clipped_d, outline_rect, put_rect};
use crate::units::map_draw::draw_unit_map;
use crate::units::records::in_use;
use crate::video::{
    count_frame, create_screen, lock_back, lock_primary, present, release_all, set_palette, unlock_back, unlock_primary,
};
pub mod change;

use crate::{buildings, hud, map, messages, minimap, misc, multiplayer, projectiles, research, savegame, text, trade};

/// The unported palette routine (`0x43ee31`), called with [`PALETTE_ARG`] in EAX.
const SET_PALETTE: u32 = 0x43ee31;
/// The unported routine `0x407dd3` that follows the tile object of every map tile.
const TILE_HOOK: u32 = 0x407dd3;
/// The unported routines `0x4581bc` (the frame of the busy screen), `0x45f618` (the part of the game
/// frame that runs every fifth tick) and `0x43ed0e` (screen 0xa).
const BUSY_FRAME: u32 = 0x4581bc;
const FIFTH_TICK: u32 = 0x45f618;
const SCREEN_A_CHECK: u32 = 0x43ed0e;
/// The `ShowCursor` import thunk.
const SHOW_CURSOR: u32 = 0x4938f8;

/// A word as the signed 32-bit value a `movsx` or a `sar 16` makes of it.
fn sx(v: u16) -> u32 {
    v as i16 as i32 as u32
}

/// The scroll byte of the view ([`VIEW_OFFSET_BYTE`], signed) times 32.
fn offset32(ctx: &Ctx) -> u16 {
    (VIEW_OFFSET_BYTE.get(ctx) as i8 as i16 as u16).wrapping_shl(5)
}

/// Guest `0x40f645`: switches the video mode (`large` for the 800 by 600 screen) in the window
/// `hwnd`: releases and creates the screens again, sets the palette and the slot layout 1, takes
/// the scroll byte from [`VIEW_OFFSET_SAVED`] (0 when not large), blanks both surfaces, paints the
/// picture of [`PICTURE_NAME`] on the back one, presents it and recomputes the view rectangle
/// ([`VIEW_RECT`]) from the scroll byte.
#[port(0x40f645, abi = "eax=hwnd:u32, edx=large:u8", check = 0xa57f_8ce6, clobbers = "eax, edx, eflags")]
pub fn switch_mode(ctx: &mut Ctx, hwnd: u32, large: u8) {
    // The frame: 2 saved registers and 4 bytes of locals.
    ctx.with_stack(0xc, |ctx, _| {
        release_all(ctx);
        create_screen(ctx, hwnd, large);
        let eax = PALETTE_ARG.get(ctx);
        ctx.call(SET_PALETTE, Regs { eax, ecx: 1, ..Regs::default() }, &[]);
        layout_slots(ctx, 1);
        let v = if large != 0 { VIEW_OFFSET_SAVED.get(ctx) } else { 0 };
        VIEW_OFFSET_BYTE.set(ctx, v);
        let b = lock_primary(ctx);
        SCREEN_BUFFER.set(ctx, b);
        let (l0, l1) = (VIEW_LIMIT_0.get(ctx), VIEW_LIMIT_1.get(ctx));
        fill_span_bytes(ctx, 0, 0, l0, l1, 2, 0);
        let b = SCREEN_BUFFER.get(ctx);
        unlock_primary(ctx, b);
        let b = lock_back(ctx);
        SCREEN_BUFFER.set(ctx, b);
        fill_span_bytes(ctx, 0, 0, 0x31f, 0x257, 2, 0);
        let b = SCREEN_BUFFER.get(ctx);
        savegame::load_picture(ctx, PICTURE_NAME, b);
        let b = SCREEN_BUFFER.get(ctx);
        unlock_back(ctx, b);
        present(ctx, 1);
        let off = offset32(ctx);
        let w = (VIEW_W.get(ctx).wrapping_shl(5)).wrapping_sub(1);
        let h = (VIEW_H.get(ctx).wrapping_shl(5)).wrapping_sub(1);
        VIEW_RECT.set_coord_2(ctx, off);
        VIEW_RECT.set_coord_0(ctx, off);
        VIEW_RECT.set_coord_3(ctx, w.wrapping_sub(off));
        VIEW_RECT.set_coord_1(ctx, h.wrapping_sub(off));
        DEFAULT_TABLE_DIRTY.set(ctx, 1);
    });
}

/// The name of the game screen picture, appended to [`GAME_DIR`] by [`reload_game_screen`].
const PLATGAME_PIE: u32 = 0x494d44;

/// Guest `0x474b08`: paints the game screen again: twice (once before and once after setting the
/// palette from [`PALETTE_ARG`]) the picture [`GAME_DIR`] + `platgame.pie` is loaded onto the
/// locked back surface, the view tiles are drawn at ([`VIEW_X`], [`VIEW_Y`]), the surface is
/// unlocked and the frame presented with its strip.
#[port(0x474b08, abi = "", check = 0x66c5_021f, clobbers = "eax, eflags")]
pub fn reload_game_screen(ctx: &mut Ctx) {
    // The frame: 4 saved registers and the 0x100-byte path, then each call's return address.
    ctx.with_stack(0x110, |ctx, path| {
        savegame::copy_str(ctx, path, GAME_DIR);
        savegame::append_str(ctx, path, PLATGAME_PIE);
        ctx.with_stack(4, |ctx, _| {
            for second in [false, true] {
                if second {
                    let colours = PALETTE_ARG.get(ctx);
                    set_palette(ctx, colours);
                }
                let b = lock_back(ctx);
                SCREEN_BUFFER.set(ctx, b);
                savegame::load_picture(ctx, path, b);
                let (x, y) = (VIEW_X.get(ctx), VIEW_Y.get(ctx));
                map::view::draw_view_tiles(ctx, x, y);
                let b = SCREEN_BUFFER.get(ctx);
                unlock_back(ctx, b);
                present(ctx, 1);
            }
        });
    });
}

/// Reads entry `i` of a word list in guest memory.
fn entry(ctx: &Ctx, list: u32, i: u16) -> u16 {
    ctx.rd16(list.wrapping_add(2 * i as u32))
}

/// Guest `0x416864`: draws the objects of the map view whose origin is the tile `(x0, y0)`, in
/// depth order. The units inside the view (and a margin) the list owner sees are collected and
/// sorted by tile, then by their mode byte. A first pass over the rows from `y0` draws, tile by
/// tile: the tile object, the unported hook `0x407dd3`, and the units of the tile whose mode is 0
/// (the units with another mode come first in the list and are skipped). A second pass, two rows
/// lower, draws the projectiles of the tile and then the units with another mode.
#[port(0x416864, abi = "eax=x0:u16, edx=y0:u16", check = 0xbeb0_8dac, clobbers = "eax, edx, eflags")]
pub fn draw_map_objects(ctx: &mut Ctx, x0: u16, y0: u16) {
    // The frame: 5 saved registers, 0x740 bytes of locals and the two arguments.
    ctx.with_stack(0x75c, |ctx, base| {
        let (units, plist) = (base + 8, base + 0x648);
        let (view_w, view_h) = (VIEW_W.get(ctx) as u32, VIEW_H.get(ctx) as u32);
        let mut count: u16 = 0;
        for slot in 0..0x320u16 {
            if ctx.direct(|ctx| in_use(ctx, slot)) == 0 {
                continue;
            }
            let tile = unit(ctx, slot as u32).tile(ctx);
            let owner = LIST_OWNER.get(ctx);
            if ctx.direct(|ctx| plane_low5_clear(ctx, tile as u32, owner)) & 0xff == 0
                || ctx.direct(|ctx| fog_revealed(ctx, tile as u32, owner)) & 0xff == 0
            {
                continue;
            }
            let (ux, uy) = ((tile & 0xff) as i16, (tile >> 8) as i16);
            if ux < x0 as i16 || uy < y0 as i16 {
                continue;
            }
            if ux as i32 >= x0 as i32 + view_w as i32 + 2 || uy as i32 >= y0 as i32 + view_h as i32 + 10 {
                continue;
            }
            ctx.wr16(units + 2 * count as u32, slot);
            count += 1;
        }
        // Selection sort by tile, then by mode byte (the first of equals stays first).
        let mut k: u16 = 0;
        while k < count {
            let mut min_idx = k;
            let mut min_pos = unit(ctx, entry(ctx, units, k) as u32).tile(ctx);
            let mut j = k + 1;
            while j < count {
                let u = unit(ctx, entry(ctx, units, j) as u32);
                let pos = u.tile(ctx);
                if min_pos > pos {
                    min_pos = pos;
                    min_idx = j;
                } else if min_pos == pos {
                    let m = unit(ctx, entry(ctx, units, min_idx) as u32).mode(ctx);
                    if u.mode(ctx) < m {
                        min_idx = j;
                    }
                }
                j += 1;
            }
            let (a, b) = (entry(ctx, units, k), entry(ctx, units, min_idx));
            ctx.wr16(units + 2 * k as u32, b);
            ctx.wr16(units + 2 * min_idx as u32, a);
            k += 1;
        }
        let pcount = ctx.direct(|ctx| projectiles::draw::collect_visible(ctx, plist)) & 0xffff;
        let mode_of = |ctx: &Ctx, c: u16| unit(ctx, entry(ctx, units, c) as u32).mode(ctx);

        // First pass.
        let mut c: u16 = 0;
        let mut row = y0 as u32;
        let mut py: u16 = 0;
        let mut t: u32 = ((y0 as u32) << 8).wrapping_add(x0 as u32);
        while (row & 0xffff) < view_h + y0 as u32 + 5 {
            let mut px: u16 = 0;
            let mut col = x0 as u32;
            while (col & 0xffff) < x0 as u32 + view_w + 8 {
                let tile = t & 0xffff;
                let class = ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile));
                if class != 0 {
                    let owner = LIST_OWNER.get(ctx);
                    if ctx.direct(|ctx| plane_low5_clear(ctx, tile, owner)) & 0xff != 0 {
                        ctx.direct(|ctx| draw_tile_object(ctx, sx(px), sx(py), tile));
                    }
                }
                let regs = Regs {
                    eax: sx(px),
                    edx: sx(py),
                    ebx: tile,
                    ecx: c as u32,
                    esi: count as u32,
                    edi: t,
                    ..Regs::default()
                };
                ctx.call(TILE_HOOK, regs, &[]);
                ctx.direct(|ctx| map::noop(ctx));
                while (c as i16 as i32) < count as i32 && mode_of(ctx, c) != 0 {
                    c += 1;
                }
                while (c as i16 as i32) < count as i32 {
                    let id = entry(ctx, units, c);
                    let u = unit(ctx, id as u32);
                    if u.tile(ctx) != t as u16 || u.mode(ctx) != 0 {
                        break;
                    }
                    c += 1;
                    ctx.direct(|ctx| draw_unit_map(ctx, px, py, id));
                }
                t = t.wrapping_add(1);
                col += 1;
                px = px.wrapping_add(0x20);
            }
            py = py.wrapping_add(0x20);
            row += 1;
            t = t.wrapping_add(0x100u32.wrapping_sub(view_w + 8));
        }

        // Second pass.
        let mut c: u16 = 0;
        let mut p: u32 = 0;
        let mut row = y0 as u32;
        let mut py: u16 = 0;
        let mut t: u32 = ((y0 as u32) << 8).wrapping_add(x0 as u32);
        while (row & 0xffff) < y0 as u32 + view_h + 10 {
            let mut px: u16 = 0;
            let mut col = x0 as u32;
            while (col & 0xffff) < x0 as u32 + view_w + 8 {
                while (p as i16 as i32) < pcount as i32 {
                    let id = ctx.rd16(plist.wrapping_add(2 * (p as i16 as i32 as u32)));
                    if ctx.direct(|ctx| projectiles::tile_of(ctx, id)) as u16 != t as u16 {
                        break;
                    }
                    p += 1;
                    ctx.direct(|ctx| projectiles::draw::draw(ctx, id));
                }
                while (c as i16 as i32) < count as i32 && mode_of(ctx, c) == 0 {
                    c += 1;
                }
                while (c as i16 as i32) < count as i32 {
                    let id = entry(ctx, units, c);
                    let u = unit(ctx, id as u32);
                    if u.tile(ctx) != t as u16 || u.mode(ctx) == 0 {
                        break;
                    }
                    c += 1;
                    ctx.direct(|ctx| draw_unit_map(ctx, px, py, id));
                }
                t = t.wrapping_add(1);
                col += 1;
                px = px.wrapping_add(0x20);
            }
            py = py.wrapping_add(0x20);
            row += 1;
            t = t.wrapping_add(0x100u32.wrapping_sub(view_w + 8));
        }
    });
}

/// Guest `0x417698`: draws one frame of the current screen ([`SCREEN_ID`]) on the back surface and
/// presents it. Screens 0, 1, 0x13 and 0x18 draw nothing; 6 and 7 are the lobby; 0xa asks the
/// unported `0x43ed0e` and switches to screen 2 ([`change::set_screen`]) when it says no; 0x11 and 0x17 are the research
/// screen; 0x12 is the game; 0x14 shows a centred text; 0x16 the busy frame, which goes back to
/// the game screen when the busy flag is off; every other id draws the animated menu background.
/// The five registers it saves are inputs: the research screen hands them to the scroll list
/// redraw, whose stale-stack residue depends on them.
#[port(
    0x417698,
    abi = "ebx=ebx:u32, ecx=ecx:u32, edx=edx:u32, esi=esi:u32, edi=edi:u32",
    check = 0x1f99_ed1f,
    clobbers = "eax, eflags"
)]
pub fn draw_frame(ctx: &mut Ctx, ebx: u32, ecx: u32, edx: u32, esi: u32, edi: u32) {
    // The frame: 6 saved registers and 4 bytes of locals.
    ctx.with_stack(0x1c, |ctx, _| match SCREEN_ID.get(ctx) {
        0 | 1 | 0x13 | 0x18 => {}
        6 | 7 => ctx.direct(|ctx| multiplayer::screen::draw(ctx)),
        0xa => {
            if ctx.call(SCREEN_A_CHECK, Regs { esi, ..Regs::default() }, &[]).eax & 0xff == 0 {
                let owner = LIST_OWNER.get(ctx);
                ctx.direct(|ctx| change::set_screen(ctx, owner, 2));
            }
        }
        0x11 | 0x17 => research_screen(ctx, ebx, ecx, edx, esi, edi),
        0x12 => game_frame(ctx),
        0x14 => text_screen(ctx),
        0x16 => busy_screen(ctx),
        _ => menu_screen(ctx),
    });
}

/// Unlocks the back surface and presents it with the second pass.
fn finish(ctx: &mut Ctx) {
    let b = SCREEN_BUFFER.get(ctx);
    ctx.direct(|ctx| unlock_back(ctx, b));
    ctx.direct(|ctx| present(ctx, 1));
}

/// The animated background of the menu screens, with the list on top.
fn menu_screen(ctx: &mut Ctx) {
    let b = ctx.direct(|ctx| lock_back(ctx));
    SCREEN_BUFFER.set(ctx, b);
    let r = RECORD_68.get(ctx);
    ctx.direct(|ctx| map::set_record_field(ctx, r));
    let t = ANIM_TICK.get(ctx);
    ctx.direct(|ctx| draw_clipped(ctx, 0x23, 0x86, (((t >> 1) & 0xf) + 1) as u16, 0));
    let t = ANIM_TICK.get(ctx);
    ctx.direct(|ctx| draw_clipped(ctx, 0x2be, 0, (((t >> 1) & 0xf) + 0x11) as u16, 0));
    let t = ANIM_TICK.get(ctx);
    ctx.direct(|ctx| draw_clipped(ctx, 0x210, 0x13b, (((t >> 1) & 7) + 0x21) as u16, 0));
    let r = RECORD_5C.get(ctx);
    ctx.direct(|ctx| map::set_record_field(ctx, r));
    ctx.direct(|ctx| multiplayer::draw_list(ctx));
    finish(ctx);
}

/// Screen 0x14: the view blanked with colour 2, and the text of [`SCREEN_TEXT`] centred on it.
fn text_screen(ctx: &mut Ctx) {
    let b = ctx.direct(|ctx| lock_back(ctx));
    SCREEN_BUFFER.set(ctx, b);
    let (l0, l1) = (VIEW_LIMIT_0.get(ctx), VIEW_LIMIT_1.get(ctx));
    ctx.direct_args(&[2, 1], |ctx| fill_span_bytes(ctx, 0, 0, l0.wrapping_sub(1), l1.wrapping_sub(1), 2, 1));
    ctx.direct_args(&[SCREEN_TEXT, 3, 0, 0], |ctx| text::draw_text_centred(ctx, 0, 0, l0, l1, SCREEN_TEXT, 3, 0, 0));
    finish(ctx);
}

/// Screen 0x16: the busy frame; back to the game screen when the busy flag is off.
fn busy_screen(ctx: &mut Ctx) {
    let b = ctx.direct(|ctx| lock_back(ctx));
    SCREEN_BUFFER.set(ctx, b);
    ctx.call(BUSY_FRAME, Regs::default(), &[]);
    let b = SCREEN_BUFFER.get(ctx);
    ctx.direct(|ctx| unlock_back(ctx, b));
    ctx.direct(|ctx| present(ctx, 0));
    if ctx.direct(|ctx| misc::small::byte_4e1b0e(ctx)) == 0 {
        SCREEN_ID.set(ctx, 0x12);
        let eax = PALETTE_ARG.get(ctx);
        ctx.call(SET_PALETTE, Regs { eax, ..Regs::default() }, &[]);
    }
}

/// Screens 0x11 and 0x17: the research screen, with the sprite of the research area of the list
/// owner (areas 0 to 3) animated on it.
fn research_screen(ctx: &mut Ctx, ebx: u32, ecx: u32, edx: u32, esi: u32, edi: u32) {
    let eax = PALETTE_ARG.get(ctx);
    ctx.call(SET_PALETTE, Regs { eax, ..Regs::default() }, &[]);
    let b = ctx.direct(|ctx| lock_back(ctx));
    SCREEN_BUFFER.set(ctx, b);
    ctx.direct(|ctx| misc::util::idle_loop(ctx));
    let r = RECORD_64.get(ctx);
    ctx.direct(|ctx| map::set_record_field(ctx, r));
    let owner = LIST_OWNER.get(ctx);
    let area = ctx.direct(|ctx| research::area(ctx, owner)) as u32;
    let t = ANIM_TICK.get(ctx) as u16;
    let (mut ebx, mut ecx, mut edx) = (ebx, ecx, edx);
    let sprite = match area {
        0 => Some((0x18d, 0x1e4, (t & 0xf) + 1)),
        1 => Some((0x262, 0x1db, (t & 0xf) + 0x21)),
        2 => Some((0x1fb, 0x1d9, (t & 0xf) + 0x11)),
        3 => Some((0x2cc, 0x1c7, (t & 0xf) + 0x31)),
        _ => None,
    };
    if let Some((x, y, index)) = sprite {
        ecx = ctx.direct(|ctx| draw_clipped(ctx, x, y, index, 0));
        (ebx, edx) = (index as u32, y as u32);
    }
    let r = RECORD_5C.get(ctx);
    ctx.direct(|ctx| map::set_record_field(ctx, r));
    // (it places stale words from the return address a real call pushes)
    ctx.with_stack(4, |ctx, ret| {
        ctx.wr32(ret, 0x417795);
        misc::util::redraw_scroll_list(ctx, ebx, ecx, edx, esi, edi);
    });
    finish(ctx);
}

/// Screen 0x12, the game: restores the screen under the step box, draws the map, the objects, the
/// rubber band, the counters, the panels and the pointer, presents the frame, shows or hides the
/// system cursor as the pointer leaves or enters the inner map area, and on the busy screen
/// change moves to screen 0x16.
// (the divisions panic on a zero divisor, as the original's does)
#[allow(clippy::manual_is_multiple_of)]
fn game_frame(ctx: &mut Ctx) {
    ctx.direct(|ctx| count_frame(ctx));
    let busy = ctx.direct(|ctx| misc::small::byte_4e1b0e(ctx)) != 0;
    if DEFAULT_TABLE_DIRTY.get(ctx) == 0 {
        let every = DRAW_EVERY.get(ctx) as u32;
        if TICK_COUNTER.get(ctx) % every != 0 {
            return;
        }
    }
    if VIEW_REFILL.get(ctx) != 0 && VIEW_LIMIT_0.get(ctx) == 0x320 {
        VIEW_REFILL.set(ctx, 0);
        let y1 = VIEW_H.get(ctx).wrapping_shl(5).wrapping_sub(1);
        let x1 = VIEW_W.get(ctx).wrapping_shl(5).wrapping_sub(1);
        let b = ctx.direct(|ctx| lock_primary(ctx));
        SCREEN_BUFFER.set(ctx, b);
        ctx.direct_args(&[2, 0], |ctx| fill_span_bytes(ctx, 0, 0, x1, y1, 2, 0));
        let b = SCREEN_BUFFER.get(ctx);
        ctx.direct(|ctx| unlock_primary(ctx, b));
        let b = ctx.direct(|ctx| lock_back(ctx));
        SCREEN_BUFFER.set(ctx, b);
        let y1 = VIEW_H.get(ctx).wrapping_shl(5).wrapping_sub(1);
        let x1 = VIEW_W.get(ctx).wrapping_shl(5).wrapping_sub(1);
        ctx.direct_args(&[2, 0], |ctx| fill_span_bytes(ctx, 0, 0, x1, y1, 2, 0));
        let b = SCREEN_BUFFER.get(ctx);
        ctx.direct(|ctx| unlock_back(ctx, b));
    }
    let b = ctx.direct(|ctx| lock_back(ctx));
    SCREEN_BUFFER.set(ctx, b);
    if STEP_BOX_SHOWN.get(ctx) != 0 {
        let (x, y) = (TEXT_BOX_X.get(ctx), TEXT_BOX_Y.get(ctx));
        let (w, h) = (TEXT_BOX_W.get(ctx), TEXT_BOX_H.get(ctx));
        let buf = BLOCK_B.get(ctx);
        if VIEW_LIMIT_0.get(ctx) == 0x280 {
            VIEW_LIMIT_0.set(ctx, 0x320);
            VIEW_LIMIT_1.set(ctx, 0x258);
            ctx.direct_args(&[buf], |ctx| put_rect(ctx, x, y, w, h, buf));
            VIEW_LIMIT_1.set(ctx, 0x1e0);
            VIEW_LIMIT_0.set(ctx, 0x280);
        } else {
            ctx.direct_args(&[buf], |ctx| put_rect(ctx, x, y, w, h, buf));
        }
        STEP_BOX_SHOWN.set(ctx, 0);
        DEFAULT_TABLE_DIRTY.set(ctx, 1);
        STEP_BOX_DIRTY.set(ctx, 0);
    }
    let (x, y) = (VIEW_X.get(ctx), VIEW_Y.get(ctx));
    ctx.direct(|ctx| map::view::draw_view_tiles(ctx, x, y));
    let (x, y) = (VIEW_X.get(ctx), VIEW_Y.get(ctx));
    ctx.direct(|ctx| draw_map_objects(ctx, x, y));
    if SELECTING.get(ctx) != 0 {
        let h32 = (VIEW_H.get(ctx) as i32) << 5;
        let y1 = h32.min(SELECTION_Y1.get(ctx) as i16 as i32);
        let w32 = (VIEW_W.get(ctx) as i32) << 5;
        let x1 = w32.min(SELECTION_X1.get(ctx) as i16 as i32);
        let (x0, y0) = (SELECTION_X0.get(ctx), SELECTION_Y0.get(ctx));
        ctx.direct_args(&[1, 1], |ctx| outline_rect(ctx, x0, y0, x1 as u16, y1 as u16, 1, 1));
    }
    let owner = LIST_OWNER.get(ctx);
    ctx.direct(|ctx| hud::draw_stock_counter(ctx, 0x1ec, 0x22d, 0, owner as u16));
    ctx.direct(|ctx| hud::draw_stock_counter(ctx, 0x21c, 0x22d, 1, owner as u16));
    ctx.direct(|ctx| hud::draw_stock_counter(ctx, 0x24c, 0x22d, 2, owner as u16));
    ctx.direct(|ctx| hud::view_marks::draw_slot_row(ctx));
    ctx.direct(|ctx| buildings::placement::draw_site_preview(ctx));
    let tile = ARROW_TILE.get(ctx);
    if tile != 0xffff {
        let xs = ((tile & 0xff).wrapping_sub(VIEW_X.get(ctx)) as u32) << 5;
        let ys = (((tile >> 8) as u32).wrapping_sub(VIEW_Y.get(ctx) as u32)) << 5;
        if TICK_COUNTER.get(ctx) & 1 == 0 {
            ARROW_FRAME.set(ctx, ARROW_FRAME.get(ctx).wrapping_add(1));
        }
        let owner = LIST_OWNER.get(ctx);
        let frame = ARROW_FRAME.get(ctx);
        ctx.direct_args(&[owner as u32], |ctx| {
            draw_tinted(ctx, xs.wrapping_add(0xc) as u16, ys.wrapping_add(0xc) as u16, frame, 1, owner)
        });
        if ARROW_FRAME.get(ctx) == 0x1e0a {
            ARROW_FRAME.set(ctx, 0x1e03);
            ARROW_TILE.set(ctx, 0xffff);
        }
    }
    ctx.direct(|ctx| trade::panel::draw(ctx, LIST_OWNER.get(ctx)));
    if GAUGE_BY_MINIMAP.get(ctx) != 0 {
        ctx.direct(|ctx| minimap::draw(ctx));
    }
    ctx.direct(|ctx| hud::panels::draw_progress_gauge(ctx));
    ctx.direct(|ctx| hud::draw_panel_counters(ctx));
    let (sx_, sy_) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
    ctx.direct(|ctx| hud::info::draw_step_box(ctx, sx_, sy_));
    if INFO_PANEL_ON.get(ctx) != 0 {
        ctx.direct(|ctx| hud::info::draw_info_panel(ctx));
    }
    if busy {
        ctx.call(BUSY_FRAME, Regs::default(), &[]);
    }
    ctx.direct(|ctx| messages::draw_current(ctx));
    ctx.direct(|ctx| hud::view_marks::draw_clan_marks(ctx, LIST_OWNER.get(ctx)));
    SCROLL_X_LAST.set(ctx, SCROLL_X.get(ctx));
    SCROLL_Y_LAST.set(ctx, SCROLL_Y.get(ctx));
    if CURSOR_SHOWN.get(ctx) == 0 {
        let index = POINTER_BASE.get(ctx).wrapping_add(POINTER_OFFSET.get(ctx));
        ctx.direct(|ctx| draw_clipped(ctx, SCROLL_X.get(ctx), SCROLL_Y.get(ctx), index, 1));
        let extra = POINTER_EXTRA.get(ctx);
        if extra != 0 {
            let index = POINTER_BASE.get(ctx).wrapping_add(0x10).wrapping_sub(extra);
            ctx.direct(|ctx| draw_clipped(ctx, SCROLL_X.get(ctx), SCROLL_Y.get(ctx), index, 1));
        }
    }
    let b = SCREEN_BUFFER.get(ctx);
    ctx.direct(|ctx| unlock_back(ctx, b));
    // One present, and one more for each unit of the number value.
    let mut i: u32 = 0;
    loop {
        let second = DEFAULT_TABLE_DIRTY.get(ctx);
        ctx.direct(|ctx| present(ctx, second));
        if i >= NUMBER_VALUE.get(ctx) as u32 {
            break;
        }
        i += 1;
    }
    if ctx.direct(|ctx| misc::small::byte_4e1b0e(ctx)) != 0 && DEFAULT_TABLE_DIRTY.get(ctx) != 0 {
        let b = ctx.direct(|ctx| lock_primary(ctx));
        SCREEN_BUFFER.set(ctx, b);
        let y1 = VIEW_LIMIT_1.get(ctx).wrapping_sub(1);
        let x1 = VIEW_LIMIT_0.get(ctx).wrapping_sub(1);
        let y0 = VIEW_H.get(ctx).wrapping_shl(5);
        ctx.direct_args(&[0], |ctx| fill_span_clipped_d(ctx, 0, y0, x1, y1, 0));
        let b = SCREEN_BUFFER.get(ctx);
        ctx.direct(|ctx| unlock_primary(ctx, b));
    }
    // The system cursor is shown when the pointer is outside the inner map area and hidden when it
    // comes back (a strict test for hiding).
    let lo = (VIEW_OFFSET_BYTE.get(ctx) as i8 as i32) << 5;
    let (px, py) = (SCROLL_X.get(ctx) as i32, SCROLL_Y.get(ctx) as i32);
    let (w32, h32) = ((VIEW_W.get(ctx) as i32) << 5, (VIEW_H.get(ctx) as i32) << 5);
    if CURSOR_SHOWN.get(ctx) == 0 {
        if !(px >= lo && px <= w32 - lo && py >= lo && py <= h32 - lo) {
            ctx.call(SHOW_CURSOR, Regs::default(), &[1]);
            CURSOR_SHOWN.set(ctx, 1);
        }
    } else if CURSOR_SHOWN.get(ctx) == 1 && px > lo && px < w32 - lo && py > lo && py < h32 - lo {
        ctx.call(SHOW_CURSOR, Regs::default(), &[0]);
        CURSOR_SHOWN.set(ctx, 0);
    }
    DEFAULT_TABLE_DIRTY.set(ctx, 0);
    let run = if busy { ctx.direct(|ctx| misc::small::byte_4e1b0e(ctx)) == 0 } else { TICK_COUNTER.get(ctx) % 5 == 0 };
    if run {
        let ecx = ctx.call(FIFTH_TICK, Regs { ecx: 1, ..Regs::default() }, &[]).ecx;
        DEFAULT_TABLE_DIRTY.set(ctx, ecx as u8);
    }
    if ctx.direct(|ctx| misc::small::byte_4e1b0e(ctx)) != 0 {
        SCREEN_ID.set(ctx, 0x16);
    }
}
