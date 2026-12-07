//! The step box, the unit row of the group panel and the info panel (P3-029).

use crate::clan_tables;
use crate::diplomacy;
use crate::hud::panels;
use crate::layout::TICK_COUNTER;
use crate::layout::map::VIEW_H;
use crate::layout::misc::{STEP_BOX_SHOWN, STEP_COUNT, STEP_KEY, STEP_LIMIT, STEP_VALUE};
use crate::layout::sprites::VIEW_LIMITS;
use crate::layout::units::{LIST_OWNER, UNITS_PTR, UnitStats};
use crate::layout::video::{VIDEO_BYTE, VIDEO_WORD};
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};
use crate::text;
use crate::units;

/// Guest `0x40f8aa`: when [`STEP_KEY`] is set and [`STEP_COUNT`] has reached [`STEP_LIMIT`],
/// shows the key text, then `:` and [`STEP_VALUE`] unless it is 0xffff, in a text box (font 1)
/// at (`x` + 0x18, `y` + 0x10), where `y` first grows by 0x78 when the view is 0x280 wide and
/// `y` is not above 32 times its height. The view limits are 800 by 600 during the call.
#[port(0x40f8aa, abi = "eax=x:u16, edx=y:u16", check = 0x6b28_934d, clobbers = "eax, edx, eflags")]
pub fn draw_step_box(ctx: &mut Ctx, x: u16, y: u16) {
    if STEP_KEY.get(ctx) == 0 || STEP_COUNT.get(ctx) < STEP_LIMIT.get(ctx) {
        return;
    }
    STEP_BOX_SHOWN.set(ctx, 1);
    let key = STEP_KEY.get(ctx);
    // Two saved words, the 0x34-byte frame and four saved registers.
    ctx.with_stack(0x4c, |ctx, base| {
        let buf = base + 8;
        let buf2 = base + 0x30;
        let len = ctx.direct(|ctx| crate::misc::util::line_len(ctx, key)) as u16;
        copy(ctx, key, buf, len as u32 + 1);
        let value = STEP_VALUE.get(ctx);
        if value != 0xffff {
            ctx.with_stack(4, |ctx, _| crate::crt::string::itoa(ctx, value as u32, buf2, 10));
            ctx.wr8(buf + len as u32, b':');
            let len2 = ctx.direct(|ctx| crate::misc::util::line_len(ctx, buf2));
            copy(ctx, buf2, buf + len as u32 + 1, len2 & 0xffff);
            let len3 = ctx.direct(|ctx| crate::misc::util::line_len(ctx, buf2)) & 0xffff;
            ctx.wr8(buf + len as u32 + len3 + 1, 0);
        }
        let mut y = y;
        if ctx.rd16(VIEW_LIMITS) == 0x280 && (y as i32) >= (VIEW_H.get(ctx) as i32) << 5 {
            y = y.wrapping_add(0x78);
        }
        let (w, h) = (ctx.rd16(VIEW_LIMITS), ctx.rd16(VIEW_LIMITS + 2));
        ctx.wr16(VIEW_LIMITS, 0x320);
        ctx.wr16(VIEW_LIMITS + 2, 0x258);
        let (bx, by) = (x.wrapping_add(0x18), y.wrapping_add(0x10));
        ctx.with_stack(12, |ctx, ret| {
            for (k, v) in [0x40fa02, 1, 0].into_iter().enumerate() {
                ctx.wr32(ret + k as u32 * 4, v);
            }
            text::draw_text_box(ctx, bx, by, buf, 1)
        });
        ctx.wr16(VIEW_LIMITS, w);
        ctx.wr16(VIEW_LIMITS + 2, h);
    });
}

/// Copies `n` bytes (dwords then bytes in the original; no overlap).
fn copy(ctx: &mut Ctx, from: u32, to: u32, n: u32) {
    for i in 0..n {
        let v = ctx.rd8(from.wrapping_add(i));
        ctx.wr8(to.wrapping_add(i), v);
    }
}

