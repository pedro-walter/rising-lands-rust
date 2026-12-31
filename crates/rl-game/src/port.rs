//! The registry of ported functions and the context they run in.
//!
//! A ported function is a plain Rust fn with `#[port(0xADDR, abi = "...")]` (the attribute's
//! grammar is in `rl-port-macros`). The attribute adds a [`Port`] to [`PORTS`]: the guest
//! address, a wrapper that moves arguments and results between [`Regs`] and Rust values, and
//! the stack bytes the original pops. `rl-hybrid`'s machine calls a port where the original would
//! call its address; ported code mostly calls the Rust fns directly.
//!
//! Everything a port touches goes through [`Ctx`]: guest memory, host services
//! ([`Ctx::host`]), the rules profile ([`Ctx::rules`]) and calls to other functions
//! ([`Ctx::call`]), so the same code runs on the machine's flat memory and in a difftest.

pub use linkme;
pub use rl_mem::Mem;
pub use rl_mem::x86::F80;
pub use rl_mem::x87::Fpu;
pub use rl_port_macros::port;

use crate::bridge::{Ref, State};
use crate::input::group_press::GroupKey;
use crate::rules::Rules;
use crate::savegame::extra::LeftOut;

/// CF, PF, AF, ZF, SF and OF: the EFLAGS bits a `flags` output sets.
pub const STATUS_FLAGS: u32 = 0x8d5;

/// How many bytes at a port's address [`Port::check`] covers.
pub const GUARD_LEN: usize = 8;

/// Return address pushed for calls made from native code ([`Ctx::call`]). It lies in the
/// zero-filled pages after the image and is never executed: a nested `emu_start` stops there.
pub const RET_SENTINEL: u32 = 0x017f_fff0;

/// FNV-1a (32-bit) of `bytes`: the value [`Port::check`] holds for the first [`GUARD_LEN`]
/// bytes of the original function.
pub const fn guard(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u32;
        h = h.wrapping_mul(0x0100_0193);
        i += 1;
    }
    h
}

/// The guest CPU state a port reads and writes. `esp` is the value at entry, pointing at the
/// return address; the hook (or [`Ctx::call`]) does the return itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Regs {
    pub eax: u32,
    pub ebx: u32,
    pub ecx: u32,
    pub edx: u32,
    pub esi: u32,
    pub edi: u32,
    pub ebp: u32,
    pub esp: u32,
    pub eflags: u32,
}

/// A registered replacement of the guest function at `addr`.
#[derive(Debug)]
pub struct Port {
    pub addr: u32,
    /// Rust path of the ported fn (`rl_game::rng::rand_with_flags`).
    pub name: &'static str,
    /// The `abi` string given to `#[port]`.
    pub abi: &'static str,
    /// Bytes of stack arguments the original pops on return (`ret N`).
    pub pop: u32,
    /// [`guard`] of the first [`GUARD_LEN`] bytes of the original. The hook is not installed
    /// when the code there differs (another build of the exe, or patched code).
    pub check: Option<u32>,
    /// Registers (`"ebx"`, `"eflags"`) the original leaves changed, that no caller reads, and
    /// that this port does not reproduce (`clobbers = "..."` in `#[port]`). The difftest skips them.
    pub clobbers: &'static [&'static str],
    /// The port may reach a yield point (`resumable` in `#[port]`, [`Resumable`]).
    pub resumable: bool,
    /// Reads the inputs from `Regs` and the stack, runs the Rust fn, writes the outputs.
    pub call: fn(&mut Ctx<'_>, &mut Regs),
}

/// Every `#[port]` in the program, in no particular order.
#[linkme::distributed_slice]
pub static PORTS: [Port];

/// The registry entry for `addr`, if any.
pub fn find(addr: u32) -> Option<&'static Port> {
    PORTS.iter().find(|p| p.addr == addr)
}

/// Converts a register or stack slot to an argument type (truncating, as reading `al`/`ax` does).
pub trait FromReg {
    /// Bytes read from a stack slot for this type (the difftest flags reads the original did not
    /// make, so a byte argument must not read the whole slot).
    const BYTES: u32 = 4;
    fn from_reg(v: u32) -> Self;
    /// [`FromReg::from_reg`] in a call of the port, where an address in a heap table can be told by the table's pointer.
    fn from_call(_ctx: &Ctx, v: u32) -> Self
    where
        Self: Sized,
    {
        Self::from_reg(v)
    }
}

/// The stack slot at `addr`, zero-extended from [`FromReg::BYTES`] bytes (for `#[port]` wrappers,
/// which then convert it with [`FromReg::from_reg`]).
pub fn read_stack<T: FromReg>(m: &(impl Mem + ?Sized), addr: u32) -> u32 {
    match T::BYTES {
        1 => m.rd8(addr) as u32,
        2 => m.rd16(addr) as u32,
        _ => m.rd32(addr),
    }
}

/// Converts a result to a register value: unsigned types zero-extend, signed ones sign-extend. The way back of
/// [`FromReg::from_call`]: the address of what is in a heap table needs the table's pointer.
pub trait IntoReg {
    fn into_call(self, ctx: &Ctx) -> u32;
}

/// The value of an `edx:eax` output.
pub trait IntoReg64 {
    fn into_reg64(self) -> u64;
}

macro_rules! reg_int {
    ($($t:ty => $wide:ty),*) => {$(
        impl FromReg for $t {
            const BYTES: u32 = size_of::<$t>() as u32;
            fn from_reg(v: u32) -> Self {
                v as $t
            }
        }
        impl IntoReg for $t {
            fn into_call(self, _: &Ctx) -> u32 {
                self as $wide as u32
            }
        }
    )*};
}
reg_int!(u8 => u32, u16 => u32, u32 => u32, i8 => i32, i16 => i32, i32 => i32);

impl FromReg for bool {
    fn from_reg(v: u32) -> Self {
        v != 0
    }
}

impl IntoReg for bool {
    fn into_call(self, _: &Ctx) -> u32 {
        self as u32
    }
}

/// Converts an x87 register to an `stN` argument type: `F80` as it is, `f64` rounded to nearest
/// (as `fst qword` does by default; lossy, so only where the difftest shows it is enough).
pub trait FromSt {
    fn from_st(v: F80) -> Self;
}

/// Converts an `stN` result to an x87 register value (exact for both types).
pub trait IntoSt {
    fn into_st(self) -> F80;
}

impl FromSt for F80 {
    fn from_st(v: F80) -> Self {
        v
    }
}

impl FromSt for f64 {
    fn from_st(v: F80) -> Self {
        v.to_f64()
    }
}

impl IntoSt for F80 {
    fn into_st(self) -> F80 {
        self
    }
}

impl IntoSt for f64 {
    fn into_st(self) -> F80 {
        F80::from_f64(self)
    }
}

impl IntoReg64 for u64 {
    fn into_reg64(self) -> u64 {
        self
    }
}

impl IntoReg64 for i64 {
    fn into_reg64(self) -> u64 {
        self as u64
    }
}

