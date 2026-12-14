//! Runs the `rising-lands` binary without the game files: argument handling and error reporting.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let root = std::env::temp_dir().join(format!("rl-cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("install")).unwrap();
        std::fs::create_dir_all(root.join("user")).unwrap();
        Sandbox { root }
    }

    fn with_exe(self, bytes: &[u8]) -> Sandbox {
        std::fs::write(self.root.join("install/RISING.EXE"), bytes).unwrap();
        self
    }

    fn path(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }

    /// Runs rising-lands headless with the sandbox as game dir, disc and user dir.
    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rising-lands"));
        c.args(args)
            .arg(self.path("install"))
            .arg(&self.root)
            .env("RL_USERDIR", self.path("user"))
            .env("RL_HEADLESS", "1")
            .env_remove("RL_SCRIPT")
            .env_remove("RL_SECS")
            .env_remove("RL_SHOT")
            .env_remove("RL_TICKS")
            .env_remove("RL_WAV");
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn missing_game_files_print_usage_and_exit_2() {
    let s = Sandbox::new("usage");
    let o = s.run(&[], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("Cannot find RISING.EXE"), "{}", stderr(&o));
}

#[test]
fn an_invalid_executable_is_reported_as_an_error() {
    let s = Sandbox::new("bad").with_exe(b"not a PE file");
    let o = s.run(&[], &[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("error:"), "{}", stderr(&o));
}

#[test]
fn avi_dump_mode_writes_nothing_for_an_empty_movie() {
    let s = Sandbox::new("avi");
    let avi = s.path("m.avi");
    std::fs::write(&avi, b"RIFF\0\0\0\0AVI ").unwrap();
    let out = s.path("f");
    let o = Command::new(env!("CARGO_BIN_EXE_rising-lands"))
        .args(["--avi", avi.to_str().unwrap(), out.to_str().unwrap(), "0", "1"])
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(stderr(&o).contains("0 frames"), "{}", stderr(&o));
    assert!(!Path::new(&format!("{}0000.png", out.display())).exists());
}
