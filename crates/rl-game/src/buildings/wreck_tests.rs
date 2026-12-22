//! Tests of the last step of a building that comes down ([`super::wreck`]).

use super::area::watch_footprint;
use super::test_world::*;
use super::wreck::wreck;
use crate::layout::RNG_SEED;
use crate::layout::buildings::{Building, CLAN_4DFAB8, CLAN_BUILDING};
use crate::layout::map::{TILE_CLASS_PTR, TILE_FLAGS_PTR, TILE_IMAGES_PTR, TILE_OCCUPANT_PTR};
use crate::layout::units::unit;
use crate::port::{Ctx, Mem};
use crate::rng;

const ID: u16 = 3;
/// Near the middle of the view.
const AT: u16 = 0x0505;
const TILES: [u16; 4] = [AT, AT + 1, AT + 0x100, AT + 0x101];

/// The draws of the generator from `seed`.
fn draws<const N: usize>(mut seed: u32) -> [u32; N] {
    std::array::from_fn(|_| rng::step(&mut seed))
}

fn seed_where<const N: usize>(ctx: &mut Ctx, want: impl Fn([u32; N]) -> bool) -> u32 {
    let seed = (1..).find(|&s| want(draws(s))).unwrap();
    RNG_SEED.set(ctx, seed);
    seed
}

#[test]
fn walls_lose_the_countdown_and_the_last_owner_is_remembered() {
    for (kind, countdown) in [(9, 0), (0xc, 0), (1, 1)] {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, ID, OTHER, kind, AT);
        h.set_field_84(ctx, 1);
        // Not reached by the rest: occupied buildings are only removed.
        member(ctx, h, 1, 9, AT);
        member(ctx, h, 2, 9, AT);
        wreck(ctx, ID);
        assert_eq!(CLAN_4DFAB8.get(ctx), OTHER);
        if kind != 1 {
            assert_eq!(h.field_84(ctx), countdown, "kind {kind:#x}");
        }
    }
    let mut b = town();
    let ctx = &mut b.ctx();
    CLAN_4DFAB8.set(ctx, 1);
    let h = house(ctx, ID, NOBODY, 9, AT);
    wreck(ctx, ID);
    assert_eq!(CLAN_4DFAB8.get(ctx), 1);
    assert_eq!(h.field_84(ctx), 0);
}

#[test]
fn a_flagged_building_has_its_footprint_freed_and_crashes_for_its_owner() {
    for (owner, sounds) in [(HUMAN, true), (OTHER, false)] {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, ID, owner, 1, AT);
        h.set_field_90(ctx, 1);
        h.set_field_84(ctx, 0x100);
        for t in TILES {
            crate::map::tiles::tile_flags_set(ctx, t, 1);
        }
        wreck(ctx, ID);
        assert_eq!(h.field_90(ctx), 0);
        for t in TILES {
            assert_eq!(ctx.rd8(TILE_FLAGS_PTR.get(ctx) + t as u32) & 1, 0);
        }
        assert_eq!(building_sound(ctx, h), sounds.then_some((0x1_0500, 0x100)));
    }
}

#[test]
fn an_unflagged_building_keeps_its_tiles() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, ID, HUMAN, 1, AT);
    h.set_field_84(ctx, 0x100);
    crate::map::tiles::tile_flags_set(ctx, AT, 1);
    wreck(ctx, ID);
    assert_eq!(ctx.rd8(TILE_FLAGS_PTR.get(ctx) + AT as u32) & 1, 1);
    assert_eq!(building_sound(ctx, h), None);
}

#[test]
fn an_occupied_building_is_removed_and_the_unit_that_came_out_halved() {
    for (health, halved) in [(101, 51), (100, 50)] {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, ID, HUMAN, 1, AT);
        h.set_field_84(ctx, 0x100);
        let u = member(ctx, h, 1, 9, AT);
        u.set_word_9a(ctx, health);
        wreck(ctx, ID);
        assert_eq!(unit(ctx, 1).word_9a(ctx), halved);
        // Removed instead of counted down.
        assert_eq!(h.field_84(ctx), 0x100);
    }
}

#[test]
fn the_countdown_drops_by_the_roll_or_runs_out() {
    let run = |countdown: u16, second_even: bool| {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, ID, HUMAN, 0, AT);
        h.set_field_84(ctx, countdown);
        seed_where(ctx, |[a, b]: [u32; 2]| a % 0x19 == 4 && (b % 2 == 0) == second_even);
        wreck(ctx, ID);
        let claimed = ctx.rd8(TILE_CLASS_PTR.get(ctx) + AT as u32) != 0;
        (h.field_84(ctx), claimed, h.state(ctx))
    };
    // The roll is 8 + 4 = 12.
    assert_eq!(run(100, true), (88, true, 4));
    assert_eq!(run(100, false), (100, false, 4));
    assert_eq!(run(13, true), (1, true, 4));
    assert_eq!(run(12, true), (0, false, 4));
}

