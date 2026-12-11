//! Scans of the tiles around and under a building's footprint (P3-014). Tiles are `y << 8 | x`
//! words; a footprint is [`BuildingFootprint`] tiles wide and high from the building's tile.
//! The routines keep the original's loop counters, whose upper halves and stale stack words show
//! in a few return values.

use crate::buildings::sequence_byte_reg;
use crate::layout::buildings::{Building, BuildingFootprint, TURRET_RANGE_UNITS};
use crate::layout::map::{
    TERRAIN_MARKERS, TILE_CLASS_PTR, TILE_IMAGES_PTR, TILE_OCCUPANT_PTR, VIEW_H, VIEW_W, VIEW_X, VIEW_Y,
};
use crate::map::tiles;
use crate::misc::util::dist_sq;
use crate::port::{Ctx, Mem, port};
use crate::units;

/// The record address of building `id` (the id is not range-checked).
fn rec(id: u32) -> u32 {
    Building::at(id).addr
}

/// The footprint width and height of building `id`, and its tile.
fn shape(ctx: &Ctx, id: u16) -> (u32, u32, u16) {
    let b = Building::at(id as u32);
    let fp = BuildingFootprint::at(b.kind(ctx) as u32);
    (fp.width(ctx) as u32, fp.height(ctx) as u32, b.tile(ctx))
}

/// Guest `0x4195ca`: collects the run of tiles through `tile` whose neighbours have the terrain
/// class [`TERRAIN_MARKERS`]`[1]` (along the row when the field at +0x7c of building `id` is
/// zero, along the column otherwise), first walking back to the run's start and then forward.
/// If none of the (at most 254) collected tiles has a flag in `tile_flags_any(.., 1)`, the level
/// byte (+0x76) of every building standing on one of them goes up by one.
///
/// Original quirks kept: the walk back along a column stops on the column of the first tile
/// being 0 (not its row); the leftover entries of the walk back stay in the list when the
/// forward walk is shorter.
#[port(0x4195ca, abi = "eax=tile:u16, edx=id:u16", check = 0xfab0_ec20, clobbers = "eax, edx, eflags")]
pub fn count_terrain_run(ctx: &mut Ctx, tile: u16, id: u16) {
    let marker = TERRAIN_MARKERS.get(ctx, 1);
    let class = TILE_CLASS_PTR.get(ctx);
    let at = |ctx: &Ctx, t: u16, d: i32| ctx.rd8(class.wrapping_add(t as u32).wrapping_add(d as u32));
    // The original has 0x100 words; a full row can fill one more.
    let mut w = [0xffffu16; 0x102];
    w[0] = tile;
    let mut n = 0usize;
    let col0 = tile & 0xff;
    if Building::at(id as u32).field_7c(ctx) == 0 {
        let mut col = col0;
        let mut done = false;
        while !done {
            let t = w[n];
            if at(ctx, t, -1) == marker {
                n += 1;
                w[n] = t.wrapping_sub(1);
                col = w[n] & 0xff;
            } else {
                done = true;
            }
            if col == 0 {
                done = true;
            }
        }
        w[0] = w[n];
        n = 0;
        done = false;
        while !done {
            let t = w[n];
            if at(ctx, t, 1) == marker {
                n += 1;
                w[n] = t.wrapping_add(1);
                col = w[n] & 0xff;
            } else {
                done = true;
            }
            if col == 0 {
                done = true;
            }
        }
    } else {
        let mut done = false;
        while !done {
            let t = w[n];
            if at(ctx, t, -0x100) == marker {
                n += 1;
                w[n] = t.wrapping_sub(0x100);
            } else {
                done = true;
            }
            if col0 == 0 {
                done = true;
            }
        }
        w[0] = w[n];
        n = 0;
        done = false;
        while !done {
            let t = w[n];
            if at(ctx, t, 0x100) == marker {
                n += 1;
                w[n] = t.wrapping_add(0x100);
                if w[n] >> 8 == 0 {
                    done = true;
                }
            } else {
                done = true;
            }
        }
    }
    let run = &w[..0xff];
    for &t in run {
        if t != 0xffff && tiles::tile_flags_any(ctx, t as u32, 1) & 0xff != 0 {
            return;
        }
    }
    for b in 0..Building::COUNT {
        let r = Building::at(b);
        for &t in run {
            if t != 0xffff && r.tile(ctx) == t {
                let v = ctx.rd8(r.addr + 0x76).wrapping_add(1);
                ctx.wr8(r.addr + 0x76, v);
            }
        }
    }
}

