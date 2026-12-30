use super::test_world::*;
use super::tick::tick_step;
use crate::groups::List;
use crate::layout::buildings::{BuildingType, ClanList, TYPE_18_COUNTS};
use crate::layout::sections::IniSection;
use crate::layout::sprites::UNIT_PAIR_WORDS;
use crate::layout::units::{UnitStats, unit};
use crate::port::{Ctx, Mem};

const AT: u16 = 0x2020;

/// A building of `kind` of extent 5 making unit type 2 (recruit time 10: the target is 1000),
/// with `workers` units of type 9 inside, at progress `progress`.
fn making(ctx: &mut Ctx, kind: u8, workers: u16, progress: u32) -> crate::layout::buildings::Building {
    BuildingType::at(kind as u32).set_extent(ctx, 5);
    UnitStats::at(2).set_recruit_time(ctx, 10);
    UnitStats::at(2).set_max_health(ctx, 500);
    let h = house(ctx, 1, HUMAN, kind, AT);
    h.set_tag(ctx, 2);
    h.set_training_active(ctx, 1);
    h.set_training_progress(ctx, progress);
    for slot in 1..=workers {
        member(ctx, h, slot, 9, AT);
    }
    h
}

#[test]
fn progress_gains_100_plus_the_share_of_workers() {
    for kind in [1, 2, 0xf, 0x10, 0x14, 0xd, 5, 0x12] {
        for (workers, gained) in [(0, 100), (1, 120), (2, 140), (5, 200)] {
            let mut b = town();
            let mut ctx = b.ctx();
            let h = making(&mut ctx, kind, workers, 1);
            tick_step(&mut ctx, 1, 0);
            assert_eq!(h.training_progress(&ctx), 1 + gained, "kind {kind:#x}, {workers} workers");
            assert_eq!(h.training_active(&ctx), 1);
        }
    }
}

#[test]
fn nothing_is_made_without_progress_or_while_idle() {
    for kind in [1, 0xd, 5, 0x12] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = making(&mut ctx, kind, 1, 0);
        tick_step(&mut ctx, 1, 0);
        assert_eq!(h.training_progress(&ctx), 0, "kind {kind:#x}");
        h.set_training_progress(&mut ctx, 5);
        h.set_training_active(&mut ctx, 0);
        tick_step(&mut ctx, 1, 0);
        assert_eq!(h.training_progress(&ctx), 5);
    }
}

#[test]
fn other_types_do_nothing() {
    for kind in [0, 3, 4, 7, 9, 0xa, 0x13] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = making(&mut ctx, kind, 1, 1);
        tick_step(&mut ctx, 1, 0);
        assert_eq!(h.training_progress(&ctx), 1, "kind {kind:#x}");
    }
}

#[test]
fn a_finished_unit_comes_out_facing_as_the_building_type_says() {
    for (kind, facing) in [(1, 4), (0x14, 4), (0xd, 0xe)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = making(&mut ctx, kind, 1, 999);
        // The last gain reaches the target in the same step.
        tick_step(&mut ctx, 1, 0);
        let u = unit(&ctx, 1);
        assert_eq!((u.kind(&ctx), u.facing(&ctx)), (2, facing), "kind {kind:#x}");
        assert_eq!(h.training_progress(&ctx), 0);
    }
}

#[test]
fn a_type_5_at_its_target_starts_its_crew_step() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = making(&mut ctx, 5, 1, 800);
    tick_step(&mut ctx, 1, 0);
    assert_eq!((h.training_progress(&ctx), h.level_rising(&ctx)), (920, 0));
    h.set_training_progress(&mut ctx, 880);
    tick_step(&mut ctx, 1, 0);
    assert_eq!((h.training_progress(&ctx), h.level_rising(&ctx), h.training_active(&ctx)), (1000, 1, 1));
    // The crew step runs once the charge is full: a tag of 0xb makes a unit in phase 0.
    h.set_tag(&mut ctx, 0xb);
    h.set_level(&mut ctx, 6);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(h.field_7e(&ctx), 0);
    h.set_level(&mut ctx, 7);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(h.field_7e(&ctx), 1);
    assert_eq!(unit(&ctx, h.target(&ctx) as u32).kind(&ctx), 0xb);
}

#[test]
fn a_type_5_without_the_flag_does_not_start_its_crew() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = making(&mut ctx, 5, 1, 0);
    h.set_tag(&mut ctx, 0xb);
    h.set_level(&mut ctx, 7);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(h.field_7e(&ctx), 0);
}

fn laboratory(ctx: &mut Ctx, progress: u32) -> crate::layout::buildings::Building {
    let h = making(ctx, 6, 0, progress);
    IniSection::at(2).set_learning(ctx, 3);
    h.set_state(ctx, 4);
    h
}

