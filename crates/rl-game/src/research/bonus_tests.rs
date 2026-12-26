//! Tests of fix C48 ([`super::bonus`]): what each research does in play, that it needs the research, and that
//! under `original` the same clan gets what the original gives it.

use super::*;
use crate::ai::steps::unit_cost;
use crate::ai::test_world::script;
use crate::buildings::deposit::deliver;
use crate::buildings::orders::order_unit;
use crate::buildings::test_world::{house, member, town};
use crate::buildings::threats::{find_threat, target_in_range, target_near};
use crate::buildings::{area, damage, events};
use crate::layout::buildings::{Building, BuildingType, CLAN_BUILDING, TURRET_RANGE_BUILDINGS, TURRET_RANGE_UNITS};
use crate::layout::economy::{Storage, stock};
use crate::layout::map::Footprint;
use crate::layout::research::{AGRICULTURE, CIVIL, MILITARY, RELIGION, item};
use crate::layout::sections::IniSection;
use crate::layout::units::*;
use crate::port::testing::FlatBackend;
use crate::rules::{Profile, Rules};
use crate::units::hit::apply_hit;
use crate::units::orders::in_reach_reg;
use crate::units::spells::cast;
use crate::units::strike::strike;
use crate::units::test_world::*;
use crate::units::work;

const SOLDIER: u8 = 0;
const FIREKEEPER: u8 = 1;
const CAPTAIN: u8 = 2;
const BEAR: u8 = 3;
const DRUID: u8 = 4;
const FARMER: u8 = 5;
const BUILDER: u8 = 7;
const SPYDER: u8 = 0xb;
const RHINO: u8 = 0x19;

const STORE: u8 = 3;
const BARRACKS: u8 = 1;
const CATAPULT: u8 = 0xa;
const CANNON: u8 = 0xb;

const HERE: u16 = 0x1010;
const HOUSE: u16 = 3;

/// The items by area and number, with their `EFFET` and parameters.
const ITEMS: [(u32, u32, u8, [u8; 3]); 24] = [
    (AGRICULTURE, 8, 1, [1, FARMER, 1]),
    (AGRICULTURE, 9, 1, [2, BEAR, 15]),
    (AGRICULTURE, 10, 1, [2, RHINO, 15]),
    (AGRICULTURE, 5, 1, [2, 9, 1]),
    (AGRICULTURE, 18, 1, [7, FARMER, 1]),
    (MILITARY, 5, 1, [4, 30, 1]),
    (MILITARY, 8, 2, [6, 30, 15]),
    (MILITARY, 10, 1, [6, 30, 1]),
    (MILITARY, 15, 1, [4, 30, 2]),
    (MILITARY, 17, 2, [6, 30, 20]),
    (MILITARY, 19, 1, [6, 30, 2]),
    (CIVIL, 8, 1, [8, BUILDER, 15]),
    (CIVIL, 10, 2, [1, 30, 15]),
    (CIVIL, 11, 1, [1, BUILDER, 1]),
    (CIVIL, 12, 1, [3, BUILDER, 15]),
    (CIVIL, 17, 1, [8, BUILDER, 20]),
    (CIVIL, 18, 1, [3, BUILDER, 15]),
    (CIVIL, 20, 2, [1, 30, 20]),
    (RELIGION, 5, 1, [10, DRUID, 2]),
    (RELIGION, 7, 1, [11, DRUID, 25]),
    (RELIGION, 11, 1, [12, DRUID, 15]),
    (RELIGION, 12, 1, [11, DRUID, 50]),
    (RELIGION, 14, 1, [12, DRUID, 20]),
    (RELIGION, 16, 1, [10, DRUID, 20]),
];

/// The two profiles.
const PROFILES: [Profile; 2] = [Profile::Original, Profile::Fixed];

