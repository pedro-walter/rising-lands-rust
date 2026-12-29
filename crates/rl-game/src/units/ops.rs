//! Small operations on unit records (P3-004). Offsets that no note names are given as plain
//! numbers; the roles are inferred from the callers where the docs say nothing.

use crate::diplomacy;
use crate::groups::List;
use crate::layout::map::{VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::units::{
    GROUP_TABLE, KIND_PAIR_FLAGS, LIST_OWNER, MemberList, SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B,
    SELECTION_VALUE, UNITS_PTR, Unit, unit,
};
use crate::port::{Ctx, Mem, port};
use crate::units::state::{Place, place};

/// The address of the record of unit `slot` (slots are not range-checked).
fn rec(ctx: &Ctx, slot: u16) -> Unit {
    unit(ctx, slot as u32)
}

/// How a unit type occupies tiles: types 3, 0xb-0x10 and 0x19 count the tiles next to their
/// position too ([`Cover::Extended`]); types 0-0x18 otherwise one tile; types above 0x19 match
/// anything.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Cover {
    Single,
    Extended,
    Always,
}

fn cover(kind: u8) -> Cover {
    match kind {
        3 | 0xb..=0x10 | 0x19 => Cover::Extended,
        0..=0x18 => Cover::Single,
        _ => Cover::Always,
    }
}

/// Whether `pos` is one of the three tiles `t - 1`, `t - 0x101` and `t - 0x100`.
fn near(t: u16, pos: u16) -> bool {
    let (t, p) = (t as u32, pos as u32);
    t.wrapping_sub(1) == p || t.wrapping_sub(0x101) == p || t.wrapping_sub(0x100) == p
}

/// Guest `0x44244d`: sets the entry `[a][b]` of the 26 by 26 byte table at [`KIND_PAIR_FLAGS`] to 1.
#[port(0x44244d, abi = "eax=a:u8, edx=b:u8", check = 0x1758_9085, clobbers = "eax, edx, eflags")]
pub fn set_pair_flag(ctx: &mut Ctx, a: u8, b: u8) {
    ctx.wr8(KIND_PAIR_FLAGS + a as u32 * 26 + b as u32, 1);
}

/// Guest `0x44246e`: whether unit `slot` is on tile `pos` for a query of `mode` (modes 1 and 2
/// filter units by their byte at +0xab; units in state 0xe never match). Types 3, 0xb-0x10 and
/// 0x19 also match the three tiles next to either of their two positions. The result keeps the
/// record address, or `pos` once the neighbours were tried, above AL.
#[port(
    0x44246e,
    abi = "eax=slot:u16, edx=pos:u16, ebx=mode:u8 -> eax",
    check = 0x933b_6d42,
    clobbers = "edx, ebx, eflags"
)]
pub fn covers_tile(ctx: &mut Ctx, slot: u16, pos: u16, mode: u8) -> u32 {
    let r = rec(ctx, slot);
    let (tile, tile2, flag) = (r.tile(ctx), r.next_tile(ctx), r.mode(ctx));
    if (flag != 0 && mode == 1) || (flag == 0 && mode == 2) || r.state(ctx) == 0xe {
        return r.address(ctx) & !0xff;
    }
    let base = r.address(ctx) & !0xff;
    match cover(r.kind(ctx)) {
        Cover::Always => base | 1,
        Cover::Single => base | (tile == pos || tile2 == pos) as u32,
        Cover::Extended if tile == pos => base | 1,
        Cover::Extended => (pos as u32 & !0xff) | (near(tile, pos) || tile2 == pos || near(tile2, pos)) as u32,
    }
}

/// Guest `0x446693`: searches the units in a state other than 0 and 4 whose byte at +0x72 is set
/// for one that [`covers_tile`] `pos` (query mode 2 for units whose byte at +0xab is set, else
/// 1). Type 0x10 counts only with +0xab equal to 0x32. Returns the first such unit whose +0xab
/// is set, else the last one found, else 0xffff.
#[port(0x446693, frame = 0x18, abi = "eax=pos:u16 -> eax", check = 0x8056_7088, clobbers = "eflags")]
pub fn unit_on_tile_any(ctx: &mut Ctx, pos: u16) -> u16 {
    let mut found = 0xffffu16;
    for slot in 0..0x320u16 {
        if !active_state(ctx, slot) || rec(ctx, slot).on_map(ctx) == 0 {
            continue;
        }
        let mode = (rec(ctx, slot).mode(ctx) != 0) as u8 + 1;
        if covers_tile(ctx, slot, pos, mode) as u8 == 0 {
            continue;
        }
        let r = rec(ctx, slot);
        if r.kind(ctx) == 0x10 && r.mode(ctx) != 0x32 {
            continue;
        }
        found = slot;
        if rec(ctx, slot).mode(ctx) != 0 {
            return slot;
        }
    }
    found
}

