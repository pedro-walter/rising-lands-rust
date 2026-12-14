//! The flat machine (P5-05): the game without a CPU. Guest memory is the core's ([`Core::ram`],
//! laid out as the emulator lays it out), the native entry point (`crt::startup::entry`) runs on a
//! coroutine, ports call ports ([`Backend::native`]), imports are host services. A call of
//! anything that is not a port is fatal ([`FlatError`]): there is no guest code to run.
//!
//! The steps are those of the emulator ([`crate::machine::Machine::step`]): a step ends where the
//! game polls the message queue (an empty poll ends the frame too), pauses around a window
//! procedure, or exits (the last step). Between steps the coroutine is suspended and the host may
//! use the machine: input, the lockstep replay, the debug console ([`Console`]).
//!
//! The guest's registers are kept only as far as anyone sees them: the entry point is entered with
//! the emulator's reset values, and a stop leaves the stack pointer of the poll there (where the
//! console's calls go below). The x87 state is a [`Fpu`] the ports read and write.
//!
//! # Aliasing
//!
//! As in [`crate::resume`]: the coroutine keeps no reference to the machine while suspended; each
//! resume hands it the address of the machine's state, and every use borrows it anew for a call
//! that cannot suspend ([`Link::with`]).

use crate::core::{AsCore, Backend as HostBackend, CALL_TRAP, Console, Core, Driver};
use crate::natives::Natives;
use corosensei::stack::DefaultStack;
use corosensei::{Coroutine, CoroutineResult, Yielder};
use rl_game::port::{AiNotice, AiTick, Backend, Ctx, F80, Fpu, GUARD_LEN, Poll, Port, Regs, Selection};
use rl_mem::STACK_TOP;
use std::cell::Cell;
use std::error::Error;
use std::path::Path;

/// Stack of the game's coroutine: as a Linux main thread's (as [`crate::resume`]'s).
const STACK_SIZE: usize = 8 << 20;

/// The registers the emulator starts with (Unicorn's reset, ESP set by `Machine::new`).
pub const RESET_REGS: Regs =
    Regs { eax: 0, ebx: 0, ecx: 0, edx: 0, esi: 0, edi: 0, ebp: 0, esp: STACK_TOP - 0x100, eflags: 2 };

/// The x87 state the emulator starts with (Unicorn's reset: all zero, no register tagged empty).
pub fn reset_fpu() -> Fpu {
    Fpu { cw: 0, sw: 0, empty: 0, regs: [F80::default(); 8] }
}

/// Why the flat machine stopped for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlatError {
    /// A port called an address that is no port (or a disabled one): there is no guest code.
    NoPort { target: u32 },
    /// The entry point returned (the original never does: it ends in `ExitProcess`).
    Returned,
}

impl std::fmt::Display for FlatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FlatError::NoPort { target } => write!(f, "no guest code on the flat machine: {target:#x} is not a port"),
            FlatError::Returned => write!(f, "the entry point returned"),
        }
    }
}

/// What a suspension of a coroutine asks of whoever resumed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// Go on in the next step.
    Continue,
    /// The game exited with this code.
    Exit(u32),
}

/// Everything of the flat machine but its coroutine.
pub struct FlatState {
    pub core: Core,
    pub natives: Natives,
    /// The guest's registers where it stopped ([`RESET_REGS`], ESP that of the last stop).
    pub regs: Regs,
    pub fpu: Fpu,
    /// The first fatal error; sticky.
    pub failure: Option<FlatError>,
    /// What the last suspension asked.
    stop: Option<Stop>,
    /// `RL_FLAT_ZERO_CODE=1`: the zeroed code sections, and the reads of them seen so far (each
    /// address logged once).
    code_reads: Option<CodeReads>,
}

/// The zeroed code sections and the addresses read in them so far.
type CodeReads = (Vec<(u32, u32)>, std::collections::BTreeSet<u32>);

impl AsCore for FlatState {
    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}

type Game = Coroutine<*mut FlatState, (), (), DefaultStack>;

/// The flat machine ([module doc](self)).
pub struct FlatMachine {
    /// The game, once started; before `st`, so that it is dropped (unwound) first.
    game: Option<Game>,
    entry: &'static Port,
    pub st: FlatState,
}

