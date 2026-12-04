//! Pieces of the building draw of the map view (`0x407dd3`): the four corner marks around a
//! building, the animated frames of a working building and the rising scaffold of a building of
//! kind 0x14 (P3-025).

use crate::buildings;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, BuildingType, LOOP_FLAGS};
use crate::layout::map::{VIEW_H, VIEW_W};
use crate::map;
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};

/// The sprite whose size frames the corner marks, by building kind (`None`: the caller's ECX).
fn frame_sprite(kind: u8) -> Option<u16> {
    Some(match kind {
        0x00 => 0x1ba3,
        0x01 => 0x1b75,
        0x02 => 0x1b77,
        0x03 => 0x1bb5,
        0x04 => 0x1c78,
        0x05 => 0x1c09,
        0x06 => 0x1cb5,
        0x07 => 0x1ca8,
        0x08 => 0x1c7a,
        0x0a => 0x1cb4,
        0x0b => 0x1cbf,
        0x0d => 0x1bf7,
        0x0e => 0x1c3d,
        0x0f | 0x14 => 0x1c94,
        0x10 => 0x1c52,
        0x11 => 0x1c6f,
        0x12 => 0x1cae,
        0x13 => 0x1c64,
        0x15 => 0x1c6e,
        _ => return None,
    })
}

/// The corner marks' inward step, 0-7 with the animation counter.
fn pulse(ctx: &Ctx) -> u16 {
    (LOOP_FLAGS.get(ctx) & 7) as u16
}

/// Guest `0x4022c8`: the four corner marks around building `id` whose sprite has its corner at
/// (`x`, `y`), in the owner's colours, pulsing inwards with [`LOOP_FLAGS`]. The frame is the size
/// of the building kind's sprite ([`frame_sprite`]; `sprite` for kinds without one). Nothing for
/// kind 0xc.
#[port(
    0x4022c8,
    abi = "eax=id:u16, edx=x:u32, ebx=y:u32, ecx=sprite:u32",
    check = 0xb8a6_58bd,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_corners(ctx: &mut Ctx, id: u16, x: u32, y: u32, sprite: u32) {
    let rec = Building::at(id as u32);
    let kind = rec.kind(ctx);
    if kind == 0xc {
        return;
    }
    let sprite = frame_sprite(kind).unwrap_or(sprite as u16);
    // Three saved registers, 0xc bytes of locals and the pushed x: the height at +4, the width
    // at +0xc.
    ctx.with_stack(0x1c, |ctx, esp| {
        ctx.wr32(esp, x);
        sprites::size(ctx, sprite, esp + 0xc, esp + 4);
        let (x, y) = (x as u16, y as u16);
        let tint = rec.owner(ctx);
        let p = pulse(ctx);
        let left = x.wrapping_add(p).wrapping_sub(0x14);
        runs::draw_tinted(ctx, left, y.wrapping_add(p), 0x2a79, 1, tint);
        let h = ctx.rd32(esp + 4) as u16;
        let tint = rec.owner(ctx);
        let p = pulse(ctx);
        let left = x.wrapping_add(p).wrapping_sub(0x14);
        runs::draw_tinted(ctx, left, h.wrapping_add(y).wrapping_sub(p), 0x2a78, 1, tint);
        let w = ctx.rd32(esp + 0xc) as u16;
        let tint = rec.owner(ctx);
        let x14 = (x as u32).wrapping_add(0x14);
        ctx.wr32(esp + 8, x14);
        let p = pulse(ctx);
        let right = (x14 as u16).wrapping_add(w).wrapping_sub(0x11).wrapping_sub(p);
        runs::draw_tinted(ctx, right, y.wrapping_add(p), 0x2a7a, 1, tint);
        let h = ctx.rd32(esp + 4) as u16;
        let x14 = ctx.rd32(esp + 8) as u16;
        let tint = rec.owner(ctx);
        let p = pulse(ctx);
        let w = ctx.rd32(esp + 0xc) as u16;
        let right = x14.wrapping_add(w).wrapping_sub(0x11).wrapping_sub(p);
        runs::draw_tinted(ctx, right, h.wrapping_add(y).wrapping_sub(p), 0x2a77, 1, tint);
    })
}

/// The frame of a three-frame animation, from [`LOOP_FLAGS`] as a dword.
fn phase(ctx: &Ctx) -> u16 {
    (ctx.rd32(LOOP_FLAGS.addr) % 3) as u16
}

