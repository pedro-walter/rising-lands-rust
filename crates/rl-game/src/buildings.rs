//! Buildings (the entity table, [`crate::layout::buildings`]) and their type data.

use crate::diplomacy;
use crate::groups::List;
use crate::layout::buildings::{
    BUILD_UNIT, BUILDING_COUNTS, BUILDING_TYPE_ENABLED, Building, BuildingFootprint, BuildingType, CLAN_BUILDING,
    ClanList, EXTENT_ADJUST, LOOP_FLAGS, OWNER_UNDER_CONSTRUCTION, TYPE_10_TABLE, TYPE_10_VALUE, TYPE_11_TABLE,
    TYPE_11_VALUE, TYPE_18_COUNTS, in_old_tables,
};
use crate::layout::economy::Storage;
use crate::layout::map::{SCROLL_X, SCROLL_Y, TERRAIN_MARKERS, TILE_CLASS_PTR, TILE_OCCUPANT_PTR, VIEW_X, VIEW_Y};
use crate::port::{ByAddress, Ctx, Mem, port};
use rl_mem::x86::flags;

/// The owner of building `id` ([`Building::owner`]). The original computes the record address
/// in EAX and loads the byte into AL, so the upper bytes of EAX hold the address and the flags
/// come from adding the table base. Ids are not range-checked (`0xffff` reads the zero pages).
#[port(0x41a08c, abi = "eax=id:u16 -> eax, flags", check = 0x1fd0_6a96)]
pub fn owner(ctx: &mut Ctx, id: u16) -> (u32, u32) {
    let offset = id as u32 * Building::STRIDE;
    let rec = Building::at(id as u32);
    ((rec.address() & !0xff) | rec.owner(ctx) as u32, flags::add32(offset, Building::BASE))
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

/// Guest `0x461222`: the first active building ([`is_active`]) whose owner is `owner` and whose
/// type is `kind`, from index 0; `0xffff` when there is none among the 1000.
#[port(0x461222, abi = "eax=owner:u8, edx=kind:u8 -> eax", check = 0xfe02_ef2d, clobbers = "edx, eflags")]
pub fn find_active(ctx: &mut Ctx, owner: u8, kind: u8) -> u32 {
    for id in 0..Building::COUNT as u16 {
        if is_active(ctx, id) != 0 && self::owner(ctx, id).0 as u8 == owner && self::kind(ctx, id) as u8 == kind {
            return id as u32;
        }
    }
    0xffff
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
            (b.address() & !0xff) | hit(ctx, b) as u32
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
    (b.address() & !0xff) | (b.level(ctx) == 7 && b.level_rising(ctx) != 0) as u32
}

/// Guest `0x420c4b`: whether building `id` is at level 0 with the rising flag clear. The record
/// address stays above AL.
#[port(0x420c4b, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn idle_at_0(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    (b.address() & !0xff) | (b.level(ctx) == 0 && b.level_rising(ctx) == 0) as u32
}

/// Guest `0x420c7c`: like [`charged_at_7`] for level 0xf (which the ramp of [`step_level`]
/// never reaches).
#[port(0x420c7c, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn charged_at_0xf(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    (b.address() & !0xff) | (b.level(ctx) == 0xf && b.level_rising(ctx) != 0) as u32
}

