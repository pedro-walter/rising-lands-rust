//! Opens a TCP port on the home router with UPnP (IGD), so a hosted game can be reached from
//! the internet without VPNs or manual port forwarding. Best effort: many routers have UPnP off,
//! and some connections (CGNAT) have no public address at all.

use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    time::Duration,
};

pub struct Mapping {
    pub external_ip: Option<String>,
    pub port: u16,
    host: String,
    control_path: String,
    service: String,
}

fn http(host: &str, req: &str) -> Option<String> {
    let addr = host.to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(4))).ok()?;
    s.write_all(req.as_bytes()).ok()?;
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    Some(String::from_utf8_lossy(&out).into_owned())
}

fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let a = s.find(open)? + open.len();
    let b = s[a..].find(close)? + a;
    Some(&s[a..b])
}

fn soap(m: &Mapping, action: &str, args: &str) -> Option<String> {
    let body = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{svc}\">{args}</u:{action}></s:Body></s:Envelope>",
        svc = m.service
    );
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: \"{svc}#{action}\"\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}",
        path = m.control_path,
        host = m.host,
        svc = m.service,
        len = body.len()
    );
    let r = http(&m.host, &req)?;
    r.starts_with("HTTP/1.1 200").then_some(r)
}

/// Finds the router and maps `port` (TCP) to `local_ip:port`.
pub fn map_port(port: u16, local_ip: IpAddr) -> Option<Mapping> {
    // The SSDP multicast group.
    map_port_via(SocketAddr::new(Ipv4Addr::new(239, 255, 255, 250).into(), 1900), port, local_ip)
}

/// [`map_port`], sending the router search to `ssdp`.
fn map_port_via(ssdp: SocketAddr, port: u16, local_ip: IpAddr) -> Option<Mapping> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.set_read_timeout(Some(Duration::from_millis(800))).ok()?;
    let search = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\n\r\n";
    let mut location = None;
    for _ in 0..3 {
        let _ = sock.send_to(search.as_bytes(), ssdp);
        let mut buf = [0u8; 2048];
        while let Ok((n, _)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            if let Some(l) = ssdp_location(&text) {
                location = Some(l);
                break;
            }
        }
        if location.is_some() {
            break;
        }
    }
    map_location(&location?, port, local_ip)
}

/// The `LOCATION` header of an SSDP reply.
fn ssdp_location(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| {
            l.strip_prefix("LOCATION:").or_else(|| l.strip_prefix("Location:")).or_else(|| l.strip_prefix("location:"))
        })
        .map(|l| l.trim().to_string())
}

