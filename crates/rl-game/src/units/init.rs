//! The per-type initial values of a new unit's fields (P3-023). Roles of most fields are
//! *unverified*: the values are what `0x457350` writes, by unit type.

use crate::clan_tables::entry_field;
use crate::layout::units::{
    SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, SELECTION_VALUE, UNITS_PTR, Unit, UnitStats, unit,
};
use crate::port::{Ctx, Mem, port};
use crate::units::ops::kind_code;
use crate::units::state::Place;

// The columns of [`TYPE_FIELDS`].
const TURN_DELAY: Place = Unit::turn_delay_addr;
const SPEED: Place = Unit::speed_addr;
const FRAME_DELAY: Place = Unit::frame_delay_addr;
const ATTACK_FRAME_DELAY: Place = Unit::attack_frame_delay_addr;
const FRAMES: Place = Unit::frames_addr;
const ATTACK_FRAMES: Place = Unit::attack_frames_addr;
const DEATH_FRAMES: Place = Unit::death_frames_addr;
const BYTE_9D: Place = Unit::byte_9d_addr;
const BYTE_AC: Place = Unit::byte_ac_addr;
const BYTE_AD: Place = Unit::byte_ad_addr;
const SHAKE: Place = Unit::shake_addr;
const FIRE_FRAME: Place = Unit::fire_frame_addr;
const RANGED: Place = Unit::ranged_addr;
const SHOT_KIND: Place = Unit::shot_kind_addr;
const RANGE: Place = Unit::range_addr;
const MODE: Place = Unit::mode_addr;
const BYTE_94: Place = Unit::byte_94_addr;
const BYTE_95: Place = Unit::byte_95_addr;
const BYTE_96: Place = Unit::byte_96_addr;
const FRAME: Place = Unit::frame_addr;

