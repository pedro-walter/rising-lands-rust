//! Software mixer for DirectSound buffers and CD audio. CD tracks stream from `trackNN.raw` (or
//! a `.flac`/`.ogg` rip of one); the output device lives in the binary.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufReader, Read},
    path::Path,
    sync::{Arc, Mutex},
};

pub const OUT_RATE: u32 = 44100;

/// What a sound is, for the volume options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Effect,
    /// Unit voices (sound bank `P`).
    Speech,
    /// The builder's hammer: a unit sound, bank `P`, unit type 7 (builder), class `0x25`.
    Hammer,
}

/// Guest address of the sound bank struct for `P`, which holds the unit sounds.
const BANK_P: u32 = 0x522000;
const HAMMER_KEY: u32 = 0x0007_2500;

impl Kind {
    /// `bank` is the loader's bank struct; `key` the request's `type << 16 | class << 8`.
    pub fn of_sound(bank: u32, key: u32) -> Kind {
        match bank {
            BANK_P if key & 0xffff_ff00 == HAMMER_KEY => Kind::Hammer,
            BANK_P => Kind::Speech,
            _ => Kind::Effect,
        }
    }
}

/// User volumes in percent. Music is the CD audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volumes {
    pub music: u8,
    pub hammer: u8,
    pub effects: u8,
    pub speech: u8,
}

impl Default for Volumes {
    fn default() -> Volumes {
        Volumes { music: 100, hammer: 100, effects: 100, speech: 100 }
    }
}

impl Volumes {
    pub fn gain(&self, kind: Kind) -> f32 {
        let pct = match kind {
            Kind::Effect => self.effects,
            Kind::Speech => self.speech,
            Kind::Hammer => self.hammer,
        };
        pct as f32 / 100.0
    }

    /// The four sliders in menu order.
    pub fn slot(&mut self, i: usize) -> &mut u8 {
        match i {
            0 => &mut self.music,
            1 => &mut self.hammer,
            2 => &mut self.effects,
            _ => &mut self.speech,
        }
    }

    pub fn parse(text: &str) -> Volumes {
        let mut v = Volumes::default();
        for line in text.lines() {
            let Some((k, val)) = line.split_once('=') else { continue };
            let Ok(n) = val.trim().parse::<u8>() else { continue };
            match k.trim() {
                "music" => v.music = n.min(100),
                "hammer" | "building" => v.hammer = n.min(100),
                "effects" => v.effects = n.min(100),
                "speech" => v.speech = n.min(100),
                _ => {}
            }
        }
        v
    }

    pub fn to_text(self) -> String {
        format!("music={}\nhammer={}\neffects={}\nspeech={}\n", self.music, self.hammer, self.effects, self.speech)
    }
}

#[derive(Clone)]
pub struct Voice {
    pub data: Vec<u8>,
    pub channels: u16,
    pub rate: u32,
    pub bits: u16,
    /// Hundredths of a dB, `-10000..=0`.
    pub volume: i32,
    /// Hundredths of a dB, `-10000` (full left) to `10000` (full right).
    pub pan: i32,
    pub freq: Option<u32>,
    pub playing: bool,
    pub looping: bool,
    pub kind: Kind,
    /// Play position in source frames.
    pub pos: f64,
}

impl Voice {
    pub fn new(size: usize) -> Voice {
        Voice {
            data: vec![0; size],
            channels: 1,
            rate: 22050,
            bits: 8,
            volume: 0,
            pan: 0,
            freq: None,
            playing: false,
            looping: false,
            kind: Kind::Effect,
            pos: 0.0,
        }
    }

    fn frame_bytes(&self) -> usize {
        (self.channels as usize * self.bits as usize / 8).max(1)
    }

    pub fn frames(&self) -> usize {
        self.data.len() / self.frame_bytes()
    }

    fn sample(&self, frame: usize, ch: usize) -> f32 {
        let fb = self.frame_bytes();
        let ch = ch.min(self.channels as usize - 1);
        let at = frame * fb + ch * (self.bits as usize / 8);
        if self.bits == 16 {
            i16::from_le_bytes([self.data[at], self.data[at + 1]]) as f32 / 32768.0
        } else {
            (self.data[at] as f32 - 128.0) / 128.0
        }
    }
}

