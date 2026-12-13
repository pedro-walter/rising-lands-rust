//! Native replacements of guest functions: installs the `#[port]` registry
//! (`rl_game::port::PORTS`) as code hooks, and nested guest calls from native code.
//!
//! The mechanism is the one P2-01 measured (`docs/HYBRID.md`): a code hook at the entry
//! stops the CPU before the first instruction and records the port (`State::pending_port`);
//! whoever started the CPU ([`crate::machine::Machine::step`], [`call_guest`]) then runs the
//! Rust function with [`run_pending_port`], which writes its outputs, pops the return address
//! and `ret N` bytes and sets EIP, and starts the CPU again there. The original bytes stay in
//! place. Machines with hooks refuse time slices (§1).
//!
//! Native code never runs inside the hook itself: a nested `emu_start` from there can fill
//! Unicorn's code buffer, and the flush that follows frees the translated block the hook was
//! called from, so returning into it jumps into freed code (the P3-C3 crash). With the port
//! run after the CPU has stopped, no translated block is live while native code runs, and
//! every `emu_start` is a top-level one.

use crate::machine::{AsCore, Uc, rd32, reg, set_reg, wr32};
use rl_game::port::{Backend, Ctx, F80, Fpu, GUARD_LEN, PORTS, Port, Regs, Selection, esp_trace};
use std::collections::HashMap;
use unicorn_engine::RegisterX86;

/// Return address pushed for [`call_guest`]. It is in the zero-filled pages after the image
/// (mapped by `Machine::new`), outside the stub hooks, and never executed: `emu_start` stops
/// when EIP reaches it.
pub const NESTED_RET: u32 = rl_game::port::RET_SENTINEL;

/// Deepest allowed nesting of [`call_guest`]. Unicorn 2.1.5 keeps 64 `jmp_buf`s, but raises
/// its nesting level a second time while translating, so the 64th nested `emu_start`
/// overruns them and crashes the process (62 nested calls were seen to work).
pub const MAX_NESTED: u32 = 60;

/// Why a nested guest call did not complete.
#[derive(Debug, PartialEq, Eq)]
pub enum NestedError {
    /// Unicorn reported an error (fault, unmapped memory, ...).
    Fault { error: String, eip: u32 },
    /// The callee reached something that must yield to the driver in `Machine::step`
    /// (message pump, `GetAsyncKeyState != 0`, `ExitProcess`, window procedure or DirectPlay
    /// callback). The action stays in `State::pending`; the callee is suspended at `eip`
    /// and cannot be finished from inside the hook.
    Yielded { eip: u32 },
    /// The CPU stopped with no action and EIP short of the return: the outer `step` time slice
    /// expired (or a hook called `emu_stop`). Unicorn returns Ok in that case.
    Interrupted { eip: u32 },
    /// [`MAX_NESTED`] calls are already in progress; the callee was not started.
    TooDeep { depth: u32 },
    /// A nested call inside this one failed earlier (`State::nested_failure`), even if the
    /// hook that saw the error carried on.
    Poisoned { first: String },
    /// `RL_NO_GUEST=1` ([`State::no_guest`](crate::machine::State::no_guest)): no guest code may run.
    NoGuest { target: u32 },
}

/// With `RL_NO_GUEST=1` ([`State::no_guest`](crate::machine::State::no_guest)), an error unless starting
/// the CPU at `pc` runs no guest instruction: `pc` is an installed port (its entry hook stops the CPU
/// first) or `until` (where the CPU stops at once). The dry run of the flat machine's `call_guest`.
/// The error is fatal: it is recorded in `State::nested_failure`, which stops the machine.
pub fn check_start(uc: &mut Uc<'_>, pc: u32, until: u32) -> Result<(), String> {
    let s = uc.get_data_mut();
    if !s.no_guest || pc == until || s.natives.get(pc).is_some() {
        return Ok(());
    }
    let e = format!("RL_NO_GUEST: guest code would run at {pc:#x}");
    s.nested_failure.get_or_insert_with(|| e.clone());
    Err(e)
}