/// Guest `0x410be4`: the unit `id` in the group panel at (`x`, `y`), for a unit of the viewing
/// owner ([`LIST_OWNER`]): a health bar (`health * 100 / stat word`), a marker at (x - 8, y - 2)
/// (sprite `0x1e2b` + word +4, tinted by the owner unless it is 200) for a unit of a marker type
/// that is not at full word +0x76 with word +0x74 below 100 on an odd fifth, a rank sprite
/// (`0x1e46` + rank, every fifth tick when byte +0xba is set), the group row and, for kinds 0xe
/// and 0x10, five pips by byte +0xda.
#[port(0x410be4, abi = "eax=x:u16, edx=y:u16, ebx=id:u16", check = 0x5bdc_2d12, clobbers = "eax, edx, ebx, eflags")]
pub fn draw_unit_row(ctx: &mut Ctx, x: u16, y: u16, id: u16) {
    let rec = |ctx: &Ctx| UNITS_PTR.get(ctx).wrapping_add(id as u32 * 0x114);
    if units::records::owner(ctx, id) != LIST_OWNER.get(ctx) {
        return;
    }
    let esi = rec(ctx);
    let kind = ctx.rd8(esi + 1);
    let health = ctx.rd16(esi + 0x9a) as i32 * 100;
    let stat = units::records::stat_word_4(ctx, id) as i32;
    let pct = (health / stat) as u16;
    panels::draw_level_bar(ctx, x, y, pct);
    let (mx, my) = (x.wrapping_sub(8), y.wrapping_sub(2));
    let r = rec(ctx);
    let steady = ctx.rd16(r + 4) == ctx.rd16(r + 0x76) && ctx.rd16(r + 0x74) < 100;
    let marker =
        if steady && LIST_OWNER.get(ctx) == ctx.rd8(esi) { (ctx.rd16(esi + 0x74) / 5).is_multiple_of(2) } else { true };
    if marker {
        let r = rec(ctx);
        if units::ops::is_type_a_reg(ctx, ctx.rd8(r + 1) as u32) as u8 != 0 {
            let owner = ctx.rd8(r);
            let index = ctx.rd16(r + 4).wrapping_add(0x1e2b);
            if owner == 200 {
                sprites::draw_clipped(ctx, mx, my, index, 1);
            } else {
                runs::draw_tinted(ctx, mx, my, index, 1, owner);
            }
        }
    }
    let ranked = ctx.rd8(esi + 0xba) == 0 || TICK_COUNTER.get(ctx).is_multiple_of(5);
    if ranked {
        let r = rec(ctx);
        let rank = units::state::unit_rank_class(ctx, id) as u8;
        if units::kinds::class_low_or_19(ctx, ctx.rd8(r + 1)) != 0 && rank != 0 {
            sprites::draw_clipped(ctx, mx, my, 0x1e46 + rank as u16, 1);
        }
    }
    panels::draw_group_row(ctx, x, y.wrapping_add(10), id);
    if kind == 0xe || kind == 0x10 {
        let have = units::ops::byte_da(ctx, id) as u8 as u16;
        for i in 0..5u16 {
            let sprite = if i < have { 0x2a3d } else { 0x2a3b };
            sprites::draw_clipped(ctx, x.wrapping_add(8 * i), y.wrapping_add(0x1e), sprite, 1);
        }
    }
}

/// Guest `0x4408b7`: the info panel of the unit [`VIDEO_WORD`] for [`VIDEO_BYTE`] 1, the building
/// of that id (`0x401040`) for 3, else nothing.
#[port(0x4408b7, abi = "", check = 0xe853_9bbf, clobbers = "eax, eflags")]
pub fn draw_info_panel(ctx: &mut Ctx) {
    match VIDEO_BYTE.get(ctx) {
        1 => draw_unit_info(ctx, VIDEO_WORD.get(ctx)),
        3 => panels::draw_building_info(ctx, VIDEO_WORD.get(ctx)),
        _ => {}
    }
}

type FlagTest = fn(&mut Ctx, u16) -> u8;

