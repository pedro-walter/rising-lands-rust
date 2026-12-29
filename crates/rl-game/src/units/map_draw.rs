//! The unit draws of the map view: one per family of unit types (`0x412390`, `0x41374c`,
//! `0x414495`, `0x414a8a`), P3-030. Each takes the unit's screen position and slot, draws the
//! shadow and the animation frame (an index built from the byte at +0x91 and the animation bytes
//! at +0xa4 to +0xa6), then the group row or the health and rank markers.

use crate::buildings::area::occupied_centre;
use crate::hud::info::draw_unit_row;
use crate::layout::TICK_COUNTER;
use crate::layout::map::{VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::units::{LIST_OWNER, SHOW_ALL_ROWS, UNIT_ALWAYS_ROW, Unit, unit};
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};
use crate::units::state::{Place, place};
use crate::units::{draw, kinds, ops, records, state};
use crate::{groups, map};

/// Sign extension of a byte to a word, as `movsx ax, byte` does.
fn sext(b: u8) -> u16 {
    b as i8 as i16 as u16
}

/// Whether tile (`tx`, `ty`) lies in the view.
fn in_view(ctx: &Ctx, tx: u16, ty: u16) -> bool {
    let (vx, vy) = (VIEW_X.get(ctx), VIEW_Y.get(ctx));
    tx >= vx
        && (tx as u32) < VIEW_W.get(ctx) as u32 + vx as u32
        && ty >= vy
        && (ty as u32) < VIEW_H.get(ctx) as u32 + vy as u32
}

/// A sprite at the screen cell of tile (`tx`, `ty`) (32 pixels a tile), if the tile is in view.
fn tile_sprite(ctx: &mut Ctx, tx: u16, ty: u16, index: u16) {
    if in_view(ctx, tx, ty) {
        let x = tx.wrapping_sub(VIEW_X.get(ctx)) << 5;
        let y = ty.wrapping_sub(VIEW_Y.get(ctx)) << 5;
        sprites::draw_clipped(ctx, x, y, index, 1);
    }
}

/// Blinking marker frame: `base` plus the parity of the tick over 5.
fn blink(ctx: &Ctx, base: u16) -> u16 {
    base.wrapping_add(((TICK_COUNTER.get(ctx) / 5) & 1) as u16)
}

/// The tile list at +0xc4 (a count word at +0xd8) of the unit: a marker on each tile in view.
fn tile_list_markers(ctx: &mut Ctx, at: Unit) {
    let mut i: u32 = 0;
    while (i as u16) < at.waypoint_count(ctx) {
        let v = at.waypoints(ctx, i as u16 as u32);
        tile_sprite(ctx, v & 0xff, v >> 8, 0x1ccf);
        i += 1;
    }
}

/// The ring of the selection marker of the viewing clan's unit: one of two sprites by the first
/// output of [`records::type_class_out`] (written to `out_a`; `out_b` takes the second, unused),
/// at (`x`, `y`) or 0x20 up and left.
fn selection_ring(ctx: &mut Ctx, id: u16, x: u16, y: u16, out_a: u32, out_b: u32) {
    records::type_class_out(ctx, id, out_a, out_b);
    if ctx.rd16(out_a) == 1 {
        sprites::draw_clipped(ctx, x, y, 0x2a1e, 1);
    } else {
        sprites::draw_clipped(ctx, x.wrapping_sub(0x20), y.wrapping_sub(0x20), 0x2a1f, 1);
    }
}

/// The animation bytes the frame indexes are built from, read when an index needs them (the
/// difftest records which bytes a draw reads).
#[derive(Clone, Copy)]
struct Anim(Unit);

impl Anim {
    fn b(self, c: &Ctx) -> i32 {
        self.0.facing(c) as i32
    }

    /// The byte at +0xa4.
    fn a4(self, c: &Ctx) -> i32 {
        self.0.frame(c) as i32
    }

