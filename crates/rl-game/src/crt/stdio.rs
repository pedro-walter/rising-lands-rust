//! Stream routines of the C runtime on the game's `FILE` records.
//!
//! A stream record: +0 read/write pointer, +4 bytes left in the buffer, +8 buffer base, +0xc flags
//! (+0xd second flag byte), +0x10 file number, +0x14 buffer size, +0x18 a one-byte buffer for
//! when `malloc` fails. Flags at +0xc: 1 read, 2 write, 8 buffer from `malloc`, 0x10 end of
//! file, 0x20 error, 0x40 binary; at +0xd: 1 and 4 unbuffered (4 also: one byte per read),
//! 2 line-buffered, 0x10 the buffer holds unwritten data, 0x20 a device. The file number
//! indexes the handle table at `0x522254`; around each operation the runtime calls the lock and
//! unlock routines through the pointers at `0x4990d0` and `0x4990d4` (a bare `ret` in this
//! build). The open streams are a list at `0x52224c` (nodes: +0 next, +4 stream). Handle-level
//! `open`, `lseek`, `tell` and `close` are in [`super::io`]; the console of file 0 in
//! [`super::console`]; the format engine in [`super::printf`].

use crate::port::{Ctx, Mem, Regs, port};

use super::heap::{free, malloc};
use super::io::{close_os, errno_from_os, is_device, lseek, tell, temp_name};
use super::string::{memset, tolower};

/// Guest function pointers the runtime keeps in globals.
const LOCK: u32 = 0x0049_90d0;
const UNLOCK: u32 = 0x0049_90d4;
pub(crate) const CLOSE_HOOK: u32 = 0x0049_90dc;
/// Lock and unlock of the stream list.
const LIST_LOCK: u32 = 0x0049_90e0;
const LIST_UNLOCK: u32 = 0x0049_90e4;
/// Console hooks of handle reads and writes, and the test that a file is the console's: all
/// null in this build (no code stores them).
const CONSOLE_FIND: u32 = 0x0049_9328;
const CONSOLE_READ: u32 = 0x0049_9350;
const CONSOLE_WRITE: u32 = 0x0049_9354;
/// Pointer to the function returning the address of the runtime's per-thread error record.
pub(crate) const ERR_RECORD: u32 = 0x0049_90cc;
/// Default text/binary mode of `fopen` (0x200 means binary).
const DEFAULT_MODE: u32 = 0x0049_931d;
/// The open streams.
pub(crate) const STREAMS: u32 = 0x0052_224c;
/// The nodes of closed streams, kept for reuse.
const FREE_STREAMS: u32 = 0x0052_2248;
/// The handle table pointer, its initial size and the file flag table pointer.
const HANDLES: u32 = 0x0052_2254;
const MIN_HANDLES: u32 = 0x0049_9374;
const FD_FLAGS: u32 = 0x0049_93c8;

/// Guest routines called through `ctx.call`.
const SET_ERRNO: u32 = 0x0048_e788;
const TELL: u32 = 0x0048_efab;
const CLOSE: u32 = 0x0048_eb82;
const STRING_PUTC: u32 = 0x0048_cfa8;
const SOPEN: u32 = 0x0048_d00f;
/// Deletes the file named at EAX ([`super::io::remove`]).
const REMOVE: u32 = 0x0048_ebf1;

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
#[port(0x48c551, frame = 0x14, abi = "eax=mode:u32 -> eax", check = 0xcf6b_7b59, clobbers = "edi, eflags")]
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
    frame = 0x1c,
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
        alloc_buffer(ctx, f);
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
                let r = read_os(ctx, ctx.rd32(f + FILENO), dst, len);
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
            } else if fill_buffer(ctx, f) == 0 || ctx.failed().is_some() {
                // A failed guest call is fatal; only a difftest carries on to here.
                break;
            }
        }
    } else {
        let end = buf.wrapping_add(total);
        'text: loop {
            if ctx.rd32(f + CNT) == 0 && (fill_buffer(ctx, f) == 0 || ctx.failed().is_some()) {
                break;
            }
            let mut c = next_byte(ctx, f);
            if c == 0xd {
                if ctx.rd32(f + CNT) == 0 && (fill_buffer(ctx, f) == 0 || ctx.failed().is_some()) {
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
    frame = 0x20,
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
        alloc_buffer(ctx, f);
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
                k = write_os(ctx, fileno, src, len);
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
                    flush(ctx, f);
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
            fputc(ctx, c, f);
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
            flush(ctx, f);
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

/// Guest `0x48cda2`: `fseek(stream, offset, whence)` under the file's lock. A stream that has been
/// written (flags 6) flushes first (or, with nothing unwritten, drops its buffer; a relative
/// offset is then made absolute against the buffered bytes) and seeks the file; a read-only one
/// first tries to stay in its buffer ([`seek_in_buffer`]) and seeks the file only when that does
/// not do. Returns 0, or -1 (`errno` 9 for a `whence` above 2, and for a failed flush with a
/// negative offset from the start).
#[port(
    0x48cda2,
    abi = "eax=f:u32, edx=offset:u32, ebx=whence:u32 -> eax",
    check = 0xa981_1587,
    clobbers = "edx, ebx, eflags"
)]
pub fn fseek(ctx: &mut Ctx, f: u32, offset: u32, whence: u32) -> u32 {
    // Three saved registers.
    ctx.with_stack(0xc, |ctx, _| {
        lock(ctx, ctx.rd32(f + FILENO));
        // The end of every path: unlock and report.
        let done = |ctx: &mut Ctx, r: u32| {
            unlock(ctx, ctx.rd32(f + FILENO));
            r
        };
        // Seeks the file, then reports.
        let seek = |ctx: &mut Ctx, off: u32| {
            let r = lseek(ctx, ctx.rd32(f + FILENO), off, whence);
            done(ctx, if r == NONE { NONE } else { 0 })
        };
        let flags = ctx.rd8(f + FLAGS);
        if flags & 6 != 0 {
            let mut off = offset;
            if ctx.rd8(f + FLAGS2) & 0x10 != 0 {
                if flush(ctx, f) != 0 {
                    if whence == 0 && (offset as i32) < 0 {
                        set_errno(ctx, 9);
                    }
                    return done(ctx, NONE);
                }
            } else {
                if whence == 1 {
                    off = off.wrapping_sub(ctx.rd32(f + CNT));
                }
                let base = ctx.rd32(f + BASE);
                ctx.wr32(f + CNT, 0);
                ctx.wr32(f + PTR, base);
            }
            and8(ctx, f + FLAGS, 0xeb);
            return seek(ctx, off);
        }
        match whence {
            0 => {
                let pos = tell(ctx, ctx.rd32(f + FILENO));
                let n = offset.wrapping_sub(pos.wrapping_sub(ctx.rd32(f + CNT)));
                if seek_in_buffer(ctx, n, f) == 0 {
                    return done(ctx, 0);
                }
                seek(ctx, offset)
            }
            1 => {
                let cnt = ctx.rd32(f + CNT);
                if seek_in_buffer(ctx, offset, f) == 0 {
                    return done(ctx, 0);
                }
                seek(ctx, offset.wrapping_sub(cnt))
            }
            2 => {
                and8(ctx, f + FLAGS, 0xef);
                let base = ctx.rd32(f + BASE);
                ctx.wr32(f + PTR, base);
                ctx.wr32(f + CNT, 0);
                seek(ctx, offset)
            }
            _ => {
                set_errno(ctx, 9);
                done(ctx, NONE)
            }
        }
    })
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
            let c = getc(ctx, f);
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
#[port(0x48cf11, frame = 0x10, abi = "eax=s:u32 -> eax", check = 0x2586_2ff1, clobbers = "edi, eflags")]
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
#[port(
    0x48cfbb,
    frame = 0xc,
    abi = "stack0=buf:u32, stack1=fmt:u32 -> eax",
    pop = 0,
    check = 0xe197_a187,
    clobbers = "eflags"
)]
pub fn sprintf(ctx: &mut Ctx, buf: u32, fmt: u32) -> u32 {
    let args = ctx.sp().wrapping_add(0xc);
    // The frame (three saved registers), then the pushed argument pointer.
    let n = ctx.with_stack(0x10, |ctx, ap| {
        ctx.wr32(ap, args);
        super::printf::format(ctx, buf, fmt, ap, STRING_PUTC)
    });
    ctx.wr8(buf.wrapping_add(n), 0);
    n
}

/// Guest `0x48d377`: `close(fd)`: closes file `fd` under its lock ([`super::io::close_os`]),
/// then runs the close hook (which frees the file number); returns the close result.
#[port(0x48d377, frame = 0x8, abi = "eax=fd:u32 -> eax", check = 0xee54_c9f3, clobbers = "eflags")]
pub fn close(ctx: &mut Ctx, fd: u32) -> u32 {
    lock(ctx, fd);
    let r = call1(ctx, CLOSE, fd);
    unlock(ctx, fd);
    call_ptr(ctx, CLOSE_HOOK, fd);
    r
}

