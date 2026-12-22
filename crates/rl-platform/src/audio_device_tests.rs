//! [`AudioDevice`] on a custom cpal device, so that no audio hardware is needed.

use super::*;

/// A cpal device without hardware: building a stream runs the data callback once and keeps
/// what it wrote.
#[derive(Clone, Debug)]
struct FakeDevice {
    /// The default output configuration's format and rate, if it has one.
    default: Option<(cpal::SampleFormat, u32)>,
    /// What it lists as supported: format and highest rate.
    supported: Vec<(cpal::SampleFormat, u32)>,
    build_fails: bool,
    play_fails: bool,
    built: std::sync::Arc<std::sync::Mutex<Vec<Built>>>,
}

/// The stream built: format, rate and the first buffer's bytes.
type Built = (cpal::SampleFormat, u32, Vec<u8>);

impl PartialEq for FakeDevice {
    fn eq(&self, _: &FakeDevice) -> bool {
        true
    }
}
impl Eq for FakeDevice {}
impl std::hash::Hash for FakeDevice {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}
impl std::fmt::Display for FakeDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("fake")
    }
}

struct FakeStream {
    play_fails: bool,
}

impl StreamTrait for FakeStream {
    fn play(&self) -> Result<(), cpal::Error> {
        if self.play_fails { Err(cpal::Error::new(cpal::ErrorKind::UnsupportedOperation)) } else { Ok(()) }
    }
    fn pause(&self) -> Result<(), cpal::Error> {
        Ok(())
    }
    fn buffer_size(&self) -> Result<cpal::FrameCount, cpal::Error> {
        Ok(4)
    }
    fn now(&self) -> cpal::StreamInstant {
        cpal::StreamInstant::new(0, 0)
    }
}

fn range(format: cpal::SampleFormat, rate: u32) -> cpal::SupportedStreamConfigRange {
    cpal::SupportedStreamConfigRange::new(2, 8000, rate, cpal::SupportedBufferSize::Unknown, format)
}

impl DeviceTrait for FakeDevice {
    type SupportedInputConfigs = std::iter::Empty<cpal::SupportedStreamConfigRange>;
    type SupportedOutputConfigs = std::vec::IntoIter<cpal::SupportedStreamConfigRange>;
    type Stream = FakeStream;

