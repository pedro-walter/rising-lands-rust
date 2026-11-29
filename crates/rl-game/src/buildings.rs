//! Buildings (the entity table, [`crate::layout::buildings`]).

use crate::layout::buildings::{
    BUILD_UNIT, Building, BuildingFootprint, BuildingType, CLAN_BUILDING, EXTENT_ADJUST, LOOP_FLAGS, TERRAIN_MARK,
};
use crate::layout::map::{SCROLL_X, SCROLL_Y, TILE_CLASS_PTR, VIEW_X, VIEW_Y};
use crate::port::{Ctx, Mem, Regs, port};
use rl_mem::x86::flags;

/// The owner of building `id` ([`Building::owner`]). The original computes the record address
/// in EAX and loads the byte into AL, so the upper bytes of EAX hold the address and the flags
/// come from adding the table base. Ids are not range-checked (`0xffff` reads the zero pages).
#[port(0x41a08c, abi = "eax=id:u16 -> eax, flags", check = 0x1fd0_6a96)]
pub fn owner(ctx: &mut Ctx, id: u16) -> (u32, u32) {
    let offset = id as u32 * Building::STRIDE;
    let rec = Building::at(id as u32);
    ((rec.addr & !0xff) | rec.owner(ctx) as u32, flags::add32(offset, Building::BASE))
}

/// The building of clan slot `slot` ([`CLAN_BUILDING`]; the byte index is not checked).
fn clan_building(ctx: &mut Ctx, slot: u8) -> u16 {
    CLAN_BUILDING.get(ctx, slot as u32)
}

/// Guest `0x41db24`: the first building from index `start` (16 bits, counting up) whose owner
/// is `owner` and whose type is `kind`, as the full register that counted up (`start` with its
/// upper bits); `0xffff` when the index reaches 1000. An index of 1000 or more at the start
/// ends the search at once.
#[port(
    0x41db24,
    abi = "eax=start:u32, edx=kind:u8, ebx=owner:u8 -> eax",
    check = 0xae22_9122,
    clobbers = "edx, ebx, eflags"
)]
pub fn find_next(ctx: &mut Ctx, start: u32, kind: u8, owner: u8) -> u32 {
    let mut at = start;
    loop {
        let idx = at & 0xffff;
        if idx >= Building::COUNT {
            return 0xffff;
        }
        let rec = Building::at(idx);
        if rec.owner(ctx) == owner && rec.kind(ctx) == kind {
            return at;
        }
        at = at.wrapping_add(1);
    }
}

/// Guest `0x41f3ed`: a per-type byte ([`BuildingType::extent`]) of building `id`, less one for
/// type 0xe, less [`EXTENT_ADJUST`] for type 0x13. EAX keeps the bits of `type * 13` above the
/// low byte. Rust callers use [`extent`].
#[port(0x41f3ed, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn extent_reg(ctx: &mut Ctx, id: u16) -> u32 {
    let kind = Building::at(id as u32).kind(ctx);
    let base = BuildingType::at(kind as u32).extent(ctx);
    let v = match kind {
        0xe => base.wrapping_sub(1),
        0x13 => base.wrapping_sub(EXTENT_ADJUST.get(ctx)),
        _ => base,
    };
    ((kind as u32 * 13) & !0xff) | v as u32
}

/// The extent of building `id` ([`extent_reg`]).
pub fn extent(ctx: &mut Ctx, id: u16) -> u8 {
    extent_reg(ctx, id) as u8
}

/// The building of clan slot `slot`, if any, with the register value both `0x420ba5` and
/// `0x422fa5` leave: nothing gives 0, otherwise the record address with `hit` in AL.
fn slot_test(ctx: &mut Ctx, slot: u8, hit: impl FnOnce(&mut Ctx, Building) -> bool) -> u32 {
    match clan_building(ctx, slot) {
        0xffff => 0,
        id => {
            let b = Building::at(id as u32);
            (b.addr & !0xff) | hit(ctx, b) as u32
        }
    }
}

