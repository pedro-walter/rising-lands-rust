//! What a copy of the game and the relay server (`crates/rl-relay`) say to each other (P6-50).
//!
//! Every message has a fixed size: [`REQUEST`] bytes to the relay, once per connection, and
//! [`ANSWER`] bytes from it. After `Ready` on a joiner's or a host's second connection the relay only
//! copies bytes between the two. A host's first connection stays: the host sends a [`PING`] byte now
//! and then, the relay answers `Pong`, and `Peer` when a joiner has come.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// The relay's TCP port, when its address names none.
pub const PORT: u16 = 47625;
/// The version of these messages, a request's fourth byte.
pub const VERSION: u8 = 1;
const MAGIC: [u8; 3] = *b"RLR";

pub const REQUEST: usize = 21;
pub const ANSWER: usize = 17;
/// The only byte a host sends on its first connection after the request.
pub const PING: u8 = 1;

/// The letters of a code: no I, L, O and U, which are read as something else.
pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A room's code: 8 letters of [`ALPHABET`], 40 bits.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Code([u8; 8]);

/// Not in a log by accident.
impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Code(..)")
    }
}

/// As it is shown: `K7QF-2MXR`.
impl std::fmt::Display for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for (i, &b) in self.0.iter().enumerate() {
            write!(f, "{}{}", if i == 4 { "-" } else { "" }, b as char)?;
        }
        Ok(())
    }
}

impl Code {
    /// The code of 8 random bytes (5 bits of each).
    pub fn from_random(r: [u8; 8]) -> Code {
        Code(r.map(|b| ALPHABET[b as usize % 32]))
    }

    /// What a player typed: small letters, with or without the hyphen, O for 0 and I or L for 1. `None`: not
    /// the shape of a code (an address, say).
    pub fn parse(text: &str) -> Option<Code> {
        let text = text.trim();
        let plain = match text.split_once('-') {
            Some((a, b)) if a.len() == 4 && b.len() == 4 => format!("{a}{b}"),
            Some(_) => return None,
            None => text.to_string(),
        };
        let mut code = [0u8; 8];
        if plain.len() != code.len() {
            return None;
        }
        for (to, from) in code.iter_mut().zip(plain.bytes()) {
            *to = match from.to_ascii_uppercase() {
                b'O' => b'0',
                b'I' | b'L' => b'1',
                c if ALPHABET.contains(&c) => c,
                _ => return None,
            };
        }
        Some(Code(code))
    }
}

/// What a connection to the relay is for: its first and only request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Open a room.
    Host,
    /// Join the room of this code.
    Join(Code),
    /// The host's side for the joiner this token was sent for.
    Take([u8; 16]),
}

/// Why the relay does not do what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// No room has this code (or the host did not take the joiner).
    NoRoom,
    RoomFull,
    ServerFull,
    /// Too many wrong codes or connections from this address: later.
    TooMany,
    /// The relay speaks another version.
    Version,
    /// Not the relay's word: it cannot be reached, or does not answer as one.
    Silent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The room is open.
    Room(Code),
    /// A joiner waits: connect again and take it.
    Peer([u8; 16]),
    Pong,
    /// From here the connection is the other player's.
    Ready,
    No(Why),
}

impl Request {
    pub fn encode(&self) -> [u8; REQUEST] {
        let mut b = [0u8; REQUEST];
        b[..3].copy_from_slice(&MAGIC);
        b[3] = VERSION;
        match self {
            Request::Host => b[4] = 1,
            Request::Join(c) => {
                b[4] = 2;
                b[5..13].copy_from_slice(&c.0);
            }
            Request::Take(t) => {
                b[4] = 3;
                b[5..].copy_from_slice(t);
            }
        }
        b
    }

    /// `Err(Some(why))`: say so; `Err(None)`: not one of ours, no answer.
    pub fn decode(b: &[u8; REQUEST]) -> Result<Request, Option<Why>> {
        if b[..3] != MAGIC {
            return Err(None);
        }
        if b[3] != VERSION {
            return Err(Some(Why::Version));
        }
        let mut arg = [0u8; 16];
        arg.copy_from_slice(&b[5..]);
        match b[4] {
            1 if arg == [0; 16] => Ok(Request::Host),
            2 if arg[8..] == [0; 8] && arg[..8].iter().all(|c| ALPHABET.contains(c)) => {
                let mut c = [0u8; 8];
                c.copy_from_slice(&arg[..8]);
                Ok(Request::Join(Code(c)))
            }
            3 => Ok(Request::Take(arg)),
            _ => Err(None),
        }
    }
}