    /// Half of `b + 1` less one, times the byte at `times`.
    fn plus(self, c: &Ctx, times: Place) -> i32 {
        (((self.b(c) + 1) >> 1) - 1) * (times.get)(self.0, c) as i32
    }

    /// `(b - 1) / 2` (rounded toward zero) times the byte at `times`.
    fn minus(self, c: &Ctx, times: Place) -> i32 {
        ((self.b(c) - 1) / 2) * (times.get)(self.0, c) as i32
    }

    /// `b / 2` times +0xa5, plus `(b - 1) / 2`, plus the byte at +0xa4 on odd `b`.
    fn pair(self, c: &Ctx) -> i32 {
        let b = self.b(c);
        (b >> 1) * self.0.frames(c) as i32 + (b - 1) / 2 + self.a4(c) * (b & 1)
    }

    /// Half of `b + 1` times 8.
    fn eight(self, c: &Ctx) -> i32 {
        ((self.b(c) + 1) >> 1) << 3
    }

    /// Half of `b + 1` times 4.
    fn four(self, c: &Ctx) -> i32 {
        ((self.b(c) + 1) >> 1) << 2
    }
}

/// The unit being drawn: its screen position (`x`, `y`) with the shake and byte offsets applied,
/// the type's sprite anchor offsets (`xo`, `yo`) and the slot.
#[derive(Clone, Copy)]
struct Pos {
    x: u16,
    y: u16,
    xo: u16,
    yo: u16,
    id: u16,
}

impl Pos {
    /// The shadow below the unit.
    fn shadow(self, ctx: &mut Ctx) {
        runs::shade_a(ctx, self.x.wrapping_add(2), self.y.wrapping_add(0x1a), 0x2a20, 1);
    }

    /// A shade sprite at the unit's anchor.
    fn shade(self, ctx: &mut Ctx, index: i32) {
        runs::shade_a(ctx, self.x.wrapping_add(self.xo), self.y.wrapping_add(self.yo), index as u16, 1);
    }

    /// The unit's sprite at the anchor, `lift` pixels up.
    fn blit(self, ctx: &mut Ctx, index: i32, lift: u16) {
        let x = self.x.wrapping_add(self.xo) as i16 as i32 as u32;
        draw::draw_unit(ctx, x, self.y.wrapping_add(self.yo).wrapping_sub(lift), index as u16 as u32, self.id);
    }

    /// The position the group row and the markers hang off, `dx` left and `dy` up of the unit.
    fn slots(self, dx: u16, dy: u16) -> (u16, u16) {
        (self.x.wrapping_sub(dx), self.y.wrapping_sub(dy))
    }
}

/// What follows the frame in every one of the four draws: the group row for the viewing clan's
/// units (and the focused one, or all when the flag is set) at the slots (`hx`, `hy`), else the
/// health marker (a sprite by word +4 every other fifth of word +0x74 while hurt and below 100,
/// for the marker types) and the rank marker every fifth tick.
fn finish(ctx: &mut Ctx, at: Unit, id: u16, hx: u16, hy: u16) {
    let row = (LIST_OWNER.get(ctx) == at.owner(ctx) && at.list_flag(ctx) != 0)
        || id == UNIT_ALWAYS_ROW.get(ctx)
        || SHOW_ALL_ROWS.get(ctx) != 0;
    if row {
        draw_unit_row(ctx, hx, hy, id);
        return;
    }
    let (x, y) = (hx.wrapping_sub(8), hy.wrapping_sub(2));
    let hurt = at.rations(ctx) == at.full_rations(ctx) && (at.hunger(ctx) as u32) < 0x64;
    if hurt && (at.hunger(ctx) as u32 / 5).is_multiple_of(2) {
        let kind = at.kind(ctx);
        if ops::is_type_a(ctx, kind) {
            let owner = at.owner(ctx);
            let index = at.rations(ctx).wrapping_add(0x1e2b);
            if owner == 0xc8 {
                sprites::draw_clipped(ctx, x, y, index, 1);
            } else {
                runs::draw_tinted(ctx, x, y, index, 1, owner);
            }
        }
    }
    if at.byte_ba(ctx) != 0 && TICK_COUNTER.get(ctx).is_multiple_of(5) {
        let rank = state::unit_rank_class(ctx, id) as u8;
        let kind = at.kind(ctx);
        if kinds::class_low_or_19(ctx, kind) != 0 && rank != 0 {
            sprites::draw_clipped(ctx, x, y, (rank as u16).wrapping_add(0x1e46), 1);
        }
    }
}

