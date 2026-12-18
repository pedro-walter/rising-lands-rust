//! The program: start-up, the message loop and the shutdown ([`win_main`]), and one pass of the
//! game ([`program_iteration`]).

use crate::layout::TICK_COUNTER;
use crate::layout::buildings::LOOP_FLAGS;
use crate::layout::map::{SCROLL_FLAG, SCROLL_X, SCROLL_Y};
use crate::layout::misc::{ACTIVE_FLAG, ANIM_TICK, MOUSE_B_FLAG, MOUSE_C_FLAG, QUIT_FLAG};
use crate::layout::sound::MAIN_WINDOW;
use crate::layout::trade::CLICK_FLAG;
use crate::port::{Mem, Regs, Resumable, port};
use crate::{screen, sound, startup, text, tick, window};
use rl_mem::Global;

/// The class and title `FindWindowA` looks for (`RISING LANDS`, `Rising Lands`).
const CLASS_FOUND: u32 = 0x494922;
const TITLE_FOUND: u32 = 0x494915;
/// The class name unregistered, and the instance it is unregistered with (never set).
const CLASS_UNREGISTERED: u32 = 0x4948d8;
const CLASS_INSTANCE: Global<u32> = Global::new(0x4e27e4);
/// The message box at the end: shown if the byte is set, with a fixed text and the error as its caption.
const ERROR_FLAG: Global<u8> = Global::new(0x4e28ec);
const ERROR_TEXT: u32 = 0x49492f;
const ERROR_CAPTION: u32 = 0x4e27ec;

/// The frame of [`win_main`]: a saved register, and the `MSG` at the bottom; the message's wParam in it.
const MAIN_FRAME: u32 = 0x20;
const MSG_WPARAM: u32 = 8;
/// The frame of [`program_iteration`]: three saved registers, and the `POINT` at the bottom.
const PASS_FRAME: u32 = 0x14;

/// Guest `0x460170` (`WinMain`): unless another copy of the game runs, makes the window and starts
/// the game, the sound and the CD; then handles the messages and, when there is none and the window
/// is active, runs the game ([`program_iteration`]) until told to quit; then shuts all down.
/// Returns the wParam of the last message. ECX, ESI, EDI and EBP are leftovers passed on.
#[port(
    0x460170,
    frame = 0x20,
    abi = "stack0=instance:u32, stack1=previous:u32, ecx=ecx:u32, esi=esi:u32, edi=edi:u32, ebp=ebp:u32 -> eax",
    pop = 16,
    check = 0xf350_c042,
    clobbers = "ecx, edx, eflags",
    resumable
)]
pub fn win_main(ctx: &mut Resumable, instance: u32, previous: u32, ecx: u32, esi: u32, edi: u32, ebp: u32) -> u32 {
    let msg = ctx.sp().wrapping_sub(MAIN_FRAME);
    ERROR_FLAG.set(ctx, 0);
    let (class, title) = (ctx.host_cstr(CLASS_FOUND), ctx.host_cstr(TITLE_FOUND));
    ctx.push_residue(&[CLASS_FOUND, TITLE_FOUND]);
    if ctx.host().win32.find_window(&class, &title) != 0 {
        return 0;
    }
    window::create_main_window(ctx, instance, previous);
    text::disable_ime(ctx);
    let hwnd = MAIN_WINDOW.get(ctx);
    window::activate_if(ctx, hwnd);
    sound::init_sound(ctx, 0);
    sound::cd_open(ctx);
    while QUIT_FLAG.get(ctx) == 0 {
        if ctx.peek_message(msg, false) != 0 {
            if ctx.get_message(msg) == 0 {
                break;
            }
            ctx.push_residue(&[msg]);
            ctx.host().win32.translate_message();
            ctx.dispatch_message(msg, Regs { ebx: 0, ecx, esi, edi, ebp, ..Regs::default() });
        } else if ACTIVE_FLAG.get(ctx) != 0 {
            program_iteration(ctx, ecx, esi, edi, ebp);
        } else {
            ctx.push_residue(&[]);
            ctx.host().win32.wait_message();
        }
        sound::start_waiting_channels_jump(ctx);
        sound::cd_update(ctx);
    }
    sound::cd_close(ctx);
    sound::shut_down(ctx);
    startup::free_mission_stub(ctx);
    let (class, instance) = (ctx.host_cstr(CLASS_UNREGISTERED), CLASS_INSTANCE.get(ctx));
    ctx.push_residue(&[CLASS_UNREGISTERED, instance]);
    ctx.host().win32.unregister_class(&class, instance);
    if ERROR_FLAG.get(ctx) != 0 {
        let (text, caption) = (ctx.host_cstr(ERROR_TEXT), ctx.host_cstr(ERROR_CAPTION));
        ctx.push_residue(&[0, ERROR_TEXT, ERROR_CAPTION, 0]);
        ctx.host().win32.message_box(&text, &caption, 0);
    }
    ctx.rd32(msg.wrapping_add(MSG_WPARAM))
}

