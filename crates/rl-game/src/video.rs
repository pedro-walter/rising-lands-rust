//! The game view's DirectDraw surfaces (blits, locks, release) and the view centring.
//!
//! The DirectDraw calls go to the host ([`rl_host::ddraw`]); each leaves below the frame what the
//! original's call pushes ([`Ctx::push_residue`]).

use crate::layout::TICK_COUNTER;
use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, VIEW_H, VIEW_LIMIT_0, VIEW_LIMIT_1, VIEW_W};
use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE};
use crate::layout::video::*;
use crate::port::{Ctx, Mem, port};
use rl_host::ddraw::{NewSurface, Rect};

/// `Restore` of `surface`.
fn restore(ctx: &mut Ctx, surface: u32) -> u32 {
    ctx.push_residue(&[surface]);
    ctx.host().ddraw.restore(surface)
}

/// `Release` of `object`.
fn release(ctx: &mut Ctx, object: u32) {
    ctx.push_residue(&[object]);
    ctx.host().ddraw.release(object);
}

/// `IsLost`, then `Restore` when the surface was lost (the result of `Restore` is ignored).
fn restore_if_lost(ctx: &mut Ctx, surface: u32) {
    ctx.push_residue(&[surface]);
    if ctx.host().ddraw.is_lost(surface) == DDERR_SURFACELOST {
        restore(ctx, surface);
    }
}

/// The blit offset: the signed top byte of the dword at [`VIEW_OFFSET_DWORD`], times 32.
fn view_offset(ctx: &Ctx) -> u32 {
    (((ctx.rd32(VIEW_OFFSET_DWORD) as i32) >> 24) as u32) << 5
}

/// Blits `rect` (on the stack at `at`) of the back surface to the primary surface at `(x, y)`:
/// again while DirectDraw says it is still drawing, after a `Restore` when the surface is lost
/// (which does not retry).
fn blit_primary(ctx: &mut Ctx, x: impl Fn(&Ctx) -> u32, y: impl Fn(&Ctx) -> u32, rect: Rect, at: u32) {
    for (i, v) in rect.iter().enumerate() {
        ctx.wr32(at + 4 * i as u32, *v as u32);
    }
    loop {
        let dst = PRIMARY_SURFACE.get(ctx);
        let src = BACK_SURFACE.get(ctx);
        let (x, y) = (x(ctx), y(ctx));
        ctx.push_residue(&[dst, x, y, src, at, 0x10]);
        let r = ctx.host().ddraw.blt_fast(dst, x, y, src, Some(rect), 0x10);
        if r == 0 {
            return;
        }
        if r == DDERR_SURFACELOST {
            let p = PRIMARY_SURFACE.get(ctx);
            if restore(ctx, p) != 0 {
                return;
            }
        } else if r == DDERR_WASSTILLDRAWING {
            continue;
        }
        return;
    }
}

/// Guest `0x43f14f`: copies the back surface to the primary one with the screen shake: a first
/// pass of the view (shifted down by a shake offset taken from [`SHAKE_TABLE`], which also ages
/// [`SHAKE_AMOUNT`] every second tick), and when `second` is not 0 a second pass of the strip
/// below the view. The rectangles depend on the view limit (0x320 is the large mode).
#[port(0x43f14f, abi = "eax=second:u8", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn present(ctx: &mut Ctx, second: u8) {
    let amount = SHAKE_AMOUNT.get(ctx) as u32;
    let mut shake = 0u32;
    if amount != 0 {
        let idx = SHAKE_INDEX.get(ctx);
        shake = SHAKE_TABLE.get(ctx, idx as u32) as u32 % amount;
        SHAKE_INDEX.set(ctx, idx.wrapping_add(1));
        // The original tests only the low byte of the counter.
        if ctx.rd8(TICK_COUNTER.addr) & 1 == 0 {
            SHAKE_AMOUNT.set(ctx, (amount as u8).wrapping_sub(1));
        }
    }
    let large = VIEW_LIMIT_0.get(ctx) as u32 == 0x320;
    let view_w = (VIEW_W.get(ctx) as u32) << 5;
    let view_h = (VIEW_H.get(ctx) as u32) << 5;
    let rect = if large {
        let v = view_offset(ctx);
        [v, v.wrapping_add(shake), view_w.wrapping_sub(v), view_h.wrapping_sub(v)]
    } else {
        [0, shake, view_w, view_h]
    };
    ctx.with_stack(0x20, |ctx, base| {
        blit_primary(ctx, view_offset, view_offset, rect.map(|v| v as i32), base);
        if second != 0 {
            let rect = if large { [0, 0x220, 0x320, 0x258] } else { [0, 0x220, 0x280, 0x258] };
            blit_primary(ctx, |_| 0, |ctx| (VIEW_H.get(ctx) as u32) << 5, rect, base);
        }
    });
}

/// `DDPCAPS_8BIT | DDPCAPS_ALLOW256`.
const PALETTE_FLAGS: u32 = 0x44;

/// `SetPalette` of `surface` to the palette object.
fn attach_palette(ctx: &mut Ctx, surface: u32) -> u32 {
    let p = DD_FIRST.get(ctx);
    ctx.push_residue(&[surface, p]);
    ctx.host().ddraw.set_palette(surface, p)
}

/// Guest `0x43ee21`: shows the surface the system draws on (`FlipToGDISurface` of
/// [`DD_OBJECT`]). EAX is its result.
#[port(0x43ee21, frame = 0x8, abi = "-> eax", check = 0xca31_da1e, clobbers = "eflags")]
pub fn flip_to_gdi(ctx: &mut Ctx) -> u32 {
    let dd = DD_OBJECT.get(ctx);
    ctx.push_residue(&[dd]);
    ctx.host().ddraw.flip_to_gdi_surface(dd)
}

