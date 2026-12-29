//! Pieces of the unit draw of the map view (`0x412390` and its siblings), P3-026.

use crate::layout::TICK_COUNTER;
use crate::layout::units::unit;
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::map;
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};
use crate::units::{clan_stats, ops, orders, records};

/// Guest `0x41209d`: unit `id` of type 0x11 at (`x`, `y`). Its height is the byte at +0xab
/// ([`Unit::mode`](crate::layout::units::Unit::mode)): a shadow of one of four sizes by height
/// at (`x + 0x1e`, `y + 0xc7`), then, raised by the height, a body and a second piece. With the
/// byte at +0xae set both animate with the byte at +0xa4 (body `0x1339 + (b / 3) % 4` tinted in
/// the owner's colours at (`x + 0x4a`, `y + 0xb8`), piece `0x1332 + b % 4` at (`x`, `y`)); with
/// it clear they come from the bytes at +0x96 (`0x133d +`) and +0x94 (`0x1336 +`). Last, a
/// tinted mark animated over 20 ticks at (`x + 0x60`, `y + 0xf`), raised the same way.
#[port(
    0x41209d,
    frame = 0x18,
    abi = "eax=id:u16, edx=x:u16, ebx=y:u16",
    check = 0xd830_1238,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_type_11(ctx: &mut Ctx, id: u16, x: u16, y: u16) {
    let at = unit(ctx, id as u32);
    let height = |ctx: &Ctx| at.mode(ctx);
    let h = height(ctx);
    let shadow = match h {
        0..0x23 => 0x1361,
        0x23..0x28 => 0x1362,
        0x28..0x2d => 0x1363,
        _ => 0x1364,
    };
    runs::shade_a(ctx, x.wrapping_add(0x1e), y.wrapping_add(0xc7), shadow, 1);
    let piece = if at.byte_ae(ctx) != 0 {
        let tint = records::owner(ctx, id);
        let b = at.frame(ctx) as u16;
        let body = 0x1339 + (b / 3) % 4;
        let by = y.wrapping_add(0xb8).wrapping_sub(height(ctx) as u16);
        runs::draw_tinted(ctx, x.wrapping_add(0x4a), by, body, 1, tint);
        0x1332 + at.frame(ctx) as u16 % 4
    } else {
        let tint = records::owner(ctx, id);
        let body = 0x133d + at.byte_96(ctx) as u16;
        let by = y.wrapping_add(0xb8).wrapping_sub(height(ctx) as u16);
        runs::draw_tinted(ctx, x.wrapping_add(0x4a), by, body, 1, tint);
        0x1336 + at.byte_94(ctx) as u16
    };
    let py = y.wrapping_sub(height(ctx) as u16);
    sprites::draw_clipped(ctx, x, py, piece, 1);
    let tint = records::owner(ctx, id);
    let mark = 0x134d + (TICK_COUNTER.get(ctx) % 20) as u16;
    let my = y.wrapping_add(0xf).wrapping_sub(height(ctx) as u16);
    runs::draw_tinted(ctx, x.wrapping_add(0x60), my, mark, 1, tint);
}

/// How [`draw_unit`] draws a sprite of the unit.
#[derive(Clone, Copy)]
enum Mode {
    /// Tinted in the colours of a clan ([`runs::draw_tinted`]).
    Tint(u8),
    /// Plain ([`sprites::draw_clipped`]).
    Plain,
    /// Darkened ([`runs::shade_d`]).
    ShadeD,
    /// Ghosted ([`runs::shade_b`]).
    ShadeB,
}

fn blit(ctx: &mut Ctx, mode: Mode, x: u16, y: u16, index: u16) {
    match mode {
        Mode::Tint(clan) => {
            runs::draw_tinted(ctx, x, y, index, 1, clan);
        }
        Mode::Plain => {
            sprites::draw_clipped(ctx, x, y, index, 1);
        }
        Mode::ShadeD => runs::shade_d(ctx, x, y, index, 1),
        Mode::ShadeB => runs::shade_b(ctx, x, y, index, 1),
    }
}

/// The second sprite of a unit of type 0xf or 0xc (two per frame from 0x1172 or 0x1232 by its
/// byte at +0x94), if any.
fn overlay(ctx: &mut Ctx, u: u16) -> Option<u16> {
    let base = match crate::units::kind(ctx, u).0 as u8 {
        0xf => 0x1172u16,
        0xc => 0x1232,
        _ => return None,
    };
    let b = records::byte_94_reg(ctx, u) as u16 & 0xff;
    Some(b.wrapping_sub(1).wrapping_mul(2).wrapping_add(base))
}

