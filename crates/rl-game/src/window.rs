//! The game window and the rectangle kept inside the view. The host draws nothing here: the
//! window is a handle ([`rl_host::win32::Win32::create_window`]).

use crate::layout::SCREEN_ID;
use crate::layout::map::{
    MAP_HEIGHT, MAP_WIDTH, SCROLL_FLAG, SCROLL_X, SCROLL_Y, VIEW_H, VIEW_LIMIT_0, VIEW_W, VIEW_X, VIEW_Y,
};
use crate::layout::misc::{
    ACTIVE_FLAG, DIGIT_KEY, DRAW_EVERY, GAUGE_BY_MINIMAP, MOUSE_B_FLAG, MOUSE_C_FLAG, MOUSE_VIEW_FLAG,
    VIEW_OFFSET_SAVED, VIEW_REFILL,
};
use crate::layout::sound::MAIN_WINDOW;
use crate::layout::sprites::DEFAULT_TABLE_DIRTY;
use crate::layout::trade::CLICK_FLAG;
use crate::layout::video::*;
use crate::port::{Ctx, Mem, Regs, port};

#[cfg(test)]
mod tests;

/// The window procedure registered for the class (`0x4181a1`).
pub const WND_PROC: u32 = 0x0041_81a1;
/// `CURSOR_1`, the name of the cursor resource.
const CURSOR_NAME: u32 = 0x0049_48e5;
/// The window title (`Rising Lands`).
const TITLE: u32 = 0x0049_48fb;
/// The class name registered (`RISING LANDS`).
const CLASS_REGISTERED: u32 = 0x0049_48ee;
/// The class name the window is created with (the same text).
const CLASS_CREATED: u32 = 0x0049_4908;
/// `IDC_ARROW` and `IDI_APPLICATION`, the stock cursor and icon.
const IDC_ARROW: u32 = 0x7f00;
const IDI_APPLICATION: u32 = 0x7f00;
/// The extended style (`WS_EX_TOPMOST`) and the style (`WS_POPUP | WS_VISIBLE`).
const EX_STYLE: u32 = 8;
const STYLE: u32 = 0x9000_0000;
/// `BLACK_BRUSH`.
const BLACK_BRUSH: u32 = 4;
/// `SM_CXSCREEN` and `SM_CYSCREEN`.
const SM_CXSCREEN: u32 = 0;
const SM_CYSCREEN: u32 = 1;

/// Guest `0x46006c`: loads the game cursor (the arrow when there is none), registers the window
/// class unless `skip_class` is set, creates a full-screen popup window of it, stores its handle
/// in [`MAIN_WINDOW`] and updates it. `instance` is the module handle. The host window procedure
/// does not see `WM_CREATE` through this port (the original's would only pass it to `DefWindowProc`); its
/// `CREATESTRUCT` block is allocated and filled in all the same, as it takes part in the heap.
#[port(0x46006c, abi = "eax=instance:u32, edx=skip_class:u32", check = 0x4a0a_4a46, clobbers = "eax, edx, eflags")]
pub fn create_main_window(ctx: &mut Ctx, instance: u32, skip_class: u32) {
    let (class_registered, class_created) = (ctx.host_cstr(CLASS_REGISTERED), ctx.host_cstr(CLASS_CREATED));
    let mut host = ctx.host();
    if host.win32.load_cursor(instance, CURSOR_NAME) == 0 {
        host.win32.load_cursor(0, IDC_ARROW);
    }
    if skip_class == 0 {
        host.win32.load_icon(0, IDI_APPLICATION);
        host.win32.get_stock_object(BLACK_BRUSH);
        host.win32.register_class(WND_PROC, &class_registered);
    }
    let height = host.win32.get_system_metrics(SM_CYSCREEN);
    let width = host.win32.get_system_metrics(SM_CXSCREEN);
    let heap = &mut *host.heap;
    let (window, create_struct) =
        host.win32.create_window(heap, EX_STYLE, &class_created, STYLE, width, height, instance);
    drop(host);
    if let Some(at) = create_struct {
        // The `CREATESTRUCT` the original sends with `WM_CREATE`: the call's own arguments, last first.
        let fields = [0, instance, 0, 0, height, width, 0, 0, STYLE, TITLE, CLASS_CREATED, EX_STYLE];
        let bytes: Vec<u8> = fields.iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
        ctx.host_wr_bytes(at, &bytes);
    }
    MAIN_WINDOW.set(ctx, window);
    ctx.host().win32.update_window(window);
}