/// Calls the guest function `target` from inside a code hook (a nested `emu_start`) with the
/// given stack arguments; registers are passed by the caller with `set_reg` beforehand.
/// Returns EAX once the callee has returned to [`NESTED_RET`].
///
/// The frame is pushed below the current ESP, so the outer call frame stays intact, and ESP is
/// restored on success. A bare nested `emu_start` returns Ok even when the callee did not
/// finish; this checks EIP and `State::pending` instead. Every error leaves the guest in the
/// state of a half-run callee and is recorded in `State::nested_failure`, which makes every
/// enclosing `call_guest` and [`crate::machine::Machine::step`] fail too.
pub fn call_guest(uc: &mut Uc<'_>, target: u32, args: &[u32]) -> Result<u32, NestedError> {
    if let Some(first) = &uc.get_data().nested_failure {
        return Err(NestedError::Poisoned { first: first.clone() });
    }
    if uc.get_data().no_guest {
        return Err(fail(uc, NestedError::NoGuest { target }));
    }
    let depth = uc.get_data().nested_depth;
    if depth >= MAX_NESTED {
        return Err(fail(uc, NestedError::TooDeep { depth }));
    }
    let esp0 = push_call(uc, args);
    uc.get_data_mut().nested_depth = depth + 1;
    let r = emu_run(uc, target, NESTED_RET);
    uc.get_data_mut().nested_depth = depth;
    let eip = reg(uc, RegisterX86::EIP);
    if let Err(e) = r {
        return Err(fail(uc, NestedError::Fault { error: format!("{e:?}"), eip }));
    }
    if let Some(first) = &uc.get_data().nested_failure {
        return Err(NestedError::Poisoned { first: first.clone() });
    }
    if uc.get_data().pending.is_some() {
        return Err(fail(uc, NestedError::Yielded { eip }));
    }
    if eip != NESTED_RET {
        return Err(fail(uc, NestedError::Interrupted { eip }));
    }
    // Callee-pop (`ret N`) functions have already removed their arguments; cdecl ones have not.
    set_reg(uc, RegisterX86::ESP, esp0);
    Ok(reg(uc, RegisterX86::EAX))
}

/// Pushes the stack arguments and [`NESTED_RET`] of a guest call. Returns ESP before it.
pub(crate) fn push_call(uc: &mut Uc<'_>, args: &[u32]) -> u32 {
    let esp0 = reg(uc, RegisterX86::ESP);
    let mut esp = esp0;
    for a in args.iter().rev() {
        esp -= 4;
        wr32(uc, esp, *a);
    }
    esp -= 4;
    wr32(uc, esp, NESTED_RET);
    set_reg(uc, RegisterX86::ESP, esp);
    esp0
}

/// Records the first nested-call failure (sticky) and returns the error.
pub(crate) fn fail(uc: &mut Uc<'_>, e: NestedError) -> NestedError {
    let s = &mut uc.get_data_mut().nested_failure;
    if s.is_none() {
        *s = Some(format!("{e:?}"));
    }
    e
}

/// Installs a native replacement hook at `addr`, drops the cached translation there and marks
/// the machine as having native hooks (no time slices, `docs/HYBRID.md` §1). Every native
/// replacement must be installed through this, so that `State::native_hooks` is set.
pub fn add_native_hook<'a, F>(uc: &mut Uc<'a>, addr: u32, hook: F) -> Result<(), String>
where
    F: FnMut(&mut Uc<'_>, u64, u32) + 'a,
{
    uc.add_code_hook(addr.into(), addr.into(), hook).map_err(|e| format!("code hook at {addr:#x}: {e:?}"))?;
    uc.ctl_remove_cache(addr.into(), (addr + 1).into()).map_err(|e| format!("cache flush at {addr:#x}: {e:?}"))?;
    uc.get_data_mut().native_hooks = true;
    Ok(())
}

/// The ports installed on a machine (`State::natives`).
#[derive(Default)]
pub struct Natives {
    ports: Vec<&'static Port>,
    by_addr: HashMap<u32, usize>,
    /// Calls per port, when `RL_NATIVE_LOG=1`; printed when the machine is dropped.
    calls: Option<Vec<u64>>,
}

impl Natives {
    pub fn ports(&self) -> &[&'static Port] {
        &self.ports
    }

    pub fn get(&self, addr: u32) -> Option<&'static Port> {
        self.by_addr.get(&addr).map(|i| self.ports[*i])
    }

    /// Calls counted per installed port (with `RL_NATIVE_LOG=1`).
    pub fn calls(&self) -> Option<Vec<(&'static Port, u64)>> {
        self.calls.as_ref().map(|c| self.ports.iter().copied().zip(c.iter().copied()).collect())
    }

    pub(crate) fn count(&mut self, addr: u32) {
        if let (Some(c), Some(i)) = (&mut self.calls, self.by_addr.get(&addr)) {
            c[*i] += 1;
        }
    }
}

impl Drop for Natives {
    fn drop(&mut self) {
        if esp_trace::enabled()
            && let Some(dir) = std::env::var_os("RL_USERDIR")
        {
            let _ = std::fs::write(std::path::Path::new(&dir).join("esp_trace.txt"), esp_trace::dump());
        }
        if let Some(mut calls) = self.calls() {
            calls.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.addr.cmp(&b.0.addr)));
            eprintln!("[native] calls per function:");
            for (p, n) in calls {
                eprintln!("[native] {:#x} {n:>12} {}", p.addr, p.name);
            }
        }
    }
}

/// What [`install`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Installed {
    pub installed: Vec<u32>,
    /// Enabled ports whose [`Port::check`] did not match the code at their address.
    pub skipped: Vec<u32>,
}

