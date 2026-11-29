//! Buildings (the entity table, [`crate::layout::buildings`]) and their type data.

use crate::diplomacy;
use crate::layout::buildings::{
    BUILDING_COUNTS, BUILDING_TABLE_4DD6E8, BUILDING_TYPE_ENABLED, Building, BuildingType, OWNER_UNDER_CONSTRUCTION,
    SELECTED_BUILDING, TYPE_10_TABLE, TYPE_10_VALUE, TYPE_11_TABLE, TYPE_11_VALUE, TYPE_18_COUNTS,
};
use crate::layout::economy::Storage;
use crate::layout::map::{TERRAIN_MAP_PTR, TERRAIN_MARKERS, TILE_BUILDINGS_PTR};
use crate::port::{Ctx, Mem, port};
use rl_mem::x86::flags;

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

/// Guest `0x418a74`: address of the dword at +0x0c in building `id`'s record.
#[port(0x418a74, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn field_0c_addr(_ctx: &mut Ctx, id: u16) -> u32 {
    Building::at(id as u32).addr.wrapping_add(0x0c)
}

/// Guest `0x418ad3`: sets the per-clan byte for building `kind` to one.
#[port(0x418ad3, abi = "eax=clan:u8, edx=kind:u8", check = 0x1758_9085, clobbers = "eax, edx, eflags")]
pub fn enable_type(ctx: &mut Ctx, clan: u8, kind: u8) {
    BUILDING_TYPE_ENABLED.set(ctx, clan as u32 * 22 + kind as u32, 1);
}

/// Guest `0x418af7`: address of byte +0x13 in a building type record.
#[port(0x418af7, abi = "eax=kind:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn type_field_13_addr(_ctx: &mut Ctx, kind: u8) -> u32 {
    BuildingType::at(kind as u32).addr.wrapping_add(0x13)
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
    ctx.rd8(TERRAIN_MAP_PTR.get(ctx).wrapping_add(tile as u32))
}

fn is_terrain_marker(ctx: &mut Ctx, tile: u16) -> bool {
    let value = terrain_byte(ctx, tile);
    value == TERRAIN_MARKERS.get(ctx, 0) || value == TERRAIN_MARKERS.get(ctx, 1)
}

fn building_id_at_tile(ctx: &mut Ctx, tile: u16) -> u16 {
    let addr = TILE_BUILDINGS_PTR.get(ctx).wrapping_add(tile as u32 * 2);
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
        building.set_scan_count(ctx, building.scan_count(ctx).wrapping_add(1));
    }
}

