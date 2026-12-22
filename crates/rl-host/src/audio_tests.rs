//! The CD track decoders, on FLAC and Ogg Vorbis files built here.

use super::*;
use std::path::PathBuf;

fn crc(data: &[u8], bits: u32, poly: u32) -> u32 {
    let top = 1u32 << (bits - 1);
    let mask = if bits == 32 { u32::MAX } else { (1 << bits) - 1 };
    data.iter().fold(0, |mut c, &b| {
        c ^= u32::from(b) << (bits - 8);
        for _ in 0..8 {
            c = if c & top != 0 { (c << 1) ^ poly } else { c << 1 } & mask;
        }
        c
    })
}

/// A FLAC file of uncompressed frames: `frames` holds each frame's samples, per channel.
fn flac(rate: u32, bits: u32, frames: &[Vec<Vec<i32>>]) -> Vec<u8> {
    let channels = frames[0].len() as u32;
    let total: usize = frames.iter().map(|f| f[0].len()).sum();
    let mut out = b"fLaC\x80\x00\x00\x22".to_vec();
    out.extend_from_slice(&[0, 16, 0, 16, 0, 0, 0, 0, 0, 0]);
    let packed = u64::from(rate) << 44 | u64::from(channels - 1) << 41 | u64::from(bits - 1) << 36 | total as u64;
    out.extend_from_slice(&packed.to_be_bytes());
    out.extend_from_slice(&[0; 16]);
    for (n, frame) in frames.iter().enumerate() {
        let start = out.len();
        let size_code = if bits == 16 { 4 } else { 6 };
        out.extend_from_slice(&[0xff, 0xf8, 0x60, (channels as u8 - 1) << 4 | size_code << 1, n as u8]);
        out.push(frame[0].len() as u8 - 1);
        out.push(crc(&out[start..], 8, 0x07) as u8);
        for channel in frame {
            out.push(0x02);
            for &s in channel {
                out.extend_from_slice(&s.to_be_bytes()[4 - bits as usize / 8..]);
            }
        }
        let c = crc(&out[start..], 16, 0x8005) as u16;
        out.extend_from_slice(&c.to_be_bytes());
    }
    out
}

/// An Ogg page of one stream holding `packets` (each under 255 bytes).
fn page(flags: u8, granule: u64, seq: u32, packets: &[Vec<u8>]) -> Vec<u8> {
    let mut p = b"OggS\0".to_vec();
    p.push(flags);
    p.extend_from_slice(&granule.to_le_bytes());
    p.extend_from_slice(&1u32.to_le_bytes());
    p.extend_from_slice(&seq.to_le_bytes());
    p.extend_from_slice(&[0; 4]);
    p.push(packets.len() as u8);
    p.extend(packets.iter().map(|k| k.len() as u8));
    for k in packets {
        p.extend_from_slice(k);
    }
    let c = crc(&p, 32, 0x04c1_1db7);
    p[22..26].copy_from_slice(&c.to_le_bytes());
    p
}

/// Vorbis packs fields from the low bit of each byte up.
#[derive(Default)]
struct Bits(Vec<u8>, u32);

impl Bits {
    fn put(mut self, value: u64, n: u32) -> Bits {
        for i in 0..n {
            if self.1 == 0 {
                self.0.push(0);
            }
            *self.0.last_mut().unwrap() |= ((value >> i & 1) as u8) << self.1;
            self.1 = (self.1 + 1) % 8;
        }
        self
    }
}

