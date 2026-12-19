//! The runtime's start-up and exit: the program's entry point ([`entry`]), what it prepares (the
//! FPU, the heap blocks of the command line, the stream list), and [`exit`].
//!
//! What has no counterpart in native code is left out: the exception handler chain at `fs:0`, the
//! stack bounds, the table of signal handlers, and the locks and thread storage, which the runtime
//! only uses in a program with threads.

use super::heap::{free, malloc, set_amblksiz};
use super::io::alloc_fd;
use super::stdio::close_and_release;
use super::string::memset;
use crate::port::{Ctx, F80, Fpu, Mem, Regs, Resumable, port};

/// The pointer to `WinMain`, set at the entry point, and `WinMain`.
const WIN_MAIN_PTR: u32 = 0x0052_2258;
const WIN_MAIN: u32 = 0x0046_0170;
/// `nCmdShow`, as the runtime always passes it (`SW_SHOWDEFAULT`).
const SHOW: u32 = 10;

/// The single thread's record (errno, the state of some string routines) is on the stack of
/// [`start`]: this many bytes, of which the frame takes a round number; and where its address is kept.
const RECORD_SIZE: u32 = 0xe2;
const THREAD_RECORD: u32 = 0x0052_2244;
/// In the record: a flag (allocated), and the thread's id.
const RECORD_FLAG: u32 = 0xc;
const RECORD_THREAD: u32 = 0xda;
/// The frame of [`start`], down to the record.
const START_FRAME: u32 = 0xfc;
/// What [`start`] calls goes through `0x48e8db` (a return address and four saved registers), or is
/// called with five words on the stack.
const INIT_FRAME: u32 = START_FRAME + 0x14;

/// The stack the program asks for (0), and the lowest address it then has.
const STACK_WANTED: u32 = 0x0049_9078;
const STACK_LOW: u32 = 0x0049_907c;
/// What the process is: a DLL's handle (0), the environment, the program's path, its arguments, the
/// version of Windows.
const DLL: u32 = 0x0052_2240;
const ENVIRONMENT: u32 = 0x0049_9091;
const PROGRAM: u32 = 0x0049_9064;
const ARGUMENTS: u32 = 0x0049_9060;
const VERSION_HIGH: u32 = 0x0049_9097;
const VERSION_BUILD: u32 = 0x0049_9098;
const VERSION: u32 = 0x0049_9099;
/// The buffer of the program's path.
const PATH_SIZE: u32 = 0x104;

/// The routines to run at start-up and at exit: 6-byte records (2 when done, priority, routine).
const INITIALISERS: std::ops::Range<u32> = 0x0049_94f8..0x0049_9516;
const FINALISERS: std::ops::Range<u32> = 0x0049_9516..0x0049_9522;
const DONE: u8 = 2;

/// The handle table and its length.
const HANDLES: u32 = 0x0052_2254;
const NHANDLES: u32 = 0x0052_2250;
/// `STD_INPUT_HANDLE`, `STD_OUTPUT_HANDLE` and `STD_ERROR_HANDLE`.
const STD_HANDLES: [u32; 3] = [0xffff_fff6, 0xffff_fff5, 0xffff_fff4];

/// The standard streams (the flags dword at +0xc of a record is 0 after the last), the list of open
/// streams, and the list of free nodes.
const STD_STREAMS: u32 = 0x0049_9114;
const STD_STREAMS_USED_END: u32 = 0x0049_9162;
const STREAM_SIZE: u32 = 0x1a;
const STREAM_FLAGS: u32 = 0xc;
const STREAMS: u32 = 0x0052_224c;
const FREE_STREAMS: u32 = 0x0052_2248;
/// The buffering mode in the flags of the third standard stream, the one for errors: none.
const STDERR_MODE: u32 = 0x0049_9155;

/// The message of a start-up without memory.
const NO_MEMORY: u32 = 0x0049_57e0;

/// The character classes, one byte per character from -1 on; bit 1: white space.
const CLASSES: u32 = 0x0049_5a24;
const SPACE: u8 = 2;