/// What a [`Ctx`] runs on: the flat machine of `rl-hybrid`, or a difftest's memory. Guest
/// memory is the [`Mem`] supertrait, with its out-of-range policy (unmapped bytes read 0,
/// writes there are dropped).
pub trait Backend: Mem {
    fn host(&mut self) -> rl_host::Services<'_>;
    fn rules(&self) -> Rules;
    /// The state that has left guest memory. Panics while guest memory holds it ([`Ctx::with_memory`]).
    fn state(&self) -> &State;
    fn state_mut(&mut self) -> &mut State;
    /// Puts [`Backend::state`] into guest memory; false if it is there already.
    fn export_state(&mut self) -> bool {
        panic!("this backend has no bridge (docs/BRIDGE.md)");
    }
    /// Takes [`Backend::state`] back from guest memory.
    fn import_state(&mut self) {
        panic!("this backend has no bridge (docs/BRIDGE.md)");
    }
    /// The address `p`, which may point into one of the moved fields `into`. For a port that the original
    /// calls with a record's address: only its registers have it, as a struct has none.
    fn reference(&mut self, _p: u32, _into: &[&'static str]) -> Ref {
        panic!("this backend has no bridge (docs/BRIDGE.md)");
    }
    /// [`Backend::reference`] for an address that need not be the start of a record: changes nothing, and in a
    /// fixture that does not know the table's pointer the address stays one.
    fn find_field(&self, _p: u32, _into: &[&'static str]) -> Ref {
        panic!("this backend has no bridge (docs/BRIDGE.md)");
    }
    /// The address that a [`Backend::reference`] stands for.
    fn address(&self, _r: Ref) -> u32 {
        panic!("this backend has no bridge (docs/BRIDGE.md)");
    }
    /// [`State::owned_bytes`]; empty while guest memory holds the state.
    fn owned_bytes(&self, _addr: u32, _len: usize) -> Vec<Option<u8>> {
        Vec::new()
    }
    /// The enabled port at `addr`, if native code may call it directly.
    fn native(&self, addr: u32) -> Option<&'static Port>;
    /// Runs the guest function at `addr` with `regs` (ESP included) and `stack` pushed below
    /// `regs.esp`, and leaves the registers it returned with in `regs` (ESP restored). An error
    /// is fatal: the backend must stop the machine (`docs/HYBRID.md` §2).
    fn call_guest(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String>;
    /// [`Backend::call_guest`] for a callee that may yield: the running coroutine is suspended
    /// until the callee goes on. Only [`Resumable`] calls it.
    fn call_guest_resumable(&mut self, addr: u32, regs: &mut Regs, stack: &[u32]) -> Result<(), String> {
        self.call_guest(addr, regs, stack)
    }
    /// An import that gives the host control, with the guest's stack pointer at `esp` meanwhile
    /// (where the import's frame starts: the host may run guest code below it). Only
    /// [`Resumable`] calls it.
    fn poll(&mut self, poll: Poll, _esp: u32) -> u32 {
        panic!("{poll:?} outside a coroutine (docs/HYBRID.md section 7)");
    }
    /// Ends the driver's step here and goes on in the next one, as the stub path does on either
    /// side of a window procedure; `esp` as in [`Backend::poll`]. Only [`Resumable`] calls it.
    fn pause(&mut self, _esp: u32) {
        panic!("pause outside a coroutine (docs/HYBRID.md section 7)");
    }
    /// `ExitProcess(code)`: ends the driver's step, the last one; `esp` as in [`Backend::poll`].
    /// Only [`Resumable`] calls it.
    fn exit(&mut self, code: u32, _esp: u32) -> ! {
        panic!("exit with {code} outside a coroutine (docs/HYBRID.md section 7)");
    }
    /// A port is about to run (for `RL_NATIVE_LOG`).
    fn count(&mut self, _port: &'static Port) {}
    /// The guest's x87 state.
    fn fpu(&self) -> Fpu;
    fn set_fpu(&mut self, fpu: &Fpu);
    /// Guest memory read on behalf of an import (a path handed to the host). The capture does not
    /// see host reads, so a difftest answers these without counting them as stray reads.
    fn host_rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.rd_bytes(addr, out);
    }
    /// Guest memory written on behalf of an import (a string it returns). The capture does not
    /// see host writes either.
    fn host_wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.wr_bytes(addr, data);
    }
    /// Fix C20 (computer clans in a network game, run by the host): where the tick of computer
    /// clan `clan` is about to run. [`AiTick::Run`] but in a network game whose host gave the
    /// empty clans to the computer.
    fn ai_tick_begin(&mut self, _clan: u8) -> AiTick {
        AiTick::Run
    }
    /// Fix C17: whether a right click deselects through command 0x3 (so every copy of a network
    /// game does it alike) instead of at once on the local copy. Never in single player or a replay.
    fn deselect_by_command(&mut self) -> bool {
        false
    }
    /// P6-42: takes what happened to a control group's digit key; true for the second press of a
    /// double press, which moves the view (part of the state hash). Only while a player plays:
    /// never in a recording, a replay or a scripted run.
    fn group_key(&mut self, _key: GroupKey) -> bool {
        false
    }
    /// P6-43: whether the selected laboratory's panel shows the research progress (part of the
    /// screen hash). As [`Backend::group_key`], only while a player plays.
    fn research_in_panel(&mut self) -> bool {
        false
    }
    /// P6-85: whether the rally points (fix C54) have their button, key and marks ([`crate::hud::rally`]), which are
    /// in the screen's memory and picture. As [`Backend::group_key`], only while a player plays.
    fn rally_on_screen(&mut self) -> bool {
        false
    }
    /// P6-87: whether the production queues (fix C56) show and take clicks ([`crate::hud::queue_row`]). As
    /// [`Backend::rally_on_screen`], only while a player plays.
    fn queues_on_screen(&mut self) -> bool {
        false
    }
    /// How high the row of the queue is in the frame being drawn (0: none), for what the host draws above it.
    fn queue_row_drawn(&mut self, _height: u16) {}
    /// A mission or a skirmish starts, or a saved game has been loaded; the host may keep a save of it (P6-44).
    fn game_began(&mut self, _how: Began) {}
    /// Whether the host has screens for the player's campaigns, behind the one-player menu
    /// ([`crate::campaign_menu`], P6-51). Never in a recording, a replay or a scripted run.
    fn campaign_screens(&mut self) -> bool {
        false
    }
    /// Whether the game shows texts of ours where the original has none that fits, as in a skirmish
    /// (`crate::skirmish::texts`): they are in the game's memory, so never in a recording, a replay or a scripted run.
    fn own_texts(&mut self) -> bool {
        false
    }
    /// The player chose this entry of that menu. Only told to a host that answers [`Backend::campaign_screens`].
    fn campaign_chosen(&mut self, _entry: u8) {}
    /// The rules of a campaign under way, for the mission that starts now or the saved game in `slot`
    /// ([`crate::rules_change`], P6-59). None: the rules stay as they are.
    fn rules_ahead(&mut self, _slot: Option<u8>) -> Option<RulesAhead> {
        None
    }
    /// The whole content of the game's file `path`, read apart from the game's own files ([`crate::rules_change`],
    /// P6-64; [`crate::savegame::extra`]).
    fn game_file(&mut self, _path: &str) -> Option<Vec<u8>> {
        None
    }
    /// The saved game that was loaded has data of ours that the game goes on without ([`crate::savegame::extra`]).
    fn extra_left_out(&mut self, _why: LeftOut) {}
    /// The game goes on by `rules`. Only asked of a host that answers [`Backend::rules_ahead`].
    fn set_rules(&mut self, _rules: Rules) {}
    /// What goes into a saved game, for a host that takes one by itself ([`crate::savegame::snapshot`]).
    /// False: it goes to the open file.
    fn capture(&mut self, _buf: u32, _n: u32) -> bool {
        false
    }
    /// The end of a tick begun with [`AiTick::Record`].
    fn ai_tick_end(&mut self, _clan: u8) {}
    /// Fix C20: whether the computer clan's tick the host is running should tell human clan `clan`,
    /// played on another peer, what it would tell the local player ([`AiNotice`]).
    fn ai_notice_for(&mut self, _clan: u8) -> bool {
        false
    }
    /// Sends `notice` with the tick's changes ([`Backend::ai_notice_for`] said yes).
    fn ai_notice(&mut self, _notice: AiNotice) {}
    /// A peer, after [`AiTick::Applied`]: the notices that came with the host's changes.
    fn ai_notices(&mut self) -> Vec<AiNotice> {
        Vec::new()
    }
}

/// Fix C20: what a computer clan's tick shows the player of human clan `clan` alone: message
/// `kind`/`value` ([`crate::messages::push`]), then, with `slots`, the slot row laid out again in
/// mode 1 (an alliance asked for). The host's tick does this for its own player; a peer whose
/// player it is does it when it writes the host's changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AiNotice {
    pub clan: u8,
    pub kind: u8,
    pub value: u16,
    pub slots: bool,
}

/// How a game of one player began ([`Backend::game_began`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Began {
    /// At the start of a mission.
    Mission,
    /// From a saved game.
    Loaded,
    /// A skirmish ([`crate::skirmish`]), from its start.
    Skirmish,
}

/// What [`Backend::rules_ahead`] answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RulesAhead {
    /// Those the saved game was made under; at the start of a mission the same as `next`.
    pub made: Rules,
    /// Those the game goes on by.
    pub next: Rules,
    /// The number of rivals the saved game was made with, which picks mission 9's map, if it is known.
    pub rivals: Option<u8>,
}

/// What [`Backend::ai_tick_begin`] wants done with a computer clan's tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiTick {
    /// Run it (single player, and every network game the original knows).
    Run,
    /// Run it, then call [`Backend::ai_tick_end`]: the host, which sends what it changed.
    Record,
    /// Do not run it: the host's changes were written instead (a joining peer).
    Applied,
}

