use super::*;
use crate::layout::TICK_COUNTER;
use crate::layout::sections::IniSection;
use crate::layout::units::{DAMAGE_WEAPON_1D, Unit, unit};
use crate::port::testing::FlatBackend;
use crate::rules::{Profile, Rules};
use crate::units::test_world::*;
use rl_mem::Mem;

#[test]
fn a_walk_reaches_the_centre_of_its_target_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_table(&mut ctx);
    let r = Projectile::at(1);
    // From (0x10, 0x10) to tile (3, 1): the centre is (0x70, 0x30), 0x60 right and 0x20 down.
    r.set_x(&mut ctx, 0x10);
    r.set_y(&mut ctx, 0x10);
    r.set_target(&mut ctx, 0x0103);
    r.set_has_speed(&mut ctx, 1);
    start_walk(&mut ctx, r);
    assert_eq!((r.steps(&ctx), r.error(&ctx), r.speed(&ctx)), (0x60, 0x40u16.wrapping_sub(0x60), 0x3200 / 0x60));
    assert_eq!(r.pos(&ctx), 0x10 * 0x2000 + 0x10);
    for _ in 0..0x60 {
        step_walk(&mut ctx, r);
    }
    assert_eq!((r.x(&ctx), r.y(&ctx), r.steps(&ctx)), (0x70, 0x30, 0));
    step_walk(&mut ctx, r);
    assert_eq!(r.steps(&ctx), 0, "a finished walk stays put");
    assert_eq!(tile_of(&mut ctx, 1), 0x0103);
}

#[test]
fn walks_go_up_and_left_and_a_zero_walk_has_the_default_speed() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_table(&mut ctx);
    let r = Projectile::at(0);
    r.set_x(&mut ctx, 0x90);
    r.set_y(&mut ctx, 0x70);
    r.set_target(&mut ctx, 0x0101);
    start_walk(&mut ctx, r);
    assert_eq!(r.steps(&ctx), 0x60);
    for _ in 0..0x60 {
        step_walk(&mut ctx, r);
    }
    assert_eq!((r.x(&ctx), r.y(&ctx)), (0x30, 0x30));
    r.set_has_speed(&mut ctx, 1);
    r.set_dword_24(&mut ctx, 9);
    start_walk(&mut ctx, r);
    // Already on the centre of the tile: nothing to walk, the default speed.
    assert_eq!((r.steps(&ctx), r.speed(&ctx), r.dword_24(&ctx)), (0, 0x3200, 0));
}

#[test]
fn the_frame_counter_steps_by_kind() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_table(&mut ctx);
    TICK_COUNTER.set(&mut ctx, 0x1_0003);
    let r = Projectile::at(0);
    // (kind, frame before, frame after)
    for (kind, before, after) in [
        (0, 5, 5),
        (3, 3, 2),
        (7, 9, 10),
        (10, 9, 9),
        (15, 0xff, 0),
        (17, 6, 1),
        (20, 6, 1),
        (23, 2, 5),
        (30, 11, 12),
        (30, 12, 13),
        (30, 0x13, 12),
        (33, 1, 2),
        (40, 1, 1),
    ] {
        r.set_kind(&mut ctx, kind);
        r.set_frame(&mut ctx, before);
        step_frame(&mut ctx, 0);
        assert_eq!(r.frame(&ctx), after, "kind {kind}");
    }
    for i in 0..PROJECTILE_COUNT {
        Projectile::at(i).set_active(&mut ctx, 1);
    }
    clear_active(&mut ctx);
    assert!(all().all(|r| r.active(&ctx) == 0));
}

#[test]
fn a_launch_sets_the_common_fields_and_the_speed_dword_of_kind_0x10() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_table(&mut ctx);
    // From tile (2, 3) at offset (-4, 5) to tile (7, 1), kind 0x10 with a speed byte.
    launch(&mut ctx, 2, 0x10, 0x0302, 0x0107, 3, 0x1234, 6, (-4i16) as u16, 5, 1);
    let r = Projectile::at(2);
    assert_eq!((r.kind(&ctx), r.source(&ctx), r.target(&ctx)), (0x10, 0x0302, 0x0107));
    assert_eq!((r.x(&ctx), r.y(&ctx)), (2 * 32 - 4, 3 * 32 + 5));
    assert_eq!((r.offset_x(&ctx), r.offset_y(&ctx)), ((-4i16) as u16, 5));
    assert_eq!((r.hit_kind(&ctx), r.attacker(&ctx), r.variant(&ctx)), (3, 0x1234, 6));
    assert_eq!((r.byte_1(&ctx), r.active(&ctx), r.word_1a(&ctx), r.word_1c(&ctx)), (1, 1, 0xc, 0));
    assert_eq!((r.dword_24(&ctx), r.speed(&ctx)), (0x3200, 0));
    // Without the speed byte the dword stays cleared.
    launch(&mut ctx, 2, 0x10, 0x0302, 0x0107, 3, 0x1234, 6, 0, 0, 0);
    assert_eq!(r.dword_24(&ctx), 0);
}

