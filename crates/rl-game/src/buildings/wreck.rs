//! The last step of a building that is coming down (P3-046).

use crate::buildings::area::{clear_footprint, paint_footprint, view_distance_score, watch_footprint};
use crate::buildings::construction::claim_site;
use crate::buildings::events::{occupied, remove_building};
use crate::buildings::placement::lift_from_map;
use crate::layout::buildings::{Building, BuildingFootprint, CLAN_4DFAB8, CLAN_BUILDING};
use crate::layout::map::{TILE_CLASS_PTR, TILE_IMAGES_PTR};
use crate::layout::units::LIST_OWNER;
use crate::port::{Ctx, Mem, port};
use crate::{rng, sound, units};

/// The first image of the rubble tiles.
const RUBBLE_IMAGE: u32 = 0x19d;

/// Guest `0x41effd`: one step of building `id`. Types 9 and 0xc lose the countdown at +0x84,
/// and an owner other than 200 is remembered as the last owner (`CLAN_4DFAB8`). A building
/// flagged at +0x90 has its footprint cleared ([`clear_footprint`]) and, for the clan being
/// played with no channel, plays sound 5 of the second bank.
///
/// * When the building is occupied ([`occupied`]) it is removed ([`remove_building`]) and the
///   unit that came out has its word at +0x9a halved (rounded up).
/// * Otherwise, with a countdown at +0x84: a roll of `8 + rand % 0x19` that does not stay below
///   the countdown zeroes it; else, on an even second roll, the countdown goes down by it and
///   the site is claimed again ([`claim_site`]).
/// * With no countdown the building is wiped: footprint cleared, lifted from the map and
///   repainted, its fields reset, its slot in `CLAN_BUILDING` freed and its watchers dropped,
///   then rubble is scattered over its footprint (a third of the tiles of class 0 get a class
///   0xc to 0x16, the others of class 0 a rubble image).
#[port(0x41effd, abi = "eax=id:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn wreck(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32).addr;
    let at = |o: u32| b.wrapping_add(o);
    let kind = ctx.rd8(at(8));
    if kind == 0xc || kind == 9 {
        ctx.wr16(at(0x84), 0);
    }
    let owner = ctx.rd8(at(4));
    if owner != 0xc8 {
        CLAN_4DFAB8.set(ctx, owner);
    }
    // The original's frame: six saved registers, 0x18 bytes of locals and the pushed EAX (0x34),
    // then the return address of each call.
    if ctx.rd8(at(0x90)) != 0 {
        ctx.with_stack(0x38, |ctx, _| clear_footprint(ctx, id, 1));
        ctx.wr8(at(0x90), 0);
        if LIST_OWNER.get(ctx) == ctx.rd8(at(4)) {
            let score = ctx.with_stack(0x38, |ctx, _| view_distance_score(ctx, id));
            if ctx.rd32(at(0x100)) == u32::MAX {
                let key = (ctx.rd8(at(8)) as u32) << 16 | 0x500;
                ctx.with_stack(0x3c, |ctx, _| sound::start_in_bank(ctx, 0x42, key, at(0x100), 0, score));
            }
        }
    }
    let kind = ctx.rd8(at(8));
    if occupied(ctx, b, kind, 0xd) {
        let unit = ctx.with_stack(0x38, |ctx, _| remove_building(ctx, id as u32)) as u16;
        if unit != 0xffff {
            let w = units::state::word_9a(ctx, unit) as u16;
            let halved = w - w / 2;
            units::state::set_word_9a(ctx, unit, halved);
        }
        return;
    }
    let countdown = ctx.rd16(at(0x84));
    if countdown != 0 {
        let roll = (rng::rand(ctx) % 0x19) + 8;
        if (roll as u16) < countdown {
            if rng::rand(ctx) & 1 != 0 {
                return;
            }
            ctx.wr16(at(0x84), countdown.wrapping_sub(roll as u16));
            claim_site(ctx, id);
        } else {
            ctx.wr16(at(0x84), 0);
        }
        return;
    }
    let fp = BuildingFootprint::at(ctx.rd8(at(8)) as u32);
    let (width, height) = (fp.width(ctx), fp.height(ctx));
    let tile = ctx.rd16(at(2)) as u32;
    clear_footprint(ctx, id, 0);
    lift_from_map(ctx, id);
    paint_footprint(ctx, id, 0);
    ctx.wr8(at(5), 0);
    ctx.wr16(at(0xa), 0);
    ctx.wr8(at(0), 0xff);
    ctx.wr8(at(0x74), 0);
    ctx.wr8(at(0x75), 0);
    ctx.wr8(at(0x76), 0);
    ctx.wr8(at(0x7b), 0xff);
    ctx.wr16(at(0x78), 0xffff);
    ctx.wr16(at(0x7c), 0);
    ctx.wr16(at(0x7e), 0);
    ctx.wr16(at(0x80), 0);
    ctx.wr16(at(0x82), 0);
    ctx.wr32(at(0x8c), 0);
    let last = CLAN_4DFAB8.get(ctx) as u32;
    if ctx.rd16(CLAN_BUILDING.addr.wrapping_add(last * 2)) == id {
        ctx.wr16(CLAN_BUILDING.addr.wrapping_add(last * 2), 0xffff);
    }
    for clan in 0..4u32 {
        if ctx.rd8(at(0x110 + clan)) != 0 {
            watch_footprint(ctx, id, clan as u8, 0);
            ctx.wr8(at(0x110 + clan), 0);
        }
    }
    for row in 0..height as u32 {
        for col in 0..width as u32 {
            let t = tile.wrapping_add(row << 8).wrapping_add(col);
            let class_at = TILE_CLASS_PTR.get(ctx).wrapping_add(t);
            if rng::rand(ctx).is_multiple_of(3) && ctx.rd8(class_at) == 0 {
                let v = rng::rand(ctx) % 0xb;
                ctx.wr8(class_at, (v + 0xc) as u8);
                continue;
            }
            if ctx.rd8(class_at) == 0 {
                let v = (rng::rand(ctx) & 7) + RUBBLE_IMAGE;
                ctx.wr16(TILE_IMAGES_PTR.get(ctx).wrapping_add(t.wrapping_mul(2)), v as u16);
            }
        }
    }
}