/// A town under `profile` in which every item is defined and nobody has researched anything.
fn game(profile: Profile) -> FlatBackend {
    let mut b = town();
    b.rules = Rules::from(profile);
    let mut ctx = b.ctx();
    for area in 0..4 {
        for i in 0..ITEMS_PER_AREA {
            item(area, i).set_effect(&mut ctx, 0xff);
        }
    }
    for (area, i, effect, params) in ITEMS {
        let it = item(area, i);
        it.set_effect(&mut ctx, effect);
        for (k, v) in (0..).zip(params) {
            it.set_params(&mut ctx, k, v);
        }
    }
    b
}

/// Clan `clan` finishes the items of `area` up to and with `last`, one by one, as in play.
fn learn(ctx: &mut Ctx, clan: u8, area: u32, last: u32) {
    let st = ResearchState::at(clan as u32);
    st.set_area(ctx, area as u8);
    while ctx.rd8(st.addr + area) as u32 <= last {
        finish_item(ctx, clan);
    }
}

/// What `measure` finds, under `original` and then under `fixed`, with nothing researched and then after each of
/// `items` of `area`, researched by [`HUMAN`].
fn measured<T>(area: u32, items: &[u32], measure: impl Fn(&mut Ctx) -> T) -> [Vec<T>; 2] {
    PROFILES.map(|profile| {
        let step = |last: Option<u32>| {
            let mut b = game(profile);
            let mut ctx = b.ctx();
            if let Some(last) = last {
                learn(&mut ctx, HUMAN, area, last);
            }
            measure(&mut ctx)
        };
        [None].into_iter().chain(items.iter().map(|&i| Some(i))).map(step).collect()
    })
}

/// What a clan pays for a unit of type `kind` that costs (`food`, `stone`, `metal`) in the ini.
fn paid(ctx: &mut Ctx, clan: u8, kind: u8, (food, stone, metal): (u16, u16, u16)) -> (u16, u16, u16) {
    let s = UnitStats::at(kind as u32);
    s.set_cost_potato(ctx, food);
    s.set_cost_rock(ctx, stone);
    s.set_cost_piece(ctx, metal);
    house(ctx, HOUSE, clan, BARRACKS, HERE);
    CLAN_BUILDING.set(ctx, clan as u32, HOUSE);
    stock_up(ctx, clan, 100, 100, 100);
    order_unit(ctx, kind, clan);
    let left = stocks(ctx, clan);
    (100 - left.0, 100 - left.1, 100 - left.2)
}

#[test]
fn bears_and_rhinos_cost_two_thirds() {
    let bear = |c: &mut Ctx| paid(c, HUMAN, BEAR, (10, 2, 0));
    let full = (10, 2, 0);
    assert_eq!(measured(AGRICULTURE, &[8, 9, 10], bear), [vec![full; 4], vec![full, full, (7, 1, 0), (7, 1, 0)]]);
    let rhino = |c: &mut Ctx| paid(c, HUMAN, RHINO, (15, 5, 0));
    let full = (15, 5, 0);
    assert_eq!(measured(AGRICULTURE, &[8, 9, 10], rhino), [vec![full; 4], vec![full, full, full, (10, 3, 0)]]);
    // Nobody else, nothing for nothing, and the settlers' item is no price in tenths.
    let others = |c: &mut Ctx| {
        [paid(c, OTHER, BEAR, (10, 2, 0)), paid(c, HUMAN, SOLDIER, (6, 1, 0)), paid(c, HUMAN, 9, (2, 0, 0))]
    };
    let full = [(10, 2, 0), (6, 1, 0), (2, 0, 0)];
    assert_eq!(measured(AGRICULTURE, &[10], others), [[full; 2], [full; 2]]);
}

#[test]
fn a_cheaper_bear_can_be_bought_with_the_cheaper_price() {
    let buys = |c: &mut Ctx| {
        paid(c, HUMAN, BEAR, (10, 2, 0));
        Building::at(HOUSE as u32).set_training_active(c, 0);
        stock_up(c, HUMAN, 7, 1, 0);
        order_unit(c, BEAR, HUMAN);
        stocks(c, HUMAN)
    };
    assert_eq!(measured(AGRICULTURE, &[9], buys), [vec![(7, 1, 0); 2], vec![(7, 1, 0), (0, 0, 0)]]);
}

