use super::area::free_tile_near_corner;
use super::events::{
    advance_construction, change_sound, claim_clan_slot, lower_alternate_progress, occupied, remove_building,
};
use super::test_world::*;
use super::{corner_tile, sites};
use crate::layout::buildings::{Building, BuildingType, CLAN_BUILDING, UNAFFORDED_A};
use crate::layout::economy::Storage;
use crate::layout::map::{TERRAIN_MARKERS, TILE_OCCUPANT_PTR, VIEW_H, VIEW_W, VIEW_X};
use crate::layout::sound::{CHANNEL_TOP, CHANNEL_TOP_EMPTY, Channel, EXTRA_INDEXES};
use crate::layout::units::{LIST_OWNER, unit};
use crate::map::scan::watch_disc;
use crate::minimap::BUF_SHOWN;
use crate::port::{Ctx, Mem};
use crate::units::lifecycle::remove_from_map;

/// 7 tiles from the middle of the view: full volume.
const NEAR: u16 = 0x0505;
/// 100 tiles off to the side: silent.
const FAR: u16 = 0x0564;
const BARRACKS: u8 = 1;

fn key(kind: u8, code: u32) -> u32 {
    (kind as u32) << 16 | code
}

#[test]
fn each_change_has_its_own_sound_in_the_first_bank() {
    let keys = [0, 0x1_0300, 0x2_0000, 0x1_0000, 0x1_0100, 0x2_0100, 0x2_0200, 0x700];
    for (kind, want) in (0..).zip(keys) {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = house(&mut ctx, 1, HUMAN, BARRACKS, NEAR);
        change_sound(&mut ctx, 1, kind, 0);
        assert_eq!(building_sound(&ctx, h), Some((want, 0x100)), "change {kind}");
    }
}

#[test]
fn a_new_change_releases_the_channel_of_the_old_one() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, NEAR);
    change_sound(&mut ctx, 1, 1, 0);
    change_sound(&mut ctx, 1, 3, 0);
    assert_eq!(building_sound(&ctx, h), Some((0x1_0000, 0x100)));
}

#[test]
fn occupied_counts_like_the_group_tests() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, NEAR);
    let all = |ctx: &mut Ctx| [BARRACKS, 2, 0x15].map(|k| occupied(ctx, h.addr, k, 1));
    assert_eq!(all(&mut ctx), [false; 3]);
    member(&mut ctx, h, 1, 0, NEAR);
    assert_eq!(all(&mut ctx), [false, true, true]);
    member(&mut ctx, h, 2, 9, NEAR);
    assert_eq!(all(&mut ctx), [true; 3]);
}

#[test]
fn a_type_0xc_takes_the_clan_slot_without_checks() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 7, OTHER, 0xc, NEAR);
    h.set_state(&mut ctx, 0);
    claim_clan_slot(&mut ctx, 7);
    assert_eq!(CLAN_BUILDING.get(&ctx, OTHER as u32), 7);
    // Manned and of the clan being played, it still makes no sound.
    let h2 = house(&mut ctx, 8, HUMAN, 0xc, NEAR);
    member(&mut ctx, h2, 1, 9, NEAR);
    claim_clan_slot(&mut ctx, 8);
    assert_eq!(CLAN_BUILDING.get(&ctx, HUMAN as u32), 8);
    assert_eq!((building_sound(&ctx, h), building_sound(&ctx, h2)), (None, None));
}

#[test]
fn a_manned_building_takes_the_slot_and_sounds_for_the_list_owner() {
    let mut b = town();
    let mut ctx = b.ctx();
    CLAN_BUILDING.set(&mut ctx, HUMAN as u32, NONE);
    CLAN_BUILDING.set(&mut ctx, OTHER as u32, NONE);
    let h = house(&mut ctx, 7, HUMAN, BARRACKS, NEAR);
    claim_clan_slot(&mut ctx, 7);
    assert_eq!(CLAN_BUILDING.get(&ctx, HUMAN as u32), NONE, "nobody inside");
    member(&mut ctx, h, 1, 9, NEAR);
    h.set_state(&mut ctx, 0);
    claim_clan_slot(&mut ctx, 7);
    assert_eq!(CLAN_BUILDING.get(&ctx, HUMAN as u32), NONE, "not in use");
    h.set_state(&mut ctx, 4);
    claim_clan_slot(&mut ctx, 7);
    assert_eq!(CLAN_BUILDING.get(&ctx, HUMAN as u32), 7);
    assert_eq!(building_sound(&ctx, h), Some((key(BARRACKS, 0x800), 0x100)));
    let other = house(&mut ctx, 8, OTHER, BARRACKS, NEAR);
    member(&mut ctx, other, 2, 9, NEAR);
    claim_clan_slot(&mut ctx, 8);
    assert_eq!(CLAN_BUILDING.get(&ctx, OTHER as u32), 8);
    assert_eq!(building_sound(&ctx, other), None, "not the clan being played");
}

