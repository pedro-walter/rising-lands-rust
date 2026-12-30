//! Unit tests for the sound loader, the channel player, the CD and the start/stop of the system.

use std::path::PathBuf;

use super::*;
use crate::crt::string::{CTYPE, DIGIT, UTOA_DIGITS};
use crate::port::testing::FlatBackend;
use crate::port::{Backend, Fpu, Port};
use crate::rules::Rules;
use rl_host::dsound::{DirectSound, Part};
use rl_host::heap::Heap;

/// Where the bank's entries and their variants sit.
const ENTRIES: u32 = 0x62_0000;
/// The sample data of a bank held in memory.
const SAMPLES: u32 = 0x63_0000;
/// Two bank files' records: the one the tests play from and a scratch one.
const BANK: u32 = 0x64_0000;
/// Index words of channels.
const IP: u32 = 0x65_0000;
/// The key of an effect, of a second effect and of the music.
const K1: u32 = 0x0001_0100;
const K2: u32 = 0x0001_0200;
const MUSIC: u32 = 0x0002_0000;
/// The CRT thread record pointer (`crt::io::THREAD_RECORD`).
const THREAD_RECORD: u32 = 0x0052_2244;
/// The key of the sound of an unknown kind, which cannot be loaded.
const BROKEN: u32 = 0x0003_0000;

fn put_str(ctx: &mut Ctx, at: u32, s: &str) {
    ctx.wr_bytes(at, s.as_bytes());
    ctx.wr8(at + s.len() as u32, 0);
}

/// The C runtime tables `atoi` and `printf` read.
fn crt_tables(ctx: &mut Ctx) {
    ctx.wr_bytes(UTOA_DIGITS, b"0123456789abcdefghijklmnopqrstuvwxyz");
    for c in b'0'..=b'9' {
        ctx.wr8(CTYPE + c as u32 + 1, DIGIT);
    }
}

/// A bank of four sounds in memory at [`BANK`]: two effects, the music (word 0x100) and a sound of
/// an unknown kind. Each has one variant of 4 bytes, mono 16 bit at 22050 Hz.
fn bank(ctx: &mut Ctx) {
    ctx.wr16(BANK + 4, 4);
    ctx.wr32(BANK + 0xc, ENTRIES);
    ctx.wr32(BANK + 0x10, 1);
    ctx.wr32(BANK + 0x14, SAMPLES);
    for (i, (key, word, kind)) in [(K1, 0, 0u8), (K2, 0, 0), (MUSIC, 0x100, 0), (BROKEN, 0, 9)].into_iter().enumerate()
    {
        let e = ENTRIES + i as u32 * 0xc;
        let v = 0x100 + i as u32 * 0x10;
        ctx.wr32(e, key);
        ctx.wr16(e + 4, word);
        ctx.wr16(e + 6, 1);
        ctx.wr32(e + 8, v);
        let at = ENTRIES + v;
        ctx.wr32(at, i as u32 * 4);
        ctx.wr32(at + 4, 4);
        ctx.wr8(at + 8, 1);
        ctx.wr8(at + 9, 16);
        ctx.wr16(at + 0xa, 22050);
        ctx.wr8(at + 0xc, kind);
    }
    ctx.wr_bytes(SAMPLES, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
}

/// DirectSound up, empty stacks, the master volume full with a volume table of `-i` hundredths.
fn mixer_setup(ctx: &mut Ctx) {
    assert_eq!(init_direct_sound(ctx, 1), 1);
    // The volume table has 17 entries; the globals follow it.
    for i in 0..17u32 {
        ctx.wr32(VOLUME_DB + i * 4, (-(i as i32)) as u32);
    }
    CHANNEL_TOP.set(ctx, CHANNEL_TOP_EMPTY);
    PAIRS_A_TOP.set(ctx, -1);
    PAIRS_B_TOP.set(ctx, -1);
    MASTER_VOLUME.set(ctx, 0x100);
    assert_ne!(init_music(ctx), 0);
    bank(ctx);
}

/// Index word `n`, stopped.
fn index(ctx: &mut Ctx, n: u32) -> u32 {
    ctx.wr32(IP + n * 4, u32::MAX);
    IP + n * 4
}

/// The channel record the index word at `ip` names.
fn channel_of(ctx: &Ctx, ip: u32) -> Channel {
    Channel::at(ctx.rd32(ip))
}

/// Starts `key` on a new channel with `volume` and runs the pass that plays it.
fn play_new(ctx: &mut Ctx, n: u32, key: u32, volume: u32) -> u32 {
    let ip = index(ctx, n);
    assert_eq!(start_channel(ctx, key, BANK, IndexPlace::At(ip), 0, volume), 1);
    start_waiting_channels(ctx);
    ip
}

/// The buffer of the channel named by the index word at `ip`.
fn buffer_of(ctx: &Ctx, ip: u32) -> u32 {
    let holder = channel_of(ctx, ip).holder(ctx);
    ctx.rd32(holder)
}

#[test]
fn a_new_sound_is_stacked_then_played_on_a_fixed_channel() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let ip = index(&mut ctx, 0);
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(ip), 7, 0x80), 1);
    let rec = channel_of(&ctx, ip);
    assert_eq!((ctx.rd32(ip), CHANNEL_TOP.get(&ctx), CHANNEL_STARTED.get(&ctx)), (0x14, 0x14, 1));
    assert_eq!((ctx.rd32(rec.addr), ctx.rd32(rec.addr + 4), rec.used(&ctx)), (K1, BANK, 2));
    assert_eq!((ctx.rd32(rec.addr + 0xc), rec.volume(&ctx), rec.index_ptr(&ctx)), (7, 0x80, ip));
    assert_eq!((rec.sound(&ctx), rec.scale(&ctx)), (ENTRIES, ENTRIES + 0x100));

    CHANNEL_STARTED.set(&mut ctx, 0);
    start_waiting_channels(&mut ctx);
    // Moved to the first fixed channel, which is in use now; the stacked record is gone.
    let rec = channel_of(&ctx, ip);
    assert_eq!((ctx.rd32(ip), rec.used(&ctx), CHANNEL_TOP.get(&ctx)), (0, 1, CHANNEL_TOP_EMPTY));
    assert_eq!((CHANNEL_STARTED.get(&ctx), PAIRS_A_TOP.get(&ctx), PAIRS_B_TOP.get(&ctx)), (1, 0, -1));
    assert_eq!((rec.holder(&ctx), ctx.rd32(rec.addr + 0x24)), (PAIRS_A, 0));
    assert_eq!(ctx.rd32(PAIRS_A + 4), rec.addr);
    let buf = buffer_of(&ctx, ip);
    let m = mixer.lock().unwrap();
    let v = &m.voices[&buf];
    // Volume 0x80 * 0x100 * 0x100 >> 20 = 8.
    assert_eq!((v.playing, v.looping, v.volume, &v.data[..]), (true, false, -8, &[1u8, 2, 3, 4][..]));
}

