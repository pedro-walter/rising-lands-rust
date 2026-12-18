//! Audio output abstraction (`AudioSink`) that pulls interleaved stereo `i16`/`f32` samples from
//! a mixer callback, and supports discarding or writing WAV files in headless mode. The real
//! device output ([`AudioDevice`]) plays an [`AudioSource`] through cpal, resampling to the
//! device's own rate.

use std::{
    fs::File,
    io::{BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// Default sample rate expected by the mixer (`44100` Hz, interleaved stereo).
pub const DEFAULT_SAMPLE_RATE: u32 = 44_100;

/// Mixer callback / source pulled by an [`AudioSink`].
pub trait AudioSource: Send {
    /// Sample rate in Hz of the samples produced by [`Self::mix_i16`].
    fn sample_rate(&self) -> u32 {
        DEFAULT_SAMPLE_RATE
    }

    /// Fills `out` with interleaved stereo `i16` samples (`[L, R, L, R, ...]`).
    fn mix_i16(&mut self, out: &mut [i16]);

    /// Fills `out` with interleaved stereo `f32` samples in `-1.0..=1.0`.
    fn mix_f32(&mut self, out: &mut [f32]) {
        let mut tmp = vec![0i16; out.len()];
        self.mix_i16(&mut tmp);
        for (dst, &src) in out.iter_mut().zip(tmp.iter()) {
            *dst = src as f32 / 32768.0;
        }
    }
}

/// Adapts a closure `FnMut(&mut [i16]) + Send` into an [`AudioSource`].
pub struct AudioFn<F> {
    rate: u32,
    f: F,
}

impl<F> AudioFn<F>
where
    F: FnMut(&mut [i16]) + Send,
{
    /// Creates an [`AudioSource`] at `sample_rate` Hz backed by `f`.
    pub fn new(sample_rate: u32, f: F) -> AudioFn<F> {
        AudioFn { rate: sample_rate, f }
    }
}

impl<F> AudioSource for AudioFn<F>
where
    F: FnMut(&mut [i16]) + Send,
{
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn mix_i16(&mut self, out: &mut [i16]) {
        (self.f)(out);
    }
}

/// Where pulled audio goes in headless runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AudioOutput {
    /// Pull from the mixer and discard the samples.
    #[default]
    Discard,
    /// Pull from the mixer and write 16-bit stereo PCM to a WAV file.
    Wav(PathBuf),
}

/// Pulls interleaved stereo audio from an [`AudioSource`] and forwards it to a backend (discard or WAV).
pub struct AudioSink {
    source: Option<Box<dyn AudioSource>>,
    sample_rate: u32,
    wav: Option<WavWriter>,
    frame_accum: f64,
    frames_pulled: u64,
}

impl AudioSink {
    /// Creates a sink that discards pulled samples (or writes silence if `source` is `None`).
    pub fn discard(source: Option<Box<dyn AudioSource>>) -> AudioSink {
        let sample_rate = source.as_ref().map_or(DEFAULT_SAMPLE_RATE, |s| s.sample_rate().max(1));
        AudioSink { source, sample_rate, wav: None, frame_accum: 0.0, frames_pulled: 0 }
    }

    /// Creates a sink that writes pulled 16-bit interleaved stereo samples to `path`.
    pub fn wav(path: &Path, source: Option<Box<dyn AudioSource>>) -> std::io::Result<AudioSink> {
        let sample_rate = source.as_ref().map_or(DEFAULT_SAMPLE_RATE, |s| s.sample_rate().max(1));
        let wav = WavWriter::create(path, sample_rate)?;
        Ok(AudioSink { source, sample_rate, wav: Some(wav), frame_accum: 0.0, frames_pulled: 0 })
    }

    /// Creates a sink from an [`AudioOutput`] configuration.
    pub fn from_output(output: &AudioOutput, source: Option<Box<dyn AudioSource>>) -> std::io::Result<AudioSink> {
        match output {
            AudioOutput::Discard => Ok(AudioSink::discard(source)),
            AudioOutput::Wav(path) => AudioSink::wav(path, source),
        }
    }

    /// Sample rate in Hz used by this sink.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Total stereo sample frames pulled so far.
    pub fn frames_pulled(&self) -> u64 {
        self.frames_pulled
    }

    /// Pulls `out.len()` interleaved stereo `i16` samples from the source (or silence).
    pub fn pull_i16(&mut self, out: &mut [i16]) {
        if let Some(src) = self.source.as_mut() {
            src.mix_i16(out);
        } else {
            out.fill(0);
        }
        self.frames_pulled += (out.len() / 2) as u64;
        if let Some(wav) = self.wav.as_mut() {
            let _ = wav.write_i16(out);
        }
    }

    /// Pulls `out.len()` interleaved stereo `f32` samples from the source (or silence).
    pub fn pull_f32(&mut self, out: &mut [f32]) {
        if let Some(src) = self.source.as_mut() {
            src.mix_f32(out);
        } else {
            out.fill(0.0);
        }
        self.frames_pulled += (out.len() / 2) as u64;
        if let Some(wav) = self.wav.as_mut() {
            let _ = wav.write_f32(out);
        }
    }

    /// Advances audio by `secs` seconds, pulling the corresponding number of stereo frames (with
    /// fractional carryover so non-integer tick rates stay drift-free).
    pub fn step_secs(&mut self, secs: f64) {
        self.frame_accum += secs * self.sample_rate as f64;
        let frames = (self.frame_accum + 1e-9).floor() as usize;
        if frames == 0 {
            return;
        }
        self.frame_accum = (self.frame_accum - frames as f64).max(0.0);
        let mut buf = vec![0i16; frames * 2];
        self.pull_i16(&mut buf);
    }

    /// Advances audio by `dt`, pulling the corresponding number of stereo frames.
    pub fn step_duration(&mut self, dt: Duration) {
        self.step_secs(dt.as_secs_f64());
    }

    /// Flushes and finalizes any open WAV header.
    pub fn finish(&mut self) -> std::io::Result<()> {
        if let Some(mut wav) = self.wav.take() {
            wav.finish()?;
        }
        Ok(())
    }
}

/// The default output device playing an [`AudioSource`]. The device runs at its own sample
/// rate; the source's output is resampled to it by linear interpolation. Dropping the device
/// stops playback.
///
/// Opening is best-effort: [`AudioDevice::open`] returns `None` when there is no device or it
/// cannot be opened, and the caller continues silently.
pub struct AudioDevice {
    /// cpal stops the stream when it is dropped; the field only keeps it alive.
    _stream: cpal::Stream,
    rate: u32,
}

impl AudioDevice {
    /// Opens the default output device and starts playing `source` through it.
    pub fn open(source: Box<dyn AudioSource>) -> Option<AudioDevice> {
        let src_rate = source.sample_rate().max(1);
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let config = device.default_output_config().ok()?;
        let stream = open_stream(&device, &config, src_rate, source)?;
        stream.play().ok()?;
        Some(AudioDevice { _stream: stream, rate: config.sample_rate() })
    }

    /// The device's sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }
}

/// Builds the stream in the device's format; a format we do not convert (24-bit and friends)
/// falls back to a supported `f32`/`i16` configuration.
fn open_stream(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    src_rate: u32,
    source: Box<dyn AudioSource>,
) -> Option<cpal::Stream> {
    let cfg: cpal::StreamConfig = (*config).into();
    match config.sample_format() {
        cpal::SampleFormat::F32 => build_stream::<f32>(device, &cfg, src_rate, source),
        cpal::SampleFormat::I16 => build_stream::<i16>(device, &cfg, src_rate, source),
        cpal::SampleFormat::U16 => build_stream::<u16>(device, &cfg, src_rate, source),
        cpal::SampleFormat::I8 => build_stream::<i8>(device, &cfg, src_rate, source),
        cpal::SampleFormat::U8 => build_stream::<u8>(device, &cfg, src_rate, source),
        cpal::SampleFormat::I32 => build_stream::<i32>(device, &cfg, src_rate, source),
        cpal::SampleFormat::U32 => build_stream::<u32>(device, &cfg, src_rate, source),
        cpal::SampleFormat::F64 => build_stream::<f64>(device, &cfg, src_rate, source),
        _ => {
            let fallback = device
                .supported_output_configs()
                .ok()?
                .find(|r| matches!(r.sample_format(), cpal::SampleFormat::F32 | cpal::SampleFormat::I16))?;
            let cfg: cpal::StreamConfig = fallback.with_max_sample_rate().into();
            if fallback.sample_format() == cpal::SampleFormat::F32 {
                build_stream::<f32>(device, &cfg, src_rate, source)
            } else {
                build_stream::<i16>(device, &cfg, src_rate, source)
            }
        }
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    src_rate: u32,
    mut source: Box<dyn AudioSource>,
) -> Option<cpal::Stream>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let mut state = StreamState::new(src_rate, config.sample_rate, config.channels as usize);
    device
        .build_output_stream::<T, _, _>(
            *config,
            move |data: &mut [T], _| state.fill(&mut *source, data),
            |err| eprintln!("audio: {err}"),
            None,
        )
        .map_err(|e| eprintln!("audio: cannot open the stream: {e}"))
        .ok()
}

/// Per-stream state: the resampler plus the scratch for channel and format mapping.
struct StreamState {
    resampler: Resampler,
    channels: usize,
    stereo: Vec<i16>,
}

impl StreamState {
    fn new(src_rate: u32, dst_rate: u32, channels: usize) -> StreamState {
        StreamState { resampler: Resampler::new(src_rate, dst_rate), channels: channels.max(1), stereo: Vec::new() }
    }

    /// Fills the device buffer: stereo frames resampled to the device rate, then mapped to the
    /// device's channel count (mono gets the average, extra channels get silence) and sample type.
    fn fill<T: cpal::Sample + cpal::FromSample<f32>>(&mut self, source: &mut dyn AudioSource, data: &mut [T]) {
        let frames = data.len() / self.channels;
        self.stereo.clear();
        self.stereo.resize(frames * 2, 0);
        self.resampler.resample(source, &mut self.stereo);
        for (i, frame) in self.stereo.as_chunks::<2>().0.iter().enumerate() {
            let (l, r) = (frame[0], frame[1]);
            let mid = ((l as i32 + r as i32) / 2) as i16;
            for c in 0..self.channels {
                let v = match c {
                    0 if self.channels == 1 => mid,
                    0 => l,
                    1 => r,
                    _ => 0,
                };
                data[i * self.channels + c] = T::from_sample(v as f32 / 32768.0);
            }
        }
    }
}

/// Linear resampler between two interleaved-stereo `i16` rates. The output position is tracked
/// exactly, in `1/dst_rate` fractions of a source frame, so it cannot drift.
struct Resampler {
    src: u64,
    dst: u64,
    /// Output-frame position in source frames, scaled by `dst`.
    pos: u64,
    /// Source index of `buf[0]`; the buffer keeps one frame of history for interpolation.
    base: u64,
    /// Pulled source frames, interleaved stereo, starting at `base`.
    buf: Vec<i16>,
}

impl Resampler {
    fn new(src_rate: u32, dst_rate: u32) -> Resampler {
        Resampler { src: src_rate.max(1) as u64, dst: dst_rate.max(1) as u64, pos: 0, base: 0, buf: Vec::new() }
    }

    /// Fills `out` (interleaved stereo at the destination rate) from `source`.
    fn resample(&mut self, source: &mut dyn AudioSource, out: &mut [i16]) {
        let frames = out.len() / 2;
        if frames == 0 {
            return;
        }
        // Source frames up to `last + 1` feed this buffer; `keep` below leaves one frame of
        // history, so the next buffer's frames are never pulled twice.
        let last = (self.pos + (frames as u64 - 1) * self.src) / self.dst + 1;
        let have = self.base + (self.buf.len() / 2) as u64;
        let missing = (last + 1).saturating_sub(have);
        if missing > 0 {
            let at = self.buf.len();
            self.buf.resize(at + missing as usize * 2, 0);
            source.mix_i16(&mut self.buf[at..]);
        }
        for i in 0..frames {
            let t = self.pos / self.dst;
            let f = (self.pos % self.dst) as f32 / self.dst as f32;
            let (a, b) = (self.frame(t), self.frame(t + 1));
            let mix = |a: i16, b: i16| (a as f32 + (b as i32 - a as i32) as f32 * f).round() as i16;
            out[2 * i] = mix(a[0], b[0]);
            out[2 * i + 1] = mix(a[1], b[1]);
            self.pos += self.src;
        }
        // Keep one frame of history before the next buffer's first frame.
        let keep = (self.pos / self.dst).max(1) - 1;
        let drop = (keep - self.base) as usize;
        if drop > 0 {
            self.buf.drain(..drop * 2);
            self.base = keep;
        }
    }

    fn frame(&self, idx: u64) -> [i16; 2] {
        let at = (idx - self.base) as usize * 2;
        [self.buf[at], self.buf[at + 1]]
    }
}

struct WavWriter {
    file: BufWriter<File>,
    data_bytes: u32,
    finished: bool,
}

impl WavWriter {
    fn create(path: &Path, sample_rate: u32) -> std::io::Result<WavWriter> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = BufWriter::new(File::create(path)?);
        let channels: u16 = 2;
        let bits: u16 = 16;
        let byte_rate = sample_rate * channels as u32 * (bits as u32 / 8);
        let block_align = channels * (bits / 8);
        file.write_all(b"RIFF")?;
        file.write_all(&36u32.to_le_bytes())?;
        file.write_all(b"WAVE")?;
        file.write_all(b"fmt ")?;
        file.write_all(&16u32.to_le_bytes())?;
        file.write_all(&1u16.to_le_bytes())?; // PCM
        file.write_all(&channels.to_le_bytes())?;
        file.write_all(&sample_rate.to_le_bytes())?;
        file.write_all(&byte_rate.to_le_bytes())?;
        file.write_all(&block_align.to_le_bytes())?;
        file.write_all(&bits.to_le_bytes())?;
        file.write_all(b"data")?;
        file.write_all(&0u32.to_le_bytes())?;
        Ok(WavWriter { file, data_bytes: 0, finished: false })
    }

    fn write_i16(&mut self, samples: &[i16]) -> std::io::Result<()> {
        for &s in samples {
            self.file.write_all(&s.to_le_bytes())?;
            self.data_bytes = self.data_bytes.saturating_add(2);
        }
        Ok(())
    }

    fn write_f32(&mut self, samples: &[f32]) -> std::io::Result<()> {
        for &s in samples {
            let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            self.file.write_all(&v.to_le_bytes())?;
            self.data_bytes = self.data_bytes.saturating_add(2);
        }
        Ok(())
    }

    fn finish(&mut self) -> std::io::Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        self.file.flush()?;
        let inner = self.file.get_mut();
        inner.seek(SeekFrom::Start(4))?;
        inner.write_all(&self.data_bytes.saturating_add(36).to_le_bytes())?;
        inner.seek(SeekFrom::Start(40))?;
        inner.write_all(&self.data_bytes.to_le_bytes())?;
        inner.flush()
    }
}

