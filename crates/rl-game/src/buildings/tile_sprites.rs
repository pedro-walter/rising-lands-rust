//! The building pieces drawn for one map tile (giant `0x407dd3`, P3-G01), called by the map
//! object pass (`0x416864`) for every tile it draws, with the tile's screen corner (`x`, `y`).
//!
//! Nothing is drawn when the tile's building is hidden from the clan being shown (not its own,
//! not in state 3 and not seen), or when bit 0x10 of the tile is set in that clan's plane.
//! Otherwise the view clip is saved and:
//!
//! * a tile of class [`TERRAIN_MARKERS`] 0 or 1 draws the rising piece of the building on it,
//!   clipped from the top by its build percentage;
//! * a tile whose image is the anchor of a building picture (0x2cb ... 0x436, one routine each
//!   below) draws that building: while it is being built, its picture rises behind a clip that
//!   follows the build percentage (above 100 the finished picture rises over the frame); once
//!   finished (states 3, 4, 5) its pieces, animated by the tick counters, tinted in the owner's
//!   colours when it holds a unit, darkened otherwise; a building in state 3 without a unit
//!   shakes (the clip and the picture move by [`SHAKE_TABLE`] values) as it collapses; then its
//!   overlay ([`overlay::draw`]) when its alternate progress is set.
//!
//! Then, for every tile, the kind 5 work frames ([`draw::draw_tile_work`]), the view clip is
//! restored, and the panel marks: the corners of the clan's selected building
//! ([`draw::draw_corners`]) and the build bar of the gauge building ([`draw_build_bar`]).
//! Those use the position the building routine left in ESI and EDI (the caller's, when the tile
//! drew nothing), as the original does.

use super::{draw, overlay};
use crate::buildings;
use crate::buildings::roster::has_group_unit;
use crate::hud::panels::{GAUGE_BUILDING, draw_build_bar};
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, CLAN_BUILDING, LOOP_FLAGS};
use crate::layout::economy::Storage;
use crate::layout::map::{TERRAIN_MARKERS, TILE_CLASS_PTR, TILE_IMAGES_PTR, TILE_OCCUPANT_PTR, VIEW_H, VIEW_W};
use crate::layout::misc::ANIM_TICK;
use crate::layout::units::LIST_OWNER;
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::map;
use crate::map::tiles::plane_bit10_clear;
use crate::port::{Ctx, Mem, port};
use crate::sound::crt_rand;
use crate::sprites::{self, runs};

/// What one building routine works with: the tile, the building and its record, its build
/// percentage and the picture's corner (the original's SI and DI, which the tail reads back).
struct D {
    tile: u16,
    /// The caller's AX (the tile's x).
    x: u16,
    /// The caller's EDX (the tile's y), whole.
    y: u32,
    id: u16,
    r: u32,
    pct: u16,
    si: u16,
    di: u16,
}

impl D {
    fn rd8(&self, ctx: &Ctx, off: u32) -> u8 {
        ctx.rd8(self.r + off)
    }

    fn rd16(&self, ctx: &Ctx, off: u32) -> u16 {
        ctx.rd16(self.r + off)
    }

    fn owner(&self, ctx: &Ctx) -> u8 {
        self.rd8(ctx, 4)
    }

    /// The low byte of the caller's EBX (the tile), added to the animation counters.
    fn t(&self) -> u8 {
        self.tile as u8
    }

    /// States 3, 4 and 5: the building is finished (or collapsing).
    fn finished(&self, ctx: &Ctx) -> bool {
        matches!(self.rd8(ctx, 5), 3..=5)
    }

    fn unit(&self, ctx: &mut Ctx) -> bool {
        has_group_unit(ctx, self.id) as u8 != 0
    }

    /// The overlay of a building with alternate progress, as `kind`.
    fn overlay(&self, ctx: &mut Ctx, kind: u8) {
        if self.rd16(ctx, 6) != 0 {
            overlay::draw(ctx, self.si, self.di, self.tile, self.id, kind);
        }
    }
}

fn sx(v: u16) -> i32 {
    v as i16 as i32
}

fn floor0(v: u16) -> u16 {
    if (v as i16) < 0 { 0 } else { v }
}

/// The right and bottom view limits, `w * 32 - 1` and `h * 32 - 1`.
fn view_right(ctx: &Ctx) -> u16 {
    (VIEW_W.get(ctx) << 5).wrapping_sub(1)
}

fn view_bottom(ctx: &Ctx) -> u16 {
    (VIEW_H.get(ctx) << 5).wrapping_sub(1)
}

/// The bottom limit, compared as a signed value against the full `h * 32 - 1`.
fn below_bottom(ctx: &Ctx, v: u16) -> u16 {
    if sx(v) > ((VIEW_H.get(ctx) as i32) << 5) - 1 { view_bottom(ctx) } else { v }
}

fn put(ctx: &mut Ctx, x: u16, y: u16, sprite: u16) {
    sprites::draw_clipped(ctx, x, y, sprite, 1);
}

fn shade(ctx: &mut Ctx, x: u16, y: u16, sprite: u16) {
    runs::shade_d(ctx, x, y, sprite, 1);
}

