//! What the screens draw: the video mode, the map's objects in depth order and the frame of every
//! screen, on the game of [`Stage`] with a sprite table of one-pixel sprites (every sprite draws
//! its low byte, 1 for 0).

use super::*;
use crate::ai::test_world::{AI, HUMAN, put};
use crate::layout::map::{
    FOG_MAPS, MINIMAP_H, MINIMAP_W, MINIMAP_X, MINIMAP_Y, PLANE_PTRS, TILE_CLASS_PTR, VIEW_LIMIT_0, VIEW_LIMIT_1,
    VIEW_RECT,
};
use crate::layout::messages::MSG_WRITE;
use crate::layout::misc::{LIST_COUNT, SLOT_FIRST, SLOT_LAST};
use crate::layout::projectiles::{PROJECTILES_PTR, Projectile};
use crate::layout::research::ResearchState;
use crate::layout::sprites::{REMAP_A, REMAP_B, REMAP_C, REMAP_D, SPRITE_TABLE, TINT_TABLES};
use crate::layout::units::Unit;
use crate::layout::video::SHAKE_AMOUNT;
use crate::layout::video::{VIDEO_BYTE, VIDEO_WORD};
use crate::savefile::file_tests::put_str;
use crate::tick::screen_tests::Stage;

/// The sprites: a table, the records, the pixels and a table that keeps colours.
const TABLE: u32 = 0x80_0000;
const RECORDS: u32 = 0x81_0000;
const PIXELS: u32 = 0x86_0000;
const KEEP: u32 = 0x87_0000;
/// A record whose second word is the table (what the screens give the sprites from).
const TABLE_RECORD: u32 = 0x87_1000;
const SPRITES: u32 = 0x4000;
const WIDTH: u32 = 0x320;

const GAME: u8 = 0x12;

/// The movie player's record pointer and its sound channel.
const MOVIE: u32 = 0x4e1b10;
const MOVIE_CHANNEL: u32 = 0x496cd0;
const MOVIE_RECORD: u32 = 0x87_3000;

/// A movie of an empty picture that has frames left and whose sound is already on.
fn movie(ctx: &mut Ctx) {
    ctx.wr32(MOVIE, MOVIE_RECORD);
    ctx.wr32(MOVIE_CHANNEL, u32::MAX);
    ctx.wr16(MOVIE_RECORD + 6, 100);
    ctx.wr32(MOVIE_RECORD + 0x10, 1_000_000);
    ctx.wr32(MOVIE_RECORD + 0x84, MOVIE_RECORD + 0x100);
    crate::layout::sprites::BYTE_4E1B0E.set(ctx, 1);
}

fn sprites(ctx: &mut Ctx) {
    SPRITE_TABLE.set(ctx, TABLE);
    for index in 1..SPRITES {
        let (rec, px) = (RECORDS + index * 0x10, PIXELS + index * 4);
        ctx.wr32(TABLE + (index - 1) * 4, rec);
        ctx.wr16(rec, 1);
        ctx.wr16(rec + 2, 1);
        ctx.wr32(rec + 8, px);
        ctx.wr8(px, 0xff);
        ctx.wr8(px + 1, (index as u8).max(1));
    }
    for v in 0..=255 {
        ctx.wr8(KEEP + v, v as u8);
    }
    for clan in 0..5 {
        ctx.wr32(TINT_TABLES + clan * 4, KEEP);
    }
    for table in [REMAP_A, REMAP_B, REMAP_C, REMAP_D] {
        table.set(ctx, KEEP);
    }
    ctx.wr32(TABLE_RECORD + 4, TABLE);
    for (i, v) in [0u16, 599, 0, 799].into_iter().enumerate() {
        ctx.wr16(crate::layout::sprites::VIEW_RECT + i as u32 * 2, v);
    }
    for record in [RECORD_5C, RECORD_64, RECORD_68] {
        record.set(ctx, TABLE_RECORD);
    }
}

fn stage(tag: &str, screen: u8) -> Stage {
    let mut s = Stage::new(&format!("draw-{tag}"), screen);
    sprites(&mut s.ctx());
    s
}

/// The back surface.
fn back(ctx: &mut Ctx) -> u32 {
    let at = lock_back(ctx);
    unlock_back(ctx, at);
    at
}

fn pixel(ctx: &mut Ctx, x: u32, y: u32) -> u8 {
    let at = back(ctx);
    ctx.rd8(at + y * WIDTH + x)
}

fn paint(ctx: &mut Ctx, x: u32, y: u32, v: u8) {
    let at = back(ctx);
    ctx.wr8(at + y * WIDTH + x, v);
}

fn wipe(ctx: &mut Ctx) {
    let at = back(ctx);
    for i in 0..WIDTH * 600 {
        ctx.wr8(at + i, 0);
    }
}