/// Guest `0x43ee31`: builds the 256-entry palette (four bytes each: the three colour bytes from
/// `colours`, the fourth left as the stack had it) and applies it: with a palette object
/// ([`DD_FIRST`]) already made, through its `SetEntries` (slot 0x18); otherwise by creating one
/// (`CreatePalette`, slot 0x14, flags 0x44) and setting it on the primary and then the back
/// surface, restoring a lost surface and trying again once.
#[port(0x43ee31, abi = "eax=colours:u32", check = 0xe51a_4d51, clobbers = "eax, eflags")]
pub fn set_palette(ctx: &mut Ctx, colours: u32) {
    // The frame: 5 saved registers and the 0x400 bytes of the palette.
    ctx.with_stack(0x414, |ctx, buf| {
        for k in 0..3 {
            ctx.wr8(buf + k, 0);
            ctx.wr8(buf + 0x3fc + k, 0xff);
        }
        for i in 0..0x100u32 {
            for k in 0..3 {
                let v = ctx.rd8(colours.wrapping_add(i * 3 + k));
                ctx.wr8(buf + i * 4 + k, v);
            }
        }
        let palette = DD_FIRST.get(ctx);
        if palette != 0 {
            ctx.push_residue(&[palette, 0, 0, 0x100, buf]);
            let entries = ctx.host_bytes(buf, 0x400);
            ctx.host().ddraw.set_entries(palette, 0, &entries);
            return;
        }
        let dd = DD_OBJECT.get(ctx);
        ctx.push_residue(&[dd, PALETTE_FLAGS, buf, DD_FIRST.addr, 0]);
        let entries = ctx.host_bytes(buf, 0x400).try_into().expect("0x400 bytes");
        let mut host = ctx.host();
        let (_, made) = host.ddraw.create_palette(host.heap, dd, PALETTE_FLAGS, &entries);
        drop(host);
        ctx.host_wr_bytes(DD_FIRST.addr, &made.to_le_bytes());
        for which in 0..2 {
            let surface = if which == 0 { PRIMARY_SURFACE.get(ctx) } else { BACK_SURFACE.get(ctx) };
            if attach_palette(ctx, surface) == DDERR_SURFACELOST {
                restore(ctx, surface);
                attach_palette(ctx, surface);
            }
        }
    });
}

/// Guest `0x43f381`: restores the primary surface if it was lost, then calls its `Unlock` with
/// `arg`. EAX is the `Unlock` result with AL set to whether that was 0.
#[port(0x43f381, abi = "eax=arg:u32 -> eax", check = 0xfa70_b2ee, clobbers = "eflags")]
pub fn unlock_primary(ctx: &mut Ctx, arg: u32) -> u32 {
    let s = PRIMARY_SURFACE.get(ctx);
    restore_if_lost(ctx, s);
    ctx.push_residue(&[s, arg]);
    let r = ctx.host().ddraw.unlock(s, arg);
    (r & !0xff) | (r == 0) as u32
}

/// Guest `0x43f445`: counts [`BACK_LOCK_COUNT`] down while the back surface is locked
/// ([`BACK_LOCKED`]) and, when it reaches 0, restores the surface if lost and unlocks it with
/// `arg`; a failed unlock keeps the lock. AL is 1 on success and 0 when nothing is locked or the
/// unlock fails; the rest of EAX is `arg`, or the unlock result when that was called.
#[port(0x43f445, abi = "eax=arg:u32 -> eax", check = 0xf270_a656, clobbers = "eflags")]
pub fn unlock_back(ctx: &mut Ctx, arg: u32) -> u32 {
    let count = BACK_LOCK_COUNT.get(ctx);
    if count <= 0 || BACK_LOCKED.get(ctx) == 0 {
        return arg & !0xff;
    }
    let left = count.wrapping_sub(1);
    BACK_LOCK_COUNT.set(ctx, left);
    if left > 0 {
        return (arg & !0xff) | 1;
    }
    let s = BACK_SURFACE.get(ctx);
    restore_if_lost(ctx, s);
    ctx.push_residue(&[s, arg]);
    let r = ctx.host().ddraw.unlock(s, arg);
    if r != 0 {
        return r & !0xff;
    }
    BACK_LOCKED.set(ctx, 0);
    1
}

/// Runs `f` with a zeroed `DDSURFACEDESC` on the guest stack whose size field is set. The
/// descriptor sits where the original's is: below `saved` bytes of saved registers.
fn with_desc<R>(ctx: &mut Ctx, saved: u32, f: impl FnOnce(&mut Ctx, u32) -> R) -> R {
    ctx.with_stack(SURFACE_DESC_BYTES + saved, |ctx, desc| {
        crate::crt::string::memset(ctx, desc, 0, SURFACE_DESC_BYTES);
        ctx.wr32(desc, SURFACE_DESC_BYTES);
        f(ctx, desc)
    })
}

/// `DDLOCK_WAIT`.
const DDLOCK_WAIT: u32 = 1;

/// Locks `surface` (restored first if lost) with `DDLOCK_WAIT`: the pitch and the pixel address on
/// success, `None` when `Lock` fails. `saved` as in [`with_desc`].
fn lock_surface(ctx: &mut Ctx, surface: u32, saved: u32) -> Option<(u32, u32)> {
    restore_if_lost(ctx, surface);
    with_desc(ctx, saved, |ctx, desc| {
        ctx.push_residue(&[surface, 0, desc, DDLOCK_WAIT, 0]);
        let (r, locked) = ctx.host().ddraw.lock(surface, DDLOCK_WAIT);
        for (offset, v) in locked.iter().flat_map(|l| l.fields()) {
            ctx.host_wr_bytes(desc + offset, &v.to_le_bytes());
        }
        match locked {
            Some(l) if r == 0 => Some((l.pitch, l.pixels)),
            _ => None,
        }
    })
}

/// Guest `0x43f31c`: locks the primary surface: stores its pitch in [`SCREEN_STRIDE`] and returns
/// its pixel address, or 0 when the lock fails.
#[port(0x43f31c, abi = "-> eax", check = 0x6da7_0b3b, clobbers = "eflags")]
pub fn lock_primary(ctx: &mut Ctx) -> u32 {
    let s = PRIMARY_SURFACE.get(ctx);
    match lock_surface(ctx, s, 16) {
        Some((pitch, pixels)) => {
            SCREEN_STRIDE.set(ctx, pitch);
            pixels
        }
        None => 0,
    }
}