impl Answer {
    pub fn encode(&self) -> [u8; ANSWER] {
        let mut b = [0u8; ANSWER];
        b[0] = match self {
            Answer::Room(c) => {
                b[1..9].copy_from_slice(&c.0);
                1
            }
            Answer::Peer(t) => {
                b[1..].copy_from_slice(t);
                2
            }
            Answer::Pong => 3,
            Answer::Ready => 4,
            Answer::No(w) => match w {
                Why::NoRoom => 16,
                Why::RoomFull => 17,
                Why::ServerFull => 18,
                Why::TooMany => 19,
                Why::Version => 20,
                Why::Silent => 21,
            },
        };
        b
    }

    pub fn decode(b: &[u8; ANSWER]) -> Option<Answer> {
        Some(match b[0] {
            1 => {
                let mut c = [0u8; 8];
                c.copy_from_slice(&b[1..9]);
                if !c.iter().all(|x| ALPHABET.contains(x)) {
                    return None;
                }
                Answer::Room(Code(c))
            }
            2 => {
                let mut t = [0u8; 16];
                t.copy_from_slice(&b[1..]);
                Answer::Peer(t)
            }
            3 => Answer::Pong,
            4 => Answer::Ready,
            16 => Answer::No(Why::NoRoom),
            17 => Answer::No(Why::RoomFull),
            18 => Answer::No(Why::ServerFull),
            19 => Answer::No(Why::TooMany),
            20 => Answer::No(Why::Version),
            _ => return None,
        })
    }
}

