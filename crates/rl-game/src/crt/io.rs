//! Handle-level I/O of the C runtime and its error record: `open`, `lseek`, `tell`, `close`, the
//! current directory, and `errno`. The Win32 calls go to [`rl_host::win32::Win32`].
//!
//! A file number indexes two tables: the OS handles at `*0x522254` (`0x522250` entries, grown on
//! demand) and the file flags at `*0x4993c8` (1 read, 2 write, 0x40 binary, 0x80 append, 0x2000
//! device, 0x4000 in use). The error record (one per thread; `0x522244` here) holds `errno` at +4
//! and the last OS error at +8. Locks are calls through pointers, a bare `ret` in this build.

use crate::port::{Ctx, Mem, Regs, port};

use super::string::{digit_char, stricmp};

/// Returns the current thread's error record (`0x48e7c7` here).
const ERR_RECORD_FN: u32 = 0x0049_90cc;
/// The error record of the single thread.
pub(super) const THREAD_RECORD: u32 = 0x0052_2244;
const LOCK: u32 = 0x0049_90d0;
const UNLOCK: u32 = 0x0049_90d4;
/// Lock and unlock of the handle table.
pub(crate) const TABLE_LOCK: u32 = 0x0049_9100;
pub(crate) const TABLE_UNLOCK: u32 = 0x0049_9104;
/// The handle table pointer and its length.
const HANDLES: u32 = 0x0052_2254;
pub(crate) const NHANDLES: u32 = 0x0052_2250;
/// Entries the table starts with (20): below that many, `open` does not look for a free one.
const MIN_HANDLES: u32 = 0x0049_9374;
/// Pointer to the file flag table.
const FD_FLAGS: u32 = 0x0049_93c8;
/// The file-creation mask (`umask`).
const UMASK: u32 = 0x0049_9370;
/// Counter of console opens.
const CONSOLE_COUNT: u32 = 0x0049_936c;
/// Allocates a file number for an OS handle (`0x48e7cd` here).
pub(crate) const ALLOC_FD_FN: u32 = 0x0049_90d8;
/// Console hooks: open (called for the name `con`), and the close test, close and release; all
/// null in this build (no code stores them).
const CONSOLE_OPEN: u32 = 0x0049_9330;
const CONSOLE_FIND: u32 = 0x0049_9328;
const CONSOLE_CLOSE: u32 = 0x0049_932c;
const CONSOLE_RELEASE: u32 = 0x0049_9334;
/// `"con"`.
const CON_NAME: u32 = 0x0049_55b8;
/// `errno` for OS errors 0..=0x13, signed bytes (larger codes use the last entry).
pub(crate) const ERRNO_OF_OS: u32 = 0x0049_90a8;
/// The text-or-binary default of `fopen`/`open` (0x200: binary).
const DEFAULT_MODE: u32 = 0x0049_931d;

/// The game's window, owner of its message boxes; the count of global blocks it holds; the
/// captions of the two `free` error boxes.
const MAIN_WINDOW: u32 = 0x004e_27e8;
const GLOBAL_BLOCKS: u32 = 0x0052_2230;
const NULL_CAPTION: u32 = 0x0049_5532;
const FREE_FAILED_CAPTION: u32 = 0x0049_553d;

/// Console hook of file reads (null in this build).
const CONSOLE_READ: u32 = 0x0049_9350;
/// [`sopen`].
const SOPEN: u32 = 0x0048_d00f;

const NONE: u32 = 0xffff_ffff;
const ENOMEM: u32 = 5;
const ERANGE: u32 = 0xe;
const EBADF: u32 = 4;
const EMFILE: u32 = 0xb;
const FILE_TYPE_CHAR: u32 = 2;

fn call_ptr(ctx: &mut Ctx, global: u32, regs: Regs) -> Regs {
    let f = ctx.rd32(global);
    ctx.call(f, regs, &[])
}

fn lock(ctx: &mut Ctx, fd: u32) {
    call_ptr(ctx, LOCK, Regs { eax: fd, ..Regs::default() });
}

fn unlock(ctx: &mut Ctx, fd: u32) {
    call_ptr(ctx, UNLOCK, Regs { eax: fd, ..Regs::default() });
}

/// The OS handle of file number `fd`.
fn os_handle(ctx: &Ctx, fd: u32) -> u32 {
    ctx.rd32(ctx.rd32(HANDLES).wrapping_add(fd.wrapping_mul(4)))
}

/// Guest `0x48e7cc`: a bare `ret`, the lock and unlock routines of this single-threaded build.
#[port(0x48e7cc, abi = "", check = 0x5120_8e79, clobbers = "eflags")]
pub fn no_lock(_ctx: &mut Ctx) {}

/// Guest `0x48e7c7`: the error record of the single thread.
#[port(0x48e7c7, abi = "-> eax", check = 0xec3f_9908, clobbers = "eflags")]
pub fn thread_record(ctx: &mut Ctx) -> u32 {
    ctx.rd32(THREAD_RECORD)
}

/// Guest `0x48e783`: `errno` = 0xd (an argument out of a function's domain); returns the record.
#[port(0x48e783, abi = "-> eax", check = 0xe19b_ffa3, clobbers = "eflags")]
pub fn set_edom(ctx: &mut Ctx) -> u32 {
    __port_entry_set_errno(ctx, 0xd)
}

/// Guest `0x48e796`: `errno` = 0xe (a result out of range); returns the record.
#[port(0x48e796, abi = "-> eax", check = 0xe2fa_c38d, clobbers = "eflags")]
pub fn set_erange(ctx: &mut Ctx) -> u32 {
    __port_entry_set_errno(ctx, 0xe)
}

/// Guest `0x48e788`: sets `errno` (+4 of the error record) to `code`; returns the record.
#[port(0x48e788, frame = 0x4, abi = "eax=code:u32 -> eax", check = 0x10ae_6a29, clobbers = "eflags")]
pub fn set_errno(ctx: &mut Ctx, code: u32) -> u32 {
    let rec = call_ptr(ctx, ERR_RECORD_FN, Regs { eax: code, edx: code, ..Regs::default() }).eax;
    ctx.wr32(rec.wrapping_add(4), code);
    rec
}