/// Guest `0x47500e`: one pass of the game: counts it ([`LOOP_FLAGS`] counts every second one,
/// [`ANIM_TICK`] every third), reads the pointer, runs a tick ([`tick::run`]) and draws the screen
/// ([`screen::draw_frame`]). A button let go since is up from then on. The registers in are
/// leftovers passed on.
#[port(
    0x47500e,
    frame = 0x14,
    abi = "ecx=ecx:u32, esi=esi:u32, edi=edi:u32, ebp=ebp:u32",
    check = 0x0249_3de6,
    clobbers = "eax, eflags",
    resumable
)]
pub fn program_iteration(ctx: &mut Resumable, ecx: u32, esi: u32, edi: u32, ebp: u32) {
    let point = ctx.sp().wrapping_sub(PASS_FRAME);
    let pass = TICK_COUNTER.get(ctx).wrapping_add(1);
    TICK_COUNTER.set(ctx, pass);
    if pass & 1 == 0 {
        // The original counts in the whole dword.
        let n = ctx.rd32(LOOP_FLAGS.addr).wrapping_add(1);
        ctx.wr32(LOOP_FLAGS.addr, n);
    }
    if pass.is_multiple_of(3) {
        let n = ANIM_TICK.get(ctx).wrapping_add(1);
        ANIM_TICK.set(ctx, n);
    }
    ctx.push_residue(&[point]);
    let (_, (x, y)) = ctx.host().win32.get_cursor_pos();
    ctx.host_wr_bytes(point, &x.to_le_bytes());
    ctx.host_wr_bytes(point.wrapping_add(4), &y.to_le_bytes());
    SCROLL_X.set(ctx, x as u16);
    SCROLL_Y.set(ctx, y as u16);
    // Both at the same depth, with EBX = 3: the tick can read what drawing the lobby left (`tick::UNSET`).
    tick::run(ctx, 3, edi, ebp);
    screen::draw_frame(ctx, 3, ecx, point, esi, edi);
    if CLICK_FLAG.get(ctx) != 0 {
        CLICK_FLAG.set(ctx, 0);
        SCROLL_FLAG.set(ctx, 0);
    }
    if MOUSE_C_FLAG.get(ctx) != 0 {
        MOUSE_B_FLAG.set(ctx, 0);
        MOUSE_C_FLAG.set(ctx, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::SCREEN_ID;
    use crate::layout::objectives::VICTORY_FLAG;
    use crate::port::testing::FlatBackend;

    /// A pass of a screen that only polls a key and draws nothing (a mission won).
    fn pass(b: &mut FlatBackend) {
        b.polls_left = 1;
        SCREEN_ID.set(&mut b.mem, 0x13);
        VICTORY_FLAG.set(&mut b.mem, 1);
        let mut ctx = b.resumable_ctx();
        program_iteration(&mut Resumable::enter(&mut ctx), 0, 0, 0, 0);
        assert_eq!(b.polls_left, 0);
    }

    #[test]
    fn a_pass_counts_and_reads_the_pointer() {
        let mut b = FlatBackend::new(Default::default());
        b.cursor = (321, 1000);
        // The count of every second pass is a whole dword.
        b.mem.wr32(LOOP_FLAGS.addr, 0xff);
        for _ in 0..6 {
            pass(&mut b);
        }
        assert_eq!((TICK_COUNTER.get(&b.mem), ANIM_TICK.get(&b.mem)), (6, 2));
        assert_eq!(b.mem.rd32(LOOP_FLAGS.addr), 0x102);
        assert_eq!((SCROLL_X.get(&b.mem), SCROLL_Y.get(&b.mem)), (321, 599));
    }

    #[test]
    fn a_button_let_go_is_up_after_the_pass() {
        let flags = |b: &FlatBackend| [SCROLL_FLAG, CLICK_FLAG, MOUSE_B_FLAG, MOUSE_C_FLAG].map(|f| f.get(&b.mem));
        let mut b = FlatBackend::new(Default::default());
        SCROLL_FLAG.set(&mut b.mem, 1);
        MOUSE_B_FLAG.set(&mut b.mem, 1);
        pass(&mut b);
        assert_eq!(flags(&b), [1, 0, 1, 0], "both still down");
        MOUSE_C_FLAG.set(&mut b.mem, 1);
        pass(&mut b);
        assert_eq!(flags(&b), [1, 0, 0, 0]);
        CLICK_FLAG.set(&mut b.mem, 1);
        // The click would leave the screen.
        SCROLL_FLAG.set(&mut b.mem, 0);
        pass(&mut b);
        assert_eq!(flags(&b), [0, 0, 0, 0]);
    }

    /// The program ends at once when the quit flag is set, and no error box shows (`WinMain` clears
    /// the error flag first, and nothing else in the port sets it).
    #[test]
    fn win_main_with_quit_set_shuts_down_at_once() {
        let mut b = FlatBackend::new(Default::default());
        QUIT_FLAG.set(&mut b.mem, 1);
        let mut ctx = b.resumable_ctx();
        win_main(&mut Resumable::enter(&mut ctx), 0, 0, 0, 0, 0, 0);
        assert_eq!(b.notices.messages.len(), 0);
    }

    /// Messages are taken and dispatched until `GetMessage` finds the queue empty. Window 0 has no
    /// procedure, so the dispatch does nothing; the return value is the last message's wParam.
    #[test]
    fn win_main_takes_messages_until_the_queue_runs_dry() {
        let mut b = FlatBackend::new(Default::default());
        b.messages = [[0, 0x0010, 0, 0], [0, 0x0100, 0x41, 0], [0, 0x0012, 0x41, 0]].into();
        // peek, GetMessage, peek, GetMessage (empty: the loop ends).
        b.polls_left = 4;
        let mut ctx = b.resumable_ctx();
        let r = win_main(&mut Resumable::enter(&mut ctx), 0, 0, 0, 0, 0, 0);
        assert_eq!((r, b.messages.len(), b.polls_left), (0x41, 0, 0));
    }
}