#[test]
fn a_sound_that_plays_already_is_duplicated_on_the_second_stack() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let first = play_new(&mut ctx, 0, K1, 0x80);
    let second = play_new(&mut ctx, 1, K1, 0x100);
    let rec = channel_of(&ctx, second);
    assert_eq!((ctx.rd32(second), rec.holder(&ctx), ctx.rd32(rec.addr + 0x24)), (1, PAIRS_B, 1));
    assert_eq!((PAIRS_A_TOP.get(&ctx), PAIRS_B_TOP.get(&ctx), ctx.rd32(PAIRS_B + 4)), (0, 0, rec.addr));
    let (a, dup) = (buffer_of(&ctx, first), buffer_of(&ctx, second));
    assert_ne!(a, dup);
    let m = mixer.lock().unwrap();
    assert!(m.voices[&dup].playing && m.voices[&a].playing);
    assert_eq!((m.voices[&dup].volume, m.voices[&a].volume), (-16, -8));
}

#[test]
fn a_channel_without_room_for_a_pair_waits_or_ends_the_pass() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    // No room on the first stack: the new sound stays stacked.
    PAIRS_A_TOP.set(&mut ctx, 9);
    let ip = play_new(&mut ctx, 0, K1, 0x80);
    assert_eq!((ctx.rd32(ip), CHANNEL_TOP.get(&ctx)), (0x14, 0x14));
    // The first stack has room again: it is played.
    PAIRS_A_TOP.set(&mut ctx, -1);
    start_waiting_channels(&mut ctx);
    assert_eq!(ctx.rd32(ip), 0);
    // Both stacks full: the pass ends at the sound with a pair, leaving the one below.
    let below = index(&mut ctx, 1);
    assert_eq!(start_channel(&mut ctx, K2, BANK, IndexPlace::At(below), 0, 0x80), 1);
    let above = index(&mut ctx, 2);
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(above), 0, 0x80), 1);
    PAIRS_A_TOP.set(&mut ctx, 9);
    PAIRS_B_TOP.set(&mut ctx, 9);
    // The pair of the playing sound, which `find_pair_a` looks for, stays in the first ten.
    start_waiting_channels(&mut ctx);
    assert_eq!((ctx.rd32(below), ctx.rd32(above), CHANNEL_TOP.get(&ctx)), (0x14, 0x15, 0x15));
    // The second stack full but the first not: only that sound waits, the one below is played.
    PAIRS_A_TOP.set(&mut ctx, 0);
    start_waiting_channels(&mut ctx);
    assert_eq!((ctx.rd32(below), channel_of(&ctx, below).used(&ctx), CHANNEL_TOP.get(&ctx)), (1, 1, 0x14));
    // The waiting record moved down into the freed slot, but its index word now holds the fixed
    // channel the played one went to (`move_to_free` reads the index after moving).
    let moved = Channel::at(0x14);
    assert_eq!((moved.index_ptr(&ctx), ctx.rd32(moved.addr), ctx.rd32(above)), (above, K1, 1));
}

#[test]
fn a_pair_that_cannot_be_made_is_not_played() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    // The first stack: the sound cannot be loaded; the top moved up all the same.
    let ip = play_new(&mut ctx, 0, BROKEN, 0x80);
    assert_eq!((ctx.rd32(ip), PAIRS_A_TOP.get(&ctx)), (0x14, 0));
    assert_eq!(channel_of(&ctx, ip).holder(&ctx), 0);
    // The second stack: the buffer of the playing sound is gone, so it cannot be duplicated.
    let first = play_new(&mut ctx, 1, K1, 0x80);
    let at = buffer_of(&ctx, first);
    ctx.wr32(channel_of(&ctx, first).holder(&ctx), 0);
    let second = play_new(&mut ctx, 2, K1, 0x80);
    assert_ne!(at, 0);
    assert_eq!((channel_of(&ctx, second).holder(&ctx), PAIRS_B_TOP.get(&ctx)), (0, 0));
    assert_eq!(ctx.rd32(second), 0x15, "still stacked");

    PAIRS_B_TOP.set(&mut ctx, 9);
    assert_eq!(push_pair_b(&mut ctx, at, 1), 0);
    PAIRS_A_TOP.set(&mut ctx, 9);
    let waiting = channel_of(&ctx, second).addr;
    assert_eq!(push_pair_a(&mut ctx, waiting), 0);
}

#[test]
fn the_music_is_copied_to_its_own_channel() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    MUSIC_ON.set(&mut ctx, 0);
    let ip = index(&mut ctx, 0);
    // Volume 0 does not matter for the music: its word 0x100 sets the volume.
    assert_eq!(start_channel(&mut ctx, MUSIC, BANK, IndexPlace::At(ip), 0, 0), 1);
    start_waiting_channels(&mut ctx);
    let m = MUSIC_CHANNEL;
    assert_eq!((MUSIC_ON.get(&ctx), CHANNEL_TOP.get(&ctx), PAIRS_A_TOP.get(&ctx)), (1, CHANNEL_TOP_EMPTY, -1));
    assert_eq!((ctx.rd32(m.addr), ctx.rd32(m.addr + 4), m.sound(&ctx)), (MUSIC, BANK, ENTRIES + 0x18));
    assert_eq!((m.volume(&ctx), m.volume_dirty(&ctx), m.index_ptr(&ctx)), (0x100, 1, ip));
    let holder = m.holder(&ctx);
    let buf = ctx.rd32(holder);
    {
        let mx = mixer.lock().unwrap();
        let v = &mx.voices[&buf];
        assert_eq!((v.playing, v.looping, v.volume, &v.data[..]), (true, false, -16, &[9u8, 10, 11, 12][..]));
    }
    // A second music request while one plays stays stacked.
    let other = index(&mut ctx, 1);
    assert_eq!(start_channel(&mut ctx, MUSIC, BANK, IndexPlace::At(other), 0, 0x100), 1);
    start_waiting_channels(&mut ctx);
    assert_eq!((ctx.rd32(other), ctx.rd32(holder)), (0x14, buf));
    // The master volume changes: the playing music is sent again.
    MASTER_VOLUME.set(&mut ctx, 0x80);
    MASTER_DIRTY.set(&mut ctx, 1);
    update_volumes(&mut ctx);
    assert_eq!(mixer.lock().unwrap().voices[&buf].volume, -8);
    // It ends: released, and its index says stopped.
    mixer.lock().unwrap().voices.get_mut(&buf).unwrap().playing = false;
    release_stopped(&mut ctx);
    assert_eq!((MUSIC_ON.get(&ctx), ctx.rd32(ip), ctx.rd32(holder)), (0, u32::MAX, 0));
    assert!(!mixer.lock().unwrap().voices.contains_key(&buf));
}