/// Guest `0x420d3a`: moves the level of building `id` one step towards 7 (rising flag set) or
/// 0. Types 5, 8 and 0xe do nothing while bit 0 of [`LOOP_FLAGS`] is set.
#[port(0x420d3a, abi = "eax=id:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn step_level(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    // A held type returns before the original reads the level or the flag.
    let held = matches!(b.kind(ctx), 5 | 8 | 0xe);
    if held && LOOP_FLAGS.get(ctx) & 1 != 0 {
        return;
    }
    let level = b.level(ctx);
    let rising = b.level_rising(ctx) != 0;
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
    (b.address() & !0xff) | b.training_active(ctx) as u32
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
/// the terrain class `TERRAIN_MARKERS[1]` ([`TERRAIN_MARKERS`]), and the original also requires the record of building
/// number `clan` (not the candidate) to be in state 5, an apparent slip kept as it is.
#[port(0x426799, abi = "eax=clan:u8 -> eax", check = 0x9894_1471, clobbers = "eflags")]
pub fn at_view_origin(ctx: &mut Ctx, clan: u8) -> u32 {
    let ty = (SCROLL_Y.get(ctx) as u32 >> 5) + VIEW_Y.get(ctx) as u32;
    let tx = (SCROLL_X.get(ctx) as u32 >> 5) + VIEW_X.get(ctx) as u32;
    let tile = ((ty << 8) + tx) as u16;
    let class = ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32));
    if class != TERRAIN_MARKERS.get(ctx, 1) {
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

/// Guest `0x423f83`: the head of `0x423f9d`: loads the building of clan slot `slot` (DL on
/// entry) and continues there with `tag` (AL on entry) in EDX; the result is that function's.
#[port(0x423f83, abi = "eax=tag:u8, edx=slot:u8 -> eax", check = 0xb4dc_ef88, clobbers = "edx, eflags")]
pub fn slot_building_value(ctx: &mut Ctx, tag: u8, slot: u8) -> u32 {
    let id = clan_building(ctx, slot);
    // Falls into it: entered as by a jump.
    upkeep::__port_entry_progress_steps(ctx, id, tag)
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
    let Some((dw, dh, upper)) = corner_shape(kind) else { return 0 };
    // Kinds without a corner do not read the tile.
    let tile = b.tile(ctx) as u32;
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

/// Guest `0x415496`: the sprite sequence base associated with a building type. Types without a
/// distinct sequence use the same default as type zero.
#[port(0x415496, abi = "eax=kind:u8 -> eax", check = 0x05f5_a7d3, clobbers = "eflags")]
pub fn sprite_base(_ctx: &mut Ctx, kind: u8) -> u32 {
    match kind {
        0x00 => 0x08b2,
        0x01 => 0x0952,
        0x02 => 0x0d12,
        0x03 => 0x0de2,
        0x04 => 0x0b02,
        0x05 => 0x06e2,
        0x06 => 0x0c22,
        0x07 => 0x0602,
        0x08 => 0x0a32,
        0x09 => 0x0762,
        0x0a => 0x07e2,
        0x14 => 0x15f5,
        0x15 => 0x1475,
        0x16 => 0x1775,
        0x17 => 0x18f5,
        0x18 => 0x1a75,
        0x19 => 0x0f62,
        _ => 0x08b2,
    }
}

/// Guest `0x418a74`: building `id`'s member list ([`Building::members`]).
#[port(0x418a74, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn field_0c_addr(_ctx: &mut Ctx, id: u16) -> List {
    Building::at(id as u32).members()
}

/// Guest `0x418ad3`: sets the per-clan byte for building `kind` to one.
#[port(0x418ad3, abi = "eax=clan:u8, edx=kind:u8", check = 0x1758_9085, clobbers = "eax, edx, eflags")]
pub fn enable_type(ctx: &mut Ctx, clan: u8, kind: u8) {
    BUILDING_TYPE_ENABLED.set(ctx, clan as u32 * 22 + kind as u32, 1);
}

/// Guest `0x418af7`: address of the name of a building type ([`BuildingType::name`], +0x13 from its
/// [`BuildingFootprint`]).
#[port(0x418af7, abi = "eax=kind:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn type_field_13_addr(_ctx: &mut Ctx, kind: u8) -> u32 {
    BuildingType::at(kind as u32).name()
}

