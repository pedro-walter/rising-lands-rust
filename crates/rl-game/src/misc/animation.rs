//! Animation and image files: the opener and the frame reader of an animation record (a 0x94-byte
//! block holding its header, the file handle at +0x80 and a pixel and palette holder at +0x84),
//! and the loader of a palette plus compressed image. Roles are *unverified*.

use crate::crt::{io, stdio, string};
use crate::memory::{alloc_block_locked, alloc_locked, free_locked, free_locked_inline};
use crate::misc::util::lz_decompress;
use crate::port::{Ctx, Mem, Regs, port};
use crate::sound::IndexPlace;
use crate::{memory, messages, sound, sprites};

/// Guest `0x45a60c`: opens the animation file `path` into a new record. With `mode` 0 the file
/// is opened and its 0x80-byte header read into the record (a header whose word at +4 is 0xaf12
/// also moves the file to the offset at +0x50; any other word is accepted as it is). A non-zero
/// `mode`, an open or a read that fails frees the record and gives 0. Else the frame counter
/// (+0x88) is -1, +0x8c is 0, +0x90 the time, and the holder at +0x84 is made of two dwords: the
/// pixel block (width at +8 times height at +0xa) and a 0x300-byte palette. Returns the record.
#[port(
    0x45a60c,
    frame = 0x10,
    abi = "eax=path:u32, edx=mode:u32 -> eax",
    check = 0x0c3d_22ca,
    clobbers = "edx, eflags"
)]
pub fn open_animation(ctx: &mut Ctx, path: u32, mode: u32) -> u32 {
    let rec = alloc_block_locked(ctx, 0x94);
    if rec == 0 {
        return 0;
    }
    let mut failed = true;
    if mode == 0 {
        let fd = io::open(ctx, path, path, 0x200);
        ctx.wr32(rec.wrapping_add(0x80), fd);
        if (fd as i32) >= 0 && (io::read(ctx, fd, rec, 0x80) as i32) >= 0 {
            if ctx.rd16(rec.wrapping_add(4)) == 0xaf12 {
                let (fd, at) = (ctx.rd32(rec.wrapping_add(0x80)), ctx.rd32(rec.wrapping_add(0x50)));
                io::lseek(ctx, fd, at, 0);
            }
            failed = false;
        }
    }
    if failed {
        free_locked(ctx, rec);
        return 0;
    }
    ctx.wr32(rec.wrapping_add(0x88), u32::MAX);
    ctx.wr32(rec.wrapping_add(0x8c), 0);
    let now = ctx.host().win32.time_get_time();
    ctx.wr32(rec.wrapping_add(0x90), now);
    let holder = alloc_block_locked(ctx, 8);
    ctx.wr32(rec.wrapping_add(0x84), holder);
    let palette = alloc_block_locked(ctx, 0x300);
    let holder = ctx.rd32(rec.wrapping_add(0x84));
    ctx.wr32(holder.wrapping_add(4), palette);
    let size = (ctx.rd16(rec.wrapping_add(8)) as u32).wrapping_mul(ctx.rd16(rec.wrapping_add(0xa)) as u32);
    let pixels = alloc_block_locked(ctx, size);
    let holder = ctx.rd32(rec.wrapping_add(0x84));
    ctx.wr32(holder, pixels);
    rec
}

/// Palette chunk (types 4 and 0xb): packets of a skip (low byte, in colours) and a count (high
/// byte, 0 meaning 256 colours) copied as RGB triples. The destination only advances by the skips.
fn palette_chunk(ctx: &mut Ctx, rec: u32, mut p: u32) -> u32 {
    let holder = ctx.rd32(rec.wrapping_add(0x84));
    let mut pal = ctx.rd32(holder.wrapping_add(4));
    let mut packets = ctx.rd16(p) as u32;
    p = p.wrapping_add(2);
    loop {
        let w = ctx.rd16(p) as u32;
        p = p.wrapping_add(2);
        pal = pal.wrapping_add((w & 0xff) * 3);
        let mut n = (w >> 8) * 3;
        if n == 0 {
            n = 0x300;
        }
        for i in 0..n {
            let b = ctx.rd8(p.wrapping_add(i));
            ctx.wr8(pal.wrapping_add(i), b);
        }
        p = p.wrapping_add(n);
        packets = packets.wrapping_sub(1);
        if packets == 0 {
            break;
        }
    }
    if p & 1 != 0 {
        p = p.wrapping_add(1);
    }
    let flags = ctx.rd8(rec.wrapping_add(0x8c)) | 1;
    ctx.wr8(rec.wrapping_add(0x8c), flags);
    p
}