/// Guest `0x4024ac`: the animated work frames of building `id` at (`x`, `y`) plus its offset
/// words at +0x80 and +0x82, for frame set `set` (0xb-0xf). Each set has two sprite runs of
/// three frames, four sprites apart per step; the step is `step`, plus one when `bump` is set and
/// the building's word at +0x7e is above 1. The first run is shaded, the second tinted with
/// `tint`; set 0xc adds sprite 0x1245 and set 0xf sprite 0x1189 (tinted), and `shade` shades the
/// second run again. For another set the first run's sprite comes from the stack frame and the
/// second from `edi`, as left over in the original.
#[port(
    0x4024ac,
    abi = "eax=set:u8, edx=x:u32, ebx=y:u32, ecx=step:u8, edi=edi:u32, stack0=id:u16, stack1=shade:u8, stack2=bump:u8, stack3=tint:u8",
    check = 0xc1aa_77fa,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
#[allow(clippy::too_many_arguments)]
pub fn draw_work_frames(
    ctx: &mut Ctx,
    set: u8,
    x: u32,
    y: u32,
    step: u8,
    edi: u32,
    id: u16,
    shade: u8,
    bump: u8,
    tint: u8,
) {
    let rec = Building::at(id as u32);
    // Three saved registers and 0x10 bytes of locals: y at +0, x at +4, the first run's base at
    // +8 and the set at +0xc.
    ctx.with_stack(0x1c, |ctx, esp| {
        ctx.wr8(esp + 0xc, set);
        ctx.wr32(esp + 4, x);
        ctx.wr32(esp, y);
        let bases = match set {
            0xb => Some((0x109a, 0x1062)),
            0xc => Some((0x1272, 0x1212)),
            0xd => Some((0x1112, 0x10d2)),
            0xe => Some((0x1302, 0x12d2)),
            0xf => Some((0x11b2, 0x1152)),
            _ => None,
        };
        let mut second = edi as u16;
        if let Some((a, b)) = bases {
            let mut step = step;
            if rec.field_7e(ctx) > 1 && bump != 0 {
                step = step.wrapping_add(1);
            }
            let s = step as u32 * 4;
            ctx.wr32(esp + 8, s + a);
            second = (s + b) as u16;
        }
        let at = |ctx: &Ctx| {
            let px = (x as u16).wrapping_add(rec.field_80(ctx));
            let py = (y as u16).wrapping_add(rec.field_82(ctx));
            (px, py)
        };
        let first = ctx.rd16(esp + 8).wrapping_add(phase(ctx));
        let (px, py) = at(ctx);
        runs::shade_a(ctx, px, py, first, 1);
        let idx = second.wrapping_add(phase(ctx));
        let (px, py) = at(ctx);
        runs::draw_tinted(ctx, px, py, idx, 1, tint);
        if set == 0xc {
            let (px, py) = at(ctx);
            runs::draw_tinted(ctx, px, py, 0x1245, 1, tint);
        }
        if set == 0xf {
            let (px, py) = at(ctx);
            runs::draw_tinted(ctx, px, py, 0x1189, 1, tint);
        }
        if shade != 0 {
            let idx = second.wrapping_add(phase(ctx));
            let (px, py) = at(ctx);
            runs::shade_d(ctx, px, py, idx, 1);
        }
    })
}

/// The scaffold sprites of [`draw_scaffold`].
const SCAFFOLD_LOW: u16 = 0x1c96;
const SCAFFOLD: u16 = 0x1c97;
const SCAFFOLD_TOP: u16 = 0x1ca0;

/// Rows down from `y` that the scaffold is hidden for at `level` (0-99): 75 at 0, none at 100.
fn hidden_rows(level: i32, y: u16) -> i32 {
    (100 - level) * 75 / 100 + y as i16 as i32
}

