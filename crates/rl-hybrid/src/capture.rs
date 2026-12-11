//! Records calls of selected guest functions as difftest fixtures (`rl_game::difftest`).
//!
//! `RL_CAPTURE` = comma-separated addresses, or `@file` with one address per line (`#`
//! comments). For each function, up to `RL_CAPTURE_N` calls (default 64) spread over the whole
//! session are written to `RL_CAPTURE_DIR/<addr>/<n>.bin` (default `local/fixtures`) when the
//! machine is dropped. `rl-tool capture` sets these and runs the game headless.
//!
//! How a call is recorded:
//!
//! * A code hook at the function's entry decides whether to record this call: calls `0, s, 2s,
//!   ...` with the stride `s` doubling each time `N` fixtures are kept (half of them are then
//!   dropped), so the kept calls stay evenly spread however long the session runs.
//! * While a recording is active, `MEM_READ` and `MEM_WRITE` hooks over the whole address space
//!   see every access, callees included: a byte read before the call wrote it goes into the read
//!   set with its value, a written byte into the write set. Only the first read and the first
//!   write of a byte in a recording are logged ([`Epochs`]), so an access costs the same however
//!   many recordings are active and however often the byte was touched. The hooks are added when a recording
//!   starts with none active and removed when the last active one returns (the CPU is stopped
//!   and restarted within the same step for both, [`take_restart`]), so code between recordings
//!   runs at full speed. Writes made by host code (import stubs) are not seen as
//!   writes; if the guest reads them later they count as reads.
//! * A code hook at the return address ends the recording once ESP is above the entry ESP
//!   (an inner, recursive return to the same address does not). Return hooks of finished
//!   recordings are removed in [`idle`].
//! * Import calls during the recording are logged with their first arguments and EAX
//!   (`on_stub`).
//!
//! Several recordings can be active at once (a recorded function calling another one). The
//! targets must run as guest code: one with a native port installed is skipped (`RL_NATIVE=none`).

use crate::machine::{Uc, rd32, reg};
use crate::native::{read_fpu, read_regs};
use rl_game::difftest::{Fixture, HostCall, runs};
use rl_game::port::{Fpu, Regs};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use unicorn_engine::{HookType, RegisterX86, UcHookId};

/// What to capture.
#[derive(Clone, Debug)]
pub struct Config {
    pub targets: Vec<u32>,
    pub n: usize,
    pub dir: PathBuf,
}

impl Config {
    /// From `RL_CAPTURE`, `RL_CAPTURE_N` and `RL_CAPTURE_DIR`; `None` without `RL_CAPTURE`.
    pub fn from_env() -> Result<Option<Config>, String> {
        let Ok(spec) = std::env::var("RL_CAPTURE") else {
            return Ok(None);
        };
        let list = match spec.strip_prefix('@') {
            Some(f) => std::fs::read_to_string(f).map_err(|e| format!("RL_CAPTURE: {f}: {e}"))?,
            None => spec.replace(',', "\n"),
        };
        let targets = parse_targets(&list)?;
        let n = match std::env::var("RL_CAPTURE_N") {
            Ok(v) => v.parse().map_err(|_| format!("RL_CAPTURE_N: bad number `{v}`"))?,
            Err(_) => 64,
        };
        let dir = std::env::var_os("RL_CAPTURE_DIR").map_or_else(|| PathBuf::from("local/fixtures"), PathBuf::from);
        Ok(Some(Config { targets, n, dir }))
    }
}

