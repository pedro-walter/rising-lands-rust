//! The C runtime's console keyboard and screen (`getch`, `putch`), which reads of file 0 use
//! when it is an unbuffered device (see [`super::stdio::fill_buffer`]). The game never reads
//! it; the host has no console (its console imports succeed and write nothing).
//!
//! Keys come from `ReadConsoleInputA` on `conin$` (opened on first use, as `conout$` is for
//! output). A key without a character (or an enhanced one) gives 0 and then its scan code; a
//! repeat count gives the character that many times. That state lives in `0x499488` (1: repeats
//! pending, 2: a scan code pending) and `0x5223c8`.. (scan code, character, repeats left).

use crate::port::{Ctx, Mem, Regs, port};

const LOCK: u32 = 0x0049_90d0;
const UNLOCK: u32 = 0x0049_90d4;
/// The console-file test and the console's own `getch` and `putch` hooks: null in this build.
const CONSOLE_FIND: u32 = 0x0049_9328;
const GETCH_HOOK: u32 = 0x0049_935c;
const PUTCH_HOOK: u32 = 0x0049_9364;
/// A character pushed back by `ungetch` (0: none).
const UNGOT: u32 = 0x0049_9080;
/// The console input and output handles (-1 until opened) and their names.
const CONIN: u32 = 0x0049_9480;
const CONOUT: u32 = 0x0049_9484;
const CONIN_NAME: u32 = 0x0049_5828;
const CONOUT_NAME: u32 = 0x0049_582f;
/// Key reading state.
const KEY_STATE: u32 = 0x0049_9488;
const KEY_SCAN: u32 = 0x0052_23c8;
const KEY_CHAR: u32 = 0x0052_23cc;
const KEY_REPEAT: u32 = 0x0052_23d0;

const NONE: u32 = 0xffff_ffff;

fn call_ptr(ctx: &mut Ctx, global: u32, regs: Regs) -> Regs {
    let f = ctx.rd32(global);
    ctx.call(f, regs, &[])
}

/// Guest `0x4912d3`: `getche`: [`getch`], echoed with [`putch`] unless it was a pushed-back
/// character.
#[port(0x4912d3, abi = "-> eax", check = 0x6927_e655, clobbers = "eflags")]
pub fn getche(ctx: &mut Ctx) -> u32 {
    let pending = ctx.rd32(UNGOT);
    let c = getch(ctx);
    if c != NONE && pending == 0 {
        putch(ctx, c);
    }
    c
}

/// Guest `0x491f23`: `getch`: the pushed-back character if any, else a key from the console
/// read in raw mode (the console mode is restored afterwards).
#[port(0x491f23, abi = "-> eax", check = 0xb76b_5591, clobbers = "eflags")]
pub fn getch(ctx: &mut Ctx) -> u32 {
    let v = ctx.rd32(UNGOT);
    if v != 0 {
        ctx.wr32(UNGOT, 0);
        return v;
    }
    let hook = ctx.rd32(GETCH_HOOK);
    if hook != 0 {
        let c = call_ptr(ctx, CONSOLE_FIND, Regs::default()).eax;
        return ctx.call(hook, Regs { eax: c, ..Regs::default() }, &[]).eax;
    }
    // Four saved registers, then the console mode.
    ctx.with_stack(0x14, |ctx, mode_at| {
        call_ptr(ctx, LOCK, Regs::default());
        let h = conin(ctx);
        let (_, mode) = ctx.host().win32.get_console_mode(h);
        if let Some(m) = mode {
            ctx.host_wr_bytes(mode_at, &m.to_le_bytes());
        }
        ctx.host().win32.set_console_mode(h, 0);
        let c = read_key(ctx, h);
        let saved = ctx.rd32(mode_at);
        ctx.host().win32.set_console_mode(h, saved);
        call_ptr(ctx, UNLOCK, Regs::default());
        c
    })
}

/// Guest `0x491cda`: the console input handle (opening the console first).
#[port(0x491cda, abi = "-> eax", check = 0x2017_2961, clobbers = "eflags")]
pub fn conin(ctx: &mut Ctx) -> u32 {
    open_console(ctx);
    ctx.rd32(CONIN)
}

/// Guest `0x491ce5`: the console output handle (opening the console first).
#[port(0x491ce5, abi = "-> eax", check = 0xb1a1_43fe, clobbers = "eflags")]
pub fn conout(ctx: &mut Ctx) -> u32 {
    open_console(ctx);
    ctx.rd32(CONOUT)
}

