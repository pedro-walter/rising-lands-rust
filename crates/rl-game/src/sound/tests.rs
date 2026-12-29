//! Unit tests for the sound ports.

use super::*;
use crate::layout::units::UNITS_PTR;
use crate::port::testing::FlatBackend;

const IMA_INDEX: [i16; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
const IMA_STEP: [i16; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];

fn tables(ctx: &mut Ctx) {
    for (i, v) in IMA_INDEX.iter().enumerate() {
        ctx.wr16(ADPCM_INDEX + i as u32 * 2, *v as u16);
    }
    for (i, v) in IMA_STEP.iter().enumerate() {
        ctx.wr16(ADPCM_STEP + i as u32 * 2, *v as u16);
    }
}

/// A textbook IMA ADPCM nibble decoder.
fn reference(sample: &mut i32, index: &mut i32, nib: u8) -> i16 {
    let step = IMA_STEP[*index as usize] as i32;
    let mut diff = step >> 3;
    if nib & 4 != 0 {
        diff += step;
    }
    if nib & 2 != 0 {
        diff += step >> 1;
    }
    if nib & 1 != 0 {
        diff += step >> 2;
    }
    *sample = if nib & 8 != 0 { *sample - diff } else { *sample + diff }.clamp(-0x8000, 0x7fff);
    *index = (*index + IMA_INDEX[nib as usize] as i32).clamp(0, 88);
    *sample as i16
}

const SRC: u32 = 0x60_0000;
const DST: u32 = 0x61_0000;

#[test]
fn adpcm_mono_matches_the_reference() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    tables(&mut ctx);
    let data: Vec<u8> = (0..12u32).map(|i| (i * 0x37 + 0x9c) as u8).collect();
    // Two blocks of 8 bytes: a header (sample 0x7f00, index 80) and 4 data bytes; then 2 bytes
    // that are too few for another block.
    for blk in 0..2u32 {
        ctx.wr32(SRC + blk * 8, 0x0050_7f00);
        ctx.wr_bytes(SRC + blk * 8 + 4, &data[blk as usize * 4..blk as usize * 4 + 4]);
    }
    let n = decode_adpcm_mono(&mut ctx, SRC, 18, DST, 8);
    assert_eq!(n, 2 * 2 * 9);
    let mut want = Vec::new();
    for blk in 0..2 {
        let (mut s, mut i) = (0x7f00, 80);
        want.push(s as i16);
        for &byte in &data[blk * 4..blk * 4 + 4] {
            want.push(reference(&mut s, &mut i, byte & 0xf));
            want.push(reference(&mut s, &mut i, byte >> 4));
        }
    }
    let got: Vec<i16> = (0..n / 2).map(|k| ctx.rd16(DST + k * 2) as i16).collect();
    assert_eq!(got, want);

    ctx.wr32(SRC, 0x0059_0000);
    assert_eq!(decode_adpcm_mono(&mut ctx, SRC, 8, DST, 8), 0, "index above 0x58");
    assert_eq!(decode_adpcm_mono(&mut ctx, SRC, 3, DST, 8), 0, "nothing to decode");
}

#[test]
fn adpcm_stereo_matches_the_reference() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    tables(&mut ctx);
    // One block of 16 bytes: two headers, one dword of nibbles per side.
    ctx.wr32(SRC, 0x0010_0100);
    ctx.wr32(SRC + 4, 0x0020_8000);
    ctx.wr32(SRC + 8, 0x7f3a_c8e1);
    ctx.wr32(SRC + 12, 0x0123_4567);
    let n = decode_adpcm_stereo(&mut ctx, SRC, 16, DST, 16);
    assert_eq!(n, 9 * 4);
    let (mut sl, mut il, mut sr, mut ir) = (0x100, 0x10, -0x8000, 0x20);
    let mut want = vec![(sl as i16, sr as i16)];
    let (mut wl, mut wr) = (0x7f3a_c8e1u32, 0x0123_4567u32);
    for _ in 0..8 {
        let l = reference(&mut sl, &mut il, (wl & 0xf) as u8);
        let r = reference(&mut sr, &mut ir, (wr & 0xf) as u8);
        want.push((l, r));
        wl >>= 4;
        wr >>= 4;
    }
    let got: Vec<(i16, i16)> =
        (0..9).map(|k| (ctx.rd16(DST + k * 4) as i16, ctx.rd16(DST + k * 4 + 2) as i16)).collect();
    assert_eq!(got, want);
    assert_eq!(decode_adpcm_stereo(&mut ctx, SRC, 0, DST, 16), 0);
    ctx.wr32(SRC + 4, 0x0060_0000);
    assert_eq!(decode_adpcm_stereo(&mut ctx, SRC, 16, DST, 16), 0, "right index above 0x58");
}