impl Drop for WavWriter {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sink_pulls_i16_and_f32_and_writes_valid_wav() {
        let dir = std::env::temp_dir().join(format!("rl-platform-wav-{}", std::process::id()));
        let wav_path = dir.join("out.wav");
        let src = AudioFn::new(44_100, |out| {
            for (i, s) in out.iter_mut().enumerate() {
                *s = if i % 2 == 0 { 16384 } else { -16384 };
            }
        });
        let mut sink = AudioSink::wav(&wav_path, Some(Box::new(src))).unwrap();
        let mut buf_i16 = [0i16; 4];
        sink.pull_i16(&mut buf_i16);
        assert_eq!(buf_i16, [16384, -16384, 16384, -16384]);

        let mut buf_f32 = [0.0f32; 4];
        sink.pull_f32(&mut buf_f32);
        assert!((buf_f32[0] - 0.5).abs() < 0.001);
        assert!((buf_f32[1] + 0.5).abs() < 0.001);
        assert_eq!(sink.frames_pulled(), 4);
        sink.finish().unwrap();

        let bytes = std::fs::read(&wav_path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 44_100);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 16);
        assert_eq!(bytes.len(), 44 + 16);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn empty_source_produces_silence_and_step_duration_keeps_rate() {
        let mut sink = AudioSink::discard(None);
        let mut buf = [99i16; 4];
        sink.pull_i16(&mut buf);
        assert_eq!(buf, [0; 4]);
        let mut fbuf = [1.0f32; 4];
        sink.pull_f32(&mut fbuf);
        assert_eq!(fbuf, [0.0; 4]);
        sink.step_secs(1.0 / 30.0);
        assert_eq!(sink.frames_pulled(), 4 + 1470);
        sink.step_duration(Duration::from_millis(100));
        assert_eq!(sink.frames_pulled(), 4 + 1470 + 4410);
    }