/// Every pixel of the back surface that is not 0, as (x, y, value).
fn drawn(ctx: &mut Ctx) -> Vec<(u32, u32, u8)> {
    let at = back(ctx);
    let bytes = ctx.host_bytes(at, WIDTH * 600);
    (0..).zip(&bytes[..]).filter(|p| *p.1 != 0).map(|(i, &v)| (i % WIDTH, i / WIDTH, v)).collect()
}

/// Draws the frame and returns how many times it was presented (with a shake that does not age,
/// every present steps its index).
fn frame(s: &mut Stage, ebx: u32) -> u16 {
    let c = &mut s.ctx();
    SHAKE_AMOUNT.set(c, 1);
    crate::layout::video::SHAKE_INDEX.set(c, 0);
    TICK_COUNTER.set(c, TICK_COUNTER.get(c) | 1);
    draw_frame(c, ebx, 0, 0, 0, 0);
    crate::layout::video::SHAKE_INDEX.get(c).into()
}

/// A run-length packed picture of 800 by 600 bytes of `value`.
fn picture(value: u8) -> Vec<u8> {
    let mut file = b"Pie".to_vec();
    for w in [800u16, 600, 0] {
        file.extend(w.to_le_bytes());
    }
    file.extend([0; 0x300]);
    let mut left: usize = 800 * 600;
    while left > 0 {
        // No run crosses a row.
        let n = left.min(100);
        file.extend([1u8.wrapping_sub(n as u8), value]);
        left -= n;
    }
    file
}

#[test]
fn switching_the_mode_sets_up_the_screen_and_its_view_rectangle() {
    for (large, limits, saved, off, rect) in [
        (1, (800, 600), 1, 32, [32, 511, 32, 767]),
        (0, (640, 480), 1, 0, [0, 415, 0, 639]),
        (1, (800, 600), 0, 0, [0, 543, 0, 799]),
    ] {
        let mut s = stage(&format!("mode-{large}-{saved}"), GAME);
        s.d.put("P.PIE", &picture(9));
        let c = &mut s.ctx();
        put_str(c, PICTURE_NAME, "\\P.PIE");
        VIEW_OFFSET_SAVED.set(c, saved);
        DEFAULT_TABLE_DIRTY.set(c, 0);
        switch_mode(c, 1, large);
        assert_eq!((VIEW_LIMIT_0.get(c), VIEW_LIMIT_1.get(c)), limits);
        assert_eq!(VIEW_OFFSET_BYTE.get(c) as u16 * 32, off);
        let got = [0, 1, 2, 3].map(|i| c.rd16(VIEW_RECT.addr + i * 2));
        assert_eq!(got, rect, "large {large}, offset {saved}");
        assert_eq!(DEFAULT_TABLE_DIRTY.get(c), 1);
        assert_eq!(pixel(c, 7, 9), 9, "the picture is on the new surface");
    }
}

#[test]
fn the_game_screen_is_painted_again() {
    let mut s = stage("reload", GAME);
    s.d.put("G7.PIE", &picture(7));
    let c = &mut s.ctx();
    c.wr8(GAME_DIR, 0);
    put_str(c, PLATGAME_PIE, "\\G7.PIE");
    wipe(c);
    crate::layout::video::DD_FIRST.set(c, 0);
    reload_game_screen(c);
    let primary = crate::video::lock_primary(c);
    crate::video::unlock_primary(c, primary);
    let shown = |c: &mut Ctx, x: u32, y: u32| c.rd8(primary + y * WIDTH + x);
    assert_ne!(crate::layout::video::DD_FIRST.get(c), 0, "the palette is set");
    // The tiles cover the view; the strip below it keeps the picture.
    assert_eq!((shown(c, 5, 5), shown(c, 5, 570)), (0, 7));
}

#[test]
fn the_screens_without_a_picture_of_their_own_draw_nothing() {
    for screen in [0, 1, 0x13, 0x18] {
        let mut s = stage(&format!("none-{screen}"), screen);
        paint(&mut s.ctx(), 3, 3, 5);
        assert_eq!(frame(&mut s, 0), 0, "screen {screen:#x}");
        let c = &mut s.ctx();
        assert_eq!((pixel(c, 3, 3), SCREEN_ID.get(c)), (5, screen));
    }
}

