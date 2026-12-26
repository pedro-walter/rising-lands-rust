use super::crew::step;
use super::test_world::*;
use crate::layout::buildings::{Building, CLAN_BUILDING};
use crate::layout::units::{UnitStats, unit};
use crate::map::scan::watch_disc;
use crate::port::Ctx;
use crate::units::lifecycle::remove_from_map;

const AT: u16 = 0x2020;

/// A building of `kind` sending out a unit of type `tag`, at phase `phase`, the unit in slot 0.
fn sending(ctx: &mut Ctx, kind: u8, tag: u8, phase: u16) -> Building {
    let h = house(ctx, 1, HUMAN, kind, AT);
    h.set_tag(ctx, tag);
    h.set_field_7e(ctx, phase);
    h.set_target(ctx, 0);
    h
}

#[test]
fn phase_0_makes_the_unit_on_its_tile_and_hides_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = sending(&mut ctx, 5, 0xc, 0);
    h.set_target(&mut ctx, NONE);
    step(&mut ctx, 1, 0);
    assert_eq!((h.target(&ctx), h.field_7e(&ctx)), (0, 1));
    let u = unit(&ctx, 0);
    assert_eq!((u.kind(&ctx), u.tile(&ctx), u.facing(&ctx), u.state(&ctx)), (0xc, AT + 0x203, 0xc, 0xe));
}

#[test]
fn phase_1_widens_both_counters_up_to_the_bound_of_the_type() {
    for (tag, bound) in [(0xb, 0x42), (0xc, 0x52), (0xd, 0x44), (0xe, 0x4e), (0xf, 0x4a)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = sending(&mut ctx, 5, tag, 1);
        put(&mut ctx, 0, HUMAN, tag, AT);
        h.set_field_80(&mut ctx, bound - 2);
        h.set_field_82(&mut ctx, 5);
        step(&mut ctx, 1, 0);
        assert_eq!((h.field_80(&ctx), h.field_82(&ctx), h.field_7e(&ctx)), (bound, 7, 1), "type {tag:#x}");
        step(&mut ctx, 1, 0);
        assert_eq!((h.field_80(&ctx), h.field_82(&ctx), h.field_7e(&ctx)), (bound, 7, 2));
    }
}

#[test]
fn phase_1_waits_for_the_corner_tile() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = sending(&mut ctx, 5, 0xb, 1);
    put(&mut ctx, 0, HUMAN, 0xb, AT);
    for t in 0..0x4000 {
        block(&mut ctx, t);
    }
    step(&mut ctx, 1, 0);
    assert_eq!((h.field_80(&ctx), h.field_7e(&ctx)), (0, 1));
}

#[test]
fn phase_2_counts_up_to_the_edge_of_the_type() {
    for (tag, edge) in [(0xb, 0x78), (0xc, 0x86), (0xd, 0x74), (0xe, 0x7a), (0xf, 0x78), (2, 0x30)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = sending(&mut ctx, 5, tag, 2);
        h.set_field_82(&mut ctx, edge - 4);
        step(&mut ctx, 1, 0x30);
        assert_eq!((h.field_82(&ctx), h.field_7e(&ctx)), (edge - 2, 2), "type {tag:#x}");
        step(&mut ctx, 1, 0x30);
        assert_eq!((h.field_82(&ctx), h.field_7e(&ctx)), (edge, 3));
    }
}

/// Phase 3 with the unit made and two workers' places in the group list filled by `workers`.
fn leaving(ctx: &mut Ctx, kind: u8, workers: u16) -> Building {
    UnitStats::at(9).set_max_health(ctx, 2000);
    let h = sending(ctx, kind, 0xb, 3);
    put(ctx, 0, HUMAN, 0xb, AT);
    for slot in 1..=workers {
        member(ctx, h, slot, 9, AT).set_health(ctx, 100);
    }
    h.set_level_rising(ctx, 1);
    h.set_field_80(ctx, 9);
    h.set_state(ctx, 4);
    CLAN_BUILDING.set(ctx, HUMAN as u32, 1);
    watch_disc(ctx, AT, 8, HUMAN);
    h
}