#[test]
fn finished_sounds_give_their_channel_and_buffer_back() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let first = play_new(&mut ctx, 0, K1, 0x80);
    let second = play_new(&mut ctx, 1, K1, 0x80);
    let (a, dup) = (buffer_of(&ctx, first), buffer_of(&ctx, second));
    // Both still play: nothing is released.
    release_stopped(&mut ctx);
    assert_eq!((ctx.rd32(first), ctx.rd32(second)), (0, 1));
    // The duplicate ends: it leaves the second stack.
    mixer.lock().unwrap().voices.get_mut(&dup).unwrap().playing = false;
    release_stopped(&mut ctx);
    assert_eq!((ctx.rd32(second), Channel::at(1).used(&ctx), PAIRS_B_TOP.get(&ctx)), (u32::MAX, 0, -1));
    assert_eq!(Channel::at(1).holder(&ctx), 0);
    assert!(!mixer.lock().unwrap().voices.contains_key(&dup));
    mixer.lock().unwrap().voices.get_mut(&a).unwrap().playing = false;
    release_stopped(&mut ctx);
    assert_eq!((ctx.rd32(first), PAIRS_A_TOP.get(&ctx), ctx.rd32(PAIRS_A)), (u32::MAX, -1, 0));
    assert!(mixer.lock().unwrap().voices.is_empty());
}

/// Fix C34's words start as 0, which names channel 0: only a channel that points back counts.
#[test]
fn an_extra_index_is_free_until_its_channel_plays_and_after_it_stopped() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    mixer_setup(c);
    let own = play_new(c, 0, K1, 0x80);
    assert_eq!(c.rd32(own), 0, "channel 0 plays for another");
    for _ in 0..40 {
        let at = free_extra_index(c).unwrap().address(c);
        assert_eq!((at, c.rd32(at)), (EXTRA_INDEXES.at(0), u32::MAX));
        assert_eq!(start_channel(c, K2, BANK, IndexPlace::At(at), 0, 0x80), 1);
        assert_eq!(free_extra_index(c), Some(IndexPlace::At(EXTRA_INDEXES.at(1))), "taken while it waits");
        start_waiting_channels(c);
        assert_eq!((c.rd32(at), channel_of(c, at).used(c)), (1, 1), "beside the other");
        assert_eq!(free_extra_index(c), Some(IndexPlace::At(EXTRA_INDEXES.at(1))), "and while it plays");
        let buf = buffer_of(c, at);
        mixer.lock().unwrap().voices.get_mut(&buf).unwrap().playing = false;
        start_waiting_channels(c);
        assert_eq!((c.rd32(at), Channel::at(1).used(c), CHANNEL_TOP.get(c)), (u32::MAX, 0, CHANNEL_TOP_EMPTY));
        assert_eq!((PAIRS_A_TOP.get(c), mixer.lock().unwrap().voices.len()), (0, 1), "the other goes on");
    }
    // A sound that the bank does not have takes no channel; an index beyond the records is free too.
    let at = free_extra_index(c).unwrap().address(c);
    assert_eq!(start_channel(c, 0x7777, BANK, IndexPlace::At(at), 0, 0x80), 0);
    assert_eq!((c.rd32(at), free_extra_index(c)), (u32::MAX, Some(IndexPlace::At(at))));
    // Nor does a channel hold it that is not in use, whatever its record still says.
    c.wr32(at, 1);
    Channel::at(1).set_index_ptr(c, at);
    assert_eq!((Channel::at(1).used(c), free_extra_index(c)), (0, Some(IndexPlace::At(at))));
    // All four play: none is left.
    for i in 0..4 {
        let at = free_extra_index(c).unwrap().address(c);
        assert_eq!(at, EXTRA_INDEXES.at(i));
        assert_eq!(start_channel(c, K2, BANK, IndexPlace::At(at), 0, 0x80), 1);
    }
    assert_eq!(free_extra_index(c), None);
}

#[test]
fn releasing_the_original_moves_a_duplicate_into_its_place() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let first = play_new(&mut ctx, 0, K1, 0x80);
    let second = play_new(&mut ctx, 1, K1, 0x80);
    let (a, dup) = (buffer_of(&ctx, first), buffer_of(&ctx, second));
    release_channel_at(&mut ctx, IndexPlace::At(first));
    assert_eq!(ctx.rd32(first), u32::MAX);
    // The duplicate took the holder of the first stack, and is not one of the second any more.
    let rec = channel_of(&ctx, second);
    assert_eq!((rec.holder(&ctx), ctx.rd32(PAIRS_A), ctx.rd32(rec.addr + 0x24)), (PAIRS_A, dup, 0));
    assert_eq!((PAIRS_A_TOP.get(&ctx), PAIRS_B_TOP.get(&ctx)), (0, -1));
    let m = mixer.lock().unwrap();
    assert!(!m.voices.contains_key(&a) && m.voices[&dup].playing);
}

#[test]
fn releasing_a_channel_by_index_does_nothing_for_stopped_or_free_ones() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let ip = index(&mut ctx, 0);
    release_channel_at(&mut ctx, IndexPlace::At(ip));
    release_channel_at_jump(&mut ctx, IndexPlace::At(ip));
    assert_eq!(ctx.rd32(ip), u32::MAX);
    // A stacked channel that never played is dropped off the stack.
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(ip), 0, 0x80), 1);
    release_channel_at_jump(&mut ctx, IndexPlace::At(ip));
    assert_eq!((ctx.rd32(ip), CHANNEL_TOP.get(&ctx)), (u32::MAX, CHANNEL_TOP_EMPTY));
    // A free record whose slot still names it is left as it is.
    let slot = index(&mut ctx, 1);
    ctx.wr32(slot, 3);
    Channel::at(3).set_index_ptr(&mut ctx, slot);
    release_channel_at(&mut ctx, IndexPlace::At(slot));
    assert_eq!(ctx.rd32(slot), 3);
    assert!(mixer.lock().unwrap().voices.is_empty());
}

#[test]
fn release_all_releases_every_channel_and_leaves_the_registers_on_the_stack() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let first = play_new(&mut ctx, 0, K1, 0x80);
    let waiting = index(&mut ctx, 1);
    assert_eq!(start_channel(&mut ctx, K2, BANK, IndexPlace::At(waiting), 0, 0x80), 1);
    // The jump enters the port below a return address: the three words are one further down.
    let sp = ctx.sp();
    release_all_channels_jump(&mut ctx, 0x11, 0x22, 0x33);
    assert_eq!((ctx.rd32(first), ctx.rd32(waiting)), (u32::MAX, u32::MAX));
    assert!(mixer.lock().unwrap().voices.is_empty());
    assert_eq!((ctx.rd32(sp - 8), ctx.rd32(sp - 12), ctx.rd32(sp - 16)), (0x11, 0x22, 0x33));
}

#[test]
fn a_master_volume_change_resends_a_channel_whose_own_volume_did_not() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let ip = play_new(&mut ctx, 0, K1, 0x80);
    let buf = buffer_of(&ctx, ip);
    channel_of(&ctx, ip).set_volume_dirty(&mut ctx, 0);
    MASTER_VOLUME.set(&mut ctx, 0x80);
    MASTER_DIRTY.set(&mut ctx, 1);
    update_volumes(&mut ctx);
    assert_eq!(mixer.lock().unwrap().voices[&buf].volume, -4);
}

#[test]
fn volume_zero_with_another_sound_releases_and_starts_nothing() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let ip = play_new(&mut ctx, 0, K1, 0x80);
    assert_eq!(start_channel(&mut ctx, K2, BANK, IndexPlace::At(ip), 0, 0), 1);
    assert_eq!((ctx.rd32(ip), CHANNEL_TOP.get(&ctx)), (u32::MAX, CHANNEL_TOP_EMPTY));
}