#[test]
fn the_menus_show_their_animated_background() {
    let mut s = stage("menu", 2);
    let c = &mut s.ctx();
    wipe(c);
    LIST_COUNT.set(c, 0);
    ANIM_TICK.set(c, 10);
    assert_eq!(frame(&mut s, 0), 1);
    let c = &mut s.ctx();
    // Sprites 6, 0x16 and 0x26.
    assert_eq!((pixel(c, 0x23, 0x86), pixel(c, 0x2be, 0), pixel(c, 0x210, 0x13b)), (6, 0x16, 0x26));
    ANIM_TICK.set(c, 40);
    wipe(c);
    frame(&mut s, 0);
    let c = &mut s.ctx();
    assert_eq!((pixel(c, 0x23, 0x86), pixel(c, 0x2be, 0), pixel(c, 0x210, 0x13b)), (5, 0x15, 0x25));
}

#[test]
fn a_text_screen_blanks_the_view_with_colour_2() {
    let mut s = stage("text", 0x14);
    let c = &mut s.ctx();
    wipe(c);
    assert_eq!(frame(&mut s, 0), 1);
    let c = &mut s.ctx();
    assert_eq!((pixel(c, 0, 0), pixel(c, 799, 543)), (2, 2));
}

#[test]
fn the_credits_screen_leads_to_the_menu_when_they_end() {
    let mut s = stage("credits", 0xa);
    frame(&mut s, 0);
    assert_eq!(SCREEN_ID.get(&s.ctx()), 2);
}

#[test]
fn the_lobby_leaves_a_register_on_the_stack_for_the_next_tick() {
    for screen in [6, 7] {
        let mut s = stage(&format!("lobby-{screen}"), screen);
        assert_eq!(frame(&mut s, 0x1234_5678), 1);
        // Below the frame of six registers and a local: the register it saves first.
        let c = &mut s.ctx();
        let at = c.sp() - 4 - 0x1c - 8;
        assert_eq!(c.rd32(at), 0x1234_5678);
    }
}

#[test]
fn the_busy_screen_goes_back_to_the_game_when_the_movie_is_over() {
    let mut s = stage("busy", 0x16);
    movie(&mut s.ctx());
    assert_eq!(frame(&mut s, 0), 1);
    assert_eq!(SCREEN_ID.get(&s.ctx()), 0x16);
    crate::layout::sprites::BYTE_4E1B0E.set(&mut s.ctx(), 0);
    frame(&mut s, 0);
    assert_eq!(SCREEN_ID.get(&s.ctx()), GAME);
}

#[test]
fn the_research_screen_animates_the_area_of_the_owner() {
    for screen in [0x11, 0x17] {
        for (area, x, y, first) in
            [(0, 0x18d, 0x1e4, 1), (1, 0x262, 0x1db, 0x21), (2, 0x1fb, 0x1d9, 0x11), (3, 0x2cc, 0x1c7, 0x31)]
        {
            let mut s = stage(&format!("research-{screen}-{area}"), screen);
            let c = &mut s.ctx();
            wipe(c);
            ResearchState::at(0).set_area(c, area);
            ANIM_TICK.set(c, 0x13);
            assert_eq!(frame(&mut s, 0), 1);
            let c = &mut s.ctx();
            assert_eq!(drawn(c), [(x, y, first + 3)], "screen {screen:#x}, area {area}");
        }
    }
}

/// The game screen, drawn whole, with the pointer far from everything.
fn game(tag: &str) -> Stage {
    let mut s = stage(tag, GAME);
    let c = &mut s.ctx();
    DRAW_EVERY.set(c, 1);
    VIEW_X.set(c, 0);
    VIEW_Y.set(c, 0);
    SCROLL_X.set(c, 700);
    SCROLL_Y.set(c, 200);
    CURSOR_SHOWN.set(c, 1);
    ARROW_TILE.set(c, 0xffff);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    // Nothing to do for the fifth tick.
    TICK_COUNTER.set(c, 1);
    // The counters of the panel draw these even when empty.
    SLOT_FIRST.set(c, 1);
    SLOT_LAST.set(c, 0);
    wipe(c);
    s
}

/// What `frame` draws over a game screen with nothing on it.
fn background(s: &mut Stage) -> Vec<(u32, u32, u8)> {
    frame(s, 0);
    let c = &mut s.ctx();
    let found = drawn(c);
    wipe(c);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    CURSOR_SHOWN.set(c, 1);
    found
}

/// The pixels of a frame that the empty screen does not have.
fn extra(s: &mut Stage, base: &[(u32, u32, u8)]) -> Vec<(u32, u32, u8)> {
    frame(s, 0);
    let c = &mut s.ctx();
    drawn(c).into_iter().filter(|p| !base.contains(p)).collect()
}

