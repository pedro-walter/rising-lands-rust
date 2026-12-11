//! What the mathematical functions do when they have no result: an exception record, a routine
//! that may handle it (none in this build), a message on the standard error stream and `errno`.

use crate::port::{Ctx, F80, Mem, Regs, port};
use rl_mem::x87::Mode;

use super::io::{set_edom, set_erange};
use super::stdio::{fputc, fputs, standard_stream};
use super::x87::{rd_f64, wr_f64};

/// Pointer to the routine that may handle an error ([`not_handled`] in this build).
const MATHERR: u32 = 0x0049_94f4;
/// The names of the functions, by the low bits of an error's code.
const NAMES: u32 = 0x0049_9488;
/// The messages, by type, and what comes between one and the function's name.
const MESSAGES: u32 = 0x0049_5b50;
const IN: u32 = 0x0049_5969;
const INFINITY: u32 = 0x0049_5b48;

// The exception record.
const TYPE: u32 = 0x0;
const NAME: u32 = 0x4;
const ARG1: u32 = 0x8;
const ARG2: u32 = 0x10;
const RESULT: u32 = 0x18;

/// Guest `0x492440`: raises error `code` for the one argument (a double) at `arg`. `esi`: see
/// [`dispatch2`]. Returns the function's result.
#[port(
    0x492440,
    frame = 0x4,
    abi = "eax=code:u32, edx=arg:u32, esi=esi:u32 -> st0",
    check = 0x5c75_15e8,
    clobbers = "eax, edx, eflags"
)]
pub fn dispatch(ctx: &mut Ctx, code: u32, arg: u32, esi: u32) -> F80 {
    dispatch2(ctx, code, arg, arg, esi)
}

/// Guest `0x49244a`: raises error `code` for the two arguments (doubles) at `a` and `b`. The
/// code: in its low 5 bits the function, then the error's type (bits 6-11, the first of 6, 7, 8,
/// 11, 9, 10; what ESI holds when none is set) and the result (the first of bits 12-15: minus
/// infinity, 0, 1, infinity; when none is set, the argument `b`).
#[port(
    0x49244a,
    frame = 0x2c,
    abi = "eax=code:u32, edx=a:u32, ebx=b:u32, esi=esi:u32 -> st0",
    check = 0x3ed1_c94e,
    clobbers = "eax, ebx, edx, eflags"
)]
pub fn dispatch2(ctx: &mut Ctx, code: u32, a: u32, b: u32, esi: u32) -> F80 {
    const TYPES: [(u32, u32); 6] = [(0x40, 1), (0x80, 2), (0x100, 3), (0x800, 4), (0x200, 6), (0x400, 5)];
    let record = ctx.sp().wrapping_sub(0x2c);
    for (from, to) in [(a, ARG1), (b, ARG2)] {
        let v = [ctx.rd32(from), ctx.rd32(from.wrapping_add(4))];
        ctx.wr32(record + to, v[0]);
        ctx.wr32(record + to + 4, v[1]);
    }
    let kind = TYPES.iter().find(|t| code & t.0 != 0).map_or(esi, |t| t.1);
    let name = ctx.rd32(NAMES + (code & 0x1f) * 4);
    ctx.wr32(record + TYPE, kind);
    ctx.wr32(record + NAME, name);
    let result = if code & 0x1000 != 0 {
        F80::from_f64(rd_f64(ctx, INFINITY)).negated().to_f64_mode(Mode::Nearest)
    } else if code & 0x2000 != 0 {
        0.0
    } else if code & 0x4000 != 0 {
        1.0
    } else if code & 0x8000 != 0 {
        rd_f64(ctx, INFINITY)
    } else {
        rd_f64(ctx, b)
    };
    wr_f64(ctx, record + RESULT, result);
    raise(ctx, record)
}

/// Guest `0x49328e`: raises the error whose record is at `record`: unless the routine at
/// [`MATHERR`] handles it, a message and `errno` (a domain error's for type 1, else a result out of
/// range). Returns the result in the record.
#[port(0x49328e, frame = 0x8, abi = "eax=record:u32 -> st0", check = 0x1c04_7b58, clobbers = "eax, eflags")]
pub fn raise(ctx: &mut Ctx, record: u32) -> F80 {
    let f = ctx.rd32(MATHERR);
    if ctx.call(f, Regs { eax: record, ebx: record, ..Regs::default() }, &[]).eax == 0 {
        let (kind, name) = (ctx.rd32(record + TYPE), ctx.rd32(record + NAME));
        message(ctx, kind, name);
        if ctx.rd32(record + TYPE) == 1 {
            set_edom(ctx);
        } else {
            set_erange(ctx);
        }
    }
    F80::from_f64(rd_f64(ctx, record + RESULT))
}

