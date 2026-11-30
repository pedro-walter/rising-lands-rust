//! Food paid for the units a building trains or heals (P3-014). Both routines take a unit
//! type's stat words and charge one food from the building's owner.

use crate::economy::stock;
use crate::layout::buildings::{Building, PAID_WORDS, UNAFFORDED_A, UNAFFORDED_B};
use crate::layout::economy::{FOOD, Storage};
use crate::port::{Ctx, Mem, port};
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
fn refresh_fill(ctx: &mut Ctx, owner: u8) {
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
