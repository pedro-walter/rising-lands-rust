//! The SDL playback callback that pulls from the `rl-host` mixer (replaced by cpal in P1-03).

use crate::audio::{OUT_RATE, Shared};

pub struct Output(pub Shared);

impl sdl2::audio::AudioCallback for Output {
    type Channel = i16;

    fn callback(&mut self, out: &mut [i16]) {
        match self.0.lock() {
            Ok(mut m) => {
                m.mix(out);
                if std::env::var("RL_AUDIO_LOG").is_ok_and(|v| v == "2") {
                    let peak = out.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                    let playing = m.voices.values().filter(|v| v.playing).count();
                    eprintln!("audio: peak {peak} voices {playing} cd {}", m.cd.is_some());
                }
            }
            Err(_) => out.fill(0),
        }
    }
}

/// Opens the default playback device. Returns `None` when there is no audio.
pub fn open(sdl: &sdl2::Sdl, mixer: Shared) -> Option<sdl2::audio::AudioDevice<Output>> {
    let audio = sdl.audio().map_err(|e| eprintln!("audio init: {e}")).ok()?;
    let spec = sdl2::audio::AudioSpecDesired { freq: Some(OUT_RATE as i32), channels: Some(2), samples: Some(1024) };
    let dev = audio.open_playback(None, &spec, |_| Output(mixer)).map_err(|e| eprintln!("audio open: {e}")).ok()?;
    dev.resume();
    Some(dev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdl2::audio::AudioCallback;

    #[test]
    fn the_callback_mixes_and_a_poisoned_mixer_plays_silence() {
        let mixer: Shared = Default::default();
        mixer.lock().unwrap().cd = Some(crate::audio::Cd { data: std::sync::Arc::new(vec![0, 0x40, 0, 0x40]), pos: 0 });
        let mut out = Output(mixer.clone());
        let mut buf = [7i16; 4];
        out.callback(&mut buf);
        assert_eq!(buf, [16383, 16383, 0, 0]);
        let m = mixer.clone();
        let _ = std::thread::spawn(move || {
            let _guard = m.lock().unwrap();
            panic!("poison the mixer");
        })
        .join();
        let mut buf = [7i16; 4];
        out.callback(&mut buf);
        assert_eq!(buf, [0; 4]);
    }
}
