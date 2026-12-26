//! What the relay allows: the numbers, the memory of who has how much, and the rate.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// The bounds of a relay. There is one for everything a stranger can make it hold or do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Connections in all: each is a thread.
    pub connections: usize,
    pub rooms: usize,
    /// Joiners of a room: the game has four players.
    pub joiners: usize,
    /// Of one address: connections and rooms at a time, connections and wrong codes (or tokens) a minute.
    pub address_connections: usize,
    pub address_rooms: usize,
    pub address_starts: u32,
    pub address_failures: u32,
    /// The time for the whole request, for the host to take a joiner, for silence, and for one write.
    pub handshake: Duration,
    pub take: Duration,
    pub idle: Duration,
    pub write: Duration,
    /// The longest a room, or a joiner in it, can last.
    pub age: Duration,
    /// Bytes a second in one direction of one joiner, and what may come at once (a repair after a drift).
    pub rate: u64,
    pub burst: u64,
    /// Bytes copied a day (on the wire about four times that, for the messages are small), after which no room is opened and nobody joins. Games go on.
    pub day_bytes: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            connections: 1500,
            rooms: 200,
            joiners: 3,
            address_connections: 32,
            address_rooms: 4,
            address_starts: 60,
            address_failures: 10,
            handshake: Duration::from_secs(5),
            take: Duration::from_secs(10),
            idle: Duration::from_secs(30),
            write: Duration::from_secs(20),
            age: Duration::from_secs(24 * 3600),
            rate: 64 << 10,
            burst: 4 << 20,
            day_bytes: 10 << 30,
        }
    }
}

/// An address as the limits count it: an IPv4 address, or the /64 network of an IPv6 one.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(u128);

impl Key {
    pub fn of(ip: IpAddr) -> Key {
        match ip.to_canonical() {
            // As IPv6 writes it: no /64 network looks the same.
            IpAddr::V4(v4) => Key(v4.to_ipv6_mapped().to_bits()),
            IpAddr::V6(v6) => Key(v6.to_bits() >> 64 << 64),
        }
    }
}

const WINDOW: Duration = Duration::from_secs(60);
/// Addresses remembered at most. Those with a connection are fewer ([`Limits::connections`]).
pub const REMEMBERED: usize = 4096;

struct Address {
    connections: usize,
    rooms: usize,
    /// The running minute, and what was done in it.
    since: Instant,
    starts: u32,
    failures: u32,
}

impl Address {
    fn at(&mut self, now: Instant) -> &mut Address {
        if now.saturating_duration_since(self.since) >= WINDOW {
            (self.since, self.starts, self.failures) = (now, 0, 0);
        }
        self
    }
}

#[derive(Default)]
pub struct Addresses(HashMap<Key, Address>);

impl Addresses {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// A new connection of `key`: whether it may stay (then [`Addresses::left`] must follow).
    pub fn enter(&mut self, key: Key, l: &Limits, now: Instant) -> bool {
        if self.0.len() >= REMEMBERED && !self.0.contains_key(&key) {
            self.forget(now);
        }
        let a = self.0.entry(key).or_insert(Address { connections: 0, rooms: 0, since: now, starts: 0, failures: 0 });
        a.at(now);
        a.starts = a.starts.saturating_add(1);
        let ok = a.connections < l.address_connections && a.starts <= l.address_starts;
        a.connections += ok as usize;
        ok
    }

    /// Makes room: whoever has no connection and a minute that is over, or else whoever has none.
    fn forget(&mut self, now: Instant) {
        self.0.retain(|_, a| a.connections > 0 || now.saturating_duration_since(a.since) < WINDOW);
        if self.0.len() >= REMEMBERED {
            self.0.retain(|_, a| a.connections > 0);
        }
    }

    pub fn left(&mut self, key: Key) {
        if let Some(a) = self.0.get_mut(&key) {
            a.connections = a.connections.saturating_sub(1);
        }
    }

    pub fn open_room(&mut self, key: Key, l: &Limits) -> bool {
        let Some(a) = self.0.get_mut(&key).filter(|a| a.rooms < l.address_rooms) else { return false };
        a.rooms += 1;
        true
    }

    pub fn close_room(&mut self, key: Key) {
        if let Some(a) = self.0.get_mut(&key) {
            a.rooms = a.rooms.saturating_sub(1);
        }
    }

    /// Whether `key` may try a code: also a right one is refused after too many wrong ones.
    pub fn may_try(&mut self, key: Key, l: &Limits, now: Instant) -> bool {
        self.0.get_mut(&key).is_some_and(|a| a.at(now).failures < l.address_failures)
    }

