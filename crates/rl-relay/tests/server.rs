//! The relay from outside, on loopback: what it does, and what a stranger, a slow or a hostile peer
//! can not make it do.

use rl_net::relay::{ANSWER, Answer, Code, PING, REQUEST, Request, Why, dial};
use rl_relay::{Limits, Relay};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};

const SHORT: Duration = Duration::from_millis(300);

fn start(limits: Limits) -> (Relay, String) {
    let r = Relay::start(TcpListener::bind("127.0.0.1:0").unwrap(), limits).unwrap();
    let a = r.address().to_string();
    (r, a)
}

/// No limit of an address in the way.
fn open() -> Limits {
    Limits {
        address_connections: 1000,
        address_rooms: 1000,
        address_starts: 1_000_000,
        address_failures: 1_000_000,
        ..Limits::default()
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_secs(8), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn host(a: &str) -> (TcpStream, Code) {
    match dial(a, Request::Host, true).unwrap() {
        (s, Answer::Room(c)) => (s, c),
        (_, other) => panic!("{other:?}"),
    }
}

fn answer(s: &mut TcpStream) -> Option<Answer> {
    let mut b = [0u8; ANSWER];
    s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    s.read_exact(&mut b).ok()?;
    Answer::decode(&b)
}

/// A joiner and the host's side of it, connected.
fn pair(a: &str, control: &mut TcpStream, code: Code) -> (TcpStream, TcpStream) {
    let addr = a.to_string();
    let joiner = std::thread::spawn(move || dial(&addr, Request::Join(code), true));
    let Some(Answer::Peer(token)) = answer(control) else { panic!("no joiner") };
    let (h, ready) = dial(a, Request::Take(token), true).unwrap();
    assert_eq!(ready, Answer::Ready);
    let (j, ready) = joiner.join().unwrap().unwrap();
    assert_eq!(ready, Answer::Ready);
    for s in [&h, &j] {
        s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    }
    (j, h)
}

fn expect(s: &mut TcpStream, want: &[u8]) {
    let mut b = vec![0u8; want.len()];
    s.read_exact(&mut b).unwrap();
    assert!(b == want);
}

/// Whether the relay has closed `s` (after what it still had to say).
fn closed(s: &mut TcpStream) -> bool {
    // macOS refuses (EINVAL) on a connection that the relay has reset. Then it must be closed now, without a wait.
    if s.set_read_timeout(Some(Duration::from_secs(8))).is_err() {
        s.set_nonblocking(true).unwrap();
    }
    let mut b = [0u8; 256];
    loop {
        match s.read(&mut b) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e) => return !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
        }
    }
}

#[test]
fn bytes_pass_both_ways_and_an_end_is_passed_on() {
    let (r, a) = start(open());
    let (mut control, code) = host(&a);
    let (mut j, mut h) = pair(&a, &mut control, code);
    let (mut j2, mut h2) = pair(&a, &mut control, code);
    let big: Vec<u8> = (0..300_000u32).map(|i| ((i * 7) >> 3) as u8).collect();
    j.write_all(b"from j").unwrap();
    j2.write_all(b"from 2").unwrap();
    expect(&mut h, b"from j");
    expect(&mut h2, b"from 2");
    let sent = big.clone();
    let writer = std::thread::spawn(move || {
        h.write_all(&sent).unwrap();
        h.shutdown(Shutdown::Write).unwrap();
        h
    });
    expect(&mut j, &big);
    assert!(closed(&mut j), "everything came before the end");
    let _h = writer.join().unwrap();
    assert_eq!(r.stats().bytes, 12 + big.len() as u64);
    assert_eq!((r.stats().rooms, r.stats().joined), (1, 2));
    drop((j, _h, j2, h2, control));
    wait_for("everything to end", || r.stats().connections == 0);
    assert_eq!((r.stats().rooms, r.stats().joined), (0, 0));
}

#[test]
fn a_room_ends_with_its_host_and_its_games_go_on() {
    let (r, a) = start(open());
    let (mut control, code) = host(&a);
    control.write_all(&[PING]).unwrap();
    assert_eq!(answer(&mut control), Some(Answer::Pong));
    let (mut j, mut h) = pair(&a, &mut control, code);
    drop(control);
    wait_for("the room to close", || r.stats().rooms == 0);
    assert_eq!(dial(&a, Request::Join(code), true).unwrap_err(), Why::NoRoom);
    j.write_all(b"still").unwrap();
    expect(&mut h, b"still");
}

