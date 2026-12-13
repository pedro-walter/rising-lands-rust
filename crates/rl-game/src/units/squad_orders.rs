//! Orders given to every unit of one clan's list (P3-046): each walks the unit list of a clan,
//! gives the order to the units that are active (and, for some, owned by the clan and of a
//! given kind) and, the first time and only for the clan being played, plays a unit sound.

use crate::layout::TICK_COUNTER;
use crate::layout::units::LIST_OWNER;
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::{Ctx, Mem, port};
use crate::units::events::sound_for_unit;
use crate::units::kinds::{class_0b_0f, class_10_11};
use crate::units::ops::{enter_building, is_active, start_state_12, start_state_13, start_state_14, start_theft};
use crate::units::orders::{send_to, start_attack, start_state_10, start_state_f_building, start_state_f_unit};
use crate::units::orders::{start_build, start_state_5, start_state_5_below};

const LISTS: u32 = 0x508728;

fn list(clan: u8) -> u32 {
    LISTS + ((clan as u32) << 9)
}

fn owner_of(ctx: &Ctx, slot: u16) -> u8 {
    ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE))
}

fn kind_of(ctx: &Ctx, slot: u16) -> u8 {
    ctx.rd8(UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE).wrapping_add(1))
}

/// Walks the list of `clan`: for each active unit accepted by `filter`, runs `order`, and the
/// first time (when `clan` is the list owner) plays the sound `code(unit)`.
fn each_unit(
    ctx: &mut Ctx,
    clan: u8,
    filter: impl Fn(&Ctx, u16) -> bool,
    code: impl Fn(u16) -> u16,
    mut order: impl FnMut(&mut Ctx, u16),
) {
    let mut played = false;
    let mut i: u16 = 0;
    while i < ctx.rd16(list(clan)) {
        let slot = ctx.rd16(list(clan) + 2 + i as u32 * 2);
        if is_active(ctx, slot) && filter(ctx, slot) {
            order(ctx, slot);
            if !played {
                played = true;
                if clan == LIST_OWNER.get(ctx) {
                    sound_for_unit(ctx, slot, code(slot), 0);
                }
            }
        }
        i = i.wrapping_add(1);
    }
}

/// Guest `0x473194`: sends every active unit of `clan` to building `target`
/// ([`start_state_14`]); the clan being played hears sound 0xf once.
#[port(0x473194, abi = "eax=clan:u8, edx=target:u16", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn order_state_14(ctx: &mut Ctx, clan: u8, target: u16) {
    each_unit(ctx, clan, |_, _| true, |_| 0xf, |ctx, slot| start_state_14(ctx, slot, target));
}

/// Guest `0x473212`: as [`order_state_14`] with [`start_state_12`] and a tile.
#[port(0x473212, abi = "eax=clan:u8, edx=tile:u16", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn order_state_12(ctx: &mut Ctx, clan: u8, tile: u16) {
    each_unit(ctx, clan, |_, _| true, |_| 0xf, |ctx, slot| start_state_12(ctx, slot, tile));
}

/// Guest `0x473290`: as [`order_state_14`] with [`start_state_5`], for the active units whose
/// owner byte is `clan`.
#[port(0x473290, abi = "eax=clan:u8, edx=tile:u16", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn order_state_5(ctx: &mut Ctx, clan: u8, tile: u16) {
    each_unit(ctx, clan, |c, s| owner_of(c, s) == clan, |_| 0xf, |ctx, slot| start_state_5(ctx, slot, tile));
}

/// Guest `0x473324`: as [`order_state_5`] with [`start_state_5_below`].
#[port(0x473324, abi = "eax=clan:u8, edx=tile:u16", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn order_state_5_below(ctx: &mut Ctx, clan: u8, tile: u16) {
    each_unit(ctx, clan, |c, s| owner_of(c, s) == clan, |_| 0xf, |ctx, slot| start_state_5_below(ctx, slot, tile));
}