/// Guest `0x418b8a`: reads one of two type-specific byte tables or their two single values.
/// The single-value paths preserve the upper 16 bits of the incoming EAX.
#[port(0x418b8a, abi = "eax=eax:u32, edx=selector:u8, ebx=index:u8 -> eax", check = 0xc472_2e8d, clobbers = "eflags")]
pub fn type_value_reg(ctx: &mut Ctx, eax: u32, selector: u8, index: u8) -> u32 {
    match (eax as u8, selector) {
        (0x0a, 1) => TYPE_10_TABLE.get(ctx, index as u32) as u32,
        (0x0b, 1) => TYPE_11_TABLE.get(ctx, index as u32) as u32,
        (0x0a, 3) => (eax & 0xffff_0000) | TYPE_10_VALUE.get(ctx) as u32,
        (0x0b, 3) => (eax & 0xffff_0000) | TYPE_11_VALUE.get(ctx) as u32,
        _ => 0,
    }
}

/// Guest `0x419112`: rebuilds each clan's 22 building-type counts, then copies the storage count
/// and the type `0x12` count to their per-clan globals.
#[port(0x419112, abi = "", check = 0x4342_dacb, clobbers = "eax, eflags")]
pub fn refresh_counts(ctx: &mut Ctx) {
    for clan in 0..4u32 {
        for kind in 0..22u32 {
            BUILDING_COUNTS.set(ctx, clan * 22 + kind, 0);
        }
        for id in 0..Building::COUNT {
            let building = Building::at(id);
            if building.state(ctx) != 0 && building.owner(ctx) == clan as u8 {
                let index = clan * 22 + building.kind(ctx) as u32;
                if in_old_tables(BUILDING_COUNTS.at(index), 1) {
                    // The last clan's types past the 22 are counted in the first building.
                    let mut m = ByAddress(&mut *ctx);
                    let n = BUILDING_COUNTS.get(&m, index);
                    BUILDING_COUNTS.set(&mut m, index, n.wrapping_add(1));
                    continue;
                }
                BUILDING_COUNTS.set(ctx, index, BUILDING_COUNTS.get(ctx, index).wrapping_add(1));
            }
        }
        Storage::at(clan).set_count(ctx, BUILDING_COUNTS.get(ctx, clan * 22 + 3) as u16);
        TYPE_18_COUNTS.set(ctx, clan, BUILDING_COUNTS.get(ctx, clan * 22 + 0x12));
    }
}

/// Guest `0x4191c9`: whether building `id` has type three or four.
#[port(0x4191c9, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn is_type_3_or_4(ctx: &mut Ctx, id: u16) -> u8 {
    matches!(Building::at(id as u32).kind(ctx), 3 | 4) as u8
}

fn terrain_byte(ctx: &mut Ctx, tile: u16) -> u8 {
    ctx.rd8(TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32))
}

fn is_terrain_marker(ctx: &mut Ctx, tile: u16) -> bool {
    let value = terrain_byte(ctx, tile);
    value == TERRAIN_MARKERS.get(ctx, 0) || value == TERRAIN_MARKERS.get(ctx, 1)
}

fn building_id_at_tile(ctx: &mut Ctx, tile: u16) -> u16 {
    let addr = TILE_OCCUPANT_PTR.get(ctx).wrapping_add(tile as u32 * 2);
    let high = ctx.rd8(addr.wrapping_add(1));
    if high & 0x80 == 0 {
        return 0xffff;
    }
    let value = u16::from_le_bytes([ctx.rd8(addr), high]);
    (value & 0x7fe0) >> 5
}

fn bump_scan_count(ctx: &mut Ctx, tile: u16) {
    let id = building_id_at_tile(ctx, tile);
    if id != 0xffff {
        let building = Building::at(id as u32);
        building.set_level(ctx, building.level(ctx).wrapping_add(1));
    }
}

