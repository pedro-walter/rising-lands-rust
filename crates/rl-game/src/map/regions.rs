//! Numbering the connected regions of the map (P3-016).

use crate::crt::string::memset;
use crate::layout::buildings::{Building, in_old_tables};
use crate::layout::map::{
    FILL_MAP_PTR, MAP_HEIGHT, MAP_WIDTH, REGION_IDENTITY, REGION_ONES, TILE_FLAGS_PTR, TILE_OCCUPANT_PTR,
};
use crate::layout::units::{SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, SELECTION_VALUE, Unit, unit};
use crate::layout::waves::SPAWN_TEST;
use crate::map::tile_flag;
use crate::memory::{alloc_block_locked, free_locked_inline};
use crate::port::{ByAddress, Ctx, FromReg, IntoReg, Mem, port};
use crate::units::table::in_old_table;

/// Tiles in the map arrays (256 by 256).
const TILES: u32 = 0x10000;
/// Bytes of the work stack: 0x80000 entries of one tile word.
const STACK_BYTES: u32 = 0x10_0000;

/// Guest `0x42ee1c`: clears the unit selection ([`SELECTED_UNIT`] to `0xffff`, its companions to
/// 0), the fill map and the tables [`REGION_ONES`] and [`REGION_IDENTITY`], and the occupant word
/// of every tile; then numbers the regions. A scratch copy of the tile flags (bit 0, cleared where
/// [`tile_flag`] is 0) is flooded from each tile whose occupant word is still 0, with the next
/// region number written to the occupant of every tile reached: four neighbours always, the
/// diagonals as well from a seed whose copy is 0. A tile counts as reached only when its copy
/// equals the seed's. Afterwards the tiles outside the map (columns from the map width, in the
/// rows inside it, and all the rows below) get occupant 0 and flags 1. The original leaves AL at 1
/// when fewer than 0x4000 regions were found (0 otherwise, and when the scratch copy cannot be
/// allocated); nothing reads it.
#[port(0x42ee1c, frame = 0x38, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn number_regions(ctx: &mut Ctx) {
    SELECTION_FLAG_A.set(ctx, 0);
    SELECTION_FLAG_B.set(ctx, 0);
    SELECTION_VALUE.set(ctx, 0);
    SELECTED_UNIT.set(ctx, 0xffff);
    let fill = FILL_MAP_PTR.get(ctx);
    memset(ctx, fill, 0, TILES);
    memset(ctx, REGION_ONES, 1, 0x100);
    ctx.wr8(REGION_IDENTITY.addr, 0xff);
    for i in 1..0x100u32 {
        ctx.wr8(REGION_IDENTITY.addr + i, i as u8);
    }
    let occupant = TILE_OCCUPANT_PTR.get(ctx);
    memset(ctx, occupant, 0, TILES * 2);
    let copy = alloc_block_locked(ctx, TILES);
    if copy == 0 {
        return;
    }
    let flags = TILE_FLAGS_PTR.get(ctx);
    for i in 0..TILES {
        let v = ctx.rd8(flags.wrapping_add(i)) & 1;
        ctx.wr8(copy.wrapping_add(i), v);
    }
    for i in 0..TILES {
        if tile_flag(ctx, i) & 0xff == 0 {
            ctx.wr8(copy.wrapping_add(i), 0);
        }
    }
    let mut count: u32 = 0;
    for seed in 0..TILES {
        if ctx.rd16(occupant.wrapping_add(seed * 2)) != 0 {
            continue;
        }
        count = count.wrapping_add(1);
        let region = count as u16;
        let bottom = alloc_block_locked(ctx, STACK_BYTES);
        ctx.wr16(bottom, seed as u16);
        let mut top = bottom.wrapping_add(2);
        let seed_value = ctx.rd8(copy.wrapping_add(seed));
        while top != bottom {
            top = top.wrapping_sub(2);
            let tile = ctx.rd16(top);
            let at = tile as u32;
            if ctx.rd8(copy.wrapping_add(at)) != seed_value {
                continue;
            }
            let slot = occupant.wrapping_add(at * 2);
            if ctx.rd16(slot) != 0 {
                continue;
            }
            ctx.wr16(slot, region);
            let (x, y) = (tile & 0xff, tile >> 8);
            let mut push = |ctx: &mut Ctx, v: u16| {
                ctx.wr16(top, v);
                top = top.wrapping_add(2);
            };
            if x >= 1 {
                push(ctx, tile.wrapping_sub(1));
            }
            if x <= 0xfe {
                push(ctx, tile.wrapping_add(1));
            }
            if y <= 0xfe {
                push(ctx, tile.wrapping_add(0x100));
            }
            if y >= 1 {
                push(ctx, tile.wrapping_sub(0x100));
            }
            if seed_value != 0 {
                continue;
            }
            if x >= 1 && y >= 1 {
                push(ctx, tile.wrapping_sub(0x101));
            }
            if x >= 1 && y <= 0xfe {
                push(ctx, tile.wrapping_add(0xff));
            }
            if x <= 0xfe && y >= 1 {
                push(ctx, tile.wrapping_sub(0xff));
            }
            if x <= 0xfe && y <= 0xfe {
                push(ctx, tile.wrapping_add(0x101));
            }
        }
        free_locked_inline(ctx, bottom);
    }
    for y in 0..0x100u32 {
        let first = if y < MAP_HEIGHT.get(ctx) as u32 { MAP_WIDTH.get(ctx) as u32 } else { 0 };
        for x in first..0x100 {
            let tile = x + y * 0x100;
            ctx.wr16(occupant.wrapping_add(tile * 2), 0);
            ctx.wr8(flags.wrapping_add(tile), 1);
        }
    }
    free_locked_inline(ctx, copy);
}