/// Guest `0x4733b8`: starts a theft ([`start_theft`]) of kind `kind` at `building` for every
/// active unit owned by `clan`; the clan being played hears sound 0x1c (kinds 0 to 2) or 0x1b.
#[port(
    0x4733b8,
    abi = "eax=clan:u8, ebx=building:u16, ecx=kind:u8",
    check = 0x4661_cbe1,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn order_theft(ctx: &mut Ctx, clan: u8, building: u16, kind: u8) {
    each_unit(
        ctx,
        clan,
        |c, s| owner_of(c, s) == clan,
        |_| if kind <= 2 { 0x1c } else { 0x1b },
        |ctx, slot| start_theft(ctx, slot, building, kind),
    );
}

/// Guest `0x473a07`: starts building ([`start_build`]) of kind `kind` at `tile` for every
/// active unit of type 7 owned by `clan`; the clan being played hears sound 0x11 once.
#[port(
    0x473a07,
    frame = 0x18,
    abi = "eax=clan:u8, edx=kind:u8, ebx=tile:u16",
    check = 0xb87b_d4e4,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn order_build(ctx: &mut Ctx, clan: u8, kind: u8, tile: u16) {
    each_unit(
        ctx,
        clan,
        |c, s| owner_of(c, s) == clan && kind_of(c, s) == 7,
        |_| 0x11,
        |ctx, slot| start_build(ctx, slot, kind, tile as u32),
    );
}

/// Walks the list of `clan` and runs `f` for each active unit; `f` answers `None` when the unit
/// does not count for the once-only sound, else the code to play (if any) for the clan being
/// played. The original sets its flag at the first counted unit even when the clan is not the
/// one being played or the code is none.
fn each_active_sound(ctx: &mut Ctx, clan: u8, mut f: impl FnMut(&mut Ctx, u16) -> Option<Option<u16>>) {
    let mut played = false;
    let mut i: u16 = 0;
    while i < ctx.rd16(list(clan)) {
        let slot = ctx.rd16(list(clan) + 2 + i as u32 * 2);
        if is_active(ctx, slot)
            && let Some(code) = f(ctx, slot)
            && !played
        {
            played = true;
            if let (Some(code), true) = (code, clan == LIST_OWNER.get(ctx)) {
                sound_for_unit(ctx, slot, code, 0);
            }
        }
        i = i.wrapping_add(1);
    }
}

/// Guest `0x473bbc`: with `mode` 1 starts state 0xf towards unit `target` ([`start_state_f_unit`]),
/// with `mode` 3 towards building `target` ([`start_state_f_building`]), for every active unit of
/// `clan`; other modes do nothing. The clan being played hears sound 0x13 once.
#[port(
    0x473bbc,
    abi = "eax=clan:u8, edx=mode:u8, ebx=target:u16",
    check = 0xb054_9a42,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn order_state_f(ctx: &mut Ctx, clan: u8, mode: u8, target: u16) {
    match mode {
        1 => each_unit(ctx, clan, |_, _| true, |_| 0x13, |ctx, slot| start_state_f_unit(ctx, slot, target)),
        3 => each_unit(ctx, clan, |_, _| true, |_| 0x13, |ctx, slot| start_state_f_building(ctx, slot, target)),
        _ => {}
    }
}

/// Guest `0x473d2c`: as [`order_state_14`] with [`start_state_10`], for the active units whose
/// owner byte is `clan`; the sound is 0xf.
#[port(0x473d2c, abi = "eax=clan:u8, edx=tile:u16", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn order_state_10(ctx: &mut Ctx, clan: u8, tile: u16) {
    each_unit(ctx, clan, |c, s| owner_of(c, s) == clan, |_| 0xf, |ctx, slot| start_state_10(ctx, slot, tile));
}

/// Guest `0x473dbf`: stamps the tick counter at +0x110 and starts an attack ([`start_attack`], with
/// `mode` and `target`) for every active unit owned by `clan`; sound 0x17.
#[port(
    0x473dbf,
    abi = "eax=clan:u8, edx=mode:u8, ebx=target:u16",
    check = 0xb87b_d4e4,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn order_attack(ctx: &mut Ctx, clan: u8, mode: u8, target: u16) {
    each_unit(
        ctx,
        clan,
        |c, s| owner_of(c, s) == clan,
        |_| 0x17,
        |ctx, slot| {
            let u = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
            let tick = TICK_COUNTER.get(ctx);
            ctx.wr32(u.wrapping_add(0x110), tick);
            start_attack(ctx, slot, mode, target);
        },
    );
}

