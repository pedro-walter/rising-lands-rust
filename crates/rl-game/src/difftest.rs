//! Difftest: replays a recorded call of a guest function ([`Fixture`]) through its port and
//! compares what the port did with what the original did.
//!
//! A fixture was captured from the original in the emulator (git tag `emu-final`): the registers at entry and
//! at return, every byte the call read before writing it (the *read set*, with its values), every
//! byte it wrote (the *write set*, with final values) and the host calls made meanwhile. [`run`]
//! builds memory holding only the read set, runs the port's wrapper with the entry registers,
//! does the return as the hook would, and reports ([`Report`]):
//!
//! * a read of a byte the original did not read before writing it (behaviour diverged, or the
//!   port reads something it does not need);
//! * a missing, extra or different write; bytes on the stack below the ESP at return are the
//!   callee's residue (saved registers, locals) and are not compared (`docs/HYBRID.md` §4);
//! * a wrong use of state that structs own: they are filled from the read set, and what the port changed in
//!   them counts as writes ([`moved`]; `docs/BRIDGE.md`);
//! * a register difference: EAX-EBP, ESP, EFLAGS and EIP (the return address), unless the
//!   register is listed in [`Options::clobber_ok`];
//! * an x87 difference (fixtures from version 2 on): control word, status word (TOP and condition
//!   codes included), which registers are empty, and the value of every register the original left
//!   valid. Empty registers keep stale values (a pop does not clear them) and are not compared, as
//!   stack bytes below ESP are not.
//!
//! Ports run with the `original` rules profile. Ports they call run natively; a call into
//! guest code cannot run here and is reported. The heap and the INI cache start empty. The
//! [`rl_host::win32::Win32`] imports and the [`rl_host::ddraw::DirectDraw`] and
//! [`rl_host::dsound::DirectSound`] methods answer from the original's recorded host calls
//! ([`Recorded`]): each call takes the next recorded call of that import, its scalar arguments
//! must match, and its EAX is the answer (`GetCurrentDirectoryA` answers `C:\RISING`, and the
//! recorded length must match); what an import wrote (its buffer, a count) comes from the
//! recorded call. An import with no recorded call left, or different arguments, is
//! reported. The recorded calls are listed in the report when the port uses [`Ctx::host`].
//!
//! The file format ([`Fixture::to_bytes`]) is little-endian: `RLFX`, version, address, call
//! index, the 9 entry registers ([`Regs`] order), the 9 return registers and EIP, then (version 2)
//! a byte saying whether the x87 state follows and, if so, the entry and the exit state (control
//! word, status word, empty mask, the 8 physical registers as 10 bytes each), then the read set
//! and the write set as runs (`addr, len, bytes`), then the host calls (name, first arguments,
//! EAX and, from version 3, what the import wrote to memory as runs). Version 1 and 2 files are
//! still read.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::bridge::{Ref, State};
use crate::port::{self, Backend, Ctx, F80, Fpu, Mem, Port, Regs};
use bytemap::ByteMap;
use moved::{FILLS, Moved};

mod bytemap;
mod moved;
#[cfg(test)]
mod moved_tests;
use crate::rules::Rules;
use rl_host::ddraw::{DDRAW, PALETTE, SURFACE};
use rl_host::dplay::DPLAY;
use rl_host::dsound::{DSBUFFER, DSOUND};

const MAGIC: &[u8; 4] = b"RLFX";
const VERSION: u32 = 3;

/// Host errors (or failed guest calls) after which a run stops: the port has left the original's path (a guest call it
/// could not make, a recorded call it did not make) and may loop on imports that keep failing,
/// e.g. a file read that never reaches its end. Enough to show what went wrong.
pub const MAX_HOST_ERRORS: usize = 64;

/// Bytes read outside the read set after which a run stops, repeated ones counted: such a call fails anyway, and
/// a port that looks in unknown memory for an end that never comes would use up the machine's (P6-61).
pub const MAX_STRAY_READS: u32 = 0x1_0000;

/// The unwind payload that stops a run which hit [`MAX_HOST_ERRORS`] or [`MAX_STRAY_READS`]; [`run`] catches it.
struct Runaway;

/// Stops the run (see [`MAX_HOST_ERRORS`]) once `errors` holds that many.
fn stop_if_runaway(errors: &mut Vec<String>) {
    if errors.len() >= MAX_HOST_ERRORS {
        stop_run(errors, &format!("{MAX_HOST_ERRORS} host errors"));
    }
}

/// Stops the run with a last host error that says why.
fn stop_run(errors: &mut Vec<String>, what: &str) -> ! {
    errors.push(format!("stopped after {what}: the port no longer follows the original"));
    // `resume_unwind` skips the panic hook: no message on stderr.
    std::panic::resume_unwind(Box::new(Runaway))
}

/// A host (import) call made during a recorded call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostCall {
    pub name: String,
    /// The first stack arguments.
    pub args: Vec<u32>,
    /// EAX on return, when the call returned synchronously.
    pub eax: Option<u32>,
    /// What the import wrote to guest memory, as `(addr, bytes)` in order (version 3 on).
    pub wrote: Vec<(u32, Vec<u8>)>,
    /// The bytes it was given to write to a file or the console. Not in fixture files.
    pub sent: Vec<u8>,
}

/// What the name of a guest callback an import makes starts with, its address following: recorded
/// as host calls after the import's.
pub const CALLBACK: &str = "callback@";

/// One recorded call of the guest function at `addr`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fixture {
    pub addr: u32,
    /// Which call of the function in the session this was (0-based).
    pub call: u64,
    pub entry: Regs,
    pub exit: Regs,
    pub exit_eip: u32,
    /// The x87 state at entry and at return (not in version 1 fixtures).
    pub fpu: Option<[Fpu; 2]>,
    /// Bytes read before being written, with their values at entry: `(addr, bytes)` runs.
    pub reads: Vec<(u32, Vec<u8>)>,
    /// Bytes written, with their values at return.
    pub writes: Vec<(u32, Vec<u8>)>,
    pub host: Vec<HostCall>,
}

/// Groups `(addr, byte)` pairs, in address order, into runs of consecutive addresses.
pub fn runs(bytes: impl IntoIterator<Item = (u32, u8)>) -> Vec<(u32, Vec<u8>)> {
    let mut out: Vec<(u32, Vec<u8>)> = Vec::new();
    for (a, b) in bytes {
        match out.last_mut() {
            Some((s, v)) if s.wrapping_add(v.len() as u32) == a => v.push(b),
            _ => out.push((a, vec![b])),
        }
    }
    out
}

fn regs_array(r: &Regs) -> [u32; 9] {
    [r.eax, r.ebx, r.ecx, r.edx, r.esi, r.edi, r.ebp, r.esp, r.eflags]
}

fn regs_from(v: [u32; 9]) -> Regs {
    Regs { eax: v[0], ebx: v[1], ecx: v[2], edx: v[3], esi: v[4], edi: v[5], ebp: v[6], esp: v[7], eflags: v[8] }
}

const REG_NAMES: [&str; 9] = ["eax", "ebx", "ecx", "edx", "esi", "edi", "ebp", "esp", "eflags"];

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let s = self.b.get(self.at..self.at + n).ok_or("truncated fixture")?;
        self.at += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn regs(&mut self) -> Result<Regs, String> {
        let mut v = [0; 9];
        for x in &mut v {
            *x = self.u32()?;
        }
        Ok(regs_from(v))
    }
    fn fpu(&mut self) -> Result<Fpu, String> {
        let mut f = Fpu { cw: self.u16()?, sw: self.u16()?, empty: self.u8()?, ..Fpu::default() };
        for r in &mut f.regs {
            *r = F80::from_le_bytes(self.take(10)?.try_into().unwrap());
        }
        Ok(f)
    }
    fn runs(&mut self) -> Result<Vec<(u32, Vec<u8>)>, String> {
        let n = self.u32()?;
        let mut out = Vec::new();
        for _ in 0..n {
            let a = self.u32()?;
            let len = self.u32()? as usize;
            out.push((a, self.take(len)?.to_vec()));
        }
        Ok(out)
    }
}

impl Fixture {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend(MAGIC);
        o.extend(VERSION.to_le_bytes());
        o.extend(self.addr.to_le_bytes());
        o.extend(self.call.to_le_bytes());
        for v in regs_array(&self.entry).into_iter().chain(regs_array(&self.exit)).chain([self.exit_eip]) {
            o.extend(v.to_le_bytes());
        }
        o.push(self.fpu.is_some() as u8);
        for f in self.fpu.iter().flatten() {
            o.extend(f.cw.to_le_bytes());
            o.extend(f.sw.to_le_bytes());
            o.push(f.empty);
            for r in &f.regs {
                o.extend(r.to_le_bytes());
            }
        }
        for set in [&self.reads, &self.writes] {
            o.extend((set.len() as u32).to_le_bytes());
            for (a, v) in set {
                o.extend(a.to_le_bytes());
                o.extend((v.len() as u32).to_le_bytes());
                o.extend(v);
            }
        }
        o.extend((self.host.len() as u32).to_le_bytes());
        for h in &self.host {
            o.extend((h.name.len() as u16).to_le_bytes());
            o.extend(h.name.as_bytes());
            o.push(h.args.len() as u8);
            for a in &h.args {
                o.extend(a.to_le_bytes());
            }
            o.push(h.eax.is_some() as u8);
            o.extend(h.eax.unwrap_or(0).to_le_bytes());
            o.extend((h.wrote.len() as u32).to_le_bytes());
            for (a, v) in &h.wrote {
                o.extend(a.to_le_bytes());
                o.extend((v.len() as u32).to_le_bytes());
                o.extend(v);
            }
        }
        o
    }

    pub fn from_bytes(b: &[u8]) -> Result<Fixture, String> {
        let mut r = Reader { b, at: 0 };
        if r.take(4)? != MAGIC {
            return Err("not a fixture (magic)".into());
        }
        let v = r.u32()?;
        if !(1..=VERSION).contains(&v) {
            return Err(format!("fixture version {v}, expected 1 to {VERSION}"));
        }
        let mut f = Fixture { addr: r.u32()?, call: r.u64()?, ..Fixture::default() };
        f.entry = r.regs()?;
        f.exit = r.regs()?;
        f.exit_eip = r.u32()?;
        if v >= 2 && r.u8()? != 0 {
            f.fpu = Some([r.fpu()?, r.fpu()?]);
        }
        f.reads = r.runs()?;
        f.writes = r.runs()?;
        for _ in 0..r.u32()? {
            let n = r.u16()? as usize;
            let name = String::from_utf8_lossy(r.take(n)?).into_owned();
            let mut args = Vec::new();
            for _ in 0..r.u8()? {
                args.push(r.u32()?);
            }
            let has = r.u8()? != 0;
            let eax = r.u32()?;
            let wrote = if v >= 3 { r.runs()? } else { Vec::new() };
            f.host.push(HostCall { name, args, eax: has.then_some(eax), wrote, sent: Vec::new() });
        }
        if r.at != b.len() {
            return Err("trailing bytes after the fixture".into());
        }
        Ok(f)
    }
}

/// Difftest settings.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Registers (`"edx"`, `"eflags"`, ...) a port may leave different from the original:
    /// clobbers that `docs/HYBRID.md` §3 shows dead in every caller.
    pub clobber_ok: Vec<String>,
    /// A host call of the original's that the port does not make is a failure.
    pub all_host_calls: bool,
}

/// What a difftest found for one fixture. Empty lists mean it passed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub addr: u32,
    pub call: u64,
    /// Bytes the port read that the original did not read before writing (address runs).
    pub stray_reads: Vec<(u32, u32)>,
    /// `(addr, want, got)` runs where final memory differs; `got` is `None` for bytes the port
    /// did not write.
    pub writes: Vec<(u32, Vec<u8>, Vec<Option<u8>>)>,
    /// `(register, want, got)`.
    pub regs: Vec<(&'static str, u32, u32)>,
    /// x87 differences: `(what, want, got)` (`cw`, `sw`, `tags`, `st1`, ...).
    pub fpu: Vec<(String, String, String)>,
    /// Guest functions the port tried to call (not possible in a difftest).
    pub guest_calls: Vec<u32>,
    /// The port used host services; the original's host calls, for reference.
    pub host_used: bool,
    pub host: Vec<HostCall>,
    /// Imports the port made that the original's recorded calls do not answer.
    pub host_errors: Vec<String>,
    /// Wrong uses of the state that structs own ([`moved`]).
    pub moved: Vec<String>,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.host_errors.is_empty()
            && self.moved.is_empty()
            && self.stray_reads.is_empty()
            && self.writes.is_empty()
            && self.regs.is_empty()
            && self.fpu.is_empty()
            && self.guest_calls.is_empty()
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = String::new();
        let _ = writeln!(s, "{:#x} call #{}: {}", self.addr, self.call, if self.passed() { "pass" } else { "FAIL" });
        for (a, n) in &self.stray_reads {
            let _ = writeln!(s, "  read outside the read set: {a:#x}..{:#x} ({n} bytes)", a.wrapping_add(*n));
        }
        for (a, want, got) in &self.writes {
            let g: Vec<String> = got.iter().map(|x| x.map_or("--".into(), |b| format!("{b:02x}"))).collect();
            let what = if got.iter().all(Option::is_none) {
                "missing write"
            } else if want.is_empty() {
                "extra write"
            } else {
                "write differs"
            };
            let _ = writeln!(s, "  {what} at {a:#x}..{:#x}", a.wrapping_add(want.len().max(got.len()) as u32));
            if !want.is_empty() {
                let _ = writeln!(s, "    original: {}", hex(want));
            }
            let _ = writeln!(s, "    port:     {}", g.join(" "));
        }
        for (r, want, got) in &self.regs {
            let _ = writeln!(s, "  {r:<6} original {want:#010x}  port {got:#010x}  (xor {:#x})", want ^ got);
        }
        for (r, want, got) in &self.fpu {
            let _ = writeln!(s, "  x87 {r:<4} original {want}  port {got}");
        }
        for a in &self.guest_calls {
            let _ = writeln!(s, "  calls guest code at {a:#x}: cannot run in a difftest (port it first)");
        }
        for e in &self.moved {
            let _ = writeln!(s, "  moved state: {e}");
        }
        for e in &self.host_errors {
            let _ = writeln!(s, "  host call not as recorded: {e}");
        }
        if self.host_used {
            let _ = writeln!(s, "  the port used host services; the original made {} host calls:", self.host.len());
            for h in &self.host {
                let _ = writeln!(
                    s,
                    "    {}({}) -> {:?}",
                    h.name,
                    h.args.iter().map(|a| format!("{a:#x}")).collect::<Vec<_>>().join(", "),
                    h.eax
                );
            }
        }
        f.write_str(s.trim_end())
    }
}

/// Memory holding only the read set; logs every access.
struct Replay {
    initial: ByteMap,
    /// Bytes the port wrote, with their current values.
    written: ByteMap,
    stray: RefCell<BTreeSet<u32>>,
    stray_count: Cell<u32>,
    guest_calls: Vec<u32>,
    host_used: bool,
    fpu: Fpu,
    fpu_set: bool,
    heap: rl_host::heap::Heap,
    host: Vec<HostCall>,
    /// The original's host calls answered so far.
    host_taken: RefCell<Vec<bool>>,
    host_errors: RefCell<Vec<String>>,
    /// The original's write set (values at return).
    last: ByteMap,
    skipped_steps: u32,
    /// What structs own.
    moved: Moved,
}