/// Guest `0x4467a1`: whether unit `slot` [`covers_tile_first`] (mode 1) one of the nine tiles
/// around `pos` that lie on the 256 by 256 map, row by row from the top left. AL is the result;
/// on a hit the bits above it are those of that call.
#[port(0x4467a1, frame = 0x28, abi = "eax=slot:u16, edx=pos:u16 -> eax", check = 0xb7cb_cbfe, clobbers = "edx, eflags")]
pub fn near_tile_reg(ctx: &mut Ctx, slot: u16, pos: u16) -> u32 {
    let (x, y) = ((pos % 0x100) as i32, (pos / 0x100) as i32);
    for dy in -1i32..=1 {
        if !(0..0x100).contains(&(y + dy)) {
            continue;
        }
        let mut at = pos.wrapping_sub(1).wrapping_add((dy * 0x100) as u16);
        for dx in -1i32..=1 {
            if (0..0x100).contains(&(x + dx)) {
                let r = covers_tile_first(ctx, slot, at, 1);
                if r as u8 != 0 {
                    return (r & !0xff) | 1;
                }
            }
            at = at.wrapping_add(1);
        }
    }
    0
}

/// Guest `0x4468e4`: whether unit `other` [`covers_tile`] one of the tiles of the footprint of unit
/// `slot` grown by one tile on every side (query mode 2 when `other`'s byte at +0xab is set, else
/// 1). The footprint is 2 by 2 for types 3, 0xb-0x10 and 0x19 and 1 by 1 for the other types up
/// to 0x19; above that the original reads its size from uninitialised stack words, and so does
/// this. Units whose byte at +0x86 or +0x87 is set never match. Tiles off the right or bottom of
/// the map are skipped; at the left or top edge the area is one tile shorter. AL is the result.
#[port(
    0x4468e4,
    frame = 0x28,
    abi = "eax=slot:u16, edx=other:u16 -> eax",
    check = 0x6a82_d0f6,
    clobbers = "edx, eflags"
)]
pub fn touches_footprint_reg(ctx: &mut Ctx, slot: u16, other: u16) -> u32 {
    let r = rec(ctx, slot);
    if r.offset_x(ctx) != 0 || r.offset_y(ctx) != 0 {
        return r.address(ctx) & !0xff;
    }
    // The original's frame: four pushes and 0x18 bytes of locals below the return address.
    let frame = ctx.sp().wrapping_sub(0x28);
    let tile = r.tile(ctx);
    let (mut h, mut w) = match r.kind(ctx) {
        3 | 0xb..=0x10 | 0x19 => (2u16, 2u16),
        0..=0x18 => (1, 1),
        _ => (ctx.rd16(frame), ctx.rd16(frame + 0xc)),
    };
    let mut at = tile.wrapping_sub(h.wrapping_sub(1).wrapping_mul(0x100).wrapping_add(w).wrapping_sub(1));
    if at % 0x100 == 0 {
        w = w.wrapping_sub(1);
    } else {
        at = at.wrapping_sub(1);
    }
    if at / 0x100 == 0 {
        h = h.wrapping_sub(1);
    } else {
        at = at.wrapping_sub(0x100);
    }
    let (x0, y0) = ((at % 0x100) as u32, (at / 0x100) as u32);
    let mode = (rec(ctx, other).mode(ctx) != 0) as u8 + 1;
    let mut row = 0u16;
    while (row as u32) < h as u32 + 2 {
        if row as u32 + y0 < 0x100 {
            let mut col = 0u16;
            while (col as u32) < w as u32 + 2 {
                if col as u32 + x0 < 0x100 {
                    let c = covers_tile(ctx, other, at, mode);
                    if c as u8 != 0 {
                        return (c & !0xff) | 1;
                    }
                }
                at = at.wrapping_add(1);
                col = col.wrapping_add(1);
            }
        }
        at = at.wrapping_add(0x100u16.wrapping_sub(w).wrapping_sub(2));
        row = row.wrapping_add(1);
    }
    row as u32 & 0xff00
}

/// Guest `0x4465df`: searches the units other than `skip` in a state other than 0 and 4 whose
/// byte at +0x72 is set for one that [`covers_tile`] `pos` (query mode 1, or 2 when `flag` is
/// set). Returns the first such unit whose byte at +0xab is set, else the last one found, else
/// 0xffff.
#[port(
    0x4465df,
    frame = 0x18,
    abi = "eax=pos:u16, edx=skip:u16, ebx=flag:u8 -> eax",
    check = 0x6d26_be4e,
    clobbers = "edx, ebx, eflags"
)]
pub fn unit_on_tile(ctx: &mut Ctx, pos: u16, skip: u16, flag: u8) -> u16 {
    let mode = (flag != 0) as u8 + 1;
    let mut found = 0xffffu16;
    for slot in 0..0x320u16 {
        if slot == skip || !active_state(ctx, slot) || rec(ctx, slot).on_map(ctx) == 0 {
            continue;
        }
        if covers_tile(ctx, slot, pos, mode) as u8 == 0 {
            continue;
        }
        found = slot;
        if rec(ctx, slot).mode(ctx) != 0 {
            return slot;
        }
    }
    found
}