/// Guest `0x473e6e`: sends every active unit owned by `clan` to `tile` ([`send_to`]) and stamps
/// the tick counter at +0x110. The clan being played hears sound 0xb once, counting only units
/// whose type is neither in 0xb-0xf nor 0x10-0x11.
#[port(0x473e6e, abi = "eax=clan:u8, edx=tile:u16", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn order_send_to(ctx: &mut Ctx, clan: u8, tile: u16) {
    each_active_sound(ctx, clan, |ctx, slot| {
        if owner_of(ctx, slot) != clan {
            return None;
        }
        send_to(ctx, slot, tile);
        let u = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
        let tick = TICK_COUNTER.get(ctx);
        ctx.wr32(u.wrapping_add(0x110), tick);
        let kind = kind_of(ctx, slot);
        if class_0b_0f(ctx, kind as u32) & 0xff != 0 || class_10_11(ctx, kind) != 0 {
            return None;
        }
        Some(Some(0xb))
    });
}

/// Guest `0x473f4b`: every active unit of `clan` enters building `building`
/// ([`enter_building`]). The clan being played hears, once, a sound chosen by the building type
/// (1, 0xa and 0xd: sound 0xe; 2: sound 0xa unless the unit is type 0xa; 0x10: 0x19 for unit type 9,
/// 0x24 for type 0xa); other building types are silent.
#[port(
    0x473f4b,
    frame = 0x20,
    abi = "eax=clan:u8, edx=building:u16",
    check = 0x4b6d_8571,
    clobbers = "eax, edx, eflags"
)]
pub fn order_enter_building(ctx: &mut Ctx, clan: u8, building: u16) {
    let bk = crate::buildings::kind(ctx, building) as u8;
    each_active_sound(ctx, clan, |ctx, slot| {
        let uk = kind_of(ctx, slot);
        enter_building(ctx, slot, building);
        Some(match bk {
            1 | 0xa | 0xd => Some(0xe),
            2 if uk != 0xa => Some(0xa),
            0x10 if uk == 9 => Some(0x19),
            0x10 if uk == 0xa => Some(0x24),
            _ => None,
        })
    });
}

/// Guest `0x4740c2`: starts state 0x13 towards `target` ([`start_state_13`]) for every active
/// unit owned by `clan`; the clan being played hears sound 0xe once, counting only units whose
/// type is not 9.
#[port(0x4740c2, abi = "eax=clan:u8, edx=target:u16", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn order_state_13(ctx: &mut Ctx, clan: u8, target: u16) {
    each_active_sound(ctx, clan, |ctx, slot| {
        if owner_of(ctx, slot) != clan {
            return None;
        }
        start_state_13(ctx, slot, target);
        if kind_of(ctx, slot) == 9 { None } else { Some(Some(0xe)) }
    });
}

/// Guest `0x448088`: one tick of the frame counter of unit `slot`: unit types 0x10 and 0x1a and
/// up do nothing, type 0x11 drifts its mood ([`crate::units::events::drift_mood`]), the others
/// count +0xa9 up and, when it reaches +0xa7, clear it and step the frame at +0xa4 (modulo the
/// frame count at +0xa5; a count of 0 is a divide error in the original).
#[port(0x448088, abi = "eax=slot:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn tick_frame(ctx: &mut Ctx, slot: u16) {
    let u = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
    match ctx.rd8(u.wrapping_add(1)) {
        0x11 => {
            crate::units::events::drift_mood(ctx, slot);
            return;
        }
        0x10 | 0x1a.. => return,
        _ => {}
    }
    let count = ctx.rd8(u.wrapping_add(0xa9)).wrapping_add(1);
    ctx.wr8(u.wrapping_add(0xa9), count);
    if count == ctx.rd8(u.wrapping_add(0xa7)) {
        let next = ctx.rd8(u.wrapping_add(0xa4)) as i32 + 1;
        let frames = ctx.rd8(u.wrapping_add(0xa5)) as i32;
        let frame = next % frames;
        ctx.wr8(u.wrapping_add(0xa9), 0);
        ctx.wr8(u.wrapping_add(0xa4), frame as u8);
    }
}

