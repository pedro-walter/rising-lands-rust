//! Tests of [`super`]: the animation record and its frame chunks, images, and the movie of the
//! title screens, on files of their own ([`Disk`]).

use super::*;
use crate::layout::Global;
use crate::layout::messages::{MSG_READ, MSG_WRITE};
use crate::layout::sound::{BANK_A, CD_OPEN, CD_PLAYING, CHANNEL_TOP, CHANNEL_TOP_EMPTY, Channel};
use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, VIEW_LIMITS};
use crate::layout::video::DD_FIRST;
use crate::port::testing::{FlatBackend, SCREEN, pixel, sprite_screen};
use crate::savefile::file_tests::{Disk, all_closed, put_str};

/// The movie's globals that have no accessor in `layout`: the credits' record and word, the movie's
/// frame counter, record, open and intro bytes, and the byte its end sets.
const CREDITS: Global<u32> = Global::new(0x4e1780);
const CREDITS_WORD: Global<u16> = Global::new(0x4e1784);
const COUNTER: Global<u16> = Global::new(0x4e1b0c);
const OPEN: Global<u8> = Global::new(0x4e1b0e);
const MOVIE: Global<u32> = Global::new(0x4e1b10);
const INTRO: Global<u8> = Global::new(0x4e1b14);
const AFTER: Global<u8> = Global::new(0x4e05a2);

const PATH: u32 = 0x90_0000;
const BUF: u32 = 0x91_0000;
const PAL: u32 = 0x92_0000;

/// A 0x80-byte header: `magic` at +4, the frame count, the size, the frame time and, at +0x50,
/// where the frames start.
fn header(magic: u16, frames: u16, w: u16, h: u16, frame_time: u32, start: u32) -> Vec<u8> {
    let mut b = vec![0u8; 0x80];
    b[4..6].copy_from_slice(&magic.to_le_bytes());
    b[6..8].copy_from_slice(&frames.to_le_bytes());
    b[8..10].copy_from_slice(&w.to_le_bytes());
    b[10..12].copy_from_slice(&h.to_le_bytes());
    b[0x10..0x14].copy_from_slice(&frame_time.to_le_bytes());
    b[0x50..0x54].copy_from_slice(&start.to_le_bytes());
    b
}

/// A frame of chunks `(type, data)`: the size, then the block whose word at +2 counts them.
fn frame(chunks: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut block = vec![0u8; 0xc];
    block[2..4].copy_from_slice(&(chunks.len() as u16).to_le_bytes());
    for (kind, data) in chunks {
        block.extend([0; 4]);
        block.extend(kind.to_le_bytes());
        block.extend(data);
    }
    let mut out = (block.len() as u32 + 4).to_le_bytes().to_vec();
    out.extend(block);
    out
}

fn disk(tag: &str) -> Disk {
    Disk::new(tag, FlatBackend::default())
}

/// A `w` by `h` animation of `frames`, opened as `A.FLC`.
fn open_with(d: &mut Disk, w: u16, h: u16, frames: &[Vec<u8>]) -> u32 {
    let mut file = header(0, frames.len() as u16, w, h, 10, 0);
    file.extend(frames.concat());
    d.put("A.FLC", &file);
    let c = &mut d.b.ctx();
    put_str(c, PATH, "A.FLC");
    open_animation(c, PATH, 0)
}

fn pixels(c: &Ctx, rec: u32, n: u32) -> Vec<u8> {
    let at = c.rd32(c.rd32(rec + 0x84));
    (0..n).map(|i| c.rd8(at + i)).collect()
}

fn palette(c: &Ctx, rec: u32, from: u32, n: u32) -> Vec<u8> {
    let at = c.rd32(c.rd32(rec + 0x84) + 4);
    (from..from + n).map(|i| c.rd8(at + i)).collect()
}

