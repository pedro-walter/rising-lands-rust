use super::screen::*;
use crate::layout::map::{SCROLL_X, SCROLL_Y};
use crate::layout::trade::*;
use crate::layout::video::{RECT_X, RECT_Y};
use crate::port::testing::{FlatBackend, sprite_screen};
use crate::port::{Ctx, Mem};

fn setup(ctx: &mut Ctx) {
    sprite_screen(ctx, 0x1000..0x2c00);
    RECT_X.set(ctx, 10);
    RECT_Y.set(ctx, 20);
    // Every sprite of the screen gets a size through the sprite table of the test screen.
}

#[test]
fn stock_panels_draw_only_in_state_two_and_mark_the_pick() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    use crate::port::testing::drawn;
    // Outside state 2 the panel draws nothing.
    draw_offer_stock(&mut ctx, 1, 5);
    assert_eq!(drawn(&ctx).len(), 0);
    PANEL_STATE.set(&mut ctx, 1, 2);
    SIDE.set(&mut ctx, 1, 0);
    ctx.wr16(GIVEN_STOCK + 6, 4);
    ctx.wr16(GIVEN_STOCK + 8, 0);
    PICK_KIND.set(&mut ctx, 2);
    PICK_INDEX.set(&mut ctx, 0);
    PICK_SIDE.set(&mut ctx, 0);
    draw_offer_stock(&mut ctx, 1, 5);
    // In state 2 the offered stock is drawn (one-pixel sprites: two pixels), then the wanted one.
    assert_eq!(drawn(&ctx).len(), 2);
    SIDE.set(&mut ctx, 1, 1);
    PICK_SIDE.set(&mut ctx, 1);
    draw_want_stock(&mut ctx, 1, 5);
    assert_eq!(drawn(&ctx).len(), 4);
}

#[test]
fn unit_panels_walk_the_given_types_from_the_first_shown() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    use crate::port::testing::drawn;
    // State 0: nothing.
    draw_offer_units(&mut ctx, 0, 5);
    assert_eq!(drawn(&ctx).len(), 0);
    PANEL_STATE.set(&mut ctx, 0, 1);
    for t in [0u32, 2, 0x19] {
        ctx.wr16(GIVEN_UNITS + t * 2, 3);
    }
    PICK_KIND.set(&mut ctx, 1);
    PICK_INDEX.set(&mut ctx, 2);
    PICK_SIDE.set(&mut ctx, 0);
    // The pointer over the second box.
    SCROLL_X.set(&mut ctx, 10 + 0x3e + 0x30);
    SCROLL_Y.set(&mut ctx, 20 + 5 + 4);
    draw_offer_units(&mut ctx, 0, 5);
    let offered = drawn(&ctx).len();
    assert_eq!(offered, 5);
    FIRST_SHOWN_PARTNER.set(&mut ctx, 1);
    PICK_SIDE.set(&mut ctx, 1);
    draw_want_units(&mut ctx, 0, 5);
    assert!(drawn(&ctx).len() > offered);
}

#[test]
fn item_rows_flash_the_pick_and_count_the_record_frames() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    sprite_screen(&mut ctx, 0x1000..0x2c00);
    let (units_at, stock_at) = (0x0070_0000, 0x0070_0100);
    for t in [1u32, 0x19] {
        ctx.wr16(units_at + t * 2, 2);
        ctx.wr16(OFFER_UNITS + t * 2, 2);
    }
    ctx.wr16(stock_at + 2, 9);
    // The pick is a unit on the offer side; the record shows it.
    PICK_KIND.set(&mut ctx, 1);
    PICK_INDEX.set(&mut ctx, 1);
    PICK_FLAG_A.set(&mut ctx, 1);
    PICK_KIND_B.set(&mut ctx, 1);
    PICK_INDEX_B.set(&mut ctx, 1);
    SCROLL_X.set(&mut ctx, 10 + 0x28 + 3);
    SCROLL_Y.set(&mut ctx, 20 + 5 + 3);
    draw_offer_row(&mut ctx, 0, 5, units_at, stock_at);
    assert_eq!((PICK_KIND.get(&ctx), PICK_INDEX.get(&ctx)), (0xff, 0xff));
    assert_eq!(PICK_ZERO.get(&ctx), 1);
    // Past thirty frames the record clears.
    PICK_ZERO.set(&mut ctx, 0x1e);
    draw_offer_row(&mut ctx, 0, 5, units_at, stock_at);
    assert_eq!((PICK_FLAG_A.get(&ctx), PICK_ZERO.get(&ctx)), (0, 0));
    // A stock pick on the want side.
    PICK_KIND.set(&mut ctx, 2);
    PICK_INDEX.set(&mut ctx, 1);
    PICK_FLAG_A.set(&mut ctx, 1);
    PICK_KIND_B.set(&mut ctx, 2);
    PICK_INDEX_B.set(&mut ctx, 1);
    SIDE.set(&mut ctx, 0, 1);
    SCROLL_X.set(&mut ctx, 10 + 0x28 + 2 * 0x1e + 3);
    draw_want_row(&mut ctx, 0, 5, units_at, stock_at);
    assert_eq!((PICK_KIND.get(&ctx), PICK_ZERO.get(&ctx)), (0xff, 1));
}