/// What `0x4199f9` leaves in the stack words below its return address, which later calls read as
/// uninitialised locals: the caller's registers it saved, its locals as the scan ended, and the
/// return address of its last call.
struct Residue {
    regs: [u32; 4],
    clan: u8,
    wp1: u32,
    hp1: u32,
    col: u32,
    row: u32,
    /// The word at +0xc of the frame (row offset) and the dword copied from it at the start of
    /// the last row scanned, with the stale upper half.
    row_offset: u16,
    copy: Option<u32>,
    called: bool,
}

impl Residue {
    fn leave(&self, ctx: &mut Ctx) {
        let s = ctx.sp();
        for (i, r) in self.regs.iter().enumerate() {
            ctx.wr32(s.wrapping_sub(4 * (i as u32 + 1)), *r);
        }
        let f = s.wrapping_sub(0x2c);
        ctx.wr8(f + 0x18, self.clan);
        ctx.wr32(f + 8, self.wp1);
        ctx.wr32(f + 4, self.hp1);
        ctx.wr32(f + 0x10, self.col);
        ctx.wr32(f + 0x14, self.row);
        ctx.wr16(f + 0xc, self.row_offset);
        if let Some(c) = self.copy {
            ctx.wr32(f, c);
        }
        if self.called {
            ctx.wr32(f.wrapping_sub(4), 0x419b2d);
        }
    }
}

/// Guest `0x4199f9`: whether `clan` has revealed (in its fog map) a tile of the ring one tile
/// outside the footprint of building `id`, in AL. Returns the last `fog_revealed` result with AL
/// set to 1; when none is revealed, the row counter that ended the scan with AL cleared.
///
/// The original's frame is left behind as stale stack words that later code reads; [`Residue`]
/// rewrites them, which needs the caller's `ebx`, `ecx`, `esi` and `edi` as inputs.
#[port(
    0x4199f9,
    frame = 0x2c,
    abi = "eax=id:u16, edx=clan:u8, ebx=ebx:u32, ecx=ecx:u32, esi=esi:u32, edi=edi:u32 -> eax",
    check = 0x138b_425d,
    clobbers = "edx, eflags"
)]
pub fn ring_revealed(ctx: &mut Ctx, id: u16, clan: u8, ebx: u32, ecx: u32, esi: u32, edi: u32) -> u32 {
    let (w, h, tile) = shape(ctx, id);
    let (wp1, hp1) = (w.wrapping_add(1), h.wrapping_add(1));
    let (wlim, hlim) = ((wp1 & 0xffff) as i32, (hp1 & 0xffff) as i32);
    let (col, row) = ((tile & 0xff) as i32, (tile >> 8) as i32);
    let mut res = Residue {
        regs: [ebx, ecx, esi, edi],
        clan,
        wp1,
        hp1,
        col: col as u32,
        row: row as u32,
        row_offset: 0xff00,
        copy: None,
        called: false,
    };
    let frame = ctx.sp().wrapping_sub(0x2c);
    let mut i: u32 = u32::MAX;
    loop {
        let ii = i as i16 as i32;
        if ii >= hlim {
            res.leave(ctx);
            return ii as u32 & 0xffff_ff00;
        }
        if (0..0x100).contains(&(row + ii)) {
            let off = (ii << 8) as u32;
            res.copy = Some((ctx.rd16(frame + 0xe) as u32) << 16 | res.row_offset as u32);
            let mut j: u32 = u32::MAX;
            loop {
                let jj = j as i16 as i32;
                if jj >= wlim {
                    break;
                }
                let edge = jj == -1 || jj == wlim - 1 || ii == -1 || ii == hlim - 1;
                if (0..0x100).contains(&(col + jj)) && edge {
                    let t = (tile as u32).wrapping_add(j).wrapping_add(off) & 0xffff;
                    res.called = true;
                    let r = tiles::fog_revealed(ctx, t, clan);
                    if r & 0xff != 0 {
                        res.leave(ctx);
                        return (r & 0xffff_ff00) | 1;
                    }
                }
                j = j.wrapping_add(1);
            }
        }
        i = i.wrapping_add(1);
        res.row_offset = res.row_offset.wrapping_add(0x100);
    }
}