#[test]
fn pair_stacks() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    const E: u32 = 0x60_0100;
    const P: u32 = 0x60_0200;
    PAIRS_A_TOP.set(&mut ctx, -1);
    assert_eq!(pop_pair_a(&mut ctx, P), 0);
    assert_eq!(find_pair_a(&mut ctx, 1, 2), 0);
    ctx.wr32(E, 1);
    ctx.wr32(E + 4, 2);
    ctx.wr32(PAIRS_A, 0x77);
    ctx.wr32(PAIRS_A + 4, E);
    PAIRS_A_TOP.set(&mut ctx, 0);
    assert_eq!(find_pair_a(&mut ctx, 1, 2), PAIRS_A);
    assert_eq!(find_pair_a(&mut ctx, 1, 3), 0);
    assert_eq!(pairs_a_full(&mut ctx), 0);
    // Ten pairs (top index 9) are full, nine are not.
    for (top, full) in [(8, 0), (9, 1)] {
        PAIRS_A_TOP.set(&mut ctx, top);
        PAIRS_B_TOP.set(&mut ctx, top);
        assert_eq!((pairs_a_full(&mut ctx), pairs_b_full(&mut ctx)), (full, full));
    }
    PAIRS_A_TOP.set(&mut ctx, 0);
    assert_eq!(pop_pair_a(&mut ctx, P), 1);
    assert_eq!((ctx.rd32(P), ctx.rd32(P + 4), ctx.rd32(E + 0x20)), (0x77, E, P));
    assert_eq!((ctx.rd32(PAIRS_A), ctx.rd32(PAIRS_A + 4), PAIRS_A_TOP.get(&ctx)), (0, 0, -1));
    // Popping the top pair into itself only pops it.
    PAIRS_A_TOP.set(&mut ctx, 0);
    assert_eq!(pop_pair_a(&mut ctx, PAIRS_A), 1);
    assert_eq!(PAIRS_A_TOP.get(&ctx), -1);

    take_pair(&mut ctx, PAIRS_B, E);
    assert_eq!((ctx.rd32(PAIRS_B), ctx.rd32(PAIRS_B + 4), ctx.rd32(P), ctx.rd32(P + 4)), (0x77, E, 0, 0));
    PAIRS_B_TOP.set(&mut ctx, 9);
    assert_eq!((pairs_b_full(&mut ctx), find_pair_b(&mut ctx, 1, 2)), (1, E));
    PAIRS_B_TOP.set(&mut ctx, 0);
    assert_eq!(pop_pair_b(&mut ctx, P), 1);
    assert_eq!((ctx.rd32(P), PAIRS_B_TOP.get(&ctx)), (0x77, -1));
}

/// Gives channel `i` an index holder at `0x60_0000 + 16 i` holding `v`, and the same holder.
fn setup_channel(ctx: &mut Ctx, i: u32, v: u32) {
    let ch = Channel::at(i);
    let ip = 0x60_0000 + 16 * i;
    ch.set_index_ptr(ctx, ip);
    ch.set_holder(ctx, ip + 8);
    ch.set_volume(ctx, 0x1000 + i);
    ctx.wr32(ip, v);
}

