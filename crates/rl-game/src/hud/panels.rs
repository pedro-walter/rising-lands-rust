//! Rows of small marks in the building and group panels, and the progress gauge of the selected
//! building (P3-025). Each mark is a sprite 8 pixels after the previous one; the panels call them
//! with the corner of the row. Also the build and level bars and the building info debug panel
//! (P3-028).

use crate::buildings;
use crate::buildings::upkeep;
use crate::clan_tables;
use crate::groups;
use crate::layout::buildings::{Building, CLAN_BUILDING, EXTENT_ADJUST, TYPE_8_LIMIT};
use crate::layout::economy::Storage;
use crate::layout::map::VIEW_X;
use crate::layout::sprites::VIEW_LIMITS;
use crate::layout::units::{LIST_OWNER, MemberList};
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::minimap;
use crate::port::{Ctx, Mem, port};
use crate::research;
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
#[port(
    0x401729,
    frame = 0x28,
    abi = "eax=x:u16, edx=y:u16, ebx=id:u16",
    check = 0x7b79_25da,
    clobbers = "eax, edx, ebx, eflags"
)]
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
#[port(
    0x40186c,
    frame = 0x3c,
    abi = "eax=x:u16, edx=y:u16, ebx=id:u16",
    check = 0xf3e4_83b6,
    clobbers = "eax, edx, ebx, eflags"
)]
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
#[port(
    0x410a2c,
    frame = 0x20,
    abi = "eax=x:u16, edx=y:u16, ebx=slot:u16",
    check = 0x6c95_9051,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_group_row(ctx: &mut Ctx, x: u16, y: u16, slot: u16) {
    let list = units::ops::member_list(ctx, slot);
    if MemberList::from_addr(list).slots(ctx) == 1 {
        return;
    }
    let mut y = y;
    let mut i: u32 = 0;
    while (i as u16) < MemberList::from_addr(list).slots(ctx) {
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

/// Guest `0x401a70`: the member rows of building `id` in the building panel at (`x`, `y`).
/// Kind 0x13 shows [`draw_workers`], kind 8 [`draw_occupants`]. Any other kind shows a column
/// of marks going down 8 pixels per member of its list (from the ninth on, a second column 9
/// pixels left), tinted for members of kind 1 and empty otherwise; then, 0x20 rows below the
/// column's end, kind 3 a row of seven marks 0x3f pixels right, tinted up to its owner's
/// [`Storage::fill`], and kind 4 a row 0x20 pixels right of `4 -` field 2 of the owner's clan
/// entry 9 marks, tinted below its link word (none when the link is 0xffff).
#[port(
    0x401a70,
    frame = 0x38,
    abi = "eax=x:u32, edx=y:u32, ebx=ebx:u32",
    check = 0x9bf0_198a,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_member_rows(ctx: &mut Ctx, x: u32, y: u32, ebx: u32) {
    let id = ebx as u16;
    let rec = Building::at(id as u32);
    if buildings::kind(ctx, id) as u8 == 0x13 {
        draw_workers(ctx, x as u16, y as u16, id);
        return;
    }
    if buildings::kind(ctx, id) as u8 == 8 {
        draw_occupants(ctx, x as u16, y as u16, id);
        return;
    }
    // Four saved registers and 0x28 bytes of locals (the frame), written as the original does.
    let esp = ctx.sp().wrapping_sub(0x38);
    {
        ctx.wr32(esp + 0x24, ebx);
        ctx.wr32(esp + 0x14, y);
        let list = buildings::field_0c_addr(ctx, id);
        let n = MemberList::from_addr(list).slots(ctx);
        ctx.wr32(esp + 0xc, (list & 0xffff_0000) | n as u32);
        let (mut x, mut y) = (x, y);
        let mut i: u32 = 0;
        ctx.wr32(esp + 0x1c, i);
        while (i as u16) < n {
            if i as u16 == 8 {
                y = ctx.rd32(esp + 0x14);
                x = x.wrapping_sub(9);
            }
            let k = groups::kind_at(ctx, list, i as u16) as u8;
            ctx.wr32(esp + 0x20, y.wrapping_add(8));
            if k == 1 {
                let tint = rec.owner(ctx);
                runs::draw_tinted(ctx, x as u16, y as u16, OCCUPIED_MARK, 1, tint);
            } else {
                sprites::draw_clipped(ctx, x as u16, y as u16, EMPTY_MARK, 1);
            }
            y = ctx.rd32(esp + 0x20);
            i = i.wrapping_add(1);
            ctx.wr32(esp + 0x1c, i);
        }
        let kind = buildings::kind(ctx, id) as u8;
        let y = y.wrapping_add(0x20);
        if kind == 3 {
            let mut x = x.wrapping_add(0x3f);
            ctx.wr16(esp, y as u16);
            let mut j: u32 = 0;
            ctx.wr32(esp + 4, j);
            while (j as u16 as u32) < 7 {
                let owner = rec.owner(ctx);
                let fill = Storage::at(owner as u32).fill(ctx);
                ctx.wr32(esp + 0x10, x.wrapping_add(8));
                let row = ctx.rd16(esp);
                if fill as u32 <= j as u16 as u32 {
                    sprites::draw_clipped(ctx, x as u16, row, EMPTY_MARK, 1);
                } else {
                    runs::draw_tinted(ctx, x as u16, row, KIND_2_MARK, 1, owner);
                }
                x = x.wrapping_add(8);
                j = j.wrapping_add(1);
                ctx.wr32(esp + 4, j);
            }
        } else if buildings::kind(ctx, id) as u8 == 4 {
            let mut x = x.wrapping_add(0x20);
            ctx.wr16(esp + 8, y as u16);
            let mut j: u32 = 0;
            ctx.wr32(esp + 0x18, j);
            loop {
                let owner = rec.owner(ctx);
                let used = clan_tables::entry_field(ctx, owner, 2, 9, 0) & 0xffff;
                let limit = 4i32.wrapping_sub(used as i32);
                if (j as u16 as i32) >= limit {
                    break;
                }
                let row = ctx.rd16(esp + 8);
                let link = rec.link(ctx);
                if (j as u16) < link && link != 0xffff {
                    let tint = rec.owner(ctx);
                    runs::draw_tinted(ctx, x as u16, row, KIND_2_MARK, 1, tint);
                } else {
                    sprites::draw_clipped(ctx, x as u16, row, EMPTY_MARK, 1);
                }
                x = x.wrapping_add(8);
                j = j.wrapping_add(1);
                ctx.wr32(esp + 0x18, j);
            }
        }
    }
}

/// The frame sprite drawn above the building bar of [`draw_build_bar`].
const BUILD_BAR_FRAME: u16 = 0x2a7b;

/// The bar colours of [`draw_build_bar`] and [`draw_level_bar`]: low, middle and high.
const BAR_LOW: u8 = 0x91;
const BAR_MID: u8 = 0xb4;
const BAR_HIGH: u8 = 0x30;

/// Guest `0x4020ec`: the build bar of building `id` beside its panel picture at (`x`, `y`):
/// nothing for kind 0xc. The row is moved down by a per-kind offset (and kind 0xb also 0x10 to
/// the right); the frame sprite goes 0x17 pixels left of `x` plus 9 (that left edge floored at 0
/// when the view is at the map's left edge), then a column 4 pixels wide and up to 0x3c high
/// filled from the bottom with `(build - alternate build percent) * 60 / 200` rows, coloured by
/// that height (up to 0x14, up to 0x28, above), then the building's member rows.
#[port(
    0x4020ec,
    frame = 0x18,
    abi = "eax=id:u16, edx=x:u32, ebx=y:u32",
    check = 0x66fe_fc97,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_build_bar(ctx: &mut Ctx, id: u16, x: u32, y: u32) {
    let kind = Building::at(id as u32).kind(ctx);
    if kind == 0xc {
        return;
    }
    let mut x = x;
    let dy: i32 = match kind {
        0x0 => 0x52,
        0x1 => 0x7d,
        0x2 => 0x5a,
        0x3 => 0x22,
        0x4 => 0xe,
        0x5 => 0x53,
        0x6 => 0x42,
        0x7 | 0x8 => 0x23,
        0xa => -6,
        0xb => {
            x = x.wrapping_add(0x10);
            6
        }
        0xd => 0x4e,
        0xe | 0x10 => 0x32,
        0xf | 0x14 => 0x35,
        0x11 => 6,
        0x12 => 0x14,
        0x13 | 0x15 => 0x13,
        _ => 0,
    };
    let y = y.wrapping_add(dy as u32);
    let mut left = x.wrapping_sub(0x17);
    if VIEW_X.get(ctx) == 0 && (left as u16 as i16) < 0 {
        left = 0;
    }
    sprites::draw_clipped(ctx, left.wrapping_add(9) as u16, y as u16, BUILD_BAR_FRAME, 1);
    let built = buildings::build_percent(ctx, id) as u16 as i32;
    let alternate = buildings::alternate_build_percent(ctx, id) as u16 as i32;
    let height = (built - alternate) * 60 / 200;
    let colour = match height as u16 {
        0..=0x14 => BAR_LOW,
        0x15..=0x28 => BAR_MID,
        _ => BAR_HIGH,
    };
    let (x0, x1) = (left.wrapping_add(0xa) as u16, left.wrapping_add(0xe) as u16);
    let (y0, y1) = (y.wrapping_add(0x3d).wrapping_sub(height as u32) as u16, y.wrapping_add(0x3c) as u16);
    sprites::fill_span_bytes(ctx, x0, y0, x1, y1, colour, 1);
    let sx = left as u16 as i16 as i32 as u32;
    let sy = y as u16 as i16 as i32 as u32;
    draw_member_rows(ctx, sx, sy, id as u32);
    draw_research_percent(ctx, id, left as u16, y as u16);
}

/// The building type of a laboratory.
const LABORATORY: u8 = 7;
/// The state of a building under construction.
const UNDER_CONSTRUCTION: u8 = 2;

/// P6-43, a host feature: in the panel of the viewer's selected laboratory, the percentage of the
/// research item above the build bar, whose panel starts at (`left`, `y`). Nothing for
/// any other building, one still being built, or with nothing being researched.
fn draw_research_percent(ctx: &mut Ctx, id: u16, left: u16, y: u16) {
    if !ctx.research_in_panel() {
        return;
    }
    let rec = Building::at(id as u32);
    let owner = LIST_OWNER.get(ctx);
    if rec.kind(ctx) != LABORATORY
        || rec.owner(ctx) != owner
        || CLAN_BUILDING.get(ctx, owner as u32) != id
        || rec.state(ctx) == UNDER_CONSTRUCTION
    {
        return;
    }
    let Some(percent) = research::shown_percent(ctx, owner) else { return };
    // The number and its `%`, as on the research page.
    ctx.with_stack(0x10, |ctx, text| {
        crate::crt::string::itoa(ctx, percent as u32, text, 10);
        let end = text + crate::misc::util::line_len(ctx, text);
        ctx.wr8(end, b'%');
        ctx.wr8(end + 1, 0);
        // Right-aligned with the bar, clear of the selection's corner.
        crate::text::draw_map_label(ctx, left.wrapping_add(0x11), y.wrapping_sub(2), text);
    })
}

/// Guest `0x41087e`: a vertical bar for the percentage `value` with its bottom right near
/// (`x`, `y + 0xf`): a column from `x - 0xb` to `x - 8` over 0x10 rows filled with colour 2,
/// then its top `value * 15 / 100` rows (narrower by one, to `x - 9`) filled from the bottom
/// in the colour of `value` (up to 0x23, up to 0x4b, above).
#[port(
    0x41087e,
    frame = 0x24,
    abi = "eax=x:u16, edx=y:u16, ebx=value:u16",
    check = 0xb359_d5ee,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_level_bar(ctx: &mut Ctx, x: u16, y: u16, value: u16) {
    let height = (value as u32 * 15 / 100) as u16;
    let colour = match value {
        0..=0x23 => BAR_LOW,
        0x24..=0x4b => BAR_MID,
        _ => BAR_HIGH,
    };
    let x0 = x.wrapping_sub(0xb);
    sprites::fill_span_bytes(ctx, x0, y, x.wrapping_sub(8), y.wrapping_add(0xf), 2, 1);
    let top = y.wrapping_add(0xf).wrapping_sub(height);
    sprites::fill_span_bytes(ctx, x0, top, x.wrapping_sub(9), y.wrapping_add(0xe), colour, 1);
}

/// The texts of the building info panel of [`draw_building_info`] (French, debug): its title,
/// then one label per row.
const INFO_TITLE: u32 = 0x494004;
const INFO_LABELS: [u32; 19] = [
    0x494012, 0x494021, 0x49406d, 0x49407c, 0x49408b, 0x4940cd, 0x4940dc, 0x4940eb, 0x4940fa, 0x494109, 0x494118,
    0x494127, 0x494136, 0x494157, 0x494166, 0x494175, 0x494184, 0x494193, 0x4941a2,
];
/// The owner names (`PLAYER ONE` to `PLAYER FOUR`, then `PLAYER NEUTRE` for owner 200).
const INFO_OWNERS: [u32; 5] = [0x494030, 0x49403b, 0x494046, 0x494053, 0x49405f];
/// The state names (`MORT`, `DESTRUCTION`, `CONSTRUCTION`, `VENTE`, `TRAVAIL`, `PRET`) and the
/// blank shown for any other state.
const INFO_STATES: [u32; 6] = [0x49409a, 0x49409f, 0x4940ab, 0x4940bd, 0x4940c3, 0x4940b8];
const INFO_BLANK: u32 = 0x4940cb;
/// The digits `0` to `5` shown for the word at +0x7e, and `XXXXX` for any other value.
const INFO_DIGITS: [u32; 6] = [0x494145, 0x494147, 0x494149, 0x49414b, 0x49414d, 0x49414f];
const INFO_OTHER: u32 = 0x494151;

/// What [`draw_building_info`] shows on a row after its label.
enum InfoValue {
    Number(u32),
    Text(u32),
    Nothing,
}

/// Guest `0x401040`: the building info debug panel of building `id` (nothing for `0xffff`): a
/// 300 by 300 box centred in the view limits, outlined and filled, with a centred title and 19
/// rows 10 pixels apart from 0x1e below and right of its corner, each a label and, 0x90 pixels
/// right of it, a number (`itoa`, radix 10) or a name: the id, the owner, the kind, the tile,
/// the state, the progress words, the targets, the tag, the words at +0x7c and +0x78, the word
/// at +0x7e as a digit, the signed words at +0x80 and +0x82, the bytes at +0x74 to +0x76 and
/// the dword at +0x100.
#[port(0x401040, abi = "eax=id:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw_building_info(ctx: &mut Ctx, id: u16) {
    if id == 0xffff {
        return;
    }
    let rec = Building::at(id as u32);
    // Six saved registers and 0x5c bytes of locals; the number text is at the bottom.
    ctx.with_stack(0x74, |ctx, buf| {
        let x0 = (ctx.rd16(VIEW_LIMITS) as i32 - 300) / 2;
        let y0 = (ctx.rd16(VIEW_LIMITS + 2) as i32 - 300) / 2;
        let (x0, y0) = (x0 as u16, y0 as u16);
        sprites::outline_rect(ctx, x0, y0, x0.wrapping_add(300), y0.wrapping_add(300), 1, 1);
        let (x1, y1) = (x0.wrapping_add(299), y0.wrapping_add(299));
        sprites::fill_span_clipped(ctx, x0.wrapping_add(1), y0.wrapping_add(1), x1, y1, 1);
        let (sx, sy) = (x0 as i16 as i32 as u32, y0 as i16 as i32 as u32);
        let (x1, y1) = (x0.wrapping_add(300), y0.wrapping_add(0x14));
        // As in [`crate::text::draw_text_box`]: the residue the callee reads, then its pushed
        // arguments and return address.
        ctx.wr32(buf.wrapping_sub(0x48), crate::text::MEMSET_FILL_RET);
        {
            ctx.call_residue(4, 0x401132);
            crate::text::draw_text_centred(ctx, sx, sy, x1, y1, INFO_TITLE, 1, 1, 1);
        };
        // As in [`crate::hud::info`]: the upper words of the sprite size the text calls read
        // before they are set (the original's centred call left them there).
        ctx.wr16(buf.wrapping_sub(0x2a), 0);
        ctx.wr16(buf.wrapping_sub(0x1e), 0);
        // The text calls go one return address below the frame, as in the original.
        let draw = |ctx: &mut Ctx, x: u32, y: u16, s: u32| {
            crate::text::draw_text(ctx, x, y, s, 0);
        };
        let label_x = x0.wrapping_add(0x1e) as u32;
        let value_x = (label_x as u16).wrapping_add(0x90) as u32;
        let owner = match rec.owner(ctx) {
            o @ 0..=3 => InfoValue::Text(INFO_OWNERS[o as usize]),
            200 => InfoValue::Text(INFO_OWNERS[4]),
            _ => InfoValue::Nothing,
        };
        let state = rec.state(ctx);
        let state = InfoValue::Text(INFO_STATES.get(state as usize).copied().unwrap_or(INFO_BLANK));
        let mode = rec.field_7e(ctx);
        let mode = InfoValue::Text(INFO_DIGITS.get(mode as usize).copied().unwrap_or(INFO_OTHER));
        use InfoValue::*;
        let values = [
            Number(id as u32),
            owner,
            Number(rec.kind(ctx) as u32),
            Number(rec.tile(ctx) as u32),
            state,
            Number(rec.progress(ctx) as u32),
            Number(rec.alternate_progress(ctx) as u32),
            Number(rec.target(ctx) as u32),
            Number(rec.target2(ctx) as u32),
            Number(rec.tag(ctx) as u32),
            Number(rec.field_7c(ctx) as u32),
            Number(rec.link(ctx) as u32),
            mode,
            Number(rec.field_80(ctx) as i16 as i32 as u32),
            Number(rec.field_82(ctx) as i16 as i32 as u32),
            Number(rec.training_active(ctx) as u32),
            Number(rec.level_rising(ctx) as u32),
            Number(rec.level(ctx) as u32),
            // A dword over the end of the slot words.
            Number(ctx.rd32(rec.addr + 0x100)),
        ];
        let mut y = y0.wrapping_add(0x1e);
        for (label, value) in INFO_LABELS.into_iter().zip(values) {
            draw(ctx, label_x, y, label);
            match value {
                Number(v) => {
                    crate::crt::string::itoa(ctx, v, buf, 10);
                    draw(ctx, value_x, y, buf);
                }
                Text(s) => {
                    draw(ctx, value_x, y, s);
                }
                Nothing => {}
            }
            y = y.wrapping_add(10);
        }
    })
}

/// Guest `0x402738`: the work frames of building `id` drawn with the bump on and step 5, for the
/// debug console only (nothing in the game calls it). They go at an offset from (`x`, `y`) by the
/// building's frame set (its tag, 0xb-0xf); any other tag draws set 0xb like the first. The
/// building's owner tints them and the second run is not shaded again.
#[port(
    0x402738,
    frame = 0xc,
    abi = "eax=x:u32, edx=y:u32, ebx=ebx:u32",
    check = 0x6796_73f0,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_work_marks(ctx: &mut Ctx, x: u32, y: u32, ebx: u32) {
    let id = ebx as u16;
    let rec = Building::at(id as u32);
    let (set, dx, dy) = match rec.tag(ctx).wrapping_sub(0xb) {
        1 => (0xc, 0x14, 0x14),
        2 => (0xd, 0x23, 0x23),
        3 => (0xe, 0x2d, 0),
        4 => (0xf, 5, 5),
        _ => (0xb, 0x26, 0x23),
    };
    let tint = rec.owner(ctx);
    let px = x.wrapping_add(dx) as u16 as i16 as i32 as u32;
    let py = y.wrapping_add(dy) as u16 as i16 as i32 as u32;
    ctx.call_residue(4, 0x40279e);
    buildings::draw::draw_work_frames(ctx, set, px, py, 5, ebx, id, 0, 1, tint);
}

/// Guest `0x402c98`: the work frames of building `id` drawn at (`x`, `y`) when it is
/// [`buildings::charged_at_7`] or its word at +0x7e is not 0, for the debug console only. The
/// frames go at an offset from the corner (`x - 0x40`, `y + 0x40`) by the frame set (the tag),
/// with step 2 (6 once that word reaches 2) and no bump; a building rising at level 0
/// ([`buildings::idle_at_0`]) with that word at 1 draws nothing. For a tag outside 0xb-0xf the
/// x comes from `edi` and the y from the frame, as left over in the original.
#[port(
    0x402c98,
    frame = 0x18,
    abi = "eax=x:u32, edx=y:u32, ebx=id:u16, edi=edi:u32",
    check = 0x5c7d_82a7,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_work_marks_charged(ctx: &mut Ctx, x: u32, y: u32, id: u16, edi: u32) {
    let rec = Building::at(id as u32);
    // Three saved registers and 12 bytes of locals: y + 6 at +0, the y of the frames at +4, the
    // step at +8.
    ctx.with_stack(0x18, |ctx, esp| {
        if buildings::charged_at_7(ctx, id) as u8 == 0 && rec.field_7e(ctx) == 0 {
            return;
        }
        ctx.wr16(esp, y.wrapping_add(6) as u16);
        let left = x.wrapping_sub(0x40);
        let top = y.wrapping_add(0x40);
        let level = rec.field_7e(ctx) as i16;
        let step = if level < 2 { 2 } else { 6 };
        ctx.wr8(esp + 8, step);
        let mut edi = edi;
        let adjust = match rec.tag(ctx).wrapping_sub(0xb) {
            0 => Some((0x2, 0x2)),
            1 => Some((-0x14, -0x18)),
            2 => Some((-0x20, 0)),
            3 => Some((-0x3, -0x2e)),
            4 => Some((-0x13, -0x28)),
            _ => None,
        };
        if let Some((dx, dy)) = adjust {
            edi = left.wrapping_add(dx as u32);
            ctx.wr16(esp + 4, top.wrapping_add(dy as u32) as u16);
        }
        if level == 1 && buildings::idle_at_0(ctx, id) as u8 != 0 {
            return;
        }
        let tint = rec.owner(ctx);
        let set = rec.tag(ctx);
        let px = edi as u16 as i16 as i32 as u32;
        let py = ctx.rd16(esp + 4) as i16 as i32 as u32;
        ctx.call_residue(4, 0x402d73);
        buildings::draw::draw_work_frames(ctx, set, px, py, step, edi, id, 0, 0, tint);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::research::DISCOVERIES_THIS_MISSION;
    use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, SPRITE_TABLE, TINT_TABLES, VIEW_RECT};
    use crate::layout::units::{MemberList, UNITS_PTR, Unit, UnitStats};
    use crate::port::testing::{FlatBackend, clear_screen as clear, drawn, sprite_screen};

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
            Unit::from_addr(UNITS).offset(slot as i32).set_owner(ctx, 1);
            Unit::from_addr(UNITS).offset(slot as i32).set_kind(ctx, kind);
        }
        // Type 3 is idle at word 7, type 9 at word 0.
        UnitStats::at(3).set_max_health(ctx, 7);
    }

    /// Non-zero divisors for the progress and build percentages (the original divides by them):
    /// every building type's build time, every unit type's first and +8 words, the learning times.
    fn divisors(ctx: &mut Ctx) {
        crate::layout::buildings::BUILD_UNIT.set(ctx, 100);
        for kind in 0..0x20u32 {
            crate::layout::buildings::BuildingType::at(kind).set_build_time(ctx, 100);
            UnitStats::at(kind).set_recruit_time(ctx, 10);
            UnitStats::at(kind).set_max_health(ctx, 7);
        }
        for k in 0..5u32 {
            crate::layout::sections::IniSection::at(k).set_learning(ctx, 10);
        }
    }

    fn pixel(ctx: &Ctx, x: u32, y: u32) -> u8 {
        ctx.rd8(SCREEN + y * STRIDE + x)
    }

    /// Building 0 owned by clan 1 with members `units` in its list.
    fn building(ctx: &mut Ctx, units: &[u16]) {
        let rec = Building::at(0);
        rec.set_owner(ctx, 1);
        let list = MemberList::from_addr(members(0));
        list.set_len(ctx, units.len() as u16);
        list.set_slots(ctx, units.len() as u16);
        for (i, &u) in units.iter().enumerate() {
            list.set_values(ctx, i as u32, u);
            list.set_kinds(ctx, i as u32, 1);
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
        Unit::from_addr(UNITS).offset(1).set_health(&mut ctx, 5);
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
        let list = Unit::from_addr(UNITS).load();
        // Entries: kind 2 (value 1), kind 3, kind 2 (value 2), kind 1.
        list.set_slots(&mut ctx, 4);
        for (i, (k, v)) in [(2u8, 1u16), (3, 0), (2, 2), (1, 0)].into_iter().enumerate() {
            list.set_kinds(&mut ctx, i as u32, k);
            list.set_values(&mut ctx, i as u32, v);
        }
        draw_group_row(&mut ctx, 5, 10, 0);
        // Two kind 2 marks skip the next entry; then the second kind 2 adds two more and skips
        // the kind 1 entry.
        let col: Vec<u8> = (0..5).map(|i| pixel(&ctx, 5, 10 + i * 8)).collect();
        assert_eq!(col, [KIND_2_MARK as u8, KIND_2_MARK as u8, KIND_2_MARK as u8, KIND_2_MARK as u8, 0]);
        // A group of one draws nothing.
        list.set_slots(&mut ctx, 1);
        draw_group_row(&mut ctx, 50, 10, 0);
        assert_eq!(pixel(&ctx, 50, 10), 0);
        // Kinds 1 and 3.
        list.set_slots(&mut ctx, 2);
        list.set_kinds(&mut ctx, 0, 1);
        list.set_kinds(&mut ctx, 1, 3);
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

    #[test]
    fn member_rows_by_kind() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        building(&mut ctx, &[0, 1]);
        // Kind 0: a column of tinted marks.
        draw_member_rows(&mut ctx, 10, 20, 0);
        assert_eq!([pixel(&ctx, 10, 20), pixel(&ctx, 10, 28), pixel(&ctx, 10, 36)], [0x3c, 0x3c, 0]);
        // Kind 3: seven marks 0x20 below, tinted up to the owner's storage fill.
        Building::at(0).set_kind(&mut ctx, 3);
        Storage::at(1).set_fill(&mut ctx, 2);
        draw_member_rows(&mut ctx, 10, 100, 0);
        let row: Vec<u8> = (0..8).map(|i| pixel(&ctx, 10 + 0x3f + i * 8, 100 + 16 + 0x20)).collect();
        assert_eq!(row, [0x3d, 0x3d, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0]);
        // Kind 4: four marks, tinted below the link word.
        Building::at(0).set_kind(&mut ctx, 4);
        Building::at(0).set_link(&mut ctx, 1);
        draw_member_rows(&mut ctx, 10, 200, 0);
        let row: Vec<u8> = (0..5).map(|i| pixel(&ctx, 10 + 0x20 + i * 8, 200 + 16 + 0x20)).collect();
        assert_eq!(row, [0x3d, 0x3b, 0x3b, 0x3b, 0]);
        // Kinds 0x13 and 8 go to the other rows.
        Building::at(0).set_kind(&mut ctx, 0x13);
        draw_member_rows(&mut ctx, 300, 20, 0);
        Building::at(0).set_kind(&mut ctx, 8);
        draw_member_rows(&mut ctx, 300, 300, 0);
        assert_ne!(pixel(&ctx, 300, 300), 0);
    }

    #[test]
    fn gauge_follows_the_training_steps_and_the_minimap_side() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        divisors(&mut ctx);
        sprite_screen(&mut ctx, GAUGE_FILL..GAUGE_FRAME as u32 + 1);
        ctx.wr16(VIEW_LIMITS, 800);
        ctx.wr16(VIEW_LIMITS + 2, 600);
        building(&mut ctx, &[0]);
        LIST_OWNER.set(&mut ctx, 1);
        GAUGE_BUILDING.set(&mut ctx, 0);
        // Every kind that produces, with and without training, on both sides of the screen. The
        // one-pixel sprites draw the fill sprite of an empty gauge (its low byte, 0x4b) at the
        // gauge's corner: (0, 0) at the corner, the right edge (800 - width 1) by the minimap,
        // whose position is 0, left of the middle.
        for by_minimap in [0u8, 1] {
            GAUGE_BY_MINIMAP.set(&mut ctx, by_minimap);
            let x = if by_minimap != 0 { 799 } else { 0 };
            for kind in [0x1u8, 0x2, 0x5, 0xd, 0xe, 0x14, 0x10, 0x0] {
                for (training, mode, extra) in [(0u8, 0u16, 0u8), (1, 0, 0), (1, 1, 1), (1, 2, 0), (1, 0, 1)] {
                    clear(&mut ctx);
                    let rec = Building::at(0);
                    rec.set_kind(&mut ctx, kind);
                    rec.set_training_active(&mut ctx, training);
                    rec.set_field_7e(&mut ctx, mode);
                    rec.set_field_104(&mut ctx, extra);
                    draw_progress_gauge(&mut ctx);
                    // Kind 0 never; the steps only while training, kind 0xe only at mode 1.
                    let steps = kind != 0 && training != 0 && (kind != 0xe || mode == 1);
                    let mut want = if steps { vec![(x, 0, 0x4b)] } else { vec![] };
                    // Kind 0x14 with +0x104 at 1 adds its amount one gauge width over: towards the
                    // middle by the minimap; at the corner the width is a stale 0, so it overlaps.
                    if kind == 0x14 && extra == 1 && by_minimap != 0 {
                        want.insert(0, (798, 0, 0x4b));
                    }
                    assert_eq!(drawn(&ctx), want, "minimap {by_minimap} kind {kind:#x} {training} {mode} {extra}");
                }
            }
        }
        // Another clan's building: nothing drawn, whatever the kind.
        clear(&mut ctx);
        Building::at(0).set_owner(&mut ctx, 2);
        draw_progress_gauge(&mut ctx);
        assert_eq!(drawn(&ctx), []);
    }

    #[test]
    fn the_gauge_shows_the_viewing_clans_building_when_none_is_picked() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        divisors(&mut ctx);
        sprite_screen(&mut ctx, GAUGE_FILL..GAUGE_FRAME as u32 + 1);
        ctx.wr16(VIEW_LIMITS, 800);
        ctx.wr16(VIEW_LIMITS + 2, 600);
        building(&mut ctx, &[0]);
        LIST_OWNER.set(&mut ctx, 1);
        CLAN_BUILDING.set(&mut ctx, 1, 0);
        GAUGE_BUILDING.set(&mut ctx, 0xffff);
        Building::at(0).set_kind(&mut ctx, 0x5);
        Building::at(0).set_training_active(&mut ctx, 1);
        draw_progress_gauge(&mut ctx);
        assert_eq!(drawn(&ctx), [(0, 0, 0x4b)]);
        // The viewing clan has no slot building either: nothing.
        clear(&mut ctx);
        CLAN_BUILDING.set(&mut ctx, 1, 0xffff);
        draw_progress_gauge(&mut ctx);
        assert_eq!(drawn(&ctx), []);
    }

    #[test]
    fn the_research_percentage_is_only_in_the_selected_laboratorys_panel() {
        use crate::layout::research::{ResearchState, item};
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        sprite_screen(&mut ctx, 0x23d5..0x2430);
        ctx.wr16(VIEW_LIMITS, 800);
        ctx.wr16(VIEW_LIMITS + 2, 600);
        building(&mut ctx, &[0]);
        let rec = Building::at(0);
        rec.set_kind(&mut ctx, LABORATORY);
        rec.set_state(&mut ctx, 4);
        LIST_OWNER.set(&mut ctx, 1);
        CLAN_BUILDING.set(&mut ctx, 1, 0);
        let state = ResearchState::at(1);
        let level = ctx.rd8(state.addr) as u32;
        item(0, level).set_effect(&mut ctx, 1);
        item(0, level).set_cost(&mut ctx, 100);
        state.set_progress(&mut ctx, 42.0);
        let shows = |ctx: &mut Ctx| {
            clear(ctx);
            draw_research_percent(ctx, 0, 100, 200);
            !drawn(ctx).is_empty()
        };
        // Not a player's run.
        assert!(!shows(&mut ctx));
        drop(ctx);
        b.research_in_panel = true;
        let mut ctx = b.ctx();
        assert!(shows(&mut ctx));
        // Another building selected, another clan's, under construction, no laboratory, two
        // discoveries made.
        CLAN_BUILDING.set(&mut ctx, 1, 1);
        assert!(!shows(&mut ctx));
        CLAN_BUILDING.set(&mut ctx, 1, 0);
        LIST_OWNER.set(&mut ctx, 0);
        assert!(!shows(&mut ctx));
        LIST_OWNER.set(&mut ctx, 1);
        rec.set_state(&mut ctx, UNDER_CONSTRUCTION);
        assert!(!shows(&mut ctx));
        rec.set_state(&mut ctx, 4);
        rec.set_kind(&mut ctx, 6);
        assert!(!shows(&mut ctx));
        rec.set_kind(&mut ctx, LABORATORY);
        DISCOVERIES_THIS_MISSION.set(&mut ctx, 1, 2);
        assert!(!shows(&mut ctx));
    }

    #[test]
    fn build_bars_and_level_bars_colour_by_height() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        divisors(&mut ctx);
        building(&mut ctx, &[]);
        for kind in 0..0x16u8 {
            Building::at(0).set_kind(&mut ctx, kind);
            draw_build_bar(&mut ctx, 0, 100, 300);
        }
        // Kind 0xc draws nothing at all.
        Building::at(0).set_kind(&mut ctx, 0xc);
        draw_build_bar(&mut ctx, 0, 100, 300);
        for value in [0u16, 0x30, 0x80] {
            draw_level_bar(&mut ctx, 100, 300, value);
        }
        // Above 0x4b the top of the bar is the high colour.
        draw_level_bar(&mut ctx, 100, 300, 0x80);
        assert_eq!(pixel(&ctx, 100 - 10, 300 + 0xf - 1), BAR_HIGH);
    }

    #[test]
    fn work_marks_draw_their_frame_set_for_each_tag() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        sprite_screen(&mut ctx, 0x1000..0x1400);
        building(&mut ctx, &[]);
        // Step 5 of each set, at the set's offset from (100, 100). The one-pixel sprites draw
        // their index's low byte: the second run's sprite (base + 5 * 4), drawn over the first;
        // sets 0xc and 0xf end with their extra sprite (0x1245, 0x1189). Tag 0x10 draws set 0xb.
        for (tag, at, value) in [
            (0xbu8, (100 + 0x26, 100 + 0x23), 0x76u8),
            (0xc, (100 + 0x14, 100 + 0x14), 0x45),
            (0xd, (100 + 0x23, 100 + 0x23), 0xe6),
            (0xe, (100 + 0x2d, 100), 0xe6),
            (0xf, (100 + 5, 100 + 5), 0x89),
            (0x10, (100 + 0x26, 100 + 0x23), 0x76),
        ] {
            clear(&mut ctx);
            Building::at(0).set_tag(&mut ctx, tag);
            draw_work_marks(&mut ctx, 100, 100, 0);
            assert_eq!(drawn(&ctx), [(at.0, at.1, value)], "tag {tag:#x}");
        }
        // Charged marks: neither charged nor at a level draws nothing, level 1 of a building
        // rising at level 0 neither; level 2 draws at step 6 (0x10d2 + 6 * 4 for set 0xd) at the
        // set's offset from the corner (300 - 0x40, 300 + 0x40).
        for (tag, training, mode, state, want) in [
            (0xbu8, 1u8, 0u16, 0u8, None),
            (0xc, 1, 1, 0, None),
            (0xd, 1, 2, 0, Some((300 - 0x40 - 0x20, 300 + 0x40, 0xea))),
            (0xe, 1, 1, 1, None),
            (0xf, 0, 1, 0, None),
            (0x13, 0, 0, 0, None),
        ] {
            clear(&mut ctx);
            Building::at(0).set_tag(&mut ctx, tag);
            Building::at(0).set_training_active(&mut ctx, training);
            Building::at(0).set_field_7e(&mut ctx, mode);
            Building::at(0).set_state(&mut ctx, state);
            draw_work_marks_charged(&mut ctx, 300, 300, 0, 0);
            assert_eq!(drawn(&ctx), want.into_iter().collect::<Vec<_>>(), "tag {tag:#x} mode {mode}");
        }
    }

    #[test]
    fn the_building_info_panel_lists_the_building() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        sprite_screen(&mut ctx, 0x1e00..0x2b00);
        ctx.wr16(VIEW_LIMITS, 800);
        ctx.wr16(VIEW_LIMITS + 2, 600);
        crate::layout::video::BLOCK_B.set(&mut ctx, 0x00a0_0000);
        draw_building_info(&mut ctx, 0xffff);
        building(&mut ctx, &[0]);
        // Owners 0 to 3, 200 (neutral) and another clan (no name), each with a state and a mode.
        for owner in [0u8, 1, 2, 3, 200, 5] {
            for state in 0..8u8 {
                let rec = Building::at(0);
                rec.set_owner(&mut ctx, owner);
                rec.set_state(&mut ctx, state);
                rec.set_field_7e(&mut ctx, state as u16);
                draw_building_info(&mut ctx, 0);
            }
        }
        // The outline of the 300 by 300 box, centred in the 800 by 600 view.
        assert_eq!(pixel(&ctx, 250, 150), 1);
    }
}