/// How many vegetables a farmer picks until its sacks (two with item 8) are full.
#[test]
fn one_vegetable_fills_both_sacks() {
    let picked = |c: &mut Ctx| {
        let field = [HERE, HERE + 1, HERE + 2, HERE + 3];
        for t in field {
            set_class(c, t, 0x20, 0);
        }
        let u = put(c, 1, HUMAN, FARMER, HERE);
        u.set_state(c, 5);
        // The room it gets from its clan's research.
        let sacks = 1 + clan_tables::entry_field(c, HUMAN, 1, FARMER, 0) as u16;
        u.set_list_slots(c, sacks);
        for _ in 0..5000 {
            if load(c, u).len() == sacks as usize {
                break;
            }
            u.set_order_state(c, 0);
            let to = u.goal(c);
            u.set_tile(c, to);
            u.set_next_tile(c, to);
            work::step(c, 1);
        }
        (load(c, u).len(), field.iter().filter(|&&t| class(c, t).0 == 0).count())
    };
    assert_eq!(measured(AGRICULTURE, &[8, 18], picked), [vec![(1, 1), (2, 2), (2, 2)], vec![(1, 1), (2, 2), (2, 1)]]);
}

/// The ticks from the start of a miner's work until it has `pieces` pieces.
fn mining(ctx: &mut Ctx, pieces: usize) -> u32 {
    let u = put(ctx, 1, HUMAN, BUILDER, HERE);
    u.set_state(ctx, 5);
    u.set_work_tile(ctx, HERE);
    ctx.wr16(crate::layout::map::TILE_IMAGES_PTR.get(ctx) + HERE as u32 * 2, 0x253);
    Footprint::at(0).set_anchor(ctx, HERE);
    Footprint::at(0).set_value(ctx, 200);
    work::step(ctx, 1);
    assert_eq!(u.phase(ctx), 1, "in the mine");
    (1..)
        .find(|_| {
            work::step(ctx, 1);
            load(ctx, u).len() == pieces
        })
        .unwrap()
}

#[test]
fn the_second_mining_research_makes_it_twice_as_fast() {
    // RECHARGE is 100 here, as in the ini. The original's bonus is for the first piece alone.
    assert_eq!(measured(CIVIL, &[11, 12, 18], |c| mining(c, 1)), [vec![100, 100, 66, 66], vec![100, 100, 66, 50]]);
    assert_eq!(measured(CIVIL, &[11, 12, 18], |c| mining(c, 3)), [vec![200, 200, 166, 166], vec![200, 200, 132, 100]]);
}

#[test]
fn building_goes_faster() {
    let strokes = |c: &mut Ctx| {
        let h = house(c, HOUSE, HUMAN, STORE, HERE);
        h.set_state(c, 2);
        BuildingType::at(STORE as u32).set_build_time(c, 300);
        (1..)
            .find(|_| {
                events::construct(c, HOUSE as u32, HUMAN, BUILDER);
                h.state(c) == 5
            })
            .unwrap()
    };
    assert_eq!(measured(CIVIL, &[7, 8, 17], strokes), [vec![150; 4], vec![150, 150, 100, 75]]);
}

/// What the stores of a clan with two of them take of 500 food.
#[test]
fn stores_hold_more() {
    let kept = |c: &mut Ctx| {
        house(c, HOUSE, HUMAN, STORE, HERE);
        stock_up(c, HUMAN, 0, 0, 0);
        Storage::at(HUMAN as u32).set_count(c, 2);
        Storage::at(HUMAN as u32).set_capacity(c, 100);
        deliver(c, 1, 500, HUMAN, HOUSE);
        // A full store looks full, whatever it holds.
        assert_eq!(Storage::at(HUMAN as u32).fill(c), 7);
        stock(HUMAN as u32, 1).amount(c)
    };
    assert_eq!(measured(CIVIL, &[8, 10, 20], kept), [vec![200; 4], vec![200, 200, 300, 400]]);
}

