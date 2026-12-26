//! Tests for the building ports that no captured scenario calls (the others are difftested).

use super::*;
use crate::port::testing::FlatBackend;

fn rec(id: u32) -> Building {
    Building::at(id)
}

#[test]
fn find_next_scans_from_the_start_index() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    rec(5).set_owner(&mut ctx, 2);
    rec(5).set_kind(&mut ctx, 3);
    rec(9).set_owner(&mut ctx, 2);
    rec(9).set_kind(&mut ctx, 3);
    assert_eq!(find_next(&mut ctx, 0, 3, 2), 5);
    assert_eq!(find_next(&mut ctx, 6, 3, 2), 9);
    assert_eq!(find_next(&mut ctx, 0x1_0006, 3, 2), 0x1_0009, "upper bits of the counter stay");
    assert_eq!(find_next(&mut ctx, 10, 3, 2), 0xffff);
    assert_eq!(find_next(&mut ctx, 1000, 0, 0), 0xffff);
}

#[test]
fn slot_checks_use_the_clan_building() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    CLAN_BUILDING.set(&mut ctx, 1, 0xffff);
    assert_eq!(slot_tag_is(&mut ctx, 0, 1), 0);
    CLAN_BUILDING.set(&mut ctx, 1, 4);
    rec(4).set_tag(&mut ctx, 7);
    let addr = rec(4).address() & !0xff;
    assert_eq!(slot_tag_is(&mut ctx, 7, 1), addr | 1);
    assert_eq!(slot_tag_is_2(&mut ctx, 8, 1), addr);
    assert_eq!(slot_training(&mut ctx, 1), addr);
    rec(4).set_training_progress(&mut ctx, 0x1_0000);
    assert_eq!(slot_training(&mut ctx, 1), addr | 1);
}

#[test]
fn idle_at_0_needs_level_0_and_no_rising() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let r = rec(2);
    assert_eq!(idle_at_0(&mut ctx, 2), (r.address() & !0xff) | 1);
    r.set_level_rising(&mut ctx, 1);
    assert_eq!(idle_at_0(&mut ctx, 2), r.address() & !0xff);
    r.set_level_rising(&mut ctx, 0);
    r.set_level(&mut ctx, 3);
    assert_eq!(idle_at_0(&mut ctx, 2), r.address() & !0xff);
}

#[test]
fn level_ramps_and_checks() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let r = rec(2);
    r.set_kind(&mut ctx, 1);
    r.set_level_rising(&mut ctx, 1);
    for want in 1..=7 {
        step_level(&mut ctx, 2);
        assert_eq!(r.level(&ctx), want);
    }
    step_level(&mut ctx, 2);
    assert_eq!(r.level(&ctx), 7);
    assert_eq!(charged_at_7(&mut ctx, 2), (r.address() & !0xff) | 1);
    assert_eq!(charged_at_0xf(&mut ctx, 2), r.address() & !0xff);
    r.set_level_rising(&mut ctx, 0);
    step_level(&mut ctx, 2);
    assert_eq!(r.level(&ctx), 6);
    assert_eq!(charged_at_7(&mut ctx, 2), r.address() & !0xff);
    // Types 5, 8 and 0xe hold still while bit 0 of the loop flags is set.
    r.set_kind(&mut ctx, 5);
    LOOP_FLAGS.set(&mut ctx, 1);
    step_level(&mut ctx, 2);
    assert_eq!(r.level(&ctx), 6);
    LOOP_FLAGS.set(&mut ctx, 0);
    step_level(&mut ctx, 2);
    assert_eq!(r.level(&ctx), 5);
    r.set_level(&mut ctx, 0);
    step_level(&mut ctx, 2);
    assert_eq!(r.level(&ctx), 0);
}

#[test]
fn clearing_a_task_resets_the_fields() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let r = rec(3);
    r.set_training_active(&mut ctx, 1);
    r.set_state(&mut ctx, 4);
    r.set_training_progress(&mut ctx, 77);
    r.set_field_82(&mut ctx, 5);
    clear_task(&mut ctx, 3);
    assert_eq!((r.training_active(&ctx), r.state(&ctx), r.training_progress(&ctx)), (0, 5, 0));
    assert_eq!((r.link(&ctx), r.tag(&ctx), r.target(&ctx), r.target2(&ctx)), (0xffff, 0xff, 0xffff, 0xffff));
    assert_eq!(r.field_82(&ctx), 0);
    r.set_state(&mut ctx, 3);
    clear_task(&mut ctx, 3);
    assert_eq!(r.state(&ctx), 3);
}

#[test]
fn training_flag_accessors() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let r = rec(6);
    assert_eq!(is_idle(&mut ctx, 6), 1);
    start_training(&mut ctx, 6);
    assert_eq!(training_flag(&mut ctx, 6), (r.address() & !0xff) | 1);
    assert_eq!(is_idle(&mut ctx, 6), 0);
    r.set_kind(&mut ctx, 0x11);
    assert_eq!(is_idle(&mut ctx, 6), (6 * 0x114) & !0xff);
    stop_training(&mut ctx, 6);
    assert_eq!(training_flag(&mut ctx, 6), r.address() & !0xff);
}

