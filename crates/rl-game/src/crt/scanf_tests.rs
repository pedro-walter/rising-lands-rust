//! Wide characters, suppressed and short conversions, floats and the ends of numbers.

use super::{tests::*, *};

/// The text `fake_strtod` was given.
const SEEN: u32 = 0x53_0800;

/// Stands for the float library's string-to-double routine.
#[port(0x71c0, abi = "eax=s:u32, edx=out:u32", pop = 0)]
fn fake_strtod(ctx: &mut Ctx, s: u32, out: u32) {
    let z = [ctx.host_cstr(s).as_bytes(), &[0]].concat();
    ctx.wr_bytes(SEEN, &z);
    let v: f64 = ctx.host_cstr(s).parse().unwrap_or(-1.0);
    ctx.wr32(out, v.to_bits() as u32);
    ctx.wr32(out + 4, (v.to_bits() >> 32) as u32);
}

/// Scans with `OUT` cleared and filled with 0xff so that the width of a store shows.
fn fresh(ctx: &mut Ctx, input: &[u8], fmt: &[u8]) -> u32 {
    ctx.wr32(STRTOD, 0x71c0);
    ctx.wr_bytes(OUT, &[0xff; 0x100]);
    ctx.wr8(SEEN, 0);
    scan(ctx, input, fmt)
}

fn double(ctx: &Ctx, at: u32) -> f64 {
    f64::from_bits(u64::from(ctx.rd32(at)) | u64::from(ctx.rd32(at + 4)) << 32)
}

#[test]
fn wide_characters_and_strings_are_stored_as_words() {
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(fresh(&mut ctx, b"ab", b"%2lc"), 1);
    assert_eq!([ctx.rd16(OUT), ctx.rd16(OUT + 2), ctx.rd16(OUT + 4)], [0x61, 0x62, 0xffff]);
    assert_eq!(fresh(&mut ctx, b" xy z", b"%ls"), 1);
    assert_eq!([ctx.rd16(OUT), ctx.rd16(OUT + 2), ctx.rd16(OUT + 4), ctx.rd16(OUT + 6)], [0x78, 0x79, 0, 0xffff]);
}

#[test]
fn n_is_skipped_when_suppressed_and_a_word_with_h() {
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(fresh(&mut ctx, b"ab", b"ab%*n%hn"), 0, "a count is not an assignment");
    assert_eq!(ctx.rd32(OUT), 0xffff_0002, "the first argument, its low word only");
    assert_eq!(ctx.rd32(OUT + 0x40), 0xffff_ffff);
}

#[test]
fn a_set_that_ends_with_the_format() {
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(fresh(&mut ctx, b"abc", b"%[ab"), 1);
    assert_eq!(text(&ctx, OUT), b"ab");
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(fresh(&mut ctx, b"abc", b"%["), 0, "an empty set matches nothing");
    assert_eq!(ctx.rd8(OUT), 0xff);
}

/// `(input, format, returned, text given to strtod)`.
#[test]
fn the_text_of_a_float_is_cut_where_the_number_ends() {
    let mut b = backend();
    let mut ctx = b.ctx();
    let cases: &[(&[u8], &[u8], u32, &str)] = &[
        (b".5", b"%f", 1, ".5"),
        (b"3.", b"%f", 1, "3."),
        (b"12.x", b"%f", 1, "12."),
        (b"2.5", b"%f", 1, "2.5"),
        (b"1e5", b"%f", 1, "1e5"),
        (b"-7E-2;", b"%f", 1, "-7E-2"),
        (b"1e x", b"%f", 0, ""),
        (b"+x", b"%f", 0, ""),
        (b"-.x", b"%f", 0, ""),
        (b"-", b"%f", NONE, ""),
        (b"   ", b"%f", NONE, ""),
        (b"5", b"%0f", 0, ""),
    ];
    for &(input, fmt, ret, seen) in cases {
        let name = String::from_utf8_lossy(input).into_owned();
        assert_eq!(fresh(&mut ctx, input, fmt), ret, "{name}");
        assert_eq!(ctx.host_cstr(SEEN), seen, "{name}");
        assert_eq!(ctx.rd32(OUT) == 0xffff_ffff, seen.is_empty(), "{name}: stored");
    }
}

