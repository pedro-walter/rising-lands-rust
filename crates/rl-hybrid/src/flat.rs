//! The flat machine (P5-05): the game without a CPU. Guest memory is the core's ([`Core::ram`],
//! laid out as [`Core::map_guest`] does), the native entry point (`crt::startup::entry`) runs on a
//! coroutine, ports call ports ([`Backend::native`]), imports are host services. A call of
//! anything that is not a port is fatal ([`FlatError`]): there is no guest code to run.
//!
//! A step ends where the game polls the message queue (an empty poll ends the frame too), pauses
//! around a window procedure, or exits (the last step). Between steps the coroutine is suspended
//! and the host may use the machine: input, the lockstep replay, the debug console ([`Console`]).
//!
//! The guest's registers are kept only as far as anyone sees them: the entry point is entered with
//! the CPU's reset values, and a stop leaves the stack pointer of the poll there (where the
//! console's calls go below). The x87 state is a [`Fpu`] the ports read and write.
//!
//! # Aliasing
//!
//! The coroutine keeps no reference to the machine while suspended; each
//! resume hands it the address of the machine's state, and every use borrows it anew for a call
//! that cannot suspend ([`Link::with`]).

use crate::core::{AsCore, Backend as HostBackend, CALL_TRAP, Console, Core, Driver};
use crate::natives::Natives;
use crate::recording::state::Cpu;
use corosensei::stack::DefaultStack;
use corosensei::{Coroutine, CoroutineResult, Yielder};
use rl_game::bridge::{Ref, State};
use rl_game::input::group_press::GroupKey;
use rl_game::port::{AiNotice, AiTick, Backend, Began, Ctx, F80, Fpu, GUARD_LEN, Poll, Port, Regs, RulesAhead};
use rl_game::rules::Rules;
use rl_game::savegame::extra::LeftOut;
use rl_mem::STACK_TOP;
use std::cell::Cell;
use std::error::Error;
use std::path::Path;

/// Stack of the game's coroutine: as a Linux main thread's.
const STACK_SIZE: usize = 8 << 20;
/// Told when a saved game has data of ours that is damaged or of a later build ([`LeftOut`]).
const EXTRA_LEFT_OUT: &str = "Parte dos dados deste jogo salvo não pôde ser lida; a partida segue sem ela";

/// The registers the game starts with (the CPU's reset values, ESP below the top of the stack).
pub const RESET_REGS: Regs =
    Regs { eax: 0, ebx: 0, ecx: 0, edx: 0, esi: 0, edi: 0, ebp: 0, esp: STACK_TOP - 0x100, eflags: 2 };