#[test]
fn changing_a_volume() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let ip = play_new(&mut ctx, 0, K1, 0x80);
    let buf = buffer_of(&ctx, ip);
    VOLUMES_DIRTY.set(&mut ctx, 0);
    set_channel_volume_jump(&mut ctx, IndexPlace::At(ip), 0x100);
    let rec = channel_of(&ctx, ip);
    assert_eq!((rec.volume(&ctx), rec.volume_dirty(&ctx), VOLUMES_DIRTY.get(&ctx)), (0x100, 1, 1));
    start_waiting_channels_jump(&mut ctx);
    assert_eq!(mixer.lock().unwrap().voices[&buf].volume, -16);
    // Asking for the same key and bank again only changes the volume.
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(ip), 0, 0x40), 1);
    assert_eq!((rec.volume(&ctx), ctx.rd32(ip), CHANNEL_TOP.get(&ctx)), (0x40, 0, CHANNEL_TOP_EMPTY));
    // Volume 0 releases the channel, from the start request as well.
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(ip), 0, 0), 1);
    assert_eq!(ctx.rd32(ip), u32::MAX);
    assert!(!mixer.lock().unwrap().voices.contains_key(&buf));
    let ip = play_new(&mut ctx, 1, K1, 0x80);
    set_channel_volume(&mut ctx, IndexPlace::At(ip), 0);
    assert_eq!(ctx.rd32(ip), u32::MAX);
    // Nothing for a stopped index, or a free record.
    set_channel_volume(&mut ctx, IndexPlace::At(ip), 5);
    let slot = index(&mut ctx, 2);
    ctx.wr32(slot, 3);
    Channel::at(3).set_volume(&mut ctx, 1);
    set_channel_volume(&mut ctx, IndexPlace::At(slot), 5);
    assert_eq!(Channel::at(3).volume(&ctx), 1);
    // A stacked record keeps the new volume but nothing is marked for sending.
    let waiting = index(&mut ctx, 3);
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(waiting), 0, 0x80), 1);
    VOLUMES_DIRTY.set(&mut ctx, 0);
    set_channel_volume(&mut ctx, IndexPlace::At(waiting), 0x20);
    assert_eq!((channel_of(&ctx, waiting).volume(&ctx), VOLUMES_DIRTY.get(&ctx)), (0x20, 0));
}

#[test]
fn the_musics_volume_is_stored_but_never_releases_it() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let ip = index(&mut ctx, 0);
    assert_eq!(start_channel(&mut ctx, MUSIC, BANK, IndexPlace::At(ip), 0, 0x100), 1);
    set_channel_volume(&mut ctx, IndexPlace::At(ip), 0);
    assert_eq!((channel_of(&ctx, ip).volume(&ctx), ctx.rd32(ip)), (0, 0x14));
}

#[test]
fn another_sound_takes_over_a_channel() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    let ip = play_new(&mut ctx, 0, K1, 0x80);
    let old = buffer_of(&ctx, ip);
    CHANNEL_STARTED.set(&mut ctx, 0);
    assert_eq!(start_channel(&mut ctx, K2, BANK, IndexPlace::At(ip), 0, 0x100), 1);
    let rec = channel_of(&ctx, ip);
    assert_eq!((ctx.rd32(ip), rec.used(&ctx), CHANNEL_STARTED.get(&ctx)), (0x14, 2, 1));
    assert_eq!((ctx.rd32(rec.addr), rec.volume(&ctx), rec.index_ptr(&ctx)), (K2, 0x100, ip));
    assert!(!mixer.lock().unwrap().voices.contains_key(&old));
    // On a record that only waits, the new sound is set up in place.
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(ip), 0, 0x40), 1);
    assert_eq!((ctx.rd32(ip), CHANNEL_TOP.get(&ctx), ctx.rd32(rec.addr)), (0x14, 0x14, K1));

    // A full stack: a new sound cannot be had, nor a replacement of a playing one.
    let playing = play_new(&mut ctx, 1, K2, 0x80);
    CHANNEL_TOP.set(&mut ctx, CHANNEL_TOP_MAX);
    let fresh = index(&mut ctx, 2);
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(fresh), 0, 0x80), 0);
    assert_eq!(ctx.rd32(fresh), u32::MAX);
    assert_eq!(start_channel(&mut ctx, K1, BANK, IndexPlace::At(playing), 0, 0x80), 0);
    assert_eq!(ctx.rd32(playing), u32::MAX);
    // A key the bank does not have pops the record again.
    CHANNEL_TOP.set(&mut ctx, CHANNEL_TOP_EMPTY);
    assert_eq!(start_channel(&mut ctx, 0xdead, BANK, IndexPlace::At(fresh), 0, 0x80), 0);
    assert_eq!((ctx.rd32(fresh), CHANNEL_TOP.get(&ctx)), (u32::MAX, CHANNEL_TOP_EMPTY));
}

#[test]
fn set_entry_takes_the_alternate_volume_unless_the_sound_fixes_it() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    bank(&mut ctx);
    const REC: u32 = 0x66_0000;
    ctx.wr32(REC, 0x1234);
    assert_eq!(set_entry(&mut ctx, REC, 0xdead, BANK, 5), 0);
    assert_eq!((ctx.rd32(REC), ctx.rd32(REC + 0x18)), (0x1234, 0));
    for (key, want) in [(K1, 0x77), (MUSIC, 0x100)] {
        ctx.wr32(ctx.sp() + 4, 0x77);
        ctx.wr32(REC + 0x14, 9);
        assert_eq!(set_entry(&mut ctx, REC, key, BANK, 5), 1);
        assert_eq!((ctx.rd32(REC), ctx.rd32(REC + 4), ctx.rd32(REC + 0xc)), (key, BANK, 5));
        assert_eq!((ctx.rd32(REC + 0x10), ctx.rd32(REC + 0x14)), (want, 0));
    }
}

#[test]
fn start_in_bank_picks_the_bank_by_id() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    CHANNEL_TOP.set(&mut ctx, CHANNEL_TOP_EMPTY);
    bank(&mut ctx);
    for (id, at) in [(0x41u32, BANK_A), (0x42, BANK_B), (0x50, BANK_C)] {
        ctx.wr16(at + 4, 4);
        ctx.wr32(at + 0xc, ENTRIES);
        let ip = index(&mut ctx, id);
        assert_eq!(start_in_bank(&mut ctx, id, K1, IndexPlace::At(ip), 0x1234_56ab, 0x80), 0xab);
        let rec = channel_of(&ctx, ip);
        assert_eq!((ctx.rd32(rec.addr + 4), ctx.rd32(rec.addr + 0xc), rec.volume(&ctx)), (at, 0xab, 0x80));
    }
    let ip = index(&mut ctx, 9);
    assert_eq!(start_in_bank(&mut ctx, 0x43, K1, IndexPlace::At(ip), 0x1234_56ab, 0x80), 0x1234_56ab);
    assert_eq!((ctx.rd32(ip), CHANNEL_TOP.get(&ctx)), (u32::MAX, 0x16));
}

