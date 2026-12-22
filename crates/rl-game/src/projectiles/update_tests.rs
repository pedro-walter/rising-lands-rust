use super::*;
use crate::layout::map::{FOG_COUNTS, FOG_MAPS};
use crate::layout::sections::IniSection;
use crate::layout::units::{DAMAGE_WEAPON_1E, Unit};
use crate::port::Mem;
use crate::projectiles::{clear_active, launch, record};
use crate::units::test_world::*;

const ATTACKER: u16 = 1;
const VICTIM: u16 = 2;
const HERE: u16 = 0x1010;
const TARGET: u16 = 0x2020;

/// The debris that flies from a tile to the target.
const DEBRIS: std::ops::RangeInclusive<u8> = 6..=8;

#[test]
fn block_is_cut_at_the_grid_edges() {
    assert_eq!(block_3x3(0x0505), (4, 4, 3, 3));
    assert_eq!(block_3x3(0x0000), (0, 0, 2, 2));
    assert_eq!(block_3x3(0xffff), (0xfe, 0xfe, 2, 2));
    assert_eq!(block_3x3(0x00ff), (0xfe, 0, 2, 2));
    assert_eq!(block_3x3(0xff00), (0, 0xfe, 2, 2));
}

/// A thing of `kind` sent to [`TARGET`], alone in the table, that strikes for 20 on arrival.
fn thing(ctx: &mut Ctx, kind: u8) -> Projectile {
    clear_active(ctx);
    launch(ctx, 0, kind, HERE, TARGET, 1, ATTACKER, 0x23, 0, 0, 0);
    record(ctx, 0)
}

/// [`thing`] at the end of its way.
fn landing(ctx: &mut Ctx, kind: u8, target: u16) -> Projectile {
    let r = thing(ctx, kind);
    r.set_target(ctx, target);
    r.set_steps(ctx, 0);
    r.set_byte_19(ctx, 0);
    r.set_frame(ctx, 0xc);
    r
}

fn victim(ctx: &mut Ctx, tile: u16) -> Unit {
    put(ctx, ATTACKER, HUMAN, 0, 0x3030);
    set_damage(ctx, 0, 0, 20);
    let v = put(ctx, VICTIM, OTHER, 0, tile);
    v.set_word_9a(ctx, 100);
    v
}

/// The debris in flight: where each piece comes from. All fly to `to` and carry the strike
/// arguments on.
fn debris(ctx: &mut Ctx, to: u16) -> Vec<u16> {
    let all: Vec<_> = shots(ctx).into_iter().filter(|s| DEBRIS.contains(&s.kind)).collect();
    assert!(all.iter().all(|s| (s.to, s.offset, s.hit) == (to, (0, 0), (1, ATTACKER, 0x23, 0))), "{all:x?}");
    all.iter().map(|s| s.from).collect()
}

// Kinds that stay where they are.

#[test]
fn effects_end_at_their_last_frame() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    IniSection::at(0).set_duration(&mut ctx, 0x70);
    for (kinds, last) in [
        (0xe..=0x10, 0x10),
        (0x1a..=0x1b, 8),
        (0x1f..=0x20, 0x20),
        (6..=8, 0x20),
        (0x12..=0x13, 0x20),
        (0x22..=0x22, 0x20),
        (0x18..=0x19, 0x20),
        (0x1c..=0x1c, 0x70),
        (0x21..=0x21, 0x14),
    ] {
        for kind in kinds {
            let r = thing(&mut ctx, kind);
            let ends: Vec<u8> = (0..=0xff)
                .filter(|&f| {
                    r.set_active(&mut ctx, 1);
                    r.set_frame(&mut ctx, f);
                    update(&mut ctx, r.addr);
                    r.active(&ctx) == 0
                })
                .collect();
            assert_eq!(ends, [last], "kind {kind:#x}");
        }
    }
    // No other kind ever ends here.
    for kind in [0, 0x23, 0xff] {
        let r = thing(&mut ctx, kind);
        for f in 0..=0xff {
            r.set_frame(&mut ctx, f);
            update(&mut ctx, r.addr);
        }
        assert_eq!(r.active(&ctx), 1, "kind {kind:#x}");
    }
}

