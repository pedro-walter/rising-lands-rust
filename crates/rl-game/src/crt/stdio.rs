//! Stream routines of the C runtime on the game's `FILE` records.
//!
//! A stream record: +0 read/write pointer, +4 bytes left in the buffer, +8 buffer base, +0xc flags
//! (+0xd second flag byte), +0x10 file number, +0x14 buffer size. The file number indexes the
//! handle table at `0x522254`; around each operation the runtime calls the lock and unlock
//! routines through the pointers at `0x4990d0` and `0x4990d4` (a bare `ret` in this build).
//! Buffer filling, flushing, reads and writes of the OS handle are other (unported) guest routines;
//! handle-level `open`, `lseek`, `tell` and `close` are in [`super::io`].

use crate::port::{Ctx, Mem, Regs, port};

use super::string::tolower;

/// Guest function pointers the runtime keeps in globals.
const LOCK: u32 = 0x0049_90d0;
const UNLOCK: u32 = 0x0049_90d4;
const CLOSE_HOOK: u32 = 0x0049_90dc;
/// Pointer to the function returning the address of the runtime's per-thread error record.
const ERR_RECORD: u32 = 0x0049_90cc;
/// Default text/binary mode of `fopen` (0x200 means binary).
const DEFAULT_MODE: u32 = 0x0049_931d;

/// Guest routines called through `ctx.call`.
const SET_ERRNO: u32 = 0x0048_e788;
const ALLOC_BUFFER: u32 = 0x0048_ebf6;
const READ_HANDLE: u32 = 0x0048_ec6d;
const FILL_BUFFER: u32 = 0x0048_eda2;
const GETC_RAW: u32 = 0x0048_ecd5;
const WRITE_HANDLE: u32 = 0x0048_ee4e;
const PUTC_RAW: u32 = 0x0048_eee8;
const FLUSH: u32 = 0x0048_ea98;
const TELL: u32 = 0x0048_efab;
const CLOSE: u32 = 0x0048_eb82;
const FORMAT: u32 = 0x0048_efe8;
const STRING_PUTC: u32 = 0x0048_cfa8;

const PTR: u32 = 0x0;
const CNT: u32 = 0x4;
const BASE: u32 = 0x8;
const FLAGS: u32 = 0xc;
const FLAGS2: u32 = 0xd;
const FILENO: u32 = 0x10;
const BUFSIZE: u32 = 0x14;

const NONE: u32 = 0xffff_ffff;

fn call1(ctx: &mut Ctx, addr: u32, eax: u32) -> u32 {
    ctx.call(addr, Regs { eax, ..Regs::default() }, &[]).eax
}

fn call_ptr(ctx: &mut Ctx, global: u32, eax: u32) {
    let f = ctx.rd32(global);
    call1(ctx, f, eax);
}

fn lock(ctx: &mut Ctx, n: u32) {
    call_ptr(ctx, LOCK, n);
}

fn unlock(ctx: &mut Ctx, n: u32) {
    call_ptr(ctx, UNLOCK, n);
}

fn set_errno(ctx: &mut Ctx, e: u32) {
    call1(ctx, SET_ERRNO, e);
}

fn copy(ctx: &mut Ctx, dst: u32, src: u32, n: u32) {
    let mut tmp = vec![0u8; n as usize];
    ctx.rd_bytes(src, &mut tmp);
    ctx.wr_bytes(dst, &tmp);
}

fn or8(ctx: &mut Ctx, addr: u32, bits: u8) {
    let v = ctx.rd8(addr) | bits;
    ctx.wr8(addr, v);
}

fn and8(ctx: &mut Ctx, addr: u32, bits: u8) {
    let v = ctx.rd8(addr) & bits;
    ctx.wr8(addr, v);
}

/// Guest `0x48c513`: the address of the second record field (+0xc) of the per-thread error record
/// (the one `errno` lives in, at +4).
#[port(0x48c513, abi = "-> eax", check = 0xab4e_b6a7, clobbers = "eflags")]
pub fn err_record_field(ctx: &mut Ctx) -> u32 {
    let f = ctx.rd32(ERR_RECORD);
    ctx.call(f, Regs::default(), &[]).eax.wrapping_add(0xc)
}