    /// A source that cycles through a fixed interleaved-stereo sequence.
    fn seq_source(seq: &[i16], rate: u32) -> AudioFn<impl FnMut(&mut [i16]) + Send> {
        let seq = seq.to_vec();
        let mut at = 0usize;
        AudioFn::new(rate, move |out| {
            for s in out.iter_mut() {
                *s = seq[at];
                at = (at + 1) % seq.len();
            }
        })
    }

    #[test]
    fn equal_rates_pass_the_source_through_exactly() {
        let mut r = Resampler::new(44_100, 44_100);
        let mut src = seq_source(&[100, -100, 200, -200, 300, -300], 44_100);
        let mut out = [0i16; 2 * 101];
        r.resample(&mut src, &mut out);
        assert_eq!(out[..6], [100, -100, 200, -200, 300, -300]);
        // Continue in odd chunk sizes: the history logic must not drop or repeat a frame.
        let mut rest = Vec::new();
        for len in [1, 3, 2, 7, 5] {
            let mut chunk = [0i16; 2 * 7];
            let chunk = &mut chunk[..2 * len];
            r.resample(&mut src, chunk);
            rest.extend_from_slice(chunk);
        }
        // The first call took 101 frames, so the rest starts at frame 101 (phase 101 % 3 = 2).
        let pairs = [[100i16, -100], [200, -200], [300, -300]];
        let want: Vec<i16> = (0..36).map(|i| pairs[(101 + i / 2) % 3][i % 2]).collect();
        assert_eq!(rest, want);
    }