/// Guest `0x420ba5`: whether the tag byte ([`Building::tag`]) of the building of clan slot
/// `slot` is `tag`. The result keeps the record address above AL (0 without a building).
#[port(0x420ba5, abi = "eax=tag:u8, edx=slot:u8 -> eax", check = 0xc792_9e4d, clobbers = "edx, eflags")]
pub fn slot_tag_is(ctx: &mut Ctx, tag: u8, slot: u8) -> u32 {
    slot_test(ctx, slot, |c, b| b.tag(c) == tag)
}

/// Guest `0x420bdf`: a second copy of [`slot_tag_is`].
#[port(0x420bdf, abi = "eax=tag:u8, edx=slot:u8 -> eax", check = 0xc792_9e4d, clobbers = "edx, eflags")]
pub fn slot_tag_is_2(ctx: &mut Ctx, tag: u8, slot: u8) -> u32 {
    slot_test(ctx, slot, |c, b| b.tag(c) == tag)
}

/// Guest `0x422fa5`: whether the building of clan slot `slot` has training progress.
#[port(0x422fa5, abi = "edx=slot:u8 -> eax", check = 0xa271_b6c0, clobbers = "edx, eflags")]
pub fn slot_training(ctx: &mut Ctx, slot: u8) -> u32 {
    slot_test(ctx, slot, |c, b| b.training_progress(c) != 0)
}

/// Guest `0x420c19`: whether building `id` is fully charged: level 7 with the rising flag set.
/// The record address stays above AL.
#[port(0x420c19, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn charged_at_7(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    (b.addr & !0xff) | (b.level(ctx) == 7 && b.level_rising(ctx) != 0) as u32
}

/// Guest `0x420c7c`: like [`charged_at_7`] for level 0xf (which the ramp of [`step_level`]
/// never reaches).
#[port(0x420c7c, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn charged_at_0xf(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    (b.addr & !0xff) | (b.level(ctx) == 0xf && b.level_rising(ctx) != 0) as u32
}

/// Guest `0x420d3a`: moves the level of building `id` one step towards 7 (rising flag set) or
/// 0. Types 5, 8 and 0xe do nothing while bit 0 of [`LOOP_FLAGS`] is set.
#[port(0x420d3a, abi = "eax=id:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn step_level(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    let level = b.level(ctx);
    let rising = b.level_rising(ctx) != 0;
    let held = matches!(b.kind(ctx), 5 | 8 | 0xe);
    if held && LOOP_FLAGS.get(ctx) & 1 != 0 {
        return;
    }
    if rising {
        if level < 7 {
            b.set_level(ctx, level + 1);
        }
    } else if level != 0 {
        b.set_level(ctx, level - 1);
    }
}

/// Guest `0x4212f5`: clears the task fields of building `id`; the training flag is cleared and
/// the state set to 5 (unless it is 3) because the second target was just cleared.
#[port(0x4212f5, abi = "eax=id:u16", check = 0xd4da_8d25, clobbers = "eax, edx, eflags")]
pub fn clear_task(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    b.set_link(ctx, 0xffff);
    b.set_tag(ctx, 0xff);
    b.set_field_7c(ctx, 0);
    b.set_training_progress(ctx, 0);
    b.set_target(ctx, 0xffff);
    b.set_target2(ctx, 0xffff);
    b.set_field_7e(ctx, 0);
    b.set_field_80(ctx, 0);
    b.set_field_82(ctx, 0);
    if b.target2(ctx) == 0xffff {
        b.set_training_active(ctx, 0);
    }
    if b.state(ctx) != 3 && b.target2(ctx) == 0xffff {
        b.set_state(ctx, 5);
    }
}

/// Guest `0x4233d8`: for a building other than type 0x11, whether it is not training (1), else
/// 0. For type 0x11 EAX holds the record offset (`id * 0x114`) above AL.
#[port(0x4233d8, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn is_idle(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    if b.kind(ctx) == 0x11 { (id as u32 * Building::STRIDE) & !0xff } else { (b.training_active(ctx) == 0) as u32 }
}

/// Guest `0x4237c0`: the training flag of building `id` in AL, the record address above it.
#[port(0x4237c0, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn training_flag(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    (b.addr & !0xff) | b.training_active(ctx) as u32
}