/// Guest `0x4193d4`: scans outward from a tile through the second terrain marker, first backwards
/// and then forwards. The building's +0x7c word selects horizontal (zero) or vertical scanning;
/// every visited tile with a building increments that building's +0x76 byte.
#[port(0x4193d4, abi = "eax=tile:u16, edx=id:u16", check = 0x0e7d_077a, clobbers = "eax, edx, eflags")]
pub fn scan_terrain(ctx: &mut Ctx, mut tile: u16, id: u16) {
    let marker = TERRAIN_MARKERS.get(ctx, 1);
    if Building::at(id as u32).field_7c(ctx) == 0 {
        loop {
            let mut stop = false;
            if terrain_byte(ctx, tile.wrapping_sub(1)) == marker {
                tile = tile.wrapping_sub(1);
            } else {
                stop = true;
            }
            if stop || tile & 0xff == 0 {
                break;
            }
        }
        loop {
            let mut stop = false;
            if terrain_byte(ctx, tile) == marker {
                bump_scan_count(ctx, tile);
                tile = tile.wrapping_add(1);
            } else {
                stop = true;
            }
            if stop || tile & 0xff == 0xff {
                break;
            }
        }
    } else {
        loop {
            let mut stop = false;
            if terrain_byte(ctx, tile.wrapping_sub(0x100)) == marker {
                tile = tile.wrapping_sub(0x100);
            } else {
                stop = true;
            }
            if stop || tile >> 8 == 0 {
                break;
            }
        }
        loop {
            let mut stop = false;
            if terrain_byte(ctx, tile) == marker {
                bump_scan_count(ctx, tile);
                tile = tile.wrapping_add(0x100);
            } else {
                stop = true;
            }
            if stop || tile >> 8 == 0xff {
                break;
            }
        }
    }
}

/// Guest `0x41a4b6`: the selected building id for `clan`, zero-extended into EAX.
#[port(0x41a4b6, abi = "eax=clan:u8 -> eax", check = 0x35e2_d04c, clobbers = "eflags")]
pub fn selected(ctx: &mut Ctx, clan: u8) -> u16 {
    CLAN_BUILDING.get(ctx, clan as u32)
}

/// Guest `0x41a4f4`, including the emulator's guarded-accessor patch: the type of building `id`
/// in AL, with the other bits holding its record offset. Ids of 1000 and above return `0xff` in AL
/// without reading the table. Rust callers use [`kind_value`].
#[port(0x41a4f4, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn kind(ctx: &mut Ctx, id: u16) -> u32 {
    if id as u32 >= Building::COUNT {
        return (id as u32 & 0xff00) | 0xff;
    }
    let building = Building::at(id as u32);
    ((building.address() - Building::BASE) & !0xff) | building.kind(ctx) as u32
}

/// The type of building `id`.
pub fn kind_value(ctx: &mut Ctx, id: u16) -> u8 {
    kind(ctx, id) as u8
}

/// Guest `0x41a61c`: whether a building is hostile to `clan`: it is neither under construction nor
/// owned by a clan that `clan` regards as an ally.
#[port(0x41a61c, frame = 0x4, abi = "eax=id:u16, edx=clan:u8 -> eax", check = 0x48d3_31d9, clobbers = "edx, eflags")]
pub fn is_enemy(ctx: &mut Ctx, id: u16, clan: u8) -> u8 {
    let owner = Building::at(id as u32).owner(ctx);
    (owner != OWNER_UNDER_CONSTRUCTION && !diplomacy::allied(ctx, owner, clan)) as u8
}

/// Guest `0x41a65c`: sets the byte at +0x75 in building `id`'s record.
#[port(0x41a65c, abi = "eax=id:u16, edx=value:u8", check = 0x48d3_31d9, clobbers = "eax, edx, eflags")]
pub fn set_flag_75(ctx: &mut Ctx, id: u16, value: u8) {
    Building::at(id as u32).set_level_rising(ctx, value);
}

/// Guest `0x41a6ec`, with the register it returns: the state of building `id` in AL and its record
/// address in the other bytes. Rust callers use [`state_value`].
#[port(0x41a6ec, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn state(ctx: &mut Ctx, id: u16) -> u32 {
    let building = Building::at(id as u32);
    (building.address() & !0xff) | building.state(ctx) as u32
}

/// The state byte of building `id`.
pub fn state_value(ctx: &mut Ctx, id: u16) -> u8 {
    state(ctx, id) as u8
}