fn tint(ctx: &mut Ctx, x: u16, y: u16, sprite: u16, owner: u8) {
    runs::draw_tinted(ctx, x, y, sprite, 1, owner);
}

/// The animation counters, as the low byte the original adds to a frame base.
fn tick(ctx: &Ctx) -> u8 {
    ctx.rd16(TICK_COUNTER.addr) as u8
}

fn loops(ctx: &Ctx) -> u8 {
    LOOP_FLAGS.get(ctx)
}

fn anim(ctx: &Ctx) -> u8 {
    ctx.rd16(ANIM_TICK.addr) as u8
}

/// `base` plus the low `mask` bits of a counter byte.
fn frame(base: u16, counter: u8, mask: u8) -> u16 {
    base + (counter & mask) as u16
}

/// The building on map tile `tile` (bit 15 of its occupant word set), else 0xffff.
fn occupant(ctx: &Ctx, tile: u16) -> u16 {
    let at = TILE_OCCUPANT_PTR.get(ctx) + tile as u32 * 2;
    if ctx.rd8(at + 1) & 0x80 != 0 { (ctx.rd16(at) & 0x7fe0) >> 5 } else { 0xffff }
}

/// The next shake value, 0 to 2.
fn shake_step(ctx: &mut Ctx) -> u16 {
    let i = SHAKE_INDEX.get(ctx);
    let v = SHAKE_TABLE.get(ctx, i as u32) % 3;
    SHAKE_INDEX.set(ctx, i.wrapping_add(1));
    v as u16
}

/// The view rise of a picture `h` pixels high at `pct` percent below 100, or of the finished
/// picture over the frame at `pct` from 100 (the original's `idiv`).
fn rise(pct: u16, h: i32) -> i32 {
    (100 - pct as i32) * h / 100
}

fn rise_over(pct: u16, h: i32) -> i32 {
    (100 - (pct as i32 - 100)) * h / 100
}

/// A collapsing building (state 3 without a unit): the clip's top moves to `di + 0xc8 - [+0x84]`
/// plus a shake (floored at 0), its bottom to `di + bottom` plus a shake (at most the view's),
/// its right to `w * 32`; the picture moves right by a third shake.
fn shake(ctx: &mut Ctx, d: &mut D, bottom: u16) -> bool {
    if d.rd8(ctx, 5) != 3 || d.unit(ctx) {
        return false;
    }
    shake_always(ctx, d, bottom);
    true
}

/// The shake itself (see [`shake`]).
fn shake_always(ctx: &mut Ctx, d: &mut D, bottom: u16) {
    let low = shake_step(ctx).wrapping_add(d.di).wrapping_add(bottom);
    let top = shake_step(ctx).wrapping_add(d.di).wrapping_add(0xc8).wrapping_sub(d.rd16(ctx, 0x84));
    d.di = floor0(top);
    let low = below_bottom(ctx, low);
    map::set_view(ctx, 0, d.di, VIEW_W.get(ctx) << 5, low);
    d.si = d.si.wrapping_add(shake_step(ctx));
}

/// Below 100 percent: the clip's top follows the rise of a picture `h` high, and `sprite` (the
/// scaffold) is drawn.
fn rise_low(ctx: &mut Ctx, d: &D, h: i32, sprite: u16) {
    let top = floor0((rise(d.pct, h) + sx(d.di)) as u16);
    map::set_view(ctx, floor0(d.si), top, view_right(ctx), view_bottom(ctx));
    put(ctx, d.si, d.di, sprite);
}

/// From 100 percent: the scaffold `sprite` is drawn above the rising line, then the clip is set
/// below it for the finished picture.
fn rise_high(ctx: &mut Ctx, d: &D, h: i32, sprite: u16) {
    let line = (rise_over(d.pct, h) + sx(d.di)) as u16;
    map::set_view(ctx, 0, 0, view_right(ctx), below_bottom(ctx, line));
    put(ctx, d.si, d.di, sprite);
    let line = (rise_over(d.pct, h) + sx(d.di)) as u16;
    map::set_view(ctx, floor0(d.si), floor0(line), view_right(ctx), view_bottom(ctx));
}

/// Guest `0x407dd3`: draws the building pieces of map tile `tile` at screen corner (`x`, `y`).
/// `esi` and `edi` are the caller's, read back by the panel marks when the tile draws no building.
#[port(
    0x407dd3,
    frame = 0x4ac,
    abi = "eax=x:u16, edx=y:u32, ebx=tile:u16, esi=esi:u16, edi=edi:u16",
    check = 0xda91_5093,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw(ctx: &mut Ctx, x: u16, y: u32, tile: u16, esi: u16, edi: u16) {
    let owner_shown = LIST_OWNER.get(ctx);
    let id = occupant(ctx, tile);
    if id != 0xffff
        && buildings::state(ctx, id) as u8 != 3
        && buildings::owner(ctx, id).0 as u8 != owner_shown
        && ctx.rd8(Building::at(id as u32).addr + 0x110 + owner_shown as u32) == 0
    {
        return;
    }
    if plane_bit10_clear(ctx, tile as u32, LIST_OWNER.get(ctx)) as u8 == 0 {
        return;
    }
    map::save_view(ctx);
    let mut d = D { tile, x, y, id: 0xffff, r: 0, pct: 0, si: esi, di: edi };
    let class = ctx.rd8(TILE_CLASS_PTR.get(ctx) + tile as u32);
    let drawn = if class == TERRAIN_MARKERS.get(ctx, 0) {
        marker(ctx, &mut d, x, y as u16, false)
    } else if class == TERRAIN_MARKERS.get(ctx, 1) {
        marker(ctx, &mut d, x, y as u16, true)
    } else {
        let image = ctx.rd16(TILE_IMAGES_PTR.get(ctx) + tile as u32 * 2);
        picture(ctx, &mut d, image, x)
    };
    if drawn {
        tail(ctx, &d, x, y as u16);
    }
}