fn default_binary(ctx: &Ctx) -> bool {
    ctx.rd32(DEFAULT_MODE) == 0x200
}

/// Guest `0x48c551`: parses an `fopen` mode string into the stream flags: 1 read, 2 write, 0x80
/// append, 0x40 binary (from `b`, or from the default mode when the string names neither `b` nor
/// `t`), a `+` giving read and write. Returns 0 (and sets errno 9) for a first letter other than
/// `r`, `w`, `a`.
#[port(0x48c551, abi = "eax=mode:u32 -> eax", check = 0xcf6b_7b59, clobbers = "edi, eflags")]
pub fn fopen_mode(ctx: &mut Ctx, mode: u32) -> u32 {
    let first = tolower(ctx, u32::from(ctx.rd8(mode))) as u8;
    if !matches!(first, b'r' | b'w' | b'a') {
        set_errno(ctx, 9);
        return 0;
    }
    let second = ctx.rd8(mode.wrapping_add(1));
    let third = ctx.rd8(mode.wrapping_add(2));
    let mut f: u32;
    if second == b'+' {
        f = 3;
        if third == b'b' || (third != b't' && default_binary(ctx)) {
            f = 0x43;
        }
    } else if second == b'b' {
        f = if third == b'+' { 0x43 } else { 0x40 };
    } else if second == b't' {
        f = if third == b'+' { 3 } else { 0 };
    } else {
        f = if default_binary(ctx) { 0x40 } else { 0 };
    }
    f |= match first {
        b'w' => 2,
        b'a' => 0x82,
        _ => 1,
    };
    f
}

/// Guest `0x48c97b`: `fread(buf, size, n, stream)`. Returns the number of whole items read. In
/// binary mode it drains the buffer, then reads straight from the handle when at least a buffer's
/// worth is wanted; in text mode it goes byte by byte, dropping a CR and stopping at ^Z.
#[port(
    0x48c97b,
    abi = "eax=buf:u32, edx=size:u32, ebx=n:u32, ecx=f:u32 -> eax",
    check = 0x439a_0fc8,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn fread(ctx: &mut Ctx, buf: u32, size: u32, n: u32, f: u32) -> u32 {
    let fd = ctx.rd32(f + FILENO);
    lock(ctx, fd);
    if ctx.rd8(f + FLAGS) & 1 == 0 {
        set_errno(ctx, 4);
        or8(ctx, f + FLAGS, 0x20);
        unlock(ctx, fd);
        return 0;
    }
    let total = n.wrapping_mul(size);
    if total == 0 {
        unlock(ctx, fd);
        return 0;
    }
    if ctx.rd32(f + BASE) == 0 {
        call1(ctx, ALLOC_BUFFER, f);
    }
    let mut dst = buf;
    let mut done: u32 = 0;
    if ctx.rd8(f + FLAGS) & 0x40 != 0 {
        let mut left = total;
        loop {
            let cnt = ctx.rd32(f + CNT);
            if cnt != 0 {
                let k = cnt.min(left);
                let p = ctx.rd32(f + PTR);
                copy(ctx, dst, p, k);
                dst = dst.wrapping_add(k);
                done = done.wrapping_add(k);
                left = left.wrapping_sub(k);
                ctx.wr32(f + PTR, p.wrapping_add(k));
                ctx.wr32(f + CNT, cnt.wrapping_sub(k));
            }
            if left == 0 {
                break;
            }
            if left >= ctx.rd32(f + BUFSIZE) || ctx.rd8(f + FLAGS2) & 4 != 0 {
                ctx.wr32(f + CNT, 0);
                let base = ctx.rd32(f + BASE);
                ctx.wr32(f + PTR, base);
                let mut len = left;
                if ctx.rd8(f + FLAGS2) & 4 == 0 && len > 0x200 {
                    len &= !0x1ff;
                }
                let r = ctx
                    .call(READ_HANDLE, Regs { eax: ctx.rd32(f + FILENO), edx: dst, ebx: len, ..Regs::default() }, &[])
                    .eax;
                if r == NONE {
                    or8(ctx, f + FLAGS, 0x20);
                    break;
                }
                if r == 0 {
                    or8(ctx, f + FLAGS, 0x10);
                    break;
                }
                dst = dst.wrapping_add(r);
                left = left.wrapping_sub(r);
                done = done.wrapping_add(r);
                if ctx.failed().is_some() {
                    break;
                }
            } else if call1(ctx, FILL_BUFFER, f) == 0 || ctx.failed().is_some() {
                // A failed guest call is fatal; only a difftest carries on to here.
                break;
            }
        }
    } else {
        let end = buf.wrapping_add(total);
        'text: loop {
            if ctx.rd32(f + CNT) == 0 && (call1(ctx, FILL_BUFFER, f) == 0 || ctx.failed().is_some()) {
                break;
            }
            let mut c = next_byte(ctx, f);
            if c == 0xd {
                if ctx.rd32(f + CNT) == 0 && (call1(ctx, FILL_BUFFER, f) == 0 || ctx.failed().is_some()) {
                    break 'text;
                }
                c = next_byte(ctx, f);
            }
            if c == 0x1a {
                or8(ctx, f + FLAGS, 0x10);
                break;
            }
            ctx.wr8(dst, c as u8);
            done = done.wrapping_add(1);
            dst = dst.wrapping_add(1);
            if dst == end {
                break;
            }
        }
    }
    unlock(ctx, fd);
    done / size
}