/// Guest `0x41a70b`: whether building `id` is in state three.
#[port(0x41a70b, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn is_state_3(ctx: &mut Ctx, id: u16) -> u8 {
    (Building::at(id as u32).state(ctx) == 3) as u8
}

/// Guest `0x41a735`: whether building `id` has a nonzero state.
#[port(0x41a735, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn is_active(ctx: &mut Ctx, id: u16) -> u8 {
    (Building::at(id as u32).state(ctx) != 0) as u8
}

/// Guest `0x41a75c`: clears the selected ids and building counts, then initialises every field
/// reset in each of the 1000 building slots. Fields not written by the original are left alone.
#[port(0x41a75c, abi = "", check = 0xc083_a97a, clobbers = "eax, eflags")]
pub fn reset(ctx: &mut Ctx) {
    for clan in 0..4u32 {
        CLAN_BUILDING.set(ctx, clan, 0xffff);
        for kind in 0..22u32 {
            BUILDING_COUNTS.set(ctx, clan * 22 + kind, 0);
        }
    }
    for id in 0..Building::COUNT {
        let b = Building::at(id);
        b.set_state(ctx, 0);
        b.set_alternate_progress(ctx, 0);
        b.set_progress(ctx, 0);
        b.set_slot_flag(ctx, 0xff);
        b.set_training_active(ctx, 0);
        b.set_level_rising(ctx, 0);
        b.set_level(ctx, 0);
        b.set_tag(ctx, 0xff);
        b.set_field_7c(ctx, 0);
        b.set_field_90(ctx, 0);
        b.set_field_7e(ctx, 0);
        b.set_field_80(ctx, 0);
        b.set_field_82(ctx, 0);
        b.set_field_84(ctx, 200);
        b.set_training_progress(ctx, 0);
        b.set_link(ctx, 0xffff);
        b.set_target(ctx, 0xffff);
        b.set_field_8a(ctx, 1);
        b.set_field_8b(ctx, 1);
        b.set_owner(ctx, 0xff);
    }
}

fn percent_from_progress(ctx: &mut Ctx, building: Building, progress: u16) -> u32 {
    let build_time = BuildingType::at(building.kind(ctx) as u32).build_time(ctx);
    (progress as u32 * 200).checked_div(build_time as u32).expect("divide error (as the original)")
}

/// Guest `0x41a8e5`: build progress as `progress * 200 / build_time`, truncated. A zero build time
/// is a divide error in the original and a panic here.
#[port(0x41a8e5, abi = "eax=id:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn build_percent(ctx: &mut Ctx, id: u16) -> u32 {
    let building = Building::at(id as u32);
    percent_from_progress(ctx, building, building.progress(ctx))
}

/// Guest `0x41a940`: the same percentage calculation using the word at +0x06.
#[port(0x41a940, abi = "eax=id:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn alternate_build_percent(ctx: &mut Ctx, id: u16) -> u32 {
    let building = Building::at(id as u32);
    percent_from_progress(ctx, building, building.alternate_progress(ctx))
}

/// Guest `0x41a976`, with the register it returns: the word at +0x06 in AX and the upper half of
/// the record address in the upper half of EAX. Rust callers use [`alternate_progress`].
#[port(0x41a976, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn alternate_progress_reg(ctx: &mut Ctx, id: u16) -> u32 {
    let building = Building::at(id as u32);
    (building.address() & 0xffff_0000) | building.alternate_progress(ctx) as u32
}

/// The alternate progress word of building `id`.
pub fn alternate_progress(ctx: &mut Ctx, id: u16) -> u16 {
    alternate_progress_reg(ctx, id) as u16
}

/// Guest `0x41a996`: writes a building type's width and height to the two supplied pointers.
#[port(
    0x41a996,
    abi = "eax=width:u32, edx=height:u32, ebx=kind:u8",
    check = 0x721b_fc43,
    clobbers = "eax, ebx, eflags"
)]
pub fn type_dimensions(ctx: &mut Ctx, width: u32, height: u32, kind: u8) {
    let ty = BuildingFootprint::at(kind as u32);
    ctx.wr16(width, ty.width(ctx));
    ctx.wr16(height, ty.height(ctx));
}