#[test]
fn a_type_6_learns_its_section_and_clears_the_job() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = laboratory(&mut ctx, 100);
    crate::misc::grid_b_set(&mut ctx, HUMAN, 2);
    crate::misc::grid_b_set(&mut ctx, HUMAN, 3);
    crate::buildings::roster::rebuild_group_list(&mut ctx, HUMAN, 6);
    let section_list = List::from_address(ClanList::BASE + 6 * 0x68);
    assert_eq!(entries(&mut ctx, section_list), [(4, 2), (4, 3)]);
    tick_step(&mut ctx, 1, 0);
    assert_eq!((h.training_progress(&ctx), crate::misc::grid_a_reg(&mut ctx, HUMAN, 2) & 0xff), (200, 0));
    tick_step(&mut ctx, 1, 0);
    assert_eq!(crate::misc::grid_a_reg(&mut ctx, HUMAN, 2) & 0xff, 1);
    assert_eq!(entries(&mut ctx, section_list), [(4, 3)], "what is learnt is offered no more");
    let groups = crate::units::ops::group_record(&mut ctx, HUMAN, 4);
    assert_eq!(entries(&mut ctx, groups), [(4, 2)]);
    assert_eq!((h.tag(&ctx), h.training_active(&ctx), h.training_progress(&ctx), h.state(&ctx)), (0xff, 0, 0, 5));
    assert_eq!((h.link(&ctx), h.target(&ctx), h.field_7c(&ctx)), (NONE, NONE, 0));
}

#[test]
fn an_idle_type_6_learns_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = laboratory(&mut ctx, 1);
    h.set_training_active(&mut ctx, 0);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(h.training_progress(&ctx), 1);
}

#[test]
fn a_busy_type_8_runs_the_rise_below_step_0x80_and_the_task_from_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 8, AT);
    member(&mut ctx, h, 1, 0, AT);
    h.set_target2(&mut ctx, 1);
    h.set_level(&mut ctx, 7);
    tick_step(&mut ctx, 1, 0);
    assert_eq!((h.field_7e(&ctx), h.level_rising(&ctx)), (0, 0), "idle");
    h.set_training_active(&mut ctx, 1);
    tick_step(&mut ctx, 1, 0);
    assert_eq!((h.field_7e(&ctx), h.level_rising(&ctx)), (1, 1), "rise step 0");
    h.set_field_7e(&mut ctx, 0x80);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(h.field_7e(&ctx), 0x81, "task step 0x80");
    // A step neither of them knows.
    h.set_field_7e(&mut ctx, 0xffff);
    h.set_level_rising(&mut ctx, 0);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(h.field_7e(&ctx), 0xffff);
}

#[test]
fn a_busy_type_0xe_runs_the_training_step() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 0xe, AT);
    h.set_tag(&mut ctx, 0xb);
    h.set_level(&mut ctx, 7);
    h.set_level_rising(&mut ctx, 1);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(h.field_82(&ctx), 0);
    h.set_training_active(&mut ctx, 1);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(h.field_82(&ctx), -4i16 as u16);
}

/// The type 0x12 one step short of making its unit; `buildings` of its type stand for the clan.
fn hatch(ctx: &mut Ctx, buildings: u8, progress: u32) -> crate::layout::buildings::Building {
    let h = making(ctx, 0x12, 0, progress);
    UnitStats::at(2).set_recruit_time(ctx, 1);
    TYPE_18_COUNTS.set(ctx, 0, buildings);
    let list = List::from_address(ClanList::BASE + 0x750);
    crate::groups::reset(ctx, list, 1);
    crate::groups::add(ctx, list, 6, 0x10);
    h
}

#[test]
fn a_type_0x12_makes_a_unit_that_walks_into_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = hatch(&mut ctx, 1, 1);
    next_random(&mut ctx, |r| r % 64 == 9);
    tick_step(&mut ctx, 1, 0);
    let u = unit(&ctx, 0);
    assert_eq!((u.kind(&ctx), u.owner(&ctx), u.tile(&ctx)), (0x10, HUMAN, 9), "on the top row");
    assert_eq!(u.state(&ctx), 0xd);
    assert_eq!(h.training_active(&ctx), 0);
    assert_eq!((h.tag(&ctx), h.state(&ctx)), (0xff, 5));
    let list = List::from_address(ClanList::BASE + 0x750);
    assert_eq!(entries(&mut ctx, list), [], "no more of them offered");
}

#[test]
fn a_type_0x12_keeps_the_offer_while_buildings_outnumber_units() {
    let mut b = town();
    let mut ctx = b.ctx();
    hatch(&mut ctx, 2, 1);
    tick_step(&mut ctx, 1, 0);
    let list = List::from_address(ClanList::BASE + 0x750);
    assert_eq!(entries(&mut ctx, list), [(6, 0x10)]);
    // With a unit of the type counted, the same two buildings do not outnumber it by more.
    hatch(&mut ctx, 2, 1);
    ctx.wr16(UNIT_PAIR_WORDS + 0x20, 1);
    tick_step(&mut ctx, 1, 0);
    assert_eq!(entries(&mut ctx, list), []);
}

#[test]
fn a_type_0x12_short_of_its_target_makes_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = making(&mut ctx, 0x12, 0, 1);
    tick_step(&mut ctx, 1, 0);
    assert_eq!((h.training_progress(&ctx), h.tag(&ctx)), (101, 2));
    assert_eq!(unit(&ctx, 0).state(&ctx), 0);
}