/// The shadow, then the unit at the anchor with `index`, the layout most types share: the row
/// hangs 9 above the unit.
fn shadowed(ctx: &mut Ctx, p: Pos, index: impl Fn(&Ctx) -> i32) -> Option<(u16, u16)> {
    p.shadow(ctx);
    let i = index(ctx);
    p.blit(ctx, i, 0);
    Some(p.slots(0, 9))
}

/// A shade sprite of `shade` then the unit with `index`, row 9 above.
fn shaded(ctx: &mut Ctx, p: Pos, shade: impl Fn(&Ctx) -> i32, index: impl Fn(&Ctx) -> i32) -> Option<(u16, u16)> {
    let i = shade(ctx);
    p.shade(ctx, i);
    let i = index(ctx);
    p.blit(ctx, i, 0);
    Some(p.slots(0, 9))
}

/// Guest `0x412390`: unit `id` at screen position (`x`, `y`). Applies the byte offsets at +0x86
/// and +0x87 and the type's anchor offset, and, while it is moving (tile word +8 differs from
/// +0x7e) with a nonzero byte at +0x99 and both offset bytes set, the next [`SHAKE_TABLE`] entry
/// modulo +0x99 (to x for animation byte 5 or 0xd, else to y). A unit of the viewing clan in a
/// list (byte +0xbd) gets the selection ring, for type 0xe the markers of its tile list, and for
/// states other than 0x11 the blinking markers of its two target tiles (byte +0x82: 1 the
/// words +0xb2 and +0x80, 2 the word +0xb2 and the centre of the building in +0x80, else none).
/// Then by type, a shadow and the frame sprite (types 5, 6 and 7 by whether their group list is
/// empty), through [`draw::draw_unit`] (type 0x11 through [`draw::draw_type_11`]), and
/// [`finish`] with the row position the type left (types 0x12, 0x13 and above 0x19 draw
/// nothing and leave it at 0, 0).
#[port(
    0x412390,
    frame = 0x8,
    abi = "eax=x:u16, edx=y:u16, ebx=id:u16",
    check = 0x3bc6_dffa,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_unit_full(ctx: &mut Ctx, x: u16, y: u16, id: u16) {
    let at = unit(ctx, id as u32);
    ctx.with_stack(0x48, |ctx, sp| {
        let mut x = x.wrapping_add(sext(at.offset_x(ctx)));
        let mut y = y.wrapping_add(sext(at.offset_y(ctx)));
        ctx.wr32(sp + 0x18, 0);
        ctx.wr32(sp + 8, 0);
        let kind = at.kind(ctx);
        map::subtract_sprite_offset(ctx, kind, sp + 0x18, sp + 8);
        let (xo, yo) = (ctx.rd16(sp + 0x18), ctx.rd16(sp + 8));
        if at.tile(ctx) != at.goal(ctx) && at.shake(ctx) != 0 && at.offset_x(ctx) != 0 && at.offset_y(ctx) != 0 {
            let i = SHAKE_INDEX.get(ctx);
            let entry = SHAKE_TABLE.get(ctx, i as u32) as u32;
            SHAKE_INDEX.set(ctx, i.wrapping_add(1));
            let r = (entry % at.shake(ctx) as u32) as u16;
            if matches!(at.facing(ctx), 5 | 0xd) {
                x = x.wrapping_add(r);
            } else {
                y = y.wrapping_add(r);
            }
        }
        if at.list_flag(ctx) != 0 && LIST_OWNER.get(ctx) == at.owner(ctx) {
            selection_ring(ctx, id, x, y, sp + 0x2c, sp + 0x10);
            if kind == 0xe {
                tile_list_markers(ctx, at);
            }
            let mode = if at.state(ctx) != 0x11 { at.dest_mode(ctx) } else { 0 };
            if mode != 0 {
                let first = blink(ctx, 0x1e43);
                let v = at.work_tile(ctx);
                if mode == 1 {
                    tile_sprite(ctx, v & 0xff, v >> 8, first);
                    let w = at.dest(ctx);
                    let index = blink(ctx, 0x1e45);
                    tile_sprite(ctx, w & 0xff, w >> 8, index);
                } else if mode == 2 {
                    tile_sprite(ctx, v & 0xff, v >> 8, first);
                    let building = at.dest(ctx);
                    let tx = occupied_centre(ctx, building) as u16 & 0xff;
                    let ty = occupied_centre(ctx, building) as u16 >> 8;
                    let index = blink(ctx, 0x1e45);
                    tile_sprite(ctx, tx, ty, index);
                }
            }
        }
        let a = Anim(at);
        let p = Pos { x, y, xo, yo, id };
        let row = match kind {
            0 => shadowed(ctx, p, |c| 0x822 + a.plus(c, place!(frames, set_frames)) + a.a4(c)),
            1 => shadowed(ctx, p, |c| 0x8f2 + a.plus(c, place!(frames, set_frames)) + a.a4(c)),
            2 => shadowed(ctx, p, |c| 0xc82 + a.plus(c, place!(frames, set_frames)) + a.a4(c)),
            4 => shadowed(ctx, p, |c| 0xa72 + a.plus(c, place!(frames, set_frames)) + a.a4(c)),
            8 => shadowed(ctx, p, |c| 0x992 + a.plus(c, place!(frames, set_frames)) + a.a4(c)),
            9 => shadowed(ctx, p, |c| 0x722 + a.plus(c, place!(frames, set_frames)) + a.a4(c)),
            0xa => shadowed(ctx, p, |c| 0x7a2 + a.plus(c, place!(frames, set_frames)) + a.a4(c)),
            5..=7 => {
                let empty = groups::is_empty(ctx, at.load());
                let base = match (kind, empty) {
                    (5, true) => 0x642,
                    (5, false) => 0x6a2,
                    (6, true) => 0xba2,
                    (6, false) => 0xbe2,
                    (_, true) => 0x542,
                    (_, false) => 0x5c2,
                };
                shadowed(ctx, p, |c| base + a.plus(c, place!(frames, set_frames)) + a.a4(c))
            }
            3 | 0x19 => {
                let (shade, frame) = if kind == 3 { (0xe22, 0xd62) } else { (0xfa2, 0xee2) };
                let i = shade + a.plus(ctx, place!(frames, set_frames)) + a.a4(ctx);
                p.shade(ctx, i);
                let i = frame + a.plus(ctx, place!(frames, set_frames)) + a.a4(ctx);
                p.blit(ctx, i, 0);
                Some(p.slots(0xf, 0x18))
            }
            0xb => shaded(ctx, p, |c| a.pair(c) + 0x109a, |c| a.pair(c) + 0x1062),
            0xc => shaded(ctx, p, |c| a.pair(c) + 0x1272, |c| a.pair(c) + 0x1212),
            0xd => shaded(ctx, p, |c| a.pair(c) + 0x1112, |c| a.pair(c) + 0x10d2),
            0xe => shaded(ctx, p, |c| a.pair(c) + 0x1302, |c| a.pair(c) + 0x12d2),
            0xf => shaded(ctx, p, |c| a.pair(c) + 0x11b2, |c| a.pair(c) + 0x1152),
            0x10 => {
                let i = a.pair(ctx) + 0x13ad;
                p.shade(ctx, i);
                let lift = 0x14u16.wrapping_add(at.mode(ctx) as u16);
                let i = a.pair(ctx) + 0x1365;
                p.blit(ctx, i, lift);
                Some(p.slots(0x20, 0x29))
            }
            0x11 => {
                draw::draw_type_11(ctx, id, x.wrapping_add(xo), y.wrapping_add(yo));
                Some(p.slots(0x20, 9))
            }
            0x14 => shaded(
                ctx,
                p,
                |c| 0x1635 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
                |c| 0x1575 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
            ),
            0x15 => shaded(
                ctx,
                p,
                |c| 0x14b5 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
                |c| 0x13f5 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
            ),
            0x16 => shaded(
                ctx,
                p,
                |c| 0x17b5 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
                |c| 0x16f5 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
            ),
            0x17 => shaded(
                ctx,
                p,
                |c| 0x1935 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
                |c| 0x1875 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
            ),
            0x18 => shaded(
                ctx,
                p,
                |c| 0x1ab5 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
                |c| 0x19f5 + a.plus(c, place!(frames, set_frames)) + a.a4(c),
            ),
            _ => None,
        };
        let (hx, hy) = row.unwrap_or((0, 0));
        finish(ctx, at, id, hx, hy);
    })
}