#[test]
fn phase_3_takes_a_worker_aboard_and_leaves_the_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = leaving(&mut ctx, 5, 1);
    let corner = crate::buildings::corner_tile(&mut ctx, 1, h.address(), 1) as u16;
    step(&mut ctx, 1, 0);
    let u = unit(&ctx, 0);
    assert_eq!((u.kind(&ctx), u.tile(&ctx), u.facing(&ctx)), (0xb, corner, 0xd));
    let worker = unit(&ctx, 1);
    assert_eq!((worker.state(&ctx), worker.health(&ctx)), (0xe, 1100), "aboard, and 1000 better");
    assert_eq!(entries(&mut ctx, u.load().address()), [(1, 1)]);
    assert_eq!(entries(&mut ctx, list(h)), []);
    assert_eq!((h.owner(&ctx), CLAN_BUILDING.get(&ctx, 0)), (NOBODY, NONE));
    assert_eq!(
        (h.tag(&ctx), h.field_7e(&ctx), h.field_80(&ctx), h.level_rising(&ctx), h.state(&ctx)),
        (0xff, 0, 0, 0, 5)
    );
    remove_from_map(&mut ctx, 0);
    assert_eq!(watchers(&ctx, HUMAN, AT), 0);
}

#[test]
fn phase_3_keeps_a_building_that_still_has_a_worker() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = leaving(&mut ctx, 5, 2);
    step(&mut ctx, 1, 0);
    assert_eq!((h.owner(&ctx), CLAN_BUILDING.get(&ctx, 0)), (HUMAN, 1));
    assert_eq!(entries(&mut ctx, list(h)), [(1, 2)]);
    assert_eq!((h.tag(&ctx), h.field_7e(&ctx)), (0xff, 0), "the job ends all the same");
    assert!(watchers(&ctx, HUMAN, AT) > 0);
}

#[test]
fn phase_3_of_a_type_0x14_keeps_its_counters() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = leaving(&mut ctx, 0x14, 1);
    h.set_state(&mut ctx, 3);
    step(&mut ctx, 1, 0);
    assert_eq!((h.field_80(&ctx), h.state(&ctx), h.tag(&ctx)), (9, 3, 0xff));
}

#[test]
fn phase_3_drops_the_watchers_of_the_building_type() {
    for (kind, radius) in
        [(0, 0x14), (2, 10), (4, 5), (0xa, 7), (0xb, 7), (0x11, 4), (0x13, 4), (0x15, 4), (1, 8), (0xf, 8)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = leaving(&mut ctx, kind, 1);
        crate::map::scan::unwatch_disc(&mut ctx, AT, 8, HUMAN);
        watch_disc(&mut ctx, AT, radius, HUMAN);
        remove_from_map(&mut ctx, 1);
        remove_from_map(&mut ctx, 0);
        step(&mut ctx, 1, 0);
        remove_from_map(&mut ctx, 0);
        assert_eq!(h.owner(&ctx), NOBODY, "kind {kind:#x}");
        let watched = (0..0x40u16).flat_map(|y| (0..0x40).map(move |x| y << 8 | x));
        assert_eq!(watched.filter(|&t| watchers(&ctx, HUMAN, t) != 0).count(), 0, "kind {kind:#x}");
    }
}

#[test]
fn walls_keep_their_watchers_and_later_phases_do_nothing() {
    for kind in [9, 0xc] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = leaving(&mut ctx, kind, 1);
        step(&mut ctx, 1, 0);
        assert_eq!(h.owner(&ctx), NOBODY, "kind {kind:#x}");
        assert!(watchers(&ctx, HUMAN, AT + 8) > 0, "kind {kind:#x}");
    }
    let mut b = town();
    let mut ctx = b.ctx();
    let h = sending(&mut ctx, 5, 0xb, 4);
    step(&mut ctx, 1, 0);
    assert_eq!((h.field_7e(&ctx), h.field_82(&ctx), h.tag(&ctx)), (4, 0, 0xb));
}
