//! Rows of small marks in the building and group panels, and the progress gauge of the selected
//! building (P3-025). Each mark is a sprite 8 pixels after the previous one; the panels call them
//! with the corner of the row.

use crate::buildings;
use crate::buildings::upkeep;
use crate::groups;
use crate::layout::buildings::{Building, CLAN_BUILDING, EXTENT_ADJUST, TYPE_8_LIMIT};
use crate::layout::sprites::VIEW_LIMITS;
use crate::layout::units::LIST_OWNER;
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::minimap;
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};
use crate::units;
use rl_mem::Global;

/// The building icon tinted with its owner's colours, and the mark of an occupied place.
const OCCUPIED_MARK: u16 = 0x2a3c;
/// The mark of an empty place.
const EMPTY_MARK: u16 = 0x2a3b;
/// The mark of a member whose word at +0x9a differs from its type's stat word.
const BUSY_MARK: u16 = 0x2a3e;
/// The mark of a group entry of kind 2.
const KIND_2_MARK: u16 = 0x2a3d;
/// The frame of the progress gauge; its fill is one of 32 sprites from [`GAUGE_FILL`].
const GAUGE_FRAME: u16 = 0x1e6c;
const GAUGE_FILL: u32 = 0x1e4b;

/// The building the progress gauge shows; `0xffff` shows the building of the viewing clan's slot
/// ([`CLAN_BUILDING`]). Role *unverified*.
pub const GAUGE_BUILDING: Global<u16> = Global::new(0x496ac4);
/// A byte read by the gauge: nonzero places the gauge beside the minimap, zero at the screen
/// corner. Past the five [`crate::layout::sections::IniSection`] records. Role *unverified*.
pub const GAUGE_BY_MINIMAP: Global<u8> = Global::new(0x497285);

/// The list of members of building `id` (the group list at +0xc of its record).
fn members(id: u16) -> u32 {
    Building::at(id as u32).addr.wrapping_add(0xc)
}

/// Guest `0x401729`: the occupants row of building `id`. Draws the building's mark tinted in its
/// owner's colours at (`x`, `y`), then 0x30 rows lower and 0x20 columns right one tinted mark per
/// member owned by the building's owner (the first member of unit type 9 is skipped), then empty
/// marks until half of [`TYPE_8_LIMIT`] marks are drawn.
#[port(0x401729, abi = "eax=x:u16, edx=y:u16, ebx=id:u16", check = 0x7b79_25da, clobbers = "eax, edx, ebx, eflags")]
pub fn draw_occupants(ctx: &mut Ctx, x: u16, y: u16, id: u16) {
    let rec = Building::at(id as u32);
    let tint = rec.owner(ctx);
    runs::draw_tinted(ctx, x, y, OCCUPIED_MARK, 1, tint);
    let list = members(id);
    let n = groups::len(ctx, list);
    let y = y.wrapping_add(0x30);
    let mut x = x.wrapping_add(0x20);
    let mut drawn: u16 = 0;
    let mut skipped = false;
    let mut i: u16 = 0;
    while i < n {
        let unit = groups::value_at(ctx, list, i) as u16;
        if units::kind(ctx, unit).0 as u8 == 9 && !skipped {
            skipped = true;
        } else {
            let owner = units::records::owner_reg(ctx, unit) as u8;
            if owner == buildings::owner(ctx, id).0 as u8 {
                drawn = drawn.wrapping_add(1);
                let tint = rec.owner(ctx);
                runs::draw_tinted(ctx, x, y, OCCUPIED_MARK, 1, tint);
                x = x.wrapping_add(8);
            }
        }
        i = i.wrapping_add(1);
    }
    while (drawn as i32) < TYPE_8_LIMIT.get(ctx) as i32 / 2 {
        drawn = drawn.wrapping_add(1);
        sprites::draw_clipped(ctx, x, y, EMPTY_MARK, 1);
        x = x.wrapping_add(8);
    }
}

