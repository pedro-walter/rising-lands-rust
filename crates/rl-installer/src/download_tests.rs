use super::*;
use crate::kit::{Tmp, ZIP_TYPE, reply, serve};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize},
};

/// Runs `fetch_zip` on `url`; returns its result and the progress calls.
fn fetch(url: &str, dest: &Path, cancel: bool) -> (Res<()>, Vec<(u64, u64)>) {
    let mut seen = Vec::new();
    let r = fetch_zip(url, dest, &AtomicBool::new(cancel), &mut |a, b| seen.push((a, b)));
    (r, seen)
}

fn message(r: Res<()>) -> String {
    r.unwrap_err().to_string()
}

#[test]
fn a_whole_file_is_written_under_its_name_with_the_total_reported() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let url = serve(move |_, headers, s| {
        log.lock().unwrap().extend(headers.to_vec());
        reply(s, "200 OK", ZIP_TYPE, b"0123456789");
    });
    let t = Tmp::new();
    let dest = t.join("d.zip");
    let (r, seen) = fetch(&url, &dest, false);
    r.unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"0123456789");
    assert!(!t.join("d.zip.part").exists());
    assert_eq!(seen.last(), Some(&(10, 10)));
    let asked = asked.lock().unwrap();
    assert!(asked.contains(&format!("referer: {}", REFERER.to_ascii_lowercase())), "{asked:?}");
    assert!(asked.contains(&format!("user-agent: {}", USER_AGENT.to_ascii_lowercase())), "{asked:?}");
    assert!(!asked.iter().any(|h| h.starts_with("range:")), "a fresh download asks for no range");
}

#[test]
fn a_part_file_is_continued_from_its_length() {
    let url = serve(|_, headers, s| {
        assert!(headers.contains(&"range: bytes=4-".to_string()), "{headers:?}");
        let h = format!("{ZIP_TYPE}Content-Range: bytes 4-9/10\r\n");
        reply(s, "206 Partial Content", &h, b"456789");
    });
    let t = Tmp::new();
    fs::write(t.join("d.zip.part"), b"0123").unwrap();
    let (r, seen) = fetch(&url, &t.join("d.zip"), false);
    r.unwrap();
    assert_eq!(fs::read(t.join("d.zip")).unwrap(), b"0123456789");
    assert_eq!(seen.last(), Some(&(10, 10)));
}

#[test]
fn a_server_that_ignores_the_range_starts_the_file_over() {
    let url = serve(|_, _, s| reply(s, "200 OK", ZIP_TYPE, b"abc"));
    let t = Tmp::new();
    fs::write(t.join("d.zip.part"), b"old bytes").unwrap();
    let (r, seen) = fetch(&url, &t.join("d.zip"), false);
    r.unwrap();
    assert_eq!(fs::read(t.join("d.zip")).unwrap(), b"abc");
    assert_eq!(seen.last(), Some(&(3, 3)));
}

#[test]
fn a_short_answer_keeps_the_part_for_the_next_run() {
    let url = serve(|_, _, s| {
        let h = format!("{ZIP_TYPE}Content-Range: bytes 2-4/10\r\n");
        reply(s, "206 Partial Content", &h, b"234");
    });
    let t = Tmp::new();
    fs::write(t.join("d.zip.part"), b"01").unwrap();
    let (r, _) = fetch(&url, &t.join("d.zip"), false);
    assert!(message(r).contains("stopped early (5 of 10 bytes)"));
    assert_eq!(fs::read(t.join("d.zip.part")).unwrap(), b"01234");
    assert!(!t.join("d.zip").exists());
}

#[test]
fn an_answer_of_unknown_length_is_taken_whole() {
    let url = serve(|_, _, s| {
        let _ = write!(s, "HTTP/1.1 200 OK\r\nConnection: close\r\n{ZIP_TYPE}\r\nwhole");
    });
    let t = Tmp::new();
    let (r, seen) = fetch(&url, &t.join("d.zip"), false);
    r.unwrap();
    assert_eq!(fs::read(t.join("d.zip")).unwrap(), b"whole");
    assert_eq!(seen.last(), Some(&(5, 0)));
}

#[test]
fn cancel_stops_before_the_next_block() {
    let url = serve(|_, _, s| reply(s, "200 OK", ZIP_TYPE, b"abc"));
    let t = Tmp::new();
    let (r, seen) = fetch(&url, &t.join("d.zip"), true);
    assert!(matches!(r, Err(Error::Cancelled)));
    assert!(seen.is_empty());
    assert!(!t.join("d.zip").exists());
}

#[test]
fn the_cookie_round_is_asked_again_and_the_cookie_sent_back() {
    let n = Arc::new(AtomicUsize::new(0));
    let url = serve(move |_, headers, s| {
        if n.fetch_add(1, Ordering::Relaxed) < 2 {
            reply(s, "200 OK", "Content-Type: text/html\r\nSet-Cookie: s=1; Path=/\r\n", b"<html>");
        } else {
            assert!(headers.contains(&"cookie: s=1".to_string()), "{headers:?}");
            reply(s, "200 OK", ZIP_TYPE, b"zip");
        }
    });
    let t = Tmp::new();
    fetch(&url, &t.join("d.zip"), false).0.unwrap();
    assert_eq!(fs::read(t.join("d.zip")).unwrap(), b"zip");
}

#[test]
fn three_web_pages_are_an_error() {
    let n = Arc::new(AtomicUsize::new(0));
    let count = n.clone();
    let url = serve(move |_, _, s| {
        count.fetch_add(1, Ordering::Relaxed);
        reply(s, "200 OK", "Content-Type: text/html\r\n", b"<html>");
    });
    let t = Tmp::new();
    assert!(message(fetch(&url, &t.join("d.zip"), false).0).contains("three times"));
    assert_eq!(n.load(Ordering::Relaxed), 3);
    assert!(!t.join("d.zip.part").exists());
}

#[test]
fn a_status_error_is_a_network_error() {
    let url = serve(|_, _, s| reply(s, "404 Not Found", ZIP_TYPE, b""));
    let t = Tmp::new();
    assert!(message(fetch(&url, &t.join("d.zip"), false).0).starts_with("network error"));
}

#[test]
fn the_picture_is_the_body_of_its_url_up_to_8_mb() {
    let url = serve(|path, _, s| {
        if path == "/big" {
            reply(s, "200 OK", "", &vec![7u8; (8 << 20) + 100]);
        } else {
            reply(s, "200 OK", "", b"picture");
        }
    });
    assert_eq!(fetch_image(&url).unwrap(), b"picture");
    assert_eq!(fetch_image(&format!("{url}/big")).unwrap().len(), 8 << 20);
}