/// The bytes `0x457350` writes for each unit type 0-0x19: (field, value).
/// Type 4 also gets +0xda from its clan's table ([`init_fields`]).
#[rustfmt::skip]
const TYPE_FIELDS: [&[(Place, u8)]; 26] = [
    // type 0x0
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0x8), (ATTACK_FRAMES, 0xa), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (FIRE_FRAME, 0x6)],
    // type 0x1
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x8), (ATTACK_FRAMES, 0x4), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x19), (FIRE_FRAME, 0x1)],
    // type 0x2
    &[(TURN_DELAY, 0x1), (SPEED, 0x3), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x3), (FRAMES, 0x8), (ATTACK_FRAMES, 0xa), (DEATH_FRAMES, 0xa), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x1), (FIRE_FRAME, 0x7)],
    // type 0x3
    &[(TURN_DELAY, 0x1), (SPEED, 0x4), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x1a), (FIRE_FRAME, 0x4)],
    // type 0x4
    &[(TURN_DELAY, 0x1), (SPEED, 0x1), (FRAME_DELAY, 0x3), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0x8), (ATTACK_FRAMES, 0xa), (DEATH_FRAMES, 0xa), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (FIRE_FRAME, 0x5)],
    // type 0x5
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0)],
    // type 0x6
    &[(TURN_DELAY, 0x1), (SPEED, 0x3), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGE, 0x5)],
    // type 0x7
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0)],
    // type 0x8
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0xa), (ATTACK_FRAMES, 0xa), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x9), (FIRE_FRAME, 0x6)],
    // type 0x9
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0)],
    // type 0xa
    &[(TURN_DELAY, 0x1), (SPEED, 0x3), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0)],
    // type 0xb
    &[(TURN_DELAY, 0x1), (SPEED, 0x8), (FRAME_DELAY, 0x1), (ATTACK_FRAME_DELAY, 0x1), (FRAMES, 0x3), (ATTACK_FRAMES, 0x3), (BYTE_9D, 0x64), (BYTE_AC, 0x2), (BYTE_AD, 0xa), (SHAKE, 0x3), (RANGED, 0x1), (SHOT_KIND, 0x1b), (FIRE_FRAME, 0x1)],
    // type 0xc
    &[(TURN_DELAY, 0x2), (SPEED, 0x3), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x3), (ATTACK_FRAMES, 0x8), (BYTE_9D, 0x64), (BYTE_AC, 0xf), (BYTE_AD, 0x14), (SHAKE, 0x2), (RANGED, 0x1), (SHOT_KIND, 0x16), (FIRE_FRAME, 0x0)],
    // type 0xd
    &[(TURN_DELAY, 0x3), (SPEED, 0x3), (FRAME_DELAY, 0x3), (ATTACK_FRAME_DELAY, 0x0), (FRAMES, 0x3), (ATTACK_FRAMES, 0x8), (BYTE_9D, 0x64), (BYTE_AC, 0x6), (BYTE_AD, 0xa), (SHAKE, 0x3)],
    // type 0xe
    &[(TURN_DELAY, 0x4), (SPEED, 0x3), (FRAME_DELAY, 0x3), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x3), (ATTACK_FRAMES, 0x2), (BYTE_9D, 0x64), (BYTE_AC, 0x0), (BYTE_AD, 0x3), (SHAKE, 0x2)],
    // type 0xf
    &[(TURN_DELAY, 0x3), (SPEED, 0x4), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0x3), (ATTACK_FRAMES, 0x1), (BYTE_9D, 0x64), (BYTE_AC, 0x0), (BYTE_AD, 0x3), (SHAKE, 0x2), (RANGED, 0x1), (SHOT_KIND, 0x1), (FIRE_FRAME, 0x0)],
    // type 0x10
    &[(TURN_DELAY, 0x2), (SPEED, 0x8), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (BYTE_9D, 0x30), (BYTE_AC, 0xa), (BYTE_AD, 0x8), (SHAKE, 0x0), (MODE, 0x32)],
    // type 0x11
    &[(TURN_DELAY, 0x2), (SPEED, 0x1), (FRAME_DELAY, 0x4), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x3), (ATTACK_FRAMES, 0x4), (BYTE_9D, 0x64), (BYTE_AC, 0x6), (BYTE_AD, 0xa), (SHAKE, 0x0), (MODE, 0x32), (BYTE_94, 0x0), (BYTE_95, 0x1), (BYTE_96, 0x0), (FRAME, 0x0)],
    // type 0x12
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x1), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0xa), (ATTACK_FRAMES, 0x4), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x11), (FIRE_FRAME, 0x2)],
    // type 0x13
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x1), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0xf), (ATTACK_FRAMES, 0xf), (DEATH_FRAMES, 0xf), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x0)],
    // type 0x14
    &[(TURN_DELAY, 0x1), (SPEED, 0x4), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x0)],
    // type 0x15
    &[(TURN_DELAY, 0x1), (SPEED, 0x8), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x18), (FIRE_FRAME, 0x6)],
    // type 0x16
    &[(TURN_DELAY, 0x1), (SPEED, 0x4), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x17), (FIRE_FRAME, 0x6)],
    // type 0x17
    &[(TURN_DELAY, 0x1), (SPEED, 0x2), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x2), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x17), (FIRE_FRAME, 0x5)],
    // type 0x18
    &[(TURN_DELAY, 0x3), (SPEED, 0x1), (FRAME_DELAY, 0x3), (ATTACK_FRAME_DELAY, 0x3), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x0)],
    // type 0x19
    &[(TURN_DELAY, 0x1), (SPEED, 0x4), (FRAME_DELAY, 0x2), (ATTACK_FRAME_DELAY, 0x4), (FRAMES, 0x8), (ATTACK_FRAMES, 0x8), (DEATH_FRAMES, 0x8), (BYTE_9D, 0xff), (BYTE_AC, 0x3), (BYTE_AD, 0x3), (SHAKE, 0x0), (RANGED, 0x1), (SHOT_KIND, 0x1a), (FIRE_FRAME, 0x1)],
];

/// Guest `0x457350`: sets the per-type fields of unit `slot`: +0xbc to `0xff`, +0xdb to 8, +0xda
/// to 1, +0xf9 to 0 and the word at +0x102 to the low byte of the type's
/// [`UnitStats::reload`], then the bytes of [`TYPE_FIELDS`]. A type 4 unit's +0xda becomes 10
/// more than field 0xc of its clan's table entry for the type ([`entry_field`]).
#[port(0x457350, frame = 0xc, abi = "eax=slot:u16", check = 0xc7b6_c2f2, clobbers = "eax, eflags")]
pub fn init_fields(ctx: &mut Ctx, slot: u16) {
    let u = unit(ctx, slot as u32);
    let kind = u.kind(ctx);
    u.set_filter_byte(ctx, 0xff);
    u.set_death_frames(ctx, 8);
    u.set_byte_da(ctx, 1);
    u.set_sound_flag(ctx, 0);
    let reload = UnitStats::at(kind as u32).reload_low(ctx);
    u.set_reload_ticks(ctx, reload as u16);
    let Some(fields) = TYPE_FIELDS.get(kind as usize) else {
        return;
    };
    for &(place, v) in *fields {
        ctx.wr8(place(u), v);
    }
    if kind == 4 {
        let owner = u.owner(ctx);
        let v = entry_field(ctx, owner, 0xc, kind, u.addr) as u8;
        u.set_byte_da(ctx, v.wrapping_add(10));
    }
}

