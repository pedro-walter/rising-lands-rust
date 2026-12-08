//! The animated overlay drawn over a building while its alternate progress word (+0x06) is
//! nonzero (`0x40323c`, P3-013). Each building kind has a list of stages; a stage's pieces appear
//! once the alternate percentage (`0x41a940`) passes its threshold. Every piece is a 32-frame
//! loop from one of four sprite sets, phased by the loop counter, the caller's phase and the
//! piece's own x offset, so neighbouring pieces do not animate in step.

use crate::buildings;
use crate::layout::buildings::LOOP_FLAGS;
use crate::port::{Ctx, Mem, port};
use crate::sprites;

/// The first sprite of each 32-frame set.
const A: u16 = 0x1ff5;
const B: u16 = 0x2015;
const C: u16 = 0x2035;
const D: u16 = 0x2055;

/// One piece: its offset from the caller's `(x, y)` and the first sprite of its loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub dx: i16,
    pub dy: i16,
    pub first: u16,
}

/// The pieces drawn when the percentage is above `above`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage {
    pub above: u8,
    pub pieces: &'static [Piece],
}

const fn p(dx: i16, dy: i16, first: u16) -> Piece {
    Piece { dx, dy, first }
}

const fn s(above: u8, pieces: &'static [Piece]) -> Stage {
    Stage { above, pieces }
}

/// The stages of building `kind`, from the jump table at `0x4031e4`. Kinds 0x09, 0x0c and those
/// above 0x15 draw nothing.
pub fn stages(kind: u8) -> &'static [Stage] {
    match kind {
        0x00 => KIND_00,
        0x01 => KIND_01,
        0x02 => KIND_02,
        0x03 => KIND_03,
        0x04 => KIND_04,
        0x05 => KIND_05,
        0x06 => KIND_06,
        0x07 => KIND_07,
        0x08 => KIND_08,
        0x0a | 0x11 => KIND_0A,
        0x0b => KIND_0B,
        0x0d => KIND_0D,
        0x0e => KIND_0E,
        0x0f | 0x14 => KIND_0F,
        0x10 => KIND_10,
        0x12 => KIND_12,
        0x13 | 0x15 => KIND_13,
        _ => &[],
    }
}

/// The sprite of `piece` for loop counter `tick` and caller phase `phase`.
pub fn frame(piece: &Piece, tick: u16, phase: u16) -> u16 {
    (tick.wrapping_add(phase).wrapping_add(piece.dx as u16) & 0x1f).wrapping_add(piece.first)
}

/// Guest `0x40323c`: draws the overlay of a building of `kind` (building `id`) with its corner at
/// `(x, y)`. Stage by stage, the alternate percentage of the building is computed again and, when
/// above the stage's threshold, its pieces are drawn clipped to the view. The loop counter is
/// read as a word; only its low five bits matter.
#[port(
    0x40323c,
    frame = 0x18,
    abi = "eax=x:u16, edx=y:u16, ebx=phase:u16, ecx=id:u16, stack0=kind:u8",
    check = 0x8b6e_85cd,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw(ctx: &mut Ctx, x: u16, y: u16, phase: u16, id: u16, kind: u8) {
    for stage in stages(kind) {
        let percent = buildings::alternate_build_percent(ctx, id) & 0xffff;
        if percent as i32 <= stage.above as i32 {
            continue;
        }
        for piece in stage.pieces {
            let tick = ctx.rd16(LOOP_FLAGS.addr);
            let index = frame(piece, tick, phase);
            let px = x.wrapping_add(piece.dx as u16);
            let py = y.wrapping_add(piece.dy as u16);
            sprites::draw_clipped(ctx, px, py, index, 1);
        }
    }
}