/// Guest `0x442586`: like [`covers_tile`], but only the first tile counts, and mode 1 filters
/// units whose byte at +0xab is 0x32 rather than non-zero.
#[port(
    0x442586,
    abi = "eax=slot:u16, edx=pos:u16, ebx=mode:u8 -> eax",
    check = 0xa764_cb43,
    clobbers = "edx, ebx, eflags"
)]
pub fn covers_tile_first(ctx: &mut Ctx, slot: u16, pos: u16, mode: u8) -> u32 {
    let r = rec(ctx, slot);
    let (tile, flag) = (r.tile(ctx), r.mode(ctx));
    if (flag == 0x32 && mode == 1) || (flag == 0 && mode == 2) || r.state(ctx) == 0xe {
        return r.address(ctx) & !0xff;
    }
    let base = r.address(ctx) & !0xff;
    match cover(r.kind(ctx)) {
        Cover::Always => base | 1,
        Cover::Single => base | (tile == pos) as u32,
        Cover::Extended if tile == pos => base | 1,
        Cover::Extended => (pos as u32 & !0xff) | near(tile, pos) as u32,
    }
}

/// Guest `0x442c34`: whether a unit type is one of 0-10 or 0x19 (1 or 0); for types above 0x19
/// EAX comes back with AL cleared. Rust callers use [`is_type_a`].
#[port(0x442c34, abi = "eax=kind:u32 -> eax", check = 0xeeaa_2609, clobbers = "eflags")]
pub fn is_type_a_reg(_ctx: &mut Ctx, kind: u32) -> u32 {
    if kind as u8 > 0x19 {
        return kind & !0xff;
    }
    matches!(kind as u8, 0..=10 | 0x19) as u32
}

/// Whether unit type `kind` is one of 0-10 or 0x19 ([`is_type_a_reg`]).
pub fn is_type_a(ctx: &mut Ctx, kind: u8) -> bool {
    is_type_a_reg(ctx, kind as u32) & 0xff != 0
}

/// Guest `0x443108`: sets the owner of unit `slot`; for types 0xb-0x11 also of every unit
/// listed (entries of kind 1) in the member list that starts at +0xa of its record.
#[port(0x443108, abi = "eax=slot:u16, edx=owner:u8", check = 0x0a5b_2a66, clobbers = "eax, edx, eflags")]
pub fn set_owner(ctx: &mut Ctx, slot: u16, owner: u8) {
    let r = rec(ctx, slot);
    if (0xb..=0x11).contains(&r.kind(ctx)) {
        let n = r.load_len(ctx);
        let mut i = 0u32;
        while (i as u16) < n {
            let idx = i & 0xffff;
            if r.load_kinds(ctx, idx) == 1 {
                let member = r.load_values(ctx, idx);
                let m = rec(ctx, member);
                m.set_owner(ctx, owner);
            }
            i += 1;
        }
    }
    r.set_owner(ctx, owner);
}

/// Clears the selection state if `slot` is the selected unit.
pub(crate) fn deselect_if_selected(ctx: &mut Ctx, slot: u16) {
    if slot == SELECTED_UNIT.get(ctx) {
        SELECTION_FLAG_A.set(ctx, 0);
        SELECTION_FLAG_B.set(ctx, 0);
        SELECTED_UNIT.set(ctx, 0xffff);
        SELECTION_VALUE.set(ctx, 0);
    }
}

/// Sets +0x7e of `slot` to `tile`, deselects the unit if selected and clears the byte at +0x88
/// (the tail shared by `0x443203`, `0x444e7f` and the retired fragment `0x443222`).
pub(crate) fn set_tile_7e_and_deselect(ctx: &mut Ctx, slot: u16, tile: u16) {
    let r = rec(ctx, slot);
    r.set_goal(ctx, tile);
    deselect_if_selected(ctx, slot);
    r.set_order_state(ctx, 0);
}

/// Guest `0x443203`: sets the third tile copy ([`Unit::goal`]) of unit `slot`, deselects the
/// unit and clears its byte at +0x88.
#[port(0x443203, abi = "eax=slot:u16, edx=tile:u16", check = 0xec4a_58bc, clobbers = "eax, edx, eflags")]
pub fn set_tile_7e(ctx: &mut Ctx, slot: u16, tile: u16) {
    set_tile_7e_and_deselect(ctx, slot, tile);
}

/// Guest `0x444e7f`: puts unit `slot` into state 0x12 aimed at `tile` (+0xb2, then as
/// [`set_tile_7e`]), clearing +0x89.
#[port(0x444e7f, abi = "eax=slot:u16, edx=tile:u16", check = 0xec4a_58bc, clobbers = "eax, edx, eflags")]
pub fn start_state_12(ctx: &mut Ctx, slot: u16, tile: u16) {
    let r = rec(ctx, slot);
    r.set_state(ctx, 0x12);
    r.set_phase(ctx, 0);
    r.set_work_tile(ctx, tile);
    set_tile_7e_and_deselect(ctx, slot, tile);
}

