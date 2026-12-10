//! The full-screen movies (intro, victory, defeat), played through MCI.

use crate::crt::string::memset;
use crate::layout::misc::PALETTE_ARG;
use crate::layout::sound::MAIN_WINDOW;
use crate::layout::video::DD_OBJECT;
use crate::port::{Ctx, Mem, Regs, Resumable, port};
use crate::{sound, video};
use rl_host::win32::{MCI_CLOSE, MCI_MODE_STOP, MCI_OPEN, MCI_PLAY, MCI_STATUS};

/// `MCI_WINDOW`.
const MCI_WINDOW: u32 = 0x841;
const WM_QUIT: u32 = 0x12;
const WM_KEYUP: u32 = 0x101;
const VK_ESCAPE: u32 = 0x1b;

/// The frame: six saved registers and 0xd8 bytes of locals.
const FRAME: u32 = 0xf0;
/// Locals, by their offset in the frame: the display mode (`DDSURFACEDESC`), the message, and the
/// parameters of `MCI_OPEN`, `MCI_STATUS`, `MCI_WINDOW` and `MCI_PLAY`.
const MODE: u32 = 0;
const MSG: u32 = 0x6c;
const OPEN: u32 = 0x88;
const STATUS: u32 = 0xa4;
const WINDOW: u32 = 0xbc;
const PLAY: u32 = 0xcc;

/// `mciSendCommandA(device, message, flags, params)`.
fn mci(ctx: &mut Ctx, device: u32, message: u32, flags: u32, params: u32) -> u32 {
    ctx.push_residue(&[device, message, flags, params]);
    let element = if message == MCI_OPEN {
        let name = ctx.rd32(params.wrapping_add(12));
        ctx.host_cstr(name)
    } else {
        String::new()
    };
    let (r, out) = ctx.host().win32.mci_send_command(device, message, flags, &element);
    if let Some(v) = out {
        ctx.host_wr_bytes(params.wrapping_add(4), &v.to_le_bytes());
    }
    r
}

/// `SetDisplayMode(width, height, bits)`.
fn set_display_mode(ctx: &mut Ctx, width: u32, height: u32, bits: u32) -> u32 {
    let dd = DD_OBJECT.get(ctx);
    ctx.push_residue(&[dd, width, height, bits]);
    ctx.host().ddraw.set_display_mode(dd, width, height, bits)
}