    #[test]
    fn upsampling_interpolates_and_downsampling_decimates() {
        // 44.1k -> 88.2k: positions 0, 0.5, 1.0, 1.5 over frames [0, 1000] give 0, 500, 1000, 500.
        let mut r = Resampler::new(44_100, 88_200);
        let mut src = seq_source(&[0, 0, 1000, 1000], 44_100);
        let mut out = [0i16; 8];
        r.resample(&mut src, &mut out);
        assert_eq!(out, [0, 0, 500, 500, 1000, 1000, 500, 500]);

        // 88.2k -> 44.1k: every second source frame, exactly, no drift.
        let mut r = Resampler::new(88_200, 44_100);
        let mut src = seq_source(&[0, 0, 100, 100, 200, 200, 300, 300], 88_200);
        let mut out = [0i16; 2 * 50];
        r.resample(&mut src, &mut out);
        // Source frames 0, 100, 200, 300 repeat; every second one is kept: 0, 200, 0, 200, ...
        let want: Vec<i16> = (0..100).map(|i| [0, 200][(i / 2) % 2]).collect();
        assert_eq!(out.to_vec(), want);
    }

    #[test]
    fn odd_chunk_boundaries_match_one_shot_resampling() {
        let run = |chunks: &[usize]| -> Vec<i16> {
            let mut r = Resampler::new(22_050, 48_000);
            let mut src = seq_source(&[1234, -567, 890, -12, 3456, -789], 22_050);
            let mut all = Vec::new();
            for &n in chunks {
                let mut chunk = vec![0i16; 2 * n];
                r.resample(&mut src, &mut chunk);
                all.extend_from_slice(&chunk);
            }
            all
        };
        let one_shot = run(&[97]);
        let chunked = run(&[7, 11, 3, 23, 5, 1, 47]);
        assert_eq!(one_shot, chunked);
    }