    fn description(&self) -> Result<cpal::DeviceDescription, cpal::Error> {
        Ok(cpal::DeviceDescriptionBuilder::new("fake").build())
    }
    fn id(&self) -> Result<cpal::DeviceId, cpal::Error> {
        Err(cpal::Error::new(cpal::ErrorKind::UnsupportedOperation))
    }
    fn supported_input_configs(&self) -> Result<Self::SupportedInputConfigs, cpal::Error> {
        Ok(std::iter::empty())
    }
    fn supported_output_configs(&self) -> Result<Self::SupportedOutputConfigs, cpal::Error> {
        Ok(self.supported.iter().map(|&(f, r)| range(f, r)).collect::<Vec<_>>().into_iter())
    }
    fn default_input_config(&self) -> Result<cpal::SupportedStreamConfig, cpal::Error> {
        Err(cpal::Error::new(cpal::ErrorKind::UnsupportedConfig))
    }
    fn default_output_config(&self) -> Result<cpal::SupportedStreamConfig, cpal::Error> {
        let (format, rate) = self.default.ok_or_else(|| cpal::Error::new(cpal::ErrorKind::UnsupportedConfig))?;
        Ok(cpal::SupportedStreamConfig::new(2, rate, cpal::SupportedBufferSize::Unknown, format))
    }
    fn build_input_stream_raw<D, E>(
        &self,
        _: cpal::StreamConfig,
        _: cpal::SampleFormat,
        _: D,
        _: E,
        _: Option<Duration>,
    ) -> Result<FakeStream, cpal::Error>
    where
        D: FnMut(&cpal::Data, &cpal::InputCallbackInfo) + Send + 'static,
        E: FnMut(cpal::Error) + Send + 'static,
    {
        Err(cpal::Error::new(cpal::ErrorKind::UnsupportedOperation))
    }
    fn build_output_stream_raw<D, E>(
        &self,
        config: cpal::StreamConfig,
        format: cpal::SampleFormat,
        mut data: D,
        mut error: E,
        _: Option<Duration>,
    ) -> Result<FakeStream, cpal::Error>
    where
        D: FnMut(&mut cpal::Data, &cpal::OutputCallbackInfo) + Send + 'static,
        E: FnMut(cpal::Error) + Send + 'static,
    {
        if self.build_fails {
            return Err(cpal::Error::new(cpal::ErrorKind::UnsupportedConfig));
        }
        // Two stereo frames, aligned for every sample type.
        let mut buf = [0u64; 4];
        let len = 4;
        // SAFETY: the buffer holds `len` samples of the widest format and outlives the call.
        let mut d = unsafe { cpal::Data::from_parts(buf.as_mut_ptr().cast(), len, format) };
        let at = cpal::StreamInstant::new(0, 0);
        let info = cpal::OutputCallbackInfo::new(cpal::OutputStreamTimestamp { callback: at, playback: at });
        data(&mut d, &info);
        // An error while playing is only reported.
        error(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        let bytes = d.bytes().to_vec();
        self.built.lock().unwrap().push((format, config.sample_rate, bytes));
        Ok(FakeStream { play_fails: self.play_fails })
    }
}

fn fake(format: cpal::SampleFormat) -> FakeDevice {
    FakeDevice {
        default: Some((format, 48_000)),
        supported: Vec::new(),
        build_fails: false,
        play_fails: false,
        built: Default::default(),
    }
}

/// Opens `dev` with a source that is half of full scale everywhere.
fn open_fake(dev: &FakeDevice) -> Option<AudioDevice> {
    let device = cpal::Device::from(cpal::platform::CustomDevice::from_device(dev.clone()));
    AudioDevice::open_on(device, Box::new(AudioFn::new(48_000, |out| out.fill(16_384))))
}

#[test]
fn a_device_gets_the_samples_in_its_own_format() {
    use cpal::SampleFormat as F;
    for (format, half) in [
        (F::F32, 0.5f32.to_ne_bytes().to_vec()),
        (F::I16, 16_384i16.to_ne_bytes().to_vec()),
        (F::U16, 49_152u16.to_ne_bytes().to_vec()),
        (F::I8, 64i8.to_ne_bytes().to_vec()),
        (F::U8, 192u8.to_ne_bytes().to_vec()),
        (F::I32, (1i32 << 30).to_ne_bytes().to_vec()),
        (F::U32, (3u32 << 30).to_ne_bytes().to_vec()),
        (F::F64, 0.5f64.to_ne_bytes().to_vec()),
    ] {
        let dev = fake(format);
        assert_eq!(open_fake(&dev).expect("opens").sample_rate(), 48_000, "{format:?}");
        let built = dev.built.lock().unwrap();
        assert_eq!((built.len(), built[0].0, built[0].1), (1, format, 48_000));
        assert_eq!(&built[0].2[..half.len() * 4], half.repeat(4), "{format:?}");
    }
}

#[test]
fn an_unconvertible_format_falls_back_to_a_supported_one() {
    use cpal::SampleFormat as F;
    for (supported, want) in [
        (vec![(F::I24, 96_000), (F::I16, 44_100)], Some((F::I16, 44_100))),
        (vec![(F::F32, 96_000), (F::I16, 44_100)], Some((F::F32, 96_000))),
        (vec![(F::I24, 96_000)], None),
    ] {
        let mut dev = fake(F::I24);
        dev.supported = supported;
        let opened = open_fake(&dev);
        assert_eq!(opened.is_some(), want.is_some());
        let built = dev.built.lock().unwrap();
        assert_eq!(built.first().map(|b| (b.0, b.1)), want);
    }
}

#[test]
fn a_device_that_cannot_play_is_left_alone() {
    use cpal::SampleFormat as F;
    let no_config = FakeDevice { default: None, ..fake(F::I16) };
    assert!(open_fake(&no_config).is_none());
    let no_stream = FakeDevice { build_fails: true, ..fake(F::I16) };
    assert!(open_fake(&no_stream).is_none());
    assert!(no_stream.built.lock().unwrap().is_empty());
    let no_play = FakeDevice { play_fails: true, ..fake(F::I16) };
    assert!(open_fake(&no_play).is_none());
    assert_eq!(no_play.built.lock().unwrap().len(), 1);
}