/// Guest `0x493246`: writes the message of an error of type `kind` in the function named at `name`
/// to the standard error stream.
#[port(0x493246, frame = 0xc, abi = "eax=kind:u32, edx=name:u32", check = 0xc4d2_73dc, clobbers = "eax, edx, eflags")]
pub fn message(ctx: &mut Ctx, kind: u32, name: u32) {
    let f = standard_stream(ctx, 2);
    let text = ctx.rd32(MESSAGES.wrapping_add(kind.wrapping_mul(4)));
    fputs(ctx, text, f);
    fputs(ctx, IN, f);
    fputs(ctx, name, f);
    fputc(ctx, 0xa, f);
}

/// Guest `0x4936f4`: handles no error: returns 0.
#[port(0x4936f4, abi = "-> eax", check = 0x7925_065d, clobbers = "eflags")]
pub fn not_handled(ctx: &mut Ctx) -> u32 {
    __port_entry_zero(ctx)
}

/// Guest `0x4937a5`: returns 0.
#[port(0x4937a5, abi = "-> eax", check = 0xf0fa_d284, clobbers = "eflags")]
pub fn zero(_ctx: &mut Ctx) -> u32 {
    0
}

#[cfg(test)]
pub(super) mod testing {
    use super::*;

    const RECORD: u32 = 0x0061_0000;

    /// Sets up a program whose errors are handled by nobody and whose messages go nowhere (its
    /// standard error stream cannot be written to).
    pub fn quiet_errors(ctx: &mut Ctx) {
        ctx.wr32(MATHERR, 0x0049_36f4);
        // The streams' locks.
        for at in [0x0049_90d0, 0x0049_90d4] {
            ctx.wr32(at, 0x0048_e7cc);
        }
        // The record `errno` is in.
        ctx.wr32(0x0049_90cc, 0x0048_e7c7);
        ctx.wr32(crate::crt::io::THREAD_RECORD, RECORD);
        let error = standard_stream(ctx, 2);
        ctx.wr32(error + 8, RECORD + 0x100);
    }

    /// `errno` as [`quiet_errors`] arranges it.
    pub fn errno(ctx: &mut Ctx) -> u32 {
        ctx.rd32(RECORD + 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn the_code_says_the_type_and_the_result() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        testing::quiet_errors(&mut ctx);
        let (x, y) = (0x60_1000, 0x60_1008);
        wr_f64(&mut ctx, x, 2.0);
        wr_f64(&mut ctx, y, 3.0);
        wr_f64(&mut ctx, INFINITY, f64::INFINITY);
        // (code, what ESI holds): the type, the result and `errno`.
        let inf = f64::INFINITY;
        for (code, esi, kind, result, errno) in [
            (0x1040, 0, 1, -inf, 0xd),
            (0x2080, 0, 2, 0.0, 0xe),
            (0x4100, 0, 3, 1.0, 0xe),
            (0x8800, 0, 4, inf, 0xe),
            (0x0200, 0, 6, 3.0, 0xe),
            (0x0400, 0, 5, 3.0, 0xe),
            (0x2000, 1, 1, 0.0, 0xd),
        ] {
            assert_eq!(dispatch2(&mut ctx, code | 1, x, y, esi).to_f64(), result, "code {code:#x}");
            assert_eq!(testing::errno(&mut ctx), errno, "code {code:#x}");
            // The record is in the frame: below the return address of the direct call.
            let record = ctx.sp() - 4 - 0x2c;
            assert_eq!((ctx.rd32(record), rd_f64(&ctx, record + ARG1)), (kind, 2.0));
            assert_eq!(rd_f64(&ctx, record + ARG2), 3.0);
        }
        assert_eq!(dispatch(&mut ctx, 0x40, x, 0).to_f64(), 2.0, "one argument: it is the result");
        // Handled (by something that does not return 0): no `errno`.
        ctx.wr32(MATHERR, 0x0048_fcba);
        ctx.wr32(0x0049_936c, 5);
        dispatch(&mut ctx, 0x2080, x, 0);
        assert_eq!(testing::errno(&mut ctx), 0xd, "the last error's");
        assert!(ctx.failed().is_none());
    }

    #[test]
    fn the_message_goes_to_the_error_stream() {
        const BUFFER: u32 = 0x60_0000;
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        testing::quiet_errors(&mut ctx);
        let f = standard_stream(&mut ctx, 2);
        // A buffered stream that can be written, in binary.
        for (o, v) in [(0, BUFFER), (8, BUFFER), (0xc, 0x42), (0x10, 2), (0x14, 0x100)] {
            ctx.wr32(f + o, v);
        }
        for (at, text) in [(0x60_2000, "domain\0"), (IN, " in \0"), (0x60_3000, "sqrt\0")] {
            ctx.wr_bytes(at, text.as_bytes());
        }
        ctx.wr32(MESSAGES + 4, 0x60_2000);
        message(&mut ctx, 1, 0x60_3000);
        let mut text = [0; 15];
        ctx.rd_bytes(BUFFER, &mut text);
        assert_eq!(&text, b"domain in sqrt\n");
        assert_eq!(fputs(&mut ctx, IN, f), 4);
        ctx.wr8(f + 0xc, 0);
        assert_eq!(fputs(&mut ctx, IN, f), u32::MAX, "not a stream to write to");
    }
}