/// Guest `0x44357c`: puts unit `slot` back into state 2: resets its animation bytes (+0xa9, +0xa4)
/// unless its byte at +0x86 or +0x87 is set or it is of type 0x10; a type 0xd unit with a
/// building at +0xc0 stops that building's training and clears its flag at +0x75 when
/// [`crate::buildings::charged_at_0xf`] says so. Then copies +0x7c into +0x7e, deselects the
/// unit, clears +0x88 and +0x82 and sets +0xb2 to 0xffff.
#[port(0x44357c, abi = "eax=slot:u16", check = 0x5525_3b4e, clobbers = "eax, eflags")]
pub fn reset_to_state_2(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if r.offset_x(ctx) == 0 && r.offset_y(ctx) == 0 && r.kind(ctx) != 0x10 {
        r.set_frame_ticks(ctx, 0);
        r.set_frame(ctx, 0);
    }
    if r.kind(ctx) == 0xd && r.order_target(ctx) != 0xffff {
        crate::buildings::stop_training(ctx, r.order_target(ctx));
        let b = r.order_target(ctx);
        if crate::buildings::charged_at_0xf(ctx, b) as u8 != 0 {
            crate::buildings::set_flag_75(ctx, r.order_target(ctx), 0);
        }
    }
    let tile = r.next_tile(ctx);
    set_tile_7e_and_deselect(ctx, slot, tile);
    r.set_dest_mode(ctx, 0);
    r.set_work_tile(ctx, 0xffff);
    r.set_state(ctx, 2);
}

/// Guest `0x444dee`: puts unit `slot` into state 0x14 bound for building `building`: clears +0x89,
/// aims it at the building's occupied centre ([`crate::buildings::area::occupied_centre`], +0xb2
/// and +0x7e), stores the building at +0xc0, deselects the unit and clears +0x88.
#[port(
    0x444dee,
    frame = 0xc,
    abi = "eax=slot:u16, edx=building:u16",
    check = 0x8504_ef6e,
    clobbers = "eax, edx, eflags"
)]
pub fn start_state_14(ctx: &mut Ctx, slot: u16, building: u16) {
    let r = rec(ctx, slot);
    r.set_state(ctx, 0x14);
    r.set_phase(ctx, 0);
    let c = crate::buildings::area::occupied_centre(ctx, building) as u16;
    r.set_work_tile(ctx, c);
    r.set_order_target(ctx, building);
    set_tile_7e_and_deselect(ctx, slot, c);
}

/// Guest `0x4456c9`: sends unit `slot` to steal `kind` from building `building`
/// (`docs/re/THIEF.md`): an active unit goes into state 0x17 and is deselected; then +0xc4 (a
/// word) takes `kind`, +0xc0 the building, +0x7e the building's occupied centre
/// ([`crate::buildings::area::occupied_centre`]), the unit is deselected and +0x88 cleared.
#[port(
    0x4456c9,
    frame = 0x10,
    abi = "eax=slot:u16, ebx=building:u16, ecx=kind:u8",
    check = 0xec4c_20a4,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn start_theft(ctx: &mut Ctx, slot: u16, building: u16, kind: u8) {
    let r = rec(ctx, slot);
    if active_state(ctx, slot) {
        r.set_state(ctx, 0x17);
        deselect_if_selected(ctx, slot);
    }
    r.set_waypoints(ctx, 0, kind as u16);
    r.set_order_target(ctx, building);
    let c = crate::buildings::area::occupied_centre(ctx, building) as u16;
    set_tile_7e_and_deselect(ctx, slot, c);
}

/// Guest `0x440c5d`: a loudness for unit `slot` from its squared distance to the centre of the
/// view: 0x100 up to 0x91, 0xb4 up to 0x12c, 0x64 below 0x258, else 0; halved unless the unit is
/// on a list for [`LIST_OWNER`] ([`crate::lists::unit_on_list_reg`]).
#[port(0x440c5d, frame = 0x18, abi = "eax=slot:u16 -> eax", check = 0x0c62_7af7, clobbers = "eflags")]
pub fn view_loudness(ctx: &mut Ctx, slot: u16) -> u32 {
    let tile = rec(ctx, slot).tile(ctx);
    let (x, y) = (tile % 0x100, tile / 0x100);
    let cx = (VIEW_W.get(ctx) / 2) as u32 + VIEW_X.get(ctx) as u32;
    let cy = (VIEW_H.get(ctx) / 2) as u32 + VIEW_Y.get(ctx) as u32;
    let d = crate::misc::util::dist_sq(ctx, cx as u16, cy as u16, x, y) as i32;
    let mut v = if d <= 0x91 {
        0x100
    } else if d <= 0x12c {
        0xb4
    } else if d < 0x258 {
        0x64
    } else {
        0
    };
    let owner = LIST_OWNER.get(ctx);
    if crate::lists::unit_on_list_reg(ctx, owner, slot) as u8 == 0 {
        v /= 2;
    }
    v
}