/// A directory of the test's own, removed when it goes.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("rl-ut15-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn write(&self, name: &str, data: &[u8]) {
        std::fs::write(self.0.join(name), data).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A sound header file: the magic, the data size, a dword and a word for the record, the data.
fn header_file(size: u32, dword: u32, word: u16, data: &[u8]) -> Vec<u8> {
    let mut f = b"ABCD".to_vec();
    f.extend(size.to_le_bytes());
    f.extend(dword.to_le_bytes());
    f.extend((word as u32).to_le_bytes());
    f.extend(data);
    f
}

/// The exe's strings the loader appends to names.
fn loader_strings(ctx: &mut Ctx) {
    put_str(ctx, SOUND_PATH_SUFFIX, ".IDX");
    put_str(ctx, BANK_SUFFIX, ".SND");
}

const NAME: u32 = 0x67_0000;

#[test]
fn a_sound_file_is_loaded_into_a_block() {
    let dir = Dir::new("load");
    dir.write("GOOD.IDX", &header_file(6, 0x1122, 5, b"abcdef"));
    dir.write("BADMAGIC.IDX", b"ABCE\x06\0\0\0\0\0\0\0\0\0\0\0abcdef");
    dir.write("SHORT.IDX", &header_file(9, 1, 1, b"abc"));
    let mut b = FlatBackend::default().with_files(&dir.0);
    let mut ctx = b.ctx();
    loader_strings(&mut ctx);
    const REC: u32 = 0x66_0000;
    let load = |ctx: &mut Ctx, name: &str| {
        put_str(ctx, NAME, name);
        load_file(ctx, NAME, REC)
    };
    GLOBAL_BLOCKS.set(&mut ctx, 0);
    let block = load(&mut ctx, "GOOD");
    assert_ne!(block, 0);
    let mut got = [0u8; 6];
    ctx.rd_bytes(block, &mut got);
    assert_eq!(&got, b"abcdef");
    assert_eq!((ctx.rd16(REC + 4), ctx.rd32(REC + 0x18), GLOBAL_BLOCKS.get(&ctx)), (5, 0x1122, 1));
    assert_eq!(load(&mut ctx, "NOFILE"), 0);
    assert_eq!(load(&mut ctx, "BADMAGIC"), 0);
    assert_eq!(GLOBAL_BLOCKS.get(&ctx), 1);
    // A short read frees the block again.
    assert_eq!(load(&mut ctx, "SHORT"), 0);
    assert_eq!(GLOBAL_BLOCKS.get(&ctx), 1);
}

#[test]
fn a_bank_is_opened_once_and_closed() {
    let dir = Dir::new("bank");
    dir.write("GOOD.IDX", &header_file(2, 0, 1, b"hi"));
    dir.write("GOOD.SND", b"sample");
    dir.write("NODATA.IDX", &header_file(2, 0, 1, b"hi"));
    let mut b = FlatBackend::default().with_files(&dir.0);
    let mut ctx = b.ctx();
    loader_strings(&mut ctx);
    const REC: u32 = 0x66_0000;
    let open = |ctx: &mut Ctx, name: &str| {
        put_str(ctx, NAME, name);
        open_bank(ctx, NAME, REC)
    };
    GLOBAL_BLOCKS.set(&mut ctx, 0);
    ctx.wr32(REC + 0x10, 7);
    ctx.wr32(REC + 0x14, 7);
    assert_eq!(open(&mut ctx, "NOTHERE"), 0);
    // The header loads but there is no data file: the header block is freed.
    assert_eq!(open(&mut ctx, "NODATA"), 0);
    assert_eq!((ctx.rd32(REC + 0xc), ctx.rd32(REC + 8), GLOBAL_BLOCKS.get(&ctx)), (0, u32::MAX, 0));
    assert_eq!(open(&mut ctx, "GOOD"), 1);
    assert_eq!((ctx.rd32(REC), ctx.rd32(REC + 0x10), ctx.rd32(REC + 0x14), GLOBAL_BLOCKS.get(&ctx)), (1, 0, 0, 1));
    let file = ctx.rd32(REC + 8);
    assert_ne!(file, u32::MAX);
    assert_eq!(open(&mut ctx, "GOOD"), 0, "open already");
    // Data held in memory is freed with the header.
    let data = alloc_global(&mut ctx, 16, NAME);
    ctx.wr32(REC + 0x10, 1);
    ctx.wr32(REC + 0x14, data);
    close_bank(&mut ctx, REC);
    assert_eq!([0, 0xc, 0x10, 0x14].map(|o| ctx.rd32(REC + o)), [0; 4]);
    assert_eq!(GLOBAL_BLOCKS.get(&ctx), 0);
    assert_eq!(seek_start(&mut ctx, file, 0), u32::MAX, "the file is closed");
    close_bank(&mut ctx, REC);
    assert_eq!(GLOBAL_BLOCKS.get(&ctx), 0);
}

#[test]
fn a_sound_is_read_or_decoded_from_the_file() {
    let dir = Dir::new("entry");
    // A mono ADPCM block of header (sample 0x100, index 0) and no data, after a prefix of 4.
    dir.write("DATA.SND", &[1, 2, 3, 4, 0, 1, 0, 0, 5, 6, 7, 8]);
    let mut b = FlatBackend::default().with_files(&dir.0);
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    assert_eq!(alloc_scratch(&mut ctx), 1);
    assert_ne!(SCRATCH_BLOCK.get(&ctx), 0);
    put_str(&mut ctx, NAME, "DATA.SND");
    let file = lopen(&mut ctx, NAME, 0);
    const FILE: u32 = 0x66_0000;
    const REC: u32 = 0x66_0100;
    ctx.wr32(FILE + 8, file);
    ctx.wr32(FILE + 0x10, 0);
    ctx.wr8(REC + 8, 1);
    ctx.wr8(REC + 9, 16);
    ctx.wr16(REC + 0xa, 8000);
    ctx.wr16(REC + 0xe, 4);
    let data = |mixer: &rl_host::audio::Shared, buf: u32| mixer.lock().unwrap().voices[&buf].data.clone();
    // Raw, from offset 8.
    ctx.wr32(REC, 8);
    ctx.wr32(REC + 4, 4);
    let buf = load_entry(&mut ctx, REC, FILE);
    assert_eq!(data(&mixer, buf), [5, 6, 7, 8]);
    // ADPCM from offset 4: one block of 4 bytes, one sample of 16 bits.
    ctx.wr32(REC, 4);
    ctx.wr8(REC + 0xc, 4);
    let buf = load_entry(&mut ctx, REC, FILE);
    let d = data(&mixer, buf);
    assert_eq!((d.len(), &d[..2]), (16, &[0, 1][..]));
    // An unknown kind.
    ctx.wr8(REC + 0xc, 3);
    assert_eq!(load_entry(&mut ctx, REC, FILE), 0);
    // Nothing without DirectSound, and nothing read into no buffer.
    DIRECT_SOUND.set(&mut ctx, 0);
    for kind in [0, 4] {
        ctx.wr8(REC + 0xc, kind);
        assert_eq!(load_entry(&mut ctx, REC, FILE), 0, "kind {kind}");
    }
    seek_start(&mut ctx, file, 0);
    read_into_buffer(&mut ctx, 0, file, 4);
    decode_into_buffer(&mut ctx, 0, SAMPLES, 4, 4, 1);
    assert_eq!(llseek(&mut ctx, file, 0, 1), 0, "nothing was read");
}