/// The four step directions of the region updates: facings 1, 5, 9 and 13 of the facing step
/// table (`i32` dx at +0, dy at +4, 8 bytes per facing).
const FACING_STEPS: u32 = 0x496308;

/// The neighbour of `(x, y)` in direction `k` (0-3), or `None` when it lies off the map (or is
/// tile 0xffff).
fn neighbour(ctx: &Ctx, x: i32, y: i32, k: u32) -> Option<u32> {
    let step = FACING_STEPS + (1 + 4 * k) * 8;
    let nx = x.wrapping_add(ctx.rd32(step) as i32);
    let ny = y.wrapping_add(ctx.rd32(step + 4) as i32);
    let (w, h) = (MAP_WIDTH.get(ctx) as i32, MAP_HEIGHT.get(ctx) as i32);
    if nx < 0 || nx > w - 1 || ny < 0 || ny > h - 1 {
        return None;
    }
    let t = ((ny << 8).wrapping_add(nx) as u32) & 0xffff;
    (t != 0xffff).then_some(t)
}

/// The fill-map bytes of the four neighbours of `tile` (0 off the map).
fn neighbour_regions(ctx: &Ctx, tile: u16) -> [u8; 4] {
    let (x, y) = ((tile & 0xff) as i32, (tile >> 8) as i32);
    let map = FILL_MAP_PTR.get(ctx);
    let mut out = [0u8; 4];
    for (k, o) in out.iter_mut().enumerate() {
        if let Some(t) = neighbour(ctx, x, y, k as u32) {
            *o = ctx.rd8(map.wrapping_add(t));
        }
    }
    out
}

/// Takes a free region number from the list in [`REGION_IDENTITY`] (entry 0 the count, entries
/// 1.. the numbers; [`REGION_ONES`] marks the free ones), or 0 when the list is empty.
fn take_region(ctx: &mut Ctx) -> u8 {
    let n = REGION_IDENTITY.get(ctx, 0);
    if n == 0 {
        return 0;
    }
    let v = REGION_IDENTITY.get(ctx, n as u32);
    ctx.wr8(REGION_ONES + v as u32, 0);
    REGION_IDENTITY.set(ctx, 0, n.wrapping_sub(1));
    v
}

/// Gives the region numbers in `regions` back to the free list: each non-zero one not yet free,
/// while the list holds fewer than 0xff.
fn release_regions(ctx: &mut Ctx, regions: [u8; 4]) {
    for v in regions {
        let n = REGION_IDENTITY.get(ctx, 0);
        if n == 0xff || ctx.rd8(REGION_ONES + v as u32) != 0 || v == 0 {
            continue;
        }
        let n = n.wrapping_add(1);
        REGION_IDENTITY.set(ctx, 0, n);
        ctx.wr8(REGION_ONES + v as u32, 1);
        REGION_IDENTITY.set(ctx, n as u32, v);
    }
}