fn db_gain(hundredths: i32) -> f32 {
    10f32.powf(hundredths.clamp(-10000, 0) as f32 / 2000.0)
}

/// A CD track, streamed as it plays. `trackNN.raw` is raw 44.1 kHz stereo 16-bit; `.flac` and
/// `.ogg` are rips of the same tracks, decoded on the fly.
// The readers are large but there is one per track playing, so boxing them buys nothing.
#[allow(clippy::large_enum_variant)]
pub enum CdSource {
    /// The whole track in memory (tests, short clips).
    Memory(Arc<Vec<u8>>, usize),
    Raw(BufReader<File>),
    Flac {
        reader: claxon::FlacReader<BufReader<File>>,
        /// Samples per frame, from the stream info.
        channels: usize,
        /// Right shift for depths above 16 bits.
        shift: u32,
        /// Decoded but unconsumed samples, interleaved.
        pending: Vec<i16>,
        /// Cursor into `pending`, in samples.
        pos: usize,
    },
    Ogg {
        reader: lewton::inside_ogg::OggStreamReader<BufReader<File>>,
        channels: usize,
        pending: Vec<i16>,
        pos: usize,
    },
}

impl CdSource {
    /// Opens a raw 44.1 kHz stereo 16-bit track.
    pub fn raw(path: &Path) -> std::io::Result<CdSource> {
        Ok(CdSource::Raw(BufReader::with_capacity(256 << 10, File::open(path)?)))
    }

    /// Opens a FLAC track.
    pub fn flac(path: &Path) -> std::io::Result<CdSource> {
        let reader = claxon::FlacReader::new(BufReader::with_capacity(64 << 10, File::open(path)?))
            .map_err(std::io::Error::other)?;
        let info = reader.streaminfo();
        if info.sample_rate != OUT_RATE {
            eprintln!("cd: {} is {} Hz, played at {OUT_RATE}", path.display(), info.sample_rate);
        }
        Ok(CdSource::Flac {
            reader,
            channels: info.channels.max(1) as usize,
            shift: info.bits_per_sample.saturating_sub(16),
            pending: Vec::new(),
            pos: 0,
        })
    }

    /// Opens an Ogg Vorbis track.
    pub fn ogg(path: &Path) -> std::io::Result<CdSource> {
        let reader = lewton::inside_ogg::OggStreamReader::new(BufReader::with_capacity(64 << 10, File::open(path)?))
            .map_err(std::io::Error::other)?;
        if reader.ident_hdr.audio_sample_rate != OUT_RATE {
            eprintln!("cd: {} is {} Hz, played at {OUT_RATE}", path.display(), reader.ident_hdr.audio_sample_rate);
        }
        Ok(CdSource::Ogg {
            channels: reader.ident_hdr.audio_channels.max(1) as usize,
            reader,
            pending: Vec::new(),
            pos: 0,
        })
    }

    /// The track's length in ms, without reading the samples: raw tracks by file size, FLAC from
    /// the stream info, Ogg by decoding it once (the caller caches the answer).
    pub fn file_ms(path: &Path) -> std::io::Result<u64> {
        let is = |ext: &str| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
        if is("flac") {
            let reader = claxon::FlacReader::open(path).map_err(std::io::Error::other)?;
            let info = reader.streaminfo();
            let frames = info.samples.unwrap_or(0);
            return Ok(frames * 1000 / info.sample_rate.max(1) as u64);
        }
        if is("ogg") {
            let mut reader = lewton::inside_ogg::OggStreamReader::new(BufReader::new(File::open(path)?))
                .map_err(std::io::Error::other)?;
            let (channels, rate) =
                (reader.ident_hdr.audio_channels.max(1) as u64, reader.ident_hdr.audio_sample_rate.max(1) as u64);
            let mut frames = 0u64;
            while let Some(packet) = reader.read_dec_packet_itl().map_err(std::io::Error::other)? {
                frames += packet.len() as u64 / channels;
            }
            return Ok(frames * 1000 / rate);
        }
        Ok(File::open(path)?.metadata()?.len() * 1000 / (OUT_RATE as u64 * 4))
    }