/// Guest `0x48ea06`: moves the stream record `f` from the list of open streams to the list of free
/// ones ([`FREE_STREAMS`]) and sets the two low flag bits of its record, when it is in the first
/// list.
#[port(0x48ea06, abi = "eax=f:u32", check = 0x1d83_672f, clobbers = "eax, eflags")]
pub fn release_stream(ctx: &mut Ctx, f: u32) {
    let mut link = STREAMS;
    loop {
        let node = ctx.rd32(link);
        if node == 0 {
            return;
        }
        if ctx.rd32(node + 4) == f {
            let flags = ctx.rd8(f + FLAGS) | 3;
            ctx.wr8(f + FLAGS, flags);
            let next = ctx.rd32(node);
            ctx.wr32(link, next);
            let head = ctx.rd32(FREE_STREAMS);
            ctx.wr32(FREE_STREAMS, node);
            ctx.wr32(node, head);
            return;
        }
        link = node;
    }
}

/// Guest `0x48c622`: opens the file `path` for the stream record `f`, which takes `flags` (mode
/// bits at +0xc; 2 write-capable, 0x40 binary, 0x80 append, 1 for a second access bit) and
/// whose mode character is `mode_char` (`r` reads, anything else creates). `share` is the share
/// mode for `sopen`. A failure frees the record ([`RELEASE_STREAM`]) and returns 0; else the file
/// number goes to +0x10, the buffer fields (+4, +8, +0x14) are cleared, an appending stream seeks
/// to the end, the stream is marked when a device, and `f` comes back.
#[port(
    0x48c622,
    frame = 0x4,
    abi = "eax=path:u32, edx=mode_char:u8, ebx=flags:u32, ecx=share:u32, stack0=f:u32 -> eax",
    check = 0x31a9_6cd6,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn open_stream(ctx: &mut Ctx, path: u32, mode_char: u8, flags: u32, share: u32, f: u32) -> u32 {
    let v = (ctx.rd32(f + FLAGS) & !3) | flags;
    ctx.wr32(f + FLAGS, v);
    let (mode, pmode) = if tolower(ctx, mode_char as u32) & 0xff == 0x72 {
        let mut m = if flags & 2 != 0 { 2 } else { 0 };
        m |= if flags & 0x40 != 0 { 0x200 } else { 0x100 };
        (m, 0)
    } else {
        let mut m = (flags & 1 != 0) as u32 + 0x21;
        m |= if flags & 0x80 != 0 { 0x10 } else { 0x40 };
        m |= if flags & 0x40 != 0 { 0x200 } else { 0x100 };
        (m, 0x180)
    };
    let fd = ctx.call(SOPEN, Regs::default(), &[path, mode, share, pmode]).eax;
    ctx.wr32(f + FILENO, fd);
    if ctx.rd32(f + FILENO) == NONE {
        release_stream(ctx, f);
        return 0;
    }
    ctx.wr32(f + CNT, 0);
    ctx.wr32(f + BASE, 0);
    ctx.wr32(f + BUFSIZE, 0);
    if flags & 0x80 != 0 {
        fseek(ctx, f, 0, 2);
    }
    mark_device(ctx, f);
    f
}

/// First and end of the table of static stream records (0x1a bytes each).
const STATIC_STREAMS: u32 = 0x0049_9114;
const STATIC_STREAMS_END: u32 = 0x0049_931c;

/// Guest `0x48e94e`: takes a stream record under the stream-list lock: from the free list
/// ([`FREE_STREAMS`]; its flags keep bits 0x4003 and gain 3), else the first static record whose
/// two low flag bits are clear (with a `malloc`ed 8-byte list node), else a `malloc`ed 0x22-byte
/// block (node and record, flags 0x4003). The record is zeroed (0x1a bytes), given its flags, and
/// its node put at the head of the open list ([`STREAMS`]). Returns the record, or 0 with `errno`
/// 5 when `malloc` fails.
#[port(0x48e94e, abi = "-> eax", check = 0xcd64_a93e, clobbers = "eflags")]
pub fn new_stream(ctx: &mut Ctx) -> u32 {
    // Five saved registers.
    ctx.with_stack(0x14, |ctx, _| {
        call_ptr(ctx, LIST_LOCK, 0);
        let node;
        let rec;
        let flags;
        let free = ctx.rd32(FREE_STREAMS);
        if free != 0 {
            node = free;
            rec = ctx.rd32(node + 4);
            flags = (ctx.rd32(rec + FLAGS) & 0x4003) | 3;
            let next = ctx.rd32(node);
            ctx.wr32(FREE_STREAMS, next);
        } else {
            let mut found = None;
            let mut r = STATIC_STREAMS;
            while r < STATIC_STREAMS_END {
                if ctx.rd8(r + FLAGS) & 3 == 0 {
                    found = Some(r);
                    break;
                }
                r += 0x1a;
            }
            let (n, r, fl) = match found {
                Some(r) => (malloc(ctx, 8), r, 3),
                None => {
                    let n = malloc(ctx, 0x22);
                    (n, n.wrapping_add(8), 0x4003)
                }
            };
            if n == 0 {
                set_errno(ctx, 5);
                call_ptr(ctx, LIST_UNLOCK, 5);
                return 0;
            }
            node = n;
            rec = r;
            flags = fl;
        }
        memset(ctx, rec, 0, 0x1a);
        ctx.wr32(rec + FLAGS, flags);
        ctx.wr32(node + 4, rec);
        let head = ctx.rd32(STREAMS);
        ctx.wr32(STREAMS, node);
        ctx.wr32(node, head);
        call_ptr(ctx, LIST_UNLOCK, rec);
        rec
    })
}

/// Guest `0x48c6e6`: the core of `fopen`: parses the mode string `mode` ([`fopen_mode`]; 0 when it
/// is not valid), takes a stream record (0 when there is none) and opens `path` on it
/// ([`open_stream`], with the first mode character and `share`). Returns the stream or 0.
#[port(
    0x48c6e6,
    abi = "eax=path:u32, edx=mode:u32, ebx=share:u32 -> eax",
    check = 0xecca_386d,
    clobbers = "edx, ebx, eflags"
)]
pub fn fopen_core(ctx: &mut Ctx, path: u32, mode: u32, share: u32) -> u32 {
    // Three saved registers and the return address of each call.
    ctx.with_stack(0xc, |ctx, _| {
        let flags = fopen_mode(ctx, mode);
        if flags == 0 {
            return 0;
        }
        let f = new_stream(ctx);
        if f == 0 {
            return 0;
        }
        let mode_char = ctx.rd8(mode);
        open_stream(ctx, path, mode_char, flags, share, f)
    })
}

/// Guest `0x48c71f`: [`fopen_core`] with the share argument 0.
#[port(0x48c71f, abi = "eax=path:u32, edx=mode:u32 -> eax", check = 0xd1d7_9ff6, clobbers = "edx, eflags")]
pub fn fopen_plain(ctx: &mut Ctx, path: u32, mode: u32) -> u32 {
    // The saved register and the return address of the call.
    ctx.with_stack(4, |ctx, _| fopen_core(ctx, path, mode, 0))
}

/// Guest `0x48c84a`: closes the stream `f` ([`close_stream`], `close` as given) and then moves
/// its record to the free list ([`release_stream`]). Returns the result of the close.
#[port(0x48c84a, abi = "eax=f:u32, edx=close:u32 -> eax", check = 0x3a15_9984, clobbers = "edx, eflags")]
pub fn close_and_release(ctx: &mut Ctx, f: u32, close: u32) -> u32 {
    // The saved register and the return address of each call.
    let r = ctx.with_stack(4, |ctx, _| close_stream(ctx, f, close));
    ctx.with_stack(4, |ctx, _| release_stream(ctx, f));
    r
}

/// Guest `0x48c80b`: closes the stream `f` ([`close_and_release`] with the file closed) when it
/// is in the open list ([`STREAMS`]), under the list lock. Returns the close result, or -1 when
/// `f` is not an open stream.
#[port(0x48c80b, abi = "eax=f:u32 -> eax", check = 0x47d4_b6d0, clobbers = "eflags")]
pub fn fclose(ctx: &mut Ctx, f: u32) -> u32 {
    // Two saved registers.
    ctx.with_stack(8, |ctx, _| {
        call_ptr(ctx, LIST_LOCK, f);
        let mut node = ctx.rd32(STREAMS);
        while node != 0 && ctx.rd32(node + 4) != f {
            node = ctx.rd32(node);
        }
        call_ptr(ctx, LIST_UNLOCK, node);
        if node == 0 {
            return NONE;
        }
        close_and_release(ctx, f, 1)
    })
}