/// The exe's import thunks (`jmp [iat]`, 6 bytes each): a port calls an import through them.
const IMPORT_THUNKS: std::ops::RangeInclusive<u32> = 0x4937a8..=0x493a30;
/// The hybrid's stubs: COM methods are recorded as `com@<stub address>`.
const STUB_BASE: u32 = 0x7f00_0000;

impl Replay {
    /// The recorded host call that answers a port's call of `addr`: the next one not answered
    /// yet, if it is the COM method stub `addr` or (for an import thunk) an import.
    fn recorded_host_call(&self, addr: u32) -> Option<usize> {
        let thunk = IMPORT_THUNKS.contains(&addr) && (addr - IMPORT_THUNKS.start()).is_multiple_of(6);
        if !thunk && addr < STUB_BASE {
            return None;
        }
        let i =
            (0..self.host.len()).find(|&i| !self.host_taken.borrow()[i] && !self.host[i].name.starts_with(CALLBACK))?;
        let name = &self.host[i].name;
        let ok = if thunk { !name.starts_with("com@") } else { *name == format!("com@{addr:#x}") };
        ok.then_some(i)
    }
}

/// [`rl_host::win32::Win32`], [`rl_host::ddraw::DirectDraw`], [`rl_host::dsound::DirectSound`] and
/// [`rl_host::dplay::DirectPlay`] answered from the original's recorded host calls.
#[derive(Clone, Copy)]
pub struct Recorded<'a> {
    calls: &'a [HostCall],
    taken: &'a RefCell<Vec<bool>>,
    errors: &'a RefCell<Vec<String>>,
    /// The memory the replay holds (the read set and what imports wrote), where the strings an
    /// import wrote are looked up.
    memory: &'a ByteMap,
    /// The original's write set, for what an import wrote to memory its caller had written
    /// before in the same call (the capture records the value at return there, not a read).
    last: &'a ByteMap,
}

impl Recorded<'_> {
    /// The next recorded call of `name` not answered yet: its EAX, after checking the arguments
    /// at the given indices.
    fn answer(&mut self, name: &str, args: &[(usize, u32)]) -> u32 {
        self.answer_call(name, args)
            .map_or(rl_host::win32::INVALID, |i| self.calls[i].eax.unwrap_or(rl_host::win32::INVALID))
    }

    /// As [`Recorded::answer`], but the index of the recorded call (`None`: there is none left).
    fn answer_call(&mut self, name: &str, args: &[(usize, u32)]) -> Option<usize> {
        let mut errors = self.errors.borrow_mut();
        let i = (0..self.calls.len()).find(|&i| !self.taken.borrow()[i] && self.calls[i].name == name);
        let Some(i) = i else {
            errors.push(format!("{name}: the original made no (further) call"));
            stop_if_runaway(&mut errors);
            return None;
        };
        self.taken.borrow_mut()[i] = true;
        let c = &self.calls[i];
        // Only the first arguments are recorded; the others are not checked.
        for &(k, v) in args {
            if let Some(&w) = c.args.get(k)
                && w != v
            {
                errors.push(format!("{name}: argument {k} is {v:#x}, the original passed {w:#x}"));
            }
        }
        stop_if_runaway(&mut errors);
        Some(i)
    }
}

impl Recorded<'_> {
    /// `n` bytes at `addr` as recorded call `i` left them: what it wrote there (version 3
    /// fixtures), else the replay's memory, else the original's write set (zeros where none
    /// holds them).
    fn bytes_at(&self, i: usize, addr: u32, n: u32) -> Vec<u8> {
        (0..n)
            .map(|k| {
                let a = addr.wrapping_add(k);
                let wrote = self.calls[i].wrote.iter().rev().find_map(|(s, v)| {
                    let off = a.wrapping_sub(*s) as usize;
                    v.get(off).copied()
                });
                wrote.or(self.memory.get(&a).copied()).or(self.last.get(&a).copied()).unwrap_or(0)
            })
            .collect()
    }

    /// `GetUserNameA` and `GetComputerNameA`: the recorded result, the name up to its NUL and the
    /// recorded size word.
    fn name_call(&mut self, name: &str) -> (u32, Vec<u8>, u32) {
        let Some(i) = self.answer_call(name, &[]) else { return (rl_host::win32::INVALID, Vec::new(), 0) };
        let args = &self.calls[i].args;
        let (buf, size) = (args.first().copied().unwrap_or(0), args.get(1).copied().unwrap_or(0));
        let mut bytes = self.bytes_at(i, buf, 64);
        if let Some(nul) = bytes.iter().position(|b| *b == 0) {
            bytes.truncate(nul + 1);
        }
        (self.calls[i].eax.unwrap_or(rl_host::win32::INVALID), bytes, self.u32_at(i, size))
    }

    /// The dword recorded call `i` wrote through its argument `k`, if it did.
    fn out(&self, i: usize, k: usize) -> Option<u32> {
        let at = *self.calls[i].args.get(k)?;
        self.calls[i].wrote.iter().any(|w| w.0 == at && w.1.len() == 4).then(|| self.u32_at(i, at))
    }

    /// Compares the bytes the port writes with those of recorded call `i`, if the fixture has them.
    fn check_sent(&self, i: usize, data: &[u8]) {
        let HostCall { name, sent, .. } = &self.calls[i];
        if !sent.is_empty() && sent != data {
            self.errors.borrow_mut().push(format!("{name}: the port writes {data:x?}, the original wrote {sent:x?}"));
        }
    }

    fn u32_at(&self, i: usize, addr: u32) -> u32 {
        let b = self.bytes_at(i, addr, 4);
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }
}