#[test]
fn a_room_is_full_and_has_a_place_again() {
    let (r, a) = start(open());
    let (mut control, code) = host(&a);
    let mut pairs: Vec<_> = (0..3).map(|_| pair(&a, &mut control, code)).collect();
    assert_eq!(dial(&a, Request::Join(code), true).unwrap_err(), Why::RoomFull);
    pairs.pop();
    wait_for("the place", || r.stats().joined == 2);
    // The counter falls just before the place is free.
    std::thread::sleep(Duration::from_millis(50));
    pair(&a, &mut control, code);
}

#[test]
fn the_server_is_full() {
    let (_r, a) = start(Limits { rooms: 1, ..open() });
    let (_control, _) = host(&a);
    assert_eq!(dial(&a, Request::Host, true).unwrap_err(), Why::ServerFull);
}

#[test]
fn a_spent_day_opens_nothing_and_ends_nothing() {
    let (_r, a) = start(Limits { day_bytes: 10, ..open() });
    let (mut control, code) = host(&a);
    let (mut j, mut h) = pair(&a, &mut control, code);
    j.write_all(&[7; 10]).unwrap();
    expect(&mut h, &[7; 10]);
    wait_for("the count", || _r.stats().bytes == 10);
    assert_eq!(dial(&a, Request::Host, true).unwrap_err(), Why::ServerFull);
    assert_eq!(dial(&a, Request::Join(code), true).unwrap_err(), Why::ServerFull);
    j.write_all(b"more").unwrap();
    expect(&mut h, b"more");
}

#[test]
fn an_address_has_so_many_rooms_connections_and_wrong_codes() {
    let (_r, a) = start(Limits { address_rooms: 1, address_failures: 3, ..Limits::default() });
    let (mut control, code) = host(&a);
    assert_eq!(dial(&a, Request::Host, true).unwrap_err(), Why::TooMany);
    pair(&a, &mut control, code);
    for _ in 0..2 {
        let wrong = Code::from_random([1; 8]);
        assert_eq!(dial(&a, Request::Join(wrong), true).unwrap_err(), Why::NoRoom);
    }
    // A token is a code too.
    assert_eq!(dial(&a, Request::Take([5; 16]), true).unwrap_err(), Why::NoRoom);
    assert_eq!(dial(&a, Request::Join(code), true).unwrap_err(), Why::TooMany, "now not even the right one");

    let (r, a) = start(Limits { address_connections: 2, ..Limits::default() });
    let idle: Vec<_> = (0..2).map(|_| TcpStream::connect(&a).unwrap()).collect();
    wait_for("both", || r.stats().connections == 2);
    // The answer, or a reset that has overtaken it.
    assert!(matches!(dial(&a, Request::Host, true), Err(Why::TooMany | Why::Silent)));
    drop(idle);
    wait_for("both to leave", || r.stats().connections == 0);
    host(&a);
}