    pub fn failed(&mut self, key: Key, now: Instant) {
        if let Some(a) = self.0.get_mut(&key) {
            a.at(now);
            a.failures = a.failures.saturating_add(1);
        }
    }
}

/// So many bytes a second, and `burst` at once.
pub struct Bucket {
    rate: u64,
    burst: u64,
    /// What may go now; below zero, what went ahead of the rate.
    left: f64,
    at: Instant,
}

impl Bucket {
    pub fn new(rate: u64, burst: u64) -> Bucket {
        Bucket { rate: rate.max(1), burst, left: burst as f64, at: Instant::now() }
    }

    /// How long `n` more have to wait.
    pub fn wait(&mut self, n: u64, now: Instant) -> Duration {
        let passed = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = now;
        self.left = (self.left + passed * self.rate as f64).min(self.burst as f64) - n as f64;
        if self.left >= 0.0 { Duration::ZERO } else { Duration::from_secs_f64(-self.left / self.rate as f64) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> Key {
        Key::of(s.parse().unwrap())
    }

    #[test]
    fn an_ipv6_network_counts_as_one_address() {
        assert!(key("2001:db8:1:2::1") == key("2001:db8:1:2:ffff::9"));
        assert!(key("2001:db8:1:2::1") != key("2001:db8:1:3::1"));
        assert!(key("10.0.0.1") != key("10.0.0.2"));
        assert!(key("10.0.0.1") == key("::ffff:10.0.0.1"));
        assert!(key("0.0.0.1") != key("::1"));
    }

    #[test]
    fn an_address_has_so_many_connections_and_starts() {
        let l = Limits { address_connections: 2, address_starts: 4, ..Limits::default() };
        let (mut a, t) = (Addresses::default(), Instant::now());
        let (k, other) = (key("10.0.0.1"), key("10.0.0.2"));
        assert!(a.enter(k, &l, t) && a.enter(k, &l, t));
        assert!(!a.enter(k, &l, t), "a third at a time");
        assert!(a.enter(other, &l, t), "another address is not touched");
        a.left(k);
        assert!(a.enter(k, &l, t));
        a.left(k);
        assert!(!a.enter(k, &l, t), "the fifth in a minute");
        assert!(a.enter(k, &l, t + WINDOW));
    }

    #[test]
    fn wrong_codes_close_the_door_for_the_minute() {
        let l = Limits { address_failures: 2, ..Limits::default() };
        let (mut a, t) = (Addresses::default(), Instant::now());
        let k = key("10.0.0.1");
        assert!(!a.may_try(k, &l, t), "nobody unknown");
        a.enter(k, &l, t);
        a.failed(k, t);
        assert!(a.may_try(k, &l, t));
        a.failed(k, t);
        assert!(!a.may_try(k, &l, t));
        a.left(k);
        a.enter(k, &l, t);
        assert!(!a.may_try(k, &l, t), "a new connection does not help");
        assert!(a.may_try(k, &l, t + WINDOW));
        a.failed(k, t + 2 * WINDOW);
        assert!(a.may_try(k, &l, t + 2 * WINDOW), "a new minute counts from nothing");
    }

    #[test]
    fn rooms_are_counted_and_given_back() {
        let l = Limits { address_rooms: 1, ..Limits::default() };
        let mut a = Addresses::default();
        let k = key("10.0.0.1");
        a.enter(k, &l, Instant::now());
        assert!(a.open_room(k, &l) && !a.open_room(k, &l));
        a.close_room(k);
        assert!(a.open_room(k, &l));
    }

    #[test]
    fn only_so_many_addresses_are_remembered() {
        let (l, t) = (Limits::default(), Instant::now());
        let mut a = Addresses::default();
        let stays = key("2001:db8::1");
        a.enter(stays, &l, t);
        for i in 0..3 * REMEMBERED as u32 {
            let k = Key::of(std::net::Ipv4Addr::from(i).into());
            assert!(a.enter(k, &l, t));
            a.left(k);
            assert!(a.len() <= REMEMBERED);
        }
        assert_eq!(a.0[&stays].connections, 1, "one that is connected is kept");
    }

    #[test]
    fn the_rate_lets_a_burst_through_and_then_slows_down() {
        let mut b = Bucket::new(100, 1000);
        let t = b.at;
        assert_eq!(b.wait(1000, t), Duration::ZERO);
        assert_eq!(b.wait(50, t), Duration::from_millis(500));
        assert_eq!(b.wait(0, t + Duration::from_secs(1)), Duration::ZERO);
        // A long rest fills it to the burst and no further.
        assert_eq!(b.wait(1100, t + Duration::from_secs(1000)), Duration::from_secs(1));
    }
}