/// Guest `0x43f3b4`: locks the back surface, or only counts the lock up ([`BACK_LOCK_COUNT`]) when
/// it is already locked. A new lock sets [`SCREEN_STRIDE`] to 0x320 and [`BACK_LOCKED`] to the
/// pixel address. Returns [`BACK_LOCKED`], or 0 when the lock fails (the count is then unchanged).
#[port(0x43f3b4, abi = "-> eax", check = 0x6463_057f, clobbers = "eflags")]
pub fn lock_back(ctx: &mut Ctx) -> u32 {
    if BACK_LOCK_COUNT.get(ctx) == 0 || BACK_LOCKED.get(ctx) == 0 {
        let s = BACK_SURFACE.get(ctx);
        let Some((_, pixels)) = lock_surface(ctx, s, 20) else {
            return 0;
        };
        SCREEN_STRIDE.set(ctx, 0x320);
        BACK_LOCKED.set(ctx, pixels);
    }
    BACK_LOCK_COUNT.set(ctx, BACK_LOCK_COUNT.get(ctx).wrapping_add(1));
    BACK_LOCKED.get(ctx)
}

/// `CreateSurface` from the `DDSURFACEDESC` at `desc`; the surface goes to `out`.
fn create_surface(ctx: &mut Ctx, desc: u32, out: rl_mem::Global<u32>) -> u32 {
    let dd = DD_OBJECT.get(ctx);
    ctx.push_residue(&[dd, desc, out.addr, 0]);
    let [flags, height, width, caps] = [4, 8, 0xc, 0x68].map(|o| ctx.rd32(desc + o));
    let mut host = ctx.host();
    let (r, surface) = host.ddraw.create_surface(host.heap, dd, &NewSurface { flags, height, width, caps });
    drop(host);
    if r == 0 {
        ctx.host_wr_bytes(out.addr, &surface.to_le_bytes());
    }
    r
}

/// Guest `0x43f50b`: sets the screen mode (800x600 when `large`, else 640x480; the view limits,
/// [`VIEW_W`] = width / 32 and [`VIEW_H`] 0x11 or 0xd; [`SCREEN_STRIDE`] 0x320) and creates the
/// DirectDraw object, exclusive full screen for window `hwnd`, the 8-bit display mode, the
/// primary surface (its result is not checked) and an 800x600 system-memory back surface. AL is 1
/// on success, and [`DD_FIRST`] is cleared; on a failure AL is 0 and the bits above are the
/// failing result's.
#[port(0x43f50b, abi = "eax=hwnd:u32, edx=large:u8 -> eax", check = 0x9fcb_a636, clobbers = "edx, eflags")]
pub fn create_screen(ctx: &mut Ctx, hwnd: u32, large: u8) -> u32 {
    let (w, h, view_h) = if large != 0 { (0x320, 0x258, 0x11) } else { (0x280, 0x1e0, 0xd) };
    VIEW_LIMIT_0.set(ctx, w);
    VIEW_LIMIT_1.set(ctx, h);
    VIEW_H.set(ctx, view_h);
    VIEW_W.set(ctx, VIEW_LIMIT_0.get(ctx) / 32);
    SCREEN_STRIDE.set(ctx, 0x320);
    ctx.push_residue(&[0, DD_OBJECT.addr, 0]);
    let mut host = ctx.host();
    let (r, dd) = host.ddraw.create(host.heap);
    drop(host);
    if r != 0 {
        return r & !0xff;
    }
    ctx.host_wr_bytes(DD_OBJECT.addr, &dd.to_le_bytes());
    let dd = DD_OBJECT.get(ctx);
    ctx.push_residue(&[dd, hwnd, 0x13]);
    let r = ctx.host().ddraw.set_cooperative_level(dd, hwnd, 0x13);
    if r != 0 {
        return r & !0xff;
    }
    let (w, h) = (VIEW_LIMIT_0.get(ctx) as u32, VIEW_LIMIT_1.get(ctx) as u32);
    let dd = DD_OBJECT.get(ctx);
    ctx.push_residue(&[dd, w, h, 8]);
    let r = ctx.host().ddraw.set_display_mode(dd, w, h, 8);
    if r != 0 {
        return r & !0xff;
    }
    let r = with_desc(ctx, 20, |ctx, desc| {
        ctx.wr32(desc + 4, 1);
        ctx.wr32(desc + 0x68, 0x200);
        create_surface(ctx, desc, PRIMARY_SURFACE);
        crate::crt::string::memset(ctx, desc, 0, SURFACE_DESC_BYTES);
        ctx.wr32(desc, SURFACE_DESC_BYTES);
        ctx.wr32(desc + 4, 7);
        ctx.wr32(desc + 8, 0x258);
        ctx.wr32(desc + 0xc, 0x320);
        ctx.wr32(desc + 0x68, 0x840);
        create_surface(ctx, desc, BACK_SURFACE)
    });
    if r != 0 {
        return r & !0xff;
    }
    DD_FIRST.set(ctx, 0);
    1
}

/// Guest `0x43f710`: counts a frame ([`FRAME_COUNT`]) and reads the tick count ([`LAST_TICK`]);
/// once a second has passed since [`FPS_TICK`] it writes the count (at most 99) to [`FPS_TEXT`] as
/// two digits and restarts it. Then writes [`NUMBER_VALUE`] in decimal to [`NUMBER_TEXT`] and
/// returns that buffer.
#[port(0x43f710, frame = 0xc, abi = "-> eax", check = 0xeb15_2bee, clobbers = "eflags")]
pub fn count_frame(ctx: &mut Ctx) -> u32 {
    FRAME_COUNT.set(ctx, FRAME_COUNT.get(ctx).wrapping_add(1));
    let now = ctx.host().win32.time_get_time();
    LAST_TICK.set(ctx, now);
    if now.wrapping_sub(FPS_TICK.get(ctx)) >= 1000 {
        FPS_TICK.set(ctx, now);
        if FRAME_COUNT.get(ctx) > 0x63 {
            FRAME_COUNT.set(ctx, 0x63);
        }
        let n = FRAME_COUNT.get(ctx);
        ctx.wr8(FPS_TEXT, (n / 10) as u8 + b'0');
        ctx.wr8(FPS_TEXT + 1, (n % 10) as u8 + b'0');
        ctx.wr8(FPS_TEXT + 2, 0);
        FRAME_COUNT.set(ctx, 0);
    }
    let v = NUMBER_VALUE.get(ctx) as u32;
    crate::crt::string::itoa(ctx, v, NUMBER_TEXT, 10)
}

/// Releases `obj` (if set) and clears its global.
fn release_global(ctx: &mut Ctx, g: rl_mem::Global<u32>) {
    let obj = g.get(ctx);
    if obj != 0 {
        release(ctx, obj);
        g.set(ctx, 0);
    }
}