/// Guest `0x48c8d0`: closes the stream `f` (-1 when it has no flags): flushes unwritten data,
/// puts the file position where the stream's view of it is, closes the file when `close` is
/// non-zero, frees a `malloc` buffer and deletes a temporary file (the name built from the byte
/// at +0x19). Returns the flush result or-ed with the close result.
#[port(0x48c8d0, abi = "eax=f:u32, edx=close:u32 -> eax", check = 0xbbcb_d24a, clobbers = "edx, eflags")]
pub fn close_stream(ctx: &mut Ctx, f: u32, close: u32) -> u32 {
    // Five saved registers and the 0x10-byte name buffer.
    ctx.with_stack(0x24, |ctx, name| {
        if ctx.rd32(f + FLAGS) == 0 {
            return NONE;
        }
        let mut r = 0;
        if ctx.rd8(f + FLAGS2) & 0x10 != 0 {
            r = flush(ctx, f);
        }
        lock(ctx, ctx.rd32(f + FILENO));
        let pos = ftell(ctx, f);
        if pos != NONE {
            lseek(ctx, ctx.rd32(f + FILENO), pos, 0);
        }
        if close != 0 {
            r |= close_os(ctx, ctx.rd32(f + FILENO));
        }
        if ctx.rd8(f + FLAGS) & 8 != 0 {
            free(ctx, ctx.rd32(f + BASE));
            ctx.wr32(f + BASE, 0);
        }
        if ctx.rd8(f + FLAGS2) & 8 != 0 {
            temp_name(ctx, name, ctx.rd8(f + 0x19) as u32);
            call1(ctx, REMOVE, name);
        }
        unlock(ctx, ctx.rd32(f + FILENO));
        call_ptr(ctx, CLOSE_HOOK, ctx.rd32(f + FILENO));
        r
    })
}

/// Guest `0x48ea5d`: marks stream `f` as a device when its file is one (unless already
/// marked); a device stream with no buffering mode becomes line-buffered.
#[port(0x48ea5d, frame = 0xc, abi = "eax=f:u32", check = 0x8274_5d0f, clobbers = "eax, eflags")]
pub fn mark_device(ctx: &mut Ctx, f: u32) {
    if ctx.rd8(f + FLAGS2) & 0x20 != 0 {
        return;
    }
    if is_device(ctx, ctx.rd32(f + FILENO)) != 0 {
        let b = ctx.rd8(f + FLAGS2) | 0x20;
        ctx.wr8(f + FLAGS2, b);
        if b & 7 == 0 {
            ctx.wr8(f + FLAGS2, b | 2);
        }
    }
}

/// Guest `0x48ebf6`: gives stream `f` its buffer: the size defaults to 0x86 bytes when
/// line-buffered, 1 when unbuffered, else 0x1000; `malloc` failing leaves it unbuffered on its
/// own one-byte buffer. Empties the buffer.
#[port(0x48ebf6, frame = 0x8, abi = "eax=f:u32", check = 0x471f_8f94, clobbers = "eax, eflags")]
pub fn alloc_buffer(ctx: &mut Ctx, f: u32) {
    mark_device(ctx, f);
    if ctx.rd32(f + BUFSIZE) == 0 {
        let b = ctx.rd8(f + FLAGS2);
        let size = if b & 2 != 0 {
            0x86
        } else if b & 4 != 0 {
            1
        } else {
            0x1000
        };
        ctx.wr32(f + BUFSIZE, size);
    }
    let p = malloc(ctx, ctx.rd32(f + BUFSIZE));
    ctx.wr32(f + BASE, p);
    if p == 0 {
        let b = ctx.rd8(f + FLAGS2) & 0xf8;
        ctx.wr32(f + BUFSIZE, 1);
        ctx.wr8(f + FLAGS2, b);
        ctx.wr32(f + BASE, f + 0x18);
        ctx.wr8(f + FLAGS2, b | 4);
    } else {
        or8(ctx, f + FLAGS, 8);
    }
    let base = ctx.rd32(f + BASE);
    ctx.wr32(f + CNT, 0);
    ctx.wr32(f + PTR, base);
}

/// The OS handle of file number `fd`.
fn os_handle(ctx: &Ctx, fd: u32) -> u32 {
    ctx.rd32(ctx.rd32(HANDLES).wrapping_add(fd.wrapping_mul(4)))
}

/// Guest `0x48ec6d`: `read(fd, buf, n)` on the OS handle (`ReadFile`), under the file's lock:
/// the bytes read, or -1 with `errno` from the OS error. A console hook, when set and claiming
/// the file, reads instead.
#[port(
    0x48ec6d,
    frame = 0xc,
    abi = "eax=fd:u32, edx=buf:u32, ebx=n:u32 -> eax",
    check = 0xfc8d_0c19,
    clobbers = "edx, eflags"
)]
pub fn read_os(ctx: &mut Ctx, fd: u32, buf: u32, n: u32) -> u32 {
    lock(ctx, fd);
    let hook = ctx.rd32(CONSOLE_READ);
    if hook != 0 {
        let find = ctx.rd32(CONSOLE_FIND);
        let c = ctx.call(find, Regs { eax: fd, edx: buf, ebx: n, esi: fd, ..Regs::default() }, &[]).eax;
        if c != 0 {
            return ctx.call(hook, Regs { eax: c, edx: buf, ebx: n, esi: fd, ..Regs::default() }, &[]).eax;
        }
    }
    let h = os_handle(ctx, fd);
    let (r, data) = ctx.host().win32.read_file(h, n);
    if r == 0 {
        unlock(ctx, fd);
        return errno_from_os(ctx);
    }
    ctx.host_wr_bytes(buf, &data);
    unlock(ctx, fd);
    data.len() as u32
}

/// Guest `0x48eda2`: refills the buffer of stream `f` (allocating it first if needed): one
/// byte when unbuffered, else a buffer's worth; the console of file 0 when it is an unbuffered
/// device. Reading a device stream first flushes every device stream with unwritten data.
/// Returns the bytes now buffered; 0 sets the end-of-file flag, an error the error flag.
#[port(0x48eda2, frame = 0x10, abi = "eax=f:u32 -> eax", check = 0xa287_0cb4, clobbers = "eflags")]
pub fn fill_buffer(ctx: &mut Ctx, f: u32) -> u32 {
    if ctx.rd32(f + BASE) == 0 {
        alloc_buffer(ctx, f);
    }
    let b = ctx.rd8(f + FLAGS2);
    if b & 0x20 != 0 && b & 6 != 0 {
        flush_all(ctx, 0x2000);
    }
    let base = ctx.rd32(f + BASE);
    ctx.wr32(f + PTR, base);
    let low = ctx.rd8(f + FLAGS) & 0xfb;
    let flags = ctx.rd32(f + FLAGS);
    ctx.wr8(f + FLAGS, low);
    if flags & 0x2400 == 0x2400 && ctx.rd32(f + FILENO) == 0 {
        ctx.wr32(f + CNT, 0);
        let c = super::console::getche(ctx);
        if c != NONE {
            let p = ctx.rd32(f + PTR);
            ctx.wr8(p, c as u8);
            ctx.wr32(f + CNT, 1);
        }
    } else {
        let n = if ctx.rd8(f + FLAGS2) & 4 != 0 { 1 } else { ctx.rd32(f + BUFSIZE) };
        let r = read_os(ctx, ctx.rd32(f + FILENO), ctx.rd32(f + PTR), n);
        ctx.wr32(f + CNT, r);
    }
    let cnt = ctx.rd32(f + CNT) as i32;
    if cnt == 0 {
        or8(ctx, f + FLAGS, 0x10);
    } else if cnt < 0 {
        ctx.wr32(f + CNT, 0);
        or8(ctx, f + FLAGS, 0x20);
    }
    ctx.rd32(f + CNT)
}

/// Guest `0x4936f9`: the standard stream `n` (0 input, 1 output, 2 error, 3 auxiliary), null for
/// another number.
#[port(0x4936f9, abi = "eax=n:u32 -> eax", check = 0x0b66_dc64, clobbers = "eflags")]
pub fn standard_stream(_ctx: &mut Ctx, n: u32) -> u32 {
    if n > 3 { 0 } else { STATIC_STREAMS + n * 0x1a }
}

/// Guest `0x493718`: `fputs(text, f)`, without the newline. An unbuffered stream (flag 4 at
/// +0xd) is line-buffered meanwhile, and flushed at the end. Returns the length, or -1.
#[port(0x493718, frame = 0x14, abi = "eax=text:u32, edx=f:u32 -> eax", check = 0x889f_56b6, clobbers = "edx, eflags")]
pub fn fputs(ctx: &mut Ctx, text: u32, f: u32) -> u32 {
    let fd = ctx.rd32(f + FILENO);
    lock(ctx, fd);
    if ctx.rd32(f + BASE) == 0 {
        alloc_buffer(ctx, f);
    }
    let unbuffered = ctx.rd8(f + FLAGS2) & 4 != 0;
    let rebuffer = |ctx: &mut Ctx, mode: u8| {
        let v = ctx.rd8(f + FLAGS2) & 0xf9 | mode;
        ctx.wr8(f + FLAGS2, v);
    };
    if unbuffered {
        rebuffer(ctx, 2);
    }
    let mut end = text;
    let mut r = 0;
    loop {
        let c = ctx.rd8(end);
        if c == 0 {
            break;
        }
        end = end.wrapping_add(1);
        if fputc(ctx, c.into(), f) == NONE {
            r = NONE;
            break;
        }
    }
    if unbuffered {
        rebuffer(ctx, 4);
        if r == 0 {
            r = flush(ctx, f);
        }
    }
    if r == 0 {
        r = end.wrapping_sub(text);
    }
    let fd = ctx.rd32(f + FILENO);
    unlock(ctx, fd);
    r
}