    #[test]
    fn stream_state_maps_stereo_to_the_device_layout() {
        // Stereo i16 device at the source's rate: identity.
        let mut state = StreamState::new(44_100, 44_100, 2);
        let mut src = seq_source(&[16384, -16384, 8192, -8192], 44_100);
        let mut data = [0i16; 8];
        state.fill(&mut src, &mut data);
        assert_eq!(data, [16384, -16384, 8192, -8192, 16384, -16384, 8192, -8192]);

        // Mono f32 device: the average of both sides, as f32.
        let mut state = StreamState::new(44_100, 44_100, 1);
        let mut src = seq_source(&[16384, -8192, 16384, -8192], 44_100);
        let mut data = [0f32; 3];
        state.fill(&mut src, &mut data);
        assert_eq!(data, [4096.0 / 32768.0; 3]);

        // 5.1 device: front pair carries the audio, the rest is silent.
        let mut state = StreamState::new(44_100, 44_100, 6);
        let mut src = seq_source(&[100, -100, 200, -200], 44_100);
        let mut data = [7i32; 12];
        state.fill(&mut src, &mut data);
        // Two device frames of six channels each: frame 0 then frame 1.
        assert_eq!(&data[..6], &[100 << 16, -100 << 16, 0, 0, 0, 0]);
        assert_eq!(&data[6..], &[200 << 16, -200 << 16, 0, 0, 0, 0]);
    }

    #[test]
    fn opening_a_device_without_one_is_not_an_error() {
        // Best-effort: with no audio hardware this returns `None`; with a device it opens and
        // plays a moment of silence. Either way it must not panic.
        // no-assert: the result depends on the machine's audio hardware.
        let _ = AudioDevice::open(Box::new(AudioFn::new(44_100, |out| out.fill(0))));
    }
}