// Launches on the synthetic map of the unit tests.

const HERE: u16 = 0x1010;
const THERE: u16 = 0x1018;
const ATTACKER: u16 = 1;
const VICTIM: u16 = 2;

#[test]
fn each_kind_of_launch_has_its_own_set_up() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // (kinds, +1, the tick of the next one, whether one follows, +0x1a, +0x1c, does it move)
    for (kinds, byte_1, byte_4, byte_19, word_1a, word_1c, moves) in [
        (1..=1, 0, 0xf, 1, 0xc, 0xa, true),
        (2..=2, 1, 0xa, 1, 0xc, 0, true),
        (3..=3, 1, 8, 1, 0xc, 0, true),
        (4..=4, 1, 4, 1, 0xc, 0, true),
        (5..=5, 1, 0x77, 0, 0xc, 0, true),
        (9..=9, 0, 2, 1, 5, 5, true),
        (0xa..=0xc, 1, 2, 1, 5, 0, true),
        (0xd..=0xd, 1, 2, 0, 5, 0, true),
        (0x11..=0x11, 0, 0xf, 0, 0xc, 0xa, true),
        (0x14..=0x17, 0, 0xf, 0, 0x14, 0xa, true),
        (0x1d..=0x1e, 1, 0x77, 0, 0x14, 0, true),
        (6..=8, 1, 0x77, 0, 0xc, 0, false),
        (0xe..=0x10, 1, 0x77, 0, 0xc, 0, false),
        (0x12..=0x13, 1, 0x77, 0, 0xc, 0, false),
        (0x18..=0x1c, 1, 0x77, 0, 0xc, 0, false),
        (0x1f..=0x23, 1, 0x77, 0, 0xc, 0, false),
    ] {
        for kind in kinds {
            let r = Projectile::at(0);
            // What the record held before: only the tick of the next one (+4) and the steps stay.
            ctx.state_mut().projectiles.records[0] = ProjectileRecord::from_bytes(&[0x77; 0x38]);
            launch(&mut ctx, 0, kind, HERE, THERE, 1, ATTACKER, 0, 0, 0, 0);
            let set = (r.byte_1(&ctx), r.byte_4(&ctx), r.byte_19(&ctx), r.word_1a(&ctx), r.word_1c(&ctx));
            assert_eq!(set, (byte_1, byte_4, byte_19, word_1a, word_1c), "kind {kind:#x}");
            // From the corner of a tile to the middle of one eight to the right.
            assert_eq!(r.steps(&ctx), if moves { 8 * 32 + 16 } else { 0x7777 }, "kind {kind:#x}");
            assert_eq!((r.active(&ctx), r.frame(&ctx), r.byte_3(&ctx)), (1, 0, 0), "kind {kind:#x}");
        }
    }
}

#[test]
fn only_a_blast_that_carries_the_flag_starts_high() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, flag, height) in [(0xf, 1, 0x3200), (0x10, 1, 0x3200), (0xf, 0, 0), (0xe, 1, 0), (0x12, 1, 0)] {
        launch(&mut ctx, 0, kind, HERE, HERE, 0, 0, 0, 0, 0, flag);
        assert_eq!(Projectile::at(0).dword_24(&ctx), height, "kind {kind:#x}, flag {flag}");
    }
}

/// An enemy soldier with 100 health at `tile`, 20 less for each blow of [`ATTACKER`].
fn victim(ctx: &mut Ctx, tile: u16) -> Unit {
    put(ctx, ATTACKER, HUMAN, 0, 0x3030);
    set_damage(ctx, 0, 0, 20);
    let v = put(ctx, VICTIM, OTHER, 0, tile);
    v.set_word_9a(ctx, 100);
    v
}