#[test]
fn a_building_with_a_channel_keeps_its_sound() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 7, HUMAN, BARRACKS, NEAR);
    member(&mut ctx, h, 1, 9, NEAR);
    change_sound(&mut ctx, 7, 1, 0);
    claim_clan_slot(&mut ctx, 7);
    assert_eq!(building_sound(&ctx, h), Some((0x1_0300, 0x100)));
}

#[test]
fn lowering_the_alternate_progress_stops_at_zero() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, NEAR);
    h.set_alternate_progress(&mut ctx, 5);
    lower_alternate_progress(&mut ctx, 1);
    assert_eq!(h.alternate_progress(&ctx), 3);
    assert_eq!(building_sound(&ctx, h), Some((key(BARRACKS, 0x2500), 0x100)));
    h.set_alternate_progress(&mut ctx, 1);
    lower_alternate_progress(&mut ctx, 1);
    assert_eq!(h.alternate_progress(&ctx), 0);
}

#[test]
fn construction_advances_by_2_and_finishes_at_the_build_time() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, NEAR);
    BuildingType::at(1).set_build_time(&mut ctx, 5);
    h.set_state(&mut ctx, 2);
    advance_construction(&mut ctx, 1);
    advance_construction(&mut ctx, 1);
    assert_eq!((h.progress(&ctx), h.state(&ctx)), (4, 2));
    assert_eq!(building_sound(&ctx, h), Some((key(BARRACKS, 0x2500), 0x100)));
    let pixel = BUF_SHOWN;
    let at = ctx.rd32(pixel) + 5 * 64 + 5;
    ctx.wr8(at, 0xaa);
    advance_construction(&mut ctx, 1);
    assert_eq!((h.progress(&ctx), h.state(&ctx)), (5, 5), "clamped to the build time");
    assert_ne!(ctx.rd8(at), 0xaa, "the footprint is painted");
}

#[test]
fn a_finished_type_0x11_is_refreshed() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 0x11, NEAR);
    BuildingType::at(0x11).set_build_time(&mut ctx, 2);
    h.set_field_84(&mut ctx, 7);
    advance_construction(&mut ctx, 1);
    assert_eq!(h.field_84(&ctx), 200);
}

#[test]
fn a_finished_wall_joins_its_neighbours() {
    let mut b = town();
    let mut ctx = b.ctx();
    wall_types(&mut ctx);
    TERRAIN_MARKERS.set(&mut ctx, 0, 0xfe);
    let left = wall(&mut ctx, 2, HUMAN, NEAR - 1);
    left.set_field_7c(&mut ctx, 0x55);
    set_class(&mut ctx, NEAR - 1, 0xfe, 0);
    let h = house(&mut ctx, 1, HUMAN, 9, NEAR);
    set_class(&mut ctx, NEAR, 0xfe, 0);
    ctx.wr16(TILE_OCCUPANT_PTR.get(&ctx) + NEAR as u32 * 2, 0x8000 | 1 << 5);
    BuildingType::at(9).set_build_time(&mut ctx, 2);
    advance_construction(&mut ctx, 1);
    assert_eq!(h.state(&ctx), 5);
    assert_ne!(left.field_7c(&ctx), 0x55, "the neighbour's mask is stored again");
}

/// A building of `kind` of the human clan in the slot of its clan, watched with `radius`.
fn standing(ctx: &mut Ctx, kind: u8, radius: u32) -> Building {
    let h = house(ctx, 1, HUMAN, kind, 0x2020);
    CLAN_BUILDING.set(ctx, HUMAN as u32, 1);
    watch_disc(ctx, 0x2020, radius, HUMAN);
    h
}