/// Guest `0x43f68c`: releases the DirectDraw objects: [`DD_FIRST`] always (the global is left
/// set), then, if [`DD_OBJECT`] is set, the primary and back surfaces, [`DD_EXTRA`] and the
/// DirectDraw object itself, clearing each global.
#[port(0x43f68c, check = 0xd39d_f2a9, clobbers = "eax, eflags")]
pub fn release_all(ctx: &mut Ctx) {
    let first = DD_FIRST.get(ctx);
    if first != 0 {
        release(ctx, first);
    }
    if DD_OBJECT.get(ctx) == 0 {
        return;
    }
    release_global(ctx, PRIMARY_SURFACE);
    release_global(ctx, BACK_SURFACE);
    release_global(ctx, DD_EXTRA);
    let dd = DD_OBJECT.get(ctx);
    release(ctx, dd);
    DD_OBJECT.set(ctx, 0);
}

/// Guest `0x43f92a`: stores `byte` and `word` in [`VIDEO_BYTE`] and [`VIDEO_WORD`].
#[port(0x43f92a, abi = "eax=byte:u8, edx=word:u16", check = 0x64ee_4702)]
pub fn set_video_params(ctx: &mut Ctx, byte: u8, word: u16) {
    VIDEO_BYTE.set(ctx, byte);
    VIDEO_WORD.set(ctx, word);
}

/// Guest `0x440b63`: while the focus tile ([`FOCUS_TILE`], 0xffff for none) is at most 1000 ticks
/// old, writes the view origin that centres it (`x` to the word at `x_out`, `y` to `y_out`),
/// clamped to the map. Otherwise leaves both alone.
#[port(0x440b63, abi = "eax=x_out:u32, edx=y_out:u32", check = 0x093d_1e11, clobbers = "eax, edx, eflags")]
pub fn centre_view(ctx: &mut Ctx, x_out: u32, y_out: u32) {
    if TICK_COUNTER.get(ctx).wrapping_sub(FOCUS_TICK.get(ctx)) > 0x3e8 {
        return;
    }
    let tile = FOCUS_TILE.get(ctx) as i32;
    if tile == 0xffff {
        return;
    }
    let (w, h) = (VIEW_W.get(ctx) as i32, VIEW_H.get(ctx) as i32);
    let mut x = (tile % 0x100) - w / 2;
    let mut y = (tile >> 8) - h / 2;
    if x < 0 {
        x = 0;
    }
    x = x.min(MAP_WIDTH.get(ctx) as i32 - w);
    if y < 0 {
        y = 0;
    }
    y = y.min(MAP_HEIGHT.get(ctx) as i32 - h);
    ctx.wr16(x_out, x as u16);
    ctx.wr16(y_out, y as u16);
}

/// The stream record of the credits animation (`CREDITS.FLC`), opened by `0x43ec48`; 0 when
/// none is open.
pub const CREDITS_STREAM: rl_mem::Global<u32> = rl_mem::Global::new(0x4e1780);

/// Guest `0x43ecf0`: closes and frees the credits stream ([`CREDITS_STREAM`]) if one is open,
/// and clears the pointer.
#[port(0x43ecf0, frame = 0x8, abi = "", check = 0x9a06_46ef, clobbers = "eax, eflags")]
pub fn close_credits(ctx: &mut Ctx) {
    let p = CREDITS_STREAM.get(ctx);
    if p != 0 {
        crate::memory::close_and_free(ctx, p);
        CREDITS_STREAM.set(ctx, 0);
    }
}

/// The frame of the credits animation being shown.
pub const CREDITS_FRAME: rl_mem::Global<u16> = rl_mem::Global::new(0x4e1784);

/// Guest `0x43ed0e`: moves the credits animation on by the time passed ([`CREDITS_FRAME`]) and
/// shows its picture (+8 wide, +0xa high; its pixels are the first dword of the holder at +0x84)
/// on the back surface, which it presents. AL is 0 once the last frame (+6) is shown, or with no
/// stream open, else 1; past the end already, nothing is drawn. The rest of EAX is the stream's
/// address (`eax` with no stream).
#[port(0x43ed0e, frame = 0x18, abi = "eax=eax:u32 -> eax", check = 0xd39d_f2a9, clobbers = "eflags")]
pub fn credits_step(ctx: &mut Ctx, eax: u32) -> u32 {
    let stream = CREDITS_STREAM.get(ctx);
    if stream == 0 {
        return eax & !0xff;
    }
    let passed = crate::misc::animation::frames_elapsed(ctx, stream) as u16;
    let frame = CREDITS_FRAME.get(ctx).wrapping_add(passed);
    let stream = CREDITS_STREAM.get(ctx);
    CREDITS_FRAME.set(ctx, frame);
    if frame >= ctx.rd16(stream.wrapping_add(6)) {
        return (stream & !0xff) | 1;
    }
    let back = lock_back(ctx);
    let stride = SCREEN_STRIDE.get(ctx);
    SCREEN_BUFFER.set(ctx, back);
    let mut dst = back.wrapping_add(stride.wrapping_mul(155)).wrapping_add(464);
    let stream = CREDITS_STREAM.get(ctx);
    let holder = ctx.rd32(stream.wrapping_add(0x84));
    let frame = CREDITS_FRAME.get(ctx);
    let mut src = ctx.rd32(holder);
    crate::misc::animation::read_frames_to(ctx, stream, frame as u32);
    let mut row = 0u16;
    while row < ctx.rd16(stream.wrapping_add(0xa)) {
        let width = ctx.rd16(stream.wrapping_add(8)) as u32;
        let mut pixels = vec![0; width as usize];
        ctx.rd_bytes(src, &mut pixels);
        ctx.wr_bytes(dst, &pixels);
        dst = dst.wrapping_add(SCREEN_STRIDE.get(ctx));
        src = src.wrapping_add(width);
        row += 1;
    }
    let back = SCREEN_BUFFER.get(ctx);
    unlock_back(ctx, back);
    present(ctx, 1);
    let stream = CREDITS_STREAM.get(ctx);
    let on = CREDITS_FRAME.get(ctx) < ctx.rd16(stream.wrapping_add(6));
    (stream & !0xff) | on as u32
}