#[test]
fn a_stereo_adpcm_sound_is_decoded_from_memory() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    mixer_setup(&mut ctx);
    const FILE: u32 = 0x66_0000;
    const REC: u32 = 0x66_0100;
    ctx.wr32(FILE + 0x10, 1);
    ctx.wr32(FILE + 0x14, SAMPLES);
    // One block of 8 bytes: two headers, one pair of samples.
    ctx.wr32(SAMPLES + 8, 0x0000_0102);
    ctx.wr32(SAMPLES + 12, 0x0000_0304);
    ctx.wr32(REC, 8);
    ctx.wr32(REC + 4, 8);
    ctx.wr8(REC + 8, 2);
    ctx.wr8(REC + 9, 16);
    ctx.wr16(REC + 0xa, 8000);
    ctx.wr8(REC + 0xc, 4);
    ctx.wr16(REC + 0xe, 8);
    let buf = load_entry(&mut ctx, REC, FILE);
    let m = mixer.lock().unwrap();
    let v = &m.voices[&buf];
    assert_eq!((v.channels, v.data.len(), &v.data[..4]), (2, 32, &[2, 1, 4, 3][..]));
}

#[test]
fn scratch_reads_need_the_block_and_the_whole_count() {
    let dir = Dir::new("scratch");
    dir.write("S.BIN", b"abcdef");
    let mut b = FlatBackend::default().with_files(&dir.0);
    let mut ctx = b.ctx();
    put_str(&mut ctx, NAME, "S.BIN");
    let file = lopen(&mut ctx, NAME, 0);
    SCRATCH_BLOCK.set(&mut ctx, 0);
    assert_eq!(read_scratch(&mut ctx, file, 4), 0);
    assert_eq!(llseek(&mut ctx, file, 0, 1), 0, "nothing was read");
    GLOBAL_BLOCKS.set(&mut ctx, 0);
    assert_eq!(alloc_scratch(&mut ctx), 1);
    let block = SCRATCH_BLOCK.get(&ctx);
    assert_eq!(ctx.host().heap.size(block), Some(SCRATCH_SIZE));
    assert_eq!(read_scratch(&mut ctx, file, 4), block);
    assert_eq!(ctx.rd32(block), 0x6463_6261);
    assert_eq!(read_scratch(&mut ctx, file, 4), 0, "only two bytes left");
}

#[test]
fn the_crt_rand_advances_the_seed_of_the_thread() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr32(crate::crt::stdio::ERR_RECORD, 0x0048_e7c7);
    const RECORD: u32 = 0x66_0000;
    ctx.wr32(THREAD_RECORD, RECORD);
    ctx.wr32(RECORD + 0xc, 1);
    assert_eq!(crt_rand(&mut ctx), 0x41c6);
    assert_eq!(ctx.rd32(RECORD + 0xc), 0x41c6_7ea6);
    ctx.wr32(THREAD_RECORD, 0u32.wrapping_sub(0xc));
    assert_eq!(crt_rand(&mut ctx), 0, "no record");
}

/// The exe's MCI command strings and drive letter.
fn cd_strings(ctx: &mut Ctx) {
    for (at, s) in [
        (MCI_FORMAT_MS, "set cdrud time format ms wait"),
        (MCI_TRACK_LENGTH, "status cdrud length track %i wait"),
        (MCI_FORMAT_TMSF, "set cdrud time format tmsf wait"),
        (MCI_STOP, "stop cdrud wait"),
        (MCI_PLAY, "play cdrud from %i"),
        (MCI_OPEN, "open %c: type cdaudio alias cdrud wait"),
        (MCI_TRACK_COUNT, "status cdrud number of tracks wait"),
        (MCI_OPEN_FORMAT_TMSF, "set cdrud time format tmsf wait"),
        (MCI_CLOSE, "close cdrud wait"),
    ] {
        put_str(ctx, at, s);
    }
    CD_DRIVE.set(ctx, b'd');
    crt_tables(ctx);
}

#[test]
fn the_cd_is_opened_played_and_repeated() {
    let dir = Dir::new("cd");
    // 2.5 s of raw CD audio as track 2.
    dir.write("TRACK02.RAW", &vec![0; 441_000]);
    let mut b = FlatBackend::default().with_files(&dir.0);
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    cd_strings(&mut ctx);
    // Nothing before the device is open.
    assert_eq!((cd_play_end(&mut ctx, 2), cd_play(&mut ctx, 0x1234, 1)), (0, 0x1200));
    cd_update(&mut ctx);
    assert!(mixer.lock().unwrap().cd.is_none());
    CD_PLAYING.set(&mut ctx, 9);
    cd_open(&mut ctx);
    assert_eq!((CD_OPEN.get(&ctx), CD_TRACK_COUNT.get(&ctx), CD_PLAYING.get(&ctx)), (1, 3, 0));
    CD_TRACK_COUNT.set(&mut ctx, 0);
    cd_open(&mut ctx);
    assert_eq!(CD_TRACK_COUNT.get(&ctx), 0, "open already");

    // The clock stands at 0, so the end is the track's length.
    assert_eq!(cd_play_end(&mut ctx, 2), 2500);
    assert_eq!(cd_play(&mut ctx, 2, 1), 1);
    assert_eq!(
        (CD_PLAYING.get(&ctx), CD_REPEAT.get(&ctx), CD_TRACK_NUMBER.get(&ctx), CD_TRACK.get(&ctx)),
        (1, 1, 2, 2500)
    );
    assert!(mixer.lock().unwrap().cd.is_some());
    // Not past its end yet.
    mixer.lock().unwrap().cd = None;
    cd_update(&mut ctx);
    assert!(mixer.lock().unwrap().cd.is_none());
    // Past it (the clock equals the end): started again because it repeats.
    CD_TRACK.set(&mut ctx, 0);
    cd_update(&mut ctx);
    assert_eq!((CD_PLAYING.get(&ctx), CD_TRACK.get(&ctx)), (1, 2500));
    assert!(mixer.lock().unwrap().cd.is_some());
    // Without repeat it just stops.
    CD_REPEAT.set(&mut ctx, 0);
    CD_TRACK.set(&mut ctx, 0);
    cd_update(&mut ctx);
    assert_eq!((CD_PLAYING.get(&ctx), CD_TRACK.get(&ctx)), (0, 0));
    assert!(mixer.lock().unwrap().cd.is_none());

    // A track the disc lacks: no end, the error code without its low byte, nothing playing.
    assert_eq!(cd_play_end(&mut ctx, 3), 0);
    CD_TRACK_NUMBER.set(&mut ctx, 0);
    assert_eq!(cd_play(&mut ctx, 3, 1), rl_host::win32::MCI_UNSUPPORTED & !0xff);
    assert_eq!((CD_PLAYING.get(&ctx), CD_TRACK_NUMBER.get(&ctx)), (0, 0));
}