/// Marker tiles: the rising piece of the building on the tile (`at_tile`), its top clipped by
/// the build percentage over 32 pixels, at the tile's corner. Marker 1 shows a level frame, with
/// an offset when +0x7c is set.
fn marker(ctx: &mut Ctx, d: &mut D, x: u16, y: u16, second: bool) -> bool {
    let id = buildings::at_tile(ctx, d.tile);
    d.id = id;
    if id == 0xffff {
        return false;
    }
    d.r = Building::at(id as u32).addr;
    d.si = x;
    d.di = y;
    let pct = buildings::build_percent(ctx, id) as u16;
    let top = floor0((rise(pct, 0x20) + sx(y)) as u16);
    map::set_view(ctx, floor0(x), top, view_right(ctx), view_bottom(ctx));
    let f7c = d.rd16(ctx, 0x7c);
    if !second {
        put(ctx, x, y, f7c.wrapping_add(0x1cc0));
    } else if f7c == 0 {
        put(ctx, x, y, 0x1d98 + d.rd8(ctx, 0x76) as u16);
    } else {
        put(ctx, x.wrapping_add(5), y.wrapping_add(4), 0x1db8 + d.rd8(ctx, 0x76) as u16);
    }
    true
}

/// The work frames, the view restored, the corner marks and the build bar (`0x40f342`).
fn tail(ctx: &mut Ctx, d: &D, x: u16, y: u16) {
    draw::draw_tile_work(ctx, sx(x) as u32, sx(y) as u32, d.tile);
    map::restore_view(ctx);
    let id = d.id;
    let mut bar = false;
    let marks = id != 0xffff
        && has_group_unit(ctx, id) as u8 != 0
        && ctx.rd8(TILE_CLASS_PTR.get(ctx) + d.tile as u32) != TERRAIN_MARKERS.get(ctx, 0)
        && ctx.rd8(Building::at(id as u32).addr + 5) != 3;
    if marks {
        let owner = ctx.rd8(Building::at(id as u32).addr + 4);
        if id == CLAN_BUILDING.get(ctx, owner as u32) && LIST_OWNER.get(ctx) == owner {
            draw::draw_corners(ctx, id, d.si as u32, d.di as u32, id as u32);
        }
        if buildings::owner(ctx, id).0 as u8 != LIST_OWNER.get(ctx) {
            return;
        }
        if id != GAUGE_BUILDING.get(ctx) {
            let owner = ctx.rd8(Building::at(id as u32).addr + 4);
            if id != CLAN_BUILDING.get(ctx, owner as u32) {
                return;
            }
        }
        bar = true;
    } else if id != 0xffff
        && buildings::kind(ctx, id) as u8 == 0x11
        && buildings::owner(ctx, id).0 as u8 == LIST_OWNER.get(ctx)
        && id == GAUGE_BUILDING.get(ctx)
    {
        bar = true;
    }
    if bar {
        draw_build_bar(ctx, id, sx(d.si) as u32, sx(d.di) as u32);
    }
}

/// A piece of a picture: offset from its corner and sprite.
type Piece = (i16, i16, u16);

/// One building picture: the anchor tile's image, the picture's corner relative to the tile's,
/// and the routine that draws it.
struct Picture {
    image: u16,
    dx: u16,
    dy: u16,
    draw: fn(&mut Ctx, &mut D),
}

const PICTURES: [Picture; 19] = [
    Picture { image: 0x2cb, dx: 0x5e, dy: 0x9a, draw: p2cb },
    Picture { image: 0x2ed, dx: 0x96, dy: 0x5d, draw: p2ed },
    Picture { image: 0x2fb, dx: 0x1b, dy: 0x5d, draw: p2fb },
    Picture { image: 0x30d, dx: 0x39, dy: 0x2f, draw: p30d },
    Picture { image: 0x326, dx: 0x5b, dy: 0x63, draw: p326 },
    Picture { image: 0x343, dx: 0x7a, dy: 0x6a, draw: p343 },
    Picture { image: 0x35e, dx: 0x4a, dy: 0x2f, draw: p35e },
    Picture { image: 0x37a, dx: 0x54, dy: 0x49, draw: p37a },
    Picture { image: 0x388, dx: 0x2f, dy: 0x2e, draw: p388 },
    Picture { image: 0x390, dx: 0x6, dy: 0x21, draw: p390 },
    Picture { image: 0x398, dx: 0x2f, dy: 0x2c, draw: p398 },
    Picture { image: 0x3b0, dx: 0x9d, dy: 0x3e, draw: p3b0 },
    Picture { image: 0x3ce, dx: 0x3d, dy: 0x41, draw: p3ce },
    Picture { image: 0x3e1, dx: 0x34, dy: 0x4c, draw: p3e1 },
    Picture { image: 0x3f8, dx: 0x1c, dy: 0x44, draw: p3f8 },
    Picture { image: 0x406, dx: 0x19, dy: 0x25, draw: p406 },
    Picture { image: 0x40e, dx: 0x2c, dy: 0x2d, draw: p40e },
    Picture { image: 0x42a, dx: 0x30, dy: 0x61, draw: p42a },
    Picture { image: 0x436, dx: 0x2c, dy: 0x2d, draw: p436 },
];