/// Guest `0x41374c`: the draw of [`draw_unit_full`] for the other table of frames (the ones
/// indexed by the byte at +0xa6 and by `(b + 1) / 2` or `(b - 1) / 2` rather than +0xa5): no shake,
/// the selection ring and tile list markers by the list flag alone, no target markers, and
/// frames for types 0-4, 8, 0xb, 0xc, 0xe, 0xf, 0x10 (drawn twice, once 0x14 higher), 0x14-0x19;
/// type 0x11 only moves the row position. The type 4 frame depends on the unit's action state
/// (1 or 0x18, else it is not drawn). Types 5-7, 9, 0xa, 0xd, 0x12 and 0x13 draw nothing.
#[port(
    0x41374c,
    frame = 0x8,
    abi = "eax=x:u16, edx=y:u16, ebx=id:u16",
    check = 0x93bc_dd26,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_unit_alt(ctx: &mut Ctx, x: u16, y: u16, id: u16) {
    let at = unit(ctx, id as u32);
    ctx.with_stack(0x4c, |ctx, sp| {
        let x = x.wrapping_add(sext(at.offset_x(ctx)));
        let y = y.wrapping_add(sext(at.offset_y(ctx)));
        ctx.wr32(sp + 0xc, 0);
        ctx.wr32(sp + 8, 0);
        let kind = at.kind(ctx);
        map::subtract_sprite_offset(ctx, kind, sp + 0xc, sp + 8);
        let (xo, yo) = (ctx.rd16(sp + 0xc), ctx.rd16(sp + 8));
        if at.list_flag(ctx) != 0 && LIST_OWNER.get(ctx) == at.owner(ctx) {
            selection_ring(ctx, id, x, y, sp + 0x20, sp + 4);
            if kind == 0xe {
                tile_list_markers(ctx, at);
            }
        }
        let a = Anim(at);
        let p = Pos { x, y, xo, yo, id };
        let row = match kind {
            8 => shadowed(ctx, p, |c| 0x9e2 + a.plus(c, place!(attack_frames, set_attack_frames)) + a.a4(c)),
            0 => shadowed(ctx, p, |c| 0x862 + a.plus(c, place!(attack_frames, set_attack_frames)) + a.a4(c)),
            1 => shadowed(ctx, p, |c| 0x932 + a.plus(c, place!(attack_frames, set_attack_frames)) + a.a4(c)),
            2 => shadowed(ctx, p, |c| 0xcc2 + a.plus(c, place!(attack_frames, set_attack_frames)) + a.a4(c)),
            3 | 0x19 => {
                let (shade, frame) = if kind == 3 { (0xe5a, 0xda2) } else { (0xfda, 0xf22) };
                let i = shade + a.eight(ctx) + a.a4(ctx);
                p.shade(ctx, i);
                let i = frame + a.plus(ctx, place!(attack_frames, set_attack_frames)) + a.a4(ctx);
                p.blit(ctx, i, 0);
                Some(p.slots(0xf, 0x18))
            }
            4 => {
                p.shadow(ctx);
                let base = if records::state_reg(ctx, id) as u8 == 1 {
                    Some(0xab2)
                } else {
                    (records::state_reg(ctx, id) as u8 == 0x18).then_some(0xb52)
                };
                if let Some(base) = base {
                    let i = base + a.plus(ctx, place!(attack_frames, set_attack_frames)) + a.a4(ctx);
                    p.blit(ctx, i, 0);
                }
                Some(p.slots(0, 9))
            }
            0xc => shaded(ctx, p, |c| a.pair(c) + 0x1272, |c| a.pair(c) + 0x1212),
            0xb => shaded(
                ctx,
                p,
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + a.a4(c) + 0x10ba,
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + a.a4(c) + 0x1082,
            ),
            0xe => shaded(
                ctx,
                p,
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + a.a4(c) + 0x1322,
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + a.a4(c) + 0x12f2,
            ),
            0xf => shaded(ctx, p, |c| a.pair(c) + 0x11b2, |c| a.pair(c) + 0x1152),
            0x10 => {
                let ab = at.mode(ctx) as u16;
                let i = a.pair(ctx) + 0x13ad;
                p.shade(ctx, i);
                let i = a.pair(ctx) + 0x1365;
                p.blit(ctx, i, 0x14u16.wrapping_add(ab));
                let i = a.pair(ctx) + 0x13ad;
                p.shade(ctx, i);
                let i = a.pair(ctx) + 0x1365;
                p.blit(ctx, i, ab);
                Some(p.slots(0x20, 0x29))
            }
            0x11 => Some(p.slots(0x20, 9)),
            0x14 => shaded(
                ctx,
                p,
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + 0x1675 + a.a4(c),
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + 0x15b5 + a.a4(c),
            ),
            0x15 => shaded(
                ctx,
                p,
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + 0x14f5 + a.a4(c),
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + 0x1435 + a.a4(c),
            ),
            0x16 => shaded(
                ctx,
                p,
                |c| a.plus(c, place!(attack_frames, set_attack_frames)) + a.a4(c) + 0x17f5,
                |c| a.plus(c, place!(attack_frames, set_attack_frames)) + a.a4(c) + 0x1735,
            ),
            0x17 => shaded(
                ctx,
                p,
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + 0x1975 + a.a4(c),
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + 0x18b5 + a.a4(c),
            ),
            0x18 => shaded(
                ctx,
                p,
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + 0x1af5 + a.a4(c),
                |c| a.minus(c, place!(attack_frames, set_attack_frames)) + 0x1a35 + a.a4(c),
            ),
            _ => None,
        };
        let (hx, hy) = row.unwrap_or((0, 0));
        finish(ctx, at, id, hx, hy);
    })
}