#[test]
fn channel_stack() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    CHANNEL_TOP.set(&mut ctx, CHANNEL_TOP_EMPTY);
    pop_channel(&mut ctx);
    assert_eq!(channel_top(&mut ctx), 0x13);
    assert_eq!(push_channel(&mut ctx), 0x14);
    assert_eq!(push_channel(&mut ctx), 0x15);
    setup_channel(&mut ctx, 0x14, 0x14);
    setup_channel(&mut ctx, 0x15, 0x15);
    Channel::at(0x15).set_used(&mut ctx, 1);
    // Dropping channel 0x14: 0x15 moves into it, keeps the old index.
    assert_eq!(drop_channel(&mut ctx, Channel::at(0x14).addr, 0), 1);
    assert_eq!(CHANNEL_TOP.get(&ctx), 0x14);
    assert_eq!(Channel::at(0x14).volume(&ctx), 0x1015);
    assert_eq!((ctx.rd32(0x60_0000 + 16 * 0x15), Channel::at(0x15).used(&ctx)), (0x14, 0));
    // Dropping the top record with `clear`: its index becomes -1.
    assert_eq!(drop_channel(&mut ctx, Channel::at(0x14).addr, 1), 1);
    assert_eq!((CHANNEL_TOP.get(&ctx), ctx.rd32(0x60_0000 + 16 * 0x15)), (0x13, u32::MAX));
    assert_eq!(drop_channel(&mut ctx, Channel::at(0x14).addr, 1), 0);
    CHANNEL_TOP.set(&mut ctx, CHANNEL_TOP_MAX);
    assert_eq!(push_channel(&mut ctx), u32::MAX);
    CHANNEL_TOP.set(&mut ctx, 0x14);
    pop_channel(&mut ctx);
    assert_eq!(CHANNEL_TOP.get(&ctx), 0x13);
}

#[test]
fn free_and_move_channels() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    CHANNEL_TOP.set(&mut ctx, 0x15);
    for i in [3, 0x14, 0x15] {
        setup_channel(&mut ctx, i, i);
        Channel::at(i).set_used(&mut ctx, 1);
    }
    // The top record: cleared and popped, returns 0.
    assert_eq!(free_channel(&mut ctx, 0x15), 0);
    assert_eq!((CHANNEL_TOP.get(&ctx), Channel::at(0x15).used(&ctx)), (0x14, 0));
    // Channel 3: the top (0x14) moves into it.
    assert_eq!(free_channel(&mut ctx, 3), 1);
    assert_eq!((CHANNEL_TOP.get(&ctx), Channel::at(3).volume(&ctx)), (0x13, 0x1014));
    assert_eq!(ctx.rd32(0x60_0000 + 16 * 0x14), 3);
    assert_eq!(free_channel(&mut ctx, 3), 1, "nothing stacked");
    assert_eq!(CHANNEL_TOP.get(&ctx), 0x13);

    // Moving 0x14 into the first free fixed channel (0: 3 is used), then 0x15 fills 0x14.
    CHANNEL_TOP.set(&mut ctx, 0x15);
    for i in [0x14, 0x15] {
        setup_channel(&mut ctx, i, i);
    }
    Channel::at(0x15).set_used(&mut ctx, 1);
    assert_eq!(move_to_free(&mut ctx, 0x14), 1);
    let c0 = Channel::at(0);
    assert_eq!((c0.used(&ctx), c0.volume(&ctx), ctx.rd32(0x60_0000 + 16 * 0x14)), (1, 0x1014, 0));
    assert_eq!(ctx.rd32(0x60_0000 + 16 * 0x14 + 8 + 4), c0.addr);
    assert_eq!((CHANNEL_TOP.get(&ctx), Channel::at(0x14).volume(&ctx)), (0x14, 0x1015));
    assert_eq!(ctx.rd32(0x60_0000 + 16 * 0x15), 0);
    for i in 0..FIXED_CHANNELS {
        Channel::at(i).set_used(&mut ctx, 1);
    }
    assert_eq!(move_to_free(&mut ctx, 0x14), 0, "no free fixed channel");
    Channel::at(5).set_used(&mut ctx, 0);
    CHANNEL_TOP.set(&mut ctx, CHANNEL_TOP_EMPTY);
    assert_eq!(move_to_free(&mut ctx, 0x14), 0, "nothing stacked");
    assert_eq!(Channel::at(5).used(&ctx), 1);
}