/// Clears the selection when `slot` is the selected unit.
fn deselect(ctx: &mut Ctx, slot: u16) {
    if slot == SELECTED_UNIT.get(ctx) {
        SELECTION_FLAG_A.set(ctx, 0);
        SELECTION_FLAG_B.set(ctx, 0);
        SELECTION_VALUE.set(ctx, 0);
        SELECTED_UNIT.set(ctx, 0xffff);
    }
}

/// The bytes and words [`init_unit`] clears or sets before the type fields: (field, value,
/// width in bytes).
#[rustfmt::skip]
const RESET_FIELDS: [(Place, u16, u8); 20] = [
    (Unit::work_tile_addr, 0xffff, 2),
    (Unit::mode_addr, 0, 1),
    (Unit::progress_addr, 0, 1),
    (Unit::byte_95_addr, 0, 1),
    (Unit::byte_96_addr, 0, 1),
    (Unit::turn_ticks_addr, 0, 1),
    (Unit::offset_x_addr, 0, 1),
    (Unit::offset_y_addr, 0, 1),
    (Unit::byte_b6_addr, 0, 1),
    (Unit::byte_aa_addr, 0, 1),
    (Unit::byte_9c_addr, 0x63, 1),
    (Unit::frame_addr, 0, 1),
    (Unit::frame_ticks_addr, 0, 1),
    (Unit::byte_9e_addr, 0, 1),
    (Unit::target_addr, 0xffff, 2),
    (Unit::word_8c_addr, 0, 2),
    (Unit::byte_8e_addr, 0, 1),
    // +0x90, +0x91 and +0x94 take the caller's BL (written apart).
    (Unit::order_state_addr, 0, 1),
    (Unit::counter_addr, 0, 1),
    (Unit::filter_byte_addr, 0, 1),
];

/// Guest `0x457b87`: makes unit `slot` a new unit of type `kind` on `tile` (also its +0x7c and
/// +0x7e copies), deselecting it. It clears its order fields, sets +0x90, +0x91 and +0x94 to
/// `b`, puts a busy unit (state not 0 or 4) back to idle, takes its radius and range bytes
/// from the type's stats, sets the type fields ([`init_fields`]) and clears its embedded list at
/// +0xa (30 words and 30 bytes), whose word at +2 becomes the type's [`kind_code`] plus field 1 of
/// the clan's table entry ([`entry_field`]). Returns the address of that list (in ECX).
#[port(
    0x457b87,
    frame = 0x14,
    abi = "eax=slot:u16, edx=tile:u16, ebx=b:u8, ecx=kind:u8 -> ecx",
    check = 0x126a_8c58,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn init_unit(ctx: &mut Ctx, slot: u16, tile: u16, b: u8, kind: u8) -> u32 {
    let rec = unit(ctx, slot as u32);
    rec.set_tile(ctx, tile);
    rec.set_next_tile(ctx, tile);
    let rec2 = unit(ctx, slot as u32);
    rec2.set_goal(ctx, tile);
    deselect(ctx, slot);
    rec2.set_order_state(ctx, 0);
    for &(place, v, width) in &RESET_FIELDS[..17] {
        let at = place(rec);
        if width == 2 { ctx.wr16(at, v) } else { ctx.wr8(at, v as u8) }
    }
    rec.set_facing_want(ctx, b);
    rec.set_facing(ctx, b);
    rec.set_byte_94(ctx, b);
    rec.set_kind(ctx, kind);
    for &(place, v, _) in &RESET_FIELDS[17..] {
        ctx.wr8(place(rec), v as u8);
    }
    rec.set_list_flag(ctx, 0);
    let state = unit(ctx, slot as u32).state(ctx);
    if state != 0 && state != 4 {
        let r = unit(ctx, slot as u32);
        r.set_state(ctx, 7);
        deselect(ctx, slot);
    }
    let stats = UnitStats::at(kind as u32);
    rec.set_rations(ctx, 4);
    rec.set_hunger(ctx, 0);
    let radius = stats.radius_low(ctx);
    rec.set_range(ctx, radius);
    let range = stats.range_sq_low(ctx);
    rec.set_full_rations(ctx, 4);
    rec.set_byte_6(ctx, 4);
    rec.set_word_c2(ctx, 0);
    rec.set_ranged(ctx, 0);
    rec.set_reach_sq(ctx, range);
    init_fields(ctx, slot);
    let code = kind_code(ctx, kind);
    let (owner, kind2) = (rec.owner(ctx), rec.kind(ctx));
    let value = code.wrapping_add(entry_field(ctx, owner, 1, kind2, slot as u32));
    let list = unit(ctx, slot as u32).load();
    list.set_count(ctx, 0);
    list.set_word_4(ctx, 0);
    list.set_slots(ctx, 0);
    list.set_len(ctx, 0);
    for i in 0..0x1e {
        list.set_values(ctx, i, 0);
        list.set_kinds(ctx, i, 0);
    }
    list.set_slots(ctx, value as u16);
    list.addr
}