/// The FPU found (3: a 387 or later), and which one is in use; a byte that keeps both as they are.
const FPU_FOUND: u32 = 0x0049_9044;
const FPU_USED: u32 = 0x0049_9045;
const FPU_KEPT: u32 = 0x0049_908c;
/// The control word the program runs with.
const CONTROL_WORD: u32 = 0x0049_93dc;
/// Pointers to the routines that save and load the FPU's state, and those routines.
const FPU_SAVE_PTR: u32 = 0x0049_93d4;
const FPU_LOAD_PTR: u32 = 0x0049_93d8;
const FPU_SAVE: u32 = 0x0048_e57f;
const FPU_LOAD: u32 = 0x0048_e584;
/// The largest error of a division, and the flags of an FPU that does worse.
const DIVISION_LIMIT: u32 = 0x0049_5860;
const FPU_FLAWS: u32 = super::x87::SOFT_FPATAN_FLAG;

/// Pointers to the routines that print and read floating-point numbers, and those routines.
const FLOAT_PRINT_PTR: u32 = 0x0049_93cc;
const FLOAT_READ_PTR: u32 = 0x0049_93d0;
const FLOAT_PRINT: u32 = 0x0049_0254;
const FLOAT_READ: u32 = 0x0049_0397;

/// The list of threads' records (always empty): next, thread, record, whether to free it.
const THREADS: u32 = 0x0052_23c4;

/// Guest `0x48d3c8`: the program's entry point. Jumps to [`start`].
#[port(0x48d3c8, abi = "esi=esi:u32, edi=edi:u32", check = 0xc9e0_f9fe, resumable)]
pub fn entry(ctx: &mut Resumable, esi: u32, edi: u32) {
    ctx.wr32(WIN_MAIN_PTR, WIN_MAIN);
    __port_entry_start(ctx, esi, edi);
}

/// Guest `0x48fdff`: prepares the runtime, calls `WinMain` and ends the program with its answer.
/// Does not return. ESI and EDI are leftovers passed on.
#[port(0x48fdff, frame = 0x18, abi = "esi=esi:u32, edi=edi:u32", check = 0xc145_a031, resumable)]
pub fn start(ctx: &mut Resumable, esi: u32, edi: u32) {
    run_initialisers(ctx, 1);
    let ebp = ctx.sp().wrapping_sub(0x10);
    ctx.with_stack(START_FRAME, |ctx, record| {
        memset(ctx, record, 0, RECORD_SIZE);
        ctx.with_stack(INIT_FRAME - START_FRAME, |ctx, _| {
            init_process(ctx, 0, record);
            run_initialisers(ctx, 0xff);
        });
        let wanted = ctx.rd32(STACK_WANTED);
        let low = record.wrapping_sub(wanted.wrapping_add(3) & !3);
        ctx.wr32(STACK_LOW, low.wrapping_add(wanted));
        set_amblksiz(ctx);
        let line = command_line(ctx);
        let line = strdup(ctx, line);
        let arguments = skip_program(ctx, line);
        let instance = ctx.host().win32.get_module_handle();
        let win_main = ctx.rd32(WIN_MAIN_PTR);
        let regs = Regs { ebx: RECORD_SIZE, ecx: record, esi, edi, ebp, ..Regs::default() };
        let code = ctx.call(win_main, regs, &[instance, 0, arguments, SHOW]).eax;
        exit(ctx, code);
    });
}

/// Guest `0x491457` (`exit`): runs the routines for the end of the program ([`run_finalisers`])
/// and ends it. Does not return. (The original also calls three pointers to routines that do
/// nothing, and one that is never set.)
#[port(0x491457, frame = 0xc, abi = "eax=code:u32", check = 0x8fc7_4e31, resumable)]
pub fn exit(ctx: &mut Resumable, code: u32) {
    end_program(ctx, code)
}

fn end_program(ctx: &mut Resumable, code: u32) -> ! {
    run_finalisers(ctx, 0, 0xff);
    ctx.exit_process(code)
}

/// Ends the program with `code` after writing the message to the standard error stream. Nothing
/// gets here: it would take a host without memory.
fn fatal_error(ctx: &mut Resumable, message: u32, code: u32) -> ! {
    let text = ctx.host_cstr(message);
    let handles = ctx.rd32(HANDLES);
    let stderr = ctx.rd32(handles.wrapping_add(8));
    ctx.host().win32.write_file(stderr, text.as_bytes());
    end_program(ctx, code)
}

