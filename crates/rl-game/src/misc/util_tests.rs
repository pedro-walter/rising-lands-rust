use super::util::*;
use crate::port::Mem;
use crate::port::testing::FlatBackend;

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