/// Whether member `unit` is idle: its word at +0x9a equals the stat word of its type.
fn idle(ctx: &mut Ctx, unit: u16) -> bool {
    units::state::word_9a(ctx, unit) as u16 == units::records::stat_word_4(ctx, unit)
}

/// Guest `0x40186c`: the workers rows of building `id` at (`x`, `y`). The first row, going down
/// from (`x`, `y`) 8 pixels per mark, has a tinted mark per idle member of unit type 9 and empty
/// marks up to the building's extent. The second, 0x20 columns right and 0x30 rows down going
/// right, has a busy mark per busy member, an empty mark per idle member that is not of type 9,
/// then empty marks up to [`EXTENT_ADJUST`] marks.
#[port(0x40186c, abi = "eax=x:u16, edx=y:u16, ebx=id:u16", check = 0xf3e4_83b6, clobbers = "eax, edx, ebx, eflags")]
pub fn draw_workers(ctx: &mut Ctx, x: u16, y: u16, id: u16) {
    let rec = Building::at(id as u32);
    let list = members(id);
    let mut y = y;
    let mut count: u16 = 0;
    let n = groups::len(ctx, list);
    let mut i: u16 = 0;
    while i < n {
        let unit = groups::value_at(ctx, list, i) as u16;
        if idle(ctx, unit) && units::kind(ctx, unit).0 as u8 == 9 {
            let tint = rec.owner(ctx);
            runs::draw_tinted(ctx, x, y, OCCUPIED_MARK, 1, tint);
            count = count.wrapping_add(1);
            y = y.wrapping_add(8);
        }
        i = i.wrapping_add(1);
    }
    while (count as u32) < buildings::extent(ctx, id) as u32 {
        sprites::draw_clipped(ctx, x, y, EMPTY_MARK, 1);
        count = count.wrapping_add(1);
        y = y.wrapping_add(8);
    }
    let mut x = x.wrapping_add(0x20);
    let y = y.wrapping_add(0x30);
    let mut count: u16 = 0;
    let n = groups::len(ctx, list);
    let mut i: u16 = 0;
    while i < n {
        let unit = groups::value_at(ctx, list, i) as u16;
        if !idle(ctx, unit) {
            sprites::draw_clipped(ctx, x, y, BUSY_MARK, 1);
        } else if idle(ctx, unit) || units::kind(ctx, unit).0 as u8 == 9 {
            // The original asks twice; both answers are the same.
            i = i.wrapping_add(1);
            continue;
        } else {
            sprites::draw_clipped(ctx, x, y, EMPTY_MARK, 1);
        }
        x = x.wrapping_add(8);
        count = count.wrapping_add(1);
        i = i.wrapping_add(1);
    }
    while (count as u32) < EXTENT_ADJUST.get(ctx) as u32 {
        sprites::draw_clipped(ctx, x, y, EMPTY_MARK, 1);
        count = count.wrapping_add(1);
        x = x.wrapping_add(8);
    }
}

/// The two gauge sprites at (`x`, `y`): the frame shaded, then the fill for `value` of 100 in
/// 32 steps.
fn draw_gauge(ctx: &mut Ctx, x: u16, y: u16, value: u16) {
    runs::shade_a(ctx, x, y, GAUGE_FRAME, 1);
    let fill = ((value as i32) << 5) / 100;
    sprites::draw_clipped(ctx, x, y, (fill as u32).wrapping_add(GAUGE_FILL) as u16, 1);
}