/// Dispatches on the tile image; false when the anchor tile has no building (the original
/// returns without restoring the view).
fn picture(ctx: &mut Ctx, d: &mut D, image: u16, x: u16) -> bool {
    let Some(p) = PICTURES.iter().find(|p| p.image == image) else {
        return true;
    };
    let id = occupant(ctx, d.tile);
    d.id = id;
    if id == 0xffff {
        return false;
    }
    d.si = x.wrapping_sub(p.dx);
    d.di = (d.y as u16).wrapping_sub(p.dy);
    d.pct = buildings::build_percent(ctx, id) as u16;
    d.r = Building::at(id as u32).addr;
    (p.draw)(ctx, d);
    true
}

fn at(d: &D, p: Piece) -> (u16, u16) {
    (d.si.wrapping_add(p.0 as u16), d.di.wrapping_add(p.1 as u16))
}

fn put_all(ctx: &mut Ctx, d: &D, pieces: &[Piece]) {
    for &p in pieces {
        let (x, y) = at(d, p);
        put(ctx, x, y, p.2);
    }
}

fn shade_all(ctx: &mut Ctx, d: &D, pieces: &[Piece]) {
    for &p in pieces {
        let (x, y) = at(d, p);
        shade(ctx, x, y, p.2);
    }
}

/// The usual picture while it is built: below 100 percent the scaffold rising (`low` high),
/// from 100 the finished `pieces` rising over it (`high` high), darkened without a unit. False
/// once the building is finished.
fn building(ctx: &mut Ctx, d: &D, low: i32, high: i32, scaffold: u16, pieces: &[Piece]) -> bool {
    if d.finished(ctx) {
        return false;
    }
    if d.pct < 100 {
        rise_low(ctx, d, low, scaffold);
    } else {
        rise_high(ctx, d, high, scaffold);
        put_all(ctx, d, pieces);
        if !d.unit(ctx) {
            shade_all(ctx, d, pieces);
        }
    }
    true
}

/// The plain finished picture: `pieces` drawn, then darkened.
fn plain(ctx: &mut Ctx, d: &D, pieces: &[Piece]) {
    put_all(ctx, d, pieces);
    shade_all(ctx, d, pieces);
}

/// A [`SHAKE_TABLE`] value modulo `m` (a flicker chance).
fn shake_mod(ctx: &mut Ctx, m: u8) -> u8 {
    let i = SHAKE_INDEX.get(ctx);
    let v = SHAKE_TABLE.get(ctx, i as u32) % m;
    SHAKE_INDEX.set(ctx, i.wrapping_add(1));
    v
}

/// 0x2cb.
fn p2cb(ctx: &mut Ctx, d: &mut D) {
    if building(ctx, d, 0xbc, 0xbc, 0x1b75, &[(0, 0, 0x1b76)]) {
        return;
    }
    shake(ctx, d, 0xbc);
    let (si, di, own) = (d.si, d.di, d.owner(ctx));
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1b76, own);
        tint(ctx, si.wrapping_add(0x48), di.wrapping_add(4), frame(0x2b1d, tick(ctx), 0xf), own);
    }
    if !d.unit(ctx) {
        plain(ctx, d, &[(0, 0, 0x1b76)]);
    }
    d.overlay(ctx, 1);
}

/// 0x2ed.
fn p2ed(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 5] =
        [(0, 0, 0x1b78), (0x4a, 5, 0x1b89), (0x59, 0x5f, 0x1b79), (0x97, 0x83, 0x1b81), (0x12, 0x3f, 0x1b91)];
    if building(ctx, d, 0x99, 0x99, 0x1b77, &PIECES) {
        return;
    }
    shake(ctx, d, 0x99);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1b78, own);
        tint(ctx, si.wrapping_add(0x4a), di.wrapping_add(5), frame(0x1b89, anim(ctx).wrapping_add(t), 7), own);
        put(ctx, si.wrapping_add(0x59), di.wrapping_add(0x5f), frame(0x1b79, tick(ctx).wrapping_add(t), 7));
        put(ctx, si.wrapping_add(0x97), di.wrapping_add(0x83), frame(0x1b81, loops(ctx).wrapping_add(t), 7));
        tint(ctx, si.wrapping_add(0x30), di.wrapping_add(0x40), frame(0x1b93, tick(ctx), 7), own);
        tint(ctx, si.wrapping_add(0x90), di.wrapping_add(0x4a), frame(0x1b9b, tick(ctx), 7), own);
        put(ctx, si.wrapping_add(0x12), di.wrapping_add(0x3f), frame(0x1b91, tick(ctx).wrapping_add(t), 1));
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 2);
}

