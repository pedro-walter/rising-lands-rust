//! The on-screen message queue ([`crate::layout::messages`]): a ring of 256 records filled from
//! the INI text file, read and aged by the game loop.

use crate::layout::buildings::LOOP_FLAGS;
use crate::layout::map::{VIEW_H, VIEW_W};
use crate::layout::messages::*;
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::port::{Ctx, Mem, port};
use crate::{sprites, text};

/// Guest `0x469908`: empties the queue: both indexes and both flag bytes to 0, and the first byte
/// of each of the 256 records to 0.
#[port(0x469908, abi = "", check = 0x2ea6_e16e, clobbers = "eax, eflags")]
pub fn clear(ctx: &mut Ctx) {
    MSG_READ.set(ctx, 0);
    MSG_WRITE.set(ctx, 0);
    MSG_FULL.set(ctx, 0);
    MSG_BYTE_59.set(ctx, 0);
    for i in 0..Message::COUNT {
        Message::at(i).set_kind(ctx, 0);
    }
}

/// The decimal INI key of `value`: three digits below 1000 (12 is `"012"`), else its last four
/// digits (1234 is `"1234"`, 12345 is `"2345"`).
fn key(value: u32) -> String {
    let digit = |d: u32| (b'0' + (d % 10) as u8) as char;
    if value >= 1000 {
        [value / 1000, value / 100, value / 10, value].iter().map(|&d| digit(d)).collect()
    } else {
        [value / 100, value / 10, value].iter().map(|&d| digit(d)).collect()
    }
}

/// Guest `0x46994b`: appends a message with `kind` and `value` unless the queue is full. The two
/// texts are read from the INI file at [`INI_FILE`], key = the digits of `value`, from the
/// sections `EVENEMENT` (into the event text) and `TEXTE` (into the text); an `*` in the text cuts
/// it there and its position + 1 is kept ([`NO_STAR`] without one). The delay starts at
/// [`MSG_DELAY`]. The write index moves on (modulo 256), and when it meets the read index the
/// queue counts as full.
#[port(0x46994b, abi = "eax=kind:u8, edx=value:u16", check = 0x0b5b_2bf9, clobbers = "eax, edx, eflags")]
pub fn push(ctx: &mut Ctx, kind: u8, value: u16) {
    if MSG_FULL.get(ctx) != 0 {
        return;
    }
    let index = MSG_WRITE.get(ctx) as u32;
    let msg = Message::at(index);
    msg.set_kind(ctx, kind);
    msg.set_value(ctx, value);
    let key = key(value as u32);
    let file = ctx.host_cstr(INI_FILE);
    for (section, default, offset) in
        [(INI_EVENT_SECTION, INI_EVENT_DEFAULT, EVENT_TEXT_OFFSET), (INI_TEXT_SECTION, INI_TEXT_DEFAULT, TEXT_OFFSET)]
    {
        let (section, default) = (ctx.host_cstr(section), ctx.host_cstr(default));
        let (_, text) = ctx.host().win32.get_private_profile_string(&section, &key, &default, TEXT_CAPACITY, &file);
        ctx.host_wr_bytes(msg.addr + offset, &text);
    }
    // The first star cuts the text; the scan stops at the end of the string.
    let text = msg.addr + TEXT_OFFSET;
    let mut at = 0;
    let star = loop {
        match ctx.rd8(text + at) {
            STAR => break Some(at),
            0 => break None,
            _ => at += 1,
        }
    };
    match star {
        Some(at) => {
            msg.set_star_at(ctx, (at + 1) as u16);
            ctx.wr8(text + at, 0);
        }
        None => msg.set_star_at(ctx, NO_STAR),
    }
    msg.set_timer(ctx, MSG_DELAY);
    let next = ((index + 1) % 0x100) as u16;
    MSG_WRITE.set(ctx, next);
    if next == MSG_READ.get(ctx) {
        MSG_FULL.set(ctx, 1);
    }
}

/// Moves the read index on by one (modulo 256) and clears the full flag.
fn advance(ctx: &mut Ctx) {
    let next = ((MSG_READ.get(ctx) as u32 + 1) % 0x100) as u16;
    MSG_READ.set(ctx, next);
    MSG_FULL.set(ctx, 0);
}