/// The unit table's capacity searched by [`spawn`].
const SPAWN_SLOTS: u32 = 0x320;
/// The owner [`spawn`] gives the unit types 0xb-0xf: no clan.
const NO_OWNER: u8 = 0xc8;

/// Guest `0x457e6c`: a new unit of type `kind` on `tile` in the first free slot (state 0) of
/// the 0x320, owned by `owner` (by nobody, 0xc8, for types 0xb-0xf), made by [`init_unit`]
/// with `b`, then idle (state 7) with its orders, targets and list cleared, its word at +4
/// copied from +0x76, its frame set ([`init_frame`](crate::units::ops::init_frame)) and its
/// byte at +0xda from field 12 of its clan entry plus 10 (type 4) or 0 (types 0xe and 0x10).
/// Returns the slot, or 0xffff when the table is full.
#[port(
    0x457e6c,
    abi = "eax=tile:u32, edx=b:u8, ebx=kind:u8, ecx=owner:u8 -> eax",
    check = 0xca89_2d25,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn spawn(ctx: &mut Ctx, tile: u32, b: u8, kind: u8, owner: u8) -> u32 {
    // Two saved registers and the frame: the tile at +0, `b` at +4.
    ctx.with_stack(0x10, |ctx, esp| {
        ctx.wr32(esp, tile);
        ctx.wr8(esp + 4, b);
        let table = UNITS_PTR.get(ctx);
        let mut slot: u32 = 0;
        while slot < SPAWN_SLOTS && Unit::from_addr(table).offset(slot as i32).state(ctx) != 0 {
            slot += 1;
        }
        if slot == SPAWN_SLOTS {
            return 0xffff;
        }
        let rec = unit(ctx, slot);
        crate::projectiles::forget_shooter(ctx, slot as u16);
        let ownerless = (0xb..=0xf).contains(&kind);
        rec.set_owner(ctx, if ownerless { NO_OWNER } else { owner });
        init_unit(ctx, slot as u16, tile as u16, b, kind);
        rec.set_flags_dc(ctx, 0);
        rec.set_state(ctx, 7);
        rec.set_health(ctx, 0x64);
        rec.set_on_map(ctx, 0);
        rec.set_hunger(ctx, 0);
        rec.set_order_target(ctx, 0xffff);
        rec.set_site_kind(ctx, 0xff);
        rec.set_filter_byte(ctx, 0xff);
        rec.set_list_flag(ctx, 0);
        rec.set_rank_value(ctx, 0);
        rec.set_sound(ctx, 0xffff_ffff);
        rec.set_squad(ctx, 0xffff_ffff);
        rec.set_sight_bonus(ctx, 0);
        rec.set_armour_bonus(ctx, 0);
        rec.set_damage_bonus(ctx, 0);
        rec.set_hunger_bonus(ctx, 0);
        rec.set_attack_tick(ctx, 0);
        let w = rec.full_rations(ctx);
        rec.set_byte_94(ctx, 1);
        rec.set_rations(ctx, w);
        let mut i: u16 = 0;
        while i < rec.list_slots(ctx) {
            rec.set_load_kinds(ctx, i as u32, 0);
            rec.set_load_values(ctx, i as u32, 0);
            i = i.wrapping_add(1);
        }
        crate::units::ops::init_frame(ctx, slot as u16);
        let r = unit(ctx, slot);
        if r.kind(ctx) == 4 {
            let v = entry_field(ctx, r.owner(ctx), 0xc, 4, 0) as u8;
            unit(ctx, slot).set_byte_da(ctx, v.wrapping_add(0xa));
        }
        let k = unit(ctx, slot).kind(ctx);
        if k == 0x10 || k == 0xe {
            unit(ctx, slot).set_byte_da(ctx, 0);
        }
        slot
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::units::{MemberList, UNITS_PTR};
    use crate::port::testing::FlatBackend;

    #[test]
    fn fields_by_type() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, 0x64_0000);
        UnitStats::at(6).set_reload(&mut ctx, 0x1234);
        unit(&ctx, 1).set_kind(&mut ctx, 6);
        init_fields(&mut ctx, 1);
        let r = unit(&ctx, 1);
        assert_eq!((r.filter_byte(&ctx), r.reload_ticks(&ctx), r.range(&ctx), r.speed(&ctx)), (0xff, 0x34, 5, 3));
        unit(&ctx, 2).set_kind(&mut ctx, 0x30);
        init_fields(&mut ctx, 2);
        let r = unit(&ctx, 2);
        assert_eq!((r.byte_da(&ctx), r.turn_delay(&ctx)), (1, 0));
        // Type 4 of clan 4 (no table): field 0xc reads 0, so +0xda is 10.
        unit(&ctx, 3).set_kind(&mut ctx, 4);
        unit(&ctx, 3).set_owner(&mut ctx, 4);
        init_fields(&mut ctx, 3);
        let r = unit(&ctx, 3);
        assert_eq!((r.byte_da(&ctx), r.fire_frame(&ctx)), (10, 5));
    }

    #[test]
    fn a_new_unit() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, 0x64_0000);
        SELECTED_UNIT.set(&mut ctx, 2);
        SELECTION_VALUE.set(&mut ctx, 0x1234);
        UnitStats::at(0xc).set_radius_low(&mut ctx, 3);
        UnitStats::at(0xc).set_range_sq_low(&mut ctx, 9);
        let u = unit(&ctx, 2);
        u.set_state(&mut ctx, 0x11);
        u.set_owner(&mut ctx, 4);
        u.set_load_values(&mut ctx, 0, 0x5555);
        let list = MemberList::from_addr(init_unit(&mut ctx, 2, 0x0a0b, 0x77, 0xc));
        assert_eq!(list, u.load());
        assert_eq!((u.tile(&ctx), u.goal(&ctx), u.state(&ctx), u.kind(&ctx)), (0x0a0b, 0x0a0b, 7, 0xc));
        assert_eq!((SELECTED_UNIT.get(&ctx), SELECTION_VALUE.get(&ctx)), (0xffff, 0));
        assert_eq!((u.byte_94(&ctx), u.byte_9c(&ctx), u.work_tile(&ctx)), (0x77, 0x63, 0xffff));
        assert_eq!((u.range(&ctx), u.reach_sq(&ctx), u.turn_delay(&ctx)), (3, 9, 2));
        // Clan 4 has no table entry: the list word is the kind code alone.
        assert_eq!((list.slots(&ctx), list.values(&ctx, 0)), (2, 0));
        // An idle unit keeps its state.
        unit(&ctx, 3).set_state(&mut ctx, 4);
        init_unit(&mut ctx, 3, 1, 0, 0);
        assert_eq!(unit(&ctx, 3).state(&ctx), 4);
    }

    #[test]
    fn spawn_takes_the_first_free_slot() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, 0x64_0000);
        for slot in 0..3 {
            unit(&ctx, slot).set_state(&mut ctx, 7);
        }
        // Type 0xd: nobody's; its word at +4 is copied from +0x76 (4 after init_unit).
        assert_eq!(spawn(&mut ctx, 0x0405, 0x33, 0xd, 2), 3);
        let u = unit(&ctx, 3);
        assert_eq!((u.owner(&ctx), u.state(&ctx), u.tile(&ctx)), (NO_OWNER, 7, 0x0405));
        assert_eq!((ctx.rd16(u.addr + 4), u.byte_94(&ctx), u.health(&ctx)), (4, 1, 0x64));
        assert_eq!((u.sound(&ctx), u.order_target(&ctx)), (0xffff_ffff, 0xffff));
        // Type 4 of clan 1: +0xda is field 12 of its entry plus 10; type 0xe clears it.
        assert_eq!(spawn(&mut ctx, 0x0406, 0, 4, 1), 4);
        assert_eq!((unit(&ctx, 4).owner(&ctx), unit(&ctx, 4).byte_da(&ctx)), (1, 10));
        assert_eq!(spawn(&mut ctx, 0x0407, 0, 0xe, 1), 5);
        assert_eq!(unit(&ctx, 5).byte_da(&ctx), 0);
        // A full table.
        for slot in 0..SPAWN_SLOTS {
            unit(&ctx, slot).set_state(&mut ctx, 7);
        }
        assert_eq!(spawn(&mut ctx, 0x0408, 0, 0, 0), 0xffff);
    }
}