#[test]
fn a_gun_strikes_as_it_is_fired() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let v = victim(&mut ctx, THERE);
    for (kind, health) in [(0x19, 100), (0x1a, 80), (0x1b, 80)] {
        spawn(&mut ctx, kind, HERE, THERE, 1, ATTACKER, 0, 0, 0, 0);
        assert_eq!(v.word_9a(&ctx), health, "kind {kind:#x}");
    }
    // Always at the ground, whatever the flag.
    spawn(&mut ctx, 0x1a, HERE, THERE, 1, ATTACKER, 0, 0, 0, 1);
    assert_eq!(v.word_9a(&ctx), 60);
}

#[test]
fn a_vision_shows_its_disc_to_the_clan_that_cast_it() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    IniSection::at(0).set_radius(&mut ctx, 3);
    for clan in [HUMAN, OTHER] {
        cover_with_fog(&mut ctx, clan);
    }
    spawn(&mut ctx, 0x1c, 0x3030, 0x2020, 0, 0xab00 | OTHER as u16, 0, 0, 0, 0);
    let seen = |ctx: &Ctx, clan| [0x2020, 0x2023, 0x2024, 0x1d20, 0x1c20].map(|t| watchers(ctx, clan, t));
    assert_eq!((seen(&ctx, OTHER), seen(&ctx, HUMAN)), ([1, 1, 0, 1, 0], [0; 5]));
    // The map stays known three tiles further.
    assert_eq!((revealed_to(&ctx, OTHER, 0x2020), revealed_to(&ctx, HUMAN, 0x2020)), (3 + 3 + 1, 0));
}

#[test]
fn a_spawn_takes_the_first_free_record() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for i in 0..PROJECTILE_COUNT {
        assert_eq!(in_flight(&ctx).len() as u32, i);
        spawn_pushed(&mut ctx, 0xe, HERE, THERE, 2, [0xffff_0000 | i, 0x103, 0xffff_fffc, 5, 0x100]);
    }
    let all = in_flight(&ctx);
    // The arguments are cut to their widths.
    assert_eq!(all[7], Shot { kind: 0xe, from: HERE, to: THERE, offset: (-4, 5), hit: (2, 7, 3, 0) });
    spawn(&mut ctx, 0xf, HERE, THERE, 0, 0, 0, 0, 0, 0);
    assert_eq!(in_flight(&ctx), all, "no room");
    Projectile::at(40).set_active(&mut ctx, 0);
    Projectile::at(60).set_active(&mut ctx, 0);
    spawn(&mut ctx, 0xf, HERE, THERE, 0, 0, 0, 0, 0, 0);
    assert_eq!((Projectile::at(40).kind(&ctx), Projectile::at(60).active(&ctx)), (0xf, 0));
}

// The arrival.

/// The health of a victim on each tile of the 5 by 5 block around `target` after the arrival of a
/// thing of `kind` there, as the tiles struck.
fn struck(ctx: &mut Ctx, kind: u8, hit_kind: u8, weapon: u8, target: u16) -> Vec<u16> {
    launch(ctx, 0, kind, HERE, target, hit_kind, ATTACKER, weapon, 0, 0, 0);
    let (x, y) = (target as i32 % 0x100, target as i32 / 0x100);
    let block = (y - 2..=y + 2).flat_map(|y| (x - 2..=x + 2).map(move |x| (x, y)));
    let tiles: Vec<u16> =
        block.filter(|&(x, y)| x >= 0 && y >= 0 && x < 256 && y < 256).map(|(x, y)| (y << 8 | x) as u16).collect();
    tiles
        .into_iter()
        .filter(|&t| {
            let v = victim(ctx, t);
            let p = Projectile::at(0);
            arrive(ctx, p);
            v.word_9a(ctx) != 100
        })
        .collect()
}

#[test]
fn heavy_shots_strike_the_tiles_around_as_well() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let around = [0x1f1f, 0x1f20, 0x1f21, 0x201f, 0x2020, 0x2021, 0x211f, 0x2120, 0x2121];
    for kind in [1, 9, 0x11, 0x15, 0x17, 0x18] {
        assert_eq!(struck(&mut ctx, kind, 1, 0, 0x2020), [0x2020], "kind {kind:#x}");
    }
    for kind in [0x14, 0x16] {
        assert_eq!(struck(&mut ctx, kind, 1, 0, 0x2020), around, "kind {kind:#x}");
    }
    // Cut at the edges of the grid.
    assert_eq!(struck(&mut ctx, 0x14, 1, 0, 0), [0, 1, 0x100, 0x101]);
    assert_eq!(struck(&mut ctx, 0x14, 1, 0, 0xffff), [0xfefe, 0xfeff, 0xfffe, 0xffff]);
    // Nothing goes over to the other side.
    for (target, wrapped) in [(0x20ff, [0x2000, 0x2100, 0x2200]), (0x2000, [0x1eff, 0x1fff, 0x20ff])] {
        launch(&mut ctx, 0, 0x14, HERE, target, 1, ATTACKER, 0, 0, 0, 0);
        let p = Projectile::at(0);
        for tile in wrapped {
            let v = victim(&mut ctx, tile);
            arrive(&mut ctx, p);
            assert_eq!(v.word_9a(&ctx), 100, "{tile:#x} from {target:#x}");
        }
    }
}