/// Guest `0x414495`: the draw for the two group-list types 6 and 7 (anything else only gets the
/// row at 0, 0). A unit in a list (byte +0xbd, whatever its clan) gets the selection ring, and
/// type 7 with byte +0xbe equal to 9 the tile list markers. By the byte at +0x89 (0, or 1 for
/// type 7 / 6), a shadow and a frame indexed by half of `b + 1` times 8 (times 4 for type 6 with
/// 1), picked by whether the group list at +0xa is empty when the byte is 0.
#[port(
    0x414495,
    frame = 0x8,
    abi = "eax=x:u16, edx=y:u16, ebx=id:u16",
    check = 0x8fca_fa8b,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_unit_group(ctx: &mut Ctx, x: u16, y: u16, id: u16) {
    let at = unit(ctx, id as u32);
    ctx.with_stack(0x3c, |ctx, sp| {
        let x = x.wrapping_add(sext(at.offset_x(ctx)));
        let y = y.wrapping_add(sext(at.offset_y(ctx)));
        ctx.wr32(sp + 4, 0);
        ctx.wr32(sp + 8, 0);
        let kind = at.kind(ctx);
        map::subtract_sprite_offset(ctx, kind, sp + 4, sp + 8);
        let (xo, yo) = (ctx.rd16(sp + 4), ctx.rd16(sp + 8));
        if at.list_flag(ctx) != 0 {
            selection_ring(ctx, id, x, y, sp + 0xc, sp + 0x14);
            if kind == 7 && at.site_kind(ctx) == 9 {
                tile_list_markers(ctx, at);
            }
        }
        let a = Anim(at);
        let p = Pos { x, y, xo, yo, id };
        let mode = if matches!(kind, 6 | 7) { at.phase(ctx) } else { 0 };
        let row = match (kind, mode) {
            (6 | 7, 0) => {
                let empty = groups::is_empty(ctx, at.load());
                let base = match (kind, empty) {
                    (7, true) => 0x53a,
                    (7, false) => 0x5ba,
                    (_, true) => 0xb9a,
                    (_, false) => 0xbda,
                };
                shadowed(ctx, p, |c| base + a.eight(c) + a.a4(c))
            }
            (7, 1) => shadowed(ctx, p, |c| 0x57a + a.eight(c) + a.a4(c)),
            (6, 1) => shadowed(ctx, p, |c| 0xc5e + a.four(c) + a.a4(c)),
            (6 | 7, _) => Some(p.slots(0, 9)),
            _ => None,
        };
        let (hx, hy) = row.unwrap_or((0, 0));
        finish(ctx, at, id, hx, hy);
    })
}

