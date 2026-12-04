//! The open save file (`0x4e1d1c`) and the helpers that move bytes through it. Each helper reads or
//! writes whole bytes, as the guest wrappers at `0x458461` and `0x458476` do with `size = 1`. The
//! ports of those wrappers also leave the stack residue of the original's frame.

use crate::crt::stdio;
use crate::port::{Ctx, Mem, port};
use rl_mem::Global;

/// The file handle the save and load code reads and writes; set by the open and close code.
pub const OPEN_FILE: Global<u32> = Global::new(0x4e1d1c);

/// Reads `n` bytes from the open file into `buf`. Returns the number of bytes read.
pub fn read(ctx: &mut Ctx, buf: u32, n: u32) -> u32 {
    let f = OPEN_FILE.get(ctx);
    stdio::fread(ctx, buf, 1, n, f)
}

/// Writes `n` bytes from `buf` to the open file. Returns the number of bytes written.
pub fn write(ctx: &mut Ctx, buf: u32, n: u32) -> u32 {
    let f = OPEN_FILE.get(ctx);
    stdio::fwrite(ctx, buf, 1, n, f)
}

/// Runs `f` as the guest wrappers call into the CRT: below the wrapper's saved registers (`saved`,
/// in push order) and the return address `ret`, which are written to the stack first, as the
/// original leaves them behind.
fn in_wrapper_frame<R>(ctx: &mut Ctx, saved: &[u32], ret: u32, f: impl FnOnce(&mut Ctx) -> R) -> R {
    let s = ctx.sp();
    for (i, v) in saved.iter().chain([ret].iter()).enumerate() {
        ctx.wr32(s.wrapping_sub(4 * (i as u32 + 1)), *v);
    }
    ctx.with_stack(4 * (saved.len() as u32 + 1), |ctx, _| f(ctx))
}

/// Guest `0x458461`: reads `n` bytes from the open file into `buf` ([`read`]), leaving the
/// original's stack residue (its saved EBX and ECX and the return address of its call).
#[port(
    0x458461,
    abi = "eax=buf:u32, edx=n:u32, ebx=ebx:u32, ecx=ecx:u32",
    check = 0x666a_9f44,
    clobbers = "eax, edx, eflags"
)]
pub fn read_port(ctx: &mut Ctx, buf: u32, n: u32, ebx: u32, ecx: u32) {
    in_wrapper_frame(ctx, &[ebx, ecx], 0x458473, |ctx| read(ctx, buf, n));
}

/// Guest `0x458476`: writes `n` bytes from `buf` to the open file ([`write`]), leaving the
/// original's stack residue like [`read_port`].
#[port(
    0x458476,
    abi = "eax=buf:u32, edx=n:u32, ebx=ebx:u32, ecx=ecx:u32",
    check = 0x666a_9f44,
    clobbers = "eax, edx, eflags"
)]
pub fn write_port(ctx: &mut Ctx, buf: u32, n: u32, ebx: u32, ecx: u32) {
    in_wrapper_frame(ctx, &[ebx, ecx], 0x458488, |ctx| write(ctx, buf, n));
}

/// Guest `0x4584a3`: reads a line of at most `n - 1` bytes (`n` is a word) from the open file
/// into `buf`. AL is 1 when a line was read, 0 at the end; the rest of EAX is what `fgets`
/// returned.
#[port(0x4584a3, abi = "eax=buf:u32, edx=n:u32, ebx=ebx:u32 -> eax", check = 0x60ce_10e6, clobbers = "edx, eflags")]
pub fn read_line(ctx: &mut Ctx, buf: u32, n: u32, ebx: u32) -> u32 {
    let f = OPEN_FILE.get(ctx);
    let r = in_wrapper_frame(ctx, &[ebx], 0x4584b5, |ctx| stdio::fgets(ctx, buf, n & 0xffff, f));
    (r & !0xff) | (r != 0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn the_wrapper_frame_holds_the_saved_registers_and_return_address() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let sp = ctx.sp();
        let inner = in_wrapper_frame(&mut ctx, &[0x11, 0x22], 0x458473, |ctx| ctx.sp());
        assert_eq!(inner, sp - 12);
        assert_eq!((ctx.rd32(sp - 4), ctx.rd32(sp - 8), ctx.rd32(sp - 12)), (0x11, 0x22, 0x458473));
        assert_eq!(ctx.sp(), sp);
    }
}
