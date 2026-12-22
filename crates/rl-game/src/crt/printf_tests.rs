//! Conversions the game's own format strings do not use: far and near pointers, the float hook, the rounding of
//! `%hf` into a new digit.

use super::*;
use crate::{crt::string::UTOA_DIGITS, port::testing::FlatBackend};

const STRING_PUTC: u32 = 0x48_cfa8;
const OUT: u32 = 0x55_8000;
const FMT: u32 = 0x55_8100;
const AP: u32 = 0x55_8200;
const ARGS: u32 = 0x55_8210;
const DATA: u32 = 0x55_8300;
const FLOAT_TEXT: u32 = 0x55_8400;
const RECORD: u32 = 0x55_8500;

/// Stands for the runtime's float formatter: the text is what the test put at `FLOAT_TEXT`; takes a double.
#[port(0x71b0, abi = "eax=buf:u32, edx=ap:u32, ebx=s:u32 -> eax, edx", pop = 0)]
fn fake_float(ctx: &mut Ctx, _buf: u32, ap: u32, _s: u32) -> (u32, u32) {
    next_arg(ctx, ap, 8);
    (FLOAT_TEXT, 0)
}

fn backend() -> FlatBackend {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr_bytes(UTOA_DIGITS, b"0123456789abcdefghijklmnopqrstuvwxyz");
    ctx.wr_bytes(DIGITS, b"0123456789abcdefghijklmnopqrstuvwxyz");
    ctx.wr32(FLOAT_HOOK, 0x71b0);
    b
}

fn print(ctx: &mut Ctx, fmt: &str, args: &[u32]) -> String {
    ctx.wr_bytes(FMT, &[fmt.as_bytes(), &[0]].concat());
    for (i, a) in args.iter().enumerate() {
        ctx.wr32(ARGS + 4 * i as u32, *a);
    }
    ctx.wr32(AP, ARGS);
    let n = format(ctx, OUT, FMT, AP, STRING_PUTC);
    ctx.wr8(OUT + n, 0);
    ctx.host_cstr(OUT)
}

#[test]
fn far_arguments_take_eight_bytes_and_near_letters_change_nothing() {
    let mut b = backend();
    let mut ctx = b.ctx();
    ctx.wr_bytes(DATA, b"far\0");
    // %Fs: offset dword, then the segment; the next argument follows both.
    assert_eq!(print(&mut ctx, "%Fs|%d", &[DATA, 0, 7]), "far|7");
    // A null far pointer is the empty string; a segment alone is not null.
    assert_eq!(print(&mut ctx, "[%Fs]%d", &[0, 0, 7]), "[]7");
    // %Fp: offset then segment, printed as SSSS:OOOOOOOO.
    assert_eq!(print(&mut ctx, "%Fp|%d", &[0xbeef, 0x1_00a0, 7]), "00a0:0000beef|7");
    assert_eq!(print(&mut ctx, "%FP", &[0xbeef, 0xa0]), "00A0:0000BEEF");
    assert_eq!(print(&mut ctx, "%14Fp", &[1, 2]), " 0002:00000001");
    assert_eq!(print(&mut ctx, "%10p", &[1]), "  00000001");
    assert_eq!(print(&mut ctx, "%Nd %Ld %d", &[1, 2, 3]), "1 2 3");
    // %Fn takes an eight-byte argument.
    assert_eq!(print(&mut ctx, "ab%Fn%d", &[DATA + 0x20, 0, 9]), "ab9");
    assert_eq!(ctx.rd32(DATA + 0x20), 2);
}

#[test]
fn n_stores_the_count_as_a_word_with_h() {
    let mut b = backend();
    let mut ctx = b.ctx();
    ctx.wr32(DATA, 0xffff_ffff);
    ctx.wr32(DATA + 4, 0xffff_ffff);
    assert_eq!(print(&mut ctx, "abc%hnd%n", &[DATA, DATA + 4]), "abcd");
    assert_eq!(ctx.rd32(DATA), 0xffff_0003);
    assert_eq!(ctx.rd32(DATA + 4), 4);
}

#[test]
fn widths_and_precisions_of_several_digits_and_a_negative_star_precision() {
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(print(&mut ctx, "%12d|", &[5]), "           5|");
    assert_eq!(print(&mut ctx, "%.12d", &[5]), "000000000005");
    assert_eq!(print(&mut ctx, "%.*d|", &[(-3i32) as u32, 5]), "5|");
    // A negative precision is none at all, not zero: a zero still prints.
    assert_eq!(print(&mut ctx, "%.*d|", &[(-3i32) as u32, 0]), "0|");
    // A precision turns the zero flag off.
    assert_eq!(print(&mut ctx, "%05.2d|%05.2x", &[7, 7]), "   07|   07");
}

#[test]
fn float_conversions_print_the_hooks_text_with_the_sign_as_prefix() {
    let mut b = backend();
    let mut ctx = b.ctx();
    // `F` is not one of them: it reads as the far letter.
    for conv in ["e", "E", "g", "G", "f"] {
        ctx.wr_bytes(FLOAT_TEXT, b"-2.5\0");
        assert_eq!(print(&mut ctx, &format!("%07{conv}|%d"), &[0, 0, 8]), "-0002.5|8", "{conv}");
    }
    ctx.wr_bytes(FLOAT_TEXT, b"1.5\0");
    assert_eq!(print(&mut ctx, "%+e", &[0, 0]), "+1.5");
    assert_eq!(print(&mut ctx, "%-6g|", &[0, 0]), "1.5   |");
}

#[test]
fn fixed_point_rounding_can_grow_a_digit() {
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(print(&mut ctx, "%hf", &[0x63_ffff]), "100.0000");
    assert_eq!(print(&mut ctx, "%.2hf", &[0x3e7_ffff]), "1000.00");
    assert_eq!(print(&mut ctx, "%.0hf", &[0x63_8000]), "100");
}

#[test]
fn a_star_pad_character_drops_the_prefix() {
    let mut b = backend();
    let mut ctx = b.ctx();
    // No format sets this pad character; the conversion still honours it.
    for (at, v) in [(FLAGS, 4u8), (CHAR, b'd'), (PAD, b'*'), (PREFIX, 0)] {
        ctx.wr8(RECORD + at, v);
    }
    ctx.wr32(RECORD + PREC, NONE);
    ctx.wr32(RECORD + WIDTH, 3);
    ctx.wr32(ARGS, 5);
    ctx.wr32(AP, ARGS);
    let text = convert(&mut ctx, DATA, AP, RECORD, FMT);
    assert_eq!(ctx.host_cstr(text), "5");
    assert_eq!(ctx.rd8(RECORD + PREFIX), 0, "no `+`");
    assert_eq!(ctx.rd8(RECORD + FLAGS), 0);
    assert_eq!(ctx.rd32(RECORD + WIDTH), 2);
}