/// Guest `0x41aab2`, with the register it returns: the building tile in AX and the upper half of
/// `id * 0x45` in the upper half of EAX. Rust callers use [`tile`].
#[port(0x41aab2, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn tile_reg(ctx: &mut Ctx, id: u16) -> u32 {
    let offset = id as u32 * (Building::STRIDE / 4);
    (offset & 0xffff_0000) | Building::at(id as u32).tile(ctx) as u32
}

/// The tile of building `id`.
pub fn tile(ctx: &mut Ctx, id: u16) -> u16 {
    tile_reg(ctx, id) as u16
}

/// Guest `0x41aace`: copies the building-type words [`BuildingType::field_08`], `field_0a` and
/// `field_0c` (+0x0c, +0x0e and +0x10 from the [`BuildingFootprint`]) to EDX, EBX and ECX.
#[port(
    0x41aace,
    abi = "eax=kind:u8, edx=field_0c:u32, ebx=field_0e:u32, ecx=field_10:u32",
    check = 0x2fe4_e24e,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn type_fields(ctx: &mut Ctx, kind: u8, field_0c: u32, field_0e: u32, field_10: u32) {
    let ty = BuildingType::at(kind as u32);
    ctx.wr16(field_0c, ty.field_08(ctx));
    ctx.wr16(field_0e, ty.field_0a(ctx));
    ctx.wr16(field_10, ty.field_0c(ctx));
}

/// Guest `0x41ab5c`: fetches a byte from the variable-length sequence table for a building type.
/// Valid types retain bits 8-15 of the sequence index; an unknown type instead returns EDX with
/// only AL cleared.
#[port(0x41ab5c, abi = "eax=kind:u8, edx=index:u32 -> eax", check = 0x3c8d_3d42, clobbers = "edx, eflags")]
pub fn sequence_byte_reg(ctx: &mut Ctx, kind: u8, index: u32) -> u32 {
    let base: u32 = match kind {
        0x00 => 0x495c04,
        0x01 => 0x495c10,
        0x02 => 0x495c30,
        0x03 => 0x495c50,
        0x04 => 0x495cec,
        0x05 => 0x495c80,
        0x06 => 0x495d6c,
        0x07 => 0x495d30,
        0x08 => 0x495cf8,
        0x09 => 0x495d8a,
        0x0a => 0x495d64,
        0x0b => 0x495d5c,
        0x0c => 0x495d8b,
        0x0d => 0x495c6c,
        0x0e => 0x495ca4,
        0x0f | 0x14 => 0x495d1c,
        0x10 => 0x495cd4,
        0x11 => 0x495ce8,
        0x12 => 0x495d48,
        0x13 => 0x495cbc,
        0x15 => 0x495cc8,
        _ => return index & 0xffff_ff00,
    };
    let offset = index & 0xffff;
    let at = base.wrapping_add(offset);
    // An index below 0, as `sites::scan` has them, is 0xffxx: 64 KB on, among the buildings.
    let v = table::byte(ctx, at).unwrap_or_else(|| ctx.rd8(at));
    (offset & 0xff00) | v as u32
}

/// Guest `0x41ac8b`: detects terrain markers on opposite sides of a tile. Opposite horizontal
/// neighbours return zero, opposite vertical neighbours return one, and every other case returns
/// `0xff`.
#[port(0x41ac8b, abi = "eax=tile:u16 -> eax", check = 0x3c25_13f3, clobbers = "eflags")]
pub fn terrain_connection_axis(ctx: &mut Ctx, tile: u16) -> u8 {
    let x = tile & 0xff;
    let y = tile >> 8;
    if x > 0 && is_terrain_marker(ctx, tile.wrapping_sub(1)) && is_terrain_marker(ctx, tile.wrapping_add(1)) {
        return 0;
    }
    if y > 0 && is_terrain_marker(ctx, tile.wrapping_sub(0x100)) && is_terrain_marker(ctx, tile.wrapping_add(0x100)) {
        return 1;
    }
    0xff
}