/// The x87 state the game starts with (all zero, no register tagged empty).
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
    /// A machine running the executable `exe`, with the ported functions whose guards match its
    /// code.
    pub fn new(exe: &Path, install: &Path, disc: &Path, userdir: &Path) -> Result<FlatMachine, Box<dyn Error>> {
        let zero_code = std::env::var_os("RL_FLAT_ZERO_CODE").is_some_and(|v| v == "1");
        FlatMachine::load(exe, install, disc, userdir, zero_code)
    }

    /// [`FlatMachine::new`], with the code sections zeroed if `zero_code`.
    fn load(
        exe: &Path,
        install: &Path,
        disc: &Path,
        userdir: &Path,
        zero_code: bool,
    ) -> Result<FlatMachine, Box<dyn Error>> {
        let bytes = std::fs::read(exe)?;
        let img = rl_mem::pe::load(&bytes)?;
        let mut core = Core::new(install, disc, userdir);
        core.exe = exe.into();
        core.map_guest(&img)?;
        let natives = crate::natives::select(crate::natives::log_from_env(), |a| {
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
        if zero_code {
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
        crate::recording::before_step(self);
        crate::lockstep::before_step(self);
        self.st.core.import_state();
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
        crate::recording::after_step(&mut self.st.core);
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

    fn cpu(&self) -> Cpu {
        Cpu { regs: self.st.regs, fpu: self.st.fpu }
    }

    fn set_cpu(&mut self, cpu: Cpu) {
        (self.st.regs, self.st.fpu) = (cpu.regs, cpu.fpu);
    }
}

impl Console for FlatMachine {
    /// The arguments and [`CALL_TRAP`] go below the stopped guest's ESP less 0x100, the port runs (a resumable one on a coroutine of its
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
            return Err(format!("no port at {target:#x}: there is no guest code to run"));
        };
        // The console works on guest memory, the port on the structs.
        let imported = self.st.core.import_state();
        let (saved_regs, saved_fpu) = (self.st.regs, self.st.fpu);
        let mut esp = saved_regs.esp.wrapping_sub(0x100);
        for a in stack.iter().rev() {
            esp = esp.wrapping_sub(4);
            mem_write(&mut self.st.core, esp, &a.to_le_bytes());
        }
        esp = esp.wrapping_sub(4);
        mem_write(&mut self.st.core, esp, &CALL_TRAP.to_le_bytes());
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
        if imported {
            self.st.core.export_state();
        }
        if let Some(f) = &self.st.failure {
            return Err(format!("flat machine stopped: {f}"));
        }
        if stopped_early { Err("a funcao do jogo pediu para ceder o controle".into()) } else { Ok(eax) }
    }
}

/// Reads guest memory with `rl_mem`'s per-byte policy (unmapped bytes read 0).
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
pub(crate) fn mem_write(core: &mut Core, addr: u32, data: &[u8]) {
    // Fix C20: the host notes where a computer clan's tick writes.
    if let Some(log) = core.netsync.ai_writes.as_mut() {
        log.push((addr, data.len() as u32));
    }
    if !core.write(addr, data) {
        for (i, b) in data.iter().enumerate() {
            core.write(addr.wrapping_add(i as u32), &[*b]);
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
        self.link.with(|st| mem_write(&mut st.core, addr, data));
    }
}

impl Backend for FlatBackend<'_, '_> {
    fn host(&mut self) -> rl_host::Services<'_> {
        // SAFETY: as in `Link::with`; the borrow lasts as long as that of `self`, and a suspension
        // needs `self` too.
        unsafe { &mut *self.link.st.get() }.core.services()
    }

    fn rules(&self) -> Rules {
        self.link.with(|st| st.core.rules)
    }

    fn state(&self) -> &State {
        // SAFETY: as in `host`: the borrow lasts as long as that of `self`.
        unsafe { &*self.link.st.get() }.core.bridge.state()
    }

    fn state_mut(&mut self) -> &mut State {
        // SAFETY: as in `host`.
        unsafe { &mut *self.link.st.get() }.core.bridge.state_mut()
    }

    fn export_state(&mut self) -> bool {
        self.link.with(|st| st.core.export_state())
    }

    fn import_state(&mut self) {
        self.link.with(|st| st.core.import_state());
    }

    fn reference(&mut self, p: u32, into: &[&'static str]) -> Ref {
        self.link.with(|st| st.core.reference(p, into))
    }

    fn find_field(&self, p: u32, into: &[&'static str]) -> Ref {
        self.link.with(|st| st.core.reference(p, into))
    }

    fn address(&self, r: Ref) -> u32 {
        self.link.with(|st| st.core.address(r))
    }

    fn owned_bytes(&self, addr: u32, len: usize) -> Vec<Option<u8>> {
        self.link.with(|st| st.core.owned_bytes(addr, len))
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

    fn group_key(&mut self, key: GroupKey) -> bool {
        self.link.with(|st| st.core.player_features && st.core.group_press.key(key))
    }

    fn research_in_panel(&mut self) -> bool {
        self.link.with(|st| st.core.player_features)
    }

    fn rally_on_screen(&mut self) -> bool {
        self.link.with(|st| st.core.player_features)
    }

    fn queues_on_screen(&mut self) -> bool {
        self.link.with(|st| st.core.player_features)
    }

    fn queue_row_drawn(&mut self, height: u16) {
        self.link.with(|st| st.core.queue_row = height);
    }

    fn game_began(&mut self, how: Began) {
        self.link.with(|st| st.core.began = Some(how));
    }

    fn campaign_screens(&mut self) -> bool {
        self.link.with(|st| st.core.campaign_screens)
    }

    fn own_texts(&mut self) -> bool {
        self.link.with(|st| st.core.vfs.own_texts)
    }

    fn campaign_chosen(&mut self, entry: u8) {
        self.link.with(|st| st.core.campaign_chosen = Some(entry));
    }

    fn rules_ahead(&mut self, slot: Option<u8>) -> Option<RulesAhead> {
        self.link.with(|st| crate::rules_ahead::ahead(&st.core, slot))
    }

    fn game_file(&mut self, path: &str) -> Option<Vec<u8>> {
        self.link.with(|st| crate::rules_ahead::file(&st.core, path))
    }

    fn extra_left_out(&mut self, why: LeftOut) {
        self.link.with(|st| {
            // Of a newer build, or damaged: the player should know that something is missing.
            st.core.ui.toast(EXTRA_LEFT_OUT);
            eprintln!("[save] data of ours behind the saved game is left out: {why:?}");
        });
    }

    fn set_rules(&mut self, rules: Rules) {
        if let Err(e) = self.link.with(|st| st.core.set_rules(rules)) {
            eprintln!("error: {e}");
        }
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
pub(crate) mod tests {
    use super::*;
    use crate::core::rd32;
    use rl_game::port::{Mem, Resumable, guard, port};

    // Guest memory of the test program.
    const MSG: u32 = 0x403200;
    const SUM: u32 = 0x403240;
    const SEEN: u32 = 0x403244;
    // Program 4 (the lockstep tests'): the clock at the last empty poll, and the frames so far.
    pub(crate) const PUMP_SUM: u32 = SUM;
    pub(crate) const PUMP_TICK: u32 = 0x403248;
    pub(crate) const PUMP_FRAMES: u32 = 0x40324c;

    // The ports, each over a body nobody runs.
    const MAIN: u32 = 0x401000;
    const WND_PROC: u32 = 0x401010;
    const ADD: u32 = 0x401020;
    const WAITS: u32 = 0x401030;
    const WILD: u32 = 0x401050;
    const SEEDED: u32 = 0x401058;
    /// No port here.
    const GUEST: u32 = 0x401f80;

    /// `mov al, mark; ret; nop...`: the guard of a test port.
    pub(crate) const fn stub(mark: u8) -> [u8; 8] {
        [0xb0, mark, 0xc3, 0x90, 0x90, 0x90, 0x90, 0x90]
    }

    const fn tag(mark: u8) -> u32 {
        guard(&stub(mark))
    }

    thread_local! {
        /// What [`main`] does: 0 pump, 1 call guest code, 2 return, 3 the x87 state, 4 pump for ten
        /// frames, 5 the host's services, 6 pump for ever and look into files.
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
            // Adds up every message's lParam into [`SUM`], then notes the clock and counts the
            // frame at each empty poll; exits after ten.
            4 => loop {
                while ctx.peek_message(MSG, true) != 0 {
                    let sum = ctx.rd32(SUM) + ctx.rd32(MSG + 12);
                    ctx.wr32(SUM, sum);
                }
                let now = ctx.host().win32.time_get_time();
                ctx.wr32(PUMP_TICK, now);
                let frames = ctx.rd32(PUMP_FRAMES) + 1;
                ctx.wr32(PUMP_FRAMES, frames);
                if frames == 10 {
                    ctx.exit_process(0)
                }
            },
            // The same without an end; each frame the first bytes of two files are added too, and a third is written.
            6 => loop {
                while ctx.peek_message(MSG, true) != 0 {
                    let sum = ctx.rd32(SUM) + ctx.rd32(MSG + 12);
                    ctx.wr32(SUM, sum);
                }
                let now = ctx.host().win32.time_get_time();
                ctx.wr32(PUMP_TICK, now);
                let mut sum = ctx.rd32(SUM);
                for name in ["game.dat", "save.dat"] {
                    let mut w = ctx.host().win32;
                    let h = w.create_file(name, 0x8000_0000, 0, 3, 0);
                    if h != rl_host::win32::INVALID {
                        sum += u32::from(w.read_file(h, 1).1.first().copied().unwrap_or(0));
                        w.close_handle(h);
                    }
                }
                let mut w = ctx.host().win32;
                let h = w.create_file("out.dat", 0x4000_0000, 0, 2, 0);
                w.write_file(h, &sum.to_le_bytes());
                w.close_handle(h);
                drop(w);
                ctx.wr32(SUM, sum);
                let frames = ctx.rd32(PUMP_FRAMES) + 1;
                ctx.wr32(PUMP_FRAMES, frames);
            },
            5 => {
                services(ctx);
                ctx.exit_process(0)
            }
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

    /// What program 5 finds, a word each from [`SEEN`].
    fn services(ctx: &mut Resumable) {
        rl_game::rules_change::before_mission(ctx);
        let mut out = Vec::new();
        out.push(u32::from(ctx.rules() == Default::default()));
        // A port calls a port through the machine.
        let regs = Regs { eax: 1, edx: 2, esi: 3, ..Regs::default() };
        out.push(ctx.call(ADD, regs, &[4]).eax);
        // Not a network game: the computer clans run here, and nobody is told anything.
        out.push(u32::from(ctx.ai_tick_begin(2) == AiTick::Run));
        ctx.ai_tick_end(2);
        out.push(u32::from(ctx.deselect_by_command()));
        out.push(u32::from(ctx.ai_notice_for(1)));
        ctx.ai_notice(AiNotice { clan: 1, kind: 2, value: 3, slots: true });
        out.push(ctx.ai_notices().len() as u32);
        out.push(ctx.ai_notices().len() as u32);
        ctx.host().skipped_steps.clone_from(&6);
        // A key that is up does not end the step; one that is down does.
        out.push(ctx.get_async_key_state(0x20));
        out.push(ctx.get_async_key_state(0x41));
        out.push(ctx.get_message(MSG));
        out.push(ctx.rd32(MSG + 4));
        // Half of a word past the end of mapped memory is dropped, and reads as zero.
        let edge = rl_mem::HEAP_BASE + rl_mem::HEAP_SIZE - 2;
        ctx.wr32(edge, 0x4433_2211);
        out.push(ctx.rd32(edge));
        out.push(ctx.game_file("C:\\RISING\\TEST.EXE").map_or(0, |f| f.len() as u32));
        for (i, v) in out.into_iter().enumerate() {
            ctx.wr32(SEEN + 4 * i as u32, v);
        }
    }

    /// Calls what is no port, from a port that cannot yield.
    #[port(0x401050, abi = "-> eax", check = tag(0xe4))]
    fn wild(ctx: &mut Ctx) -> u32 {
        ctx.call(GUEST, Regs::default(), &[]);
        7
    }

    /// Answers the random seed and adds one to it.
    #[port(0x401058, abi = "-> eax", check = tag(0xe5))]
    fn seeded(ctx: &mut Ctx) -> u32 {
        let seed = ctx.state().rng.seed;
        ctx.state_mut().rng.seed += 1;
        seed
    }

    /// Polls: a console call of it is cut short.
    #[port(0x401030, abi = "-> eax", check = tag(0xe3), resumable)]
    fn waits(ctx: &mut Resumable) -> u32 {
        let _live = Flag::new();
        ctx.peek_message(MSG, true);
        7
    }

    fn exe() -> Vec<u8> {
        let mut c = vec![0x90; 0x60];
        for (at, mark) in [(MAIN, 0xe0), (WND_PROC, 0xe1), (ADD, 0xe2), (WAITS, 0xe3), (SEEDED, 0xe5), (WILD, 0xe4)] {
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

    pub(crate) fn flat(program: u8) -> FlatMachine {
        PROGRAM.set(program);
        let d = dir();
        let mut m = FlatMachine::new(&d.join("TEST.EXE"), &d, &d, &d).unwrap();
        m.st.core.win.windows.push(rl_host::win32::Window { proc_: WND_PROC });
        m.st.core.frame_interval = std::time::Duration::ZERO;
        m
    }

    #[test]
    fn the_x87_state_is_kept_between_steps() {
        let mut m = flat(3);
        assert_eq!(m.step().unwrap(), None);
        assert_eq!(rd32(m.core(), SEEN), 0, "the reset state");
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
        assert!(e.contains("no port at 0x401f80"), "{e}");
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

    /// The console sees what structs own at the original's address, and a port it calls sees what it wrote.
    #[test]
    fn the_console_and_the_ports_share_the_state() {
        for check in [false, true] {
            let mut m = flat(0);
            m.core_mut().bridge.check = check;
            assert_eq!(m.step().unwrap(), None);
            m.core_mut().bridge.state_mut().rng.seed = 0x0102_0304;
            assert_eq!(m.console("peek 497164 4"), "04 03 02 01");
            m.console("poke 497164 77 4");
            assert_eq!(m.core().bridge.state().rng.seed, 77);
            assert_eq!(m.console(&format!("call {SEEDED:x}")), "EAX = 0x4d");
            assert_eq!(m.core().bridge.state().rng.seed, 78);
            assert_eq!(m.console("peek 497164 4"), "4e 00 00 00");
            let seen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rd32(m.core(), 0x497164)));
            assert_eq!(seen.is_err(), check, "the old place, from outside");
        }
    }

    #[test]
    fn code_sections_are_the_executable_ones() {
        assert_eq!(code_sections(b"not an exe"), []);
        // The test exe marks no section executable.
        assert_eq!(code_sections(&exe()), []);
    }

    #[test]
    fn the_ports_reach_the_host_through_the_machine() {
        let mut m = flat(5);
        m.core_mut().keys[0x41] = true;
        m.core_mut().netsync.ai_notices_in = vec![AiNotice { clan: 0, kind: 1, value: 1, slots: false }];
        // The key that is down ends the first step.
        assert_eq!(m.step().unwrap(), None);
        assert_eq!(m.core().skipped_steps, 6);
        crate::input::post(m.core_mut(), 0x102, 7, 8);
        // Then GetMessage takes the posted message, which ends the second.
        assert_eq!(m.step().unwrap(), None);
        assert_eq!(Driver::step(&mut m).unwrap(), Some(0));
        let got: Vec<u32> = (0..13).map(|i| rd32(m.core(), SEEN + 4 * i)).collect();
        assert_eq!(got[..7], [1, 10, 1, 0, 0, 1, 0]);
        assert_eq!(got[7], 0, "key up");
        assert_ne!(got[8] & 0x8000, 0, "key down");
        assert_eq!(got[9..], [1, 0x102, 0x2211, exe().len() as u32]);
        assert_eq!(m.core().netsync.ai_notices_out.len(), 1);
    }

    /// The rules of a campaign reach the ports, and the change reaches the machine (P6-59).
    #[test]
    fn a_port_goes_over_to_the_campaigns_rules() {
        let mut m = flat(5);
        m.core_mut().keys[0x41] = true;
        let fixed = Rules::from(rl_game::rules::Profile::Fixed);
        m.core_mut().campaign_rules = Some(crate::rules_ahead::CampaignRules { chosen: fixed, ..Default::default() });
        assert_eq!(m.step().unwrap(), None);
        assert_eq!(m.core().rules, fixed);
    }

    #[test]
    fn a_console_call_of_a_port_that_calls_guest_code_stops_the_machine() {
        let mut m = flat(0);
        assert_eq!(m.step().unwrap(), None);
        let e = m.console_call(WILD, [0; 4], None, None, &[]).unwrap_err();
        assert!(e.contains("0x401f80 is not a port"), "{e}");
        assert!(m.step().is_err());
    }

    /// Loads the test exe after `patch`; `zero` as `RL_FLAT_ZERO_CODE=1`.
    fn load(patch: impl FnOnce(&mut Vec<u8>), zero: bool) -> Result<FlatMachine, String> {
        let d = dir();
        let mut bytes = exe();
        patch(&mut bytes);
        std::fs::write(d.join("TEST.EXE"), bytes).unwrap();
        FlatMachine::load(&d.join("TEST.EXE"), &d, &d, &d, zero).map_err(|e| e.to_string())
    }

    #[test]
    fn the_entry_point_must_be_a_resumable_port() {
        // The optional header's entry point, at 0x58 + 16 in the test exe.
        let entry = |rva: u32| move |b: &mut Vec<u8>| b[0x68..0x6c].copy_from_slice(&rva.to_le_bytes());
        let e = load(entry(0x1f80), false).err().unwrap();
        assert!(e.contains("0x401f80 is not a port"), "{e}");
        let e = load(entry(ADD - 0x40_0000), false).err().unwrap();
        assert!(e.contains("0x401020 is not a resumable port"), "{e}");
    }

    /// Makes the test exe's first section code, in a form `goblin` reads: it wants the PE header
    /// past 0x40, and besides what the loader reads the section and file alignments and the number
    /// of data directories.
    fn mark_code(b: &mut [u8]) {
        b.copy_within(0x40..0x1b0, 0x48);
        b[0x40..0x48].fill(0);
        b[0x3c] = 0x48;
        let opt = 0x60;
        for (at, v) in [(32, 0x1000u32), (36, 0x200), (92, 16), (0xe0 + 36, 0x6000_0020)] {
            b[opt + at..opt + at + 4].copy_from_slice(&v.to_le_bytes());
        }
    }

    #[test]
    fn the_code_sections_can_be_zeroed_once_the_guards_are_checked() {
        let mut bytes = exe();
        mark_code(&mut bytes);
        goblin::pe::PE::parse(&bytes).expect("a well-formed exe");
        assert_eq!(code_sections(&bytes), [(0x40_1000, 0x40_2000)]);
        let plain = load(|b| mark_code(b), false).unwrap();
        assert_eq!(crate::core::rd_bytes(plain.core(), ADD, 1), [0xb0]);
        let mut m = load(|b| mark_code(b), true).unwrap();
        assert_eq!(crate::core::rd_bytes(m.core(), ADD, 8), [0; 8]);
        assert!(m.st.natives.get(ADD).is_some(), "checked before");
        // Reads of the zeroed code are noted, once per address; others are not.
        let seen = |m: &FlatMachine| m.st.code_reads.as_ref().unwrap().1.iter().copied().collect::<Vec<_>>();
        for addr in [ADD, ADD, 0x40_0ffc, 0x40_0ffe, 0x40_1ffe, 0x40_2000] {
            mem_read(&mut m.st, addr, &mut [0; 4]);
        }
        assert_eq!(seen(&m), [0x40_0ffe, ADD, 0x40_1ffe]);
    }
}