#[test]
fn a_section_that_lasts_longer_than_the_counter_never_ends() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    IniSection::at(0).set_duration(&mut ctx, 0x105);
    let r = thing(&mut ctx, 0x1c);
    r.set_frame(&mut ctx, 5);
    update(&mut ctx, r.addr);
    assert_eq!(r.active(&ctx), 1);
}

#[test]
fn debris_and_fire_leave_a_mark_on_the_ground() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for kind in [6, 7, 8, 0x12, 0x13, 0x19, 0x22, 0xe, 0x18, 0x1a] {
        for rest in 0..6 {
            let r = thing(&mut ctx, kind);
            set_class(&mut ctx, TARGET, 0, 7);
            let last = match kind {
                0xe => 0x10,
                0x1a => 8,
                _ => 0x20,
            };
            r.set_frame(&mut ctx, last - 1);
            update(&mut ctx, r.addr);
            assert_eq!(class(&ctx, TARGET), (0, 7), "kind {kind:#x} before its end");
            r.set_frame(&mut ctx, last);
            next_random(&mut ctx, |v| v % 6 == rest);
            update(&mut ctx, r.addr);
            let marks = !matches!(kind, 0xe | 0x18 | 0x1a);
            let want = if marks { (0x38 + rest as u8, 0) } else { (0, 7) };
            assert_eq!(class(&ctx, TARGET), want, "kind {kind:#x}");
        }
    }
    // Only on open ground.
    let r = thing(&mut ctx, 6);
    set_class(&mut ctx, TARGET, 0x43, 7);
    r.set_frame(&mut ctx, 0x20);
    update(&mut ctx, r.addr);
    assert_eq!(class(&ctx, TARGET), (0x43, 7));
}

#[test]
fn a_fire_strikes_when_it_has_burnt() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, health) in [(0x18, 80), (0x19, 80), (0x12, 100), (0x1a, 100), (0x1f, 100)] {
        let r = thing(&mut ctx, kind);
        let v = victim(&mut ctx, TARGET);
        for f in 0..=0x20 {
            r.set_active(&mut ctx, 1);
            r.set_frame(&mut ctx, f);
            update(&mut ctx, r.addr);
            assert!(f == 0x20 || v.word_9a(&ctx) == 100, "kind {kind:#x} at frame {f}");
        }
        assert_eq!(v.word_9a(&ctx), health, "kind {kind:#x}");
    }
}

#[test]
fn a_vision_closes_its_disc_for_its_clan() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    IniSection::at(0).set_duration(&mut ctx, 0x70);
    IniSection::at(0).set_radius(&mut ctx, 3);
    let r = thing(&mut ctx, 0x1c);
    r.set_attacker(&mut ctx, 0xab00 | OTHER as u16);
    for clan in [HUMAN, OTHER] {
        for t in 0..0x4000 {
            ctx.wr8(FOG_COUNTS.get(&ctx, clan as u32) + t, 1);
        }
    }
    r.set_frame(&mut ctx, 0x70);
    update(&mut ctx, r.addr);
    let left = |clan| [TARGET, TARGET + 3, TARGET + 4, TARGET - 0x300].map(|t| watchers(&ctx, clan, t));
    assert_eq!((left(OTHER), left(HUMAN)), ([0, 0, 1, 0], [1; 4]));
    let fog = FOG_MAPS.get(&ctx, OTHER as u32) + TARGET as u32;
    assert_eq!((ctx.rd8(fog) & 0x10, ctx.rd8(fog + 4) & 0x10), (0x10, 0));
}

// The one that scatters.