/// The unit's sprite and its [`overlay`] in `mode`.
fn body(ctx: &mut Ctx, mode: Mode, u: u16, x: u16, y: u16, sprite: u16) {
    blit(ctx, mode, x, y, sprite);
    if let Some(index) = overlay(ctx, u) {
        blit(ctx, mode, x, y, index);
    }
}

/// The body of unit `u` in `mode`, or its variant by the flags at +0xdc: with bit 1 the body
/// darkened again, with only bit 2 ghosted. Bit 2 with bit 1 clear draws the plain body on the
/// ticks where the next [`SHAKE_TABLE`] entry is even (an entry is used up each time).
fn body_or_variant(ctx: &mut Ctx, mode: Mode, u: u16, x: u16, y: u16, sprite: u16) {
    let flagged = orders::flag_dc_bit2(ctx, u) != 0 || orders::flag_dc_bit1(ctx, u) != 0;
    let variant = flagged
        && (orders::flag_dc_bit2(ctx, u) == 0 || {
            let i = SHAKE_INDEX.get(ctx);
            let odd = !SHAKE_TABLE.get(ctx, i as u32).is_multiple_of(2);
            SHAKE_INDEX.set(ctx, i.wrapping_add(1));
            odd
        });
    if !variant {
        body(ctx, mode, u, x, y, sprite);
    } else if orders::flag_dc_bit1(ctx, u) != 0 {
        body(ctx, mode, u, x, y, sprite);
        body(ctx, Mode::ShadeD, u, x, y, sprite);
    } else if orders::flag_dc_bit2(ctx, u) != 0 {
        body(ctx, Mode::ShadeB, u, x, y, sprite);
    }
}

/// Guest `0x411147`: unit `u` with sprite `sprite` at (`x`, `y`). By owner: clan 0 plain,
/// clans 1-3 and above 4 tinted in their colours, clan 4 twice (plain first for types
/// 0x14-0x18, else tinted, then tinted again), nobody (0xc8) plain and darkened; each through
/// [`body_or_variant`] except nobody's. Units with flag bit 3 get a ghosted ring animated over 64
/// ticks (bigger for type class 2 in both outputs of
/// [`type_class_out`](records::type_class_out)) around their anchor, and type 4 units with a
/// nonzero byte at +0xda four ghosted rings 0x26 right and 8 down, picked by that byte over a
/// fifth of the clan's type 4 cap (a cap below 5 is a divide error, as in the original).
#[port(
    0x411147,
    abi = "eax=x:u32, edx=y:u16, ebx=sprite:u32, ecx=u:u16",
    check = 0xc33b_0abc,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_unit(ctx: &mut Ctx, x: u32, y: u16, sprite: u32, u: u16) {
    // Three saved registers and 0x9c bytes of locals; the callees write their outputs there.
    ctx.with_stack(0xa8, |ctx, esp| {
        ctx.wr16(esp + 0x94, y);
        ctx.wr32(esp + 0x90, sprite);
        let s = sprite as u16;
        let owner = records::owner_reg(ctx, u) as u8;
        ctx.wr8(esp + 0x98, owner);
        let xs = x as u16;
        match owner {
            0 => body_or_variant(ctx, Mode::Plain, u, xs, y, s),
            0xc8 => {
                blit(ctx, Mode::Plain, xs, y, s);
                blit(ctx, Mode::ShadeD, xs, y, s);
                if let Some(index) = overlay(ctx, u) {
                    blit(ctx, Mode::Plain, xs, y, index);
                    let index = overlay(ctx, u).unwrap_or(index);
                    blit(ctx, Mode::ShadeD, xs, y, index);
                }
            }
            4 => {
                let k = crate::units::kind(ctx, u).0 as u8;
                let first = if (0x14..=0x18).contains(&k) { Mode::Plain } else { Mode::Tint(owner) };
                body_or_variant(ctx, first, u, xs, y, s);
                body_or_variant(ctx, Mode::Tint(owner), u, xs, y, s);
            }
            _ => body_or_variant(ctx, Mode::Tint(owner), u, xs, y, s),
        }
        let mut x = x;
        if orders::flag_dc_bit3(ctx, u) != 0 {
            ctx.wr32(esp + 0x84, 0);
            ctx.wr32(esp + 0x7c, 0);
            let k = crate::units::kind(ctx, u).0 as u8;
            map::subtract_sprite_offset(ctx, k, esp + 0x84, esp + 0x7c);
            let dy = ctx.rd32(esp + 0x7c) as u16;
            ctx.wr16(esp + 0x94, ctx.rd16(esp + 0x94).wrapping_sub(dy));
            records::type_class_out(ctx, u, esp + 0x8c, esp + 0x80);
            x = x.wrapping_sub(ctx.rd32(esp + 0x84));
            let y = ctx.rd16(esp + 0x94);
            let frame = ctx.rd16(TICK_COUNTER.addr) & 0x3f;
            let (d, base) =
                if ctx.rd16(esp + 0x8c) == 2 && ctx.rd16(esp + 0x80) == 2 { (0x2a, 0x2b3d) } else { (0xe, 0x2b7d) };
            runs::shade_b(ctx, (x as u16).wrapping_sub(d), y.wrapping_sub(d), base + frame, 1);
        }
        if crate::units::kind(ctx, u).0 as u8 != 4 {
            return;
        }
        let level = ops::byte_da(ctx, u) as u8;
        let owner = records::owner_reg(ctx, u) as u8;
        let cap = clan_stats::type4_cap_reg(ctx, owner) as u8;
        let step = (cap / 5) as u32;
        if level == 0 {
            return;
        }
        let Some(q) = (level as u32 - 1).checked_div(step) else {
            panic!("divide error in 0x411147 (type 4 cap below 5)");
        };
        let base = (q << 7).wrapping_add(0x2c7d);
        ctx.wr32(esp + 0x88, base);
        let px = (x as u16).wrapping_add(0x26);
        let py = ctx.rd16(esp + 0x94).wrapping_add(8);
        for ring in 0..4u32 {
            let frame = (ctx.rd16(TICK_COUNTER.addr) & 0x1f) as u32;
            let index = base.wrapping_add(ring * 0x20).wrapping_add(frame) as u16;
            runs::shade_b(ctx, px, py, index, 1);
        }
    })
}

