//! Food paid for the units a building trains or heals (P3-014). Both routines take a unit
//! type's stat words and charge one food from the building's owner.

use crate::buildings::roster;
use crate::economy::stock;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, CLAN_BUILDING, PAID_WORDS, UNAFFORDED_A, UNAFFORDED_B};
use crate::layout::economy::{FOOD, STONE, Storage};
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::{Ctx, Mem, port};
use crate::sections;
use crate::units;
use crate::units::records::stat_words_out;

/// The stat words of unit slot `slot`'s type (words 1, 3 and 2 of the stats: the first one is
/// the only one the callers use).
fn stat_word_1(ctx: &mut Ctx, slot: u16) -> u16 {
    let kind = (units::kind(ctx, slot).0 & 0xff) as u8;
    ctx.with_stack(0x10, |ctx, base| {
        stat_words_out(ctx, kind, base, base + 4, base + 8);
        ctx.rd16(base)
    })
}

/// After taking one food: the fill level of the owner's storage, in sevenths of the capacity of
/// one storage, from the food and stone above the theft floor shared by the storages
/// (`storage + 4`). A clan without storage keeps its level.
pub(crate) fn refresh_fill(ctx: &mut Ctx, owner: u8) {
    let s = Storage::at(owner as u32);
    let count = s.count(ctx);
    if count == 0 {
        return;
    }
    let (food, stone) = ctx.with_stack(0x20, |ctx, base| {
        stock::available_into(ctx, base, base + 8, base + 4, base + 12, owner);
        (ctx.rd16(base), ctx.rd16(base + 8))
    });
    let per_store = food.wrapping_add(stone) / count;
    let level = (per_store as u32 * 7) as i32 / s.capacity(ctx) as i32;
    s.set_fill(ctx, level as u8);
}

/// Guest `0x41b1c6`: for building `id`: `needed` is half the first stat word of the unit type
/// of the building's target (+0x88) times its progress (+0x8c) divided by 10000. When that
/// exceeds the owner's [`PAID_WORDS`] entry and the owner can pay one food, takes it, refreshes
/// the storage fill level and sets the entry to `needed` computed from half the stat word (a
/// zero stat word changes nothing); when the owner cannot pay it sets [`UNAFFORDED_A`] for the
/// owner.
#[port(0x41b1c6, abi = "eax=id:u16", check = 0x1462_878f, clobbers = "eax, eflags")]
pub fn pay_food_for_target(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    let target = ctx.rd16(b.addr + 0x88);
    let half = stat_word_1(ctx, target) >> 1;
    let progress = ctx.rd32(b.addr + 0x8c);
    let owner = b.owner(ctx);
    let needed = (half as u32).wrapping_mul(progress) / 10000;
    if needed as u16 <= PAID_WORDS.get(ctx, owner as u32) {
        return;
    }
    if !stock::can_afford(ctx, 1, 0, 0, owner) {
        UNAFFORDED_A.set(ctx, owner as u32, 1);
        return;
    }
    if half == 0 {
        return;
    }
    stock::take(ctx, FOOD as u8, 1, owner as u16);
    refresh_fill(ctx, owner);
    let paid = (half as u32).wrapping_mul(progress) / 10000;
    PAID_WORDS.set(ctx, owner as u32, paid as u16);
}

/// Guest `0x41b327`: heals unit `slot` for building `id`: half the unit type's first stat word
/// times the unit's word at +0x9a over 100 is added to that word (capped); if the new product
/// still stands above the amount added the owner pays one food (storage fill refreshed), or
/// [`UNAFFORDED_B`] is set for the owner when it cannot.
#[port(0x41b327, abi = "eax=id:u16, edx=slot:u16", check = 0x128b_40ca, clobbers = "eax, edx, eflags")]
pub fn pay_food_for_unit(ctx: &mut Ctx, id: u16, slot: u16) {
    let b = Building::at(id as u32);
    let half = stat_word_1(ctx, slot) >> 1;
    let current = units::state::word_9a(ctx, slot) as u16;
    let added = ((half as u32 * current as u32) as i32 / 100) as u32;
    units::state::add_word_9a_capped(ctx, slot, 1);
    let after = units::state::word_9a(ctx, slot) as u16;
    let level = ((after as u32 * half as u32) as i32 / 100) as u32;
    if added as u16 >= level as u16 {
        return;
    }
    let owner = b.owner(ctx);
    if !stock::can_afford(ctx, 1, 0, 0, owner) {
        UNAFFORDED_B.set(ctx, owner as u32, 1);
        return;
    }
    stock::take(ctx, FOOD as u8, 1, owner as u16);
    refresh_fill(ctx, owner);
}

/// Guest `0x41cde0`: for every building in use (state byte nonzero), in id order: a storage
/// (type 3) of clan 0 to 3 whose clan has storages gets its clan's fill level refreshed
/// ([`refresh_fill`]); then the group list of the building's owner and type is rebuilt
/// ([`roster::rebuild_group_list`], which ignores owners above 3).
#[port(0x41cde0, frame = 0x24, abi = "", check = 0x1862_8ddb, clobbers = "eax, eflags")]
pub fn refresh_all(ctx: &mut Ctx) {
    for id in 0..1000u32 {
        let b = Building::at(id);
        if b.state(ctx) == 0 {
            continue;
        }
        if b.kind(ctx) == 3 {
            let owner = b.owner(ctx);
            if owner < 4 {
                refresh_fill(ctx, owner);
            }
        }
        let (owner, kind) = (b.owner(ctx), b.kind(ctx));
        roster::rebuild_group_list(ctx, owner, kind);
    }
}