/// Line chunk (type 7): per line, packets of word runs. A count of 0 ends the line; a count below
/// 0x8000 is that many packets of (skip bytes, signed word count: positive copies words, negative
/// repeats one word); the counts that would be 0x8000 to 0xbfff (the last byte of a line) cannot
/// come out of the signed read; a negative count skips that many whole lines.
fn line_chunk(ctx: &mut Ctx, rec: u32, mut p: u32) -> u32 {
    let holder = ctx.rd32(rec.wrapping_add(0x84));
    let mut dst = ctx.rd32(holder);
    let mut lines = ctx.rd16(p) as u32;
    p = p.wrapping_add(2);
    loop {
        let mut rem = ctx.rd16(rec.wrapping_add(8)) as u32;
        let mut flag;
        loop {
            let count = ctx.rd16(p) as i16 as i32 as u32;
            p = p.wrapping_add(2);
            if count == 0 {
                flag = 1u32;
            } else if count >= 0xc000 {
                dst = dst.wrapping_sub(count.wrapping_mul(rem));
                flag = 0;
            } else if count >= 0x8000 {
                dst = dst.wrapping_add(rem);
                rem = 0;
                ctx.wr8(dst.wrapping_sub(1), count as u8);
                flag = 0;
            } else {
                let mut packets = count;
                loop {
                    let skip = ctx.rd8(p) as u32;
                    p = p.wrapping_add(1);
                    rem = rem.wrapping_sub(skip);
                    dst = dst.wrapping_add(skip);
                    let words = ctx.rd8(p) as i8 as i32;
                    let after = p.wrapping_add(3);
                    p = p.wrapping_add(1);
                    let bytes = (words as u32).wrapping_mul(2);
                    if words >= 0 {
                        rem = rem.wrapping_sub(bytes);
                        if words & 1 != 0 {
                            let w = ctx.rd16(p);
                            ctx.wr16(dst, w);
                            dst = dst.wrapping_add(2);
                            p = after;
                        }
                        for _ in 0..words >> 1 {
                            let d = ctx.rd32(p);
                            ctx.wr32(dst, d);
                            p = p.wrapping_add(4);
                            dst = dst.wrapping_add(4);
                        }
                        flag = u32::MAX;
                    } else {
                        rem = rem.wrapping_add(bytes);
                        let w = ctx.rd16(p);
                        p = after;
                        for _ in 0..-words {
                            ctx.wr16(dst, w);
                            dst = dst.wrapping_add(2);
                        }
                        flag = 1;
                    }
                    packets = packets.wrapping_sub(1);
                    if packets == 0 {
                        break;
                    }
                }
            }
            if flag != 0 {
                break;
            }
        }
        dst = dst.wrapping_add(rem);
        lines = lines.wrapping_sub(1);
        if lines == 0 {
            return p;
        }
    }
}

/// Run chunk (type 0xf): per line, one ignored byte, then packets of a signed count: positive
/// repeats the next byte, negative copies that many bytes, until the line's width is used up.
fn run_chunk(ctx: &mut Ctx, rec: u32, mut p: u32) -> u32 {
    let holder = ctx.rd32(rec.wrapping_add(0x84));
    let mut dst = ctx.rd32(holder);
    let mut lines = ctx.rd16(rec.wrapping_add(0xa)) as u32;
    loop {
        let mut rem = ctx.rd16(rec.wrapping_add(8)) as u32;
        p = p.wrapping_add(1);
        loop {
            let count = ctx.rd8(p) as i8 as i32;
            p = p.wrapping_add(1);
            if count >= 0 {
                rem = rem.wrapping_sub(count as u32);
                let v = ctx.rd8(p);
                p = p.wrapping_add(1);
                let mut n = count as u32;
                loop {
                    ctx.wr8(dst, v);
                    dst = dst.wrapping_add(1);
                    n = n.wrapping_sub(1);
                    if n == 0 {
                        break;
                    }
                }
            } else {
                rem = rem.wrapping_add(count as u32);
                for _ in 0..-count {
                    let b = ctx.rd8(p);
                    p = p.wrapping_add(1);
                    ctx.wr8(dst, b);
                    dst = dst.wrapping_add(1);
                }
            }
            if rem == 0 {
                break;
            }
        }
        lines = lines.wrapping_sub(1);
        if lines == 0 {
            return p;
        }
    }
}