/// Guest `0x419c4f`: whether `plane_bit10_clear` holds for plane `plane` on any tile of the
/// footprint of building `id`, in AL. Returns the last result with AL set to 1; when none holds,
/// the row counter (the footprint height) with AL cleared.
#[port(0x419c4f, frame = 0x28, abi = "eax=id:u16, edx=plane:u8 -> eax", check = 0x6b82_d289, clobbers = "edx, eflags")]
pub fn footprint_plane_clear(ctx: &mut Ctx, id: u16, plane: u8) -> u32 {
    let (w, h, tile) = shape(ctx, id);
    let (col, row) = ((tile & 0xff) as u32, (tile >> 8) as u32);
    let mut j: u32 = 0;
    loop {
        if (j as u16) as u32 >= h {
            return j & 0xffff_ff00;
        }
        if row + (j & 0xffff) < 0x100 {
            let off = (j << 8) & 0xffff;
            let mut b: u32 = 0;
            while (b as u16) < w as u16 {
                if col + (b & 0xffff) < 0x100 {
                    let t = (tile as u32).wrapping_add(b).wrapping_add(off) & 0xffff;
                    let r = tiles::plane_bit10_clear(ctx, t, plane);
                    if r & 0xff != 0 {
                        return (r & 0xffff_ff00) | 1;
                    }
                }
                b = b.wrapping_add(1);
            }
        }
        j += 1;
    }
}

/// Guest `0x41a0ab`: a score for the distance between the tile of building `id` and the centre of
/// the view: 0x100 up to a squared distance of 0x91, 0xb4 up to 0x12c, 0x64 below 0x258, else 0.
#[port(0x41a0ab, frame = 0x14, abi = "eax=id:u16 -> eax", check = 0x2e86_f159, clobbers = "eflags")]
pub fn view_distance_score(ctx: &mut Ctx, id: u16) -> u32 {
    let tile = Building::at(id as u32).tile(ctx);
    let cx = (VIEW_W.get(ctx) as u32 / 2).wrapping_add(VIEW_X.get(ctx) as u32) as u16;
    let cy = (VIEW_H.get(ctx) as u32 / 2).wrapping_add(VIEW_Y.get(ctx) as u32) as u16;
    let d = dist_sq(ctx, cx, cy, tile & 0xff, tile >> 8) as i32;
    if d <= 0x91 {
        0x100
    } else if d <= 0x12c {
        0xb4
    } else if d < 0x258 {
        0x64
    } else {
        0
    }
}

/// Guest `0x41aee2`: a tile near the middle of the occupied cells of building `id`'s footprint
/// (the cells `sequence_byte_reg` reports as set): the footprint's own tile plus half the extent
/// of the occupied rows and columns added to their minimum. The register keeps the upper half of
/// the record offset (`id * 0x114`) in its high bits, as the original leaves it.
#[port(0x41aee2, frame = 0x2c, abi = "eax=id:u16 -> eax", check = 0x1062_8143, clobbers = "eflags")]
pub fn occupied_centre(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    let kind = b.kind(ctx);
    let base = (id as u32).wrapping_mul(0x114) & 0xffff_0000 | b.tile(ctx) as u32;
    let fp = BuildingFootprint::at(kind as u32);
    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
    let (mut min_col, mut min_row, mut max_row, mut max_col) = (0xffffu32, 0xffffu32, 0u32, 0u32);
    let mut r: u32 = 0;
    while (r as u16) < h as u16 {
        let mut c: u32 = 0;
        while (c as u16) < w as u16 {
            let index = w.wrapping_mul(r).wrapping_add(c) & 0xffff;
            if sequence_byte_reg(ctx, kind, index) & 0xff != 0 {
                if (c as u16) < min_col as u16 {
                    min_col = c;
                }
                if min_row as u16 > r as u16 {
                    min_row = r;
                }
                if r as u16 > max_row as u16 {
                    max_row = r;
                }
                if c as u16 > max_col as u16 {
                    max_col = c;
                }
            }
            c = c.wrapping_add(1);
        }
        r = r.wrapping_add(1);
    }
    // The locals as the original leaves them, read later as stale words (the building pass
    // `0x4281c7` calls `ring_revealed`, which reads the upper half of the height's dword).
    let f = ctx.sp().wrapping_sub(0x2c);
    for (off, v) in [(0, min_col), (4, w), (8, base), (0xc, h), (0x10, max_row), (0x14, max_col)] {
        ctx.wr32(f + off, v);
    }
    let half_rows = (max_row as u16 as i32 - min_row as u16 as i32) / 2;
    let half_cols = (max_col as u16 as i32 - min_col as u16 as i32) / 2;
    let rows = (half_rows as u32).wrapping_add(min_row) << 8;
    base.wrapping_add(rows).wrapping_add(min_col.wrapping_add(half_cols as u32))
}