/// Guest `0x491298`: flushes every open stream whose flags meet `mask` and that holds
/// unwritten data, under the stream-list lock. Returns the number of streams that met `mask`.
#[port(0x491298, frame = 0xc, abi = "eax=mask:u32 -> eax", check = 0xc8a9_5e41, clobbers = "eflags")]
pub fn flush_all(ctx: &mut Ctx, mask: u32) -> u32 {
    call_ptr(ctx, LIST_LOCK, mask);
    let mut node = ctx.rd32(STREAMS);
    let mut n = 0u32;
    while node != 0 {
        let f = ctx.rd32(node + 4);
        if ctx.rd32(f + FLAGS) & mask != 0 {
            n = n.wrapping_add(1);
            if ctx.rd8(f + FLAGS2) & 0x10 != 0 {
                flush(ctx, f);
            }
        }
        node = ctx.rd32(node);
    }
    call_ptr(ctx, LIST_UNLOCK, mask);
    n
}

/// Guest `0x48ea98`: `fflush` of stream `f` under its lock: writes the buffered data (setting
/// `errno` 0xc when the OS writes nothing), or, for a read stream, moves the file position back
/// over what is still buffered (not for a device). Empties the buffer. Returns 0, or -1 with
/// the error flag set.
#[port(0x48ea98, frame = 0x18, abi = "eax=f:u32 -> eax", check = 0x3b9a_1933, clobbers = "eflags")]
pub fn flush(ctx: &mut Ctx, f: u32) -> u32 {
    lock(ctx, ctx.rd32(f + FILENO));
    let b = ctx.rd8(f + FLAGS2);
    let mut ret = 0u32;
    if b & 0x10 != 0 {
        ctx.wr8(f + FLAGS2, b & 0xef);
        if ctx.rd8(f + FLAGS) & 2 != 0 && ctx.rd32(f + BASE) != 0 {
            let mut p = ctx.rd32(f + BASE);
            let mut left = ctx.rd32(f + CNT);
            while left != 0 && ret == 0 {
                let k = write_os(ctx, ctx.rd32(f + FILENO), p, left);
                if k == NONE {
                    or8(ctx, f + FLAGS, 0x20);
                    ret = k;
                } else if k == 0 {
                    set_errno(ctx, 0xc);
                    or8(ctx, f + FLAGS, 0x20);
                    ret = NONE;
                }
                p = p.wrapping_add(k);
                left = left.wrapping_sub(k);
            }
        }
    } else if ctx.rd32(f + BASE) != 0 {
        and8(ctx, f + FLAGS, 0xef);
        if ctx.rd8(f + FLAGS2) & 0x20 == 0 {
            let cnt = ctx.rd32(f + CNT);
            if cnt != 0 && lseek(ctx, ctx.rd32(f + FILENO), cnt.wrapping_neg(), 1) == NONE {
                or8(ctx, f + FLAGS, 0x20);
                ret = NONE;
            }
        }
    }
    let base = ctx.rd32(f + BASE);
    ctx.wr32(f + PTR, base);
    ctx.wr32(f + CNT, 0);
    unlock(ctx, ctx.rd32(f + FILENO));
    ret
}

/// Guest `0x48fd95`: the flags of file `fd` (0 past the initial table size). The first time
/// one of the standard files 0..=3 is asked about, it is checked for being a device (0x2000).
#[port(0x48fd95, abi = "eax=fd:u32 -> eax", check = 0x4458_3fbe, clobbers = "eflags")]
pub fn fd_flags(ctx: &mut Ctx, fd: u32) -> u32 {
    if fd >= ctx.rd32(MIN_HANDLES) {
        return 0;
    }
    if (fd as i32) <= 3 {
        let at = ctx.rd32(FD_FLAGS).wrapping_add(fd.wrapping_mul(4)).wrapping_add(1);
        let b = ctx.rd8(at);
        if b & 0x40 == 0 {
            ctx.wr8(at, b | 0x40);
            if is_device(ctx, fd) != 0 {
                let at = ctx.rd32(FD_FLAGS).wrapping_add(fd.wrapping_mul(4)).wrapping_add(1);
                or8(ctx, at, 0x20);
            }
        }
    }
    ctx.rd32(ctx.rd32(FD_FLAGS).wrapping_add(fd.wrapping_mul(4)))
}

/// Guest `0x48ee4e`: `write(fd, buf, n)` on the OS handle (`WriteFile`; an append file seeks
/// to its end first), under the file's lock: the bytes written (`errno` 0xc when fewer than
/// `n`), or -1 with `errno` from the OS error. A console hook, when set and claiming the file,
/// writes instead.
#[port(
    0x48ee4e,
    frame = 0x14,
    abi = "eax=fd:u32, edx=buf:u32, ebx=n:u32 -> eax",
    check = 0x1381_7c7e,
    clobbers = "edx, eflags"
)]
pub fn write_os(ctx: &mut Ctx, fd: u32, buf: u32, n: u32) -> u32 {
    let h = os_handle(ctx, fd);
    lock(ctx, fd);
    if fd_flags(ctx, fd) & 0x80 != 0 && ctx.host().win32.set_file_pointer(h, 0, 2) == NONE {
        unlock(ctx, fd);
        return errno_from_os(ctx);
    }
    let hook = ctx.rd32(CONSOLE_WRITE);
    if hook != 0 {
        let find = ctx.rd32(CONSOLE_FIND);
        let c =
            ctx.call(find, Regs { eax: fd, edx: buf, ebx: n, esi: fd, edi: buf, ebp: h, ..Regs::default() }, &[]).eax;
        if c != 0 {
            let regs = Regs { eax: c, edx: buf, ebx: n, esi: fd, edi: buf, ebp: h, ..Regs::default() };
            return ctx.call(hook, regs, &[]).eax;
        }
    }
    let data = ctx.host_bytes(buf, n);
    let (r, written) = ctx.host().win32.write_file(h, &data);
    if r == 0 {
        unlock(ctx, fd);
        return errno_from_os(ctx);
    }
    if written != n {
        set_errno(ctx, 0xc);
    }
    unlock(ctx, fd);
    written
}

/// Guest `0x48eee8`: `fputc(c, f)` under the stream's lock: buffers the byte (a newline in text
/// mode as CR LF) and flushes when the buffer is full, or after every byte when unbuffered and
/// after a newline when line-buffered. Returns the byte, or -1 (not a write stream: `errno` 4
/// and the error flag; a failed flush).
#[port(0x48eee8, abi = "eax=c:u32, edx=f:u32 -> eax", check = 0xe6a4_67de, clobbers = "eflags")]
pub fn fputc(ctx: &mut Ctx, c: u32, f: u32) -> u32 {
    lock(ctx, ctx.rd32(f + FILENO));
    if ctx.rd8(f + FLAGS) & 2 == 0 {
        set_errno(ctx, 4);
        or8(ctx, f + FLAGS, 0x20);
        unlock(ctx, ctx.rd32(f + FILENO));
        return NONE;
    }
    if ctx.rd32(f + BASE) == 0 {
        alloc_buffer(ctx, f);
    }
    let mut flush_when = 0x400;
    if c == 0xa {
        flush_when = 0x600;
        if ctx.rd8(f + FLAGS) & 0x40 == 0 && put_byte(ctx, f, 0xd) == ctx.rd32(f + BUFSIZE) && flush(ctx, f) != 0 {
            unlock(ctx, ctx.rd32(f + FILENO));
            return NONE;
        }
    }
    let cnt = put_byte(ctx, f, c as u8);
    let flags = ctx.rd32(f + FLAGS);
    if (flush_when & flags != 0 || cnt == ctx.rd32(f + BUFSIZE)) && flush(ctx, f) != 0 {
        unlock(ctx, ctx.rd32(f + FILENO));
        return NONE;
    }
    unlock(ctx, ctx.rd32(f + FILENO));
    c & 0xff
}

/// Stores `b` at the stream's pointer, marks the buffer dirty and counts it; the new count.
fn put_byte(ctx: &mut Ctx, f: u32, b: u8) -> u32 {
    or8(ctx, f + FLAGS2, 0x10);
    let p = ctx.rd32(f + PTR);
    ctx.wr8(p, b);
    let p = ctx.rd32(f + PTR).wrapping_add(1);
    let cnt = ctx.rd32(f + CNT).wrapping_add(1);
    ctx.wr32(f + PTR, p);
    ctx.wr32(f + CNT, cnt);
    cnt
}

