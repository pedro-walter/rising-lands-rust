//! The relay server for network games (P6-50): a host opens a room and gets a code, a joiner comes with
//! the code, and the relay copies bytes between the two. The messages are in [`rl_net::relay`].
//!
//! It faces the internet, so everything has a bound ([`Limits`]), and it knows nothing: what it copies
//! is not looked at, nothing is written to disk, and no address, code or name is ever printed.
//! Addresses are in memory only, for the limits, until a minute after their last connection.
//!
//! Each connection has one thread, a joined pair two, with small stacks and blocking sockets. No thread
//! writes to a socket while it holds the lock of [`State`]: a peer that does not read holds up its own
//! room only.

mod limits;

pub use limits::Limits;
use limits::{Addresses, Bucket, Key};
use rl_net::relay::{Answer, Code, PING, REQUEST, Request, Why, read_by};
use std::collections::HashMap;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

const STACK: usize = 128 << 10;
/// What a direction of a joined pair holds in memory, besides the system's socket buffers.
const BUFFER: usize = 16 << 10;
/// How often a direction that waits for bytes looks whether the other one has ended both.
const LOOK: Duration = Duration::from_secs(1);

/// Numbers for the operator and the tests: nothing about anyone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub connections: usize,
    pub rooms: usize,
    /// Joiners connected to a host now.
    pub joined: usize,
    /// Bytes copied since the start, both directions.
    pub bytes: u64,
    /// Addresses remembered for the limits.
    pub addresses: usize,
}

struct Room {
    /// The host's first connection. Its lock is held while a message is written to it, never together with the
    /// state's.
    host: Arc<Mutex<TcpStream>>,
    /// Joiners that wait or play.
    joiners: Arc<AtomicUsize>,
}

/// A connection with its place in the limits.
struct Conn {
    stream: TcpStream,
    _place: Place,
}

#[derive(Default)]
struct State {
    rooms: HashMap<Code, Room>,
    /// Joiners that wait for their host, by token.
    waiting: HashMap<[u8; 16], SyncSender<Conn>>,
    addresses: Addresses,
    connections: usize,
}

struct Shared {
    limits: Limits,
    state: Mutex<State>,
    joined: AtomicUsize,
    bytes: AtomicU64,
    /// The day's traffic ([`Limits::day_bytes`]): what [`Shared::bytes`] was when it began.
    day: Mutex<(Instant, u64)>,
    stop: AtomicBool,
}

impl Shared {
    /// The state. A thread that panicked with the lock (none should) does not stop the others.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn spent(&self) -> bool {
        let mut day = self.day.lock().unwrap_or_else(|e| e.into_inner());
        let now = self.bytes.load(SeqCst);
        if day.0.elapsed() >= Duration::from_secs(24 * 3600) {
            *day = (Instant::now(), now);
        }
        now - day.1 >= self.limits.day_bytes
    }
}

/// One connection's place in the limits, given back when it ends.
struct Place {
    shared: Arc<Shared>,
    key: Key,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut s = self.shared.state();
        s.connections -= 1;
        s.addresses.left(self.key);
    }
}

/// Counts up, and down again when dropped.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

/// A running relay.
pub struct Relay {
    address: SocketAddr,
    shared: Arc<Shared>,
    accept: Option<thread::JoinHandle<()>>,
}

