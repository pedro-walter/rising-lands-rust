//! Calls of guest functions made up from scratch, as difftest fixtures (`rl-tool difftest
//! --synthetic`): for functions no scenario runs.
//!
//! A [`Runner`] is a machine without ports whose program has been started up to `WinMain` (so the
//! C runtime is ready: streams, heap, errno). [`Runner::record`] runs one [`Call`] on it and
//! returns the [`Fixture`], as a capture of a real call would; the runner is then put back as it
//! was. The same call always gives the same fixture.

use crate::machine::{Machine, Uc, reg, wr_bytes, wr32};
use crate::native::{NESTED_RET, read_fpu, write_fpu, write_regs};
use crate::{capture, pe};
use rl_game::difftest::Fixture;
use rl_game::port::{Fpu, Regs, Selection};
use rl_mem::{HEAP_BASE, STACK_TOP};
use std::collections::{BTreeSet, VecDeque};
use std::path::Path;
use unicorn_engine::RegisterX86;

/// Guest `WinMain`: the start-up is over when it is reached.
const WIN_MAIN: u32 = 0x0046_0170;
/// Where a call's ESP is at entry: far enough below the top that its arguments are in the
/// part of the stack a [`Runner`] restores.
const ENTRY_ESP: u32 = STACK_TOP - 0x4000;
/// The part of the stack that is restored (the rest is never used).
const STACK_KEPT: u32 = 0x1_0000;
/// Guest memory free for a call's own data (in the heap, above what the start-up takes), zero
/// unless the call puts something there.
pub const SCRATCH: u32 = HEAP_BASE + 0x10_0000;
pub const SCRATCH_SIZE: u32 = 0x1_0000;
/// Instructions after which a call is taken to hang.
const MAX_INSTRUCTIONS: usize = 2_000_000;
/// The code whose execution [`Runner::steps`] follows: the C runtime.
const TRACED: std::ops::Range<u32> = 0x0048_c000..0x0049_4000;

/// What an import answers: its result and what it writes through its pointer arguments, as
/// (argument, value). It answers once, when it is the first of the call's answers left.
#[derive(Clone, Debug)]
pub struct Answer {
    pub name: &'static str,
    pub eax: u32,
    pub writes: Vec<(usize, Value)>,
}

#[derive(Clone, Debug)]
pub enum Value {
    Bytes(Vec<u8>),
    /// The dword that is the import's argument of this number (the size of what it is to write).
    Argument(usize),
}

/// A call to make: the registers (ESP is not used), the stack arguments, the x87 state, the
/// memory it finds, and what its imports answer (those without an answer here run as usual).
#[derive(Clone, Debug, Default)]
pub struct Call {
    pub regs: Regs,
    pub stack: Vec<u32>,
    pub fpu: Fpu,
    pub memory: Vec<(u32, Vec<u8>)>,
    pub answers: Vec<Answer>,
}

/// Why a call has no fixture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoFixture {
    /// The original faulted: Unicorn's error and where.
    Fault(String, u32),
    /// It did not return within [`MAX_INSTRUCTIONS`]; where it was.
    Hang(u32),
}

/// The scripted answer of import `idx`, if there is one ([`Call::answers`]): its EAX.
pub(crate) fn answer(uc: &mut Uc<'_>, idx: usize, args: &[u32; 14]) -> Option<u32> {
    let s = uc.get_data_mut();
    let a = s.scripted.pop_front_if(|a| a.name == s.stubs[idx].name)?;
    for (k, value) in &a.writes {
        match value {
            Value::Bytes(b) => wr_bytes(uc, args[*k], b),
            Value::Argument(n) => wr32(uc, args[*k], args[*n]),
        }
    }
    Some(a.eax)
}

pub struct Runner {
    m: Machine,
    /// The memory a call finds: what the start-up left.
    memory: Vec<(u32, Vec<u8>)>,
    /// What the last call changed of it, as (address, length); `None`: unknown.
    dirty: Option<Vec<(u32, usize)>>,
    /// The end of the heap, as [`rl_host::heap::Heap::next`]: what a call allocates is forgotten.
    heap_end: u32,
    control_word: u16,
    /// Pairs of C runtime instructions run one after the other, over all calls (empty unless
    /// traced).
    pub steps: std::rc::Rc<std::cell::RefCell<BTreeSet<(u32, u32)>>>,
}