/// Guest `0x41b888`: for each tile of the footprint of building `id`: with `flag` nonzero, clears
/// flag bit 0 of the tile where `sequence_byte_reg` is set; with `flag` zero, sets the tile's
/// terrain image to `0x15d + x % 8 + (y % 8) * 8`.
///
/// Original quirk kept: the `x` counter is not reset between rows, so it runs on by the width.
#[port(0x41b888, frame = 0x38, abi = "eax=id:u16, edx=flag:u8", check = 0xe7cc_178e, clobbers = "eax, edx, eflags")]
pub fn clear_footprint(ctx: &mut Ctx, id: u16, flag: u8) {
    let b = Building::at(id as u32);
    let kind = b.kind(ctx);
    let (w, h, tile) = shape(ctx, id);
    let mut x = tile & 0xff;
    let mut y = (tile >> 8) as u32;
    let mut at = tile;
    let mut r: u32 = 0;
    while (r as u16) < h as u16 {
        let first = w.wrapping_mul(r);
        let limit = w.wrapping_add(first) as u16;
        let mut idx = first as u16;
        while idx < limit {
            if flag != 0 {
                if sequence_byte_reg(ctx, kind, idx as u32) & 0xff != 0 {
                    tiles::tile_flags_clear(ctx, at as u32, 1);
                }
            } else {
                let image = 0x15d + (x % 8) as u32 + ((y as u16) % 8) as u32 * 8;
                let p = TILE_IMAGES_PTR.get(ctx).wrapping_add(at as u32 * 2);
                ctx.wr16(p, image as u16);
            }
            at = at.wrapping_add(1);
            x = x.wrapping_add(1);
            idx = idx.wrapping_add(1);
        }
        y += 1;
        r = r.wrapping_add(1);
        at = at.wrapping_add((0x100u32.wrapping_sub(w)) as u16);
    }
}

/// Guest `0x41c251`: for each of the four neighbours of `tile` (left, right, above, below) whose
/// terrain class is [`TERRAIN_MARKERS`]`[0]` and that a building occupies (tile occupant word
/// with bit 15 set, id in bits 5 to 14), stores the adjacency mask of the neighbour at +0x7c of
/// that building.
#[port(0x41c251, abi = "eax=tile:u16", check = 0xf243_6874, clobbers = "eax, eflags")]
pub fn refresh_neighbour_masks(ctx: &mut Ctx, tile: u16) {
    for delta in [-1i32, 1, -0x100, 0x100] {
        let class = TILE_CLASS_PTR.get(ctx).wrapping_add(tile as u32).wrapping_add(delta as u32);
        if ctx.rd8(class) != TERRAIN_MARKERS.get(ctx, 0) {
            continue;
        }
        let near = tile.wrapping_add(delta as u16);
        let occ = ctx.rd16(TILE_OCCUPANT_PTR.get(ctx).wrapping_add(near as u32 * 2));
        let id = if occ & 0x8000 != 0 { ((occ & 0x7fe0) >> 5) as u32 } else { 0xffff };
        if id != 0xffff {
            let mask = crate::buildings::adjacency_mask_reg(ctx, near as u32) as u8;
            ctx.wr16(rec(id) + 0x7c, mask as u16);
        }
    }
}