/// Takes the next buffered byte of the stream (the caller has checked the count is not 0).
fn next_byte(ctx: &mut Ctx, f: u32) -> u32 {
    let cnt = ctx.rd32(f + CNT).wrapping_sub(1);
    let p = ctx.rd32(f + PTR);
    ctx.wr32(f + CNT, cnt);
    ctx.wr32(f + PTR, p.wrapping_add(1));
    u32::from(ctx.rd8(p))
}

/// Guest `0x48cb7a`: `fwrite(buf, size, n, stream)`. Returns the number of whole items written
/// (0 once the stream's error flag is set). Binary mode copies into the buffer or writes through
/// when a buffer's worth or more is left; text mode goes byte by byte through the put routine.
#[port(
    0x48cb7a,
    abi = "eax=buf:u32, edx=size:u32, ebx=n:u32, ecx=f:u32 -> eax",
    check = 0xfe46_f594,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn fwrite(ctx: &mut Ctx, buf: u32, size: u32, n: u32, f: u32) -> u32 {
    let fd = ctx.rd32(f + FILENO);
    lock(ctx, fd);
    if ctx.rd8(f + FLAGS) & 2 == 0 {
        set_errno(ctx, 4);
        or8(ctx, f + FLAGS, 0x20);
        unlock(ctx, fd);
        return 0;
    }
    let total = n.wrapping_mul(size);
    if total == 0 {
        unlock(ctx, fd);
        return 0;
    }
    if ctx.rd32(f + BASE) == 0 {
        call1(ctx, ALLOC_BUFFER, f);
    }
    let saved = ctx.rd32(f + FLAGS) & 0x30;
    and8(ctx, f + FLAGS, 0xcf);
    let mut src = buf;
    let mut written: u32 = 0;
    if ctx.rd8(f + FLAGS) & 0x40 != 0 {
        let mut left = total;
        loop {
            let k: u32;
            let cnt = ctx.rd32(f + CNT);
            let bufsize = ctx.rd32(f + BUFSIZE);
            if cnt == 0 && left >= bufsize {
                let mut len = left & !0x1ff;
                if len == 0 {
                    len = left;
                }
                let fileno = ctx.rd32(f + FILENO);
                k = ctx.call(WRITE_HANDLE, Regs { eax: fileno, edx: src, ebx: len, ..Regs::default() }, &[]).eax;
                if k == 0 {
                    let rec = ctx.rd32(ERR_RECORD);
                    let rec = ctx.call(rec, Regs::default(), &[]).eax;
                    ctx.wr32(rec.wrapping_add(4), 0xc);
                }
                if k == NONE || k == 0 {
                    or8(ctx, f + FLAGS, 0x20);
                }
            } else {
                let room = bufsize.wrapping_sub(cnt);
                k = room.min(left);
                let p = ctx.rd32(f + PTR);
                copy(ctx, p, src, k);
                let cnt = cnt.wrapping_add(k);
                ctx.wr32(f + CNT, cnt);
                or8(ctx, f + FLAGS2, 0x10);
                ctx.wr32(f + PTR, p.wrapping_add(k));
                if cnt == bufsize || ctx.rd8(f + FLAGS2) & 4 != 0 {
                    call1(ctx, FLUSH, f);
                }
            }
            src = src.wrapping_add(k);
            written = written.wrapping_add(k);
            left = left.wrapping_sub(k);
            // No progress after a failed flush (fatal; only a difftest carries on) ends it too.
            if left == 0 || ctx.rd8(f + FLAGS) & 0x20 != 0 || (k == 0 && ctx.failed().is_some()) {
                break;
            }
        }
    } else {
        let mut line_flush = false;
        let f2 = ctx.rd8(f + FLAGS2);
        if f2 & 4 != 0 {
            ctx.wr8(f + FLAGS2, (f2 & 0xfa) | 1);
            line_flush = true;
        }
        loop {
            let c = u32::from(ctx.rd8(src));
            src = src.wrapping_add(1);
            ctx.call(PUTC_RAW, Regs { eax: c, edx: f, ..Regs::default() }, &[]);
            if ctx.rd8(f + FLAGS) & 0x30 != 0 {
                break;
            }
            written = written.wrapping_add(1);
            if written == total {
                break;
            }
        }
        if line_flush {
            let v = (ctx.rd8(f + FLAGS2) & 0xfa) | 4;
            ctx.wr8(f + FLAGS2, v);
            call1(ctx, FLUSH, f);
        }
    }
    if ctx.rd8(f + FLAGS) & 0x20 != 0 {
        written = 0;
    }
    let flags = ctx.rd32(f + FLAGS) | saved;
    ctx.wr32(f + FLAGS, flags);
    unlock(ctx, ctx.rd32(f + FILENO));
    written / size
}