impl AsCore for FlatMachine {
    fn core(&self) -> &Core {
        &self.st.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.st.core
    }
}

impl FlatMachine {
    /// A machine with the ported functions that `RL_NATIVE` selects (default: all).
    pub fn new(exe: &Path, install: &Path, disc: &Path, userdir: &Path) -> Result<FlatMachine, Box<dyn Error>> {
        for v in ["RL_COVERAGE", "RL_STUBS", "RL_CAPTURE", "RL_TRACE", "RL_WATCH", "RL_ESP_TRACE"] {
            if std::env::var_os(v).is_some_and(|v| !v.is_empty() && v != "0") {
                return Err(format!("{v} needs the emulator (--backend emu)").into());
            }
        }
        let sel = crate::natives::selection_from_env()?;
        FlatMachine::with_natives(exe, install, disc, userdir, &sel)
    }

    /// A machine with the ported functions in `natives` (whose guards match the exe's code).
    pub fn with_natives(
        exe: &Path,
        install: &Path,
        disc: &Path,
        userdir: &Path,
        natives: &Selection,
    ) -> Result<FlatMachine, Box<dyn Error>> {
        let bytes = std::fs::read(exe)?;
        let img = rl_mem::pe::load(&bytes)?;
        let mut core = Core::new(install, disc, userdir);
        core.map_guest(&img)?;
        let (natives, _) = crate::natives::select(natives, crate::natives::log_from_env(), |a| {
            let mut code = [0u8; GUARD_LEN];
            core.read(a, &mut code).then_some(code)
        })?;
        let Some(entry) = natives.get(img.entry) else {
            return Err(format!("the entry point {:#x} is not a port", img.entry).into());
        };
        if !entry.resumable {
            return Err(format!("the entry point {:#x} is not a resumable port", img.entry).into());
        }
        // The experiment of P5-05 (does the game read its own code?): the code sections zeroed once
        // the ports' guards have been checked.
        let mut code_reads = None;
        if std::env::var_os("RL_FLAT_ZERO_CODE").is_some_and(|v| v == "1") {
            let code = code_sections(&bytes);
            for &(lo, hi) in &code {
                core.write(lo, &vec![0; (hi - lo) as usize]);
            }
            code_reads = Some((code, Default::default()));
        }
        core.configure(&bytes)?;
        let (regs, fpu) = (RESET_REGS, reset_fpu());
        let st = FlatState { core, natives, regs, fpu, failure: None, stop: None, code_reads };
        Ok(FlatMachine { game: None, entry, st })
    }

    /// Runs the game to its next stop ([`Driver::step`]).
    pub fn step(&mut self) -> Result<Option<u32>, Box<dyn Error>> {
        if let Some(f) = &self.st.failure {
            return Err(format!("flat machine stopped: {f}").into());
        }
        crate::lockstep::before_step(self);
        let entry = self.entry;
        let game = self.game.get_or_insert_with(|| {
            Coroutine::with_stack(
                DefaultStack::new(STACK_SIZE).expect("memory for the game's stack"),
                move |yielder, st: *mut FlatState| {
                    let link = Link { st: Cell::new(st), yielder: Some(yielder) };
                    link.run_port(entry);
                    link.with(|st| st.failure.get_or_insert(FlatError::Returned).clone());
                },
            )
        });
        // A returned coroutine is never resumed: the failure above stops the machine first.
        if let CoroutineResult::Return(()) = game.resume(&raw mut self.st) {
            self.game = None;
        }
        crate::lockstep::after_step(&mut self.st.core);
        if let Some(f) = &self.st.failure {
            return Err(format!("flat machine stopped: {f}").into());
        }
        match self.st.stop.take() {
            Some(Stop::Exit(code)) => {
                // What the shutdown left counts as a last frame, so that replays compare it.
                crate::lockstep::end_frame(&mut self.st.core);
                Ok(Some(code))
            }
            Some(Stop::Continue) | None => Ok(None),
        }
    }
}

