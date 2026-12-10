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