/// The next byte of stream `f`, refilling the buffer when it is empty (-1 at its end).
fn take_byte(ctx: &mut Ctx, f: u32) -> u32 {
    let cnt = ctx.rd32(f + CNT).wrapping_sub(1);
    ctx.wr32(f + CNT, cnt);
    if (cnt as i32) < 0 {
        return refill(ctx, f);
    }
    let p = ctx.rd32(f + PTR);
    let b = ctx.rd8(p);
    ctx.wr32(f + PTR, p.wrapping_add(1));
    u32::from(b)
}

/// Guest `0x48ecd5`: `fgetc(f)` under the stream's lock. In text mode a CR is dropped and ^Z
/// is the end of the file. Returns the byte, or -1 (end of file; not a read stream: `errno` 4
/// and the error flag).
#[port(0x48ecd5, frame = 0x10, abi = "eax=f:u32 -> eax", check = 0x2586_2ff1, clobbers = "eflags")]
pub fn getc(ctx: &mut Ctx, f: u32) -> u32 {
    lock(ctx, ctx.rd32(f + FILENO));
    let mut c = if ctx.rd8(f + FLAGS) & 1 == 0 {
        set_errno(ctx, 4);
        or8(ctx, f + FLAGS, 0x20);
        NONE
    } else {
        take_byte(ctx, f)
    };
    if ctx.rd8(f + FLAGS) & 0x40 == 0 {
        if c == 0xd {
            c = take_byte(ctx, f);
        }
        if c == 0x1a {
            or8(ctx, f + FLAGS, 0x10);
            c = NONE;
        }
    }
    unlock(ctx, ctx.rd32(f + FILENO));
    c
}