    /// Fills `out` with the next interleaved stereo samples (silence once the track ends);
    /// returns `false` when the track is over.
    pub fn pull(&mut self, out: &mut [i16]) -> bool {
        match self {
            CdSource::Memory(..) => self.pull_memory(out),
            CdSource::Raw(reader) => Self::pull_raw(reader, out),
            CdSource::Flac { .. } | CdSource::Ogg { .. } => self.pull_decoded(out),
        }
    }

    /// The decoders' loop: takes stereo frames from `pending`, refilling it one frame (FLAC) or
    /// packet (Ogg) at a time.
    fn pull_decoded(&mut self, out: &mut [i16]) -> bool {
        let channels = match self {
            CdSource::Flac { channels, .. } | CdSource::Ogg { channels, .. } => *channels,
            _ => return false,
        };
        let mut filled = 0;
        while filled + 1 < out.len() {
            let frame = match self {
                CdSource::Flac { pending, pos, .. } | CdSource::Ogg { pending, pos, .. } => {
                    (*pos + channels <= pending.len()).then(|| {
                        let lr = match channels {
                            1 => (pending[*pos], pending[*pos]),
                            _ => (pending[*pos], pending[*pos + 1]),
                        };
                        *pos += channels;
                        lr
                    })
                }
                _ => None,
            };
            let Some((l, r)) = frame else {
                // End of track or decode error: the rest of `out` is silence.
                if !self.decode_next().unwrap_or(false) {
                    break;
                }
                continue;
            };
            out[filled] = l;
            out[filled + 1] = r;
            filled += 2;
        }
        out[filled..].fill(0);
        filled == out.len()
    }

    /// Decodes the next FLAC frame or Ogg packet into `pending`. `Some(false)` is the end of the
    /// track; `None` a decode error (reported once, then the track ends).
    fn decode_next(&mut self) -> Option<bool> {
        match self {
            CdSource::Flac { reader, channels, shift, pending, pos } => {
                pending.clear();
                *pos = 0;
                match reader.blocks().read_next_or_eof(Vec::new()) {
                    Ok(Some(block)) => {
                        for i in 0..block.duration() as usize {
                            for ch in 0..*channels {
                                let s = block.channel(ch as u32)[i] >> *shift;
                                pending.push(s.clamp(i16::MIN as i32, i16::MAX as i32) as i16);
                            }
                        }
                        Some(true)
                    }
                    Ok(None) => Some(false),
                    Err(e) => {
                        eprintln!("cd: flac decode error: {e}");
                        None
                    }
                }
            }
            CdSource::Ogg { reader, pending, pos, .. } => {
                pending.clear();
                *pos = 0;
                match reader.read_dec_packet_itl() {
                    Ok(Some(packet)) => {
                        pending.extend(packet);
                        Some(true)
                    }
                    Ok(None) => Some(false),
                    Err(e) => {
                        eprintln!("cd: ogg decode error: {e}");
                        None
                    }
                }
            }
            _ => Some(false),
        }
    }

    fn pull_memory(&mut self, out: &mut [i16]) -> bool {
        let CdSource::Memory(data, pos) = self else { return false };
        let mut filled = 0;
        while filled + 1 < out.len() && *pos + 4 <= data.len() {
            let d = &data[*pos..*pos + 4];
            out[filled] = i16::from_le_bytes([d[0], d[1]]);
            out[filled + 1] = i16::from_le_bytes([d[2], d[3]]);
            filled += 2;
            *pos += 4;
        }
        out[filled..].fill(0);
        filled == out.len()
    }

    fn pull_raw(reader: &mut BufReader<File>, out: &mut [i16]) -> bool {
        let mut filled = 0;
        while filled + 1 < out.len() {
            let mut frame = [0u8; 4];
            if reader.read_exact(&mut frame).is_err() {
                break;
            }
            out[filled] = i16::from_le_bytes([frame[0], frame[1]]);
            out[filled + 1] = i16::from_le_bytes([frame[2], frame[3]]);
            filled += 2;
        }
        out[filled..].fill(0);
        filled == out.len()
    }
}