/// Guest `0x47c82c`: plays the movie file `name` to its end, or until Escape is released or the
/// program is told to quit. The sound system is shut down for it, and the screen goes to 640 by
/// 480 in 16-bit colour (8-bit when that fails); both are put back after it. Returns 0 when the
/// movie cannot be opened (nothing is put back then), else 1.
#[port(
    0x47c82c,
    frame = 0xf0,
    abi = "eax=name:u32, ebx=ebx:u32, ecx=ecx:u32, edx=edx:u32 -> eax",
    check = 0x46ac_1f3c,
    clobbers = "eflags",
    resumable
)]
pub fn play(ctx: &mut Resumable, name: u32, ebx: u32, ecx: u32, edx: u32) -> u32 {
    let at = ctx.sp().wrapping_sub(FRAME);
    sound::release_all_channels_jump(ctx, ebx, ecx, edx);
    sound::shut_down(ctx);
    if DD_OBJECT.get(ctx) != 0 {
        memset(ctx, at + MODE, 0, 0x6c);
        ctx.wr32(at + MODE, 0x6c);
        let dd = DD_OBJECT.get(ctx);
        ctx.push_residue(&[dd]);
        ctx.host().ddraw.flip_to_gdi_surface(dd);
        ctx.push_residue(&[dd, at + MODE]);
        let (_, (width, height)) = ctx.host().ddraw.get_display_mode(dd);
        // The rest of the description as the host's `GetDisplayMode` fills it in.
        for (o, v) in [(4, 0x9006), (8, height), (12, width), (16, width), (72, 32), (76, 0x20), (84, 8)] {
            ctx.host_wr_bytes(at + MODE + o, &u32::to_le_bytes(v));
        }
        if (set_display_mode(ctx, 640, 480, 16) as i32) < 0 {
            set_display_mode(ctx, 640, 480, 8);
        }
    }
    let window = MAIN_WINDOW.get(ctx);
    ctx.wr32(at + OPEN + 0x18, window);
    ctx.wr32(at + OPEN + 0xc, name);
    ctx.wr32(at + OPEN + 0x14, 0x4000_0000);
    if mci(ctx, 0, MCI_OPEN, 0x30200, at + OPEN) != 0 {
        return 0;
    }
    let window = MAIN_WINDOW.get(ctx);
    ctx.wr32(at + WINDOW + 4, window);
    let device = ctx.rd32(at + OPEN + 4);
    mci(ctx, device, MCI_WINDOW, 0x10000, at + WINDOW);
    mci(ctx, device, MCI_PLAY, 0, at + PLAY);
    loop {
        if ctx.peek_message(at + MSG, true) != 0 {
            match (ctx.rd32(at + MSG + 4), ctx.rd32(at + MSG + 8)) {
                (WM_QUIT, code) => {
                    ctx.push_residue(&[code]);
                    ctx.host().win32.post_quit_message(code);
                    break;
                }
                (WM_KEYUP, VK_ESCAPE) => break,
                _ => {}
            }
            // `TranslateMessage` does nothing here.
            ctx.push_residue(&[at + MSG]);
            ctx.dispatch_message(at + MSG, Regs { ebx: device, esi: name, edi: 4, ..Regs::default() });
            continue;
        }
        ctx.wr32(at + STATUS + 8, 4);
        if mci(ctx, device, MCI_STATUS, 0x100, at + STATUS) == 0 && ctx.rd32(at + STATUS + 4) == MCI_MODE_STOP {
            break;
        }
    }
    mci(ctx, device, MCI_CLOSE, 2, 0);
    if DD_OBJECT.get(ctx) != 0 {
        let (height, width) = (ctx.rd32(at + MODE + 8), ctx.rd32(at + MODE + 12));
        set_display_mode(ctx, width, height, 8);
        let palette = PALETTE_ARG.get(ctx);
        if palette != 0 {
            video::set_palette(ctx, palette);
        }
    }
    sound::init_sound(ctx, 0);
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::sound::DIRECT_SOUND;
    use crate::port::testing::FlatBackend;

    const OTHER: [u32; 4] = [0x1000, 0x200, 1, 2];
    const ESCAPE_UP: [u32; 4] = [0x1000, WM_KEYUP, VK_ESCAPE, 0];
    const QUIT: [u32; 4] = [0, WM_QUIT, 3, 0];

    /// Plays a movie (one that is over at once) with `messages` in the queue. Returns the polls
    /// made, the messages left, and whether the program was told to quit.
    fn run(messages: &[[u32; 4]]) -> (u32, usize, bool) {
        let mut b = FlatBackend::new(Default::default());
        b.messages = messages.iter().copied().collect();
        b.polls_left = 100;
        let mut ctx = b.resumable_ctx();
        DD_OBJECT.set(&mut ctx, 0x60_0000);
        // The sound system does not start again (it has no files here).
        DIRECT_SOUND.set(&mut ctx, 1);
        ctx.host().ddraw.set_display_mode(0, 800, 600, 8);
        assert_eq!(play(&mut Resumable::enter(&mut ctx), 0x60_1000, 0, 0, 0), 1);
        assert_eq!(ctx.host().ddraw.get_display_mode(0).1, (800, 600), "the display mode is put back");
        (100 - b.polls_left, b.messages.len(), b.notices.quit)
    }

    #[test]
    fn a_movie_ends_by_itself_or_on_escape_or_quit() {
        assert_eq!(run(&[OTHER, OTHER]), (3, 0, false), "over at the first empty poll");
        assert_eq!(run(&[OTHER, ESCAPE_UP, OTHER]), (2, 1, false));
        assert_eq!(run(&[QUIT, OTHER]), (1, 1, true));
    }
}