/// Guest `0x41aea4`: maps a building type to its classification flags; unclassified types return
/// zero.
#[port(0x41aea4, abi = "eax=kind:u8 -> eax", check = 0x5177_fd10, clobbers = "eflags")]
pub fn type_flags(_ctx: &mut Ctx, kind: u8) -> u32 {
    match kind {
        0x00 | 0x12 => 0x201,
        0x01 | 0x07 | 0x0e => 0x300,
        0x02 => 0x101,
        0x03 | 0x05 | 0x08 => 0x202,
        0x04 | 0x06 | 0x09 | 0x0c | 0x0f | 0x10 | 0x13 | 0x14 | 0x15 => 0x100,
        0x0d => 0x200,
        0x11 => 1,
        _ => 0,
    }
}

/// Guest `0x41b489`: finds the active building whose rectangular footprint contains `tile`, or
/// returns `0xffff`. The footprint starts at the building tile and uses its type's dimensions.
#[port(0x41b489, abi = "eax=tile:u16 -> eax", check = 0x0462_6e5f, clobbers = "eflags")]
pub fn find_at_tile(ctx: &mut Ctx, tile: u16) -> u32 {
    for id in 0..Building::COUNT {
        let building = Building::at(id);
        if building.state(ctx) == 0 {
            continue;
        }
        let ty = BuildingFootprint::at(building.kind(ctx) as u32);
        for y in 0..ty.height(ctx) {
            for x in 0..ty.width(ctx) {
                let candidate = building.tile(ctx) as u32 + ((y as u32) << 8) + x as u32;
                if candidate == tile as u32 {
                    return id;
                }
            }
        }
    }
    0xffff
}

/// Guest `0x41b54a`: decodes the building id stored for `tile`, or returns `0xffff` when the
/// tile's present bit is clear.
#[port(0x41b54a, abi = "eax=tile:u16 -> eax", check = 0xc8dd_ea16, clobbers = "eflags")]
pub fn at_tile(ctx: &mut Ctx, tile: u16) -> u16 {
    building_id_at_tile(ctx, tile)
}

/// Guest `0x41b663`: clears `clan`'s selected building id to `0xffff`.
#[port(0x41b663, abi = "eax=clan:u8", check = 0x769f_1ae0, clobbers = "eax, eflags")]
pub fn clear_selected(ctx: &mut Ctx, clan: u8) {
    CLAN_BUILDING.set(ctx, clan as u32, 0xffff);
}

/// Guest `0x41c18a`, with the register it returns: builds a mask from terrain markers to the left,
/// below, right and above a tile. A marked centre clears the mask; otherwise a nonzero mask is
/// decremented. AH receives the second marker and the upper 16 bits of EAX are preserved. Rust
/// callers use [`adjacency_mask`].
#[port(0x41c18a, abi = "eax=eax:u32 -> eax", check = 0x4a59_b94b, clobbers = "eflags")]
pub fn adjacency_mask_reg(ctx: &mut Ctx, eax: u32) -> u32 {
    let tile = eax as u16;
    let mut mask = 0u8;
    if is_terrain_marker(ctx, tile.wrapping_sub(1)) {
        mask |= 0x8;
    }
    if is_terrain_marker(ctx, tile.wrapping_add(0x100)) {
        mask |= 0x4;
    }
    if is_terrain_marker(ctx, tile.wrapping_add(1)) {
        mask |= 0x2;
    }
    if is_terrain_marker(ctx, tile.wrapping_sub(0x100)) {
        mask |= 0x1;
    }
    let marker = TERRAIN_MARKERS.get(ctx, 1);
    if terrain_byte(ctx, tile) == marker {
        mask = 0;
    } else if mask > 0 {
        mask = mask.wrapping_sub(1);
    }
    (eax & 0xffff_0000) | ((marker as u32) << 8) | mask as u32
}