/// Guest `0x445b10`: sends unit `slot` into building `building`, by building type:
/// * type 8 (unless the unit is of type 9) and type 0xe for unit types 0xb-0x11 when the
///   building's state is not 4: aims the unit at the building's tile for it
///   ([`crate::buildings::area::tile_sprite`], +0xb2 and +0x7e); next state 0x15 for type 8,
///   0xd for type 0xe;
/// * type 0x12 for a unit of type 0x10: aims it one past the building's occupied centre (+0xb2
///   and +0x7e); next state 0xd;
/// * otherwise only +0x7e takes the occupied centre; next state 0xd.
///
/// Each time it deselects the unit, clears +0x88 and stores the building at +0xc0; an active unit
/// then takes the next state and is deselected again.
#[port(
    0x445b10,
    frame = 0x28,
    abi = "eax=slot:u16, edx=building:u16",
    check = 0xb7cb_cbfe,
    clobbers = "eax, edx, eflags"
)]
pub fn enter_building(ctx: &mut Ctx, slot: u16, building: u16) {
    let bk = crate::buildings::kind(ctx, building) as u8;
    let r = rec(ctx, slot);
    let aim_at_sprite = |ctx: &mut Ctx| {
        let t = crate::buildings::area::tile_sprite(ctx, building, slot) as u16;
        r.set_work_tile(ctx, t);
        t
    };
    let next = if bk == 8 && r.kind(ctx) != 9 {
        let t = aim_at_sprite(ctx);
        set_tile_7e_and_deselect(ctx, slot, t);
        0x15
    } else if bk == 0xe && (0xb..=0x11).contains(&r.kind(ctx)) && crate::buildings::state(ctx, building) as u8 != 4 {
        let t = aim_at_sprite(ctx);
        set_tile_7e_and_deselect(ctx, slot, t);
        0xd
    } else if bk == 0x12 && r.kind(ctx) == 0x10 {
        let c = crate::buildings::area::occupied_centre(ctx, building).wrapping_add(1) as u16;
        r.set_work_tile(ctx, c);
        set_tile_7e_and_deselect(ctx, slot, c);
        0xd
    } else {
        let c = crate::buildings::area::occupied_centre(ctx, building) as u16;
        set_tile_7e_and_deselect(ctx, slot, c);
        0xd
    };
    r.set_order_target(ctx, building);
    if active_state(ctx, slot) {
        r.set_state(ctx, next);
        deselect_if_selected(ctx, slot);
    }
}

/// Guest `0x445f2d`: puts unit `slot` into state 0xd aimed at unit `target`: copies the target's
/// tile into +0x7e, deselects the unit, clears +0x88, sets +0xc0 to 0xffff, the state to 0xd and
/// +0xb8 to `target`.
#[port(0x445f2d, abi = "eax=slot:u16, edx=target:u16", check = 0x22e4_6acb, clobbers = "eax, edx, eflags")]
pub fn start_state_13(ctx: &mut Ctx, slot: u16, target: u16) {
    let r = rec(ctx, slot);
    let t = rec(ctx, target);
    let tile = t.tile(ctx);
    r.set_goal(ctx, tile);
    deselect_if_selected(ctx, slot);
    r.set_order_state(ctx, 0);
    r.set_order_target(ctx, 0xffff);
    r.set_state(ctx, 0xd);
    r.set_target(ctx, target);
}

/// Guest `0x443688`: the byte at +0x98 of unit `slot`, with the table pointer above AL.
#[port(0x443688, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn byte_98(ctx: &mut Ctx, slot: u16) -> u32 {
    (UNITS_PTR.get(ctx) & !0xff) | rec(ctx, slot).speed(ctx) as u32
}

/// Guest `0x443dad`: whether unit `slot` is in a state other than 0 and 4 (1 or 0). Rust callers
/// use [`is_active`].
#[port(0x443dad, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn is_active_reg(ctx: &mut Ctx, slot: u16) -> u32 {
    !matches!(rec(ctx, slot).state(ctx), 0 | 4) as u32
}

/// Whether unit `slot` is in a state other than 0 and 4 ([`is_active_reg`]).
pub fn is_active(ctx: &mut Ctx, slot: u16) -> bool {
    is_active_reg(ctx, slot) != 0
}

/// The state test of [`is_active`] for the callers that make it inline (no call).
pub(crate) fn active_state(ctx: &mut Ctx, slot: u16) -> bool {
    !matches!(rec(ctx, slot).state(ctx), 0 | 4)
}