/// Guest `0x4193d4`: scans outward from a tile through the second terrain marker, first backwards
/// and then forwards. The building's +0x7c word selects horizontal (zero) or vertical scanning;
/// every visited tile with a building increments that building's +0x76 byte.
#[port(0x4193d4, abi = "eax=tile:u16, edx=id:u16", check = 0x0e7d_077a, clobbers = "eax, edx, eflags")]
pub fn scan_terrain(ctx: &mut Ctx, mut tile: u16, id: u16) {
    let marker = TERRAIN_MARKERS.get(ctx, 1);
    if Building::at(id as u32).scan_axis(ctx) == 0 {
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
    SELECTED_BUILDING.get(ctx, clan as u32)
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
    ((building.addr - Building::BASE) & !0xff) | building.kind(ctx) as u32
}

/// The type of building `id`.
pub fn kind_value(ctx: &mut Ctx, id: u16) -> u8 {
    kind(ctx, id) as u8
}

/// The owner of building `id` ([`Building::owner`]). The original computes the record address
/// in EAX and loads the byte into AL, so the upper bytes of EAX hold the address and the flags
/// come from adding the table base. Ids are not range-checked (`0xffff` reads the zero pages).
#[port(0x41a08c, abi = "eax=id:u16 -> eax, flags", check = 0x1fd0_6a96)]
pub fn owner(ctx: &mut Ctx, id: u16) -> (u32, u32) {
    let offset = id as u32 * Building::STRIDE;
    let rec = Building::at(id as u32);
    ((rec.addr & !0xff) | rec.owner(ctx) as u32, flags::add32(offset, Building::BASE))
}

/// Guest `0x41a61c`: whether a building is hostile to `clan`: it is neither under construction nor
/// owned by a clan that `clan` regards as an ally.
#[port(0x41a61c, abi = "eax=id:u16, edx=clan:u8 -> eax", check = 0x48d3_31d9, clobbers = "edx, eflags")]
pub fn is_enemy(ctx: &mut Ctx, id: u16, clan: u8) -> u8 {
    let owner = Building::at(id as u32).owner(ctx);
    (owner != OWNER_UNDER_CONSTRUCTION && !diplomacy::allied(ctx, owner, clan)) as u8
}

/// Guest `0x41a65c`: sets the byte at +0x75 in building `id`'s record.
#[port(0x41a65c, abi = "eax=id:u16, edx=value:u8", check = 0x48d3_31d9, clobbers = "eax, edx, eflags")]
pub fn set_flag_75(ctx: &mut Ctx, id: u16, value: u8) {
    Building::at(id as u32).set_flag_75(ctx, value);
}

/// Guest `0x41a6ec`, with the register it returns: the state of building `id` in AL and its record
/// address in the other bytes. Rust callers use [`state_value`].
#[port(0x41a6ec, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn state(ctx: &mut Ctx, id: u16) -> u32 {
    let building = Building::at(id as u32);
    (building.addr & !0xff) | building.state(ctx) as u32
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
        SELECTED_BUILDING.set(ctx, clan, 0xffff);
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
        b.set_flag_75(ctx, 0);
        b.set_scan_count(ctx, 0);
        b.set_field_7b(ctx, 0xff);
        b.set_scan_axis(ctx, 0);
        b.set_field_90(ctx, 0);
        b.set_field_7e(ctx, 0);
        b.set_field_80(ctx, 0);
        b.set_field_82(ctx, 0);
        b.set_field_84(ctx, 200);
        b.set_training_progress_block(ctx, 0);
        b.set_field_78(ctx, 0xffff);
        b.set_field_86(ctx, 0xffff);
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
    (building.addr & 0xffff_0000) | building.alternate_progress(ctx) as u32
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
    let ty = BuildingType::at(kind as u32);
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

/// Guest `0x41aace`: copies the building-type words at +0x0c, +0x0e and +0x10 to EDX, EBX and
/// ECX respectively.
#[port(
    0x41aace,
    abi = "eax=kind:u8, edx=field_0c:u32, ebx=field_0e:u32, ecx=field_10:u32",
    check = 0x2fe4_e24e,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn type_fields(ctx: &mut Ctx, kind: u8, field_0c: u32, field_0e: u32, field_10: u32) {
    let ty = BuildingType::at(kind as u32);
    ctx.wr16(field_0c, ty.field_0c(ctx));
    ctx.wr16(field_0e, ty.field_0e(ctx));
    ctx.wr16(field_10, ty.field_10(ctx));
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
    (offset & 0xff00) | ctx.rd8(base.wrapping_add(offset)) as u32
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
        let ty = BuildingType::at(building.kind(ctx) as u32);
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
    SELECTED_BUILDING.set(ctx, clan as u32, 0xffff);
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

/// Guest `0x41c734`: address of an entry in the table at 0x4dd6e8, with strides 0x68 and 0x8f0.
#[port(0x41c734, abi = "eax=entry:u8, edx=group:u8 -> eax", check = 0x753e_2acc, clobbers = "edx, eflags")]
pub fn table_addr(_ctx: &mut Ctx, entry: u8, group: u8) -> u32 {
    BUILDING_TABLE_4DD6E8.wrapping_add(group as u32 * 0x8f0).wrapping_add(entry as u32 * 0x68)
}

/// Guest `0x41d02b`: whether building `id` is under construction (owner 200).
#[port(0x41d02b, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn is_under_construction(ctx: &mut Ctx, id: u16) -> u8 {
    (Building::at(id as u32).owner(ctx) == OWNER_UNDER_CONSTRUCTION) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::players::{PLAYERS_PTR, player};
    use crate::port::testing::FlatBackend;

    const TERRAIN: u32 = 0x60_0000;
    const TILE_BUILDINGS: u32 = 0x61_0000;

    fn terrain_setup(ctx: &mut Ctx) {
        TERRAIN_MAP_PTR.set(ctx, TERRAIN);
        TILE_BUILDINGS_PTR.set(ctx, TILE_BUILDINGS);
        TERRAIN_MARKERS.set(ctx, 0, 0x40);
        TERRAIN_MARKERS.set(ctx, 1, 0x42);
    }

    fn set_tile_building(ctx: &mut Ctx, tile: u16, id: u16) {
        ctx.wr16(TILE_BUILDINGS + tile as u32 * 2, 0x8000 | (id << 5));
    }

    #[test]
    fn guarded_kind_keeps_the_record_offset_and_rejects_invalid_ids() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        Building::at(1).set_kind(&mut ctx, 7);
        assert_eq!(kind(&mut ctx, 1), (Building::STRIDE & !0xff) | 7);
        assert_eq!(kind(&mut ctx, 0xffff), 0xffff);
        assert_eq!(kind(&mut ctx, 1000), 0x03ff);
    }

    #[test]
    fn type_value_preserves_only_the_documented_upper_bits() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        TYPE_10_TABLE.set(&mut ctx, 3, 7);
        TYPE_10_VALUE.set(&mut ctx, 9);
        assert_eq!(type_value_reg(&mut ctx, 0x1234_560a, 1, 3), 7);
        assert_eq!(type_value_reg(&mut ctx, 0x1234_560a, 3, 3), 0x1234_0009);
        assert_eq!(type_value_reg(&mut ctx, 0x1234_560a, 2, 3), 0);
    }

    #[test]
    fn horizontal_scan_counts_each_connected_building_tile() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        terrain_setup(&mut ctx);
        Building::at(7).set_scan_axis(&mut ctx, 0);
        Building::at(5).set_scan_count(&mut ctx, 250);
        for tile in 0x0200..=0x0203u16 {
            ctx.wr8(TERRAIN + tile as u32, 0x42);
            set_tile_building(&mut ctx, tile, 5);
        }
        scan_terrain(&mut ctx, 0x0202, 7);
        assert_eq!(Building::at(5).scan_count(&ctx), 254);
    }

    #[test]
    fn vertical_scan_counts_each_connected_building_tile() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        terrain_setup(&mut ctx);
        Building::at(7).set_scan_axis(&mut ctx, 1);
        Building::at(5).set_scan_count(&mut ctx, 250);
        for tile in [0x0002u16, 0x0102, 0x0202, 0x0302] {
            ctx.wr8(TERRAIN + tile as u32, 0x42);
            set_tile_building(&mut ctx, tile, 5);
        }
        scan_terrain(&mut ctx, 0x0202, 7);
        assert_eq!(Building::at(5).scan_count(&ctx), 254);
    }

    #[test]
    fn terrain_axes_and_adjacency_cover_the_unscanned_paths() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        terrain_setup(&mut ctx);
        for tile in [0x0201u16, 0x0203] {
            ctx.wr8(TERRAIN + tile as u32, 0x40);
        }
        assert_eq!(terrain_connection_axis(&mut ctx, 0x0202), 0);
        for tile in [0x0405u16, 0x0605] {
            ctx.wr8(TERRAIN + tile as u32, 0x42);
        }
        assert_eq!(terrain_connection_axis(&mut ctx, 0x0505), 1);
        assert_eq!(terrain_connection_axis(&mut ctx, 0x0808), 0xff);

        ctx.wr8(TERRAIN + 0x0908, 0x42);
        ctx.wr8(TERRAIN + 0x0a09, 0x40);
        ctx.wr8(TERRAIN + 0x090a, 0x42);
        ctx.wr8(TERRAIN + 0x0809, 0x42);
        assert_eq!(adjacency_mask_reg(&mut ctx, 0x1234_0909), 0x1234_420e);
        ctx.wr8(TERRAIN + 0x0909, 0x42);
        assert_eq!(adjacency_mask(&mut ctx, 0x0909), 0);
    }

    #[test]
    fn table_address_uses_both_strides() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        assert_eq!(table_addr(&mut ctx, 3, 2), BUILDING_TABLE_4DD6E8 + 2 * 0x8f0 + 3 * 0x68);
    }

    const SEQUENCE_BASES: [(u8, u32); 22] = [
        (0x00, 0x495c04),
        (0x01, 0x495c10),
        (0x02, 0x495c30),
        (0x03, 0x495c50),
        (0x04, 0x495cec),
        (0x05, 0x495c80),
        (0x06, 0x495d6c),
        (0x07, 0x495d30),
        (0x08, 0x495cf8),
        (0x09, 0x495d8a),
        (0x0a, 0x495d64),
        (0x0b, 0x495d5c),
        (0x0c, 0x495d8b),
        (0x0d, 0x495c6c),
        (0x0e, 0x495ca4),
        (0x0f, 0x495d1c),
        (0x10, 0x495cd4),
        (0x11, 0x495ce8),
        (0x12, 0x495d48),
        (0x13, 0x495cbc),
        (0x14, 0x495d1c),
        (0x15, 0x495cc8),
    ];

    #[test]
    fn static_tables_and_address_helpers() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let sprites = [(0u8, 0x08b2), (1, 0x0952), (2, 0x0d12), (3, 0x0de2), (4, 0x0b02), (5, 0x06e2), (6, 0x0c22)]
            .into_iter()
            .chain([(7, 0x0602), (8, 0x0a32), (9, 0x0762), (10, 0x07e2), (0x14, 0x15f5), (0x15, 0x1475)])
            .chain([(0x16, 0x1775), (0x17, 0x18f5), (0x18, 0x1a75), (0x19, 0x0f62), (0x0b, 0x08b2), (0xff, 0x08b2)]);
        for (kind, expected) in sprites {
            assert_eq!(sprite_base(&mut ctx, kind), expected, "kind {kind:#x}");
        }
        let flags = [(0u8, 0x201u32), (0x12, 0x201), (1, 0x300), (7, 0x300), (0x0e, 0x300), (2, 0x101), (3, 0x202)]
            .into_iter()
            .chain([(5, 0x202), (8, 0x202), (4, 0x100), (6, 0x100), (9, 0x100), (0x0c, 0x100), (0x0f, 0x100)])
            .chain([(0x10, 0x100), (0x13, 0x100), (0x14, 0x100), (0x15, 0x100), (0x0d, 0x200), (0x11, 1), (0x0a, 0)]);
        for (kind, expected) in flags {
            assert_eq!(type_flags(&mut ctx, kind), expected, "kind {kind:#x}");
        }
        assert_eq!(field_0c_addr(&mut ctx, 2), 0x49a0c8 + 2 * 0x114 + 0x0c);
        assert_eq!(type_field_13_addr(&mut ctx, 2), 0x495d8c + 2 * 0x34 + 0x13);
        enable_type(&mut ctx, 2, 5);
        assert_eq!(BUILDING_TYPE_ENABLED.get(&ctx, 2 * 22 + 5), 1);
        assert_eq!(BUILDING_TYPE_ENABLED.get(&ctx, 2 * 22 + 4), 0);
        TYPE_11_TABLE.set(&mut ctx, 4, 6);
        TYPE_11_VALUE.set(&mut ctx, 8);
        assert_eq!(type_value_reg(&mut ctx, 0xabcd_000b, 1, 4), 6);
        assert_eq!(type_value_reg(&mut ctx, 0xabcd_000b, 3, 0), 0xabcd_0008);
    }

    #[test]
    fn sequence_bytes_use_each_types_base() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        for (kind, base) in SEQUENCE_BASES {
            ctx.wr8(base + 3, base as u8);
            assert_eq!(sequence_byte_reg(&mut ctx, kind, 3), base & 0xff);
        }
        ctx.wr8(0x495c04 + 0x1203, 0xab);
        assert_eq!(sequence_byte_reg(&mut ctx, 0, 0x1203), 0x12ab);
        assert_eq!(sequence_byte_reg(&mut ctx, 0x16, 0x1234_5678), 0x1234_5600);
    }

    #[test]
    fn building_field_accessors() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let base = Building::BASE;
        Building::at(1).set_kind(&mut ctx, 7);
        assert_eq!(kind_value(&mut ctx, 1), 7);
        Building::at(3).set_owner(&mut ctx, 4);
        let (eax, fl) = owner(&mut ctx, 3);
        assert_eq!(eax, ((base + 3 * 0x114) & !0xff) | 4);
        assert_eq!(fl, flags::add32(3 * 0x114, base));
        Building::at(3).set_state(&mut ctx, 3);
        assert_eq!(state(&mut ctx, 3), ((base + 3 * 0x114) & !0xff) | 3);
        assert_eq!(state_value(&mut ctx, 3), 3);
        assert_eq!((is_state_3(&mut ctx, 3), is_active(&mut ctx, 3)), (1, 1));
        Building::at(3).set_state(&mut ctx, 5);
        assert_eq!((is_state_3(&mut ctx, 3), is_active(&mut ctx, 3)), (0, 1));
        assert_eq!(is_active(&mut ctx, 4), 0);
        assert_eq!(is_under_construction(&mut ctx, 3), 0);
        Building::at(3).set_owner(&mut ctx, 200);
        assert_eq!(is_under_construction(&mut ctx, 3), 1);
        set_flag_75(&mut ctx, 3, 9);
        assert_eq!(Building::at(3).flag_75(&ctx), 9);
        Building::at(6).set_kind(&mut ctx, 3);
        Building::at(7).set_kind(&mut ctx, 4);
        Building::at(8).set_kind(&mut ctx, 5);
        assert_eq!([6, 7, 8].map(|id| is_type_3_or_4(&mut ctx, id)), [1, 1, 0]);
        Building::at(999).set_tile(&mut ctx, 0x0507);
        assert_eq!(tile_reg(&mut ctx, 999), 0x0001_0507);
        assert_eq!(tile(&mut ctx, 999), 0x0507);
        SELECTED_BUILDING.set(&mut ctx, 2, 9);
        assert_eq!(selected(&mut ctx, 2), 9);
        clear_selected(&mut ctx, 2);
        assert_eq!(selected(&mut ctx, 2), 0xffff);
    }

    #[test]
    fn enemy_depends_on_construction_and_alliance() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        PLAYERS_PTR.set(&mut ctx, 0x62_0000);
        player(&ctx, 2).set_ally_mask(&mut ctx, 0b0001);
        Building::at(1).set_owner(&mut ctx, 2);
        Building::at(2).set_owner(&mut ctx, 3);
        Building::at(3).set_owner(&mut ctx, OWNER_UNDER_CONSTRUCTION);
        assert_eq!(is_enemy(&mut ctx, 1, 0), 0, "clan 2 allies clan 0");
        assert_eq!(is_enemy(&mut ctx, 1, 1), 1);
        assert_eq!(is_enemy(&mut ctx, 2, 0), 1);
        assert_eq!(is_enemy(&mut ctx, 3, 1), 0, "under construction is never hostile");
    }

    #[test]
    fn refresh_counts_tallies_active_buildings_per_clan() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        BUILDING_COUNTS.set(&mut ctx, 5, 9);
        for (id, state, owner, kind) in [(0u32, 2u8, 1u8, 3u8), (1, 4, 1, 3), (2, 0, 1, 3), (3, 5, 2, 0x12)] {
            let building = Building::at(id);
            building.set_state(&mut ctx, state);
            building.set_owner(&mut ctx, owner);
            building.set_kind(&mut ctx, kind);
        }
        refresh_counts(&mut ctx);
        assert_eq!(BUILDING_COUNTS.get(&ctx, 5), 0, "stale count cleared");
        assert_eq!(BUILDING_COUNTS.get(&ctx, 22 + 3), 2);
        assert_eq!(BUILDING_COUNTS.get(&ctx, 2 * 22 + 0x12), 1);
        assert_eq!(Storage::at(1).count(&ctx), 2);
        assert_eq!(TYPE_18_COUNTS.get(&ctx, 2), 1);
        assert_eq!(TYPE_18_COUNTS.get(&ctx, 1), 0);
    }

    #[test]
    fn reset_initialises_every_slot() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        Building::at(999).set_state(&mut ctx, 4);
        Building::at(999).set_kind(&mut ctx, 6);
        BUILDING_COUNTS.set(&mut ctx, 87, 3);
        reset(&mut ctx);
        let last = Building::at(999);
        assert_eq!(last.state(&ctx), 0);
        assert_eq!(last.owner(&ctx), 0xff);
        assert_eq!(last.field_84(&ctx), 200);
        assert_eq!(last.field_78(&ctx), 0xffff);
        assert_eq!(last.field_8a(&ctx), 1);
        assert_eq!(last.kind(&ctx), 6, "type is not reset");
        assert_eq!(BUILDING_COUNTS.get(&ctx, 87), 0);
        assert_eq!(SELECTED_BUILDING.get(&ctx, 3), 0xffff);
    }

    #[test]
    fn progress_percentages_and_footprints() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        BuildingType::at(2).set_build_time(&mut ctx, 150);
        BuildingType::at(2).set_width(&mut ctx, 2);
        BuildingType::at(2).set_height(&mut ctx, 2);
        let building = Building::at(4);
        building.set_kind(&mut ctx, 2);
        building.set_progress(&mut ctx, 101);
        building.set_alternate_progress(&mut ctx, 75);
        assert_eq!(build_percent(&mut ctx, 4), 134, "101 * 200 / 150 truncated");
        assert_eq!(alternate_build_percent(&mut ctx, 4), 100);
        assert_eq!(alternate_progress_reg(&mut ctx, 4), ((0x49a0c8 + 4 * 0x114) & 0xffff_0000) | 75);
        assert_eq!(alternate_progress(&mut ctx, 4), 75);
        assert!(!is_complete(&mut ctx, 4));
        building.set_progress(&mut ctx, 150);
        assert!(is_complete(&mut ctx, 4));
        assert_eq!(is_complete_reg(&mut ctx, 4), 1);
        BuildingType::at(20).set_build_time(&mut ctx, 150);
        Building::at(5).set_kind(&mut ctx, 20);
        assert_eq!(is_complete_reg(&mut ctx, 5), 0x100, "20 * 13 = 260 keeps bit 8");

        BuildingType::at(4).set_width(&mut ctx, 3);
        BuildingType::at(4).set_height(&mut ctx, 5);
        type_dimensions(&mut ctx, 0x63_0000, 0x63_0004, 4);
        assert_eq!((ctx.rd16(0x63_0000), ctx.rd16(0x63_0004)), (3, 5));
        BuildingType::at(4).set_field_0c(&mut ctx, 11);
        BuildingType::at(4).set_field_0e(&mut ctx, 12);
        BuildingType::at(4).set_field_10(&mut ctx, 13);
        type_fields(&mut ctx, 4, 0x63_0010, 0x63_0014, 0x63_0018);
        assert_eq!([0x10, 0x14, 0x18].map(|o| ctx.rd16(0x63_0000 + o)), [11, 12, 13]);

        building.set_state(&mut ctx, 2);
        building.set_tile(&mut ctx, 0x0305);
        assert_eq!(find_at_tile(&mut ctx, 0x0406), 4);
        assert_eq!(find_at_tile(&mut ctx, 0x0407), 0xffff, "outside the 2x2 footprint");
    }

    #[test]
    #[should_panic(expected = "divide error")]
    fn zero_build_time_is_a_divide_error() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        build_percent(&mut ctx, 0);
    }

    #[test]
    fn scans_stop_at_the_first_unmarked_tile() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        terrain_setup(&mut ctx);
        Building::at(7).set_scan_axis(&mut ctx, 0);
        for tile in 0x0203..=0x0205u16 {
            ctx.wr8(TERRAIN + tile as u32, 0x42);
            set_tile_building(&mut ctx, tile, 5);
        }
        scan_terrain(&mut ctx, 0x0204, 7);
        assert_eq!(Building::at(5).scan_count(&ctx), 3);
        Building::at(7).set_scan_axis(&mut ctx, 1);
        for tile in [0x0302u16, 0x0402, 0x0502] {
            ctx.wr8(TERRAIN + tile as u32, 0x42);
            set_tile_building(&mut ctx, tile, 6);
        }
        scan_terrain(&mut ctx, 0x0402, 7);
        assert_eq!(Building::at(6).scan_count(&ctx), 3);
        assert_eq!(at_tile(&mut ctx, 0x0402), 6);
        assert_eq!(at_tile(&mut ctx, 0x0999), 0xffff, "present bit clear");
    }
}