/// Guest `0x401cc6`: the progress gauge of the panel building ([`GAUGE_BUILDING`], else the
/// viewing clan's slot building). Drawn only when the viewer owns it, it is of a kind that
/// produces (1, 2, 5, 6, 0xd-0x10, 0x12, 0x14) and it has a member unit. With
/// [`GAUGE_BY_MINIMAP`] set it goes on the side of the screen away from the minimap, else at the
/// corner. While the building trains, the gauge shows its progress steps (kind 5 only while not
/// charged, kind 0xe only while its word at +0x7e is 1, with the second target as the step
/// kind); a kind 0x14 building with +0x104 set to 1 also shows its amount one gauge width over.
/// The gauge width read from its stack frame is left over from an earlier call when the
/// minimap flag is clear, as in the original.
#[port(0x401cc6, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw_progress_gauge(ctx: &mut Ctx) {
    // Six saved registers and 0x20 bytes of locals: the width is at +8, the minimap position
    // at +0xc and +0x14, the height at +4.
    ctx.with_stack(0x38, |ctx, esp| {
        let selected = GAUGE_BUILDING.get(ctx);
        let id = if selected != 0xffff {
            selected
        } else {
            let owner = LIST_OWNER.get(ctx);
            CLAN_BUILDING.get(ctx, owner as u32)
        };
        if id == 0xffff {
            return;
        }
        let rec = Building::at(id as u32);
        if rec.owner(ctx) != LIST_OWNER.get(ctx) {
            return;
        }
        let kind = buildings::kind(ctx, id) as u8;
        if !matches!(kind, 0x10 | 0x12 | 0x14 | 0xf | 0x1 | 0x2 | 0xd | 0x5 | 0xe | 0x6) {
            return;
        }
        if buildings::roster::has_group_unit(ctx, id) as u8 == 0 {
            return;
        }
        let (mut x, y): (u16, u16);
        if GAUGE_BY_MINIMAP.get(ctx) != 0 {
            minimap::position(ctx, esp + 0xc, esp + 0x14);
            sprites::size(ctx, GAUGE_FRAME, esp + 8, esp + 4);
            let limit = ctx.rd16(VIEW_LIMITS) as i32 / 2;
            let offset = ((VIEW_OFFSET_BYTE.get(ctx) as i8 as i16) << 5) as u16;
            y = offset;
            x = if ctx.rd16(esp + 0xc) as i32 > limit {
                offset
            } else {
                let w = ctx.rd32(esp + 8) as u16;
                ctx.rd16(VIEW_LIMITS).wrapping_sub(w).wrapping_sub(offset)
            };
        } else {
            x = 0;
            y = 0;
        }
        if rec.training_active(ctx) != 0 {
            let step_kind = match rec.kind(ctx) {
                0x1 | 0x2 | 0x6 | 0xd | 0xf | 0x10 | 0x12 | 0x14 => Some(rec.tag(ctx)),
                0x5 if buildings::charged_at_7(ctx, id) as u8 == 0 => Some(rec.tag(ctx)),
                0xe if rec.field_7e(ctx) as i16 == 1 => Some(rec.target2(ctx) as u8),
                _ => None,
            };
            if let Some(k) = step_kind {
                let steps = upkeep::progress_steps(ctx, id, k) as u16;
                draw_gauge(ctx, x, y, steps);
            }
        }
        if rec.kind(ctx) == 0x14 && rec.field_104(ctx) == 1 {
            let w = ctx.rd32(esp + 8);
            let corner = ((VIEW_OFFSET_BYTE.get(ctx) as i8 as i32) << 5) as u32;
            x = if x as u32 == corner { x.wrapping_add(w as u16) } else { x.wrapping_sub(w as u16) };
            let pct = buildings::amount_percent(ctx, id) as u16;
            draw_gauge(ctx, x, y, pct);
        }
    })
}