/// Raw chunk (type 0x10): the whole frame, width times height bytes.
fn raw_chunk(ctx: &mut Ctx, rec: u32, mut p: u32) -> u32 {
    let mut n = (ctx.rd16(rec.wrapping_add(8)) as u32).wrapping_mul(ctx.rd16(rec.wrapping_add(0xa)) as u32);
    let holder = ctx.rd32(rec.wrapping_add(0x84));
    let mut dst = ctx.rd32(holder);
    while n & 3 != 0 {
        let b = ctx.rd8(p);
        ctx.wr8(dst, b);
        n -= 1;
        p = p.wrapping_add(1);
        dst = dst.wrapping_add(1);
    }
    n >>= 2;
    for _ in 0..n {
        let d = ctx.rd32(p);
        ctx.wr32(dst, d);
        p = p.wrapping_add(4);
        dst = dst.wrapping_add(4);
    }
    p
}

/// Guest `0x45a73b`: reads the next frame of the animation record `rec` from its file: a size
/// dword, then that many bytes less four into a new block, whose chunks (a header of a dword and a
/// type word; the word at +2 of the block counts them, they start at +0xc) draw into the record's
/// pixels and palette: 4 and 0xb the palette, 7 lines of word runs, 0xf lines of byte runs, 0x10
/// the raw frame, 0x12 skipped (six bytes past the header, then by the dword there); other types have no data. Frees the block, counts
/// the frame (+0x88) and stamps the time (+0x90). Returns 0, or 1 when a read fails (the block
/// freed in the second case).
#[port(0x45a73b, abi = "eax=rec:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn read_frame(ctx: &mut Ctx, rec: u32) -> u32 {
    // Six saved registers, four locals and the pushed record: the size read goes to the first
    // local, one dword above the record.
    ctx.with_stack(0x2c, |ctx, locals| {
        let fd = ctx.rd32(rec.wrapping_add(0x80));
        let mut result = 0;
        if (io::read(ctx, fd, locals.wrapping_add(4), 4) as i32) < 0 {
            result = 1;
        } else {
            let len = ctx.rd32(locals.wrapping_add(4)).wrapping_sub(4);
            let block = alloc_block_locked(ctx, len);
            let fd = ctx.rd32(rec.wrapping_add(0x80));
            if (io::read(ctx, fd, block, len) as i32) < 0 {
                free_locked_inline(ctx, block);
                result = 1;
            } else {
                let mut chunks = ctx.rd16(block.wrapping_add(2)) as u32;
                let mut p = block.wrapping_add(0xc);
                loop {
                    chunks = chunks.wrapping_sub(1);
                    if chunks == u32::MAX {
                        break;
                    }
                    let kind = ctx.rd16(p.wrapping_add(4));
                    p = p.wrapping_add(6);
                    p = match kind {
                        4 | 0xb => palette_chunk(ctx, rec, p),
                        7 => line_chunk(ctx, rec, p),
                        0xf => run_chunk(ctx, rec, p),
                        0x10 => raw_chunk(ctx, rec, p),
                        0x12 => {
                            let at = p.wrapping_add(6);
                            at.wrapping_add(ctx.rd32(at))
                        }
                        _ => p,
                    };
                }
                free_locked_inline(ctx, block);
            }
        }
        let n = ctx.rd32(rec.wrapping_add(0x88)).wrapping_add(1);
        ctx.wr32(rec.wrapping_add(0x88), n);
        let now = ctx.host().win32.time_get_time();
        ctx.wr32(rec.wrapping_add(0x90), now);
        result
    })
}

