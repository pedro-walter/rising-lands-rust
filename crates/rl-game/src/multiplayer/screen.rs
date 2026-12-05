//! The lobby screen. *Unverified*: single-player scenarios never open it.

use super::{draw_cursor_list, draw_lobby_names, text_at};
use crate::layout::sprites::SCREEN_BUFFER;
use crate::port::{Ctx, Mem, port};
use crate::{sprites, video};

/// Where the lobby title text is kept.
const TITLE_TEXT: u32 = 0x4e03a0;
/// The backing store of the strip at the bottom (a dword at `0x4e177c`).
const STRIP_BACKING: u32 = 0x4e177c;
/// The backing store of the title bar (a dword at `0x4e1774`).
const TITLE_BACKING: u32 = 0x4e1774;

/// Guest `0x4697bc`: draws the lobby screen on the back surface (locked and unlocked around
/// it) and presents it: the title bar from its backing store, the title text, the cursor list
/// and the player names, the strip at the bottom, and four columns of twenty small filled
/// spans (colour 0 of the tint table), each span 15 pixels higher than the one before, the
/// columns 0x67 pixels apart.
#[port(0x4697bc, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw(ctx: &mut Ctx) {
    let back = video::lock_back(ctx);
    SCREEN_BUFFER.set(ctx, back);
    let buf = ctx.rd32(TITLE_BACKING);
    sprites::put_rect(ctx, 0x24, 0x91, 0x12a, 0x14, buf);
    // The frame of this function: 6 saved registers and 0x18 bytes of locals.
    text_at(ctx, 0x30, 0x469813, 0x24, 0x91, 0x14e, 0xa5, TITLE_TEXT, 1);
    draw_cursor_list(ctx);
    draw_lobby_names(ctx);
    let buf = ctx.rd32(STRIP_BACKING);
    sprites::put_rect(ctx, 0x2e, 0x22d, 0x113, 5, buf);
    let colour = sprites::tint_colour(ctx, 0);
    for column in 0..4u32 {
        let x0 = (column * 0x67 + 0x1ba) as u16;
        let x1 = (column * 0x67 + 0x1be) as u16;
        let (mut y0, mut y1) = (0x1a9u16, 0x1b3u16);
        for _ in 0..0x14 {
            sprites::fill_span_bytes(ctx, x0, y0, x1, y1, colour, 0);
            y0 = y0.wrapping_sub(0xf);
            y1 = y1.wrapping_sub(0xf);
        }
    }
    let back = SCREEN_BUFFER.get(ctx);
    video::unlock_back(ctx, back);
    video::present(ctx, 1);
}
