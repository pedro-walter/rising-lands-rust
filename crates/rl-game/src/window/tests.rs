use super::*;
use crate::layout::map::MAP_WIDTH;
use crate::port::testing::FlatBackend;

fn setup(ctx: &mut Ctx) {
    VIEW_W.set(ctx, 20);
    VIEW_H.set(ctx, 15);
    VIEW_X.set(ctx, 3);
    VIEW_Y.set(ctx, 4);
    MAP_WIDTH.set(ctx, 100);
    MAP_HEIGHT.set(ctx, 100);
    RECT_W.set(ctx, 40);
    RECT_H.set(ctx, 30);
}

#[test]
fn the_rectangle_is_kept_inside_the_view() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // Inside: untouched.
    RECT_X.set(&mut ctx, 100);
    RECT_Y.set(&mut ctx, 50);
    clamp_rect(&mut ctx);
    assert_eq!((RECT_X.get(&ctx), RECT_Y.get(&ctx)), (100, 50));
    // Past the bottom right: pulled back by size + 2 (20 * 32 = 640; 640 - 40 - 2).
    RECT_X.set(&mut ctx, 630);
    RECT_Y.set(&mut ctx, 480);
    clamp_rect(&mut ctx);
    assert_eq!((RECT_X.get(&ctx), RECT_Y.get(&ctx)), (598, 448));
    // Before the shake offset (b = 2, so 64): moved to it.
    ctx.wr8(0x508f90, 2);
    RECT_X.set(&mut ctx, 10);
    RECT_Y.set(&mut ctx, 63);
    clamp_rect(&mut ctx);
    assert_eq!((RECT_X.get(&ctx), RECT_Y.get(&ctx)), (64, 64));
    // A negative offset: the limit moves out by it.
    ctx.wr8(0x508f90, 0xfe);
    RECT_X.set(&mut ctx, 700);
    clamp_rect(&mut ctx);
    assert_eq!(RECT_X.get(&ctx), 640 + 64 - 40 - 2);
}

#[test]
fn the_view_is_pulled_back_from_the_map_edge() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    RECT_X.set(&mut ctx, 100);
    RECT_Y.set(&mut ctx, 100);
    VIEW_X.set(&mut ctx, 90);
    VIEW_Y.set(&mut ctx, 86);
    clamp_rect(&mut ctx);
    assert_eq!((VIEW_X.get(&ctx), VIEW_Y.get(&ctx)), (80, 85));
}

#[test]
fn rectangle_accessors() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    RECT_X.set(&mut ctx, 50);
    RECT_Y.set(&mut ctx, 60);
    RECT_W.set(&mut ctx, 7);
    RECT_H.set(&mut ctx, 8);
    rect_offset(&mut ctx, 70, 10);
    assert_eq!((RECT_DX.get(&ctx), RECT_DY.get(&ctx)), (0xffec, 50));
    rect_position(&mut ctx, 0x60_0000, 0x60_0002);
    rect_size(&mut ctx, 0x60_0004, 0x60_0006);
    assert_eq!([0, 2, 4, 6].map(|o| ctx.rd16(0x60_0000 + o)), [50, 60, 7, 8]);
}

#[test]
fn the_main_window_is_created_and_registered() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for (i, c) in b"CURSOR_1\0RISING LANDS\0".iter().enumerate() {
        ctx.wr8(CURSOR_NAME + i as u32, *c);
    }
    create_main_window(&mut ctx, 0x40_0000, 0);
    assert_eq!(MAIN_WINDOW.get(&ctx), rl_host::win32::WINDOW_BASE);
    // Again without the class: a second window with the next handle.
    create_main_window(&mut ctx, 0x40_0000, 1);
    assert_eq!(MAIN_WINDOW.get(&ctx), rl_host::win32::WINDOW_BASE + 4);
}

#[test]
fn alt_tab_clears_the_active_flag() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ACTIVE_FLAG.set(&mut ctx, 1);
    // Another system key released: nothing.
    assert_eq!(wnd_proc(&mut ctx, 1, 0x105, 8, 0xffff_ffff), 0);
    assert_eq!(ACTIVE_FLAG.get(&ctx), 1);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x105, 9, 0xffff_ffff), 0);
    assert_eq!(ACTIVE_FLAG.get(&ctx), 0);
}

#[test]
fn place_rect_adds_the_offset_and_floors_negatives() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    RECT_DX.set(&mut ctx, 5);
    RECT_DY.set(&mut ctx, 0xfff0);
    place_rect(&mut ctx, 10, 2);
    assert_eq!((RECT_X.get(&ctx), RECT_Y.get(&ctx)), (15, 0));
}