#[test]
fn a_scattered_blast_hits_its_tile_every_other_time() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let mut kinds = std::collections::BTreeSet::new();
    let mut tiles = std::collections::BTreeSet::new();
    for seed in 1..400 {
        crate::layout::RNG_SEED.set(&mut ctx, seed);
        // The draws in their order: whether it moves, the row, the column, the debris.
        let mut s = seed;
        let mut draw = |n| crate::rng::step(&mut s) % n;
        let lands = if draw(2) == 0 {
            let row = draw(3);
            (0x1f1f + row * 0x100 + draw(3)) as u16
        } else {
            TARGET
        };
        let piece = 6 + draw(3) as u8;
        let r = thing(&mut ctx, 0x21);
        r.set_frame(&mut ctx, 0x14);
        let v = victim(&mut ctx, lands);
        crate::layout::RNG_SEED.set(&mut ctx, seed);
        update(&mut ctx, r.addr);
        assert_eq!((v.word_9a(&ctx), r.active(&ctx), r.target(&ctx)), (80, 0, lands), "seed {seed}");
        assert!(in_flight(&ctx).iter().any(|s| s.kind == piece), "seed {seed}");
        // From where it struck to where it was aimed.
        assert_eq!(debris(&mut ctx, TARGET), [lands], "seed {seed}");
        kinds.insert(piece);
        tiles.insert(lands);
    }
    assert_eq!((kinds.len(), tiles.len()), (3, 9), "all of them were seen");
}

// The moving kinds.

#[test]
fn a_moving_thing_takes_a_step_a_tick() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let moving = |k: u8| matches!(k, 1..=5 | 9..=0xd | 0x11 | 0x14..=0x17 | 0x1d | 0x1e);
    for kind in 0..=0x23 {
        let r = thing(&mut ctx, kind);
        // One that does not move by itself is given a way as well.
        crate::projectiles::start_walk(&mut ctx, r.addr);
        r.set_byte_19(&mut ctx, 0);
        r.set_frame(&mut ctx, 0xc);
        let (x, steps) = (r.x(&ctx), r.steps(&ctx));
        update(&mut ctx, r.addr);
        let moved = (r.x(&ctx) - x, steps - r.steps(&ctx), r.byte_3(&ctx));
        assert_eq!(moved, if moving(kind) { (1, 1, 1) } else { (0, 0, 0) }, "kind {kind:#x}");
        assert_eq!(r.active(&ctx), 1);
    }
}

#[test]
fn a_nova_waits_twelve_frames_before_it_flies() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for kind in [0x1d, 0x1e] {
        for (frame, moves) in [(0, false), (0xb, false), (0xc, true), (0x13, true)] {
            let r = thing(&mut ctx, kind);
            r.set_frame(&mut ctx, frame);
            let steps = r.steps(&ctx);
            update(&mut ctx, r.addr);
            assert_eq!(r.steps(&ctx) != steps, moves, "kind {kind:#x} at frame {frame}");
        }
    }
}

#[test]
fn a_shot_at_the_air_climbs_as_it_flies() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (flag, climbed) in [(1, 3 * (0x3200 / 0x210)), (0, 0)] {
        clear_active(&mut ctx);
        launch(&mut ctx, 0, 5, HERE, TARGET, 1, ATTACKER, 0, 0, 0, flag);
        let r = record(&ctx, 0);
        r.set_speed(&mut ctx, 0x3200 / 0x210);
        for _ in 0..3 {
            update(&mut ctx, r.addr);
        }
        assert_eq!(r.dword_24(&ctx), climbed, "flag {flag}");
    }
}

#[test]
fn a_trail_follows_the_shot_along_its_way() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, after) in [(1, 0xf), (2, 0xa), (3, 8), (4, 4), (9, 2), (0xc, 2)] {
        clear_active(&mut ctx);
        launch(&mut ctx, 0, kind, HERE, TARGET, 1, ATTACKER, 0x23, 0xfffc, 5, 1);
        let r = record(&ctx, 0);
        let next = Shot { kind: kind + 1, from: HERE, to: TARGET, offset: (-4, 5), hit: (1, ATTACKER, 0x23, 1) };
        for tick in 1..=after + 20 {
            update(&mut ctx, r.addr);
            let followers = in_flight(&ctx)[1..].to_vec();
            assert_eq!(followers, if tick < after { vec![] } else { vec![next] }, "kind {kind} after {tick} ticks");
        }
        assert_eq!(r.byte_19(&ctx), 0);
    }
    // The last of each chain has none.
    for kind in [5, 0xd, 0x11, 0x14] {
        let r = thing(&mut ctx, kind);
        for _ in 0..30 {
            update(&mut ctx, r.addr);
        }
        assert_eq!(in_flight(&ctx).len(), 1, "kind {kind:#x}");
    }
}

