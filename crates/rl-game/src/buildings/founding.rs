//! Founding a building: the first free slot of the table becomes a construction site, paid for
//! from the clan's stock (P3-024).

use crate::buildings::placement::{lift_from_map, mark_on_map};
use crate::buildings::sequence_byte_reg;
use crate::economy::stock::{available_into, can_afford, take};
use crate::groups;
use crate::layout::buildings::{Building, BuildingFootprint, BuildingType};
use crate::layout::economy::{FOOD, STONE, Storage};
use crate::port::{Ctx, Mem, port};

/// Slots in the building table.
const SLOTS: u32 = 1000;
/// [`Building::owner`] of a building under construction.
const OWNER_BUILDING: u8 = 200;
/// The building type that stands on the first terrain marker (a road, presumably) and the one on
/// the second (built over the first).
const KIND_9: u8 = 9;
const KIND_C: u8 = 0xc;

/// Takes `amount` of `kind` from `clan`'s stock, then, when the clan has storages, sets their
/// fill like [`crate::economy::storage::spend`], with the four stock words written to the frame
/// slots `out` (food, stone, metal, zero) as the original does.
fn spend(ctx: &mut Ctx, kind: u32, amount: u16, clan: u8, out: [u32; 4]) {
    take(ctx, kind as u8, amount, clan as u16);
    let s = Storage::at(clan as u32);
    if s.count(ctx) == 0 {
        return;
    }
    available_into(ctx, out[0], out[1], out[2], out[3], clan);
    // Two dwords whose upper words are stack residue: only the low word of the sum counts.
    let sum = ctx.rd32(out[0]).wrapping_add(ctx.rd32(out[1])) as u16;
    let per_storage = sum / s.count(ctx);
    let fill = (per_storage as u32 * 7).checked_div(s.capacity(ctx) as u32).expect("divide error (as the original)");
    s.set_fill(ctx, fill as u8);
}

/// The building of type 9 whose footprint covers `tile` on a tile its sequence marks
/// ([`sequence_byte_reg`]), or 0xffff.
fn kind_9_under(ctx: &mut Ctx, tile: u16) -> u32 {
    for j in 0..SLOTS {
        let r = Building::at(j);
        if r.state(ctx) == 0 || r.kind(ctx) != KIND_9 {
            continue;
        }
        let fp = BuildingFootprint::at(KIND_9 as u32);
        let (w, h) = (fp.width(ctx), fp.height(ctx));
        let origin = r.tile(ctx) as u32;
        for cy in 0..h {
            for cx in 0..w {
                if ((cy as u32) << 8) + origin + cx as u32 != tile as u32 {
                    continue;
                }
                let index = (w as u32).wrapping_mul(cy as u32).wrapping_add(cx as u32) & 0xffff;
                let kind = r.kind(ctx);
                if sequence_byte_reg(ctx, kind, index) as u8 != 0 {
                    return j;
                }
            }
        }
    }
    0xffff
}

/// Frees building slot `j` (its fields back to their empty values) and lifts it off the map.
fn clear_slot(ctx: &mut Ctx, j: u32) {
    let b = Building::at(j);
    b.set_state(ctx, 0);
    b.set_link(ctx, 0xffff);
    b.set_field_7c(ctx, 0);
    b.set_field_7e(ctx, 0);
    b.set_progress(ctx, 0);
    b.set_field_82(ctx, 0);
    b.set_slot_flag(ctx, 0xff);
    b.set_training_active(ctx, 0);
    b.set_level_rising(ctx, 0);
    b.set_level(ctx, 0);
    b.set_tag(ctx, 0xff);
    b.set_field_80(ctx, 0);
    b.set_training_progress(ctx, 0);
    lift_from_map(ctx, j as u16);
}