/// Guest `0x444dad`: sets +0x82 (byte), +0x80 (word) and +0x84 (word, from a byte) of unit `slot`.
#[port(
    0x444dad,
    abi = "eax=slot:u16, edx=a:u8, ebx=b:u16, ecx=c:u8",
    check = 0xdda3_7125,
    clobbers = "eax, edx, eflags"
)]
pub fn set_fields_80(ctx: &mut Ctx, slot: u16, a: u8, b: u16, c: u8) {
    let r = rec(ctx, slot);
    r.set_dest_mode(ctx, a);
    r.set_dest(ctx, b);
    r.set_action_arg(ctx, c as u16);
}

/// Whether a tile value `v` (`y << 8 | x`, or such a value less an offset, hence signed) lies in
/// the rectangle: remainder and quotient by 0x100 (truncating), compared as 16-bit values. The
/// upper row bound (the first stack argument) is read only if the other three bounds pass, as
/// the original does. Returns the quotient too.
fn in_rect(ctx: &mut Ctx, v: i32, x0: u16, x1: u16, y0: u16) -> (bool, i32) {
    let (rem, quot) = (v % 0x100, v / 0x100);
    let (rx, qy) = (rem as u16, quot as u16);
    let y1_at = ctx.sp().wrapping_add(4);
    (rx >= x0 && rx <= x1 && qy >= y0 && qy <= ctx.rd16(y1_at), quot)
}

/// Guest `0x4461f4`: whether unit `slot` (for types 3, 0xb-0x10 and 0x19: or its tile less 1,
/// 0x101 or 0x100) is inside the rectangle `x0..=x1` by `y0..=y1` (`y1` is the stack argument).
/// AL is the result; above it sits the last quotient (for types above 0x19: `slot * 0x45`).
#[port(
    0x4461f4,
    abi = "eax=slot:u16, edx=x0:u16, ecx=x1:u16, ebx=y0:u16 -> eax",
    pop = 4,
    check = 0xe2cd_59b5,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn in_rect_reg(ctx: &mut Ctx, slot: u16, x0: u16, x1: u16, y0: u16) -> u32 {
    let r = rec(ctx, slot);
    let pos = r.tile(ctx) as i32;
    let ext = match cover(r.kind(ctx)) {
        Cover::Always => return (slot as u32 * 0x45) & !0xff,
        Cover::Extended => true,
        Cover::Single => false,
    };
    let mut hit = false;
    if ext {
        for v in [pos, pos - 1, pos - 0x101] {
            hit |= in_rect(ctx, v, x0, x1, y0).0;
        }
    }
    let (h, quot) = in_rect(ctx, if ext { pos - 0x100 } else { pos }, x0, x1, y0);
    ((quot as u32) & !0xff) | (hit | h) as u32
}

/// Guest `0x446b0c`: whether tile `tile` lies within one tile of unit `slot` (the 3 by 3 tiles
/// around it, or 4 by 4 for types 3, 0xb-0x10 and 0x19); 0 when its byte at +0x86 or +0x87 is
/// not zero. AL is the result; above it sit the
/// sign-extended byte tested, the row counter or the column counter.
#[port(0x446b0c, abi = "eax=slot:u16, edx=tile:u16 -> eax", check = 0xd278_e752, clobbers = "edx, eflags")]
pub fn footprint_contains(ctx: &mut Ctx, slot: u16, tile: u16) -> u32 {
    let r = rec(ctx, slot);
    let b86 = r.offset_x(ctx) as i8 as i32 as u32;
    if b86 != 0 {
        return b86 & !0xff;
    }
    let b87 = r.offset_y(ctx) as i8 as i32 as u32;
    if b87 != 0 {
        return b87 & !0xff;
    }
    let sp = ctx.sp();
    // Types above 0x19 leave the two sizes unset: the original reads stale stack words.
    let (mut w, mut h) = match cover(r.kind(ctx)) {
        Cover::Single => (1u32, 1u32),
        Cover::Extended => (2, 2),
        Cover::Always => (ctx.rd32(sp.wrapping_sub(0x20)), ctx.rd32(sp.wrapping_sub(0x24))),
    };
    let top_left = (h.wrapping_sub(1) << 8).wrapping_add(w).wrapping_sub(1);
    let mut bx = (r.tile(ctx) as u32).wrapping_sub(top_left) as u16;
    let cx = bx as u32;
    if cx.is_multiple_of(0x100) {
        w = w.wrapping_sub(1);
    } else {
        bx = bx.wrapping_sub(1);
    }
    if (cx / 0x100) as u16 == 0 {
        h = h.wrapping_sub(1);
    } else {
        bx = bx.wrapping_sub(0x100);
    }
    let (rem, quot) = (bx as u32 % 0x100, bx as u32 / 0x100);
    let row_step = 0x100u32.wrapping_sub(w).wrapping_sub(2) as u16;
    let mut row = 0u32;
    loop {
        let rows = (h as u16 as u32).wrapping_add(2);
        if (row & 0xffff) >= rows {
            return row & !0xff;
        }
        if (row & 0xffff) + quot < 0x100 {
            let mut col = 0u32;
            loop {
                let cols = (w as u16 as u32).wrapping_add(2);
                if (col & 0xffff) >= cols {
                    break;
                }
                if (col & 0xffff) + rem >= 0x100 {
                    bx = bx.wrapping_add(1);
                    col += 1;
                    continue;
                }
                if bx == tile {
                    return (col & !0xff) | 1;
                }
                bx = bx.wrapping_add(1);
                col += 1;
            }
        }
        row += 1;
        bx = bx.wrapping_add(row_step);
    }
}