#[test]
fn a_small_nova_burns_the_tiles_around_as_a_weapon() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    DAMAGE_WEAPON_1D.set(&mut ctx, 50);
    launch(&mut ctx, 0, 0x1d, HERE, 0x2020, 1, ATTACKER, 0, 0, 0, 0);
    let p = Projectile::at(0);
    // In the middle the blow of the caster, around it the weapon.
    for (tile, health) in [(0x2020, 80), (0x2021, 50), (0x1f1f, 50), (0x2022, 100)] {
        let v = victim(&mut ctx, tile);
        arrive(&mut ctx, p);
        assert_eq!(v.word_9a(&ctx), health, "tile {tile:#x}");
    }
}

#[test]
fn the_flag_aims_the_middle_blow_at_the_air() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    set_damage(&mut ctx, 0, 0x10, 20);
    for (flag, tile, flyer, walker) in [(1, 0x2020, 80, 100), (0, 0x2020, 100, 80), (1, 0x1f1f, 100, 80)] {
        launch(&mut ctx, 0, 0x14, HERE, 0x2020, 1, ATTACKER, 0, 0, 0, flag);
        let p = Projectile::at(0);
        for (kind, mode, health) in [(0x10, 0x32, flyer), (0, 0, walker)] {
            let v = victim(&mut ctx, tile);
            v.set_kind(&mut ctx, kind);
            v.set_mode(&mut ctx, mode);
            arrive(&mut ctx, p);
            assert_eq!(v.word_9a(&ctx), health, "type {kind:#x} at {tile:#x}, flag {flag}");
        }
    }
}

// The tick of the whole table.

#[test]
fn a_tick_moves_the_shots_thirty_steps() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // The last one of its chain (kind 5) starts a round late; kind 0x11 at once.
    spawn(&mut ctx, 5, HERE, 0x1030, 1, ATTACKER, 0, 0, 0, 0);
    spawn(&mut ctx, 0x11, HERE, 0x1030, 1, ATTACKER, 0, 0, 0, 0);
    let (a, c) = (Projectile::at(0), Projectile::at(1));
    tick_all(&mut ctx);
    assert_eq!((a.x(&ctx), c.x(&ctx)), (0x200 + 29, 0x200 + 30));
    assert_eq!((a.byte_1(&ctx), a.frame(&ctx), c.frame(&ctx)), (0, 1, 1), "one frame a tick");
    tick_all(&mut ctx);
    assert_eq!((a.x(&ctx), c.x(&ctx)), (0x200 + 59, 0x200 + 60));
    // What is not in use stays where it is.
    a.set_active(&mut ctx, 0);
    tick_all(&mut ctx);
    assert_eq!((a.x(&ctx), c.x(&ctx)), (0x200 + 59, 0x200 + 90));
}

#[test]
fn a_shot_lands_after_its_way_and_strikes() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let v = victim(&mut ctx, THERE);
    spawn(&mut ctx, 0x11, HERE, THERE, 1, ATTACKER, 0, 0, 0, 0);
    // 0x110 steps, then the round of the arrival: 273 rounds, 30 a tick.
    for _ in 0..9 {
        tick_all(&mut ctx);
    }
    assert_eq!((v.word_9a(&ctx), Projectile::at(0).kind(&ctx)), (100, 0x11));
    tick_all(&mut ctx);
    assert_eq!(v.word_9a(&ctx), 80);
    assert!(in_flight(&ctx).iter().all(|s| s.kind != 0x11));
}

