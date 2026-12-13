//! The ported functions a machine runs (`rl_game::port::PORTS`, filtered by `RL_NATIVE` and by
//! each port's guard), for the emulator ([`crate::native`]) and the flat machine ([`crate::flat`]).

use rl_game::port::{GUARD_LEN, PORTS, Port, Selection, esp_trace};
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

/// What [`select`] (and `native::install`) did.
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

/// Every port that `sel` enables and whose guard matches the code at its address (`code` gives the
/// first [`GUARD_LEN`] bytes there, `None` if unmapped). Counts calls with `log`.
pub fn select(
    sel: &Selection,
    log: bool,
    code: impl Fn(u32) -> Option<[u8; GUARD_LEN]>,
) -> Result<(Natives, Installed), String> {
    let mut ports: Vec<&'static Port> = PORTS.iter().collect();
    ports.sort_by_key(|p| p.addr);
    if let Some(w) = ports.windows(2).find(|w| w[0].addr == w[1].addr) {
        return Err(format!("two ports at {:#x}: {} and {}", w[0].addr, w[0].name, w[1].name));
    }
    let mut done = Installed::default();
    let mut natives = Natives::default();
    for p in ports.into_iter().filter(|p| sel.enabled(p)) {
        if p.check.is_some_and(|c| code(p.addr).is_none_or(|b| rl_game::port::guard(&b) != c)) {
            done.skipped.push(p.addr);
            continue;
        }
        natives.by_addr.insert(p.addr, natives.ports.len());
        natives.ports.push(p);
        done.installed.push(p.addr);
    }
    if log {
        natives.calls = Some(vec![0; natives.ports.len()]);
        eprintln!("[native] {} installed, {} skipped (code differs):", done.installed.len(), done.skipped.len());
        for a in &done.skipped {
            eprintln!("[native] skipped {a:#x} {}", rl_game::port::find(*a).map_or("", |p| p.name));
        }
    }
    Ok((natives, done))
}