/// Guest `0x41d1d0`: the first tile, in reading order, of the square of radius 1 around the
/// corner tile of building `id` (`corner_tile`), the centre excluded and the map edges respected,
/// whose `tile_flags_any(.., 1)` is clear; the corner tile itself when there is none. For the
/// kinds 9, 0xc and 0x11, which have no corner tile, the original reads its radius, corner and
/// row from uninitialised stack words and the column from `edi`; this does the same.
///
/// The upper half of a found tile is stale stack data, as in the original.
#[port(
    0x41d1d0,
    frame = 0x28,
    abi = "eax=id:u16, esi=esi:u32, edi=edi:u32 -> eax",
    check = 0x4ab0_a2b6,
    clobbers = "eflags"
)]
pub fn free_tile_near_corner(ctx: &mut Ctx, id: u16, esi: u32, edi: u32) -> u32 {
    let kind = Building::at(id as u32).kind(ctx);
    // The original's frame: six pushes and 0x10 bytes of locals below the return address.
    let frame = ctx.sp().wrapping_sub(0x28);
    let (radius, corner, row, col) = match kind {
        9 | 0xc | 0x11 | 0x16..=0xff => {
            (ctx.rd8(frame + 0xc) as i32, ctx.rd32(frame), ctx.rd16(frame + 4) as i32, edi as u16 as i32)
        }
        _ => {
            let c = crate::buildings::corner_tile(ctx, id, esi, edi);
            (1, c, ((c as u16) >> 8) as i32, (c as u16 & 0xff) as i32)
        }
    };
    let mut rowoff = ((-radius) << 8) as u16;
    let mut i = -radius;
    while i <= radius {
        if (0..0x100).contains(&(row + i)) {
            let stale = (ctx.rd16(frame + 10) as u32) << 16;
            let mut t = corner.wrapping_add((-radius) as u32).wrapping_add(rowoff as u32 | stale);
            for j in -radius..=radius {
                if (0..0x100).contains(&(col + j))
                    && (j != 0 || i != 0)
                    && tiles::tile_flags_any(ctx, t & 0xffff, 1) & 0xff == 0
                {
                    return t;
                }
                t = t.wrapping_add(1);
            }
        }
        rowoff = rowoff.wrapping_add(0x100);
        i += 1;
    }
    corner
}

/// Guest `0x41d2fc`: stores (at +0x7c of building `id`) the last tile, in reading order, of the
/// 3 by 3 square around `base` whose `tile_flags_any(.., 1)` is clear, where `base` is the
/// building's tile plus `(height - 3) << 8 + (width - 4)` (and it is stored there at first); the
/// square's centre is skipped and the squares around the footprint's middle tile must lie on the
/// map. Returns `base` (with the upper half of `height - 1` when the height is 0).
#[port(0x41d2fc, abi = "eax=id:u16 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn pick_clear_tile(ctx: &mut Ctx, id: u16) -> u32 {
    let (w, h, tile) = shape(ctx, id);
    let centre = (((h as u16 >> 1) as u32) << 8).wrapping_add((w as u16 >> 1) as u32).wrapping_add(tile as u32) as u16;
    let (c_col, c_row) = ((centre & 0xff) as i32, (centre >> 8) as i32);
    let hm1 = h.wrapping_sub(1);
    let edx = (hm1 & 0xffff_0000) | tile as u32;
    let base = edx.wrapping_add((hm1 << 8).wrapping_add(w.wrapping_sub(2))).wrapping_sub(0x202);
    let slot = rec(id as u32) + 0x7c;
    ctx.wr16(slot, base as u16);
    for i in -1i32..=1 {
        if !(0..0x100).contains(&(c_row + i)) {
            continue;
        }
        let rowoff = (i << 8) as u16;
        for j in -1i32..=1 {
            if (0..0x100).contains(&(c_col + j)) && (j != 0 || i != 0) {
                let t = (base as u16).wrapping_add(rowoff).wrapping_add(j as u16);
                if tiles::tile_flags_any(ctx, t as u32, 1) & 0xff == 0 {
                    ctx.wr16(slot, t);
                }
            }
        }
    }
    base
}