#[test]
fn a_shot_strikes_where_it_lands_but_its_trail_does_not() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (kind, health) in [
        (1, 80),
        (9, 80),
        (0x11, 80),
        (0x15, 80),
        (0x17, 80),
        (0x14, 80),
        (0x16, 80),
        (0x1d, 80),
        (2, 100),
        (3, 100),
        (4, 100),
        (5, 100),
        (0xa, 100),
        (0xd, 100),
    ] {
        let v = victim(&mut ctx, TARGET);
        let r = landing(&mut ctx, kind, TARGET);
        update(&mut ctx, r.addr);
        assert_eq!((v.word_9a(&ctx), r.active(&ctx)), (health, 0), "kind {kind:#x}");
        let pieces = debris(&mut ctx, TARGET);
        let block: Vec<u16> = (0..9).map(|i| 0x1f1f + i / 3 * 0x100 + i % 3).collect();
        match kind {
            1 => assert_eq!(pieces, [TARGET]),
            0x14 | 0x16 | 0x1d => assert_eq!(pieces, block, "kind {kind:#x}"),
            _ => assert_eq!(pieces, [], "kind {kind:#x}"),
        }
    }
}

#[test]
fn debris_at_the_edge_of_the_map_starts_from_skewed_rows() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // The original steps from row to row by the height of the block instead of its width.
    for (target, from) in [
        (0x0505, vec![0x404, 0x405, 0x406, 0x504, 0x505, 0x506, 0x604, 0x605, 0x606]),
        (0x0000, vec![0, 1, 0x100, 0x101]),
        // Two wide and three high: each row starts one tile further to the left.
        (0x0500, vec![0x400, 0x401, 0x4ff, 0x500, 0x5fe, 0x5ff]),
        // Three wide and two high: one further to the right.
        (0x0005, vec![4, 5, 6, 0x105, 0x106, 0x107]),
    ] {
        let r = landing(&mut ctx, 0x14, target);
        update(&mut ctx, r.addr);
        assert_eq!(debris(&mut ctx, target), from, "{target:#x}");
    }
}

#[test]
fn a_great_nova_shakes_the_screen_and_burns_a_disc() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    DAMAGE_WEAPON_1E.set(&mut ctx, 50);
    for (target, tiles) in [(TARGET, 149), (0x0000, 45), (0x0303, 96), (0xffff, 45), (0x0808, 149), (0x0707, 149)] {
        SHAKE_AMOUNT.set(&mut ctx, 0);
        let r = landing(&mut ctx, 0x1e, target);
        // Room for the debris of the first 99 tiles only; the ground is struck everywhere.
        update(&mut ctx, r.addr);
        assert_eq!((SHAKE_AMOUNT.get(&ctx), r.active(&ctx)), (0xf, 0));
        let (x, y) = (target as i32 % 256, target as i32 / 256);
        let disc: Vec<u16> = (y - 7..=y + 7)
            .flat_map(|cy| (x - 7..=x + 7).map(move |cx| (cx, cy)))
            .filter(|&(cx, cy)| (cx - x).pow(2) + (cy - y).pow(2) <= 49)
            .filter(|&(cx, cy)| (0..256).contains(&cx) && (0..256).contains(&cy))
            .map(|(cx, cy)| (cy << 8 | cx) as u16)
            .collect();
        assert_eq!(disc.len(), tiles, "{target:#x}");
        assert_eq!(debris(&mut ctx, target), disc[..tiles.min(99)], "{target:#x}");
    }
    // The weapon, not the caster's own blow: 50, also in the middle.
    for (tile, health) in
        [(TARGET, 50), (TARGET + 7, 50), (TARGET + 8, 100), (TARGET + 0x505, 100), (TARGET + 0x404, 50)]
    {
        let v = victim(&mut ctx, tile);
        let r = landing(&mut ctx, 0x1e, TARGET);
        update(&mut ctx, r.addr);
        assert_eq!(v.word_9a(&ctx), health, "{tile:#x}");
    }
}