const UNIT_CLASSES: [(u8, u32); 6] =
    [(0, 0x4944bf), (1, 0x4944ca), (2, 0x4944d5), (3, 0x4944e2), (4, 0x4944fc), (200, 0x4944ee)];
const ALLY_NAMES: [u32; 4] = [0x494515, 0x494520, 0x49452b, 0x494538];
const MODE_88: [(u8, u32); 6] =
    [(0, 0x4946de), (1, 0x4946e8), (3, 0x4946f5), (4, 0x494701), (5, 0x49470f), (6, 0x49471e)];

/// What the unit info panel (`0x4408b7`, debug) draws: 300 by 300 box centred in the view limits
/// with a title and rows of a label at x + 0x1e and a value 0x50 pixels right of it.
fn draw_unit_info(ctx: &mut Ctx, id: u16) {
    if id == 0xffff {
        return;
    }
    let rec = UNITS_PTR.get(ctx).wrapping_add(id as u32 * 0x114);
    // Six saved registers, the 0x70-byte frame and the pushed id; the number text is at +4.
    ctx.with_stack(0x8c, |ctx, base| {
        let buf = base + 4;
        let x0 = ((ctx.rd16(VIEW_LIMITS) as i32 - 300) / 2) as u16;
        let y0 = ((ctx.rd16(VIEW_LIMITS + 2) as i32 - 300) / 2) as u16;
        // These calls push their stack arguments, then the return address.
        ctx.with_stack(0xc, |ctx, sp| {
            ctx.wr32(sp + 4, 1);
            ctx.wr32(sp + 8, 1);
            sprites::outline_rect(ctx, x0, y0, x0.wrapping_add(300), y0.wrapping_add(300), 1, 1)
        });
        ctx.with_stack(8, |ctx, sp| {
            ctx.wr32(sp + 4, 1);
            let (x1, y1) = (x0.wrapping_add(299), y0.wrapping_add(299));
            sprites::fill_span_clipped(ctx, x0.wrapping_add(1), y0.wrapping_add(1), x1, y1, 1)
        });
        let (sx, sy) = (x0 as i16 as i32 as u32, y0 as i16 as i32 as u32);
        let (x1, y1) = (x0.wrapping_add(300), y0.wrapping_add(0x14));
        const TITLE: u32 = 0x4944a4;
        // As in [`panels::draw_building_info`]: the residue the callee reads, then its pushed
        // arguments and return address.
        ctx.wr32(base.wrapping_sub(0x48), text::MEMSET_FILL_RET);
        ctx.with_stack(0x14, |ctx, ret| {
            for (k, v) in [0x43fb2a, TITLE, 1, 1, 1].into_iter().enumerate() {
                ctx.wr32(ret + k as u32 * 4, v);
            }
            text::draw_text_centred(ctx, sx, sy, x1, y1, TITLE, 1, 1, 1);
        });
        // The upper words of the sprite size the text calls read before they are set.
        ctx.wr16(base.wrapping_sub(0x2a), 0);
        ctx.wr16(base.wrapping_sub(0x1e), 0);
        let ecx = std::cell::Cell::new(0u32);
        let draw = |ctx: &mut Ctx, x: u16, y: u16, s: u32| {
            ecx.set(ctx.with_stack(4, |ctx, _| text::draw_text(ctx, x as u32, y, s, 0)));
        };
        let num = |ctx: &mut Ctx, v: u32| ctx.with_stack(4, |ctx, _| crate::crt::string::itoa(ctx, v, buf, 10));
        let rd8 = |ctx: &Ctx, o: u32| ctx.rd8(rec + o) as u32;
        let rd16 = |ctx: &Ctx, o: u32| ctx.rd16(rec + o) as u32;
        let xl = x0.wrapping_add(0x1e);
        let x50 = xl.wrapping_add(0x50);
        let mut y = y0.wrapping_add(0x1e);
        let step = |y: &mut u16| *y = y.wrapping_add(0xa);
        draw(ctx, xl, y, 0x4944af);
        num(ctx, id as u32);
        draw(ctx, x50, y, buf);
        step(&mut y);
        draw(ctx, xl, y, 0x4944b7);
        let owner = ctx.rd8(rec);
        if let Some(&(_, s)) = UNIT_CLASSES.iter().find(|(k, _)| *k == owner) {
            draw(ctx, x50, y, s);
        }
        step(&mut y);
        draw(ctx, xl, y, 0x49450b);
        step(&mut y);
        for j in 0..4u8 {
            if j == owner {
                continue;
            }
            if ctx.direct(|ctx| diplomacy::allied(ctx, owner, j)) {
                draw(ctx, x50, y, ALLY_NAMES[j as usize]);
                step(&mut y);
            }
        }
        let kind = ctx.rd8(rec + 1);
        draw(ctx, xl, y, 0x494561);
        let name = ctx.direct(|ctx| units::records::stats_field_addr(ctx, kind));
        draw(ctx, x50, y, name);
        step(&mut y);
        let stat30 = ctx.rd16(UnitStats::BASE + kind as u32 * UnitStats::STRIDE + 0x30) as u32;
        let rows: [(u32, u32); 3] = [(0x494569, rd8(ctx, 0xaf)), (0x494575, rd16(ctx, 0x9a)), (0x49457f, rd16(ctx, 4))];
        for (label, v) in rows {
            draw(ctx, xl, y, label);
            num(ctx, v);
            draw(ctx, x50, y, buf);
            step(&mut y);
        }
        let v = rd16(ctx, 0x76);
        draw(ctx, xl, y, 0x494589);
        num(ctx, v);
        draw(ctx, x50, y, buf);
        step(&mut y);
        let v = rd16(ctx, 0x74);
        draw(ctx, xl, y, 0x494593);
        num(ctx, v);
        draw(ctx, x50, y, buf);
        step(&mut y);
        let v = ctx.direct(|ctx| clan_tables::entry_field(ctx, owner, 0, kind, ecx.get())) & 0xffff;
        draw(ctx, xl, y, 0x49459c);
        num(ctx, v);
        draw(ctx, x50, y, buf);
        step(&mut y);
        draw(ctx, xl, y, 0x4945a5);
        num(ctx, stat30);
        draw(ctx, x50, y, buf);
        step(&mut y);
        let v = ctx.direct(|ctx| clan_tables::entry_field(ctx, owner, 3, kind, ecx.get())) & 0xffff;
        draw(ctx, xl, y, 0x4945af);
        num(ctx, v);
        draw(ctx, x50, y, buf);
        step(&mut y);
        let v = rd16(ctx, 0x102);
        draw(ctx, xl, y, 0x4945ba);
        num(ctx, v);
        draw(ctx, x50, y, buf);
        step(&mut y);
        draw(ctx, xl, y, 0x4945c2);
        // The values by the byte at +2, drawn at the label's row.
        let kind2 = ctx.rd8(rec + 2);
        let single = |ctx: &mut Ctx, y: u16, s: u32| draw(ctx, x50, y, s);
        let pick = |table: &[u32; 4], v: u32| table.get(v as usize).copied();
        match kind2 {
            0 => single(ctx, y, 0x494698),
            1 => {
                single(ctx, y, 0x4946a5);
                step(&mut y);
                if let Some(s) = pick(&[0x4946ac, 0x4946b4, 0x4946bc, 0x4946c4], rd8(ctx, 0x8a)) {
                    single(ctx, y, s);
                }
            }
            2 => single(ctx, y, 0x494667),
            3 => single(ctx, y, 0x494676),
            4 => single(ctx, y, 0x49469d),
            5 | 0x12 => {
                let (first, label, names) = if kind2 == 5 {
                    (0x494630, 0x49463b, [0x494647, 0x49464f, 0x494657, 0x49465f])
                } else {
                    (0x4945e5, 0x4945f1, [0x4945fd, 0x494605, 0x49460d, 0x494615])
                };
                single(ctx, y, first);
                step(&mut y);
                draw(ctx, xl, y, label);
                let v = rd8(ctx, 0x82);
                num(ctx, v);
                draw(ctx, x50, y, buf);
                step(&mut y);
                if let Some(s) = pick(&names, rd8(ctx, 0x89)) {
                    single(ctx, y, s);
                }
            }
            7 => single(ctx, y, 0x4945c8),
            0xb => single(ctx, y, 0x49461d),
            0xd => single(ctx, y, 0x494682),
            0xe => single(ctx, y, 0x494692),
            0xf => single(ctx, y, 0x494628),
            0x10 => single(ctx, y, 0x4945dc),
            0x11 => single(ctx, y, 0x4945d4),
            0x13 => single(ctx, y, 0x49468a),
            _ => single(ctx, y, 0x4946cc),
        }
        step(&mut y);
        draw(ctx, xl, y, 0x4946d6);
        let m = ctx.rd8(rec + 0x88);
        if let Some(&(_, s)) = MODE_88.iter().find(|(k, _)| *k == m) {
            draw(ctx, x50, y, s);
        }
        let field = |ctx: &mut Ctx, y: &mut u16, label: u32, v: u32, vx: u16| {
            step(y);
            draw(ctx, xl, *y, label);
            num(ctx, v);
            draw(ctx, vx, *y, buf);
        };
        let v = rd16(ctx, 8);
        field(ctx, &mut y, 0x49472d, v, x50);
        let v = rd16(ctx, 0x7e);
        field(ctx, &mut y, 0x494734, v, x50);
        let v = rd8(ctx, 0x91);
        field(ctx, &mut y, 0x49473a, v, x50);
        let v = rd8(ctx, 0x90);
        num(ctx, v);
        draw(ctx, xl.wrapping_add(0x6e), y, buf);
        let v = rd16(ctx, 0xb2);
        field(ctx, &mut y, 0x494745, v, x50);
        let v = rd16(ctx, 0x70);
        field(ctx, &mut y, 0x49474e, v, x50);
        let v = rd8(ctx, 0xbc);
        field(ctx, &mut y, 0x494753, v, x50);
        step(&mut y);
        if ctx.direct(|ctx| units::kinds::class_0e_10(ctx, kind)) != 0 {
            draw(ctx, xl, y, 0x49475b);
            let v = rd8(ctx, 0xda);
            num(ctx, v);
            draw(ctx, x50, y, buf);
            step(&mut y);
        }
        if kind == 4 {
            draw(ctx, xl, y, 0x494765);
            let v = ctx.direct(|ctx| units::ops::byte_da(ctx, id)) & 0xff;
            num(ctx, v);
            draw(ctx, x50, y, buf);
            step(&mut y);
        }
        draw(ctx, xl, y, 0x49476b);
        step(&mut y);
        let dc: [(FlagTest, u32, u32); 3] = [
            (units::orders::flag_dc_bit1, 0x494771, 0xe4),
            (units::orders::flag_dc_bit2, 0x49477a, 0xe8),
            (units::orders::flag_dc_bit3, 0x494781, 0xec),
        ];
        for (test, label, off) in dc {
            if ctx.direct(|ctx| test(ctx, id)) != 0 {
                draw(ctx, xl.wrapping_add(0xa), y, label);
                let v = ctx.rd32(rec + off);
                num(ctx, v);
                draw(ctx, x50, y, buf);
                step(&mut y);
            }
        }
        let x5a = xl.wrapping_add(0x5a);
        for (n, (label, off)) in
            [(0x494788, 0xf5), (0x494794, 0xf6), (0x4947a1, 0xf7), (0x4947ad, 0xf8)].into_iter().enumerate()
        {
            if n > 0 {
                step(&mut y);
            }
            draw(ctx, xl, y, label);
            let v = rd8(ctx, off);
            num(ctx, v);
            draw(ctx, x5a, y, buf);
        }
    })
}

#[cfg(test)]
#[path = "info_tests.rs"]
mod info_tests;