/// The occupant word of unit `id`'s part `part`: bit 14, `id << 3 | part`, and bit 2 set unless
/// the unit's type tests spawn tiles by flags ([`SPAWN_TEST`] 1).
fn unit_occupant(ctx: &Ctx, id: u32, part: u8) -> u16 {
    let v = (id.wrapping_mul(8).wrapping_add(part as u32) as u16).wrapping_add(0x4000);
    let kind = unit(ctx, id as u16 as u32).kind(ctx);
    if SPAWN_TEST.get(ctx, kind as u32) != 1 { v | 4 } else { v }
}

/// The occupant word of building `id`'s part `part`: bit 15, `id << 5 | part`.
fn building_occupant(id: u32, part: u8) -> u16 {
    (id.wrapping_mul(0x20) as u16).wrapping_add(part as u16).wrapping_add(0x8000)
}

/// Where [`set_occupant`] keeps the word that it replaces on a tile, by whose it is. In the original's register
/// it is an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedOccupant {
    /// A word of [`Building::slots`].
    Building(Building, u32),
    /// A word of [`Unit::saved_occupants`].
    Unit(Unit, u32),
    /// A word at this address. From [`SavedOccupant::from_address`] also a unit's: the address alone does not tell, a
    /// call of the port does ([`FromReg::from_call`]).
    At(u32),
}

/// Whether a word is in the old places of the buildings, the clans' lists and the units, but is none of theirs.
fn odd(ctx: &Ctx, a: u32) -> bool {
    in_old_tables(a, 2) || in_old_table(ctx, a, 2)
}

impl SavedOccupant {
    pub const fn from_address(addr: u32) -> SavedOccupant {
        match Building::with_slot_at(addr) {
            Some((b, i)) => SavedOccupant::Building(b, i),
            None => SavedOccupant::At(addr),
        }
    }

    /// Where the original has it: only for what its registers and stack hold.
    pub fn address(self, ctx: &Ctx) -> u32 {
        match self {
            SavedOccupant::Building(b, i) => b.slot_address(i),
            SavedOccupant::Unit(u, i) => u.saved_occupant_address(ctx, i),
            SavedOccupant::At(a) => a,
        }
    }

    fn get(self, ctx: &Ctx) -> u16 {
        match self {
            SavedOccupant::Building(b, i) => b.slots(ctx, i),
            SavedOccupant::Unit(u, i) => u.saved_occupants(ctx, i),
            SavedOccupant::At(a) if odd(ctx, a) => ByAddress(ctx).rd16(a),
            SavedOccupant::At(a) => ctx.rd16(a),
        }
    }

    fn set(self, ctx: &mut Ctx, word: u16) {
        match self {
            SavedOccupant::Building(b, i) => b.set_slots(ctx, i, word),
            SavedOccupant::Unit(u, i) => u.set_saved_occupants(ctx, i, word),
            SavedOccupant::At(a) if odd(ctx, a) => ByAddress(ctx).wr16(a, word),
            SavedOccupant::At(a) => ctx.wr16(a, word),
        }
    }
}

impl FromReg for SavedOccupant {
    fn from_reg(v: u32) -> SavedOccupant {
        SavedOccupant::from_address(v)
    }

    fn from_call(ctx: &Ctx, v: u32) -> SavedOccupant {
        match SavedOccupant::from_address(v) {
            SavedOccupant::At(a) => {
                Unit::with_saved_occupant_at(ctx, a).map_or(SavedOccupant::At(a), |(u, i)| SavedOccupant::Unit(u, i))
            }
            saved => saved,
        }
    }
}

impl IntoReg for SavedOccupant {
    fn into_call(self, ctx: &Ctx) -> u32 {
        self.address(ctx)
    }
}