/// The command line (`GetCommandLineA`).
fn command_line(ctx: &mut Ctx) -> u32 {
    let mut host = ctx.host();
    let heap = &mut *host.heap;
    let (at, text) = host.win32.get_command_line(heap);
    drop(host);
    ctx.host_wr_bytes(at, &text);
    at
}

fn is_space(ctx: &Ctx, c: u8) -> bool {
    ctx.rd8(CLASSES + c.wrapping_add(1) as u32) & SPACE != 0
}

/// Where the arguments start in the command line at `p`: after the first word and the white
/// space that follows it.
fn skip_program(ctx: &Ctx, mut p: u32) -> u32 {
    let space = |p| {
        let c = ctx.rd8(p);
        (is_space(ctx, c), c)
    };
    while let (false, 1..) = space(p) {
        p = p.wrapping_add(1);
    }
    while space(p).0 {
        p = p.wrapping_add(1);
    }
    p
}

/// Guest `0x48e7d7`: prepares the thread's record and the standard handles, and learns about the
/// process: its environment, its path, its arguments and the version of Windows. `dll` is 0: the
/// rest of the original is for a DLL. Returns 1. (Without a record the program ends.)
#[port(
    0x48e7d7,
    frame = 0x10c,
    abi = "eax=dll:u32, edx=record:u32 -> eax",
    check = 0x53a6_811c,
    clobbers = "ebx, edx, eflags",
    resumable
)]
pub fn init_process(ctx: &mut Resumable, dll: u32, record: u32) -> u32 {
    ctx.wr32(DLL, dll);
    let record = init_thread(ctx, record);
    ctx.wr32(THREAD_RECORD, record);
    if record == 0 {
        ctx.exit_process(1);
    }
    open_std_handles(ctx);
    let mut host = ctx.host();
    let heap = &mut *host.heap;
    let environment = host.win32.get_environment_strings(heap);
    drop(host);
    ctx.host_wr_bytes(environment, &[0; rl_host::win32::ENVIRONMENT_SIZE]);
    ctx.wr32(ENVIRONMENT, environment);
    let path = ctx.sp().wrapping_sub(0x10c);
    let (_, text) = ctx.host().win32.get_module_file_name(PATH_SIZE);
    ctx.host_wr_bytes(path, &text);
    let program = strdup(ctx, path);
    ctx.wr32(PROGRAM, program);
    let line = command_line(ctx);
    let line = strdup(ctx, line);
    let arguments = skip_program(ctx, line);
    ctx.wr32(ARGUMENTS, arguments);
    let version = ctx.host().win32.get_version();
    ctx.wr16(VERSION, version as u16);
    ctx.wr8(VERSION_HIGH, (version >> 24) as u8);
    ctx.wr8(VERSION_BUILD, (version >> 16) as u8 & 0xf);
    1
}

/// Guest `0x490de8`: prepares the thread's record at `record`. Returns it, or 0 for none. (The
/// original then allocates one; its callers in a program without threads always give one.)
#[port(0x490de8, frame = 0xc, abi = "eax=record:u32 -> eax", check = 0x6211_a7c3, clobbers = "eflags")]
pub fn init_thread(ctx: &mut Ctx, record: u32) -> u32 {
    if record == 0 {
        return 0;
    }
    ctx.wr32(record.wrapping_add(RECORD_FLAG), 1);
    let thread = ctx.host().win32.get_current_thread_id();
    ctx.wr32(record.wrapping_add(RECORD_THREAD), thread);
    record
}

/// Guest `0x48fc83`: makes the handle table, with the three standard handles.
#[port(0x48fc83, frame = 0x8, abi = "", check = 0x7ab7_e68b, clobbers = "eax, eflags")]
pub fn open_std_handles(ctx: &mut Ctx) {
    ctx.wr32(NHANDLES, 0);
    ctx.wr32(HANDLES, 0);
    for id in STD_HANDLES {
        let h = ctx.host().win32.get_std_handle(id);
        alloc_fd(ctx, h);
    }
}