/// `RL_NATIVE` (default `all`); unknown entries are an error.
pub fn selection_from_env() -> Result<Selection, String> {
    let s = std::env::var("RL_NATIVE").unwrap_or_default();
    let sel = Selection::parse(&s).map_err(|e| format!("RL_NATIVE: {e}"))?;
    let bad = sel.unmatched(&PORTS);
    if !bad.is_empty() {
        return Err(format!("RL_NATIVE: no ported function matches {}", bad.join(", ")));
    }
    Ok(sel)
}

/// Whether `RL_NATIVE_LOG=1` asks for per-function call counts.
pub fn log_from_env() -> bool {
    std::env::var_os("RL_NATIVE_LOG").is_some_and(|v| v == "1")
}

/// Installs a hook for every port that `sel` enables and whose guard matches the code at its
/// address. Call it once, before the first `emu_start`; it replaces `State::natives`.
pub fn install(uc: &mut Uc<'_>, sel: &Selection, log: bool) -> Result<Installed, String> {
    let mut ports: Vec<&'static Port> = PORTS.iter().collect();
    ports.sort_by_key(|p| p.addr);
    if let Some(w) = ports.windows(2).find(|w| w[0].addr == w[1].addr) {
        return Err(format!("two ports at {:#x}: {} and {}", w[0].addr, w[0].name, w[1].name));
    }
    let mut done = Installed::default();
    let mut natives = Natives::default();
    for p in ports.into_iter().filter(|p| sel.enabled(p)) {
        let mut code = [0u8; GUARD_LEN];
        let readable = uc.mem_read(p.addr.into(), &mut code).is_ok();
        if p.check.is_some_and(|c| !readable || rl_game::port::guard(&code) != c) {
            done.skipped.push(p.addr);
            continue;
        }
        natives.by_addr.insert(p.addr, natives.ports.len());
        natives.ports.push(p);
        done.installed.push(p.addr);
    }
    if log {
        natives.calls = Some(vec![0; natives.ports.len()]);
    }
    let list: Vec<&'static Port> = natives.ports.clone();
    uc.get_data_mut().natives = natives;
    for p in list {
        add_native_hook(uc, p.addr, move |uc, _, _| request_port(uc, p))?;
    }
    if std::env::var_os("RL_ESP_TRACE").is_some_and(|v| v == "1") {
        // The enabled ports record themselves; the others are traced in the guest.
        esp_trace::enable();
        for p in PORTS.iter().filter(|p| !done.installed.contains(&p.addr)) {
            let addr = p.addr;
            uc.add_code_hook(addr.into(), addr.into(), move |uc, _, _| {
                esp_trace::record(addr, reg(uc, RegisterX86::ESP))
            })
            .map_err(|e| format!("code hook at {addr:#x}: {e:?}"))?;
        }
        // A returned guest call stops being anyone's caller (a `ret` always ends a block).
        uc.add_block_hook(1, 0, |uc, _, _| esp_trace::block(reg(uc, RegisterX86::ESP)))
            .map_err(|e| format!("block hook: {e:?}"))?;
    }
    if log {
        eprintln!("[native] {} installed, {} skipped (code differs):", done.installed.len(), done.skipped.len());
        for a in &done.skipped {
            eprintln!("[native] skipped {a:#x} {}", rl_game::port::find(*a).map_or("", |p| p.name));
        }
    }
    Ok(done)
}

const REG_LIST: [RegisterX86; 9] = [
    RegisterX86::EAX,
    RegisterX86::EBX,
    RegisterX86::ECX,
    RegisterX86::EDX,
    RegisterX86::ESI,
    RegisterX86::EDI,
    RegisterX86::EBP,
    RegisterX86::ESP,
    RegisterX86::EFLAGS,
];

fn as_array(r: &Regs) -> [u32; 9] {
    [r.eax, r.ebx, r.ecx, r.edx, r.esi, r.edi, r.ebp, r.esp, r.eflags]
}

pub fn read_regs(uc: &Uc<'_>) -> Regs {
    let v = REG_LIST.map(|r| reg(uc, r));
    Regs { eax: v[0], ebx: v[1], ecx: v[2], edx: v[3], esi: v[4], edi: v[5], ebp: v[6], esp: v[7], eflags: v[8] }
}

/// Writes `regs` to the CPU; with `old`, only the registers that differ from it.
pub fn write_regs(uc: &mut Uc<'_>, regs: &Regs, old: Option<&Regs>) {
    let new = as_array(regs);
    let old = old.map(as_array);
    for (i, r) in REG_LIST.iter().enumerate() {
        if old.is_none_or(|o| o[i] != new[i]) {
            set_reg(uc, *r, new[i]);
        }
    }
}