/// Guest `0x41559a`: draws unit slot `slot` (BX) at the screen point given by EAX and EDX, offset by
/// its anchor bytes (+0x86, +0x87) and the sprite anchor of its type ([`crate::map::subtract_sprite_offset`]).
/// The type selects which types get drawn at all (all of 0..=10 and 19..=25, and 0x12 only among
/// 11..=18). The draw width at +0xc2 picks the passes: up to 0x13b it draws the unit sprite
/// ([`draw_unit`]); from 0x12c to 0x13a and above 0x13b it shades the frames of the work area with
/// [`runs::shade_a`] (and [`runs::shade_d`] for owner 0xc8), once per step of five over the band.
#[port(
    0x41559a,
    frame = 0x58,
    abi = "eax=e0:u32, edx=d0:u32, ebx=b0:u32",
    check = 0x5c3f_66aa,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn unit_frames(ctx: &mut Ctx, e0: u32, d0: u32, b0: u32) {
    let slot = b0 & 0xffff;
    let t = slot.wrapping_mul(0x114);
    let u = crate::layout::units::unit(ctx, slot);
    let hi = t & 0xffff_0000;
    let a86 = hi | (u.offset_x(ctx) as i8 as i16 as u16 as u32);
    let a87 = hi | (u.offset_y(ctx) as i8 as i16 as u16 as u32);
    let s3c = e0.wrapping_add(a86);
    let s28 = d0.wrapping_add(a87);
    let kind = u.kind(ctx);
    let (s10, s14) = ctx.with_stack(8, |ctx, base| {
        ctx.wr32(base, 0);
        ctx.wr32(base + 4, 0);
        crate::map::subtract_sprite_offset(ctx, kind, base, base + 4);
        (ctx.rd32(base), ctx.rd32(base + 4))
    });
    let type_word = crate::units::kind(ctx, slot as u16).0;
    let sb = crate::buildings::sprite_base(ctx, (type_word & 0xff) as u8);
    let proceed = match kind {
        0..=10 | 19..=25 => true,
        11..=18 => kind == 0x12,
        _ => false,
    };
    if !proceed {
        return;
    }
    let w = u.word_c2(ctx) as u32;
    // The sprite index of the frames: anchor byte +0xa4, the base, and +0xdb times ((+0x91 + 1) / 2 - 1).
    let sprite = {
        let q = (u.facing(ctx) as i32 + 1) / 2 - 1;
        let m = (u.death_frames(ctx) as i32).wrapping_mul(q) as u32;
        (u.frame(ctx) as u32).wrapping_add(sb & 0xffff).wrapping_add(m)
    };
    if w <= 0x13b {
        let x = (s3c.wrapping_add(s10) as u16 as i16 as i32) as u32;
        draw_unit(ctx, x, s28.wrapping_add(s14) as u16, sprite & 0xffff, slot as u16);
    }
    let anchors = (s3c.wrapping_add(s10) as u16, s28.wrapping_add(s14) as u16);
    if (0x12c..0x13b).contains(&w) {
        for _ in 0..(w - 0x12c) / 5 {
            shade_frame(ctx, slot as u16, anchors, sprite & 0xffff);
        }
    }
    if w >= 0x13b {
        let limit = 3 - ((w - 0x13b) / 5) as i32;
        for _ in 0..limit.max(0) {
            shade_frame(ctx, slot as u16, anchors, sprite & 0xffff);
        }
    }
}

