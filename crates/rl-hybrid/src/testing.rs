//! Stand-ins for the tests of this crate and of the `rising-lands` binary: a [`Core`] with guest
//! memory and no code, and the console calls it was asked to make.

use crate::core::{AsCore, Backend, Console, Core, Driver, HEAP_BASE, HostRam};
use crate::recording::state::Cpu;
use rl_game::layout::units::{UNITS_PTR, Unit};

/// A core whose guest memory is 2 MiB at the PE base, with a user directory nobody writes to.
pub fn bare_core() -> Core {
    let d = std::env::temp_dir().join("rl-bare");
    let mut core = Core::new(&d, &d, &d);
    core.ram.push(HostRam::new(0x40_0000, 0x20_0000).expect("guest memory"));
    core
}

/// [`bare_core`] with memory for the guest heap too.
pub fn com_core() -> Core {
    let mut core = bare_core();
    core.ram.push(HostRam::new(HEAP_BASE, 0x80_0000).expect("guest heap"));
    core
}

/// [`com_core`] with the unit table that a game has from its start, all of it empty: for a test that saves.
pub fn core_with_units() -> Core {
    let mut core = com_core();
    let table = core.alloc(Unit::COUNT * Unit::STRIDE);
    core.with_memory(|c| UNITS_PTR.set(c, table));
    core
}

/// One call of the debug console into the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub target: u32,
    /// EAX, EDX, EBX, ECX.
    pub regs: [u32; 4],
    pub esi: Option<u32>,
    pub edi: Option<u32>,
    pub stack: Vec<u32>,
}

/// A machine without code: a step does nothing, and a console call is noted and answers 1, or
/// fails if its target is `fail_at`.
pub struct Idle {
    pub core: Core,
    pub calls: Vec<Call>,
    pub fail_at: Option<u32>,
    pub cpu: Cpu,
}

impl Idle {
    pub fn new(core: Core) -> Idle {
        Idle {
            core,
            calls: Vec::new(),
            fail_at: None,
            cpu: Cpu { regs: crate::flat::RESET_REGS, fpu: crate::flat::reset_fpu() },
        }
    }
}

impl AsCore for Idle {
    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}

impl Console for Idle {
    fn console_call(
        &mut self,
        target: u32,
        regs: [u32; 4],
        esi: Option<u32>,
        edi: Option<u32>,
        stack: &[u32],
    ) -> Result<u32, String> {
        self.calls.push(Call { target, regs, esi, edi, stack: stack.to_vec() });
        match self.fail_at {
            Some(a) if a == target => Err(format!("falha no jogo em {target:#x}")),
            _ => Ok(1),
        }
    }
}

impl Backend for Idle {
    fn console(&mut self, line: &str) -> String {
        crate::debug::run(self, line)
    }
}

impl Driver for Idle {
    fn step(&mut self) -> Result<Option<u32>, Box<dyn std::error::Error>> {
        Ok(None)
    }

    fn cpu(&self) -> Cpu {
        self.cpu
    }

    fn set_cpu(&mut self, cpu: Cpu) {
        self.cpu = cpu;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_machine_notes_console_calls_and_does_not_step() {
        let mut m = Idle::new(bare_core());
        assert_eq!(m.step().unwrap(), None);
        assert_eq!(m.core().ram.len(), 1);
        m.core_mut().quit = true;
        assert!(m.core().quit);
        m.fail_at = Some(2);
        assert_eq!(m.console_call(1, [1, 2, 3, 4], Some(5), None, &[6]), Ok(1));
        assert!(m.console_call(2, [0; 4], None, None, &[]).unwrap_err().contains("0x2"));
        assert_eq!(m.calls[0], Call { target: 1, regs: [1, 2, 3, 4], esi: Some(5), edi: None, stack: vec![6] });
        assert!(!m.console("help").is_empty());
        assert_eq!(com_core().ram.len(), 2);
    }
}