/// Guest `0x446fbf`: whether clan `clan` is an enemy of the owner of unit `slot` (1 or 0).
/// Clan 4 against anyone else is an enemy; clan 200 and equal clans are not; otherwise the
/// negation of [`diplomacy::allied_reg`] for `clan` and the owner.
#[port(0x446fbf, frame = 4, abi = "eax=slot:u16, edx=clan:u8 -> eax", check = 0x5ea8_f031, clobbers = "edx, eflags")]
pub fn is_enemy_of(ctx: &mut Ctx, slot: u16, clan: u8) -> u32 {
    let owner = rec(ctx, slot).owner(ctx);
    if clan != owner {
        if clan == 4 {
            return ((slot as u32 * 0x45) & !0xff) | 1;
        }
        if owner == 4 {
            return 1;
        }
    }
    if clan == 200 || owner == 200 || owner == clan {
        return 0;
    }
    let (allied, _) = diplomacy::allied_reg(ctx, clan as u32, owner as u32);
    (allied & !0xff) | (allied as u8 == 0) as u32
}

/// Guest `0x4475ac`: a small code per unit type: 1 for 5, 6, 7, 0xb, 0xe and 0x10; 2 for 0xc;
/// 5 for 0xd; 3 for 0xf; 6 for 0x11; 0 otherwise.
#[port(0x4475ac, abi = "eax=kind:u8 -> eax", check = 0x4dfc_5c1b, clobbers = "eflags")]
pub fn kind_code(_ctx: &mut Ctx, kind: u8) -> u32 {
    match kind {
        5 | 6 | 7 | 0xb | 0xe | 0x10 => 1,
        0xc => 2,
        0xd => 5,
        0xf => 3,
        0x11 => 6,
        _ => 0,
    }
}

/// Advances the animation counter of record `r`: +0xa9 up by one, and when it reaches the byte
/// at `limit` it restarts at 0 and +0xa4 becomes `(+0xa4 + 1) % modulus` (a zero modulus is a
/// divide error).
fn step_frame(ctx: &mut Ctx, r: Unit, limit: Place, modulus: impl FnOnce(&mut Ctx) -> u32) {
    let n = r.frame_ticks(ctx).wrapping_add(1);
    r.set_frame_ticks(ctx, n);
    if n == (limit.get)(r, ctx) {
        let m = modulus(ctx);
        let next = r.frame(ctx) as u32 + 1;
        r.set_frame_ticks(ctx, 0);
        r.set_frame(ctx, (next % m) as u8);
    }
}

/// Guest `0x4479c4`: advances the frame of unit `slot` for the types that animate this way (0-4,
/// 8, 0xb, 0xe, 0xf, 0x12-0x19): +0x8a picks the limit (+0xa7 or +0xa8) and the number of
/// frames (+0xa5 or +0xa6).
#[port(0x4479c4, abi = "eax=slot:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn advance_frame(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if !matches!(r.kind(ctx), 0..=4 | 8 | 0xb | 0xe | 0xf | 0x12..=0x19) {
        return;
    }
    match r.attack_phase(ctx) {
        0 => step_frame(ctx, r, place!(frame_delay, set_frame_delay), |c| r.frames(c) as u32),
        1 => step_frame(ctx, r, place!(attack_frame_delay, set_attack_frame_delay), |c| r.attack_frames(c) as u32),
        _ => {}
    }
}

/// Guest `0x447e12`: advances the frame of a unit of type 6, 7 or 0xe whose +0x89 is 1 (type 6
/// over 4 frames with limit +0xa7, type 7 over +0xa5 and +0xa7, type 0xe over +0xa6 and +0xa8).
#[port(0x447e12, abi = "eax=slot:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn advance_frame_b(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if r.phase(ctx) != 1 {
        return;
    }
    match r.kind(ctx) {
        6 => step_frame(ctx, r, place!(frame_delay, set_frame_delay), |_| 4),
        7 => step_frame(ctx, r, place!(frame_delay, set_frame_delay), |c| r.frames(c) as u32),
        0xe => step_frame(ctx, r, place!(attack_frame_delay, set_attack_frame_delay), |c| r.attack_frames(c) as u32),
        _ => {}
    }
}