/// Guest `0x43e138`: puts an occupant on `tile` or takes it off ([`TILE_OCCUPANT_PTR`]), in
/// `mode`: 0 takes unit `id`'s part `part` off (if it is the occupant, the word saved in `saved`
/// goes back), 1 the same for a building, after which the tile leaves its building region
/// ([`split_regions`]); 2 and 3 put a unit or a building on a tile whose occupant is neither
/// (below 0x4000), saving the old word at `saved`, the building tile then joining the regions
/// around it ([`join_regions`]). Other modes do nothing. AL (1 done, 0 not) is left out: no
/// caller reads it.
#[port(
    0x43e138,
    frame = 0x8,
    abi = "eax=tile:u16, edx=id:u32, ebx=mode:u8, ecx=saved:SavedOccupant, stack0=part:u8",
    check = 0x47a2_d4f5,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn set_occupant(ctx: &mut Ctx, tile: u16, id: u32, mode: u8, saved: SavedOccupant, part: u8) {
    let at = TILE_OCCUPANT_PTR.get(ctx).wrapping_add(tile as u32 * 2);
    let v = match mode {
        0 | 2 => unit_occupant(ctx, id, part),
        1 | 3 => building_occupant(id, part),
        _ => return,
    };
    let cur = ctx.rd16(at);
    match mode {
        0 | 1 => {
            if cur != v {
                return;
            }
            let w = saved.get(ctx);
            ctx.wr16(at, w);
            if mode == 1 {
                split_regions(ctx, tile);
            }
        }
        _ => {
            if cur >= 0x4000 {
                return;
            }
            saved.set(ctx, cur);
            ctx.wr16(at, v);
            if mode == 3 {
                join_regions(ctx, tile);
            }
        }
    }
}

/// Guest `0x43e616`: tile `tile` joins the regions around it: a free region number is taken
/// ([`take_region`]), every neighbour still in the region it was in is refilled with it
/// ([`crate::map::flood_fill`]), the tile gets it, and the neighbours' old numbers go back to the
/// free list.
#[port(0x43e616, frame = 0x24, abi = "eax=tile:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn join_regions(ctx: &mut Ctx, tile: u16) {
    let old = neighbour_regions(ctx, tile);
    let value = take_region(ctx);
    let (x, y) = ((tile & 0xff) as i32, (tile >> 8) as i32);
    for k in 0..4 {
        if let Some(t) = neighbour(ctx, x, y, k) {
            let c = ctx.rd8(FILL_MAP_PTR.get(ctx).wrapping_add(t));
            if c != 0 && c == old[k as usize] {
                crate::map::flood_fill(ctx, t as u16, value);
            }
        }
    }
    let at = FILL_MAP_PTR.get(ctx).wrapping_add(tile as u32);
    ctx.wr8(at, value);
    release_regions(ctx, old);
}