/// 0x2fb.
fn p2fb(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 2] = [(0, 0, 0x1ba4), (0xd, 0x17, 0x1bad)];
    if building(ctx, d, 0x91, 0x91, 0x1ba3, &PIECES) {
        return;
    }
    shake(ctx, d, 0x91);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1ba4, own);
        put(ctx, si.wrapping_add(0xd), di.wrapping_add(0x17), frame(0x1bad, loops(ctx).wrapping_add(t), 7));
        let s = frame(0x1ba5, loops(ctx).wrapping_add(t), 7);
        runs::shade_b(ctx, si.wrapping_sub(0x24), di.wrapping_add(9), s, 1);
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 0);
}

/// 0x30d: the storage, its fill level from [`Storage::fill`] and its level frames.
fn p30d(ctx: &mut Ctx, d: &mut D) {
    const SHADES: [Piece; 7] = [
        (0, 0, 0x1bb6),
        (3, 0xa, 0x1bb7),
        (0x2b, 0, 0x1bbf),
        (0x3c, 0x17, 0x1bc7),
        (0x40, 0x26, 0x1bcf),
        (0xc, 0x2e, 0x1bd7),
        (0x15, 0x10, 0x1bdf),
    ];
    if !d.finished(ctx) {
        if d.pct < 100 {
            rise_low(ctx, d, 0x61, 0x1bb5);
        } else {
            rise_high(ctx, d, 0x61, 0x1bb5);
            let level = 0x1bcf + d.rd8(ctx, 0x76) as u16;
            put_all(
                ctx,
                d,
                &[(0, 0, 0x1bb6), (3, 0xa, 0x1bb7), (0x2b, 0, 0x1bbf), (0x3c, 0x17, 0x1bc7), (0x40, 0x29, level)],
            );
            put_all(ctx, d, &[(0xc, 0x2e, 0x1bd7), (0x15, 0x10, 0x1bdf)]);
            if !d.unit(ctx) {
                shade_all(ctx, d, &SHADES);
            }
        }
        return;
    }
    shake(ctx, d, 0x61);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1bb6, own);
        put(ctx, si.wrapping_add(3), di.wrapping_add(0xa), frame(0x1bb7, loops(ctx).wrapping_add(t), 7));
        put(ctx, si.wrapping_add(0x2b), di, frame(0x1bbf, loops(ctx).wrapping_add(t), 7));
        put(ctx, si.wrapping_add(0x3c), di.wrapping_add(0x17), frame(0x1bc7, loops(ctx).wrapping_add(t), 7));
        let s = if d.rd8(ctx, 0x74) != 0 { frame(0x1bd7, loops(ctx).wrapping_add(t), 7) } else { 0x1bd7 };
        put(ctx, si.wrapping_add(0xc), di.wrapping_add(0x2e), s);
        let fill = Storage::at(own as u32).fill(ctx);
        put(ctx, si.wrapping_add(0x15), di.wrapping_add(0x10), 0x1bdf + fill as u16);
        let level = d.rd8(ctx, 0x76);
        if level < 8 {
            put(ctx, si.wrapping_add(0x40), di.wrapping_add(0x29), 0x1bcf + level as u16);
        } else {
            put(ctx, si.wrapping_add(0x40), di.wrapping_add(0x26), 0x1be1 + level as u16);
        }
        if buildings::charged_at_0xf(ctx, d.id) as u8 != 0 {
            put(ctx, si.wrapping_add(0x40), di.wrapping_add(0x26), frame(0x1bef, loops(ctx).wrapping_add(t), 7));
        }
    } else {
        put_all(
            ctx,
            d,
            &[
                (0, 0, 0x1bb6),
                (3, 0xa, 0x1bb7),
                (0x2b, 0, 0x1bbf),
                (0x3c, 0x17, 0x1bc7),
                (0x40, 0x29, 0x1bcf),
                (0xc, 0x2e, 0x1bd7),
                (0x15, 0x10, 0x1bdf),
            ],
        );
        shade_all(ctx, d, &SHADES);
    }
    d.overlay(ctx, 3);
}

/// 0x326.
fn p326(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 3] = [(0, 0, 0x1bf8), (0x10, 0x20, 0x1bf9), (0x14, 0x61, 0x1c01)];
    if building(ctx, d, 0x92, 0x8d, 0x1bf7, &PIECES) {
        return;
    }
    shake(ctx, d, 0x92);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        put(ctx, si, di, 0x1bf8);
        put(ctx, si.wrapping_add(0x10), di.wrapping_add(0x20), frame(0x1bf9, loops(ctx).wrapping_add(t), 7));
        tint(ctx, si.wrapping_add(0x14), di.wrapping_add(0x61), frame(0x1c01, loops(ctx).wrapping_add(t), 7), own);
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 0xd);
}