/// The imports that give the host control, and so end a step of the driver ([`Resumable`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll {
    /// `PeekMessageA(msg, NULL, 0, 0, remove)`. An empty poll ends the frame.
    PeekMessage { msg: u32, remove: bool },
    /// `GetMessageA(msg, NULL, 0, 0)`. An empty queue ends the frame (and answers an idle message).
    GetMessage { msg: u32 },
    /// `GetAsyncKeyState(key)`. Ends the step only when the key is down.
    AsyncKeyState { key: u32 },
}

/// The context of a running port.
pub struct Ctx<'a> {
    backend: &'a mut dyn Backend,
    /// Where calls made from native code push their frames: the entry ESP of the innermost
    /// running port, below its `#[port(frame = ..)]` and any [`Ctx::with_stack`] reservation.
    sp: u32,
    /// What [`Ctx::sp`] returns: the entry ESP, or the base of the innermost
    /// [`Ctx::with_stack`] (a port's `frame` does not move it).
    top: u32,
    failed: Option<String>,
    /// The resumable port about to be entered may yield: it runs on a coroutine, under nothing
    /// but resumable ports. [`Resumable::enter`] takes it, so plain ports never see it set.
    may_yield: bool,
}

impl<'a> Ctx<'a> {
    /// A context for a port entered with stack pointer `sp`.
    pub fn new(backend: &'a mut dyn Backend, sp: u32) -> Ctx<'a> {
        Ctx { backend, sp, top: sp, failed: None, may_yield: false }
    }

    /// [`Ctx::new`] for a resumable port entered where it may yield (on a coroutine).
    pub fn resumable(backend: &'a mut dyn Backend, sp: u32) -> Ctx<'a> {
        Ctx { may_yield: true, ..Ctx::new(backend, sp) }
    }

    pub fn host(&mut self) -> rl_host::Services<'_> {
        self.backend.host()
    }

    /// The NUL-terminated guest string at `addr` as an import reads it: one `char` per byte, at
    /// most 4097 bytes, empty for a null pointer.
    pub fn host_cstr(&self, addr: u32) -> String {
        let mut s = String::new();
        if addr == 0 {
            return s;
        }
        for i in 0..=4096u32 {
            let mut b = [0u8];
            self.backend.host_rd_bytes(addr.wrapping_add(i), &mut b);
            if b[0] == 0 {
                break;
            }
            s.push(b[0] as char);
        }
        s
    }

    /// `n` guest bytes at `addr` as an import reads them (`WriteFile`'s data): not counted as
    /// the port's reads, as the capture does not see the import's.
    pub fn host_bytes(&self, addr: u32, n: u32) -> Vec<u8> {
        let mut b = vec![0u8; n as usize];
        self.backend.host_rd_bytes(addr, &mut b);
        b
    }

    /// Writes `data` at `addr` as an import does (`GetPrivateProfileStringA`'s buffer). Ports use
    /// this, not [`Mem::wr_bytes`], for what the original's import wrote.
    pub fn host_wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.backend.host_wr_bytes(addr, data);
    }

    /// The entry ESP of the running port (pointing at the return address). A variadic port finds
    /// its variable arguments above its fixed ones from this.
    #[allow(clippy::misnamed_getters)] // `sp` is the guest's view; the allocation pointer is apart
    pub fn sp(&self) -> u32 {
        self.top
    }

    pub fn rules(&self) -> Rules {
        self.backend.rules()
    }

    /// The state that structs own ([`crate::bridge`]).
    pub fn state(&self) -> &State {
        self.backend.state()
    }

    pub fn state_mut(&mut self) -> &mut State {
        self.backend.state_mut()
    }

