//! Resumable ports (`docs/HYBRID.md` §7): native code that stops for the host in mid-function.
//!
//! A port marked `resumable` runs on a coroutine of its own ([`Task`]). At a yield point it
//! suspends, [`crate::machine::Machine::step`] returns as it does when a stub yields, and the
//! next step resumes it. Guest code it calls may yield too: the nested run has then ended with
//! an action pending, the coroutine suspends, the step acts on it, and the resumed coroutine
//! starts the CPU again where the action says. So nothing is ever suspended inside an
//! `emu_start`: between steps Unicorn is at rest, and the host may run guest code of its own.
//!
//! Plain ports do not come here (they run in [`crate::native`], on the caller's stack), except
//! when a resumable one calls them; they may not yield either way.
//!
//! # Aliasing
//!
//! The machine belongs to whoever steps it, so the coroutine keeps no reference to it while
//! suspended: each resume hands it the machine's address ([`Resume::uc`]), and every use
//! borrows it anew for a call that cannot suspend ([`Running::with`]).

use crate::machine::{Action, AsCore, Uc, reg, set_reg};
use crate::native::{self, MAX_NESTED, NESTED_RET, NestedError, UcBackend, read_regs, write_regs};
use corosensei::stack::DefaultStack;
use corosensei::{Coroutine, CoroutineResult, Yielder};
use rl_game::port::{Backend, Ctx, Fpu, Poll, Port, Regs};
use std::cell::Cell;
use unicorn_engine::RegisterX86;

/// Stack of a coroutine: as a Linux main thread's, since the whole game ends up on one. Only
/// what is touched takes memory (Windows reserves it and commits it as it grows).
const STACK_SIZE: usize = 8 << 20;

/// What a resume hands over.
struct Resume {
    uc: *mut Uc<'static>,
    /// Where the CPU goes on, if the coroutine stopped in guest code.
    pc: u32,
}

/// A resumable port in progress. Dropping it while suspended unwinds its stack (its locals are
/// dropped; nothing of it touches the machine any more).
pub struct Task {
    co: Coroutine<Resume, (), (), DefaultStack>,
}

impl Task {
    /// A task for `port`, which the CPU has just stopped for. `stack` is one to use again
    /// ([`Task::into_stack`]).
    pub fn new(port: &'static Port, stack: Option<DefaultStack>) -> Task {
        let stack = stack.unwrap_or_else(|| DefaultStack::new(STACK_SIZE).expect("memory for a coroutine's stack"));
        Task {
            co: Coroutine::with_stack(stack, move |yielder, first: Resume| {
                Running { uc: Cell::new(first.uc), yielder }.run_port(port);
            }),
        }
    }

    /// Runs the port until it yields (false; what [`crate::machine::Machine::step`] is to do is
    /// in `State::pending`) or returns (true; the CPU goes on at EIP). `pc` is where to go on in
    /// guest code, if it last stopped there. A panic in the port goes on in the caller.
    ///
    /// A failed guest call is a yield that is never resumed: `State::nested_failure` is set.
    pub fn resume(&mut self, uc: &mut Uc<'_>, pc: u32) -> bool {
        let uc = (&raw mut *uc).cast::<Uc<'static>>();
        match self.co.resume(Resume { uc, pc }) {
            CoroutineResult::Yield(()) => false,
            CoroutineResult::Return(()) => true,
        }
    }

    /// The stack of a port that has returned.
    pub fn into_stack(self) -> Option<DefaultStack> {
        self.co.done().then(|| self.co.into_stack())
    }
}

/// The inside of a [`Task`].
struct Running<'y> {
    uc: Cell<*mut Uc<'static>>,
    yielder: &'y Yielder<Resume, ()>,
}