#[test]
fn the_pointer_is_drawn_and_its_second_sprite() {
    let mut s = game("pointer");
    let base = background(&mut s);
    let c = &mut s.ctx();
    CURSOR_SHOWN.set(c, 0);
    POINTER_BASE.set(c, 0x1e0b);
    POINTER_OFFSET.set(c, 2);
    SCROLL_X.set(c, 300);
    SCROLL_Y.set(c, 100);
    assert_eq!(extra(&mut s, &base), [(300, 100, 0x0d)]);
    let c = &mut s.ctx();
    assert_eq!((SCROLL_X_LAST.get(c), SCROLL_Y_LAST.get(c)), (300, 100));
    wipe(c);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    POINTER_EXTRA.set(c, 3);
    // The second one is drawn over the first: sprite base + 0x10 - 3.
    assert_eq!(extra(&mut s, &base), [(300, 100, 0x18)]);
}

#[test]
fn the_system_cursor_shows_outside_the_inner_map() {
    for (offset, x, y, outside) in [
        (1, 32, 32, false),
        (1, 31, 100, true),
        (1, 768, 512, false),
        (1, 769, 100, true),
        (1, 100, 31, true),
        (1, 100, 513, true),
        (0, 0, 0, false),
        (0, 801, 0, true),
    ] {
        let mut s = game(&format!("cursor-{offset}-{x}-{y}"));
        let c = &mut s.ctx();
        VIEW_OFFSET_BYTE.set(c, offset);
        SCROLL_X.set(c, x);
        SCROLL_Y.set(c, y);
        CURSOR_SHOWN.set(c, 0);
        frame(&mut s, 0);
        assert_eq!(CURSOR_SHOWN.get(&s.ctx()), outside as u8, "({x}, {y}), offset {offset}");
    }
    // Coming back hides it, but not from on the edge.
    for (x, y, shown) in [(33, 33, 0), (32, 33, 1), (767, 511, 0), (768, 511, 1), (767, 512, 1), (33, 32, 1)] {
        let mut s = game(&format!("back-{x}-{y}"));
        let c = &mut s.ctx();
        VIEW_OFFSET_BYTE.set(c, 1);
        SCROLL_X.set(c, x);
        SCROLL_Y.set(c, y);
        frame(&mut s, 0);
        assert_eq!(CURSOR_SHOWN.get(&s.ctx()), shown, "({x}, {y})");
    }
}

#[test]
fn a_clean_screen_is_drawn_every_so_many_ticks_only() {
    let mut s = game("every");
    let c = &mut s.ctx();
    DRAW_EVERY.set(c, 4);
    DEFAULT_TABLE_DIRTY.set(c, 0);
    // (frame() makes the tick odd)
    TICK_COUNTER.set(c, 9);
    assert_eq!(frame(&mut s, 0), 0);
    DRAW_EVERY.set(&mut s.ctx(), 3);
    assert_eq!(frame(&mut s, 0), 1);
    let c = &mut s.ctx();
    DRAW_EVERY.set(c, 4);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    assert_eq!(frame(&mut s, 0), 1);
    assert_eq!(DEFAULT_TABLE_DIRTY.get(&s.ctx()), 0);
}

#[test]
fn the_number_value_presents_the_frame_that_many_more_times() {
    let mut s = game("number");
    NUMBER_VALUE.set(&mut s.ctx(), 3);
    assert_eq!(frame(&mut s, 0), 4);
}

#[test]
fn the_selection_rectangle_stops_at_the_view() {
    let mut s = game("rubber");
    let base = background(&mut s);
    let c = &mut s.ctx();
    SELECTING.set(c, 1);
    for (g, v) in [(SELECTION_X0, 780), (SELECTION_Y0, 530), (SELECTION_X1, 900), (SELECTION_Y1, 700)] {
        g.set(c, v);
    }
    let found = extra(&mut s, &base);
    let corners = [(780, 530, 1), (799, 544, 1), (799, 530, 1), (780, 544, 1)];
    for corner in corners {
        assert!(found.contains(&corner), "{corner:?} in {found:?}");
    }
    assert!(found.iter().all(|p| p.0 <= 799 && p.1 <= 544));
    assert!(!found.contains(&(790, 537, 1)), "an outline");
}

#[test]
fn the_arrow_on_the_map_runs_its_frames_and_goes() {
    let mut s = game("arrow");
    let base = background(&mut s);
    let c = &mut s.ctx();
    VIEW_X.set(c, 2);
    VIEW_Y.set(c, 1);
    ARROW_TILE.set(c, 0x0305);
    ARROW_FRAME.set(c, 0x1e05);
    TICK_COUNTER.set(c, 2);
    // Even ticks step the frame.
    draw_frame(c, 0, 0, 0, 0, 0);
    assert_eq!(ARROW_FRAME.get(c), 0x1e06);
    let at = ((5 - 2) * 32 + 0xc, (3 - 1) * 32 + 0xc);
    assert_eq!(pixel(c, at.0, at.1), 6);
    wipe(c);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    assert_eq!(extra(&mut s, &base), [(at.0, at.1, 6)], "odd ticks keep it");
    let c = &mut s.ctx();
    ARROW_FRAME.set(c, 0x1e09);
    TICK_COUNTER.set(c, 4);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    draw_frame(c, 0, 0, 0, 0, 0);
    assert_eq!((ARROW_TILE.get(c), ARROW_FRAME.get(c)), (0xffff, 0x1e03));
}

