//! Window, presentation, input, audio output, fixed-tick timing, and the headless backend.
//!
//! `rl-platform` hides the host backend behind [`App`] and [`run`]:
//! - **Headless** ([`headless::run_headless`]): deterministic tick loop, scripted input (`RL_SCRIPT`),
//!   PNG screenshots (`RL_SHOT`), and discarded or WAV audio (`RL_WAV`).
//! - **Windowed** (added in `P1-02`/`P1-04`): `winit` + `wgpu`/`softbuffer` presentation. Audio
//!   output through `cpal` ([`audio::AudioDevice`]) is available now; the windowed backend
//!   arrives with `P1-02`.

pub mod audio;
pub mod frame;
pub mod headless;
pub mod input;
pub mod window;

pub use audio::{AudioDevice, AudioFn, AudioOutput, AudioSink, AudioSource, DEFAULT_SAMPLE_RATE};
pub use frame::{Frame, RgbFrame, Sprite, write_png_rgb, write_png_rgba};
pub use headless::{HeadlessConfig, HeadlessResult, ScriptAction, ScriptStep, parse_script, run_headless};
pub use input::{Input, InputTracker, Key, KeyEvent, Modifiers, MouseButton, MouseEvent, vk_of};
pub use window::{DEFAULT_FPS, TickPacer, Window};

/// Application callbacks driven by [`run`] and [`run_headless`].
pub trait App {
    /// Advances the application by one fixed-rate tick using `input` and `win`.
    ///
    /// Return `false` (or call [`Window::request_quit`]) to exit the loop.
    fn tick(&mut self, input: &Input, win: &mut Window) -> bool;

    /// Returns the current 8-bit indexed frame to present, if one is ready.
    fn frame(&mut self) -> Option<Frame<'_>>;

    /// Returns an optional 24-bit RGB movie frame when playing full-colour video.
    fn movie_frame(&mut self) -> Option<RgbFrame<'_>> {
        None
    }

    /// Offers a scripted input action (pointer or key) to the application before it reaches the
    /// [`InputTracker`].
    ///
    /// Return `true` if the application delivered it itself, in script order; the default `false` lets
    /// the headless backend fold it into the tick's [`Input`].
    fn script_input(&mut self, _action: &ScriptAction) -> bool {
        false
    }

    /// Called after a headless screenshot of `w x h` pixels was written to `path`.
    fn shot_written(&mut self, path: &std::path::Path, w: u32, h: u32) {
        eprintln!("wrote {} ({w}x{h})", path.display());
    }

    /// Handles an application-specific headless script command (for example `dbg`, `mem`, `bld`, `find`).
    ///
    /// Return `false` to terminate the run immediately.
    fn custom_command(&mut self, _cmd: &str, _arg: &str) -> bool {
        true
    }
}

/// Configuration for [`run_with`].
#[derive(Clone, Debug, Default)]
pub struct RunConfig {
    /// Headless backend settings (used when [`Self::headless`] is `true`).
    pub headless_config: HeadlessConfig,
    /// Forces the headless backend without creating a window or audio device.
    pub headless: bool,
}

impl RunConfig {
    /// Reads backend configuration from the standard `RL_*` environment variables.
    pub fn from_env() -> RunConfig {
        let headless = std::env::var_os("RL_HEADLESS").is_some()
            || std::env::var_os("RL_SCRIPT").is_some()
            || std::env::var_os("RL_SHOT").is_some()
            || std::env::var_os("RL_WAV").is_some();
        RunConfig { headless_config: HeadlessConfig::from_env(), headless }
    }
}

/// Runs `app` using configuration read from the environment (`RL_HEADLESS`, `RL_SCRIPT`, `RL_SHOT`,
/// `RL_FPS`, `RL_SECS`, `RL_TICKS`, `RL_WAV`).
pub fn run(app: &mut impl App, audio_source: Option<Box<dyn AudioSource>>) -> HeadlessResult {
    run_with(app, RunConfig::from_env(), audio_source)
}

/// Runs `app` with an explicit [`RunConfig`].
///
/// Until `P1-02` adds the `winit` + `wgpu` backend, `run_with` uses the headless backend whenever
/// `config.headless` is `true` and panics otherwise.
pub fn run_with(app: &mut impl App, config: RunConfig, audio_source: Option<Box<dyn AudioSource>>) -> HeadlessResult {
    assert!(config.headless, "windowed backend is added in P1-02; set RL_HEADLESS=1");
    run_headless(app, config.headless_config, audio_source)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct CounterApp(u64);

    impl App for CounterApp {
        fn tick(&mut self, _input: &Input, _win: &mut Window) -> bool {
            self.0 += 1;
            self.0 < 3
        }

        fn frame(&mut self) -> Option<Frame<'_>> {
            None
        }
    }

    #[test]
    fn run_with_executes_headless_loop() {
        let mut app = CounterApp(0);
        let cfg = RunConfig { headless: true, headless_config: HeadlessConfig::default() };
        let res = run_with(&mut app, cfg, None);
        assert_eq!(res.ticks, 3);
        assert!(app.movie_frame().is_none());
        assert!(app.custom_command("noop", ""));
    }
}