/// The furthest tile to the right that a unit of type `kind` reaching `tiles` tiles hits.
fn reach(ctx: &mut Ctx, clan: u8, kind: u8, tiles: u8) -> u16 {
    let u = put(ctx, 1, clan, kind, HERE);
    u.set_reach_sq(ctx, tiles * tiles);
    u.set_ranged(ctx, (tiles > 1) as u8);
    let hits = |ctx: &mut Ctx, d: u16| {
        put(ctx, 2, AI, SOLDIER, HERE + d);
        in_reach_reg(ctx, 1, 1, 2) as u8 != 0
    };
    (1..30).take_while(|&d| hits(ctx, d)).last().unwrap()
}

#[test]
fn shooters_reach_one_and_two_tiles_further() {
    for (kind, tiles) in [(CAPTAIN, 8), (BEAR, 4), (SPYDER, 4), (0xc, 10)] {
        let far = tiles as u16;
        let measure = |c: &mut Ctx| reach(c, HUMAN, kind, tiles);
        assert_eq!(measured(MILITARY, &[4, 5, 15], measure), [vec![far; 4], vec![far, far, far + 1, far + 2]]);
        assert_eq!(measured(MILITARY, &[15], |c| reach(c, OTHER, kind, tiles)), [[far; 2], [far; 2]], "their own");
    }
    // Those that strike the next tile go on doing so, and so do the flames.
    for kind in [SOLDIER, FIREKEEPER] {
        assert_eq!(measured(MILITARY, &[5, 15], |c| reach(c, HUMAN, kind, 1)), [[1; 3], [1; 3]]);
    }
}

/// How far a tower of clan [`HUMAN`] keeps a unit as its target, how far the player may point at one, and how
/// far it finds a building by itself.
fn tower_ranges(ctx: &mut Ctx, kind: u8) -> [u16; 3] {
    TURRET_RANGE_UNITS.set(ctx, 10);
    TURRET_RANGE_BUILDINGS.set(ctx, 7);
    let h = house(ctx, HOUSE, HUMAN, kind, HERE);
    h.set_tag(ctx, 1);
    h.set_target(ctx, 2);
    let mut last = |test: &dyn Fn(&mut Ctx, u16) -> bool| (1..30).take_while(|&d| test(ctx, d)).last().unwrap();
    let keeps = last(&|c, d| {
        put(c, 2, OTHER, SOLDIER, HERE + d);
        assert_eq!(area::unit_in_turret_range(c, HOUSE) == 2, d <= 10);
        target_near(c, HOUSE, 0) as u8 != 0
    });
    let points = last(&|c, d| {
        put(c, 2, OTHER, SOLDIER, HERE + d);
        target_in_range(c, HOUSE, 1, 2) as u8 != 0
    });
    let finds = last(&|c, d| {
        let t = house(c, 4, OTHER, BARRACKS, HERE + d);
        member(c, t, 5, 9, 0x3030);
        find_threat(c, HOUSE) == 4
    });
    [keeps, points, finds]
}

#[test]
fn towers_reach_one_and_two_tiles_further_and_keep_the_target() {
    for kind in [CATAPULT, CANNON] {
        assert_eq!(
            measured(MILITARY, &[4, 5, 15], |c| tower_ranges(c, kind)),
            [
                // The player's order is taken, and the tower drops it.
                vec![[7, 7, 7], [7, 7, 7], [7, 8, 7], [7, 9, 7]],
                vec![[7, 7, 7], [7, 7, 7], [8, 8, 8], [9, 9, 9]],
            ]
        );
    }
}