impl Runner {
    /// Starts the program at `exe`. `userdir` takes what it writes (nothing, normally). With
    /// `trace`, [`Runner::steps`] is filled.
    pub fn new(exe: &Path, install: &Path, disc: &Path, userdir: &Path, trace: bool) -> Result<Runner, String> {
        let none = Selection::parse("none")?;
        let mut m = Machine::with_natives(exe, install, disc, userdir, &none).map_err(|e| e.to_string())?;
        let img = pe::load(&std::fs::read(exe).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        m.uc.emu_start(img.entry.into(), WIN_MAIN.into(), 0, MAX_INSTRUCTIONS)
            .map_err(|e| format!("start-up: {e:?}"))?;
        let eip = reg(&m.uc, RegisterX86::EIP);
        if eip != WIN_MAIN {
            return Err(format!("the start-up stopped at {eip:#x}"));
        }
        let cfg = capture::Config { targets: Vec::new(), n: 1, dir: "unused".into() };
        capture::install(&mut m.uc, cfg)?;
        let heap_end = m.uc.get_data().heap.next;
        assert!(heap_end <= SCRATCH, "the start-up took the scratch memory");
        let regions = [
            (img.base, img.size),
            (STACK_TOP - STACK_KEPT, STACK_KEPT),
            (HEAP_BASE, SCRATCH + SCRATCH_SIZE - HEAP_BASE),
        ];
        let mut memory = Vec::new();
        for (a, n) in regions {
            let mut b = vec![0; n as usize];
            m.uc.mem_read(a.into(), &mut b).map_err(|e| format!("read {a:#x}: {e:?}"))?;
            memory.push((a, b));
        }
        let steps: std::rc::Rc<std::cell::RefCell<BTreeSet<(u32, u32)>>> = Default::default();
        if trace {
            let (to, mut last) = (steps.clone(), 0);
            m.uc.add_code_hook(TRACED.start.into(), (TRACED.end - 1).into(), move |_, a, _| {
                to.borrow_mut().insert((last, a as u32));
                last = a as u32;
            })
            .map_err(|e| format!("trace: {e:?}"))?;
            m.uc.ctl_flush_tb().map_err(|e| format!("flush: {e:?}"))?;
        }
        let control_word = read_fpu(&m.uc).cw;
        Ok(Runner { m, memory, dirty: None, heap_end, control_word, steps })
    }

    /// The x87 control word the game runs with.
    pub fn control_word(&self) -> u16 {
        self.control_word
    }

    /// Puts the memory back as the start-up left it.
    fn restore(&mut self) {
        let whole = self.memory.iter().map(|(a, b)| (*a, b.len())).collect();
        for (at, n) in self.dirty.take().unwrap_or(whole) {
            let kept = self.memory.iter().find_map(|(a, b)| b.get(at.checked_sub(*a)? as usize..)?.get(..n));
            // Memory of neither kind is what the call allocated: forgotten.
            if let Some(b) = kept {
                self.m.uc.mem_write(at.into(), b).expect("mapped memory");
            }
        }
    }

    /// Makes `call` of the function at `addr`.
    pub fn record(&mut self, addr: u32, call: &Call) -> Result<Fixture, NoFixture> {
        self.restore();
        let uc = &mut self.m.uc;
        for (a, b) in &call.memory {
            wr_bytes(uc, *a, b);
        }
        for (i, v) in call.stack.iter().enumerate() {
            wr32(uc, ENTRY_ESP + 4 + 4 * i as u32, *v);
        }
        wr32(uc, ENTRY_ESP, NESTED_RET);
        write_regs(uc, &Regs { esp: ENTRY_ESP, eflags: 0x202, ..call.regs }, None);
        write_fpu(uc, &call.fpu);
        uc.get_data_mut().heap.next = self.heap_end;
        uc.get_data_mut().scripted = VecDeque::from(call.answers.clone());
        capture::begin(uc, addr).expect("capture");
        let r = uc.emu_start(addr.into(), NESTED_RET.into(), 0, MAX_INSTRUCTIONS);
        let eip = reg(uc, RegisterX86::EIP);
        let fx = capture::end(uc);
        let d = uc.get_data_mut();
        d.scripted.clear();
        d.pending = None;
        match (r, fx) {
            (Err(e), _) => Err(NoFixture::Fault(format!("{e:?}"), eip)),
            (Ok(()), Some(fx)) => {
                let written = fx.writes.iter().chain(fx.host.iter().flat_map(|h| &h.wrote));
                let set = call.memory.iter().chain(written).map(|(a, b)| (*a, b.len()));
                self.dirty = Some(set.chain([(ENTRY_ESP, 4 + 4 * call.stack.len())]).collect());
                Ok(fx)
            }
            (Ok(()), None) => Err(NoFixture::Hang(eip)),
        }
    }
}