/// Kind `0x00`.
const KIND_00: &[Stage] = &[
    s(0, &[p(18, 122, A)]),
    s(10, &[p(25, 108, A)]),
    s(20, &[p(15, 114, B)]),
    s(30, &[p(31, 122, A)]),
    s(40, &[p(23, 102, B)]),
    s(50, &[p(29, 62, A)]),
    s(60, &[p(23, 73, C)]),
    s(70, &[p(26, 53, B)]),
    s(80, &[p(28, 113, B)]),
    s(90, &[p(39, 113, A)]),
    s(100, &[p(19, 73, A)]),
    s(110, &[p(14, 84, C)]),
    s(120, &[p(37, 103, B)]),
    s(130, &[p(16, 66, B)]),
    s(140, &[p(30, 20, C)]),
    s(150, &[p(24, 51, D)]),
    s(160, &[p(17, 31, C)]),
    s(170, &[p(4, 48, B)]),
    s(180, &[p(5, 15, C)]),
];

/// Kind `0x01`.
const KIND_01: &[Stage] = &[
    s(0, &[p(72, 158, A)]),
    s(10, &[p(116, 142, A)]),
    s(20, &[p(14, 118, A)]),
    s(30, &[p(70, 149, B)]),
    s(40, &[p(115, 94, C)]),
    s(50, &[p(94, 131, A)]),
    s(60, &[p(91, 117, B)]),
    s(70, &[p(13, 72, C)]),
    s(80, &[p(84, 85, D)]),
    s(90, &[p(87, 50, B)]),
    s(100, &[p(88, 10, C)]),
    s(110, &[p(128, 82, A)]),
    s(120, &[p(73, 95, B)]),
    s(130, &[p(69, 109, C)]),
    s(140, &[p(84, 1, D)]),
    s(150, &[p(123, 69, B)]),
    s(160, &[p(78, 59, C)]),
    s(170, &[p(39, 53, A), p(36, 37, B)]),
    s(180, &[p(121, 32, C)]),
    s(190, &[p(54, 56, B)]),
];

/// Kind `0x02`.
const KIND_02: &[Stage] = &[
    s(15, &[p(96, 80, A), p(118, 94, A)]),
    s(30, &[p(94, 73, B), p(91, 37, C)]),
    s(45, &[p(97, 29, D), p(11, 70, A)]),
    s(60, &[p(8, 57, B), p(65, 80, A)]),
    s(75, &[p(15, 25, C), p(64, 71, B)]),
    s(90, &[p(71, 35, C), p(16, 8, D)]),
    s(105, &[p(141, 33, A), p(70, 21, A)]),
    s(120, &[p(140, 17, B), p(147, -13, C)]),
    s(135, &[p(72, 5, B), p(50, 26, A)]),
    s(150, &[p(72, -32, C), p(55, -21, D)]),
    s(165, &[p(146, 111, A), p(44, 16, B)]),
    s(175, &[p(148, 99, B), p(43, -19, C)]),
    s(185, &[p(132, 61, A), p(129, -40, D)]),
];

/// Kind `0x03`.
const KIND_03: &[Stage] = &[
    s(15, &[p(38, 64, A)]),
    s(30, &[p(65, 10, A)]),
    s(45, &[p(43, 60, A)]),
    s(60, &[p(60, 7, B)]),
    s(75, &[p(46, 53, B)]),
    s(90, &[p(38, 17, C)]),
    s(105, &[p(16, 23, A)]),
    s(120, &[p(22, 20, B)]),
    s(135, &[p(17, -22, C)]),
    s(150, &[p(13, 66, A)]),
    s(165, &[p(12, 57, B)]),
    s(175, &[p(36, -10, D), p(10, 26, A)]),
    s(185, &[p(64, 33, A), p(7, -1, A)]),
];

/// Kind `0x04`.
const KIND_04: &[Stage] = &[
    s(0, &[p(20, 40, A)]),
    s(20, &[p(55, 61, A)]),
    s(40, &[p(25, 33, B)]),
    s(60, &[p(2, 48, A)]),
    s(80, &[p(6, 42, B)]),
    s(100, &[p(4, -2, C)]),
    s(110, &[p(51, 52, B)]),
    s(120, &[p(18, -3, C)]),
    s(140, &[p(67, 35, A)]),
    s(160, &[p(51, 14, C)]),
    s(180, &[p(17, -3, D)]),
];