/// 0x343: a flag that waves while +0x74 is set, else once in 800 draws ([`crt_rand`]).
fn p343(ctx: &mut Ctx, d: &mut D) {
    if building(
        ctx,
        d,
        0x92,
        0x92,
        0x1c09,
        &[(0, 0, 0x1c0a), (7, 0x1c, 0x1c2b), (0x32, -0x30, 0x1c0b), (0x56, 0x30, 0x1c35), (0x27, 0x5c, 0x1c33)],
    ) {
        return;
    }
    shake(ctx, d, 0x92);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1c0a, own);
        put(ctx, si.wrapping_add(7), di.wrapping_add(0x1c), frame(0x1c2b, loops(ctx).wrapping_add(t), 7));
        let wave = d.rd8(ctx, 0x74) != 0 || crt_rand(ctx) as i32 % 800 == 0;
        let s = if wave { frame(0x1c0b, loops(ctx).wrapping_add(t), 0x1f) } else { 0x1c0b };
        put(ctx, si.wrapping_add(0x32), di.wrapping_sub(0x30), s);
        put(ctx, si.wrapping_add(0x56), di.wrapping_add(0x30), 0x1c35 + d.rd8(ctx, 0x76) as u16);
        let s = if shake_mod(ctx, 0x14) == 0 { frame(0x1c33, loops(ctx).wrapping_add(t), 1) } else { 0x1c33 };
        put(ctx, si.wrapping_add(0x27), di.wrapping_add(0x5c), s);
    } else {
        let level = 0x1c35 + d.rd8(ctx, 0x76) as u16;
        plain(
            ctx,
            d,
            &[(0, 0, 0x1c0a), (7, 0x1c, 0x1c2b), (0x32, -0x30, 0x1c0b), (0x56, 0x30, level), (0x27, 0x5c, 0x1c33)],
        );
    }
    d.overlay(ctx, 5);
}

/// 0x35e: in state 4 with a unit, the work frames ([`draw::draw_charged_work`]) first.
fn p35e(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 4] = [(0, 0, 0x1c3e), (0x28, 0x1f, 0x1c3f), (9, 0x2e, 0x1c47), (0x44, 3, 0x1c4f)];
    if building(ctx, d, 0x71, 0x71, 0x1c3d, &PIECES) {
        return;
    }
    shake(ctx, d, 0x71);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        if d.rd8(ctx, 5) == 4 {
            // Only state 3 shakes, so EDI is still the caller's EDX less the offset.
            let (x, y, edi) = (d.x, d.y, d.y.wrapping_sub(0x2f));
            draw::draw_charged_work(ctx, sx(x) as u32, sx(y as u16) as u32, d.id as u32, edi);
        }
        tint(ctx, si, di, 0x1c3e, own);
        put(ctx, si.wrapping_add(0x28), di.wrapping_add(0x1f), frame(0x1c3f, loops(ctx).wrapping_add(t), 7));
        put(ctx, si.wrapping_add(9), di.wrapping_add(0x2e), 0x1c47 + d.rd8(ctx, 0x76) as u16);
        let s = if d.rd8(ctx, 0x74) != 0 {
            0x1c4f + ((d.tile as u32).wrapping_add(ctx.rd32(LOOP_FLAGS.addr)) % 3) as u16
        } else {
            0x1c4f
        };
        put(ctx, si.wrapping_add(0x44), di.wrapping_add(3), s);
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 0xe);
}

/// 0x37a.
fn p37a(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 3] = [(0, 0, 0x1c53), (2, 0x1c, 0x1c54), (0x56, 0x25, 0x1c5c)];
    if building(ctx, d, 0x71, 0x71, 0x1c52, &PIECES) {
        return;
    }
    shake(ctx, d, 0x71);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1c53, own);
        put(ctx, si.wrapping_add(2), di.wrapping_add(0x1c), frame(0x1c54, loops(ctx).wrapping_add(t), 7));
        put(ctx, si.wrapping_add(0x56), di.wrapping_add(0x25), frame(0x1c5c, loops(ctx).wrapping_add(t), 7));
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 0x10);
}

/// 0x388: with a unit, a smoke frame instead of the darkening.
fn p388(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 2] = [(0, 0, 0x1c65), (0, 0x29, 0x1c66)];
    if !d.finished(ctx) {
        if d.pct < 100 {
            rise_low(ctx, d, 0x58, 0x1c64);
        } else {
            rise_high(ctx, d, 0x58, 0x1c64);
            put_all(ctx, d, &PIECES);
            if d.unit(ctx) {
                put(ctx, d.si.wrapping_add(0x26), d.di, 0x2b2d);
            } else {
                shade_all(ctx, d, &PIECES);
            }
        }
        return;
    }
    shake(ctx, d, 0x58);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1c65, own);
        put(ctx, si, di.wrapping_add(0x29), frame(0x1c66, loops(ctx).wrapping_add(t), 7));
        put(ctx, si.wrapping_add(0x26), di, frame(0x2b2d, tick(ctx).wrapping_add(t), 0xf));
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 0x13);
}