impl rl_host::win32::Win32 for Recorded<'_> {
    fn message_box(&mut self, _text: &str, _caption: &str, style: u32) -> u32 {
        self.answer("MessageBoxA", &[(3, style)])
    }

    fn get_current_directory(&mut self, size: u32) -> (u32, Vec<u8>) {
        let (n, bytes) = rl_host::win32::c_string("C:\\RISING", size as usize);
        let want = self.answer("GetCurrentDirectoryA", &[(0, size)]);
        if want != n {
            self.errors.borrow_mut().push(format!("GetCurrentDirectoryA: the original returned {want}, not {n}"));
        }
        (want, bytes)
    }

    fn set_current_directory(&mut self, _path: &str) -> u32 {
        self.answer("SetCurrentDirectoryA", &[])
    }

    fn create_file(&mut self, _path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> u32 {
        self.answer("CreateFileA", &[(1, access), (2, share), (4, disposition), (5, flags)])
    }

    fn set_file_pointer(&mut self, handle: u32, distance: u32, method: u32) -> u32 {
        self.answer("SetFilePointer", &[(0, handle), (1, distance), (2, 0), (3, method)])
    }

    fn close_handle(&mut self, handle: u32) -> u32 {
        self.answer("CloseHandle", &[(0, handle)])
    }

    fn read_file(&mut self, handle: u32, size: u32) -> (u32, Vec<u8>) {
        let Some(i) = self.answer_call("ReadFile", &[(0, handle), (2, size)]) else { return (0, Vec::new()) };
        let r = self.calls[i].eax.unwrap_or(0);
        if r == 0 {
            return (0, Vec::new());
        }
        // The count and the bytes as the import wrote them (see `bytes_at`).
        let n = self.u32_at(i, self.calls[i].args.get(3).copied().unwrap_or(0)).min(size);
        (r, self.bytes_at(i, self.calls[i].args.get(1).copied().unwrap_or(0), n))
    }

    fn write_file(&mut self, handle: u32, data: &[u8]) -> (u32, u32) {
        let Some(i) = self.answer_call("WriteFile", &[(0, handle), (2, data.len() as u32)]) else { return (0, 0) };
        self.check_sent(i, data);
        (self.calls[i].eax.unwrap_or(0), self.u32_at(i, self.calls[i].args.get(3).copied().unwrap_or(0)))
    }

    fn get_console_mode(&mut self, handle: u32) -> (u32, Option<u32>) {
        let Some(i) = self.answer_call("GetConsoleMode", &[(0, handle)]) else { return (0, None) };
        (self.calls[i].eax.unwrap_or(0), self.out(i, 1))
    }

    fn set_console_mode(&mut self, handle: u32, mode: u32) -> u32 {
        self.answer("SetConsoleMode", &[(0, handle), (1, mode)])
    }

    fn read_console_input(&mut self, handle: u32, n: u32) -> (u32, Vec<u8>, Option<u32>) {
        let Some(i) = self.answer_call("ReadConsoleInputA", &[(0, handle), (2, n)]) else {
            return (0, Vec::new(), None);
        };
        let record = self.calls[i].wrote.iter().find(|w| Some(&w.0) == self.calls[i].args.get(1));
        (self.calls[i].eax.unwrap_or(0), record.map_or_else(Vec::new, |w| w.1.clone()), self.out(i, 3))
    }

    fn write_console(&mut self, handle: u32, data: &[u8]) -> (u32, Option<u32>) {
        let Some(i) = self.answer_call("WriteConsoleA", &[(0, handle), (2, data.len() as u32)]) else {
            return (0, None);
        };
        self.check_sent(i, data);
        (self.calls[i].eax.unwrap_or(0), self.out(i, 3))
    }

    fn get_file_type(&mut self, handle: u32) -> u32 {
        self.answer("GetFileType", &[(0, handle)])
    }

    fn get_last_error(&mut self) -> u32 {
        self.answer("GetLastError", &[])
    }

    fn virtual_alloc(&mut self, _heap: &mut rl_host::heap::Heap, size: u32) -> u32 {
        // The original's block address; the replay's own heap is not used.
        self.answer_call("VirtualAlloc", &[(1, size)]).map_or(0, |i| self.calls[i].eax.unwrap_or(0))
    }

    fn get_private_profile_string(
        &mut self,
        _app: &str,
        _key: &str,
        _default: &str,
        size: u32,
        _file: &str,
    ) -> (u32, Vec<u8>) {
        let Some(i) = self.answer_call("GetPrivateProfileStringA", &[(4, size)]) else {
            return (0, vec![0]);
        };
        // What the import wrote (version 3 fixtures); in older ones the bytes the original read
        // afterwards are in the read set, the others are left as zeros.
        let (n, buffer) = (self.calls[i].eax.unwrap_or(0), self.calls[i].args.get(3).copied().unwrap_or(0));
        let mut bytes = self.bytes_at(i, buffer, n);
        bytes.push(0);
        (n, bytes)
    }

    fn fix_profile_value(&mut self, _file: &str, _app: &str, _key: &str) -> Option<Option<String>> {
        // The fixture holds no files: the fix is left out (its writes are the original's then).
        None
    }

    fn get_private_profile_int(&mut self, _app: &str, _key: &str, default: u32, _file: &str) -> u32 {
        self.answer("GetPrivateProfileIntA", &[(2, default)])
    }

    fn set_error_mode(&mut self, mode: u32) -> u32 {
        self.answer("SetErrorMode", &[(0, mode)])
    }

    fn get_drive_type(&mut self, _root: &str) -> u32 {
        self.answer("GetDriveTypeA", &[])
    }

    fn get_volume_information(&mut self, _root: &str) -> Option<rl_host::win32::Volume> {
        let i = self.answer_call("GetVolumeInformationA", &[])?;
        if self.calls[i].eax.unwrap_or(0) == 0 {
            return None;
        }
        // The label as the original's import wrote it (at its second argument, up to the NUL);
        // the serial at its fourth (only four arguments are recorded).
        let args = self.calls[i].args.clone();
        let text = |b: Vec<u8>| -> String { b.into_iter().take_while(|&c| c != 0).map(|c| c as char).collect() };
        let label =
            args.get(1).map_or_else(String::new, |&a| text(self.bytes_at(i, a, args.get(2).copied().unwrap_or(0))));
        let serial = args.get(3).map_or(0, |&a| self.u32_at(i, a));
        // The writes after the serial's: the length, the flags, the file system name.
        let wrote = &self.calls[i].wrote;
        let at = args.get(3).and_then(|&a| wrote.iter().position(|(w, _)| *w == a)).map_or(wrote.len(), |k| k + 1);
        let dword = |k: usize| {
            wrote.get(k).filter(|(_, v)| v.len() == 4).map_or(0, |(_, v)| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
        };
        let (max_component_len, flags) = (dword(at), dword(at + 1));
        let fs_name = wrote.get(at + 2).map_or_else(String::new, |(_, v)| text(v.clone()));
        Some(rl_host::win32::Volume { label, serial, max_component_len, flags, fs_name })
    }

    fn load_library(&mut self, _name: &str) -> u32 {
        self.answer("LoadLibraryA", &[])
    }

    fn get_proc_address(&mut self, module: u32, _name: &str) -> u32 {
        self.answer("GetProcAddress", &[(0, module)])
    }

    fn free_library(&mut self, module: u32) -> u32 {
        self.answer("FreeLibrary", &[(0, module)])
    }

    fn lopen(&mut self, _path: &str, mode: u32) -> u32 {
        self.answer("_lopen", &[(1, mode)])
    }

    fn hread(&mut self, handle: u32, size: u32) -> (u32, Vec<u8>) {
        let Some(i) = self.answer_call("_hread", &[(0, handle), (2, size)]) else {
            return (rl_host::win32::INVALID, Vec::new());
        };
        let r = self.calls[i].eax.unwrap_or(rl_host::win32::INVALID);
        if r == rl_host::win32::INVALID {
            return (r, Vec::new());
        }
        (r, self.bytes_at(i, self.calls[i].args.get(1).copied().unwrap_or(0), r.min(size)))
    }

    fn llseek(&mut self, handle: u32, distance: u32, origin: u32) -> u32 {
        self.answer("_llseek", &[(0, handle), (1, distance), (2, origin)])
    }

    fn lclose(&mut self, handle: u32) -> u32 {
        self.answer("_lclose", &[(0, handle)])
    }

    fn global_alloc(&mut self, _heap: &mut rl_host::heap::Heap, flags: u32, size: u32) -> u32 {
        // The original's block address; the replay's own heap is not used.
        self.answer_call("GlobalAlloc", &[(0, flags), (1, size)]).map_or(0, |i| self.calls[i].eax.unwrap_or(0))
    }

    fn time_get_time(&mut self) -> u32 {
        // The host serves `GetTickCount` and `timeGetTime` alike; take whichever comes next.
        let next = (0..self.calls.len()).find(|&i| {
            !self.taken.borrow()[i] && matches!(self.calls[i].name.as_str(), "GetTickCount" | "timeGetTime")
        });
        let name = next.map_or("timeGetTime", |i| {
            if self.calls[i].name == "GetTickCount" { "GetTickCount" } else { "timeGetTime" }
        });
        self.answer(name, &[])
    }

    fn global_free(&mut self, _heap: &mut rl_host::heap::Heap, handle: u32) -> u32 {
        self.answer("GlobalFree", &[(0, handle)])
    }

    fn global_lock(&mut self, handle: u32) -> u32 {
        self.answer("GlobalLock", &[(0, handle)])
    }

    fn global_handle(&mut self, ptr: u32) -> u32 {
        self.answer("GlobalHandle", &[(0, ptr)])
    }

    fn global_unlock(&mut self, handle: u32) -> u32 {
        self.answer("GlobalUnlock", &[(0, handle)])
    }

    fn global_compact(&mut self, bytes: u32) -> u32 {
        self.answer("GlobalCompact", &[(0, bytes)])
    }

    fn global_memory_status(&mut self) -> [u32; 8] {
        let Some(i) = self.answer_call("GlobalMemoryStatus", &[]) else { return [0; 8] };
        let at = self.calls[i].args.first().copied().unwrap_or(0);
        std::array::from_fn(|k| self.u32_at(i, at.wrapping_add(k as u32 * 4)))
    }

    fn mci_send_string(&mut self, _command: &str, reply_size: u32) -> (u32, Vec<u8>) {
        let Some(i) = self.answer_call("mciSendStringA", &[(2, reply_size)]) else {
            return (rl_host::win32::INVALID, Vec::new());
        };
        let r = self.calls[i].eax.unwrap_or(rl_host::win32::INVALID);
        let reply = self.calls[i].args.get(1).copied().unwrap_or(0);
        if r != 0 || reply == 0 || reply_size == 0 {
            return (r, Vec::new());
        }
        // The reply string as the import wrote it, up to its NUL.
        let mut bytes = self.bytes_at(i, reply, reply_size);
        if let Some(n) = bytes.iter().position(|&b| b == 0) {
            bytes.truncate(n + 1);
        }
        (r, bytes)
    }

    fn mci_send_command(&mut self, device: u32, message: u32, flags: u32, _element: &str) -> (u32, Option<u32>) {
        use rl_host::win32::{MCI_OPEN, MCI_STATUS};
        let Some(i) = self.answer_call("mciSendCommandA", &[(0, device), (1, message), (2, flags)]) else {
            return (rl_host::win32::INVALID, None);
        };
        let at = self.calls[i].args.get(3).copied().unwrap_or(0).wrapping_add(4);
        let out = matches!(message, MCI_OPEN | MCI_STATUS).then(|| self.u32_at(i, at));
        (self.calls[i].eax.unwrap_or(rl_host::win32::INVALID), out)
    }

    fn window_proc(&mut self, _window: u32) -> u32 {
        // Only `DispatchMessageA` asks, and a port that calls it has no fixtures (`Resumable`).
        0
    }

    fn find_first_file(&mut self, _pattern: &str) -> (u32, Vec<u8>) {
        let Some(i) = self.answer_call("FindFirstFileA", &[]) else { return (rl_host::win32::INVALID, Vec::new()) };
        let h = self.calls[i].eax.unwrap_or(rl_host::win32::INVALID);
        if h == rl_host::win32::INVALID {
            return (h, Vec::new());
        }
        let data = self.calls[i].args.get(1).copied().unwrap_or(0);
        (h, self.bytes_at(i, data, rl_host::win32::FIND_DATA_SIZE as u32))
    }

    fn find_next_file(&mut self, handle: u32) -> (u32, Vec<u8>) {
        let Some(i) = self.answer_call("FindNextFileA", &[(0, handle)]) else { return (0, Vec::new()) };
        let r = self.calls[i].eax.unwrap_or(0);
        if r == 0 {
            return (0, Vec::new());
        }
        let data = self.calls[i].args.get(1).copied().unwrap_or(0);
        (r, self.bytes_at(i, data, rl_host::win32::FIND_DATA_SIZE as u32))
    }

    fn find_close(&mut self, handle: u32) -> u32 {
        self.answer("FindClose", &[(0, handle)])
    }

    fn load_cursor(&mut self, instance: u32, name: u32) -> u32 {
        self.answer("LoadCursorA", &[(0, instance), (1, name)])
    }

    fn load_icon(&mut self, instance: u32, name: u32) -> u32 {
        self.answer("LoadIconA", &[(0, instance), (1, name)])
    }

    fn get_stock_object(&mut self, index: u32) -> u32 {
        self.answer("GetStockObject", &[(0, index)])
    }

    fn get_system_metrics(&mut self, index: u32) -> u32 {
        self.answer("GetSystemMetrics", &[(0, index)])
    }

    fn register_class(&mut self, _wnd_proc: u32, _class_name: &str) -> u32 {
        self.answer("RegisterClassA", &[])
    }

    fn create_window(
        &mut self,
        _heap: &mut rl_host::heap::Heap,
        ex_style: u32,
        _class_name: &str,
        style: u32,
        width: u32,
        height: u32,
        instance: u32,
    ) -> (u32, Option<u32>) {
        // The original's `CREATESTRUCT` block is a host write the capture does not compare.
        (self.answer("CreateWindowExA", &[(0, ex_style), (3, style), (6, width), (7, height), (10, instance)]), None)
    }

    fn update_window(&mut self, window: u32) -> u32 {
        self.answer("UpdateWindow", &[(0, window)])
    }

    fn show_window(&mut self, window: u32, command: u32) -> u32 {
        self.answer("ShowWindow", &[(0, window), (1, command)])
    }

    fn set_focus(&mut self, window: u32) -> u32 {
        self.answer("SetFocus", &[(0, window)])
    }

    fn show_cursor(&mut self, show: u32) -> u32 {
        self.answer("ShowCursor", &[(0, show)])
    }

    fn set_cursor_pos(&mut self, x: u32, y: u32) -> u32 {
        self.answer("SetCursorPos", &[(0, x), (1, y)])
    }

    fn get_cursor_pos(&mut self) -> (u32, (u32, u32)) {
        let Some(i) = self.answer_call("GetCursorPos", &[]) else { return (0, (0, 0)) };
        let at = self.calls[i].args.first().copied().unwrap_or(0);
        let point = (self.u32_at(i, at), self.u32_at(i, at.wrapping_add(4)));
        (self.calls[i].eax.unwrap_or(0), point)
    }

    fn find_window(&mut self, _class_name: &str, _title: &str) -> u32 {
        self.answer("FindWindowA", &[])
    }

    fn unregister_class(&mut self, _class_name: &str, instance: u32) -> u32 {
        self.answer("UnregisterClassA", &[(1, instance)])
    }

    fn wait_message(&mut self) -> u32 {
        self.answer("WaitMessage", &[])
    }

    fn translate_message(&mut self) -> u32 {
        self.answer("TranslateMessage", &[])
    }

    fn def_window_proc(&mut self, window: u32, message: u32, wparam: u32, lparam: u32) -> u32 {
        self.answer("DefWindowProcA", &[(0, window), (1, message), (2, wparam), (3, lparam)])
    }

    fn begin_paint(&mut self, window: u32) -> u32 {
        self.answer("BeginPaint", &[(0, window)])
    }

    fn end_paint(&mut self, window: u32) -> u32 {
        self.answer("EndPaint", &[(0, window)])
    }

    fn post_quit_message(&mut self, code: u32) -> u32 {
        self.answer("PostQuitMessage", &[(0, code)])
    }

    fn get_current_process_id(&mut self) -> u32 {
        self.answer("GetCurrentProcessId", &[])
    }

    fn get_user_name(&mut self) -> (u32, Vec<u8>, u32) {
        self.name_call("GetUserNameA")
    }

    fn get_computer_name(&mut self) -> (u32, Vec<u8>, u32) {
        self.name_call("GetComputerNameA")
    }

    fn get_version(&mut self) -> u32 {
        self.answer("GetVersion", &[])
    }

    fn get_module_handle(&mut self) -> u32 {
        self.answer("GetModuleHandleA", &[])
    }

    fn get_module_file_name(&mut self, size: u32) -> (u32, Vec<u8>) {
        let Some(i) = self.answer_call("GetModuleFileNameA", &[(2, size)]) else { return (0, vec![0]) };
        let c = &self.calls[i];
        let n = c.eax.unwrap_or(0);
        (n, self.bytes_at(i, c.args.get(1).copied().unwrap_or(0), n + 1))
    }

    fn get_command_line(&mut self, _heap: &mut rl_host::heap::Heap) -> (u32, Vec<u8>) {
        let Some(i) = self.answer_call("GetCommandLineA", &[]) else { return (0, Vec::new()) };
        let at = self.calls[i].eax.unwrap_or(0);
        let mut text = self.bytes_at(i, at, 64);
        text.truncate(text.iter().position(|b| *b == 0).map_or(64, |n| n + 1));
        (at, text)
    }

    fn get_environment_strings(&mut self, _heap: &mut rl_host::heap::Heap) -> u32 {
        self.answer("GetEnvironmentStrings", &[])
    }

    fn get_current_thread_id(&mut self) -> u32 {
        self.answer("GetCurrentThreadId", &[])
    }

    fn get_std_handle(&mut self, id: u32) -> u32 {
        self.answer("GetStdHandle", &[(0, id)])
    }

    fn delete_file(&mut self, _path: &str) -> u32 {
        self.answer("DeleteFileA", &[])
    }

    fn get_open_file_name(&mut self) -> u32 {
        self.answer("GetOpenFileNameA", &[])
    }

    fn open_file(&mut self, _path: &str, flags: u32) -> u32 {
        self.answer("OpenFile", &[(2, flags)])
    }
}

impl Recorded<'_> {
    /// The dword the original read at `addr` (a vtable, which no port reads).
    fn pointer(&self, addr: u32) -> Option<u32> {
        let byte = |k| {
            let a = addr.wrapping_add(k);
            self.memory.get(&a).or(self.last.get(&a)).copied()
        };
        Some(u32::from_le_bytes([byte(0)?, byte(1)?, byte(2)?, byte(3)?]))
    }

    /// The next recorded call of a method of the COM object `object`, recorded under its stub's
    /// address: the one in the vtable the original read. `args` follow the object.
    fn com_call(
        &mut self,
        iface: &rl_host::com::Interface,
        method: &str,
        object: u32,
        args: &[(usize, u32)],
    ) -> Option<usize> {
        let slot = iface.slot(method).expect("a method of the interface");
        let stub = self.pointer(object).and_then(|vtable| self.pointer(vtable.wrapping_add(slot)));
        let name = match stub {
            Some(stub) => format!("com@{stub:#x}"),
            None => format!("{}::{method}", iface.name),
        };
        let mut all = vec![(0, object)];
        all.extend_from_slice(args);
        self.answer_call(&name, &all)
    }

    /// As [`Recorded::com_call`], but its EAX.
    fn com(&mut self, iface: &rl_host::com::Interface, method: &str, object: u32, args: &[(usize, u32)]) -> u32 {
        self.com_call(iface, method, object, args).and_then(|i| self.calls[i].eax).unwrap_or(rl_host::win32::INVALID)
    }

    /// The EAX of recorded call `i` and the object it wrote where its argument `arg` points.
    fn made(&self, i: Option<usize>, arg: usize) -> (u32, u32) {
        let Some(i) = i else { return (rl_host::win32::INVALID, 0) };
        let c = &self.calls[i];
        (c.eax.unwrap_or(rl_host::win32::INVALID), c.args.get(arg).map_or(0, |&out| self.u32_at(i, out)))
    }
}

impl rl_host::ddraw::DirectDraw for Recorded<'_> {
    fn create(&mut self, _heap: &mut rl_host::heap::Heap) -> (u32, u32) {
        let i = self.answer_call("DirectDrawCreate", &[(0, 0), (2, 0)]);
        self.made(i, 1)
    }

    fn set_cooperative_level(&mut self, dd: u32, window: u32, flags: u32) -> u32 {
        self.com(&DDRAW, "SetCooperativeLevel", dd, &[(1, window), (2, flags)])
    }

    fn set_display_mode(&mut self, dd: u32, width: u32, height: u32, bits: u32) -> u32 {
        self.com(&DDRAW, "SetDisplayMode", dd, &[(1, width), (2, height), (3, bits)])
    }

    fn get_display_mode(&mut self, dd: u32) -> (u32, (u32, u32)) {
        let Some(i) = self.com_call(&DDRAW, "GetDisplayMode", dd, &[]) else {
            return (rl_host::win32::INVALID, (0, 0));
        };
        let c = &self.calls[i];
        let at = c.args.get(1).copied().unwrap_or(0);
        (c.eax.unwrap_or(rl_host::win32::INVALID), (self.u32_at(i, at + 12), self.u32_at(i, at + 8)))
    }

    fn flip_to_gdi_surface(&mut self, dd: u32) -> u32 {
        self.com(&DDRAW, "FlipToGDISurface", dd, &[])
    }

    fn create_surface(
        &mut self,
        _heap: &mut rl_host::heap::Heap,
        dd: u32,
        _desc: &rl_host::ddraw::NewSurface,
    ) -> (u32, u32) {
        let i = self.com_call(&DDRAW, "CreateSurface", dd, &[(3, 0)]);
        self.made(i, 2)
    }

    fn create_palette(
        &mut self,
        _heap: &mut rl_host::heap::Heap,
        dd: u32,
        flags: u32,
        _entries: &[u8; 1024],
    ) -> (u32, u32) {
        let i = self.com_call(&DDRAW, "CreatePalette", dd, &[(1, flags)]);
        self.made(i, 3)
    }

    fn is_lost(&mut self, surface: u32) -> u32 {
        self.com(&SURFACE, "IsLost", surface, &[])
    }

    fn restore(&mut self, surface: u32) -> u32 {
        self.com(&SURFACE, "Restore", surface, &[])
    }

    fn lock(&mut self, surface: u32, flags: u32) -> (u32, Option<rl_host::ddraw::SurfaceDesc>) {
        let Some(i) = self.com_call(&SURFACE, "Lock", surface, &[(1, 0), (3, flags)]) else {
            return (rl_host::win32::INVALID, None);
        };
        let c = &self.calls[i];
        let r = c.eax.unwrap_or(rl_host::win32::INVALID);
        let at = c.args.get(2).copied().unwrap_or(0);
        let desc = (r == 0).then(|| rl_host::ddraw::SurfaceDesc {
            height: self.u32_at(i, at + 8),
            width: self.u32_at(i, at + 12),
            pitch: self.u32_at(i, at + 16),
            pixels: self.u32_at(i, at + 36),
        });
        (r, desc)
    }

    fn unlock(&mut self, surface: u32, pixels: u32) -> u32 {
        self.com(&SURFACE, "Unlock", surface, &[(1, pixels)])
    }

    fn blt_fast(
        &mut self,
        surface: u32,
        x: u32,
        y: u32,
        source: u32,
        _rect: Option<rl_host::ddraw::Rect>,
        _flags: u32,
    ) -> u32 {
        self.com(&SURFACE, "BltFast", surface, &[(1, x), (2, y), (3, source)])
    }

    fn set_palette(&mut self, surface: u32, palette: u32) -> u32 {
        self.com(&SURFACE, "SetPalette", surface, &[(1, palette)])
    }

    fn set_entries(&mut self, palette: u32, start: u32, entries: &[u8]) -> u32 {
        self.com(&PALETTE, "SetEntries", palette, &[(1, 0), (2, start), (3, entries.len() as u32 / 4)])
    }

    fn release(&mut self, object: u32) -> u32 {
        // Every interface has it in the same slot.
        self.com(&DDRAW, "Release", object, &[])
    }
}