fn unwatched(ctx: &Ctx) -> bool {
    (0..0x40u16).all(|y| (0..0x40).all(|x| watchers(ctx, HUMAN, y << 8 | x) == 0))
}

/// The corner tile and the free tile next to it that a unit leaving building 1 goes to.
fn ways_out(ctx: &mut Ctx) -> (u16, u16) {
    (corner_tile(ctx, 1, 0, 0) as u16, free_tile_near_corner(ctx, 1, 0, 0) as u16)
}

/// The unit is outside the building, on its corner and sent to the free tile.
fn assert_sent_out(ctx: &mut Ctx, slot: u16, (corner, to): (u16, u16)) {
    let u = unit(ctx, slot as u32);
    assert_eq!((u.tile(ctx), u.tile_7e(ctx), u.state(ctx)), (corner, to, 2));
}

#[test]
fn removing_sends_the_worker_out_and_abandons_the_building() {
    // The radius a building of each type watches.
    for (kind, radius) in [(0, 0x14), (2, 10), (4, 5), (0xa, 7), (0x11, 4), (BARRACKS, 8)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = standing(&mut ctx, kind, radius);
        member(&mut ctx, h, 1, 9, 0x2020);
        let out = ways_out(&mut ctx);
        assert_eq!(remove_building(&mut ctx, 1), 1, "kind {kind:#x}");
        assert_sent_out(&mut ctx, 1, out);
        assert_eq!(entries(&mut ctx, list(h)), []);
        assert_eq!((h.owner(&ctx), CLAN_BUILDING.get(&ctx, HUMAN as u32)), (NOBODY, NONE));
        // The unit sent out watches where it now stands: take that off.
        remove_from_map(&mut ctx, 1);
        assert!(unwatched(&ctx), "kind {kind:#x}");
        assert_eq!(building_sound(&ctx, h), None);
    }
}

#[test]
fn walls_keep_their_watchers_when_removed() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = standing(&mut ctx, 9, 3);
    remove_building(&mut ctx, 1);
    assert_eq!(h.owner(&ctx), NOBODY);
    assert_eq!(watchers(&ctx, HUMAN, 0x2020), 1);
}

#[test]
fn a_type_0xc_is_never_removed() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = standing(&mut ctx, 0xc, 3);
    assert_eq!(remove_building(&mut ctx, 1), 0xffff);
    assert_eq!((h.owner(&ctx), watchers(&ctx, HUMAN, 0x2020)), (HUMAN, 1));
}

#[test]
fn removing_forgets_the_task_of_types_1_2_and_5_only() {
    for (kind, cleared) in [(1, true), (2, true), (5, true), (3, false), (0, false)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = standing(&mut ctx, kind, 1);
        h.set_link(&mut ctx, 5);
        h.set_tag(&mut ctx, 6);
        h.set_field_7e(&mut ctx, 7);
        h.set_field_80(&mut ctx, 8);
        h.set_field_82(&mut ctx, 9);
        h.set_target(&mut ctx, 10);
        h.set_training_active(&mut ctx, 1);
        h.set_training_progress(&mut ctx, 11);
        h.set_state(&mut ctx, 4);
        Storage::at(0).set_count(&mut ctx, 1);
        remove_building(&mut ctx, 1);
        let task = (h.link(&ctx), h.tag(&ctx), h.field_7e(&ctx), h.field_80(&ctx), h.field_82(&ctx), h.target(&ctx));
        let want = if cleared { (NONE, 0xff, 0, 0, 0, NONE) } else { (5, 6, 7, 8, 9, 10) };
        assert_eq!(task, want, "kind {kind}");
        assert_eq!(h.training_progress(&ctx), if cleared { 0 } else { 11 });
        assert_eq!(h.state(&ctx), if cleared { 5 } else { 4 });
    }
}

#[test]
fn removing_a_storage_counts_it_out() {
    let mut b = town();
    let mut ctx = b.ctx();
    standing(&mut ctx, 3, 8);
    Storage::at(0).set_count(&mut ctx, 2);
    remove_building(&mut ctx, 1);
    assert_eq!(Storage::at(0).count(&ctx), 1);
}

