//! `rl-tool mp-pair --relay` (P6-50): the pair meets over a relay server of its own instead of UDP discovery.
//!
//! The relay runs in this process, on 127.0.0.1. The joiner looks for sessions on another port than the
//! host answers on, and gets the code that the host printed: only the relay can bring them together. Its
//! line to the relay goes through a [`Line`], which holds every byte back for a while (`--delay`) and can
//! fall silent without closing (`--vanish`), as when a cable is pulled.

use crate::Res;
use rl_hybrid::relay::Code;
use rl_relay::{Limits, Relay};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

/// The relay's part of `mp-pair`'s options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelayOpts {
    /// Milliseconds each byte between the joiner and the relay is held back, in each direction.
    pub delay: u64,
    /// The joiner's line falls silent once it has done so many game steps.
    pub vanish: Option<usize>,
}

/// A connection's way to the relay, in the middle of which the time passes.
pub struct Line {
    pub address: SocketAddr,
    silent: Arc<AtomicBool>,
}

impl Line {
    pub fn to(relay: SocketAddr, delay: Duration) -> Res<Line> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let line = Line { address: listener.local_addr()?, silent: Arc::default() };
        let silent = line.silent.clone();
        thread::spawn(move || {
            for near in listener.incoming().flatten() {
                let Ok(far) = TcpStream::connect(relay) else { continue };
                for s in [&near, &far] {
                    let _ = s.set_nodelay(true);
                }
                let (Ok(near2), Ok(far2)) = (near.try_clone(), far.try_clone()) else { continue };
                carry(near, far, delay, silent.clone());
                carry(far2, near2, delay, silent.clone());
            }
        });
        Ok(line)
    }

    /// From now on nothing passes, and nobody is told.
    pub fn fall_silent(&self) {
        self.silent.store(true, SeqCst);
    }
}

/// Carries what `from` sends to `to`, each piece `delay` after it came.
fn carry(mut from: TcpStream, mut to: TcpStream, delay: Duration, silent: Arc<AtomicBool>) {
    let (tx, rx) = channel::<(Instant, Vec<u8>)>();
    thread::spawn(move || {
        let mut b = vec![0u8; 16 << 10];
        while let Ok(n) = from.read(&mut b) {
            // An end is a piece without bytes.
            if tx.send((Instant::now() + delay, b[..n].to_vec())).is_err() || n == 0 {
                return;
            }
        }
    });
    thread::spawn(move || {
        for (due, piece) in rx {
            thread::sleep(due.saturating_duration_since(Instant::now()));
            if silent.load(SeqCst) {
                continue;
            }
            if piece.is_empty() {
                let _ = to.shutdown(Shutdown::Write);
            } else if to.write_all(&piece).is_err() {
                break;
            }
        }
        // Silent: the connection stays open for as long as this program runs.
        if silent.load(SeqCst) {
            std::mem::forget(to);
        }
    });
}

/// The relay and the joiner's way to it.
pub struct Way {
    pub relay: Relay,
    pub line: Line,
}

impl Way {
    pub fn open(o: RelayOpts) -> Res<Way> {
        let relay = Relay::start(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?, Limits::default())?;
        let line = Line::to(relay.address(), Duration::from_millis(o.delay))?;
        Ok(Way { relay, line })
    }

    /// What the host's and the joiner's environment have more than a direct pair's.
    pub fn host_env(&self) -> BTreeMap<&'static str, String> {
        [("RL_RELAY", self.relay.address().to_string())].into()
    }

    pub fn join_env(&self, code: &str) -> BTreeMap<&'static str, String> {
        [("RL_RELAY", self.line.address.to_string()), ("RL_JOIN", code.to_string())].into()
    }
}

/// The code in a host's log, once it is there.
pub fn code_in(log: &str) -> Option<String> {
    let c = log.lines().find_map(|l| l.strip_prefix("[net] relay: the code is "))?;
    Code::parse(c).map(|c| c.to_string())
}