/// Guest `0x45f414`: loads an image from the stream `file`: a four-byte tag (checked), a
/// 0x300-byte palette (read into `pal`, or skipped when 0), a second tag (checked), the size of
/// the compressed data, the data (into a block that is freed afterwards) and its decompression
/// into `dst`. Returns 1, or 0 (a failed tag gives the tag comparison with its low byte cleared).
#[port(
    0x45f414,
    abi = "eax=file:u32, edx=dst:u32, ebx=pal:u32 -> eax",
    check = 0x3396_c996,
    clobbers = "edx, ebx, eflags"
)]
pub fn load_image(ctx: &mut Ctx, file: u32, dst: u32, pal: u32) -> u32 {
    // Four saved registers and three dwords of locals: the tag, then the size at +8.
    ctx.with_stack(0x1c, |ctx, tag| {
        stdio::fread(ctx, tag, 4, 1, file);
        let c = string::strncmp(ctx, tag, 0x4948c9, 4);
        if c != 0 {
            return c as u32 & !0xff;
        }
        if pal == 0 {
            stdio::fseek(ctx, file, 0x300, 1);
        } else {
            stdio::fread(ctx, pal, 0x300, 1, file);
        }
        stdio::fread(ctx, tag, 4, 1, file);
        let c = string::strncmp(ctx, tag, 0x4948ce, 4);
        if c != 0 {
            return c as u32 & !0xff;
        }
        stdio::fread(ctx, tag.wrapping_add(8), 4, 1, file);
        let size = ctx.rd32(tag.wrapping_add(8));
        let block = alloc_locked(ctx, size);
        if block == 0 {
            return 0;
        }
        stdio::fread(ctx, block, size, 1, file);
        let size = ctx.rd32(tag.wrapping_add(8));
        lz_decompress(ctx, block, dst, size);
        free_locked(ctx, block);
        1
    })
}

/// Guest `0x45f4f6`: opens the file `path` and loads an image from it into `dst` ([`load_image`]
/// with the palette `pal`) when its first tag matches and the two words that follow equal the
/// low words of `width` and `height`. Nothing happens when `dst` is 0. Returns 1 on success.
/// The stream is closed on every path but a bad first tag (as in the original). The rest of EAX
/// is whatever the last call left there.
#[port(
    0x45f4f6,
    abi = "eax=path:u32, edx=dst:u32, ebx=width:u32, ecx=height:u32, stack0=pal:u32 -> eax",
    check = 0x6eac_33e8,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn load_image_checked(ctx: &mut Ctx, path: u32, dst: u32, width: u32, height: u32, pal: u32) -> u32 {
    if dst == 0 {
        return path & !0xff;
    }
    // Three saved registers and the return address, then four dwords of locals: the size words
    // at +0, the tag at +4.
    ctx.with_stack(0x1c, |ctx, buf| {
        let f = stdio::fopen_plain(ctx, path, 0x4948d3);
        if f == 0 {
            return 0;
        }
        stdio::fread(ctx, buf.wrapping_add(4), 4, 1, f);
        let c = string::strncmp(ctx, buf.wrapping_add(4), 0x4948c4, 4);
        if c != 0 {
            return c as u32 & !0xff;
        }
        stdio::fread(ctx, buf, 4, 1, f);
        if width as u16 == ctx.rd16(buf) && height as u16 == ctx.rd16(buf.wrapping_add(2)) {
            let ok = load_image(ctx, f, dst, pal) & 0xff != 0;
            let r = stdio::fclose(ctx, f);
            return if ok { (r & !0xff) | 1 } else { r & !0xff };
        }
        stdio::fclose(ctx, f) & !0xff
    })
}

/// The drive prefix of the game's CD (a string), used to build the paths of the movies.
const CD_DRIVE: u32 = 0x509594;

/// Appends the string at `src` (and its end) at `dst`.
fn put_str(ctx: &mut Ctx, dst: u32, src: u32) {
    let mut i = 0;
    loop {
        let b = ctx.rd8(src.wrapping_add(i));
        ctx.wr8(dst.wrapping_add(i), b);
        if b == 0 {
            return;
        }
        i += 1;
    }
}