#[test]
fn a_busy_type_5_8_or_0xe_with_one_worker_is_not_removed() {
    for (kind, state, level, rising) in
        [(5, 4, 0, 0), (5, 5, 1, 0), (8, 5, 0, 1), (8, 4, 0, 0), (0xe, 4, 0, 0), (0xe, 5, 2, 0), (0xe, 5, 0, 1)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = standing(&mut ctx, kind, 1);
        member(&mut ctx, h, 1, 9, 0x2020);
        h.set_state(&mut ctx, state);
        h.set_level(&mut ctx, level);
        h.set_level_rising(&mut ctx, rising);
        assert_eq!(remove_building(&mut ctx, 1), 0xffff, "kind {kind:#x}");
        assert_eq!((h.owner(&ctx), entries(&mut ctx, list(h))), (HUMAN, vec![(1, 1)]));
        // Only the type 0xe tells the clan that the work could not be paid for.
        assert_eq!(UNAFFORDED_A.get(&ctx, 0), (kind == 0xe) as u8);
    }
}

#[test]
fn an_idle_type_5_or_0xe_is_removed() {
    for kind in [5, 0xe] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = standing(&mut ctx, kind, 8);
        h.set_state(&mut ctx, 5);
        member(&mut ctx, h, 1, 9, 0x2020);
        remove_building(&mut ctx, 1);
        assert_eq!(h.owner(&ctx), NOBODY, "kind {kind:#x}");
        assert_eq!(UNAFFORDED_A.get(&ctx, 0), 0);
    }
}

#[test]
fn a_building_with_a_second_worker_stays() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = standing(&mut ctx, 5, 8);
    member(&mut ctx, h, 1, 9, 0x2020);
    member(&mut ctx, h, 2, 9, 0x2020);
    assert_eq!(remove_building(&mut ctx, 1), 1);
    assert_eq!(entries(&mut ctx, list(h)), [(1, 2)]);
    assert_eq!((h.owner(&ctx), CLAN_BUILDING.get(&ctx, 0), watchers(&ctx, HUMAN, 0x2020)), (HUMAN, 1, 1));
}

#[test]
fn a_type_0x13_sends_out_all_its_plain_units() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = standing(&mut ctx, 0x13, 4);
    member(&mut ctx, h, 1, 0, 0x2020);
    member(&mut ctx, h, 2, 1, 0x2020);
    let out = ways_out(&mut ctx);
    assert_eq!(remove_building(&mut ctx, 1), 2, "the last one sent");
    assert_eq!(entries(&mut ctx, list(h)), []);
    for slot in [1, 2] {
        assert_sent_out(&mut ctx, slot, out);
    }
    assert_eq!(h.owner(&ctx), NOBODY);
}

#[test]
fn a_type_0x15_puts_its_units_around_it_or_keeps_them() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = standing(&mut ctx, 0x15, 4);
    member(&mut ctx, h, 1, 0, 0x2020);
    let free = sites::free_tile(&mut ctx, 1, 1) as u16;
    assert_ne!(free, NONE);
    assert_eq!(remove_building(&mut ctx, 1), 1);
    assert_eq!(unit(&ctx, 1).tile(&ctx), free);
    assert_eq!((entries(&mut ctx, list(h)), h.owner(&ctx)), (vec![], NOBODY));

    // With every tile around taken the unit stays inside and the building stays.
    let mut b = town();
    let mut ctx = b.ctx();
    let h = standing(&mut ctx, 0x15, 4);
    member(&mut ctx, h, 1, 0, 0x2020);
    for t in 0..0x4000 {
        block(&mut ctx, t);
    }
    remove_building(&mut ctx, 1);
    assert_eq!((entries(&mut ctx, list(h)), h.owner(&ctx)), (vec![(1, 1)], HUMAN));
}

#[test]
fn the_clan_numbered_200_hears_the_removal() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, NEAR);
    member(&mut ctx, h, 1, 9, NEAR);
    LIST_OWNER.set(&mut ctx, NOBODY);
    VIEW_W.set(&mut ctx, 0);
    VIEW_H.set(&mut ctx, 0);
    VIEW_X.set(&mut ctx, 0);
    remove_building(&mut ctx, 1);
    assert_eq!(building_sound(&ctx, h), Some((key(BARRACKS, 0x2600), 0x100)));
}