/// Guest `0x48ed73`: refills the buffer of stream `f` ([`fill_buffer`]) and takes its first
/// byte; -1 when nothing could be read.
#[port(0x48ed73, frame = 0xc, abi = "eax=f:u32 -> eax", check = 0x9797_77af, clobbers = "eflags")]
pub fn refill(ctx: &mut Ctx, f: u32) -> u32 {
    if fill_buffer(ctx, f) == 0 {
        return NONE;
    }
    let cnt = ctx.rd32(f + CNT).wrapping_sub(1);
    let p = ctx.rd32(f + PTR).wrapping_add(1);
    ctx.wr32(f + CNT, cnt);
    ctx.wr32(f + PTR, p);
    u32::from(ctx.rd8(p.wrapping_sub(1)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::crt::heap::{LOCK as HEAP_LOCK, UNLOCK as HEAP_UNLOCK};
    use crate::crt::io::{ALLOC_FD_FN, ERRNO_OF_OS, NHANDLES, TABLE_LOCK, TABLE_UNLOCK};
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

    /// The runtime state the stream routines need: lock routines (the bare `ret`), the error
    /// record, a handle table and a file flag table.
    pub(crate) fn runtime(ctx: &mut Ctx) {
        for p in [LOCK, UNLOCK, LIST_LOCK, LIST_UNLOCK, TABLE_LOCK, TABLE_UNLOCK] {
            ctx.wr32(p, 0x0048_e7cc);
        }
        ctx.wr32(ERR_RECORD, 0x0048_e7c7);
        ctx.wr32(ALLOC_FD_FN, 0x0048_e7cd);
        ctx.wr8(ERRNO_OF_OS + 2, 1);
        ctx.wr8(ERRNO_OF_OS + 0x13, 0xff);
        ctx.wr32(0x0052_2244, 0x56_0000);
        ctx.wr32(HANDLES, 0x55_0000);
        ctx.wr32(NHANDLES, 20);
        ctx.wr32(FD_FLAGS, 0x55_1000);
        ctx.wr32(MIN_HANDLES, 20);
    }

    /// A host file named after the test holding `data`, as file number `fd` (its handle in the
    /// table); the file's path.
    fn host_file(ctx: &mut Ctx, tag: &str, fd: u32, data: &[u8]) -> std::path::PathBuf {
        let name = format!("rl-stdio-{tag}-{}.tmp", std::process::id());
        let path = std::env::temp_dir().join(&name);
        std::fs::write(&path, data).unwrap();
        let h = ctx.host().win32.create_file(&name, 0xc000_0000, 0, 3, 0x80);
        assert_ne!(h, rl_host::win32::INVALID);
        ctx.wr32(0x55_0000 + fd * 4, h);
        path
    }

    /// A stream at `F` on file `fd` with the given flags, an empty `size`-byte buffer at `BUF`.
    fn stream(ctx: &mut Ctx, flags: u8, flags2: u8, fd: u32, size: u32) {
        ctx.wr32(F + PTR, BUF);
        ctx.wr32(F + CNT, 0);
        ctx.wr32(F + BASE, BUF);
        ctx.wr8(F + FLAGS, flags);
        ctx.wr8(F + FLAGS2, flags2 | 0x20);
        ctx.wr32(F + FILENO, fd);
        ctx.wr32(F + BUFSIZE, size);
    }

    #[test]
    fn fread_binary_and_text() {
        let mut b = backend();
        let mut ctx = b.ctx();
        runtime(&mut ctx);
        let path = host_file(&mut ctx, "read", 3, b"abcdefghij\r\nk\x1az");
        // Not open for reading: errno 4 and the error flag.
        stream(&mut ctx, 0, 0, 3, 4);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 4, F), 0);
        assert_eq!((ctx.rd8(F + FLAGS), ctx.rd32(0x56_0004)), (0x20, 4));
        stream(&mut ctx, 0x41, 0, 3, 4);
        assert_eq!(fread(&mut ctx, 0x54_2000, 0, 4, F), 0);
        // Binary: 3 bytes through the 4-byte buffer, then 5 straight from the file.
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 3, F), 3);
        assert_eq!(ctx.rd32(F + CNT), 1);
        assert_eq!(fread(&mut ctx, 0x54_2003, 1, 5, F), 5);
        let mut got = [0u8; 8];
        ctx.rd_bytes(0x54_2000, &mut got);
        assert_eq!(&got, b"abcdefgh");
        // Text: CR LF becomes LF, ^Z ends the file.
        ctx.wr8(F + FLAGS, 1);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 9, F), 4);
        ctx.rd_bytes(0x54_2000, &mut got[..4]);
        assert_eq!(&got[..4], b"ij\nk");
        assert_eq!(ctx.rd8(F + FLAGS) & 0x10, 0x10);
        // At the end of the file: the end flag, nothing read.
        stream(&mut ctx, 0x41, 0, 3, 4);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 8, F), 0);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x10, 0x10);
        // An unknown handle: the read fails (errno from the OS error), the error flag is set.
        ctx.wr32(0x55_0000 + 4 * 4, 0x7777);
        stream(&mut ctx, 0x41, 0, 4, 4);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 8, F), 0);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x20, 0x20);
        stream(&mut ctx, 0x41, 0, 4, 4);
        assert_eq!(fread(&mut ctx, 0x54_2000, 1, 2, F), 0);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x20, 0x20);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn fwrite_fputc_and_flush() {
        let mut b = backend();
        let mut ctx = b.ctx();
        runtime(&mut ctx);
        let path = host_file(&mut ctx, "write", 3, b"");
        put(&mut ctx, 0x54_3000, b"hello world");
        stream(&mut ctx, 0, 0, 3, 4);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 5, F), 0);
        // Binary: 3 bytes into the buffer, then a write through, then a full buffer flushed.
        stream(&mut ctx, 0x42, 0, 3, 4);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 0, 5, F), 0);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 3, F), 3);
        assert_eq!(ctx.rd32(F + CNT), 3);
        assert_eq!(fwrite(&mut ctx, 0x54_3003, 1, 1, F), 1);
        assert_eq!(ctx.rd32(F + CNT), 0);
        assert_eq!(fwrite(&mut ctx, 0x54_3004, 1, 7, F), 7);
        assert_eq!(flush(&mut ctx, F), 0);
        // Text and unbuffered: newline as CR LF, every byte written.
        stream(&mut ctx, 0x02, 4, 3, 1);
        put(&mut ctx, 0x54_3100, b"a\nb");
        assert_eq!(fwrite(&mut ctx, 0x54_3100, 1, 3, F), 3);
        assert_eq!(fputc(&mut ctx, 0x10a, F), 0xa);
        assert_eq!(std::fs::read(&path).unwrap(), b"hello worlda\r\nb\n");
        // Not a write stream; a stream with nothing to flush; a read stream gives back its buffer.
        ctx.wr8(F + FLAGS, 1);
        assert_eq!(fputc(&mut ctx, b'x' as u32, F), NONE);
        assert_eq!(flush(&mut ctx, F), 0);
        stream(&mut ctx, 0x01, 0, 3, 4);
        ctx.wr8(F + FLAGS2, 0);
        ctx.wr32(F + CNT, 2);
        assert_eq!(flush(&mut ctx, F), 0);
        let h = ctx.rd32(0x55_0000 + 12);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 1), 14);
        // Writing to an unknown handle writes nothing: errno 0xc, the error flag.
        ctx.wr32(0x55_0000 + 4 * 4, 0x7777);
        stream(&mut ctx, 0x42, 0, 4, 4);
        assert_eq!(fwrite(&mut ctx, 0x54_3000, 1, 8, F), 0);
        assert_eq!((ctx.rd8(F + FLAGS) & 0x20, ctx.rd32(0x56_0004)), (0x20, 0xc));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn fgets_getc_and_buffers() {
        let mut b = backend();
        let mut ctx = b.ctx();
        runtime(&mut ctx);
        let path = host_file(&mut ctx, "gets", 3, b"one\r\ntwo\nlast");
        stream(&mut ctx, 0x01, 0, 3, 4);
        assert_eq!(fgets(&mut ctx, 0x54_4000, 16, F), 0x54_4000);
        assert_eq!(ctx.host_cstr(0x54_4000), "one\n");
        assert_eq!(fgets(&mut ctx, 0x54_4000, 3, F), 0x54_4000);
        assert_eq!(ctx.host_cstr(0x54_4000), "tw");
        assert_eq!(fgets(&mut ctx, 0x54_4000, 16, F), 0x54_4000);
        assert_eq!(fgets(&mut ctx, 0x54_4000, 16, F), 0x54_4000);
        assert_eq!(ctx.host_cstr(0x54_4000), "last");
        assert_eq!(fgets(&mut ctx, 0x54_4000, 16, F), 0);
        // getc on a stream not open for reading.
        ctx.wr8(F + FLAGS, 0);
        assert_eq!(getc(&mut ctx, F), NONE);
        // Device flags of the standard files, checked once.
        ctx.wr32(0x55_1000 + 4, 0x80);
        assert_eq!(fd_flags(&mut ctx, 1), 0x2000 | 0x4000 | 0x80);
        assert_eq!(fd_flags(&mut ctx, 1), 0x2000 | 0x4000 | 0x80);
        assert_eq!(fd_flags(&mut ctx, 30), 0);
        // The buffer of a new device stream (made line-buffered): `malloc` has no heap here, so
        // the stream falls back to its own byte, unbuffered.
        ctx.wr32(0x0049_90e8, 0x0048_e7cc);
        ctx.wr32(0x0049_90f0, 0x0048_e7cc);
        stream(&mut ctx, 0x01, 0, 3, 0);
        ctx.wr8(F + FLAGS2, 0);
        ctx.wr32(F + BASE, 0);
        alloc_buffer(&mut ctx, F);
        assert_eq!((ctx.rd8(F + FLAGS2), ctx.rd32(F + BUFSIZE)), (0x24, 1));
        assert_eq!((ctx.rd32(F + PTR), ctx.rd32(F + BASE)), (F + 0x18, F + 0x18));
        // Flushing every stream on the list that has unwritten data.
        ctx.wr32(STREAMS, 0x54_6000);
        ctx.wr32(0x54_6000, 0);
        ctx.wr32(0x54_6004, F);
        ctx.wr8(F + FLAGS2, 0x30);
        assert_eq!(flush_all(&mut ctx, 0x2000), 1);
        assert_eq!(flush_all(&mut ctx, 0x8000), 0);
        let _ = std::fs::remove_file(path);
    }

    /// `sprintf(fmt, args)` through the engine and the string put routine.
    fn sprintf_str(ctx: &mut Ctx, fmt: &str, args: &[u32]) -> String {
        let (out, f, ap, argv) = (0x54_7000, 0x54_7400, 0x54_7800, 0x54_7804);
        let mut z = fmt.as_bytes().to_vec();
        z.push(0);
        ctx.wr_bytes(f, &z);
        for (i, a) in args.iter().enumerate() {
            ctx.wr32(argv + 4 * i as u32, *a);
        }
        ctx.wr32(ap, argv);
        let n = super::super::printf::format(ctx, out, f, ap, STRING_PUTC);
        ctx.wr8(out + n, 0);
        ctx.host_cstr(out)
    }

    #[test]
    fn sprintf_conversions() {
        let mut b = backend();
        let mut ctx = b.ctx();
        ctx.wr_bytes(0x0048_c31c, b"0123456789abcdefghijklmnopqrstuvwxyz");
        ctx.wr_bytes(0x0049_12f5, b"0123456789abcdefghijklmnopqrstuvwxyz");
        ctx.wr_bytes(0x54_7c00, b"abc\0");
        ctx.wr_bytes(0x54_7c10, b"\x03xyz");
        ctx.wr_bytes(0x54_7c20, b"a\0b\0\0\0");
        ctx.wr_bytes(0x54_7c30, b"\x02\0x\0y\0");
        let neg = |v: i32| v as u32;
        let cases: &[(&str, &[u32], &str)] = &[
            ("plain %% text", &[], "plain % text"),
            ("%d|%5d|%-5d|%05d", &[42, 42, 42, neg(-42)], "42|   42|42   |-0042"),
            ("%+d % d %i %.3d %.0d|", &[5, 5, neg(-7), 7, 0], "+5  5 -7 007 |"),
            ("%u %x %#X %08lx %o %#o", &[neg(-1), 255, 255, 255, 8, 8], "4294967295 ff 0XFF 000000ff 10 010"),
            ("%hd %hu %ld", &[0x1_ffff, 0x1_ffff, neg(-3)], "-1 65535 -3"),
            ("%s|%5s|%-5s|%.2s|%s", &[0x54_7c00, 0x54_7c00, 0x54_7c00, 0x54_7c00, 0], "abc|  abc|abc  |ab|"),
            ("%S|%3c|%c", &[0x54_7c10, b'x' as u32, b'y' as u32], "xyz|  x|y"),
            ("%*d|%*d|%.*d", &[4, 1, neg(-4), 2, 3, 9], "   1|2   |009"),
            ("%p %P", &[0xabcd, 0xabcd], "0000abcd 0000ABCD"),
            ("%ls|%.1ls|%lS", &[0x54_7c20, 0x54_7c20, 0x54_7c30], "ab|a|xy"),
            (
                "%hf %.0hf %.0hf %.1hf %.2hf",
                &[0x1_8000, 0x1_8000, 0x9_8000, 0x63_fc00, neg(-0x1_4000)],
                "1.5000 2 10 100.0 -1.25",
            ),
            ("%5q|%#x|%-3%|", &[0], "q|0|%|"),
            ("trailing %", &[], "trailing "),
        ];
        for (fmt, args, want) in cases {
            assert_eq!(sprintf_str(&mut ctx, fmt, args), *want, "{fmt}");
        }
        // %n stores the count so far (a word with h).
        ctx.wr32(0x54_7d00, 0xffff_ffff);
        assert_eq!(sprintf_str(&mut ctx, "ab%hncd%n", &[0x54_7d00, 0x54_7d04]), "abcd");
        assert_eq!((ctx.rd32(0x54_7d00), ctx.rd32(0x54_7d04)), (0xffff_0002, 4));
    }

    #[test]
    fn fread_large_buffers_allocations_and_text_edges() {
        let mut b = backend();
        let mut ctx = b.ctx();
        runtime(&mut ctx);
        crate::crt::heap::tests::enable(&mut ctx);
        let data: Vec<u8> = (0..0x300).map(|i| i as u8).collect();
        let path = host_file(&mut ctx, "big", 3, &data);
        // Binary with a small buffer and more than 512 bytes wanted: reads 512 at a time.
        stream(&mut ctx, 0x41, 0, 3, 4);
        let out = 0x54_2000;
        assert_eq!(fread(&mut ctx, out, 1, 0x300, F), 0x300);
        assert_eq!(ctx.rd8(out), 0);
        assert_eq!(ctx.rd8(out + 0x22), 0x22);
        // A stream without a buffer allocates one first.
        let h = ctx.rd32(0x55_0000 + 12);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 0), 0);
        stream(&mut ctx, 0x41, 0x20, 3, 4);
        ctx.wr32(F + BASE, 0);
        ctx.wr32(F + BUFSIZE, 4);
        assert_eq!(fread(&mut ctx, out, 1, 1, F), 1);
        assert_ne!(ctx.rd32(F + BASE), 0);
        // Text fread stops when the destination is full.
        let path2 = host_file(&mut ctx, "two", 4, b"ab");
        stream(&mut ctx, 0x01, 0, 4, 4);
        assert_eq!(fread(&mut ctx, out, 1, 2, F), 2);
        assert_eq!((ctx.rd8(out), ctx.rd8(out + 1)), (b'a', b'b'));
        // At end of file the text loop breaks without a byte.
        let h = ctx.rd32(0x55_0000 + 16);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 2), 2);
        stream(&mut ctx, 0x01, 0, 4, 4);
        assert_eq!(fread(&mut ctx, out, 1, 4, F), 0);
        // A CR as the last buffered byte with the file ended breaks the text loop.
        stream(&mut ctx, 0x01, 0, 4, 4);
        ctx.wr32(F + PTR, BUF);
        ctx.wr32(F + CNT, 1);
        ctx.wr8(BUF, 0x0d);
        assert_eq!(fread(&mut ctx, out, 1, 2, F), 0);
        // fwrite on an unbuffered stream allocates its buffer first.
        stream(&mut ctx, 0x42, 0x20, 3, 4);
        ctx.wr32(F + BASE, 0);
        ctx.wr32(F + BUFSIZE, 4);
        put(&mut ctx, out, b"z");
        assert_eq!(fwrite(&mut ctx, out, 1, 1, F), 1);
        assert_ne!(ctx.rd32(F + BASE), 0);
        // Text fwrite stops when fputc fails and marks the error.
        ctx.wr32(0x55_0000 + 4 * 4, 0x7777);
        stream(&mut ctx, 0x02, 0, 4, 1);
        put(&mut ctx, out, b"ab");
        assert_eq!(fwrite(&mut ctx, out, 1, 2, F), 0);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x20, 0x20);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path2);
    }

    #[test]
    fn ftell_and_fseek_move_inside_and_outside_buffers() {
        let mut b = backend();
        let mut ctx = b.ctx();
        runtime(&mut ctx);
        crate::crt::heap::tests::enable(&mut ctx);
        let path = host_file(&mut ctx, "seek", 3, b"abcdefghijklmnop");
        let h = ctx.rd32(0x55_0000 + 12);
        // ftell adds the buffered bytes for a dirty write stream and subtracts them for read.
        stream(&mut ctx, 0x02, 0x10, 3, 4);
        ctx.wr32(F + CNT, 2);
        assert_eq!(ftell(&mut ctx, F), 2);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 5, 0), 5);
        stream(&mut ctx, 0x01, 0, 3, 4);
        ctx.wr32(F + CNT, 2);
        assert_eq!(ftell(&mut ctx, F), 3);
        ctx.wr32(0x55_0000 + 12, 0x7777);
        assert_eq!(ftell(&mut ctx, F), NONE);
        ctx.wr32(0x55_0000 + 12, h);
        // A write stream flushes its dirty buffer and seeks.
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 0), 0);
        stream(&mut ctx, 0x02, 0x10, 3, 4);
        put(&mut ctx, BUF, b"ab");
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 2);
        assert_eq!(fseek(&mut ctx, F, 0, 0), 0);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 1), 0);
        // A failed flush on a negative offset from the start also sets errno 9.
        stream(&mut ctx, 0x02, 0x10, 4, 4);
        ctx.wr32(0x55_0000 + 16, 0x7777);
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 2);
        assert_eq!(fseek(&mut ctx, F, (-4i32) as u32, 0), NONE);
        assert_eq!(ctx.rd32(0x56_0004), 9);
        // A clean write stream drops its buffer and adjusts a relative offset.
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 0), 0);
        stream(&mut ctx, 0x02, 0, 3, 4);
        ctx.wr32(F + CNT, 2);
        assert_eq!(fseek(&mut ctx, F, 5, 1), 0);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 1), 3);
        // Read stream: in-buffer seeks for whence 0 and 1, then fall back to lseek.
        stream(&mut ctx, 0x01, 0, 3, 4);
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 2);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 4, 0), 4);
        assert_eq!(fseek(&mut ctx, F, 4, 0), 0);
        assert_eq!((ctx.rd32(F + PTR), ctx.rd32(F + CNT)), (BUF + 4, 0));
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 1);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 4, 0), 4);
        assert_eq!(fseek(&mut ctx, F, 10, 0), 0);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 1), 10);
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 2);
        assert_eq!(fseek(&mut ctx, F, 1, 1), 0);
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 2);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 0), 0);
        assert_eq!(fseek(&mut ctx, F, 5, 1), 0);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 1), 3);
        // whence 2 seeks from the end and empties the buffer; any other whence fails.
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 2);
        assert_eq!(fseek(&mut ctx, F, 0, 2), 0);
        assert_eq!((ctx.rd32(F + PTR), ctx.rd32(F + CNT)), (BUF, 0));
        assert_eq!(fseek(&mut ctx, F, 0, 3), NONE);
        assert_eq!(ctx.rd32(0x56_0004), 9);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn open_stream_close_release_and_fclose() {
        let mut b = backend();
        let mut ctx = b.ctx();
        runtime(&mut ctx);
        crate::crt::heap::tests::enable(&mut ctx);
        ctx.wr32(CLOSE_HOOK, 0x48e7cc);
        // release_stream walks the open list and moves the matching node to the free list.
        ctx.wr32(STREAMS, 0x54_8000);
        ctx.wr32(0x54_8000, 0x54_8010);
        ctx.wr32(0x54_8010, 0);
        ctx.wr32(0x54_8014, F);
        ctx.wr8(F + FLAGS, 0x40);
        ctx.wr32(FREE_STREAMS, 0x54_9000);
        ctx.wr32(0x54_9000, 0);
        release_stream(&mut ctx, F);
        assert_eq!((ctx.rd8(F + FLAGS), ctx.rd32(STREAMS), ctx.rd32(FREE_STREAMS)), (0x43, 0x54_8000, 0x54_8010));
        assert_eq!(ctx.rd32(0x54_8010), 0x54_9000);
        // A record not in the list changes nothing.
        ctx.wr32(0x54_8004, 0);
        release_stream(&mut ctx, 0xdead);
        assert_eq!(ctx.rd32(FREE_STREAMS), 0x54_8010);
        // close calls the file close and the close hook.
        let path = host_file(&mut ctx, "close", 3, b"x");
        assert_eq!(close(&mut ctx, 3), 0);
        assert_eq!(ctx.rd32(0x55_1000 + 12), 0x4000);
        // open_stream creates a file for a write stream and marks the device.
        let name = format!("rl-stdio-open-{}.tmp", std::process::id());
        ctx.wr_bytes(BUF, format!("{name}\0").as_bytes());
        ctx.wr_bytes(F + 0x1a, &[0; 4]);
        assert_eq!(open_stream(&mut ctx, BUF, b'w', 0x42, 0, F), F);
        assert_eq!((ctx.rd32(F + CNT), ctx.rd32(F + BASE), ctx.rd32(F + BUFSIZE)), (0, 0, 0));
        assert_eq!(ctx.rd8(F + FLAGS2), 0x22);
        // Reading and appending: the append seeks to the end.
        let f2 = 0x54_8200;
        ctx.wr32(f2 + FLAGS, 0);
        assert_eq!(open_stream(&mut ctx, BUF, b'r', 0x41, 0, f2), f2);
        assert_ne!(ctx.rd32(f2 + FILENO), NONE);
        let f3 = 0x54_8300;
        ctx.wr32(f3 + FLAGS, 0);
        assert_eq!(open_stream(&mut ctx, BUF, b'a', 0x82, 0, f3), f3);
        assert_ne!(ctx.rd32(f3 + FILENO), NONE);
        // A failed open releases the record (after setting its low flag bits).
        let f4 = 0x54_8400;
        ctx.wr32(STREAMS, 0x54_8500);
        ctx.wr32(0x54_8500, 0);
        ctx.wr32(0x54_8504, f4);
        ctx.wr32(f4 + FLAGS, 0);
        let _ = std::fs::remove_file(std::env::temp_dir().join("rl-stdio-missing-file.tmp"));
        ctx.wr_bytes(BUF, b"rl-stdio-missing-file.tmp\0");
        assert_eq!(open_stream(&mut ctx, BUF, b'r', 0x01, 0, f4), 0);
        assert_eq!(ctx.rd8(f4 + FLAGS) & 3, 3);
        // close_stream closes, frees a malloc buffer and removes a temp name.
        let path3 = host_file(&mut ctx, "close2", 4, b"");
        crate::crt::io::set_fd_flags(&mut ctx, 4, 2);
        let buf = crate::crt::heap::malloc(&mut ctx, 16);
        put(&mut ctx, buf, b"ab");
        ctx.wr32(F + PTR, buf + 2);
        ctx.wr32(F + CNT, 2);
        ctx.wr32(F + BASE, buf);
        ctx.wr32(F + FILENO, 4);
        ctx.wr8(F + FLAGS, 0x0a);
        ctx.wr8(F + FLAGS2, 0x18);
        ctx.wr8(F + 0x19, 0x5a);
        assert_eq!(close_stream(&mut ctx, F, 1), 0);
        assert_eq!((ctx.rd32(F + BASE), ctx.rd32(buf - 4) & 1), (0, 0));
        // A record without flags is not closed.
        ctx.wr32(F + FLAGS, 0);
        assert_eq!(close_stream(&mut ctx, F, 0), NONE);
        // fclose rejects a stream not in the list and closes one that is.
        ctx.wr32(STREAMS, 0x54_8600);
        ctx.wr32(0x54_8600, 0);
        ctx.wr32(0x54_8604, 0x1234);
        assert_eq!(fclose(&mut ctx, 0x9999), NONE);
        let f5 = 0x54_8700;
        ctx.wr32(f5 + FLAGS, 0);
        assert_eq!(open_stream(&mut ctx, BUF, b'w', 0x42, 0, f5), f5);
        ctx.wr32(0x54_8900, 0x54_8600);
        ctx.wr32(0x54_8904, f5);
        ctx.wr32(STREAMS, 0x54_8900);
        assert_eq!(fclose(&mut ctx, f5), 0);
        assert_eq!(ctx.rd8(f5 + FLAGS) & 3, 3);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path3);
        let _ = std::fs::remove_file(std::env::temp_dir().join(format!("rl-stdio-open-{}.tmp", std::process::id())));
        let _ = std::fs::remove_file(std::env::temp_dir().join("rl-stdio-missing-file.tmp"));
    }

    #[test]
    fn new_stream_and_fopen_paths() {
        let mut b = backend();
        let mut ctx = b.ctx();
        runtime(&mut ctx);
        crate::crt::heap::tests::enable(&mut ctx);
        // From the free list.
        let node = 0x54_9200;
        let rec = 0x54_9300;
        ctx.wr32(FREE_STREAMS, node);
        ctx.wr32(node, 0);
        ctx.wr32(node + 4, rec);
        ctx.wr32(rec + FLAGS, 0x4009);
        ctx.wr32(STREAMS, 0);
        assert_eq!(new_stream(&mut ctx), rec);
        assert_eq!((ctx.rd32(rec + FLAGS), ctx.rd32(FREE_STREAMS), ctx.rd32(STREAMS)), (0x4003, 0, node));
        assert_eq!((ctx.rd32(node + 4), ctx.rd32(node)), (rec, 0));
        // From the first free static record.
        ctx.wr32(FREE_STREAMS, 0);
        let rec = new_stream(&mut ctx);
        assert_eq!(rec, STATIC_STREAMS);
        assert_eq!(ctx.rd32(rec + FLAGS), 3);
        let n = ctx.rd32(STREAMS);
        assert_eq!((ctx.rd32(n + 4), ctx.rd32(n)), (rec, node));
        // No static record for free: a malloc block of node plus record.
        let mut r = STATIC_STREAMS;
        while r < STATIC_STREAMS_END {
            ctx.wr8(r + FLAGS, 3);
            r += 0x1a;
        }
        ctx.wr32(FREE_STREAMS, 0);
        let rec = new_stream(&mut ctx);
        let n = ctx.rd32(STREAMS);
        assert_eq!((rec, rec - n, ctx.rd32(rec + FLAGS)), (n + 8, 8, 0x4003));
        // fopen invalid mode.
        put(&mut ctx, BUF, b"x\0");
        assert_eq!(fopen_core(&mut ctx, BUF, BUF, 0), 0);
        // fopen_plain creates a file and returns a stream at the list head.
        let name = format!("rl-stdio-fopen-{}.tmp", std::process::id());
        ctx.wr_bytes(BUF, format!("{name}\0").as_bytes());
        put(&mut ctx, BUF + 0x100, b"w\0");
        let f = fopen_plain(&mut ctx, BUF, BUF + 0x100);
        assert_ne!(f, 0);
        assert_eq!(ctx.rd32(f + FILENO), 0);
        // new_stream with no heap and no static record fails with errno 5.
        let mut b2 = FlatBackend::default();
        let mut ctx2 = b2.ctx();
        runtime(&mut ctx2);
        ctx2.wr32(HEAP_LOCK, 0x48e7cc);
        ctx2.wr32(HEAP_UNLOCK, 0x48e7cc);
        let mut r = STATIC_STREAMS;
        while r < STATIC_STREAMS_END {
            ctx2.wr8(r + FLAGS, 3);
            r += 0x1a;
        }
        ctx2.wr32(FREE_STREAMS, 0);
        assert_eq!(new_stream(&mut ctx2), 0);
        assert_eq!(ctx2.rd32(0x56_0004), 5);
        let _ = std::fs::remove_file(std::env::temp_dir().join(&name));
    }

    #[test]
    fn alloc_buffer_sizes_and_write_error_paths() {
        let mut b = backend();
        let mut ctx = b.ctx();
        runtime(&mut ctx);
        crate::crt::heap::tests::enable(&mut ctx);
        let path = host_file(&mut ctx, "buf", 3, b"");
        // Device stream with no buffering mode becomes line-buffered (0x86 bytes).
        stream(&mut ctx, 0x01, 0, 3, 0);
        ctx.wr32(F + BASE, 0);
        ctx.wr8(F + FLAGS2, 0);
        alloc_buffer(&mut ctx, F);
        assert_eq!((ctx.rd32(F + BUFSIZE), ctx.rd8(F + FLAGS2), ctx.rd8(F + FLAGS) & 8), (0x86, 0x22, 8));
        assert_ne!(ctx.rd32(F + BASE), 0);
        assert_eq!((ctx.rd32(F + PTR), ctx.rd32(F + CNT)), (ctx.rd32(F + BASE), 0));
        // Unbuffered default size 1; already-device other default 0x1000.
        stream(&mut ctx, 0x01, 0x24, 3, 0);
        ctx.wr32(F + BASE, 0);
        alloc_buffer(&mut ctx, F);
        assert_eq!(ctx.rd32(F + BUFSIZE), 1);
        stream(&mut ctx, 0x01, 0x20, 3, 0);
        ctx.wr32(F + BASE, 0);
        alloc_buffer(&mut ctx, F);
        assert_eq!(ctx.rd32(F + BUFSIZE), 0x1000);
        // fputs on a normal and on an unbuffered stream.
        let h = ctx.rd32(0x55_0000 + 12);
        assert_eq!(ctx.host().win32.set_file_pointer(h, 0, 0), 0);
        stream(&mut ctx, 0x02, 0, 3, 4);
        put(&mut ctx, 0x54_4000, b"hi\0");
        assert_eq!(fputs(&mut ctx, 0x54_4000, F), 2);
        stream(&mut ctx, 0x02, 4, 3, 4);
        assert_eq!(fputs(&mut ctx, 0x54_4000, F), 2);
        assert_eq!(ctx.rd8(F + FLAGS2) & 4, 4);
        // Not a write stream: fputs fails with -1.
        stream(&mut ctx, 0x01, 4, 3, 4);
        assert_eq!(fputs(&mut ctx, 0x54_4000, F), NONE);
        // flush: write failure (zero bytes written) and read-stream seek failure.
        stream(&mut ctx, 0x02, 0x10, 4, 4);
        ctx.wr32(0x55_0000 + 16, 0x7777);
        ctx.wr32(F + BASE, BUF);
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 2);
        assert_eq!(flush(&mut ctx, F), NONE);
        assert_eq!((ctx.rd32(0x56_0004), ctx.rd8(F + FLAGS) & 0x20), (0xc, 0x20));
        stream(&mut ctx, 0x01, 0, 4, 4);
        ctx.wr8(F + FLAGS2, 0);
        ctx.wr32(0x55_0000 + 16, 0x7777);
        ctx.wr32(F + BASE, BUF);
        ctx.wr32(F + PTR, BUF + 2);
        ctx.wr32(F + CNT, 2);
        assert_eq!(flush(&mut ctx, F), NONE);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x20, 0x20);
        // fputc: allocates a missing buffer; newline CR LF and general flush errors.
        stream(&mut ctx, 0x02, 0x20, 3, 4);
        ctx.wr32(F + BASE, 0);
        assert_eq!(fputc(&mut ctx, b'a' as u32, F), b'a' as u32);
        assert_ne!(ctx.rd32(F + BASE), 0);
        stream(&mut ctx, 0x02, 0, 4, 1);
        ctx.wr32(0x55_0000 + 16, 0x7777);
        assert_eq!(fputc(&mut ctx, b'\n' as u32, F), NONE);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x20, 0x20);
        stream(&mut ctx, 0x02, 0, 4, 1);
        ctx.wr32(0x55_0000 + 16, 0x7777);
        assert_eq!(fputc(&mut ctx, b'a' as u32, F), NONE);
        // getc drops a CR and treats ^Z as the end of a text stream.
        stream(&mut ctx, 0x01, 0, 3, 4);
        ctx.wr32(F + PTR, BUF);
        ctx.wr32(F + CNT, 2);
        ctx.wr8(BUF, 0x0d);
        ctx.wr8(BUF + 1, 0x1a);
        assert_eq!(getc(&mut ctx, F), NONE);
        assert_eq!(ctx.rd8(F + FLAGS) & 0x10, 0x10);
        let _ = std::fs::remove_file(path);
    }
}