/// Guest `0x491c71`: opens `conin$` for reading and `conout$` for writing (`CreateFileA`,
/// existing files) when not open yet, under lock 0.
#[port(0x491c71, abi = "", check = 0x6d01_347b, clobbers = "eax, eflags")]
pub fn open_console(ctx: &mut Ctx) {
    call_ptr(ctx, LOCK, Regs::default());
    if ctx.rd32(CONIN) == NONE {
        let name = ctx.host_cstr(CONIN_NAME);
        let h = ctx.host().win32.create_file(&name, 0x8000_0000, 1, 3, 0x80);
        ctx.wr32(CONIN, h);
    }
    if ctx.rd32(CONOUT) == NONE {
        let name = ctx.host_cstr(CONOUT_NAME);
        let h = ctx.host().win32.create_file(&name, 0x4000_0000, 2, 3, 0x80);
        ctx.wr32(CONOUT, h);
    }
    call_ptr(ctx, UNLOCK, Regs::default());
}

/// Guest `0x491e18`: the next key code from console input `h` (see the module notes): a
/// character, or 0 then a scan code. -1 when the console cannot be read.
#[port(0x491e18, abi = "eax=h:u32 -> eax", check = 0x7773_eb2d, clobbers = "eflags")]
pub fn read_key(ctx: &mut Ctx, h: u32) -> u32 {
    match ctx.rd32(KEY_STATE) {
        1 => {
            let left = ctx.rd32(KEY_REPEAT).wrapping_sub(1);
            let c = ctx.rd32(KEY_CHAR);
            ctx.wr32(KEY_REPEAT, left);
            if c == 0 {
                ctx.wr32(KEY_STATE, 2);
            } else if left == 0 {
                ctx.wr32(KEY_STATE, 0);
            }
            return ctx.rd32(KEY_CHAR);
        }
        2 => {
            let more = u32::from(ctx.rd32(KEY_REPEAT) != 0);
            ctx.wr32(KEY_STATE, more);
            return ctx.rd32(KEY_SCAN);
        }
        _ => {}
    }
    // Four saved registers, then the input record (0x14 bytes) and the count read.
    ctx.with_stack(0x28, |ctx, rec| {
        loop {
            let (r, bytes, n) = ctx.host().win32.read_console_input(h, 1);
            ctx.host_wr_bytes(rec, &bytes);
            if let Some(n) = n {
                ctx.host_wr_bytes(rec + 0x14, &n.to_le_bytes());
            }
            if r == 0 {
                return NONE;
            }
            if is_key_down(ctx, rec) == 0 {
                continue;
            }
            ctx.wr32(KEY_REPEAT, u32::from(ctx.rd16(rec + 8)).wrapping_sub(1));
            ctx.wr32(KEY_CHAR, u32::from(ctx.rd8(rec + 0xe)));
            if ctx.rd8(rec + 0x11) & 1 != 0 || ctx.rd32(KEY_CHAR) == 0 {
                let scan = u32::from(ctx.rd16(rec + 0xc));
                ctx.wr32(KEY_CHAR, 0);
                ctx.wr32(KEY_STATE, 2);
                ctx.wr32(KEY_SCAN, scan);
            } else if ctx.rd32(KEY_REPEAT) != 0 {
                ctx.wr32(KEY_STATE, 1);
            }
            return ctx.rd32(KEY_CHAR);
        }
    })
}

/// Guest `0x491c45`: 1 when the console input record at `rec` is a key press of a key other
/// than shift, control and alt (virtual keys 0x10..=0x12), else 0.
#[port(0x491c45, abi = "eax=rec:u32 -> eax", check = 0x333d_bce2, clobbers = "eflags")]
pub fn is_key_down(ctx: &mut Ctx, rec: u32) -> u32 {
    if ctx.rd16(rec) == 1 && ctx.rd32(rec + 4) != 0 {
        let key = ctx.rd16(rec + 0xa);
        if !(0x10..=0x12).contains(&key) {
            return 1;
        }
    }
    0
}