const ST_REGS: [RegisterX86; 8] = [
    RegisterX86::ST0,
    RegisterX86::ST1,
    RegisterX86::ST2,
    RegisterX86::ST3,
    RegisterX86::ST4,
    RegisterX86::ST5,
    RegisterX86::ST6,
    RegisterX86::ST7,
];

/// The x87 state. Unicorn reads registers by stack position (ST*i*); [`Fpu`] holds them by
/// physical number, R(TOP + *i*).
pub fn read_fpu(uc: &Uc<'_>) -> Fpu {
    let w = |r| uc.reg_read(r).unwrap() as u16;
    let sw = w(RegisterX86::FPSW);
    let mut f =
        Fpu { cw: w(RegisterX86::FPCW), sw, empty: Fpu::empty_of_tags(w(RegisterX86::FPTAG)), ..Fpu::default() };
    for (i, r) in ST_REGS.iter().enumerate() {
        let b = uc.reg_read_long(*r).unwrap();
        f.set_st(i, F80::from_le_bytes(b[..10].try_into().unwrap()));
    }
    f
}

/// Writes the whole x87 state (TOP first, since Unicorn writes ST*i* relative to it). The control
/// word only when it changed: Unicorn starts with a control word of 0 but 64-bit rounding (its
/// reset does not apply the word), and writing the 0 back would switch to 24 bits.
pub fn write_fpu(uc: &mut Uc<'_>, f: &Fpu) {
    uc.reg_write(RegisterX86::FPSW, f.sw.into()).unwrap();
    if uc.reg_read(RegisterX86::FPCW).unwrap() as u16 != f.cw {
        uc.reg_write(RegisterX86::FPCW, f.cw.into()).unwrap();
    }
    // Unicorn keeps only "empty or not" from the tag word.
    let tags = (0..8).fold(0u64, |t, i| t | (u64::from(f.empty >> i & 1) * 3) << (2 * i));
    uc.reg_write(RegisterX86::FPTAG, tags).unwrap();
    for (i, r) in ST_REGS.iter().enumerate() {
        uc.reg_write_long(*r, &f.st(i).to_le_bytes()).unwrap();
    }
}

/// The code hook of every port: stops the CPU before the first instruction and leaves the call
/// to [`run_pending_port`] (module doc: native code must not run inside a translated block).
fn request_port(uc: &mut Uc<'_>, p: &'static Port) {
    uc.get_data_mut().pending_port = Some(p);
    let _ = uc.emu_stop();
}

/// `emu_start(begin, until)` that also runs the ports met on the way ([`run_pending_port`]).
pub fn emu_run(uc: &mut Uc<'_>, begin: u32, until: u32) -> Result<(), unicorn_engine::uc_error> {
    let mut pc = begin;
    loop {
        if check_start(uc, pc, until).is_err() {
            return Ok(());
        }
        let r = uc.emu_start(pc.into(), until.into(), 0, 0);
        if r.is_ok() && run_pending_port(uc) {
            pc = reg(uc, RegisterX86::EIP);
            continue;
        }
        return r;
    }
}

/// Runs the port the CPU stopped for, if any (call it after every `emu_start` that returned
/// Ok). Returns true if the caller should start the CPU again at EIP: a port ran and no nested
/// call failed.
pub fn run_pending_port(uc: &mut Uc<'_>) -> bool {
    let Some(p) = uc.get_data_mut().pending_port.take() else {
        return false;
    };
    run_port(uc, p);
    uc.get_data().nested_failure.is_none()
}

/// The whole call of a port, including the return. On the caller's stack: a resumable port run
/// this way may not yield ([`crate::resume`] runs it otherwise).
pub(crate) fn run_port(uc: &mut Uc<'_>, p: &'static Port) {
    uc.get_data_mut().natives.count(p.addr);
    let entry = read_regs(uc);
    let mut regs = entry;
    let touched = {
        let mut b = UcBackend { uc, touched: false };
        let mut ctx = Ctx::new(&mut b, entry.esp);
        (p.call)(&mut ctx, &mut regs);
        b.touched
    };
    crate::win32::flush_notices(uc.core_mut());
    if uc.get_data().nested_failure.is_some() {
        // Fatal (`docs/HYBRID.md` §2): leave the CPU as it is; `Machine::step` reports it.
        return;
    }
    return_from(uc, p, regs, if touched { None } else { Some(&entry) });
}

/// Returns from port `p` with `regs` (ESP at its return address), writing those that differ from
/// `old`.
pub(crate) fn return_from(uc: &mut Uc<'_>, p: &'static Port, mut regs: Regs, old: Option<&Regs>) {
    let ret = rd32(uc, regs.esp);
    regs.esp = regs.esp.wrapping_add(4 + p.pop);
    write_regs(uc, &regs, old);
    let _ = uc.set_pc(ret.into());
}

/// [`Backend`] (and [`rl_mem::Mem`]) on the Unicorn machine.
pub struct UcBackend<'u, 'a> {
    pub uc: &'u mut Uc<'a>,
    /// A guest call ran, so the CPU registers no longer hold the hook's entry values.
    pub touched: bool,
}