/// Kind `0x05`.
const KIND_05: &[Stage] = &[
    s(10, &[p(85, 122, A)]),
    s(20, &[p(124, 112, A)]),
    s(30, &[p(82, 112, B)]),
    s(40, &[p(86, 64, C)]),
    s(50, &[p(129, 58, A)]),
    s(60, &[p(123, 97, B)]),
    s(70, &[p(122, 48, B)]),
    s(80, &[p(133, 19, C)]),
    s(90, &[p(87, 35, D)]),
    s(100, &[p(37, 45, A), p(41, 47, B)]),
    s(110, &[p(18, -10, D), p(117, 86, A)]),
    s(120, &[p(71, 0, A), p(62, 4, A)]),
    s(130, &[p(54, -7, B), p(115, 14, A)]),
    s(140, &[p(107, 0, A), p(94, -9, B)]),
    s(150, &[p(53, 131, A), p(51, 81, A)]),
    s(160, &[p(59, 118, B)]),
    s(180, &[p(67, 86, C)]),
    s(190, &[p(109, -18, D)]),
];

/// Kind `0x06`.
const KIND_06: &[Stage] = &[
    s(0, &[p(98, 39, A)]),
    s(10, &[p(47, 64, A)]),
    s(20, &[p(53, 54, B)]),
    s(30, &[p(17, 49, A)]),
    s(40, &[p(90, 33, B)]),
    s(50, &[p(50, 27, C)]),
    s(60, &[p(72, 35, A)]),
    s(70, &[p(15, 41, B)]),
    s(80, &[p(108, 42, A)]),
    s(90, &[p(20, 10, A)]),
    s(100, &[p(76, 25, B)]),
    s(110, &[p(54, -6, D)]),
    s(120, &[p(97, 2, C)]),
    s(130, &[p(41, 98, A)]),
    s(140, &[p(13, 6, B)]),
    s(150, &[p(20, 12, C)]),
    s(160, &[p(35, 37, A)]),
    s(170, &[p(34, 29, B)]),
    s(180, &[p(36, 0, C)]),
    s(190, &[p(74, -28, D)]),
];

/// Kind `0x07`.
const KIND_07: &[Stage] = &[
    s(0, &[p(80, 57, A)]),
    s(10, &[p(75, 43, A)]),
    s(20, &[p(39, 77, A)]),
    s(30, &[p(80, 40, B)]),
    s(40, &[p(87, 9, C)]),
    s(50, &[p(38, 33, A)]),
    s(60, &[p(50, 76, A)]),
    s(70, &[p(42, 65, B)]),
    s(80, &[p(32, 26, B)]),
    s(90, &[p(45, 27, C)]),
    s(100, &[p(18, 33, A)]),
    s(110, &[p(-1, 16, A)]),
    s(120, &[p(16, 25, B)]),
    s(130, &[p(12, -14, C)]),
    s(140, &[p(30, 59, A)]),
    s(150, &[p(38, -16, D)]),
    s(160, &[p(32, 51, B)]),
    s(170, &[p(14, 53, A)]),
    s(180, &[p(20, 17, C)]),
    s(190, &[p(64, 72, A)]),
];

/// Kind `0x08`.
const KIND_08: &[Stage] = &[
    s(0, &[p(100, 29, A)]),
    s(20, &[p(127, 65, A)]),
    s(40, &[p(43, 66, A)]),
    s(60, &[p(91, 22, B)]),
    s(80, &[p(34, 62, B)]),
    s(100, &[p(45, 15, C)]),
    s(120, &[p(48, -23, D)]),
    s(140, &[p(11, 55, A), p(154, 60, A)]),
    s(160, &[p(133, 64, B), p(104, -12, C)]),
    s(180, &[p(128, 6, D), p(50, 68, A)]),
];

/// Kinds `0x0a` and `0x11`.
const KIND_0A: &[Stage] = &[
    s(30, &[p(24, 24, A)]),
    s(60, &[p(10, 27, A)]),
    s(90, &[p(7, 19, B)]),
    s(120, &[p(4, 10, A)]),
    s(150, &[p(7, -27, D)]),
];