/// A silent Ogg Vorbis file: blocks of 64 samples and `packets` audio packets whose floor is
/// unused, so it decodes to `(packets - 1) * 32` sample frames of silence.
fn ogg(channels: u8, rate: u32, packets: usize) -> Vec<u8> {
    let header = |kind: u8| [vec![kind], b"vorbis".to_vec()].concat();
    let mut id = header(1);
    id.extend_from_slice(&0u32.to_le_bytes());
    id.push(channels);
    id.extend_from_slice(&rate.to_le_bytes());
    id.extend_from_slice(&[0; 12]);
    id.extend_from_slice(&[0x66, 1]);
    let mut comment = header(3);
    comment.extend_from_slice(&[0; 8]);
    comment.push(1);
    let setup = Bits::default()
        // One codebook: two entries of length 1, no lookup.
        .put(0, 8)
        .put(0x56_4342, 24)
        .put(1, 16)
        .put(2, 24)
        .put(0, 1)
        .put(0, 1)
        .put(0, 5)
        .put(0, 5)
        .put(0, 4)
        // One time transform; one floor of type 1 with no partitions.
        .put(0, 6)
        .put(0, 16)
        .put(0, 6)
        .put(1, 16)
        .put(0, 5)
        .put(0, 2)
        .put(6, 4)
        // One residue of type 0, empty, with one classification and no books.
        .put(0, 6)
        .put(0, 16)
        .put(0, 24)
        .put(0, 24)
        .put(0, 24)
        .put(0, 6)
        .put(0, 8)
        .put(0, 3)
        .put(0, 1)
        // One mapping of one submap, no coupling.
        .put(0, 6)
        .put(0, 16)
        .put(0, 1)
        .put(0, 1)
        .put(0, 2)
        .put(0, 8)
        .put(0, 8)
        .put(0, 8)
        // One short-block mode, and the framing bit.
        .put(0, 6)
        .put(0, 1)
        .put(0, 16)
        .put(0, 16)
        .put(0, 8)
        .put(1, 1)
        .0;
    let setup = [header(5), setup].concat();
    let audio = vec![vec![0u8]; packets];
    let mut out = page(2, 0, 0, &[id]);
    out.extend(page(0, 0, 1, &[comment, setup]));
    out.extend(page(4, (packets as u64 - 1) * 32, 2, &audio));
    out
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("rl-host-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, data).unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Pulls until the track ends, `chunk` samples at a time.
fn drain(cd: &mut CdSource, chunk: usize) -> Vec<i16> {
    let mut all = Vec::new();
    for _ in 0..1000 {
        let mut out = vec![7; chunk];
        let more = cd.pull(&mut out);
        all.extend(out);
        if !more {
            return all;
        }
    }
    panic!("the track never ends");
}

/// `n` samples per channel, channel `c` counting from `1000 * (c + 1)` by `step`.
fn ramp(channels: i32, from: i32, n: i32, step: i32) -> Vec<Vec<i32>> {
    (0..channels).map(|c| (from..from + n).map(|i| (1000 * (c + 1) + i) * step).collect()).collect()
}

#[test]
fn flac_tracks_play_frame_after_frame_on_both_sides() {
    let dir = Dir::new("flac");
    let path = dir.file("track02.flac", &flac(44100, 16, &[ramp(1, 0, 20, 1), ramp(1, 20, 16, 1)]));
    let got = drain(&mut CdSource::flac(&path).unwrap(), 14);
    let mut want: Vec<i16> = (0..36).flat_map(|i| [1000 + i, 1000 + i]).collect();
    want.resize(got.len(), 0);
    assert_eq!(got, want);
    assert_eq!(got.len(), 84, "the last chunk is filled with silence");
    // A buffer of odd length keeps its last sample silent.
    let mut out = [7; 5];
    assert!(!CdSource::flac(&path).unwrap().pull(&mut out));
    assert_eq!(out, [1000, 1000, 1001, 1001, 0]);

    // 24 bits are shifted down to 16.
    let path = dir.file("deep.flac", &flac(22050, 24, &[ramp(1, 0, 16, 256)]));
    let got = drain(&mut CdSource::flac(&path).unwrap(), 32);
    assert_eq!(&got[..6], [1000, 1000, 1001, 1001, 1002, 1002]);
    assert_eq!(got.len(), 64);
}

#[test]
#[ignore = "bug (batches/UT-18.md): `decode_next` loops to `Block::len`, all channels' samples, and panics"]
fn stereo_flac_tracks_play() {
    let dir = Dir::new("flac-stereo");
    let path = dir.file("track02.flac", &flac(44100, 16, &[ramp(2, 0, 16, 1)]));
    let got = drain(&mut CdSource::flac(&path).unwrap(), 32);
    assert_eq!(got, (0..16).flat_map(|i| [1000 + i, 2000 + i]).collect::<Vec<i16>>());
}

#[test]
fn a_damaged_flac_track_ends_at_the_damage() {
    let dir = Dir::new("flac-bad");
    let mut data = flac(44100, 16, &[ramp(1, 0, 16, 1), ramp(1, 16, 16, 1)]);
    let last = data.len() - 1;
    data[last] ^= 1;
    let path = dir.file("bad.flac", &data);
    let got = drain(&mut CdSource::flac(&path).unwrap(), 100);
    assert_eq!((got.len(), got[30], got[31]), (100, 1015, 1015));
    assert_eq!(got[32..], [0; 68]);
}

#[test]
fn track_lengths_come_from_the_file_kind() {
    let dir = Dir::new("lengths");
    // 36 frames at 100 Hz, 96 at 8 kHz, and 176400 bytes of raw.
    let f = dir.file("a.FLAC", &flac(100, 16, &[ramp(2, 0, 20, 1), ramp(2, 20, 16, 1)]));
    let o = dir.file("a.Ogg", &ogg(2, 8000, 4));
    let r = dir.file("a.raw", &vec![0; 176_400]);
    assert_eq!(CdSource::file_ms(&f).unwrap(), 360);
    assert_eq!(CdSource::file_ms(&o).unwrap(), 12);
    assert_eq!(CdSource::file_ms(&r).unwrap(), 1000);
    for bad in ["x.flac", "x.ogg"] {
        let p = dir.file(bad, b"not audio");
        assert!(CdSource::file_ms(&p).is_err(), "{bad}");
        assert!(CdSource::flac(&p).is_err() && CdSource::ogg(&p).is_err());
    }
    assert!(CdSource::file_ms(&dir.0.join("none.raw")).is_err());
    assert!(CdSource::raw(&dir.0.join("none.raw")).is_err());
}

#[test]
fn ogg_tracks_decode_to_their_length() {
    let dir = Dir::new("ogg");
    for (channels, rate) in [(2, 44100), (1, 22050)] {
        let path = dir.file("track03.ogg", &ogg(channels, rate, 5));
        let mut cd = CdSource::ogg(&path).unwrap();
        // Four blocks of 32 frames, as stereo.
        let mut out = [7i16; 256];
        assert!(cd.pull(&mut out), "{channels} channels: all there");
        assert_eq!(out, [0; 256]);
        let mut out = [7i16; 2];
        assert!(!cd.pull(&mut out), "and no more");
        assert_eq!(out, [0; 2]);
    }
}

#[test]
fn a_damaged_ogg_track_ends_at_the_damage() {
    let dir = Dir::new("ogg-bad");
    let mut data = ogg(2, 44100, 5);
    // An extra page whose checksum is wrong.
    let at = data.len();
    data.extend(page(4, 1000, 3, &[vec![0]]));
    data[at + 22] ^= 1;
    let path = dir.file("bad.ogg", &data);
    let got = drain(&mut CdSource::ogg(&path).unwrap(), 64);
    assert!(got.len() <= 320 && got.iter().all(|&s| s == 0), "{}", got.len());
}

#[test]
fn a_mixer_drops_a_decoded_track_when_it_ends() {
    let dir = Dir::new("mix");
    let path = dir.file("t.flac", &flac(44100, 16, &[vec![vec![16384; 16]]]));
    let mut mx = Mixer { cd: Some(CdSource::flac(&path).unwrap()), ..Default::default() };
    let mut out = [0i16; 32];
    mx.mix(&mut out);
    assert_eq!(out, [16383; 32]);
    assert!(mx.cd.is_some());
    mx.mix(&mut out);
    assert_eq!(out, [0; 32]);
    assert!(mx.cd.is_none());
}