/// Guest `0x41d057`: a sprite index for building `id` from its tile: kind 0xe gives the tile plus
/// 0x402 (the upper half of `id * 0x114` rides along in the register); kind 8 gives the tile plus
/// 0x403 when unit slot `slot` has type 3 or `class_0b_11`, otherwise plus 0x303; every other
/// kind gives 0.
#[port(0x41d057, abi = "eax=id:u16, edx=slot:u16 -> eax", check = 0xf5eb_54b6, clobbers = "edx, eflags")]
pub fn tile_sprite(ctx: &mut Ctx, id: u16, slot: u16) -> u32 {
    let b = Building::at(id as u32);
    // The tile is read only by the kinds that use it.
    match b.kind(ctx) {
        0xe => ((id as u32).wrapping_mul(0x114) & 0xffff_0000 | b.tile(ctx) as u32).wrapping_add(0x402),
        8 => {
            let tile = b.tile(ctx) as u32;
            let kind = crate::units::kind(ctx, slot).0 & 0xff;
            if kind == 3 {
                return tile + 0x403;
            }
            let kind = crate::units::kind(ctx, slot).0 & 0xff;
            let class = crate::units::kinds::class_0b_11(ctx, kind);
            if class & 0xff != 0 { (class & 0xffff_0000 | tile) + 0x403 } else { (class & 0xffff_0000 | tile) + 0x303 }
        }
        _ => 0,
    }
}

/// Guest `0x41d499`: whether the 2 by 2 block of tiles ending at `tile` (the tile, then the ones
/// to its left, above, and above-left) is free for building `id`: each tile must have no flag in
/// `tile_flags_any(.., 1)` and the type's sequence byte at index `tile` (the same index each
/// time) must be nonzero. AL holds the answer; the rest of EAX is that of the last test.
#[port(0x41d499, abi = "eax=id:u16, edx=tile:u32 -> eax", check = 0x30cd_214c, clobbers = "edx, eflags")]
pub fn corner_block_free(ctx: &mut Ctx, id: u16, tile: u32) -> u32 {
    let b = Building::at(id as u32);
    let index = tile & 0xffff;
    let mut last = 0;
    for d in [0u32, 1, 0x100, 0x101] {
        let f = tiles::tile_flags_any(ctx, tile.wrapping_sub(d) & 0xffff, 1);
        if f & 0xff != 0 {
            return f & !0xff;
        }
        last = sequence_byte_reg(ctx, b.kind(ctx), index);
        if last & 0xff == 0 {
            return last;
        }
    }
    (last & !0xff) | 1
}

/// The neighbour search of `0x42381f` and `0x4239a0`: for each tile of the 3 by 3 block around
/// `tile` that lies on the map (rows, then columns, from -1 to 1), whether a tile of building
/// `id`'s footprint, row by row, matches it with a nonzero sequence byte of its type. Returns the
/// offsets and the sequence routine's EAX for the first match.
fn find_footprint_neighbour(ctx: &mut Ctx, id: u16, tile: u32) -> Option<(i32, i32, u32)> {
    let t = tile & 0xffff;
    let (row, col) = ((t / 0x100) as i32, (t % 0x100) as i32);
    for dy in -1..=1i32 {
        if !(0..0x100).contains(&(row + dy)) {
            continue;
        }
        for dx in -1..=1i32 {
            if !(0..0x100).contains(&(col + dx)) {
                continue;
            }
            let target = tile.wrapping_add((dy * 0x100 + dx) as u32) & 0xffff;
            let b = Building::at(id as u32);
            let base = b.tile(ctx) as u32;
            let fp = BuildingFootprint::at(b.kind(ctx) as u32);
            let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
            for cy in 0..h {
                for cx in 0..w {
                    if (cy << 8) + base + cx != target {
                        continue;
                    }
                    let s = sequence_byte_reg(ctx, b.kind(ctx), w.wrapping_mul(cy).wrapping_add(cx) & 0xffff);
                    if s & 0xff != 0 {
                        return Some((dy, dx, s));
                    }
                }
            }
        }
    }
    None
}