/// Kind `0x0b`.
const KIND_0B: &[Stage] = &[
    s(10, &[p(44, 35, A)]),
    s(30, &[p(30, 39, A)]),
    s(50, &[p(57, 44, A)]),
    s(70, &[p(31, 21, B)]),
    s(90, &[p(48, 41, B)]),
    s(110, &[p(53, -2, C)]),
    s(130, &[p(25, -5, C)]),
    s(150, &[p(19, 22, A)]),
    s(170, &[p(30, -37, D)]),
];

/// Kind `0x0d`.
const KIND_0D: &[Stage] = &[
    s(0, &[p(86, 78, A)]),
    s(20, &[p(10, 98, A)]),
    s(40, &[p(74, 76, B)]),
    s(60, &[p(13, 67, A), p(8, 93, B)]),
    s(80, &[p(62, 57, A), p(87, 32, C)]),
    s(100, &[p(17, 69, B), p(55, 52, B)]),
    s(120, &[p(26, 85, A), p(85, 119, A)]),
    s(140, &[p(83, 107, B), p(36, 124, A)]),
    s(160, &[p(27, 80, C), p(60, 0, D)]),
    s(180, &[p(29, 5, C), p(21, 35, D)]),
];

/// Kind `0x0e`.
const KIND_0E: &[Stage] = &[
    s(0, &[p(72, 86, A)]),
    s(20, &[p(41, 19, A)]),
    s(40, &[p(63, 82, B)]),
    s(60, &[p(69, 34, C)]),
    s(80, &[p(25, 33, A)]),
    s(100, &[p(43, 12, B)]),
    s(120, &[p(16, -3, C), p(55, -3, D)]),
    s(140, &[p(57, 93, A)]),
    s(150, &[p(11, 89, A)]),
    s(160, &[p(15, 87, B)]),
    s(180, &[p(22, -21, D)]),
];

/// Kinds `0x0f` and `0x14`.
const KIND_0F: &[Stage] = &[
    s(0, &[p(11, 30, A)]),
    s(20, &[p(55, 36, A)]),
    s(40, &[p(67, 48, A)]),
    s(60, &[p(14, 46, A)]),
    s(80, &[p(71, 31, B)]),
    s(100, &[p(17, 30, B)]),
    s(120, &[p(79, -10, C)]),
    s(140, &[p(54, -34, D)]),
    s(160, &[p(17, 86, A), p(7, 3, C)]),
    s(170, &[p(16, -11, D)]),
    s(185, &[p(49, 36, B)]),
];

/// Kind `0x10`.
const KIND_10: &[Stage] = &[
    s(0, &[p(14, 76, A)]),
    s(10, &[p(84, 73, A)]),
    s(20, &[p(8, 63, B)]),
    s(30, &[p(21, 75, A)]),
    s(40, &[p(90, 68, B)]),
    s(50, &[p(84, 26, C)]),
    s(60, &[p(7, 12, D)]),
    s(70, &[p(97, 25, A)]),
    s(80, &[p(88, 28, B)]),
    s(110, &[p(90, -25, D)]),
    s(130, &[p(65, 84, A)]),
    s(150, &[p(53, 75, B)]),
    s(180, &[p(62, 41, C)]),
];

/// Kind `0x12`.
const KIND_12: &[Stage] = &[
    s(0, &[p(46, 66, A)]),
    s(20, &[p(50, 57, B)]),
    s(40, &[p(95, 40, A)]),
    s(60, &[p(37, 59, A)]),
    s(80, &[p(87, 44, B)]),
    s(100, &[p(61, 25, C)]),
    s(120, &[p(-1, 11, A)]),
    s(140, &[p(15, 59, A)]),
    s(160, &[p(9, 44, B)]),
    s(180, &[p(77, -12, D)]),
];