/// Fills `buf` before `deadline`, however slowly the bytes come. macOS sets no timeout on a connection that the
/// peer has reset, though what came before can still be read (the relay's refusal, say): that is read without waiting.
pub fn read_by(s: &mut TcpStream, buf: &mut [u8], deadline: Instant) -> io::Result<()> {
    let mut have = 0;
    while have < buf.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let gone = s.set_read_timeout(Some(left)).is_err();
        if gone {
            s.set_nonblocking(true)?;
        }
        let read = s.read(&mut buf[have..]);
        if gone {
            let _ = s.set_nonblocking(false);
        }
        match read {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => have += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The relay's addresses: `host` or `host:port`; only this machine's with `loopback`.
fn resolve(relay: &str, loopback: bool) -> Vec<SocketAddr> {
    let relay = relay.trim();
    let found = relay.to_socket_addrs().or_else(|_| (relay, PORT).to_socket_addrs());
    found.map(|a| a.filter(|a| !loopback || a.ip().is_loopback()).collect()).unwrap_or_default()
}

/// How long to wait for a connection, and for the relay's first answer: it waits for the host
/// before it answers a joiner.
const CONNECT: Duration = Duration::from_secs(5);
const FIRST_ANSWER: Duration = Duration::from_secs(12);

/// Connects to the relay, asks, and reads its first answer. A refusal is an error.
pub fn dial(relay: &str, request: Request, loopback: bool) -> Result<(TcpStream, Answer), Why> {
    let mut s = resolve(relay, loopback)
        .iter()
        .take(4)
        .find_map(|a| TcpStream::connect_timeout(a, CONNECT).ok())
        .ok_or(Why::Silent)?;
    let _ = s.set_nodelay(true);
    s.write_all(&request.encode()).map_err(|_| Why::Silent)?;
    let mut b = [0u8; ANSWER];
    read_by(&mut s, &mut b, Instant::now() + FIRST_ANSWER).map_err(|_| Why::Silent)?;
    match Answer::decode(&b) {
        Some(Answer::No(why)) => Err(why),
        Some(a) => Ok((s, a)),
        None => Err(Why::Silent),
    }
}

/// The relay's address in the text of the player's options: the line `relay=host:port`.
pub fn address_in(options: &str) -> Option<String> {
    let value = options.lines().filter_map(|l| l.split_once('=')).rfind(|(k, _)| k.trim() == "relay")?.1.trim();
    (!value.is_empty()).then(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A relay that refuses before it has read the request resets the connection after its answer.
    #[test]
    fn an_answer_is_read_from_a_connection_that_was_reset() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut s = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let mut peer = l.accept().unwrap().0;
        s.write_all(b"request").unwrap();
        // The request has arrived; it is left unread.
        peer.peek(&mut [0]).unwrap();
        peer.write_all(b"answer").unwrap();
        drop(peer);
        std::thread::sleep(Duration::from_millis(300));
        let mut b = [0u8; 6];
        let read = read_by(&mut s, &mut b, Instant::now() + Duration::from_secs(5));
        // Windows itself throws away what was not read before a reset.
        if cfg!(windows) {
            assert_eq!(read.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
        } else {
            read.unwrap();
            assert_eq!(&b, b"answer");
        }
        assert!(read_by(&mut s, &mut b, Instant::now() + Duration::from_secs(5)).is_err());
    }

    fn code(s: &str) -> Code {
        Code::parse(s).unwrap()
    }

    #[test]
    fn codes_are_read_as_people_type_them() {
        let c = Code::from_random([7, 39, 23, 15, 2, 20, 29, 255]);
        let shown = c.to_string();
        assert_eq!((shown.len(), shown.as_bytes()[4]), (9, b'-'));
        assert_eq!(code(&shown), c);
        assert_eq!(code(&format!("  {}\n", shown.to_lowercase())), c);
        assert_eq!(code(&shown.replace('-', "")), c);
        assert_eq!(code("oOiI-lL00").to_string(), "0011-1100");
        for no in [
            "",
            "K7QF",
            "K7QF-2MX",
            "K7QF-2MXRA",
            "K7Q-F2MXR",
            "K7QF-2M-X",
            "K7QF2MXU",
            "10.0.0.7",
            "1.2.3.45",
            "abcd:123",
        ] {
            assert!(Code::parse(no).is_none(), "{no}");
        }
        assert!(Code::parse("K7QF-2MX\u{e9}").is_none() && Code::parse("\u{e9}\u{e9}\u{e9}\u{e9}").is_none());
        assert!(!format!("{c:?}").contains(&shown), "a debug print does not tell the code");
    }

    #[test]
    fn messages_round_trip() {
        for r in [Request::Host, Request::Join(code("K7QF-2MXR")), Request::Take([9; 16])] {
            assert_eq!(Request::decode(&r.encode()), Ok(r));
        }
        use Why::*;
        let no = [NoRoom, RoomFull, ServerFull, TooMany, Version].map(Answer::No);
        let yes = [Answer::Room(code("K7QF-2MXR")), Answer::Peer([3; 16]), Answer::Pong, Answer::Ready];
        for a in yes.into_iter().chain(no) {
            assert_eq!(Answer::decode(&a.encode()), Some(a));
        }
        // The client's own word for silence is not one a relay can say.
        assert_eq!(Answer::decode(&Answer::No(Silent).encode()), None);
    }

    #[test]
    fn requests_that_are_not_ours_get_no_answer() {
        let good = Request::Join(code("K7QF-2MXR")).encode();
        let with = |at: usize, v: u8| {
            let mut b = good;
            b[at] = v;
            Request::decode(&b)
        };
        assert_eq!(with(0, b'G'), Err(None));
        assert_eq!(with(3, VERSION + 1), Err(Some(Why::Version)));
        assert_eq!(with(4, 0), Err(None));
        assert_eq!(with(4, 1), Err(None), "a host's request carries nothing");
        assert_eq!(with(5, b'!'), Err(None));
        assert_eq!(with(13, 1), Err(None));
    }

    #[test]
    fn the_address_is_a_line_of_the_options() {
        assert_eq!(address_in("music=3\nrelay = relay.example:1234 \n").as_deref(), Some("relay.example:1234"));
        assert_eq!(address_in("music=3\n"), None);
        assert_eq!(address_in("relay=\n"), None);
    }

    #[test]
    fn an_address_may_leave_out_the_port_and_loopback_stays_here() {
        assert_eq!(resolve("127.0.0.1", true), [SocketAddr::from(([127, 0, 0, 1], PORT))]);
        assert_eq!(resolve(" 127.0.0.1:99 ", true), [SocketAddr::from(([127, 0, 0, 1], 99))]);
        assert_eq!(resolve("192.0.2.1:99", true), []);
        assert_eq!(resolve("192.0.2.1:99", false).len(), 1);
        assert_eq!(dial("192.0.2.1:99", Request::Host, true).unwrap_err(), Why::Silent);
    }
}