/// Guest `0x414a8a`: the draw for the unit types 5 to 7 and 0xd, with the target markers of
/// [`draw_unit_full`] (byte +0x82 nonzero) for the viewing clan's units, and frames picked by
/// the type and the byte at +0x89 (type 5: 0, 2 and 3 by the group list, 1 its own; type 6: 0
/// and 1 by the group list, 2 as an occupied list, 3 draws nothing and takes no row; type 7:
/// 0, 3, 4 and 5 by the group list, 0xc its own, 1 and 2 no row; type 0xd: 0, 2, 3 and 4, or 1).
#[port(
    0x414a8a,
    frame = 0xc,
    abi = "eax=x:u16, edx=y:u16, ebx=id:u16",
    check = 0x1c29_e732,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_unit_target(ctx: &mut Ctx, x: u16, y: u16, id: u16) {
    let at = unit(ctx, id as u32);
    ctx.with_stack(0x50, |ctx, sp| {
        let x = x.wrapping_add(sext(at.offset_x(ctx)));
        let y = y.wrapping_add(sext(at.offset_y(ctx)));
        ctx.wr32(sp + 0x10, 0);
        ctx.wr32(sp + 0xc, 0);
        let kind = at.kind(ctx);
        map::subtract_sprite_offset(ctx, kind, sp + 0x10, sp + 0xc);
        let (xo, yo) = (ctx.rd16(sp + 0x10), ctx.rd16(sp + 0xc));
        if at.list_flag(ctx) != 0 && LIST_OWNER.get(ctx) == at.owner(ctx) {
            selection_ring(ctx, id, x, y, sp + 4, sp + 8);
            let mode = at.dest_mode(ctx);
            if mode != 0 {
                let v = at.work_tile(ctx);
                let first = blink(ctx, 0x1e43);
                tile_sprite(ctx, v & 0xff, v >> 8, first);
                let v = match mode {
                    1 => at.dest(ctx),
                    2 => {
                        let building = at.dest(ctx);
                        occupied_centre(ctx, building) as u16
                    }
                    _ => v,
                };
                let second = blink(ctx, 0x1e45);
                tile_sprite(ctx, v & 0xff, v >> 8, second);
            }
        }
        let a = Anim(at);
        let p = Pos { x, y, xo, yo, id };
        let mode = if matches!(kind, 5 | 6 | 7 | 0xd) { at.phase(ctx) } else { 0 };
        let mut show_row = true;
        let row = match (kind, mode) {
            (5, 0 | 2 | 3) => {
                let base = if groups::is_empty(ctx, at.load()) { 0x63a } else { 0x69a };
                shadowed(ctx, p, |c| base + a.eight(c) + a.a4(c))
            }
            (5, 1) => shadowed(ctx, p, |c| 0x67e + a.four(c) + a.a4(c)),
            (6, 0 | 1) => {
                let base = if groups::is_empty(ctx, at.load()) { 0xb9a } else { 0xbda };
                shadowed(ctx, p, |c| base + a.eight(c) + a.a4(c))
            }
            (6, 2) => shadowed(ctx, p, |c| 0xbda + a.eight(c) + a.a4(c)),
            (6, 3) => {
                show_row = false;
                Some(p.slots(0, 9))
            }
            (7, 0 | 3..=5) => {
                let base = if groups::is_empty(ctx, at.load()) { 0x53a } else { 0x5ba };
                shadowed(ctx, p, |c| base + a.eight(c) + a.a4(c))
            }
            (7, 0xc) => shadowed(ctx, p, |c| 0x57a + a.eight(c) + a.a4(c)),
            (7, 1 | 2) => {
                show_row = false;
                Some(p.slots(0, 9))
            }
            (0xd, 0 | 2..=4) => shaded(ctx, p, |c| a.pair(c) + 0x1112, |c| a.pair(c) + 0x10d2),
            (0xd, 1) => shaded(ctx, p, |c| a.pair(c) + 0x1132, |c| a.pair(c) + 0x10f2),
            (6 | 7 | 0xd, _) | (5, _) => Some(p.slots(0, 9)),
            _ => None,
        };
        if show_row {
            let (hx, hy) = row.unwrap_or((0, 0));
            finish(ctx, at, id, hx, hy);
        }
    })
}

