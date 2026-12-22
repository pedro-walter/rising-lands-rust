//! The ported functions the machine runs (`rl_game::port::PORTS`, filtered by each port's guard).

use rl_game::port::{GUARD_LEN, PORTS, Port};
use std::collections::HashMap;

/// The ports installed on a machine.
#[derive(Default)]
pub struct Natives {
    ports: Vec<&'static Port>,
    by_addr: HashMap<u32, usize>,
    /// Calls per port, when `RL_NATIVE_LOG=1`; printed when the machine is dropped.
    calls: Option<Vec<u64>>,
}

impl Natives {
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
        if let Some(mut calls) = self.calls() {
            calls.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.addr.cmp(&b.0.addr)));
            eprintln!("[native] calls per function:");
            for (p, n) in calls {
                eprintln!("[native] {:#x} {n:>12} {}", p.addr, p.name);
            }
        }
    }
}

/// Whether `RL_NATIVE_LOG=1` asks for per-function call counts.
pub fn log_from_env() -> bool {
    std::env::var_os("RL_NATIVE_LOG").is_some_and(|v| v == "1")
}

/// Every port whose guard matches the code at its address (`code` gives the first [`GUARD_LEN`]
/// bytes there, `None` if unmapped): another build of the exe runs none of them. Counts calls with
/// `log`.
pub fn select(log: bool, code: impl Fn(u32) -> Option<[u8; GUARD_LEN]>) -> Result<Natives, String> {
    let mut ports: Vec<&'static Port> = PORTS.iter().collect();
    ports.sort_by_key(|p| p.addr);
    if let Some(w) = ports.windows(2).find(|w| w[0].addr == w[1].addr) {
        return Err(format!("two ports at {:#x}: {} and {}", w[0].addr, w[0].name, w[1].name));
    }
    let mut skipped = Vec::new();
    let mut natives = Natives::default();
    for p in ports {
        if p.check.is_some_and(|c| code(p.addr).is_none_or(|b| rl_game::port::guard(&b) != c)) {
            skipped.push(p);
            continue;
        }
        natives.by_addr.insert(p.addr, natives.ports.len());
        natives.ports.push(p);
    }
    if log {
        natives.calls = Some(vec![0; natives.ports.len()]);
        eprintln!("[native] {} installed, {} skipped (code differs):", natives.ports.len(), skipped.len());
        for p in &skipped {
            eprintln!("[native] skipped {:#x} {}", p.addr, p.name);
        }
    }
    Ok(natives)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_counted_only_when_asked() {
        let code = |_| None;
        let plain = select(false, code).unwrap();
        assert!(plain.calls().is_none());
        // With no code to check, only unguarded ports are installed.
        assert!(PORTS.iter().all(|p| plain.get(p.addr).is_some() == p.check.is_none()));
        // A port whose guard matches is installed too (the flat tests' `add`), and its calls counted.
        const ADD: u32 = 0x40_1020;
        let mut natives = select(true, |a| (a == ADD).then_some(crate::flat::tests::stub(0xe2))).unwrap();
        assert!(natives.get(ADD).is_some());
        natives.count(ADD);
        natives.count(ADD);
        natives.count(1);
        let counts = natives.calls().unwrap();
        assert_eq!(counts.iter().map(|c| c.1).sum::<u64>(), 2);
        assert_eq!(counts.iter().find(|c| c.1 == 2).unwrap().0.addr, ADD);
    }
}
