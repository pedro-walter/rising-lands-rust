use super::*;
use crate::input::group_press::GroupKey;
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
fn a_placed_rectangle_is_offset_floored_and_kept_in_view() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    RECT_DX.set(&mut ctx, 0xfff0);
    RECT_DY.set(&mut ctx, 4);
    // x + dx wraps negative: floored to 0. y + dy is kept.
    place_rect(&mut ctx, 8, 200);
    assert_eq!((RECT_X.get(&ctx), RECT_Y.get(&ctx)), (0, 204));
    // Past the bottom right: pulled back.
    place_rect(&mut ctx, 630, 480);
    assert_eq!((RECT_X.get(&ctx), RECT_Y.get(&ctx)), (598, 448));
}

#[test]
fn activation_starts_the_game_and_sets_the_active_flag() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    activate_if(&mut ctx, 0);
    assert_eq!(ACTIVE_FLAG.get(&ctx), 1);
}

#[test]
fn the_game_keys_set_the_draw_interval_digit_and_view_size() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    VIEW_LIMIT_0.set(&mut ctx, 0x320);
    VIEW_OFFSET_BYTE.set(&mut ctx, 1);
    // Only on the game screen.
    SCREEN_ID.set(&mut ctx, 0x13);
    key_down(&mut ctx, 0, 0x34);
    assert_eq!(DIGIT_KEY.get(&ctx), 0);
    SCREEN_ID.set(&mut ctx, 0x12);
    for (key, every) in [(0x70, 1), (0x71, 2), (0x72, 3), (0x73, 4)] {
        key_down(&mut ctx, 0, key);
        assert_eq!(DRAW_EVERY.get(&ctx), every);
    }
    key_down(&mut ctx, 0, 0x35);
    assert_eq!(DIGIT_KEY.get(&ctx), 5);
    // Minus shrinks the scroll byte (above zero) and plus grows it (below 3).
    key_down(&mut ctx, 0, 0x6b);
    assert_eq!(VIEW_OFFSET_BYTE.get(&ctx), 0);
    key_down(&mut ctx, 0, 0x6b);
    assert_eq!(VIEW_OFFSET_BYTE.get(&ctx), 0, "not below zero");
    key_down(&mut ctx, 0, 0x6d);
    key_down(&mut ctx, 0, 0x6d);
    assert_eq!((VIEW_OFFSET_BYTE.get(&ctx), VIEW_OFFSET_SAVED.get(&ctx)), (2, 2));
    // Only in the large view (limit 0x320).
    VIEW_LIMIT_0.set(&mut ctx, 0x280);
    key_down(&mut ctx, 0, 0x6d);
    assert_eq!(VIEW_OFFSET_BYTE.get(&ctx), 2);
    // F11 switches the mode, and other keys do nothing.
    key_down(&mut ctx, 0, 0x41);
    assert_eq!(VIEW_OFFSET_BYTE.get(&ctx), 2);
}

#[test]
fn the_digit_keys_presses_and_releases_reach_the_backend() {
    let mut b = FlatBackend::default();
    b.group_press = Some(Default::default());
    let mut ctx = b.ctx();
    SCREEN_ID.set(&mut ctx, 0x12);
    let act = |ctx: &mut Ctx, tick| ctx.group_key(GroupKey::Plain { digit: 3, tick });
    key_down(&mut ctx, 0, 0x33);
    assert!(!act(&mut ctx, 1));
    // A repeat of the held key, then a real second press.
    key_down(&mut ctx, 0, 0x33);
    assert!(!act(&mut ctx, 2));
    key_up(&mut ctx, 0x33);
    key_down(&mut ctx, 0, 0x33);
    assert!(act(&mut ctx, 3));
}

#[test]
fn tab_and_the_number_key_change_the_gauge_and_the_number() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    key_up(&mut ctx, 9);
    assert_eq!(GAUGE_BY_MINIMAP.get(&ctx), 1);
    key_up(&mut ctx, 9);
    assert_eq!(GAUGE_BY_MINIMAP.get(&ctx), 0);
    for expected in [1, 2, 3, 0] {
        key_up(&mut ctx, 0x74);
        assert_eq!(NUMBER_VALUE.get(&ctx), expected);
    }
    // With the selection byte set, F5 does nothing.
    crate::misc::set_selection(&mut ctx, 1);
    key_up(&mut ctx, 0x74);
    assert_eq!(NUMBER_VALUE.get(&ctx), 0);
    key_up(&mut ctx, 0x41);
    assert_eq!(NUMBER_VALUE.get(&ctx), 0);
}

#[test]
fn the_window_procedure_handles_its_messages() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // Destroy, paint, the no-op and the activation flag.
    assert_eq!(wnd_proc(&mut ctx, 1, 2, 0, 0), 0);
    assert_eq!(wnd_proc(&mut ctx, 1, 0xf, 0, 0), 0);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x14, 0, 0), 0);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x1c, 1, 0), 0);
    assert_eq!((ACTIVE_FLAG.get(&ctx), DEFAULT_TABLE_DIRTY.get(&ctx)), (1, 1));
    // A key down and up on the game screen.
    SCREEN_ID.set(&mut ctx, 0x12);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x100, 0x31, 0), 0);
    assert_eq!(DIGIT_KEY.get(&ctx), 1);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x101, 9, 0), 0);
    assert_eq!(GAUGE_BY_MINIMAP.get(&ctx), 1);
    // Mouse: the scroll position, then clicks and buttons.
    assert_eq!(wnd_proc(&mut ctx, 1, 0x200, 0, 0x0002_0010), 0);
    assert_eq!((SCROLL_X.get(&ctx), SCROLL_Y.get(&ctx)), (0x10, 2));
    assert_eq!(wnd_proc(&mut ctx, 1, 0x201, 0, 0), 0);
    assert_eq!(SCROLL_FLAG.get(&ctx), 1);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x202, 0, 0), 0);
    assert_eq!(CLICK_FLAG.get(&ctx), 1);
    // A right button press inside the view (y below VIEW_H * 32) sets the view flag, one below it the scroll flag.
    SCROLL_FLAG.set(&mut ctx, 0);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x203, 0, 0), 0);
    assert_eq!(MOUSE_VIEW_FLAG.get(&ctx), 1);
    SCROLL_Y.set(&mut ctx, 480);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x203, 0, 0), 0);
    assert_eq!(SCROLL_FLAG.get(&ctx), 1);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x204, 0, 0), 0);
    assert_eq!(MOUSE_B_FLAG.get(&ctx), 1);
    assert_eq!(wnd_proc(&mut ctx, 1, 0x205, 0, 0), 0);
    assert_eq!(MOUSE_C_FLAG.get(&ctx), 1);
}