/// The low-byte terrain adjacency mask for `tile`.
pub fn adjacency_mask(ctx: &mut Ctx, tile: u16) -> u8 {
    adjacency_mask_reg(ctx, tile as u32) as u8
}

/// Guest `0x41c652`, with the register it returns: whether progress equals the type's build time
/// in AL; the other bits retain `type * 13`. Rust callers use [`is_complete`].
#[port(0x41c652, abi = "eax=id:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn is_complete_reg(ctx: &mut Ctx, id: u16) -> u32 {
    let building = Building::at(id as u32);
    let kind = building.kind(ctx) as u32;
    let complete = building.progress(ctx) == BuildingType::at(kind).build_time(ctx);
    ((kind * 13) & !0xff) | complete as u32
}

/// Whether building `id`'s progress has reached its type's build time.
pub fn is_complete(ctx: &mut Ctx, id: u16) -> bool {
    is_complete_reg(ctx, id) & 0xff != 0
}

/// Guest `0x41c734`: the list of building type `entry` of clan `group` ([`ClanList`]).
#[port(0x41c734, abi = "eax=entry:u8, edx=group:u8 -> eax", check = 0x753e_2acc, clobbers = "edx, eflags")]
pub fn table_addr(_ctx: &mut Ctx, entry: u8, group: u8) -> List {
    List::Clan(ClanList::of(group, entry))
}

/// Guest `0x41d02b`: whether building `id` is under construction (owner 200).
#[port(0x41d02b, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn is_under_construction(ctx: &mut Ctx, id: u16) -> u8 {
    (Building::at(id as u32).owner(ctx) == OWNER_UNDER_CONSTRUCTION) as u8
}

pub mod area;
pub mod construction;
pub mod crew;
pub mod damage;
pub mod deposit;
pub mod draw;
pub mod eject;
pub mod events;
pub mod founding;
pub mod kind_step;
pub mod lifecycle;
pub mod orders;
pub mod overlay;
pub mod pass;
pub mod placement;
pub mod queue;
pub mod rally;
pub mod reset;
pub mod rise;
pub mod roster;
pub mod sites;
pub mod spawn;
pub mod status;
pub mod table;
pub mod threats;
pub mod tick;
pub mod tile_sprites;
pub mod traffic;
pub mod training;
pub mod upkeep;
pub mod wreck;

#[cfg(test)]
mod area_tests;
#[cfg(test)]
mod orders_tests;
#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod queue_tests;
#[cfg(test)]
mod rally_tests;
#[cfg(test)]
mod roster_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tile_sprites_tests;

#[cfg(test)]
mod helper_tests;

/// Guest `0x45d864`: the first active building slot whose kind (`kind`, AL) and owner (`owner`,
/// DL) match, or 0xffff when there is none. Slots are searched from 0.
#[port(0x45d864, abi = "eax=kind:u8, edx=owner:u8 -> eax", check = 0x4396_eacd, clobbers = "edx, eflags")]
pub fn find_kind_owner(ctx: &mut Ctx, kind: u8, owner: u8) -> u32 {
    for id in 0..1000u32 {
        if is_active(ctx, id as u16) != 0 {
            let b = Building::at(id);
            if b.kind(ctx) == kind && b.owner(ctx) == owner {
                return id;
            }
        }
    }
    0xffff
}

#[cfg(test)]
mod construction_tests;
#[cfg(test)]
mod crew_tests;
#[cfg(test)]
mod draw_tests;
#[cfg(test)]
mod events_tests;
#[cfg(test)]
mod kind_step_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod misc_tests;
#[cfg(test)]
mod table_tests;
#[cfg(test)]
pub(crate) mod test_world;
#[cfg(test)]
mod threats_tests;
#[cfg(test)]
mod tick_tests;
#[cfg(test)]
mod traffic_tests;
#[cfg(test)]
mod training_tests;
#[cfg(test)]
mod wreck_tests;