impl rl_host::dsound::DirectSound for Recorded<'_> {
    fn create(&mut self, _heap: &mut rl_host::heap::Heap) -> (u32, u32) {
        let i = self.answer_call("DirectSoundCreate", &[(0, 0), (2, 0)]);
        self.made(i, 1)
    }

    fn set_cooperative_level(&mut self, ds: u32, window: u32, level: u32) -> u32 {
        self.com(&DSOUND, "SetCooperativeLevel", ds, &[(1, window), (2, level)])
    }

    fn create_sound_buffer(
        &mut self,
        _heap: &mut rl_host::heap::Heap,
        ds: u32,
        _desc: &rl_host::dsound::NewBuffer,
    ) -> (u32, u32) {
        let i = self.com_call(&DSOUND, "CreateSoundBuffer", ds, &[(3, 0)]);
        self.made(i, 2)
    }

    fn duplicate_sound_buffer(&mut self, _heap: &mut rl_host::heap::Heap, ds: u32, source: u32) -> (u32, u32) {
        let i = self.com_call(&DSOUND, "DuplicateSoundBuffer", ds, &[(1, source)]);
        self.made(i, 2)
    }

    fn set_format(&mut self, buffer: u32, _format: &rl_host::dsound::Format) -> u32 {
        self.com(&DSBUFFER, "SetFormat", buffer, &[])
    }

    fn lock(&mut self, buffer: u32, offset: u32, bytes: u32, _flags: u32) -> (u32, Option<[rl_host::dsound::Part; 2]>) {
        let Some(i) = self.com_call(&DSBUFFER, "Lock", buffer, &[(1, offset), (2, bytes)]) else {
            return (rl_host::win32::INVALID, None);
        };
        let c = &self.calls[i];
        let r = c.eax.unwrap_or(rl_host::win32::INVALID);
        if r != 0 {
            return (r, None);
        }
        // Where the address goes is the last argument recorded; the size is written next.
        let at = c.args.get(3).copied().unwrap_or(0);
        let size = c.wrote.iter().skip_while(|(a, _)| *a != at).nth(1).and_then(|(_, v)| v.as_slice().try_into().ok());
        (r, Some([(self.u32_at(i, at), size.map_or(bytes, u32::from_le_bytes)), (0, 0)]))
    }

    fn unlock(&mut self, buffer: u32, parts: [rl_host::dsound::Part; 2]) -> u32 {
        let [(p1, n1), (p2, _)] = parts;
        self.com(&DSBUFFER, "Unlock", buffer, &[(1, p1), (2, n1), (3, p2)])
    }

    fn play(&mut self, buffer: u32, flags: u32) -> u32 {
        self.com(&DSBUFFER, "Play", buffer, &[(1, 0), (2, 0), (3, flags)])
    }

    fn stop(&mut self, buffer: u32) -> u32 {
        self.com(&DSBUFFER, "Stop", buffer, &[])
    }

    fn set_current_position(&mut self, buffer: u32, position: u32) -> u32 {
        self.com(&DSBUFFER, "SetCurrentPosition", buffer, &[(1, position)])
    }

    fn set_volume(&mut self, buffer: u32, volume: u32) -> u32 {
        self.com(&DSBUFFER, "SetVolume", buffer, &[(1, volume)])
    }

    fn get_status(&mut self, buffer: u32) -> (u32, u32) {
        let i = self.com_call(&DSBUFFER, "GetStatus", buffer, &[]);
        self.made(i, 1)
    }

    fn release(&mut self, _heap: &mut rl_host::heap::Heap, object: u32) -> u32 {
        // Every interface has it in the same slot.
        self.com(&DSOUND, "Release", object, &[])
    }

    /// The original has no such call.
    fn loading(&mut self, _bank: u32, _request: u32) {}
}

impl Recorded<'_> {
    /// The next recorded enumeration `method` of the DirectPlay object: its index and the arguments
    /// of each callback the host then made (recorded after it, [`CALLBACK`]).
    fn enumeration(&mut self, method: &str, object: u32) -> Option<(usize, Vec<Vec<u32>>)> {
        let i = self.com_call(&DPLAY, method, object, &[])?;
        let calls = self.calls[i + 1..].iter().take_while(|c| c.name.starts_with(CALLBACK));
        Some((i, calls.map(|c| c.args.clone()).collect()))
    }

    /// The string at `addr` as recorded call `i` left it.
    fn name_at(&self, i: usize, addr: u32) -> String {
        (0..0x100).map(|k| self.bytes_at(i, addr + k, 1)[0]).take_while(|b| *b != 0).map(char::from).collect()
    }
}

impl rl_host::dplay::DirectPlay for Recorded<'_> {
    fn create(&mut self, _heap: &mut rl_host::heap::Heap) -> (u32, u32) {
        // `DirectPlayCreate` is imported by ordinal.
        let i = self.answer_call("#1", &[(2, 0)]);
        self.made(i, 1)
    }

    fn providers(&mut self) -> Vec<rl_host::dplay::Provider> {
        rl_host::dplay::providers()
    }

    fn query_interface(&mut self, _heap: &mut rl_host::heap::Heap, object: u32) -> (u32, u32) {
        let i = self.com_call(&DPLAY, "QueryInterface", object, &[]);
        self.made(i, 2)
    }

    fn release(&mut self, object: u32) -> u32 {
        self.com(&DPLAY, "Release", object, &[])
    }

    fn enum_sessions(&mut self, object: u32, _app: [u8; 16]) -> Vec<rl_host::dplay::SessionInfo> {
        let Some((i, callbacks)) = self.enumeration("EnumSessions", object) else { return Vec::new() };
        // The last one only says that the search timed out.
        let found = callbacks.iter().filter(|a| a[2] & 1 == 0).map(|a| {
            let word = |at: u32| self.u32_at(i, a[0] + at);
            let guid = |at: u32| self.bytes_at(i, a[0] + at, 16).try_into().expect("16 bytes");
            rl_host::dplay::SessionInfo {
                guid: guid(8),
                app_guid: guid(24),
                name: self.name_at(i, word(48)),
                max_players: word(40),
                flags: word(4),
                // Only their number is in the description.
                players: vec![Default::default(); word(44) as usize],
                ..Default::default()
            }
        });
        found.collect()
    }

    fn enum_players(&mut self, object: u32, _session: Option<&[u8; 16]>) -> Vec<(u32, String)> {
        let Some((i, callbacks)) = self.enumeration("EnumPlayers", object) else { return Vec::new() };
        callbacks.iter().map(|a| (a[0], self.name_at(i, self.u32_at(i, a[2] + 8)))).collect()
    }

    fn open(&mut self, object: u32, _session: rl_host::dplay::SessionInfo, flags: u32) -> u32 {
        self.com(&DPLAY, "Open", object, &[(2, flags)])
    }

    fn close(&mut self, object: u32) -> u32 {
        self.com(&DPLAY, "Close", object, &[])
    }

    fn create_player(&mut self, object: u32, _name: &str) -> (u32, u32) {
        let i = self.com_call(&DPLAY, "CreatePlayer", object, &[(3, 0)]);
        self.made(i, 1)
    }

    fn destroy_player(&mut self, object: u32, id: u32) -> u32 {
        self.com(&DPLAY, "DestroyPlayer", object, &[(1, id)])
    }

    fn get_session_desc(&mut self, object: u32, buffer: u32, _size: u32) -> (u32, u32, Vec<u8>) {
        let Some(i) = self.com_call(&DPLAY, "GetSessionDesc", object, &[(1, buffer)]) else {
            return (rl_host::win32::INVALID, 0, Vec::new());
        };
        let c = &self.calls[i];
        let r = c.eax.unwrap_or(rl_host::win32::INVALID);
        let size = c.args.get(2).map_or(0, |&at| self.u32_at(i, at));
        (r, size, if r == 0 { self.bytes_at(i, buffer, size) } else { Vec::new() })
    }

    fn send(&mut self, object: u32, from: u32, to: u32, flags: u32, _data: &[u8]) -> u32 {
        self.com(&DPLAY, "Send", object, &[(1, from), (2, to), (3, flags)])
    }

    fn receive(&mut self, object: u32, flags: u32, buffer: u32, _size: u32) -> rl_host::dplay::Received {
        let Some(i) = self.com_call(&DPLAY, "Receive", object, &[(3, flags)]) else {
            return rl_host::dplay::Received { result: rl_host::win32::INVALID, ..Default::default() };
        };
        let c = &self.calls[i];
        let result = c.eax.unwrap_or(rl_host::win32::INVALID);
        // Where the size goes is not recorded, but it is what the call writes first.
        let size = c.wrote.first().and_then(|(_, v)| v.as_slice().try_into().ok()).map(u32::from_le_bytes);
        let word = |arg: usize| c.args.get(arg).map_or(0, |&at| self.u32_at(i, at));
        let message = (result == 0).then(|| rl_host::dplay::Message {
            from: word(1),
            to: word(2),
            data: self.bytes_at(i, buffer, size.unwrap_or(0)),
        });
        rl_host::dplay::Received { result, size, message }
    }
}

/// Where the replay's own heap (the blocks a port takes through [`rl_host::Services::heap`])
/// starts: above every heap address the fixture names, so a block never lands on memory the
/// original used (its guest heap, read or written in the call).
fn heap_start(fx: &Fixture) -> u32 {
    use rl_host::heap::{HEAP_BASE, HEAP_SIZE};
    let runs = fx.reads.iter().chain(&fx.writes).chain(fx.host.iter().flat_map(|h| &h.wrote));
    let top = runs
        .map(|(a, v)| a.wrapping_add(v.len() as u32))
        .filter(|&end| end > HEAP_BASE && end <= HEAP_BASE + HEAP_SIZE)
        .max()
        .unwrap_or(HEAP_BASE);
    (top + 15) & !15
}

impl Mem for Replay {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.moved.guard(addr, out.len(), "a read of");
        for (i, b) in out.iter_mut().enumerate() {
            let a = addr.wrapping_add(i as u32);
            *b = match (self.written.get(&a), self.initial.get(&a)) {
                (Some(v), _) | (None, Some(v)) => *v,
                (None, None) => {
                    self.stray.borrow_mut().insert(a);
                    self.stray_count.set(self.stray_count.get() + 1);
                    if self.stray_count.get() >= MAX_STRAY_READS {
                        stop_run(&mut self.host_errors.borrow_mut(), "64 KB read outside the read set");
                    }
                    0
                }
            };
        }
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.moved.guard(addr, data.len(), "a write to");
        self.written.insert_run(addr, data);
    }
}

impl Backend for Replay {
    fn host(&mut self) -> rl_host::Services<'_> {
        self.host_used = true;
        let recorded = Recorded {
            calls: &self.host,
            taken: &self.host_taken,
            errors: &self.host_errors,
            memory: &self.initial,
            last: &self.last,
        };
        rl_host::Services {
            heap: &mut self.heap,
            win32: Box::new(recorded),
            ddraw: Box::new(recorded),
            dsound: Box::new(recorded),
            dplay: Box::new(recorded),
            skipped_steps: &mut self.skipped_steps,
        }
    }

    fn rules(&self) -> Rules {
        Rules::default()
    }

    fn state(&self) -> &State {
        self.moved.state(&self.initial, &self.written)
    }

    fn state_mut(&mut self) -> &mut State {
        self.moved.state_mut(&self.initial, &self.written)
    }

    fn export_state(&mut self) -> bool {
        self.moved.export(&self.initial, &mut self.written, &self.last)
    }

    fn import_state(&mut self) {
        self.moved.import(&self.initial, &self.written);
    }

    fn reference(&mut self, p: u32, into: &[&'static str]) -> Ref {
        self.moved.reference(p, into, &self.initial, &self.written)
    }

    fn find_field(&self, p: u32, into: &[&'static str]) -> Ref {
        self.moved.find_field(p, into, &self.initial, &self.written)
    }

    fn address(&self, r: Ref) -> u32 {
        self.moved.address(r, &self.initial, &self.written)
    }

    fn owned_bytes(&self, addr: u32, len: usize) -> Vec<Option<u8>> {
        self.moved.owned_bytes(addr, len, &self.initial, &self.written)
    }

    fn native(&self, addr: u32) -> Option<&'static Port> {
        port::find(addr)
    }

    fn call_guest(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String> {
        // The stack arguments and the return address go below ESP, as the machine's guest call
        // pushes them: a later callee may read that residue as a stale local.
        let mut esp = regs.esp;
        for a in stack.iter().rev().chain([&port::RET_SENTINEL]) {
            esp = esp.wrapping_sub(4);
            self.wr_bytes(esp, &a.to_le_bytes());
        }
        if let Some(i) = self.recorded_host_call(addr) {
            self.host_used = true;
            self.host_taken.get_mut()[i] = true;
            let c = self.host[i].clone();
            for (k, (&want, &got)) in c.args.iter().zip(stack).enumerate() {
                if want != got {
                    self.host_errors
                        .get_mut()
                        .push(format!("{}: argument {k} is {got:#x}, the original passed {want:#x}", c.name));
                }
            }
            stop_if_runaway(self.host_errors.get_mut());
            for (a, bytes) in &c.wrote {
                self.host_wr_bytes(*a, bytes);
            }
            if let Some(v) = c.eax {
                regs.eax = v;
            }
            return Ok(());
        }
        self.guest_calls.push(addr);
        if self.guest_calls.len() >= MAX_HOST_ERRORS {
            stop_run(self.host_errors.get_mut(), &format!("{MAX_HOST_ERRORS} guest calls"));
        }
        Err(format!("guest call to {addr:#x} in a difftest"))
    }

    /// A key's state as recorded; one that was down has no EAX, as its poll yielded. The message
    /// polls end in a panic: a call that makes one has no fixture (an empty poll ends the frame,
    /// and capture drops calls a frame ends in).
    fn poll(&mut self, poll: port::Poll, _esp: u32) -> u32 {
        let port::Poll::AsyncKeyState { key } = poll else { panic!("{poll:?} in a difftest") };
        self.host_used = true;
        let mut recorded = Recorded {
            calls: &self.host,
            taken: &self.host_taken,
            errors: &self.host_errors,
            memory: &self.initial,
            last: &self.last,
        };
        // Not recorded: an error; the key is up, so that a loop waiting for it ends.
        recorded.answer_call("GetAsyncKeyState", &[(0, key)]).map_or(0, |i| self.host[i].eax.unwrap_or(0x8001))
    }

    fn host_rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.moved.guard(addr, out.len(), "an import's read of");
        for (i, b) in out.iter_mut().enumerate() {
            let a = addr.wrapping_add(i as u32);
            *b = self.written.get(&a).or(self.initial.get(&a)).copied().unwrap_or(0);
        }
    }

    /// An import's write is not the port's: like the original's, it is not in the write set, and
    /// the port reads it back as an entry byte.
    fn host_wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.moved.guard(addr, data.len(), "an import's write to");
        for (i, b) in data.iter().enumerate() {
            let a = addr.wrapping_add(i as u32);
            self.written.remove(&a);
            self.initial.insert(a, *b);
        }
    }

    fn fpu(&self) -> Fpu {
        self.fpu
    }

    fn set_fpu(&mut self, fpu: &Fpu) {
        self.fpu_set = true;
        self.fpu = *fpu;
    }
}

fn f80(v: F80) -> String {
    format!("{:04x}:{:016x}", v.se, v.mant)
}

/// Compares the x87 state the port left (`got`) with the original's (`want`).
fn fpu_diffs(want: &Fpu, got: &Fpu) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut word = |name: &str, w: u16, g: u16| {
        if w != g {
            out.push((name.to_string(), format!("{w:#06x}"), format!("{g:#06x}")));
        }
    };
    word("cw", want.cw, got.cw);
    word("sw", want.sw, got.sw);
    word("tags", want.tag_word(), got.tag_word());
    if want.top() == got.top() && want.empty == got.empty {
        for i in (0..8).filter(|i| !want.st_empty(*i) && want.st(*i) != got.st(*i)) {
            out.push((format!("st{i}"), f80(want.st(i)), f80(got.st(i))));
        }
    }
    out
}