/// Guest `0x48e7ad`: stores the OS error `code` (+8 of the error record); returns the record.
#[port(0x48e7ad, frame = 0x4, abi = "eax=code:u32 -> eax", check = 0x10ae_6a29, clobbers = "eflags")]
pub fn set_os_error(ctx: &mut Ctx, code: u32) -> u32 {
    let rec = call_ptr(ctx, ERR_RECORD_FN, Regs { eax: code, edx: code, ..Regs::default() }).eax;
    ctx.wr32(rec.wrapping_add(8), code);
    rec
}

/// Guest `0x48e634`: records OS error `err` and sets `errno` from it (0x7b gives 1, 0xce 9,
/// 0xb7 7, the others the table at `0x4990a8`, codes above 0x13 its last entry). Returns -1.
#[port(0x48e634, frame = 0x4, abi = "eax=err:u32 -> eax", check = 0x8f7e_5354, clobbers = "eflags")]
pub fn map_os_error(ctx: &mut Ctx, err: u32) -> u32 {
    set_os_error(ctx, err);
    let e = match err {
        0x7b => 1,
        0xce => 9,
        0xb7 => 7,
        _ => ctx.rd8(ERRNO_OF_OS + err.min(0x13)) as i8 as u32,
    };
    set_errno(ctx, e);
    NONE
}

/// Guest `0x48e685`: [`map_os_error`] of `GetLastError()`. Returns -1.
#[port(0x48e685, frame = 0x8, abi = "-> eax", check = 0xf021_ae69, clobbers = "eflags")]
pub fn errno_from_os(ctx: &mut Ctx) -> u32 {
    let err = ctx.host().win32.get_last_error();
    map_os_error(ctx, err)
}

/// Guest `0x48ebf1` (`remove`): deletes the file `path`. Returns 0, or -1 with `errno` set.
#[port(0x48ebf1, frame = 0x8, abi = "eax=path:u32 -> eax", check = 0xc0ff_5a18, clobbers = "eflags")]
pub fn remove(ctx: &mut Ctx, path: u32) -> u32 {
    let name = ctx.host_cstr(path);
    if ctx.host().win32.delete_file(&name) != 0 { 0 } else { errno_from_os(ctx) }
}

/// Guest `0x48c27f`: frees the global block whose handle `*pp` holds (`GlobalFree`), counts it
/// off and clears `*pp`. A null handle shows the message `text` (caption "Ptr NULL") and is not
/// counted; a failed free shows `text` too. Both boxes are `MB_OK` under the game's window.
#[port(0x48c27f, abi = "eax=pp:u32, edx=text:u32", check = 0x5c75_24d7, clobbers = "eax, edx, eflags")]
pub fn free_global(ctx: &mut Ctx, pp: u32, text: u32) {
    let message = |ctx: &mut Ctx, caption: u32| {
        let _owner = ctx.rd32(MAIN_WINDOW);
        let (text, caption) = (ctx.host_cstr(text), ctx.host_cstr(caption));
        ctx.host().win32.message_box(&text, &caption, 0);
    };
    let h = ctx.rd32(pp);
    if h == 0 {
        message(ctx, NULL_CAPTION);
    } else {
        if ctx.host().heap.global_free(h) != 0 {
            message(ctx, FREE_FAILED_CAPTION);
        }
        ctx.wr32(GLOBAL_BLOCKS, ctx.rd32(GLOBAL_BLOCKS).wrapping_sub(1));
    }
    ctx.wr32(pp, 0);
}

/// Guest `0x48c481`: `getcwd(buf, size)`: the current directory copied to `buf` (with its NUL;
/// `size` must be at least the length without it), or to a new `malloc` block when `buf` is
/// null. Returns the buffer, or 0 with `errno` set (from the OS error, 5 when out of memory,
/// 0xe when `size` is too small).
#[port(0x48c481, abi = "eax=buf:u32, edx=size:u32 -> eax", check = 0xf290_fa8c, clobbers = "edx, ecx, eflags")]
pub fn getcwd(ctx: &mut Ctx, buf: u32, size: u32) -> u32 {
    // Four saved registers, then the 0x104-byte buffer the OS fills.
    ctx.with_stack(0x10 + 0x104, |ctx, local| {
        let (n, bytes) = ctx.host().win32.get_current_directory(0x104);
        ctx.wr_bytes(local, &bytes);
        if n == 0 {
            errno_from_os(ctx);
            return 0;
        }
        let dst = if buf == 0 {
            let p = super::heap::malloc(ctx, n.wrapping_add(1));
            if p == 0 {
                set_errno(ctx, ENOMEM);
                return 0;
            }
            p
        } else if n > size {
            set_errno(ctx, ERANGE);
            return 0;
        } else {
            buf
        };
        let mut tmp = vec![0u8; n.wrapping_add(1) as usize];
        ctx.rd_bytes(local, &mut tmp);
        ctx.wr_bytes(dst, &tmp);
        dst
    })
}

/// Guest `0x48c4fa`: `chdir(path)`: 0, or -1 with `errno` from the OS error.
#[port(0x48c4fa, abi = "eax=path:u32 -> eax", check = 0xb115_3cdc, clobbers = "eflags")]
pub fn chdir(ctx: &mut Ctx, path: u32) -> u32 {
    let p = ctx.host_cstr(path);
    if ctx.host().win32.set_current_directory(&p) != 0 { 0 } else { errno_from_os(ctx) }
}

/// Guest `0x48d33d`: `lseek(fd, offset, method)` under the file's lock: the new position, or -1
/// with `errno` from the OS error.
#[port(
    0x48d33d,
    frame = 0x8,
    abi = "eax=fd:u32, edx=offset:u32, ebx=method:u32 -> eax",
    check = 0x7eac_1977,
    clobbers = "edx, ebx, eflags"
)]
pub fn lseek(ctx: &mut Ctx, fd: u32, offset: u32, method: u32) -> u32 {
    let h = os_handle(ctx, fd);
    lock(ctx, fd);
    let pos = ctx.host().win32.set_file_pointer(h, offset, method);
    unlock(ctx, fd);
    if pos == NONE {
        errno_from_os(ctx);
    }
    pos
}