/// Guest `0x4237df`: sets the training flag of building `id`.
#[port(0x4237df, abi = "eax=id:u16", check = 0x1fd0_6a96, clobbers = "eax, eflags")]
pub fn start_training(ctx: &mut Ctx, id: u16) {
    Building::at(id as u32).set_training_active(ctx, 1);
}

/// Guest `0x4237ff`: clears the training flag of building `id`.
#[port(0x4237ff, abi = "eax=id:u16", check = 0x1fd0_6a96, clobbers = "eax, eflags")]
pub fn stop_training(ctx: &mut Ctx, id: u16) {
    Building::at(id as u32).set_training_active(ctx, 0);
}

/// Guest `0x423b27`: the centre tile of building `id`: tile plus half the footprint
/// ([`BuildingFootprint`], width in x, height in y). The original adds the whole of EDI (only
/// its low half is overwritten by the tile), so `edi` is an input.
#[port(0x423b27, abi = "eax=id:u16, edi=edi:u32 -> eax", check = 0x5d07_c86a, clobbers = "eflags")]
pub fn centre_tile(ctx: &mut Ctx, id: u16, edi: u32) -> u32 {
    let b = Building::at(id as u32);
    let fp = BuildingFootprint::at(b.kind(ctx) as u32);
    let w = (fp.width(ctx) >> 1) as u32;
    let h = (fp.height(ctx) >> 1) as u32;
    let tile = (edi & 0xffff_0000) | b.tile(ctx) as u32;
    (h << 8).wrapping_add(w).wrapping_add(tile)
}

/// Guest `0x423e65`: `amount * 100 / BUILD_UNIT` of building `id`, 0 for id `0xffff`. A zero
/// [`BUILD_UNIT`] is a divide error in the original; here it panics.
#[port(0x423e65, abi = "eax=id:u16 -> eax", check = 0xbeed_ad52, clobbers = "eflags")]
pub fn amount_percent(ctx: &mut Ctx, id: u16) -> u32 {
    let id = id as u32;
    if id == 0xffff {
        return 0;
    }
    let v = Building::at(id).amount(ctx);
    v.wrapping_mul(100).checked_div(BUILD_UNIT.get(ctx) as u32).expect("divide error (as the original)")
}

/// Guest `0x4242cc`: points the building of clan slot `slot` at `target` with tag `tag`,
/// unless the tag is 3 and the target is that building itself.
#[port(
    0x4242cc,
    abi = "eax=slot:u8, edx=tag:u8, ebx=target:u16",
    check = 0x93fd_1779,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn set_target(ctx: &mut Ctx, slot: u8, tag: u8, target: u16) {
    let id = clan_building(ctx, slot);
    if tag != 3 || target != id {
        let b = Building::at(id as u32);
        b.set_target(ctx, target);
        b.set_tag(ctx, tag);
    }
}

/// Guest `0x4266bc`: whether [`Building::field_104`] of building `id` is 3.
#[port(0x4266bc, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn field_104_is_3(ctx: &mut Ctx, id: u16) -> u32 {
    (Building::at(id as u32).field_104(ctx) == 3) as u32
}

/// Guest `0x426799`: the building owned by `clan` that stands on the tile under the view origin
/// ([`VIEW_X`], [`VIEW_Y`] plus the scroll position in tiles), or `0xffff`. The tile must have
/// the terrain class [`TERRAIN_MARK`], and the original also requires the record of building
/// number `clan` (not the candidate) to be in state 5, an apparent slip kept as it is.
#[port(0x426799, abi = "eax=clan:u8 -> eax", check = 0x9894_1471, clobbers = "eflags")]
pub fn at_view_origin(ctx: &mut Ctx, clan: u8) -> u32 {
    let ty = (SCROLL_Y.get(ctx) as u32 >> 5) + VIEW_Y.get(ctx) as u32;
    let tx = (SCROLL_X.get(ctx) as u32 >> 5) + VIEW_X.get(ctx) as u32;
    let tile = ((ty << 8) + tx) as u16;
    let class = ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32));
    if class != TERRAIN_MARK.get(ctx) {
        return 0xffff;
    }
    for i in 0..Building::COUNT {
        if Building::at(clan as u32).state(ctx) != 5 {
            continue;
        }
        let b = Building::at(i);
        if b.tile(ctx) == tile && b.state(ctx) != 0 && b.owner(ctx) == clan {
            return i;
        }
    }
    0xffff
}