/// Guest `0x48cd60`: moves the read position of stream `s` by `n` bytes within the buffer
/// (clearing the end-of-file flag). Returns 0, or 1 and an emptied buffer when `n` is more than
/// is left or further back than the buffer start.
#[port(0x48cd60, abi = "eax=n:u32, edx=s:u32 -> eax", check = 0x8bfa_6969, clobbers = "eflags")]
pub fn seek_in_buffer(ctx: &mut Ctx, n: u32, s: u32) -> u32 {
    and8(ctx, s + FLAGS, 0xef);
    let cnt = ctx.rd32(s + CNT);
    if (n as i32) <= (cnt as i32) {
        let p = ctx.rd32(s + PTR);
        let back = ctx.rd32(s + BASE).wrapping_sub(p);
        if (n as i32) >= (back as i32) {
            ctx.wr32(s + PTR, p.wrapping_add(n));
            ctx.wr32(s + CNT, cnt.wrapping_sub(n));
            return 0;
        }
    }
    let base = ctx.rd32(s + BASE);
    ctx.wr32(s + CNT, 0);
    ctx.wr32(s + PTR, base);
    1
}

/// Guest `0x48ce96`: `fgets(buf, n, stream)`: reads up to `n - 1` bytes, ending after a newline,
/// terminates with 0. Returns `buf`, or 0 at end of input before any byte (or on error). The
/// stream's error and end flags are kept as they were.
#[port(0x48ce96, abi = "eax=buf:u32, edx=n:u32, ebx=f:u32 -> eax", check = 0x1381_7c7e, clobbers = "edx, eflags")]
pub fn fgets(ctx: &mut Ctx, buf: u32, n: u32, f: u32) -> u32 {
    // The original keeps the last character read in a stack slot it reads even when no
    // character was read (n <= 1): that slot's old content decides then.
    ctx.with_stack(0x14, |ctx, slot| {
        let fd = ctx.rd32(f + FILENO);
        lock(ctx, fd);
        let kept = ctx.rd32(f + FLAGS) & 0x30;
        and8(ctx, f + FLAGS, 0xcf);
        let mut p = buf;
        let mut left = n;
        loop {
            left = left.wrapping_sub(1);
            if (left as i32) <= 0 {
                break;
            }
            let c = call1(ctx, GETC_RAW, f);
            ctx.wr32(slot, c);
            if c == NONE {
                break;
            }
            ctx.wr8(p, c as u8);
            p = p.wrapping_add(1);
            if c as u8 == 0xa {
                break;
            }
        }
        let mut ret = buf;
        if ctx.rd32(slot) == NONE && (p == buf || ctx.rd8(f + FLAGS) & 0x20 != 0) {
            ret = 0;
        } else {
            ctx.wr8(p, 0);
        }
        let flags = ctx.rd32(f + FLAGS) | kept;
        ctx.wr32(f + FLAGS, flags);
        unlock(ctx, ctx.rd32(f + FILENO));
        ret
    })
}