#[test]
fn c34_the_clan_that_leaves_a_building_hears_it() {
    for (is_fixed, listener) in [(true, HUMAN), (true, OTHER), (true, NOBODY), (false, HUMAN)] {
        let mut b = if is_fixed { fixed(town()) } else { town() };
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let h = house(c, 1, HUMAN, BARRACKS, NEAR);
        member(c, h, 1, 9, NEAR);
        LIST_OWNER.set(c, listener);
        for v in [VIEW_W, VIEW_H, VIEW_X] {
            v.set(c, 0);
        }
        remove_building(c, 1);
        let heard = is_fixed && listener == HUMAN;
        assert_eq!(building_sound(c, h), heard.then_some((key(BARRACKS, 0x2600), 0x100)), "{is_fixed} {listener}");
        assert_eq!(h.owner(c), NOBODY);
    }
}

/// The keys of the sounds that play beside the one of their building.
fn beside(ctx: &Ctx) -> Vec<u32> {
    let playing = |at: u32| {
        let ch = Channel::at(ctx.rd32(at));
        (ch.addr < Channel::at(Channel::COUNT).addr && ch.used(ctx) != 0 && ch.index_ptr(ctx) == at)
            .then(|| ctx.rd32(ch.addr))
    };
    (0..EXTRA_INDEXES.len).filter_map(|i| playing(EXTRA_INDEXES.at(i))).collect()
}

/// The click of a double click starts the building's own sound; the building is left while it plays.
#[test]
fn c34_leaving_is_heard_beside_the_sound_of_the_click() {
    const CLICKED: u32 = 0x1_0000;
    const COMING_DOWN: u8 = 3;
    for (is_fixed, listener, state, heard) in [
        (true, HUMAN, 5, true),
        (true, OTHER, 5, false),
        (true, HUMAN, COMING_DOWN, false),
        (false, HUMAN, 5, false),
        (false, NOBODY, 5, false),
    ] {
        let mut b = if is_fixed { fixed(town()) } else { town() };
        let mut ctx = b.ctx();
        let c = &mut ctx;
        LIST_OWNER.set(c, listener);
        for v in [VIEW_W, VIEW_H, VIEW_X] {
            v.set(c, 0);
        }
        let h = house(c, 1, HUMAN, BARRACKS, NEAR);
        h.set_state(c, state);
        change_sound(c, 1, 3, 0);
        remove_building(c, 1);
        let what = format!("{is_fixed} {listener} {state}");
        assert_eq!(h.owner(c), NOBODY);
        assert_eq!(building_sound(c, h), Some((CLICKED, 0x100)), "the sound of the click goes on: {what}");
        assert_eq!(beside(c), if heard { vec![key(BARRACKS, 0x2600)] } else { vec![] }, "{what}");
        if !is_fixed {
            assert_eq!([0, 1, 2, 3].map(|i| EXTRA_INDEXES.get(c, i)), [0; 4], "never written: {what}");
        }
    }
}

/// Four such sounds at once, a fifth is not heard; when all channels are released (the menu does it,
/// and so every save and load) nothing stays behind, however often it happens.
#[test]
fn c34_no_channel_is_left_over() {
    let mut b = fixed(town());
    let mut ctx = b.ctx();
    let c = &mut ctx;
    LIST_OWNER.set(c, HUMAN);
    for round in 0..30 {
        for id in 1..=5 {
            house(c, id, HUMAN, BARRACKS, NEAR);
            change_sound(c, id, 3, 0);
            remove_building(c, id as u32);
            assert_eq!(beside(c).len(), id.min(4) as usize, "round {round}");
        }
        assert_eq!(CHANNEL_TOP.get(c), CHANNEL_TOP_EMPTY + 5 + 4);
        crate::sound::release_all_channels(c, 0, 0, 0);
        // The release skips a waiting sound whose record another one moved into, as the original's does.
        while CHANNEL_TOP.get(c) != CHANNEL_TOP_EMPTY {
            crate::sound::release_all_channels(c, 0, 0, 0);
        }
        assert_eq!(beside(c), []);
        assert_eq!([0, 1, 2, 3].map(|i| EXTRA_INDEXES.get(c, i)), [u32::MAX; 4]);
    }
}

#[test]
fn a_far_building_is_heard_at_volume_0() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, FAR);
    lower_alternate_progress(&mut ctx, 1);
    assert_eq!(building_sound(&ctx, h), Some((key(BARRACKS, 0x2500), 0)));
}