/// Keeps one axis of the rectangle inside the view: `pos` goes to the first multiple of 32
/// allowed by the shake offset `b` when it lies before `b * 32`, and is pulled back when its
/// end (plus 2) passes the view size `tiles * 32` less that offset. 16-bit results.
fn clamp_axis(ctx: &mut Ctx, pos: rl_mem::Global<u16>, size: rl_mem::Global<u16>, tiles: rl_mem::Global<u16>, b: i32) {
    let lo = b << 5;
    let p = pos.get(ctx) as i32;
    if p < lo {
        pos.set(ctx, lo as u16);
        return;
    }
    let tiles = tiles.get(ctx) as i32;
    let size = size.get(ctx) as i32;
    if p + size + 2 > (tiles << 5) - lo {
        pos.set(ctx, ((tiles << 5) - lo - size - 2) as u16);
    }
}

/// Guest `0x462082`: places the rectangle at (`x`, `y`) plus its offset from the point
/// ([`RECT_DX`], [`RECT_DY`]), each coordinate floored at 0 as a signed word, then keeps it in
/// view ([`clamp_rect`]).
#[port(0x462082, abi = "eax=x:u16, edx=y:u16", check = 0x24cc_8fa4, clobbers = "eax, edx, eflags")]
pub fn place_rect(ctx: &mut Ctx, x: u16, y: u16) {
    let x = x.wrapping_add(RECT_DX.get(ctx));
    let y = y.wrapping_add(RECT_DY.get(ctx));
    RECT_X.set(ctx, if (x as i16) < 0 { 0 } else { x });
    RECT_Y.set(ctx, if (y as i16) < 0 { 0 } else { y });
    clamp_rect(ctx);
}

/// Guest `0x461efc`: keeps the rectangle ([`RECT_X`], [`RECT_Y`] and its size) inside the view:
/// at least `b * 32` pixels from the top left, with `b` the signed shake byte
/// [`VIEW_OFFSET_BYTE`], and at most that far from the view's bottom right; then pulls the view
/// origin back so the view does not pass the map's edge.
#[port(0x461efc, abi = "", check = 0xec57_76d1, clobbers = "eax, eflags")]
pub fn clamp_rect(ctx: &mut Ctx) {
    let b = ctx.rd32(VIEW_OFFSET_DWORD) as i32 >> 24;
    clamp_axis(ctx, RECT_X, RECT_W, VIEW_W, b);
    let b = VIEW_OFFSET_BYTE.get(ctx) as i8 as i32;
    clamp_axis(ctx, RECT_Y, RECT_H, VIEW_H, b);
    for (origin, size, map) in [(VIEW_X, VIEW_W, MAP_WIDTH), (VIEW_Y, VIEW_H, MAP_HEIGHT)] {
        let end = origin.get(ctx) as u32 + size.get(ctx) as u32;
        if end >= map.get(ctx) as u32 {
            let over = end - map.get(ctx) as u32;
            origin.set(ctx, origin.get(ctx).wrapping_sub(over as u16));
        }
    }
}

/// Guest `0x4620bb`: stores the rectangle's position relative to the point `(x, y)`
/// ([`RECT_DX`], [`RECT_DY`]), 16 bits.
#[port(0x4620bb, abi = "eax=x:u16, edx=y:u16", check = 0xf564_c6a4, clobbers = "eax, eflags")]
pub fn rect_offset(ctx: &mut Ctx, x: u16, y: u16) {
    RECT_DX.set(ctx, RECT_X.get(ctx).wrapping_sub(x));
    RECT_DY.set(ctx, RECT_Y.get(ctx).wrapping_sub(y));
}