/// 0x390: never darkened; it shakes in state 3 whether or not it holds a unit.
fn p390(ctx: &mut Ctx, d: &mut D) {
    if !d.finished(ctx) {
        if d.pct < 100 {
            rise_low(ctx, d, 0x45, 0x1c6f);
        } else {
            rise_high(ctx, d, 0x45, 0x1c6f);
            put(ctx, d.si, d.di, 0x1c70);
        }
        return;
    }
    if d.rd8(ctx, 5) == 3 {
        shake_always(ctx, d, 0x45);
    }
    put(ctx, d.si, d.di, frame(0x1c70, anim(ctx).wrapping_add(d.t()), 7));
    d.overlay(ctx, 0x11);
}

/// 0x398.
fn p398(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 1] = [(0, 0, 0x1c79)];
    if building(ctx, d, 0x4d, 0x4d, 0x1c78, &PIECES) {
        return;
    }
    shake(ctx, d, 0x4d);
    if d.unit(ctx) {
        let own = d.owner(ctx);
        tint(ctx, d.si, d.di, 0x1c79, own);
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 4);
}

/// 0x3b0: frames by level; in state 4 with a unit, the linked unit
/// ([`draw::draw_linked_unit`]) first.
fn p3b0(ctx: &mut Ctx, d: &mut D) {
    if building(
        ctx,
        d,
        0x62,
        0x62,
        0x1c7a,
        &[(0, 0, 0x1c7b), (0, 0x37, 0x1c7c), (0x89, 0x37, 0x1c84), (0x31, 0x28, 0x1c8c)],
    ) {
        return;
    }
    shake(ctx, d, 0x62);
    let (si, di, own) = (d.si, d.di, d.owner(ctx));
    if d.unit(ctx) {
        if d.rd8(ctx, 5) == 4 {
            draw::draw_linked_unit(ctx, d.id);
        }
        tint(ctx, si, di, 0x1c7b, own);
        put(ctx, si, di.wrapping_add(0x37), 0x1c7c + d.rd8(ctx, 0x76) as u16);
        put(ctx, si.wrapping_add(0x89), di.wrapping_add(0x37), 0x1c84 + d.rd8(ctx, 0x76) as u16);
        put(ctx, si.wrapping_add(0x31), di.wrapping_add(0x28), 0x1c8c + d.rd8(ctx, 0x76) as u16);
    } else {
        let level = d.rd8(ctx, 0x76) as u16;
        plain(
            ctx,
            d,
            &[(0, 0, 0x1c7b), (0, 0x37, 0x1c7c + level), (0x89, 0x37, 0x1c84 + level), (0x31, 0x28, 0x1c8c + level)],
        );
    }
    d.overlay(ctx, 8);
}

/// 0x3ce: a kind 0x14 building also draws its scaffold ([`draw::draw_scaffold`]). Its shake
/// leaves the picture 0x4b pixels lower.
fn p3ce(ctx: &mut Ctx, d: &mut D) {
    if building(ctx, d, 0x74, 0x74, 0x1c94, &[(0, 0, 0x1c95), (1, 0x28, 0x1c98)]) {
        return;
    }
    if shake(ctx, d, 0x74) {
        d.di = d.di.wrapping_add(0x4b);
    }
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    let unit = d.unit(ctx);
    if unit {
        tint(ctx, si, di, 0x1c95, own);
    } else {
        put(ctx, si, di, 0x1c95);
    }
    if d.rd8(ctx, 8) == 0x14 {
        draw::draw_scaffold(ctx, si.wrapping_add(0xa), di.wrapping_sub(0x29), d.tile as u32, d.id);
    }
    if unit {
        tint(ctx, si.wrapping_add(1), di.wrapping_add(0x28), frame(0x1c98, loops(ctx).wrapping_add(t), 7), own);
    } else {
        put(ctx, si.wrapping_add(1), di.wrapping_add(0x28), 0x1c98);
        shade_all(ctx, d, &[(0, 0, 0x1c95), (1, 0x28, 0x1c98)]);
    }
    d.overlay(ctx, 0xf);
}

/// 0x3e1: two pieces that flicker (one chance in 20 and in 5).
fn p3e1(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 3] = [(0, 0, 0x1ca9), (3, 0xd, 0x1caa), (6, 0x36, 0x1cac)];
    if building(ctx, d, 0x62, 0x62, 0x1ca8, &PIECES) {
        return;
    }
    shake(ctx, d, 0x62);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1ca9, own);
        let s = if shake_mod(ctx, 0x14) == 0 { frame(0x1caa, loops(ctx).wrapping_add(t), 1) } else { 0x1caa };
        put(ctx, si.wrapping_add(3), di.wrapping_add(0xd), s);
        let s = if shake_mod(ctx, 5) == 0 { frame(0x1cac, loops(ctx).wrapping_add(t), 1) } else { 0x1cac };
        put(ctx, si.wrapping_add(6), di.wrapping_add(0x36), s);
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 7);
}

/// 0x3f8.
fn p3f8(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 2] = [(0, 0, 0x1caf), (0x28, 0x1a, 0x1cb0)];
    if building(ctx, d, 0x53, 0x53, 0x1cae, &PIECES) {
        return;
    }
    shake(ctx, d, 0x53);
    let (si, di, own, t) = (d.si, d.di, d.owner(ctx), d.t());
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1caf, own);
        put(ctx, si.wrapping_add(0x28), di.wrapping_add(0x1a), frame(0x1cb0, loops(ctx).wrapping_add(t), 3));
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 0x12);
}