/// Guest `0x48cf11`: `ftell(stream)`: the OS file position, less the bytes still buffered for
/// reading or plus those buffered for writing. -1 when the OS position can't be had.
#[port(0x48cf11, abi = "eax=s:u32 -> eax", check = 0x2586_2ff1, clobbers = "edi, eflags")]
pub fn ftell(ctx: &mut Ctx, s: u32) -> u32 {
    let pos = ctx.call(TELL, Regs { eax: ctx.rd32(s + FILENO), edx: s, ..Regs::default() }, &[]).eax;
    if pos == NONE {
        return pos;
    }
    let fd = ctx.rd32(s + FILENO);
    lock(ctx, fd);
    let mut r = pos;
    let cnt = ctx.rd32(s + CNT);
    if cnt != 0 {
        r = if ctx.rd8(s + FLAGS2) & 0x10 != 0 { cnt.wrapping_add(pos) } else { pos.wrapping_sub(cnt) };
    }
    unlock(ctx, ctx.rd32(s + FILENO));
    r
}

/// Guest `0x48cfa8`: the put callback of the string `sprintf`: stores `c` at the stream's write
/// pointer, advances it and counts the byte (+0x10).
#[port(0x48cfa8, abi = "eax=s:u32, edx=c:u8", check = 0x804e_f6d0, clobbers = "edx, eflags")]
pub fn string_putc(ctx: &mut Ctx, s: u32, c: u8) {
    let p = ctx.rd32(s);
    ctx.wr32(s, p.wrapping_add(1));
    ctx.wr8(p, c);
    let n = ctx.rd32(s + 0x10).wrapping_add(1);
    ctx.wr32(s + 0x10, n);
}

/// Guest `0x48cfbb`: `sprintf(buf, fmt, ...)` through the format engine with the string put
/// callback; the variable arguments follow `fmt` on the caller's stack, which the caller pops.
/// Terminates the text and returns its length.
#[port(0x48cfbb, abi = "stack0=buf:u32, stack1=fmt:u32 -> eax", pop = 0, check = 0xe197_a187, clobbers = "eflags")]
pub fn sprintf(ctx: &mut Ctx, buf: u32, fmt: u32) -> u32 {
    let args = ctx.sp().wrapping_add(0xc);
    let n = ctx.with_stack(4, |ctx, ap| {
        ctx.wr32(ap, args);
        ctx.call(FORMAT, Regs { eax: buf, edx: fmt, ebx: ap, ecx: STRING_PUTC, ..Regs::default() }, &[]).eax
    });
    ctx.wr8(buf.wrapping_add(n), 0);
    n
}