/// Kinds `0x13` and `0x15`.
const KIND_13: &[Stage] = &[
    s(20, &[p(0, 38, A)]),
    s(40, &[p(26, 38, A)]),
    s(60, &[p(17, 34, B)]),
    s(80, &[p(59, 22, A)]),
    s(100, &[p(45, 56, A)]),
    s(120, &[p(25, -6, C)]),
    s(140, &[p(37, -24, D)]),
    s(160, &[p(14, 64, A)]),
    s(180, &[p(50, 48, B)]),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::buildings::{Building, BuildingType};
    use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, SPRITE_TABLE, VIEW_RECT};
    use crate::port::testing::FlatBackend;

    #[test]
    fn shared_and_empty_kinds() {
        assert_eq!(stages(0x0a), stages(0x11));
        assert_eq!(stages(0x0f), stages(0x14));
        assert_eq!(stages(0x13), stages(0x15));
        for kind in [0x09, 0x0c, 0x16, 0xff] {
            assert!(stages(kind).is_empty());
        }
    }

    #[test]
    fn thresholds_rise() {
        for kind in 0..=0x15u8 {
            let st = stages(kind);
            assert!(st.windows(2).all(|w| w[0].above < w[1].above), "kind {kind:#x}");
            assert!(st.iter().all(|s| !s.pieces.is_empty()));
        }
    }

    const SCREEN: u32 = 0x0070_0000;
    const TABLE: u32 = 0x0060_0000;

    /// One-pixel sprites for the four sets, each drawing its low index byte; a 640 by 480 view.
    fn setup(ctx: &mut Ctx) {
        SCREEN_STRIDE.set(ctx, 800);
        SCREEN_BUFFER.set(ctx, SCREEN);
        SPRITE_TABLE.set(ctx, TABLE);
        for (i, v) in [0u16, 479, 0, 639].into_iter().enumerate() {
            ctx.wr16(VIEW_RECT + 2 * i as u32, v);
        }
        for index in A as u32..D as u32 + 0x20 {
            let rec = 0x0062_0000 + (index - A as u32) * 0x20;
            let px = 0x0061_0000 + (index - A as u32) * 0x10;
            ctx.wr32(TABLE + (index - 1) * 4, rec);
            ctx.wr16(rec, 1);
            ctx.wr16(rec + 2, 1);
            ctx.wr32(rec + 8, px);
            ctx.wr8(px, 0xff);
            ctx.wr8(px + 1, index as u8);
        }
    }

    #[test]
    fn draws_the_stages_passed() {
        let mut be = FlatBackend::default();
        let mut c = be.ctx();
        let ctx = &mut c;
        setup(ctx);
        // Building 3 of type 0 (build time 100) at alternate progress 50: 100 percent, so the
        // three stages of kind 0x0a up to 90 are drawn, not those at 120 and 150.
        BuildingType::at(0).set_build_time(ctx, 100);
        let b = Building::at(3);
        b.set_kind(ctx, 0);
        b.set_alternate_progress(ctx, 50);
        ctx.wr16(LOOP_FLAGS.addr, 0x21);
        draw(ctx, 100, 100, 2, 3, 0x0a);
        let at = |ctx: &Ctx, x: u32, y: u32| ctx.rd8(SCREEN + y * 800 + x);
        // Frame: (tick 0x21 + phase 2 + dx) & 0x1f from the piece's set.
        assert_eq!(at(ctx, 124, 124), (((0x23u16 + 24) & 0x1f) + A) as u8);
        assert_eq!(at(ctx, 110, 127), (((0x23u16 + 10) & 0x1f) + A) as u8);
        assert_eq!(at(ctx, 107, 119), (((0x23u16 + 7) & 0x1f) + B) as u8);
        assert_eq!(at(ctx, 104, 110), 0);
        assert_eq!(at(ctx, 107, 73), 0);
        // An empty kind draws nothing.
        draw(ctx, 300, 300, 0, 3, 0x09);
        assert_eq!(at(ctx, 324, 324), 0);
    }

    #[test]
    fn frame_wraps_in_its_set() {
        let piece = p(18, 122, B);
        assert_eq!(frame(&piece, 0, 0), B + 18);
        assert_eq!(frame(&piece, 13, 1), B);
        assert_eq!(frame(&piece, 0xffff, 0x10), B + 1);
    }
}
