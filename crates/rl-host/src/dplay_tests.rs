//! [`Network`] over [`Net`] (on loopback only, so nothing leaves the machine) and what a network
//! that says little answers.

use super::*;
use std::net::UdpSocket;

struct Silent;

impl Network for Silent {
    fn sessions(&self) -> Vec<SessionInfo> {
        vec![SessionInfo { guid: [3; 16], name: "s".into(), ..Default::default() }]
    }
    fn players(&self) -> Vec<(u32, String, bool)> {
        Vec::new()
    }
}

#[test]
fn a_network_that_does_nothing_more_answers_as_with_no_session() {
    let n = Silent;
    n.start_discovery();
    n.add_host("h");
    n.destroy_player(1);
    n.send(1, 2, b"x");
    n.send_sync(b"x");
    n.close();
    assert_eq!(n.session_by_guid(&[3; 16]).map(|s| s.name), Some("s".into()));
    assert!(n.session_by_guid(&[4; 16]).is_none());
    let s = n.session();
    assert_eq!((s.name.as_str(), s.guid, s.players.len()), ("", [0; 16], 0));
    assert_eq!(n.discovery_wait(), Duration::ZERO);
    assert!(n.host(SessionInfo::default()).is_err() && n.join(&SessionInfo::default()).is_err());
    assert!(n.create_player("x").is_err());
    assert!(n.next_event().is_none() && !n.hosting());
    assert_eq!((n.local_address(), n.public_address()), (None, None));
}

fn wait(mut done: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !done() {
        assert!(t0.elapsed() < Duration::from_secs(10), "timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_real_network_is_reached_through_the_trait() {
    let port = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (host, peer): (Box<dyn Network>, Box<dyn Network>) =
        (Box::new(Net::loopback_on(port)), Box::new(Net::loopback_on(port)));
    host.host(SessionInfo { name: "g".into(), max_players: 2, ..Default::default() }).unwrap();
    assert!(host.hosting() && !peer.hosting());
    assert_eq!(host.local_address().as_deref(), Some("127.0.0.1"));
    assert_eq!(host.public_address(), None);
    assert_eq!(host.discovery_wait(), DISCOVERY_WAIT);
    let ann = host.create_player("ann").unwrap();
    assert_eq!(host.players(), [(ann, "ann".to_string(), true)]);
    assert_eq!(host.session().name, "g");

    peer.add_host("127.0.0.1");
    peer.start_discovery();
    wait(|| !peer.sessions().is_empty());
    let found = peer.sessions().remove(0);
    assert_eq!(peer.session_by_guid(&found.guid).map(|s| s.name), Some("g".into()));
    peer.join(&found).unwrap();
    let bob = peer.create_player("bob").unwrap();
    wait(|| host.players().len() == 2);
    wait(|| matches!(host.next_event(), Some(Event::PlayerAdd { id, .. }) if id == bob));
    peer.send(bob, 0, b"hi");
    wait(|| matches!(host.next_event(), Some(Event::Data { ref data, .. }) if data == b"hi"));
    peer.send_sync(b"sync");
    wait(|| matches!(host.next_event(), Some(Event::Sync { ref data, .. }) if data == b"sync"));
    peer.send_chat(b"ol\xe1");
    wait(|| matches!(host.next_event(), Some(Event::Chat { from, ref text }) if from == bob && text == b"ol\xe1"));
    peer.destroy_player(bob);
    wait(|| host.players().len() == 1);
    peer.close();
    host.close();
    assert!(!host.hosting());
}