/// Guest `0x41fea2`: founds a building of type `kind` for `clan` with its bottom-right corner on
/// `tile`. Returns the slot, or 0xffff when the table is full or the clan cannot pay the food
/// ([`BuildingType::field_08`]) and stone ([`BuildingType::field_0a`]) costs.
///
/// The site is under construction (state 2, owner 200, progress 1); types 9, 0xc and 0x11 belong
/// to `clan` at once. A type 0xc building replaces the type 9 building under its tile (which is
/// freed and lifted off the map). The site is marked on the map and its group list reset to the
/// type's [`BuildingType::extent`] slots.
#[port(
    0x41fea2,
    abi = "eax=tile:u32, edx=kind:u8, ebx=clan:u8 -> eax",
    check = 0x5cf8_b0b9,
    clobbers = "edx, ebx, eflags"
)]
pub fn found(ctx: &mut Ctx, tile: u32, kind: u8, clan: u8) -> u32 {
    // The original's frame (4 saved registers, 0x54 bytes of locals, the pushed tile): the stock
    // words are written to its locals.
    ctx.with_stack(0x68, |ctx, esp| {
        ctx.direct(|ctx| {
            let mut i = 0u32;
            while (i as u16 as u32) < SLOTS && Building::at(i as u16 as u32).state(ctx) != 0 {
                i += 1;
            }
            if i as u16 as u32 == SLOTS {
                return 0xffff;
            }
            let t = BuildingType::at(kind as u32);
            let (food, stone) = (t.field_08(ctx), t.field_0a(ctx));
            // The clan is pushed.
            if !ctx.with_stack(4, |ctx, _| can_afford(ctx, food, stone, 0, clan)) {
                return 0xffff;
            }
            spend(ctx, FOOD, food, clan, [esp + 8, esp + 0x18, esp + 4, esp + 0x20]);
            spend(ctx, STONE, stone, clan, [esp + 0x4c, esp + 0x30, esp + 0x34, esp + 0x38]);
            let fp = BuildingFootprint::at(kind as u32);
            let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
            let b = Building::at(i & 0xffff);
            b.set_state(ctx, 2);
            b.set_owner(ctx, OWNER_BUILDING);
            let origin = tile.wrapping_sub((h.wrapping_sub(1) << 8).wrapping_add(w.wrapping_sub(1)));
            b.set_tile(ctx, origin as u16);
            if kind == 0x11 {
                b.set_owner(ctx, clan);
            }
            // What EDX holds for the map marking: the corner, or the slot replaced.
            let mut edx = origin;
            if kind == KIND_C {
                let target = b.tile(ctx);
                edx = kind_9_under(ctx, target);
                if edx != 0xffff {
                    clear_slot(ctx, edx);
                }
            }
            b.set_kind(ctx, kind);
            b.set_progress(ctx, 1);
            b.set_alternate_progress(ctx, 0);
            mark_on_map(ctx, i & 0xffff, edx);
            groups::clear(ctx, b.addr + 0xc);
            if kind == KIND_9 || kind == KIND_C {
                b.set_owner(ctx, clan);
            }
            let slots = t.extent(ctx);
            groups::reset(ctx, b.addr + 0xc, slots as u16);
            i
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::economy::stock as entry;
    use crate::layout::map::{TILE_CLASS_PTR, TILE_OCCUPANT_PTR};
    use crate::port::testing::FlatBackend;

    fn setup(ctx: &mut Ctx) {
        TILE_OCCUPANT_PTR.set(ctx, 0x60_0000);
        TILE_CLASS_PTR.set(ctx, 0x68_0000);
        for kind in [2u32, 9, 0xc] {
            let fp = BuildingFootprint::at(kind);
            fp.set_width(ctx, 2);
            fp.set_height(ctx, 2);
            BuildingType::at(kind).set_field_08(ctx, 10);
            BuildingType::at(kind).set_field_0a(ctx, 5);
            BuildingType::at(kind).set_extent(ctx, 3);
        }
        entry(1, FOOD).set_amount(ctx, 100);
        entry(1, STONE).set_amount(ctx, 40);
        Building::at(0).set_state(ctx, 4);
    }

    #[test]
    fn founds_in_the_first_free_slot_and_pays() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        let s = Storage::at(1);
        s.set_count(&mut ctx, 2);
        s.set_capacity(&mut ctx, 100);
        assert_eq!(found(&mut ctx, 0x0505, 2, 1), 1);
        let n = Building::at(1);
        assert_eq!(
            (n.state(&ctx), n.owner(&ctx), n.tile(&ctx), n.kind(&ctx), n.progress(&ctx)),
            (2, 200, 0x0404, 2, 1)
        );
        assert_eq!((entry(1, FOOD).amount(&ctx), entry(1, STONE).amount(&ctx)), (90, 35));
        // (90 + 35) / 2 storages = 62, 62 * 7 / 100 = 4.
        assert_eq!(s.fill(&ctx), 4);
        assert_eq!(ctx.rd16(n.addr + 0xc + 2), 3);
        // Too poor.
        entry(1, STONE).set_amount(&mut ctx, 4);
        assert_eq!(found(&mut ctx, 0x0505, 2, 1), 0xffff);
    }

    #[test]
    fn a_full_table_founds_nothing() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        for i in 0..SLOTS {
            Building::at(i).set_state(&mut ctx, 4);
        }
        assert_eq!(found(&mut ctx, 0x0505, 2, 1), 0xffff);
    }

    #[test]
    fn type_c_replaces_the_type_9_building_under_it() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        let road = Building::at(0);
        road.set_kind(&mut ctx, KIND_9);
        road.set_tile(&mut ctx, 0x0303);
        road.set_link(&mut ctx, 7);
        // The new site's corner is 0x0404: column 1 of row 1 of the type 9 footprint (index 3).
        ctx.wr8(0x495d8a + 3, 1);
        assert_eq!(found(&mut ctx, 0x0505, KIND_C, 1), 1);
        assert_eq!((road.state(&ctx), road.link(&ctx), road.slot_flag(&ctx)), (0, 0xffff, 0xff));
        assert_eq!((Building::at(1).owner(&ctx), Building::at(1).kind(&ctx)), (1, KIND_C));
        // Nothing to replace: the site is still founded.
        assert_eq!(found(&mut ctx, 0x0909, KIND_C, 1), 0);
    }
}