    /// Runs `f` with all of the state in guest memory, for code that must work on the original's
    /// bytes: the tables of a save, a heap block that is allocated or freed. [`Ctx::state`] panics
    /// in it, so `f` may call no port that uses it.
    pub fn with_memory<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let exported = self.backend.export_state();
        let r = f(self);
        if exported {
            self.backend.import_state();
        }
        r
    }

    /// [`Backend::reference`].
    pub fn reference(&mut self, p: u32, into: &[&'static str]) -> Ref {
        self.backend.reference(p, into)
    }

    /// [`Backend::find_field`].
    pub fn find_field(&self, p: u32, into: &[&'static str]) -> Ref {
        self.backend.find_field(p, into)
    }

    /// [`Backend::address`].
    pub fn address(&self, r: Ref) -> u32 {
        self.backend.address(r)
    }

    /// [`Backend::ai_tick_begin`].
    pub fn ai_tick_begin(&mut self, clan: u8) -> AiTick {
        self.backend.ai_tick_begin(clan)
    }

    /// [`Backend::deselect_by_command`].
    pub fn deselect_by_command(&mut self) -> bool {
        self.backend.deselect_by_command()
    }

    /// [`Backend::group_key`].
    pub fn group_key(&mut self, key: GroupKey) -> bool {
        self.backend.group_key(key)
    }

    /// [`Backend::research_in_panel`].
    pub fn research_in_panel(&mut self) -> bool {
        self.backend.research_in_panel()
    }

    /// [`Backend::rally_on_screen`].
    pub fn rally_on_screen(&mut self) -> bool {
        self.backend.rally_on_screen()
    }

    /// [`Backend::queues_on_screen`].
    pub fn queues_on_screen(&mut self) -> bool {
        self.backend.queues_on_screen()
    }

    /// [`Backend::queue_row_drawn`].
    pub fn queue_row_drawn(&mut self, height: u16) {
        self.backend.queue_row_drawn(height)
    }

    /// [`Backend::ai_tick_end`].
    pub fn ai_tick_end(&mut self, clan: u8) {
        self.backend.ai_tick_end(clan)
    }

    /// [`Backend::game_began`].
    pub fn game_began(&mut self, how: Began) {
        self.backend.game_began(how)
    }

    /// [`Backend::campaign_screens`].
    pub fn campaign_screens(&mut self) -> bool {
        self.backend.campaign_screens()
    }

    /// [`Backend::own_texts`].
    pub fn own_texts(&mut self) -> bool {
        self.backend.own_texts()
    }

    /// [`Backend::campaign_chosen`].
    pub fn campaign_chosen(&mut self, entry: u8) {
        self.backend.campaign_chosen(entry)
    }

    /// [`Backend::rules_ahead`].
    pub fn rules_ahead(&mut self, slot: Option<u8>) -> Option<RulesAhead> {
        self.backend.rules_ahead(slot)
    }

    /// [`Backend::game_file`].
    pub fn game_file(&mut self, path: &str) -> Option<Vec<u8>> {
        self.backend.game_file(path)
    }

    /// [`Backend::extra_left_out`].
    pub fn extra_left_out(&mut self, why: LeftOut) {
        self.backend.extra_left_out(why)
    }

    /// [`Backend::set_rules`].
    pub fn set_rules(&mut self, rules: Rules) {
        self.backend.set_rules(rules)
    }

    /// [`Backend::capture`].
    pub fn capture(&mut self, buf: u32, n: u32) -> bool {
        self.backend.capture(buf, n)
    }

    /// [`Backend::ai_notice_for`].
    pub fn ai_notice_for(&mut self, clan: u8) -> bool {
        self.backend.ai_notice_for(clan)
    }

    /// [`Backend::ai_notice`].
    pub fn ai_notice(&mut self, notice: AiNotice) {
        self.backend.ai_notice(notice)
    }

    /// [`Backend::ai_notices`].
    pub fn ai_notices(&mut self) -> Vec<AiNotice> {
        self.backend.ai_notices()
    }

    /// The first failed guest call made through this context. The machine is stopped then, and
    /// whatever the port computes afterwards is discarded.
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Calls the function at `addr` as a guest `call` would: `regs` hold the register
    /// arguments (`regs.esp` is ignored), `stack` the stack arguments, first one lowest. The
    /// frame goes below the current port's entry ESP. Returns the registers after the call,
    /// with ESP back where it was (the callee's `ret N` and any caller cleanup both undone).
    ///
    /// An enabled port is called directly. Anything else runs in the guest (a nested
    /// `emu_start`), which is valid only if the callee cannot reach a yielding import or a
    /// guest callback (`docs/HYBRID.md` §2). A failed guest call is fatal: it is recorded
    /// ([`Ctx::failed`]), the machine stops, and the registers returned are meaningless.
    pub fn call(&mut self, addr: u32, mut regs: Regs, stack: &[u32]) -> Regs {
        let (sp0, top0) = (self.sp, self.top);
        if let Some(p) = self.backend.native(addr) {
            let mut esp = sp0;
            for a in stack.iter().rev() {
                esp = esp.wrapping_sub(4);
                self.wr32(esp, *a);
            }
            esp = esp.wrapping_sub(4);
            self.wr32(esp, RET_SENTINEL);
            regs.esp = esp;
            self.backend.count(p);
            self.sp = esp;
            self.top = esp;
            (p.call)(self, &mut regs);
            self.sp = sp0;
            self.top = top0;
        } else {
            regs.esp = sp0;
            if let Err(e) = self.backend.call_guest(addr, &mut regs, stack) {
                self.failed.get_or_insert(e);
            }
        }
        regs.esp = sp0;
        regs
    }

    /// [`Ctx::call`] of the port at `addr`, which has no stack arguments, for a caller that found its function
    /// in a table: `f` runs it. The stack gets the return address and the port is counted as there. None,
    /// and nothing done, when the backend has no port at `addr`.
    pub fn call_by_table<R>(&mut self, addr: u32, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let p = self.backend.native(addr)?;
        self.call_residue(0, RET_SENTINEL);
        self.backend.count(p);
        Some(f(self))
    }

    /// The guest's x87 state (control and status words, tags, registers). A port that works on
    /// the FPU stack reads it, changes it and writes it back with [`Ctx::set_fpu`]; guest code it
    /// calls sees what was written. `stN` inputs and outputs of `#[port]` do this in the wrapper.
    pub fn fpu(&self) -> Fpu {
        self.backend.fpu()
    }

    pub fn set_fpu(&mut self, fpu: &Fpu) {
        self.backend.set_fpu(fpu);
    }

    /// Runs `f` with `bytes` of guest stack reserved below [`Ctx::sp`] (the port's entry ESP, or
    /// the base of an enclosing reservation), and gives it the lowest reserved address: a port's
    /// locals at the original's offsets. Calls made inside `f` go below both the reservation and
    /// the port's `#[port(frame = N)]`; inside, [`Ctx::sp`] is the reservation's base. A direct
    /// call of another port reserves the callee's stack arguments and return address itself.
    pub fn with_stack<R>(&mut self, bytes: u32, f: impl FnOnce(&mut Self, u32) -> R) -> R {
        let (sp0, top0) = (self.sp, self.top);
        let base = self.top.wrapping_sub(bytes);
        // The lower of the two (the guest stack is far from address 0).
        if base < self.sp {
            self.sp = base;
        }
        self.top = base;
        let r = f(self, base);
        self.sp = sp0;
        self.top = top0;
        r
    }

    /// What a direct call of a port pushes: `bytes` (its stack arguments and the return
    /// address) below the caller's frame. `f` gets the lowest address, the callee's entry ESP.
    #[doc(hidden)]
    pub fn push_call<R>(&mut self, bytes: u32, f: impl FnOnce(&mut Self, u32) -> R) -> R {
        let (sp0, top0) = (self.sp, self.top);
        let base = self.sp.wrapping_sub(bytes);
        self.sp = base;
        self.top = base;
        let r = f(self, base);
        self.sp = sp0;
        self.top = top0;
        r
    }

    /// Writes `ret` where the next direct call of a port with `args` stack arguments leaves its
    /// return address, as the original's `call` does (for a callee that reads the stale word).
    pub fn call_residue(&mut self, args: u32, ret: u32) {
        let at = self.sp.wrapping_sub(4 * (args + 1));
        self.wr32(at, ret);
    }

    /// What a guest call made here would push below the frame: `stack`, the first argument lowest,
    /// and a return address under it. For calls of the original that are host services in a port:
    /// a later callee may read that residue as a stale local.
    pub fn push_residue(&mut self, stack: &[u32]) {
        let mut b = Vec::with_capacity(4 * stack.len() + 4);
        for v in [RET_SENTINEL].iter().chain(stack) {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let at = self.sp.wrapping_sub(b.len() as u32);
        self.wr_bytes(at, &b);
    }

    /// A port's frame (`#[port(frame = N)]`): `bytes` of saved registers and locals reserved
    /// below the entry ESP, under which its calls go. [`Ctx::sp`] stays the entry ESP, so a port
    /// that reads or writes its frame through it keeps doing so.
    #[doc(hidden)]
    pub fn frame<R>(&mut self, bytes: u32, f: impl FnOnce(&mut Self) -> R) -> R {
        let sp0 = self.sp;
        self.sp = sp0.wrapping_sub(bytes);
        let r = f(self);
        self.sp = sp0;
        r
    }
}

/// Guest memory, through the backend. Ports bring [`Mem`] into scope (`use crate::port::Mem`).
impl Mem for Ctx<'_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.backend.rd_bytes(addr, out);
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.backend.wr_bytes(addr, data);
    }
}

/// What lies past the end of an owned table is another one's as often as not: then its struct has the value.
impl rl_mem::Beyond for Ctx<'_> {
    fn rd_beyond(&self, addr: u32, out: &mut [u8]) {
        let own = self.backend.owned_bytes(addr, out.len());
        if own.is_empty() {
            return self.rd_bytes(addr, out);
        }
        for (i, b) in own.into_iter().enumerate() {
            match b {
                Some(b) => out[i] = b,
                None => self.rd_bytes(addr.wrapping_add(i as u32), &mut out[i..i + 1]),
            }
        }
    }

    fn wr_beyond(&mut self, addr: u32, data: &[u8]) {
        if self.backend.owned_bytes(addr, data.len()).is_empty() {
            self.wr_bytes(addr, data);
        } else {
            self.with_memory(|ctx| ctx.wr_bytes(addr, data));
        }
    }
}

/// Guest memory for an address from a register that may lie in an owned table without being one of its handles:
/// each access as past the end of a table ([`rl_mem::Beyond`]).
pub struct ByAddress<C>(pub C);

impl Mem for ByAddress<&Ctx<'_>> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        rl_mem::Beyond::rd_beyond(self.0, addr, out);
    }

    fn wr_bytes(&mut self, _: u32, _: &[u8]) {
        unreachable!("for reading");
    }
}

impl Mem for ByAddress<&mut Ctx<'_>> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        rl_mem::Beyond::rd_beyond(self.0, addr, out);
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        rl_mem::Beyond::wr_beyond(&mut *self.0, addr, data);
    }
}

/// The context of a port marked `resumable`, which may reach a yield point: a [`Ctx`] with the
/// polls that give the host control, and [`Resumable::call`] for callees that reach one
/// (`docs/HYBRID.md` §7). The machine runs such a port on a coroutine and suspends it there.
///
/// A plain port gets a [`Ctx`], so it cannot poll; a resumable port that a plain one calls (by
/// address, or through guest code) may not yield either, and polling there panics.
pub struct Resumable<'c, 'a> {
    ctx: &'c mut Ctx<'a>,
    may_yield: bool,
}

impl<'a> std::ops::Deref for Resumable<'_, 'a> {
    type Target = Ctx<'a>;
    fn deref(&self) -> &Ctx<'a> {
        self.ctx
    }
}

impl std::ops::DerefMut for Resumable<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.ctx
    }
}

impl Mem for Resumable<'_, '_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.ctx.rd_bytes(addr, out);
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.ctx.wr_bytes(addr, data);
    }
}

impl<'c, 'a> Resumable<'c, 'a> {
    /// The wrapper of a resumable port, entering it.
    #[doc(hidden)]
    pub fn enter(ctx: &'c mut Ctx<'a>) -> Resumable<'c, 'a> {
        let may_yield = std::mem::take(&mut ctx.may_yield);
        Resumable { ctx, may_yield }
    }

    /// [`Ctx::call`] of a function that may yield: guest code, or a resumable port.
    pub fn call(&mut self, addr: u32, mut regs: Regs, stack: &[u32]) -> Regs {
        match self.ctx.backend.native(addr) {
            Some(p) => {
                self.ctx.may_yield = self.may_yield && p.resumable;
                self.ctx.call(addr, regs, stack)
            }
            None if self.may_yield => {
                let sp = self.ctx.sp;
                regs.esp = sp;
                if let Err(e) = self.ctx.backend.call_guest_resumable(addr, &mut regs, stack) {
                    self.ctx.failed.get_or_insert(e);
                }
                regs.esp = sp;
                regs
            }
            None => self.ctx.call(addr, regs, stack),
        }
    }