/// Guest `0x48efab`: `tell(fd)` under the file's lock: the OS position, or -1 with `errno` set.
#[port(0x48efab, frame = 0xc, abi = "eax=fd:u32 -> eax", check = 0x5c73_bd9d, clobbers = "eflags")]
pub fn tell(ctx: &mut Ctx, fd: u32) -> u32 {
    let h = os_handle(ctx, fd);
    lock(ctx, fd);
    let pos = ctx.host().win32.set_file_pointer(h, 0, 1);
    if pos == NONE {
        errno_from_os(ctx);
    }
    unlock(ctx, fd);
    pos
}

/// Guest `0x48fb01`: 1 when the handle table is full (it has grown past its first 20 entries
/// and none is free), else 0. Stores the table pointer back unchanged.
#[port(0x48fb01, abi = "-> eax", check = 0xfc8a_6037, clobbers = "eflags")]
pub fn handles_full(ctx: &mut Ctx) -> u32 {
    let table = ctx.rd32(HANDLES);
    let full = if ctx.rd32(NHANDLES) < ctx.rd32(MIN_HANDLES) {
        0
    } else {
        let end = ctx.rd32(NHANDLES).wrapping_shl(2) as i32;
        let mut off = 0i32;
        loop {
            if off >= end {
                break 1;
            }
            if ctx.rd32(table.wrapping_add(off as u32)) == 0 {
                break 0;
            }
            off = off.wrapping_add(4);
        }
    };
    ctx.wr32(HANDLES, table);
    full
}

/// Guest `0x48fcf9`: the `CreateFileA` access for open mode `acc` (`*access`) and the default
/// file attributes (`*attrs`: normal for a writable file, read-only otherwise).
#[port(0x48fcf9, abi = "eax=acc:u32, edx=access:u32, ebx=attrs:u32", check = 0x9557_d78d, clobbers = "eflags")]
pub fn access_mode(ctx: &mut Ctx, acc: u32, access: u32, attrs: u32) {
    let (a, t) = match acc {
        2 => (0xc000_0000, 0x80),
        1 => (0x4000_0000, 0x80),
        _ => (0x8000_0000, 1),
    };
    ctx.wr32(access, a);
    ctx.wr32(attrs, t);
}

/// Guest `0x48fd25`: the `CreateFileA` share mode (`*out`) for the `SH_*` value `share`.
#[port(0x48fd25, abi = "eax=share:u32, edx=out:u32", check = 0x0360_409f, clobbers = "eflags")]
pub fn share_mode(ctx: &mut Ctx, share: u32, out: u32) {
    let v = match share {
        0 | 0x40 => 3,
        0x20 => 1,
        0x30 => 2,
        _ => 0,
    };
    ctx.wr32(out, v);
}

/// Guest `0x48fcba`: counts a console open and returns the new count.
#[port(0x48fcba, abi = "-> eax", check = 0x1274_c9b9, clobbers = "eflags")]
pub fn console_open_count(ctx: &mut Ctx) -> u32 {
    let n = ctx.rd32(CONSOLE_COUNT).wrapping_add(1);
    ctx.wr32(CONSOLE_COUNT, n);
    n
}

/// Guest `0x48fd54`: 1 when file `fd` is a character device (`GetFileType`), else 0.
#[port(0x48fd54, frame = 0xc, abi = "eax=fd:u32 -> eax", check = 0x5c73_bd9d, clobbers = "eflags")]
pub fn is_device(ctx: &mut Ctx, fd: u32) -> u32 {
    let h = os_handle(ctx, fd);
    lock(ctx, fd);
    let t = ctx.host().win32.get_file_type(h);
    unlock(ctx, fd);
    u32::from(t == FILE_TYPE_CHAR)
}

/// Guest `0x48fdea`: sets the flags of file `fd` (the in-use bit 0x4000 added).
#[port(0x48fdea, abi = "eax=fd:u32, edx=flags:u32", check = 0x531a_944b, clobbers = "eax, edx, eflags")]
pub fn set_fd_flags(ctx: &mut Ctx, fd: u32, flags: u32) {
    let at = fd.wrapping_mul(4).wrapping_add(ctx.rd32(FD_FLAGS));
    ctx.wr32(at, flags | 0x4000);
}

/// Guest `0x48e7cd`: [`alloc_fd`] (a jump to it; the default of the pointer at `0x4990d8`).
#[port(0x48e7cd, abi = "eax=h:u32 -> eax", check = 0x0013_0a80, clobbers = "eflags")]
pub fn alloc_fd_default(ctx: &mut Ctx, h: u32) -> u32 {
    __port_entry_alloc_fd(ctx, h)
}

/// Guest `0x48fb46`: puts OS handle `h` in the first free slot of the handle table, growing the
/// table by one entry (`realloc`) when none is free; returns the slot (the file number).
#[port(0x48fb46, frame = 0x10, abi = "eax=h:u32 -> eax", check = 0xc28e_6fda, clobbers = "eflags")]
pub fn alloc_fd(ctx: &mut Ctx, h: u32) -> u32 {
    call_ptr(ctx, TABLE_LOCK, Regs { eax: h, esi: h, ..Regs::default() });
    let n = ctx.rd32(NHANDLES);
    let end = n.wrapping_shl(2);
    let (mut off, mut i) = (0u32, 0u32);
    while (off as i32) < end as i32 {
        let e = ctx.rd32(HANDLES).wrapping_add(off);
        if ctx.rd32(e) == 0 {
            ctx.wr32(e, h);
            call_ptr(ctx, TABLE_UNLOCK, Regs { eax: off, ebx: i, ecx: end, edx: e, esi: h, ..Regs::default() });
            return i;
        }
        off = off.wrapping_add(4);
        i = i.wrapping_add(1);
    }
    let size = ctx.rd32(NHANDLES).wrapping_add(1).wrapping_shl(2);
    let old = ctx.rd32(HANDLES);
    let t = super::heap::realloc(ctx, old, size);
    let n = ctx.rd32(NHANDLES);
    ctx.wr32(HANDLES, t);
    ctx.wr32(t.wrapping_add(n.wrapping_mul(4)), h);
    ctx.wr32(NHANDLES, n.wrapping_add(1));
    call_ptr(ctx, TABLE_UNLOCK, Regs { eax: t, edx: n.wrapping_add(1), ebx: i, ecx: end, esi: h, ..Regs::default() });
    ctx.rd32(NHANDLES).wrapping_sub(1)
}