#[test]
fn portrait_flags_zones_and_stock_clicks() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    crate::players::alloc_players(&mut ctx);
    setup(&mut ctx);
    SELF_ONLY.set(&mut ctx, 0, 1);
    draw_partner_portrait(&mut ctx, 0);
    assert_eq!(ctx.rd16(0x49a018), 0x320);
    SELF_ONLY.set(&mut ctx, 0, 0);
    PARTNER.set(&mut ctx, 0, 2);
    draw_partner_portrait(&mut ctx, 0);
    // Clan 2 counts clans 1 and 3 as allies.
    draw_ally_flags(&mut ctx, 0);
    // Zones: nothing under the pointer; then over the frames with their enabled bytes.
    register_zones(&mut ctx);
    for (slot, flag) in
        [(0xeu16, 0x496ed4u32), (0xf, 0x496eec), (0x10, 0x496f04), (0x11, 0x496f1c), (0xc, 0), (0xd, 0), (0x13, 0)]
    {
        if flag != 0 {
            ctx.wr8(flag, 1);
        }
        ctx.wr16(PANEL_ZONES, slot);
        ctx.wr32(PANEL_ZONES + 4, 0);
        ctx.wr32(PANEL_ZONES + 8, 0);
        ctx.wr32(PANEL_ZONES + 0xc, 0x100);
        ctx.wr32(PANEL_ZONES + 0x10, 0x100);
        SCROLL_X.set(&mut ctx, 15);
        SCROLL_Y.set(&mut ctx, 25);
        register_zones(&mut ctx);
    }
    // Stock clicks: a click on the first box adds it and stops; the bar below records a column.
    PANEL_STATE.set(&mut ctx, 1, 2);
    ctx.wr16(GIVEN_STOCK + 6, 4);
    CLICK_FLAG.set(&mut ctx, 1);
    SCROLL_X.set(&mut ctx, 10 + 0x30);
    SCROLL_Y.set(&mut ctx, 20 + 5 + 2);
    click_stock(&mut ctx, 1, 5);
    SIDE.set(&mut ctx, 1, 1);
    click_stock(&mut ctx, 1, 5);
    SCROLL_X.set(&mut ctx, 10 + 0x28 + 0x3d);
    SCROLL_Y.set(&mut ctx, 20 + 0x70);
    click_stock(&mut ctx, 1, 5);
}

#[test]
fn the_whole_screen_draws_and_the_partner_stock_is_clickable() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    crate::players::alloc_players(&mut ctx);
    setup(&mut ctx);
    for (clan, partner) in [(0u32, 1u8), (1, 0)] {
        PARTNER.set(&mut ctx, clan, partner);
        OPEN.set(&mut ctx, clan, 1);
        PANEL_STATE.set(&mut ctx, clan, 1);
    }
    RATIO.set(&mut ctx, 0, 50);
    // Five unit types given (0x00 is outside the types 0x10 to 0x18) enable the scroll flags.
    for t in 0..5 {
        ctx.wr8(GIVEN_FLAGS + t, 1);
    }
    PICK_KIND.set(&mut ctx, 1);
    draw_screen(&mut ctx, 0);
    assert_eq!((PICK_KIND.get(&ctx), PICK_INDEX.get(&ctx)), (0xff, 0xff));
    assert_eq!(ctx.rd8(PANEL_ZONES + 0x44), 0, "the own flags are for the other side when not self-only");
    assert_eq!(ctx.rd8(PANEL_ZONES + 0x74), 1);
    RATIO.set(&mut ctx, 0, 100);
    OPEN.set(&mut ctx, 0, 0);
    draw_screen(&mut ctx, 0);
    // A click on the partner's stock bar and on its first box.
    PANEL_STATE.set(&mut ctx, 1, 2);
    ctx.wr16(GIVEN_STOCK + 6, 4);
    CLICK_FLAG.set(&mut ctx, 1);
    SCROLL_X.set(&mut ctx, 10 + 0x30);
    SCROLL_Y.set(&mut ctx, 20 + 5 + 2);
    click_partner_stock(&mut ctx, 0, 5);
    SIDE.set(&mut ctx, 0, 1);
    click_partner_stock(&mut ctx, 0, 5);
    SCROLL_X.set(&mut ctx, 10 + 0x28 + 0x3d);
    SCROLL_Y.set(&mut ctx, 20 + 0xb4);
    click_partner_stock(&mut ctx, 0, 5);
}