    /// `PeekMessageA(msg, NULL, 0, 0, remove)`: yields to the host.
    pub fn peek_message(&mut self, msg: u32, remove: bool) -> u32 {
        self.poll(Poll::PeekMessage { msg, remove }, &[msg, 0, 0, 0, remove as u32])
    }

    /// `GetMessageA(msg, NULL, 0, 0)`: yields to the host.
    pub fn get_message(&mut self, msg: u32) -> u32 {
        self.poll(Poll::GetMessage { msg }, &[msg, 0, 0, 0])
    }

    /// `GetAsyncKeyState(key)`: yields to the host when the key is down.
    pub fn get_async_key_state(&mut self, key: u32) -> u32 {
        self.poll(Poll::AsyncKeyState { key }, &[key])
    }

    fn poll(&mut self, poll: Poll, args: &[u32]) -> u32 {
        assert!(self.may_yield, "{poll:?} under a port that is not resumable (docs/HYBRID.md section 7)");
        self.ctx.push_residue(args);
        let esp = self.ctx.sp.wrapping_sub(4 + 4 * args.len() as u32);
        self.ctx.backend.poll(poll, esp)
    }

    /// `ExitProcess(code)`: ends the program.
    pub fn exit_process(&mut self, code: u32) -> ! {
        assert!(self.may_yield, "ExitProcess under a port that is not resumable (docs/HYBRID.md section 7)");
        self.ctx.push_residue(&[code]);
        let esp = self.ctx.sp.wrapping_sub(8);
        self.ctx.backend.exit(code, esp)
    }

    /// `DispatchMessageA(msg)`: calls the window's procedure in a step of its own, as the stub
    /// path does. `regs` are the registers it is entered with. Its answer; 0 for no window.
    pub fn dispatch_message(&mut self, msg: u32, regs: Regs) -> u32 {
        assert!(self.may_yield, "DispatchMessageA under a port that is not resumable (docs/HYBRID.md section 7)");
        self.ctx.push_residue(&[msg]);
        let [window, message, wparam, lparam] = [0, 4, 8, 12].map(|o| self.rd32(msg.wrapping_add(o)));
        let proc = self.host().win32.window_proc(window);
        if proc == 0 {
            return 0;
        }
        // The import's frame (its argument and return address) stays while the procedure runs.
        self.push_call(8, |ctx, esp| {
            ctx.ctx.backend.pause(esp);
            let out = ctx.call(proc, Regs { eax: 0, ..regs }, &[window, message, wparam, lparam]);
            ctx.ctx.backend.pause(esp);
            out.eax
        })
    }

    /// Runs `f` and puts the stack pointers back.
    fn scoped<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let (sp0, top0) = (self.ctx.sp, self.ctx.top);
        let r = f(self);
        (self.ctx.sp, self.ctx.top) = (sp0, top0);
        r
    }

    /// [`Ctx::with_stack`], keeping the resumable context.
    pub fn with_stack<R>(&mut self, bytes: u32, f: impl FnOnce(&mut Self, u32) -> R) -> R {
        self.scoped(|r| {
            let base = r.ctx.top.wrapping_sub(bytes);
            r.ctx.sp = r.ctx.sp.min(base);
            r.ctx.top = base;
            f(r, base)
        })
    }

    /// [`Ctx::push_call`], keeping the resumable context.
    #[doc(hidden)]
    pub fn push_call<R>(&mut self, bytes: u32, f: impl FnOnce(&mut Self, u32) -> R) -> R {
        self.scoped(|r| {
            let base = r.ctx.sp.wrapping_sub(bytes);
            (r.ctx.sp, r.ctx.top) = (base, base);
            f(r, base)
        })
    }

    /// [`Ctx::frame`], keeping the resumable context.
    #[doc(hidden)]
    pub fn frame<R>(&mut self, bytes: u32, f: impl FnOnce(&mut Self) -> R) -> R {
        self.scoped(|r| {
            r.ctx.sp = r.ctx.sp.wrapping_sub(bytes);
            f(r)
        })
    }
}

/// A [`Backend`] over [`rl_mem::Flat`] for unit tests of ports: every port is native, guest
/// calls fail, the host services work on an empty temporary directory.
pub mod testing {
    use super::*;
    use crate::input::group_press::GroupPress;

    #[derive(Default)]
    pub struct FlatBackend {
        pub mem: rl_mem::Flat,
        /// The state that structs own. `mem` holds nothing of it, but within [`Ctx::with_memory`].
        pub state: State,
        in_memory: bool,
        /// [`FlatBackend::place_units`] has run.
        has_units: bool,
        /// The x87 state ports see (`fninit` state by default).
        pub fpu: Fpu,
        /// The rules profile (`original` by default).
        pub rules: Rules,
        heap: rl_host::heap::Heap,
        pub vfs: Option<rl_host::vfs::Vfs>,
        ini: rl_host::ini::IniCache,
        /// What `GetLastError` answers.
        pub last_error: u32,
        /// Message boxes shown and files read through [`rl_host::win32::Imports`].
        pub notices: rl_host::win32::Notices,
        win: rl_host::win32::WindowTable,
        pub cd: rl_host::audio::Shared,
        objects: rl_host::win32::Objects,
        /// The pointer.
        pub cursor: (i32, i32),
        pub reported_cursor: (i32, i32),
        /// The DirectDraw objects and the guest objects that stand for them.
        pub ddraw: rl_host::ddraw::Objects,
        /// The sound buffers; `cd` is their mixer too.
        pub dsound: rl_host::dsound::Objects,
        com: rl_host::com::Table,
        /// DirectPlay (no network unless set).
        pub dplay: rl_host::dplay::Objects,
        /// The service's messages to the player go nowhere.
        ui: (),
        /// `Services::skipped_steps`.
        pub skipped_steps: u32,
        /// The message queue that resumable ports poll ([`Resumable::peek_message`]): window,
        /// message, wParam, lParam.
        pub messages: std::collections::VecDeque<[u32; 4]>,
        /// Polls allowed; one more panics (a port that never stops polling).
        pub polls_left: u32,
        /// The keys held down, and how many more polls find each of them down.
        pub keys: Vec<(u32, u32)>,
        /// What [`Backend::ai_tick_begin`] answers (default: run it), the clans whose tick was
        /// reported to [`Backend::ai_tick_end`], and the host's notices for the player.
        pub ai_tick: Option<AiTick>,
        pub ai_ended: Vec<u8>,
        pub ai_notices: Vec<AiNotice>,
        /// What [`Backend::deselect_by_command`] answers (fix C17, on in a network game).
        pub deselect_by_command: bool,
        /// What [`Backend::group_key`] answers from (`None`: the double press is off).
        pub group_press: Option<GroupPress>,
        /// What [`Backend::research_in_panel`] answers.
        pub research_in_panel: bool,
        /// What [`Backend::rally_on_screen`] answers.
        pub rally_on_screen: bool,
        /// What [`Backend::queues_on_screen`] answers.
        pub queues_on_screen: bool,
        /// What was told last to [`Backend::queue_row_drawn`].
        pub queue_row: u16,
        /// What was told to [`Backend::game_began`].
        pub began: Vec<Began>,
        /// What [`Backend::campaign_screens`] answers, and what was told to [`Backend::campaign_chosen`].
        pub campaign_screens: bool,
        pub campaign_chosen: Vec<u8>,
        /// What [`Backend::own_texts`] answers.
        pub own_texts: bool,
        /// What [`Backend::rules_ahead`] answers, and what it was asked about.
        pub rules_ahead: Option<RulesAhead>,
        pub asked_ahead: Vec<Option<u8>>,
        /// What [`Backend::game_file`] answers, before the files that are there: contents by their paths.
        pub game_files: Vec<(String, Vec<u8>)>,
        /// What was told to [`Backend::extra_left_out`].
        pub left_out: Vec<LeftOut>,
        /// Each [`Backend::set_rules`], with the width of the map there was then.
        pub rules_set: Vec<(Rules, u16)>,
        /// What a save writes, if the host takes it ([`Backend::capture`]).
        pub captured: Option<Vec<u8>>,
    }

    impl FlatBackend {
        pub fn new(mem: rl_mem::Flat) -> FlatBackend {
            FlatBackend { mem, ..Default::default() }
        }

        /// With the guest's `C:`, `D:` and the user overlay on `dir` (default: the temp directory).
        pub fn with_files(mut self, dir: &std::path::Path) -> FlatBackend {
            let d = dir.to_path_buf();
            self.vfs = Some(rl_host::vfs::Vfs::new(d.clone(), d.clone(), d));
            self
        }