/// How many hits of `points` a building that takes 1200 stands.
fn hits_stood(ctx: &mut Ctx, owner: u8, points: u32) -> u32 {
    let h = house(ctx, HOUSE, owner, STORE, HERE);
    BuildingType::at(STORE as u32).set_build_time(ctx, 1200);
    ctx.state_mut().rng.seed = 1;
    h.set_progress(ctx, 1200);
    (1..)
        .find(|_| {
            damage::hit(ctx, HOUSE, points, AI);
            h.state(ctx) == 3
        })
        .unwrap()
}

#[test]
fn buildings_stand_half_as_much_again_and_twice_as_much() {
    // 1206 is the first damage that shows as more than whole on the scale of 200.
    let big = |c: &mut Ctx| hits_stood(c, HUMAN, 30);
    assert_eq!(measured(MILITARY, &[5, 8, 17], big), [vec![41; 4], vec![41, 41, 61, 81]]);
    // Blows of 2 and 3 points, a soldier's: the parts of a point are drawn.
    for (points, plain) in [(2, 603), (3, 402)] {
        let [original, fixed] = measured(MILITARY, &[8, 17], |c| hits_stood(c, HUMAN, points));
        assert_eq!((original, fixed[0]), (vec![plain; 3], plain));
        for (got, tenths) in fixed[1..].iter().zip([15, 20]) {
            let want = plain * tenths / 10;
            assert!(got.abs_diff(want) < want / 12, "{got} blows of {points}, {want} meant");
        }
    }
    assert_eq!(measured(MILITARY, &[17], |c| hits_stood(c, OTHER, 30)), [[41; 2], [41; 2]], "their own only");
}

/// What a hit by a unit of [`OTHER`] for `points` takes from a unit of the player's, and the other way round.
fn taken(ctx: &mut Ctx, kind: u8, points: u8) -> [u16; 2] {
    set_damage(ctx, SPYDER, kind, points);
    set_damage(ctx, SPYDER, SPYDER, points);
    set_damage(ctx, kind, SPYDER, points);
    let mine = put(ctx, 1, HUMAN, kind, HERE);
    let theirs = put(ctx, 2, OTHER, SPYDER, HERE + 2);
    mine.set_health(ctx, 100);
    theirs.set_health(ctx, 100);
    apply_hit(ctx, 1, 1, 2, 0);
    apply_hit(ctx, 2, 1, 1, 0);
    [100 - mine.health(ctx), 100 - theirs.health(ctx)]
}

#[test]
fn armour_protects_the_vehicles_of_the_clan_that_has_it() {
    assert_eq!(
        measured(MILITARY, &[8, 10, 19], |c| taken(c, SPYDER, 5)),
        [
            // Its own hits do less.
            vec![[5, 5], [5, 5], [5, 4], [5, 3]],
            vec![[5, 5], [5, 5], [4, 5], [3, 5]],
        ]
    );
    // A soldier has no armour, and does no less either.
    assert_eq!(measured(MILITARY, &[10, 19], |c| taken(c, SOLDIER, 5))[1], [[5, 5]; 3]);
    // A hit is never brought to nothing.
    for points in [1, 2] {
        assert_eq!(
            measured(MILITARY, &[19], |c| taken(c, SPYDER, points))[1],
            [[points as u16; 2], [1, points as u16]]
        );
    }
}

/// What a nova takes off: `druid`'s of 40 points from a unit of `victim`'s of type `kind`, or the monastery's of 60.
fn nova(ctx: &mut Ctx, (druid, victim): (u8, u8), kind: u8, weapon: u8) -> u16 {
    DAMAGE_WEAPON_1D.set(ctx, 40);
    DAMAGE_WEAPON_1E.set(ctx, 60);
    put(ctx, 1, druid, DRUID, HERE);
    let v = put(ctx, 2, victim, kind, HERE + 3);
    v.set_health(ctx, 100);
    apply_hit(ctx, 2, 4, 1, weapon);
    100 - v.health(ctx)
}

const NOVA: u8 = 0x1d;
const BIG_NOVA: u8 = 0x1e;