/// 0x406: one picture by the field at +0x8a (from 1), and by level with a unit.
fn p406(ctx: &mut Ctx, d: &mut D) {
    if building(ctx, d, 0x39, 0x39, 0x1cb4, &[(-6, -0x19, 0x1cd0)]) {
        return;
    }
    shake(ctx, d, 0x39);
    let base = 0x1cd0u16.wrapping_add((d.rd8(ctx, 0x8a) as u16).wrapping_sub(1) << 2);
    if d.unit(ctx) {
        let own = d.owner(ctx);
        let s = base.wrapping_add(d.rd8(ctx, 0x76) as u16);
        tint(ctx, d.si.wrapping_sub(6), d.di.wrapping_sub(0x19), s, own);
    } else {
        plain(ctx, d, &[(-6, -0x19, base)]);
    }
    d.overlay(ctx, 0xa);
}

/// 0x40e.
fn p40e(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 1] = [(0, 0, 0x1d90)];
    if building(ctx, d, 0x5d, 0x5d, 0x1c6e, &PIECES) {
        return;
    }
    shake(ctx, d, 0x5d);
    if d.unit(ctx) {
        let own = d.owner(ctx);
        tint(ctx, d.si, d.di, frame(0x1d90, anim(ctx).wrapping_add(d.t()), 7), own);
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 0x15);
}

/// 0x42a: four pieces whose frame depends on the words +0x7c, +0x80, +0x82 and +0x7e.
fn p42a(ctx: &mut Ctx, d: &mut D) {
    const PIECES: [Piece; 5] =
        [(0, 0, 0x1cb6), (0xf, 0x2d, 0x1cb7), (0x4b, 0x31, 0x1cb9), (0x5e, 0x45, 0x1cbb), (0x30, 0x61, 0x1cbd)];
    if building(ctx, d, 0x81, 0x81, 0x1cb5, &PIECES) {
        return;
    }
    shake(ctx, d, 0x81);
    let (si, di, own) = (d.si, d.di, d.owner(ctx));
    if d.unit(ctx) {
        tint(ctx, si, di, 0x1cb6, own);
        let s = if d.rd16(ctx, 0x7c) > 0xfa { 0x1cb7 } else { 0x1cb8 };
        put(ctx, si.wrapping_add(0xf), di.wrapping_add(0x2d), s);
        let s = if d.rd16(ctx, 0x80) as i16 > 0x7d { 0x1cb9 } else { 0x1cba };
        put(ctx, si.wrapping_add(0x4b), di.wrapping_add(0x31), s);
        let s = if d.rd16(ctx, 0x82) as i16 > 0xb4 { 0x1cbb } else { 0x1cbc };
        put(ctx, si.wrapping_add(0x5e), di.wrapping_add(0x45), s);
        let s = if d.rd16(ctx, 0x7e) as i16 > 0x50 { 0x1cbd } else { 0x1cbe };
        put(ctx, si.wrapping_add(0x30), di.wrapping_add(0x61), s);
    } else {
        plain(ctx, d, &PIECES);
    }
    d.overlay(ctx, 7);
}

/// 0x436: one picture by the field at +0x8a and the level; level 1 adds a piece.
fn p436(ctx: &mut Ctx, d: &mut D) {
    if building(ctx, d, 0x45, 0x45, 0x1cbf, &[(0, 0, 0x1d50)]) {
        return;
    }
    shake(ctx, d, 0x45);
    let b8a = d.rd8(ctx, 0x8a) as u16;
    let base = 0x1d50u16.wrapping_add(b8a.wrapping_sub(1) << 1);
    if d.unit(ctx) {
        let own = d.owner(ctx);
        let level = d.rd8(ctx, 0x76);
        tint(ctx, d.si, d.di, base.wrapping_add(level as u16), own);
        if d.rd8(ctx, 0x76) == 1 {
            let s = 0x1fd4 + d.rd8(ctx, 0x8a) as u16;
            put(ctx, d.si.wrapping_sub(0xd), d.di.wrapping_sub(0x14), s);
        }
    } else {
        plain(ctx, d, &[(0, 0, base)]);
    }
    d.overlay(ctx, 0xb);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rise_truncates_toward_zero() {
        assert_eq!(rise(0, 0xbc), 0xbc);
        assert_eq!(rise(99, 0x99), 1);
        assert_eq!(rise_over(100, 0x61), 0x61);
        assert_eq!(rise_over(150, 0x45), 34);
        // Above 200 percent the original's signed division rounds toward zero.
        assert_eq!(rise_over(201, 0x45), 0);
        assert_eq!(rise_over(203, 0x45), -2);
    }

    #[test]
    fn floor_and_frames() {
        assert_eq!(floor0(0x8000), 0);
        assert_eq!(floor0(0x7fff), 0x7fff);
        assert_eq!(frame(0x1b89, 0xff, 7), 0x1b90);
        assert_eq!(frame(0x2b1d, 0x13, 0xf), 0x2b20);
    }

    #[test]
    fn pictures_are_sorted_and_unique() {
        assert!(PICTURES.windows(2).all(|w| w[0].image < w[1].image));
    }
}
