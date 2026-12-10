//! Import stub census (`RL_STUBS=out.csv`, P4-01): every call that reached an import stub (a
//! Win32 import or a COM method), by who made it. `rl-tool stubs` rolls the rows up.
//!
//! The caller is read off the return address the stub's hook finds on the stack: an address in
//! the image is guest code (the row keeps it, the tool maps it to a function), the nested-call
//! sentinel is a native port that went through `ctx.call` (a thunk or a vtable slot). A native
//! port that uses the host trait directly never reaches a stub, so it is not counted.

use crate::native::NESTED_RET;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

/// The image of the reference build (`docs/re/EMULATION.md`).
const IMAGE: std::ops::Range<u32> = 0x40_0000..0x60_0000;

/// Who called a stub.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Caller {
    /// Emulated game code, returning to this address.
    Guest(u32),
    /// A native port (`ctx.call`).
    Native,
    /// Anything else (a return address outside the image).
    Other,
}

impl Caller {
    pub fn classify(ret: u32) -> Caller {
        if ret == NESTED_RET {
            Caller::Native
        } else if IMAGE.contains(&ret) {
            Caller::Guest(ret)
        } else {
            Caller::Other
        }
    }
}

/// The API family of an import or COM method: `win32`, `directdraw`, `directsound`,
/// `directplay` or `mci`. `iface` is the COM interface for a method, `None` for an import.
pub fn kind(iface: Option<&str>, name: &str) -> &'static str {
    let by = |s: &str| {
        let s = s.trim_start_matches("com@");
        if s.starts_with("IDirectDraw") || s.starts_with("DirectDraw") {
            Some("directdraw")
        } else if s.starts_with("IDirectSound") || s.starts_with("DirectSound") {
            Some("directsound")
        } else if s.starts_with("IDirectPlay") || s.starts_with("DirectPlay") {
            Some("directplay")
        } else if s.starts_with("mci") {
            Some("mci")
        } else {
            None
        }
    };
    iface.and_then(by).or_else(|| by(name)).unwrap_or("win32")
}

#[derive(Default)]
pub struct Census {
    pub out: PathBuf,
    /// (kind, name, caller) -> calls.
    pub rows: BTreeMap<(&'static str, String, Caller), u64>,
}

impl Census {
    pub fn new(out: PathBuf) -> Census {
        Census { out, rows: BTreeMap::new() }
    }

    pub fn count(&mut self, kind: &'static str, name: &str, ret: u32) {
        *self.rows.entry((kind, name.to_string(), Caller::classify(ret))).or_insert(0) += 1;
    }

    /// `kind,name,caller,ret,count` lines.
    pub fn csv(&self) -> String {
        let mut s = String::from("kind,name,caller,ret,count\n");
        for ((k, n, c), v) in &self.rows {
            let (who, ret) = match c {
                Caller::Guest(r) => ("guest", format!("{r:#x}")),
                Caller::Native => ("native", String::new()),
                Caller::Other => ("other", String::new()),
            };
            s += &format!("{k},{n},{who},{ret},{v}\n");
        }
        s
    }

    pub fn write(&self) -> std::io::Result<()> {
        if let Some(d) = self.out.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d)?;
        }
        std::fs::File::create(&self.out)?.write_all(self.csv().as_bytes())
    }
}

impl Drop for Census {
    fn drop(&mut self) {
        if self.out.as_os_str().is_empty() {
            return;
        }
        if let Err(e) = self.write() {
            eprintln!("RL_STUBS: {}: {e}", self.out.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callers_are_told_apart() {
        assert_eq!(Caller::classify(NESTED_RET), Caller::Native);
        assert_eq!(Caller::classify(0x4408c8), Caller::Guest(0x4408c8));
        assert_eq!(Caller::classify(0x7f00_0010), Caller::Other);
        assert_eq!(Caller::classify(0), Caller::Other);
    }

    #[test]
    fn kinds_follow_the_interface_then_the_name() {
        assert_eq!(kind(None, "CreateFileA"), "win32");
        assert_eq!(kind(None, "DirectDrawCreate"), "directdraw");
        assert_eq!(kind(None, "DirectSoundCreate"), "directsound");
        assert_eq!(kind(None, "mciSendStringA"), "mci");
        assert_eq!(kind(Some("IDirectDrawSurface"), "Blt"), "directdraw");
        assert_eq!(kind(Some("IDirectSoundBuffer"), "Play"), "directsound");
        assert_eq!(kind(Some("IDirectPlay2"), "Send"), "directplay");
        assert_eq!(kind(Some("IUnknown"), "Release"), "win32");
    }

    #[test]
    fn rows_are_counted_and_listed_in_order() {
        let mut c = Census::new(PathBuf::new());
        c.count("win32", "GetTickCount", 0x401234);
        c.count("win32", "GetTickCount", 0x401234);
        c.count("win32", "GetTickCount", NESTED_RET);
        c.count("directdraw", "Blt", 0x402000);
        assert_eq!(
            c.csv(),
            "kind,name,caller,ret,count\n\
             directdraw,Blt,guest,0x402000,1\n\
             win32,GetTickCount,guest,0x401234,2\n\
             win32,GetTickCount,native,,1\n"
        );
    }
}