/// Guest `0x48d377`: `close(fd)`: closes file `fd` under its lock ([`super::io::close_os`]),
/// then runs the close hook (which frees the file number); returns the close result.
#[port(0x48d377, abi = "eax=fd:u32 -> eax", check = 0xee54_c9f3, clobbers = "eflags")]
pub fn close(ctx: &mut Ctx, fd: u32) -> u32 {
    lock(ctx, fd);
    let r = call1(ctx, CLOSE, fd);
    unlock(ctx, fd);
    call_ptr(ctx, CLOSE_HOOK, fd);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use rl_mem::Flat;

    const F: u32 = 0x54_0000;
    const BUF: u32 = 0x54_1000;

    fn backend() -> FlatBackend {
        let mut m = Flat::new();
        m.wr8(0x0049_5a24 + 1 + b'R' as u32, 0);
        FlatBackend::new(m)
    }

    fn put(ctx: &mut Ctx, at: u32, s: &[u8]) {
        ctx.wr_bytes(at, s);
    }

    #[test]
    fn mode_strings() {
        let mut b = backend();
        let mut ctx = b.ctx();
        for (m, want) in
            [("r\0\0", 1), ("rb\0", 0x41), ("rt+", 3), ("r+b", 0x43), ("w+\0", 3 | 2), ("ab\0", 0x40 | 0x82)]
        {
            put(&mut ctx, BUF, m.as_bytes());
            assert_eq!(fopen_mode(&mut ctx, BUF), want, "{m}");
        }
    }

    #[test]
    fn buffer_seek_and_string_put() {
        let mut b = backend();
        let mut ctx = b.ctx();
        ctx.wr32(F + PTR, 0x100);
        ctx.wr32(F + CNT, 10);
        ctx.wr32(F + BASE, 0xf0);
        ctx.wr8(F + FLAGS, 0x10);
        assert_eq!(seek_in_buffer(&mut ctx, 4, F), 0);
        assert_eq!((ctx.rd32(F + PTR), ctx.rd32(F + CNT), ctx.rd8(F + FLAGS)), (0x104, 6, 0));
        assert_eq!(seek_in_buffer(&mut ctx, 7, F), 1);
        assert_eq!((ctx.rd32(F + PTR), ctx.rd32(F + CNT)), (0xf0, 0));
        ctx.wr32(F, BUF);
        string_putc(&mut ctx, F, b'x');
        assert_eq!((ctx.rd8(BUF), ctx.rd32(F), ctx.rd32(F + 0x10)), (b'x', BUF + 1, 1));
    }

    #[test]
    fn next_byte_walks_the_buffer() {
        let mut b = backend();
        let mut ctx = b.ctx();
        ctx.wr32(F + PTR, BUF);
        ctx.wr32(F + CNT, 2);
        ctx.wr8(BUF, 7);
        assert_eq!(next_byte(&mut ctx, F), 7);
        assert_eq!((ctx.rd32(F + PTR), ctx.rd32(F + CNT)), (BUF + 1, 1));
    }

    /// A stream at `F`: pointer into `BUF`, `cnt` bytes buffered, a 4-byte buffer, file number `fd`.
    /// Guest callees are absent in these tests: a failed call returns its `eax` argument, which
    /// the tests use (the file number comes back from the read and write routines).
    fn stream(ctx: &mut Ctx, flags: u8, cnt: u32, fd: u32) {
        ctx.wr32(F + PTR, BUF);
        ctx.wr32(F + CNT, cnt);
        ctx.wr32(F + BASE, BUF);
        ctx.wr8(F + FLAGS, flags);
        ctx.wr8(F + FLAGS2, 0);
        ctx.wr32(F + FILENO, fd);
        ctx.wr32(F + BUFSIZE, 4);
    }

    #[test]
    fn fread_modes() {
        let mut b = backend();
        let mut ctx = b.ctx();
        // Not open for reading: flag set, nothing read.
        stream(&mut ctx, 0, 0, 3);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 4, F), 0);
        assert_eq!(ctx.rd8(F + FLAGS), 0x20);
        // Empty request.
        stream(&mut ctx, 0x41, 3, 3);
        assert_eq!(fread(&mut ctx, 0x54_2000, 0, 4, F), 0);
        // Binary, from the buffer: one item of 2 bytes, 3 bytes buffered.
        put(&mut ctx, BUF, b"abc");
        assert_eq!(fread(&mut ctx, 0x54_2000, 2, 1, F), 1);
        assert_eq!((ctx.rd8(0x54_2001), ctx.rd32(F + CNT)), (b'b', 1));
        // Binary, straight from the handle: the failed callee returns the file number.
        stream(&mut ctx, 0x41, 0, 5);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 5, F), 5);
        stream(&mut ctx, 0x41, 0, NONE);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 8, F), 0);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x20, 0x20);
        stream(&mut ctx, 0x41, 0, 0);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 8, F), 0);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x10, 0x10);
        // Text: CR is dropped, ^Z ends the read.
        stream(&mut ctx, 1, 5, 3);
        put(&mut ctx, BUF, b"a\r\nb\x1a");
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 9, F), 3);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x10, 0x10);
        stream(&mut ctx, 1, 3, 3);
        put(&mut ctx, BUF, b"xyz");
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 3, F), 3);
    }

    #[test]
    fn fwrite_modes() {
        let mut b = backend();
        let mut ctx = b.ctx();
        put(&mut ctx, 0x54_3000, b"hello");
        stream(&mut ctx, 0, 0, 3);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 5, F), 0);
        stream(&mut ctx, 0x42, 0, 3);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 0, 5, F), 0);
        // Binary into the buffer (4 bytes of room), flushed when full.
        stream(&mut ctx, 0x42 | 0x40, 0, 3);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 3, F), 3);
        assert_eq!((ctx.rd32(F + CNT), ctx.rd8(BUF)), (3, b'h'));
        // Binary straight to the handle.
        stream(&mut ctx, 0x42 | 0x40, 0, 5);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 5, F), 5);
        stream(&mut ctx, 0x42 | 0x40, 0, NONE);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 5, F), 0);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x20, 0x20);
        stream(&mut ctx, 0x42 | 0x40, 0, 0);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 5, F), 0);
        // Text mode, unbuffered stream.
        stream(&mut ctx, 0x42, 0, 3);
        ctx.wr8(F + FLAGS2, 4);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 5, F), 5);
        assert_eq!(ctx.rd8(F + FLAGS2) & 4, 4);
    }

    #[test]
    fn fgets_ftell_and_friends() {
        let mut b = backend();
        let mut ctx = b.ctx();
        // The failed getc returns its argument (the stream address): its low byte is not a newline.
        stream(&mut ctx, 0x31, 0, 3);
        assert_eq!(fgets(&mut ctx, 0x54_4000, 4, F), 0x54_4000);
        assert_eq!(ctx.rd8(0x54_4003), 0);
        assert_eq!(fgets(&mut ctx, 0x54_4000, 1, F), 0x54_4000);
        assert_eq!(ctx.rd32(F + FLAGS) & 0x30, 0x30);
        // ftell: the OS position of file 3 (a host file at 100), -1 for an unknown handle.
        stream(&mut ctx, 1, 0, 3);
        assert_eq!(ftell(&mut ctx, F), NONE);
        let name = format!("rl-stdio-test-{}.tmp", std::process::id());
        let h = ctx.host().win32.create_file(&name, 0xc000_0000, 0, 2, 0x80);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 100, 0), 100);
        ctx.wr32(0x0052_2254, 0x55_0000);
        ctx.wr32(0x55_0000 + 12, h);
        assert_eq!(ftell(&mut ctx, F), 100);
        ctx.wr32(F + CNT, 6);
        assert_eq!(ftell(&mut ctx, F), 94);
        ctx.wr8(F + FLAGS2, 0x10);
        assert_eq!(ftell(&mut ctx, F), 106);
        // Closing file 3 (the locks and the close hook are guest calls that fail here).
        assert_eq!(close(&mut ctx, 3), 0);
        let _ = std::fs::remove_file(std::env::temp_dir().join(name));
        assert_eq!(err_record_field(&mut ctx), 0xc);
        put(&mut ctx, BUF, b"x");
        ctx.wr32(0x0049_90d0, 0);
        let _ = sprintf_buffer(&mut ctx);
    }

    fn sprintf_buffer(ctx: &mut Ctx) -> u32 {
        sprintf(ctx, 0x54_5000, 0x54_5100)
    }
}
