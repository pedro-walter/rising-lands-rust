use super::util::*;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

#[test]
fn lz_decodes_literals_and_references() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // flags 0b0000_0111: three literals "abc", then a reference to ring 0xfe0 (spaces), four bytes.
    let src = [0x07u8, b'a', b'b', b'c', 0xe0, 0xf1];
    for (i, v) in src.iter().enumerate() {
        ctx.wr8(0x60_0000 + i as u32, *v);
    }
    let n = lz_decompress(&mut ctx, 0x60_0000, 0x61_0000, src.len() as u32);
    assert_eq!(n, 7);
    let mut out = [0u8; 7];
    for (i, o) in out.iter_mut().enumerate() {
        *o = ctx.rd8(0x61_0000 + i as u32);
    }
    assert_eq!(&out, b"abc    ");
}

#[test]
fn distances() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    assert_eq!(dist_sq(&mut ctx, 3, 1, 0, 5), 9 + 16);
    for (i, v) in [1u8, 2, 3, 4, 6, 9].iter().enumerate() {
        ctx.wr8(0x60_0000 + i as u32, *v);
    }
    assert_eq!(dist_sq_3d(&mut ctx, 0x60_0000, 0x60_0003), 9 + 16 + 36);
    assert_eq!(line_len(&mut ctx, 0x60_0010), 0);
}

#[test]
fn slots_tables_and_idle() {
    use crate::layout::misc::*;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_slot(&mut ctx, 3, 1, 2, 3, 4);
    assert_eq!((Slot::at(3).a(&ctx), Slot::at(3).d(&ctx)), (1, 4));
    assert_eq!(SLOT_MAX.get(&ctx), 3);
    set_slot(&mut ctx, 2, 5, 6, 7, 8);
    assert_eq!(SLOT_MAX.get(&ctx), 3);
    DWORD_TABLE_PTR.set(&mut ctx, 0x60_0000);
    ctx.wr32(0x60_0008, 0xdead_beef);
    assert_eq!(dword_table_get(&mut ctx, 2), 0xdead_beef);
    idle_loop(&mut ctx);
    assert_eq!(sum_of_squares(&mut ctx, 3, 4), 25);
    ctx.wr8(0x60_0100, b'h');
    ctx.wr8(0x60_0101, b'i');
    ctx.wr8(0x60_0102, 10);
    assert_eq!(line_len(&mut ctx, 0x60_0100), 2);
}

#[test]
fn slot_ranges_zones_and_list_scroll() {
    use crate::layout::map::{SCROLL_X, SCROLL_Y};
    use crate::layout::misc::*;
    use crate::layout::objectives::Zone;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    set_slot(&mut ctx, 2, 10, 10, 20, 20);
    set_slot_range(&mut ctx, 1, 2);
    SCROLL_X.set(&mut ctx, 15);
    SCROLL_Y.set(&mut ctx, 20);
    assert_eq!(slot_at_scroll(&mut ctx, 0x1234_5678), 0x1234_0002);
    SCROLL_Y.set(&mut ctx, 21);
    assert_eq!(slot_at_scroll(&mut ctx, 0), 0);

    for i in 0..400 {
        Zone::at(i).set_x1(&mut ctx, 0xffff);
    }
    let z = Zone::at(0xff);
    z.set_x1(&mut ctx, 1);
    z.set_x2(&mut ctx, 3);
    z.set_y2(&mut ctx, 3);
    assert_eq!(zone_at(&mut ctx, 0x0202), 0xff);
    let z = Zone::at(300);
    z.set_x1(&mut ctx, 1);
    z.set_y1(&mut ctx, 2);
    z.set_x2(&mut ctx, 3);
    z.set_y2(&mut ctx, 3);
    assert_eq!(zone_at(&mut ctx, 0x0202), 300);
    assert_eq!(zone_at(&mut ctx, 0x0102), 0xff);
    assert_eq!(zone_origin(&mut ctx, 300), 0x0201);
    // The upper word of zone * 5 is kept.
    assert_eq!(zone_origin(&mut ctx, 0x4000), 0x0001_0000 | Zone::at(0x4000).x1(&ctx) as u32);

    SCROLL_LIST_END.set(&mut ctx, 0x30);
    scroll_list(&mut ctx, -1);
    assert_eq!((SCROLL_LIST_POS.get(&ctx), SCROLL_LIST_MOVED.get(&ctx)), (0, 0));
    scroll_list(&mut ctx, 1);
    scroll_list(&mut ctx, 1);
    assert_eq!((SCROLL_LIST_POS.get(&ctx), SCROLL_LIST_MOVED.get(&ctx)), (0x24, 1));
    scroll_list(&mut ctx, 1);
    assert_eq!((SCROLL_LIST_POS.get(&ctx), SCROLL_LIST_MOVED.get(&ctx)), (0x24, 0));
    scroll_list(&mut ctx, 0);
    scroll_list(&mut ctx, -5);
    assert_eq!((SCROLL_LIST_POS.get(&ctx), SCROLL_LIST_MOVED.get(&ctx)), (0x12, 1));
}

/// The four doubles of the direction maths: a full turn, half of it, the step bias and the wrap.
fn angle_constants(c: &mut Ctx) {
    let half_pi = crate::port::F80::from_f64(std::f64::consts::FRAC_PI_2);
    c.wr_bytes(crate::crt::x87::HALF_PI, &half_pi.to_le_bytes());
    for (at, v) in ANGLE_CONSTANTS.into_iter().zip([360.0f64, 180.0, 0.5, -360.0]) {
        let bits = v.to_bits();
        c.wr32(at, bits as u32);
        c.wr32(at + 4, (bits >> 32) as u32);
    }
}