/// Guest `0x4910bb` (`strdup`): a copy of the string `s`, in a block of its own; 0 without memory.
#[port(0x4910bb, frame = 0x10, abi = "eax=s:u32 -> eax", check = 0xf2ef_b562, clobbers = "eflags")]
pub fn strdup(ctx: &mut Ctx, s: u32) -> u32 {
    let mut text = Vec::new();
    loop {
        let c = ctx.rd8(s.wrapping_add(text.len() as u32));
        text.push(c);
        if c == 0 {
            break;
        }
    }
    let copy = malloc(ctx, text.len() as u32);
    if copy != 0 {
        ctx.wr_bytes(copy, &text);
    }
    copy
}

/// Guest `0x491100`: runs the start-up routines not run yet, up to priority `limit`: the lowest
/// first, the last one of several.
#[port(0x491100, frame = 0x14, abi = "eax=limit:u8", check = 0x44c7_7112, clobbers = "eax, ecx, eflags", resumable)]
pub fn run_initialisers(ctx: &mut Resumable, limit: u8) {
    loop {
        let (mut best, mut least) = (None, limit);
        for e in INITIALISERS.step_by(6) {
            if ctx.rd8(e) != DONE {
                let priority = ctx.rd8(e + 1);
                if priority <= least {
                    (best, least) = (Some(e), priority);
                }
            }
        }
        let Some(e) = best else { return };
        let f = ctx.rd32(e + 2);
        if f != 0 {
            // EDX, below the registers saved at the entry.
            ctx.frame(4, |ctx| ctx.call(f, Regs { eax: f, ..Regs::default() }, &[]));
        }
        ctx.wr8(e, DONE);
    }
}

/// Guest `0x49114b`: runs the exit routines not run yet, of priority `min` and up: the highest
/// first, the last one of several. Those above `max` are only marked as run.
#[port(0x49114b, frame = 0x10, abi = "eax=min:u8, edx=max:u8", check = 0x114e_e4cb, clobbers = "eax, ecx, edx, eflags")]
pub fn run_finalisers(ctx: &mut Ctx, min: u8, max: u8) {
    loop {
        let (mut best, mut most) = (None, min);
        for e in FINALISERS.step_by(6) {
            if ctx.rd8(e) != DONE {
                let priority = ctx.rd8(e + 1);
                if priority >= most {
                    (best, most) = (Some(e), priority);
                }
            }
        }
        let Some(e) = best else { return };
        let f = ctx.rd32(e + 2);
        if most <= max && f != 0 {
            // EDX, below the registers saved at the entry.
            ctx.frame(4, |ctx| ctx.call(f, Regs { eax: f, ..Regs::default() }, &[]));
        }
        ctx.wr8(e, DONE);
    }
}

/// Guest `0x48e564`: from here on floating-point numbers can be printed and read.
#[port(0x48e564, abi = "", check = 0x9aed_7b9a)]
pub fn enable_float_io(ctx: &mut Ctx) {
    ctx.wr32(FLOAT_PRINT_PTR, FLOAT_PRINT);
    ctx.wr32(FLOAT_READ_PTR, FLOAT_READ);
}

/// Guest `0x48e5c3`: looks for an FPU, unless one was found before, and resets it
/// ([`reset_fpu`]).
#[port(0x48e5c3, frame = 0x4, abi = "eax=eax:u32 -> eax", check = 0x91c4_69eb, clobbers = "eflags")]
pub fn find_fpu(ctx: &mut Ctx, eax: u32) -> u32 {
    let found = ctx.rd8(FPU_FOUND);
    let eax = (eax & !0xff00) | u32::from(found) << 8;
    if found != 0 {
        return eax;
    }
    ctx.wr8(FPU_USED, 0);
    let eax = reset_fpu(ctx);
    if ctx.rd8(FPU_KEPT) == 0 {
        ctx.wr8(FPU_FOUND, eax as u8);
        ctx.wr8(FPU_USED, eax as u8);
    }
    eax
}

/// Guest `0x48e588`: resets the FPU ([`reset_fpu_to`]) to the program's control word; if it is in
/// use, sets the routines that save and load its state.
#[port(0x48e588, frame = 0x8, abi = "-> eax", check = 0xc0f6_5d53, clobbers = "eflags")]
pub fn reset_fpu(ctx: &mut Ctx) -> u32 {
    if ctx.rd8(FPU_USED) != 0 {
        ctx.wr32(FPU_SAVE_PTR, FPU_SAVE);
        ctx.wr32(FPU_LOAD_PTR, FPU_LOAD);
    }
    let word = ctx.rd16(CONTROL_WORD);
    reset_fpu_to(ctx, word.into())
}

