//! How far ahead the commands of a network game are sent (fix C55, [`rl_game::multiplayer::ahead`]): the host measures how
//! long the way to each peer and back takes, in the lobby and in the game, and chooses the turns that cover it.

use crate::core::Core;
use rl_game::multiplayer::ahead::MOST;
use rl_game::rules::Fix;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How often the peers are asked, and how often the choice is looked at.
const ASK: Duration = Duration::from_millis(250);
const LOOK: Duration = Duration::from_secs(1);
/// A way this short costs a turn nothing worth a turn of delay: a local network.
const FREE: Duration = Duration::from_millis(3);
/// Looks in a row that ask for more, and for fewer, before the host does.
const RAISE: u32 = 2;
const LOWER: u32 = 10;
/// Own orders between two lines of the log.
const REPORT: u32 = 5;

/// `RL_MP_AHEAD`: `N`, or `N,N,...:FRAMES` to go from one to the next every so many frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Forced {
    values: [u8; 8],
    len: usize,
    frames: u32,
}

impl Forced {
    pub fn parse(text: &str) -> Option<Forced> {
        let (list, frames) = text.split_once(':').unwrap_or((text, "1"));
        let mut values = [0; 8];
        let mut len = 0;
        for v in list.split(',') {
            *values.get_mut(len)? = v.trim().parse().ok().filter(|v| *v <= MOST)?;
            len += 1;
        }
        Some(Forced { values, len, frames: frames.trim().parse().ok().filter(|f| *f > 0)? })
    }

    fn at(&self, frame: u32) -> u8 {
        self.values[(frame / self.frames) as usize % self.len]
    }
}

#[derive(Clone, Debug, Default)]
pub struct Pacer {
    asked: Option<Instant>,
    looked: Option<Instant>,
    /// Looks in a row that asked for more or for fewer.
    more: u32,
    fewer: u32,
    /// Frames since the game began.
    frame: u32,
    /// When our orders that are not run yet were given, and those given and run by then.
    given: VecDeque<Instant>,
    seen: (u32, u32),
    /// For the log: orders run, the time from each to its effect in all and at most.
    orders: u32,
    took: Duration,
    longest: Duration,
}

/// The way that N has to cover: from a player to another, over the host. With computer clans, which the host runs, a
/// peer is that much behind it already, and its records have to come back.
fn way(trips: &[Vec<Duration>], computer: bool) -> Duration {
    // The longest but one: a single late answer is not the line.
    let typical = |t: &Vec<Duration>| {
        let mut t = t.clone();
        t.sort_unstable();
        t.iter().rev().nth(1).or(t.last()).copied().unwrap_or_default()
    };
    let mut trips: Vec<Duration> = trips.iter().map(typical).collect();
    trips.sort_unstable();
    let mut longest = trips.iter().rev().copied();
    let (first, second) = (longest.next().unwrap_or_default(), longest.next().unwrap_or_default());
    if computer { first } else { (first + second) / 2 }
}

/// The turns of `step` that cover `way`.
fn turns(way: Duration, step: Duration) -> u8 {
    let rest = way.saturating_sub(FREE).as_micros();
    rest.div_ceil(step.as_micros().max(1)).min(MOST as u128) as u8
}

fn wanted(core: &Core) -> u8 {
    if let Some(f) = core.netsync.config.ahead {
        return f.at(core.netsync.pacer.frame);
    }
    let trips = core.com.dplay.net.round_trips();
    // The window's limits of the speed.
    turns(way(&trips, core.netsync.ai_clans != 0), core.netsync.config.step.div_f64(core.speed.clamp(0.1, 16.0)))
}

/// The game starts, on a peer with the host's N. Answers N; 0 without the fix.
pub fn begin(core: &mut Core, hosts: Option<u8>) -> u8 {
    core.netsync.pacer = Pacer::default();
    if !core.rules.has(Fix::C55) {
        return 0;
    }
    let delay = hosts.unwrap_or_else(|| wanted(core));
    core.bridge.ahead_mut().begin(hosts.is_none(), delay);
    delay
}

/// Every frame of a session.
pub fn end_frame(core: &mut Core, host: bool) {
    if !core.rules.has(Fix::C55) {
        return;
    }
    let now = Instant::now();
    if host && core.netsync.pacer.asked.is_none_or(|t| now - t >= ASK) {
        core.netsync.pacer.asked = Some(now);
        core.com.dplay.net.ping();
    }
    if !core.bridge.ahead().is_on() {
        return;
    }
    core.netsync.pacer.frame += 1;
    note_orders(core, now);
    if !host {
        return;
    }
    let (want, now_is) = (wanted(core), core.bridge.ahead().delay());
    if core.netsync.config.ahead.is_some() {
        core.bridge.ahead_mut().ask(want);
        return;
    }
    let p = &mut core.netsync.pacer;
    if p.looked.is_some_and(|t| now - t < LOOK) {
        return;
    }
    p.looked = Some(now);
    (p.more, p.fewer) = (if want > now_is { p.more + 1 } else { 0 }, if want < now_is { p.fewer + 1 } else { 0 });
    if p.more >= RAISE || p.fewer >= LOWER {
        (p.more, p.fewer) = (0, 0);
        eprintln!("[mp] commands {want} ahead instead of {now_is}");
        core.bridge.ahead_mut().ask(want);
    }
}

/// How long our orders take from the frame of the click to the one of their effect.
fn note_orders(core: &mut Core, now: Instant) {
    let a = core.bridge.ahead();
    let (given, run, delay) = (a.given, a.run, a.delay());
    let waited = core.com.dplay.waited;
    let p = &mut core.netsync.pacer;
    p.given.extend((p.seen.0..given).map(|_| now));
    for _ in p.seen.1..run {
        let took = p.given.pop_front().map_or(Duration::ZERO, |t| now - t);
        p.orders += 1;
        p.took += took;
        p.longest = p.longest.max(took);
    }
    let before = std::mem::replace(&mut p.seen, (given, run)).1;
    if run / REPORT != before / REPORT {
        eprintln!(
            "[mp] {} orders run, {:.1} ms after the click, at most {:.1} ms; {delay} ahead; waited {:.1} s in all",
            p.orders,
            p.took.as_secs_f64() * 1e3 / p.orders.max(1) as f64,
            p.longest.as_secs_f64() * 1e3,
            waited.as_secs_f64()
        );
    }
}

#[cfg(test)]
#[path = "pacer_tests.rs"]
mod tests;
