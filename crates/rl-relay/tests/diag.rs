//! Temporary (P6-73): what the sockets of each system do. Fails always, so that the CI prints it.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};

fn two() -> (TcpStream, TcpStream) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    (a, l.accept().unwrap().0)
}

/// A thread blocked in a read of `s` (5 s at most); another thread shuts `s` down.
fn wake(what: &str, timeout: bool, full: bool, how: &[Shutdown]) {
    let (s, peer) = two();
    if timeout {
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    }
    s.set_write_timeout(Some(Duration::from_millis(300))).unwrap();
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let t0 = Instant::now();
            let r = (&s).read(&mut [0; 64]);
            (t0, t0.elapsed(), r)
        });
        std::thread::sleep(Duration::from_millis(200));
        let wrote = full.then(|| {
            let t = Instant::now();
            loop {
                if let Err(e) = (&s).write_all(&[0; 16384]) {
                    break (t.elapsed(), e);
                }
            }
        });
        let at = Instant::now();
        let shut: Vec<_> = how.iter().map(|&h| s.shutdown(h)).collect();
        std::thread::sleep(Duration::from_secs(2));
        let after2 = reader.is_finished();
        let again = after2.then(|| (&s).read(&mut [0; 64]));
        if !timeout {
            drop(peer);
        }
        let (t0, took, r) = reader.join().unwrap();
        println!(
            "DIAG {what}: write {wrote:?}; shutdown {shut:?}; woken within 2 s: {after2}, {:?} after it, with {r:?}; next read {again:?}",
            (t0 + took).saturating_duration_since(at)
        );
    });
}

fn options(what: &str, prepare: impl Fn(&mut TcpStream, TcpStream)) {
    let (mut s, peer) = two();
    prepare(&mut s, peer);
    std::thread::sleep(Duration::from_millis(300));
    let set = s.set_read_timeout(Some(Duration::from_secs(1)));
    let nb = s.set_nonblocking(true);
    let r = s.read(&mut [0; 64]);
    let r2 = s.read(&mut [0; 64]);
    println!("DIAG {what}: set_read_timeout {set:?}; set_nonblocking {nb:?}; reads {r:?} {r2:?}");
}

#[test]
fn diag() {
    let both = &[Shutdown::Both][..];
    let apart = &[Shutdown::Read, Shutdown::Write][..];
    for full in [false, true] {
        for timeout in [false, true] {
            wake(&format!("both timeout={timeout} full={full}"), timeout, full, both);
            wake(&format!("apart timeout={timeout} full={full}"), timeout, full, apart);
        }
    }
    options("peer closed", |_, p| drop(p));
    options("peer answered and closed", |_, mut p| p.write_all(b"answer").unwrap());
    options("peer answered, closed with unread data", |s, mut p| {
        s.write_all(b"request").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        p.write_all(b"answer").unwrap();
    });
    options("peer answered and closed, then we wrote", |s, mut p| {
        p.write_all(b"answer").unwrap();
        drop(p);
        std::thread::sleep(Duration::from_millis(100));
        println!("DIAG wrote {:?}", s.write_all(b"request"));
    });
    panic!("DIAG done");
}