/// What [`draw_unit_map`] does for a unit.
enum Draw {
    Full,
    Alt,
    Group,
    Target,
    Frames,
    Skip,
}

/// Guest `0x41591f`: draws unit `id` of the map view at (`x`, `y`) with the draw its action state
/// (byte +2) selects: the full draw for most states, the group row for 0xb and 0xf, the target
/// markers for 5, the frames for 4, the alternate draw (by the byte at +0x8a) for states 1 and
/// 0x18 (unless the unit type is 0x10) and 0x16, and nothing for 0, 0xa, 0xc, 0xe and the states
/// from 0x19 (except 0x1e).
#[port(
    0x41591f,
    frame = 0xc,
    abi = "eax=x:u16, edx=y:u16, ebx=id:u16",
    check = 0x6796_73f0,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_unit_map(ctx: &mut Ctx, x: u16, y: u16, id: u16) {
    let u = unit(ctx, id as u32);
    let state = u.state(ctx);
    // The alternate draw by the byte at +0x8a: 0 full, up to `limit` alternate, else nothing.
    let by_8a = |ctx: &Ctx, limit: u8| match u.attack_phase(ctx) {
        0 => Draw::Full,
        a if a <= limit => Draw::Alt,
        _ => Draw::Skip,
    };
    let draw = match state {
        1 | 0x18 => {
            if unit(ctx, id as u32).kind(ctx) == 0x10 {
                Draw::Full
            } else {
                by_8a(ctx, 3)
            }
        }
        2 | 3 | 6..=9 | 0xd | 0x10..=0x15 | 0x17 | 0x1e => Draw::Full,
        4 => Draw::Frames,
        5 => Draw::Target,
        0xb | 0xf => Draw::Group,
        0x16 => by_8a(ctx, 1),
        _ => Draw::Skip,
    };
    match draw {
        Draw::Full => draw_unit_full(ctx, x, y, id),
        Draw::Alt => draw_unit_alt(ctx, x, y, id),
        Draw::Group => draw_unit_group(ctx, x, y, id),
        Draw::Target => draw_unit_target(ctx, x, y, id),
        Draw::Frames => draw::unit_frames(ctx, x as i16 as i32 as u32, y as i16 as i32 as u32, id as u32),
        Draw::Skip => {}
    }
}