#[test]
fn volumes_entries_and_variants() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let ch = Channel::at(1);
    ch.set_scale(&mut ctx, 0x60_0000);
    ch.set_sound(&mut ctx, 0x60_0010);
    ch.set_volume(&mut ctx, 0x80);
    MASTER_VOLUME.set(&mut ctx, 0x100);
    for i in 0..17 {
        ctx.wr32(VOLUME_DB + i * 4, 100 * i);
    }
    // 0x80 * 0x100 * 0x100 >> 20 = 8.
    assert_eq!(volume_db(&mut ctx, ch.addr), 800);
    ctx.wr8(0x60_000d, 0x40);
    ctx.wr16(0x60_0014, 0x100);
    // Forced to 0x100: 0x100 * 0x40 * 0x100 >> 20 = 4.
    assert_eq!((volume_db(&mut ctx, ch.addr), ch.volume(&ctx)), (400, 0x100));
    // Nothing changed: no SetVolume, only the master flag is cleared.
    MASTER_DIRTY.set(&mut ctx, 0);
    update_volumes(&mut ctx);
    // Changed, but no channel is in use and the music is off.
    VOLUMES_DIRTY.set(&mut ctx, 1);
    MASTER_DIRTY.set(&mut ctx, 1);
    update_volumes(&mut ctx);
    assert_eq!((VOLUMES_DIRTY.get(&ctx), MASTER_DIRTY.get(&ctx)), (0, 0));

    const T: u32 = 0x60_0100;
    ctx.wr16(T + 4, 3);
    ctx.wr32(T + 0xc, 0x60_0200);
    ctx.wr32(0x60_020c, 0x42);
    assert_eq!((find_entry(&mut ctx, 0x42, T), find_entry(&mut ctx, 0x43, T)), (0x60_020c, 0));

    const A: u32 = 0x60_0300;
    ctx.wr16(A + 6, 4);
    ctx.wr32(A + 8, 0x1000);
    VARIANT_COUNTER.set(&mut ctx, 5);
    assert_eq!(pick_variant(&mut ctx, A, T), 0x60_0200 + 0x1000 + 0x20);
    ctx.wr16(A + 6, 1);
    assert_eq!((pick_variant(&mut ctx, A, T), VARIANT_COUNTER.get(&ctx)), (0x60_1200, 7));
}

#[test]
fn sounds_play_through_the_mixer() {
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    assert_eq!(create_buffer(&mut ctx, 1, 22050, 16, 8), 0, "no DirectSound yet");
    assert_eq!((init_direct_sound(&mut ctx, 1), init_direct_sound(&mut ctx, 1)), (1, 0));
    assert!(mixer.lock().unwrap().voices.is_empty(), "the primary buffer plays nothing");
    let buf = create_buffer(&mut ctx, 2, 11025, 16, 8);
    ctx.wr_bytes(SRC, &[1, 2, 3, 4, 5, 6]);
    fill_buffer(&mut ctx, buf, SRC, 6);
    {
        let m = mixer.lock().unwrap();
        let v = &m.voices[&buf];
        assert_eq!((v.channels, v.rate, v.bits, v.data.as_slice()), (2, 11025, 16, &[1, 2, 3, 4, 5, 6, 0, 0][..]));
    }
    // A channel for it: looping, at volume 8 of the table.
    let ch = Channel::at(1);
    setup_channel(&mut ctx, 1, 1);
    let holder = ch.holder(&ctx);
    ctx.wr32(holder, buf);
    ctx.wr32(ch.addr + 0xc, 1);
    ch.set_scale(&mut ctx, 0x60_0000);
    ch.set_sound(&mut ctx, 0x60_0010);
    ch.set_volume(&mut ctx, 0x80);
    MASTER_VOLUME.set(&mut ctx, 0x100);
    ctx.wr32(VOLUME_DB + 8 * 4, -700i32 as u32);
    assert_eq!((is_playing(&mut ctx, buf), is_stopped(&mut ctx, buf)), (0, 1));
    assert_eq!(play_channel(&mut ctx, ch.addr), 1);
    assert_eq!((is_playing(&mut ctx, buf), is_stopped(&mut ctx, buf)), (1, 0));
    {
        let m = mixer.lock().unwrap();
        let v = &m.voices[&buf];
        assert_eq!((v.playing, v.looping, v.volume), (true, true, -700));
    }
    assert_eq!(play_channel(&mut ctx, ch.addr), 1, "playing already");
    // A changed volume is sent on.
    ch.set_used(&mut ctx, 1);
    ch.set_volume_dirty(&mut ctx, 1);
    ctx.wr32(VOLUME_DB + 8 * 4, -900i32 as u32);
    VOLUMES_DIRTY.set(&mut ctx, 1);
    update_volumes(&mut ctx);
    assert_eq!((mixer.lock().unwrap().voices[&buf].volume, ch.volume_dirty(&ctx)), (-900, 0));
    let dup = duplicate(&mut ctx, buf);
    assert!(dup != 0 && !mixer.lock().unwrap().voices[&dup].playing);
    assert_eq!((stop(&mut ctx, buf), is_stopped(&mut ctx, buf)), (1, 1));
    release(&mut ctx, holder);
    assert_eq!(ctx.rd32(holder), 0);
    assert_eq!(mixer.lock().unwrap().voices.keys().copied().collect::<Vec<_>>(), [dup]);
    assert_eq!((release_direct_sound(&mut ctx), DIRECT_SOUND.get(&ctx)), (1, 0));
}