#[test]
fn a_failing_cd_command_stops_there() {
    let dir = Dir::new("cdfail");
    let mut b = FlatBackend::default().with_files(&dir.0);
    let mut ctx = b.ctx();
    cd_strings(&mut ctx);
    // Each of the three commands of the opening.
    for at in [MCI_OPEN, MCI_TRACK_COUNT, MCI_OPEN_FORMAT_TMSF] {
        cd_strings(&mut ctx);
        put_str(&mut ctx, at, "nonsense");
        cd_open(&mut ctx);
        assert_eq!(CD_OPEN.get(&ctx), 0, "{at:#x}");
    }
    CD_OPEN.set(&mut ctx, 1);
    cd_strings(&mut ctx);
    put_str(&mut ctx, MCI_FORMAT_MS, "nonsense");
    assert_eq!(cd_play_end(&mut ctx, 2), 0);
    cd_strings(&mut ctx);
    put_str(&mut ctx, MCI_FORMAT_TMSF, "nonsense");
    assert_eq!(cd_play_end(&mut ctx, 2), 0);
    // A device that fails to close stays open.
    cd_strings(&mut ctx);
    put_str(&mut ctx, MCI_CLOSE, "nonsense");
    CD_PLAYING.set(&mut ctx, 1);
    cd_close(&mut ctx);
    assert_eq!((CD_OPEN.get(&ctx), CD_PLAYING.get(&ctx)), (1, 0));
}

#[test]
fn the_sound_system_starts_once_and_shuts_down() {
    let dir = Dir::new("init");
    std::fs::create_dir_all(dir.0.join("SUB")).unwrap();
    for bank in ["A", "B", "P"] {
        for d in [dir.0.clone(), dir.0.join("SUB")] {
            std::fs::write(d.join(format!("SOUND{bank}.IDX")), header_file(2, 0, 0, b"hi")).unwrap();
            std::fs::write(d.join(format!("SOUND{bank}.SND")), b"sample").unwrap();
        }
    }
    let mut b = FlatBackend::default().with_files(&dir.0);
    let mut ctx = b.ctx();
    loader_strings(&mut ctx);
    crt_tables(&mut ctx);
    crate::crt::heap::tests::enable(&mut ctx);
    for (at, s) in [
        (0x49_5382, "%s%s"),
        (0x49_537c, "SOUND"),
        (0x49_538d, "%s\\%s"),
        (0x49_5387, "SOUND"),
        (0x49_5393, "%s%s"),
        (0x49_5399, "A"),
        (0x49_539b, "B"),
        (0x49_539d, "P"),
    ] {
        put_str(&mut ctx, at, s);
    }
    // In the root the directory ends with a backslash already; in `SUB` one is added.
    for (cwd, want) in [("C:\\", "C:\\SOUND"), ("C:\\SUB", "C:\\SUB\\SOUND")] {
        put_str(&mut ctx, NAME, cwd);
        assert_eq!(crate::crt::io::chdir(&mut ctx, NAME), 0);
        CHANNEL_TOP.set(&mut ctx, CHANNEL_TOP_EMPTY);
        for i in 0..70 {
            let rec = Channel::at(i);
            rec.set_used(&mut ctx, 1);
            rec.set_holder(&mut ctx, 5);
            rec.set_index_ptr(&mut ctx, 5);
            rec.set_volume_dirty(&mut ctx, 5);
        }
        assert_eq!(init_sound(&mut ctx, 0x1234), 0xc01, "{cwd}");
        assert_eq!(ctx.host_cstr(SOUND_DIR), want);
        assert_eq!(SOUND_READY.get(&ctx), 1);
        assert_eq!([BANK_A, BANK_B, BANK_C].map(|bank| ctx.rd32(bank)), [1; 3]);
        for i in [0, 19, 69] {
            let rec = Channel::at(i);
            assert_eq!((rec.used(&ctx), rec.holder(&ctx), rec.index_ptr(&ctx), rec.volume_dirty(&ctx)), (0, 0, 0, 0));
        }
        assert_eq!(init_sound(&mut ctx, 0x1234), 0x1200, "done before");
        shut_down(&mut ctx);
        assert_eq!((SOUND_READY.get(&ctx), DIRECT_SOUND.get(&ctx), SCRATCH_BLOCK.get(&ctx)), (0, 0, 0));
        assert_eq!([BANK_A, BANK_B, BANK_C].map(|bank| ctx.rd32(bank)), [0; 3]);
        shut_down(&mut ctx);
    }
    // A missing bank stops the start.
    std::fs::remove_file(dir.0.join("SUB").join("SOUNDB.SND")).unwrap();
    assert_eq!(init_sound(&mut ctx, 0), 0);
    assert_eq!((SOUND_READY.get(&ctx), ctx.rd32(BANK_A), ctx.rd32(BANK_C)), (0, 1, 0));
    // DirectSound still up: nothing more is tried.
    assert_eq!(init_sound(&mut ctx, 0), 0);
}

#[test]
fn the_music_handle_is_freed_with_its_flags() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    GLOBAL_BLOCKS.set(&mut ctx, 0);
    let holder = init_music(&mut ctx);
    assert_eq!(MUSIC_CHANNEL.holder(&ctx), holder);
    assert_eq!((ctx.rd32(holder + 4), ctx.rd32(MUSIC_CHANNEL.addr - 8)), (MUSIC_CHANNEL.addr, 1));
    assert_eq!(GLOBAL_BLOCKS.get(&ctx), 1);
    MUSIC_ON.set(&mut ctx, 1);
    ctx.wr32(MUSIC_WORD_521F8C, 3);
    free_music_handle(&mut ctx);
    assert_eq!((MUSIC_ON.get(&ctx), ctx.rd32(MUSIC_WORD_521F8C), ctx.rd32(MUSIC_HANDLE_SLOT)), (0, 0, 0));
    assert_eq!(GLOBAL_BLOCKS.get(&ctx), 0);
}

#[test]
fn the_wrappers_stop_and_release_a_record() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    assert_eq!(init_direct_sound(&mut ctx, 1), 1);
    const REC: u32 = 0x66_0000;
    for loop_it in [false, true] {
        let buf = create_buffer(&mut ctx, 1, 8000, 8, 4);
        if loop_it {
            let mut m = mixer.lock().unwrap();
            let v = m.voices.get_mut(&buf).unwrap();
            (v.playing, v.looping) = (true, true);
        }
        ctx.wr32(REC, buf);
        ctx.wr32(REC + 4, 7);
        stop_release(&mut ctx, REC);
        assert_eq!((ctx.rd32(REC), ctx.rd32(REC + 4)), (0, 0));
        assert!(mixer.lock().unwrap().voices.is_empty());
    }
    // Off the second stack as well.
    let buf = create_buffer(&mut ctx, 1, 8000, 8, 4);
    ctx.wr32(PAIRS_B, buf);
    ctx.wr32(PAIRS_B + 4, REC);
    PAIRS_B_TOP.set(&mut ctx, 0);
    stop_release_pop_b(&mut ctx, PAIRS_B);
    assert_eq!((PAIRS_B_TOP.get(&ctx), ctx.rd32(PAIRS_B)), (-1, 0));
}