/// Guest `0x422d9f`: starts section `section` in the building of `clan` ([`CLAN_BUILDING`])
/// unless it is already busy (+0x74): takes the section's food cost, then its stone cost
/// ([`sections::costs`]), refreshing the storage fill level after each, and marks the building
/// busy (+0x74 = 1, state 4, progress 1, tag = `section`).
#[port(0x422d9f, abi = "eax=clan:u8, edx=section:u8", check = 0xd7cb_fe5e, clobbers = "eax, edx, eflags")]
pub fn start_section(ctx: &mut Ctx, clan: u8, section: u8) {
    let b = Building::at(CLAN_BUILDING.get(ctx, clan as u32) as u32);
    if b.training_active(ctx) != 0 {
        return;
    }
    let (food, stone) = ctx.with_stack(0x10, |ctx, base| {
        sections::costs(ctx, section, base + 8, base, base + 4);
        (ctx.rd16(base + 8), ctx.rd16(base))
    });
    stock::take(ctx, FOOD as u8, food, clan as u16);
    refresh_fill(ctx, clan);
    stock::take(ctx, STONE as u8, stone, clan as u16);
    refresh_fill(ctx, clan);
    b.set_training_active(ctx, 1);
    b.set_state(ctx, 4);
    b.set_training_progress(ctx, 1);
    b.set_tag(ctx, section);
}

/// Guest `0x423f9d`: the progress (+0x8c) of building `id` divided by the length of what it is
/// making: for types 1, 2, 5, 0xd, 0xf, 0x10 and 0x14 the stat word 0 of unit type `k`; for type
/// 6 the learning time of section `k`; for type 0xe the stat word 4 of the unit at +0x88; for
/// type 0x12 the latter when its queue byte (+0x7a) is set, else the former. Other types and id
/// 0xffff give 0. A zero length is a divide error in the original; here it panics.
#[port(0x423f9d, frame = 0x8, abi = "eax=id:u16, edx=k:u8 -> eax", check = 0xbe92_a6ec, clobbers = "edx, eflags")]
pub fn progress_steps(ctx: &mut Ctx, id: u16, k: u8) -> u32 {
    if id == 0xffff {
        return 0;
    }
    let b = Building::at(id as u32);
    let of_target = |ctx: &mut Ctx| {
        let progress = b.training_progress(ctx);
        let target = b.target2(ctx);
        (progress, units::records::stat_word_4(ctx, target))
    };
    let (progress, len) = match b.kind(ctx) {
        1 | 2 | 5 | 0xd | 0xf | 0x10 | 0x14 => (b.training_progress(ctx), units::records::stat_word_0(ctx, k)),
        6 => (b.training_progress(ctx), sections::learning(ctx, k)),
        0xe => of_target(ctx),
        0x12 => {
            if b.queue(ctx) != 0 {
                of_target(ctx)
            } else {
                (b.training_progress(ctx), units::records::stat_word_0(ctx, k))
            }
        }
        _ => return 0,
    };
    progress.checked_div(len as u32).expect("divide error (as the original)")
}

/// Guest `0x4249de`: the units of type 4 within a squared distance of 0x10 of building `id`
/// gain one at +0xda ([`units::clan_stats::add_capped_da`]) every `600 / v` ticks of
/// [`TICK_COUNTER`], `v` being byte 9 of entry 4 of the unit's clan table
/// ([`crate::clan_tables::entry_field`]), or every 0x3c ticks when `v` is 0. A `v` above 600
/// divides by zero, as in the original. Returns 0xffff.
#[port(0x4249de, frame = 0x20, abi = "eax=id:u16 -> eax", check = 0x0462_6e5f, clobbers = "eflags")]
pub fn tend_type_4_units(ctx: &mut Ctx, id: u16) -> u32 {
    let tile = Building::at(id as u32).tile(ctx);
    let (bx, by) = (tile % 0x100, tile / 0x100);
    for slot in 0..0x320u16 {
        if !units::ops::is_active(ctx, slot) || units::kind(ctx, slot).0 as u8 != 4 {
            continue;
        }
        let pos = ctx.rd16(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE) + 8);
        let (ux, uy) = (pos % 0x100, pos / 0x100);
        if crate::misc::util::dist_sq(ctx, bx, by, ux, uy) > 0x10 {
            continue;
        }
        let owner = units::records::owner_reg(ctx, slot) as u8;
        let v = crate::clan_tables::entry_field(ctx, owner, 9, 4, uy as u32) as u16;
        let period = if v == 0 { 0x3c } else { (600 / v as u32) as u16 as u32 };
        assert!(period != 0, "divide error at 0x424a3a");
        if TICK_COUNTER.get(ctx).is_multiple_of(period) {
            units::clan_stats::add_capped_da(ctx, slot, 1);
        }
    }
    0xffff
}