        /// The unit table: a block of its own and empty records, as the game has it from its start. The block is 22 MB
        /// from the heap's start, behind what a test allocates: the addresses of that stay as they are without it.
        fn place_units(&mut self) {
            use crate::layout::units::{UNITS_PTR, Unit, UnitRecord};
            if std::mem::replace(&mut self.has_units, true) {
                return;
            }
            let len = Unit::COUNT * Unit::STRIDE;
            let p = rl_mem::HEAP_BASE + 0x160_1230;
            self.heap.sizes.insert(p, len);
            UNITS_PTR.set(&mut self.mem, p);
            let empty = UnitRecord::from_bytes(&[0; Unit::STRIDE as usize]);
            self.state.units.own_mut().records = vec![empty; Unit::COUNT as usize];
        }

        /// A context as if a port had been entered with ESP near the top of the guest stack.
        pub fn ctx(&mut self) -> Ctx<'_> {
            self.place_units();
            Ctx::new(self, rl_mem::STACK_TOP - 0x100)
        }

        /// [`FlatBackend::ctx`] for a resumable port ([`Resumable::enter`]).
        pub fn resumable_ctx(&mut self) -> Ctx<'_> {
            self.place_units();
            Ctx::resumable(self, rl_mem::STACK_TOP - 0x100)
        }
    }

    /// The screen [`sprite_screen`] sets up: 800 by 600 bytes at this address.
    pub const SCREEN: u32 = 0x0070_0000;

    /// A drawing setup for tests of draw routines: an 800 by 600 screen at [`SCREEN`] with a
    /// full-screen view rectangle, a one-pixel sprite for every index in `indices` that draws
    /// its low byte (1 for a low byte of 0), tint tables that keep colours and shade tables that
    /// flip bit 7 (so a shaded pixel over colour `c` reads `c ^ 0x80`).
    pub fn sprite_screen(ctx: &mut Ctx, indices: std::ops::Range<u32>) {
        use crate::layout::sprites::{
            REMAP_A, REMAP_B, REMAP_C, REMAP_D, SCREEN_BUFFER, SCREEN_STRIDE, SPRITE_TABLE, TINT_TABLES, VIEW_RECT,
        };
        SCREEN_STRIDE.set(ctx, 800);
        SCREEN_BUFFER.set(ctx, SCREEN);
        SPRITE_TABLE.set(ctx, 0x0060_0000);
        let (keep, flip) = (0x0063_0000, 0x0063_0100);
        for v in 0..=255u8 {
            ctx.wr8(keep + v as u32, v);
            ctx.wr8(flip + v as u32, v ^ 0x80);
        }
        for clan in 0..5 {
            ctx.wr32(TINT_TABLES + clan * 4, keep);
        }
        for table in [REMAP_A, REMAP_B, REMAP_C, REMAP_D] {
            table.set(ctx, flip);
        }
        for index in indices {
            let rec = 0x0068_0000 + (index & 0xffff) * 0x10;
            let px = 0x0064_0000 + (index & 0xffff) * 4;
            ctx.wr32(0x0060_0000 + index.wrapping_sub(1) * 4, rec);
            ctx.wr16(rec, 1);
            ctx.wr16(rec + 2, 1);
            ctx.wr32(rec + 8, px);
            ctx.wr8(px, 0xff);
            ctx.wr8(px + 1, (index as u8).max(1));
        }
        for (i, v) in [0u16, 599, 0, 799].into_iter().enumerate() {
            ctx.wr16(VIEW_RECT + i as u32 * 2, v);
        }
    }

    /// The pixel at (`x`, `y`) of the [`sprite_screen`] screen.
    pub fn pixel(ctx: &Ctx, x: u32, y: u32) -> u8 {
        ctx.rd8(SCREEN + y * 800 + x)
    }

    /// Every pixel of the 800x600 test screen ([`sprite_screen`]) that is not 0, as (x, y, value).
    pub fn drawn(ctx: &Ctx) -> Vec<(u32, u32, u8)> {
        (0..800 * 600).filter_map(|i| Some((i % 800, i / 800, ctx.rd8(SCREEN + i))).filter(|p| p.2 != 0)).collect()
    }

    /// Clears the 800x600 test screen.
    pub fn clear_screen(ctx: &mut Ctx) {
        for i in 0..800 * 600 {
            ctx.wr8(SCREEN + i, 0);
        }
    }

    impl FlatBackend {
        /// The big tables that structs own are used at their old place within [`Ctx::with_memory`] only.
        fn guard(&self, addr: u32, len: usize) {
            if self.in_memory {
                return;
            }
            let old = crate::layout::buildings::in_old_tables(addr, len as u32);
            assert!(!old, "{addr:#x} +{len:#x} is the old place of the buildings or the clans' lists");
            let old = !self.state.units.freed && crate::units::table::in_old_table(&self.mem, addr, len as u32);
            assert!(!old, "{addr:#x} +{len:#x} is the old place of the units");
        }
    }

    impl Mem for FlatBackend {
        fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
            self.guard(addr, out.len());
            self.mem.rd_bytes(addr, out);
        }
        fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
            self.guard(addr, data.len());
            self.mem.wr_bytes(addr, data);
        }
    }

    impl Backend for FlatBackend {
        fn host(&mut self) -> rl_host::Services<'_> {
            let d = std::env::temp_dir();
            let vfs = self.vfs.get_or_insert_with(|| rl_host::vfs::Vfs::new(d.clone(), d.clone(), d));
            let win32 = rl_host::win32::Imports {
                vfs,
                last_error: &mut self.last_error,
                notices: &mut self.notices,
                ini: &mut self.ini,
                clock: Box::new(rl_host::win32::FixedClock(0)),
                win: &mut self.win,
                cd: &self.cd,
                objects: &mut self.objects,
                cursor: &mut self.cursor,
                reported_cursor: &mut self.reported_cursor,
                block_edges: false,
                tape: None,
            };
            let guest = rl_host::com::Guest::new(&mut self.com, &mut self.mem);
            rl_host::Services {
                heap: &mut self.heap,
                win32: Box::new(win32),
                ddraw: Box::new(rl_host::ddraw::Host { objects: &mut self.ddraw, guest: guest.clone() }),
                dsound: Box::new(rl_host::dsound::Host {
                    objects: &mut self.dsound,
                    mixer: &self.cd,
                    guest: guest.clone(),
                    tape: None,
                }),
                dplay: Box::new(rl_host::dplay::Host { objects: &mut self.dplay, guest, ui: &mut self.ui }),
                skipped_steps: &mut self.skipped_steps,
            }
        }
        fn rules(&self) -> Rules {
            self.rules
        }
        fn state(&self) -> &State {
            assert!(!self.in_memory, "the state is in guest memory now (docs/BRIDGE.md)");
            &self.state
        }
        fn state_mut(&mut self) -> &mut State {
            assert!(!self.in_memory, "the state is in guest memory now (docs/BRIDGE.md)");
            &mut self.state
        }
        fn export_state(&mut self) -> bool {
            if std::mem::replace(&mut self.in_memory, true) {
                return false;
            }
            self.state.export(&mut self.mem, &|p| self.heap.block(p), true);
            true
        }
        fn import_state(&mut self) {
            self.in_memory = false;
            self.state.import(&self.mem, &|p| self.heap.block(p), true);
            // What still uses the old places gets a wrong value, not what was there last.
            for (lo, hi) in self.state.places(&self.mem, &|p| self.heap.block(p)) {
                self.mem.wr_bytes(lo, &vec![crate::bridge::PATTERN; (hi - lo) as usize]);
            }
        }
        fn reference(&mut self, p: u32, into: &[&'static str]) -> Ref {
            self.find_field(p, into)
        }
        fn find_field(&self, p: u32, into: &[&'static str]) -> Ref {
            crate::bridge::reference(&self.mem, &|p| self.heap.block(p), p, into)
        }
        fn address(&self, r: Ref) -> u32 {
            r.address(&self.mem, &|p| self.heap.block(p))
        }
        fn owned_bytes(&self, addr: u32, len: usize) -> Vec<Option<u8>> {
            if self.in_memory {
                return Vec::new();
            }
            self.state.owned_bytes(&self.mem, &|p| self.heap.block(p), addr, len)
        }
        fn deselect_by_command(&mut self) -> bool {
            self.deselect_by_command
        }
        fn group_key(&mut self, key: GroupKey) -> bool {
            self.group_press.as_mut().is_some_and(|g| g.key(key))
        }
        fn research_in_panel(&mut self) -> bool {
            self.research_in_panel
        }
        fn rally_on_screen(&mut self) -> bool {
            self.rally_on_screen
        }
        fn queues_on_screen(&mut self) -> bool {
            self.queues_on_screen
        }
        fn queue_row_drawn(&mut self, height: u16) {
            self.queue_row = height;
        }
        fn native(&self, addr: u32) -> Option<&'static Port> {
            find(addr)
        }
        fn call_guest(&mut self, addr: u32, _regs: &mut Regs, _stack: &[u32]) -> Result<(), String> {
            Err(format!("no guest code in a FlatBackend ({addr:#x})"))
        }
        fn poll(&mut self, poll: Poll, _esp: u32) -> u32 {
            self.polls_left = self.polls_left.checked_sub(1).expect("more polls than the test allows");
            match poll {
                Poll::PeekMessage { msg, .. } | Poll::GetMessage { msg } => match self.messages.pop_front() {
                    Some(m) => {
                        for (o, v) in (0..).step_by(4).zip(m) {
                            self.mem.wr32(msg + o, v);
                        }
                        1
                    }
                    None => 0,
                },
                Poll::AsyncKeyState { key } => match self.keys.iter_mut().find(|k| k.0 == key && k.1 != 0) {
                    Some(k) => {
                        k.1 -= 1;
                        0x8000
                    }
                    None => 0,
                },
            }
        }
        fn ai_tick_begin(&mut self, _clan: u8) -> AiTick {
            self.ai_tick.unwrap_or(AiTick::Run)
        }
        fn ai_tick_end(&mut self, clan: u8) {
            self.ai_ended.push(clan);
        }
        fn ai_notices(&mut self) -> Vec<AiNotice> {
            std::mem::take(&mut self.ai_notices)
        }
        fn game_began(&mut self, how: Began) {
            self.began.push(how);
        }
        fn campaign_screens(&mut self) -> bool {
            self.campaign_screens
        }
        fn own_texts(&mut self) -> bool {
            self.own_texts
        }
        fn campaign_chosen(&mut self, entry: u8) {
            self.campaign_chosen.push(entry);
        }
        fn rules_ahead(&mut self, slot: Option<u8>) -> Option<RulesAhead> {
            self.asked_ahead.push(slot);
            self.rules_ahead
        }
        fn game_file(&mut self, path: &str) -> Option<Vec<u8>> {
            let given = self.game_files.iter().find(|f| f.0 == path).map(|f| f.1.clone());
            given.or_else(|| std::fs::read(self.vfs.as_ref()?.resolve(path)?).ok())
        }
        fn extra_left_out(&mut self, why: LeftOut) {
            self.left_out.push(why);
        }
        fn set_rules(&mut self, rules: Rules) {
            self.rules = rules;
            self.rules_set.push((rules, crate::layout::map::MAP_WIDTH.get(&self.mem)));
        }
        fn capture(&mut self, buf: u32, n: u32) -> bool {
            let Some(out) = self.captured.as_mut() else { return false };
            let mut b = vec![0; n as usize];
            self.mem.rd_bytes(buf, &mut b);
            out.extend(b);
            true
        }
        fn pause(&mut self, _esp: u32) {}
        fn fpu(&self) -> Fpu {
            self.fpu
        }
        fn set_fpu(&mut self, fpu: &Fpu) {
            self.fpu = *fpu;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Memory as a sparse byte map; guest calls are refused.
    #[derive(Default)]
    struct Mock {
        mem: HashMap<u32, u8>,
        heap: rl_host::heap::Heap,
        vfs: Option<rl_host::vfs::Vfs>,
        ini: rl_host::ini::IniCache,
        last_error: u32,
        notices: rl_host::win32::Notices,
        win: rl_host::win32::WindowTable,
        cd: rl_host::audio::Shared,
        objects: rl_host::win32::Objects,
        cursor: (i32, i32),
        reported_cursor: (i32, i32),
        ddraw: rl_host::ddraw::Objects,
        dsound: rl_host::dsound::Objects,
        com: rl_host::com::Table,
        /// The memory of the DirectDraw surfaces (none is made here).
        flat: rl_mem::Flat,
        dplay: rl_host::dplay::Objects,
        ui: (),
        skipped_steps: u32,
        state: State,
        guest_calls: Vec<u32>,
        counted: Vec<u32>,
        fpu: Fpu,
    }

    impl Mem for Mock {
        fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
            for (i, b) in out.iter_mut().enumerate() {
                *b = self.mem.get(&addr.wrapping_add(i as u32)).copied().unwrap_or(0);
            }
        }
        fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
            for (i, b) in data.iter().enumerate() {
                self.mem.insert(addr.wrapping_add(i as u32), *b);
            }
        }
    }

    impl Backend for Mock {
        fn host(&mut self) -> rl_host::Services<'_> {
            let d = std::env::temp_dir();
            let vfs = self.vfs.get_or_insert_with(|| rl_host::vfs::Vfs::new(d.clone(), d.clone(), d));
            let win32 = rl_host::win32::Imports {
                vfs,
                last_error: &mut self.last_error,
                notices: &mut self.notices,
                ini: &mut self.ini,
                clock: Box::new(rl_host::win32::FixedClock(0)),
                win: &mut self.win,
                cd: &self.cd,
                objects: &mut self.objects,
                cursor: &mut self.cursor,
                reported_cursor: &mut self.reported_cursor,
                block_edges: false,
                tape: None,
            };
            let guest = rl_host::com::Guest::new(&mut self.com, &mut self.flat);
            rl_host::Services {
                heap: &mut self.heap,
                win32: Box::new(win32),
                ddraw: Box::new(rl_host::ddraw::Host { objects: &mut self.ddraw, guest: guest.clone() }),
                dsound: Box::new(rl_host::dsound::Host {
                    objects: &mut self.dsound,
                    mixer: &self.cd,
                    guest: guest.clone(),
                    tape: None,
                }),
                dplay: Box::new(rl_host::dplay::Host { objects: &mut self.dplay, guest, ui: &mut self.ui }),
                skipped_steps: &mut self.skipped_steps,
            }
        }
        fn rules(&self) -> Rules {
            Rules::default()
        }
        fn state(&self) -> &State {
            &self.state
        }
        fn state_mut(&mut self) -> &mut State {
            &mut self.state
        }
        fn native(&self, addr: u32) -> Option<&'static Port> {
            find(addr)
        }
        fn call_guest(&mut self, addr: u32, regs: &mut Regs, _stack: &[u32]) -> Result<(), String> {
            self.guest_calls.push(addr);
            regs.eax = 0xdead;
            Err(format!("no guest here ({addr:#x})"))
        }
        fn count(&mut self, p: &'static Port) {
            self.counted.push(p.addr);
        }
        fn fpu(&self) -> Fpu {
            self.fpu
        }
        fn set_fpu(&mut self, fpu: &Fpu) {
            self.fpu = *fpu;
        }
    }

    const SUM: u32 = 0x1000;
    const OUTER: u32 = 0x1100;
    const BYTE: u32 = 0x1200;

    /// eax + stack0 - stack1, `ret 8`.
    #[port(0x1000, abi = "eax=a:u32, stack0=b:u32, stack1=c:u32 -> eax")]
    fn sum(_ctx: &mut Ctx, a: u32, b: u32, c: u32) -> u32 {
        a.wrapping_add(b).wrapping_sub(c)
    }

    /// Calls `sum` through the registry, then a guest function.
    #[port(0x1100, abi = "eax -> eax, esi")]
    fn outer(ctx: &mut Ctx, a: u32) -> (u32, u32) {
        let r = ctx.call(SUM, Regs { eax: a, ..Regs::default() }, &[10, 3]);
        let g = ctx.call(0x2000, Regs::default(), &[]);
        (r.eax, g.eax)
    }

    #[port(0x1200, abi = "eax=v:i8 -> al, flags", pop = 0)]
    fn byte(_ctx: &mut Ctx, v: i8) -> (i8, u32) {
        (v.wrapping_neg(), 0xffff_ffff)
    }

    /// Takes ST(0), ST(1) and ECX; leaves 2·ST(1) in ST(1) and ST(0) back in ST(0).
    #[port(0x1300, abi = "st0=a:F80, st1=b:f64, ecx=c:u32 -> st1, st0, eax", pop = 0)]
    fn x87(_ctx: &mut Ctx, a: F80, b: f64, c: u32) -> (f64, F80, u32) {
        (b * 2.0, a, c + 1)
    }

    #[test]
    fn x87_inputs_are_popped_and_outputs_pushed() {
        let mut m = Mock::default();
        m.fpu.cw = 0x127f;
        for v in [9.0, 3.0, 1.0] {
            m.fpu.push(F80::from_f64(v));
        }
        let mut ctx = Ctx::new(&mut m, 0x8000);
        let mut regs = Regs { ecx: 4, esp: 0x8000, ..Default::default() };
        (find(0x1300).unwrap().call)(&mut ctx, &mut regs);
        let f = ctx.fpu();
        assert_eq!((f.top(), f.st(0), f.st(1).to_f64(), f.st(2).to_f64()), (5, F80::from_f64(1.0), 6.0, 9.0));
        assert_eq!((f.cw, regs.eax), (0x127f, 5));
        assert_eq!(f64::from_st(F80::from_f64(0.5)), 0.5);
    }

    #[test]
    fn the_macro_registers_entries() {
        let p = find(SUM).unwrap();
        assert_eq!((p.pop, p.check, p.abi), (8, None, "eax=a:u32, stack0=b:u32, stack1=c:u32 -> eax"));
        assert!(p.name.ends_with("port::tests::sum"), "{}", p.name);
        assert_eq!(find(BYTE).unwrap().pop, 0);
        assert!(find(0x4704dc).is_some(), "the RNG port");
    }

    #[test]
    fn wrapper_reads_registers_and_stack() {
        let mut m = Mock::default();
        let mut ctx = Ctx::new(&mut m, 0x8000);
        ctx.wr32(0x8004, 100);
        ctx.wr32(0x8008, 1);
        let mut regs = Regs { eax: 5, ebx: 7, esp: 0x8000, ..Default::default() };
        (find(SUM).unwrap().call)(&mut ctx, &mut regs);
        assert_eq!(regs, Regs { eax: 104, ebx: 7, esp: 0x8000, ..Default::default() });
    }

    #[test]
    fn partial_and_flag_outputs_keep_the_other_bits() {
        let mut m = Mock::default();
        let mut ctx = Ctx::new(&mut m, 0x8000);
        let mut regs = Regs { eax: 0x1234_5603, eflags: 0x202, esp: 0x8000, ..Default::default() };
        (find(BYTE).unwrap().call)(&mut ctx, &mut regs);
        assert_eq!(regs.eax, 0x1234_56fd);
        assert_eq!(regs.eflags, 0x202 | STATUS_FLAGS);
    }

    #[test]
    fn call_dispatches_natives_and_balances_the_stack() {
        let mut m = Mock::default();
        let mut ctx = Ctx::new(&mut m, 0x8000);
        let r = ctx.call(OUTER, Regs { eax: 1, ebx: 9, ..Default::default() }, &[]);
        // `outer` called `sum` natively (1 + 10 - 3) and the guest function, which failed.
        assert_eq!((r.eax, r.esi, r.ebx, r.esp), (8, 0xdead, 9, 0x8000));
        assert_eq!(ctx.failed(), Some("no guest here (0x2000)"));
        // `outer`'s frame: return address at 0x7ffc; `sum`'s below it, arguments first.
        assert_eq!(
            (ctx.rd32(0x7ffc), ctx.rd32(0x7ff8), ctx.rd32(0x7ff4), ctx.rd32(0x7ff0)),
            (RET_SENTINEL, 3, 10, RET_SENTINEL)
        );
        drop(ctx);
        assert_eq!(m.counted, [OUTER, SUM]);
        assert_eq!(m.guest_calls, [0x2000]);
    }

    #[test]
    fn residue_lies_below_the_frame() {
        let mut m = Mock::default();
        let mut ctx = Ctx::new(&mut m, 0x8000);
        ctx.frame(0x10, |ctx| ctx.push_residue(&[7, 8]));
        assert_eq!((ctx.rd32(0x7fec), ctx.rd32(0x7fe8), ctx.rd32(0x7fe4)), (8, 7, RET_SENTINEL));
    }

    #[test]
    fn host_and_rules_reach_the_backend() {
        let mut m = Mock::default();
        let mut ctx = Ctx::new(&mut m, 0);
        assert_eq!(ctx.rules(), Rules::default());
        let _ = ctx.host().heap;
    }

    #[test]
    fn guard_is_fnv1a() {
        assert_eq!(guard(b""), 0x811c_9dc5);
        assert_eq!(guard(b"a"), 0xe40c_292c);
    }

    #[test]
    fn stack_slots_and_register_conversions_follow_their_widths() {
        let mut m = Mock::default();
        for (i, b) in [0x11u8, 0x22, 0x33, 0x44].into_iter().enumerate() {
            m.mem.insert(0x1000 + i as u32, b);
        }
        assert_eq!(read_stack::<u8>(&m, 0x1000), 0x11);
        assert_eq!(read_stack::<u16>(&m, 0x1000), 0x2211);
        assert_eq!(read_stack::<u32>(&m, 0x1000), 0x4433_2211);
        assert_eq!(read_stack::<bool>(&m, 0x1000), 0x4433_2211, "a bool reads the whole slot");
        assert!(bool::from_reg(0x100));
        assert!(!bool::from_reg(0));
        let mut b = testing::FlatBackend::default();
        let ctx = b.ctx();
        assert_eq!((true.into_call(&ctx), false.into_call(&ctx)), (1, 0));
        assert_eq!((-2i8).into_call(&ctx), 0xffff_fffe, "signed types sign-extend");
        assert_eq!(0xfeu8.into_call(&ctx), 0xfe);
        assert_eq!(u8::from_reg(0x1234), 0x34, "truncating, as reading al does");
        assert_eq!((-1i64).into_reg64(), u64::MAX);
        assert_eq!(7u64.into_reg64(), 7);
    }

    #[test]
    fn the_backend_defaults_answer_outside_a_coroutine() {
        let mut m = Mock::default();
        let mut regs = Regs::default();
        assert!(m.call_guest_resumable(0x1234, &mut regs, &[]).is_err());
        assert!(matches!(m.ai_tick_begin(0), AiTick::Run));
        assert!(!m.deselect_by_command());
        m.ai_tick_end(0);
        assert!(!m.ai_notice_for(1));
        m.ai_notice(AiNotice { clan: 1, kind: 2, value: 3, slots: false });
        assert!(m.ai_notices().is_empty());
        m.host_wr_bytes(0x1000, &[7]);
        let mut out = [0u8];
        m.host_rd_bytes(0x1000, &mut out);
        assert_eq!(out, [7]);
    }

    #[test]
    fn the_context_passes_the_ai_hooks_to_the_backend() {
        let mut b = crate::port::testing::FlatBackend::default();
        let mut ctx = b.ctx();
        assert_eq!(ctx.ai_tick_begin(0), AiTick::Run);
        assert!(!ctx.deselect_by_command());
        ctx.ai_tick_end(0);
        assert!(!ctx.ai_notice_for(1));
        ctx.ai_notice(AiNotice { clan: 1, kind: 2, value: 3, slots: true });
        assert!(ctx.ai_notices().is_empty());
    }

    #[test]
    fn a_resumable_call_of_no_port_goes_to_the_backend_and_fails_there() {
        let mut b = crate::port::testing::FlatBackend::default();
        let mut ctx = b.resumable_ctx();
        Resumable::enter(&mut ctx).call(0x9999, Regs::default(), &[]);
        assert!(ctx.failed.is_some());
    }

    #[test]
    fn exiting_the_process_ends_the_step_through_the_backend() {
        let mut b = crate::port::testing::FlatBackend::default();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut ctx = b.resumable_ctx();
            Resumable::enter(&mut ctx).exit_process(3);
        }));
        assert!(r.is_err(), "the default exit does not return");
    }

    #[test]
    fn flat_backend_refuses_guest_calls_and_has_default_rules() {
        let mut b = testing::FlatBackend::default();
        let mut regs = Regs::default();
        let err = Backend::call_guest(&mut b, 0x401000, &mut regs, &[]).unwrap_err();
        assert!(err.contains("0x401000"), "{err}");
        assert!(Backend::native(&b, 0x1).is_none());
        assert_eq!(Backend::rules(&b), Rules::default());
        let _ = Backend::host(&mut b);
    }
}
