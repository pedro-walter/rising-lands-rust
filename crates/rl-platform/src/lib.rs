//! Window, presentation, input, audio output, fixed-tick timing, and the headless backend.
//!
//! `rl-platform` hides the host backend behind [`App`] and [`run`]:
//! - **Headless** ([`headless::run_headless`]): deterministic tick loop, scripted input (`RL_SCRIPT`),
//!   PNG screenshots (`RL_SHOT`), and discarded or WAV audio (`RL_WAV`).
//! - **Windowed** ([`windowed::run_windowed`]): `winit` window, `wgpu` presentation with a
//!   `softbuffer` fallback (`RL_SCALE`, `RL_RENDER`, `RL_FULLSCREEN`). Audio output through `cpal`
//!   ([`audio::AudioDevice`]).

pub mod audio;
pub mod frame;
mod gpu;
pub mod headless;
pub mod input;
pub mod keymap;
pub mod present;
pub mod window;
pub mod windowed;

pub use audio::{AudioDevice, AudioFn, AudioOutput, AudioSink, AudioSource, DEFAULT_SAMPLE_RATE};
pub use frame::{Frame, RgbFrame, Sprite, write_png_rgb, write_png_rgba};
pub use headless::{HeadlessConfig, HeadlessResult, ScriptAction, ScriptStep, parse_script, run_headless};
pub use input::{Input, InputTracker, Key, KeyEvent, Modifiers, MouseButton, MouseEvent, vk_of};
pub use present::{RenderMode, ScaleMode, WindowConfig, WindowGeometry};
pub use window::{DEFAULT_FPS, TickPacer, Window};
pub use windowed::run_windowed;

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

    /// Asked before each headless tick, and after a custom command: `true` holds the script's
    /// clock for that tick (no step runs, the clock does not advance), so the steps after a wait
    /// (a custom command that starts one) keep their distance from the moment it ended. The
    /// simulation goes on while held. The default never holds.
    fn script_hold(&mut self) -> bool {
        false
    }
}

/// Configuration for [`run_with`].
#[derive(Clone, Debug, Default)]
pub struct RunConfig {
    /// Headless backend settings (used when [`Self::headless`] is `true`).
    pub headless_config: HeadlessConfig,
    /// Forces the headless backend without creating a window or audio device.
    pub headless: bool,
    /// Windowed backend settings (used when [`Self::headless`] is `false`).
    pub window: WindowConfig,
}

impl RunConfig {
    /// Reads backend configuration from the standard `RL_*` environment variables.
    pub fn from_env() -> RunConfig {
        let headless = std::env::var_os("RL_HEADLESS").is_some()
            || std::env::var_os("RL_SCRIPT").is_some()
            || std::env::var_os("RL_SHOT").is_some()
            || std::env::var_os("RL_WAV").is_some();
        RunConfig { headless_config: HeadlessConfig::from_env(), headless, window: WindowConfig::from_env() }
    }
}

/// Runs `app` using configuration read from the environment (`RL_HEADLESS`, `RL_SCRIPT`, `RL_SHOT`,
/// `RL_FPS`, `RL_SECS`, `RL_TICKS`, `RL_WAV`).
pub fn run(app: &mut impl App, audio_source: Option<Box<dyn AudioSource>>) -> HeadlessResult {
    run_with(app, RunConfig::from_env(), audio_source)
}

/// Runs `app` with an explicit [`RunConfig`].
///
/// Headless when `config.headless` is set, otherwise windowed (`RL_TICKS` / `RL_SECS` still stop
/// the loop). Exits the process with an error message when no window can be opened; call
/// [`run_windowed`] directly to handle that yourself.
pub fn run_with(app: &mut impl App, config: RunConfig, audio_source: Option<Box<dyn AudioSource>>) -> HeadlessResult {
    if config.headless {
        return run_headless(app, config.headless_config, audio_source);
    }
    let hc = config.headless_config;
    run_windowed(app, config.window, hc.fps, hc.max_ticks, audio_source).unwrap_or_else(|e| {
        eprintln!("error: cannot open a window ({e}); set RL_HEADLESS=1 to run without one");
        std::process::exit(1)
    })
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
        let cfg = RunConfig { headless: true, ..RunConfig::default() };
        let res = run_with(&mut app, cfg, None);
        assert_eq!(res.ticks, 3);
        assert!(app.movie_frame().is_none());
        assert!(app.custom_command("noop", ""));
    }

    /// Runs the named test of this binary in a child process with only these `RL_*` variables: the
    /// environment cannot be changed safely inside the test process.
    fn in_child(test: &str, vars: &[(&str, &str)]) {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", test, "--ignored", "--nocapture"]);
        for (k, _) in std::env::vars_os() {
            if k.to_str().is_some_and(|k| k.starts_with("RL_")) {
                cmd.env_remove(k);
            }
        }
        cmd.envs(vars.iter().copied());
        let out = cmd.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn the_environment_configures_the_run() {
        in_child(
            "tests::child_all_variables",
            &[
                ("RL_HEADLESS", "1"),
                ("RL_FPS", "20"),
                ("RL_TICKS", "7"),
                ("RL_SECS", "100"),
                ("RL_SHOT", "end.png"),
                ("RL_WAV", "a.wav"),
                ("RL_SCRIPT", "1.0:quit"),
                ("RL_REALTIME", "1"),
            ],
        );
        in_child("tests::child_seconds_and_bad_values", &[("RL_FPS", "-3"), ("RL_SECS", "0.11"), ("RL_TICKS", "no")]);
        in_child("tests::child_script_alone_is_headless", &[("RL_SCRIPT", ""), ("RL_SECS", "-1")]);
    }

    #[test]
    #[ignore = "run by the_environment_configures_the_run"]
    fn child_all_variables() {
        let c = RunConfig::from_env();
        assert!(c.headless);
        let h = c.headless_config;
        assert_eq!((h.fps, h.max_ticks, h.pace_realtime), (20.0, Some(7), true));
        assert_eq!(h.final_shot.as_deref(), Some(std::path::Path::new("end.png")));
        assert_eq!(h.audio, AudioOutput::Wav("a.wav".into()));
        assert_eq!(h.script, [ScriptStep { tick: 20, action: ScriptAction::Quit }]);
    }

    #[test]
    #[ignore = "run by the_environment_configures_the_run"]
    fn child_seconds_and_bad_values() {
        let c = RunConfig::from_env();
        assert!(!c.headless);
        let h = c.headless_config;
        // A rate that is not positive is ignored; 0.11 s at 30 fps rounds up to 4 ticks.
        assert_eq!((h.fps, h.max_ticks, h.pace_realtime), (DEFAULT_FPS, Some(4), false));
        assert_eq!((h.final_shot, h.audio, h.script.len()), (None, AudioOutput::Discard, 0));
    }

    #[test]
    #[ignore = "run by the_environment_configures_the_run"]
    fn child_script_alone_is_headless() {
        assert!(RunConfig::from_env().headless);
        assert_eq!(HeadlessConfig::from_env().max_ticks, None);
        assert_eq!(run(&mut CounterApp(0), None).ticks, 3);
    }
}