impl Relay {
    /// Serves `listener` in the background.
    pub fn start(listener: TcpListener, limits: Limits) -> io::Result<Relay> {
        // Without the system's random numbers there are no codes: better not to start.
        random::<16>()?;
        let address = listener.local_addr()?;
        let shared = Arc::new(Shared {
            limits,
            state: Mutex::default(),
            joined: AtomicUsize::new(0),
            bytes: AtomicU64::new(0),
            day: Mutex::new((Instant::now(), 0)),
            stop: AtomicBool::new(false),
        });
        let s = shared.clone();
        let accept = thread::Builder::new().name("accept".into()).spawn(move || accept(&listener, &s))?;
        Ok(Relay { address, shared, accept: Some(accept) })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn stats(&self) -> Stats {
        let s = self.shared.state();
        Stats {
            connections: s.connections,
            rooms: s.rooms.len(),
            joined: self.shared.joined.load(SeqCst),
            bytes: self.shared.bytes.load(SeqCst),
            addresses: s.addresses.len(),
        }
    }

    /// Waits for as long as it serves (for the program).
    pub fn wait(mut self) {
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

/// Takes no more connections; those there are end with their peers or their limits.
impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(t) = self.accept.take() {
            self.shared.stop.store(true, SeqCst);
            // Wakes `accept`.
            if TcpStream::connect_timeout(&self.address, Duration::from_secs(1)).is_ok() {
                let _ = t.join();
            }
        }
    }
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|_| io::Error::other("no random numbers from the system"))?;
    Ok(b)
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    loop {
        let accepted = listener.accept();
        if shared.stop.load(SeqCst) {
            return;
        }
        let Ok((stream, from)) = accepted else {
            // Out of file descriptors, say: not in a tight loop.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let _ = stream.set_nodelay(true);
        let _ = stream.set_write_timeout(Some(shared.limits.write));
        let key = Key::of(from.ip());
        let let_in = {
            let mut s = shared.state();
            let ok =
                s.connections < shared.limits.connections && s.addresses.enter(key, &shared.limits, Instant::now());
            s.connections += ok as usize;
            ok
        };
        if !let_in {
            // The first bytes on a new connection: they fit its buffer, so this does not wait.
            refuse(&stream, Why::TooMany);
            continue;
        }
        let conn = Conn { stream, _place: Place { shared: shared.clone(), key } };
        let shared = shared.clone();
        // A thread that cannot start drops the connection and its place.
        let _ = thread::Builder::new().stack_size(STACK).spawn(move || serve(conn, key, &shared));
    }
}

fn say(mut s: &TcpStream, a: Answer) -> io::Result<()> {
    s.write_all(&a.encode())
}

fn refuse(s: &TcpStream, why: Why) {
    let _ = say(s, Answer::No(why));
    let _ = s.shutdown(Shutdown::Write);
}

fn serve(mut conn: Conn, key: Key, shared: &Arc<Shared>) {
    let mut b = [0u8; REQUEST];
    if read_by(&mut conn.stream, &mut b, Instant::now() + shared.limits.handshake).is_err() {
        return;
    }
    match Request::decode(&b) {
        Ok(Request::Host) => host(conn, key, shared),
        Ok(Request::Join(code)) => join(conn, key, code, shared),
        Ok(Request::Take(token)) => take(conn, key, token, shared),
        Err(Some(why)) => refuse(&conn.stream, why),
        Err(None) => {}
    }
}

/// Opens a room and keeps it for as long as the host pings.
fn host(mut conn: Conn, key: Key, shared: &Arc<Shared>) {
    let Ok(writer) = conn.stream.try_clone() else { return };
    let writer = Arc::new(Mutex::new(writer));
    if shared.spent() {
        return refuse(&conn.stream, Why::ServerFull);
    }
    let opened = {
        let mut s = shared.state();
        if s.rooms.len() >= shared.limits.rooms {
            Err(Why::ServerFull)
        } else if !s.addresses.open_room(key, &shared.limits) {
            Err(Why::TooMany)
        } else {
            let code = loop {
                // It worked at the start; if it no longer does, no room.
                let Ok(r) = random::<8>() else { break None };
                let code = Code::from_random(r);
                if !s.rooms.contains_key(&code) {
                    break Some(code);
                }
            };
            match code {
                Some(code) => {
                    s.rooms.insert(code, Room { host: writer.clone(), joiners: Arc::default() });
                    Ok(code)
                }
                None => {
                    s.addresses.close_room(key);
                    Err(Why::ServerFull)
                }
            }
        }
    };
    let code = match opened {
        Ok(code) => code,
        Err(why) => return refuse(&conn.stream, why),
    };
    if tell(&writer, Answer::Room(code)).is_ok() {
        pings(&mut conn.stream, &writer, &shared.limits);
    }
    let mut s = shared.state();
    s.rooms.remove(&code);
    s.addresses.close_room(key);
}

/// Writes to a host, whose connection several threads write to.
fn tell(host: &Mutex<TcpStream>, a: Answer) -> io::Result<()> {
    say(&host.lock().unwrap_or_else(|e| e.into_inner()), a)
}

/// Answers the host's pings until it leaves, falls silent, says anything else or pings without pause.
fn pings(stream: &mut TcpStream, writer: &Mutex<TcpStream>, limits: &Limits) {
    if stream.set_read_timeout(Some(limits.idle)).is_err() {
        return;
    }
    let mut allowed = Bucket::new(1, 10);
    let t0 = Instant::now();
    let mut b = [0u8; 8];
    while t0.elapsed() < limits.age {
        match stream.read(&mut b) {
            Ok(n) if n > 0 && b[..n].iter().all(|&x| x == PING) => {
                if !allowed.wait(n as u64, Instant::now()).is_zero() || tell(writer, Answer::Pong).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            _ => return,
        }
    }
}

/// Finds the room of `code`, has its host connect once more, and copies between the two.
fn join(conn: Conn, key: Key, code: Code, shared: &Arc<Shared>) {
    let limits = &shared.limits;
    if shared.spent() {
        return refuse(&conn.stream, Why::ServerFull);
    }
    let (token, took): ([u8; 16], Receiver<Conn>);
    let (host, place) = {
        let Ok(t) = random::<16>() else { return refuse(&conn.stream, Why::ServerFull) };
        token = t;
        let mut s = shared.state();
        let now = Instant::now();
        let found = if !s.addresses.may_try(key, limits, now) {
            Err(Why::TooMany)
        } else {
            match s.rooms.get(&code) {
                None => Err(Why::NoRoom),
                Some(r) if r.joiners.load(SeqCst) >= limits.joiners => Err(Why::RoomFull),
                Some(r) => {
                    r.joiners.fetch_add(1, SeqCst);
                    Ok((r.host.clone(), Counted(r.joiners.clone())))
                }
            }
        };
        match found {
            Ok(f) => {
                let (tx, rx) = sync_channel(1);
                took = rx;
                s.waiting.insert(token, tx);
                f
            }
            Err(why) => {
                if why == Why::NoRoom {
                    s.addresses.failed(key, now);
                }
                drop(s);
                return refuse(&conn.stream, why);
            }
        }
    };
    let asked = tell(&host, Answer::Peer(token));
    drop(host);
    let hosts = asked.ok().and_then(|()| took.recv_timeout(limits.take).ok());
    shared.state().waiting.remove(&token);
    let Some(hosts) = hosts else { return refuse(&conn.stream, Why::NoRoom) };
    if say(&hosts.stream, Answer::Ready).is_ok() && say(&conn.stream, Answer::Ready).is_ok() {
        shared.joined.fetch_add(1, SeqCst);
        both_ways(&conn.stream, &hosts.stream, shared);
        shared.joined.fetch_sub(1, SeqCst);
    }
    drop(place);
}

/// The host's second connection: handed to the joiner that waits for it.
fn take(conn: Conn, key: Key, token: [u8; 16], shared: &Arc<Shared>) {
    let waiting = {
        let mut s = shared.state();
        let w = s.waiting.remove(&token);
        if w.is_none() {
            s.addresses.failed(key, Instant::now());
        }
        w
    };
    match waiting {
        // The joiner may have given up just now: then its end is gone and the connection drops here.
        Some(w) => drop(w.try_send(conn)),
        None => refuse(&conn.stream, Why::NoRoom),
    }
}

/// Copies between `a` and `b` until both directions have ended.
fn both_ways(a: &TcpStream, b: &TcpStream, shared: &Shared) {
    let over = AtomicBool::new(false);
    thread::scope(|scope| {
        let other = thread::Builder::new().stack_size(STACK).spawn_scoped(scope, || copy(b, a, shared, &over));
        if other.is_ok() {
            copy(a, b, shared, &over);
        }
    });
}

/// Copies from `from` to `to` until it ends, is silent for too long, or `to` takes nothing. An end is passed on
/// once what came before it is written; anything else ends both directions, and says so in `over`: on Windows a
/// shutdown does not wake a thread that waits in a read of the same socket (P6-73).
fn copy(mut from: &TcpStream, mut to: &TcpStream, shared: &Shared, over: &AtomicBool) {
    let limits = &shared.limits;
    let mut rate = Bucket::new(limits.rate, limits.burst);
    let t0 = Instant::now();
    let mut buf = vec![0u8; BUFFER];
    // It fails only on a connection that is gone (macOS), where no read waits.
    let _ = from.set_read_timeout(Some(limits.idle.min(LOOK)));
    let mut heard = Instant::now();
    let ended = loop {
        if t0.elapsed() >= limits.age || over.load(SeqCst) {
            break false;
        }
        // Waits without taking anything: Windows may lose what comes just as a read gives up.
        match from.peek(&mut buf[..1]) {
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if heard.elapsed() >= limits.idle {
                    break false;
                }
                continue;
            }
            Err(_) => break false,
        }
        match from.read(&mut buf) {
            Ok(0) => break true,
            Ok(n) => {
                // The sender waits too: its data stays in the system's buffers, and then with it.
                thread::sleep(rate.wait(n as u64, Instant::now()));
                if to.write_all(&buf[..n]).is_err() {
                    break false;
                }
                shared.bytes.fetch_add(n as u64, SeqCst);
                heard = Instant::now();
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => break false,
        }
    };
    if ended {
        let _ = to.shutdown(Shutdown::Write);
    } else {
        over.store(true, SeqCst);
        let _ = from.shutdown(Shutdown::Both);
        let _ = to.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        (a, l.accept().unwrap().0)
    }

    /// How long a direction whose sender is silent takes to end, when `over` is set after 100 ms or not at all.
    fn silent_copy(idle: Duration, end: bool) -> Duration {
        let shared = Shared {
            limits: Limits { idle, ..Limits::default() },
            state: Mutex::default(),
            joined: AtomicUsize::new(0),
            bytes: AtomicU64::new(0),
            day: Mutex::new((Instant::now(), 0)),
            stop: AtomicBool::new(false),
        };
        let ((from, _sender), (to, _receiver)) = (two(), two());
        let over = AtomicBool::new(false);
        let t0 = Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| copy(&from, &to, &shared, &over));
            thread::sleep(Duration::from_millis(100));
            // Without a shutdown: on every system as on Windows, where it wakes nobody.
            over.fetch_or(end, SeqCst);
        });
        t0.elapsed()
    }

    #[test]
    fn a_waiting_direction_ends_with_the_other_and_else_waits_for_the_whole_silence() {
        let took = silent_copy(Duration::from_secs(30), true);
        assert!(took < Duration::from_secs(8), "{took:?}");
        let idle = LOOK * 5 / 2;
        let took = silent_copy(idle, false);
        assert!(took >= idle && took < idle + Duration::from_secs(5), "{took:?}");
    }
}