/// Is `a` on the stack below `esp` (the callee's residue)?
fn below_esp(a: u32, esp: u32) -> bool {
    a < esp && a >= rl_mem::STACK_TOP - rl_mem::STACK_SIZE && esp <= rl_mem::STACK_TOP
}

/// Runs `fx` through `port` and compares.
pub fn run(port: &Port, fx: &Fixture, opts: &Options) -> Report {
    run_from(&State::default(), port, fx, opts)
}

/// [`run`] with the structs of `empty`. A port that may have used a byte of moved state that the original
/// did not read runs twice, with different bytes there ([`moved`]).
fn run_from(empty: &State, port: &Port, fx: &Fixture, opts: &Options) -> Report {
    let (rep, used_unknown) = run_once(empty, port, fx, opts, FILLS[0]);
    if !used_unknown || !rep.passed() {
        return rep;
    }
    let (mut rep, _) = run_once(empty, port, fx, opts, FILLS[1]);
    if !rep.passed() {
        rep.moved.push(
            "the port uses bytes of it that the original did not read: other values there, another result".into(),
        );
    }
    rep
}

fn run_once(empty: &State, port: &Port, fx: &Fixture, opts: &Options, fill: u8) -> (Report, bool) {
    let is_free = |h: &&HostCall| h.name == "VirtualFree";
    let frees = fx.host.iter().filter(is_free).map(|h| (h.args.first().copied().unwrap_or(0), h.eax.unwrap_or(0)));
    let frees = rl_host::heap::RecordedFrees { left: frees.collect(), errors: Vec::new() };
    let (initial, written) = (ByteMap::from_runs(&fx.reads), ByteMap::new());
    let mut m = Replay {
        moved: Moved::new(empty.clone(), fill, &initial, &written),
        initial,
        written,
        stray: RefCell::default(),
        stray_count: Cell::new(0),
        guest_calls: Vec::new(),
        host_used: false,
        fpu: fx.fpu.map_or_else(Fpu::default, |f| f[0]),
        fpu_set: false,
        heap: rl_host::heap::Heap { next: heap_start(fx), recorded: Some(frees), ..Default::default() },
        host: fx.host.clone(),
        host_taken: RefCell::new(vec![false; fx.host.len()]),
        host_errors: RefCell::default(),
        last: ByteMap::from_runs(&fx.writes),
        skipped_steps: 0,
    };
    let mut regs = fx.entry;
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut ctx =
            if port.resumable { Ctx::resumable(&mut m, fx.entry.esp) } else { Ctx::new(&mut m, fx.entry.esp) };
        (port.call)(&mut ctx, &mut regs);
    }));
    if let Err(e) = ran
        && !e.is::<Runaway>()
    {
        std::panic::resume_unwind(e);
    }
    m.export_state();
    // The return, as `rl-hybrid`'s hook does it: pop the return address and `ret N` bytes.
    let ret = {
        let mut b = [0; 4];
        for (i, x) in b.iter_mut().enumerate() {
            let a = regs.esp.wrapping_add(i as u32);
            *x = m.written.get(&a).or(m.initial.get(&a)).copied().unwrap_or(0);
        }
        u32::from_le_bytes(b)
    };
    regs.esp = regs.esp.wrapping_add(4 + port.pop);

    let mut rep = Report { addr: fx.addr, call: fx.call, ..Report::default() };
    let stray = m.stray.into_inner();
    rep.stray_reads = runs(stray.into_iter().map(|a| (a, 0))).into_iter().map(|(a, v)| (a, v.len() as u32)).collect();

    // Final memory, byte by byte, over every address either side wrote.
    let want = &m.last;
    let esp = fx.exit.esp;
    let addrs = bytemap::union(want.keys(), m.written.keys());
    let addrs = addrs.into_iter().filter(|a| !below_esp(*a, esp));
    let mut diffs: Vec<(u32, Option<u8>, Option<u8>)> = Vec::new();
    for a in addrs {
        let before = m.initial.get(&a).copied();
        let w = want.get(&a).copied().or(before);
        let g = m.written.get(&a).copied();
        let got_final = g.or(before);
        if w != got_final || (w.is_none() && g.is_some()) {
            diffs.push((a, want.get(&a).copied(), g));
        }
    }
    let mut i = 0;
    while i < diffs.len() {
        let (start, _, _) = diffs[i];
        let mut j = i;
        while j + 1 < diffs.len() && diffs[j + 1].0 == diffs[j].0.wrapping_add(1) {
            j += 1;
        }
        let w: Vec<u8> = diffs[i..=j].iter().filter_map(|d| d.1).collect();
        let g: Vec<Option<u8>> = diffs[i..=j].iter().map(|d| d.2).collect();
        rep.writes.push((start, w, g));
        i = j + 1;
    }

    let want_regs = regs_array(&fx.exit);
    let got_regs = regs_array(&regs);
    for (k, name) in REG_NAMES.iter().enumerate() {
        let excused = opts.clobber_ok.iter().any(|c| c == name) || port.clobbers.contains(name);
        if want_regs[k] != got_regs[k] && !excused {
            rep.regs.push((name, want_regs[k], got_regs[k]));
        }
    }
    if ret != fx.exit_eip {
        rep.regs.push(("eip", fx.exit_eip, ret));
    }
    match &fx.fpu {
        Some([_, want]) => rep.fpu = fpu_diffs(want, &m.fpu),
        None if m.fpu_set => {
            rep.fpu.push(("state".into(), "not captured (version 1 fixture)".into(), "changed: recapture".into()))
        }
        None => {}
    }
    rep.guest_calls = m.guest_calls;
    rep.moved = m.moved.errors();
    rep.host_errors = m.host_errors.into_inner();
    let frees = m.heap.recorded.take().unwrap_or_default();
    rep.host_errors.extend(frees.errors);
    if opts.all_host_calls {
        rep.host_errors.extend(frees.left.iter().map(|f| format!("VirtualFree({:#x}): not made by the port", f.0)));
        let taken = m.host_taken.into_inner();
        let missed = fx.host.iter().zip(taken).filter(|(h, t)| !t && !is_free(h));
        rep.host_errors.extend(missed.map(|(h, _)| format!("{}: not made by the port", h.name)));
    }
    rep.host_used = m.host_used;
    if rep.host_used {
        rep.host = fx.host.clone();
    }
    (rep, m.moved.used_unknown())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{Resumable, port};
    use rl_host::win32::Win32;

    #[test]
    fn recorded_imports_answer_in_order_and_report_mismatches() {
        let call = |name: &str, args: &[u32], eax| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax,
            ..HostCall::default()
        };
        let calls = vec![
            call("GlobalFree", &[1], Some(0)),
            call("CreateFileA", &[0x100, 0x8000_0000, 3, 0], Some(0x110)),
            call("SetFilePointer", &[0x110, 4, 0, 0], Some(4)),
            call("GetCurrentDirectoryA", &[0x104, 0], Some(9)),
            call("MessageBoxA", &[0, 0, 0, 0], None),
            call("ReadFile", &[0x110, 0x200, 4, 0x300], Some(1)),
            call("ReadFile", &[0x110, 0x200, 4, 0x300], Some(0)),
            call("WriteFile", &[0x110, 0x200, 2, 0x304], Some(1)),
            call("GetConsoleMode", &[1, 0x300], Some(1)),
            call("SetConsoleMode", &[1, 0], Some(1)),
            call("ReadConsoleInputA", &[1, 0x300, 1, 0x304], Some(1)),
            call("WriteConsoleA", &[1, 0x300, 1, 0x304], Some(1)),
        ];
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let mut memory = ByteMap::new();
        // Three bytes read (two of them seen by the original), two written.
        for (a, v) in [(0x300, 3u8), (0x200, b'a'), (0x201, b'b'), (0x305, 0)] {
            memory.insert(a, v);
        }
        let last: ByteMap = [(0x304, 2u8)].into_iter().collect();
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        assert_eq!(r.create_file("x", 0x8000_0000, 3, 3, 0x80), 0x110);
        assert_eq!(r.set_file_pointer(0x110, 4, 1), 4);
        assert_eq!(r.get_current_directory(0x104), (9, b"C:\\RISING\0".to_vec()));
        assert_eq!(r.message_box("t", "c", 0), rl_host::win32::INVALID);
        assert_eq!(r.get_file_type(0x110), rl_host::win32::INVALID);
        assert_eq!(r.close_handle(0x110), rl_host::win32::INVALID);
        assert_eq!(r.get_last_error(), rl_host::win32::INVALID);
        assert_eq!(r.set_current_directory("d"), rl_host::win32::INVALID);
        assert_eq!(r.read_file(0x110, 4), (1, vec![b'a', b'b', 0]));
        assert_eq!(r.read_file(0x110, 4), (0, vec![]));
        assert_eq!(r.write_file(0x110, b"xy"), (1, 2));
        assert_eq!(r.get_console_mode(1), (1, None));
        assert_eq!((r.set_console_mode(1, 0), r.read_console_input(1, 1).0, r.write_console(1, b"x").0), (1, 1, 1));
        assert_eq!(r.write_file(0x110, b"xy"), (0, 0));
        assert_eq!(r.read_file(0x110, 4), (0, vec![]));
        assert_eq!(errors.borrow().len(), 7, "{errors:?}");
        assert!(errors.borrow()[5].contains("WriteFile: the original made no"), "{errors:?}");
        assert!(errors.borrow()[0].contains("SetFilePointer: argument 3 is 0x1"), "{errors:?}");
        assert!(!taken.borrow()[0], "GlobalFree is not a Win32 method");
    }

    #[test]
    fn recorded_win16_file_calls_clock_and_global_alloc() {
        let call = |name: &str, args: &[u32], eax, wrote: Vec<(u32, Vec<u8>)>| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax: Some(eax),
            wrote,
            sent: Vec::new(),
        };
        let calls = vec![
            call("_lopen", &[0x100, 0], 0x10, vec![]),
            call("_llseek", &[0x10, 4, 0], 4, vec![]),
            call("_hread", &[0x10, 0x200, 8], 3, vec![(0x200, b"xyz".to_vec())]),
            call("_hread", &[0x10, 0x200, 8], u32::MAX, vec![]),
            call("_lclose", &[0x10], 1, vec![]),
            call("GlobalAlloc", &[0, 0x40], 0x0800_0000, vec![]),
            call("timeGetTime", &[], 1234, vec![]),
            call("GetTickCount", &[], 5678, vec![]),
        ];
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let (memory, last) = (ByteMap::new(), ByteMap::new());
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        let mut heap = rl_host::heap::Heap::default();
        assert_eq!(r.lopen("a", 0), 0x10);
        assert_eq!(r.llseek(0x10, 4, 0), 4);
        assert_eq!(r.hread(0x10, 8), (3, b"xyz".to_vec()));
        assert_eq!(r.hread(0x10, 8), (u32::MAX, vec![]));
        assert_eq!(r.lclose(0x10), 1);
        assert_eq!(r.global_alloc(&mut heap, 0, 0x40), 0x0800_0000);
        assert_eq!(r.time_get_time(), 1234);
        assert_eq!(r.time_get_time(), 5678);
        assert_eq!(r.hread(0x10, 8), (u32::MAX, vec![]));
        assert_eq!(r.global_alloc(&mut heap, 0, 0x40), 0);
        assert_eq!(errors.borrow().len(), 2, "{errors:?}");
    }

    #[test]
    fn recorded_directdraw_calls_are_found_by_the_stub_in_the_vtable() {
        use rl_host::ddraw::DirectDraw;
        let call = |name: &str, args: &[u32], eax, wrote: Vec<(u32, Vec<u8>)>| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax: Some(eax),
            wrote,
            sent: Vec::new(),
        };
        let le = |v: u32| v.to_le_bytes().to_vec();
        let (dd, s, desc) = (0x100, 0x200, 0x800);
        let (dd_vt, s_vt) = (0x1000, 0x2000);
        let stub = |vt: u32, slot: u32| STUB_BASE + vt + slot * 4;
        let com = |iface: &rl_host::com::Interface, vt, m: &str| format!("com@{:#x}", stub(vt, iface.slot(m).unwrap()));
        let calls = vec![
            call("DirectDrawCreate", &[0, 0x500, 0], 0, vec![(0x500, le(dd))]),
            call(&com(&DDRAW, dd_vt, "SetDisplayMode"), &[dd, 640, 480, 8], 0, vec![]),
            call(&com(&DDRAW, dd_vt, "CreateSurface"), &[dd, desc, 0x504, 0], 0, vec![(0x504, le(s))]),
            call(
                &com(&SURFACE, s_vt, "Lock"),
                &[s, 0, desc, 1],
                0,
                vec![(desc + 8, le(480)), (desc + 12, le(640)), (desc + 16, le(640)), (desc + 36, le(0x7000))],
            ),
            call(&com(&SURFACE, s_vt, "Lock"), &[s, 0, desc, 1], 0x8876_01c2, vec![]),
            call(&com(&SURFACE, s_vt, "BltFast"), &[s, 1, 2, s], 0, vec![]),
            call(&com(&SURFACE, s_vt, "Release"), &[s], 3, vec![]),
        ];
        // The vtables, as the original's calls read them; not `Unlock`'s entry.
        let mut memory = ByteMap::new();
        let mut put = |a: u32, v: u32| {
            for (i, b) in v.to_le_bytes().into_iter().enumerate() {
                memory.insert(a + i as u32, b);
            }
        };
        put(dd, dd_vt);
        put(s, s_vt);
        for (vt, n) in [(dd_vt, 23), (s_vt, 32)] {
            (0..n).for_each(|i| put(vt + i * 4, stub(vt, i * 4)));
        }
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let last = ByteMap::new();
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        let mut heap = rl_host::heap::Heap::default();
        assert_eq!(r.create(&mut heap), (0, dd));
        assert_eq!(r.set_display_mode(dd, 640, 480, 8), 0);
        assert_eq!(r.create_surface(&mut heap, dd, &Default::default()), (0, s));
        let d = rl_host::ddraw::SurfaceDesc { width: 640, height: 480, pitch: 640, pixels: 0x7000 };
        assert_eq!(r.lock(s, 1), (0, Some(d)));
        assert_eq!(r.lock(s, 1), (0x8876_01c2, None));
        assert_eq!(r.blt_fast(s, 1, 2, s, None, 0x10), 0);
        assert_eq!(r.release(s), 3);
        assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
        // No call left; a method whose vtable entry the original never read; no such object.
        assert_eq!(r.is_lost(s), rl_host::win32::INVALID);
        assert_eq!(r.unlock(s, 0), rl_host::win32::INVALID);
        assert_eq!(r.flip_to_gdi_surface(0x300), rl_host::win32::INVALID);
        let e = errors.borrow();
        assert_eq!(e.len(), 3, "{e:?}");
        assert!(e[0].starts_with("com@0x7f") && e[1].starts_with("IDirectDrawSurface::Unlock"), "{e:?}");
    }

    #[test]
    fn recorded_directsound_calls_answer_as_the_original_s() {
        use rl_host::dsound::{DirectSound, Format, NewBuffer};
        let call = |name: &str, args: &[u32], eax, wrote: Vec<(u32, Vec<u8>)>| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax: Some(eax),
            wrote,
            sent: Vec::new(),
        };
        let le = |v: u32| v.to_le_bytes().to_vec();
        // The object's vtable is at 0x1000 and a buffer's at 0x2000.
        let (ds, b, dup) = (0x100, 0x200, 0x300);
        let stub = |vt: u32, slot: u32| STUB_BASE + vt + slot;
        let on = |m: &str| format!("com@{:#x}", stub(0x1000, DSOUND.slot(m).unwrap()));
        let buf = |m: &str| format!("com@{:#x}", stub(0x2000, DSBUFFER.slot(m).unwrap()));
        let calls = vec![
            call("DirectSoundCreate", &[0, 0x500, 0], 0, vec![(0x500, le(ds))]),
            call(&on("SetCooperativeLevel"), &[ds, 7, 2, 0], 0, vec![]),
            call(&on("CreateSoundBuffer"), &[ds, 0x600, 0x504, 0], 0, vec![(0x504, le(b))]),
            call(&on("DuplicateSoundBuffer"), &[ds, b, 0x508, 0], 0, vec![(0x508, le(dup))]),
            call(&buf("SetFormat"), &[b, 0x600, 0, 0], 0, vec![]),
            call(&buf("Lock"), &[b, 0, 64, 0x510], 0, vec![(0x510, le(0x7000)), (0x514, le(60))]),
            call(&buf("Unlock"), &[b, 0x7000, 60, 0], 0, vec![]),
            call(&buf("Lock"), &[b, 0, 64, 0x510], 5, vec![]),
            call(&buf("SetCurrentPosition"), &[b, 0, 0, 0], 0, vec![]),
            call(&buf("SetVolume"), &[b, 9, 0, 0], 0, vec![]),
            call(&buf("Play"), &[b, 0, 0, 1], 0, vec![]),
            call(&buf("GetStatus"), &[b, 0x520, 0, 0], 0, vec![(0x520, le(5))]),
            call(&buf("Stop"), &[b, 0, 0, 0], 0, vec![]),
            call(&buf("Release"), &[b, 0, 0, 0], 0, vec![]),
        ];
        let mut memory = ByteMap::new();
        for (obj, vt, n) in [(ds, 0x1000u32, 11), (b, 0x2000, 21)] {
            memory.insert_run(obj, &vt.to_le_bytes());
            (0..n).for_each(|i| memory.insert_run(vt + i * 4, &stub(vt, i * 4).to_le_bytes()));
        }
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let last = ByteMap::new();
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        let mut heap = rl_host::heap::Heap::default();
        assert_eq!(r.create(&mut heap), (0, ds));
        assert_eq!(r.set_cooperative_level(ds, 7, 2), 0);
        assert_eq!(r.create_sound_buffer(&mut heap, ds, &NewBuffer::default()), (0, b));
        assert_eq!(r.duplicate_sound_buffer(&mut heap, ds, b), (0, dup));
        assert_eq!(r.set_format(b, &Format::default()), 0);
        assert_eq!(r.lock(b, 0, 64, 0), (0, Some([(0x7000, 60), (0, 0)])));
        assert_eq!(r.unlock(b, [(0x7000, 60), (0, 0)]), 0);
        assert_eq!(r.lock(b, 0, 64, 0), (5, None));
        assert_eq!((r.set_current_position(b, 0), r.set_volume(b, 9), r.play(b, 1)), (0, 0, 0));
        assert_eq!((r.get_status(b), r.stop(b), r.release(&mut heap, b)), ((0, 5), 0, 0));
        r.loading(0x522000, 0);
        assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
        // None left.
        assert_eq!(r.lock(b, 0, 64, 0), (rl_host::win32::INVALID, None));
        assert_eq!(errors.borrow().len(), 1);
    }

    #[test]
    fn recorded_directplay_calls_answer_as_the_original_s() {
        use rl_host::dplay::{DirectPlay, Message, Received};
        let call = |name: &str, args: &[u32], eax, wrote: Vec<(u32, Vec<u8>)>| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax: Some(eax),
            wrote,
            sent: Vec::new(),
        };
        let le = |v: u32| v.to_le_bytes().to_vec();
        // Both objects have the vtable at 0x1000.
        let (first, dp) = (0x100, 0x200);
        let room = rl_host::dplay::SessionInfo {
            guid: [1; 16],
            app_guid: [2; 16],
            name: "room".into(),
            max_players: 4,
            flags: 0x44,
            players: vec![Default::default(); 2],
            ..Default::default()
        };
        let room = rl_host::dplay::session_desc(0x900, &room);
        let names = [(0xa00, "ann"), (0xa80, "bob")].map(|(at, n)| (at, rl_host::dplay::player_name(at, n))).to_vec();
        let on = |m: &str| format!("com@{:#x}", STUB_BASE + DPLAY.slot(m).unwrap());
        let calls = vec![
            call("#1", &[0x600, 0x500, 0], 0, vec![(0x500, le(first))]),
            call(&on("QueryInterface"), &[first, 0x610, 0x504, 0], 0, vec![(0x504, le(dp))]),
            call(&on("Release"), &[first, 0, 0, 0], 2, vec![]),
            call(&on("Open"), &[dp, 0x620, 2, 0], 0, vec![]),
            call(&on("CreatePlayer"), &[dp, 0x508, 0x630, 0], 0, vec![(0x508, le(7))]),
            call(&on("CreatePlayer"), &[dp, 0x508, 0x630, 0], 5, vec![]),
            call(&on("GetSessionDesc"), &[dp, 0x700, 0x50c, 0], 0, vec![(0x50c, le(3)), (0x700, vec![1, 2, 3])]),
            call(&on("GetSessionDesc"), &[dp, 0x700, 0x50c, 0], 6, vec![(0x50c, le(9))]),
            call(&on("Send"), &[dp, 7, 0, 1], 0, vec![]),
            call(&on("Receive"), &[dp, 0x510, 0x514, 0], 0x8877_001e, vec![(0x518, le(2))]),
            call(
                &on("Receive"),
                &[dp, 0x510, 0x514, 0],
                0,
                vec![(0x518, le(2)), (0x800, vec![8, 9]), (0x510, le(4)), (0x514, le(7))],
            ),
            call(&on("Receive"), &[dp, 0x510, 0x514, 0], 0x8877_00be, vec![]),
            HostCall { eax: None, ..call(&on("EnumSessions"), &[dp, 0x640, 0, 0x46d4df], 0, vec![(0x900, room)]) },
            HostCall { eax: None, ..call("callback@0x46d4df", &[0x900, 0x50c, 0, 1], 0, vec![]) },
            HostCall { eax: None, ..call("callback@0x46d4df", &[0, 0x50c, 1, 1], 0, vec![]) },
            HostCall { eax: None, ..call(&on("EnumPlayers"), &[dp, 0x650, 0x46d430, 0], 0, names) },
            HostCall { eax: None, ..call("callback@0x46d430", &[7, 1, 0xa00, 0], 0, vec![]) },
            HostCall { eax: None, ..call("callback@0x46d430", &[9, 1, 0xa80, 0], 0, vec![]) },
            call(&on("EnumPlayers"), &[dp, 0x650, 0x46d430, 0], 0, vec![]),
            call(&on("DestroyPlayer"), &[dp, 7, 0, 0], 0, vec![]),
            call(&on("Close"), &[dp, 0, 0, 0], 0, vec![]),
        ];
        let mut memory = ByteMap::new();
        for obj in [first, dp] {
            memory.insert_run(obj, &0x1000u32.to_le_bytes());
        }
        (0..DPLAY.methods.len() as u32 * 4)
            .step_by(4)
            .for_each(|slot| memory.insert_run(0x1000 + slot, &(STUB_BASE + slot).to_le_bytes()));
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let last = ByteMap::new();
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        let mut heap = rl_host::heap::Heap::default();
        assert_eq!(DirectPlay::create(&mut r, &mut heap), (0, first));
        assert_eq!(r.query_interface(&mut heap, first), (0, dp));
        assert_eq!(DirectPlay::release(&mut r, first), 2);
        assert_eq!(r.open(dp, Default::default(), 2), 0);
        assert_eq!((r.create_player(dp, "ann"), r.create_player(dp, "bob").0), ((0, 7), 5));
        assert_eq!(r.get_session_desc(dp, 0x700, 0xd4), (0, 3, vec![1, 2, 3]));
        assert_eq!(r.get_session_desc(dp, 0x700, 3), (6, 9, vec![]));
        assert_eq!(r.send(dp, 7, 0, 1, b"x"), 0);
        let got = |result, size, message| Received { result, size, message };
        assert_eq!(r.receive(dp, 0, 0x800, 1), got(0x8877_001e, Some(2), None));
        let m = Message { from: 4, to: 7, data: vec![8, 9] };
        assert_eq!(r.receive(dp, 0, 0x800, 2), got(0, Some(2), Some(m)));
        assert_eq!(r.receive(dp, 0, 0x800, 2), got(0x8877_00be, None, None));
        // The enumerations answer what the callbacks were given.
        let s = r.enum_sessions(dp, [0; 16]);
        assert_eq!((s.len(), s[0].guid, s[0].app_guid), (1, [1; 16], [2; 16]));
        assert_eq!((s[0].name.as_str(), s[0].max_players, s[0].flags, s[0].players.len()), ("room", 4, 0x44, 2));
        assert_eq!(r.enum_players(dp, None), [(7, "ann".to_string()), (9, "bob".to_string())]);
        assert!(r.enum_players(dp, None).is_empty());
        assert_eq!((r.destroy_player(dp, 7), r.close(dp)), (0, 0));
        assert_eq!(r.providers().len(), 1);
        assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
        // None left.
        assert_eq!(r.close(dp), rl_host::win32::INVALID);
        assert_eq!(r.receive(dp, 0, 0x800, 2).result, rl_host::win32::INVALID);
        assert_eq!(r.get_session_desc(dp, 0x700, 3).0, rl_host::win32::INVALID);
        assert_eq!(errors.borrow().len(), 3);
    }

    const SEED: u32 = 0x497164;
    const ESP: u32 = 0x0f0f_f000;
    const RET: u32 = 0x0040_2000;

    /// A deliberately broken RNG: right value, but it also stores it at SEED+4, reads the unit
    /// table pointer and clears ECX.
    #[port(0x7000, abi = "-> eax, ecx")]
    fn broken_rng(ctx: &mut Ctx) -> (u32, u32) {
        let v = crate::rng::rand(ctx);
        ctx.wr32(SEED + 4, v);
        let _ = ctx.rd32(0x4e19a0);
        (v, 0)
    }

    /// Waits for a clock that a difftest never answers: without the stop it would never return.
    #[port(0x7008, abi = "")]
    fn waits_forever(ctx: &mut Ctx) {
        while ctx.host().win32.time_get_time() != 5 {}
    }

    /// And one that keeps calling guest code it cannot reach.
    #[port(0x700c, abi = "")]
    fn calls_guest_forever(ctx: &mut Ctx) {
        loop {
            ctx.call(0x2000, Regs::default(), &[]);
        }
    }

    /// Or that looks for a byte in memory that the original never read; or at one byte again and again.
    #[port(0x7018, abi = "eax=step:u32")]
    fn searches_forever(ctx: &mut Ctx, step: u32) {
        let mut at = 0x1234_5678u32;
        while ctx.rd8(at) == 0 {
            at = at.wrapping_add(step);
        }
    }

    /// Writes two bytes to a file and frees a block.
    #[port(0x7010, abi = "-> eax")]
    fn writes_and_frees(ctx: &mut Ctx) -> u32 {
        ctx.host().win32.write_file(5, b"ab");
        ctx.host().heap.virtual_free(0x1234)
    }

    #[test]
    fn what_is_written_and_freed_must_be_the_originals() {
        let p = port::find(0x7010).unwrap();
        let write = |sent: &[u8]| HostCall {
            name: "WriteFile".into(),
            args: vec![5, 0x9000, 2, 0x9100],
            eax: Some(1),
            sent: sent.to_vec(),
            ..HostCall::default()
        };
        let free =
            |block| HostCall { name: "VirtualFree".into(), args: vec![block], eax: Some(1), ..HostCall::default() };
        let check = |host: Vec<HostCall>| {
            let mut f = rng_fixture(0x7010);
            (f.reads, f.writes, f.host) = (vec![(ESP, RET.to_le_bytes().to_vec())], Vec::new(), host);
            f.exit = Regs { eax: 1, esp: ESP + 4, ..f.entry };
            run(p, &f, &Options { all_host_calls: true, ..Options::default() })
        };
        let r = check(vec![write(b"ab"), free(0x1234)]);
        assert!(r.passed(), "{r}");
        assert!(!check(vec![write(b"ax"), free(0x1234)]).passed(), "other bytes");
        assert!(!check(vec![write(b"ab"), free(0x1235)]).passed(), "another block");
        assert!(!check(vec![write(b"ab")]).passed(), "no block freed");
        assert!(!check(vec![write(b"ab"), free(0x1234), free(0x1235)]).passed(), "two blocks freed");
        assert!(!check(vec![write(b"ab"), free(0x1234), write(b"cd")]).passed(), "more written");
        // An older fixture has not the bytes.
        assert!(check(vec![write(b""), free(0x1234)]).passed());
    }

    /// The fixture capture would write for one RNG call from seed 1 (the original pushes and
    /// pops EBX, ECX and EDX, which leaves residue below ESP).
    fn rng_fixture(addr: u32) -> Fixture {
        let entry = Regs { eax: 5, ebx: 6, ecx: 7, edx: 8, esp: ESP, eflags: 0x202, ..Regs::default() };
        let mut exit = entry;
        exit.eax = 0x41a7;
        exit.esp = ESP + 4;
        exit.eflags = 0x202 | crate::rng::flags_test(0x41a7);
        let mut reads = vec![(ESP, RET.to_le_bytes().to_vec()), (SEED, 1u32.to_le_bytes().to_vec())];
        reads.sort();
        let residue: Vec<u8> = [8u32, 7, 6].iter().flat_map(|v| v.to_le_bytes()).collect();
        Fixture {
            addr,
            call: 3,
            entry,
            exit,
            exit_eip: RET,
            fpu: None,
            reads,
            writes: vec![(ESP - 12, residue), (SEED, 0x41a7u32.to_le_bytes().to_vec())],
            host: vec![],
        }
    }

    #[test]
    fn fixtures_round_trip() {
        let mut f = rng_fixture(0x4704dc);
        f.host.push(HostCall {
            name: "ReadFile".into(),
            args: vec![1, 2, 3],
            eax: Some(1),
            wrote: vec![(2, vec![7, 8])],
            sent: Vec::new(),
        });
        f.host.push(HostCall { name: "GetMessageA".into(), args: vec![], eax: None, ..HostCall::default() });
        let b = f.to_bytes();
        assert_eq!(Fixture::from_bytes(&b).unwrap(), f);
        assert!(Fixture::from_bytes(&b[..b.len() - 1]).is_err());
        assert!(Fixture::from_bytes(b"RLFY").is_err());
    }

    #[test]
    fn the_rng_port_passes() {
        let p = port::find(0x4704dc).unwrap();
        let r = run(p, &rng_fixture(0x4704dc), &Options::default());
        assert!(r.passed(), "{r}");
        assert_eq!(r.to_string(), "0x4704dc call #3: pass");
    }

    #[test]
    fn a_broken_port_fails_with_a_readable_report() {
        let p = port::find(0x7000).unwrap();
        let r = run(p, &rng_fixture(0x7000), &Options::default());
        assert!(!r.passed());
        assert_eq!(r.stray_reads, [(0x4e19a0, 4)]);
        assert_eq!(r.writes, [(SEED + 4, vec![], vec![Some(0xa7), Some(0x41), Some(0), Some(0)])]);
        assert_eq!(r.regs, [("ecx", 7, 0)]);
        let text = r.to_string();
        assert_eq!(
            text,
            "0x7000 call #3: FAIL
  read outside the read set: 0x4e19a0..0x4e19a4 (4 bytes)
  extra write at 0x497168..0x49716c
    port:     a7 41 00 00
  ecx    original 0x00000007  port 0x00000000  (xor 0x7)"
        );
        // Clobbers declared dead are not reported.
        let r = run(p, &rng_fixture(0x7000), &Options { clobber_ok: vec!["ecx".into()], ..Options::default() });
        assert!(r.regs.is_empty());
    }

    /// A port that left the original's path and loops on failing imports, guest calls or unknown memory is
    /// stopped ([`MAX_HOST_ERRORS`], [`MAX_STRAY_READS`]) and fails.
    #[test]
    fn a_runaway_port_is_stopped() {
        let r = run(port::find(0x7008).unwrap(), &rng_fixture(0x7008), &Options::default());
        assert!(!r.passed());
        assert_eq!(r.host_errors.len(), MAX_HOST_ERRORS + 1);
        assert!(r.host_errors[MAX_HOST_ERRORS].starts_with("stopped after 64 host errors"));
        let r = run(port::find(0x700c).unwrap(), &rng_fixture(0x700c), &Options::default());
        assert_eq!(r.guest_calls.len(), MAX_HOST_ERRORS);
        assert!(r.host_errors[0].starts_with("stopped after 64 guest calls"));
        for step in [1, 0] {
            let mut f = rng_fixture(0x7018);
            f.entry.eax = step;
            let r = run(port::find(0x7018).unwrap(), &f, &Options::default());
            assert!(!r.passed() && r.host_errors[0].starts_with("stopped after 64 KB read outside the read set"));
            assert_eq!(r.stray_reads, [(0x1234_5678, if step == 1 { MAX_STRAY_READS } else { 1 })]);
        }
    }

    /// A port's call of a COM method stub or an import thunk is answered by the next recorded
    /// host call of that kind (EAX, memory written, arguments checked); other guest code is not.
    #[test]
    fn com_and_thunk_calls_answer_from_recorded_host_calls() {
        let call = |name: &str, args: &[u32], eax, wrote: Vec<(u32, Vec<u8>)>| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax: Some(eax),
            wrote,
            sent: Vec::new(),
        };
        let host = vec![
            call("com@0x7f000820", &[0x10, 0x20], 0, vec![(0x500, vec![7])]),
            call("DirectDrawCreate", &[0, 0x4e1788, 0], 5, vec![]),
        ];
        let mut m = Replay {
            initial: ByteMap::new(),
            written: ByteMap::new(),
            stray: RefCell::default(),
            stray_count: Cell::new(0),
            guest_calls: Vec::new(),
            host_used: false,
            fpu: Fpu::default(),
            fpu_set: false,
            heap: Default::default(),
            host_taken: RefCell::new(vec![false; host.len()]),
            host,
            host_errors: RefCell::default(),
            last: ByteMap::new(),
            skipped_steps: 0,
            moved: Moved::new(State::default(), 0, &ByteMap::new(), &ByteMap::new()),
        };
        let mut regs = Regs::default();
        // Not the next recorded call: a thunk while a COM call is pending, another stub.
        assert!(m.recorded_host_call(0x493a30).is_none());
        assert!(m.recorded_host_call(0x7f000830).is_none());
        assert!(m.call_guest(0x7f000820, &mut regs, &[0x10, 0x21]).is_ok());
        // The arguments and the return address are left below ESP, as a guest call pushes them.
        let mut b = [0u8; 12];
        m.rd_bytes(0xffff_fff4, &mut b);
        assert_eq!(b[4..], [0x10, 0, 0, 0, 0x21, 0, 0, 0]);
        assert_eq!(u32::from_le_bytes([b[0], b[1], b[2], b[3]]), port::RET_SENTINEL);
        assert_eq!((regs.eax, m.initial.get(&0x500)), (0, Some(&7)));
        assert_eq!(m.host_errors.borrow().len(), 1, "{:?}", m.host_errors);
        assert!(m.call_guest(0x493a30, &mut regs, &[0, 0x4e1788, 0]).is_ok());
        assert_eq!(regs.eax, 5);
        // Nothing left, and plain guest code is never answered.
        assert!(m.call_guest(0x493a30, &mut regs, &[]).is_err());
        assert!(m.call_guest(0x401000, &mut regs, &[]).is_err());
        assert_eq!(m.guest_calls, [0x493a30, 0x401000]);
    }

    #[test]
    fn replay_heap_starts_above_the_fixture_heap() {
        let mut f = Fixture::default();
        assert_eq!(heap_start(&f), rl_host::heap::HEAP_BASE);
        f.reads.push((0x1000_0008, vec![0; 4]));
        f.writes.push((0x0f00_0000, vec![0; 4]));
        f.host.push(HostCall { wrote: vec![(0x1000_0030, vec![0; 3])], ..HostCall::default() });
        assert_eq!(heap_start(&f), 0x1000_0040);
    }

    #[test]
    fn missing_and_different_writes_are_reported() {
        let p = port::find(0x4704dc).unwrap();
        let mut f = rng_fixture(0x4704dc);
        f.writes.push((0x4f0000, vec![1, 2]));
        f.writes[1].1[0] = 0xa8;
        f.exit.eax = 0x41a8;
        let r = run(p, &f, &Options::default());
        assert_eq!(r.writes, [(SEED, vec![0xa8], vec![Some(0xa7)]), (0x4f0000, vec![1, 2], vec![None, None])], "{r}");
        assert_eq!(r.regs, [("eax", 0x41a8, 0x41a7)]);
        let text = r.to_string();
        assert!(text.contains("write differs at 0x497164..0x497165\n    original: a8\n    port:     a7"), "{text}");
        assert!(
            text.contains("missing write at 0x4f0000..0x4f0002\n    original: 01 02\n    port:     -- --"),
            "{text}"
        );
    }

    #[test]
    fn a_write_of_the_value_already_there_needs_no_port_write() {
        let p = port::find(0x4704dc).unwrap();
        let mut f = rng_fixture(0x4704dc);
        f.reads.push((0x4f0000, vec![9]));
        f.writes.push((0x4f0000, vec![9]));
        assert!(run(p, &f, &Options::default()).passed());
    }

    #[test]
    fn a_wrong_return_is_reported() {
        let p = port::find(0x4704dc).unwrap();
        let mut f = rng_fixture(0x4704dc);
        f.exit_eip = RET + 1;
        let r = run(p, &f, &Options::default());
        assert_eq!(r.regs, [("eip", RET + 1, RET)]);
    }

    /// A call of the `fpatan` helper (`0x48fee7`): ST(0) = 0.6, ST(1) = 0.8 in, atan2 out.
    fn fpatan_fixture() -> Fixture {
        let entry = Regs { esp: ESP, eflags: 0x202, ..Regs::default() };
        let mut exit = entry;
        exit.esp = ESP + 4;
        let mut fin = Fpu { cw: 0x127f, ..Fpu::default() };
        fin.push(F80::from_f64(0.8));
        fin.push(F80::from_f64(0.6));
        let mut fout = fin;
        fout.pop();
        fout.set_st(0, F80::from_f64(rl_mem::x87::atan2(0.6, 0.8)));
        Fixture {
            addr: 0x48fee7,
            call: 0,
            entry,
            exit,
            exit_eip: RET,
            fpu: Some([fin, fout]),
            reads: vec![(0x49946c, vec![0]), (ESP, RET.to_le_bytes().to_vec())],
            writes: vec![],
            host: vec![],
        }
    }

    #[test]
    fn the_x87_state_is_compared() {
        let p = port::find(0x48fee7).unwrap();
        let f = fpatan_fixture();
        assert_eq!(Fixture::from_bytes(&f.to_bytes()).unwrap(), f);
        let r = run(p, &f, &Options::default());
        assert!(r.passed(), "{r}");
        let mut bad = f.clone();
        let [_, out] = bad.fpu.as_mut().unwrap();
        out.regs[7].mant ^= 1;
        out.sw |= 0x4000;
        let r = run(p, &bad, &Options::default());
        let text = r.to_string();
        assert!(text.contains("x87 sw   original 0x7800  port 0x3800"), "{text}");
        assert!(text.contains("x87 st0  original 3ffe:a4bc7d1934f70801  port 3ffe:a4bc7d1934f70800"), "{text}");
        bad.fpu.as_mut().unwrap()[1].empty = 0xff;
        let r = run(p, &bad, &Options::default());
        assert!(r.fpu.iter().any(|d| d.0 == "tags"), "{r}");
        // A version 1 fixture has no x87 state: a port that changes it cannot be checked.
        let mut old = f.to_bytes();
        old[4] = 1;
        let at = 4 + 4 + 4 + 8 + 19 * 4;
        old.drain(at..at + 1 + 2 * 85);
        let old = Fixture::from_bytes(&old).unwrap();
        assert_eq!(old.fpu, None);
        let r = run(p, &old, &Options::default());
        assert_eq!(r.fpu[0].0, "state", "{r}");
        assert!(run(port::find(0x4704dc).unwrap(), &rng_fixture(0x4704dc), &Options::default()).fpu.is_empty());
    }

    #[test]
    fn runs_group_consecutive_bytes() {
        assert_eq!(runs([(1, 1), (2, 2), (4, 4)]), [(1, vec![1, 2]), (4, vec![4])]);
    }

    #[port(0x3000, abi = "eax=key:u32 -> eax", resumable)]
    fn two_keys(ctx: &mut Resumable, key: u32) -> u32 {
        ctx.get_async_key_state(key) << 16 | ctx.get_async_key_state(key)
    }

    /// The polls of a resumable port answer as recorded: the call that yielded had the key down.
    #[test]
    fn key_polls_answer_from_the_record() {
        let poll = |eax| HostCall { name: "GetAsyncKeyState".into(), args: vec![0x41], eax, ..HostCall::default() };
        let mut f = rng_fixture(0x3000);
        f.entry.eax = 0x41;
        f.exit = Regs { esp: f.entry.esp + 4, eax: 0x8001_0000, ..f.entry };
        f.writes.clear();
        f.host = vec![poll(None), poll(Some(0))];
        let p = port::find(0x3000).unwrap();
        let r = run(p, &f, &Options::default());
        assert!(r.passed(), "{r}");
        f.host.pop();
        assert!(!run(p, &f, &Options::default()).passed(), "the second poll is not in the record");
    }

    /// With nothing recorded every import reports the missing call and answers failure.
    #[test]
    fn unrecorded_imports_fail_and_are_reported() {
        use rl_host::win32::INVALID;
        let calls: Vec<HostCall> = Vec::new();
        let (taken, errors) = (RefCell::new(Vec::new()), RefCell::default());
        let (memory, last) = (ByteMap::new(), ByteMap::new());
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        let mut heap = rl_host::heap::Heap::default();
        assert_eq!(r.virtual_alloc(&mut heap, 16), 0);
        assert_eq!(r.get_private_profile_string("a", "k", "d", 8, "f"), (0, vec![0]));
        assert_eq!(r.get_private_profile_int("a", "k", 3, "f"), INVALID);
        assert_eq!(r.set_error_mode(1), INVALID);
        assert_eq!(r.load_library("x.dll"), INVALID);
        assert_eq!(r.get_proc_address(1, "p"), INVALID);
        assert_eq!(r.free_library(1), INVALID);
        assert_eq!(r.lopen("f", 0), INVALID);
        assert_eq!(r.hread(1, 4), (INVALID, Vec::new()));
        assert_eq!(r.llseek(1, 0, 0), INVALID);
        assert_eq!(r.lclose(1), INVALID);
        assert_eq!(r.global_alloc(&mut heap, 0, 4), 0);
        assert_eq!(r.time_get_time(), INVALID);
        assert_eq!(r.global_free(&mut heap, 1), INVALID);
        assert_eq!(r.global_lock(1), INVALID);
        assert_eq!(r.global_handle(1), INVALID);
        assert_eq!(r.global_unlock(1), INVALID);
        assert_eq!(r.global_compact(1), INVALID);
        assert_eq!(r.global_memory_status(), [0; 8]);
        assert_eq!(r.mci_send_string("close all", 0), (INVALID, vec![]));
        assert_eq!(r.load_cursor(1, 2), INVALID);
        assert_eq!(r.load_icon(1, 2), INVALID);
        assert_eq!(r.get_stock_object(1), INVALID);
        assert_eq!(r.get_system_metrics(0), INVALID);
        assert_eq!(r.register_class(0, "c"), INVALID);
        assert_eq!(r.create_window(&mut heap, 0, "c", 0, 1, 1, 0), (INVALID, None));
        assert_eq!(r.update_window(1), INVALID);
        assert_eq!(errors.borrow().len(), 27, "{errors:?}");
    }

    /// The same imports with their calls recorded: answers come back, wrong arguments are noted.
    #[test]
    fn recorded_misc_imports_answer() {
        let call = |name: &str, args: &[u32], eax| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax: Some(eax),
            ..HostCall::default()
        };
        let mut status = call("GlobalMemoryStatus", &[0x500], 0);
        status.wrote = vec![(0x504, 7u32.to_le_bytes().to_vec())];
        let calls = vec![
            call("VirtualAlloc", &[0, 64], 0x0900_0000),
            call("GetPrivateProfileIntA", &[0, 0, 5], 9),
            call("SetErrorMode", &[1], 0),
            call("LoadLibraryA", &[0], 0x77),
            call("GetProcAddress", &[0x77], 0x78),
            call("FreeLibrary", &[0x77], 1),
            call("GlobalFree", &[3], 0),
            call("GlobalLock", &[3], 0x0a00_0000),
            call("GlobalHandle", &[0x0a00_0000], 3),
            call("GlobalUnlock", &[3], 1),
            call("GlobalCompact", &[8], 8),
            status,
            call("mciSendStringA", &[], 0),
            call("LoadCursorA", &[0, 1], 0x21),
            call("LoadIconA", &[0, 1], 0x22),
            call("GetStockObject", &[4], 0x23),
            call("GetSystemMetrics", &[1], 480),
            call("RegisterClassA", &[], 0xc001),
            call("CreateWindowExA", &[0, 0, 0, 0, 0, 0, 640, 480, 0, 0, 0], 0x30),
            call("UpdateWindow", &[0x30], 1),
            call("GetPrivateProfileStringA", &[0, 0, 0, 0x600, 8], 3),
        ];
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let (memory, last) = (ByteMap::new(), ByteMap::new());
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        let mut heap = rl_host::heap::Heap::default();
        assert_eq!(r.virtual_alloc(&mut heap, 64), 0x0900_0000);
        assert_eq!(r.get_private_profile_int("a", "k", 5, "f"), 9);
        assert_eq!(r.set_error_mode(1), 0);
        assert_eq!(r.load_library("x"), 0x77);
        assert_eq!(r.get_proc_address(0x77, "p"), 0x78);
        assert_eq!(r.free_library(0x77), 1);
        assert_eq!(r.global_free(&mut heap, 3), 0);
        assert_eq!(r.global_lock(3), 0x0a00_0000);
        assert_eq!(r.global_handle(0x0a00_0000), 3);
        assert_eq!(r.global_unlock(3), 1);
        assert_eq!(r.global_compact(8), 8);
        assert_eq!(r.global_memory_status()[1], 7);
        assert_eq!(r.mci_send_string("x", 0), (0, vec![]));
        assert_eq!(r.load_cursor(0, 1), 0x21);
        assert_eq!(r.load_icon(0, 1), 0x22);
        assert_eq!(r.get_stock_object(4), 0x23);
        assert_eq!(r.get_system_metrics(1), 480);
        assert_eq!(r.register_class(0, "c"), 0xc001);
        assert_eq!(r.create_window(&mut heap, 0, "c", 0, 640, 480, 0), (0x30, None));
        assert_eq!(r.update_window(0x30), 1);
        let (n, bytes) = r.get_private_profile_string("a", "k", "d", 8, "f");
        assert_eq!((n, bytes.len()), (3, 4));
        assert!(errors.borrow().is_empty(), "{errors:?}");
    }

    #[test]
    fn fixtures_reject_bad_version_and_trailing_bytes() {
        let f = rng_fixture(0x4704dc);
        let mut b = f.to_bytes();
        b[4] = 9;
        assert_eq!(Fixture::from_bytes(&b).unwrap_err(), "fixture version 9, expected 1 to 3");
        let mut b = f.to_bytes();
        b.push(0);
        assert_eq!(Fixture::from_bytes(&b).unwrap_err(), "trailing bytes after the fixture");
    }

    #[test]
    fn report_lists_every_difference_kind() {
        let mut r = Report {
            addr: 0x1234,
            call: 2,
            guest_calls: vec![0x4567],
            host_errors: vec!["Missing: no call".into()],
            host_used: true,
            host: vec![HostCall { name: "Foo".into(), args: vec![1, 2], eax: Some(3), ..HostCall::default() }],
            ..Report::default()
        };
        let text = r.to_string();
        assert!(text.contains("calls guest code at 0x4567"), "{text}");
        assert!(text.contains("host call not as recorded: Missing: no call"), "{text}");
        assert!(text.contains("the original made 1 host calls"), "{text}");
        assert!(text.contains("Foo(0x1, 0x2) -> Some(3)"), "{text}");
        r.host_used = false;
        assert!(!r.to_string().contains("used host services"));
    }

    #[test]
    fn recorded_names_volumes_dialogs_and_files() {
        use rl_host::win32::INVALID;
        let call = |name: &str, args: &[u32], eax: Option<u32>, wrote: Vec<(u32, Vec<u8>)>| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax,
            wrote,
            sent: Vec::new(),
        };
        let le = |v: u32| v.to_le_bytes().to_vec();
        let calls = vec![
            call("GetUserNameA", &[0x300, 0x320], Some(1), vec![(0x300, b"ann\0".to_vec()), (0x320, le(4))]),
            call("GetComputerNameA", &[0x300, 0x320], Some(1), vec![(0x300, b"host\0".to_vec()), (0x320, le(5))]),
            call("GetCurrentDirectoryA", &[0x104, 0], Some(5), vec![]),
            call("GetDriveTypeA", &[0], Some(3), vec![]),
            call(
                "GetVolumeInformationA",
                &[0, 0x340, 0x10, 0x350],
                Some(1),
                vec![
                    (0x340, b"DISC\0".to_vec()),
                    (0x350, le(0x1234_5678)),
                    (0x354, le(255)),
                    (0x358, le(7)),
                    (0x35c, b"CDFS\0".to_vec()),
                ],
            ),
            call("GetVolumeInformationA", &[0, 0x340, 0x10, 0x350], Some(0), vec![]),
            call("FindFirstFileA", &[0, 0x400], Some(0x55), vec![(0x400, vec![1, 2])]),
            call("FindFirstFileA", &[0, 0x400], Some(INVALID), vec![]),
            call("FindNextFileA", &[0x55, 0x400], Some(1), vec![(0x400, vec![3])]),
            call("FindNextFileA", &[0x55, 0x400], Some(0), vec![]),
            call("FindClose", &[0x55], Some(1), vec![]),
            call("ShowWindow", &[1, 2], Some(1), vec![]),
            call("SetFocus", &[1], Some(1), vec![]),
            call("ShowCursor", &[1], Some(0), vec![]),
            call("SetCursorPos", &[3, 4], Some(1), vec![]),
            call("GetCursorPos", &[0x500], Some(1), vec![(0x500, le(3)), (0x504, le(4))]),
            call("FindWindowA", &[], Some(0), vec![]),
            call("UnregisterClassA", &[0, 0x11], Some(1), vec![]),
            call("WaitMessage", &[], Some(1), vec![]),
            call("TranslateMessage", &[], Some(0), vec![]),
            call("DefWindowProcA", &[1, 2, 3, 4], Some(5), vec![]),
            call("BeginPaint", &[1], Some(1), vec![]),
            call("EndPaint", &[1], Some(1), vec![]),
            call("PostQuitMessage", &[0], Some(0), vec![]),
            call("GetCurrentProcessId", &[], Some(0x1234), vec![]),
            call("GetVersion", &[], Some(0x0a04), vec![]),
            call("GetModuleHandleA", &[], Some(0x4000), vec![]),
            call("GetModuleFileNameA", &[0, 0x600, 0x20], Some(5), vec![(0x600, b"a.exe\0".to_vec())]),
            call("GetCommandLineA", &[], Some(0x700), vec![(0x700, b"a.exe x\0".to_vec())]),
            call("GetEnvironmentStrings", &[], Some(0x800), vec![]),
            call("GetCurrentThreadId", &[], Some(7), vec![]),
            call("GetStdHandle", &[0], Some(0xffff_fff6), vec![]),
            call("DeleteFileA", &[], Some(1), vec![]),
            call("GetOpenFileNameA", &[], Some(1), vec![]),
            call("OpenFile", &[0, 0, 0x40], Some(9), vec![]),
            call("DirectPlayCreate", &[], None, vec![]),
        ];
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let (memory, last) = (ByteMap::new(), ByteMap::new());
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        assert_eq!(r.get_user_name(), (1, b"ann\0".to_vec(), 4));
        assert_eq!(r.get_computer_name(), (1, b"host\0".to_vec(), 5));
        assert_eq!(r.get_current_directory(0x104).0, 5);
        assert_eq!(r.get_drive_type("C:\\"), 3);
        let v = r.get_volume_information("D:\\").unwrap();
        assert_eq!(
            (v.label.as_str(), v.serial, v.max_component_len, v.flags, v.fs_name.as_str()),
            ("DISC", 0x1234_5678, 255, 7, "CDFS")
        );
        assert_eq!(r.get_volume_information("D:\\"), None);
        assert_eq!(r.fix_profile_value("f", "a", "k"), None);
        assert_eq!((r.find_first_file("x").0, r.find_next_file(0x55).0), (0x55, 1));
        assert_eq!(r.find_close(0x55), 1);
        assert_eq!(r.find_first_file("x"), (INVALID, vec![]));
        assert_eq!(r.find_next_file(0x55), (0, vec![]));
        assert_eq!((r.show_window(1, 2), r.set_focus(1), r.show_cursor(1)), (1, 1, 0));
        assert_eq!((r.set_cursor_pos(3, 4), r.get_cursor_pos()), (1, (1, (3, 4))));
        assert_eq!(r.find_window("c", "t"), 0);
        assert_eq!((r.unregister_class("c", 0x11), r.wait_message(), r.translate_message()), (1, 1, 0));
        assert_eq!(r.def_window_proc(1, 2, 3, 4), 5);
        assert_eq!((r.begin_paint(1), r.end_paint(1), r.post_quit_message(0)), (1, 1, 0));
        assert_eq!((r.get_current_process_id(), r.get_version(), r.get_module_handle()), (0x1234, 0x0a04, 0x4000));
        assert_eq!(r.get_module_file_name(0x20), (5, b"a.exe\0".to_vec()));
        let mut heap = rl_host::heap::Heap::default();
        let (at, text) = r.get_command_line(&mut heap);
        assert_eq!((at, text), (0x700, b"a.exe x\0".to_vec()));
        assert_eq!(r.get_environment_strings(&mut heap), 0x800);
        assert_eq!((r.get_current_thread_id(), r.get_std_handle(0)), (7, 0xffff_fff6));
        assert_eq!((r.delete_file("x"), r.get_open_file_name(), r.open_file("x", 0x40)), (1, 1, 9));
        assert_eq!(r.window_proc(1), 0);
        // Missing calls answer failure.
        assert_eq!(r.get_user_name(), (INVALID, vec![], 0));
        assert_eq!(r.get_computer_name(), (INVALID, vec![], 0));
        assert_eq!(r.get_volume_information("D:\\"), None);
        assert_eq!(r.find_first_file("x"), (INVALID, vec![]));
        assert_eq!(r.find_next_file(0x55), (0, vec![]));
        assert_eq!(r.find_close(0x55), INVALID);
        assert_eq!(r.get_cursor_pos(), (0, (0, 0)));
        assert_eq!(r.get_module_file_name(0x20), (0, vec![0]));
        assert_eq!(r.get_command_line(&mut heap), (0, vec![]));
        assert_eq!(r.read_console_input(1, 1), (0, vec![], None));
        assert_eq!(r.write_console(1, b"x"), (0, None));
        assert_eq!(r.mci_send_string("x", 0), (INVALID, vec![]));
        assert_eq!(r.mci_send_command(0, 0, 0, "x"), (INVALID, None));
        eprintln!("errors: {errors:?}");
    }

    #[test]
    fn recorded_mci_calls_answer() {
        let call = |name: &str, args: &[u32], eax: u32, wrote: Vec<(u32, Vec<u8>)>| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax: Some(eax),
            wrote,
            sent: Vec::new(),
        };
        let calls = vec![
            call("mciSendStringA", &[0, 0x300, 0x10, 0], 0, vec![(0x300, b"abc\0".to_vec())]),
            call("mciSendStringA", &[0, 0x300, 0, 0], 0, vec![]),
            call("mciSendCommandA", &[1, 0x803, 0, 0x310], 0, vec![(0x314, 0x1234u32.to_le_bytes().to_vec())]),
            call("mciSendCommandA", &[1, 0x999, 0, 0x310], 0, vec![]),
        ];
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let (memory, last) = (ByteMap::new(), ByteMap::new());
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        assert_eq!(r.mci_send_string("open", 0x10), (0, b"abc\0".to_vec()));
        assert_eq!(r.mci_send_string("x", 0), (0, vec![]));
        use rl_host::win32::MCI_OPEN;
        assert_eq!(r.mci_send_command(1, MCI_OPEN, 0, "x"), (0, Some(0x1234)));
        assert_eq!(r.mci_send_command(1, 0x999, 0, "x"), (0, None));
        assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
    }

    #[test]
    fn recorded_directdraw_extra_methods() {
        use rl_host::ddraw::{DirectDraw, PALETTE};
        let call = |name: &str, args: &[u32], eax, wrote: Vec<(u32, Vec<u8>)>| HostCall {
            name: name.into(),
            args: args.to_vec(),
            eax: Some(eax),
            wrote,
            sent: Vec::new(),
        };
        let le = |v: u32| v.to_le_bytes().to_vec();
        let (dd, pal) = (0x100, 0x200);
        let (dd_vt, pal_vt) = (0x1000, 0x2000);
        let stub = |vt: u32, slot: u32| STUB_BASE + vt + slot * 4;
        let com = |iface: &rl_host::com::Interface, vt, m: &str| format!("com@{:#x}", stub(vt, iface.slot(m).unwrap()));
        let calls = vec![
            call(&com(&DDRAW, dd_vt, "SetCooperativeLevel"), &[dd, 7, 2], 0, vec![]),
            call(&com(&DDRAW, dd_vt, "GetDisplayMode"), &[dd, 0x800], 0, vec![(0x808, le(480)), (0x80c, le(640))]),
            call(&com(&DDRAW, dd_vt, "CreatePalette"), &[dd, 0, 0, 0x814], 0, vec![(0x814, le(pal))]),
            call(&com(&rl_host::ddraw::SURFACE, 0x3000, "Restore"), &[0x300, 0], 0, vec![]),
            call(&com(&rl_host::ddraw::SURFACE, 0x3000, "SetPalette"), &[0x300, pal], 0, vec![]),
            call(&com(&PALETTE, pal_vt, "SetEntries"), &[pal, 0, 2, 3], 0, vec![]),
        ];
        let mut memory = ByteMap::new();
        for (obj, vt, n) in [
            (dd, dd_vt, DDRAW.methods.len() as u32),
            (pal, pal_vt, PALETTE.methods.len() as u32),
            (0x300, 0x3000u32, rl_host::ddraw::SURFACE.methods.len() as u32),
        ] {
            memory.insert_run(obj, &vt.to_le_bytes());
            (0..n * 4).step_by(4).for_each(|slot| {
                memory.insert_run(vt + slot, &stub(vt, slot).to_le_bytes());
            });
        }
        let (taken, errors) = (RefCell::new(vec![false; calls.len()]), RefCell::default());
        let last = ByteMap::new();
        let mut r = Recorded { calls: &calls, taken: &taken, errors: &errors, memory: &memory, last: &last };
        let mut heap = rl_host::heap::Heap::default();
        assert_eq!(r.set_cooperative_level(dd, 7, 2), 0);
        assert_eq!(r.get_display_mode(dd), (0, (640, 480)));
        assert_eq!(r.create_palette(&mut heap, dd, 0, &[0; 1024]), (0, pal));
        assert_eq!(r.restore(0x300), 0);
        assert_eq!(r.set_palette(0x300, pal), 0);
        assert_eq!(r.set_entries(pal, 2, &[0; 12]), 0);
        assert!(errors.borrow().is_empty(), "{:?}", errors.borrow());
        // No call left: failure results.
        assert_eq!(r.get_display_mode(dd), (rl_host::win32::INVALID, (0, 0)));
        assert_eq!(r.lock(0x300, 0), (rl_host::win32::INVALID, None));
        assert_eq!(r.set_cooperative_level(dd, 7, 2), rl_host::win32::INVALID);
    }

    #[test]
    fn replay_backend_rules_and_host_reads() {
        let mut m = Replay {
            initial: ByteMap::new(),
            written: ByteMap::new(),
            stray: RefCell::default(),
            stray_count: Cell::new(0),
            guest_calls: Vec::new(),
            host_used: false,
            fpu: Fpu::default(),
            fpu_set: false,
            heap: Default::default(),
            host: Vec::new(),
            host_taken: RefCell::default(),
            host_errors: RefCell::default(),
            last: ByteMap::new(),
            skipped_steps: 0,
            moved: Moved::new(State::default(), 0, &ByteMap::new(), &ByteMap::new()),
        };
        m.initial.insert(0x100, 7);
        m.written.insert(0x101, 8);
        let mut out = [0u8; 3];
        m.host_rd_bytes(0x100, &mut out);
        assert_eq!(out, [7, 8, 0]);
        assert_eq!(m.rules(), Rules::default());
    }

    #[port(0x7014, abi = "-> eax")]
    fn panics_in_a_fixture(_ctx: &mut Ctx) -> u32 {
        panic!("boom");
    }

    #[test]
    fn a_panicking_port_propagates_out_of_run() {
        let p = port::find(0x7014).unwrap();
        let f = rng_fixture(0x7014);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(p, &f, &Options::default())));
        assert!(r.is_err());
    }
}