#[derive(Default)]
pub struct Mixer {
    /// In key order, so that the mix (a sum of floats) is the same in every run.
    pub voices: BTreeMap<u32, Voice>,
    pub cd: Option<CdSource>,
    pub cd_volume: f32,
    pub volumes: Volumes,
    pub hold: Hold,
}

/// What a player watching a recording does to its sounds (P6-46): the game does not hear of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    #[default]
    None,
    /// They go on unheard.
    Silent,
    /// They stand still.
    Still,
}

/// What sounds, apart from how loud: [`Mixer::take_sounds`].
#[derive(Default)]
pub struct Sounds {
    voices: BTreeMap<u32, Voice>,
    cd: Option<CdSource>,
    cd_volume: f32,
}

impl Mixer {
    /// Takes away all that sounds; the player's volumes stay.
    pub fn take_sounds(&mut self) -> Sounds {
        self.put_sounds(Sounds::default())
    }

    /// Has these sounds in place of those there were, which it answers.
    pub fn put_sounds(&mut self, s: Sounds) -> Sounds {
        Sounds {
            voices: std::mem::replace(&mut self.voices, s.voices),
            cd: std::mem::replace(&mut self.cd, s.cd),
            cd_volume: std::mem::replace(&mut self.cd_volume, s.cd_volume),
        }
    }

    /// Fills interleaved stereo `i16` output.
    pub fn mix(&mut self, out: &mut [i16]) {
        if self.hold == Hold::Still {
            return out.fill(0);
        }
        let frames = out.len() / 2;
        let mut acc = vec![0f32; frames * 2];
        for v in self.voices.values_mut().filter(|v| v.playing && v.frames() > 0) {
            let step = v.freq.unwrap_or(v.rate) as f64 / OUT_RATE as f64;
            let gain = db_gain(v.volume) * self.volumes.gain(v.kind);
            let (gl, gr) = if v.pan > 0 { (db_gain(-v.pan) * gain, gain) } else { (gain, db_gain(v.pan) * gain) };
            let n = v.frames();
            for i in 0..frames {
                let f = v.pos as usize;
                if f >= n {
                    if v.looping {
                        v.pos -= n as f64;
                    } else {
                        v.playing = false;
                        v.pos = 0.0;
                        break;
                    }
                }
                let f = v.pos as usize;
                let (l, r) = (v.sample(f, 0), v.sample(f, 1));
                acc[i * 2] += l * gl;
                acc[i * 2 + 1] += r * gr;
                v.pos += step;
            }
        }
        if let Some(cd) = self.cd.as_mut() {
            let gain = if self.cd_volume > 0.0 { self.cd_volume } else { 1.0 } * self.volumes.music as f32 / 100.0;
            let mut track = vec![0i16; out.len()];
            let more = cd.pull(&mut track);
            for (a, s) in acc.iter_mut().zip(track) {
                *a += s as f32 / 32768.0 * gain;
            }
            if !more {
                self.cd = None;
            }
        }
        if self.hold == Hold::Silent {
            return out.fill(0);
        }
        for (o, a) in out.iter_mut().zip(&acc) {
            *o = (a.clamp(-1.0, 1.0) * 32767.0) as i16;
        }
    }
}

/// The mixer shared between the game (which fills the voices) and the audio output callback.
pub type Shared = Arc<Mutex<Mixer>>;