#[test]
fn floats_are_stored_in_the_size_of_the_letter_and_counted() {
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(fresh(&mut ctx, b"  -1.5e+2x", b"%f%n%c"), 2);
    assert_eq!(f32::from_bits(ctx.rd32(OUT)), -150.0);
    assert_eq!(ctx.rd32(OUT + 4), 0xffff_ffff, "a float is one dword");
    assert_eq!(ctx.rd32(OUT + 0x40), 9, "the spaces and the sign count");
    assert_eq!(ctx.rd8(OUT + 0x80), b'x');
    for fmt in [&b"%lf"[..], b"%Lf"] {
        assert_eq!(fresh(&mut ctx, b"2.25", fmt), 1);
        assert_eq!(double(&ctx, OUT), 2.25);
    }
    // A suppressed float takes no argument; a width cuts the number.
    assert_eq!(fresh(&mut ctx, b"1.5 12345", b"%*f %3f%d"), 2);
    assert_eq!(f32::from_bits(ctx.rd32(OUT)), 123.0);
    assert_eq!(ctx.rd32(OUT + 0x40), 45);
}

#[test]
fn fixed_point_reads_no_exponent() {
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(fresh(&mut ctx, b"2e5", b"%hf%c"), 2);
    assert_eq!(ctx.rd32(OUT), 0x2_0000);
    assert_eq!(ctx.rd8(OUT + 0x40), b'e');
    assert_eq!(fresh(&mut ctx, b"1.25", b"%hf"), 1);
    assert_eq!(ctx.rd32(OUT), 0x1_4000);
    assert_eq!(ctx.host_cstr(SEEN), "", "computed without strtod");
}

#[test]
fn integers_at_the_end_of_the_input() {
    let mut b = backend();
    let mut ctx = b.ctx();
    assert_eq!(fresh(&mut ctx, b"0", b"%i"), 1);
    assert_eq!(ctx.rd32(OUT), 0);
    assert_eq!(fresh(&mut ctx, b"0x", b"%i"), NONE);
    assert_eq!(fresh(&mut ctx, b"-", b"%d"), NONE);
    assert_eq!(fresh(&mut ctx, b"5", b"%i"), 1);
    assert_eq!(ctx.rd32(OUT), 5);
    // A leading zero makes `%i` octal: the 9 is left in the input.
    assert_eq!(fresh(&mut ctx, b"09", b"%i%c"), 2);
    assert_eq!(ctx.rd32(OUT), 0);
    assert_eq!(ctx.rd8(OUT + 0x40), b'9');
    assert_eq!(fresh(&mut ctx, b"z", b"%x"), 0);
    // A width of 0 takes no digit.
    assert_eq!(fresh(&mut ctx, b"5", b"%0d"), 0);
    assert_eq!(ctx.rd32(OUT), 0xffff_ffff);
}

/// No format sets the colon flag, so the conversion is called directly.
#[test]
fn with_the_colon_flag_an_integer_goes_on_after_a_colon() {
    let mut b = backend();
    let mut ctx = b.ctx();
    for (input, flags, ret, value, rest) in [
        (&b"12:34x"[..], ASSIGN | COLON, 5, 0x1234, b'x'),
        (b"1:", ASSIGN | COLON, 2, 1, 0),
        (b"12:34x", ASSIGN, 2, 0x12, b':'),
    ] {
        put(&mut ctx, INPUT, input);
        ctx.wr32(STREAM + GET, 0x48c3c8);
        ctx.wr32(STREAM + UNGET, 0x48c3f1);
        ctx.wr32(STREAM + STRING_POS, INPUT);
        ctx.wr32(STREAM + WIDTH, NONE);
        ctx.wr8(STREAM + FLAGS, flags);
        ctx.wr32(AP, ARGS);
        ctx.wr32(ARGS, OUT);
        assert_eq!(conv_int(&mut ctx, STREAM, AP, 16, 0), ret);
        assert_eq!(ctx.rd32(OUT), value);
        assert_eq!(getc(&mut ctx, STREAM) as u8, if rest == 0 { 0xff } else { rest });
    }
}