/// Guest `0x469b85`: drops the oldest message: the read index moves on (modulo 256) and the
/// full flag clears.
#[port(0x469b85, abi = "", check = 0x9093_db1d, clobbers = "eax, eflags")]
pub fn pop(ctx: &mut Ctx) {
    advance(ctx);
}

/// Guest `0x469c33`: AL is 1 when the queue holds a message (the indexes differ), else 0; AH keeps
/// the high byte of the write index (the original loads AX with it first).
#[port(0x469c33, abi = "-> ax", check = 0xb727_748e, clobbers = "eflags")]
pub fn pending(ctx: &mut Ctx) -> u16 {
    let write = MSG_WRITE.get(ctx);
    (write & 0xff00) | (write != MSG_READ.get(ctx)) as u16
}

/// Guest `0x469dce`: ages the oldest message by one tick; when its timer reaches 0 it is dropped
/// as [`pop`] does. Nothing happens on an empty queue.
#[port(0x469dce, abi = "", check = 0x65a1_c0fb, clobbers = "eax, eflags")]
pub fn age(ctx: &mut Ctx) {
    if MSG_WRITE.get(ctx) == MSG_READ.get(ctx) {
        return;
    }
    let msg = Message::at(MSG_READ.get(ctx) as u32);
    let left = msg.timer(ctx).wrapping_sub(1);
    msg.set_timer(ctx, left);
    if left == 0 {
        advance(ctx);
    }
}

/// Guest `0x469c44`: draws the message being shown (the one at the read index) unless the queue
/// is empty or its timer is 399 (just pushed): lays out the overlay slots, draws the sprite of
/// an event message (when the first byte of its event text is set, cycling with the loop flags)
/// and its text centred in the bar above the bottom of the view, then the text after its star
/// on the line below.
#[port(0x469c44, abi = "", check = 0x1c93_6d5f, clobbers = "eax, eflags")]
pub fn draw_current(ctx: &mut Ctx) {
    let read = MSG_READ.get(ctx);
    if MSG_WRITE.get(ctx) == read {
        return;
    }
    let msg = Message::at(read as u32);
    if msg.timer(ctx) == 399 {
        return;
    }
    let off = VIEW_OFFSET_BYTE.get(ctx) as i8 as i32;
    let shift = (off as i16 as u16) << 5;
    let y = ((VIEW_H.get(ctx) as i32 - off) << 5).wrapping_sub(0x30);
    crate::misc::slots::layout_slots(ctx, 1);
    if ctx.rd8(msg.addr + EVENT_TEXT_OFFSET) as i8 != 0 {
        let index = (LOOP_FLAGS.get(ctx) as u16 & 0x1f).wrapping_add(0x2f3d);
        let sy = ((VIEW_H.get(ctx) as i32 - 2 - off) << 5) as i16 as u16;
        sprites::draw_clipped(ctx, shift, sy, index, 1);
    }
    let x1 = (((VIEW_W.get(ctx) as i32 - 1 - off) << 5) as i16) as u16;
    let (y0, y1) = (y as i16 as i32 as u32, (y.wrapping_add(0x10)) as i16 as u16);
    let x0 = shift as i16 as i32 as u32;
    // The text routine reads stack words it never sets: the frame is the original's, five saved
    // registers, then the pushed arguments and the return address.
    let call = |ctx: &mut Ctx, ret: u32, y0: u32, y1: u16, s: u32| {
        ctx.with_stack(0x14, |ctx, _| {
            ctx.with_stack(0x14, |ctx, at| {
                for (k, v) in [ret, s, 1, 0, 1].into_iter().enumerate() {
                    ctx.wr32(at + k as u32 * 4, v);
                }
                text::draw_text_centred(ctx, x0, y0, x1, y1, s, 1, 0, 1);
            })
        })
    };
    call(ctx, 0x469d66, y0, y1, msg.addr + TEXT_OFFSET);
    let star = msg.star_at(ctx);
    if star != NO_STAR {
        let y0 = (y.wrapping_add(0x10)) as i16 as i32 as u32;
        let y1 = (y.wrapping_add(0x20)) as i16 as u16;
        call(ctx, 0x469dc8, y0, y1, msg.addr + TEXT_OFFSET + star as u32);
    }
}

#[cfg(test)]
mod tests;