#[test]
fn a_refill_blanks_the_view_of_the_large_screen() {
    for (limit, cleared) in [(0x320, true), (0x280, false)] {
        let mut s = game(&format!("refill-{limit}"));
        let c = &mut s.ctx();
        VIEW_REFILL.set(c, 1);
        VIEW_LIMIT_0.set(c, limit);
        // A pixel below the tiles' columns, inside the view's height.
        SHAKE_AMOUNT.set(c, 0);
        paint(c, 5, 5, 9);
        frame(&mut s, 0);
        let c = &mut s.ctx();
        assert_eq!(VIEW_REFILL.get(c), !cleared as u8);
    }
}

#[test]
fn the_step_box_is_taken_away_again() {
    for limit in [800, 640] {
        let mut s = game(&format!("box-{limit}"));
        let c = &mut s.ctx();
        VIEW_LIMIT_0.set(c, limit);
        VIEW_LIMIT_1.set(c, if limit == 800 { 600 } else { 480 });
        let saved = 0x87_2000;
        BLOCK_B.set(c, saved);
        for i in 0..4 {
            c.wr8(saved + i, 0x33);
        }
        for (g, v) in [(TEXT_BOX_X, 2), (TEXT_BOX_Y, 570), (TEXT_BOX_W, 2), (TEXT_BOX_H, 2)] {
            g.set(c, v);
        }
        STEP_BOX_SHOWN.set(c, 1);
        STEP_BOX_DIRTY.set(c, 1);
        frame(&mut s, 0);
        let c = &mut s.ctx();
        assert_eq!((pixel(c, 2, 570), pixel(c, 3, 571)), (0x33, 0x33), "below the 640 mode's screen too");
        assert_eq!((STEP_BOX_SHOWN.get(c), STEP_BOX_DIRTY.get(c)), (0, 0));
        assert_eq!((VIEW_LIMIT_0.get(c), VIEW_LIMIT_1.get(c)), (limit, if limit == 800 { 600 } else { 480 }));
    }
}

#[test]
fn a_movie_over_the_game_moves_to_the_busy_screen_and_clears_the_strip() {
    let mut s = game("movie");
    let c = &mut s.ctx();
    movie(c);
    // The strip is cleared through this table.
    REMAP_D.set(c, 0x87_4000);
    paint(c, 10, 560, 9);
    let primary = crate::video::lock_primary(c);
    c.wr8(primary + 560 * WIDTH + 10, 9);
    crate::video::unlock_primary(c, primary);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    frame(&mut s, 0);
    let c = &mut s.ctx();
    assert_eq!(SCREEN_ID.get(c), 0x16);
    let primary = crate::video::lock_primary(c);
    assert_eq!(c.rd8(primary + 560 * WIDTH + 10), 0);
}

#[test]
fn the_fifth_tick_is_marked_for_redraw() {
    for (tick, dirty) in [(5, 1), (7, 0)] {
        let mut s = game(&format!("fifth-{tick}"));
        let c = &mut s.ctx();
        TICK_COUNTER.set(c, tick);
        frame(&mut s, 0);
        assert_eq!(DEFAULT_TABLE_DIRTY.get(&s.ctx()), dirty, "tick {tick}");
    }
}

/// A unit that the map draws as a whole one (idle).
fn walker(ctx: &mut Ctx, slot: u16, kind: u8, tile: u16, mode: u8) -> Unit {
    let u = put(ctx, slot, HUMAN, kind, tile);
    u.set_state(ctx, 2);
    u.set_mode(ctx, mode);
    // The two types' sprites are placed differently: this puts them on one pixel.
    if kind == 2 {
        ctx.wr8(u.addr + 0x86, 9);
        ctx.wr8(u.addr + 0x87, 7);
    }
    u
}

/// What the map's objects draw.
fn objects(s: &mut Stage) -> Vec<(u32, u32, u8)> {
    let c = &mut s.ctx();
    wipe(c);
    let buffer = back(c);
    crate::layout::sprites::SCREEN_BUFFER.set(c, buffer);
    draw_map_objects(c, 2, 1);
    drawn(c)
}