/// Guest `0x410a2c`: the member row of the group of unit `slot` at (`x`, `y`), going down 8
/// pixels per mark; nothing for a group of one. A member of kind 1 is a mark tinted in the
/// unit's owner's colours, other kinds an empty mark; at a member of kind 2 the row instead gets
/// one kind 2 mark per entry of kind 2 with value 1 or 2, and that many entries are skipped.
#[port(0x410a2c, abi = "eax=x:u16, edx=y:u16, ebx=slot:u16", check = 0x6c95_9051, clobbers = "eax, edx, ebx, eflags")]
pub fn draw_group_row(ctx: &mut Ctx, x: u16, y: u16, slot: u16) {
    let list = units::ops::member_list(ctx, slot);
    if ctx.rd16(list + 2) == 1 {
        return;
    }
    let mut y = y;
    let mut i: u32 = 0;
    while (i as u16) < ctx.rd16(list + 2) {
        let kind = groups::kind_at(ctx, list, i as u16) as u8;
        match kind {
            1 => {
                let tint = units::records::owner_reg(ctx, slot) as u8;
                runs::draw_tinted(ctx, x, y, OCCUPIED_MARK, 1, tint);
                y = y.wrapping_add(8);
            }
            2 => {
                let n = groups::count_matching(ctx, list, 2, 1).wrapping_add(groups::count_matching(ctx, list, 2, 2));
                let mut j: u32 = 0;
                while (j as u16) < n as u16 {
                    j = j.wrapping_add(1);
                    sprites::draw_clipped(ctx, x, y, KIND_2_MARK, 1);
                    y = y.wrapping_add(8);
                }
                i = i.wrapping_add(j.wrapping_sub(1));
            }
            _ => {
                sprites::draw_clipped(ctx, x, y, EMPTY_MARK, 1);
                y = y.wrapping_add(8);
            }
        }
        i = i.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, SPRITE_TABLE, TINT_TABLES, VIEW_RECT};
    use crate::layout::units::{UNITS_PTR, UnitStats};
    use crate::port::testing::FlatBackend;

    const SCREEN: u32 = 0x0070_0000;
    const STRIDE: u32 = 800;
    const UNITS: u32 = 0x0080_0000;

    /// One-pixel sprites for every index the marks use, each drawing its low index byte, a
    /// full-screen clip rectangle and two units of clan 1: slot 0 of type 9, slot 1 of type 3.
    fn setup(ctx: &mut Ctx) {
        SCREEN_STRIDE.set(ctx, STRIDE);
        SCREEN_BUFFER.set(ctx, SCREEN);
        SPRITE_TABLE.set(ctx, 0x0060_0000);
        for clan in 0..4 {
            ctx.wr32(TINT_TABLES + clan * 4, 0x0063_0000);
        }
        for v in 0..=255u8 {
            ctx.wr8(0x0063_0000 + v as u32, v);
        }
        for index in [OCCUPIED_MARK, EMPTY_MARK, BUSY_MARK, KIND_2_MARK] {
            let rec = 0x0062_0000 + index as u32 * 0x10;
            let px = 0x0061_0000 + index as u32 * 4;
            ctx.wr32(0x0060_0000 + (index as u32 - 1) * 4, rec);
            ctx.wr16(rec, 1);
            ctx.wr16(rec + 2, 1);
            ctx.wr32(rec + 8, px);
            ctx.wr8(px, 0xff);
            ctx.wr8(px + 1, index as u8);
        }
        for (i, v) in [0u16, 599, 0, 799].into_iter().enumerate() {
            ctx.wr16(VIEW_RECT + i as u32 * 2, v);
        }
        UNITS_PTR.set(ctx, UNITS);
        for (slot, kind) in [(0u32, 9u8), (1, 3)] {
            ctx.wr8(UNITS + slot * 0x114, 1);
            ctx.wr8(UNITS + slot * 0x114 + 1, kind);
        }
        // Type 3 is idle at word 7, type 9 at word 0.
        ctx.wr16(UnitStats::BASE + 3 * UnitStats::STRIDE + 8, 7);
    }

    fn pixel(ctx: &Ctx, x: u32, y: u32) -> u8 {
        ctx.rd8(SCREEN + y * STRIDE + x)
    }

    /// Building 0 owned by clan 1 with members `units` in its list.
    fn building(ctx: &mut Ctx, units: &[u16]) {
        let rec = Building::at(0);
        rec.set_owner(ctx, 1);
        let list = members(0);
        ctx.wr16(list, units.len() as u16);
        ctx.wr16(list + 2, units.len() as u16);
        for (i, &u) in units.iter().enumerate() {
            ctx.wr16(list + 6 + i as u32 * 2, u);
            ctx.wr8(list + 0x42 + i as u32, 1);
        }
    }

    #[test]
    fn occupants_skip_the_first_type_9_member_and_pad_with_empty_marks() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        building(&mut ctx, &[0, 1, 0]);
        TYPE_8_LIMIT.set(&mut ctx, 8);
        draw_occupants(&mut ctx, 10, 20, 0);
        // Slot 1 and the second slot 0: two occupied marks, then two empty ones.
        let row: Vec<u8> = (0..5).map(|i| pixel(&ctx, 0x2a + i * 8, 0x44)).collect();
        assert_eq!(row[2..], [EMPTY_MARK as u8, EMPTY_MARK as u8, 0]);
        assert_ne!(row[0], 0);
    }

    #[test]
    fn workers_rows() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        building(&mut ctx, &[0, 1]);
        EXTENT_ADJUST.set(&mut ctx, 3);
        // Unit 1 busy: its word at +0x9a differs from its type's word.
        ctx.wr16(UNITS + 0x114 + 0x9a, 5);
        draw_workers(&mut ctx, 10, 20, 0);
        // First row: the idle type 9 unit; the extent of kind 0 is 0, so no padding.
        assert_ne!(pixel(&ctx, 10, 20), 0);
        assert_eq!(pixel(&ctx, 10, 28), 0);
        // Second row from (0x2a, 0x4c), below the first row's end: the busy mark, then empty marks up to 3.
        let row: Vec<u8> = (0..4).map(|i| pixel(&ctx, 0x2a + i * 8, 0x4c)).collect();
        assert_eq!(row, [BUSY_MARK as u8, EMPTY_MARK as u8, EMPTY_MARK as u8, 0]);
    }

    #[test]
    fn group_row_marks_by_kind() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        let list = UNITS + 0xa;
        // Entries: kind 2 (value 1), kind 3, kind 2 (value 2), kind 1.
        ctx.wr16(list + 2, 4);
        for (i, (k, v)) in [(2u8, 1u16), (3, 0), (2, 2), (1, 0)].into_iter().enumerate() {
            ctx.wr8(list + 0x42 + i as u32, k);
            ctx.wr16(list + 6 + i as u32 * 2, v);
        }
        draw_group_row(&mut ctx, 5, 10, 0);
        // Two kind 2 marks skip the next entry; then the second kind 2 adds two more and skips
        // the kind 1 entry.
        let col: Vec<u8> = (0..5).map(|i| pixel(&ctx, 5, 10 + i * 8)).collect();
        assert_eq!(col, [KIND_2_MARK as u8, KIND_2_MARK as u8, KIND_2_MARK as u8, KIND_2_MARK as u8, 0]);
        // A group of one draws nothing.
        ctx.wr16(list + 2, 1);
        draw_group_row(&mut ctx, 50, 10, 0);
        assert_eq!(pixel(&ctx, 50, 10), 0);
        // Kinds 1 and 3.
        ctx.wr16(list + 2, 2);
        ctx.wr8(list + 0x42, 1);
        ctx.wr8(list + 0x43, 3);
        draw_group_row(&mut ctx, 60, 10, 0);
        assert_ne!(pixel(&ctx, 60, 10), 0);
        assert_eq!(pixel(&ctx, 60, 18), EMPTY_MARK as u8);
    }

    #[test]
    fn gauge_needs_a_building_of_the_viewer() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        GAUGE_BUILDING.set(&mut ctx, 0xffff);
        CLAN_BUILDING.set(&mut ctx, 0, 0xffff);
        draw_progress_gauge(&mut ctx);
        // The clan's slot building, owned by another clan.
        CLAN_BUILDING.set(&mut ctx, 0, 0);
        building(&mut ctx, &[]);
        draw_progress_gauge(&mut ctx);
        // Owned, but of kind 0.
        Building::at(0).set_owner(&mut ctx, 0);
        draw_progress_gauge(&mut ctx);
        // Kind 2 without a member unit.
        Building::at(0).set_kind(&mut ctx, 2);
        draw_progress_gauge(&mut ctx);
        assert!((0..STRIDE * 600).all(|i| ctx.rd8(SCREEN + i) == 0));
    }
}