/// A wrecked building (countdown 0) with `tweak` applied first, with the seed used.
fn wipe(tweak: impl FnOnce(&mut Ctx, Building)) -> (crate::port::testing::FlatBackend, u32) {
    let mut b = town();
    let seed;
    {
        let ctx = &mut b.ctx();
        let h = house(ctx, ID, OTHER, 1, AT);
        h.set_field_84(ctx, 0);
        for t in TILES {
            ctx.wr16(TILE_OCCUPANT_PTR.get(ctx) + t as u32 * 2, 0);
        }
        crate::buildings::placement::stamp_on_map(ctx, AT as u32, 0x200, ID as u32);
        tweak(ctx, h);
        // Some tile of each kind of rubble.
        seed = seed_where(ctx, |d: [u32; 12]| {
            let r = rubble(d);
            r.iter().any(|x| matches!(x, Rubble::Class(_))) && r.iter().any(|x| matches!(x, Rubble::Image(_)))
        });
        wreck(ctx, ID);
    }
    (b, seed)
}

#[derive(Debug, PartialEq)]
enum Rubble {
    Class(u8),
    Image(u16),
}

/// What the four tiles of a footprint of clear tiles get from these draws.
fn rubble(d: [u32; 12]) -> Vec<Rubble> {
    let mut at = d.into_iter();
    (0..4)
        .map(|_| {
            if at.next().unwrap().is_multiple_of(3) {
                Rubble::Class((at.next().unwrap() % 0xb + 0xc) as u8)
            } else {
                Rubble::Image(((at.next().unwrap() & 7) + 0x19d) as u16)
            }
        })
        .collect()
}

#[test]
fn a_wiped_building_leaves_rubble_over_its_footprint() {
    let (mut b, seed) = wipe(|_, _| {});
    let ctx = &mut b.ctx();
    let want = rubble(draws(seed));
    for (&t, want) in TILES.iter().zip(want) {
        let class = ctx.rd8(TILE_CLASS_PTR.get(ctx) + t as u32);
        let image = ctx.rd16(TILE_IMAGES_PTR.get(ctx) + t as u32 * 2);
        match want {
            Rubble::Class(c) => assert_eq!(class, c),
            Rubble::Image(i) => assert_eq!((class, image), (0, i)),
        }
        // Lifted from the map.
        assert_eq!(ctx.rd16(TILE_OCCUPANT_PTR.get(ctx) + t as u32 * 2), 0);
        assert_eq!(ctx.rd8(TILE_FLAGS_PTR.get(ctx) + t as u32) & 1, 1);
    }
}

#[test]
fn a_wiped_building_loses_its_record_and_its_slot() {
    let (mut b, _) = wipe(|ctx, h| {
        h.set_training_active(ctx, 1);
        h.set_level_rising(ctx, 1);
        h.set_level(ctx, 3);
        h.set_tag(ctx, 2);
        h.set_link(ctx, 1);
        h.set_field_7c(ctx, 1);
        h.set_field_7e(ctx, 1);
        h.set_field_80(ctx, 1);
        h.set_field_82(ctx, 1);
        h.set_training_progress(ctx, 1);
        h.set_progress(ctx, 1);
        h.set_slot_flag(ctx, 0);
        CLAN_BUILDING.set(ctx, OTHER as u32, ID);
        watch_footprint(ctx, ID, HUMAN, 1);
        h.set_watch(ctx, HUMAN as u32, 1);
        assert_eq!(watchers(ctx, HUMAN, AT + 1), 1);
    });
    let ctx = &mut b.ctx();
    let h = Building::at(ID as u32);
    assert_eq!((h.state(ctx), h.progress(ctx), h.slot_flag(ctx)), (0, 0, 0xff));
    assert_eq!((h.training_active(ctx), h.level_rising(ctx), h.level(ctx)), (0, 0, 0));
    assert_eq!((h.tag(ctx), h.link(ctx), h.training_progress(ctx)), (0xff, 0xffff, 0));
    assert_eq!((h.field_7c(ctx), h.field_7e(ctx), h.field_80(ctx), h.field_82(ctx)), (0, 0, 0, 0));
    assert_eq!(CLAN_BUILDING.get(ctx, OTHER as u32), 0xffff);
    assert_eq!((watchers(ctx, HUMAN, AT + 1), h.watch(ctx, HUMAN as u32)), (0, 0));
}

#[test]
fn a_wiped_building_leaves_another_slot_alone() {
    let (mut b, _) = wipe(|ctx, _| CLAN_BUILDING.set(ctx, OTHER as u32, ID + 1));
    assert_eq!(CLAN_BUILDING.get(&b.ctx(), OTHER as u32), ID + 1);
}

#[test]
fn rubble_only_lands_on_clear_tiles() {
    let (mut b, _) = wipe(|ctx, _| {
        for t in TILES {
            let at = TILE_CLASS_PTR.get(ctx) + t as u32;
            ctx.wr8(at, 0x30);
        }
    });
    let ctx = &mut b.ctx();
    for t in TILES {
        // The footprint's tiles get their ground back, but no rubble.
        let image = ctx.rd16(TILE_IMAGES_PTR.get(ctx) + t as u32 * 2);
        assert!(!(0x19d..0x1a5).contains(&image), "{image:#x}");
    }
}