#[test]
fn percent_target_and_state_checks() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    BUILD_UNIT.set(&mut ctx, 200);
    rec(1).set_amount(&mut ctx, 50);
    assert_eq!(amount_percent(&mut ctx, 1), 25);
    assert_eq!(amount_percent(&mut ctx, 0xffff), 0);
    CLAN_BUILDING.set(&mut ctx, 2, 8);
    set_target(&mut ctx, 2, 3, 8);
    assert_eq!((rec(8).target(&ctx), rec(8).tag(&ctx)), (0, 0), "tag 3 on itself is skipped");
    set_target(&mut ctx, 2, 3, 9);
    assert_eq!((rec(8).target(&ctx), rec(8).tag(&ctx)), (9, 3));
    set_target(&mut ctx, 2, 4, 8);
    assert_eq!((rec(8).target(&ctx), rec(8).tag(&ctx)), (8, 4));
    assert_eq!(field_104_is_3(&mut ctx, 8), 0);
    rec(8).set_field_104(&mut ctx, 3);
    assert_eq!(field_104_is_3(&mut ctx, 8), 1);
}

#[test]
fn at_view_origin_looks_up_the_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // View origin (3, 2) plus a scroll of 1 tile each way: tile (4, 3).
    VIEW_X.set(&mut ctx, 3);
    VIEW_Y.set(&mut ctx, 2);
    SCROLL_X.set(&mut ctx, 40);
    SCROLL_Y.set(&mut ctx, 33);
    TILE_CLASS_PTR.set(&mut ctx, 0x60_0000);
    ctx.wr8(0x60_0000 + 0x0304, 9);
    TERRAIN_MARKERS.set(&mut ctx, 1, 9);
    let r = rec(7);
    r.set_tile(&mut ctx, 0x0304);
    r.set_state(&mut ctx, 5);
    r.set_owner(&mut ctx, 1);
    // The state test reads the record numbered like the clan.
    assert_eq!(at_view_origin(&mut ctx, 1), 0xffff);
    rec(1).set_state(&mut ctx, 5);
    assert_eq!(at_view_origin(&mut ctx, 1), 7);
    assert_eq!(at_view_origin(&mut ctx, 2), 0xffff);
    TERRAIN_MARKERS.set(&mut ctx, 1, 8);
    assert_eq!(at_view_origin(&mut ctx, 1), 0xffff);
}

#[test]
fn centre_tile_adds_half_the_footprint() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let r = rec(0);
    r.set_kind(&mut ctx, 2);
    r.set_tile(&mut ctx, 0x0a0b);
    BuildingFootprint::at(2).set_width(&mut ctx, 5);
    BuildingFootprint::at(2).set_height(&mut ctx, 7);
    assert_eq!(centre_tile(&mut ctx, 0, 0xabcd_0000), 0xabcd_0000 + 0x0a0b + 0x300 + 2);
}

#[test]
fn extent_depends_on_the_type() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for (kind, extent) in [(1u32, 6u8), (0xe, 9), (0x13, 20)] {
        BuildingType::at(kind).set_extent(&mut ctx, extent);
    }
    EXTENT_ADJUST.set(&mut ctx, 4);
    rec(0).set_kind(&mut ctx, 1);
    assert_eq!(extent(&mut ctx, 0), 6);
    rec(0).set_kind(&mut ctx, 0xe);
    assert_eq!(extent(&mut ctx, 0), 8);
    rec(0).set_kind(&mut ctx, 0x13);
    assert_eq!(extent(&mut ctx, 0), 16);
}

#[test]
fn construction_claims_by_progress() {
    use crate::layout::buildings::Building;
    use crate::layout::map::TILE_CLASS_PTR;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    TILE_CLASS_PTR.set(&mut ctx, 0x60_0000);
    let class = |ctx: &Ctx, t: u32| ctx.rd8(0x60_0000 + t);
    let site = Building::at(1);
    site.set_kind(&mut ctx, 0xa);
    site.set_tile(&mut ctx, 0x0505);
    site.set_field_84(&mut ctx, 0x50);
    super::construction::claim_site(&mut ctx, 1);
    assert_eq!((class(&ctx, 0x0506), class(&ctx, 0x0605), class(&ctx, 0x0607)), (0x3b, 0x40, 0));
    // Past the last threshold only the fixed tile is claimed.
    site.set_tile(&mut ctx, 0x1010);
    site.set_field_84(&mut ctx, 0xc0);
    super::construction::claim_site(&mut ctx, 1);
    assert_eq!((class(&ctx, 0x1011), class(&ctx, 0x1110), class(&ctx, 0x1111)), (0x3b, 0, 0));
}

#[test]
fn a_site_off_the_map_is_rejected_whole() {
    use crate::layout::buildings::{BuildingFootprint, SITE_GRID, SITE_OK};
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let f = BuildingFootprint::at(1);
    f.set_width(&mut ctx, 3);
    f.set_height(&mut ctx, 3);
    ctx.wr8(SITE_GRID + 4, 0x55);
    assert_eq!(super::placement::check_site(&mut ctx, 1, 0x0500, 2), SITE_GRID & !0xff);
    assert_eq!((SITE_OK.get(&ctx), ctx.rd8(SITE_GRID + 4)), (0, 0));
}