#[test]
fn silence_ends_everything() {
    let limits = Limits { handshake: SHORT, idle: SHORT, take: SHORT, ..open() };
    let (r, a) = start(limits);
    // Never a request; half of one, and one byte at a time.
    let mut quiet = TcpStream::connect(&a).unwrap();
    let mut half = TcpStream::connect(&a).unwrap();
    half.write_all(&Request::Host.encode()[..9]).unwrap();
    let mut slow = TcpStream::connect(&a).unwrap();
    let t0 = Instant::now();
    for b in Request::Host.encode() {
        if slow.write_all(&[b]).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(closed(&mut quiet) && closed(&mut half) && closed(&mut slow));
    assert!(t0.elapsed() < Duration::from_secs(4));
    // A host that does not ping.
    let (mut control, _) = host(&a);
    assert!(closed(&mut control));
    // A host that does not take its joiner.
    let (control, code) = host(&a);
    assert_eq!(dial(&a, Request::Join(code), true).unwrap_err(), Why::NoRoom);
    drop(control);
    // A joiner that is there and says nothing, while the host talks: gone all the same.
    let (mut control, code) = host(&a);
    let (_j, mut h) = pair(&a, &mut control, code);
    let t0 = Instant::now();
    while h.write_all(b"x").is_ok() {
        assert!(t0.elapsed() < Duration::from_secs(5), "the silent joiner stays");
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(control);
    wait_for("everything to end", || r.stats().connections == 0);
}

#[test]
fn a_host_that_floods_its_line_loses_the_room() {
    let (r, a) = start(open());
    let (mut control, _) = host(&a);
    let _ = control.write_all(&[PING; 100]);
    assert!(closed(&mut control));
    let (mut control, _) = host(&a);
    control.write_all(b"GET").unwrap();
    assert!(closed(&mut control));
    wait_for("the rooms to close", || r.stats().rooms == 0);
}

#[test]
fn a_peer_that_does_not_read_holds_up_only_itself() {
    let (r, a) = start(Limits { write: SHORT, rate: 1 << 30, burst: 1 << 30, ..open() });
    let (mut control, code) = host(&a);
    let (stuck, mut to_stuck) = pair(&a, &mut control, code);
    let (mut j, mut h) = pair(&a, &mut control, code);
    let flood = std::thread::spawn(move || {
        // Ends when the relay gives up on the reader.
        while to_stuck.write_all(&[0; 1 << 16]).is_ok() {}
    });
    for i in 0..200u8 {
        let t0 = Instant::now();
        j.write_all(&[i]).unwrap();
        expect(&mut h, &[i]);
        assert!(t0.elapsed() < Duration::from_secs(1));
    }
    let t0 = Instant::now();
    flood.join().unwrap();
    assert!(t0.elapsed() < Duration::from_secs(8), "ended by the write time, not by the silence of the other side");
    wait_for("the stuck pair to end", || r.stats().joined == 1);
    drop(stuck);
}

#[test]
fn the_rate_is_held() {
    let (_r, a) = start(Limits { rate: 100_000, burst: 50_000, ..open() });
    let (mut control, code) = host(&a);
    let (mut j, mut h) = pair(&a, &mut control, code);
    let t0 = Instant::now();
    let w = std::thread::spawn(move || h.write_all(&[1; 150_000]).map(|()| h));
    expect(&mut j, &[1; 150_000]);
    let took = t0.elapsed();
    assert!(took >= Duration::from_millis(800), "{took:?} for a second's worth over the burst");
    let _h = w.join().unwrap().unwrap();
}

/// Bytes that are nobody's request, in every way: the server answers none of them and works as before.
#[test]
fn random_bytes_do_no_harm() {
    // The changes to a request can undo each other: some of these are real joiners.
    let (r, a) = start(Limits { handshake: SHORT, take: SHORT, ..open() });
    // A small generator with a fixed seed: the same bytes on every run.
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let (mut control, code) = host(&a);
    let (mut j, mut h) = pair(&a, &mut control, code);
    for i in 0..600 {
        let mut b: Vec<u8> = (0..next() % 64).map(|_| next() as u8).collect();
        // Half of them begin as a request, with some of its bytes changed.
        if i % 2 == 0 {
            let good = [Request::Host, Request::Join(code), Request::Take([next() as u8; 16])][i / 2 % 3].encode();
            b.splice(..0, good);
            for _ in 0..1 + next() % 3 {
                let at = next() as usize % REQUEST;
                b[at] ^= 1 << (next() % 8);
            }
        }
        let mut s = TcpStream::connect(&a).unwrap();
        let _ = s.write_all(&b);
        if i % 3 == 0 {
            let _ = s.shutdown(Shutdown::Write);
        }
        if i % 50 == 0 {
            j.write_all(&[i as u8]).unwrap();
            expect(&mut h, &[i as u8]);
        }
    }
    // On the lines that are open too.
    let (mut second, _) = host(&a);
    let _ = second.write_all(&(0..500).map(|_| next() as u8).collect::<Vec<_>>());
    assert!(closed(&mut second));
    drop((j, h, control));
    wait_for("all of it to end", || r.stats().connections == 0);
    assert_eq!((r.stats().rooms, r.stats().joined), (0, 0));
    let (mut control, code) = host(&a);
    pair(&a, &mut control, code);
}

#[test]
fn codes_differ() {
    let (_r, a) = start(open());
    let rooms: Vec<_> = (0..50).map(|_| host(&a)).collect();
    let mut codes: Vec<String> = rooms.iter().map(|(_, c)| c.to_string()).collect();
    codes.sort();
    codes.dedup();
    assert_eq!(codes.len(), 50);
}