/// Unicorn fails a whole access that touches an unmapped page; retrying byte by byte gives the
/// per-byte policy of `rl_mem` (unmapped bytes read 0, writes there are dropped), as `Flat` does.
impl rl_mem::Mem for UcBackend<'_, '_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        if self.uc.mem_read(addr.into(), out).is_err() {
            for (i, b) in out.iter_mut().enumerate() {
                let mut one = [0];
                *b = match self.uc.mem_read(addr.wrapping_add(i as u32).into(), &mut one) {
                    Ok(()) => one[0],
                    Err(_) => 0,
                };
            }
        }
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        // Fix C20: the host notes where a computer clan's tick writes.
        if let Some(log) = self.uc.get_data_mut().netsync.ai_writes.as_mut() {
            log.push((addr, data.len() as u32));
        }
        if self.uc.mem_write(addr.into(), data).is_err() {
            for (i, b) in data.iter().enumerate() {
                let _ = self.uc.mem_write(addr.wrapping_add(i as u32).into(), &[*b]);
            }
        }
    }
}

impl Backend for UcBackend<'_, '_> {
    fn host(&mut self) -> rl_host::Services<'_> {
        self.uc.get_data_mut().services()
    }

    fn rules(&self) -> rl_game::rules::Rules {
        self.uc.get_data().rules
    }

    fn native(&self, addr: u32) -> Option<&'static Port> {
        self.uc.get_data().natives.get(addr)
    }

    fn call_guest(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String> {
        self.touched = true;
        crate::netsync::guest_ran(self.uc.core_mut());
        write_regs(self.uc, regs, None);
        let r = call_guest(self.uc, addr, stack);
        *regs = read_regs(self.uc);
        r.map(|_| ()).map_err(|e| format!("guest call to {addr:#x}: {e:?}"))
    }

    fn count(&mut self, p: &'static Port) {
        self.uc.get_data_mut().natives.count(p.addr);
    }

    fn ai_tick_begin(&mut self, clan: u8) -> rl_game::port::AiTick {
        crate::netsync::ai_tick_begin(self.uc.core_mut(), clan)
    }

    fn deselect_by_command(&mut self) -> bool {
        crate::netsync::network_game(self.uc.core())
    }

    fn ai_tick_end(&mut self, clan: u8) {
        crate::netsync::ai_tick_end(self.uc.core_mut(), clan)
    }

    fn ai_notice_for(&mut self, clan: u8) -> bool {
        crate::netsync::ai_notice_for(self.uc.core_mut(), clan)
    }

    fn ai_notice(&mut self, notice: rl_game::port::AiNotice) {
        self.uc.get_data_mut().netsync.ai_notices_out.push(notice);
    }

    fn ai_notices(&mut self) -> Vec<rl_game::port::AiNotice> {
        std::mem::take(&mut self.uc.get_data_mut().netsync.ai_notices_in)
    }

    fn fpu(&self) -> Fpu {
        read_fpu(self.uc)
    }

    fn set_fpu(&mut self, fpu: &Fpu) {
        write_fpu(self.uc, fpu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::Machine;
    use crate::machine::testing::machine_with;
    use crate::pe::testing::slot;
    use rl_game::port::{guard, port};

    // Guest functions and their Rust twins. Each guest body is padded to the guard length with
    // `nop`s, which is also what follows it in the generated code.
    const REG: u32 = 0x401800;
    const STACK: u32 = 0x401900;
    const WIDE: u32 = 0x401a00;
    const BYTE: u32 = 0x401b00;
    const NEST: u32 = 0x401c00;
    const GUEST_ONLY: u32 = 0x401d00;
    const PRE: u32 = 0x403100;
    const DUMP: u32 = 0x403104;

    /// eax = 3·eax + edx; esi = ebx ^ edx.
    const REG_CODE: [u8; 10] = [0x8d, 0x04, 0x40, 0x01, 0xd0, 0x89, 0xde, 0x31, 0xd6, 0xc3];
    /// eax = [esp+4] - [esp+8] + ecx; ret 8.
    const STACK_CODE: [u8; 13] = [0x8b, 0x44, 0x24, 0x04, 0x2b, 0x44, 0x24, 0x08, 0x01, 0xc8, 0xc2, 0x08, 0x00];
    /// edx:eax = eax · edx.
    const WIDE_CODE: [u8; 8] = [0xf7, 0xe2, 0xc3, 0x90, 0x90, 0x90, 0x90, 0x90];
    /// al += dl.
    const BYTE_CODE: [u8; 8] = [0x00, 0xd0, 0xc3, 0x90, 0x90, 0x90, 0x90, 0x90];
    /// eax = GUEST_ONLY(eax, ecx) + 1.
    const NEST_CODE: [u8; 8] = [0xe8, 0xfb, 0x00, 0x00, 0x00, 0x40, 0xc3, 0x90];
    /// eax = eax + ecx (no port: always guest code).
    const GUEST_ONLY_CODE: [u8; 4] = [0x8d, 0x04, 0x08, 0xc3];

    #[port(0x401800, abi = "eax=a:u32, edx=b:u32, ebx=c:u32 -> eax, esi", check = guard(REG_CODE.split_at(8).0))]
    fn reg_twin(_ctx: &mut Ctx, a: u32, b: u32, c: u32) -> (u32, u32) {
        (a.wrapping_mul(3).wrapping_add(b), c ^ b)
    }

    #[port(0x401900, abi = "ecx=c, stack0=x, stack1=y -> eax", check = guard(STACK_CODE.split_at(8).0))]
    fn stack_twin(_ctx: &mut Ctx, c: u32, x: u32, y: u32) -> u32 {
        x.wrapping_sub(y).wrapping_add(c)
    }

    #[port(0x401a00, abi = "eax=a:u32, edx=b:u32 -> edx:eax", check = guard(&WIDE_CODE))]
    fn wide_twin(_ctx: &mut Ctx, a: u32, b: u32) -> u64 {
        a as u64 * b as u64
    }

    #[port(0x401b00, abi = "eax=a:u8, edx=b:u8 -> al", check = guard(&BYTE_CODE))]
    fn byte_twin(_ctx: &mut Ctx, a: u8, b: u8) -> u8 {
        a.wrapping_add(b)
    }

    #[port(0x401c00, abi = "eax=a, ecx=c -> eax", check = guard(&NEST_CODE))]
    fn nest_twin(ctx: &mut Ctx, a: u32, c: u32) -> u32 {
        ctx.call(GUEST_ONLY, Regs { eax: a, ecx: c, ..Regs::default() }, &[]).eax.wrapping_add(1)
    }

    const INIT: [u32; 7] = [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444, 0x5555_5555, 0x6666_6666, 0x7777_7777];

    /// A caller that loads `init` into EAX, EBX, ECX, EDX, ESI, EDI, EBP, pushes `stack` (first
    /// argument lowest), calls `target`, stores every register and ESP at `DUMP` and exits.
    fn program(target: u32, init: [u32; 7], stack: &[u32]) -> Vec<u8> {
        let mut c = Vec::new();
        for (op, v) in [0xb8u8, 0xbb, 0xb9, 0xba, 0xbe, 0xbf, 0xbd].into_iter().zip(init) {
            c.push(op);
            c.extend(v.to_le_bytes());
        }
        c.extend([0x89, 0x25]);
        c.extend(PRE.to_le_bytes());
        for a in stack.iter().rev() {
            c.push(0x68);
            c.extend(a.to_le_bytes());
        }
        c.push(0xe8);
        c.extend(target.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        c.push(0xa3);
        c.extend(DUMP.to_le_bytes());
        for (i, modrm) in [0x1du8, 0x0d, 0x15, 0x35, 0x3d, 0x2d, 0x25].into_iter().enumerate() {
            c.extend([0x89, modrm]);
            c.extend((DUMP + 4 + 4 * i as u32).to_le_bytes());
        }
        c.extend([0x6a, 0x00, 0xff, 0x15]); // push 0; call [ExitProcess]
        c.extend(slot(0).to_le_bytes());
        c.resize(0xe00, 0x90);
        for (at, code) in [
            (REG, &REG_CODE[..]),
            (STACK, &STACK_CODE),
            (WIDE, &WIDE_CODE),
            (BYTE, &BYTE_CODE),
            (NEST, &NEST_CODE),
            (GUEST_ONLY, &GUEST_ONLY_CODE),
        ] {
            let o = (at - 0x401000) as usize;
            c[o..o + code.len()].copy_from_slice(code);
        }
        c
    }

    fn run(m: &mut Machine) -> [u32; 9] {
        for _ in 0..100 {
            if let Some(code) = m.step(0).unwrap() {
                assert_eq!(code, 0);
                let mut out = [0; 9];
                out[0] = rd32(&m.uc, PRE);
                for (i, o) in out[1..].iter_mut().enumerate() {
                    *o = rd32(&m.uc, DUMP + 4 * i as u32);
                }
                return out;
            }
        }
        panic!("did not exit");
    }

    /// Runs `target` as guest code and through its port; returns the guest dump (ESP before the
    /// call, then EAX EBX ECX EDX ESI EDI EBP and ESP after it) after checking that the native
    /// run left the same values and that the stack is balanced.
    fn both(target: u32, init: [u32; 7], stack: &[u32]) -> [u32; 9] {
        let code = program(target, init, stack);
        let mut guest = machine_with(&code, &["ExitProcess"], &Selection::none());
        assert!(guest.uc.get_data().natives.ports().is_empty());
        let mut native = machine_with(&code, &["ExitProcess"], &Selection::parse(&format!("{target:#x}")).unwrap());
        assert_eq!(native.uc.get_data().natives.ports().iter().map(|p| p.addr).collect::<Vec<_>>(), [target]);
        let (g, n) = (run(&mut guest), run(&mut native));
        assert_eq!(g, n, "guest vs native for {target:#x}");
        assert_eq!(g[8], g[0], "stack balanced");
        g
    }

    fn after(d: [u32; 9]) -> [u32; 7] {
        d[1..8].try_into().unwrap()
    }

    #[test]
    fn registers_only_with_a_second_output_in_esi() {
        let mut want = INIT;
        want[0] = 0x7777_7777;
        want[4] = 0x6666_6666;
        assert_eq!(after(both(REG, INIT, &[])), want);
    }

    #[test]
    fn stack_arguments_are_popped_by_ret_n() {
        let mut want = INIT;
        want[0] = 0x3333_3333 + 999;
        assert_eq!(after(both(STACK, INIT, &[1000, 1])), want);
    }

    #[test]
    fn edx_eax_return() {
        let p = 0x1111_1111u64 * 0x4444_4444;
        let mut want = INIT;
        want[0] = p as u32;
        want[3] = (p >> 32) as u32;
        assert_eq!(after(both(WIDE, INIT, &[])), want);
    }

    const SQRT: u32 = 0x401e00;
    /// ST(0) = sqrt(ST(0)).
    const SQRT_CODE: [u8; 8] = [0xd9, 0xfa, 0xc3, 0x90, 0x90, 0x90, 0x90, 0x90];

    #[port(0x401e00, abi = "st0=x:F80 -> st0", check = guard(&SQRT_CODE))]
    fn sqrt_twin(ctx: &mut Ctx, x: F80) -> F80 {
        x.sqrt(ctx.fpu().round())
    }

    /// Pushes 1 + 1 and 3, calls SQRT, stores ST(0), the status word and ST(1) at DUMP.
    fn fpu_program() -> Vec<u8> {
        // fninit (Unicorn's reset leaves a control word of 0, which ports would take for 24-bit
        // rounding; the game's start-up loads one); fld1; fld1; faddp.
        let mut c = vec![0xdb, 0xe3, 0xd9, 0xe8, 0xd9, 0xe8, 0xde, 0xc1];
        c.extend([0xd9, 0xe8, 0xd9, 0xc0, 0xd8, 0xc1, 0xde, 0xc1]); // fld1; fld st0; fadd st1; faddp: 3
        c.push(0xe8);
        c.extend(SQRT.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        c.extend([0xdd, 0x3d]); // fnstsw [DUMP + 10]
        c.extend((DUMP + 10).to_le_bytes());
        c.extend([0xdb, 0x3d]); // fstp tbyte [DUMP]
        c.extend(DUMP.to_le_bytes());
        c.extend([0xdb, 0x3d]); // fstp tbyte [DUMP + 12]
        c.extend((DUMP + 12).to_le_bytes());
        c.extend([0x6a, 0x00, 0xff, 0x15]);
        c.extend(slot(0).to_le_bytes());
        c.resize(0xe00, 0x90);
        c.extend(SQRT_CODE);
        c
    }

    #[test]
    fn x87_arguments_and_results_go_through_the_fpu_stack() {
        let code = fpu_program();
        let dump = |sel: &Selection| {
            let mut m = machine_with(&code, &["ExitProcess"], sel);
            run(&mut m);
            let mut b = [0u8; 22];
            m.uc.mem_read(DUMP.into(), &mut b).unwrap();
            b
        };
        let (g, n) = (dump(&Selection::none()), dump(&Selection::parse("0x401e00").unwrap()));
        assert_eq!(g, n, "guest vs native");
        assert_eq!(F80::from_le_bytes(g[..10].try_into().unwrap()), F80 { mant: 0xddb3_d742_c265_539e, se: 0x3fff });
        assert_eq!(u16::from_le_bytes([g[10], g[11]]) >> 11 & 7, 6, "two values on the stack");
        assert_eq!(F80::from_le_bytes(g[12..].try_into().unwrap()), F80::from_f64(2.0));
    }

    #[test]
    fn fpu_state_round_trips_through_unicorn() {
        let mut m = machine_with(&fpu_program(), &["ExitProcess"], &Selection::none());
        let mut f = Fpu { cw: 0x127f, sw: 0x3100 | 0x4000, empty: 0b1000_0011, ..Fpu::default() };
        for (i, r) in f.regs.iter_mut().enumerate() {
            *r = F80::from_f64(i as f64 + 0.5);
        }
        write_fpu(&mut m.uc, &f);
        assert_eq!(read_fpu(&m.uc), f);
        let mut b = UcBackend { uc: &mut m.uc, touched: false };
        f.push(F80::from_f64(-1.0));
        b.set_fpu(&f);
        assert_eq!(b.fpu(), f);
    }

    #[test]
    fn byte_output_keeps_the_upper_bits() {
        let mut init = INIT;
        init[0] = 0x1234_56f0;
        init[3] = 0x4444_4425;
        let mut want = init;
        want[0] = 0x1234_5615;
        assert_eq!(after(both(BYTE, init, &[])), want);
    }

    #[test]
    fn native_code_calls_into_the_guest() {
        let mut want = INIT;
        want[0] = 0x4444_4445;
        assert_eq!(after(both(NEST, INIT, &[])), want);
    }

    #[test]
    fn all_installs_every_port_whose_guard_matches() {
        let code = program(REG, INIT, &[]);
        let m = machine_with(&code, &["ExitProcess"], &Selection::all());
        let addrs: Vec<u32> = m.uc.get_data().natives.ports().iter().map(|p| p.addr).collect();
        assert_eq!(addrs, [REG, STACK, WIDE, BYTE, NEST], "the RNG's guard fails on this exe");
        assert!(m.uc.get_data().native_hooks);
        let e = machine_with(&code, &["ExitProcess"], &Selection::parse("all,-0x401900,-nest_twin").unwrap());
        let addrs: Vec<u32> = e.uc.get_data().natives.ports().iter().map(|p| p.addr).collect();
        assert_eq!(addrs, [REG, WIDE, BYTE]);
    }

    #[test]
    fn calls_are_counted_when_logging() {
        let code = program(NEST, INIT, &[]);
        let mut m = machine_with(&code, &["ExitProcess"], &Selection::none());
        let done = install(&mut m.uc, &Selection::parse("0x401c00,0x4704dc").unwrap(), true).unwrap();
        assert_eq!(done, Installed { installed: vec![NEST], skipped: vec![0x4704dc] });
        run(&mut m);
        let calls: Vec<(u32, u64)> =
            m.uc.get_data().natives.calls().unwrap().iter().map(|(p, n)| (p.addr, *n)).collect();
        assert_eq!(calls, [(NEST, 1)]);
    }

    #[test]
    fn a_failed_guest_call_from_a_port_stops_the_machine() {
        // GUEST_ONLY becomes `jmp eax` with EAX = 0: the nested call faults.
        let mut init = INIT;
        init[0] = 0;
        let mut code = program(NEST, init, &[]);
        let o = (GUEST_ONLY - 0x401000) as usize;
        code[o..o + 2].copy_from_slice(&[0xff, 0xe0]);
        let mut m = machine_with(&code, &["ExitProcess"], &Selection::parse("0x401c00").unwrap());
        let e = m.step(0).unwrap_err().to_string();
        assert!(e.contains("nested guest call failed"), "{e}");
        assert!(m.step(0).is_err(), "sticky");
    }

    #[test]
    fn unknown_selection_entries_are_reported() {
        let sel = Selection::parse("0x401800,-0x12345").unwrap();
        assert_eq!(sel.unmatched(&PORTS), ["0x12345"]);
    }

    /// The Unicorn backend follows the same out-of-range policy as `rl_mem::Flat`.
    #[test]
    fn unicorn_memory_matches_flat_at_the_edges() {
        use rl_mem::{Flat, HEAP_BASE, IMAGE_BASE, IMAGE_END, Mem, STACK_SIZE, STACK_TOP};
        let mut m = machine_with(&[0xc3], &["ExitProcess"], &Selection::none());
        let mut uc = UcBackend { uc: &mut m.uc, touched: false };
        let mut flat = Flat::from_exe_bytes(&crate::pe::testing::exe(&[0xc3], &["ExitProcess"])).unwrap();
        let edges =
            [IMAGE_BASE - 1, IMAGE_END - 2, STACK_TOP - STACK_SIZE - 3, STACK_TOP - 1, HEAP_BASE - 2, 0x0300_0000];
        for (i, a) in edges.into_iter().enumerate() {
            let v = 0x1122_3344u32.wrapping_mul(i as u32 + 1);
            uc.wr32(a, v);
            flat.wr32(a, v);
            for b in a.wrapping_sub(4)..a.wrapping_add(8) {
                assert_eq!(uc.rd8(b), flat.rd8(b), "byte {b:#x} after writing at {a:#x}");
            }
            assert_eq!(uc.rd32(a), flat.rd32(a), "{a:#x}");
            let (mut x, mut y) = ([0xff; 12], [0xff; 12]);
            uc.rd_bytes(a.wrapping_sub(4), &mut x);
            flat.rd_bytes(a.wrapping_sub(4), &mut y);
            assert_eq!(x, y, "{a:#x}");
        }
        assert_eq!(uc.rd32(IMAGE_END - 2), 0x6688, "only the mapped half landed");
    }
}