/// The exe's code sections (executable, not writable), as address ranges.
pub fn code_sections(exe: &[u8]) -> Vec<(u32, u32)> {
    use goblin::pe::section_table::{IMAGE_SCN_MEM_EXECUTE, IMAGE_SCN_MEM_WRITE};
    let Ok(pe) = goblin::pe::PE::parse(exe) else { return Vec::new() };
    let base = pe.image_base as u32;
    pe.sections
        .iter()
        .filter(|s| s.characteristics & IMAGE_SCN_MEM_EXECUTE != 0 && s.characteristics & IMAGE_SCN_MEM_WRITE == 0)
        .map(|s| {
            let lo = base + s.virtual_address;
            (lo, lo + s.virtual_size.max(s.size_of_raw_data))
        })
        .collect()
}

impl HostBackend for FlatMachine {
    fn console(&mut self, line: &str) -> String {
        crate::debug::run(self, line)
    }
}

impl Driver for FlatMachine {
    fn step(&mut self) -> Result<Option<u32>, Box<dyn Error>> {
        FlatMachine::step(self)
    }
}

impl Console for FlatMachine {
    /// As the emulator's console call (`debug::call_guest`): the arguments and [`CALL_TRAP`] go
    /// below the stopped guest's ESP less 0x100, the port runs (a resumable one on a coroutine of its
    /// own, dropped if it yields), and the registers and x87 state are put back.
    fn console_call(
        &mut self,
        target: u32,
        regs: [u32; 4],
        esi: Option<u32>,
        edi: Option<u32>,
        stack: &[u32],
    ) -> Result<u32, String> {
        if let Some(f) = &self.st.failure {
            return Err(format!("flat machine stopped: {f}"));
        }
        let Some(p) = self.st.natives.get(target) else {
            return Err(format!("RL_NO_GUEST: guest code would run at {target:#x}"));
        };
        let (saved_regs, saved_fpu) = (self.st.regs, self.st.fpu);
        let mut esp = saved_regs.esp.wrapping_sub(0x100);
        for a in stack.iter().rev() {
            esp = esp.wrapping_sub(4);
            mem_write(&mut self.st, esp, &a.to_le_bytes());
        }
        esp = esp.wrapping_sub(4);
        mem_write(&mut self.st, esp, &CALL_TRAP.to_le_bytes());
        let [eax, edx, ebx, ecx] = regs;
        let mut r = Regs { eax, edx, ebx, ecx, esp, ..saved_regs };
        r.esi = esi.unwrap_or(r.esi);
        r.edi = edi.unwrap_or(r.edi);
        let mut stopped_early = false;
        if p.resumable {
            let stack = DefaultStack::new(STACK_SIZE).map_err(|e| format!("a stack for the call: {e}"))?;
            let mut co: Game = Coroutine::with_stack(stack, move |yielder, st: *mut FlatState| {
                let link = Link { st: Cell::new(st), yielder: Some(yielder) };
                link.with(|st| st.regs = r);
                link.run_port(p);
            });
            if let CoroutineResult::Yield(()) = co.resume(&raw mut self.st) {
                // One that yields cannot be waited for here: it is dropped, and the call cut short.
                stopped_early = true;
            }
            drop(co);
        } else {
            self.st.regs = r;
            Link { st: Cell::new(&raw mut self.st), yielder: None }.run_port(p);
        }
        let eax = self.st.regs.eax;
        stopped_early |= self.st.stop.take().is_some();
        (self.st.regs, self.st.fpu) = (saved_regs, saved_fpu);
        if let Some(f) = &self.st.failure {
            return Err(format!("flat machine stopped: {f}"));
        }
        if stopped_early { Err("a funcao do jogo pediu para ceder o controle".into()) } else { Ok(eax) }
    }
}

/// Reads guest memory with `rl_mem`'s per-byte policy (unmapped bytes read 0), as the emulator's
/// backend does.
fn mem_read(st: &mut FlatState, addr: u32, out: &mut [u8]) {
    if let Some((code, seen)) = st.code_reads.as_mut()
        && code.iter().any(|&(lo, hi)| addr < hi && addr.wrapping_add(out.len() as u32) > lo)
        && seen.insert(addr)
    {
        eprintln!("[flat] code read at {addr:#x} +{}", out.len());
    }
    if !st.core.read(addr, out) {
        for (i, b) in out.iter_mut().enumerate() {
            let mut one = [0];
            *b = if st.core.read(addr.wrapping_add(i as u32), &mut one) { one[0] } else { 0 };
        }
    }
}