impl Running<'_> {
    /// Uses the machine. `f` must not suspend (it cannot: it has no `Running`).
    fn with<R>(&self, f: impl FnOnce(&mut Uc<'static>) -> R) -> R {
        // SAFETY: the address comes from the `&mut` of the `Task::resume` under way, which does
        // not use it until this coroutine suspends; `f` ends before that, and no other borrow is
        // live (they all last one call of `with`, or of a `CoBackend` method).
        f(unsafe { &mut *self.uc.get() })
    }

    /// Ends the step. Returns where the CPU goes on, in the next one.
    fn suspend(&self) -> u32 {
        let r = self.yielder.suspend(());
        self.uc.set(r.uc);
        r.pc
    }

    /// After a failed guest call (fatal, `docs/HYBRID.md` §2): never goes on.
    fn fail(&self) -> ! {
        loop {
            self.suspend();
        }
    }

    fn fail_with(&self, e: NestedError) -> ! {
        self.with(|uc| native::fail(uc, e));
        self.fail()
    }

    fn check(&self) {
        if self.with(|uc| uc.get_data().nested_failure.is_some()) {
            self.fail();
        }
    }

    /// The whole call of a resumable port, including the return ([`native::run_port`]).
    fn run_port(&self, p: &'static Port) {
        let mut regs = self.with(|uc| {
            uc.get_data_mut().natives.count(p.addr);
            read_regs(uc)
        });
        let esp = regs.esp;
        (p.call)(&mut Ctx::resumable(&mut CoBackend { run: self }, esp), &mut regs);
        self.with(|uc| crate::win32::flush_notices(uc.core_mut()));
        self.check();
        self.with(|uc| native::return_from(uc, p, regs, None));
    }

    /// [`native::call_guest`] of a callee that may yield.
    fn call_guest(&self, target: u32, args: &[u32]) {
        self.check();
        if self.with(|uc| uc.get_data().no_guest) {
            self.fail_with(NestedError::NoGuest { target });
        }
        let depth = self.with(|uc| uc.get_data().nested_depth);
        if depth >= MAX_NESTED {
            self.fail_with(NestedError::TooDeep { depth });
        }
        let esp0 = self.with(|uc| {
            uc.get_data_mut().nested_depth = depth + 1;
            native::push_call(uc, args)
        });
        let mut pc = target;
        loop {
            let r = self.with(|uc| uc.emu_start(pc.into(), NESTED_RET.into(), 0, 0));
            let eip = self.with(|uc| reg(uc, RegisterX86::EIP));
            if let Err(e) = r {
                self.fail_with(NestedError::Fault { error: format!("{e:?}"), eip });
            }
            if let Some(p) = self.with(|uc| uc.get_data_mut().pending_port.take()) {
                if p.resumable {
                    self.run_port(p);
                } else {
                    self.with(|uc| native::run_port(uc, p));
                }
                self.check();
                pc = self.with(|uc| reg(uc, RegisterX86::EIP));
                continue;
            }
            self.check();
            if self.with(|uc| uc.get_data().pending.is_some()) {
                pc = self.suspend();
                continue;
            }
            if eip != NESTED_RET {
                self.fail_with(NestedError::Interrupted { eip });
            }
            break;
        }
        self.with(|uc| {
            uc.get_data_mut().nested_depth = depth;
            set_reg(uc, RegisterX86::ESP, esp0);
        });
    }
}

/// [`Backend`] of a port on a coroutine: [`UcBackend`] for a moment at each call.
struct CoBackend<'r, 'y> {
    run: &'r Running<'y>,
}

impl CoBackend<'_, '_> {
    fn with<R>(&self, f: impl FnOnce(&mut UcBackend<'_, 'static>) -> R) -> R {
        self.run.with(|uc| f(&mut UcBackend { uc, touched: false }))
    }

    /// Ends the step here, leaving `action` to the driver and the stack pointer at `esp`.
    fn stop(&mut self, action: Action, esp: u32) {
        self.run.with(|uc| {
            set_reg(uc, RegisterX86::ESP, esp);
            crate::win32::flush_notices(uc.core_mut());
            uc.get_data_mut().pending = Some(action);
        });
        self.run.suspend();
    }
}

impl rl_mem::Mem for CoBackend<'_, '_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.with(|b| b.rd_bytes(addr, out));
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.with(|b| b.wr_bytes(addr, data));
    }
}

