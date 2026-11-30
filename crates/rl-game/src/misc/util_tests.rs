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