/// The end of the string at `p`.
fn str_end(ctx: &Ctx, p: u32) -> u32 {
    let mut end = p;
    while ctx.rd8(end) != 0 {
        end = end.wrapping_add(1);
    }
    end
}

/// Guest `0x43ec48`: opens the credits movie: builds the path (CD prefix, the movies folder at
/// `0x49448c`, the file name at `0x494495`) in a 0x100-byte buffer, opens it as an animation
/// ([`open_animation`]) into `0x4e1780` and, when that worked, stops the CD music
/// ([`sound::cd_stop`]) and clears the word at `0x4e1784`.
#[port(0x43ec48, abi = "", check = 0x66c5_021f, clobbers = "eax, eflags")]
pub fn open_credits(ctx: &mut Ctx) {
    // Four saved registers and the 0x100-byte path.
    ctx.with_stack(0x10c, |ctx, path| {
        put_str(ctx, path, CD_DRIVE);
        for part in [0x49448c, 0x494495] {
            let end = str_end(ctx, path);
            put_str(ctx, end, part);
        }
        let stream = ctx.with_stack(4, |ctx, _| open_animation(ctx, path, 0));
        ctx.wr32(0x4e1780, stream);
        if stream != 0 {
            ctx.with_stack(4, |ctx, _| sound::cd_stop(ctx));
            ctx.wr16(0x4e1784, 0);
        }
    });
}

/// Guest `0x4580d4`: opens the movie `name` once (while the byte at `0x4e1b0e` is 0): builds the
/// path (CD prefix, the folder at `0x494878`, `name`, the extension at `0x494881`) in the buffer at
/// `0x4e1b18`, opens it as an animation ([`open_animation`]) into `0x4e1b10` and, when that
/// worked, stops the CD music ([`sound::cd_stop`]), clears the word at `0x4e1b0c` and sets the
/// bytes at `0x4e1b0e`, `0x4e05a2` and `0x4e1b14` to 1.
#[port(0x4580d4, abi = "eax=name:u32", check = 0x16c4_ee6d, clobbers = "eax, eflags")]
pub fn open_movie(ctx: &mut Ctx, name: u32) {
    const PATH: u32 = 0x4e1b18;
    if ctx.rd8(0x4e1b0e) != 0 {
        return;
    }
    put_str(ctx, PATH, CD_DRIVE);
    for part in [0x494878, name, 0x494881] {
        let end = str_end(ctx, PATH);
        put_str(ctx, end, part);
    }
    // Four saved registers and the return address of each call.
    let stream = ctx.with_stack(0x14, |ctx, _| open_animation(ctx, PATH, 0));
    ctx.wr32(0x4e1b10, stream);
    if stream != 0 {
        ctx.with_stack(0x14, |ctx, _| sound::cd_stop(ctx));
        ctx.wr16(0x4e1b0c, 0);
        ctx.wr8(0x4e1b0e, 1);
        ctx.wr8(0x4e05a2, 1);
        ctx.wr8(0x4e1b14, 1);
    }
}

/// Guest `0x458088`: closes the movie opened by [`open_movie`] (frees the record at `0x4e1b10`),
/// clears the bytes at `0x4e1b0e` and `0x4e1b14`, sets the one at `0x4e05a2`, pops a message,
/// releases every sound channel and starts the sound 0x40100 of the first bank.
#[port(0x458088, abi = "", check = 0xd19f_8a9e, clobbers = "eax, eflags")]
pub fn close_movie(ctx: &mut Ctx) {
    const CHANNEL_INDEX: u32 = 0x496cd0;
    // Three saved registers and the return address of each call.
    ctx.with_stack(0x10, |ctx, _| {
        let record = ctx.rd32(0x4e1b10);
        memory::close_and_free(ctx, record);
        ctx.wr8(0x4e05a2, 1);
        ctx.wr8(0x4e1b0e, 0);
        ctx.wr8(0x4e1b14, 0);
        messages::pop(ctx);
        // The saved registers it leaves on the stack come from here: EBX, ECX and EDX.
        sound::release_all_channels_jump(ctx, CHANNEL_INDEX, 0, 1);
        ctx.with_stack(4, |ctx, _| {
            sound::start_in_bank(ctx, 0x41, 0x40100, IndexPlace::At(CHANNEL_INDEX), 0, 0x100);
        });
    });
}