/// Reads the device description at `location` and maps `port` through its connection service.
fn map_location(location: &str, port: u16, local_ip: IpAddr) -> Option<Mapping> {
    let rest = location.strip_prefix("http://")?;
    let (host, path) = rest.split_once('/').map_or((rest, "/".to_string()), |(h, p)| (h, format!("/{p}")));
    let desc = http(host, &format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"))?;
    // Prefer WANIPConnection, fall back to WANPPPConnection.
    let service = [
        "urn:schemas-upnp-org:service:WANIPConnection:1",
        "urn:schemas-upnp-org:service:WANIPConnection:2",
        "urn:schemas-upnp-org:service:WANPPPConnection:1",
    ]
    .into_iter()
    .find(|s| desc.contains(s))?;
    let after = &desc[desc.find(service)?..];
    let control = between(after, "<controlURL>", "</controlURL>")?;
    let control_path = if control.starts_with('/') { control.to_string() } else { format!("/{control}") };
    let mut m = Mapping { external_ip: None, port, host: host.to_string(), control_path, service: service.to_string() };
    let args = format!(
        "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>TCP</NewProtocol><NewInternalPort>{port}</NewInternalPort><NewInternalClient>{local_ip}</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>Rising Lands</NewPortMappingDescription><NewLeaseDuration>0</NewLeaseDuration>"
    );
    soap(&m, "AddPortMapping", &args)?;
    m.external_ip = soap(&m, "GetExternalIPAddress", "")
        .and_then(|r| between(&r, "<NewExternalIPAddress>", "</NewExternalIPAddress>").map(str::to_string));
    Some(m)
}

pub fn unmap(m: &Mapping) {
    let args = format!(
        "<NewRemoteHost></NewRemoteHost><NewExternalPort>{}</NewExternalPort><NewProtocol>TCP</NewProtocol>",
        m.port
    );
    let _ = soap(m, "DeletePortMapping", &args);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Serves one canned HTTP response per connection and reports the requests it saw.
    fn fake_router(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = l.local_addr().unwrap().to_string();
        let h = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for resp in responses {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap();
                seen.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                s.write_all(resp.as_bytes()).unwrap();
            }
            seen
        });
        (host, h)
    }

    fn mapping(host: &str) -> Mapping {
        Mapping {
            external_ip: None,
            port: 47624,
            host: host.into(),
            control_path: "/ctl".into(),
            service: "urn:test:1".into(),
        }
    }

    #[test]
    fn between_extracts_the_first_delimited_slice() {
        assert_eq!(between("<a>x</a><a>y</a>", "<a>", "</a>"), Some("x"));
        assert_eq!(between("no tags", "<a>", "</a>"), None);
        assert_eq!(between("<a>open", "<a>", "</a>"), None);
        assert_eq!(between("<a></a>", "<a>", "</a>"), Some(""));
    }

    #[test]
    fn soap_posts_the_action_and_accepts_only_200() {
        let (host, h) = fake_router(vec![
            "HTTP/1.1 200 OK\r\n\r\n<NewExternalIPAddress>1.2.3.4</NewExternalIPAddress>".into(),
            "HTTP/1.1 500 Error\r\n\r\n".into(),
        ]);
        let m = mapping(&host);
        let ok = soap(&m, "GetExternalIPAddress", "<x/>").unwrap();
        assert_eq!(between(&ok, "<NewExternalIPAddress>", "</NewExternalIPAddress>"), Some("1.2.3.4"));
        assert!(soap(&m, "AddPortMapping", "").is_none());
        let seen = h.join().unwrap();
        assert!(seen[0].starts_with("POST /ctl HTTP/1.1"));
        assert!(seen[0].contains("SOAPAction: \"urn:test:1#GetExternalIPAddress\""));
        assert!(seen[0].contains("<u:GetExternalIPAddress xmlns:u=\"urn:test:1\"><x/></u:GetExternalIPAddress>"));
    }

    #[test]
    fn unmap_sends_a_delete_request_and_survives_failures() {
        let (host, h) = fake_router(vec!["HTTP/1.1 200 OK\r\n\r\n".into()]);
        unmap(&mapping(&host));
        let seen = h.join().unwrap();
        assert!(seen[0].contains("DeletePortMapping"));
        assert!(seen[0].contains("<NewExternalPort>47624</NewExternalPort><NewProtocol>TCP</NewProtocol>"));
        // Nothing listening: no panic, no hang.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = dead.local_addr().unwrap().to_string();
        drop(dead);
        unmap(&mapping(&host));
    }

    #[test]
    fn http_reports_unreachable_hosts_as_none() {
        assert!(http("not a host", "GET / HTTP/1.1\r\n\r\n").is_none());
    }

    const IP_SERVICE: &str = "urn:schemas-upnp-org:service:WANIPConnection:1";

    fn description(service: &str, control: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\n\r\n<root><service><serviceType>{service}</serviceType><controlURL>{control}</controlURL></service></root>"
        )
    }

    const OK: &str = "HTTP/1.1 200 OK\r\n\r\n";
    const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));

    #[test]
    fn ssdp_location_accepts_the_usual_spellings() {
        for name in ["LOCATION", "Location", "location"] {
            let text = format!("HTTP/1.1 200 OK\r\nST: x\r\n{name}: http://192.168.1.1:5000/d.xml \r\n\r\n");
            assert_eq!(ssdp_location(&text).as_deref(), Some("http://192.168.1.1:5000/d.xml"), "{name}");
        }
        assert_eq!(ssdp_location("HTTP/1.1 200 OK\r\nST: x\r\n\r\n"), None);
    }

    #[test]
    fn map_location_adds_the_mapping_and_reads_the_external_ip() {
        let (host, h) = fake_router(vec![
            description(IP_SERVICE, "ctl/ip"),
            OK.into(),
            format!("{OK}<NewExternalIPAddress>8.8.4.4</NewExternalIPAddress>"),
        ]);
        let m = map_location(&format!("http://{host}/desc.xml"), 47624, LOCAL).unwrap();
        assert_eq!((m.external_ip.as_deref(), m.port), (Some("8.8.4.4"), 47624));
        assert_eq!((m.control_path.as_str(), m.service.as_str()), ("/ctl/ip", IP_SERVICE));
        let seen = h.join().unwrap();
        assert!(seen[0].starts_with("GET /desc.xml HTTP/1.1"));
        assert!(seen[1].starts_with("POST /ctl/ip HTTP/1.1"));
        assert!(seen[1].contains("AddPortMapping"));
        assert!(seen[1].contains("<NewInternalClient>192.168.1.20</NewInternalClient>"));
        assert!(seen[1].contains("<NewExternalPort>47624</NewExternalPort>"));
        assert!(seen[2].contains("GetExternalIPAddress"));
    }

    #[test]
    fn map_location_works_without_an_external_ip_and_with_a_path_less_url() {
        let (host, h) = fake_router(vec![
            description("urn:schemas-upnp-org:service:WANPPPConnection:1", "/ppp"),
            OK.into(),
            "HTTP/1.1 500 Error\r\n\r\n".into(),
        ]);
        let m = map_location(&format!("http://{host}"), 1000, LOCAL).unwrap();
        assert_eq!(m.external_ip, None);
        assert_eq!(m.service, "urn:schemas-upnp-org:service:WANPPPConnection:1");
        assert!(h.join().unwrap()[0].starts_with("GET / HTTP/1.1"));
    }

    #[test]
    fn map_location_gives_up_on_bad_answers() {
        // Not an http URL.
        assert!(map_location("ftp://x/d.xml", 1, LOCAL).is_none());
        // No supported service.
        let (host, h) = fake_router(vec![description("urn:other:1", "/c")]);
        assert!(map_location(&format!("http://{host}/d"), 1, LOCAL).is_none());
        h.join().unwrap();
        // A service without a control URL.
        let (host, h) = fake_router(vec![format!("{OK}<serviceType>{IP_SERVICE}</serviceType>")]);
        assert!(map_location(&format!("http://{host}/d"), 1, LOCAL).is_none());
        h.join().unwrap();
        // The router refuses the mapping.
        let (host, h) = fake_router(vec![description(IP_SERVICE, "/c"), "HTTP/1.1 500 Error\r\n\r\n".into()]);
        assert!(map_location(&format!("http://{host}/d"), 1, LOCAL).is_none());
        h.join().unwrap();
        // Nothing to talk to.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = dead.local_addr().unwrap().to_string();
        drop(dead);
        assert!(map_location(&format!("http://{host}/d"), 1, LOCAL).is_none());
    }

    /// A stand-in for the routers answering the search: ignores the first `deaf` searches, then
    /// sends `replies`. Returns what it received.
    fn fake_ssdp(deaf: usize, replies: Vec<String>) -> (SocketAddr, std::thread::JoinHandle<Vec<String>>) {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let addr = sock.local_addr().unwrap();
        let h = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let mut buf = [0u8; 2048];
            while seen.len() <= deaf {
                let (n, from) = sock.recv_from(&mut buf).unwrap();
                seen.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                if seen.len() > deaf {
                    for r in &replies {
                        sock.send_to(r.as_bytes(), from).unwrap();
                    }
                }
            }
            seen
        });
        (addr, h)
    }

    #[test]
    fn the_search_is_repeated_and_the_first_location_is_used() {
        let (host, router) = fake_router(vec![description(IP_SERVICE, "/c"), OK.into(), OK.into()]);
        let (ssdp, search) = fake_ssdp(
            1,
            vec![
                "HTTP/1.1 200 OK\r\nST: something\r\n\r\n".into(),
                format!("HTTP/1.1 200 OK\r\nLOCATION: http://{host}/d.xml\r\n\r\n"),
                "HTTP/1.1 200 OK\r\nLOCATION: http://127.0.0.1:1/other\r\n\r\n".into(),
            ],
        );
        let m = map_port_via(ssdp, 47624, LOCAL).expect("mapped");
        assert_eq!(m.port, 47624);
        let seen = search.join().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].starts_with("M-SEARCH * HTTP/1.1\r\n") && seen[0].contains("InternetGatewayDevice:1"));
        assert!(router.join().unwrap()[0].starts_with("GET /d.xml"));
    }

    #[test]
    fn no_router_answering_means_no_mapping() {
        let (ssdp, search) = fake_ssdp(2, Vec::new());
        assert!(map_port_via(ssdp, 47624, LOCAL).is_none());
        assert_eq!(search.join().unwrap().len(), 3, "three searches");
    }
}