/// Guest `0x4903a6`: resets the FPU, with control word `word`. Returns its kind in AL: 3, a 387 or
/// later, as its infinities have a sign; AH is the upper half of the status word after that test.
#[port(0x4903a6, abi = "eax=word:u32 -> eax", check = 0x6cd8_6e22, clobbers = "eflags")]
pub fn reset_fpu_to(ctx: &mut Ctx, word: u32) -> u32 {
    ctx.set_fpu(&Fpu { cw: word as u16, ..Fpu::default() });
    (word & 0xffff_0000) | 0x103
}

/// Guest `0x4921dc`: divides two numbers that the first Pentiums divide wrong; on such an FPU sets
/// a bit of [`FPU_FLAWS`].
#[port(0x4921dc, abi = "", check = 0x349d_00fb, clobbers = "eax, eflags")]
pub fn check_division(ctx: &mut Ctx) {
    if ctx.rd8(FPU_USED) < 3 {
        return;
    }
    let (x, y) = (4195835.0f64, 3145727.0f64);
    let error = x - (x / y) * y;
    let limit = f64::from_bits(ctx.rd32(DIVISION_LIMIT) as u64 | (ctx.rd32(DIVISION_LIMIT + 4) as u64) << 32);
    let mut f = ctx.fpu();
    f.set_cc(F80::from_f64(error).compare(F80::from_f64(limit)).cc());
    ctx.set_fpu(&f);
    if error > limit {
        let flaws = ctx.rd8(FPU_FLAWS);
        ctx.wr8(FPU_FLAWS, flaws | 1);
    }
}

/// Guest `0x49119a`: puts the standard streams on the list of open ones. Without memory for a node,
/// tries once more and then ends the program with a message.
#[port(0x49119a, frame = 0xc, abi = "", check = 0x755b_f185, clobbers = "eax, eflags", resumable)]
pub fn open_std_streams(ctx: &mut Resumable) {
    let mode = ctx.rd8(STDERR_MODE) & 0xf8;
    ctx.wr8(STDERR_MODE, mode | 4);
    let mut stream = STD_STREAMS;
    while ctx.rd32(stream + STREAM_FLAGS) != 0 {
        let mut node = malloc(ctx, 8);
        if node == 0 {
            node = malloc(ctx, 8);
        }
        if node == 0 {
            fatal_error(ctx, NO_MEMORY, 1);
        }
        let next = ctx.rd32(STREAMS);
        ctx.wr32(node.wrapping_add(4), stream);
        ctx.wr32(STREAMS, node);
        ctx.wr32(node, next);
        stream += STREAM_SIZE;
    }
    ctx.wr32(FREE_STREAMS, 0);
}

/// Guest `0x491211`: closes every stream ([`close_streams`]) and frees the free nodes
/// (`0x48ea3f`).
#[port(0x491211, abi = "", check = 0x9f3c_2895, clobbers = "eax, eflags")]
pub fn close_all_streams(ctx: &mut Ctx) {
    close_streams(ctx, 0);
    super::heap::__port_entry_free_list(ctx);
}

/// Guest `0x491222`: closes the open streams but the first `first` standard ones. The files of the
/// standard streams stay open. Returns how many.
#[port(0x491222, frame = 0x10, abi = "eax=first:u32 -> eax", check = 0xa214_265b, clobbers = "eflags")]
pub fn close_streams(ctx: &mut Ctx, first: u32) -> u32 {
    let first = STD_STREAMS.wrapping_add(first.wrapping_mul(STREAM_SIZE));
    let mut n = 0;
    let mut node = ctx.rd32(STREAMS);
    while node != 0 {
        let (next, stream) = (ctx.rd32(node), ctx.rd32(node + 4));
        node = next;
        // 0x40: opened by the program; 8: a temporary file.
        let standard = ctx.rd8(stream + STREAM_FLAGS + 1) & 0x48 == 0;
        if standard && stream < first {
            continue;
        }
        let close = !(standard && stream < STD_STREAMS_USED_END);
        close_and_release(ctx, stream, close as u32);
        n += 1;
    }
    n
}