/// Addresses, one per line or comma-separated, `0x` optional, `#` starts a comment.
pub fn parse_targets(s: &str) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for t in s.lines().flat_map(|l| l.split('#').next().unwrap_or("").split(',')) {
        let t = t.trim();
        if t.is_empty() {
            continue;
        }
        let h = t.strip_prefix("0x").unwrap_or(t);
        out.push(u32::from_str_radix(h, 16).map_err(|_| format!("bad address `{t}`"))?);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// For every guest byte, the recording sequence number current at its last access and at its
/// last write (0: never), in 4 KiB pages allocated on first touch.
///
/// Recordings start with increasing sequence numbers and the active ones are kept in start
/// order, so an access of a byte last touched at sequence `l` is the first one exactly for the
/// active recordings that started after `l`: a suffix of `Capture::active`.
struct Epochs {
    pages: Vec<Option<Box<[[u32; 2]; 4096]>>>,
}

impl Epochs {
    fn new() -> Epochs {
        Epochs { pages: Vec::new() }
    }

    fn slot(&mut self, x: u32) -> &mut [u32; 2] {
        let p = (x >> 12) as usize;
        if p >= self.pages.len() {
            self.pages.resize_with(p + 1, || None);
        }
        let page = self.pages[p].get_or_insert_with(|| Box::new([[0; 2]; 4096]));
        &mut page[(x & 0xfff) as usize]
    }
}

/// How many recordings at the end of `active` started after sequence number `l`.
fn newer(active: &[Active], l: u32) -> usize {
    active.iter().rev().take_while(|a| a.seq > l).count()
}

struct Active {
    addr: u32,
    call: u64,
    /// Sequence number of this recording (`Capture::seq` at its start).
    seq: u32,
    entry: Regs,
    entry_fpu: Fpu,
    ret: u32,
    /// Bytes read before being written, with their values.
    first: HashMap<u32, u8>,
    written: BTreeSet<u32>,
    host: Vec<HostCall>,
    /// `State::idle_frames` at entry.
    frame: u64,
}

/// How many calls of a function may be abandoned for spanning a game-loop pass ([`idle`]) before
/// it is taken to contain the message pump. The game tick `0x42c868` does it only when it plays a
/// movie.
const MAX_SPANS: u32 = 8;

#[derive(Default)]
struct PerFn {
    calls: u64,
    stride: u64,
    kept: Vec<Fixture>,
    /// Calls that ran across a game-loop pass; after [`MAX_SPANS`] it is not recorded again.
    spans: u32,
}

/// The capture state of a machine (`State::capture`).
pub struct Capture {
    cfg: Config,
    fns: HashMap<u32, PerFn>,
    active: Vec<Active>,
    mem_hooks: Vec<UcHookId>,
    ret_hooks: HashMap<u32, UcHookId>,
    saved: bool,
    /// The CPU was stopped to add or remove the memory hooks; `Machine::step` restarts it.
    restart: bool,
    /// Where capture stopped the CPU (to add or remove the memory hooks): an entry hook there
    /// already ran.
    resumed: Option<u32>,
    /// Recordings started so far.
    seq: u32,
    epochs: Epochs,
    /// What the running import wrote so far (`None`: not collecting).
    host_writes: Option<Vec<(u32, Vec<u8>)>>,
}

impl Capture {
    /// Fixtures kept so far for `addr`, in call order.
    pub fn fixtures(&self, addr: u32) -> &[Fixture] {
        self.fns.get(&addr).map_or(&[], |f| &f.kept)
    }

    /// Calls of `addr` seen so far.
    pub fn calls(&self, addr: u32) -> u64 {
        self.fns.get(&addr).map_or(0, |f| f.calls)
    }

    pub fn recording(&self) -> bool {
        !self.active.is_empty()
    }

    /// An import call made now (from `on_stub`), with what it wrote to guest memory.
    pub fn host_call(&mut self, name: &str, args: &[u32], eax: Option<u32>, wrote: Vec<(u32, Vec<u8>)>, sent: &[u8]) {
        for a in &mut self.active {
            a.host.push(HostCall {
                name: name.to_string(),
                args: args.to_vec(),
                eax,
                wrote: wrote.clone(),
                sent: sent.to_vec(),
            });
        }
    }

    /// Starts collecting what an import writes ([`Capture::host_write`]); `on_stub` calls it
    /// before the import while recording, [`Capture::host_writes`] ends it.
    pub fn collect_host_writes(&mut self) {
        self.host_writes = Some(Vec::new());
    }

    /// An import's write to guest memory (from the machine's write helpers).
    pub fn host_write(&mut self, addr: u32, bytes: &[u8]) {
        if let Some(w) = self.host_writes.as_mut() {
            w.push((addr, bytes.to_vec()));
        }
    }

    /// The writes collected since [`Capture::collect_host_writes`]; stops collecting.
    pub fn host_writes(&mut self) -> Vec<(u32, Vec<u8>)> {
        self.host_writes.take().unwrap_or_default()
    }

    fn keep(&mut self, fx: Fixture) {
        let n = self.cfg.n.max(1);
        let f = self.fns.entry(fx.addr).or_default();
        if !fx.call.is_multiple_of(f.stride.max(1)) {
            return;
        }
        f.kept.push(fx);
        if f.kept.len() > n {
            f.stride = f.stride.max(1) * 2;
            let s = f.stride;
            f.kept.retain(|x| x.call.is_multiple_of(s));
        }
    }

    /// Writes the fixtures to `dir/<addr>/<n>.bin`, replacing that directory's old ones.
    pub fn save(&mut self) -> std::io::Result<()> {
        self.saved = true;
        let mut addrs: Vec<u32> = self.fns.keys().copied().collect();
        addrs.sort_unstable();
        for a in addrs {
            let f = &self.fns[&a];
            let d = self.cfg.dir.join(format!("{a:#x}"));
            std::fs::create_dir_all(&d)?;
            for e in std::fs::read_dir(&d)? {
                let p = e?.path();
                if p.extension().is_some_and(|x| x == "bin") {
                    std::fs::remove_file(p)?;
                }
            }
            for (i, fx) in f.kept.iter().enumerate() {
                std::fs::write(d.join(format!("{i}.bin")), fx.to_bytes())?;
            }
            eprintln!("[capture] {a:#x}: {} fixtures from {} calls", f.kept.len(), f.calls);
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if !self.saved
            && let Err(e) = self.save()
        {
            eprintln!("[capture] cannot write fixtures to {}: {e}", self.cfg.dir.display());
        }
    }
}

/// Installs the entry hooks; call it before the first `emu_start`, after the native ports.
/// Returns the targets that were skipped because a port runs there.
pub fn install(uc: &mut Uc<'_>, cfg: Config) -> Result<Vec<u32>, String> {
    let mut skipped = Vec::new();
    let mut fns = HashMap::new();
    for &a in &cfg.targets {
        if uc.get_data().natives.get(a).is_some() {
            skipped.push(a);
            continue;
        }
        uc.add_code_hook(a.into(), a.into(), move |uc, _, _| on_entry(uc, a))
            .map_err(|e| format!("capture hook at {a:#x}: {e:?}"))?;
        uc.ctl_remove_cache(a.into(), (a + 1).into()).map_err(|e| format!("cache flush at {a:#x}: {e:?}"))?;
        fns.insert(a, PerFn { stride: 1, ..PerFn::default() });
    }
    // A time slice can stop the CPU between a hook and its instruction (`docs/HYBRID.md` §1).
    uc.get_data_mut().native_hooks = true;
    uc.get_data_mut().capture = Some(Box::new(Capture {
        cfg,
        fns,
        active: Vec::new(),
        mem_hooks: Vec::new(),
        ret_hooks: HashMap::new(),
        saved: false,
        restart: false,
        resumed: None,
        seq: 0,
        epochs: Epochs::new(),
        host_writes: None,
    }));
    Ok(skipped)
}

fn on_entry(uc: &mut Uc<'_>, addr: u32) {
    let entry = read_regs(uc);
    let ret = rd32(uc, entry.esp);
    let frame = uc.get_data().idle_frames;
    let Some(c) = uc.get_data_mut().capture.as_mut() else {
        return;
    };
    // The same entry hit again without a call (the instruction capture stopped at, resumed):
    // not a new call. Not a check of ESP against the active recordings: a recording that never
    // sees its return (a shared epilogue entered by a jump, whose `[esp]` is no return address)
    // would hide every later call from the same ESP.
    if c.resumed.take() == Some(addr) {
        return;
    }
    let f = c.fns.entry(addr).or_default();
    let call = f.calls;
    f.calls += 1;
    if f.spans >= MAX_SPANS || !call.is_multiple_of(f.stride.max(1)) || c.active.iter().any(|a| a.addr == addr) {
        return;
    }
    // Read only for a call that is recorded (11 more register reads).
    let entry_fpu = read_fpu(uc);
    let Some(c) = uc.get_data_mut().capture.as_mut() else {
        return;
    };
    c.seq += 1;
    c.active.push(Active {
        addr,
        call,
        seq: c.seq,
        entry,
        entry_fpu,
        ret,
        // The `ret` reads the return address (Unicorn reports no MEM_READ for that pop).
        first: (0..4).map(|i| (entry.esp + i, ret.to_le_bytes()[i as usize])).collect(),
        written: BTreeSet::new(),
        host: Vec::new(),
        frame,
    });
    let need_mem = c.mem_hooks.is_empty();
    let need_ret = !c.ret_hooks.contains_key(&ret);
    if need_mem {
        // Code translated without memory hooks never calls them (accesses that hit the TLB
        // skip them), so the translations are flushed and the CPU restarts at this instruction
        // (`resumed` makes that re-entry a no-op). A nested `emu_start` cannot be
        // restarted: that call is not recorded.
        if uc.get_data().nested_depth > 0 {
            if let Some(c) = uc.get_data_mut().capture.as_mut() {
                c.active.pop();
            }
            return;
        }
        let r = uc.add_mem_hook(HookType::MEM_READ, 1, 0, |uc, _, a, size, _| {
            on_read(uc, a as u32, size);
            true
        });
        let w = uc.add_mem_hook(HookType::MEM_WRITE, 1, 0, |uc, _, a, size, _| {
            on_write(uc, a as u32, size);
            true
        });
        let ids: Vec<UcHookId> = [r, w].into_iter().filter_map(Result::ok).collect();
        if let Some(c) = uc.get_data_mut().capture.as_mut() {
            c.mem_hooks = ids;
            c.restart = true;
            c.resumed = Some(addr);
        }
        let _ = uc.ctl_flush_tb();
        let _ = uc.ctl_flush_tlb();
        let _ = uc.emu_stop();
    }
    if need_ret {
        if let Ok(id) = uc.add_code_hook(ret.into(), ret.into(), move |uc, _, _| on_ret(uc, ret))
            && let Some(c) = uc.get_data_mut().capture.as_mut()
        {
            c.ret_hooks.insert(ret, id);
        }
        let _ = uc.ctl_remove_cache(ret.into(), (ret + 1).into());
    }
}

fn on_read(uc: &mut Uc<'_>, addr: u32, size: usize) {
    // Which bytes are read for the first time by some recording: (offset, recordings).
    let mut fresh: Vec<(u32, usize)> = Vec::new();
    {
        let Some(c) = uc.get_data_mut().capture.as_mut() else {
            return;
        };
        if c.active.is_empty() {
            return;
        }
        for i in 0..size as u32 {
            let e = c.epochs.slot(addr.wrapping_add(i));
            let k = newer(&c.active, e[0]);
            e[0] = c.seq;
            if k > 0 {
                fresh.push((i, k));
            }
        }
    }
    if fresh.is_empty() {
        return;
    }
    let mut buf = vec![0u8; size];
    if uc.mem_read(addr.into(), &mut buf).is_err() {
        return;
    }
    let Some(c) = uc.get_data_mut().capture.as_mut() else {
        return;
    };
    let n = c.active.len();
    for &(i, k) in &fresh {
        let x = addr.wrapping_add(i);
        // Not accessed since these recordings started, so not written in them either.
        for a in &mut c.active[n - k..] {
            a.first.entry(x).or_insert(buf[i as usize]);
        }
    }
}

/// An import is about to read guest memory.
pub(crate) fn host_read(uc: &mut Uc<'_>, addr: u32, size: usize) {
    on_read(uc, addr, size);
}

fn on_write(uc: &mut Uc<'_>, addr: u32, size: usize) {
    let Some(c) = uc.get_data_mut().capture.as_mut() else {
        return;
    };
    if c.active.is_empty() {
        return;
    }
    let n = c.active.len();
    for i in 0..size as u32 {
        let x = addr.wrapping_add(i);
        let e = c.epochs.slot(x);
        let k = newer(&c.active, e[1]);
        // A write is an access too: a later read of the byte is not a first read.
        *e = [c.seq; 2];
        for a in &mut c.active[n - k..] {
            a.written.insert(x);
        }
    }
}

/// Starts recording a call of `addr` that its caller makes itself, with the CPU set up at the
/// entry and not running ([`crate::synthetic`]). [`end`] finishes the recording. The memory hooks
/// stay on from the first one to the last.
pub fn begin(uc: &mut Uc<'_>, addr: u32) -> Result<(), String> {
    let entry = read_regs(uc);
    let entry_fpu = read_fpu(uc);
    let ret = rd32(uc, entry.esp);
    if uc.get_data().capture.as_ref().is_some_and(|c| c.mem_hooks.is_empty()) {
        let hooks = [
            uc.add_mem_hook(HookType::MEM_READ, 1, 0, |uc, _, a, size, _| {
                on_read(uc, a as u32, size);
                true
            }),
            uc.add_mem_hook(HookType::MEM_WRITE, 1, 0, |uc, _, a, size, _| {
                on_write(uc, a as u32, size);
                true
            }),
        ];
        for h in hooks {
            let id = h.map_err(|e| format!("memory hook: {e:?}"))?;
            if let Some(c) = uc.get_data_mut().capture.as_mut() {
                c.mem_hooks.push(id);
            }
        }
        uc.ctl_flush_tb().map_err(|e| format!("flush: {e:?}"))?;
        uc.ctl_flush_tlb().map_err(|e| format!("flush: {e:?}"))?;
    }
    let c = uc.get_data_mut().capture.as_mut().ok_or("capture is not installed")?;
    c.seq += 1;
    let call = c.seq.into();
    c.active.push(Active {
        addr,
        call,
        seq: c.seq,
        entry,
        entry_fpu,
        ret,
        first: (0..4).map(|i| (entry.esp + i, ret.to_le_bytes()[i as usize])).collect(),
        written: BTreeSet::new(),
        host: Vec::new(),
        frame: 0,
    });
    Ok(())
}

/// Ends the recording [`begin`] started: the fixture, if the call returned to its caller.
pub fn end(uc: &mut Uc<'_>) -> Option<Fixture> {
    let exit = read_regs(uc);
    let eip = reg(uc, RegisterX86::EIP);
    let a = uc.get_data_mut().capture.as_mut()?.active.pop()?;
    (eip == a.ret && exit.esp > a.entry.esp).then(|| fixture(uc, a, exit, eip))
}

/// The fixture of a recording whose call has just returned to `at`.
fn fixture(uc: &Uc<'_>, a: Active, exit: Regs, at: u32) -> Fixture {
    let exit_fpu = read_fpu(uc);
    let mut writes = Vec::with_capacity(a.written.len());
    for x in &a.written {
        let mut b = [0u8];
        let _ = uc.mem_read((*x).into(), &mut b);
        writes.push((*x, b[0]));
    }
    let mut reads: Vec<(u32, u8)> = a.first.into_iter().collect();
    reads.sort_unstable();
    Fixture {
        addr: a.addr,
        call: a.call,
        entry: a.entry,
        exit,
        exit_eip: at,
        fpu: Some([a.entry_fpu, exit_fpu]),
        reads: runs(reads),
        writes: runs(writes),
        host: a.host,
    }
}

/// The CPU stopped at `at`, a return address no instruction runs at (the trap of
/// [`crate::debug::call_guest`]): ends the recordings returning there, as their `ret` hook would.
pub fn returned(uc: &mut Uc<'_>, at: u32) {
    on_ret(uc, at);
    take_restart(uc);
}

fn on_ret(uc: &mut Uc<'_>, at: u32) {
    let exit = read_regs(uc);
    let ends = |a: &Active| a.ret == at && exit.esp > a.entry.esp;
    let Some(c) = uc.get_data().capture.as_ref() else {
        return;
    };
    if !c.active.iter().any(ends) {
        return;
    }
    // Every recording returning here, innermost first: two share a return when one is entered
    // by a jump or a fall-through from the other (`0x467ecb` runs into the bare `ret` at
    // `0x467ef3`, a target of its own), and both end at this `ret`. Any recording inside one
    // that never returned (a longjmp past them) is dropped.
    let mut ended = false;
    loop {
        let Some(c) = uc.get_data_mut().capture.as_mut() else {
            return;
        };
        let Some(i) = c.active.iter().rposition(ends) else {
            break;
        };
        let mut done: Vec<Active> = c.active.drain(i..).collect();
        let a = done.swap_remove(0);
        let fx = fixture(uc, a, exit, at);
        if let Some(c) = uc.get_data_mut().capture.as_mut() {
            c.keep(fx);
        }
        ended = true;
    }
    // The last recording ended: stop so that `Machine::step` removes the memory hooks and
    // the game runs at full speed until the next one (same step, `take_restart`).
    let nested = uc.get_data().nested_depth > 0;
    if let Some(c) = uc.get_data_mut().capture.as_mut()
        && ended
        && c.active.is_empty()
        && !c.mem_hooks.is_empty()
        && !nested
    {
        c.restart = true;
        c.resumed = Some(at);
    } else {
        return;
    }
    let _ = uc.emu_stop();
}

/// Whether capture stopped the CPU to add or remove its memory hooks (cleared): the caller
/// restarts it at EIP without ending the step. Removes the hooks when no recording is active.
pub fn take_restart(uc: &mut Uc<'_>) -> bool {
    let r = uc.get_data_mut().capture.as_mut().is_some_and(|c| std::mem::take(&mut c.restart));
    if r && uc.get_data().capture.as_ref().is_some_and(|c| c.active.is_empty() && !c.mem_hooks.is_empty()) {
        idle(uc);
        let _ = uc.ctl_flush_tlb();
    }
    r
}

/// Between time slices: removes the memory hooks when no recording is active and the return
/// hooks no active recording waits on. Hooks cannot be removed from inside a hook (the Unicorn
/// binding drops the running closure).
///
/// A recording that has seen a game-loop pass end (an empty message poll) is abandoned: such a
/// function contains the main loop, its call would last until the mission or the session ends,
/// and while it is active every memory access of the game goes through the hooks (this was the
/// "stall" of capturing every function in P2-05).
pub fn idle(uc: &mut Uc<'_>) {
    let frame = uc.get_data().idle_frames;
    let Some(c) = uc.get_data_mut().capture.as_mut() else {
        return;
    };
    let spanning: Vec<(u32, u64, usize)> =
        c.active.iter().filter(|a| a.frame < frame).map(|a| (a.addr, a.call, a.first.len())).collect();
    for (addr, call, reads) in spanning {
        eprintln!("[capture] {addr:#x}: call {call} spans a game-loop pass ({reads} bytes read so far), not recorded");
        c.active.retain(|a| a.addr != addr);
        if let Some(f) = c.fns.get_mut(&addr) {
            f.spans += 1;
        }
    }
    let mut drop: Vec<UcHookId> = Vec::new();
    if c.active.is_empty() {
        drop.append(&mut c.mem_hooks);
    }
    let waiting: BTreeSet<u32> = c.active.iter().map(|a| a.ret).collect();
    c.ret_hooks.retain(|r, id| {
        let keep = waiting.contains(r);
        if !keep {
            drop.push(*id);
        }
        keep
    });
    for id in drop {
        let _ = uc.remove_hook(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::testing::machine_with;
    use crate::pe::testing::slot;
    use rl_game::difftest::{Options, run};
    use rl_game::port::{Ctx, Mem, Selection, guard, port};
    use rl_mem::x86::flags;

    const F: u32 = 0x401100;
    const G: u32 = 0x401200;
    const VAR: u32 = 0x403000;

    /// `push ebx; mov ebx, [VAR]; add eax, ebx; mov [VAR], eax; pop ebx; ret`.
    const F_CODE: [u8; 16] =
        [0x53, 0x8b, 0x1d, 0x00, 0x30, 0x40, 0x00, 0x01, 0xd8, 0xa3, 0x00, 0x30, 0x40, 0x00, 0x5b, 0xc3];

    #[port(0x401100, abi = "eax=a:u32 -> eax, flags", check = guard(F_CODE.split_at(8).0))]
    fn f_twin(ctx: &mut Ctx, a: u32) -> (u32, u32) {
        let m = ctx.rd32(VAR);
        let r = a.wrapping_add(m);
        ctx.wr32(VAR, r);
        (r, flags::add32(a, m))
    }

    /// Calls F with EAX = 5, 4, 3, 2, 1, then G (GetTickCount), then exits.
    fn program() -> Vec<u8> {
        let mut c = vec![0xb9, 5, 0, 0, 0]; // mov ecx, 5
        let top = c.len();
        c.extend([0x51, 0x89, 0xc8, 0xe8]); // push ecx; mov eax, ecx; call F
        c.extend(F.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        c.extend([0x59, 0x49, 0x75]); // pop ecx; dec ecx; jnz top
        c.push((top as i32 - c.len() as i32 - 1) as u8);
        c.push(0xe8);
        c.extend(G.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        c.extend([0x6a, 0x00, 0xff, 0x15]);
        c.extend(slot(0).to_le_bytes());
        c.resize(0x300, 0x90);
        c[(F - 0x401000) as usize..][..F_CODE.len()].copy_from_slice(&F_CODE);
        let mut g = vec![0xff, 0x15];
        g.extend(slot(1).to_le_bytes());
        g.push(0xc3);
        c[(G - 0x401000) as usize..][..g.len()].copy_from_slice(&g);
        c
    }

    fn captured(n: usize) -> crate::machine::Machine {
        let mut m = machine_with(&program(), &["ExitProcess", "GetTickCount"], &Selection::none());
        m.uc.mem_write(VAR.into(), &100u32.to_le_bytes()).unwrap();
        let dir = std::env::temp_dir().join(format!("rl-capture-test-{}-{n}", std::process::id()));
        install(&mut m.uc, Config { targets: vec![F, G], n, dir }).unwrap();
        for _ in 0..100 {
            if let Some(code) = m.step(0).unwrap() {
                assert_eq!(code, 0);
                return m;
            }
        }
        panic!("did not exit");
    }

    #[test]
    fn records_reads_writes_and_registers() {
        let m = captured(64);
        let c = m.uc.get_data().capture.as_ref().unwrap();
        assert_eq!(c.calls(F), 5);
        let fx = c.fixtures(F);
        assert_eq!(fx.len(), 5);
        let f0 = &fx[0];
        assert_eq!((f0.entry.eax, f0.exit.eax), (5, 105));
        assert_eq!(f0.exit.esp, f0.entry.esp + 4);
        let esp = f0.entry.esp;
        // The return address and VAR were read; EBX's save slot was written first.
        assert_eq!(f0.reads, [(VAR, 100u32.to_le_bytes().to_vec()), (esp, f0.exit_eip.to_le_bytes().to_vec())]);
        assert_eq!(f0.writes, [(VAR, 105u32.to_le_bytes().to_vec()), (esp - 4, f0.entry.ebx.to_le_bytes().to_vec())]);
        assert_eq!(fx[1].reads[0].1, 105u32.to_le_bytes());
        assert!(f0.host.is_empty());
        let g = &c.fixtures(G)[0];
        assert_eq!(g.host.len(), 1);
        assert_eq!(g.host[0].name, "GetTickCount");
        assert_eq!(g.host[0].eax, Some(g.exit.eax));
        assert!(!c.recording());
        assert!(c.mem_hooks.is_empty() && c.ret_hooks.is_empty(), "hooks removed when idle");
    }

    #[test]
    fn import_writes_are_collected_only_while_asked() {
        let mut m = captured(64);
        let c = m.uc.get_data_mut().capture.as_mut().unwrap();
        c.host_write(0x10, &[1]);
        assert!(c.host_writes().is_empty());
        c.collect_host_writes();
        c.host_write(0x10, &[1, 2]);
        crate::machine::wr32(&mut m.uc, VAR, 7);
        let c = m.uc.get_data_mut().capture.as_mut().unwrap();
        assert_eq!(c.host_writes(), [(0x10, vec![1, 2]), (VAR, 7u32.to_le_bytes().to_vec())]);
        assert!(c.host_writes().is_empty());
    }

    /// A function that polls an empty message queue (a game-loop pass ends inside it) is not
    /// recorded; the memory hooks go away with it. After [`MAX_SPANS`] such calls it is not tried.
    #[test]
    fn calls_spanning_a_game_loop_pass_are_dropped() {
        const H: u32 = 0x401100;
        let mut c = Vec::new();
        for _ in 0..MAX_SPANS + 1 {
            c.push(0xe8); // call H
            c.extend(H.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        }
        c.extend([0x6a, 0x00, 0xff, 0x15]); // push 0; call [ExitProcess]
        c.extend(slot(0).to_le_bytes());
        c.resize(0x100, 0x90);
        c.extend([0x6a, 0x01, 0x6a, 0x00, 0x6a, 0x00, 0x6a, 0x00, 0x68]); // PeekMessageA(VAR, 0, 0, 0, 1)
        c.extend(VAR.to_le_bytes());
        c.extend([0xff, 0x15]);
        c.extend(slot(1).to_le_bytes());
        c.push(0xc3);
        let mut m = machine_with(&c, &["ExitProcess", "PeekMessageA"], &Selection::none());
        let dir = std::env::temp_dir().join(format!("rl-capture-span-{}", std::process::id()));
        install(&mut m.uc, Config { targets: vec![H], n: 8, dir }).unwrap();
        assert!((0..100).any(|_| m.step(0).unwrap().is_some()), "exits");
        let c = m.uc.get_data().capture.as_ref().unwrap();
        assert_eq!((c.calls(H), c.fixtures(H).len()), (MAX_SPANS as u64 + 1, 0));
        assert_eq!((c.seq, c.fns[&H].spans), (MAX_SPANS, MAX_SPANS), "the last call was not tried");
        assert!(!c.recording() && c.mem_hooks.is_empty());
        assert_eq!(m.uc.get_data().idle_frames, u64::from(MAX_SPANS) + 1);
    }

    /// H reads VAR, then calls F (which reads and writes it): both recordings see F's accesses,
    /// and F logs VAR as its own first read although H touched it before.
    #[test]
    fn nested_recordings_each_log_their_first_accesses() {
        const H: u32 = 0x401280;
        let mut c = vec![0xb8, 7, 0, 0, 0, 0xe8]; // mov eax, 7; call H
        c.extend(H.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        c.extend([0x6a, 0x00, 0xff, 0x15]);
        c.extend(slot(0).to_le_bytes());
        c.resize(0x300, 0x90);
        c[(F - 0x401000) as usize..][..F_CODE.len()].copy_from_slice(&F_CODE);
        let mut h = vec![0x8b, 0x0d]; // mov ecx, [VAR]; call F; ret
        h.extend(VAR.to_le_bytes());
        h.push(0xe8);
        h.extend(F.wrapping_sub(H + h.len() as u32 + 4).to_le_bytes());
        h.push(0xc3);
        c[(H - 0x401000) as usize..][..h.len()].copy_from_slice(&h);
        let mut m = machine_with(&c, &["ExitProcess"], &Selection::none());
        m.uc.mem_write(VAR.into(), &100u32.to_le_bytes()).unwrap();
        let dir = std::env::temp_dir().join(format!("rl-capture-nested-{}", std::process::id()));
        install(&mut m.uc, Config { targets: vec![F, H], n: 8, dir }).unwrap();
        assert!((0..100).any(|_| m.step(0).unwrap().is_some()), "exits");
        let c = m.uc.get_data().capture.as_ref().unwrap();
        let (f, h) = (&c.fixtures(F)[0], &c.fixtures(H)[0]);
        let var = (VAR, 100u32.to_le_bytes().to_vec());
        assert!(f.reads.contains(&var) && h.reads.contains(&var), "{:?} {:?}", f.reads, h.reads);
        let out = (VAR, 107u32.to_le_bytes().to_vec());
        assert!(f.writes.contains(&out) && h.writes.contains(&out));
        // H's call pushed F's return address: a write of H, a read (by `ret`) of F.
        let fesp = f.entry.esp;
        assert!(h.writes.iter().any(|(a, v)| *a <= fesp && fesp + 4 <= a + v.len() as u32));
        assert!(f.reads.iter().any(|(a, _)| *a == fesp));
        std::fs::remove_dir_all(&c.cfg.dir).ok();
    }

    /// A falls through into B, a bare `ret` that is a target too (`0x467ecb` and `0x467ef3` in
    /// the exe): both recordings end at that `ret`. Before P2-06c only B's did, A's stayed
    /// active and A's next calls from the same ESP were not counted.
    #[test]
    fn recordings_sharing_a_ret_all_end() {
        const A: u32 = 0x401100;
        const B: u32 = 0x401102;
        let mut c = Vec::new();
        for _ in 0..3 {
            c.push(0xe8); // call A
            c.extend(A.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        }
        c.extend([0x6a, 0x00, 0xff, 0x15]); // push 0; call [ExitProcess]
        c.extend(slot(0).to_le_bytes());
        c.resize(0x100, 0x90);
        c.extend([0x53, 0x5b, 0xc3]); // A: push ebx; pop ebx; B: ret
        let mut m = machine_with(&c, &["ExitProcess"], &Selection::none());
        let dir = std::env::temp_dir().join(format!("rl-capture-shared-ret-{}", std::process::id()));
        install(&mut m.uc, Config { targets: vec![A, B], n: 8, dir }).unwrap();
        assert!((0..100).any(|_| m.step(0).unwrap().is_some()), "exits");
        let c = m.uc.get_data().capture.as_ref().unwrap();
        assert_eq!((c.calls(A), c.fixtures(A).len()), (3, 3));
        assert_eq!((c.calls(B), c.fixtures(B).len()), (3, 3));
        assert!(!c.recording() && c.mem_hooks.is_empty());
        let (a, b) = (&c.fixtures(A)[0], &c.fixtures(B)[0]);
        assert_eq!((a.exit, a.exit_eip), (b.exit, b.exit_eip));
        assert_eq!(a.entry.esp, b.entry.esp);
    }

    /// E is a shared epilogue entered by a jump (`0x445f27` in the exe): `[esp]` holds a saved
    /// register, not a return address, so its recording never ends. Later calls from the same
    /// ESP are still counted (before P2-06c an ESP check hid them).
    #[test]
    fn calls_after_a_recording_that_never_returns_are_counted() {
        const A: u32 = 0x401100;
        const E: u32 = 0x401103;
        let mut c = Vec::new();
        for _ in 0..3 {
            c.push(0xe8); // call A
            c.extend(A.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        }
        c.extend([0x6a, 0x00, 0xff, 0x15]); // push 0; call [ExitProcess]
        c.extend(slot(0).to_le_bytes());
        c.resize(0x100, 0x90);
        c.extend([0x53, 0xeb, 0x00, 0x5b, 0xc3]); // A: push ebx; jmp E; E: pop ebx; ret
        let mut m = machine_with(&c, &["ExitProcess"], &Selection::none());
        let dir = std::env::temp_dir().join(format!("rl-capture-epilogue-{}", std::process::id()));
        install(&mut m.uc, Config { targets: vec![E], n: 8, dir }).unwrap();
        assert!((0..100).any(|_| m.step(0).unwrap().is_some()), "exits");
        let c = m.uc.get_data().capture.as_ref().unwrap();
        assert_eq!((c.calls(E), c.fixtures(E).len()), (3, 0));
    }

    /// Adding and removing the memory hooks stops the CPU, but within a step: replayed input is
    /// keyed by step, so capture must not change how many there are.
    #[test]
    fn capture_does_not_add_steps() {
        let steps = |capture: bool| {
            let mut m = machine_with(&program(), &["ExitProcess", "GetTickCount"], &Selection::none());
            if capture {
                let dir = std::env::temp_dir().join(format!("rl-capture-steps-{}", std::process::id()));
                install(&mut m.uc, Config { targets: vec![F, G], n: 8, dir }).unwrap();
            }
            (1..100).find(|_| m.step(0).unwrap().is_some()).expect("exits")
        };
        assert_eq!(steps(true), steps(false));
    }

    #[test]
    fn kept_calls_are_spread_over_the_session() {
        let m = captured(2);
        let c = m.uc.get_data().capture.as_ref().unwrap();
        let calls: Vec<u64> = c.fixtures(F).iter().map(|f| f.call).collect();
        assert_eq!(calls, [0, 4]);
    }

    #[test]
    fn captured_calls_pass_the_difftest_and_a_broken_twin_fails() {
        let m = captured(64);
        let c = m.uc.get_data().capture.as_ref().unwrap();
        let p = rl_game::port::find(F).unwrap();
        for fx in c.fixtures(F) {
            let r = run(p, fx, &Options::default());
            assert!(r.passed(), "{r}");
        }
        let mut bad = c.fixtures(F)[2].clone();
        bad.writes[0].1[0] ^= 1;
        let r = run(p, &bad, &Options::default());
        assert_eq!(r.writes.len(), 1, "{r}");
    }

    #[test]
    fn fixtures_are_written_on_drop() {
        let m = captured(3);
        let dir = m.uc.get_data().capture.as_ref().unwrap().cfg.dir.clone();
        drop(m);
        let f = std::fs::read(dir.join("0x401100").join("1.bin")).unwrap();
        assert_eq!(Fixture::from_bytes(&f).unwrap().addr, F);
        assert!(dir.join("0x401200").join("0.bin").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn targets_parse() {
        assert_eq!(parse_targets("0x10, 20\n# c\n0x10 # again\n"), Ok(vec![0x10, 0x20]));
        assert!(parse_targets("zz").is_err());
    }
}