/// Guest `0x402ee9`: the scaffold of building `id` (kind 0x14) at (`x`, `y`). Its level is the
/// word at +0x82 scaled to 200 of the kind's build time. Below 100 the lower scaffold rises
/// from 75 rows down (the view clip's top row moves); from 100 the main scaffold rises the same
/// way over the lower one, and then the top piece is drawn, shaded twice unless the building
/// has a member unit. At 200, with a member unit, the scaffold is tinted in the owner's colours
/// and the top piece animates with `phase` and [`TICK_COUNTER`]. A build time of 0 is a divide
/// error, as in the original.
#[port(
    0x402ee9,
    abi = "eax=x:u16, edx=y:u16, ebx=phase:u32, ecx=id:u16",
    check = 0x9c16_d749,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_scaffold(ctx: &mut Ctx, x: u16, y: u16, phase: u32, id: u16) {
    let rec = Building::at(id as u32);
    let time = BuildingType::at(rec.kind(ctx) as u32).build_time(ctx) as i32;
    if time == 0 {
        panic!("divide error at 0x402f51: building {id} has a build time of 0");
    }
    let level = ((rec.field_82(ctx) as i16 as i32) * 200 / time) as i16 as i32;
    if level == 200 {
        if buildings::roster::has_group_unit(ctx, id) as u8 != 0 {
            let tint = rec.owner(ctx);
            runs::draw_tinted(ctx, x, y, SCAFFOLD, 1, tint);
            let frame = (ctx.rd16(TICK_COUNTER.addr) as u32).wrapping_add(phase) & 7;
            sprites::draw_clipped(ctx, x, y, SCAFFOLD_TOP + frame as u16, 1);
        } else {
            sprites::draw_clipped(ctx, x, y, SCAFFOLD, 1);
            sprites::draw_clipped(ctx, x, y, SCAFFOLD_TOP, 1);
            runs::shade_d(ctx, x, y, SCAFFOLD, 1);
            runs::shade_d(ctx, x, y, SCAFFOLD_TOP, 1);
        }
        return;
    }
    let right = (VIEW_W.get(ctx) << 5).wrapping_sub(1);
    let bottom = (VIEW_H.get(ctx) << 5).wrapping_sub(1);
    if level < 100 {
        let top = hidden_rows(level, y);
        let top = if (top as i16) < 0 { 0 } else { top as u16 };
        map::set_view(ctx, 0, top, right, bottom);
        sprites::draw_clipped(ctx, x, y, SCAFFOLD_LOW, 1);
        return;
    }
    let low = hidden_rows(level - 100, y);
    let low = if low as i16 as i32 > ((VIEW_H.get(ctx) as i32) << 5) - 1 { bottom } else { low as u16 };
    map::set_view(ctx, 0, 0, right, low);
    sprites::draw_clipped(ctx, x, y, SCAFFOLD_LOW, 1);
    let top = hidden_rows(level - 100, y);
    let top = if (top as i16) < 0 { 0 } else { top as u16 };
    map::set_view(ctx, 0, top, right, bottom);
    sprites::draw_clipped(ctx, x, y, SCAFFOLD, 1);
    sprites::draw_clipped(ctx, x, y, SCAFFOLD_TOP, 1);
    if buildings::roster::has_group_unit(ctx, id) as u8 == 0 {
        runs::shade_d(ctx, x, y, SCAFFOLD, 1);
        runs::shade_d(ctx, x, y, SCAFFOLD_TOP, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::VIEW_RECT;
    use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, SPRITE_TABLE, TINT_TABLES};
    use crate::port::testing::FlatBackend;

    const SCREEN: u32 = 0x0070_0000;
    const STRIDE: u32 = 800;

    /// One-pixel sprites for `indices`, each drawing its low index byte, and a full-screen clip.
    fn setup(ctx: &mut Ctx, indices: &[u16]) {
        SCREEN_STRIDE.set(ctx, STRIDE);
        SCREEN_BUFFER.set(ctx, SCREEN);
        SPRITE_TABLE.set(ctx, 0x0060_0000);
        for clan in 0..4 {
            ctx.wr32(TINT_TABLES + clan * 4, 0x0063_0000);
        }
        for v in 0..=255u8 {
            ctx.wr8(0x0063_0000 + v as u32, v);
        }
        for &index in indices {
            let rec = 0x0062_0000 + index as u32 * 0x10;
            let px = 0x0061_0000 + index as u32 * 4;
            ctx.wr32(0x0060_0000 + (index as u32 - 1) * 4, rec);
            ctx.wr16(rec, 1);
            ctx.wr16(rec + 2, 1);
            ctx.wr32(rec + 8, px);
            ctx.wr8(px, 0xff);
            ctx.wr8(px + 1, index as u8);
        }
        VIEW_RECT.set_coord_1(ctx, 599);
        VIEW_RECT.set_coord_3(ctx, 799);
    }

    fn pixel(ctx: &Ctx, x: u32, y: u32) -> u8 {
        ctx.rd8(SCREEN + y * STRIDE + x)
    }

    #[test]
    fn frame_sprites() {
        assert_eq!(frame_sprite(0), Some(0x1ba3));
        assert_eq!(frame_sprite(0x14), frame_sprite(0xf));
        assert_eq!(frame_sprite(9), None);
        assert_eq!(frame_sprite(0xc), None);
        assert_eq!(frame_sprite(0x16), None);
    }

    #[test]
    fn corners_use_the_frame_size() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, &[0x2a77, 0x2a78, 0x2a79, 0x2a7a, 0x1234]);
        // Sprite 0x1234 (kind 9 takes the caller's) is 40 by 30.
        let rec = 0x0062_0000 + 0x1234 * 0x10;
        ctx.wr16(rec, 40);
        ctx.wr16(rec + 2, 30);
        Building::at(0).set_kind(&mut ctx, 9);
        LOOP_FLAGS.set(&mut ctx, 0xa);
        draw_corners(&mut ctx, 0, 100, 50, 0x1234);
        let sp = ctx.sp();
        // x at the frame's base, x + 0x14 below the width.
        assert_eq!(ctx.rd32(sp - 0x1c), 100);
        assert_eq!(ctx.rd32(sp - 0x1c + 8), 0x78);
        // Pulse 2: the left marks at x - 0x12, the right ones at x + w + 1.
        assert_eq!(pixel(&ctx, 82, 52), 0x79);
        assert_eq!(pixel(&ctx, 82, 78), 0x78);
        assert_eq!(pixel(&ctx, 141, 52), 0x7a);
        assert_eq!(pixel(&ctx, 141, 78), 0x77);
        // Kind 0xc draws nothing.
        Building::at(1).set_kind(&mut ctx, 0xc);
        draw_corners(&mut ctx, 1, 300, 50, 0x1234);
        assert_eq!(pixel(&ctx, 282, 52), 0);
    }

    #[test]
    fn work_frames_by_set() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, &[]);
        let rec = Building::at(0);
        rec.set_field_7e(&mut ctx, 2);
        let base = ctx.sp() - 0x1c;
        for (set, first) in [(0xb, 0x109a), (0xc, 0x1272), (0xd, 0x1112), (0xe, 0x1302), (0xf, 0x11b2)] {
            draw_work_frames(&mut ctx, set, 10, 20, 1, 0, 0, 1, 1, 0);
            assert_eq!(ctx.rd32(base + 8), first + 8);
            assert_eq!(ctx.rd8(base + 0xc), set);
            draw_work_frames(&mut ctx, set, 10, 20, 1, 0, 0, 0, 0, 0);
            assert_eq!(ctx.rd32(base + 8), first + 4);
        }
        // Another set keeps the frame word.
        draw_work_frames(&mut ctx, 3, 10, 20, 1, 0x55, 0, 0, 0, 0);
        assert_eq!(ctx.rd32(base + 8), 0x11b6);
        assert_eq!(ctx.rd32(base), 20);
        assert_eq!(ctx.rd32(base + 4), 10);
    }

    #[test]
    fn scaffold_moves_the_clip_top() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx, &[SCAFFOLD_LOW, SCAFFOLD, SCAFFOLD_TOP, SCAFFOLD_TOP + 3]);
        VIEW_W.set(&mut ctx, 25);
        VIEW_H.set(&mut ctx, 17);
        let rec = Building::at(0);
        rec.set_kind(&mut ctx, 0x14);
        BuildingType::at(0x14).set_build_time(&mut ctx, 400);
        // Level 50: 37 rows hidden below y.
        rec.set_field_82(&mut ctx, 100);
        draw_scaffold(&mut ctx, 10, 20, 0, 0);
        assert_eq!((VIEW_RECT.coord_0(&ctx), VIEW_RECT.coord_1(&ctx), VIEW_RECT.coord_3(&ctx)), (57, 543, 799));
        // A negative top is clamped to 0.
        draw_scaffold(&mut ctx, 10, 0xffc0, 0, 0);
        assert_eq!(VIEW_RECT.coord_0(&ctx), 0);
        // Level 150: the lower piece under a bottom of y + 37, then the main one from there.
        rec.set_field_82(&mut ctx, 300);
        draw_scaffold(&mut ctx, 10, 20, 0, 0);
        assert_eq!((VIEW_RECT.coord_0(&ctx), VIEW_RECT.coord_1(&ctx)), (57, 543));
        // Far below the view: the bottom is clamped.
        draw_scaffold(&mut ctx, 10, 700, 0, 0);
        assert_eq!(VIEW_RECT.coord_1(&ctx), 543);
        // Level 200 without members: all four pieces, the last two shaded over (to 0 with
        // clear remap tables).
        rec.set_field_82(&mut ctx, 400);
        VIEW_RECT.set_coord_0(&mut ctx, 0);
        draw_scaffold(&mut ctx, 30, 40, 0, 0);
        assert_eq!(pixel(&ctx, 30, 40), 0);
        // With a member unit (kind 1 value 9 in the list), the top piece animates.
        let list = rec.addr + 0xc;
        ctx.wr16(list + 2, 1);
        ctx.wr8(list + 0x42, 1);
        ctx.wr16(list + 6, 9);
        crate::layout::units::UNITS_PTR.set(&mut ctx, 0x0080_0000);
        ctx.wr8(0x0080_0000 + 9 * 0x114 + 1, 9);
        TICK_COUNTER.set(&mut ctx, 2);
        draw_scaffold(&mut ctx, 50, 40, 1, 0);
        assert_eq!(pixel(&ctx, 50, 40), (SCAFFOLD_TOP + 3) as u8);
    }

    #[test]
    #[should_panic(expected = "divide error")]
    fn scaffold_of_a_kind_without_build_time() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        draw_scaffold(&mut ctx, 0, 0, 0, 0);
    }
}