#[cfg(test)]
#[path = "audio_tests.rs"]
mod file_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn voice16(samples: &[i16], rate: u32) -> Voice {
        let mut v = Voice::new(0);
        v.data = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        v.bits = 16;
        v.rate = rate;
        v
    }

    #[test]
    fn decibel_gain() {
        assert_eq!(db_gain(0), 1.0);
        assert!((db_gain(-2000) - 0.1).abs() < 1e-6);
        assert!((db_gain(-6000) - 0.001).abs() < 1e-6);
        assert_eq!(db_gain(500), 1.0, "clamped at unity");
        assert_eq!(db_gain(-99999), db_gain(-10000));
    }

    #[test]
    fn sounds_go_on_unheard_or_stand_still() {
        let mut m = Mixer::default();
        m.volumes.effects = 40;
        let mut v = voice16(&[9000; 400], OUT_RATE);
        (v.playing, v.looping) = (true, true);
        m.voices.insert(1, v);
        let mixed = |m: &mut Mixer, hold| {
            m.hold = hold;
            let mut out = [7i16; 20];
            m.mix(&mut out);
            (out != [0; 20], m.voices[&1].pos)
        };
        assert_eq!(mixed(&mut m, Hold::None), (true, 10.0));
        assert_eq!(mixed(&mut m, Hold::Silent), (false, 20.0));
        assert_eq!(mixed(&mut m, Hold::Still), (false, 20.0));
        // Taken away and put back as they were; the volumes are the player's.
        let sounds = m.take_sounds();
        assert!(m.voices.is_empty() && m.volumes.effects == 40);
        m.put_sounds(sounds);
        assert_eq!(mixed(&mut m, Hold::None), (true, 30.0));
    }

    #[test]
    fn voice_geometry_and_samples() {
        let v = Voice::new(100);
        assert_eq!((v.channels, v.rate, v.bits, v.frames()), (1, 22050, 8, 100));
        assert_eq!(v.sample(0, 0), -1.0, "8-bit silence is 0x00 -> -1.0 (zero-filled buffer)");
        let mut v = voice16(&[16384, -16384, 8192, 0], 44100);
        v.channels = 2;
        assert_eq!(v.frames(), 2);
        assert_eq!((v.sample(0, 0), v.sample(0, 1)), (0.5, -0.5));
        assert_eq!(v.sample(1, 5), 0.0, "channel index is clamped to the last one");
        let mut m = Voice::new(1);
        m.data[0] = 192;
        assert_eq!(m.sample(0, 1), 0.5, "mono voices answer both sides");
    }

    #[test]
    fn mixes_a_playing_voice_to_both_sides_and_stops_at_the_end() {
        let mut mx = Mixer::default();
        let mut v = voice16(&[16384, 16384], 44100);
        v.playing = true;
        mx.voices.insert(1, v);
        let mut out = [0i16; 8];
        mx.mix(&mut out);
        assert_eq!(out[..4], [16383, 16383, 16383, 16383]);
        assert_eq!(out[4..], [0, 0, 0, 0], "silence after the buffer ends");
        let v = &mx.voices[&1];
        assert!(!v.playing);
        assert_eq!(v.pos, 0.0);
        // A stopped voice stays silent.
        let mut out = [1i16; 4];
        mx.mix(&mut out);
        assert_eq!(out, [0; 4]);
    }

    #[test]
    fn looping_voice_wraps() {
        let mut mx = Mixer::default();
        let mut v = voice16(&[8192, -8192], 44100);
        v.playing = true;
        v.looping = true;
        mx.voices.insert(1, v);
        let mut out = [0i16; 8];
        mx.mix(&mut out);
        assert_eq!(out[0], 8191);
        assert_eq!(out[2], -8191);
        assert_eq!(out[4], 8191, "wrapped back to the start");
        assert!(mx.voices[&1].playing);
    }

    #[test]
    fn pan_attenuates_the_far_side_and_frequency_changes_speed() {
        let mut mx = Mixer::default();
        let mut v = voice16(&[20000; 64], 44100);
        v.playing = true;
        v.pan = 2000; // right: left drops 20 dB
        mx.voices.insert(1, v);
        let mut out = [0i16; 2];
        mx.mix(&mut out);
        assert!(out[1] > 19000 && (out[0] - out[1] / 10).abs() < 10, "{out:?}");

        let mut mx = Mixer::default();
        let mut v = voice16(&[0, 1000, 2000, 3000], 44100);
        v.playing = true;
        v.freq = Some(88200); // twice as fast: every other frame
        mx.voices.insert(1, v);
        let mut out = [0i16; 4];
        mx.mix(&mut out);
        assert_eq!((out[0], out[2]), (0, 1999));
    }

    #[test]
    fn cd_track_plays_with_volume_and_clears_at_the_end() {
        let mut mx = Mixer::default();
        let data: Vec<u8> = [16384i16, -16384, 16384, -16384].iter().flat_map(|s| s.to_le_bytes()).collect();
        mx.cd = Some(CdSource::Memory(Arc::new(data), 0));
        mx.cd_volume = 0.5;
        let mut out = [0i16; 6];
        mx.mix(&mut out);
        assert_eq!(out[..4], [8191, -8191, 8191, -8191]);
        assert_eq!(out[4..], [0, 0]);
        assert!(mx.cd.is_none());
    }

    #[test]
    fn raw_track_streams_from_the_file() {
        let dir = std::env::temp_dir().join(format!("rl-cd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("track99.raw");
        let data: Vec<u8> = [16384i16, -16384, 16384, -16384].iter().flat_map(|s| s.to_le_bytes()).collect();
        std::fs::write(&path, &data).unwrap();

        let cd = CdSource::raw(&path).unwrap();
        let mut mx = Mixer { cd_volume: 1.0, cd: Some(cd), ..Default::default() };
        let mut out = [0i16; 6];
        mx.mix(&mut out);
        assert_eq!(out[..4], [16383, -16383, 16383, -16383]);
        assert_eq!(out[4..], [0, 0]);
        assert!(mx.cd.is_none(), "the track is dropped at the end");

        // The raw track's length is the file size.
        assert_eq!(CdSource::file_ms(&path).unwrap(), data.len() as u64 * 1000 / 176_400);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn volumes_scale_each_kind_and_the_cd() {
        let mut mx =
            Mixer { volumes: Volumes { music: 50, hammer: 0, effects: 100, speech: 25 }, ..Default::default() };
        for (id, kind) in [(1, Kind::Hammer), (2, Kind::Speech), (3, Kind::Effect)] {
            let mut v = voice16(&[16384; 4], 44100);
            v.playing = true;
            v.kind = kind;
            mx.voices.insert(id, v);
            let mut out = [0i16; 2];
            mx.mix(&mut out);
            let want = match kind {
                Kind::Hammer => 0,
                Kind::Speech => 4095,
                Kind::Effect => 16383,
            };
            assert_eq!(out[0], want, "{kind:?}");
            mx.voices.clear();
        }
        let data: Vec<u8> = [16384i16, 16384].iter().flat_map(|s| s.to_le_bytes()).collect();
        mx.cd = Some(CdSource::Memory(Arc::new(data), 0));
        let mut out = [0i16; 2];
        mx.mix(&mut out);
        assert_eq!(out, [8191, 8191]);
    }

    #[test]
    fn volumes_round_trip_through_text_and_ignore_junk() {
        let v = Volumes { music: 10, hammer: 0, effects: 55, speech: 100 };
        assert_eq!(Volumes::parse(&v.to_text()), v);
        assert_eq!(Volumes::parse(""), Volumes::default());
        assert_eq!(
            Volumes::parse("music=500\nspeech=abc\nnonsense\neffects = 7\nbuilding=-3"),
            Volumes { music: 100, hammer: 100, effects: 7, speech: 100 }
        );
        let mut v = Volumes::default();
        for (i, n) in [(0, 1), (1, 2), (2, 3), (3, 4)] {
            *v.slot(i) = n;
        }
        assert_eq!(v, Volumes { music: 1, hammer: 2, effects: 3, speech: 4 });
        assert_eq!(v.gain(Kind::Hammer), 0.02);
    }

    #[test]
    fn sounds_map_to_kinds() {
        assert_eq!(Kind::of_sound(BANK_P, 0x0007_2500), Kind::Hammer);
        assert_eq!(Kind::of_sound(BANK_P, 0x0007_2501), Kind::Hammer, "low byte is a variant, not part of the class");
        assert_eq!(Kind::of_sound(BANK_P, 0x0007_0800), Kind::Speech);
        assert_eq!(
            Kind::of_sound(BANK_P, 0x0005_2500),
            Kind::Speech,
            "other units' class 0x25 sounds are not the hammer"
        );
        assert_eq!(Kind::of_sound(0x521fe4, 0x0007_2500), Kind::Effect);
        assert_eq!(Kind::of_sound(0, 0), Kind::Effect);
    }

    #[test]
    fn output_is_clipped_not_wrapped() {
        let mut mx = Mixer::default();
        for id in 0..3 {
            let mut v = voice16(&[30000; 4], 44100);
            v.playing = true;
            mx.voices.insert(id, v);
        }
        let mut out = [0i16; 2];
        mx.mix(&mut out);
        assert_eq!(out, [32767, 32767]);
    }
}