/// The volume options tell the sounds apart by bank and key (`docs/FIXES.md` F16).
#[test]
fn a_loaded_sound_keeps_its_kind() {
    use rl_host::audio::Kind;
    const REC: u32 = 0x60_0000;
    const INFO: u32 = 0x60_0100;
    let mut b = FlatBackend::default();
    let mixer = b.cd.clone();
    let mut ctx = b.ctx();
    assert_eq!(init_direct_sound(&mut ctx, 1), 1);
    PAIRS_A_TOP.set(&mut ctx, -1);
    // A bank held in memory at SRC, and a raw sound of 4 bytes in it.
    for (bank, key, kind) in
        [(BANK_C, 0x7_2500, Kind::Hammer), (BANK_C, 0x7_2600, Kind::Speech), (BANK_B, 0x7_2500, Kind::Effect)]
    {
        ctx.wr32(bank + 0x10, 1);
        ctx.wr32(bank + 0x14, SRC);
        ctx.wr32(INFO + 4, 4);
        ctx.wr_bytes(INFO + 8, &[1, 16]);
        ctx.wr32(REC, key);
        ctx.wr32(REC + 4, bank);
        ctx.wr32(REC + 0x1c, INFO);
        let pair = push_pair_a(&mut ctx, REC);
        let buf = ctx.rd32(pair);
        assert_eq!(mixer.lock().unwrap().voices[&buf].kind, kind);
    }
}

#[test]
fn buffer_wrappers_without_objects() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    DIRECT_SOUND.set(&mut ctx, 0);
    assert_eq!((release_direct_sound(&mut ctx), duplicate(&mut ctx, 0x1234)), (0, 0));
    assert_eq!((is_playing(&mut ctx, 0), is_stopped(&mut ctx, 0), stop(&mut ctx, 0)), (0, 1, 1));
    DIRECT_SOUND.set(&mut ctx, 0x60_0000);
    assert_eq!(duplicate(&mut ctx, 0), 0);
    ctx.wr32(0x60_0010, 0);
    release(&mut ctx, 0x60_0010);
    fill_buffer(&mut ctx, 0, 0x60_0000, 4);
}