#[test]
fn only_units_in_view_that_the_owner_sees_are_drawn() {
    // A view of 4 by 3 tiles at (2, 1), and margins of 2 columns and 10 rows: (tile, seen). The
    // mode byte puts the units in the second pass, which goes that far down.
    let cases = [
        (0x0502, true),
        (0x0501, false),
        (0x0507, true),
        (0x0508, false),
        (0x0204, true),
        (0x0004, false),
        (0x0d04, true),
        (0x0e04, false),
    ];
    for (tile, seen) in cases {
        let mut s = stage(&format!("cull-{tile}"), GAME);
        let c = &mut s.ctx();
        VIEW_W.set(c, 4);
        VIEW_H.set(c, 3);
        // Drawn 64 pixels right and down, so the view's left and top edges show on the surface.
        let u = walker(c, 3, 1, tile, 5);
        c.wr8(u.addr + 0x86, 64);
        c.wr8(u.addr + 0x87, 64);
        assert_eq!(!objects(&mut s).is_empty(), seen, "{tile:#x}");
    }
    let mut s = stage("fogged", GAME);
    walker(&mut s.ctx(), 3, 1, 0x0505, 0);
    for (plane, bit) in [(true, 1), (false, 0x10)] {
        let c = &mut s.ctx();
        let at = if plane { PLANE_PTRS.get(c, HUMAN as u32) } else { FOG_MAPS.get(c, HUMAN as u32) };
        c.wr8(at + 0x0505, bit);
        assert!(objects(&mut s).is_empty(), "plane {plane}");
        s.ctx().wr8(at + 0x0505, 0);
        assert!(!objects(&mut s).is_empty());
    }
    // A free slot is not drawn.
    walker(&mut s.ctx(), 3, 1, 0x0505, 0).set_state(&mut s.ctx(), 0);
    assert!(objects(&mut s).is_empty());
}

/// What the units (slot, kind, mode byte) of one tile draw.
fn on_one_tile(tag: &str, units: &[(u16, u8, u8)]) -> Vec<(u32, u32, u8)> {
    let mut s = stage(tag, GAME);
    for &(slot, kind, mode) in units {
        walker(&mut s.ctx(), slot, kind, 0x0505, mode);
    }
    objects(&mut s)
}

#[test]
fn units_of_a_tile_are_drawn_by_their_mode_byte() {
    let (a, b) = (on_one_tile("kind-1", &[(3, 1, 0)]), on_one_tile("kind-2", &[(3, 2, 0)]));
    // A pixel both types draw, in different colours: the unit drawn last gives it.
    let (at, va, vb) = a
        .iter()
        .find_map(|p| b.iter().find(|q| (q.0, q.1) == (p.0, p.1) && q.2 != p.2).map(|q| ((p.0, p.1), p.2, q.2)))
        .expect("the two types overlap");
    for (tag, units, want) in [
        // The first slot first, so the later one is on top.
        ("order-1", [(3, 1, 0), (4, 2, 0)], vb),
        ("order-2", [(3, 2, 0), (4, 1, 0)], va),
        // A unit with a mode byte is drawn in the second pass, over the others.
        ("order-3", [(3, 1, 5), (4, 2, 0)], va),
        ("order-4", [(3, 2, 0), (4, 1, 5)], va),
        // Among those, the greater mode comes later.
        ("order-5", [(3, 1, 9), (4, 2, 5)], va),
        ("order-6", [(3, 1, 5), (4, 2, 9)], vb),
    ] {
        let found = on_one_tile(tag, &units);
        assert_eq!(found.iter().find(|p| (p.0, p.1) == at).map(|p| p.2), Some(want), "{tag}");
    }
}

#[test]
fn units_are_drawn_from_the_top_of_the_map_down() {
    // Two units one row apart draw apart from each other, and each as it does alone.
    let at = |tag: &str, units: &[(u16, u16)]| {
        let mut s = stage(tag, GAME);
        for &(slot, tile) in units {
            walker(&mut s.ctx(), slot, 1, tile, 0);
        }
        objects(&mut s)
    };
    let (high, low) = (at("high", &[(3, 0x0405)]), at("low", &[(3, 0x0505)]));
    let mut both = at("both", &[(3, 0x0505), (4, 0x0405)]);
    let mut want = [high, low].concat();
    both.sort_unstable();
    want.sort_unstable();
    want.dedup();
    assert_eq!(both, want);
}

#[test]
fn projectiles_are_drawn_on_their_tiles() {
    let mut s = stage("shots", GAME);
    let c = &mut s.ctx();
    let p = Projectile::from_addr(PROJECTILES_PTR.get(c));
    p.set_active(c, 1);
    p.set_kind(c, 1);
    p.set_x(c, 5 * 32 + 3);
    p.set_y(c, 4 * 32 + 3);
    p.set_target(c, 0x0405);
    p.set_source(c, 0x0405);
    let found = objects(&mut s);
    assert_eq!(found.len(), 1, "{found:?}");
    // Nothing outside the view.
    let c = &mut s.ctx();
    p.set_x(c, 40 * 32);
    assert!(objects(&mut s).is_empty());
}

