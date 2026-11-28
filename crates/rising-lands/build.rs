//! SDL2 linking fixes (removed with SDL2 in P1-04).
//!
//! * Windows: the statically linked bundled SDL2 reads the registry (`RegOpenKeyExW`, ...), but sdl2-sys
//!   does not ask for `advapi32`.
//! * Linux: the system SDL2 is linked. Without `libsdl2-dev` there is no `libSDL2.so` for the linker, but
//!   the runtime library (`libSDL2-2.0.so.0`) is usually there: link against that.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=advapi32");
    }
    // Build scripts run on the host: a Linux target is only built from a Unix host here.
    #[cfg(unix)]
    link_runtime_sdl2();
}

#[cfg(unix)]
fn link_runtime_sdl2() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for dir in ["/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/usr/lib64", "/usr/lib"] {
        let dir = std::path::Path::new(dir);
        if dir.join("libSDL2.so").exists() {
            return;
        }
        let rt = dir.join("libSDL2-2.0.so.0");
        if rt.exists() {
            let link = out.join("libSDL2.so");
            let _ = std::fs::remove_file(&link);
            if std::os::unix::fs::symlink(&rt, &link).is_ok() {
                println!("cargo:rustc-link-search=native={}", out.display());
            }
            return;
        }
    }
}