/// The rank of the unit in the slot of the one that shot, after its shot of `kind` has killed. What
/// happens while the shot flies: `between`.
fn rank_after(rules: impl Into<Rules>, kind: u8, between: fn(&mut Ctx)) -> u8 {
    let mut b = battlefield();
    b.rules = rules.into();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // The slots below are taken, so that a new unit gets the first one that is let go.
    for slot in 0..ATTACKER {
        put(c, slot, HUMAN, 9, 0x4040 + slot);
    }
    let v = victim(c, THERE);
    v.set_word_9a(c, 1);
    set_damage(c, 9, 0, 1);
    // A record that was marked before.
    if c.rules().has(Fix::C44) {
        Projectile::at(0).set_shooter_gone(c, 1);
    }
    spawn(c, kind, HERE, THERE, 1, ATTACKER, 0, 0, 0, 0);
    tick_all(c);
    between(c);
    while in_flight(c).iter().any(|s| s.kind == kind) {
        tick_all(c);
    }
    assert_eq!(v.state(c), 4, "the shot kills");
    unit(c, ATTACKER as u32).rank_value(c) >> 5
}

/// The slot is let go at once (a copy made by a spell that dies, for one) and a settler is born in it.
fn replaced(c: &mut Ctx) {
    unit(c, ATTACKER as u32).set_state(c, 0);
    assert_eq!(crate::units::init::spawn(c, 0x5050, 1, 9, HUMAN), ATTACKER as u32);
}

/// Fix C44: who gets the slot of a unit whose shot is in the air learns nothing from it.
#[test]
fn c44_a_new_unit_learns_nothing_from_the_shot_of_the_one_before() {
    for kind in [0x11, 9] {
        assert_eq!(rank_after(Profile::Original, kind, replaced), 1, "the original: a settler with experience");
        assert_eq!(rank_after(Profile::Fixed, kind, replaced), 0);
        // A game saved under the fix and loaded without it: the mark means nothing to the original.
        assert_eq!(rank_after(Profile::Original, kind, |c| Projectile::at(0).set_shooter_gone(c, 1)), 1);
        for rules in [Profile::Original, Profile::Fixed] {
            assert_eq!(rank_after(rules, kind, |_| ()), 1, "{rules:?}: the unit that shot learns");
            // It is the same unit when it has turned into a settler, or lies dying.
            assert_eq!(rank_after(rules, kind, |c| crate::units::state::init_type_9(c, ATTACKER)), 1);
            // A new unit in another slot changes nothing.
            let other = |c: &mut Ctx| assert_ne!(crate::units::init::spawn(c, 0x5050, 1, 9, HUMAN), ATTACKER as u32);
            assert_eq!(rank_after(rules, kind, other), 1);
        }
    }
}

/// Only shots of units are marked: a building or a clan with the number of the slot is no unit, and the
/// original writes nothing.
#[test]
fn c44_marks_the_shots_of_the_unit_only() {
    for rules in [Profile::Original, Profile::Fixed] {
        let mut b = battlefield();
        b.rules = rules.into();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        for (hit_kind, attacker) in [(1, 5), (3, 5), (0, 5), (1, 6), (1, 5)] {
            spawn(c, 0x11, HERE, THERE, hit_kind, attacker, 0, 0, 0, 0);
        }
        Projectile::at(4).set_active(c, 0);
        forget_shooter(c, 5);
        let marks = [0, 1, 2, 3, 4].map(|i| Projectile::at(i).shooter_gone(c));
        assert_eq!(marks, [(rules == Profile::Fixed) as u8, 0, 0, 0, 0], "{rules:?}");
    }
}

// The table itself.

const SIZE: u32 = PROJECTILE_COUNT * Projectile::STRIDE;

/// Frees the block at `p` for good: the heap keeps freed blocks back for a while.
fn reuse(ctx: &mut Ctx, p: u32) {
    let heap = ctx.host().heap;
    let (a, n) = heap.quarantine.pop_back().expect("a freed block");
    assert_eq!(a, p);
    heap.free_blocks.insert(a, n);
}

#[test]
fn the_table_is_allocated_empty() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // A block that was used before.
    let old = ctx.host().heap.alloc(SIZE);
    ctx.wr8(old + 99 * Projectile::STRIDE + 0x37, 7);
    ctx.host().heap.free(old);
    reuse(&mut ctx, old);
    alloc_table(&mut ctx);
    let p = PROJECTILES_PTR.get(&ctx);
    assert_eq!((p, ctx.host().heap.size(p)), (old, Some(SIZE)));
    let records = &ctx.state().projectiles.records;
    assert_eq!(records.len() as u32, PROJECTILE_COUNT);
    assert!(records.iter().all(|r| r.to_bytes() == [0; 0x38]));
}