/// Writes guest memory with `rl_mem`'s per-byte policy (writes to unmapped bytes are dropped).
fn mem_write(st: &mut FlatState, addr: u32, data: &[u8]) {
    // Fix C20: the host notes where a computer clan's tick writes.
    if let Some(log) = st.core.netsync.ai_writes.as_mut() {
        log.push((addr, data.len() as u32));
    }
    if !st.core.write(addr, data) {
        for (i, b) in data.iter().enumerate() {
            st.core.write(addr.wrapping_add(i as u32), &[*b]);
        }
    }
}

/// A port's way to the machine's state: on the game's coroutine (or a console call's), which it
/// may suspend, or on the host's stack (a plain port the console calls).
struct Link<'y> {
    st: Cell<*mut FlatState>,
    yielder: Option<&'y Yielder<*mut FlatState, ()>>,
}

impl Link<'_> {
    /// Uses the machine's state. `f` must not suspend (it cannot: it has no `Link`).
    fn with<R>(&self, f: impl FnOnce(&mut FlatState) -> R) -> R {
        // SAFETY: the address comes from the `&mut` of the resume (or console call) under way,
        // which does not use it until this coroutine suspends or the port returns; `f` ends before
        // that, and no other borrow is live (they all last one call of `with`, or of a
        // `FlatBackend` method).
        f(unsafe { &mut *self.st.get() })
    }

    /// Ends the step (`stop` says how).
    fn suspend(&self, stop: Stop) {
        self.with(|st| {
            crate::win32::flush_notices(&mut st.core);
            st.stop = Some(stop);
        });
        let y = self.yielder.expect("a yield outside a coroutine (docs/HYBRID.md section 7)");
        self.st.set(y.suspend(()));
    }

    /// After a fatal error, or the exit: never goes on (the machine never resumes it).
    fn halt(&self) -> ! {
        loop {
            self.suspend(Stop::Continue);
        }
    }

    /// The whole call of port `p`, with the registers in the state; its outputs are left there.
    fn run_port(&self, p: &'static Port) {
        let mut regs = self.with(|st| {
            st.natives.count(p.addr);
            st.regs
        });
        let esp = regs.esp;
        let mut b = FlatBackend { link: self };
        if self.yielder.is_some() {
            (p.call)(&mut Ctx::resumable(&mut b, esp), &mut regs);
        } else {
            (p.call)(&mut Ctx::new(&mut b, esp), &mut regs);
        }
        self.with(|st| {
            crate::win32::flush_notices(&mut st.core);
            st.regs = regs;
        });
    }

    fn fail(&self, e: FlatError) {
        self.with(|st| {
            st.failure.get_or_insert(e);
        });
    }
}

/// [`Backend`] of the ports on the flat machine.
struct FlatBackend<'l, 'y> {
    link: &'l Link<'y>,
}

impl FlatBackend<'_, '_> {
    /// Ends the step here, with the stack pointer at `esp`.
    fn stop(&mut self, stop: Stop, esp: u32) {
        self.link.with(|st| st.regs.esp = esp);
        self.link.suspend(stop);
    }

    fn check(&self) {
        if self.link.with(|st| st.failure.is_some()) && self.link.yielder.is_some() {
            self.link.halt();
        }
    }
}

impl rl_mem::Mem for FlatBackend<'_, '_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.link.with(|st| mem_read(st, addr, out));
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.link.with(|st| mem_write(st, addr, data));
    }
}