#[test]
fn the_novas_of_the_druids_do_more_damage() {
    let by = |kind, weapon| move |c: &mut Ctx| nova(c, (HUMAN, OTHER), kind, weapon);
    assert_eq!(measured(RELIGION, &[4, 5, 16], by(SOLDIER, NOVA)), [vec![40; 4], vec![40, 40, 42, 60]]);
    // A quarter for what is armoured by nature.
    assert_eq!(measured(RELIGION, &[5, 16], by(SPYDER, NOVA)), [vec![10; 3], vec![10, 10, 15]]);
    // The monastery's own, and the other clan's, stay as they are.
    assert_eq!(measured(RELIGION, &[16], by(SOLDIER, BIG_NOVA)), [[60; 2], [60; 2]]);
    let theirs = |c: &mut Ctx| nova(c, (OTHER, AI), SOLDIER, NOVA);
    assert_eq!(measured(RELIGION, &[16], theirs), [[40; 2], [40; 2]]);
    // On a building half the points.
    let on_house = |c: &mut Ctx| {
        DAMAGE_WEAPON_1D.set(c, 40);
        let h = build(c, HOUSE, OTHER, STORE, HERE + 3);
        h.set_progress(c, 1000);
        stand(c, HOUSE, HERE + 3);
        put(c, 1, HUMAN, DRUID, HERE);
        strike(c, HERE + 3, 4, 1, NOVA, 0);
        h.alternate_progress(c)
    };
    assert_eq!(measured(RELIGION, &[5, 16], on_house), [vec![20; 3], vec![20, 21, 30]]);
    // A druid's blow has the 2 points of the first item (P6-68), and no more after the second.
    let blow = |c: &mut Ctx| {
        set_damage(c, DRUID, SOLDIER, 10);
        put(c, 1, HUMAN, DRUID, HERE);
        let v = put(c, 2, OTHER, SOLDIER, HERE + 1);
        v.set_health(c, 100);
        apply_hit(c, 2, 1, 1, 0);
        100 - v.health(c)
    };
    assert_eq!(measured(RELIGION, &[4, 5, 16], blow), [vec![10; 4], vec![10, 10, 12, 12]]);
    // Nobody else's blow has them.
    assert_eq!(measured(RELIGION, &[16], |c| taken(c, SOLDIER, 5)), [[[5; 2]; 2]; 2]);
}

/// A nova cast and flown to its target: what the unit aimed at and the one beside it lose. The one aimed at
/// takes the druid's blow (10) under `original`, what the other takes under `fixed` (C49).
#[test]
fn a_nova_in_flight_carries_the_research_to_every_unit_it_hits() {
    let cast_on = |druid, victims, kind| {
        move |c: &mut Ctx| {
            DAMAGE_WEAPON_1D.set(c, 40);
            set_damage(c, DRUID, kind, 10);
            put(c, 1, druid, DRUID, HERE);
            let hit = [(2, HERE + 6), (3, HERE + 7)].map(|(slot, tile)| {
                let v = put(c, slot, victims, kind, tile);
                v.set_health(c, 100);
                v.set_on_map(c, 1);
                v
            });
            cast(c, 1, 4, HERE + 6);
            for _ in 0..300 {
                crate::projectiles::tick_all(c);
            }
            hit.map(|v| 100 - v.health(c))
        }
    };
    let plain = [10, 40];
    let ours = measured(RELIGION, &[5, 16], cast_on(HUMAN, OTHER, SOLDIER));
    assert_eq!(ours, [vec![plain; 3], vec![[40; 2], [42; 2], [60; 2]]]);
    let on_us = measured(RELIGION, &[7, 12], cast_on(OTHER, HUMAN, SOLDIER));
    assert_eq!(on_us, [vec![plain; 3], vec![[40; 2], [30; 2], [20; 2]]]);
    // What is armoured by nature takes a quarter. A spyder is on more than one tile, and each is hit: one beside the
    // target's here, and four.
    let on_spyders = measured(RELIGION, &[16], cast_on(HUMAN, OTHER, SPYDER));
    assert_eq!(on_spyders, [[[20, 40]; 2], [[20, 40], [30, 60]]]);
}