/// Guest `0x4583bc`: fills [`SHAKE_TABLE`] with a random permutation of 0 to 255 from the C
/// library's `rand` (a drawn value already taken moves on to the next one, wrapping), and leaves
/// [`SHAKE_INDEX`] back at 0 after the 256 entries. `rand` leaves ESI and EDI changed.
#[port(0x4583bc, frame = 0x10c, abi = "", check = 0xdf36_82d5, clobbers = "eax, esi, edi, eflags")]
pub fn fill_shake_table(ctx: &mut Ctx) {
    // The original marks the values taken in a 256-byte buffer on its stack.
    let mut free = [true; 256];
    SHAKE_INDEX.set(ctx, 0);
    loop {
        let mut value = crate::sound::crt_rand(ctx) as u8;
        while !free[value as usize] {
            value = value.wrapping_add(1);
        }
        free[value as usize] = false;
        let index = SHAKE_INDEX.get(ctx);
        SHAKE_TABLE.set(ctx, index as u32, value);
        SHAKE_INDEX.set(ctx, index.wrapping_add(1));
        if index.wrapping_add(1) == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use crate::port::{Backend, Fpu, Port};
    use crate::rules::Rules;
    use rl_host::ddraw::{DirectDraw, SurfaceDesc};
    use rl_host::heap::Heap;

    /// The object each call of [`Fake`] that makes one answers.
    const MADE: u32 = 0x0060_0800;

    type Answer = Box<dyn FnMut(&str, &[u32]) -> u32>;

    /// A DirectDraw that logs its calls and answers them by a closure from the method's name and
    /// its arguments, the object first.
    struct Fake {
        calls: Vec<&'static str>,
        rects: Vec<Rect>,
        answer: Answer,
    }

    impl Fake {
        fn call(&mut self, name: &'static str, args: &[u32]) -> u32 {
            self.calls.push(name);
            (self.answer)(name, args)
        }
    }

    impl DirectDraw for &mut Fake {
        fn create(&mut self, _heap: &mut Heap) -> (u32, u32) {
            (self.call("DirectDrawCreate", &[]), MADE)
        }
        fn set_cooperative_level(&mut self, dd: u32, window: u32, flags: u32) -> u32 {
            self.call("SetCooperativeLevel", &[dd, window, flags])
        }
        fn set_display_mode(&mut self, dd: u32, width: u32, height: u32, bits: u32) -> u32 {
            self.call("SetDisplayMode", &[dd, width, height, bits])
        }
        fn get_display_mode(&mut self, dd: u32) -> (u32, (u32, u32)) {
            (self.call("GetDisplayMode", &[dd]), (0, 0))
        }
        fn flip_to_gdi_surface(&mut self, dd: u32) -> u32 {
            self.call("FlipToGDISurface", &[dd])
        }
        fn create_surface(&mut self, _heap: &mut Heap, dd: u32, d: &NewSurface) -> (u32, u32) {
            (self.call("CreateSurface", &[dd, d.flags, d.width, d.height, d.caps]), MADE + d.caps)
        }
        fn create_palette(&mut self, _heap: &mut Heap, dd: u32, flags: u32, e: &[u8; 1024]) -> (u32, u32) {
            (self.call("CreatePalette", &[dd, flags, e[4].into(), e[1022].into()]), MADE)
        }
        fn is_lost(&mut self, s: u32) -> u32 {
            self.call("IsLost", &[s])
        }
        fn restore(&mut self, s: u32) -> u32 {
            self.call("Restore", &[s])
        }
        fn lock(&mut self, s: u32, flags: u32) -> (u32, Option<SurfaceDesc>) {
            let r = self.call("Lock", &[s, flags]);
            (r, (r == 0).then_some(SurfaceDesc { width: 0x280, height: 2, pitch: 0x280, pixels: 0x0070_0000 }))
        }
        fn unlock(&mut self, s: u32, pixels: u32) -> u32 {
            self.call("Unlock", &[s, pixels])
        }
        fn blt_fast(&mut self, s: u32, x: u32, y: u32, source: u32, rect: Option<Rect>, flags: u32) -> u32 {
            self.rects.extend(rect);
            self.call("BltFast", &[s, x, y, source, flags])
        }
        fn set_palette(&mut self, s: u32, palette: u32) -> u32 {
            self.call("SetPalette", &[s, palette])
        }
        fn set_entries(&mut self, palette: u32, start: u32, entries: &[u8]) -> u32 {
            self.call("SetEntries", &[palette, start, entries.len() as u32, entries[4].into()])
        }
        fn release(&mut self, object: u32) -> u32 {
            self.call("Release", &[object])
        }
    }

    /// A flat backend with a [`Fake`] DirectDraw.
    struct Guest {
        flat: FlatBackend,
        dd: Fake,
    }

    impl Guest {
        fn new(answer: impl FnMut(&str, &[u32]) -> u32 + 'static) -> Guest {
            Guest { flat: FlatBackend::default(), dd: Fake { calls: vec![], rects: vec![], answer: Box::new(answer) } }
        }
    }

    impl Mem for Guest {
        fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
            self.flat.rd_bytes(addr, out);
        }
        fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
            self.flat.wr_bytes(addr, data);
        }
    }

    impl Backend for Guest {
        fn host(&mut self) -> rl_host::Services<'_> {
            rl_host::Services { ddraw: Box::new(&mut self.dd), ..self.flat.host() }
        }
        fn state(&self) -> &crate::bridge::State {
            self.flat.state()
        }
        fn state_mut(&mut self) -> &mut crate::bridge::State {
            self.flat.state_mut()
        }
        fn rules(&self) -> Rules {
            Rules::default()
        }
        fn native(&self, _addr: u32) -> Option<&'static Port> {
            None
        }
        fn call_guest(&mut self, addr: u32, _regs: &mut crate::port::Regs, _stack: &[u32]) -> Result<(), String> {
            Err(format!("a guest call to {addr:#x}"))
        }
        fn fpu(&self) -> Fpu {
            self.flat.fpu()
        }
        fn set_fpu(&mut self, fpu: &Fpu) {
            self.flat.set_fpu(fpu);
        }
    }

    const SP: u32 = rl_mem::STACK_TOP - 0x100;

    #[test]
    fn credits_stream_is_freed_once() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        close_credits(&mut ctx);
        assert_eq!(CREDITS_STREAM.get(&ctx), 0);
        let rec = crate::memory::alloc_locked(&mut ctx, 0x88);
        let blocks = crate::memory::alloc_locked(&mut ctx, 8);
        for k in 0..2 {
            let inner = crate::memory::alloc_locked(&mut ctx, 0x10);
            ctx.wr32(blocks + k * 4, inner);
        }
        ctx.wr32(rec + 0x80, 0xffff_ffff);
        ctx.wr32(rec + 0x84, blocks);
        CREDITS_STREAM.set(&mut ctx, rec);
        close_credits(&mut ctx);
        assert_eq!(CREDITS_STREAM.get(&ctx), 0);
    }

    #[test]
    fn flip_to_gdi_asks_the_directdraw_object() {
        let mut g = Guest::new(|name, args| {
            assert_eq!((name, args), ("FlipToGDISurface", &[0x600000][..]));
            42
        });
        DD_OBJECT.set(&mut g, 0x600000);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(flip_to_gdi(&mut ctx), 42);
        // What the original's call pushes, below the return address and two saved registers.
        assert_eq!(ctx.rd32(SP - 0x10), 0x600000);
    }

    #[test]
    fn create_screen_makes_the_surfaces_or_gives_up() {
        for fail in ["", "DirectDrawCreate", "SetCooperativeLevel", "SetDisplayMode", "CreateSurface"] {
            let mut g = Guest::new(move |name, args| {
                match name {
                    "SetCooperativeLevel" => assert_eq!(args, [MADE, 7, 0x13]),
                    "SetDisplayMode" => assert_eq!(args, [MADE, 0x320, 0x258, 8]),
                    "CreateSurface" if args[4] == 0x200 => assert_eq!(args, [MADE, 1, 0, 0, 0x200]),
                    "CreateSurface" => assert_eq!(args, [MADE, 7, 0x320, 0x258, 0x840]),
                    _ => {}
                }
                if name == fail { 0x1234 } else { 0 }
            });
            DD_FIRST.set(&mut g, 9);
            let mut ctx = Ctx::new(&mut g, SP);
            let r = create_screen(&mut ctx, 7, 1);
            if fail.is_empty() {
                assert_eq!((r, DD_OBJECT.get(&ctx), DD_FIRST.get(&ctx)), (1, MADE, 0));
                assert_eq!((PRIMARY_SURFACE.get(&ctx), BACK_SURFACE.get(&ctx)), (MADE + 0x200, MADE + 0x840));
                assert_eq!((VIEW_W.get(&ctx), VIEW_H.get(&ctx), SCREEN_STRIDE.get(&ctx)), (25, 0x11, 0x320));
            } else {
                assert_eq!((r, DD_FIRST.get(&ctx)), (0x1200, 9), "{fail}");
            }
        }
    }

    #[test]
    fn set_palette_makes_the_palette_once() {
        let mut lost = true;
        let mut g = Guest::new(move |name, args| match name {
            "CreatePalette" => {
                assert_eq!(args, [0x600000, 0x44, 0x55, 0x66]);
                0
            }
            // The first surface is lost once.
            "SetPalette" if std::mem::take(&mut lost) => DDERR_SURFACELOST,
            "SetEntries" => {
                assert_eq!(args, [MADE, 0, 0x400, 0x55]);
                0
            }
            _ => 0,
        });
        DD_OBJECT.set(&mut g, 0x600000);
        // Colour 1's red, and the last colour's blue.
        g.flat.wr8(0x610003, 0x55);
        g.flat.wr8(0x610000 + 0x2ff, 0x66);
        let mut ctx = Ctx::new(&mut g, SP);
        set_palette(&mut ctx, 0x610000);
        assert_eq!(DD_FIRST.get(&ctx), MADE);
        set_palette(&mut ctx, 0x610000);
        assert_eq!(g.dd.calls, ["CreatePalette", "SetPalette", "Restore", "SetPalette", "SetPalette", "SetEntries"]);
    }

    #[test]
    fn unlock_primary_restores_a_lost_surface() {
        let mut g = Guest::new(|name, _| match name {
            "IsLost" => DDERR_SURFACELOST,
            _ => 0,
        });
        let s = 0x600000;
        PRIMARY_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(unlock_primary(&mut ctx, 5), 1);
        assert_eq!(g.dd.calls, ["IsLost", "Restore", "Unlock"]);
    }

    #[test]
    fn unlock_primary_keeps_a_failure() {
        let mut g = Guest::new(|name, _| if name == "Unlock" { 0x1234_5678 } else { 0 });
        let s = 0x600000;
        PRIMARY_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(unlock_primary(&mut ctx, 5), 0x1234_5600);
        assert_eq!(g.dd.calls, ["IsLost", "Unlock"]);
    }

    #[test]
    fn unlock_back_counts_down_to_the_last_lock() {
        let mut g = Guest::new(|_, _| 0);
        let s = 0x600000;
        BACK_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        // Nothing locked, or a count that is not positive.
        assert_eq!(unlock_back(&mut ctx, 0x1234), 0x1200);
        BACK_LOCKED.set(&mut ctx, 1);
        BACK_LOCK_COUNT.set(&mut ctx, 0);
        assert_eq!(unlock_back(&mut ctx, 0x1234), 0x1200);
        // Two locks: the first release only counts down.
        BACK_LOCK_COUNT.set(&mut ctx, 2);
        assert_eq!(unlock_back(&mut ctx, 0x1234), 0x1201);
        assert_eq!(BACK_LOCK_COUNT.get(&ctx), 1);
        assert_eq!(unlock_back(&mut ctx, 0x1234), 1);
        assert_eq!((BACK_LOCK_COUNT.get(&ctx), BACK_LOCKED.get(&ctx)), (0, 0));
        assert_eq!(g.dd.calls, ["IsLost", "Unlock"]);
    }

    #[test]
    fn unlock_back_keeps_the_lock_when_unlock_fails() {
        let mut g = Guest::new(|name, _| if name == "Unlock" { 0xabcd } else { 0 });
        let s = 0x600000;
        BACK_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        BACK_LOCKED.set(&mut ctx, 1);
        BACK_LOCK_COUNT.set(&mut ctx, 1);
        assert_eq!(unlock_back(&mut ctx, 0x1234), 0xab00);
        assert_eq!(BACK_LOCKED.get(&ctx), 1);
    }

    #[test]
    fn lock_back_locks_once_and_counts_further_locks() {
        let mut g = Guest::new(|_, _| 0);
        let s = 0x600000;
        BACK_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(lock_back(&mut ctx), 0x0070_0000);
        assert_eq!(
            (SCREEN_STRIDE.get(&ctx), BACK_LOCKED.get(&ctx), BACK_LOCK_COUNT.get(&ctx)),
            (0x320, 0x0070_0000, 1)
        );
        assert_eq!(lock_back(&mut ctx), 0x0070_0000);
        assert_eq!(BACK_LOCK_COUNT.get(&ctx), 2);
        assert_eq!(g.dd.calls, ["IsLost", "Lock"]);
    }

    #[test]
    fn lock_primary_stores_the_pitch_or_returns_0() {
        let mut g = Guest::new(|_, _| 0);
        let s = 0x600000;
        PRIMARY_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(lock_primary(&mut ctx), 0x0070_0000);
        assert_eq!(SCREEN_STRIDE.get(&ctx), 0x280);
        let mut g = Guest::new(|name, _| if name == "Lock" { 1 } else { DDERR_SURFACELOST });
        let s = 0x600000;
        PRIMARY_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(lock_primary(&mut ctx), 0);
        assert_eq!(SCREEN_STRIDE.get(&ctx), 0);
        assert_eq!(g.dd.calls, ["IsLost", "Restore", "Lock"]);
    }

    #[test]
    fn release_all_releases_in_order_and_clears() {
        let mut g = Guest::new(|_, _| 0);
        let objs = [0x600000, 0x600100, 0x600200, 0x600300, 0x600400];
        let mut ctx = Ctx::new(&mut g, SP);
        // Without the DirectDraw object only the first is released, and its global stays.
        DD_FIRST.set(&mut ctx, objs[0]);
        release_all(&mut ctx);
        assert_eq!(DD_FIRST.get(&ctx), objs[0]);
        DD_OBJECT.set(&mut ctx, objs[1]);
        PRIMARY_SURFACE.set(&mut ctx, objs[2]);
        BACK_SURFACE.set(&mut ctx, 0);
        DD_EXTRA.set(&mut ctx, objs[3]);
        release_all(&mut ctx);
        assert_eq!(
            [DD_OBJECT.get(&ctx), PRIMARY_SURFACE.get(&ctx), DD_EXTRA.get(&ctx), DD_FIRST.get(&ctx)],
            [0, 0, 0, objs[0]]
        );
        assert_eq!(g.dd.calls, ["Release"; 5]);
    }

    #[test]
    fn set_video_params_stores_both() {
        let mut g = FlatBackend::default();
        let mut ctx = g.ctx();
        set_video_params(&mut ctx, 3, 0x1234);
        assert_eq!((VIDEO_BYTE.get(&ctx), VIDEO_WORD.get(&ctx)), (3, 0x1234));
    }

    #[test]
    fn centre_view_clamps_to_the_map() {
        let mut g = FlatBackend::default();
        let mut ctx = g.ctx();
        let (xo, yo) = (0x600000, 0x600004);
        MAP_WIDTH.set(&mut ctx, 100);
        MAP_HEIGHT.set(&mut ctx, 80);
        VIEW_W.set(&mut ctx, 20);
        VIEW_H.set(&mut ctx, 10);
        TICK_COUNTER.set(&mut ctx, 2000);
        FOCUS_TICK.set(&mut ctx, 1500);
        FOCUS_TILE.set(&mut ctx, 0x2030);
        centre_view(&mut ctx, xo, yo);
        assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (0x30 - 10, 0x20 - 5));
        // Near the top left corner, then the bottom right.
        FOCUS_TILE.set(&mut ctx, 0x0201);
        centre_view(&mut ctx, xo, yo);
        assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (0, 0));
        FOCUS_TILE.set(&mut ctx, 0x4f63);
        centre_view(&mut ctx, xo, yo);
        assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (80, 70));
        // No focus, or a stale one: left alone.
        ctx.wr16(xo, 7);
        FOCUS_TILE.set(&mut ctx, 0xffff);
        centre_view(&mut ctx, xo, yo);
        FOCUS_TICK.set(&mut ctx, 0);
        FOCUS_TILE.set(&mut ctx, 0x2030);
        centre_view(&mut ctx, xo, yo);
        assert_eq!(ctx.rd16(xo), 7);
    }

    #[test]
    fn present_blits_the_view_and_the_strip() {
        let mut g = Guest::new(|_, _| 0);
        let p = 0x600000;
        let b = 0x600100;
        PRIMARY_SURFACE.set(&mut g, p);
        BACK_SURFACE.set(&mut g, b);
        VIEW_W.set(&mut g, 20);
        VIEW_H.set(&mut g, 17);
        VIEW_LIMIT_0.set(&mut g, 0x280);
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 1);
        assert_eq!(g.dd.rects, [[0, 0, 640, 544], [0, 0x220, 0x280, 0x258]]);
        // The large mode shifts the view by the signed top byte of the offset dword.
        g.dd.rects.clear();
        g.flat.wr32(VIEW_OFFSET_DWORD, 0x0300_0000);
        VIEW_LIMIT_0.set(&mut g, 0x320);
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 0);
        assert_eq!(g.dd.rects, [[96, 96, 640 - 96, 544 - 96]]);
    }

    #[test]
    fn present_shakes_and_ages_the_amount() {
        let mut g = Guest::new(|_, _| 0);
        let p = 0x600000;
        let b = 0x600100;
        PRIMARY_SURFACE.set(&mut g, p);
        BACK_SURFACE.set(&mut g, b);
        VIEW_W.set(&mut g, 20);
        VIEW_H.set(&mut g, 17);
        g.flat.wr8(0x4e1c18, 13);
        g.flat.wr8(0x4e1c19, 2);
        SHAKE_AMOUNT.set(&mut g, 5);
        TICK_COUNTER.set(&mut g, 4);
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 0);
        assert_eq!((SHAKE_INDEX.get(&ctx), SHAKE_AMOUNT.get(&ctx)), (1, 4));
        TICK_COUNTER.set(&mut ctx, 5);
        present(&mut ctx, 0);
        assert_eq!((SHAKE_INDEX.get(&ctx), SHAKE_AMOUNT.get(&ctx)), (2, 4));
        assert_eq!(g.dd.rects, [[0, 3, 640, 544], [0, 2, 640, 544]]);
    }

    #[test]
    fn present_retries_while_drawing_and_restores_when_lost() {
        let mut blits = 0;
        let mut g = Guest::new(move |name, _| match name {
            "BltFast" => {
                blits += 1;
                match blits {
                    1 => DDERR_WASSTILLDRAWING,
                    2 => DDERR_SURFACELOST,
                    3 => 0x77,
                    _ => 0,
                }
            }
            _ => 0,
        });
        let p = 0x600000;
        let b = 0x600100;
        PRIMARY_SURFACE.set(&mut g, p);
        BACK_SURFACE.set(&mut g, b);
        let mut ctx = Ctx::new(&mut g, SP);
        // Busy once, then lost: the restore succeeds and the blit is not retried.
        present(&mut ctx, 0);
        assert_eq!(g.dd.calls, ["BltFast", "BltFast", "Restore"]);
        // Any other error is dropped.
        g.dd.calls.clear();
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 0);
        assert_eq!(g.dd.calls, ["BltFast"]);
    }

    #[test]
    fn present_gives_up_when_restore_fails() {
        let mut g = Guest::new(|name, _| match name {
            "BltFast" => DDERR_SURFACELOST,
            _ => 1,
        });
        let p = 0x600000;
        let b = 0x600100;
        PRIMARY_SURFACE.set(&mut g, p);
        BACK_SURFACE.set(&mut g, b);
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 1);
        // The second blit follows the first even though the first failed.
        assert_eq!(g.dd.calls, ["BltFast", "Restore", "BltFast", "Restore"]);
    }

    #[test]
    fn a_failed_lock_leaves_the_back_surface_unlocked() {
        let mut g = Guest::new(|name, _| (name == "Lock") as u32);
        let mut ctx = Ctx::new(&mut g, SP);
        BACK_LOCK_COUNT.set(&mut ctx, 0);
        SCREEN_STRIDE.set(&mut ctx, 7);
        assert_eq!(lock_back(&mut ctx), 0);
        assert_eq!((BACK_LOCK_COUNT.get(&ctx), BACK_LOCKED.get(&ctx), SCREEN_STRIDE.get(&ctx)), (0, 0, 7));
    }

    #[test]
    fn count_frame_writes_the_rate_once_a_second() {
        let mut g = FlatBackend::default();
        let mut ctx = g.ctx();
        ctx.wr_bytes(crate::crt::string::UTOA_DIGITS, b"0123456789");
        NUMBER_VALUE.set(&mut ctx, 205);
        // The clock stands at 0: one millisecond short of a second.
        FPS_TICK.set(&mut ctx, 0u32.wrapping_sub(999));
        FRAME_COUNT.set(&mut ctx, 41);
        LAST_TICK.set(&mut ctx, 5);
        let text = count_frame(&mut ctx);
        assert_eq!((text, ctx.host_cstr(text).as_str()), (NUMBER_TEXT, "205"));
        assert_eq!((FRAME_COUNT.get(&ctx), LAST_TICK.get(&ctx), ctx.rd8(FPS_TEXT)), (42, 0, 0));
        for (count, want) in [(41, "42"), (6, "07"), (99, "99"), (150, "99")] {
            FPS_TICK.set(&mut ctx, 0u32.wrapping_sub(1000));
            FRAME_COUNT.set(&mut ctx, count);
            count_frame(&mut ctx);
            assert_eq!(ctx.host_cstr(FPS_TEXT), want);
            assert_eq!((FRAME_COUNT.get(&ctx), FPS_TICK.get(&ctx)), (0, 0));
        }
    }

    #[test]
    fn credits_step_copies_the_picture_to_the_back_surface() {
        let mut g = FlatBackend::default();
        let mut ctx = g.ctx();
        assert_eq!(create_screen(&mut ctx, 1, 1), 1);
        CREDITS_STREAM.set(&mut ctx, 0);
        assert_eq!(credits_step(&mut ctx, 0x1234), 0x1200);
        const REC: u32 = 0x0060_0000;
        const HOLDER: u32 = 0x0060_0200;
        const PICTURE: u32 = 0x0060_0300;
        ctx.wr16(REC + 6, 5);
        ctx.wr16(REC + 8, 3);
        ctx.wr16(REC + 0xa, 2);
        ctx.wr32(REC + 0x10, 10);
        ctx.wr32(REC + 0x84, HOLDER);
        // All frames read already, and no palette to set.
        ctx.wr32(REC + 0x88, 100);
        ctx.wr32(HOLDER, PICTURE);
        ctx.wr_bytes(PICTURE, &[1, 2, 3, 4, 5, 6]);
        // The clock stands at 0: two frames of 10 ms have passed.
        ctx.wr32(REC + 0x90, 0u32.wrapping_sub(20));
        CREDITS_STREAM.set(&mut ctx, REC);
        CREDITS_FRAME.set(&mut ctx, 0);
        assert_eq!(credits_step(&mut ctx, 0), REC | 1);
        assert_eq!(CREDITS_FRAME.get(&ctx), 2);
        let at = SCREEN_BUFFER.get(&ctx) + 0x320 * 155 + 464;
        let row = |ctx: &Ctx, at: u32| [0, 1, 2, 3].map(|i| ctx.rd8(at + i));
        assert_eq!((row(&ctx, at), row(&ctx, at + 0x320)), ([1, 2, 3, 0], [4, 5, 6, 0]));
        assert_eq!(row(&ctx, at + 0x640), [0; 4]);
        assert_eq!((BACK_LOCK_COUNT.get(&ctx), BACK_LOCKED.get(&ctx)), (0, 0));
        // The fourth frame still shows; the last one ends it (drawn, AL 0); after it nothing is drawn.
        CREDITS_FRAME.set(&mut ctx, 1);
        assert_eq!(credits_step(&mut ctx, 0), REC | 1);
        CREDITS_FRAME.set(&mut ctx, 2);
        ctx.wr8(at, 0);
        assert_eq!(credits_step(&mut ctx, 0), REC | 1);
        assert_eq!((CREDITS_FRAME.get(&ctx), ctx.rd8(at)), (4, 1));
        ctx.wr8(at, 0);
        CREDITS_FRAME.set(&mut ctx, 3);
        assert_eq!(credits_step(&mut ctx, 0), REC | 1);
        assert_eq!((CREDITS_FRAME.get(&ctx), ctx.rd8(at)), (5, 0));
    }
}