#[test]
fn a_computer_clan_owner_sees_with_its_own_fog() {
    let mut s = stage("owner", GAME);
    let c = &mut s.ctx();
    walker(c, 3, 1, 0x0505, 0);
    LIST_OWNER.set(c, AI);
    let at = FOG_MAPS.get(c, HUMAN as u32);
    c.wr8(at + 0x0505, 0x10);
    assert!(!objects(&mut s).is_empty());
    let c = &mut s.ctx();
    let at = FOG_MAPS.get(c, AI as u32);
    c.wr8(at + 0x0505, 0x10);
    assert!(objects(&mut s).is_empty());
}

#[test]
fn nothing_is_waiting_to_be_said_on_the_game_screen() {
    let mut s = game("messages");
    assert_eq!(MSG_WRITE.get(&s.ctx()), 0);
    let base = background(&mut s);
    assert_eq!(extra(&mut s, &base), []);
}

#[test]
fn the_objects_of_the_tiles_are_drawn_where_the_owner_has_looked() {
    let mut s = stage("tiles", GAME);
    let c = &mut s.ctx();
    let classes = TILE_CLASS_PTR.get(c);
    c.wr8(classes + 0x0505, 1);
    assert!(!objects(&mut s).is_empty());
    let c = &mut s.ctx();
    let plane = PLANE_PTRS.get(c, HUMAN as u32);
    c.wr8(plane + 0x0505, 1);
    assert!(objects(&mut s).is_empty());
}

#[test]
fn an_unknown_research_area_has_no_sprite() {
    let mut s = stage("research-4", 0x11);
    let c = &mut s.ctx();
    wipe(c);
    ResearchState::at(0).set_area(c, 4);
    frame(&mut s, 0);
    assert_eq!(drawn(&mut s.ctx()), []);
}

#[test]
fn the_minimap_and_the_info_panel_show_when_they_are_on() {
    let mut s = game("panels");
    let base = background(&mut s);
    let c = &mut s.ctx();
    MINIMAP_X.set(c, 300);
    MINIMAP_Y.set(c, 100);
    MINIMAP_W.set(c, 8);
    MINIMAP_H.set(c, 8);
    GAUGE_BY_MINIMAP.set(c, 1);
    let found = extra(&mut s, &base);
    assert!(found.contains(&(300, 100, 0x14)) && found.contains(&(309, 109, 0x14)), "{found:?}");

    let c = &mut s.ctx();
    GAUGE_BY_MINIMAP.set(c, 0);
    wipe(c);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    walker(c, 3, 1, 0x3030, 0);
    VIDEO_BYTE.set(c, 1);
    VIDEO_WORD.set(c, 3);
    assert_eq!(extra(&mut s, &base), [], "the panel is off");
    let c = &mut s.ctx();
    wipe(c);
    DEFAULT_TABLE_DIRTY.set(c, 1);
    INFO_PANEL_ON.set(c, 1);
    assert_ne!(extra(&mut s, &base), []);
}

/// The columns of the pixels that are not blank, between the columns `x0` and `x1` in the rows
/// `y0` to `y1`.
fn columns(ctx: &mut Ctx, (x0, y0): (u32, u32), (x1, y1): (u32, u32)) -> Vec<u32> {
    let found = drawn(ctx);
    let mut at: Vec<u32> =
        found.iter().filter(|p| (x0..=x1).contains(&p.0) && (y0..=y1).contains(&p.1)).map(|p| p.0).collect();
    at.sort_unstable();
    at.dedup();
    at
}

#[test]
fn the_end_of_the_campaign_and_the_research_page_write_their_texts_centred() {
    let mut s = stage("end-text", GAME);
    let c = &mut s.ctx();
    // Text 0x74 of the table, three one-pixel letters.
    put_str(c, 0x87_5000, "ABC");
    c.wr32(crate::savegame::tests::TEXTS + 0x74 * 4, 0x87_5000);
    wipe(c);
    change::set_screen(c, HUMAN, 0x13);
    // Centred on columns 0 to 0x1c2; the letters are one column each.
    let at = columns(c, (0, 0x91), (0x1c2, 0xd7));
    assert_eq!(at.first(), Some(&((0x1c2 - 3) / 2)), "{at:?}");

    let mut s = stage("percent-text", 0x10);
    let c = &mut s.ctx();
    for (i, d) in (0..).zip(b"0123456789") {
        c.wr8(crate::crt::string::UTOA_DIGITS + i, *d);
    }
    for area in 0..4 {
        for i in 0..30 {
            crate::layout::research::item(area, i).set_cost(c, 200);
        }
    }
    put_str(c, 0x49_4a8c, "%");
    wipe(c);
    change::set_screen(c, HUMAN, 0x17);
    // Two letters, "0%", centred on columns 0x2a8 to 0x2df.
    let at = columns(c, (0x2a8, 0x33), (0x2df, 0x57));
    assert_eq!(at.first(), Some(&((0x2df - 0x2a8 - 2) / 2 + 0x2a8)), "{at:?}");
}

