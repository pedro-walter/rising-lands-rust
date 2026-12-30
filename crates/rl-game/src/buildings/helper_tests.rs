use super::*;
use crate::layout::players::player;
use crate::port::testing::FlatBackend;

const TERRAIN: u32 = 0x60_0000;
const TILE_BUILDINGS: u32 = 0x61_0000;

fn terrain_setup(ctx: &mut Ctx) {
    TILE_CLASS_PTR.set(ctx, TERRAIN);
    TILE_OCCUPANT_PTR.set(ctx, TILE_BUILDINGS);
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
    Building::at(7).set_field_7c(&mut ctx, 0);
    Building::at(5).set_level(&mut ctx, 250);
    for tile in 0x0200..=0x0203u16 {
        ctx.wr8(TERRAIN + tile as u32, 0x42);
        set_tile_building(&mut ctx, tile, 5);
    }
    scan_terrain(&mut ctx, 0x0202, 7);
    assert_eq!(Building::at(5).level(&ctx), 254);
}

#[test]
fn vertical_scan_counts_each_connected_building_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    terrain_setup(&mut ctx);
    Building::at(7).set_field_7c(&mut ctx, 1);
    Building::at(5).set_level(&mut ctx, 250);
    for tile in [0x0002u16, 0x0102, 0x0202, 0x0302] {
        ctx.wr8(TERRAIN + tile as u32, 0x42);
        set_tile_building(&mut ctx, tile, 5);
    }
    scan_terrain(&mut ctx, 0x0202, 7);
    assert_eq!(Building::at(5).level(&ctx), 254);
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
    assert_eq!(table_addr(&mut ctx, 3, 2), List::from_address(ClanList::BASE + 2 * 0x8f0 + 3 * 0x68));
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
    assert_eq!(field_0c_addr(&mut ctx, 2).address(&ctx), 0x49a0c8 + 2 * 0x114 + 0x0c);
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
    assert_eq!(Building::at(3).level_rising(&ctx), 9);
    Building::at(6).set_kind(&mut ctx, 3);
    Building::at(7).set_kind(&mut ctx, 4);
    Building::at(8).set_kind(&mut ctx, 5);
    assert_eq!([6, 7, 8].map(|id| is_type_3_or_4(&mut ctx, id)), [1, 1, 0]);
    Building::at(999).set_tile(&mut ctx, 0x0507);
    assert_eq!(tile_reg(&mut ctx, 999), 0x0001_0507);
    assert_eq!(tile(&mut ctx, 999), 0x0507);
    CLAN_BUILDING.set(&mut ctx, 2, 9);
    assert_eq!(selected(&mut ctx, 2), 9);
    clear_selected(&mut ctx, 2);
    assert_eq!(selected(&mut ctx, 2), 0xffff);
}

#[test]
fn enemy_depends_on_construction_and_alliance() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    crate::players::alloc_players(&mut ctx);
    player(2).set_ally_mask(&mut ctx, 0b0001);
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
    assert_eq!(last.link(&ctx), 0xffff);
    assert_eq!(last.field_8a(&ctx), 1);
    assert_eq!(last.kind(&ctx), 6, "type is not reset");
    assert_eq!(BUILDING_COUNTS.get(&ctx, 87), 0);
    assert_eq!(CLAN_BUILDING.get(&ctx, 3), 0xffff);
}

#[test]
fn progress_percentages_and_footprints() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    BuildingType::at(2).set_build_time(&mut ctx, 150);
    BuildingFootprint::at(2).set_width(&mut ctx, 2);
    BuildingFootprint::at(2).set_height(&mut ctx, 2);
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

    BuildingFootprint::at(4).set_width(&mut ctx, 3);
    BuildingFootprint::at(4).set_height(&mut ctx, 5);
    type_dimensions(&mut ctx, 0x63_0000, 0x63_0004, 4);
    assert_eq!((ctx.rd16(0x63_0000), ctx.rd16(0x63_0004)), (3, 5));
    BuildingType::at(4).set_field_08(&mut ctx, 11);
    BuildingType::at(4).set_field_0a(&mut ctx, 12);
    BuildingType::at(4).set_field_0c(&mut ctx, 13);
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
    Building::at(7).set_field_7c(&mut ctx, 0);
    for tile in 0x0203..=0x0205u16 {
        ctx.wr8(TERRAIN + tile as u32, 0x42);
        set_tile_building(&mut ctx, tile, 5);
    }
    scan_terrain(&mut ctx, 0x0204, 7);
    assert_eq!(Building::at(5).level(&ctx), 3);
    Building::at(7).set_field_7c(&mut ctx, 1);
    for tile in [0x0302u16, 0x0402, 0x0502] {
        ctx.wr8(TERRAIN + tile as u32, 0x42);
        set_tile_building(&mut ctx, tile, 6);
    }
    scan_terrain(&mut ctx, 0x0402, 7);
    assert_eq!(Building::at(6).level(&ctx), 3);
    assert_eq!(at_tile(&mut ctx, 0x0402), 6);
    assert_eq!(at_tile(&mut ctx, 0x0999), 0xffff, "present bit clear");
}