/// Guest `0x42381f`: whether `tile` or one of its eight neighbours is a tile of building `id`'s
/// footprint with a nonzero sequence byte ([`find_footprint_neighbour`]). AL is the answer; on
/// a match the rest of EAX is that of the sequence routine, otherwise zero.
#[port(0x42381f, frame = 0x40, abi = "eax=id:u16, edx=tile:u32 -> eax", check = 0xe7cc_178e, clobbers = "edx, eflags")]
pub fn touches_footprint(ctx: &mut Ctx, id: u16, tile: u32) -> u32 {
    match find_footprint_neighbour(ctx, id, tile) {
        Some((_, _, s)) => (s & !0xff) | 1,
        None => 0,
    }
}

/// Guest `0x4239a0`: the tile around `tile` found by [`find_footprint_neighbour`] for building
/// `id`, or `0xffff`. The original adds the offsets from two words of its frame whose upper
/// halves it never writes, so the stale stack words above them show in the upper bits:
/// `(stale_a << 16 | dy) << 8` plus `stale_b << 16 | dx` plus `tile`.
#[port(0x4239a0, abi = "eax=id:u16, edx=tile:u32 -> eax", check = 0xe7cc_178e, clobbers = "edx, eflags")]
pub fn footprint_neighbour(ctx: &mut Ctx, id: u16, tile: u32) -> u32 {
    let Some((dy, dx, _)) = find_footprint_neighbour(ctx, id, tile) else {
        return 0xffff;
    };
    // The original's frame: five pushes, 0x24 bytes of locals and two more pushes.
    let frame = ctx.sp().wrapping_sub(0x40);
    let (stale_a, stale_b) = (ctx.rd16(frame + 0x26) as u32, ctx.rd16(frame + 0x1e) as u32);
    let rows = (stale_a << 16 | dy as u16 as u32) << 8;
    let cols = stale_b << 16 | dx as u16 as u32;
    rows.wrapping_add(cols).wrapping_add(tile)
}

/// Guest `0x423fb9`: the first unit slot (0 to 0x31f) that an attack by building `id` can aim
/// at: active, an enemy of the building's owner, not in state 0xe, not of type 0x11 or 0xa (nor
/// of a `class_10_11` type when the building is of type 0xb), whose tile (+0x7c) lies within
/// [`TURRET_RANGE_UNITS`] of the building's tile (squared distance). `0xffff` when none.
#[port(0x423fb9, frame = 0x28, abi = "eax=id:u16 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn unit_in_turret_range(ctx: &mut Ctx, id: u16) -> u32 {
    let b = Building::at(id as u32);
    let clan = b.owner(ctx);
    let tile = b.tile(ctx);
    let (col, row) = (tile % 0x100, tile / 0x100);
    for s in 0..0x320u16 {
        if units::ops::is_active_reg(ctx, s) & 0xff == 0 || units::ops::is_enemy_of(ctx, s, clan) & 0xff == 0 {
            continue;
        }
        if units::records::state_reg(ctx, s) & 0xff == 0xe {
            continue;
        }
        if units::kind(ctx, s).0 & 0xff == 0x11 || units::kind(ctx, s).0 & 0xff == 0xa {
            continue;
        }
        let kind = units::kind(ctx, s).0 as u8;
        if units::kinds::class_10_11(ctx, kind) != 0 && b.kind(ctx) == 0xb {
            continue;
        }
        let ucol = units::records::tile_7c_reg(ctx, s) as u16 % 0x100;
        let urow = units::records::tile_7c_reg(ctx, s) as u16 / 0x100;
        let r = TURRET_RANGE_UNITS.get(ctx) as u32;
        if dist_sq(ctx, col, row, ucol, urow) <= r * r {
            return s as u32;
        }
    }
    0xffff
}