impl Backend for CoBackend<'_, '_> {
    fn host(&mut self) -> rl_host::Services<'_> {
        // SAFETY: as in `Running::with`; the borrow lasts as long as that of `self`, and a
        // suspension needs `self` too.
        unsafe { &mut *self.run.uc.get() }.get_data_mut().services()
    }

    fn rules(&self) -> rl_game::rules::Rules {
        self.with(|b| b.rules())
    }

    fn native(&self, addr: u32) -> Option<&'static Port> {
        self.with(|b| b.native(addr))
    }

    fn call_guest(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String> {
        let r = self.with(|b| b.call_guest(addr, regs, stack));
        if r.is_err() {
            self.run.fail();
        }
        r
    }

    fn call_guest_resumable(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String> {
        self.run.with(|uc| crate::netsync::guest_ran(uc.core_mut()));
        self.run.with(|uc| write_regs(uc, regs, None));
        self.run.call_guest(addr, stack);
        *regs = self.run.with(|uc| read_regs(uc));
        Ok(())
    }

    fn poll(&mut self, poll: Poll, esp: u32) -> u32 {
        self.run.check();
        let (value, msg) = self.run.with(|uc| {
            // Before the host's work: an empty poll paces the frame, and may run guest code.
            set_reg(uc, RegisterX86::ESP, esp);
            // `PostQuitMessage` since the last one: the poll answers it.
            crate::win32::flush_notices(uc.core_mut());
            match poll {
                Poll::PeekMessage { msg, remove } => {
                    let (r, m) = crate::win32::poll_message(uc.core_mut(), false, remove);
                    (r, m.map(|m| (msg, m)))
                }
                Poll::GetMessage { msg } => {
                    let (r, m) = crate::win32::poll_message(uc.core_mut(), true, true);
                    (r, m.map(|m| (msg, m)))
                }
                Poll::AsyncKeyState { key } => (crate::win32::async_key_state(uc.core(), key), None),
            }
        });
        if let Some((at, m)) = msg {
            let bytes: Vec<u8> = m.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.host_wr_bytes(at, &bytes);
        }
        if !matches!(poll, Poll::AsyncKeyState { .. }) || value != 0 {
            self.stop(Action::Continue, esp);
        }
        value
    }

    fn pause(&mut self, esp: u32) {
        self.run.check();
        self.stop(Action::Continue, esp);
    }

    fn exit(&mut self, code: u32, esp: u32) -> ! {
        self.run.check();
        self.stop(Action::Exit(code), esp);
        // The driver does not go on after an exit.
        self.run.fail()
    }

    fn count(&mut self, p: &'static Port) {
        self.with(|b| b.count(p));
    }

    fn ai_tick_begin(&mut self, clan: u8) -> rl_game::port::AiTick {
        self.with(|b| b.ai_tick_begin(clan))
    }

    fn deselect_by_command(&mut self) -> bool {
        self.with(|b| b.deselect_by_command())
    }

    fn ai_tick_end(&mut self, clan: u8) {
        self.with(|b| b.ai_tick_end(clan));
    }

    fn ai_notice_for(&mut self, clan: u8) -> bool {
        self.with(|b| b.ai_notice_for(clan))
    }

    fn ai_notice(&mut self, notice: rl_game::port::AiNotice) {
        self.with(|b| b.ai_notice(notice));
    }

    fn ai_notices(&mut self) -> Vec<rl_game::port::AiNotice> {
        self.with(|b| b.ai_notices())
    }

    fn fpu(&self) -> Fpu {
        self.with(|b| b.fpu())
    }

    fn set_fpu(&mut self, fpu: &Fpu) {
        self.with(|b| b.set_fpu(fpu));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::testing::machine_with;
    use crate::machine::{Machine, rd32};
    use crate::pe::testing::slot;
    use rl_game::port::{Mem, Resumable, Selection, guard, port};
    use std::cell::RefCell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::rc::Rc;

    // Guest memory of the test program.
    const MSG: u32 = 0x403200;
    const SUM: u32 = 0x403240;
    const OUT: u32 = 0x403244;

    // Guest functions. The first eight bytes of each ported one are its guard.
    const DRAIN: u32 = 0x401400;
    const WND_PROC: u32 = 0x401480;
    const NEST: u32 = 0x4014c0;
    const PLAIN: u32 = 0x401500;
    const VIA_PLAIN: u32 = 0x401580;
    const RECURSE: u32 = 0x4015c0;
    const GUEST_RECURSE: u32 = 0x401600;
    const FAULT: u32 = 0x401640;
    const PANIC: u32 = 0x401680;
    const QUIT: u32 = 0x4016c0;
    const GUEST_QUIT: u32 = 0x401700;
    const DEEP: u32 = 0x401740;
    const KEY: u32 = 0x401780;
    const PUMP: u32 = 0x4017c0;
    const EXITS: u32 = 0x401f00;

    /// The guard of a port whose original is `mark` and `nop`s.
    const fn tag(mark: u8) -> u32 {
        guard(&stub(mark))
    }

    /// A body nobody runs (`mov al, mark; ret`): only its port does.
    const fn stub(mark: u8) -> [u8; 8] {
        [0xb0, mark, 0xc3, 0x90, 0x90, 0x90, 0x90, 0x90]
    }

    /// Empties the message queue, dispatching every message; answers [`SUM`], which the window
    /// procedure adds the lParams up in.
    #[port(0x401400, abi = "-> eax", check = guard(&DRAIN_HEAD), resumable)]
    fn drain(ctx: &mut Resumable) -> u32 {
        let _dropped = Flag::new();
        while ctx.peek_message(MSG, true) != 0 {
            ctx.dispatch_message(MSG, Regs::default());
        }
        ctx.rd32(SUM)
    }

    const DRAIN_HEAD: [u8; 8] = [0x6a, 1, 0x6a, 0, 0x6a, 0, 0x6a, 0];

    fn drain_code() -> Vec<u8> {
        let mut c = DRAIN_HEAD.to_vec();
        c.push(0x68); // push MSG; call [PeekMessageA]; test eax, eax; jz +13
        c.extend(MSG.to_le_bytes());
        c.extend([0xff, 0x15]);
        c.extend(slot(1).to_le_bytes());
        c.extend([0x85, 0xc0, 0x74, 0x0d, 0x68]); // push MSG; call [DispatchMessageA]; jmp top
        c.extend(MSG.to_le_bytes());
        c.extend([0xff, 0x15]);
        c.extend(slot(2).to_le_bytes());
        c.extend([0xeb, 0xdc]);
        c.push(0xa1); // mov eax, [SUM]; ret
        c.extend(SUM.to_le_bytes());
        c.push(0xc3);
        c
    }

    /// Calls [`DRAIN`] by address and adds 1.
    #[port(0x4014c0, abi = "-> eax", check = guard(&NEST_CODE), resumable)]
    fn nest(ctx: &mut Resumable) -> u32 {
        ctx.call(DRAIN, Regs::default(), &[]).eax + 1
    }

    const NEST_CODE: [u8; 8] = [0xe8, 0x3b, 0xff, 0xff, 0xff, 0x40, 0xc3, 0x90];

    /// A plain port that calls [`DRAIN`]: not allowed.
    #[port(0x401500, abi = "-> eax", check = tag(1))]
    fn plain(ctx: &mut Ctx) -> u32 {
        ctx.call(DRAIN, Regs::default(), &[]).eax
    }

    /// A resumable port that calls [`PLAIN`].
    #[port(0x401580, abi = "-> eax", check = tag(2), resumable)]
    fn via_plain(ctx: &mut Resumable) -> u32 {
        ctx.call(PLAIN, Regs::default(), &[]).eax
    }

    /// `n` levels of port, guest code, port, ...; polls at the bottom. Answers `n`.
    #[port(0x4015c0, abi = "eax=n:u32 -> eax", check = tag(3), resumable)]
    fn recurse(ctx: &mut Resumable, n: u32) -> u32 {
        if n == 0 {
            ctx.peek_message(MSG, true);
            return 0;
        }
        ctx.call(GUEST_RECURSE, Regs { eax: n, ..Regs::default() }, &[]).eax
    }

    /// dec eax; call RECURSE; inc eax; ret.
    const GUEST_RECURSE_CODE: [u8; 8] = [0x48, 0xe8, 0xba, 0xff, 0xff, 0xff, 0x40, 0xc3];

    /// Yields, then calls guest code that faults.
    #[port(0x401640, abi = "-> eax", check = tag(4), resumable)]
    fn fault(ctx: &mut Resumable) -> u32 {
        let _dropped = Flag::new();
        ctx.peek_message(MSG, true);
        loop {
            // Address 0x10 is not mapped. A failed call must not come back here.
            ctx.call(0x10, Regs::default(), &[]);
            AFTER_FAULT.set(AFTER_FAULT.get() + 1);
        }
    }

    /// Yields, then panics.
    #[port(0x401680, abi = "-> eax", check = tag(5), resumable)]
    fn panics(ctx: &mut Resumable) -> u32 {
        ctx.peek_message(MSG, true);
        panic!("the port panics");
    }

    /// Calls guest code that ends the program.
    #[port(0x4016c0, abi = "-> eax", check = tag(6), resumable)]
    fn quit(ctx: &mut Resumable) -> u32 {
        let _dropped = Flag::new();
        ctx.call(GUEST_QUIT, Regs::default(), &[]).eax
    }

    /// Ends the program itself, after a poll.
    #[port(0x401f00, abi = "", check = tag(10), resumable)]
    fn exits(ctx: &mut Resumable) {
        let _dropped = Flag::new();
        ctx.peek_message(MSG, true);
        ctx.host().win32.post_quit_message(0);
        ctx.exit_process(9)
    }

    /// Takes over half the coroutine's stack, and polls there.
    #[port(0x401740, abi = "-> eax", check = tag(7), resumable)]
    fn deep(ctx: &mut Resumable) -> u32 {
        fn level(ctx: &mut Resumable, n: u32) -> u32 {
            let mut big = [n as u8; 0x1_0000];
            std::hint::black_box(&mut big);
            if n == 0 {
                ctx.peek_message(MSG, true);
            } else {
                level(ctx, n - 1);
            }
            std::hint::black_box(&big).iter().map(|b| u32::from(*b == n as u8)).sum::<u32>() / 0x1_0000
        }
        level(ctx, (STACK_SIZE / 2 / 0x1_0000) as u32)
    }

    /// Polls a key until it is up; the polls in the low byte.
    #[port(0x401780, abi = "-> eax", check = tag(8), resumable)]
    fn key(ctx: &mut Resumable) -> u32 {
        (1..).find(|_| ctx.get_async_key_state(0x41) == 0).unwrap()
    }

    /// Gets a message after an empty queue, then asks to quit and polls as the game's main loop does.
    #[port(0x4017c0, abi = "-> eax", check = tag(9), resumable)]
    fn pump(ctx: &mut Resumable) -> u32 {
        let idle = ctx.get_message(MSG);
        ctx.host().win32.post_quit_message(0);
        let seen = ctx.peek_message(MSG, false);
        let quit = ctx.rd32(MSG + 4);
        idle | seen << 4 | ctx.get_message(MSG) << 8 | quit << 16
    }

    thread_local! {
        static LIVE: Cell<i32> = const { Cell::new(0) };
        static AFTER_FAULT: Cell<u32> = const { Cell::new(0) };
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

    /// Calls each of `targets` with EAX = 0x1e, stores EAX of the last one in [`OUT`], exits.
    fn boot(targets: &[u32], natives: &str) -> Machine {
        let mut c = Vec::new();
        for t in targets {
            c.extend([0xb8, 0x1e, 0, 0, 0, 0xe8]);
            c.extend(t.wrapping_sub(0x401000 + c.len() as u32 + 4).to_le_bytes());
        }
        c.push(0xa3);
        c.extend(OUT.to_le_bytes());
        c.extend([0x6a, 0x00, 0xff, 0x15]);
        c.extend(slot(0).to_le_bytes());
        let quit = [&[0x6a, 0x07, 0xff, 0x15][..], &slot(0).to_le_bytes()].concat(); // ExitProcess(7)
        // add [SUM], (dword [esp+16]); mov eax, 5; ret 16
        let wnd_proc =
            [&[0x8b, 0x44, 0x24, 0x10, 0x01, 0x05][..], &SUM.to_le_bytes(), &[0xb8, 5, 0, 0, 0, 0xc2, 0x10, 0x00]]
                .concat();
        let drain = drain_code();
        for (at, code) in [
            (DRAIN, &drain[..]),
            (WND_PROC, &wnd_proc),
            (NEST, &NEST_CODE),
            (PLAIN, &stub(1)),
            (VIA_PLAIN, &stub(2)),
            (RECURSE, &stub(3)),
            (GUEST_RECURSE, &GUEST_RECURSE_CODE),
            (FAULT, &stub(4)),
            (PANIC, &stub(5)),
            (QUIT, &stub(6)),
            (GUEST_QUIT, &quit),
            (DEEP, &stub(7)),
            (KEY, &stub(8)),
            (PUMP, &stub(9)),
            (EXITS, &stub(10)),
        ] {
            let o = (at - 0x401000) as usize;
            c.resize(c.len().max(o + code.len()), 0x90);
            c[o..o + code.len()].copy_from_slice(code);
        }
        let imports = ["ExitProcess", "PeekMessageA", "DispatchMessageA"];
        let mut m = machine_with(&c, &imports, &Selection::parse(natives).unwrap());
        let s = m.uc.get_data_mut();
        s.win.windows.push(rl_host::win32::Window { proc_: WND_PROC });
        s.frame_interval = std::time::Duration::ZERO;
        m
    }

    /// One step as the frontend sees it: what it returned, whether the frame ended, [`SUM`].
    type Seen = (Option<u32>, bool, u32);

    /// Steps to the exit, posting a message of lParam `.1` before step `.0`, with the console
    /// running guest code (`console`, while the port is suspended) between steps.
    fn run(m: &mut Machine, post: &[(usize, u32)], console: bool) -> Vec<Seen> {
        let mut seen = Vec::new();
        for i in 0..200 {
            for (_, lparam) in post.iter().filter(|p| p.0 == i) {
                crate::input::post(m.uc.core_mut(), 0x200, 0, *lparam);
            }
            m.uc.get_data_mut().yielded_idle = false;
            let code = m.step(0).unwrap();
            seen.push((code, m.uc.get_data().yielded_idle, rd32(&m.uc, SUM)));
            if code.is_some() {
                return seen;
            }
            if console {
                let before = read_regs(&m.uc);
                let args = [0x1000, 0x200, 0, 1000];
                assert_eq!(crate::debug::call_guest(&mut m.uc, WND_PROC, [0; 4], &args), Ok(5));
                assert_eq!(read_regs(&m.uc), before);
                let sum = rd32(&m.uc, SUM) - 1000;
                crate::machine::wr32(&mut m.uc, SUM, sum);
            }
        }
        panic!("did not exit");
    }

    const POSTS: [(usize, u32); 4] = [(0, 7), (0, 5), (2, 100), (4, 1)];

    /// A resumable port takes the steps the original takes, with the same host state at each;
    /// so does one whose nested guest call yields, in every mix of native and guest code.
    #[test]
    fn steps_are_those_of_the_original() {
        for (target, mixes) in [(DRAIN, &["0x401400"][..]), (NEST, &["0x4014c0", "0x401400", "0x4014c0,0x401400"])] {
            let mut guest = boot(&[target, target], "none");
            let want = run(&mut guest, &POSTS, false);
            assert!(want.len() > 12, "four polls with a message, three steps each, and the empty ones");
            assert_eq!(rd32(&guest.uc, SUM), 113);
            for mix in mixes {
                for console in [false, true] {
                    let mut m = boot(&[target, target], mix);
                    assert_eq!(run(&mut m, &POSTS, console), want, "{target:#x} with {mix}");
                    assert_eq!(rd32(&m.uc, OUT), rd32(&guest.uc, OUT));
                    assert_eq!(read_regs(&m.uc).esp, read_regs(&guest.uc).esp);
                    assert!(m.uc.get_data().natives.ports().iter().all(|p| p.resumable));
                    assert!(m.task.is_none() && m.spare_stack.is_some());
                    assert_eq!(m.uc.get_data().nested_depth, 0);
                }
            }
        }
        assert_eq!(LIVE.get(), 0);
    }

    /// A poll of a key yields only while it is down.
    #[test]
    fn a_key_poll_yields_while_the_key_is_down() {
        let mut m = boot(&[KEY], "0x401780");
        m.uc.get_data_mut().keys[0x41] = true;
        for _ in 0..3 {
            assert_eq!(m.step(0).unwrap(), None);
            assert!(m.task.is_some());
        }
        m.uc.get_data_mut().keys[0x41] = false;
        assert_eq!(m.step(0).unwrap(), Some(0));
        assert_eq!(rd32(&m.uc, OUT), 4);
    }

    /// `GetMessageA` answers 0 for the quit message, and the poll right after `PostQuitMessage` sees it.
    #[test]
    fn the_quit_message_is_seen_at_the_next_poll() {
        let mut m = boot(&[PUMP], "0x4017c0");
        let seen = run(&mut m, &[], false);
        assert_eq!(seen.iter().map(|s| s.1).collect::<Vec<_>>(), [true, false, false, false], "one empty queue");
        assert_eq!(rd32(&m.uc, OUT), 0x12_0011);
        // A message already in the queue comes first.
        let mut m = boot(&[PUMP], "0x4017c0");
        run(&mut m, &[(0, 1), (0, 2)], false);
        assert_eq!(rd32(&m.uc, OUT), 0x200_0111);
    }

    #[test]
    fn deep_stacks() {
        // Native and guest code taking turns down to the limit of nested calls, with Unicorn
        // translating and stopping at the bottom.
        let mut m = boot(&[RECURSE], "0x4015c0");
        let seen = run(&mut m, &[], true);
        assert_eq!((seen.len(), rd32(&m.uc, OUT)), (2, 0x1e));
        let mut m = boot(&[DEEP, RECURSE], "0x401740,0x4015c0");
        run(&mut m, &[], true);
        assert_eq!(rd32(&m.uc, OUT), 0x1e);
    }

    /// Past [`MAX_NESTED`] the failure is fatal, as on the host's own stack.
    #[test]
    fn nesting_too_deep_is_fatal() {
        let mut m = boot(&[RECURSE], "0x4015c0");
        // 0x1e to more levels than allowed.
        crate::machine::wr_bytes(&mut m.uc, 0x401001, &[100]);
        let e = m.step(0).unwrap_err().to_string();
        assert!(e.contains("TooDeep"), "{e}");
        assert!(m.step(0).is_err(), "sticky");
    }

    /// A guest call that fails inside a coroutine stops the machine for good, and the port never
    /// runs on.
    #[test]
    fn a_failed_guest_call_is_fatal() {
        let mut m = boot(&[FAULT], "0x401640");
        assert_eq!(m.step(0).unwrap(), None);
        let e = m.step(0).unwrap_err().to_string();
        assert!(e.contains("nested guest call failed: Fault"), "{e}");
        assert!(m.step(0).is_err(), "sticky");
        assert_eq!((LIVE.get(), AFTER_FAULT.get()), (1, 0));
        drop(m);
        assert_eq!((LIVE.get(), AFTER_FAULT.get()), (0, 0));
    }

    /// A plain port may not reach a yield, wherever it runs: guest code that does is a failed
    /// call, a resumable port panics.
    #[test]
    fn plain_ports_may_not_yield() {
        for (target, natives) in [(PLAIN, "0x401500"), (VIA_PLAIN, "0x401500,0x401580")] {
            let mut m = boot(&[target], natives);
            let e = m.step(0).unwrap_err().to_string();
            assert!(e.contains("nested guest call failed: Yielded"), "{e}");
            assert!(m.step(0).is_err(), "sticky");
            let mut m = boot(&[target], &format!("{natives},0x401400"));
            let e = catch_unwind(AssertUnwindSafe(|| m.step(0).is_ok())).unwrap_err();
            let e = e.downcast_ref::<String>().unwrap();
            assert!(e.contains("not resumable"), "{e}");
        }
        assert_eq!(LIVE.get(), 0);
    }

    /// A panic in a port goes out of the step that resumed it.
    #[test]
    fn a_panic_goes_on_in_the_caller() {
        let mut m = boot(&[PANIC], "0x401680");
        assert_eq!(m.step(0).unwrap(), None);
        let e = catch_unwind(AssertUnwindSafe(|| m.step(0).is_ok())).unwrap_err();
        assert_eq!(e.downcast_ref::<&str>(), Some(&"the port panics"));
        assert!(m.task.is_none());
    }

    /// Leaving with a port suspended: at a poll, in nested guest code that ended the program,
    /// and while the host itself panics.
    #[test]
    fn a_suspended_port_is_dropped_with_the_machine() {
        let suspended = || {
            let mut m = boot(&[NEST], "0x4014c0,0x401400");
            assert_eq!(m.step(0).unwrap(), None);
            assert_eq!(LIVE.get(), 1);
            m
        };
        drop(suspended());
        assert_eq!(LIVE.get(), 0);

        let mut m = boot(&[QUIT], "0x4016c0");
        assert_eq!(m.step(0).unwrap(), Some(7));
        assert_eq!(LIVE.get(), 1);
        drop(m);
        assert_eq!(LIVE.get(), 0);

        let mut m = boot(&[EXITS], "0x401f00");
        assert_eq!((m.step(0).unwrap(), m.uc.get_data().quit), (None, false));
        assert_eq!(m.step(0).unwrap(), Some(9));
        assert!(m.uc.get_data().quit, "what the host was told before the exit is not lost");
        assert_eq!(LIVE.get(), 1);
        drop(m);
        assert_eq!(LIVE.get(), 0);

        let e = catch_unwind(|| {
            let _m = suspended();
            panic!("the host panics");
        });
        assert_eq!(e.unwrap_err().downcast_ref::<&str>(), Some(&"the host panics"));
        assert_eq!(LIVE.get(), 0);
    }

    /// The debug console cannot wait for a call that yields: it is cut short, as guest code is,
    /// and the game goes on.
    #[test]
    fn a_console_call_that_yields_is_cut_short() {
        for natives in ["0x401400", "0x4014c0,0x401400"] {
            let mut m = boot(&[NEST], natives);
            assert_eq!(m.step(0).unwrap(), None);
            let depth = m.uc.get_data().nested_depth;
            assert!(crate::debug::call_guest(&mut m.uc, NEST, [0; 4], &[]).is_err());
            assert_eq!(m.uc.get_data().nested_depth, depth);
            assert_eq!(m.step(0).unwrap(), Some(0), "{natives}");
            assert_eq!(rd32(&m.uc, OUT), 1);
        }
        assert_eq!(LIVE.get(), 0);
    }

    /// The machine is told apart by its address at each resume: it may move in between.
    #[test]
    fn the_machine_may_move_while_a_port_is_suspended() {
        let mut m = boot(&[NEST], "0x4014c0");
        let done: Rc<RefCell<Option<u32>>> = Rc::default();
        for i in 0..10 {
            crate::input::post(m.uc.core_mut(), 0x200, 0, i);
        }
        while done.borrow().is_none() {
            let mut moved = Box::new(m);
            *done.borrow_mut() = moved.step(0).unwrap();
            m = *moved;
        }
        assert_eq!(rd32(&m.uc, OUT), 46);
    }
}