/// Guest `0x43e8b7`: tile `tile` (if its fill-map byte is set) leaves its region, which may split:
/// the tile is cleared, and every neighbour still in the region it was in is refilled with a
/// fresh number ([`take_region`]). The neighbours' old numbers go back to the free list.
#[port(0x43e8b7, frame = 0x1c, abi = "eax=tile:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn split_regions(ctx: &mut Ctx, tile: u16) {
    if ctx.rd8(FILL_MAP_PTR.get(ctx).wrapping_add(tile as u32)) == 0 {
        return;
    }
    let old = neighbour_regions(ctx, tile);
    let at = FILL_MAP_PTR.get(ctx).wrapping_add(tile as u32);
    ctx.wr8(at, 0);
    let (x, y) = ((tile & 0xff) as i32, (tile >> 8) as i32);
    for k in 0..4 {
        if let Some(t) = neighbour(ctx, x, y, k) {
            let c = ctx.rd8(FILL_MAP_PTR.get(ctx).wrapping_add(t));
            if c != 0 && c == old[k as usize] {
                let value = take_region(ctx);
                crate::map::flood_fill(ctx, t as u16, value);
            }
        }
    }
    release_regions(ctx, old);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::{TILE_CLASS_PTR, TILE_IMAGE_FLAGS_PTR, TILE_IMAGES_PTR};
    use crate::port::testing::FlatBackend;

    const CLASS: u32 = 0x0060_0000;
    const FLAGS: u32 = 0x0061_0000;
    const OCCUPANT: u32 = 0x0062_0000;
    const FILL: u32 = 0x0064_0000;
    const IMAGES: u32 = 0x0066_0000;
    const IMAGE_FLAGS: u32 = 0x006a_0000;

    /// A map of `width` by `height` tiles, all open, with the selection and fill map dirtied.
    fn setup(ctx: &mut Ctx, width: u16, height: u16) {
        MAP_WIDTH.set(ctx, width);
        MAP_HEIGHT.set(ctx, height);
        TILE_CLASS_PTR.set(ctx, CLASS);
        TILE_FLAGS_PTR.set(ctx, FLAGS);
        TILE_OCCUPANT_PTR.set(ctx, OCCUPANT);
        FILL_MAP_PTR.set(ctx, FILL);
        TILE_IMAGES_PTR.set(ctx, IMAGES);
        TILE_IMAGE_FLAGS_PTR.set(ctx, IMAGE_FLAGS);
        SELECTED_UNIT.set(ctx, 3);
        SELECTION_FLAG_A.set(ctx, 1);
        SELECTION_FLAG_B.set(ctx, 1);
        SELECTION_VALUE.set(ctx, 9);
        ctx.wr8(FILL + 5, 7);
        ctx.wr8(REGION_ONES + 7, 0);
        ctx.wr8(REGION_IDENTITY.addr + 7, 0);
    }

    fn occupant(ctx: &Ctx, x: u32, y: u32) -> u16 {
        ctx.rd16(OCCUPANT + (x + y * 0x100) * 2)
    }

    #[test]
    fn open_map_is_one_region_and_the_outside_is_closed() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 8, 4);
        number_regions(&mut ctx);
        // The selection and tables are reset.
        assert_eq!(SELECTED_UNIT.get(&ctx), 0xffff);
        assert_eq!((SELECTION_FLAG_A.get(&ctx), SELECTION_FLAG_B.get(&ctx), SELECTION_VALUE.get(&ctx)), (0, 0, 0));
        assert_eq!(ctx.rd8(FILL + 5), 0);
        assert_eq!(ctx.rd8(REGION_ONES + 7), 1);
        assert_eq!((ctx.rd8(REGION_IDENTITY.addr), ctx.rd8(REGION_IDENTITY.addr + 7)), (0xff, 7));
        // Everything is open, so one region (1) reaches the whole 256 by 256 grid; the tiles outside
        // the 8 by 4 map are then blanked with flag 1.
        assert_eq!([occupant(&ctx, 0, 0), occupant(&ctx, 7, 3)], [1, 1]);
        for (x, y) in [(8, 0), (255, 0), (0, 4), (255, 255)] {
            assert_eq!(occupant(&ctx, x, y), 0, "({x}, {y})");
            assert_eq!(ctx.rd8(FLAGS + x + y * 0x100), 1);
        }
        assert_eq!(ctx.rd8(FLAGS + 7 + 3 * 0x100), 0);
    }

    #[test]
    fn a_wall_splits_the_map_and_gets_its_own_number() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 6, 4);
        // A wall along x = 3: flag bit 0 and a blocking class.
        for y in 0..0x100u32 {
            ctx.wr8(FLAGS + 3 + y * 0x100, 1);
            ctx.wr8(CLASS + 3 + y * 0x100, 1);
        }
        number_regions(&mut ctx);
        assert_eq!([occupant(&ctx, 0, 0), occupant(&ctx, 2, 3)], [1, 1]);
        assert_eq!([occupant(&ctx, 3, 0), occupant(&ctx, 3, 2)], [2, 2]);
        assert_eq!([occupant(&ctx, 4, 0), occupant(&ctx, 5, 3)], [3, 3]);
    }

    #[test]
    fn image_flags_make_a_tile_block_too() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 6, 6);
        // Tile (2, 2) is flagged and shows image 5, which is marked in the image table.
        ctx.wr8(FLAGS + 2 + 2 * 0x100, 1);
        ctx.wr16(IMAGES + (2 + 2 * 0x100) * 2, 5);
        ctx.wr8(IMAGE_FLAGS + 5, 1);
        number_regions(&mut ctx);
        // The open ground is 1; the lone blocked tile is a region of its own.
        assert_eq!([occupant(&ctx, 0, 0), occupant(&ctx, 5, 5)], [1, 1]);
        assert_eq!(occupant(&ctx, 2, 2), 2);
    }

    /// A strip of three building tiles in region 2: taking out the middle one splits it in two
    /// fresh numbers from the free list, putting it back joins them under one number again.
    #[test]
    fn split_and_join_a_strip_of_building_tiles() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, 8, 4);
        // Facings 1, 5, 9, 13: right, down, left, up.
        for (k, (dx, dy)) in [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)].into_iter().enumerate() {
            ctx.wr32(FACING_STEPS + 8 + 0x20 * k as u32, dx as u32);
            ctx.wr32(FACING_STEPS + 12 + 0x20 * k as u32, dy as u32);
        }
        ctx.wr8(FILL + 5, 0);
        for x in 1..=3 {
            ctx.wr8(FILL + x, 2);
        }
        REGION_IDENTITY.set(&mut ctx, 0, 2);
        REGION_IDENTITY.set(&mut ctx, 1, 10);
        REGION_IDENTITY.set(&mut ctx, 2, 11);
        ctx.wr8(REGION_ONES + 10, 1);
        ctx.wr8(REGION_ONES + 11, 1);
        let fill = |ctx: &Ctx| [1, 2, 3].map(|x| ctx.rd8(FILL + x));
        let list = |ctx: &Ctx| [0, 1, 2].map(|i| REGION_IDENTITY.get(ctx, i));

        split_regions(&mut ctx, 2);
        assert_eq!(fill(&ctx), [10, 0, 11]);
        assert_eq!(list(&ctx)[..2], [1, 2]);
        assert_eq!([2, 10, 11].map(|v| ctx.rd8(REGION_ONES + v)), [1, 0, 0]);

        join_regions(&mut ctx, 2);
        assert_eq!(fill(&ctx), [2, 2, 2]);
        assert_eq!(list(&ctx), [2, 11, 10]);
        assert_eq!([2, 10, 11].map(|v| ctx.rd8(REGION_ONES + v)), [0, 1, 1]);

        // A tile outside every region is left alone.
        split_regions(&mut ctx, 0x0105);
        assert_eq!(list(&ctx), [2, 11, 10]);
    }
}