/// Guest `0x419e97`: paints the mini-map cell of every tile of building `id`'s footprint that
/// lies on the map (x and y each in 0..0x100 from the building's tile), for the building's owner,
/// in cell mode 6 when `highlight` is not 0 and 7 otherwise ([`crate::minimap::paint_tile`]). The
/// tile painted is the building's tile plus 0x100 per row and 1 per column, as a word.
#[port(
    0x419e97,
    frame = 0x30,
    abi = "eax=id:u16, edx=highlight:u8",
    check = 0xafcb_bf66,
    clobbers = "eax, edx, eflags"
)]
pub fn paint_footprint(ctx: &mut Ctx, id: u16, highlight: u8) {
    let b = Building::at(id as u32);
    let fp = BuildingFootprint::at(b.kind(ctx) as u32);
    let (w, h) = (fp.width(ctx), fp.height(ctx));
    let tile = b.tile(ctx);
    let (tile_x, tile_y) = ((tile % 0x100) as i16 as i32, (tile / 0x100) as i16 as i32);
    let mode = if highlight != 0 { 6 } else { 7 };
    let mut row: i16 = 0;
    while (row as i32) < h as i32 {
        let y = row as i32 + tile_y;
        if (0..0x100).contains(&y) {
            let mut col: i16 = 0;
            while (col as i32) < w as i32 {
                let x = col as i32 + tile_x;
                if (0..0x100).contains(&x) {
                    let at = tile.wrapping_add((row as u16) << 8).wrapping_add(col as u16);
                    crate::minimap::paint_tile(ctx, b.owner(ctx), mode, at);
                }
                col = col.wrapping_add(1);
            }
        }
        row = row.wrapping_add(1);
    }
}

/// Guest `0x419233`: adds (`watch` not 0) or takes off a watcher of `clan` for every tile of
/// building `id`'s footprint that lies on the map ([`crate::map::fog::watch`] and
/// [`crate::map::fog::unwatch`]), rows first.
#[port(
    0x419233,
    frame = 0x28,
    abi = "eax=id:u16, edx=clan:u8, ebx=watch:u8",
    check = 0x3796_e784,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn watch_footprint(ctx: &mut Ctx, id: u16, clan: u8, watch: u8) {
    let (w, h, tile) = shape(ctx, id);
    let (x, ty) = (tile as u32 % 0x100, tile as u32 / 0x100);
    let mut dy = 0u32;
    while (dy as u16) < h as u16 {
        if ty + (dy as u16 as u32) < 0x100 {
            let mut dx = 0u32;
            while (dx as u16) < w as u16 {
                if x + (dx as u16 as u32) < 0x100 {
                    let t = (tile as u32).wrapping_add(dx).wrapping_add(dy << 8) as u16;
                    if watch != 0 {
                        crate::map::fog::watch(ctx, t, clan);
                    } else {
                        crate::map::fog::unwatch(ctx, t, clan);
                    }
                }
                dx = dx.wrapping_add(1);
            }
        }
        dy = dy.wrapping_add(1);
    }
}

/// Guest `0x419d54`: clears the edges of plane `plane` ([`crate::map::fog::clear_edges`]) around
/// building `id`'s footprint: its tiles and the row above and the column to the left, one more
/// row and column below and right when the footprint is under 0x100 wide or high; only tiles on
/// the map. Nothing for plane 200.
#[port(0x419d54, abi = "eax=id:u16, edx=plane:u8", check = 0x6b82_d289, clobbers = "eax, edx, eflags")]
pub fn clear_footprint_edges(ctx: &mut Ctx, id: u16, plane: u8) {
    if plane == 200 {
        return;
    }
    let (w, h, tile) = shape(ctx, id);
    let (w, h) = ((w as u16 as i32) + ((w as u16) < 0x100) as i32, (h as u16 as i32) + ((h as u16) < 0x100) as i32);
    let (x, ty) = (tile as i32 % 0x100, tile as i32 / 0x100);
    let mut dy = -1i32;
    while dy < h {
        let yy = dy + ty;
        if (0..0x100).contains(&yy) {
            let mut dx = -1i32;
            while dx < w {
                if (0..0x100).contains(&(dx + x)) {
                    let t = (tile as u32).wrapping_add(dx as u32).wrapping_add((dy << 8) as u32) as u16;
                    crate::map::fog::clear_edges(ctx, t, plane);
                }
                dx += 1;
            }
        }
        dy += 1;
    }
}