/// Guest `0x4620dc`: stores the rectangle's x at the word `x_out` and its y at `y_out`.
#[port(0x4620dc, abi = "eax=x_out:u32, edx=y_out:u32", check = 0x1efd_396f, clobbers = "eax, eflags")]
pub fn rect_position(ctx: &mut Ctx, x_out: u32, y_out: u32) {
    let x = RECT_X.get(ctx);
    ctx.wr16(x_out, x);
    let y = RECT_Y.get(ctx);
    ctx.wr16(y_out, y);
}

/// Guest `0x4620f2`: stores the rectangle's width at the word `w_out` and its height at `h_out`.
#[port(0x4620f2, abi = "eax=w_out:u32, edx=h_out:u32", check = 0xb8f3_3f80, clobbers = "eax, eflags")]
pub fn rect_size(ctx: &mut Ctx, w_out: u32, h_out: u32) {
    let w = RECT_W.get(ctx);
    ctx.wr16(w_out, w);
    let h = RECT_H.get(ctx);
    ctx.wr16(h_out, h);
}

/// The import thunks the window procedure calls: `DefWindowProcA`, `BeginPaint`, `EndPaint`,
/// `PostQuitMessage`.
const DEF_WINDOW_PROC: u32 = 0x4938e0;
const BEGIN_PAINT: u32 = 0x4938f2;
const END_PAINT: u32 = 0x4938ec;
const POST_QUIT_MESSAGE: u32 = 0x4938e6;
/// The unported routine `0x43ee21` that the activation key (TAB with ALT) calls.
const PALETTE_CALL: u32 = 0x43ee21;
/// The unported routine `0x474beb` that [`activate_if`] asks.
const ACTIVATE_CHECK: u32 = 0x474beb;

/// Guest `0x418188`: sets [`ACTIVE_FLAG`] to 1 when the unported `0x474beb` answers non-zero.
#[port(0x418188, abi = "", check = 0x3f97_dd32, clobbers = "eax, eflags")]
pub fn activate_if(ctx: &mut Ctx) {
    if ctx.call(ACTIVATE_CHECK, Regs::default(), &[]).eax & 0xff != 0 {
        ACTIVE_FLAG.set(ctx, 1);
    }
}

/// Sets the view rectangle to the scroll byte of [`VIEW_OFFSET_BYTE`] (the frame the large view
/// keeps) with `map::set_view`.
fn set_view_to_offset(ctx: &mut Ctx) {
    let off = (VIEW_OFFSET_BYTE.get(ctx) as i8 as i16 as u16).wrapping_shl(5);
    let w = VIEW_W.get(ctx).wrapping_shl(5).wrapping_sub(1).wrapping_sub(off);
    let h = VIEW_H.get(ctx).wrapping_shl(5).wrapping_sub(1).wrapping_sub(off);
    crate::map::set_view(ctx, off, off, w, h);
}

/// A key pressed on the game screen: F1-F4 set the draw interval, 1-9 the digit key, the numeric
/// minus and plus shrink and grow the scroll byte (only in the large view), F11 switches the
/// mode.
fn key_down(ctx: &mut Ctx, hwnd: u32, key: u32) {
    if SCREEN_ID.get(ctx) != 0x12 {
        return;
    }
    match key {
        0x31..=0x39 => DIGIT_KEY.set(ctx, (key as u8).wrapping_sub(0x30)),
        0x70 => DRAW_EVERY.set(ctx, 1),
        0x71 => DRAW_EVERY.set(ctx, 2),
        0x72 => DRAW_EVERY.set(ctx, 3),
        0x73 => DRAW_EVERY.set(ctx, 4),
        0x6b => {
            if (VIEW_OFFSET_BYTE.get(ctx) as i8 as i32) > 0 && VIEW_LIMIT_0.get(ctx) == 0x320 {
                let v = VIEW_OFFSET_BYTE.get(ctx).wrapping_sub(1);
                VIEW_OFFSET_BYTE.set(ctx, v);
                VIEW_OFFSET_SAVED.set(ctx, v);
                crate::misc::slots::layout_slots(ctx, 1);
                set_view_to_offset(ctx);
            }
        }
        0x6d => {
            if (VIEW_OFFSET_BYTE.get(ctx) as i8 as i32) < 3 && VIEW_LIMIT_0.get(ctx) == 0x320 {
                let v = VIEW_OFFSET_BYTE.get(ctx).wrapping_add(1);
                VIEW_REFILL.set(ctx, 1);
                VIEW_OFFSET_BYTE.set(ctx, v);
                VIEW_OFFSET_SAVED.set(ctx, v);
                crate::minimap::clamp(ctx);
                crate::misc::slots::layout_slots(ctx, 1);
                set_view_to_offset(ctx);
            }
        }
        0x7a => {
            let large = (VIEW_LIMIT_0.get(ctx) == 0x280) as u8;
            crate::screen::switch_mode(ctx, hwnd, large);
            crate::minimap::clamp(ctx);
            crate::misc::slots::layout_slots(ctx, 1);
        }
        _ => {}
    }
}