/// Guest `0x48e7d2`: [`release_fd`] (a jump to it; the default close hook at `0x4990dc`).
#[port(0x48e7d2, abi = "eax=fd:u32", check = 0xa251_2e36, clobbers = "eflags")]
pub fn release_fd_default(ctx: &mut Ctx, fd: u32) {
    __port_entry_release_fd(ctx, fd);
}

/// Guest `0x48fc5b`: frees slot `fd` of the handle table (when it is inside the table).
#[port(0x48fc5b, frame = 0x4, abi = "eax=fd:u32", check = 0x753c_8680, clobbers = "eflags")]
pub fn release_fd(ctx: &mut Ctx, fd: u32) {
    let r = call_ptr(ctx, TABLE_LOCK, Regs { eax: fd, edx: fd, ..Regs::default() });
    let mut eax = r.eax;
    if (fd as i32) < ctx.rd32(NHANDLES) as i32 {
        eax = fd;
        let t = ctx.rd32(HANDLES);
        ctx.wr32(t.wrapping_add(fd.wrapping_mul(4)), 0);
    }
    call_ptr(ctx, TABLE_UNLOCK, Regs { eax, edx: fd, ..Regs::default() });
}

/// Guest `0x48eb82`: closes the OS handle of file `fd` (`CloseHandle`, or the console hooks when
/// they are set and claim it) and clears its flags. 0, or -1 with `errno` 4 when the close fails.
#[port(0x48eb82, frame = 0x14, abi = "eax=fd:u32 -> eax", check = 0x1e7f_7da3, clobbers = "eflags")]
pub fn close_os(ctx: &mut Ctx, fd: u32) -> u32 {
    let h = os_handle(ctx, fd);
    let release = ctx.rd32(CONSOLE_RELEASE);
    let mut by_console = false;
    if release != 0 {
        let c = call_ptr(ctx, CONSOLE_FIND, Regs { eax: fd, ebx: fd, edx: release, edi: h, ..Regs::default() }).eax;
        if c != 0 {
            call_ptr(ctx, CONSOLE_CLOSE, Regs { eax: fd, ebx: fd, edx: c, edi: h, ..Regs::default() });
            ctx.call(release, Regs { eax: c, ebx: fd, ecx: 1, edx: c, edi: h, ..Regs::default() }, &[]);
            by_console = true;
        }
    }
    if !by_console && ctx.host().win32.close_handle(h) == 0 {
        set_errno(ctx, EBADF);
        return NONE;
    }
    set_fd_flags(ctx, fd, 0);
    0
}

/// Guest `0x48cfeb`: `open(path, mode, pmode)`: [`sopen`] with the default share mode (0). The
/// permissions argument is passed on from the caller's stack.
#[port(
    0x48cfeb,
    abi = "edi=edi:u32, stack0=path:u32, stack1=mode:u32 -> eax",
    pop = 0,
    check = 0x4037_2cba,
    clobbers = "eflags"
)]
pub fn open(ctx: &mut Ctx, edi: u32, path: u32, mode: u32) -> u32 {
    // The caller pushes only `path` and `mode`; `pmode`, the word above them, is read only for a
    // create (0x20), as `sopen` does.
    let pmode = if mode & 0x20 != 0 { ctx.rd32(ctx.sp().wrapping_add(0xc)) } else { 0 };
    // Two saved registers; `sopen` reads `pmode` from its own stack.
    ctx.with_stack(8, |ctx, _| ctx.call(SOPEN, Regs { edi, ..Regs::default() }, &[path, mode, 0, pmode]).eax)
}

/// Guest `0x48c86b`: writes the name `t` + the low 16 bits of the process id as four hex digits +
/// `_` + the low byte of `n` as two hex digits + `.tmp` to `buf`; returns `buf` (in EDX).
#[port(0x48c86b, abi = "eax=buf:u32, edx=n:u32 -> edx", check = 0x21e4_6938, clobbers = "eax, eflags")]
pub fn temp_name(ctx: &mut Ctx, buf: u32, n: u32) -> u32 {
    // Four saved registers and the return address of each call.
    ctx.with_stack(0x14, |ctx, _| {
        let mut pid = ctx.with_stack(8, |ctx, _| ctx.host().win32.get_current_process_id());
        ctx.wr8(buf, b't');
        let mut at = buf.wrapping_add(4);
        loop {
            let c = digit_char(ctx, pid & 0xf);
            ctx.wr8(at, c as u8);
            at = at.wrapping_sub(1);
            pid >>= 4;
            if at == buf {
                break;
            }
        }
        ctx.wr8(buf.wrapping_add(5), b'_');
        let c = digit_char(ctx, ((n as i32) >> 4) as u32 & 0xf);
        ctx.wr8(buf.wrapping_add(6), c as u8);
        let c = digit_char(ctx, n & 0xf);
        for (i, b) in b".tmp\0".iter().enumerate() {
            ctx.wr8(buf.wrapping_add(8 + i as u32), *b);
        }
        ctx.wr8(buf.wrapping_add(7), c as u8);
        buf
    })
}