#[test]
fn the_shield_takes_a_quarter_and_then_half_of_the_damage_of_spells() {
    let on = |kind, weapon| move |c: &mut Ctx| nova(c, (OTHER, HUMAN), kind, weapon);
    for kind in [SOLDIER, DRUID, BUILDER] {
        assert_eq!(measured(RELIGION, &[5, 7, 12], on(kind, NOVA)), [vec![40; 4], vec![40, 40, 30, 20]]);
        assert_eq!(measured(RELIGION, &[7, 12], on(kind, BIG_NOVA)), [vec![60; 3], vec![60, 45, 30]]);
    }
    assert_eq!(measured(RELIGION, &[7, 12], on(SPYDER, NOVA)), [vec![10; 3], vec![10, 8, 5]]);
    assert_eq!(measured(RELIGION, &[12], |c| nova(c, (HUMAN, OTHER), DRUID, BIG_NOVA)), [[60; 2], [60; 2]]);
    // The other spells and blows are as before.
    let others = |c: &mut Ctx| {
        IniSection::at(1).set_duration(c, 400);
        let blow = taken(c, DRUID, 5)[0];
        cast(c, 2, 1, 1);
        (blow, unit(c, 1).countdown_e4(c))
    };
    assert_eq!(measured(RELIGION, &[12], others), [[(5, 400); 2], [(5, 400); 2]]);
}

/// The civil items around the helicopter: the heliport (9), the helicopter (21), the tent and the vehicles' room.
fn helicopter_items(ctx: &mut Ctx) {
    for (i, effect, params) in [(9, 0, [3, 0x12, 0]), (21, 0, [1, 0x10, 0]), (22, 0, [3, 21, 0]), (23, 1, [1, 30, 2])] {
        let it = item(CIVIL, i);
        it.set_effect(ctx, effect);
        it.set_cost(ctx, 100);
        it.set_mission(ctx, 1);
        it.set_appears(ctx, 100);
        for (k, v) in (0..).zip(params) {
            it.set_params(ctx, k, v);
        }
    }
    crate::layout::CAMPAIGN_MISSION.set(ctx, 10);
}

/// The clan's civil level and its progress after one tick with `workers` in the laboratory.
fn lab(ctx: &mut Ctx, clan: u8, level: u8, progress: f64, workers: u16) -> (u8, f64) {
    let st = ResearchState::at(clan as u32);
    st.set_area(ctx, CIVIL as u8);
    st.set_level(ctx, CIVIL, level);
    st.set_progress(ctx, progress);
    LAB_WORKERS.set(ctx, clan as u32, workers);
    lab_tick(ctx);
    (st.level(ctx, CIVIL), st.progress(ctx))
}

#[test]
fn the_helicopter_is_not_researched_again() {
    for (profile, after_20) in PROFILES.into_iter().zip([21, 22]) {
        let mut b = game(profile);
        let ctx = &mut b.ctx();
        helicopter_items(ctx);
        let last = item(CIVIL, 20);
        last.set_cost(ctx, 100);
        for clan in [HUMAN, AI] {
            assert_eq!(lab(ctx, clan, 20, 99.5, 1), (after_20, 0.0), "clan {clan}");
            assert_eq!(discoveries(ctx, clan), 1, "one discovery, not two");
        }
        // 22 and 23 come after it, each at its own price.
        assert_eq!(lab(ctx, HUMAN, 22, 99.5, 1), (23, 0.0));
        DISCOVERIES_THIS_MISSION.set(ctx, HUMAN as u32, 0);
        assert_eq!(lab(ctx, HUMAN, 23, 99.5, 1), (24, 0.0));
    }
}

