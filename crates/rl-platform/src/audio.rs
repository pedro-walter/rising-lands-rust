//! Audio output abstraction (`AudioSink`) that pulls interleaved stereo `i16`/`f32` samples from
//! a mixer callback, and supports discarding or writing WAV files in headless mode.

use std::{
    fs::File,
    io::{BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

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
}