#[test]
fn directions_are_numbered_from_1_to_n() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    angle_constants(c);
    // (x1, y1) seen from (100, 100), in eighths.
    for (x, y, want) in [
        (110, 100, 1),
        (110, 110, 2),
        (100, 110, 3),
        (90, 110, 4),
        (90, 100, 5),
        (90, 90, 6),
        (100, 90, 7),
        (110, 90, 8),
    ] {
        let got = direction_index(c, x, y, 100, 100, 8);
        assert_eq!(got, want, "towards {x},{y}");
    }
    // Just short of a full turn: the biased angle wraps.
    assert_eq!(direction_index(c, 0, 101, 100, 100, 8), 5);
    assert_eq!(direction_index(c, 110, 100, 100, 100, 1), 1);
}

#[test]
fn lz_stops_at_the_end_of_the_input() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    c.wr8(0x60_0000, 0xff);
    assert_eq!(lz_decompress(c, 0x60_0000, 0x61_0000, 0), 0);
    assert_eq!(lz_decompress(c, 0x60_0000, 0x61_0000, 1), 0, "a flag byte with nothing after it");
    // A reference that copies from just behind what it writes repeats it, and the ring wraps.
    let src = [0x01u8, b'x', 0xee, 0xff];
    c.wr_bytes(0x60_0000, &src);
    assert_eq!(lz_decompress(c, 0x60_0000, 0x61_0000, 4), 19);
    let out: Vec<u8> = (0..20).map(|i| c.rd8(0x61_0000 + i)).collect();
    assert_eq!(out, [vec![b'x'; 19], vec![0]].concat());
}

#[test]
fn the_dword_table_is_freed_with_its_entries() {
    use crate::layout::misc::DWORD_TABLE_PTR;
    use crate::layout::objectives::OBJECTIVE_GFX;
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    let gfx = crate::memory::alloc_locked(c, 16);
    OBJECTIVE_GFX.set(c, gfx);
    free_dword_table(c);
    assert_eq!(c.host().heap.size(gfx), None, "without a table only the graphics go");
    let table = crate::memory::alloc_locked(c, 0x4b0 + 4);
    DWORD_TABLE_PTR.set(c, table);
    let (first, last, past) =
        (crate::memory::alloc_locked(c, 8), crate::memory::alloc_locked(c, 8), crate::memory::alloc_locked(c, 8));
    for (i, p) in [(0, first), (299, last), (300, past)] {
        c.wr32(table + i * 4, p);
    }
    OBJECTIVE_GFX.set(c, 0);
    free_dword_table(c);
    assert_eq!([first, last, table].map(|p| c.host().heap.size(p)), [None; 3]);
    assert!(c.host().heap.size(past).is_some(), "300 entries");
    assert_eq!(DWORD_TABLE_PTR.get(c), 0);
}

#[test]
fn the_list_panel_is_redrawn_after_a_scroll() {
    use crate::layout::misc::{SCROLL_LIST_END, SCROLL_LIST_MOVED, SCROLL_LIST_POS};
    use crate::layout::sprites::{VIEW_LIMITS, VIEW_RECT};
    use crate::layout::{Array, Global};
    use crate::port::testing::{drawn, sprite_screen};
    const STRINGS: u32 = 0x60_0000;
    // The line pointers of the list and the line height of the text script, without accessors.
    const LINES: Array<u32> = Array::new(0x511828, 0x20);
    const LINE_HEIGHT: Global<u16> = Global::new(0x498408);
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    sprite_screen(c, 0x2000..0x2a80);
    c.wr16(VIEW_LIMITS, 800);
    c.wr16(VIEW_LIMITS + 2, 600);
    // Lines 1 and 2 of the list; the first is shown from position 1.
    c.wr_bytes(STRINGS, b"ab\0");
    c.wr_bytes(STRINGS + 8, b"c\0");
    LINES.set(c, 1, STRINGS);
    LINES.set(c, 2, STRINGS + 8);
    for i in 3..0x20 {
        LINES.set(c, i, STRINGS + 16);
    }
    LINE_HEIGHT.set(c, 20);
    SCROLL_LIST_POS.set(c, 1);
    SCROLL_LIST_END.set(c, 20);
    redraw_scroll_list(c, 0, 0, 0, 0, 0);
    assert_eq!(drawn(c), [], "nothing moved");
    SCROLL_LIST_MOVED.set(c, 1);
    let view: Vec<u16> = (0..4).map(|i| c.rd16(VIEW_RECT + i * 2)).collect();
    redraw_scroll_list(c, 1, 2, 3, 4, 5);
    assert_eq!((0..4).map(|i| c.rd16(VIEW_RECT + i * 2)).collect::<Vec<_>>(), view, "the view comes back");
    let px = drawn(c);
    assert_eq!(px.iter().filter(|p| p.2 == 0x2a).count(), 256 * 275 - 3, "the panel less the letters");
    let letters: Vec<_> = px.iter().filter(|p| p.2 != 0x2a).map(|p| (p.0, p.1)).collect();
    // Centred in 0xff pixels, one pixel a letter.
    let first = 0x37 + (0xff - 2) / 2;
    let second = 0x37 + (0xff - 1) / 2;
    assert_eq!(letters, [(first, 0xd4), (first + 1, 0xd4), (second, 0xd4 + 20)]);
}