#[test]
fn opening_reads_the_header_and_starts_the_record() {
    let mut d = disk("anim-open");
    let mut file = header(0xaf12, 3, 40, 2, 10, 0x90);
    file.resize(0x90, 0xee);
    file.extend(frame(&[(0x10, (1..=80).collect())]));
    d.put("A.FLC", &file);
    let c = &mut d.b.ctx();
    put_str(c, PATH, "A.FLC");
    let rec = open_animation(c, PATH, 0);
    assert_ne!(rec, 0);
    assert_eq!((c.rd16(rec + 8), c.rd16(rec + 0xa)), (40, 2));
    assert_eq!((c.rd32(rec + 0x88), c.rd32(rec + 0x8c), c.rd32(rec + 0x90)), (u32::MAX, 0, 0));
    let holder = c.rd32(rec + 0x84);
    let (frame_block, colours) = (c.rd32(holder), c.rd32(holder + 4));
    assert_eq!(c.host().heap.size(frame_block), Some(80), "width times height");
    assert_eq!(c.host().heap.size(colours), Some(0x300));
    // The file was moved to the offset at +0x50.
    assert_eq!(read_frame(c, rec), 0);
    assert_eq!(pixels(c, rec, 80), (1..=80).collect::<Vec<u8>>());
}

#[test]
fn a_header_without_the_magic_word_is_read_on_from_its_end() {
    let mut d = disk("anim-plain");
    let rec = open_with(&mut d, 2, 1, &[frame(&[(0x10, vec![9, 8])])]);
    let c = &mut d.b.ctx();
    assert_eq!(read_frame(c, rec), 0);
    assert_eq!(pixels(c, rec, 2), [9, 8]);
}

#[test]
fn a_mode_or_a_missing_file_gives_no_record() {
    let mut d = disk("anim-none");
    let c = &mut d.b.ctx();
    put_str(c, PATH, "NONE.FLC");
    assert_eq!(open_animation(c, PATH, 0), 0);
    assert_eq!(open_animation(c, PATH, 1), 0);
}

#[test]
fn a_palette_chunk_copies_its_runs_and_pads_to_a_word() {
    for kind in [4, 0xb] {
        let mut d = disk("anim-pal");
        // Two packets: skip 1 and two colours, then skip 1 and one colour.
        let mut data = vec![2, 0, 1, 2, 10, 11, 12, 13, 14, 15, 1, 1, 20, 21, 22];
        data.push(0xff); // the pad byte
        let rec = open_with(&mut d, 2, 1, &[frame(&[(kind, data), (0x10, vec![5, 6])])]);
        let c = &mut d.b.ctx();
        assert_eq!(read_frame(c, rec), 0);
        assert_eq!(palette(c, rec, 0, 12), [0, 0, 0, 10, 11, 12, 20, 21, 22, 0, 0, 0]);
        assert_eq!(c.rd8(rec + 0x8c), 1);
        assert_eq!(pixels(c, rec, 2), [5, 6], "the next chunk is found after the pad");
    }
}

#[test]
fn a_palette_count_of_zero_means_256_colours() {
    let mut d = disk("anim-pal-all");
    let mut data = vec![1, 0, 0, 0];
    data.extend((0..0x300).map(|i| (i % 251) as u8));
    let rec = open_with(&mut d, 2, 1, &[frame(&[(4, data), (0x10, vec![5, 6])])]);
    let c = &mut d.b.ctx();
    read_frame(c, rec);
    assert_eq!(palette(c, rec, 0, 3), [0, 1, 2]);
    assert_eq!(palette(c, rec, 0x2fd, 3), [(0x2fd % 251) as u8, (0x2fe % 251) as u8, (0x2ff % 251) as u8]);
    assert_eq!(pixels(c, rec, 2), [5, 6]);
}