/// A packed picture of 800 by 600 bytes, none 0; in the bottom bar neighbouring rows and groups of four differ.
fn patterned() -> Vec<u8> {
    let mut file = b"Pie".to_vec();
    for w in [800u16, 600, 0] {
        file.extend(w.to_le_bytes());
    }
    file.extend([0; 0x300]);
    file.extend([1u8.wrapping_sub(100), 1].repeat(8 * 0x220));
    for i in 0..800 / 4 * 0x38u32 {
        file.extend([1u8.wrapping_sub(4), (i % 200 + i / 200 * 7 % 50) as u8 + 1]);
    }
    file
}

/// Where the thousand marks of the three counters are.
const MARKS: [u32; 3] = [0x1f8, 0x228, 0x258];
const MARKS_Y: u32 = 0x224;

/// The bottom bar after a frame with each of `stocks` in all three counters, the bar's picture put on
/// the back surface by `load`.
fn bar(tag: &str, fixed: bool, load: fn(&mut Ctx), stocks: &[u16]) -> Vec<u8> {
    let mut s = stage(tag, GAME);
    if fixed {
        s.d.b.rules = crate::rules::Profile::Fixed.into();
    }
    s.d.put("BAR.PIE", &patterned());
    let c = &mut s.ctx();
    c.wr8(GAME_DIR, 0);
    for name in [PICTURE_NAME, PLATGAME_PIE, change::PLATGAME] {
        put_str(c, name, "\\BAR.PIE");
    }
    DRAW_EVERY.set(c, 1);
    CURSOR_SHOWN.set(c, 1);
    ARROW_TILE.set(c, 0xffff);
    load(c);
    for &n in stocks {
        let c = &mut s.ctx();
        for kind in 0..3 {
            crate::layout::economy::stock(HUMAN as u32, kind).set_shown(c, n);
        }
        DEFAULT_TABLE_DIRTY.set(c, 1);
        frame(&mut s, 0);
    }
    let c = &mut s.ctx();
    let at = back(c);
    c.host_bytes(at + 0x220 * WIDTH, 0x38 * WIDTH)
}

#[test]
fn the_thousand_marks_go_with_the_stock_under_c42() {
    type Load = fn(&mut Ctx);
    let loads: [(&str, Load); 4] = [
        ("enter", |c| {
            SCREEN_ID.set(c, 0x10);
            change::set_screen(c, HUMAN, GAME);
        }),
        ("large", |c| switch_mode(c, 1, 1)),
        ("small", |c| switch_mode(c, 1, 0)),
        ("reload", reload_game_screen),
    ];
    for (name, load) in loads {
        let bar = |fixed, stocks: &[u16]| bar(&format!("marks-{name}"), fixed, load, stocks);
        // The marks that are left of the first stock when the second is shown: (counter, mark).
        let left = |fixed, first, second| {
            let (seen, want) = (bar(fixed, &[first, second]), bar(false, &[second]));
            let wrong: Vec<u32> = (0..).zip(seen.iter().zip(&want)).filter(|(_, (a, b))| a != b).map(|p| p.0).collect();
            wrong
                .into_iter()
                .map(|i| {
                    let (x, y) = (i % WIDTH, i / WIDTH + 0x220);
                    assert_eq!(y, MARKS_Y, "{name}: only marks differ");
                    let counter = MARKS.iter().rposition(|&m| m <= x).unwrap();
                    (counter as u32, (x - MARKS[counter]) / 8)
                })
                .collect::<Vec<_>>()
        };
        let drops = [(9999, 35, 0..4), (4200, 3900, 3..4), (1000, 999, 0..1), (35, 9999, 0..0)];
        let tried = if name == "enter" { drops.len() } else { 1 };
        for (first, second, marks) in drops.into_iter().take(tried) {
            let all: Vec<_> = (0..3).flat_map(|k| marks.clone().map(move |m| (k, m))).collect();
            assert_eq!(left(false, first, second), all, "{name}: original, {first} to {second}");
            assert_eq!(left(true, first, second), [], "{name}: fixed, {first} to {second}");
        }
        assert!(bar(true, &[9999]) == bar(false, &[9999]), "{name}: marks that belong there are the same");
    }
}