/// Guest `0x423f83`: the head of `0x423f9d`: loads the building of clan slot `slot` (AL on
/// entry, passed in EDX) and continues there; the result is that function's.
#[port(0x423f83, abi = "eax=slot:u8 -> eax", check = 0xb4dc_ef88, clobbers = "edx, eflags")]
pub fn slot_building_value(ctx: &mut Ctx, slot: u8) -> u32 {
    let id = clan_building(ctx, slot) as u32;
    ctx.call(0x423f9d, Regs { eax: id, edx: slot as u32, ..Regs::default() }, &[]).eax
}

/// What `0x420698` leaves in the upper half of the register it adds a building's tile into.
enum Upper {
    Clean,
    /// The upper half of the caller's ESI.
    Esi,
    /// The upper half of the caller's EDI.
    Edi,
    /// The upper half of `height - 4` (a negative value fills it).
    HeightLess4,
    /// The upper half of `width - 1`.
    WidthLess1,
}

/// How `0x420698` offsets the tile of a building of `kind`: the amounts the footprint is
/// shortened by in x and y, and the leftover upper half. `None` for the kinds that give 0.
fn corner_shape(kind: u8) -> Option<(u32, u32, Upper)> {
    Some(match kind {
        0 | 10 | 11 => (3, 2, Upper::Esi),
        1 => (1, 1, Upper::Edi),
        2 | 3 | 4 | 6 | 16 | 19 | 21 => (4, 2, Upper::Clean),
        5 => (1, 0, Upper::Clean),
        7 | 13 | 15 | 20 => (4, 1, Upper::Clean),
        8 => (6, 4, Upper::HeightLess4),
        14 => (6, 4, Upper::Clean),
        18 => (1, 1, Upper::WidthLess1),
        _ => return None,
    })
}

/// The constant `0x420698` takes off per building kind (repeated eleven times in the original,
/// once per footprint shape).
const CORNER_ADJUST: [u32; 22] = [
    0x201, 0x300, 0x101, 0x202, 0x100, 0x202, 0x100, 0x300, 0x202, 0x100, 0, 0, 0x100, 0x200, 0x300, 0x100, 0x100, 0x1,
    0x201, 0x100, 0x100, 0x100,
];

/// Guest `0x420698` (with its tail fragment `0x41dbe5`): a corner tile of building `id`: its tile
/// plus `(height - dh) << 8 + (width - dw)` of its footprint, less a per-kind constant, with
/// `dw`, `dh` and the constant depending on the kind; 0 for kinds that have none. The
/// original adds the tile into a register whose upper half is left over (the caller's ESI or
/// EDI for some kinds), hence the extra inputs.
#[port(0x420698, abi = "eax=id:u16, esi=esi:u32, edi=edi:u32 -> eax", check = 0x0062_6813, clobbers = "eflags")]
pub fn corner_tile(ctx: &mut Ctx, id: u16, esi: u32, edi: u32) -> u32 {
    let b = Building::at(id as u32);
    let kind = b.kind(ctx);
    let fp = BuildingFootprint::at(kind as u32);
    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
    let tile = b.tile(ctx) as u32;
    let Some((dw, dh, upper)) = corner_shape(kind) else { return 0 };
    let reg = match upper {
        Upper::Clean => tile,
        Upper::Esi => (esi & 0xffff_0000) | tile,
        Upper::Edi => (edi & 0xffff_0000) | tile,
        Upper::HeightLess4 => (h.wrapping_sub(4) & 0xffff_0000) | tile,
        Upper::WidthLess1 => (w.wrapping_sub(1) & 0xffff_0000) | tile,
    };
    let sum = (h.wrapping_sub(dh) << 8).wrapping_add(w.wrapping_sub(dw)).wrapping_add(reg);
    let base = match kind {
        1 => 0xff,
        18 => 1,
        _ => 0x102,
    };
    sum.wrapping_sub(CORNER_ADJUST[kind as usize].wrapping_sub(base))
}

#[cfg(test)]
mod tests;