#[cfg(test)]
mod occupant_tests {
    use super::*;
    use crate::layout::units::{UNITS_PTR, Unit};
    use crate::port::testing::FlatBackend;

    #[test]
    fn occupant_words_tag_units_and_buildings() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        Unit::at(3).set_kind(&mut ctx, 2);
        SPAWN_TEST.set(&mut ctx, 2, 1);
        assert_eq!(unit_occupant(&ctx, 3, 1), 0x4019);
        SPAWN_TEST.set(&mut ctx, 2, 0);
        assert_eq!(unit_occupant(&ctx, 3, 1), 0x401d);
        assert_eq!(building_occupant(5, 2), 0x80a2);
    }

    #[test]
    fn a_saved_occupant_lies_in_its_building_or_unit() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let unit = Unit::at(5);
        let places = [
            (SavedOccupant::Building(Building::at(3), 0), 0x49a0c8 + 3 * 0x114 + 0xcc),
            (SavedOccupant::Building(Building::at(999), 31), 0x49a0c8 + 999 * 0x114 + 0xcc + 62),
            (SavedOccupant::Unit(unit, 3), UNITS_PTR.get(&ctx) + 5 * 0x114 + 0xfa + 6),
            (SavedOccupant::At(0x0063_0000), 0x0063_0000),
        ];
        for (place, at) in places {
            assert_eq!((place.address(&ctx), place.into_call(&ctx)), (at, at));
            place.set(&mut ctx, 0x1234);
            assert_eq!((ctx.with_memory(|ctx| ctx.rd16(at)), place.get(&ctx)), (0x1234, 0x1234), "{place:?}");
        }
        for (place, at) in &places[..2] {
            assert_eq!(SavedOccupant::from_reg(*at), *place);
        }
        // Before and behind a building's words, between two of them, past the table.
        for at in [0x49a0c8 + 0xca, 0x49a0c8 + 0xcd, 0x49a0c8 + 0x10c, 0x49a0c8 + 1000 * 0x114 + 0xcc, places[2].1] {
            assert_eq!(SavedOccupant::from_reg(at), SavedOccupant::At(at), "{at:#x}");
        }
    }
}