/// Guest `0x491f99`: `putch(c)`: writes the byte to the console (`WriteConsoleA`) under lock
/// 1. Returns `c`.
#[port(0x491f99, abi = "eax=c:u32 -> eax", check = 0x5b2d_9656, clobbers = "eflags")]
pub fn putch(ctx: &mut Ctx, c: u32) -> u32 {
    // Three saved registers, then the count written and the byte.
    ctx.with_stack(0x14, |ctx, local| {
        ctx.wr8(local + 4, c as u8);
        let hook = ctx.rd32(PUTCH_HOOK);
        if hook != 0 {
            let r = call_ptr(ctx, CONSOLE_FIND, Regs { eax: 1, edx: c, ebx: c, ..Regs::default() }).eax;
            ctx.call(hook, Regs { eax: r, edx: c, ebx: c, ..Regs::default() }, &[]);
            return c;
        }
        call_ptr(ctx, LOCK, Regs { eax: 1, ebx: c, ..Regs::default() });
        let h = conout(ctx);
        let data = ctx.host_bytes(local + 4, 1);
        let (_, n) = ctx.host().win32.write_console(h, &data);
        if let Some(n) = n {
            ctx.host_wr_bytes(local, &n.to_le_bytes());
        }
        call_ptr(ctx, UNLOCK, Regs { eax: 1, ebx: c, ..Regs::default() });
        c
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn keys_repeat_and_scan_codes() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        // A pushed-back character comes first and is not echoed.
        ctx.wr32(UNGOT, b'q' as u32);
        assert_eq!(getche(&mut ctx), b'q' as u32);
        assert_eq!(ctx.rd32(UNGOT), 0);
        // Pending repeats, then a pending scan code.
        ctx.wr32(KEY_STATE, 1);
        ctx.wr32(KEY_CHAR, b'a' as u32);
        ctx.wr32(KEY_REPEAT, 2);
        assert_eq!(read_key(&mut ctx, 0), b'a' as u32);
        assert_eq!(ctx.rd32(KEY_STATE), 1);
        assert_eq!(read_key(&mut ctx, 0), b'a' as u32);
        assert_eq!(ctx.rd32(KEY_STATE), 0);
        ctx.wr32(KEY_STATE, 1);
        ctx.wr32(KEY_CHAR, 0);
        assert_eq!(read_key(&mut ctx, 0), 0);
        assert_eq!(ctx.rd32(KEY_STATE), 2);
        ctx.wr32(KEY_SCAN, 0x3b);
        assert_eq!(read_key(&mut ctx, 0), 0x3b);
        // Records: the host writes none, so the record left on the stack is read.
        // Below the return address of the direct call.
        let rec = ctx.sp() - 4 - 0x28;
        ctx.wr16(rec, 1);
        ctx.wr32(rec + 4, 1);
        ctx.wr16(rec + 8, 3);
        ctx.wr16(rec + 0xa, 0x41);
        ctx.wr16(rec + 0xc, 0x1e);
        ctx.wr8(rec + 0xe, b'a');
        ctx.wr8(KEY_STATE, 0);
        assert_eq!(read_key(&mut ctx, 0), b'a' as u32);
        assert_eq!((ctx.rd32(KEY_STATE), ctx.rd32(KEY_REPEAT)), (1, 2));
        ctx.wr8(rec + 0xe, 0);
        ctx.wr32(KEY_STATE, 0);
        assert_eq!(read_key(&mut ctx, 0), 0);
        assert_eq!((ctx.rd32(KEY_STATE), ctx.rd32(KEY_SCAN)), (2, 0x1e));
        for (kind, down, key, want) in [(1, 1, 0x41, 1), (2, 1, 0x41, 0), (1, 0, 0x41, 0), (1, 1, 0x11, 0)] {
            ctx.wr16(rec, kind);
            ctx.wr32(rec + 4, down);
            ctx.wr16(rec + 0xa, key);
            assert_eq!(is_key_down(&mut ctx, rec), want);
        }
    }

    #[test]
    fn getch_opens_the_console_and_echoes() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        ctx.wr32(CONIN, NONE);
        ctx.wr32(CONOUT, NONE);
        ctx.wr_bytes(CONIN_NAME, b"conin$\0conout$\0");
        // `getche` calls `getch` (each call reserves its return address), whose 0x14-byte frame
        // holds the call of `read_key`, whose record is in its 0x28-byte frame.
        let rec = ctx.sp() - 4 - 4 - 0x14 - 4 - 0x28;
        ctx.wr16(rec, 1);
        ctx.wr32(rec + 4, 1);
        ctx.wr16(rec + 8, 1);
        ctx.wr16(rec + 0xa, 0x41);
        ctx.wr8(rec + 0xe, b'z');
        assert_eq!(getche(&mut ctx), b'z' as u32);
        assert_eq!(ctx.rd32(CONIN), NONE, "the host has no console files");
        assert_eq!(putch(&mut ctx, 7), 7);
    }
}