/// Guest `0x469baf`: when the message being shown (at the read index) is of kind 0xa, opens the
/// movie named by its event text ([`crate::misc::animation::open_movie`]).
#[port(0x469baf, abi = "", check = 0x8c18_e74b, clobbers = "eax, eflags")]
pub fn message_movie(ctx: &mut Ctx) {
    let i = crate::layout::messages::MSG_READ.get(ctx) as u32;
    let rec = 0x4e7754 + i * 0x206;
    if ctx.rd8(rec) == 0xa {
        crate::misc::animation::open_movie(ctx, rec + 0x106);
    }
}

/// Guest `0x4637e0`: toggles the alliance of `clan` with `other`: an ally is removed; otherwise
/// `other` becomes an ally and, when `clan` is the list owner, the movie of the message is
/// opened (name 0), except in a network game (C16).
#[port(0x4637e0, frame = 0x8, abi = "eax=clan:u8, edx=other:u8", check = 0x4447_08e4, clobbers = "eax, edx, eflags")]
pub fn toggle_ally(ctx: &mut Ctx, clan: u8, other: u8) {
    if crate::diplomacy::allied(ctx, clan, other) {
        crate::diplomacy::remove_ally(ctx, clan, other);
    } else {
        crate::diplomacy::add_ally(ctx, clan, other);
        // Fix C16: the movie has no name, so a network game (where `deselect_by_command` is on) plays
        // none instead of reading address 0; single player and the `original` profile open it as before.
        if clan == LIST_OWNER.get(ctx) && !ctx.deselect_by_command() {
            crate::misc::animation::open_movie(ctx, 0);
        }
    }
}

/// Guest `0x472769`: rebuilds the unit list of `clan` from the unit table: for each of the 800
/// active units owned by `clan` the flag at +0xbd is cleared (and the unit taken out of the
/// lists, [`crate::lists::remove`]); a unit whose byte at +0xbc is `tag` and whose state is not
/// 0xe is appended to the list (up to 0xff entries) with the flag set. The first such unit of
/// a clan being played whose type is not 10 or 0xb to 0x10 plays a sound: 0x16 for a type 7
/// unit in state 0xb or 0xf (after releasing its channel), else 8.
#[port(0x472769, frame = 0x18, abi = "eax=clan:u8, edx=tag:u8", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn collect_list(ctx: &mut Ctx, clan: u8, tag: u8) {
    use crate::units::kinds::class_0b_10;
    use crate::units::records::{owner, state};
    let mut sounded = 0u32;
    for slot in 0..800u16 {
        if !is_active(ctx, slot) || owner(ctx, slot) != clan {
            continue;
        }
        let u = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
        if ctx.rd8(u.wrapping_add(0xbd)) != 0 {
            ctx.wr8(u.wrapping_add(0xbd), 0);
            let o = owner(ctx, slot);
            crate::lists::remove(ctx, slot, o);
        }
        let u = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
        if ctx.rd8(u.wrapping_add(0xbc)) != tag || state(ctx, slot) == 0xe {
            continue;
        }
        let head = list(clan);
        let count = ctx.rd16(head);
        if (count as u32) < 0xff {
            let count = count + 1;
            ctx.wr16(head, count);
            ctx.wr16(head + count as u32 * 2, slot);
            let u = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
            ctx.wr8(u.wrapping_add(0xbd), 1);
        }
        if sounded >= 1 {
            continue;
        }
        let kind = |ctx: &mut Ctx| crate::units::kind(ctx, slot).0 & 0xff;
        if kind(ctx) == 0xa || clan != LIST_OWNER.get(ctx) {
            continue;
        }
        let k = kind(ctx);
        if class_0b_10(ctx, k) & 0xff != 0 {
            continue;
        }
        sounded += 1;
        if kind(ctx) == 7 && (state(ctx, slot) == 0xb || state(ctx, slot) == 0xf) {
            let u = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE);
            crate::sound::release_channel_at_jump(ctx, u.wrapping_add(0x104));
            sound_for_unit(ctx, slot, 0x16, 0);
        } else {
            sound_for_unit(ctx, slot, 8, 0);
        }
    }
}