/// The palette routine `0x43ee31` (not ported: it goes through DirectDraw COM calls).
const SET_PALETTE: u32 = 0x43ee31;

/// Guest `0x458c10`: reads frames of the animation record `rec` until its counter (+0x88) reaches
/// `target` (signed), stopping after a read that fails. Then, when the palette flag (bit 0 of
/// +0x8c) is set and no read failed, sets the palette (the dword at +4 of the holder at +0x84) and
/// clears the flag. Returns 1 when a read failed, else 0.
#[port(0x458c10, abi = "eax=rec:u32, edx=target:u32 -> eax", check = 0xec4a_58bc, clobbers = "edx, eflags")]
pub fn read_frames_to(ctx: &mut Ctx, rec: u32, target: u32) -> u32 {
    // Two saved registers.
    ctx.with_stack(8, |ctx, _| {
        let mut failed = 0u32;
        while (target as i32) > ctx.rd32(rec.wrapping_add(0x88)) as i32 && failed == 0 {
            if read_frame(ctx, rec) != 0 {
                failed = 1;
            }
        }
        let flags = ctx.rd8(rec.wrapping_add(0x8c));
        if flags & 1 != 0 && failed == 0 {
            let holder = ctx.rd32(rec.wrapping_add(0x84));
            let palette = ctx.rd32(holder.wrapping_add(4));
            ctx.call(SET_PALETTE, Regs { eax: palette, ..Regs::default() }, &[]);
            ctx.wr8(rec.wrapping_add(0x8c), flags & 0xfe);
        }
        failed
    })
}

/// Guest `0x45abb1`: the frames elapsed since the record's time stamp (+0x90), by the frame time
/// at +0x10: `(now - stamp) / frame_time` as unsigned 32-bit values. A zero frame time is a divide
/// error in the original and a panic here.
#[port(0x45abb1, abi = "eax=rec:u32 -> eax", check = 0x7111_eb98, clobbers = "eflags")]
pub fn frames_elapsed(ctx: &mut Ctx, rec: u32) -> u32 {
    let now = ctx.host().win32.time_get_time();
    let stamp = ctx.rd32(rec.wrapping_add(0x90));
    let frame_time = ctx.rd32(rec.wrapping_add(0x10));
    now.wrapping_sub(stamp) / frame_time
}

/// Half of `v` rounded toward zero (an `sar` after adding the sign).
fn half(v: i32) -> i32 {
    (v - (v >> 31)) >> 1
}