/// Waits for the code in the host's log, as long as `going` holds.
pub fn wait_for_code(log: &Path, mut going: impl FnMut() -> bool) -> Res<String> {
    let t0 = Instant::now();
    while going() && t0.elapsed() < Duration::from_secs(60) {
        if let Some(c) = code_in(&std::fs::read_to_string(log).unwrap_or_default()) {
            return Ok(c);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(format!("no code in {}", log.display()).into())
}

/// How fast a copy's game steps come, seen from outside: its trace grows by a line a step.
#[derive(Default)]
pub struct Pace {
    /// The first and the last growth seen, and the steps then; the relay's bytes with each.
    first: Option<(Instant, usize, u64)>,
    last: Option<(Instant, usize, u64)>,
    pub longest: Duration,
}

impl Pace {
    pub fn see(&mut self, now: Instant, steps: usize, bytes: u64) {
        if steps == 0 || self.last.is_some_and(|l| l.1 == steps) {
            return;
        }
        if let Some(l) = self.last {
            self.longest = self.longest.max(now - l.0);
        }
        self.first.get_or_insert((now, steps, bytes));
        self.last = Some((now, steps, bytes));
    }

    /// Steps and relayed bytes a second.
    pub fn rates(&self) -> Option<(f64, f64)> {
        let (f, l) = (self.first?, self.last?);
        let s = (l.0 - f.0).as_secs_f64();
        (s > 0.0).then(|| ((l.1 - f.1) as f64 / s, (l.2 - f.2) as f64 / s))
    }
}

/// The game steps in a copy's trace so far.
pub fn steps_in(dir: &Path) -> usize {
    std::fs::read(dir.join("trace.txt")).map_or(0, |t| t.iter().filter(|b| **b == b'\n').count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_delays_and_falls_silent_without_closing() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let line = Line::to(l.local_addr().unwrap(), Duration::from_millis(80)).unwrap();
        let mut near = TcpStream::connect(line.address).unwrap();
        let (mut far, _) = l.accept().unwrap();
        let mut b = [0u8; 2];
        let t0 = Instant::now();
        near.write_all(b"hi").unwrap();
        far.read_exact(&mut b).unwrap();
        far.write_all(b"yo").unwrap();
        near.read_exact(&mut b).unwrap();
        assert!(&b == b"yo" && t0.elapsed() >= Duration::from_millis(160), "{:?}", t0.elapsed());
        line.fall_silent();
        near.write_all(b"??").unwrap();
        far.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
        let e = far.read(&mut b).unwrap_err();
        assert!(matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut), "{e}");
    }

    #[test]
    fn an_end_comes_after_what_was_sent() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let line = Line::to(l.local_addr().unwrap(), Duration::from_millis(20)).unwrap();
        let mut near = TcpStream::connect(line.address).unwrap();
        let (mut far, _) = l.accept().unwrap();
        near.write_all(b"last").unwrap();
        near.shutdown(Shutdown::Write).unwrap();
        let mut got = Vec::new();
        far.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"last");
    }

    #[test]
    fn the_code_is_read_from_the_log() {
        assert_eq!(code_in("[net] hosting\n[net] relay: the code is K7QF-2MXR\n").as_deref(), Some("K7QF-2MXR"));
        assert_eq!(code_in("[net] relay: the code is K7Q"), None, "half a line");
        let e = wait_for_code(Path::new("/nonexistent"), || false).unwrap_err().to_string();
        assert!(e.contains("no code"), "{e}");
    }

    #[test]
    fn the_pace_is_of_the_steps_alone() {
        let (mut p, t) = (Pace::default(), Instant::now());
        let at = |s: u64| t + Duration::from_secs(s);
        p.see(t, 0, 5);
        assert_eq!(p.rates(), None);
        for (s, steps, bytes) in [(10, 5, 100), (11, 15, 200), (12, 15, 900), (14, 25, 500), (90, 25, 900)] {
            p.see(at(s), steps, bytes);
        }
        assert_eq!((p.rates(), p.longest), (Some((5.0, 100.0)), Duration::from_secs(3)));
    }
}