#[test]
fn a_game_saved_during_or_after_the_helicopter_goes_on() {
    for (profile, under_way) in PROFILES.into_iter().zip([21, 22]) {
        let mut b = game(profile);
        let ctx = &mut b.ctx();
        helicopter_items(ctx);
        // Under way: what was done counts for the next item. Done: nothing changes.
        assert_eq!(lab(ctx, HUMAN, 21, 40.0, 0), (under_way, 40.0));
        assert_eq!(lab(ctx, HUMAN, 22, 40.0, 0), (22, 40.0));
        // From the mission before.
        ResearchState::at(OTHER as u32).set_level(ctx, CIVIL, 21);
        copy_states(ctx);
        restore_and_apply(ctx);
        assert_eq!(record_byte(ctx, OTHER, CIVIL as u16), under_way);
    }
    // A mod that gives the item something of its own keeps it.
    let mut b = game(Profile::Fixed);
    let ctx = &mut b.ctx();
    helicopter_items(ctx);
    item(CIVIL, 21).set_params(ctx, 1, 0xf);
    assert_eq!(lab(ctx, HUMAN, 21, 40.0, 0), (21, 40.0));
}

#[test]
fn every_clan_with_a_research_state_has_the_bonus_the_computers_too() {
    for clan in [HUMAN, OTHER, AI, 3] {
        let mut b = game(Profile::Fixed);
        let mut ctx = b.ctx();
        learn(&mut ctx, clan, MILITARY, 17);
        for other in 0..4 {
            let want = if other == clan { 81 } else { 41 };
            assert_eq!(hits_stood(&mut ctx, other, 30), want, "clan {clan}, building of {other}");
        }
        assert_eq!(hits_stood(&mut ctx, 4, 30), 41, "the black clan");
    }
}

/// The bonuses of a saved game are those of what was researched: they need nothing that the game of the time did
/// not store, and nothing is left when the rules go back.
#[test]
fn the_bonuses_follow_the_levels_of_a_loaded_game_and_the_rules() {
    let mut b = game(Profile::Original);
    for area in 0..4 {
        learn(&mut b.ctx(), HUMAN, area, 18);
    }
    let measure = |c: &mut Ctx| (paid(c, HUMAN, BEAR, (10, 2, 0)), mining(c, 1), hits_stood(c, HUMAN, 30));
    let plain = ((10, 2, 0), 66, 41);
    assert_eq!(measure(&mut b.ctx()), plain);
    b.rules = Rules::from(Profile::Fixed);
    assert_eq!(measure(&mut b.ctx()), ((7, 1, 0), 50, 81));
    b.rules = Rules::from(Profile::Original);
    assert_eq!(measure(&mut b.ctx()), plain);
}

/// The same research leaves the same state behind under both rules: saved games are alike.
#[test]
fn nothing_more_is_stored() {
    let tables = PROFILES.map(|profile| {
        let mut b = game(profile);
        let mut ctx = b.ctx();
        for area in 0..4 {
            learn(&mut ctx, HUMAN, area, 18);
        }
        let at = crate::layout::players::clan_entry(0, 0).addr;
        (0..4 * (0x1d4 + 0x2c)).map(|i| ctx.rd8(at + i)).collect::<Vec<_>>()
    });
    assert_eq!(tables[0], tables[1]);
}

/// What the computer's script takes a bear to cost, for a clan with the research and for one without.
#[test]
fn the_computer_reckons_with_the_lower_price() {
    for (profile, after) in PROFILES.into_iter().zip([[10, 2], [7, 1]]) {
        let mut b = game(profile);
        let ctx = &mut b.ctx();
        let s = UnitStats::at(BEAR as u32);
        s.set_cost_potato(ctx, 10);
        s.set_cost_rock(ctx, 2);
        let cost = |ctx: &mut Ctx| [0, 1].map(|i| script(ctx, unit_cost, &[i, BEAR as u32]));
        learn(ctx, HUMAN, AGRICULTURE, 9);
        assert_eq!(cost(ctx), [10, 2], "another clan's research");
        learn(ctx, AI, AGRICULTURE, 9);
        assert_eq!(cost(ctx), after);
    }
}