impl Backend for FlatBackend<'_, '_> {
    fn host(&mut self) -> rl_host::Services<'_> {
        // SAFETY: as in `Link::with`; the borrow lasts as long as that of `self`, and a suspension
        // needs `self` too.
        unsafe { &mut *self.link.st.get() }.core.services()
    }

    fn rules(&self) -> rl_game::rules::Rules {
        self.link.with(|st| st.core.rules)
    }

    fn native(&self, addr: u32) -> Option<&'static Port> {
        self.link.with(|st| st.natives.get(addr))
    }

    /// Fatal: there is no guest code. On a coroutine the port never goes on.
    fn call_guest(&mut self, addr: u32, _regs: &mut Regs, _stack: &[u32]) -> Result<(), String> {
        let e = FlatError::NoPort { target: addr };
        self.link.fail(e.clone());
        if self.link.yielder.is_some() {
            self.link.halt();
        }
        Err(e.to_string())
    }

    fn call_guest_resumable(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String> {
        self.call_guest(addr, regs, stack)
    }

    fn poll(&mut self, poll: Poll, esp: u32) -> u32 {
        self.check();
        let (value, msg) = self.link.with(|st| {
            // Before the host's work: an empty poll paces the frame.
            st.regs.esp = esp;
            // `PostQuitMessage` since the last one: the poll answers it.
            crate::win32::flush_notices(&mut st.core);
            match poll {
                Poll::PeekMessage { msg, remove } => {
                    let (r, m) = crate::win32::poll_message(&mut st.core, false, remove);
                    (r, m.map(|m| (msg, m)))
                }
                Poll::GetMessage { msg } => {
                    let (r, m) = crate::win32::poll_message(&mut st.core, true, true);
                    (r, m.map(|m| (msg, m)))
                }
                Poll::AsyncKeyState { key } => (crate::win32::async_key_state(&st.core, key), None),
            }
        });
        if let Some((at, m)) = msg {
            let bytes: Vec<u8> = m.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.host_wr_bytes(at, &bytes);
        }
        if !matches!(poll, Poll::AsyncKeyState { .. }) || value != 0 {
            self.stop(Stop::Continue, esp);
        }
        value
    }

    fn pause(&mut self, esp: u32) {
        self.check();
        self.stop(Stop::Continue, esp);
    }

    fn exit(&mut self, code: u32, esp: u32) -> ! {
        self.check();
        self.stop(Stop::Exit(code), esp);
        // The driver does not go on after an exit.
        self.link.halt()
    }

    fn count(&mut self, p: &'static Port) {
        self.link.with(|st| st.natives.count(p.addr));
    }

    fn ai_tick_begin(&mut self, clan: u8) -> AiTick {
        self.link.with(|st| crate::netsync::ai_tick_begin(&mut st.core, clan))
    }

    fn deselect_by_command(&mut self) -> bool {
        self.link.with(|st| crate::netsync::network_game(&st.core))
    }

    fn ai_tick_end(&mut self, clan: u8) {
        self.link.with(|st| crate::netsync::ai_tick_end(&mut st.core, clan));
    }

    fn ai_notice_for(&mut self, clan: u8) -> bool {
        self.link.with(|st| crate::netsync::ai_notice_for(&mut st.core, clan))
    }

    fn ai_notice(&mut self, notice: AiNotice) {
        self.link.with(|st| st.core.netsync.ai_notices_out.push(notice));
    }

    fn ai_notices(&mut self) -> Vec<AiNotice> {
        self.link.with(|st| std::mem::take(&mut st.core.netsync.ai_notices_in))
    }

    fn fpu(&self) -> Fpu {
        self.link.with(|st| st.fpu)
    }

    fn set_fpu(&mut self, fpu: &Fpu) {
        self.link.with(|st| st.fpu = *fpu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::rd32;
    use rl_game::port::{Mem, Resumable, guard, port};

    // Guest memory of the test program.
    const MSG: u32 = 0x403200;
    const SUM: u32 = 0x403240;
    const SEEN: u32 = 0x403244;

    // The ports, each over a body nobody runs.
    const MAIN: u32 = 0x401000;
    const WND_PROC: u32 = 0x401010;
    const ADD: u32 = 0x401020;
    const WAITS: u32 = 0x401030;
    /// No port here.
    const GUEST: u32 = 0x401f80;

    /// `mov al, mark; ret; nop...`: the guard of a test port.
    const fn stub(mark: u8) -> [u8; 8] {
        [0xb0, mark, 0xc3, 0x90, 0x90, 0x90, 0x90, 0x90]
    }

    const fn tag(mark: u8) -> u32 {
        guard(&stub(mark))
    }

    thread_local! {
        /// What [`main`] does: 0 pump, 1 call guest code, 2 return, 3 the x87 state.
        static PROGRAM: Cell<u8> = const { Cell::new(0) };
        static LIVE: Cell<i32> = const { Cell::new(0) };
        static AFTER_FAILURE: Cell<u32> = const { Cell::new(0) };
    }

    /// Counts the ports in progress.
    struct Flag;

    impl Flag {
        fn new() -> Flag {
            LIVE.set(LIVE.get() + 1);
            Flag
        }
    }

    impl Drop for Flag {
        fn drop(&mut self) {
            LIVE.set(LIVE.get() - 1);
        }
    }

    /// The entry point. Program 0 dispatches every message to the window procedure until the quit
    /// message, and exits with [`SUM`].
    #[port(0x401000, abi = "", check = tag(0xe0), resumable)]
    fn main(ctx: &mut Resumable) {
        let _live = Flag::new();
        match PROGRAM.get() {
            0 => {
                while ctx.peek_message(MSG, true) == 0 || ctx.rd32(MSG + 4) != 0x12 {
                    if ctx.rd32(MSG + 4) == 0x200 {
                        ctx.dispatch_message(MSG, Regs::default());
                        ctx.wr32(MSG + 4, 0);
                    }
                }
                let sum = ctx.rd32(SUM);
                ctx.exit_process(sum)
            }
            1 => {
                ctx.peek_message(MSG, true);
                ctx.call(GUEST, Regs::default(), &[]);
                AFTER_FAILURE.set(AFTER_FAILURE.get() + 1);
            }
            2 => {}
            _ => {
                let mut f = ctx.fpu();
                ctx.wr32(SEEN, u32::from(f.cw) | u32::from(f.empty) << 16);
                f.cw = 0x27f;
                f.push(F80::from_f64(2.0));
                ctx.set_fpu(&f);
                ctx.peek_message(MSG, true);
                let f = ctx.fpu();
                ctx.exit_process(f.st(0).to_f64() as u32 + u32::from(f.cw))
            }
        }
    }

    /// Adds the message's lParam to [`SUM`]; answers 5.
    #[port(
        0x401010,
        abi = "stack0=hwnd:u32, stack1=msg:u32, stack2=wparam:u32, stack3=lparam:u32 -> eax",
        check = tag(0xe1)
    )]
    fn wnd_proc(ctx: &mut Ctx, _hwnd: u32, _msg: u32, _wparam: u32, lparam: u32) -> u32 {
        let sum = ctx.rd32(SUM);
        ctx.wr32(SUM, sum + lparam);
        5
    }

    /// EAX + EDX + ESI + the stack argument; writes the x87 state it is given, then changes it.
    #[port(0x401020, abi = "eax=a:u32, edx=b:u32, esi=c:u32, stack0=d:u32 -> eax", check = tag(0xe2))]
    fn add(ctx: &mut Ctx, a: u32, b: u32, c: u32, d: u32) -> u32 {
        let mut f = ctx.fpu();
        ctx.wr32(SEEN, u32::from(f.cw));
        f.cw = 0x7f;
        ctx.set_fpu(&f);
        a + b + c + d
    }

    /// Polls: a console call of it is cut short.
    #[port(0x401030, abi = "-> eax", check = tag(0xe3), resumable)]
    fn waits(ctx: &mut Resumable) -> u32 {
        let _live = Flag::new();
        ctx.peek_message(MSG, true);
        7
    }

    fn exe() -> Vec<u8> {
        let mut c = vec![0x90; 0x40];
        for (at, mark) in [(MAIN, 0xe0), (WND_PROC, 0xe1), (ADD, 0xe2), (WAITS, 0xe3)] {
            let o = (at - 0x401000) as usize;
            c[o..o + 8].copy_from_slice(&stub(mark));
        }
        crate::pe::testing::exe(&c, &["ExitProcess"])
    }

    fn dir() -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("rl-flat-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("TEST.EXE"), exe()).unwrap();
        d
    }

    fn flat(program: u8) -> FlatMachine {
        PROGRAM.set(program);
        let d = dir();
        let mut m = FlatMachine::with_natives(&d.join("TEST.EXE"), &d, &d, &d, &Selection::all()).unwrap();
        m.st.core.win.windows.push(rl_host::win32::Window { proc_: WND_PROC });
        m.st.core.frame_interval = std::time::Duration::ZERO;
        m
    }

    #[test]
    fn the_x87_state_is_kept_between_steps() {
        let mut m = flat(3);
        assert_eq!(m.step().unwrap(), None);
        assert_eq!(rd32(m.core(), SEEN), 0, "Unicorn's reset state");
        assert_eq!(m.step().unwrap(), Some(2 + 0x27f));
    }

    /// Code that is no port is fatal: the port never goes on, and the machine stays stopped.
    #[test]
    fn a_call_of_guest_code_stops_the_machine() {
        let mut m = flat(1);
        assert_eq!(m.step().unwrap(), None);
        let e = m.step().unwrap_err().to_string();
        assert!(e.contains("0x401f80 is not a port"), "{e}");
        assert!(m.step().is_err(), "sticky");
        assert_eq!(m.console_call(ADD, [0; 4], None, None, &[0]), Err(e));
        assert_eq!((LIVE.get(), AFTER_FAILURE.get()), (1, 0));
        drop(m);
        assert_eq!(LIVE.get(), 0);
    }

    #[test]
    fn the_entry_point_may_not_return() {
        let mut m = flat(2);
        let e = m.step().unwrap_err().to_string();
        assert!(e.contains("the entry point returned"), "{e}");
        assert!(m.step().is_err());
    }

    #[test]
    fn the_console_calls_ports_and_puts_the_state_back() {
        let mut m = flat(0);
        assert_eq!(m.step().unwrap(), None);
        let (regs, mut fpu) = (m.st.regs, m.st.fpu);
        fpu.cw = 0x37f;
        m.st.fpu = fpu;
        assert_eq!(m.console_call(ADD, [1, 20, 0, 0], Some(300), None, &[4000]), Ok(4321));
        assert_eq!((m.st.regs, m.st.fpu), (regs, fpu));
        assert_eq!(rd32(m.core(), SEEN), 0x37f);
        // The arguments went below the stopped guest's ESP, less 0x100.
        let esp = regs.esp - 0x100 - 8;
        assert_eq!((rd32(m.core(), esp), rd32(m.core(), esp + 4)), (CALL_TRAP, 4000));
        // The console's commands, through it.
        assert_eq!(m.console("call 401020 1 2 0 0 3 esi=4"), "EAX = 0xa");
        let e = m.console_call(GUEST, [0; 4], None, None, &[]).unwrap_err();
        assert!(e.contains("guest code would run at 0x401f80"), "{e}");
        assert!(m.st.failure.is_none(), "the console's error is not fatal");
        // One that yields is cut short (and unwound), and the game goes on.
        let live = LIVE.get();
        let e = m.console_call(WAITS, [0; 4], None, None, &[]).unwrap_err();
        assert!(e.contains("ceder o controle"), "{e}");
        assert_eq!(LIVE.get(), live);
        assert_eq!(m.st.regs, regs);
        m.core_mut().quit = true;
        assert_eq!(m.step().unwrap(), None, "the quit message");
        assert_eq!(m.step().unwrap(), Some(0));
    }

    #[test]
    fn tools_that_need_the_emulator_are_refused() {
        // SAFETY: no other test of this crate reads `RL_STUBS`.
        unsafe { std::env::set_var("RL_STUBS", "/nonexistent") };
        let d = dir();
        let e = FlatMachine::new(&d.join("TEST.EXE"), &d, &d, &d).err().unwrap().to_string();
        // SAFETY: as above.
        unsafe { std::env::remove_var("RL_STUBS") };
        assert!(e.contains("RL_STUBS needs the emulator"), "{e}");
    }

    #[test]
    fn code_sections_are_the_executable_ones() {
        assert_eq!(code_sections(b"not an exe"), []);
        // The test exe marks no section executable.
        assert_eq!(code_sections(&exe()), []);
    }

    /// The comparisons with the emulator.
    #[cfg(feature = "emu")]
    mod emu {
        use super::*;
        use crate::core::wr32;
        use crate::machine::Machine;

        /// One step as the frontend sees it: what it returned, whether the frame ended, [`SUM`].
        type Seen = (Option<u32>, bool, u32);

        /// Steps to the exit, posting a mouse move of lParam `.1` before step `.0` and asking to quit
        /// before step `quit`.
        fn run(m: &mut dyn Driver, post: &[(usize, u32)], quit: usize) -> Vec<Seen> {
            let mut seen = Vec::new();
            for i in 0..100 {
                for (_, lparam) in post.iter().filter(|p| p.0 == i) {
                    crate::input::post(m.core_mut(), 0x200, 0, *lparam);
                }
                m.core_mut().quit |= i == quit;
                m.core_mut().yielded_idle = false;
                let code = m.step().unwrap();
                seen.push((code, m.core().yielded_idle, rd32(m.core(), SUM)));
                if code.is_some() {
                    return seen;
                }
            }
            panic!("did not exit");
        }

        fn emu(program: u8) -> Machine {
            PROGRAM.set(program);
            let d = dir();
            let mut m = Machine::with_natives(&d.join("TEST.EXE"), &d, &d, &d, &Selection::all()).unwrap();
            m.core_mut().win.windows.push(rl_host::win32::Window { proc_: WND_PROC });
            m.core_mut().frame_interval = std::time::Duration::ZERO;
            m
        }

        #[test]
        fn it_starts_where_the_emulator_starts() {
            let m = emu(0);
            assert_eq!(crate::native::read_regs(&m.uc), RESET_REGS);
            assert_eq!(crate::native::read_fpu(&m.uc), reset_fpu());
        }

        #[test]
        fn memory_is_laid_out_as_the_emulator_lays_it_out() {
            let (f, e) = (flat(0), emu(0));
            let blocks = |c: &Core| c.ram.iter().map(|r| (r.base(), r.len())).collect::<Vec<_>>();
            let emu_blocks = blocks(e.core());
            assert_eq!(blocks(f.core()), emu_blocks[..emu_blocks.len() - 1], "all but the emulator's GDT");
            for (base, len) in blocks(f.core()) {
                let a = crate::machine::rd_bytes(f.core(), base, len as usize);
                assert!(a == crate::machine::rd_bytes(e.core(), base, len as usize), "{base:#x}");
            }
            assert_eq!(rd32(f.core(), crate::pe::testing::slot(0)), crate::machine::STUB_BASE + 16);
            assert_eq!(f.core().com.table.next_stub, e.core().com.table.next_stub);
        }

        /// The flat machine takes the steps the emulator takes, with the same host state at each.
        #[test]
        fn steps_are_those_of_the_emulator() {
            let post = [(0, 7), (0, 5), (2, 100), (4, 1)];
            let want = run(&mut emu(0), &post, 6);
            assert!(want.len() > 8, "{want:?}");
            assert_eq!(want.last().unwrap().0, Some(113));
            let mut m = flat(0);
            assert_eq!(run(&mut m, &post, 6), want);
            assert_eq!(LIVE.get(), 1, "suspended in the exit");
            drop(m);
            assert_eq!(LIVE.get(), 0);
        }

        #[test]
        fn the_emulator_and_the_flat_machine_answer_the_console_alike() {
            let mut e = emu(0);
            assert_eq!(e.step(0).unwrap(), None);
            let mut f = flat(0);
            assert_eq!(f.step().unwrap(), None);
            for line in ["call 401020 1 2 0 0 3 esi=4", "poke 403100 77 1", "peek 403100 4"] {
                assert_eq!(e.console(line), f.console(line), "{line}");
            }
            assert_eq!(rd32(e.core(), SEEN), rd32(f.core(), SEEN));
            let esp = f.st.regs.esp - 0x100 - 8;
            assert_eq!(rd32(e.core(), esp), rd32(f.core(), esp));
            wr32(f.core_mut(), SUM, 0);
        }
    }
}