#[test]
fn window_keys_change_the_game_view_settings() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // Other screens ignore keys.
    SCREEN_ID.set(&mut ctx, 1);
    wnd_proc(&mut ctx, 1, 0x100, 0x31, 0);
    assert_eq!(DIGIT_KEY.get(&ctx), 0);
    SCREEN_ID.set(&mut ctx, 0x12);
    VIEW_LIMIT_0.set(&mut ctx, 0x320);
    wnd_proc(&mut ctx, 1, 0x100, 0x35, 0);
    assert_eq!(DIGIT_KEY.get(&ctx), 5);
    for (key, n) in [(0x70u32, 1u8), (0x71, 2), (0x72, 3), (0x73, 4)] {
        wnd_proc(&mut ctx, 1, 0x100, key, 0);
        assert_eq!(DRAW_EVERY.get(&ctx), n);
    }
    // F11 switches the mode: large to small and back.
    VIEW_LIMIT_0.set(&mut ctx, 0x280);
    wnd_proc(&mut ctx, 1, 0x100, 0x7a, 0);
    assert_eq!(VIEW_LIMIT_0.get(&ctx), 0x320);
    wnd_proc(&mut ctx, 1, 0x100, 0x7a, 0);
    assert_eq!(VIEW_LIMIT_0.get(&ctx), 0x280);
    // Minus and plus step the shake byte in the large view.
    VIEW_LIMIT_0.set(&mut ctx, 0x320);
    VIEW_OFFSET_BYTE.set(&mut ctx, 1);
    wnd_proc(&mut ctx, 1, 0x100, 0x6b, 0);
    assert_eq!((VIEW_OFFSET_BYTE.get(&ctx), VIEW_OFFSET_SAVED.get(&ctx)), (0, 0));
    wnd_proc(&mut ctx, 1, 0x100, 0x6d, 0);
    assert_eq!((VIEW_OFFSET_BYTE.get(&ctx), VIEW_REFILL.get(&ctx)), (1, 1));
    // TAB toggles the gauge position; F5 cycles the number value when nothing is selected.
    wnd_proc(&mut ctx, 1, 0x101, 9, 0);
    assert_eq!(GAUGE_BY_MINIMAP.get(&ctx), 1);
    wnd_proc(&mut ctx, 1, 0x101, 0x74, 0);
    assert_eq!(NUMBER_VALUE.get(&ctx), 1);
    wnd_proc(&mut ctx, 1, 0x101, 0x75, 0);
}

#[test]
fn window_messages_update_the_flags_and_scroll_position() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    wnd_proc(&mut ctx, 1, 2, 0, 0);
    wnd_proc(&mut ctx, 1, 0xf, 0, 0);
    wnd_proc(&mut ctx, 1, 0x14, 0, 0);
    ctx.wr8(crate::layout::sprites::DEFAULT_TABLE_DIRTY.addr, 0);
    wnd_proc(&mut ctx, 1, 0x1c, 1, 0);
    assert_eq!((ACTIVE_FLAG.get(&ctx), crate::layout::sprites::DEFAULT_TABLE_DIRTY.get(&ctx)), (1, 1));
    wnd_proc(&mut ctx, 1, 0x200, 0, (49 << 16) | 321);
    assert_eq!((SCROLL_X.get(&ctx), SCROLL_Y.get(&ctx)), (321, 49));
    wnd_proc(&mut ctx, 1, 0x201, 0, 0);
    assert_eq!(SCROLL_FLAG.get(&ctx), 1);
    wnd_proc(&mut ctx, 1, 0x202, 0, 0);
    assert_eq!(CLICK_FLAG.get(&ctx), 1);
    // A right or middle click above the view sets the view flag, below it the scroll flag.
    SCROLL_Y.set(&mut ctx, 10);
    wnd_proc(&mut ctx, 1, 0x203, 0, 0);
    assert_eq!(MOUSE_VIEW_FLAG.get(&ctx), 1);
    SCROLL_Y.set(&mut ctx, 1000);
    SCROLL_FLAG.set(&mut ctx, 0);
    wnd_proc(&mut ctx, 1, 0x203, 0, 0);
    assert_eq!(SCROLL_FLAG.get(&ctx), 1);
    wnd_proc(&mut ctx, 1, 0x204, 0, 0);
    wnd_proc(&mut ctx, 1, 0x205, 0, 0);
    assert_eq!((MOUSE_B_FLAG.get(&ctx), MOUSE_C_FLAG.get(&ctx)), (1, 1));
    assert_eq!(wnd_proc(&mut ctx, 1, 0x999, 0, 0), 0);
    drop(ctx);
    assert!(b.notices.quit);
}