/// Guest `0x4581bc`: one step of the movie opened by [`open_movie`] (nothing unless the byte at
/// `0x4e1b0e` is set). The picture is centred in the view limits (`0x49a018`, two words). While
/// the frame counter (word at `0x4e1b0c`, grown by the frames elapsed on the record's clock) is
/// below the record's length (+6) and the intro flag (`0x4e1b14`) is clear, it starts the
/// movie's sound the first time (when the channel at `0x496cd0` is free), draws the frame sprite
/// 0x2b1c, reads the frames up to the counter ([`read_frames_to`]) and copies the picture rows
/// (+8 wide, +0xa high, from the pixels at the holder +0x84) to the screen; once the counter
/// reaches the length the flag is set. Otherwise the flag is cleared, the strip below the picture
/// is filled, and the movie goes on (its sound restarted) or, when finished, is closed (record
/// freed, bytes at `0x4e1b0e`, `0x4e1b14` cleared, the one at `0x4e05a2` set, a message popped,
/// sound 0x40100 started). The registers the sound release leaves on the stack are not
/// reproduced (they hold callee leftovers).
#[port(0x4581bc, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn movie_step(ctx: &mut Ctx) {
    const CHANNEL: u32 = 0x496cd0;
    const COUNTER: u32 = 0x4e1b0c;
    const INTRO: u32 = 0x4e1b14;
    // Six saved registers and one local.
    ctx.with_stack(0x1c, |ctx, _| {
        if ctx.rd8(0x4e1b0e) == 0 {
            return;
        }
        let rec = ctx.rd32(0x4e1b10);
        let (vw, vh) = (ctx.rd16(0x49a018) as i32, ctx.rd16(0x49a01a) as i32);
        let (w, h) = (ctx.rd16(rec.wrapping_add(8)) as i32, ctx.rd16(rec.wrapping_add(0xa)) as i32);
        let x = half(vw - w);
        let y = half(vh - h);
        let mut dst = (vw as u32).wrapping_mul(y as u32).wrapping_add(x as u32).wrapping_add(ctx.rd32(0x508f70));
        let holder = ctx.rd32(rec.wrapping_add(0x84));
        let mut src = ctx.rd32(holder);
        let mut playing = false;
        if ctx.rd8(INTRO) == 0 {
            let elapsed = frames_elapsed(ctx, rec);
            let counter = ctx.rd16(COUNTER).wrapping_add(elapsed as u16);
            ctx.wr16(COUNTER, counter);
            let rec = ctx.rd32(0x4e1b10);
            if counter < ctx.rd16(rec.wrapping_add(6)) {
                playing = true;
                if ctx.rd32(CHANNEL) != u32::MAX {
                    ctx.with_stack(4, |ctx, _| {
                        sound::start_in_bank(ctx, 0x41, 0x40200, IndexPlace::At(0x496cd4), 1, 0x100);
                    });
                }
                sprites::draw_clipped(ctx, x.wrapping_sub(0x10) as u16, y.wrapping_sub(0x10) as u16, 0x2b1c, 1);
                let rec = ctx.rd32(0x4e1b10);
                let counter = ctx.rd16(COUNTER) as u32;
                read_frames_to(ctx, rec, counter);
                let mut row = 0u16;
                loop {
                    let rec = ctx.rd32(0x4e1b10);
                    if row >= ctx.rd16(rec.wrapping_add(0xa)) {
                        break;
                    }
                    let n = ctx.rd16(rec.wrapping_add(8)) as u32;
                    copy_forward(ctx, dst, src, n);
                    dst = dst.wrapping_add(ctx.rd32(0x4e17a0));
                    src = src.wrapping_add(ctx.rd16(rec.wrapping_add(8)) as u32);
                    row = row.wrapping_add(1);
                }
                let rec = ctx.rd32(0x4e1b10);
                if ctx.rd16(COUNTER) >= ctx.rd16(rec.wrapping_add(6)) {
                    ctx.wr8(INTRO, 1);
                }
            }
        }
        if playing {
            return;
        }
        ctx.wr8(INTRO, 0);
        let (x1, y1) = (vw.wrapping_sub(1) as u16, vh.wrapping_sub(0x2a) as u16);
        sprites::fill_span_clipped_d(ctx, 0, 0, x1, y1, 0);
        let rec = ctx.rd32(0x4e1b10);
        let finished = ctx.rd16(COUNTER) >= ctx.rd16(rec.wrapping_add(6));
        if finished {
            memory::close_and_free(ctx, rec);
            ctx.wr8(0x4e1b0e, 0);
            ctx.wr8(0x4e05a2, 1);
            ctx.wr8(INTRO, 0);
            messages::pop(ctx);
            sound::release_all_channels_jump(ctx, 0x100, 0, 0x40100);
        } else {
            sound::release_all_channels_jump(ctx, 0, 0, 0x40000);
        }
        let key = if finished { 0x40100 } else { 0x40000 };
        sound::start_in_bank(ctx, 0x41, key, IndexPlace::At(CHANNEL), 0, 0x100);
    });
}

/// `rep movsd` then `rep movsb`: `n` bytes forward, four at a time.
fn copy_forward(ctx: &mut Ctx, mut dst: u32, mut src: u32, n: u32) {
    for _ in 0..n / 4 {
        let d = ctx.rd32(src);
        ctx.wr32(dst, d);
        src = src.wrapping_add(4);
        dst = dst.wrapping_add(4);
    }
    for _ in 0..n % 4 {
        let b = ctx.rd8(src);
        ctx.wr8(dst, b);
        src = src.wrapping_add(1);
        dst = dst.wrapping_add(1);
    }
}

#[cfg(test)]
#[path = "animation_tests.rs"]
mod tests;