/// Guest `0x491050`: ends the threads: frees their records ([`free_thread_records`]). (The original
/// also closes the locks and frees the thread storage, which a program without threads never made.)
#[port(0x491050, frame = 0x8, abi = "", check = 0xd583_66a0, clobbers = "eax, eflags")]
pub fn end_threads(ctx: &mut Ctx) {
    free_thread_records(ctx);
}

/// Guest `0x491dd2`: frees the list of threads' records.
#[port(0x491dd2, frame = 0xc, abi = "", check = 0xa407_a642, clobbers = "eax, eflags")]
pub fn free_thread_records(ctx: &mut Ctx) {
    let mut node = ctx.rd32(THREADS);
    while node != 0 {
        let (next, owned) = (ctx.rd32(node), ctx.rd32(node + 0xc));
        if owned != 0 {
            let record = ctx.rd32(node + 8);
            free(ctx, record);
        }
        free(ctx, node);
        node = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crt::heap::tests::enable;
    use crate::port::testing::FlatBackend;

    const TEXT: u32 = 0x0055_0000;

    /// The character classes: a space and a tab are white space.
    fn classes(ctx: &mut Ctx) {
        for c in *b" \t" {
            ctx.wr8(CLASSES + c as u32 + 1, SPACE);
        }
    }

    /// Records (state, priority, routine) at the start of a routine table.
    fn table(ctx: &mut Ctx, at: u32, records: &[(u8, u8, u32)]) {
        for (e, (state, priority, f)) in (at..).step_by(6).zip(records) {
            ctx.wr8(e, *state);
            ctx.wr8(e + 1, *priority);
            ctx.wr32(e + 2, *f);
        }
    }

    fn states(ctx: &Ctx, at: std::ops::Range<u32>) -> Vec<u8> {
        at.step_by(6).map(|e| ctx.rd8(e)).collect()
    }

    /// Three routines whose order shows: 0x49144b sets `_amblksiz`, 0x48e564 the float pointers,
    /// 0x491dd2 frees what is on the threads' list.
    #[test]
    fn initialisers_run_once_up_to_the_limit() {
        let mut b = FlatBackend::default();
        let mut ctx = b.resumable_ctx();
        let mut ctx = Resumable::enter(&mut ctx);
        table(&mut ctx, INITIALISERS.start, &[(0, 0x20, 0x48e564), (0, 1, 0), (2, 0, 0x49144b), (0, 0x40, 0x49144b)]);
        ctx.wr8(INITIALISERS.start + 24, DONE);
        run_initialisers(&mut ctx, 1);
        assert_eq!(states(&ctx, INITIALISERS), [0, 2, 2, 0, 2], "only the one of priority 1");
        assert_eq!((ctx.rd32(FLOAT_PRINT_PTR), ctx.rd32(0x499478)), (0, 0), "one marked as run stays so");
        run_initialisers(&mut ctx, 0x20);
        assert_eq!((ctx.rd32(FLOAT_PRINT_PTR), ctx.rd32(0x499478)), (FLOAT_PRINT, 0));
        run_initialisers(&mut ctx, 0xff);
        assert_eq!((ctx.rd32(0x499478), states(&ctx, INITIALISERS)), (0x8000, vec![2; 5]));
    }

    #[test]
    fn finalisers_above_the_limit_are_skipped() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        table(&mut ctx, FINALISERS.start, &[(0, 0x30, 0x48e564), (0, 0x10, 0x49144b)]);
        run_finalisers(&mut ctx, 0x10, 0x20);
        assert_eq!((ctx.rd32(FLOAT_PRINT_PTR), ctx.rd32(0x499478)), (0, 0x8000));
        assert_eq!(states(&ctx, FINALISERS), [2, 2], "marked as run all the same");
        table(&mut ctx, FINALISERS.start, &[(0, 0x30, 0x48e564), (0, 0x10, 0)]);
        run_finalisers(&mut ctx, 0x20, 0xff);
        assert_eq!(ctx.rd32(FLOAT_PRINT_PTR), FLOAT_PRINT);
        assert_eq!(states(&ctx, FINALISERS), [2, 0], "one below the least is left");
    }

    #[test]
    fn the_program_is_skipped_in_the_command_line() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        classes(&mut ctx);
        for (line, at) in [(&b"GAME.EXE\0"[..], 8), (b"GAME.EXE \t -x y\0", 11), (b"\0", 0), (b" a\0", 1)] {
            ctx.wr_bytes(TEXT, line);
            assert_eq!(skip_program(&ctx, TEXT), TEXT + at);
        }
    }

    #[test]
    fn the_process_is_prepared() {
        let mut b = FlatBackend::default();
        let mut ctx = b.resumable_ctx();
        let mut ctx = Resumable::enter(&mut ctx);
        enable(&mut ctx);
        classes(&mut ctx);
        for p in [0x499100, 0x499104] {
            ctx.wr32(p, 0x48e7cc);
        }
        assert_eq!(init_process(&mut ctx, 0, TEXT), 1);
        assert_eq!(
            (ctx.rd32(THREAD_RECORD), ctx.rd32(TEXT + RECORD_FLAG), ctx.rd32(TEXT + RECORD_THREAD)),
            (TEXT, 1, 1)
        );
        let handles = ctx.rd32(HANDLES);
        let handles: Vec<u32> = (0..ctx.rd32(NHANDLES)).map(|i| ctx.rd32(handles + 4 * i)).collect();
        assert_eq!(handles, STD_HANDLES);
        assert_eq!(ctx.host_cstr(ctx.rd32(PROGRAM)), "C:\\RISING\\RISING.EXE");
        assert_eq!(ctx.host_cstr(ctx.rd32(ARGUMENTS)), "", "no arguments");
        assert_eq!(ctx.rd8(ctx.rd32(ARGUMENTS) - 1), b'E');
        assert_ne!(ctx.rd32(ENVIRONMENT), 0);
        assert_eq!((ctx.rd16(VERSION), ctx.rd8(VERSION_HIGH), ctx.rd8(VERSION_BUILD)), (0x0a04, 0xc0, 0));
    }

    #[test]
    fn the_fpu_is_found_once() {
        let mut b = FlatBackend::default();
        b.fpu.cw = 0;
        let mut ctx = b.ctx();
        ctx.wr16(CONTROL_WORD, 0x127f);
        let limit = 1e-9f64.to_bits();
        ctx.wr32(DIVISION_LIMIT, limit as u32);
        ctx.wr32(DIVISION_LIMIT + 4, (limit >> 32) as u32);
        assert_eq!(find_fpu(&mut ctx, 0x1234_5678), 0x103);
        assert_eq!((ctx.rd8(FPU_FOUND), ctx.rd8(FPU_USED), ctx.rd32(FPU_SAVE_PTR)), (3, 3, 0));
        assert_eq!(ctx.fpu(), Fpu { cw: 0x127f, ..Fpu::default() });
        assert_eq!(find_fpu(&mut ctx, 0x1234_5678), 0x1234_0378);
        check_division(&mut ctx);
        assert_eq!(ctx.rd8(FPU_FLAWS), 0);
        reset_fpu(&mut ctx);
        assert_eq!((ctx.rd32(FPU_SAVE_PTR), ctx.rd32(FPU_LOAD_PTR)), (FPU_SAVE, FPU_LOAD));
    }

    #[test]
    fn the_standard_streams_are_listed_and_closed() {
        let mut b = FlatBackend::default();
        let mut ctx = b.resumable_ctx();
        let mut ctx = Resumable::enter(&mut ctx);
        enable(&mut ctx);
        for i in 0..3 {
            ctx.wr32(STD_STREAMS + i * STREAM_SIZE + STREAM_FLAGS, 1);
        }
        ctx.wr8(STDERR_MODE, 2);
        open_std_streams(&mut ctx);
        assert_eq!(ctx.rd8(STDERR_MODE), 4);
        let nodes: Vec<u32> =
            std::iter::successors(Some(ctx.rd32(STREAMS)), |n| Some(ctx.rd32(*n))).take_while(|n| *n != 0).collect();
        let streams: Vec<u32> = nodes.iter().map(|n| ctx.rd32(n + 4)).collect();
        assert_eq!(streams, [2, 1, 0].map(|i| STD_STREAMS + i * STREAM_SIZE), "the last one first");
        // Closed already (no flags), so only the lists change.
        for s in &streams {
            ctx.wr32(s + STREAM_FLAGS, 0);
        }
        assert_eq!(close_streams(&mut ctx, 1), 2, "the first one is kept");
        assert_eq!((ctx.rd32(STREAMS), ctx.rd32(nodes[2])), (nodes[2], 0));
        assert_eq!((ctx.rd32(FREE_STREAMS), ctx.rd32(nodes[1])), (nodes[1], nodes[0]));
    }

    #[test]
    fn start_prepares_and_ends_the_program() {
        let mut b = FlatBackend::default();
        let mut ctx = b.resumable_ctx();
        enable(&mut ctx);
        classes(&mut ctx);
        for p in [0x4990d0, 0x4990d4, 0x499100, 0x499104] {
            ctx.wr32(p, 0x48e7cc);
        }
        // No port at this address: WinMain returns 0 and start exits with it.
        ctx.wr32(WIN_MAIN_PTR, 0x7a00_0000);
        let r = {
            let mut res = Resumable::enter(&mut ctx);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| start(&mut res, 1, 2)))
        };
        let e = r.unwrap_err();
        let msg = e.downcast_ref::<String>().map(String::as_str).unwrap_or("");
        assert!(msg.contains("exit with 0"), "{msg}");
        assert_eq!(ctx.rd32(WIN_MAIN_PTR), 0x7a00_0000);
        assert_eq!(ctx.rd32(STACK_LOW), ctx.sp() + 4);
    }

    #[test]
    fn a_missing_thread_record_ends_the_program() {
        let mut b = FlatBackend::default();
        let mut ctx = b.resumable_ctx();
        let r = {
            let mut res = Resumable::enter(&mut ctx);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| init_process(&mut res, 0, 0)))
        };
        let e = r.unwrap_err();
        let msg = e.downcast_ref::<String>().map(String::as_str).unwrap_or("");
        assert!(msg.contains("exit with 1"), "{msg}");
        assert_eq!(ctx.rd32(THREAD_RECORD), 0);
        assert_eq!(init_thread(&mut ctx, 0), 0);
    }

    #[test]
    fn standard_streams_without_memory_end_the_program() {
        let mut b = FlatBackend::default();
        let mut ctx = b.resumable_ctx();
        ctx.wr32(crate::crt::heap::LOCK, 0x48e7cc);
        ctx.wr32(crate::crt::heap::UNLOCK, 0x48e7cc);
        ctx.wr32(HANDLES, TEXT + 0x100);
        ctx.wr32(STD_STREAMS + STREAM_FLAGS, 1);
        ctx.wr_bytes(NO_MEMORY, b"no memory\0");
        let r = {
            let mut res = Resumable::enter(&mut ctx);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open_std_streams(&mut res)))
        };
        let e = r.unwrap_err();
        let msg = e.downcast_ref::<String>().map(String::as_str).unwrap_or("");
        assert!(msg.contains("exit with 1"), "{msg}");
        assert_eq!(ctx.rd32(STREAMS), 0);
    }

    #[test]
    fn close_all_closes_the_lists_and_division_check_sets_the_flaw() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        ctx.wr32(STREAMS, 0);
        ctx.wr32(FREE_STREAMS, 0);
        close_all_streams(&mut ctx);
        assert_eq!((ctx.rd32(STREAMS), ctx.rd32(FREE_STREAMS)), (0, 0));
        ctx.wr8(FPU_USED, 0);
        check_division(&mut ctx);
        assert_eq!(ctx.rd8(FPU_FLAWS), 0);
        ctx.wr8(FPU_USED, 3);
        let limit = (-1.0f64).to_bits();
        ctx.wr32(DIVISION_LIMIT, limit as u32);
        ctx.wr32(DIVISION_LIMIT + 4, (limit >> 32) as u32);
        check_division(&mut ctx);
        assert_eq!(ctx.rd8(FPU_FLAWS), 1);
    }

    #[test]
    fn thread_records_are_freed() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        enable(&mut ctx);
        let (record, node) = (malloc(&mut ctx, 0x20), malloc(&mut ctx, 0x10));
        ctx.wr32(node, 0);
        ctx.wr32(node + 8, record);
        ctx.wr32(node + 0xc, 1);
        ctx.wr32(THREADS, node);
        end_threads(&mut ctx);
        // Freed blocks lose the low bit of their length.
        assert_eq!(ctx.rd32(record - 4) & 1, 0);
        assert_eq!(malloc(&mut ctx, 0x20), record);
    }
}
