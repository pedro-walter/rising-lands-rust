//! The game's sessions (`rl_net::net`) through a relay on loopback. The joiner looks for sessions on a
//! port of its own, so that nothing but the relay can lead it to the host.

use rl_net::net::{Event, Identity, Net, REFUSED, SessionInfo};
use rl_net::relay::Why;
use rl_relay::{Limits, Relay, Stats};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::time::{Duration, Instant};

fn relay(limits: Limits) -> Relay {
    Relay::start(TcpListener::bind("127.0.0.1:0").unwrap(), limits).unwrap()
}

fn net(relay: &str) -> Net {
    let port = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let n = Net::loopback_on(port);
    n.set_relay(Some(relay.into()));
    n
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn hosted(relay: &str) -> (Net, String) {
    let h = net(relay);
    h.host(SessionInfo { name: "far".into(), max_players: 4, app_guid: [9; 16], ..Default::default() }).unwrap();
    wait_for("the code", || h.relay_code().is_some());
    let code = h.relay_code().unwrap();
    (h, code)
}

/// Types the code and joins what is listed.
fn joined(relay: &str, code: &str) -> Net {
    let j = net(relay);
    j.start_discovery();
    j.add_host(code);
    wait_for("the session", || !j.sessions().is_empty());
    let s = j.sessions().remove(0);
    assert_eq!((s.name.as_str(), s.app_guid, s.addr), ("far", [9; 16], None));
    j.join(&s).unwrap();
    j
}

fn event(n: &Net, what: &str, mut is: impl FnMut(&Event) -> bool) {
    let t0 = Instant::now();
    loop {
        if n.rx.recv_timeout(Duration::from_millis(100)).is_ok_and(|e| is(&e)) {
            return;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "no {what}");
    }
}

fn data(want: &'static [u8]) -> impl FnMut(&Event) -> bool {
    move |e| matches!(e, Event::Data { data, .. } if data == want)
}

#[test]
fn three_join_by_code_and_play() {
    let r = relay(Limits::default());
    let a = r.address().to_string();
    let (h, code) = hosted(&a);
    let alice = h.create_player("alice").unwrap();
    // As typed: small letters, no hyphen.
    let b = joined(&a, &code.to_lowercase().replace('-', ""));
    let bob = b.create_player("bob").unwrap();
    assert!(b.players().iter().any(|p| p.0 == alice && p.1 == "alice"));
    let c = joined(&a, &code);
    let carl = c.create_player("carl").unwrap();
    event(&b, "carl", |e| matches!(e, Event::PlayerAdd { id, .. } if *id == carl));
    // One to all, one to another through the host, and the sync channel.
    b.send(bob, 0, b"to all");
    event(&h, "message", data(b"to all"));
    event(&c, "message", data(b"to all"));
    c.send(carl, bob, b"to bob");
    event(&b, "message", data(b"to bob"));
    b.send_sync(b"hash");
    event(&h, "sync frame", |e| matches!(e, Event::Sync { from, data } if *from != 0 && data == b"hash"));
    h.send_sync(&[5; 1 << 20]);
    event(&b, "snapshot", |e| matches!(e, Event::Sync { from: 0, data } if data.len() == 1 << 20));
    // One leaves, the others play on.
    c.close();
    event(&h, "carl leaving", |e| matches!(e, Event::PlayerDel { id } if *id == carl));
    event(&b, "carl leaving", |e| matches!(e, Event::PlayerDel { id } if *id == carl));
    h.send(alice, bob, b"on");
    event(&b, "message", data(b"on"));
    // The host leaves: the session is over, and so is the room.
    h.close();
    event(&b, "end of the session", |e| matches!(e, Event::SessionLost));
    assert_eq!(h.relay_code(), None);
    b.close();
    wait_for("the relay to be empty", || Stats { bytes: 0, addresses: 0, ..r.stats() } == Stats::default());
}

/// Two copies that differ do not play over a relay either; the session stays in the list.
#[test]
fn a_host_refuses_over_the_relay_too() {
    let r = relay(Limits::default());
    let a = r.address().to_string();
    let (h, code) = hosted(&a);
    let j = net(&a);
    j.set_identity(Identity { build: "other".into(), ..Default::default() });
    j.start_discovery();
    j.add_host(&code);
    wait_for("the session", || !j.sessions().is_empty());
    let s = j.sessions().remove(0);
    for _ in 0..2 {
        let e = j.join(&s).unwrap_err();
        assert!(e.starts_with(REFUSED) && e.contains("another build"), "{e}");
        // Asked for again: the connection that was refused is gone.
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(j.sessions().len(), 1);
    }
    assert!(h.players().is_empty());
}

#[test]
fn trouble_is_told_once() {
    let r = relay(Limits::default());
    let a = r.address().to_string();
    let j = net(&a);
    j.start_discovery();
    j.add_host("ZZZZ-ZZZZ");
    let mut why = None;
    wait_for("the answer", || {
        why = j.relay_trouble();
        why.is_some()
    });
    assert_eq!((why, j.relay_trouble()), (Some(Why::NoRoom), None));
    assert!(j.sessions().is_empty());

    // Nobody listens there any more: a host without a code still hosts.
    let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let h = net(&gone);
    h.host(SessionInfo { name: "near".into(), ..Default::default() }).unwrap();
    wait_for("the answer", || h.relay_trouble() == Some(Why::Silent));
    assert!(h.hosting() && h.relay_code().is_none());
    h.create_player("alice").unwrap();
}

/// Without a relay, a code is an address like any other, and hosting asks nobody.
#[test]
fn nothing_changes_without_a_relay() {
    let n = net(" ");
    assert!(!n.has_relay() && !n.is_code("K7QF-2MXR"));
    n.host(SessionInfo::default()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((n.relay_code(), n.relay_trouble()), (None, None));
    let r = net("127.0.0.1:1");
    assert!(r.is_code("K7QF-2MXR") && !r.is_code("10.0.0.7") && !r.is_code("example.org"));
}

/// The game stops asking for sessions: the joiner's line is given up, and comes back when it asks again.
#[test]
fn a_joiner_that_left_the_list_holds_no_line() {
    let r = relay(Limits::default());
    let a = r.address().to_string();
    let (_h, code) = hosted(&a);
    let j = net(&a);
    j.start_discovery();
    j.add_host(&code);
    wait_for("the line", || r.stats().joined == 1);
    let t0 = Instant::now();
    while r.stats().joined == 1 {
        assert!(t0.elapsed() < Duration::from_secs(20), "the line stays open");
        std::thread::sleep(Duration::from_millis(100));
    }
    j.start_discovery();
    wait_for("the line again", || r.stats().joined == 1);
}

/// The game joins what its list still shows although the line is gone: over a new one, or, when the host is
/// gone too, not at all and with the reason.
#[test]
fn a_listed_session_is_joined_over_a_new_line() {
    let r = relay(Limits::default());
    let a = r.address().to_string();
    let (h, code) = hosted(&a);
    let j = net(&a);
    j.start_discovery();
    j.add_host(&code);
    wait_for("the session", || !j.sessions().is_empty());
    let s = j.sessions().remove(0);
    // Nobody asks for sessions: the line is given up.
    std::thread::sleep(Duration::from_secs(9));
    wait_for("the end of the line", || r.stats().joined == 0);
    j.join(&s).unwrap();
    j.create_player("bob").unwrap();
    j.close();
    j.add_host(&code);
    h.close();
    assert!(j.join(&s).is_err());
    wait_for("the reason", || j.relay_trouble() == Some(Why::NoRoom));
}

/// Nobody says anything in a lobby for longer than the relay allows: the game's keep-alives do.
#[test]
fn a_quiet_session_stays() {
    let r = relay(Limits { idle: Duration::from_secs(7), ..Limits::default() });
    let a = r.address().to_string();
    let (h, code) = hosted(&a);
    let alice = h.create_player("alice").unwrap();
    let b = joined(&a, &code);
    let bob = b.create_player("bob").unwrap();
    std::thread::sleep(Duration::from_secs(9));
    b.send(bob, 0, b"still here");
    event(&h, "message", data(b"still here"));
    h.send(alice, 0, b"me too");
    event(&b, "message", data(b"me too"));
}