/// Guest `0x48d1c6`: `read(fd, buf, n)` with text-mode translation, under the file's lock. Returns
/// the bytes stored, or -1 (`errno` 4 for a closed file, 6 for one not open for reading), or the
/// error of a failed read. A console hook, when set and claiming the file, reads instead. A binary
/// file (flag 0x40) returns what one read gave. A text file drops every carriage return and ends
/// at a Ctrl-Z (the file position is put just after it); it reads on until `n` bytes are kept,
/// the file ends or (a device, flag 0x2000) one read is done.
#[port(0x48d1c6, abi = "eax=fd:u32, edx=buf:u32, ebx=n:u32 -> eax", check = 0x7464_001d, clobbers = "edx, ebx, eflags")]
pub fn read(ctx: &mut Ctx, fd: u32, buf: u32, n: u32) -> u32 {
    // Four saved registers, 0x10 bytes of locals and the pushed file number.
    ctx.with_stack(0x24, |ctx, _| {
        let h = os_handle(ctx, fd);
        let flags = super::stdio::fd_flags(ctx, fd);
        if flags == 0 {
            set_errno(ctx, EBADF);
            return NONE;
        }
        lock(ctx, fd);
        if flags & 1 == 0 {
            set_errno(ctx, 6);
            unlock(ctx, fd);
            return NONE;
        }
        // The console hook: the file it claims, and the number it reads into `dst`.
        let console = |ctx: &mut Ctx, dst: u32, left: u32| -> Option<u32> {
            let hook = ctx.rd32(CONSOLE_READ);
            if hook == 0 {
                return None;
            }
            let find = ctx.rd32(CONSOLE_FIND);
            let c = ctx.call(find, Regs { eax: fd, edx: flags, ebx: left, ..Regs::default() }, &[]).eax;
            if c == 0 {
                return None;
            }
            Some(ctx.call(hook, Regs { eax: c, edx: dst, ebx: left, ..Regs::default() }, &[]).eax)
        };
        if flags & 0x40 != 0 {
            let got = match console(ctx, buf, n) {
                Some(got) => got,
                None => {
                    let (r, data) = ctx.host().win32.read_file(h, n);
                    if r == 0 {
                        unlock(ctx, fd);
                        return errno_from_os(ctx);
                    }
                    ctx.host_wr_bytes(buf, &data);
                    data.len() as u32
                }
            };
            unlock(ctx, fd);
            return got;
        }
        let (mut left, mut dst, mut total) = (n, buf, 0u32);
        loop {
            let data = match console(ctx, dst, left) {
                Some(got) => (0..got).map(|i| ctx.rd8(dst.wrapping_add(i))).collect::<Vec<u8>>(),
                None => {
                    let (r, data) = ctx.host().win32.read_file(h, left);
                    if r == 0 {
                        unlock(ctx, fd);
                        return errno_from_os(ctx);
                    }
                    ctx.host_wr_bytes(dst, &data);
                    data
                }
            };
            if data.is_empty() {
                break;
            }
            let got = data.len() as u32;
            let mut kept = 0u32;
            for (i, &c) in data.iter().enumerate() {
                if c == 0x1a {
                    let back = (i as u32).wrapping_sub(got).wrapping_add(1);
                    lseek(ctx, fd, back, 1);
                    unlock(ctx, fd);
                    return total;
                }
                if c != 0xd {
                    total = total.wrapping_add(1);
                    ctx.wr8(dst.wrapping_add(kept), c);
                    kept += 1;
                }
            }
            left = left.wrapping_sub(kept);
            dst = dst.wrapping_add(kept);
            if flags & 0x2000 != 0 || left == 0 {
                break;
            }
        }
        unlock(ctx, fd);
        total
    })
}