#[test]
fn a_line_chunk_skips_copies_and_repeats_words() {
    let mut d = disk("anim-line");
    // Line 0: one packet, skip 2 bytes, copy one word. Line 1 is passed over (-1). Line 2: two
    // packets, a repeated word and three copied words. Line 3: nothing. Line 4: two words.
    let mut data = vec![];
    data.extend(4u16.to_le_bytes());
    data.extend([1, 0, 2, 1, 0xaa, 0xbb]);
    data.extend([0xff, 0xff]);
    data.extend([2, 0, 0, (-2i8) as u8, 0x11, 0x22, 1, 3, 1, 2, 3, 4, 5, 6]);
    data.extend([0, 0]);
    data.extend([1, 0, 0, 2, 7, 8, 9, 10]);
    let rec = open_with(&mut d, 12, 5, &[frame(&[(7, data)])]);
    let c = &mut d.b.ctx();
    assert_eq!(read_frame(c, rec), 0);
    let px = pixels(c, rec, 60);
    let line = |n: usize| px[n * 12..(n + 1) * 12].to_vec();
    assert_eq!(line(0), [0, 0, 0xaa, 0xbb, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(line(1), [0; 12]);
    assert_eq!(line(2), [0x11, 0x22, 0x11, 0x22, 0, 1, 2, 3, 4, 5, 6, 0]);
    assert_eq!(line(3), [0; 12]);
    assert_eq!(line(4), [7, 8, 9, 10, 0, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn a_run_chunk_repeats_and_copies_bytes_to_the_width() {
    let mut d = disk("anim-run");
    // Line 0: three times 7, then the literal 9. Line 1: four literals. Each line opens with an
    // ignored byte.
    let data = vec![0x55, 3, 7, 0xff, 9, 0x55, 0xfc, 1, 2, 3, 4];
    let rec = open_with(&mut d, 4, 2, &[frame(&[(0xf, data), (0x10, vec![8, 8, 8, 8, 8, 8, 8, 8])])]);
    let c = &mut d.b.ctx();
    assert_eq!(read_frame(c, rec), 0);
    assert_eq!(pixels(c, rec, 8), [8; 8], "the next chunk is read from where the runs end");
    let rec = open_with(&mut d, 4, 2, &[frame(&[(0xf, vec![0x55, 3, 7, 0xff, 9, 0x55, 0xfc, 1, 2, 3, 4])])]);
    let c = &mut d.b.ctx();
    read_frame(c, rec);
    assert_eq!(pixels(c, rec, 8), [7, 7, 7, 9, 1, 2, 3, 4]);
}

#[test]
fn a_raw_chunk_is_the_whole_frame() {
    let mut d = disk("anim-raw");
    // Six bytes: two one by one, then a dword.
    let rec = open_with(&mut d, 3, 2, &[frame(&[(0x10, vec![1, 2, 3, 4, 5, 6])])]);
    let c = &mut d.b.ctx();
    read_frame(c, rec);
    assert_eq!(pixels(c, rec, 6), [1, 2, 3, 4, 5, 6]);
}

#[test]
fn chunks_without_data_and_skipped_ones() {
    let mut d = disk("anim-skip");
    // Type 0x12: six bytes, then a dword that counts from itself to the next chunk.
    let skipped = [vec![0xaa; 6], 7u32.to_le_bytes().to_vec(), vec![1, 2, 3]].concat();
    let rec = open_with(&mut d, 2, 1, &[frame(&[(0x12, skipped), (0x99, vec![]), (0x10, vec![5, 6])])]);
    let c = &mut d.b.ctx();
    assert_eq!(read_frame(c, rec), 0);
    assert_eq!(pixels(c, rec, 2), [5, 6]);
}

#[test]
fn a_frame_is_counted_and_stamped_and_a_failed_read_is_reported() {
    let mut d = disk("anim-count");
    let rec = open_with(&mut d, 2, 1, &[frame(&[])]);
    let c = &mut d.b.ctx();
    c.wr32(rec + 0x90, 77);
    assert_eq!(read_frame(c, rec), 0);
    assert_eq!((c.rd32(rec + 0x88), c.rd32(rec + 0x90)), (0, 0));
    c.wr32(rec + 0x80, 15);
    assert_eq!(read_frame(c, rec), 1);
    assert_eq!(c.rd32(rec + 0x88), 1);
}

#[test]
fn frames_are_read_up_to_the_target() {
    let mut d = disk("anim-to");
    let frames: Vec<_> = (1..=4).map(|i| frame(&[(0x10, vec![i, i])])).collect();
    let rec = open_with(&mut d, 2, 1, &frames);
    let c = &mut d.b.ctx();
    assert_eq!(read_frames_to(c, rec, 2), 0);
    assert_eq!((c.rd32(rec + 0x88), pixels(c, rec, 2)), (2, vec![3, 3]));
    assert_eq!(read_frames_to(c, rec, 1), 0);
    assert_eq!(c.rd32(rec + 0x88), 2, "nothing to read");
    assert_eq!(DD_FIRST.get(c), 0, "no palette chunk");
}

#[test]
fn a_changed_palette_is_set_once_the_frames_are_read() {
    let mut d = disk("anim-setpal");
    let pal = vec![1, 0, 0, 1, 1, 2, 3];
    let rec = open_with(&mut d, 2, 1, &[frame(&[(4, pal)])]);
    let c = &mut d.b.ctx();
    assert_eq!(read_frames_to(c, rec, 0), 0);
    // The palette was set: the first time makes the DirectDraw palette.
    assert_ne!(DD_FIRST.get(c), 0);
    assert_eq!(c.rd8(rec + 0x8c), 0);
}

#[test]
fn a_failed_read_stops_and_keeps_the_palette_flag() {
    let mut d = disk("anim-fail");
    let rec = open_with(&mut d, 2, 1, &[]);
    let c = &mut d.b.ctx();
    c.wr32(rec + 0x80, 15);
    c.wr8(rec + 0x8c, 1);
    assert_eq!(read_frames_to(c, rec, 9), 1);
    assert_eq!((c.rd32(rec + 0x88), c.rd8(rec + 0x8c)), (0, 1));
    assert_eq!(DD_FIRST.get(c), 0);
}

#[test]
fn elapsed_frames_by_the_frame_time() {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    let rec = 0x60_0000;
    c.wr32(rec + 0x10, 30);
    c.wr32(rec + 0x90, 0u32.wrapping_sub(100));
    assert_eq!(frames_elapsed(c, rec), 3);
}

/// The tags and the file mode of the image loaders, and the image file `name`: tag, width and
/// height, tag, palette, tag, size, data. The data packs `abc`.
fn image(c: &mut Ctx) {
    for (at, s) in [(0x4948c4, "IMG1"), (0x4948c9, "PAL1"), (0x4948ce, "DAT1"), (0x4948d3, "rb")] {
        put_str(c, at, s);
    }
}

fn image_body(pal_tag: &[u8], data_tag: &[u8]) -> Vec<u8> {
    let packed = [7u8, b'a', b'b', b'c'];
    let pal: Vec<u8> = (0..0x300).map(|i| (i % 250) as u8).collect();
    [pal_tag, &pal, data_tag, &4u32.to_le_bytes(), &packed].concat()
}

/// Opens `name` as a stream.
fn stream(c: &mut Ctx, name: &str) -> u32 {
    put_str(c, PATH, name);
    stdio::fopen_plain(c, PATH, 0x4948d3)
}

fn bytes(c: &Ctx, at: u32, n: u32) -> Vec<u8> {
    (at..at + n).map(|i| c.rd8(i)).collect()
}

#[test]
fn an_image_is_decompressed_with_or_without_its_palette() {
    let mut d = disk("image");
    d.put("A.IMG", &image_body(b"PAL1", b"DAT1"));
    let c = &mut d.b.ctx();
    image(c);
    let f = stream(c, "A.IMG");
    assert_eq!(load_image(c, f, BUF, PAL), 1);
    assert_eq!(bytes(c, BUF, 4), b"abc\0");
    assert_eq!(bytes(c, PAL + 0x2fd, 3), [(0x2fd % 250) as u8, (0x2fe % 250) as u8, (0x2ff % 250) as u8]);
    c.wr32(BUF, 0);
    c.wr32(PAL, 0);
    let f = stream(c, "A.IMG");
    assert_eq!(load_image(c, f, BUF, 0), 1);
    assert_eq!((bytes(c, BUF, 3), c.rd32(PAL)), (b"abc".to_vec(), 0));
}

#[test]
fn a_wrong_tag_loads_nothing() {
    let mut d = disk("image-bad");
    d.put("A.IMG", &image_body(b"PAL0", b"DAT1"));
    d.put("B.IMG", &image_body(b"PAL1", b"DAT2"));
    let c = &mut d.b.ctx();
    image(c);
    for name in ["A.IMG", "B.IMG"] {
        let f = stream(c, name);
        let r = load_image(c, f, BUF, PAL);
        assert_eq!((r as u8, c.rd8(BUF)), (0, 0), "{name}");
    }
}

/// The file of [`load_image_checked`]: its own tag, the size and the image.
fn sized(tag: &[u8], w: u16, h: u16) -> Vec<u8> {
    [tag, &w.to_le_bytes(), &h.to_le_bytes(), &image_body(b"PAL1", b"DAT1")].concat()
}

#[test]
fn a_checked_image_needs_its_tag_and_size() {
    let mut d = disk("image-checked");
    d.put("OK.IMG", &sized(b"IMG1", 640, 480));
    d.put("TAG.IMG", &sized(b"IMG0", 640, 480));
    let c = &mut d.b.ctx();
    image(c);
    put_str(c, PATH, "OK.IMG");
    assert_eq!(load_image_checked(c, PATH, 0, 640, 480, PAL), PATH & !0xff);
    assert_eq!(c.rd8(BUF), 0);
    for (w, h) in [(641, 480), (640, 481)] {
        assert_eq!(load_image_checked(c, PATH, BUF, w, h, PAL) as u8, 0);
        assert_eq!((c.rd8(BUF), all_closed(c)), (0, true));
    }
    assert_eq!(load_image_checked(c, PATH, BUF, 0x1_0280, 0x2_01e0, PAL) as u8, 1, "the low words are compared");
    assert_eq!((bytes(c, BUF, 3), all_closed(c)), (b"abc".to_vec(), true));
    put_str(c, PATH, "NONE.IMG");
    assert_eq!(load_image_checked(c, PATH, BUF, 640, 480, PAL), 0);
    // A bad first tag leaves the stream open, as the original does.
    put_str(c, PATH, "TAG.IMG");
    assert_eq!(load_image_checked(c, PATH, BUF, 640, 480, PAL) as u8, 0);
    assert!(!all_closed(c));
}

#[test]
fn a_bad_inner_tag_fails_the_checked_load_and_closes_the_file() {
    let mut d = disk("image-inner");
    d.put("A.IMG", &[&b"IMG1"[..], &[4, 0, 4, 0], &image_body(b"PAL0", b"DAT1")].concat());
    let c = &mut d.b.ctx();
    image(c);
    put_str(c, PATH, "A.IMG");
    assert_eq!(load_image_checked(c, PATH, BUF, 4, 4, PAL) as u8, 0);
    assert!(all_closed(c));
}

const ENTRIES: u32 = 0x93_0000;
const SLOT: u32 = 0x93_0100;
/// The word holding the movie sound's channel, and the one of its intro sound.
const CHANNEL: u32 = 0x496cd0;
const INTRO_CHANNEL: u32 = 0x496cd4;

/// A sound bank knowing the movie sounds, no channel in use but channel 3 (as used once), a playing
/// CD track and one queued message.
fn sounds(c: &mut Ctx) {
    for (i, key) in (0..).zip([0x40000u32, 0x40100, 0x40200]) {
        c.wr32(ENTRIES + i * 12, key);
    }
    c.wr16(BANK_A + 4, 3);
    c.wr32(BANK_A + 0xc, ENTRIES);
    CHANNEL_TOP.set(c, CHANNEL_TOP_EMPTY);
    c.wr32(CHANNEL, u32::MAX);
    c.wr32(INTRO_CHANNEL, u32::MAX);
    let ch = Channel::at(3).addr;
    c.wr32(SLOT, 3);
    c.wr32(ch + 0x28, SLOT);
    c.wr8(ch + 8, 1);
    CD_OPEN.set(c, 1);
    CD_PLAYING.set(c, 1);
    MSG_WRITE.set(c, 1);
    MSG_READ.set(c, 0);
}

/// The sound on the channel whose index is at `at`, if one was started.
fn started(c: &Ctx, at: u32) -> Option<u32> {
    let i = c.rd32(at);
    (i != u32::MAX).then(|| c.rd32(Channel::at(i).addr))
}

/// The record of the movie files `CRED.FLC` and `MOVIE.FLC`, and the path strings.
fn movies(tag: &str, w: u16, h: u16, frames: &[Vec<u8>]) -> Disk {
    let mut d = disk(tag);
    let mut file = header(0, 4, w, h, 10, 0);
    file.extend(frames.concat());
    d.put("CRED.FLC", &file);
    d.put("MOVIE.FLC", &file);
    let c = &mut d.b.ctx();
    for (at, s) in [(0x49448c, "CR"), (0x494495, "ED.FLC"), (0x494878, "MO"), (0x494881, ".FLC")] {
        put_str(c, at, s);
    }
    put_str(c, PATH, "VIE");
    sounds(c);
    d
}

#[test]
fn the_credits_open_and_stop_the_music() {
    let mut d = movies("credits", 4, 2, &[]);
    let c = &mut d.b.ctx();
    CREDITS_WORD.set(c, 5);
    open_credits(c);
    let rec = CREDITS.get(c);
    assert_ne!(rec, 0);
    assert_eq!((c.rd16(rec + 8), CD_PLAYING.get(c), CREDITS_WORD.get(c)), (4, 0, 0));
}

#[test]
fn missing_credits_leave_the_music() {
    let mut d = movies("credits-none", 4, 2, &[]);
    let c = &mut d.b.ctx();
    put_str(c, 0x494495, "NO.FLC");
    CREDITS_WORD.set(c, 5);
    open_credits(c);
    assert_eq!((CREDITS.get(c), CD_PLAYING.get(c), CREDITS_WORD.get(c)), (0, 1, 5));
}

#[test]
fn a_movie_is_opened_once_and_closed() {
    let mut d = movies("movie", 4, 2, &[]);
    let c = &mut d.b.ctx();
    COUNTER.set(c, 7);
    open_movie(c, PATH);
    let rec = MOVIE.get(c);
    assert_ne!(rec, 0);
    assert_eq!([OPEN, AFTER, INTRO].map(|g| g.get(c)), [1, 1, 1]);
    assert_eq!((COUNTER.get(c), CD_PLAYING.get(c)), (0, 0));
    // A second open does nothing.
    MOVIE.set(c, 123);
    open_movie(c, PATH);
    assert_eq!(MOVIE.get(c), 123);
    MOVIE.set(c, rec);
    AFTER.set(c, 0);
    close_movie(c);
    assert_eq!([OPEN, AFTER, INTRO].map(|g| g.get(c)), [0, 1, 0]);
    assert_eq!(c.host().heap.size(rec), None);
    assert_eq!(MSG_READ.get(c), 1);
    assert_eq!((c.rd32(SLOT), c.rd8(Channel::at(3).addr + 8)), (u32::MAX, 0), "the channels are released");
    assert_eq!(started(c, CHANNEL), Some(0x40100));
}

#[test]
fn a_missing_movie_changes_nothing() {
    let mut d = movies("movie-none", 4, 2, &[]);
    let c = &mut d.b.ctx();
    put_str(c, PATH, "NO");
    open_movie(c, PATH);
    assert_eq!((MOVIE.get(c), OPEN.get(c), CD_PLAYING.get(c)), (0, 0, 1));
}

/// An open movie of 800 by 600 view limits, its frame counter due for `elapsed` more frames.
fn stepping(d: &mut Disk, elapsed: u32) -> u32 {
    let c = &mut d.b.ctx();
    sprite_screen(c, 0x2b1c..0x2b1d);
    c.wr16(VIEW_LIMITS, 800);
    c.wr16(VIEW_LIMITS + 2, 600);
    SCREEN_STRIDE.set(c, 800);
    SCREEN_BUFFER.set(c, SCREEN);
    open_movie(c, PATH);
    sounds(c);
    let rec = MOVIE.get(c);
    c.wr32(rec + 0x90, 0u32.wrapping_sub(elapsed * 10));
    COUNTER.set(c, 0);
    INTRO.set(c, 0);
    rec
}

#[test]
fn without_a_movie_a_step_does_nothing() {
    let mut d = movies("step-off", 6, 2, &[]);
    let c = &mut d.b.ctx();
    movie_step(c);
    assert_eq!((started(c, CHANNEL), CD_PLAYING.get(c), c.rd8(SCREEN)), (None, 1, 0));
}

#[test]
fn a_playing_step_draws_the_frame_sprite_and_the_picture() {
    let frames: Vec<_> = (0..4).map(|i| frame(&[(0x10, (0..12).map(|p| 16 * (i + 1) + p).collect())])).collect();
    let mut d = movies("step", 6, 2, &frames);
    let rec = stepping(&mut d, 1);
    let c = &mut d.b.ctx();
    movie_step(c);
    // Frames up to the counter (1) were read; the picture is centred in the view limits.
    assert_eq!((COUNTER.get(c), c.rd32(rec + 0x88)), (1, 1));
    let (x, y) = (397, 299);
    assert_eq!(pixel(c, x - 16, y - 16), 0x1c, "the frame sprite");
    let row = |c: &Ctx, y| (x..x + 6).map(|x| pixel(c, x, y)).collect::<Vec<_>>();
    assert_eq!(row(c, y), [32, 33, 34, 35, 36, 37]);
    assert_eq!(row(c, y + 1), [38, 39, 40, 41, 42, 43]);
    assert_eq!((pixel(c, x + 6, y), pixel(c, x, y + 2)), (0, 0));
    assert_eq!((INTRO.get(c), OPEN.get(c)), (0, 1));
    assert_eq!(started(c, INTRO_CHANNEL), None, "the movie channel is free");
}

#[test]
fn a_playing_step_starts_the_sound_until_the_last_frame() {
    let frames: Vec<_> = (0..4).map(|_| frame(&[])).collect();
    let mut d = movies("step-sound", 6, 2, &frames);
    let rec = stepping(&mut d, 3);
    let c = &mut d.b.ctx();
    // The sound starts when the movie channel word is not -1.
    c.wr32(CHANNEL, 0);
    movie_step(c);
    assert_eq!(started(c, INTRO_CHANNEL), Some(0x40200));
    assert_eq!((COUNTER.get(c), c.rd32(rec + 0x88), INTRO.get(c)), (3, 3, 0));
    // Below the movie's length it goes on playing.
    c.wr16(rec + 6, 4);
    c.wr32(rec + 0x90, 0u32.wrapping_sub(10));
    c.wr32(rec + 0x88, 100);
    COUNTER.set(c, 2);
    movie_step(c);
    assert_eq!((COUNTER.get(c), INTRO.get(c)), (3, 0));
    c.wr16(rec + 6, 3);
    COUNTER.set(c, 2);
    movie_step(c);
    assert_eq!((COUNTER.get(c), OPEN.get(c)), (3, 0), "the counter reaches the length: closed");
}

#[test]
fn a_waiting_step_fills_the_strip_and_restarts_the_sound() {
    let mut d = movies("step-wait", 6, 2, &[]);
    stepping(&mut d, 1);
    let c = &mut d.b.ctx();
    INTRO.set(c, 1);
    movie_step(c);
    assert_eq!(INTRO.get(c), 0);
    assert_eq!((pixel(c, 0, 0), pixel(c, 799, 558), pixel(c, 0, 559)), (0x80, 0x80, 0));
    assert_eq!(OPEN.get(c), 1);
    assert_eq!(started(c, CHANNEL), Some(0x40000));
    assert_eq!((c.rd32(SLOT), MSG_READ.get(c)), (u32::MAX, 0));
}

#[test]
fn a_finished_movie_is_closed_by_the_step() {
    let mut d = movies("step-end", 6, 2, &[]);
    let rec = stepping(&mut d, 4);
    let c = &mut d.b.ctx();
    AFTER.set(c, 0);
    movie_step(c);
    assert_eq!([OPEN, AFTER, INTRO].map(|g| g.get(c)), [0, 1, 0]);
    assert_eq!(c.host().heap.size(rec), None);
    assert_eq!(MSG_READ.get(c), 1);
    assert_eq!(pixel(c, 0, 0), 0x80);
    assert_eq!(started(c, CHANNEL), Some(0x40100));
}