/// A DirectSound whose named method fails, and that answers every other call with success.
#[derive(Default)]
struct FakeDs {
    fail: &'static str,
    calls: Vec<&'static str>,
    status: u32,
    refs: u32,
}

impl FakeDs {
    fn call(&mut self, name: &'static str) -> u32 {
        self.calls.push(name);
        if self.fail == name { 0x8007_0057 } else { 0 }
    }
}

const MADE: u32 = 0x66_0800;

impl DirectSound for &mut FakeDs {
    fn create(&mut self, _heap: &mut Heap) -> (u32, u32) {
        let r = self.call("create");
        (r, if r == 0 { MADE } else { 0 })
    }
    fn set_cooperative_level(&mut self, _ds: u32, _window: u32, _level: u32) -> u32 {
        self.call("level")
    }
    fn create_sound_buffer(&mut self, _heap: &mut Heap, _ds: u32, _desc: &NewBuffer) -> (u32, u32) {
        let r = self.call("buffer");
        (r, if r == 0 && self.fail != "null" { MADE } else { 0 })
    }
    fn duplicate_sound_buffer(&mut self, _heap: &mut Heap, _ds: u32, _source: u32) -> (u32, u32) {
        let r = self.call("duplicate");
        (r, if self.fail == "null" { 0 } else { MADE })
    }
    fn set_format(&mut self, _buffer: u32, _format: &Format) -> u32 {
        self.call("format")
    }
    fn lock(&mut self, _buffer: u32, _offset: u32, _bytes: u32, _flags: u32) -> (u32, Option<[Part; 2]>) {
        (self.call("lock"), None)
    }
    fn unlock(&mut self, _buffer: u32, _parts: [Part; 2]) -> u32 {
        self.call("unlock")
    }
    fn play(&mut self, _buffer: u32, _flags: u32) -> u32 {
        self.call("play")
    }
    fn stop(&mut self, _buffer: u32) -> u32 {
        self.call("stop")
    }
    fn set_current_position(&mut self, _buffer: u32, _position: u32) -> u32 {
        self.call("position")
    }
    fn set_volume(&mut self, _buffer: u32, _volume: u32) -> u32 {
        self.call("volume")
    }
    fn get_status(&mut self, _buffer: u32) -> (u32, u32) {
        (self.call("status"), self.status)
    }
    fn release(&mut self, _heap: &mut Heap, _object: u32) -> u32 {
        self.call("release");
        self.refs
    }
    fn loading(&mut self, _bank: u32, _request: u32) {}
}

struct Guest {
    flat: FlatBackend,
    ds: FakeDs,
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
        rl_host::Services { dsound: Box::new(&mut self.ds), ..self.flat.host() }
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
    fn fpu(&self) -> Fpu {
        self.flat.fpu()
    }
    fn set_fpu(&mut self, fpu: &Fpu) {
        self.flat.set_fpu(fpu);
    }
    fn native(&self, addr: u32) -> Option<&'static Port> {
        self.flat.native(addr)
    }
    fn call_guest(&mut self, addr: u32, _regs: &mut Regs, _stack: &[u32]) -> Result<(), String> {
        Err(format!("a guest call to {addr:#x}"))
    }
}

/// A context over a fake DirectSound failing `fail`, with the object made.
fn with_fake(fail: &'static str, f: impl FnOnce(&mut Ctx)) -> Vec<&'static str> {
    let mut g = Guest { flat: FlatBackend::default(), ds: FakeDs { fail, ..FakeDs::default() } };
    let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x100);
    DIRECT_SOUND.set(&mut ctx, MADE);
    f(&mut ctx);
    g.ds.calls
}

#[test]
fn failed_directsound_calls_are_reported() {
    // A channel record with a buffer, to play.
    let play = |ctx: &mut Ctx| {
        const REC: u32 = 0x66_0000;
        ctx.wr32(REC + 0x20, REC + 0x40);
        ctx.wr32(REC + 0x40, MADE);
        ctx.wr32(REC + 0x18, REC + 0x80);
        ctx.wr32(REC + 0x1c, REC + 0x80);
        play_channel(ctx, REC)
    };
    let calls = with_fake("position", |ctx| assert_eq!(play(ctx), 0));
    assert_eq!(calls, ["status", "position"]);
    let calls = with_fake("volume", |ctx| assert_eq!(play(ctx), 0));
    assert_eq!(calls, ["status", "position", "volume"]);
    let calls = with_fake("play", |ctx| assert_eq!(play(ctx), 0));
    assert_eq!(calls, ["status", "position", "volume", "play"]);
    with_fake("", |ctx| {
        // No buffer in the holder.
        ctx.wr32(0x66_0020, 0x66_0040);
        ctx.wr32(0x66_001c, 0x66_0080);
        ctx.wr32(0x66_0018, 0x66_0080);
        assert_eq!(play_channel(ctx, 0x66_0000), 0);
    });
    with_fake("duplicate", |ctx| assert_eq!(duplicate(ctx, 1), 0));
    with_fake("null", |ctx| assert_eq!(duplicate(ctx, 1), 0));
    let calls = with_fake("", |ctx| assert_eq!(duplicate(ctx, 1), MADE));
    assert_eq!(calls, ["duplicate", "position"]);
    for fail in ["buffer", "null", "format"] {
        with_fake(fail, |ctx| assert_eq!(set_primary_format(ctx, 2, 22050, 4, 16), 0, "{fail}"));
    }
    let calls = with_fake("", |ctx| assert_eq!(set_primary_format(ctx, 2, 22050, 4, 16), 1));
    assert_eq!(calls, ["buffer", "format", "release"]);
    with_fake("", |ctx| {
        DIRECT_SOUND.set(ctx, 0);
        assert_eq!(set_primary_format(ctx, 2, 22050, 4, 16), 0);
    });
    with_fake("create", |ctx| {
        DIRECT_SOUND.set(ctx, 0);
        DIRECT_SOUND_STATE.set(ctx, 5);
        assert_eq!(init_direct_sound(ctx, 1), 0);
        assert_eq!((DIRECT_SOUND.get(ctx), DIRECT_SOUND_STATE.get(ctx)), (0, 0));
    });
    // A buffer that loops counts as not stopped; a failed `Stop` answers 0.
    let mut g = Guest { flat: FlatBackend::default(), ds: FakeDs { fail: "stop", status: 4, refs: 1, calls: vec![] } };
    let mut ctx = Ctx::new(&mut g, rl_mem::STACK_TOP - 0x100);
    assert_eq!((is_playing(&mut ctx, MADE), is_stopped(&mut ctx, MADE), stop(&mut ctx, MADE)), (0, 0, 0));
    // References left: DirectSound stays.
    DIRECT_SOUND.set(&mut ctx, MADE);
    assert_eq!((release_direct_sound(&mut ctx), DIRECT_SOUND.get(&ctx)), (0, MADE));
}