/// A key released: TAB flips [`GAUGE_BY_MINIMAP`], F5 steps [`NUMBER_VALUE`] (0 to 3) unless the
/// selection byte is set.
fn key_up(ctx: &mut Ctx, key: u32) {
    match key {
        9 => {
            let v = (GAUGE_BY_MINIMAP.get(ctx) == 0) as u8;
            GAUGE_BY_MINIMAP.set(ctx, v);
            crate::misc::slots::layout_slots(ctx, 1);
        }
        0x74 if crate::misc::selection(ctx) == 0 => {
            let v = (NUMBER_VALUE.get(ctx) as u32 + 1) % 4;
            NUMBER_VALUE.set(ctx, v as u8);
        }
        _ => {}
    }
}

/// Guest `0x4181a1`: the window procedure. Destroy posts the quit message; paint begins and ends
/// the paint; activation stores its flag in [`ACTIVE_FLAG`] and marks the default table dirty; TAB
/// (key 9, system key up) calls the unported `0x43ee21`; the keys of the game screen are handled
/// by [`key_down`] and [`key_up`]; the mouse messages set the scroll position, the click and
/// button flags; every other message goes to `DefWindowProc` and its result is returned.
#[port(
    0x4181a1,
    abi = "stack0=hwnd:u32, stack1=msg:u32, stack2=wparam:u32, stack3=lparam:u32 -> eax",
    check = 0xafe3_05d4,
    clobbers = "edx, ecx, eflags"
)]
pub fn wnd_proc(ctx: &mut Ctx, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // The frame: 1 saved register and a 0x40 byte paint structure.
    ctx.with_stack(0x44, |ctx, paint| {
        match msg {
            2 => {
                ctx.call(POST_QUIT_MESSAGE, Regs::default(), &[0]);
            }
            0xf => {
                ctx.call(BEGIN_PAINT, Regs::default(), &[hwnd, paint]);
                ctx.call(END_PAINT, Regs::default(), &[hwnd, paint]);
            }
            0x14 => {}
            0x1c => {
                ACTIVE_FLAG.set(ctx, wparam as u8);
                DEFAULT_TABLE_DIRTY.set(ctx, 1);
            }
            0x100 => key_down(ctx, hwnd, wparam),
            0x101 => key_up(ctx, wparam),
            0x105 => {
                if wparam == 9 {
                    let ecx = ctx.call(PALETTE_CALL, Regs { ecx: lparam & !0xff00, ..Regs::default() }, &[]).ecx;
                    ACTIVE_FLAG.set(ctx, (ecx >> 8) as u8);
                }
            }
            0x200 => {
                SCROLL_X.set(ctx, lparam as u16);
                SCROLL_Y.set(ctx, (lparam >> 16) as u16);
            }
            0x201 => SCROLL_FLAG.set(ctx, 1),
            0x202 => CLICK_FLAG.set(ctx, 1),
            0x203 => {
                if (SCROLL_Y.get(ctx) as u32) < (VIEW_H.get(ctx) as u32) << 5 {
                    MOUSE_VIEW_FLAG.set(ctx, 1);
                } else {
                    SCROLL_FLAG.set(ctx, 1);
                }
            }
            0x204 => MOUSE_B_FLAG.set(ctx, 1),
            0x205 => MOUSE_C_FLAG.set(ctx, 1),
            _ => return ctx.call(DEF_WINDOW_PROC, Regs::default(), &[hwnd, msg, wparam, lparam]).eax,
        }
        0
    })
}
