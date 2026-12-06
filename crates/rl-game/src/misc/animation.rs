//! Animation and image files: the opener and the frame reader of an animation record (a 0x94-byte
//! block holding its header, the file handle at +0x80 and a pixel and palette holder at +0x84),
//! and the loader of a palette plus compressed image. Roles are *unverified*.

use crate::crt::{io, stdio, string};
use crate::memory::{alloc_block_locked, alloc_locked, free_locked};
use crate::misc::util::lz_decompress;
use crate::port::{Ctx, Mem, port};

/// Guest `0x45a60c`: opens the animation file `path` into a new record. With `mode` 0 the file
/// is opened and its 0x80-byte header read into the record (a header whose word at +4 is 0xaf12
/// also moves the file to the offset at +0x50; any other word is accepted as it is). A non-zero
/// `mode`, an open or a read that fails frees the record and gives 0. Else the frame counter
/// (+0x88) is -1, +0x8c is 0, +0x90 the time, and the holder at +0x84 is made of two dwords: the
/// pixel block (width at +8 times height at +0xa) and a 0x300-byte palette. Returns the record.
#[port(0x45a60c, abi = "eax=path:u32, edx=mode:u32 -> eax", check = 0x0c3d_22ca, clobbers = "edx, eflags")]
pub fn open_animation(ctx: &mut Ctx, path: u32, mode: u32) -> u32 {
    let rec = alloc_block_locked(ctx, 0x94);
    if rec == 0 {
        return 0;
    }
    let mut failed = true;
    if mode == 0 {
        let fd = io::open(ctx, path, path, 0x200, 0);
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
                free_locked(ctx, block);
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
                free_locked(ctx, block);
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