/// One shading step of [`unit_frames`] at the anchor `(x, y)`: shade through [`runs::shade_a`], and
/// through [`runs::shade_d`] too when the owner of `slot` is 0xc8.
fn shade_frame(ctx: &mut Ctx, slot: u16, (x, y): (u16, u16), sprite: u32) {
    let owner = (records::owner_reg(ctx, slot) & 0xff) as u8;
    runs::shade_a(ctx, x, y, sprite as u16, 1);
    if owner == 0xc8 {
        runs::shade_d(ctx, x, y, sprite as u16, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::units::UNITS_PTR;
    use crate::port::testing::{FlatBackend, drawn, pixel, sprite_screen};

    const UNITS: u32 = 0x0080_0000;

    fn setup(ctx: &mut Ctx) {
        sprite_screen(ctx, 0x1100..0x1400);
        UNITS_PTR.set(ctx, UNITS);
        // A shake table of odd entries.
        for i in 0..256 {
            SHAKE_TABLE.set(ctx, i, 1);
        }
    }

    #[test]
    fn type_11_by_height_and_mode() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        let u = unit(&ctx, 2);
        u.set_owner(&mut ctx, 1);
        u.set_mode(&mut ctx, 0x29);
        u.set_byte_96(&mut ctx, 2);
        u.set_byte_94(&mut ctx, 1);
        TICK_COUNTER.set(&mut ctx, 23);
        draw_type_11(&mut ctx, 2, 100, 100);
        // Shadow of the third size in place (flipped by the shade), body and piece raised.
        assert_eq!(pixel(&ctx, 100 + 0x1e, 100 + 0xc7), 0x80);
        assert_eq!(pixel(&ctx, 100 + 0x4a, 100 + 0xb8 - 0x29), 0x3f);
        assert_eq!(pixel(&ctx, 100, 100 - 0x29), 0x37);
        assert_eq!(pixel(&ctx, 100 + 0x60, 100 + 0xf - 0x29), 0x50);
        // Animated by +0xa4: body (7 / 3) % 4 = 2 and piece 7 % 4 = 3.
        u.set_byte_ae(&mut ctx, 1);
        u.set_frame(&mut ctx, 7);
        u.set_mode(&mut ctx, 0);
        draw_type_11(&mut ctx, 2, 300, 100);
        assert_eq!(pixel(&ctx, 300 + 0x4a, 100 + 0xb8), 0x3b);
        assert_eq!(pixel(&ctx, 300, 100), 0x35);
        for h in [0x23, 0x2d] {
            u.set_mode(&mut ctx, h);
            draw_type_11(&mut ctx, 2, 500, 100);
        }
    }

    #[test]
    fn unit_by_owner_and_flags() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        let u = unit(&ctx, 1);
        let at = |x: u32| (x, 100u32);
        // Clan 0, type 0xf: plain body and overlay (the overlay is drawn last).
        u.set_kind(&mut ctx, 0xf);
        u.set_byte_94(&mut ctx, 2);
        draw_unit(&mut ctx, 10, 100, 0x1200, 1);
        assert_eq!(pixel(&ctx, at(10).0, at(10).1), 0x74);
        // Nobody: plain then darkened.
        u.set_owner(&mut ctx, 0xc8);
        u.set_kind(&mut ctx, 0xc);
        draw_unit(&mut ctx, 20, 100, 0x1200, 1);
        assert_eq!(pixel(&ctx, 20, 100), 0x34 ^ 0x80);
        // Clan 1 with bit 1: tinted, then darkened.
        u.set_owner(&mut ctx, 1);
        u.set_kind(&mut ctx, 0);
        u.set_flags_dc(&mut ctx, 2);
        draw_unit(&mut ctx, 30, 100, 0x1201, 1);
        assert_eq!(pixel(&ctx, 30, 100), 0x01 ^ 0x80);
        // Bit 2 alone on an odd shake entry: only the ghost (over an empty screen).
        u.set_flags_dc(&mut ctx, 4);
        draw_unit(&mut ctx, 40, 100, 0x1201, 1);
        assert_eq!(pixel(&ctx, 40, 100), 0x80);
        assert_eq!(SHAKE_INDEX.get(&ctx), 1);
        // Clan 4 draws twice; type 0x14 plain first.
        u.set_owner(&mut ctx, 4);
        u.set_kind(&mut ctx, 0x14);
        u.set_flags_dc(&mut ctx, 0);
        draw_unit(&mut ctx, 50, 100, 0x1201, 1);
        assert_eq!(pixel(&ctx, 50, 100), 0x01);
        u.set_kind(&mut ctx, 0);
        draw_unit(&mut ctx, 60, 100, 0x1201, 1);
        assert_eq!(pixel(&ctx, 60, 100), 0x01);
    }

    #[test]
    fn rings_of_bit_3_and_type_4() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        // The ring sprites; of the type 4 rings only the first of set 1, so one flip shows.
        sprite_screen(&mut ctx, 0x2b00..0x2c00);
        sprite_screen(&mut ctx, 0x2cfd..0x2cfe);
        let u = unit(&ctx, 1);
        u.set_kind(&mut ctx, 3);
        u.set_flags_dc(&mut ctx, 8);
        draw_unit(&mut ctx, 200, 200, 0x1201, 1);
        // Type 3 (class 2): the big ring 0x2a up-left of the anchor-corrected corner.
        assert_eq!(pixel(&ctx, 200 + 0x2d - 0x2a, 200 + 0x38 - 0x2a), 0x80);
        u.set_flags_dc(&mut ctx, 0);
        u.set_kind(&mut ctx, 4);
        // Type 4 with level 0: no rings; level 3 over a cap of 10: rings of set 1.
        draw_unit(&mut ctx, 300, 200, 0x1201, 1);
        u.set_byte_da(&mut ctx, 3);
        draw_unit(&mut ctx, 300, 300, 0x1201, 1);
        assert_eq!(pixel(&ctx, 300 + 0x26, 300 + 8), 0x80);
    }

    /// The pixels [`unit_frames`] leaves for a unit of `kind` and `owner` whose draw width is `w`.
    fn frames(kind: u8, owner: u8, w: u16) -> Vec<u8> {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        sprite_screen(&mut ctx, 0x800..0xa00);
        let u = unit(&ctx, 1);
        u.set_owner(&mut ctx, owner);
        u.set_kind(&mut ctx, kind);
        u.set_facing(&mut ctx, 1);
        u.set_word_c2(&mut ctx, w);
        unit_frames(&mut ctx, 100, 100, 1);
        drawn(&ctx).iter().map(|p| p.2).collect()
    }

    #[test]
    fn a_unit_fades_in_steps_of_five_over_the_end_of_its_width() {
        // Sprite 0x952 of type 1 has the value 0x52; each shading pass flips the top bit.
        for (w, want) in [
            (0, vec![0x52]),
            (0x130, vec![0x52]),
            (0x131, vec![0xd2]),
            (0x136, vec![0x52]),
            (0x13b, vec![0xd2]),
            (0x140, vec![]),
            (0x145, vec![0x80]),
            (0x14a, vec![]),
            (0x200, vec![]),
        ] {
            assert_eq!(frames(1, 0, w), want, "width {w:#x}");
        }
        // Nobody's unit: plain, darkened, and a second table per pass.
        assert_eq!(frames(1, 0xc8, 0x13b), [0x52 ^ 0x80], "draw and darken, then three times two flips");
    }

    #[test]
    fn some_types_are_not_drawn_this_way() {
        for kind in [11, 0x11, 26, 0xff] {
            assert_eq!(frames(kind, 0, 0), [], "type {kind:#x}");
        }
        assert_ne!(frames(0x12, 0, 0x145), []);
    }

    #[test]
    #[should_panic(expected = "divide error")]
    fn a_type_four_with_a_cap_below_five_divides_by_zero() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        setup(&mut ctx);
        let u = unit(&ctx, 1);
        u.set_kind(&mut ctx, 4);
        // The cap is the clan field plus 10, in a byte: this one is 0.
        crate::layout::players::clan_entry(0, 4).set_b10(&mut ctx, 246);
        u.set_byte_da(&mut ctx, 1);
        draw_unit(&mut ctx, 100, 100, 0x1201, 1);
    }
}