/// Guest `0x48d00f`: `sopen(path, mode, share, pmode)`: opens or creates `path` with the
/// `O_*` flags of `mode` (access in bits 0-2, 0x10 append, 0x20 create with the permissions
/// `pmode & ~umask`, 0x40 truncate, 0x100 text, 0x200 binary, 0x400 exclusive) and the `SH_*`
/// share mode, takes a file number for the handle and sets its flags. Returns the file number,
/// or -1 with `errno` set (0xb when the handle table is full). The variable argument `pmode` is
/// read only with 0x20. A create tries the existing file first (or truncates it), then creates.
#[port(
    0x48d00f,
    frame = 0x24,
    abi = "stack0=path:u32, stack1=mode:u32, stack2=share:u32 -> eax",
    pop = 0,
    check = 0x4ab0_a2b6,
    clobbers = "eflags"
)]
pub fn sopen(ctx: &mut Ctx, path: u32, mode: u32, share: u32) -> u32 {
    let pmode_at = ctx.sp().wrapping_add(16);
    if handles_full(ctx) != 0 {
        set_errno(ctx, EMFILE);
        return NONE;
    }
    // Six saved registers, then the share mode, the access and the attributes.
    ctx.with_stack(0x24, |ctx, local| {
        let acc = mode & 7;
        access_mode(ctx, acc, local + 4, local + 8);
        share_mode(ctx, share, local);
        let hook = ctx.rd32(CONSOLE_OPEN);
        let (fd, dev) = if hook != 0 && stricmp(ctx, path, CON_NAME) == 0 {
            let id = console_open_count(ctx);
            let fd = call_ptr(ctx, ALLOC_FD_FN, Regs { eax: id, ..Regs::default() }).eax;
            let r = ctx.call(
                hook,
                Regs { eax: fd, ebx: fd, edx: 0x2000, esi: acc, edi: path, ..Regs::default() },
                &[0, fd, NONE],
            );
            (r.ebx, r.edx)
        } else {
            let mut attrs = 0x80;
            let create = mode & 0x20 != 0;
            // Dispositions: the first try and, for a create, the retry.
            let (first, retry) = if create {
                let pm = ctx.rd32(pmode_at) & !ctx.rd32(UMASK);
                ctx.wr32(local + 8, pm);
                if pm & 0x100 != 0 && pm & 0x80 == 0 {
                    attrs = 1;
                }
                if mode & 0x400 != 0 {
                    (1, 1)
                } else if mode & 0x40 != 0 {
                    (5, 2)
                } else {
                    (3, 4)
                }
            } else if mode & 0x40 != 0 {
                (5, 0)
            } else {
                (3, 0)
            };
            let (access, sh) = (ctx.rd32(local + 4), ctx.rd32(local));
            let name = ctx.host_cstr(path);
            let mut h = ctx.host().win32.create_file(&name, access, sh, first, attrs);
            if h == NONE && create {
                h = ctx.host().win32.create_file(&name, access, sh, retry, attrs);
            }
            if h == NONE {
                return errno_from_os(ctx);
            }
            let fd = call_ptr(ctx, ALLOC_FD_FN, Regs { eax: h, ebx: attrs, ..Regs::default() }).eax;
            (fd, if is_device(ctx, fd) != 0 { 0x2000 } else { 0 })
        };
        let mut flags = dev;
        match acc {
            2 => flags |= 3,
            0 => flags |= 1,
            1 => flags |= 2,
            _ => {}
        }
        if mode & 0x10 != 0 {
            flags |= 0x80;
        }
        let binary = flags | 0x40;
        let tb = (mode >> 8) as u8;
        if tb & 3 != 0 {
            if tb & 2 != 0 {
                flags = binary;
            }
        } else if ctx.rd32(DEFAULT_MODE) == 0x200 {
            flags = binary;
        }
        set_fd_flags(ctx, fd, flags);
        fd
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    const TABLE: u32 = 0x55_0000;
    const FLAGS_TABLE: u32 = 0x55_1000;
    const RECORD: u32 = 0x55_2000;
    const BUF: u32 = 0x55_3000;
    const NAME: u32 = 0x55_4000;

    #[port(0x71a0, abi = "eax=x:u32, ebx=y:u32, edx=z:u32 -> eax, ebx, edx", pop = 0)]
    fn fake_console_open(_ctx: &mut Ctx, x: u32, y: u32, z: u32) -> (u32, u32, u32) {
        (x, y, z)
    }

    /// The runtime's pointers as in this build, a 20-entry handle table with the first `used`
    /// slots taken, and the OS-error table.
    fn backend(used: u32) -> FlatBackend {
        let mut b = FlatBackend::default();
        for p in [LOCK, UNLOCK, TABLE_LOCK, TABLE_UNLOCK] {
            b.mem.wr32(p, 0x48e7cc);
        }
        b.mem.wr32(ERR_RECORD_FN, 0x48e7c7);
        b.mem.wr32(THREAD_RECORD, RECORD);
        b.mem.wr32(ALLOC_FD_FN, 0x48e7cd);
        b.mem.wr32(HANDLES, TABLE);
        b.mem.wr32(NHANDLES, 20);
        b.mem.wr32(MIN_HANDLES, 20);
        b.mem.wr32(FD_FLAGS, FLAGS_TABLE);
        for i in 0..used {
            b.mem.wr32(TABLE + 4 * i, 0x1000 + i);
        }
        // OS error 2 (file not found) is errno 1 here; the last entry (0x13 and up) is -1.
        b.mem.wr8(ERRNO_OF_OS + 2, 1);
        b.mem.wr8(ERRNO_OF_OS + 0x13, 0xff);
        b
    }

    fn errno(ctx: &Ctx) -> (u32, u32) {
        (ctx.rd32(RECORD + 4), ctx.rd32(RECORD + 8))
    }

    #[test]
    fn os_errors_map_to_errno() {
        let mut b = backend(0);
        b.last_error = 2;
        let mut ctx = b.ctx();
        assert_eq!(errno_from_os(&mut ctx), NONE);
        assert_eq!(errno(&ctx), (1, 2));
        for (os, want) in [(0x7b, 1), (0xce, 9), (0xb7, 7), (0x50, 0xffff_ffff)] {
            map_os_error(&mut ctx, os);
            assert_eq!(errno(&ctx), (want, os));
        }
        assert_eq!(set_errno(&mut ctx, 0xe), RECORD);
        assert_eq!(thread_record(&mut ctx), RECORD);
        no_lock(&mut ctx);
    }

    #[test]
    fn remove_deletes_a_file_once() {
        let mut b = backend(3);
        b.last_error = 2;
        let mut ctx = b.ctx();
        ctx.wr_bytes(NAME, format!("rl-remove-test-{}.tmp\0", std::process::id()).as_bytes());
        let fd = sopen(&mut ctx, NAME, 0x222, 0x40);
        assert_eq!((fd, close_os(&mut ctx, fd)), (3, 0));
        assert_eq!(remove(&mut ctx, NAME), 0);
        assert_eq!(remove(&mut ctx, NAME), NONE);
        assert_eq!(errno(&ctx).0, 1);
    }

    #[test]
    fn open_seek_tell_close() {
        let name = format!("rl-io-test-{}.tmp\0", std::process::id());
        let mut b = backend(3);
        let mut ctx = b.ctx();
        ctx.wr_bytes(NAME, name.as_bytes());
        // A missing file without O_CREAT fails; with it (O_RDWR | O_CREAT | O_BINARY) it is made.
        assert_eq!(sopen(&mut ctx, NAME, 0x200, 0x40), NONE);
        let fd = sopen(&mut ctx, NAME, 0x222, 0x40);
        assert_eq!(fd, 3);
        // Every file reads as a device (the host answers `FILE_TYPE_CHAR`): 0x2000.
        assert_eq!(ctx.rd32(FLAGS_TABLE + 12), 0x4000 | 0x2000 | 0x40 | 3);
        assert_eq!(lseek(&mut ctx, fd, 5, 0), 5);
        assert_eq!(tell(&mut ctx, fd), 5);
        assert_eq!(lseek(&mut ctx, fd, (-9i32) as u32, 1), NONE);
        assert_eq!(close_os(&mut ctx, fd), 0);
        assert_eq!(ctx.rd32(FLAGS_TABLE + 12), 0x4000);
        release_fd_default(&mut ctx, fd);
        assert_eq!(ctx.rd32(TABLE + 12), 0);
        release_fd(&mut ctx, 99);
        // Read-only text open of the file now there: flags 1, no binary bit.
        let fd = sopen(&mut ctx, NAME, 0x100, 0);
        assert_eq!((fd, ctx.rd32(FLAGS_TABLE + 12)), (3, 0x4000 | 0x2000 | 1));
        assert_eq!(handles_full(&mut ctx), 0);
        let _ = std::fs::remove_file(std::env::temp_dir().join(name.trim_end_matches('\0')));
    }

    #[test]
    fn table_full_and_mode_helpers() {
        let mut b = backend(20);
        let mut ctx = b.ctx();
        assert_eq!(handles_full(&mut ctx), 1);
        assert_eq!(sopen(&mut ctx, NAME, 0, 0), NONE);
        assert_eq!(errno(&ctx).0, EMFILE);
        for (acc, want) in [(0, (0x8000_0000, 1)), (1, (0x4000_0000, 0x80)), (2, (0xc000_0000, 0x80))] {
            access_mode(&mut ctx, acc, BUF, BUF + 4);
            assert_eq!((ctx.rd32(BUF), ctx.rd32(BUF + 4)), want);
        }
        for (sh, want) in [(0, 3), (0x40, 3), (0x20, 1), (0x30, 2), (0x10, 0)] {
            share_mode(&mut ctx, sh, BUF);
            assert_eq!(ctx.rd32(BUF), want);
        }
        assert_eq!((console_open_count(&mut ctx), console_open_count(&mut ctx)), (1, 2));
        // A full table grows by one entry through `realloc`: here a heap block of 20 entries.
        super::super::heap::tests::enable(&mut ctx);
        let t = super::super::heap::malloc(&mut ctx, 80);
        for i in 0..20 {
            ctx.wr32(t + 4 * i, 0x1000 + i);
        }
        ctx.wr32(HANDLES, t);
        assert_eq!(alloc_fd_default(&mut ctx, 0x77), 20);
        let t = ctx.rd32(HANDLES);
        assert_eq!((ctx.rd32(NHANDLES), ctx.rd32(t + 19 * 4), ctx.rd32(t + 20 * 4)), (21, 0x1013, 0x77));
        assert_eq!(ctx.failed(), None);
    }

    #[test]
    fn directories_and_free() {
        let mut b = backend(0);
        let mut ctx = b.ctx();
        assert_eq!(getcwd(&mut ctx, BUF, 64), BUF);
        let mut s = [0u8; 10];
        ctx.rd_bytes(BUF, &mut s);
        assert_eq!(&s, b"C:\\RISING\0");
        assert_eq!(getcwd(&mut ctx, BUF, 4), 0);
        assert_eq!(errno(&ctx).0, ERANGE);
        ctx.wr_bytes(NAME, b"C:\\NOWHERE\\X\0");
        assert_eq!(chdir(&mut ctx, NAME), NONE);
        ctx.wr_bytes(NAME, b"C:\\RISING\0");
        assert_eq!(chdir(&mut ctx, NAME), 0);

        ctx.wr32(GLOBAL_BLOCKS, 5);
        ctx.wr32(BUF, 0x1234);
        ctx.wr_bytes(NAME, b"free\0");
        free_global(&mut ctx, BUF, NAME);
        assert_eq!((ctx.rd32(BUF), ctx.rd32(GLOBAL_BLOCKS)), (0, 4));
        ctx.wr_bytes(NULL_CAPTION, b"Ptr NULL\0");
        free_global(&mut ctx, BUF, NAME);
        assert_eq!(ctx.rd32(GLOBAL_BLOCKS), 4);
        assert_eq!(b.notices.messages, [("Ptr NULL".to_string(), "free".to_string())]);
    }

    #[test]
    fn temp_names_have_the_process_id_and_byte() {
        let mut b = backend(0);
        let mut ctx = b.ctx();
        let pid = ctx.host().win32.get_current_process_id();
        assert_eq!(temp_name(&mut ctx, BUF, 0xab), BUF);
        let want = format!("t{:04x}_{:x}{:x}.tmp", pid & 0xffff, (0xabu32 >> 4) & 0xf, 0xab & 0xf);
        assert_eq!(ctx.host_cstr(BUF), want);
    }

    #[test]
    fn getcwd_allocates_or_reports_errors() {
        let mut b = backend(0);
        let mut ctx = b.ctx();
        crate::crt::heap::tests::enable(&mut ctx);
        let p = getcwd(&mut ctx, 0, 0);
        assert_ne!(p, 0);
        assert_eq!(ctx.host_cstr(p), "C:\\RISING");
        assert_eq!(p % 4, 0);
        let mut b = backend(0);
        let mut ctx = b.ctx();
        assert_eq!(getcwd(&mut ctx, 0, 64), 0);
        assert_eq!(errno(&ctx).0, ENOMEM);
    }

    #[test]
    fn tell_and_handles_full_edge_cases() {
        let mut b = backend(0);
        b.last_error = 2;
        let mut ctx = b.ctx();
        assert_eq!(tell(&mut ctx, 0), NONE);
        assert_eq!(errno(&ctx), (1, 2));
        ctx.wr32(NHANDLES, 10);
        assert_eq!(handles_full(&mut ctx), 0);
    }

    #[test]
    fn sopen_modes_create_truncate_append_and_default_binary() {
        let name = format!("rl-io-sopen-{}.tmp", std::process::id());
        let mut b = backend(0);
        b.last_error = 2;
        let mut ctx = b.ctx();
        ctx.wr_bytes(NAME, format!("{name}\0").as_bytes());
        let set_pmode = |ctx: &mut Ctx, p| ctx.wr32(ctx.sp().wrapping_add(16), p);
        // Create (3, 4) with a read-only-looking pmode sets attributes to read-only (1).
        set_pmode(&mut ctx, 0x100);
        let fd = sopen(&mut ctx, NAME, 0x22, 0);
        assert_eq!((fd, ctx.rd32(FLAGS_TABLE)), (0, 0x4000 | 0x2000 | 3));
        // Create + truncate (5, 2) on the file now there.
        set_pmode(&mut ctx, 0x180);
        let fd = sopen(&mut ctx, NAME, 0x62, 0);
        assert_eq!((fd, ctx.rd32(FLAGS_TABLE + 4)), (1, 0x4000 | 0x2000 | 3));
        // Truncate without create (5, 0).
        let fd = sopen(&mut ctx, NAME, 0x42, 0);
        assert_eq!(fd, 2);
        // Exclusive create (1, 1) of a new file.
        set_pmode(&mut ctx, 0x180);
        ctx.wr_bytes(BUF, format!("rl-io-sopen-x-{}.tmp\0", std::process::id()).as_bytes());
        let fd = sopen(&mut ctx, BUF, 0x422, 0);
        assert_eq!(fd, 3);
        let _ = std::fs::remove_file(std::env::temp_dir().join(format!("rl-io-sopen-x-{}.tmp", std::process::id())));
        // Write-only (acc 1) binary, append (0x10) and default binary mode.
        let fd = sopen(&mut ctx, NAME, 0x201, 0);
        assert_eq!(ctx.rd32(FLAGS_TABLE + 4 * fd), 0x4000 | 0x2000 | 0x40 | 2);
        let fd = sopen(&mut ctx, NAME, 0x212, 0);
        assert_eq!(ctx.rd32(FLAGS_TABLE + 4 * fd), 0x4000 | 0x2000 | 0x40 | 0x80 | 3);
        ctx.wr32(DEFAULT_MODE, 0x200);
        let fd = sopen(&mut ctx, NAME, 0x2, 0);
        assert_eq!(ctx.rd32(FLAGS_TABLE + 4 * fd), 0x4000 | 0x2000 | 0x40 | 3);
        ctx.wr32(DEFAULT_MODE, 0);
        for fd in 0..=2 {
            close_os(&mut ctx, fd);
        }
        let _ = std::fs::remove_file(std::env::temp_dir().join(&name));
    }

    #[test]
    fn sopen_console_hook_claims_con() {
        let mut b = backend(0);
        let mut ctx = b.ctx();
        ctx.wr32(CONSOLE_OPEN, 0x71a0);
        ctx.wr_bytes(CON_NAME, b"con\0");
        ctx.wr_bytes(NAME, b"CON\0");
        let fd = sopen(&mut ctx, NAME, 0x100, 0);
        assert_eq!(fd, 0);
        assert_eq!(ctx.rd32(FLAGS_TABLE), 0x4000 | 0x2000 | 1);
        assert_eq!(ctx.rd32(CONSOLE_COUNT), 1);
    }

    #[test]
    fn read_handles_text_binary_errors_and_console_hook() {
        let tag = std::process::id();
        let (name, name2) = (format!("rl-io-read-{tag}.tmp"), format!("rl-io-read2-{tag}.tmp"));
        let (path, path2) = (std::env::temp_dir().join(&name), std::env::temp_dir().join(&name2));
        std::fs::write(&path, b"a\r\nb\x1acd").unwrap();
        std::fs::write(&path2, b"a\r\rb").unwrap();
        let mut b = backend(0);
        b.last_error = 2;
        let mut ctx = b.ctx();
        ctx.wr_bytes(NAME, format!("{name}\0").as_bytes());
        // Closed file: errno 4.
        assert_eq!(read(&mut ctx, 10, BUF, 4), NONE);
        assert_eq!(errno(&ctx).0, EBADF);
        // Write-only file: errno 6.
        let fd = sopen(&mut ctx, NAME, 0x201, 0);
        assert_eq!(fd, 0);
        assert_eq!(read(&mut ctx, fd, BUF, 4), NONE);
        assert_eq!(errno(&ctx).0, 6);
        // Binary read: the bytes as they are.
        let fd = sopen(&mut ctx, NAME, 0x200, 0);
        set_fd_flags(&mut ctx, fd, 1 | 0x40);
        assert_eq!(read(&mut ctx, fd, BUF, 20), 7);
        let mut got = [0u8; 7];
        ctx.rd_bytes(BUF, &mut got);
        assert_eq!(&got, b"a\r\nb\x1acd");
        // Text read: CR dropped, Ctrl-Z ends the file just after it.
        let fd = sopen(&mut ctx, NAME, 0x100, 0);
        set_fd_flags(&mut ctx, fd, 1);
        assert_eq!(read(&mut ctx, fd, BUF, 20), 3);
        let mut s = [0u8; 3];
        ctx.rd_bytes(BUF, &mut s);
        assert_eq!(&s, b"a\nb");
        assert_eq!(tell(&mut ctx, fd), 5);
        // Text read across a short read: carriage returns kept out, loop reads again.
        ctx.wr_bytes(NAME, format!("{name2}\0").as_bytes());
        let fd2 = sopen(&mut ctx, NAME, 0x100, 0);
        set_fd_flags(&mut ctx, fd2, 1);
        assert_eq!(read(&mut ctx, fd2, BUF, 3), 2);
        ctx.rd_bytes(BUF, &mut s[..2]);
        assert_eq!(&s[..2], b"ab");
        // Missing OS handles fail with the OS error mapped to errno.
        ctx.wr32(TABLE + 4, 0x7777);
        assert_eq!(read(&mut ctx, 1, BUF, 4), NONE);
        assert_eq!(errno(&ctx).0, 1);
        ctx.wr32(TABLE + 8, 0x7777);
        assert_eq!(read(&mut ctx, 2, BUF, 4), NONE);
        assert_eq!(errno(&ctx).0, 1);
        // A console hook that claims the binary file answers the read itself.
        ctx.wr32(CONSOLE_FIND, 0x48e7c7);
        ctx.wr32(CONSOLE_READ, 0x48c85f);
        assert_eq!(read(&mut ctx, 1, BUF, 4), 0x55_2057);
        ctx.wr32(CONSOLE_FIND, 0);
        ctx.wr32(CONSOLE_READ, 0);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path2);
    }

    #[test]
    fn free_slot_52222c_frees_a_set_block_only() {
        let mut b = backend(0);
        let mut ctx = b.ctx();
        ctx.wr32(GLOBAL_BLOCKS, 2);
        ctx.wr32(SLOT_52222C, 0);
        free_slot_52222c(&mut ctx);
        assert_eq!(ctx.rd32(GLOBAL_BLOCKS), 2);
        ctx.wr32(SLOT_52222C, 0x1234);
        ctx.wr_bytes(SLOT_52222C_TEXT, b"msg\0");
        free_slot_52222c(&mut ctx);
        assert_eq!((ctx.rd32(SLOT_52222C), ctx.rd32(GLOBAL_BLOCKS)), (0, 1));
    }
}

/// The block handle slot freed by `0x48c18d`, and the text its failure message shows (not yet named).
const SLOT_52222C: u32 = 0x0052_222c;
const SLOT_52222C_TEXT: u32 = 0x0049_54e8;

/// Guest `0x48c18d`: if the handle at `0x52222c` is set, frees it with [`free_global`] and the text
/// at `0x4954e8`.
#[port(0x48c18d, frame = 0x4, abi = "", check = 0x693e_fe9b, clobbers = "eax, eflags")]
pub fn free_slot_52222c(ctx: &mut Ctx) {
    if ctx.rd32(SLOT_52222C) != 0 {
        free_global(ctx, SLOT_52222C, SLOT_52222C_TEXT);
    }
}