#[test]
fn files_and_global_blocks() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let name = format!("rl-sound-test-{}.bin", std::process::id());
    std::fs::write(std::env::temp_dir().join(&name), b"abcdef").unwrap();
    const PATH: u32 = 0x60_0000;
    const BUF: u32 = 0x60_0100;
    ctx.wr_bytes(PATH, format!("{name}\0").as_bytes());
    let f = lopen(&mut ctx, PATH, 0);
    assert_ne!(f, u32::MAX);
    assert_eq!(llseek(&mut ctx, f, 2, 0), 2);
    assert_eq!(hread(&mut ctx, f, BUF, 8), 4);
    let mut got = [0u8; 4];
    ctx.rd_bytes(BUF, &mut got);
    assert_eq!(&got, b"cdef");
    assert_eq!(lclose(&mut ctx, f), 1);
    let _ = std::fs::remove_file(std::env::temp_dir().join(&name));

    GLOBAL_BLOCKS.set(&mut ctx, 2);
    let m = alloc_global(&mut ctx, 20, PATH);
    assert_ne!(m, 0);
    assert_eq!((ctx.rd32(m), GLOBAL_BLOCKS.get(&ctx)), (0, 3));
}

#[test]
fn the_cd_is_stopped_and_closed() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // Nothing open: nothing happens.
    CD_PLAYING.set(&mut ctx, 1);
    cd_stop(&mut ctx);
    cd_close(&mut ctx);
    assert_eq!(CD_PLAYING.get(&ctx), 1);
    for (i, c) in b"stop cdrud wait\0".iter().enumerate() {
        ctx.wr8(MCI_STOP + i as u32, *c);
    }
    for (i, c) in b"close cdrud wait\0".iter().enumerate() {
        ctx.wr8(MCI_CLOSE + i as u32, *c);
    }
    CD_OPEN.set(&mut ctx, 1);
    CD_TRACK.set(&mut ctx, 7);
    cd_stop(&mut ctx);
    assert_eq!((CD_PLAYING.get(&ctx), CD_TRACK.get(&ctx), CD_OPEN.get(&ctx)), (0, 0, 1));
    // Not playing: closing leaves the device alone.
    cd_close(&mut ctx);
    assert_eq!(CD_OPEN.get(&ctx), 1);
    CD_PLAYING.set(&mut ctx, 1);
    cd_close(&mut ctx);
    assert_eq!((CD_PLAYING.get(&ctx), CD_OPEN.get(&ctx)), (0, 0));
}

#[test]
fn a_channel_index_is_kept_by_its_building_or_unit() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let unit = Unit::at(5);
    let places = [
        (Building::at(3).index_place(), 0x49a0c8 + 3 * 0x114 + 0x100),
        (Building::at(999).index_place(), 0x49a0c8 + 999 * 0x114 + 0x100),
        (Building::at(0xffff).index_place(), 0x49a0c8 + 0xffff * 0x114 + 0x100),
        (unit.index_place(), UNITS_PTR.get(&ctx) + 5 * 0x114 + 0x104),
        (IndexPlace::At(0x0063_0000), 0x0063_0000),
    ];
    for (place, at) in places {
        assert_eq!((place.address(&ctx), place.into_call(&ctx)), (at, at));
        place.set(&mut ctx, 0x1234_5678);
        assert_eq!((ctx.with_memory(|ctx| ctx.rd32(at)), place.get(&ctx)), (0x1234_5678, 0x1234_5678), "{place:?}");
        // Freed by way of the channel, which knows only the address.
        let ch = Channel::at(FIXED_CHANNELS + 1);
        CHANNEL_TOP.set(&mut ctx, FIXED_CHANNELS as i32 + 1);
        ch.set_index_ptr(&mut ctx, at);
        assert_eq!(drop_channel(&mut ctx, ch.addr, 1), 1);
        assert_eq!(place.get(&ctx), u32::MAX, "{place:?}");
    }
    for id in [0, 999] {
        let place = Building::at(id).index_place();
        assert_eq!(IndexPlace::from_reg(place.address(&ctx)), place);
    }
    // Other fields and past the end; a unit's place is an address like any other.
    for at in [0, 0x49a0c8, 0x49a0c8 + 0xfe, 0x49a0c8 + 1000 * 0x114 + 0x100, places[3].1] {
        assert_eq!(IndexPlace::from_reg(at), IndexPlace::At(at), "{at:#x}");
    }
}