/// Guest `0x447f58`: advances the frame of a unit of type 5 (+0x89 is 1), 7 (+0x89 is 0xc, over
/// +0xa5 frames) or 0xd (+0x89 is 1 or 4); the others over 4 frames.
#[port(0x447f58, abi = "eax=slot:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn advance_frame_c(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let state = r.phase(ctx);
    match r.kind(ctx) {
        5 if state == 1 => step_frame(ctx, r, place!(frame_delay, set_frame_delay), |_| 4),
        7 if state == 0xc => step_frame(ctx, r, place!(frame_delay, set_frame_delay), |c| r.frames(c) as u32),
        0xd if state == 1 || state == 4 => step_frame(ctx, r, place!(frame_delay, set_frame_delay), |_| 4),
        _ => {}
    }
}

/// Guest `0x448194`: sets the byte at +0xa4 of unit `slot` from its type (2, 3, 7, 5, 0, 1 or 6;
/// types 0xb-0xf and 0x11 leave it) and returns 1; types above 0x19 return 0. The record
/// address stays above AL.
#[port(0x448194, abi = "eax=slot:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn init_frame(ctx: &mut Ctx, slot: u16) -> u32 {
    let r = rec(ctx, slot);
    let v = match r.kind(ctx) {
        0 | 6 => Some(2),
        1 | 4 | 7 | 0x12 | 0x13 | 0x17 | 0x18 => Some(3),
        2 | 3 | 0x19 => Some(7),
        5 | 9 => Some(5),
        8 | 0x15 | 0x16 => Some(0),
        0xa | 0x10 => Some(6),
        0x14 => Some(1),
        0xb..=0xf | 0x11 => None,
        _ => return r.address(ctx) & !0xff,
    };
    if let Some(v) = v {
        r.set_frame(ctx, v);
    }
    (r.address(ctx) & !0xff) | 1
}

/// Guest `0x4465bf`: the byte at +0x72 of unit `slot`, with the table pointer above AL.
#[port(0x4465bf, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn byte_72(ctx: &mut Ctx, slot: u16) -> u32 {
    (UNITS_PTR.get(ctx) & !0xff) | rec(ctx, slot).on_map(ctx) as u32
}

/// Guest `0x44828b`: the byte at +0xda of unit `slot`, with the table pointer above AL.
#[port(0x44828b, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn byte_da(ctx: &mut Ctx, slot: u16) -> u32 {
    (UNITS_PTR.get(ctx) & !0xff) | rec(ctx, slot).byte_da(ctx) as u32
}

/// Guest `0x4482ae`: subtracts `amount` from the byte at +0xda of unit `slot` (wrapping).
#[port(0x4482ae, abi = "eax=slot:u16, edx=amount:u8", check = 0x48d3_31d9, clobbers = "eax, edx, eflags")]
pub fn sub_byte_da(ctx: &mut Ctx, slot: u16, amount: u8) {
    let r = rec(ctx, slot);
    let v = r.byte_da(ctx).wrapping_sub(amount);
    r.set_byte_da(ctx, v);
}

/// Guest `0x4483aa`: adds one to the byte at +0xda of unit `slot` (wrapping), then caps it at 5.
#[port(0x4483aa, abi = "eax=slot:u16", check = 0x1fd0_6a96, clobbers = "eax, eflags")]
pub fn inc_byte_da(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let v = r.byte_da(ctx).wrapping_add(1);
    r.set_byte_da(ctx, v.min(5));
}

/// Guest `0x44841b`: whether the byte at +0xda of unit `slot` is 5 (1 or 0).
#[port(0x44841b, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn byte_da_is_5(ctx: &mut Ctx, slot: u16) -> u32 {
    (rec(ctx, slot).byte_da(ctx) == 5) as u32
}

/// Guest `0x4474a6`: the member list at +0xa of unit `slot` ([`crate::groups`]).
#[port(0x4474a6, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn member_list(ctx: &mut Ctx, slot: u16) -> List {
    rec(ctx, slot).load()
}

/// Guest `0x4474c7`: the group record of unit type `kind` of clan `clan`, in the
/// table at [`GROUP_TABLE`] (a pointer per clan to 0x68-byte records). Neither index is
/// range-checked.
#[port(0x4474c7, abi = "eax=clan:u8, edx=kind:u8 -> eax", check = 0x33f3_257a, clobbers = "edx, eflags")]
pub fn group_record(ctx: &mut Ctx, clan: u8, kind: u8) -> List {
    group_record_inline(ctx, clan, kind)
}

/// The code of [`group_record`], for the callers that make it inline (no call).
pub(crate) fn group_record_inline(ctx: &mut Ctx, clan: u8, kind: u8) -> List {
    let row = GROUP_TABLE.get(ctx).wrapping_add(clan as u32 * 4);
    List::At(MemberList::from_addr(ctx.rd32(row)).offset(kind as i32))
}

/// Guest `0x4474f3`: the group record for the owner and type of unit `slot` ([`group_record`],
/// inline).
#[port(0x4474f3, abi = "eax=slot:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn group_record_of(ctx: &mut Ctx, slot: u16) -> List {
    let r = rec(ctx, slot);
    let (owner, kind) = (r.owner(ctx), r.kind(ctx));
    group_record_inline(ctx, owner, kind)
}

#[cfg(test)]
mod tests;