/// `free_table` has no recorded call: what the original does is in its ten bytes, a jump to the function
/// that frees the block, with the pointer left as it is.
#[test]
fn a_freed_table_leaves_its_bytes_and_its_pointer() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_table(&mut ctx);
    let p = PROJECTILES_PTR.get(&ctx);
    Projectile::at(3).set_target(&mut ctx, 0x1234);
    free_table(&mut ctx);
    assert_eq!((PROJECTILES_PTR.get(&ctx), ctx.host().heap.size(p)), (p, None));
    assert!(ctx.state().projectiles.records.is_empty());
    // Whoever gets the block next finds what was in flight, and keeps what it writes there.
    reuse(&mut ctx, p);
    assert_eq!(ctx.host().heap.alloc(SIZE), p);
    assert_eq!(ctx.rd16(p + 3 * Projectile::STRIDE + 0x16), 0x1234);
    ctx.wr16(p, 0x5678);
    ctx.with_memory(|ctx| ctx.wr16(p + 2, 0x9abc));
    assert_eq!(ctx.rd32(p), 0x9abc_5678);
    assert!(ctx.state().projectiles.records.is_empty(), "not the table");
    // A new table goes elsewhere.
    alloc_table(&mut ctx);
    assert_ne!(PROJECTILES_PTR.get(&ctx), p);
    assert_eq!((ctx.state().projectiles.records.len(), ctx.rd32(p)), (100, 0x9abc_5678));
    clear_active(&mut ctx);
    ctx.with_memory(|_| ());
}

#[test]
fn the_ports_that_get_an_address_find_the_record() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let table = PROJECTILES_PTR.get(&ctx);
    let address = |i: u32| table + i * Projectile::STRIDE;
    // (port, what it does to record 2 alone)
    type Case = (fn(&mut Ctx, u32), fn(&mut Ctx, Projectile));
    let cases: [Case; 4] = [
        (start_walk_at, start_walk),
        (step_walk_at, step_walk),
        (arrive_at, arrive),
        (update::update_at, update::update),
    ];
    for (port, direct) in cases {
        let after = |ctx: &mut Ctx, f: &dyn Fn(&mut Ctx)| {
            clear_active(ctx);
            launch(ctx, 2, 0x11, HERE, THERE, 1, ATTACKER, 0, 0, 0, 0);
            f(ctx);
            ctx.state().projectiles.records.clone()
        };
        let want = after(&mut ctx, &|c| direct(c, Projectile::at(2)));
        assert_eq!(after(&mut ctx, &|c| port(c, address(2))), want);
    }
    for p in [address(2) + 1, address(100), table - 0x38, 0] {
        let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step_walk_at(&mut ctx, p)));
        assert!(e.is_err(), "{p:#x}");
    }
}

#[test]
fn a_saved_table_loads_as_it_was() {
    const FILE: u32 = 0x54_0000;
    const DISK: u32 = 0xe0_0000;
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let size = SIZE;
    // A binary stream whose buffer holds the whole file (its lock routines are bare returns).
    for lock in [0x49_90d0, 0x49_90d4] {
        ctx.wr32(lock, 0x48_e7cc);
    }
    let stream = |ctx: &mut Ctx, count: u32, flags: u32| {
        for (field, v) in [(0, DISK), (4, count), (8, DISK), (0xc, flags), (0x14, 0x8_0000)] {
            ctx.wr32(FILE + field, v);
        }
        crate::savefile::OPEN_FILE.set(ctx, FILE);
    };
    let table = PROJECTILES_PTR.get(&ctx);
    let bytes = |ctx: &mut Ctx, at: u32| ctx.with_memory(|c| (0..size + 1).map(|i| c.rd8(at + i)).collect::<Vec<_>>());
    let set = |ctx: &mut Ctx, v: fn(u32) -> u8| ctx.with_memory(|c| (0..size + 1).for_each(|i| c.wr8(table + i, v(i))));
    set(&mut ctx, |i| (i % 251) as u8);
    let before = bytes(&mut ctx, table);
    stream(&mut ctx, 0, 0x42);
    save::save(&mut ctx);
    assert_eq!(ctx.rd32(FILE + 4), size, "bytes written");
    assert_eq!(bytes(&mut ctx, DISK)[..size as usize], before[..size as usize]);
    // Another game goes on in between.
    set(&mut ctx, |_| 0xee);
    stream(&mut ctx, size + 1, 0x41);
    save::load(&mut ctx);
    let after = bytes(&mut ctx, table);
    assert_eq!(after[..size as usize], before[..size as usize]);
    assert_eq!((after[size as usize], ctx.rd32(FILE + 4)), (0xee, 1), "and nothing past the table");
}
